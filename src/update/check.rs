//! 版本检查：GitHub Releases API → 解析 tag / 资产 / sha256。

use super::http::{http_get_text, is_loopback, UrlParts};
use super::{CheckResult, UpdateInfo, MAX_INSTALLER, VERSION};
use crate::config::Config;

const DEFAULT_API: &str = "https://api.github.com/repos/xienanbo/fennec/releases/latest";
const PREFERRED_ASSET: &str = "Fennec-Setup.exe";

pub(super) fn check(manual: bool) -> CheckResult {
    let cfg = Config::load();
    if !manual && !cfg.update_check {
        return CheckResult::UpToDate {
            current: VERSION.to_string(),
            manual,
        };
    }
    let api = if cfg.update_api.trim().is_empty() {
        DEFAULT_API.to_string()
    } else {
        cfg.update_api.trim().to_string()
    };
    if let Err(e) = api_url_ok(&api) {
        return CheckResult::Error { msg: e, manual };
    }
    let body = match http_get_text(&api) {
        Ok(b) => b,
        Err(e) => return CheckResult::Error { msg: e, manual },
    };
    let root = match super::json::parse(&body) {
        Ok(v) => v,
        Err(e) => {
            return CheckResult::Error {
                msg: format!("解析 GitHub 响应失败: {e}"),
                manual,
            }
        }
    };

    let tag = match root.get("tag_name").and_then(|v| v.as_str()) {
        Some(t) => t,
        None => {
            return CheckResult::Error {
                msg: "响应缺少 tag_name".into(),
                manual,
            }
        }
    };
    let version = tag.trim_start_matches('v').to_string();
    let (Some(new), Some(cur)) = (parse_ver(&version), parse_ver(VERSION)) else {
        return CheckResult::Error {
            msg: format!("版本号格式异常: {version}"),
            manual,
        };
    };
    if new <= cur {
        return CheckResult::UpToDate {
            current: VERSION.to_string(),
            manual,
        };
    }

    let assets = root.get("assets").and_then(|v| v.as_arr()).unwrap_or(&[]);
    let asset = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(PREFERRED_ASSET))
        .or_else(|| {
            assets.iter().find(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.starts_with("Fennec-Setup") && n.ends_with(".exe"))
                    .unwrap_or(false)
            })
        });
    let Some(asset) = asset else {
        return CheckResult::Error {
            msg: "Release 里找不到 Fennec-Setup.exe".into(),
            manual,
        };
    };
    let url = asset
        .get("browser_download_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let size = asset.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let digest = asset.get("digest").and_then(|v| v.as_str()).unwrap_or("");
    let sha256 = match digest.strip_prefix("sha256:").map(|s| s.to_ascii_lowercase()) {
        Some(s) if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) => s,
        _ => {
            return CheckResult::Error {
                msg: "安装包资产缺少可用的 sha256 digest（需要 GitHub 提供 digest 字段）".into(),
                manual,
            }
        }
    };
    if size <= 0.0 || size > MAX_INSTALLER as f64 {
        return CheckResult::Error {
            msg: "安装包大小异常".into(),
            manual,
        };
    }
    if let Err(e) = asset_url_ok(&url) {
        return CheckResult::Error { msg: e, manual };
    }

    if !manual && cfg.update_skip_version == version {
        return CheckResult::Skipped { manual };
    }

    CheckResult::Available {
        info: UpdateInfo {
            version,
            url,
            sha256,
            size: size as u64,
        },
    }
}

fn api_url_ok(url: &str) -> Result<(), String> {
    let u = UrlParts::parse(url)?;
    if u.secure {
        if u.host.eq_ignore_ascii_case("api.github.com") {
            Ok(())
        } else {
            Err("更新检查地址必须是 api.github.com 或本机测试地址".into())
        }
    } else if is_loopback(&u.host) {
        Ok(())
    } else {
        Err("更新检查地址必须使用 https".into())
    }
}

fn asset_url_ok(url: &str) -> Result<(), String> {
    let u = UrlParts::parse(url)?;
    if u.secure && u.host.eq_ignore_ascii_case("github.com") {
        Ok(())
    } else if !u.secure && is_loopback(&u.host) {
        Ok(())
    } else {
        Err("安装包地址必须是 https://github.com/…".into())
    }
}

fn parse_ver(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert_eq!(parse_ver("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_ver("v1.2.3"), None);
        assert_eq!(parse_ver("1.2"), None);
        assert!(parse_ver("1.2.4").unwrap() > parse_ver("1.2.3").unwrap());
    }
}
