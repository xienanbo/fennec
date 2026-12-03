#![windows_subsystem = "windows"]
#![allow(dead_code)]

mod config;
mod net;
mod procs;
mod ui;
mod update;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{HBITMAP, HDC, HFONT, HGDIOBJ};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct App {
    pub hwnd: HWND,
    pub cfg: config::Config,
    pub sampler: net::Sampler,
    pub down_bps: f64,
    pub up_bps: f64,

    // 缓存好的宽字符串（带结尾 NUL），避免每秒重新转换。只存数值，图标/字母单独画。
    pub down_txt: Vec<u16>,
    pub up_txt: Vec<u16>,
    pub cpu_txt: Vec<u16>,
    pub mem_txt: Vec<u16>,

    /// 四宫格固定几何：左列总宽、左列标签宽（箭头 + 空格）、右列标签宽（字母 + 空格）
    pub col1: i32,
    pub lab1: i32,
    pub lab2: i32,

    /// 窗口当前是否真的显示着（全屏时被藏起来）
    pub visible: bool,
    /// 任务栏在屏幕左/右侧时为 true：四宫格改成单列紧凑布局
    pub vertical: bool,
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
            if w == ui::TIMER_ID {
                ui::on_timer();
            } else if w == ui::TIMER_FAST_ID {
                ui::on_fast_timer();
            }
            0
        }
        // 窗口固定不可移动：按下不做任何事，松开时若还在窗口内就当单击。
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => 0,
        WM_LBUTTONUP => {
            let x = (l & 0xFFFF) as i16 as i32;
            let y = ((l >> 16) & 0xFFFF) as i16 as i32;
            ui::on_mouse_up(x, y);
            0
        }
        WM_RBUTTONUP => {
            ui::show_menu();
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
        _ if msg == update::WM_UPDATE_READY => {
            update::handle_result(l as isize);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // 更新助手模式：在创建界面、单实例互斥量之前处理
    if args.len() >= 2 && args[1] == "--apply-update" {
        update::helper_main(&args[2..]);
    }
    if args.len() >= 2 && args[1] == "--check-update" {
        update::cli_check();
    }
    if args.len() >= 2 && args[1] == "--download-update" {
        update::cli_download();
    }
    ui::run();
}
