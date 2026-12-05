//! 任务栏小窗的分层窗口绘制。
//!
//! 文字先用 GDI 画进灰度蒙版，再按蒙版把颜色预乘进 32bpp ARGB 缓冲：
//! 背景 alpha 为 0（完全透明），只有笔画不透明。整个窗口通过
//! `UpdateLayeredWindow` 一次提交，不产生闪烁。

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::app::App;
use crate::theme;
use crate::util::gdi::{color, create_dib};

// 竖排/横排的固定标签，避免每帧 wide() 分配。
const L_DOWN: &[u16] = &[0x2193, 0]; // ↓
const L_UP: &[u16] = &[0x2191, 0]; // ↑
const L_C: &[u16] = &[0x43, 0]; // C
const L_M: &[u16] = &[0x4D, 0]; // M

pub unsafe fn free_dibs(app: &mut App) {
    if !app.dst_dc.is_null() {
        SelectObject(app.dst_dc, app.dst_old);
        DeleteObject(app.dst_bmp as _);
        DeleteDC(app.dst_dc);
        app.dst_dc = null_mut();
        app.dst_bmp = null_mut();
        app.dst_bits = null_mut();
    }
    if !app.mask_dc.is_null() {
        SelectObject(app.mask_dc, app.mask_old);
        DeleteObject(app.mask_bmp as _);
        DeleteDC(app.mask_dc);
        app.mask_dc = null_mut();
        app.mask_bmp = null_mut();
        app.mask_bits = null_mut();
    }
}

/// 窗口内容尺寸变化后重建两块 DIB。
pub unsafe fn ensure_buffers(app: &mut App, screen: HDC, w: i32, h: i32) {
    if app.buf_w == w && app.buf_h == h && !app.dst_dc.is_null() {
        return;
    }
    free_dibs(app);
    app.dst_bmp = create_dib(w, h, &mut app.dst_bits);
    app.dst_dc = CreateCompatibleDC(screen);
    app.dst_old = SelectObject(app.dst_dc, app.dst_bmp as _);

    app.mask_bmp = create_dib(w, h, &mut app.mask_bits);
    app.mask_dc = CreateCompatibleDC(screen);
    app.mask_old = SelectObject(app.mask_dc, app.mask_bmp as _);

    app.buf_w = w;
    app.buf_h = h;
}

unsafe fn measure_u16(dc: HDC, text: &[u16]) -> i32 {
    if text.len() <= 1 {
        return 0;
    }
    let mut sz: SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(dc, text.as_ptr(), (text.len() - 1) as i32, &mut sz);
    sz.cx
}

/// 把一块文字画进 ARGB 缓冲：先用白字黑底生成灰度蒙版，再按蒙版把颜色预乘进 dst。
/// 只清理/合成该格子的矩形区域，不再整张蒙版 memset。
unsafe fn draw_cell(app: &App, text: &[u16], col: COLORREF, x: i32, y: i32, w: i32, h: i32) {
    if text.len() <= 1
        || app.mask_dc.is_null()
        || app.dst_dc.is_null()
        || app.mask_bits.is_null()
        || app.dst_bits.is_null()
    {
        return;
    }
    let x0 = x.max(0) as usize;
    let y0 = y.max(0) as usize;
    let x1 = ((x + w).min(app.buf_w)) as usize;
    let y1 = ((y + h).min(app.buf_h)) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let stride = app.buf_w as usize;

    // 只清目标格子的蒙版；DrawText 本身也被 rect 裁剪，格子外的旧像素不会被读取。
    {
        let n = (app.buf_w * app.buf_h) as usize;
        let mask = std::slice::from_raw_parts_mut(app.mask_bits as *mut u32, n);
        for yy in y0..y1 {
            let row = yy * stride;
            mask[row + x0..row + x1].fill(0);
        }
    }

    SelectObject(app.mask_dc, app.font as _);
    SetBkMode(app.mask_dc, TRANSPARENT as i32);
    SetTextColor(app.mask_dc, 0x00FF_FFFF); // 白
    let mut rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    DrawTextW(
        app.mask_dc,
        text.as_ptr(),
        (text.len() - 1) as i32,
        &mut rect,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
    );

    let r = (col & 0xFF) as u32;
    let g = ((col >> 8) & 0xFF) as u32;
    let b = ((col >> 16) & 0xFF) as u32;

    for yy in y0..y1 {
        for xx in x0..x1 {
            let i = (yy * stride + xx) * 4;
            let a = *app.mask_bits.add(i) as u32; // 灰度=蒙版（白字各通道等值）
            if a == 0 {
                continue;
            }
            let d = app.dst_bits.add(i);
            *d = (b * a / 255) as u8;
            *d.add(1) = (g * a / 255) as u8;
            *d.add(2) = (r * a / 255) as u8;
            *d.add(3) = a as u8;
        }
    }
}

