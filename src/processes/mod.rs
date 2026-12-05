//! 进程窗口：采样、分组、排序、绘制与交互。
//!
//! 模块划分：
//! - `model`：纯数据与算法（分组/排序/峰值），可单元测试；
//! - `layout`：DPI 布局与命中测试；
//! - `render`：GDI 绘制；
//! - `actions`：选择/展开/结束进程等交互；
//! - `window`：窗口生命周期与消息分发。
//!
//! 与任务栏小窗一样，窗口状态只在 UI 线程访问；用 `AtomicPtr` 保存。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{HBITMAP, HDC, HFONT, HGDIOBJ};
use windows_sys::Win32::UI::WindowsAndMessaging::HICON;

use crate::metrics::procs::Sampler as ProcSampler;

pub mod actions;
pub mod layout;
pub mod model;
pub mod render;
pub mod window;

pub use model::SortKey;
pub use window::open;

pub(crate) struct View {
    pub hwnd: HWND,
    pub dpi: u32,
    pub lay: layout::Layout,
    pub hicon_small: HICON,
    pub hicon_big: HICON,
    pub font: HFONT,
    pub font_small: HFONT,
    pub font_big: HFONT,
    pub memdc: HDC,
    pub membmp: HBITMAP,
    pub memold: HGDIOBJ,
    pub buf_w: i32,
    pub buf_h: i32,
    pub sampler: ProcSampler,
    pub groups: Vec<model::Group>,
    pub lines: Vec<model::Line>,
    /// 展开状态按组名记住，采样重建分组时不会丢
    pub expanded: HashSet<String>,
    /// 各应用（父进程组）在时间窗口内的峰值；窗口关闭时随 View 一起释放
    pub peaks: HashMap<String, model::PeakGroup>,
    /// 峰值统计窗口（分钟）：1 / 3 / 5
    pub window_min: u64,
    pub key: SortKey,
    pub asc: bool,
    /// 选中的是组名或进程 PID，不是行号
    pub sel: model::Sel,
    pub scroll: i32,
    pub hot: usize,
    /// 是否自动刷新
    pub auto: bool,
    pub icons: HashMap<String, HICON>,
    /// 顶部卡片用的 32px 大图标
    pub icons_big: HashMap<String, HICON>,
}

static VIEW: AtomicPtr<View> = AtomicPtr::new(std::ptr::null_mut());

pub(crate) fn is_open() -> bool {
    !VIEW.load(Ordering::SeqCst).is_null()
}

/// 仅限 UI 线程调用。
pub(crate) fn view() -> &'static mut View {
    let p = VIEW.load(Ordering::SeqCst);
    debug_assert!(!p.is_null(), "process view used before open");
    unsafe { &mut *p }
}

pub(crate) fn set_view(v: View) -> &'static mut View {
    let p = Box::into_raw(Box::new(v));
    VIEW.store(p, Ordering::SeqCst);
    unsafe { &mut *p }
}

pub(crate) fn clear_view() -> *mut View {
    VIEW.swap(std::ptr::null_mut(), Ordering::SeqCst)
}
