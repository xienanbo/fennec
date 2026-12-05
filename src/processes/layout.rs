//! 进程窗口的 DPI 布局与命中测试。

use std::mem::size_of;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::model::SortKey;
use super::View;
use crate::util::dpi::scale_round;

// 设计基准（96 DPI / 100% 缩放下的逻辑像素）。实际窗口按当前监视器 DPI 等比放大，
// 默认尺寸还会参考工作区大小，详见 `default_client_size`。
const BASE_W: i32 = 670;
const BASE_TILE_H: i32 = 70; // 顶部四张峰值卡片
const BASE_HEAD_H: i32 = 26;
const BASE_ROW_H: i32 = 24;
const BASE_FOOT_H: i32 = 40;
const BASE_MIN_ROWS: i32 = 6;

pub(crate) const IDX_KILL: usize = 1;
pub(crate) const IDX_REFRESH: usize = 2;
pub(crate) const IDX_WINDOW: usize = 3;

/// 进程窗口的布局。所有尺寸都由当前 DPI 换算，行数由客户区高度算出来，
/// 所以最大化 / 拖动到别的缩放比例显示器上都不会出现错位或大片空白。
#[derive(Clone, Copy)]
pub struct Layout {
    pub dpi: u32,
    pub tile_h: i32,
    pub head_h: i32,
    pub row_h: i32,
    pub foot_h: i32,
    pub rows: i32,
    // 组行：三角 + 图标 + 名字；展开后的成员行向右缩进
    pub x_chev: i32,
    pub x_icon_group: i32,
    pub x_name_group: i32,
    pub x_icon_member: i32,
    pub x_name_member: i32,
    // 右侧数值列从窗口右缘往前排：窗口变宽时多出来的宽度全部给进程名列
    pub x_pid: i32,
    pub w_pid: i32,
    pub x_down: i32,
    pub w_down: i32,
    pub x_up: i32,
    pub w_up: i32,
    pub x_cpu: i32,
    pub w_cpu: i32,
    pub x_mem: i32,
    pub w_mem: i32,
    pub icon_row: i32,
    pub icon_tile: i32,
    pub tile_margin: i32,
    pub tile_gap: i32,
    pub btn_y: i32,
    pub btn_h: i32,
    pub b1: (i32, i32),
    pub b2: (i32, i32),
    pub b3: (i32, i32),
}

impl Layout {
    pub fn new(dpi: u32, cw: i32, ch: i32) -> Self {
        let dpi = dpi.max(96);
        let s = |v: i32| scale_round(v, dpi);
        let tile_h = s(BASE_TILE_H);
        let head_h = s(BASE_HEAD_H);
        let row_h = s(BASE_ROW_H);
        let foot_h = s(BASE_FOOT_H);
        let rows = ((ch - tile_h - head_h - foot_h).max(row_h) / row_h).max(1);

        let pad_r = s(32);
        let gap = s(4);
        let w_pid = s(62);
        let w_down = s(88);
        let w_up = s(88);
        let w_cpu = s(62);
        let w_mem = s(78);
        let x_mem = cw - pad_r - w_mem;
        let x_cpu = x_mem - gap - w_cpu;
        let x_up = x_cpu - gap - w_up;
        let x_down = x_up - gap - w_down;
        let x_pid = x_down - gap - w_pid;

        let btn_h = foot_h - s(16);
        let btn_y = ch - foot_h + s(7);

        Self {
            dpi,
            tile_h,
            head_h,
            row_h,
            foot_h,
            rows,
            x_chev: s(6),
            x_icon_group: s(20),
            x_name_group: s(40),
            x_icon_member: s(30),
            x_name_member: s(50),
            x_pid,
            w_pid,
            x_down,
            w_down,
            x_up,
            w_up,
            x_cpu,
            w_cpu,
            x_mem,
            w_mem,
            icon_row: s(16),
            icon_tile: s(32),
            tile_margin: s(8),
            tile_gap: s(8),
            btn_y,
            btn_h,
            b1: (s(10), s(100)),
            b2: (s(118), s(92)),
            b3: (s(218), s(104)),
        }
    }

    pub fn s(&self, v: i32) -> i32 {
        scale_round(v, self.dpi)
    }
}

