//! GDI 绘图的薄封装：颜色、填充、文字、图标、DIB。
//!
//! 只做“一次调用对应一次 API”的包装，不引入额外状态；
//! 颜色常量仍由各窗口的 theme 决定。

use windows_sys::Win32::Foundation::{COLORREF, FILETIME, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{DrawIconEx, HICON};

use super::text::wide;

/// 0x00BBGGRR（Win32 COLORREF 的内存布局）。
pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

pub const fn color(c: (u8, u8, u8)) -> COLORREF {
    rgb(c.0, c.1, c.2)
}

/// 用纯色填充矩形；刷子即用即删。
pub unsafe fn fill_rect(dc: HDC, r: &RECT, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, r, brush);
    DeleteObject(brush as _);
}

/// 用纯色描边（1px，FrameRect 语义）。
pub unsafe fn frame_rect(dc: HDC, r: &RECT, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    FrameRect(dc, r, brush);
    DeleteObject(brush as _);
}

/// 单行、垂直居中、不解析 &、尾部省略号 —— 两个窗口表格里的标准文字样式。
pub unsafe fn draw_text_cell(dc: HDC, s: &str, x: i32, y: i32, w: i32, h: i32) {
    let mut r = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    draw_text_flags(
        dc,
        s,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

/// 指定矩形与 flags 的文字绘制。
pub unsafe fn draw_text_flags(dc: HDC, s: &str, r: &mut RECT, flags: u32) {
    let t = wide(s);
    DrawTextW(dc, t.as_ptr(), (t.len() - 1) as i32, r, flags);
}

/// 测量单行文字宽度（像素）。
pub unsafe fn measure_text(dc: HDC, s: &str) -> i32 {
    let t = wide(s);
    let mut sz: SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(dc, t.as_ptr(), (t.len() - 1) as i32, &mut sz);
    sz.cx
}

/// 以 `size × size` 绘制图标（DI_NORMAL）。
pub unsafe fn draw_icon(dc: HDC, icon: HICON, x: i32, y: i32, size: i32) {
    if icon.is_null() {
        return;
    }
    DrawIconEx(dc, x, y, icon, size, size, 0, std::ptr::null_mut(), 0x0003);
}

/// FILETIME（100ns）→ u64。
pub fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// 创建 32bpp 自上而下的 DIB；返回位图句柄，像素首地址写入 `bits`。
pub unsafe fn create_dib(w: i32, h: i32, bits: &mut *mut u8) -> HBITMAP {
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // 自上而下
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
    let bmp = CreateDIBSection(std::ptr::null_mut(), &bmi, DIB_RGB_COLORS, &mut p, std::ptr::null_mut(), 0);
    *bits = p as *mut u8;
    bmp
}
