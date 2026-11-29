// 窗口、托盘、菜单、绘制。全部在 UI 线程上，单线程，无异步运行时。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetSystemTimes};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::{app, net, procs, wide, App};

const CLASS_NAME: &str = "FennecWnd";
const TIMER_ID: usize = 1;

const ID_PAUSE: usize = 1001;
const ID_RESET: usize = 1002;
const ID_AUTOSTART: usize = 1003;
const ID_SNAP: usize = 1004;
const ID_CPU: usize = 1005;
const ID_EXIT: usize = 1006;
const ID_FONT_BASE: usize = 1100;
const ID_OPAC_BASE: usize = 1200;
const ID_NIC_BASE: usize = 1300;

const FONT_CHOICES: [i32; 5] = [10, 12, 13, 15, 17];
const OPAC_CHOICES: [u8; 5] = [255, 235, 200, 160, 120];

const BG: (u8, u8, u8) = (24, 24, 27);
const C_DOWN: (u8, u8, u8) = (126, 214, 140);
const C_UP: (u8, u8, u8) = (240, 176, 88);
const C_AUX: (u8, u8, u8) = (150, 150, 158);

fn color(c: (u8, u8, u8)) -> COLORREF {
    (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16)
}

fn scale(app: &App, v: i32) -> i32 {
    (v * app.dpi as i32) / 96
}

// ---------------------------------------------------------------- 启动

pub fn run() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // 单实例
        let mtx_name = wide("Fennec.SingleInstance");
        let _mtx = CreateMutexW(null_mut(), TRUE, mtx_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        let hinst = GetModuleHandleW(null_mut());

        let cls = wide(CLASS_NAME);
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(crate::wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
        };
        if RegisterClassW(&wc) == 0 {
            return;
        }

        let title = wide("Fennec");
        let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex_style,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            -32000,
            -32000,
            10,
            10,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        let mut cfg = crate::config::Config::load();
        cfg.autostart = autostart_enabled();
        let dpi = GetDpiForSystem();
        let boxed = Box::new(App {
            hwnd,
            font_px: cfg.font_px,
            cfg,
            sampler: net::Sampler::new(),
            totals: (0, 0),
            down_bps: 0.0,
            up_bps: 0.0,
            down_w: wide("↓ 0 B/s"),
            up_w: wide("↑ 0 B/s"),
            cpu_w: Vec::new(),
            mem_w: Vec::new(),
            grid_col1: 0,
            paused: false,
            dpi,
            pressed: false,
            dragging: false,
            press_x: 0,
            press_y: 0,
            font: null_mut(),
            dst_dc: null_mut(),
            dst_bmp: null_mut(),
            dst_old: null_mut(),
            dst_bits: null_mut(),
            mask_dc: null_mut(),
            mask_bmp: null_mut(),
            mask_old: null_mut(),
            mask_bits: null_mut(),
            buf_w: 0,
            buf_h: 0,
            cpu_prev: (0, 0, 0),
            cpu_pct: 0.0,
            mem_pct: 0.0,
        });
        crate::APP = Box::into_raw(boxed);

        let app = crate::app();
        let px = app.font_px;
        set_font(app, px);

        // 首次布局：先按内容算尺寸，再按配置定位
        layout(app);
        render(app);

        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_ID, 1000, None);
        on_timer();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // 退出清理
        KillTimer(hwnd, TIMER_ID);
        let app = crate::app();
        free_dibs(app);
        if !app.font.is_null() {
            DeleteObject(app.font as _);
        }
        app.cfg.save();
    }
}

// ---------------------------------------------------------------- 字体

