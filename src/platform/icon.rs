//! 图标加载：内嵌应用图标 + 按 exe 路径取文件图标。

use std::collections::HashMap;
use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::UI::Shell::{
    SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::text::wide;

/// 图标资源（PNG 压缩的多尺寸 ICO）直接编进 exe，不依赖安装目录里另放文件。
static APP_ICO: &[u8] = include_bytes!("../../installer/Fennec.ico");

fn ico_entry(b: &[u8], size: i32) -> Option<(&[u8], i32)> {
    if b.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([b[4], b[5]]) as usize;
    let mut best: Option<(usize, usize, i32)> = None; // (offset, bytes, dim)
    for i in 0..count {
        let o = 6 + i * 16;
        if o + 16 > b.len() {
            break;
        }
        let dim = match b[o] as i32 {
            0 => 256,
            w => w,
        };
        let n = u32::from_le_bytes([b[o + 8], b[o + 9], b[o + 10], b[o + 11]]) as usize;
        let off = u32::from_le_bytes([b[o + 12], b[o + 13], b[o + 14], b[o + 15]]) as usize;
        if off + n > b.len() {
            continue;
        }
        let diff = (dim - size).abs();
        if best.map_or(true, |(_, _, bd)| diff < bd) {
            best = Some((off, n, dim));
        }
    }
    best.map(|(off, n, dim)| (&b[off..off + n], dim))
}

pub unsafe fn load_app_icon(size: i32) -> HICON {
    if size <= 0 {
        return null_mut();
    }
    if let Some((bytes, dim)) = ico_entry(APP_ICO, size) {
        let h = CreateIconFromResourceEx(
            bytes.as_ptr(),
            bytes.len() as u32,
            1, // fIcon
            0x0003_0000,
            dim,
            dim,
            0,
        );
        if !h.is_null() {
            return h;
        }
    }
    // 兜底：从 exe 同目录的 Fennec.ico 读（开发时 target/ 下没有，安装后有）
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("Fennec.ico");
            if p.exists() {
                let w = wide(&p.to_string_lossy());
                let h = LoadImageW(
                    null_mut(),
                    w.as_ptr(),
                    IMAGE_ICON,
                    size,
                    size,
                    LR_LOADFROMFILE,
                );
                if !h.is_null() {
                    return h;
                }
            }
        }
    }
    null_mut()
}

/// 按 exe 路径取进程图标，结果缓存在调用方提供的 map 里。
pub unsafe fn exe_icon(cache: &mut HashMap<String, HICON>, exe: &str, big: bool) -> HICON {
    if exe.is_empty() {
        return null_mut();
    }
    if let Some(&h) = cache.get(exe) {
        return h;
    }
    let p = wide(exe);
    let mut shfi: SHFILEINFOW = std::mem::zeroed();
    let flag = if big {
        SHGFI_ICON | SHGFI_LARGEICON
    } else {
        SHGFI_ICON | SHGFI_SMALLICON
    };
    let r = SHGetFileInfoW(
        p.as_ptr(),
        0,
        &mut shfi,
        size_of::<SHFILEINFOW>() as u32,
        flag,
    );
    let h = if r != 0 { shfi.hIcon } else { null_mut() };
    cache.insert(exe.to_string(), h);
    h
}
