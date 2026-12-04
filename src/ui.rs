// 窗口、托盘、菜单、绘制。全部在 UI 线程上，单线程，无异步运行时。

use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetSystemTimes};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::{app, net, procs, update, wide, App};

const CLASS_NAME: &str = "FennecWnd";
pub const TIMER_ID: usize = 1; // 采样：1 秒
pub const TIMER_FAST_ID: usize = 2; // 位置跟随 / 全屏遮挡检查：250 毫秒
const FAST_TICK_MS: u32 = 250;

/// 前台窗口切换钩子。用来在任务栏被点击时立刻把小窗提回任务栏上面。
static mut WIN_EVENT_HOOK: HWINEVENTHOOK = std::ptr::null_mut();

const ID_AUTOSTART: usize = 1003;
const ID_CPU: usize = 1005;
const ID_EXIT: usize = 1006;
const ID_UPDATE: usize = 1007;
const ID_FONT_BASE: usize = 1100;
const ID_NIC_BASE: usize = 1300;

const FONT_CHOICES: [i32; 5] = [10, 12, 13, 15, 17];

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

        // 单实例。末尾的 .v2 是故意的：旧安装器的 unins000.dat 会保留
        // AppMutex=Fennec.SingleInstance，升级后卸载器仍会检查旧名字；
        // 改用新名字让旧检查失效，卸载自动结束交给 [UninstallRun] taskkill。
        let mtx_name = wide("Fennec.SingleInstance.v2");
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
            down_bps: 0.0,
            up_bps: 0.0,
            down_txt: wide("0 B/s"),
            up_txt: wide("0 B/s"),
            cpu_txt: wide("0%"),
            mem_txt: wide("0%"),
            col1: 0,
            lab1: 0,
            lab2: 0,
            visible: false,
            vertical: false,
            dpi,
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

        // 按内容算尺寸（含横排/竖排模式），再贴到任务栏托盘区
        layout(app);
        refresh_text(app);
        render(app);
        if show_above_taskbar(app) {
            app.visible = true;
        }

        SetTimer(hwnd, TIMER_ID, 1000, None);
        SetTimer(hwnd, TIMER_FAST_ID, FAST_TICK_MS, None);
        on_timer();
        on_fast_timer();

        // 每次启动检查一次更新（后台线程，3 秒后开始，不阻塞界面）
        update::start_startup_check(hwnd);

        // 监听前台切换：点任务栏时它会被抬到 topmost 最上层，这里立刻把小窗提回去，
        // 不用等下一次 250ms 的 Z 序检查。
        WIN_EVENT_HOOK = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // 退出清理
        if !WIN_EVENT_HOOK.is_null() {
            UnhookWinEvent(WIN_EVENT_HOOK);
            WIN_EVENT_HOOK = std::ptr::null_mut();
        }
        KillTimer(hwnd, TIMER_ID);
        KillTimer(hwnd, TIMER_FAST_ID);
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
        // 任务栏在左/右侧时改成单列紧凑布局；找不到任务栏就沿用上一次的方向。
        if let Some(info) = taskbar_info() {
            app.vertical = info.vertical;
        }

        let screen = GetDC(null_mut());
        SelectObject(screen, app.font as _);

        // 列宽由"最宽的可能出现的内容"决定，跟当前数值无关 —— 所以永远不会跳动。
        // 标签（↓ / ↑ / C / M）和数值分成两格：标签左对齐、数值左对齐，
        // 这样 C / M 上下对齐，百分比的首位数字也上下对齐（比例字体下 M 比 C 宽，合并成
        // 一个字符串时后面的数字就会错位）。
        let m = |s: &str| -> i32 {
            let t = wide(s);
            let mut sz: SIZE = std::mem::zeroed();
            GetTextExtentPoint32W(screen, t.as_ptr(), (t.len() - 1) as i32, &mut sz);
            sz.cx
        };

        let line_h = scale(app, app.font_px) + scale(app, 3);

        let (w, h, col1, lab1, lab2) = if app.vertical {
            // 竖排单列：上、下、C、M，数值不带箭头/小数/`/s`，整行居中。
            let pad = scale(app, 4);
            let vpad = scale(app, 2);
            let rate_w = m("999 MB");
            let lab2 = m("C").max(m("M")) + m(" ");
            let col = rate_w.max(lab2 + m("100%"));
            let rows = if app.cfg.show_cpu { 4 } else { 2 };
            (pad * 2 + col, line_h * rows + vpad * 2, col, 0, lab2)
        } else {
            let pad = scale(app, 8);
            let gap = scale(app, 10);
            let vpad = scale(app, 3);
            let sp = m(" ");
            let lab1 = m("↓").max(m("↑")) + sp;
            let col1 = lab1 + m("888.8 MB/s");
            let lab2 = m("C").max(m("M")) + sp;
            let col2 = lab2 + m("100%");
            let mut w = pad * 2 + col1;
            if app.cfg.show_cpu {
                w += gap + col2;
            }
            (w, line_h * 2 + vpad * 2, col1, lab1, lab2)
        };

        app.col1 = col1;
        app.lab1 = lab1;
        app.lab2 = lab2;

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
        ReleaseDC(null_mut(), screen);
    }
}