unsafe fn set_font(app: &mut App, px: i32) {
    if !app.font.is_null() {
        DeleteObject(app.font as _);
    }
    let face = wide("Segoe UI");
    let phys_px = scale(app, px);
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

// ---------------------------------------------------------------- 布局

pub fn layout(app: &mut App) {
    unsafe {
        let screen = GetDC(null_mut());
        SelectObject(screen, app.font as _);

        // 列宽由"最宽的可能出现的内容"决定，跟当前数值无关 —— 所以永远不会跳动
        let m = |s: &str| -> i32 {
            let t = wide(s);
            let mut sz: SIZE = std::mem::zeroed();
            GetTextExtentPoint32W(screen, t.as_ptr(), (t.len() - 1) as i32, &mut sz);
            sz.cx
        };
        let col1 = m("↓ 888.8 MB/s").max(m("↑ 888.8 MB/s"));
        let col2 = if app.cfg.show_cpu {
            m("C 100%").max(m("M 100%"))
        } else {
            0
        };

        let pad = scale(app, 8);
        let gap = scale(app, 10);
        let line_h = scale(app, app.font_px) + scale(app, 3);
        let vpad = scale(app, 3);

        let mut w = pad * 2 + col1;
        if app.cfg.show_cpu {
            w += gap + col2;
        }
        let h = line_h * 2 + vpad * 2;
        app.grid_col1 = col1;

        let (x, y) = if app.cfg.snap || app.cfg.x < -30000 {
            snap_pos(app, w, h)
        } else {
            (app.cfg.x, app.cfg.y)
        };

        let size_changed = app.buf_w != w || app.buf_h != h;
        if size_changed {
            free_dibs(app);
            app.dst_bmp = make_dib(w, h, &mut app.dst_bits);
            app.dst_dc = CreateCompatibleDC(screen);
            app.dst_old = SelectObject(app.dst_dc, app.dst_bmp as _);

            app.mask_bmp = make_dib(w, h, &mut app.mask_bits);
            app.mask_dc = CreateCompatibleDC(screen);
            app.mask_old = SelectObject(app.mask_dc, app.mask_bmp as _);

            app.buf_w = w;
            app.buf_h = h;
        }

        SetWindowPos(
            app.hwnd,
            HWND_TOPMOST,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        ReleaseDC(null_mut(), screen);
    }
}

/// 计算吸附到任务栏托盘区时的位置
unsafe fn snap_pos(app: &App, w: i32, h: i32) -> (i32, i32) {
    let tb_cls = wide("Shell_TrayWnd");
    let tb = FindWindowW(tb_cls.as_ptr(), std::ptr::null());
    if tb.is_null() {
        return fallback_pos(app, w, h);
    }
    if IsWindowVisible(tb) == 0 {
        return fallback_pos(app, w, h);
    }
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(tb, &mut r);
    if r.right - r.left < 40 || r.bottom - r.top < 20 {
        return fallback_pos(app, w, h);
    }

    let notify_cls = wide("TrayNotifyWnd");
    let notify = FindWindowExW(tb, null_mut(), notify_cls.as_ptr(), std::ptr::null());
    let mut nr = r;
    if !notify.is_null() {
        GetWindowRect(notify, &mut nr);
        if nr.left <= r.left || nr.left >= r.right {
            nr = r;
        }
    }

    let horizontal = (r.right - r.left) > (r.bottom - r.top);
    if horizontal {
        let x = nr.left - w - scale(app, 8);
        let y = r.top + (r.bottom - r.top - h) / 2;
        (x.max(r.left + 4), y)
    } else {
        let x = r.left + (r.right - r.left - w) / 2;
        let y = nr.top - h - scale(app, 6);
        (x, y.max(r.top + 4))
    }
}

unsafe fn fallback_pos(app: &App, w: i32, h: i32) -> (i32, i32) {
    let mut wa: RECT = std::mem::zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut c_void, 0);
    (
        wa.right - w - scale(app, 8),
        wa.bottom - h - scale(app, 8),
    )
}

// ---------------------------------------------------------------- 绘制

/// 造一块 32bpp 自上而下的 DIB，返回位图指针，像素地址写回 bits
unsafe fn make_dib(w: i32, h: i32, bits: &mut *mut u8) -> HBITMAP {
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // 自上而下
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut p: *mut c_void = null_mut();
    let bmp = CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut p, null_mut(), 0);
    *bits = p as *mut u8;
    bmp
}

