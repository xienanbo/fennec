//! 基于系统 WinHTTP 的最小 HTTP GET（支持重定向、TLS1.2/1.3、流式回调）。

use std::ptr::null_mut;

use windows_sys::Win32::Networking::WinHttp::*;

use crate::util::text::wide;

const MAX_JSON: usize = 4 * 1024 * 1024;

pub(super) struct UrlParts {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl UrlParts {
    pub(super) fn parse(s: &str) -> Result<Self, String> {
        let (scheme, rest) = s.split_once("://").ok_or("URL 缺少协议")?;
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return Err("不支持的协议".into()),
        };
        let (hostport, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        if hostport.is_empty() || hostport.contains('@') {
            return Err("URL 主机名非法".into());
        }
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse::<u16>().map_err(|_| "URL 端口非法")?,
            ),
            None => (hostport.to_string(), if secure { 443 } else { 80 }),
        };
        if host.is_empty() || host.chars().any(|c| c.is_whitespace()) {
            return Err("URL 主机名为空".into());
        }
        Ok(Self {
            secure,
            host,
            port,
            path: path.to_string(),
        })
    }
}

pub(super) fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost")
}

/// WinHTTP 句柄的 RAII 包装。
struct WinHandle(*mut std::ffi::c_void);

impl Drop for WinHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub(super) fn http_get_text(url: &str) -> Result<String, String> {
    let mut buf: Vec<u8> = Vec::new();
    http_request(url, true, &mut |chunk| {
        if buf.len() + chunk.len() > MAX_JSON {
            return Err("GitHub 响应过大".into());
        }
        buf.extend_from_slice(chunk);
        Ok(())
    })?;
    String::from_utf8(buf).map_err(|_| "GitHub 响应不是 UTF-8".into())
}

pub(super) fn http_request(
    url: &str,
    api: bool,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let u = UrlParts::parse(url)?;
    if !u.secure && !is_loopback(&u.host) {
        return Err("只允许 https 地址".into());
    }

    unsafe {
        let agent = wide(&format!("Fennec/{}", super::VERSION));
        let session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return Err(werr("WinHttpOpen"));
        }
        let _session = WinHandle(session);
        WinHttpSetTimeouts(session, 5000, 10000, 30000, 30000);

        let host = wide(&u.host);
        let connect = WinHttpConnect(session, host.as_ptr(), u.port, 0);
        if connect.is_null() {
            return Err(werr("WinHttpConnect"));
        }
        let _connect = WinHandle(connect);

        let verb = wide("GET");
        let path = wide(&u.path);
        let flags = if u.secure { WINHTTP_FLAG_SECURE } else { 0 };
        let request = WinHttpOpenRequest(
            connect,
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        );
        if request.is_null() {
            return Err(werr("WinHttpOpenRequest"));
        }
        let _request = WinHandle(request);

        let redirect: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        WinHttpSetOption(
            request,
            WINHTTP_OPTION_REDIRECT_POLICY,
            &redirect as *const u32 as *const _,
            4,
        );
        if u.secure {
            let protos: u32 =
                WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
            WinHttpSetOption(
                request,
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                &protos as *const u32 as *const _,
                4,
            );
        }

        let headers = if api {
            wide("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n")
        } else {
            Vec::new()
        };
        let (hdr_ptr, hdr_len) = if headers.is_empty() {
            (std::ptr::null(), 0)
        } else {
            (headers.as_ptr(), (headers.len() - 1) as u32)
        };
        if WinHttpSendRequest(request, hdr_ptr, hdr_len, std::ptr::null(), 0, 0, 0) == 0 {
            return Err(werr("WinHttpSendRequest"));
        }
        if WinHttpReceiveResponse(request, null_mut()) == 0 {
            return Err(werr("WinHttpReceiveResponse"));
        }

        let status = query_u32(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER)
            .unwrap_or(0);
        if status != 200 {
            return Err(format!("HTTP {}", status));
        }

        if let Some(final_url) = query_url(request) {
            if let Ok(fu) = UrlParts::parse(&final_url) {
                let h = fu.host.to_ascii_lowercase();
                let ok = h == "github.com"
                    || h == "api.github.com"
                    || h.ends_with(".githubusercontent.com")
                    || is_loopback(&h);
                if !ok {
                    return Err(format!("重定向到不允许的域名: {h}"));
                }
            }
        }

        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut n: u32 = 0;
            if WinHttpReadData(
                request,
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                &mut n,
            ) == 0
            {
                return Err(werr("WinHttpReadData"));
            }
            if n == 0 {
                break;
            }
            sink(&buf[..n as usize])?;
        }
    }
    Ok(())
}

unsafe fn query_u32(request: *mut std::ffi::c_void, field: u32) -> Option<u32> {
    let mut value: u32 = 0;
    let mut len: u32 = 4;
    let r = WinHttpQueryHeaders(
        request,
        field,
        std::ptr::null(),
        &mut value as *mut u32 as *mut _,
        &mut len,
        null_mut(),
    );
    if r != 0 {
        Some(value)
    } else {
        None
    }
}

unsafe fn query_url(request: *mut std::ffi::c_void) -> Option<String> {
    let mut len: u32 = 0;
    WinHttpQueryOption(request, WINHTTP_OPTION_URL, null_mut(), &mut len);
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize / 2 + 1];
    let mut l = len;
    if WinHttpQueryOption(
        request,
        WINHTTP_OPTION_URL,
        buf.as_mut_ptr() as *mut _,
        &mut l,
    ) == 0
    {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

fn werr(name: &str) -> String {
    format!("{}: {}", name, std::io::Error::last_os_error())
}
