#![windows_subsystem = "windows"]
#![allow(dead_code)]

mod config;
mod net;
mod procs;
mod ui;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{HBITMAP, HDC, HFONT, HGDIOBJ};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct App {
    pub hwnd: HWND,
    pub cfg: config::Config,
    pub sampler: net::Sampler,
    pub totals: (u64, u64),
    pub down_bps: f64,
    pub up_bps: f64,

    // 缓存好的宽字符串（带结尾 NUL），避免每秒重新转换
    pub down_w: Vec<u16>,
    pub up_w: Vec<u16>,
    pub cpu_w: Vec<u16>,
    pub mem_w: Vec<u16>,

    /// 四宫格第一列的固定宽度（由预留字符串算出，永不随数值变化）
    pub grid_col1: i32,

    pub paused: bool,
    pub dpi: u32,

    // 左键：按下后移动超过阈值算拖动，否则算点击
    pub pressed: bool,
    pub dragging: bool,
    pub press_x: i32,
    pub press_y: i32,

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


    // CPU / 内存（默认关闭）
    pub cpu_prev: (u64, u64, u64), // idle, kernel, user
    pub cpu_pct: f64,
    pub mem_pct: f64,
}

pub static mut APP: *mut App = std::ptr::null_mut();

#[inline]
pub fn app() -> &'static mut App {
    unsafe { &mut *APP }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            ui::paint(hwnd);
            0
        }
        WM_TIMER => {
            ui::on_timer();
            0
        }
        WM_LBUTTONDOWN => {
            let x = (l & 0xFFFF) as i16 as i32;
            let y = ((l >> 16) & 0xFFFF) as i16 as i32;
            ui::on_press(hwnd, x, y);
            0
        }
        WM_MOUSEMOVE => {
            let x = (l & 0xFFFF) as i16 as i32;
            let y = ((l >> 16) & 0xFFFF) as i16 as i32;
            ui::on_drag_check(hwnd, x, y);
            0
        }
        WM_LBUTTONUP => {
            let x = (l & 0xFFFF) as i16 as i32;
            let y = ((l >> 16) & 0xFFFF) as i16 as i32;
            ui::on_release(x, y);
            0
        }
        // 双击的第二下不再重复弹窗
        WM_LBUTTONDBLCLK => 0,
        WM_RBUTTONUP => {
            ui::show_menu();
            0
        }
        WM_EXITSIZEMOVE => {
            ui::on_moved();
            0
        }
        WM_DPICHANGED => {
            ui::on_dpi_changed();
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            ui::relayout_and_redraw();
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn main() {
    ui::run();
}