unsafe fn free_dibs(app: &mut App) {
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

/// 把一块文字画进 ARGB 缓冲：先用白字黑底生成灰度蒙版，再按蒙版把颜色预乘进 dst。
/// 这样背景 alpha 恒为 0，只有字是不透明的，没有任何底色。
unsafe fn draw_cell(
    app: &App,
    text: &[u16],
    col: COLORREF,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    if text.len() <= 1 || app.mask_dc.is_null() || app.dst_dc.is_null() {
        return;
    }
    let n = (app.buf_w * app.buf_h) as usize;
    std::ptr::write_bytes(app.mask_bits, 0, n * 4);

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

    let x0 = x.max(0) as usize;
    let y0 = y.max(0) as usize;
    let x1 = ((x + w).min(app.buf_w)) as usize;
    let y1 = ((y + h).min(app.buf_h)) as usize;
    let stride = app.buf_w as usize;

    for yy in y0..y1 {
        for xx in x0..x1 {
            let i = (yy * stride + xx) * 4;
            let a = *app.mask_bits.add(i) as u32; // 灰度=蒙版（B 通道即可，白字是等值）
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

pub fn render(app: &App) {
    unsafe {
        if app.dst_dc.is_null() {
            return;
        }
        let n = (app.buf_w * app.buf_h) as usize;
        std::ptr::write_bytes(app.dst_bits, 0, n * 4);
        // alpha=1 的底色：肉眼完全看不出来，但分层窗口的命中测试只对 alpha==0 放行，
        // 所以这一层"近乎透明"的底让整块小窗都能被点中，而不是只有笔画上能点。
        for i in 0..n {
            *app.dst_bits.add(i * 4 + 3) = 1;
        }

        // 四宫格：左列 ↓/↑，右列 C/M。所有坐标和尺寸都是常量，不随数值变化。
        let pad = scale(app, 8);
        let gap = scale(app, 10);
        let line_h = scale(app, app.font_px) + scale(app, 3);
        let vpad = scale(app, 3);
        let col1 = app.grid_col1;
        let col2x = pad + col1 + gap;
        let col2 = app.buf_w - col2x - pad;

        draw_cell(app, &app.down_w, color(C_DOWN), pad, vpad, col1, line_h);
        draw_cell(app, &app.up_w, color(C_UP), pad, vpad + line_h, col1, line_h);
        if app.cfg.show_cpu {
            draw_cell(app, &app.cpu_w, color(C_AUX), col2x, vpad, col2, line_h);
            draw_cell(
                app,
                &app.mem_w,
                color(C_AUX),
                col2x,
                vpad + line_h,
                col2,
                line_h,
            );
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
}

pub fn paint(hwnd: HWND) {
    // 分层窗口的内容由 UpdateLayeredWindow 维护，这里只需要结束绘制
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        BeginPaint(hwnd, &mut ps);
        EndPaint(hwnd, &ps);
    }
}

// ---------------------------------------------------------------- 定时

pub fn on_timer() {
    let app = app();
    let mut changed = false;

    if !app.paused {
        let (d, u) = app.sampler.sample(&app.cfg.ifaces, &mut app.totals);
        app.down_bps = d;
        app.up_bps = u;
        changed |= refresh_text(app);
    }

    if app.cfg.show_cpu {
        sample_aux(app);
        changed |= refresh_text(app);
    }

    if changed {
        // 尺寸是固定的，只需要重画，不需要重新布局
        render(app);
    }

    keep_on_top(app);

    if app.cfg.snap {
        follow_taskbar(app);
    }
}

fn refresh_text(app: &mut App) -> bool {
    let mut changed = false;

    let d = wide(&format!("↓ {}", net::fmt_rate(app.down_bps)));
    let u = wide(&format!("↑ {}", net::fmt_rate(app.up_bps)));
    if d != app.down_w {
        app.down_w = d;
        changed = true;
    }
    if u != app.up_w {
        app.up_w = u;
        changed = true;
    }

    if app.cfg.show_cpu {
        let c = wide(&format!("C {:.0}%", app.cpu_pct));
        if c != app.cpu_w {
            app.cpu_w = c;
            changed = true;
        }
        let m = wide(&format!("M {:.0}%", app.mem_pct));
        if m != app.mem_w {
            app.mem_w = m;
            changed = true;
        }
    } else if !app.cpu_w.is_empty() {
        app.cpu_w.clear();
        app.mem_w.clear();
        changed = true;
    }

    changed
}

fn sample_aux(app: &mut App) {
    unsafe {
        let mut idle: FILETIME = std::mem::zeroed();
        let mut kern: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        if GetSystemTimes(&mut idle, &mut kern, &mut user) != 0 {
            let f = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
            let cur = (f(idle), f(kern), f(user));
            let (pi, pk, pu) = app.cpu_prev;
            if pk != 0 {
                let d_idle = cur.0.saturating_sub(pi);
                let d_total = (cur.1.saturating_sub(pk)) + (cur.2.saturating_sub(pu));
                if d_total > 0 {
                    app.cpu_pct = 100.0 * (1.0 - d_idle as f64 / d_total as f64);
                }
            }
            app.cpu_prev = cur;
        }

        let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
        ms.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut ms) != 0 && ms.ullTotalPhys > 0 {
            app.mem_pct = 100.0 * (ms.ullTotalPhys - ms.ullAvailPhys) as f64
                / ms.ullTotalPhys as f64;
        }
    }
}

/// 任务栏本身也是 topmost，点它一下就会把自己提到最上面，把我们的小窗压到下面。
/// 每个 tick 检查一次 Z 序：只要任务栏跑到了我们上面，就重新提回顶层。
fn keep_on_top(app: &App) {
    unsafe {
        let tb_cls = wide("Shell_TrayWnd");
        let tb = FindWindowW(tb_cls.as_ptr(), std::ptr::null());
        if tb.is_null() || tb == app.hwnd {
            return;
        }
        let mut h = GetWindow(app.hwnd, GW_HWNDPREV);
        while !h.is_null() {
            if h == tb {
                SetWindowPos(
                    app.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
                return;
            }
            h = GetWindow(h, GW_HWNDPREV);
        }
    }
}

fn follow_taskbar(app: &mut App) {
    unsafe {
        let (x, y) = snap_pos(app, app.buf_w, app.buf_h);
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(app.hwnd, &mut r);
        if r.left != x || r.top != y {
            SetWindowPos(
                app.hwnd,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn on_moved() {
    unsafe {
        let app = app();
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(app.hwnd, &mut r);
        app.cfg.x = r.left;
        app.cfg.y = r.top;
        app.cfg.snap = false;
        app.cfg.save();
    }
}

pub fn on_dpi_changed() {
    let app = app();
    unsafe {
        app.dpi = GetDpiForWindow(app.hwnd).max(96);
        let px = app.font_px;
        set_font(app, px);
    }
    relayout_and_redraw();
}

pub fn relayout_and_redraw() {
    let app = app();
    layout(app);
    render(app);
    unsafe {
        InvalidateRect(app.hwnd, std::ptr::null(), 0);
    }
}

// ---------------------------------------------------------------- 左键：点击 vs 拖动

pub fn on_press(hwnd: HWND, x: i32, y: i32) {
    let app = app();
    app.pressed = true;
    app.dragging = false;
    app.press_x = x;
    app.press_y = y;
    unsafe {
        SetCapture(hwnd);
    }
}

pub fn on_drag_check(hwnd: HWND, x: i32, y: i32) {
    let app = app();
    if !app.pressed || app.dragging {
        return;
    }
    if (x - app.press_x).abs() > 4 || (y - app.press_y).abs() > 4 {
        app.dragging = true;
        unsafe {
            ReleaseCapture();
            // 交给系统做窗口拖动
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
        }
    }
}

pub fn on_release(x: i32, y: i32) {
    let app = app();
    if !app.pressed {
        return;
    }
    app.pressed = false;
    unsafe {
        ReleaseCapture();
    }
    if !app.dragging {
        on_click(x, y);
    }
    app.dragging = false;
}

/// 点左列（网速）→ 进程 + I/O，按此刻较高的那个方向排序
/// 点右列（C/M）→ 进程 + CPU/内存，按此刻较高的那个指标排序
fn on_click(x: i32, y: i32) {
    let app = app();
    let pad = scale(app, 8);
    let gap = scale(app, 10);
    let col2x = pad + app.grid_col1 + gap;

    // 点四宫格的哪一格，就用哪个指标作为默认排序
    let top = y < app.buf_h / 2;
    let key = if app.cfg.show_cpu && x >= col2x {
        if top {
            procs::SortKey::Cpu
        } else {
            procs::SortKey::Mem
        }
    } else if top {
        procs::SortKey::Down
    } else {
        procs::SortKey::Up
    };
    procs::open(key);
}

pub fn reset_totals() {
    let app = app();
    app.totals = (0, 0);
    refresh_text(app);
}

// ---------------------------------------------------------------- 菜单

pub fn show_menu() {
    unsafe {
        let app = app();
        SetForegroundWindow(app.hwnd);

        let menu = CreatePopupMenu();
        AppendMenuW(
            menu,
            MF_STRING,
            ID_PAUSE,
            wide(if app.paused { "继续统计" } else { "暂停统计" }).as_ptr(),
        );
        AppendMenuW(menu, MF_STRING, ID_RESET, wide("重置累计").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

        // 字号
        let font_menu = CreatePopupMenu();
        for (i, px) in FONT_CHOICES.iter().enumerate() {
            let mut flags = MF_STRING;
            if *px == app.font_px {
                flags |= MF_CHECKED;
            }
            AppendMenuW(
                font_menu,
                flags,
                ID_FONT_BASE + i,
                wide(&format!("{} px", px)).as_ptr(),
            );
        }
        AppendMenuW(menu, MF_POPUP, font_menu as usize, wide("字号").as_ptr());

        let mut cpu_flags = MF_STRING;
        if app.cfg.show_cpu {
            cpu_flags |= MF_CHECKED;
        }
        AppendMenuW(menu, cpu_flags, ID_CPU, wide("显示 C / M").as_ptr());

        let mut snap_flags = MF_STRING;
        if app.cfg.snap {
            snap_flags |= MF_CHECKED;
        }
        AppendMenuW(menu, snap_flags, ID_SNAP, wide("吸附任务栏").as_ptr());

        // 统计网卡
        let adapters = net::list_adapters();
        let nic_menu = CreatePopupMenu();
        let all_selected = app.cfg.ifaces.is_empty();
        for (i, (luid, name)) in adapters.iter().enumerate() {
            let selected = all_selected || app.cfg.ifaces.contains(luid);
            let mut flags = MF_STRING;
            if selected {
                flags |= MF_CHECKED;
            }
            AppendMenuW(
                nic_menu,
                flags,
                ID_NIC_BASE + i,
                wide(name).as_ptr(),
            );
        }
        if adapters.is_empty() {
            AppendMenuW(nic_menu, MF_STRING | MF_GRAYED, 0, wide("(无活动网卡)").as_ptr());
        }
        AppendMenuW(menu, MF_POPUP, nic_menu as usize, wide("统计网卡").as_ptr());

        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

        let mut auto_flags = MF_STRING;
        if app.cfg.autostart {
            auto_flags |= MF_CHECKED;
        }
        AppendMenuW(menu, auto_flags, ID_AUTOSTART, wide("开机自启").as_ptr());

        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, ID_EXIT, wide("退出").as_ptr());

        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);

        // 关键：WS_EX_NOACTIVATE 的窗口无法被激活，菜单就不会在点别处时自动收起。
        // 弹菜单前临时去掉这个样式并激活自己，弹完再恢复。
        let ex = GetWindowLongW(app.hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongW(app.hwnd, GWL_EXSTYLE, (ex & !WS_EX_NOACTIVATE) as i32);
        SetForegroundWindow(app.hwnd);

        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            app.hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(app.hwnd, WM_NULL, 0, 0);
        SetWindowLongW(app.hwnd, GWL_EXSTYLE, ex as i32);

        if cmd != 0 {
            handle_cmd(cmd as usize, &adapters);
        }
    }
}

unsafe fn handle_cmd(cmd: usize, adapters: &[(u64, String)]) {
    let app = app();

    match cmd {
        ID_PAUSE => app.paused = !app.paused,
        ID_RESET => reset_totals(),
        ID_AUTOSTART => {
            app.cfg.autostart = !app.cfg.autostart;
            set_autostart(app.cfg.autostart);
            app.cfg.save();
        }
        ID_SNAP => {
            app.cfg.snap = !app.cfg.snap;
            app.cfg.save();
            layout(app);
            render(app);
        }
        ID_CPU => {
            app.cfg.show_cpu = !app.cfg.show_cpu;
            app.cfg.save();
            refresh_text(app);
            layout(app);
            render(app);
        }
        ID_EXIT => {
            DestroyWindow(app.hwnd);
            return;
        }
        _ => {
            let i = cmd;
            if i >= ID_FONT_BASE && i < ID_FONT_BASE + FONT_CHOICES.len() {
                set_font(app, FONT_CHOICES[i - ID_FONT_BASE]);
                app.cfg.font_px = app.font_px;
                app.cfg.save();
                layout(app);
                render(app);
            } else if i >= ID_NIC_BASE && i < ID_NIC_BASE + adapters.len() {
                let luid = adapters[i - ID_NIC_BASE].0;
                if app.cfg.ifaces.is_empty() {
                    // 从“全选”切到逐项选择
                    app.cfg.ifaces = adapters.iter().map(|a| a.0).collect();
                }
                if let Some(pos) = app.cfg.ifaces.iter().position(|x| *x == luid) {
                    app.cfg.ifaces.remove(pos);
                } else {
                    app.cfg.ifaces.push(luid);
                }
                if app.cfg.ifaces.len() == adapters.len() {
                    app.cfg.ifaces.clear();
                }
                app.cfg.save();
            }
        }
    }
}

// ---------------------------------------------------------------- 开机自启

/// 查注册表里是否真的注册了自启（以注册表为准，不信配置文件）
unsafe fn autostart_enabled() -> bool {
    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let mut hkey: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
        return false;
    }
    let name = wide("Fennec");
    let mut ty: u32 = 0;
    let mut cb: u32 = 0;
    let r = RegQueryValueExW(
        hkey,
        name.as_ptr(),
        std::ptr::null_mut(),
        &mut ty,
        std::ptr::null_mut(),
        &mut cb,
    );
    RegCloseKey(hkey);
    r == 0
}

fn set_autostart(enable: bool) {
    unsafe {
        let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            &mut hkey,
        ) != 0
        {
            return;
        }
        let name = wide("Fennec");
        if enable {
            let exe = std::env::current_exe().unwrap_or_default();
            let cmd = format!("\"{}\" --autostart", exe.display());
            let v = wide(&cmd);
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                v.as_ptr() as *const u8,
                (v.len() * 2) as u32,
            );
        } else {
            RegDeleteValueW(hkey, name.as_ptr());
        }
        RegCloseKey(hkey);
    }
}
