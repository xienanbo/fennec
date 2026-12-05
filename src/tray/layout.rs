//! 任务栏小窗的字体与布局。
//!
//! 布局结果 `TrayLayout` 是唯一的几何真相：渲染、点击命中、窗口定位都读它，
//! 不再各自用 `scale()` 重算一遍。

use windows_sys::Win32::Graphics::Gdi::*;

use crate::app::App;
use crate::platform::taskbar::{taskbar_info, TaskbarInfo};
use crate::util::dpi::scale;
use crate::util::gdi::measure_text;
use crate::util::text::wide;

#[derive(Clone, Copy, Default)]
pub struct TrayLayout {
    pub vertical: bool,
    pub line_h: i32,
    pub pad: i32,
    pub gap: i32,
    pub vpad: i32,
    pub col1: i32,
    pub lab1: i32,
    pub lab2: i32,
}

impl TrayLayout {
    /// 右列（C/M）的起始 x。
    pub fn col2x(&self) -> i32 {
        self.pad + self.col1 + self.gap
    }
}

pub unsafe fn set_font(app: &mut App, px: i32) {
    if !app.font.is_null() {
        DeleteObject(app.font as _);
    }
    let face = wide("Segoe UI");
    let phys_px = scale(px, app.dpi);
    app.font = CreateFontW(
        -phys_px,
        0,
        0,
        0,
        FW_SEMIBOLD as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_TT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        // 用灰度抗锯齿而不是 ClearType：文字要当 alpha 蒙版用，子像素彩边会污染透明度
        ANTIALIASED_QUALITY as u32,
        (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face.as_ptr(),
    );
    app.font_px = px;
}

/// 重新探测任务栏并重算布局。
pub unsafe fn layout(app: &mut App) {
    let info = taskbar_info();
    layout_with(app, info.as_ref());
}

/// 用已经探到的任务栏信息重算布局；`None` 时沿用上一次的横/竖模式。
pub unsafe fn layout_with(app: &mut App, info: Option<&TaskbarInfo>) {
    if let Some(i) = info {
        app.lay.vertical = i.vertical;
    }
    let vertical = app.lay.vertical;

    let screen = GetDC(std::ptr::null_mut());
    SelectObject(screen, app.font as _);
    let m = |s: &str| measure_text(screen, s);

    let line_h = scale(app.font_px, app.dpi) + scale(3, app.dpi);

    let (w, h, pad, gap, vpad, col1, lab1, lab2) = if vertical {
        // 竖排单列：上、下、C、M，数值不带箭头/小数/`/s`，整行居中。
        let pad = scale(4, app.dpi);
        let vpad = scale(2, app.dpi);
        let rate_w = m("999 MB");
        let lab2 = m("C").max(m("M")) + m(" ");
        let col = rate_w.max(lab2 + m("100%"));
        let rows = if app.cfg.show_cpu { 4 } else { 2 };
        (
            pad * 2 + col,
            line_h * rows + vpad * 2,
            pad,
            0,
            vpad,
            col,
            0,
            lab2,
        )
    } else {
        let pad = scale(8, app.dpi);
        let gap = scale(10, app.dpi);
        let vpad = scale(3, app.dpi);
        let sp = m(" ");
        let lab1 = m("↓").max(m("↑")) + sp;
        let col1 = lab1 + m("888.8 MB/s");
        let lab2 = m("C").max(m("M")) + sp;
        let col2 = lab2 + m("100%");
        let mut w = pad * 2 + col1;
        if app.cfg.show_cpu {
            w += gap + col2;
        }
        (
            w,
            line_h * 2 + vpad * 2,
            pad,
            gap,
            vpad,
            col1,
            lab1,
            lab2,
        )
    };

    app.lay = TrayLayout {
        vertical,
        line_h,
        pad,
        gap,
        vpad,
        col1,
        lab1,
        lab2,
    };

    super::render::ensure_buffers(app, screen, w, h);
    ReleaseDC(std::ptr::null_mut(), screen);
}
