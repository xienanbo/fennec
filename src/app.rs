//! 任务栏小窗的全局状态。
//!
//! Win32 的窗口过程没有 `self`，窗口生命周期又远长于任何一次调用，因此这里用
//! 一个进程级指针保存 `App`。它只在 UI 线程读写；后台线程只通过 `PostMessage`
//! 回到 UI 线程，不直接碰它。
//!
//! 用 `AtomicPtr` 而不是 `static mut`，是为了消除 `static mut` 的数据竞争隐患
//! （即使当前是单线程使用）。`app()` 返回 `&'static mut` 的别名问题由“仅 UI 线程、
//! 不重入”这一约束保证 —— 与原始实现一致，但访问入口集中在这一处。

use std::sync::atomic::{AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{HBITMAP, HDC, HFONT, HGDIOBJ};

use crate::config::Config;
use crate::metrics::net::Sampler as NetSampler;
use crate::metrics::system::SystemSampler;
use crate::tray::layout::TrayLayout;

pub struct App {
    pub hwnd: HWND,
    pub cfg: Config,
    pub sampler: NetSampler,
    pub sys: SystemSampler,
    pub down_bps: f64,
    pub up_bps: f64,

    // 缓存好的宽字符串（带结尾 NUL），避免每秒重新转换。只存数值，图标/字母单独画。
    pub down_txt: Vec<u16>,
    pub up_txt: Vec<u16>,
    pub cpu_txt: Vec<u16>,
    pub mem_txt: Vec<u16>,

    /// 任务栏小窗的几何（含横排/竖排模式）。
    pub lay: TrayLayout,

    /// 窗口当前是否真的显示着（全屏时被藏起来）
    pub visible: bool,
    pub dpi: u32,

    pub font: HFONT,
    pub font_px: i32,

    // 分层窗口绘制：dst = 预乘 alpha 的 ARGB，mask = 文字灰度图（白字黑底）
    pub dst_dc: HDC,
    pub dst_bmp: HBITMAP,
    pub dst_old: HGDIOBJ,
    pub dst_bits: *mut u8,
    pub mask_dc: HDC,
    pub mask_bmp: HBITMAP,
    pub mask_old: HGDIOBJ,
    pub mask_bits: *mut u8,
    pub buf_w: i32,
    pub buf_h: i32,
}

static APP: AtomicPtr<App> = AtomicPtr::new(std::ptr::null_mut());

pub fn init(app: App) -> &'static mut App {
    let p = Box::into_raw(Box::new(app));
    APP.store(p, Ordering::SeqCst);
    unsafe { &mut *p }
}

pub fn is_initialized() -> bool {
    !APP.load(Ordering::SeqCst).is_null()
}

/// 仅限 UI 线程调用。
pub fn app() -> &'static mut App {
    let p = APP.load(Ordering::SeqCst);
    debug_assert!(!p.is_null(), "App used before init");
    unsafe { &mut *p }
}

/// 消息循环结束后释放 `App`。调用后 `is_initialized()` 为 false。
pub fn shutdown() {
    let p = APP.swap(std::ptr::null_mut(), Ordering::SeqCst);
    if !p.is_null() {
        drop(unsafe { Box::from_raw(p) });
    }
}