/// 默认客户区尺寸：把监视器工作区换算成 96 DPI 逻辑像素后按比例取，
/// 再按当前 DPI 换算回物理像素 —— 高分屏 / 高缩放下窗口不会显得一小块，
/// 4K 100% 下也不会只有屏幕的六分之一。
pub unsafe fn default_client_size(host: HWND, dpi: u32) -> (i32, i32) {
    let mon = MonitorFromWindow(host, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let (work_w, work_h) = if !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0 {
        (
            (mi.rcWork.right - mi.rcWork.left) as f64,
            (mi.rcWork.bottom - mi.rcWork.top) as f64,
        )
    } else {
        (1920.0, 1040.0)
    };

    let d = dpi.max(96) as f64;
    let work_dip_w = work_w * 96.0 / d;
    let work_dip_h = work_h * 96.0 / d;
    // 宽约 40% 工作区、高约 58% 工作区，夹在一个舒适区间内
    let cw_dip = (work_dip_w * 0.40).clamp(760.0, 1320.0);
    let ch_dip = (work_dip_h * 0.58).clamp(520.0, 900.0).min(work_dip_h - 48.0);
    let to_px = |v: f64| (v * d / 96.0).round() as i32;
    let cw = to_px(cw_dip).min(to_px(work_dip_w) - to_px(64.0));
    let ch = to_px(ch_dip).min(to_px(work_dip_h) - to_px(48.0));
    (cw.max(to_px(600.0)), ch.max(to_px(320.0)))
}

pub unsafe fn min_track_size(dpi: u32) -> (i32, i32) {
    let dpi = dpi.max(96);
    let s = |v: i32| scale_round(v, dpi);
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: s(BASE_W),
        bottom: s(BASE_TILE_H + BASE_HEAD_H + BASE_ROW_H * BASE_MIN_ROWS + BASE_FOOT_H),
    };
    AdjustWindowRectExForDpi(&mut rc, style, 0, 0, dpi);
    (rc.right - rc.left, rc.bottom - rc.top)
}

// ---------------------------------------------------------------- 命中测试

pub fn button_at(v: &View, x: i32, y: i32) -> usize {
    let lay = &v.lay;
    if y < lay.btn_y || y > lay.btn_y + lay.btn_h {
        return 0;
    }
    let hit = |b: (i32, i32)| x >= b.0 && x <= b.0 + b.1;
    if hit(lay.b1) {
        return IDX_KILL;
    }
    if hit(lay.b2) {
        return IDX_REFRESH;
    }
    if hit(lay.b3) {
        return IDX_WINDOW;
    }
    0
}

/// 表头命中：返回点中的排序键。
pub fn header_at(v: &View, x: i32, y: i32) -> Option<SortKey> {
    let lay = &v.lay;
    let y = y - lay.tile_h;
    if y < 0 || y >= lay.head_h {
        return None;
    }
    if x < lay.x_pid {
        return Some(SortKey::Name);
    }
    if x < lay.x_down {
        return Some(SortKey::Pid);
    }
    if x < lay.x_up {
        return Some(SortKey::Down);
    }
    if x < lay.x_cpu {
        return Some(SortKey::Up);
    }
    if x < lay.x_mem {
        return Some(SortKey::Cpu);
    }
    if x < lay.x_mem + lay.w_mem {
        return Some(SortKey::Mem);
    }
    None
}

/// 顶部四张卡片的命中测试：返回卡片下标。
pub fn tile_at(v: &View, x: i32, y: i32) -> Option<usize> {
    let lay = &v.lay;
    if y < 0 || y >= lay.tile_h {
        return None;
    }
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(v.hwnd, &mut rc);
    }
    let tm = lay.tile_margin;
    let tg = lay.tile_gap;
    let tile_w = (rc.right - tm * 2 - tg * 3) / 4;
    if tile_w <= 0 {
        return None;
    }
    let rel = x - tm;
    if rel < 0 || rel >= 4 * tile_w + 3 * tg {
        return None;
    }
    let i = rel / (tile_w + tg);
    if i >= 4 || rel - i * (tile_w + tg) >= tile_w {
        return None;
    }
    Some(i as usize)
}

pub fn row_at(v: &View, y: i32) -> i32 {
    let lay = &v.lay;
    if y < lay.tile_h + lay.head_h {
        return -1;
    }
    let r = (y - lay.tile_h - lay.head_h) / lay.row_h.max(1);
    if r < 0 || r >= lay.rows {
        return -1;
    }
    let idx = r + v.scroll;
    if idx >= v.lines.len() as i32 {
        return -1;
    }
    idx
}