// ---------------------------------------------------------------- 任务栏探测

#[derive(Clone, Copy)]
struct TaskbarInfo {
    tb: RECT,
    tray: RECT,
    /// 任务栏在屏幕左侧或右侧
    vertical: bool,
    /// 任务按钮是否居中排列（Win11 默认）
    centered: bool,
}

unsafe fn child_rect(parent: HWND, class: &str) -> Option<RECT> {
    let cls = wide(class);
    let h = FindWindowExW(parent, null_mut(), cls.as_ptr(), std::ptr::null());
    if h.is_null() {
        return None;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(h, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top {
        return None;
    }
    Some(r)
}

/// 任务按钮区域（MSTaskSwWClass）。Win11 上它是 Shell_TrayWnd 的直接子窗口，
/// 部分版本包在 ReBarWindow32 里，两种都试一下。
unsafe fn task_list_rect(tb: HWND) -> Option<RECT> {
    if let Some(r) = child_rect(tb, "MSTaskSwWClass") {
        return Some(r);
    }
    let rebar_cls = wide("ReBarWindow32");
    let rebar = FindWindowExW(tb, null_mut(), rebar_cls.as_ptr(), std::ptr::null());
    if rebar.is_null() {
        None
    } else {
        child_rect(rebar, "MSTaskSwWClass")
    }
}

/// 读注册表里的任务栏图标对齐设置：1=居中，0=居左。
/// 老系统没有这个值（任务栏只能居左），返回 None 交给几何位置推断。
unsafe fn taskbar_al_centered() -> Option<bool> {
    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
    let mut hkey: HKEY = null_mut();
    if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
        return None;
    }
    let name = wide("TaskbarAl");
    let mut ty: u32 = 0;
    let mut cb: u32 = 4;
    let mut val: u32 = 0;
    let r = RegQueryValueExW(
        hkey,
        name.as_ptr(),
        std::ptr::null_mut(),
        &mut ty,
        &mut val as *mut u32 as *mut u8,
        &mut cb,
    );
    RegCloseKey(hkey);
    if r == 0 && ty == REG_DWORD && cb >= 4 {
        Some(val != 0)
    } else {
        None
    }
}

unsafe fn taskbar_info() -> Option<TaskbarInfo> {
    let tb_cls = wide("Shell_TrayWnd");
    let tb = FindWindowW(tb_cls.as_ptr(), std::ptr::null());
    if tb.is_null() || IsWindowVisible(tb) == 0 {
        return None;
    }
    let mut tr: RECT = std::mem::zeroed();
    GetWindowRect(tb, &mut tr);
    if tr.right - tr.left < 40 || tr.bottom - tr.top < 20 {
        return None;
    }

    let notify_cls = wide("TrayNotifyWnd");
    let notify = FindWindowExW(tb, null_mut(), notify_cls.as_ptr(), std::ptr::null());
    if notify.is_null() {
        return None;
    }
    let mut nr: RECT = std::mem::zeroed();
    GetWindowRect(notify, &mut nr);
    if nr.right - nr.left < 8 || nr.bottom - nr.top < 8 {
        return None;
    }

    let vertical = (tr.bottom - tr.top) > (tr.right - tr.left);
    let centered = if vertical {
        false
    } else {
        match taskbar_al_centered() {
            Some(v) => v,
            None => {
                // 没有注册表设置（Win10）时看开始按钮离左边有多远：
                // Win10 图标只能居左，开始按钮贴着左边；Win11 早期版本居中，会留出大片空白。
                let start = child_rect(tb, "Start");
                let tasklist = task_list_rect(tb);
                match start {
                    Some(r) => r.left - tr.left > (tr.bottom - tr.top) * 3 / 2,
                    None => match tasklist {
                        Some(r) => r.left - tr.left > (tr.bottom - tr.top) * 3 / 2,
                        None => false,
                    },
                }
            }
        }
    };

    Some(TaskbarInfo {
        tb: tr,
        tray: nr,
        vertical,
        centered,
    })
}

/// 按任务栏给窗口定位。
/// - 横向任务栏：图标居左 → 贴在托盘左侧（原策略）；图标居中 → 停在任务栏最左侧。
/// - 竖排任务栏：窗口排成一列，贴着托盘上方。
fn place(info: &TaskbarInfo, buf_w: i32, buf_h: i32, dpi: u32) -> (i32, i32) {
    let s = |v: i32| (v * dpi as i32) / 96;
    let tw = info.tb.right - info.tb.left;
    let th = info.tb.bottom - info.tb.top;

    if info.vertical {
        let x = info.tb.left + (tw - buf_w) / 2;
        let tray_is_low = info.tray.top + info.tray.bottom >= info.tb.top + info.tb.bottom;
        let y = if tray_is_low {
            (info.tray.top - buf_h).max(info.tb.top)
        } else {
            info.tray.bottom.min(info.tb.bottom - buf_h)
        };
        return (x, y);
    }

    let y = info.tb.top + (th - buf_h) / 2;
    if info.centered {
        // 图标居中时按钮组整体在中间，小窗直接停在任务栏最左侧
        return (info.tb.left + s(4), y);
    }

    let x = (info.tray.left - buf_w).max(info.tb.left);
    (x, y)
}

unsafe fn taskbar_pos(app: &App) -> Option<(i32, i32)> {
    let info = taskbar_info()?;
    Some(place(&info, app.buf_w, app.buf_h, app.dpi))
}

/// 只有在位置/尺寸真的变了才调用 SetWindowPos。
unsafe fn sync_position(app: &App) -> bool {
    let Some((x, y)) = taskbar_pos(app) else {
        return false;
    };
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(app.hwnd, &mut r);
    if r.left != x
        || r.top != y
        || (r.right - r.left) != app.buf_w
        || (r.bottom - r.top) != app.buf_h
    {
        SetWindowPos(
            app.hwnd,
            HWND_TOPMOST,
            x,
            y,
            app.buf_w,
            app.buf_h,
            SWP_NOACTIVATE,
        );
    }
    true
}

unsafe fn show_above_taskbar(app: &App) -> bool {
    let Some((x, y)) = taskbar_pos(app) else {
        return false;
    };
    SetWindowPos(
        app.hwnd,
        HWND_TOPMOST,
        x,
        y,
        app.buf_w,
        app.buf_h,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    true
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
    let mut p: *mut std::ffi::c_void = null_mut();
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

unsafe fn measure_text(app: &App, text: &[u16]) -> i32 {
    if text.len() <= 1 || app.mask_dc.is_null() {
        return 0;
    }
    let mut sz: SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(
        app.mask_dc,
        text.as_ptr(),
        (text.len() - 1) as i32,
        &mut sz,
    );
    sz.cx
}

/// 整行水平居中
unsafe fn draw_centered(app: &App, text: &[u16], col: COLORREF, y: i32, h: i32) {
    let w = measure_text(app, text);
    if w <= 0 {
        return;
    }
    let x = (app.buf_w - w) / 2;
    draw_cell(app, text, col, x, y, w, h);
}

/// 「C 45%」这种标签+数值的行，整体水平居中；label_w 是标签列占位宽度
unsafe fn draw_labelled_row(
    app: &App,
    label: &[u16],
    value: &[u16],
    col: COLORREF,
    label_w: i32,
    y: i32,
    h: i32,
) {
    let lw = measure_text(app, label);
    let vw = measure_text(app, value);
    if lw <= 0 || vw <= 0 {
        return;
    }
    let x = (app.buf_w - (label_w + vw)) / 2;
    draw_cell(app, label, col, x, y, lw, h);
    draw_cell(app, value, col, x + label_w, y, vw, h);
}

/// 任务栏在左/右侧：四行单列，上、下、C、M。网速不带箭头，靠颜色区分。
unsafe fn render_vertical(app: &App) {
    let line_h = scale(app, app.font_px) + scale(app, 3);
    let vpad = scale(app, 2);
    SelectObject(app.mask_dc, app.font as _);

    let mut y = vpad;
    draw_centered(app, &app.up_txt, color(C_UP), y, line_h);
    y += line_h;
    draw_centered(app, &app.down_txt, color(C_DOWN), y, line_h);
    y += line_h;
    if app.cfg.show_cpu {
        let cpu_lab = wide("C");
        let mem_lab = wide("M");
        draw_labelled_row(
            app,
            &cpu_lab,
            &app.cpu_txt,
            color(C_AUX),
            app.lab2,
            y,
            line_h,
        );
        y += line_h;
        draw_labelled_row(
            app,
            &mem_lab,
            &app.mem_txt,
            color(C_AUX),
            app.lab2,
            y,
            line_h,
        );
    }
}

/// 任务栏在顶部/底部：2×2 四宫格，左列 ↓/↑，右列 C/M。
unsafe fn render_horizontal(app: &App) {
    let pad = scale(app, 8);
    let gap = scale(app, 10);
    let line_h = scale(app, app.font_px) + scale(app, 3);
    let vpad = scale(app, 3);
    let col1 = app.col1;
    let col2x = pad + col1 + gap;
    let col2 = app.buf_w - col2x - pad;
    let lab1 = app.lab1;
    let lab2 = app.lab2;

    let down_lab = wide("↓");
    let up_lab = wide("↑");
    let cpu_lab = wide("C");
    let mem_lab = wide("M");

    draw_cell(app, &down_lab, color(C_DOWN), pad, vpad, lab1, line_h);
    draw_cell(
        app,
        &app.down_txt,
        color(C_DOWN),
        pad + lab1,
        vpad,
        col1 - lab1,
        line_h,
    );
    draw_cell(app, &up_lab, color(C_UP), pad, vpad + line_h, lab1, line_h);
    draw_cell(
        app,
        &app.up_txt,
        color(C_UP),
        pad + lab1,
        vpad + line_h,
        col1 - lab1,
        line_h,
    );
    if app.cfg.show_cpu {
        draw_cell(app, &cpu_lab, color(C_AUX), col2x, vpad, lab2, line_h);
        draw_cell(
            app,
            &app.cpu_txt,
            color(C_AUX),
            col2x + lab2,
            vpad,
            col2 - lab2,
            line_h,
        );
        draw_cell(
            app,
            &mem_lab,
            color(C_AUX),
            col2x,
            vpad + line_h,
            lab2,
            line_h,
        );
        draw_cell(
            app,
            &app.mem_txt,
            color(C_AUX),
            col2x + lab2,
            vpad + line_h,
            col2 - lab2,
            line_h,
        );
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

        if app.vertical {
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
    let (d, u) = app.sampler.sample(&app.cfg.ifaces);
    app.down_bps = d;
    app.up_bps = u;
    let mut changed = refresh_text(app);

    if app.cfg.show_cpu {
        sample_aux(app);
        changed |= refresh_text(app);
    }

    if changed && app.visible {
        // 尺寸是固定的，只需要重画，不需要重新布局
        render(app);
    }
}

pub fn on_fast_timer() {
    let app = app();
    unsafe {
        // 全屏视频/全屏游戏盖住这块屏幕时藏起来：不能在任务栏之上压住全屏画面。
        if foreground_fullscreen(app.hwnd) {
            if app.visible {
                ShowWindow(app.hwnd, SW_HIDE);
                app.visible = false;
            }
            return;
        }

        // 任务栏方向改变（横排↔竖排）时窗口尺寸和内容格式都要重算
        let vertical = taskbar_info().map(|i| i.vertical);
        let mode_changed = matches!(vertical, Some(v) if v != app.vertical);

        if !app.visible {
            if mode_changed {
                layout(app);
                refresh_text(app);
            }
            render(app);
            if show_above_taskbar(app) {
                app.visible = true;
            }
            return;
        }

        if mode_changed {
            layout(app);
            refresh_text(app);
            render(app);
        }

        // 任务栏移动/分辨率变化时跟着走；任务栏暂时消失（explorer 重启）就先藏起来。
        if !sync_position(app) {
            ShowWindow(app.hwnd, SW_HIDE);
            app.visible = false;
            return;
        }

        keep_on_top(app);
    }
}

fn refresh_text(app: &mut App) -> bool {
    let mut changed = false;

    let fmt = if app.vertical {
        net::fmt_rate_compact
    } else {
        net::fmt_rate
    };
    let d = wide(&format!("{}", fmt(app.down_bps)));
    let u = wide(&format!("{}", fmt(app.up_bps)));
    if d != app.down_txt {
        app.down_txt = d;
        changed = true;
    }
    if u != app.up_txt {
        app.up_txt = u;
        changed = true;
    }

    if app.cfg.show_cpu {
        let c = wide(&format!("{:.0}%", app.cpu_pct));
        if c != app.cpu_txt {
            app.cpu_txt = c;
            changed = true;
        }
        let m = wide(&format!("{:.0}%", app.mem_pct));
        if m != app.mem_txt {
            app.mem_txt = m;
            changed = true;
        }
    } else if !app.cpu_txt.is_empty() {
        app.cpu_txt.clear();
        app.mem_txt.clear();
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
/// 每个快 tick 检查一次 Z 序：只要任务栏跑到了我们上面，就重新提回顶层。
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

/// 前台切换回调。点任务栏后 Windows 会把任务栏本身提到 topmost 最上层，小窗被压住，
/// 直到下一次 250ms 的 keep_on_top 才恢复，看起来就是闪一下。任务栏拿到前台时
/// 立刻把小窗提回去；切到其它窗口时顺手做一次普通检查。
unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND || crate::APP.is_null() || hwnd.is_null() {
        return;
    }
    let app = crate::app();
    if app.hwnd.is_null() || hwnd == app.hwnd {
        return;
    }

    let tb_cls = wide("Shell_TrayWnd");
    let tb = FindWindowW(tb_cls.as_ptr(), std::ptr::null());
    if !tb.is_null() && hwnd == tb {
        SetWindowPos(
            app.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    } else {
        keep_on_top(app);
    }
}

/// 前台窗口是否正以全屏方式覆盖小窗所在的那块屏幕（全屏视频、全屏游戏、任务视图等）。
/// 任务栏、桌面等 explorer 窗口和本进程自己的窗口不算。
unsafe fn foreground_fullscreen(hwnd: HWND) -> bool {
    let fg = GetForegroundWindow();
    if fg.is_null() || fg == hwnd || IsIconic(fg) != 0 {
        return false;
    }

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(fg, &mut pid);
    if pid == std::process::id() {
        return false;
    }
    match class_name(fg).as_str() {
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW" => return false,
        _ => {}
    }

    let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
    if mon != MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) {
        return false;
    }
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return false;
    }

    // 用窗口矩形（含不可见边框）判断是否盖满整块屏幕：最大化窗口的矩形止于工作区，
    // 不会盖住任务栏那一条，所以不会误判。
    let mut fr: RECT = std::mem::zeroed();
    if GetWindowRect(fg, &mut fr) == 0 {
        return false;
    }
    let m = mi.rcMonitor;
    fr.left <= m.left && fr.top <= m.top && fr.right >= m.right && fr.bottom >= m.bottom
}

unsafe fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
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
    if app.visible {
        render(app);
        unsafe {
            show_above_taskbar(app);
        }
    }
}

// ---------------------------------------------------------------- 左键点击

pub fn on_mouse_up(x: i32, y: i32) {
    let app = app();
    if x < 0 || y < 0 || x >= app.buf_w || y >= app.buf_h {
        return;
    }
    on_click(x, y);
}

/// 点左列（网速）→ 进程 + I/O，按此刻较高的那个方向排序
/// 点右列（C/M）→ 进程 + CPU/内存，按此刻较高的那个指标排序
fn on_click(x: i32, y: i32) {
    let app = app();

    if app.vertical {
        // 单列从上到下：上传、下载、C、M
        let line_h = scale(app, app.font_px) + scale(app, 3);
        let vpad = scale(app, 2);
        let rows = if app.cfg.show_cpu { 4 } else { 2 };
        let row = ((y - vpad).max(0) / line_h).min(rows - 1) as usize;
        let key = match row {
            0 => procs::SortKey::Up,
            1 => procs::SortKey::Down,
            2 => procs::SortKey::Cpu,
            _ => procs::SortKey::Mem,
        };
        procs::open(key);
        return;
    }

    let pad = scale(app, 8);
    let gap = scale(app, 10);
    let col2x = pad + app.col1 + gap;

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

// ---------------------------------------------------------------- 菜单

pub fn show_menu() {
    unsafe {
        let app = app();
        SetForegroundWindow(app.hwnd);

        let menu = CreatePopupMenu();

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
        AppendMenuW(
            menu,
            MF_STRING,
            ID_UPDATE,
            wide(&format!("检查更新（当前 v{}）…", update::VERSION)).as_ptr(),
        );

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
        ID_AUTOSTART => {
            app.cfg.autostart = !app.cfg.autostart;
            set_autostart(app.cfg.autostart);
            app.cfg.save();
        }
        ID_CPU => {
            app.cfg.show_cpu = !app.cfg.show_cpu;
            app.cfg.save();
            refresh_text(app);
            layout(app);
            render(app);
            if app.visible {
                show_above_taskbar(app);
            }
        }
        ID_EXIT => {
            DestroyWindow(app.hwnd);
            return;
        }
        ID_UPDATE => {
            update::start_check(app.hwnd, true);
        }
        _ => {
            let i = cmd;
            if i >= ID_FONT_BASE && i < ID_FONT_BASE + FONT_CHOICES.len() {
                set_font(app, FONT_CHOICES[i - ID_FONT_BASE]);
                app.cfg.font_px = app.font_px;
                app.cfg.save();
                layout(app);
                render(app);
                if app.visible {
                    show_above_taskbar(app);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    fn info(tb: RECT, tray: RECT, vertical: bool, centered: bool) -> TaskbarInfo {
        TaskbarInfo {
            tb,
            tray,
            vertical,
            centered,
        }
    }

    #[test]
    fn horizontal_left_aligned_sits_left_of_tray() {
        let i = info(
            rect(0, 752, 1280, 800),
            rect(844, 752, 1280, 800),
            false,
            false,
        );
        assert_eq!(place(&i, 150, 48, 96), (694, 752));
    }

    #[test]
    fn horizontal_centered_sits_at_far_left() {
        let i = info(
            rect(0, 752, 1280, 800),
            rect(844, 752, 1280, 800),
            false,
            true,
        );
        assert_eq!(place(&i, 150, 48, 96), (4, 752));
    }

    #[test]
    fn vertical_taskbar_column_sits_above_tray() {
        let i = info(
            rect(0, 0, 48, 800),
            rect(0, 700, 48, 800),
            true,
            false,
        );
        // 窗口宽 53 比任务栏 48 略宽，居中后两侧各有透明边距，文字仍然可见
        assert_eq!(place(&i, 53, 126, 96), (-2, 574));
    }

    #[test]
    fn vertical_taskbar_tray_at_top_puts_column_below() {
        let i = info(
            rect(0, 0, 48, 800),
            rect(0, 0, 48, 100),
            true,
            false,
        );
        assert_eq!(place(&i, 53, 126, 96), (-2, 100));
    }
}