/// 整行水平居中。
unsafe fn draw_centered(app: &App, text: &[u16], col: COLORREF, y: i32, h: i32) {
    let w = measure_u16(app.mask_dc, text);
    if w <= 0 {
        return;
    }
    let x = (app.buf_w - w) / 2;
    draw_cell(app, text, col, x, y, w, h);
}

/// 「C 45%」这种标签+数值的行，整体水平居中；label_w 是标签列占位宽度。
unsafe fn draw_labelled_row(
    app: &App,
    label: &[u16],
    value: &[u16],
    col: COLORREF,
    label_w: i32,
    y: i32,
    h: i32,
) {
    let lw = measure_u16(app.mask_dc, label);
    let vw = measure_u16(app.mask_dc, value);
    if lw <= 0 || vw <= 0 {
        return;
    }
    let x = (app.buf_w - (label_w + vw)) / 2;
    draw_cell(app, label, col, x, y, lw, h);
    draw_cell(app, value, col, x + label_w, y, vw, h);
}

/// 任务栏在左/右侧：四行单列，上、下、C、M。网速不带箭头，靠颜色区分。
unsafe fn render_vertical(app: &App) {
    let lay = app.lay;
    SelectObject(app.mask_dc, app.font as _);

    let mut y = lay.vpad;
    draw_centered(app, &app.up_txt, color(theme::UP), y, lay.line_h);
    y += lay.line_h;
    draw_centered(app, &app.down_txt, color(theme::DOWN), y, lay.line_h);
    y += lay.line_h;
    if app.cfg.show_cpu {
        draw_labelled_row(app, L_C, &app.cpu_txt, color(theme::AUX), lay.lab2, y, lay.line_h);
        y += lay.line_h;
        draw_labelled_row(app, L_M, &app.mem_txt, color(theme::AUX), lay.lab2, y, lay.line_h);
    }
}

/// 任务栏在顶部/底部：2×2 四宫格，左列 ↓/↑，右列 C/M。
unsafe fn render_horizontal(app: &App) {
    let lay = app.lay;
    let col2x = lay.col2x();
    let col2 = app.buf_w - col2x - lay.pad;

    draw_cell(app, L_DOWN, color(theme::DOWN), lay.pad, lay.vpad, lay.lab1, lay.line_h);
    draw_cell(
        app,
        &app.down_txt,
        color(theme::DOWN),
        lay.pad + lay.lab1,
        lay.vpad,
        lay.col1 - lay.lab1,
        lay.line_h,
    );
    draw_cell(app, L_UP, color(theme::UP), lay.pad, lay.vpad + lay.line_h, lay.lab1, lay.line_h);
    draw_cell(
        app,
        &app.up_txt,
        color(theme::UP),
        lay.pad + lay.lab1,
        lay.vpad + lay.line_h,
        lay.col1 - lay.lab1,
        lay.line_h,
    );
    if app.cfg.show_cpu {
        draw_cell(app, L_C, color(theme::AUX), col2x, lay.vpad, lay.lab2, lay.line_h);
        draw_cell(
            app,
            &app.cpu_txt,
            color(theme::AUX),
            col2x + lay.lab2,
            lay.vpad,
            col2 - lay.lab2,
            lay.line_h,
        );
        draw_cell(app, L_M, color(theme::AUX), col2x, lay.vpad + lay.line_h, lay.lab2, lay.line_h);
        draw_cell(
            app,
            &app.mem_txt,
            color(theme::AUX),
            col2x + lay.lab2,
            lay.vpad + lay.line_h,
            col2 - lay.lab2,
            lay.line_h,
        );
    }
}

pub unsafe fn render(app: &App) {
    if app.dst_dc.is_null()
        || app.dst_bits.is_null()
        || app.mask_dc.is_null()
        || app.mask_bits.is_null()
    {
        return;
    }
    let n = (app.buf_w * app.buf_h) as usize;

    // 一次 32 位填充：RGB=0、alpha=1。
    // alpha=1 的底色肉眼完全看不出来，但分层窗口的命中测试只对 alpha==0 放行，
    // 所以这一层"近乎透明"的底让整块小窗都能被点中，而不是只有笔画上能点。
    let pixels = std::slice::from_raw_parts_mut(app.dst_bits as *mut u32, n);
    pixels.fill(0x0100_0000);

    if app.lay.vertical {
        render_vertical(app);
    } else {
        render_horizontal(app);
    }

    let pt_src = POINT { x: 0, y: 0 };
    let sz = SIZE {
        cx: app.buf_w,
        cy: app.buf_h,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // pptDst 传 NULL = 保持窗口当前位置，只换内容
    UpdateLayeredWindow(
        app.hwnd,
        null_mut(),
        std::ptr::null(),
        &sz,
        app.dst_dc,
        &pt_src,
        0,
        &blend,
        ULW_ALPHA,
    );
}

/// 分层窗口的内容由 UpdateLayeredWindow 维护，这里只需要结束绘制。
pub unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    BeginPaint(hwnd, &mut ps);
    EndPaint(hwnd, &ps);
}
