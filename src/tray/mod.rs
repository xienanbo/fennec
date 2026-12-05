//! 任务栏小窗：窗口生命周期、定时采样、点击与菜单入口。
//!
//! 单线程、无异步运行时。采样在 UI 线程上完成（GetIfTable2 / GetSystemTimes
//! 都是几十微秒级的系统调用），后台线程只负责更新检查与下载。

pub mod layout;
pub mod menu;
pub mod render;

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::app::{self, App};
use crate::config::Config;
use crate::metrics::net::Sampler as NetSampler;
use crate::metrics::rate::{fmt_rate, fmt_rate_compact};
use crate::metrics::system::SystemSampler;
use crate::platform::autostart;
use crate::platform::foreground;
use crate::platform::taskbar::{place, taskbar_info, TaskbarInfo};
use crate::processes;
use crate::util::text::{unpack_point, wide};
use crate::update;

const CLASS_NAME: &str = "FennecWnd";
const TIMER_ID: usize = 1; // 采样：1 秒
const TIMER_FAST_ID: usize = 2; // 位置跟随 / 全屏遮挡检查：250 毫秒
const FAST_TICK_MS: u32 = 250;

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
            lpfnWndProc: Some(wndproc),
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

        let mut cfg = Config::load();
        cfg.autostart = autostart::enabled();
        let dpi = GetDpiForSystem();

        app::init(App {
            hwnd,
            font_px: cfg.font_px,
            cfg,
            sampler: NetSampler::new(),
            sys: SystemSampler::new(),
            down_bps: 0.0,
            up_bps: 0.0,
            down_txt: wide("0 B/s"),
            up_txt: wide("0 B/s"),
            cpu_txt: wide("0%"),
            mem_txt: wide("0%"),
            lay: layout::TrayLayout::default(),
            visible: false,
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
        });

        let app = app::app();
        let px = app.font_px;
        layout::set_font(app, px);

        // 按内容算尺寸（含横排/竖排模式），再贴到任务栏托盘区
        layout::layout(app);
        refresh_text(app);
        render::render(app);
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
        foreground::install_hook();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // 退出清理
        foreground::uninstall_hook();
        KillTimer(hwnd, TIMER_ID);
        KillTimer(hwnd, TIMER_FAST_ID);
        {
            let app = app::app();
            render::free_dibs(app);
            if !app.font.is_null() {
                DeleteObject(app.font as _);
            }
            app.cfg.save();
        }
        // 借用在上面的块结束时失效，再释放 Box。
        app::shutdown();
    }
}

// ---------------------------------------------------------------- 窗口过程

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            render::paint(hwnd);
            0
        }
        WM_TIMER => {
            if w == TIMER_ID {
                on_timer();
            } else if w == TIMER_FAST_ID {
                on_fast_timer();
            }
            0
        }
        // 窗口固定不可移动：按下不做任何事，松开时若还在窗口内就当单击。
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => 0,
        WM_LBUTTONUP => {
            let (x, y) = unpack_point(l);
            on_mouse_up(x, y);
            0
        }
        WM_RBUTTONUP => {
            menu::show_menu();
            0
        }
        WM_DPICHANGED => {
            on_dpi_changed();
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            relayout_and_redraw();
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ if msg == update::WM_UPDATE_READY => {
            update::handle_result(l);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

// ---------------------------------------------------------------- 定时

pub fn on_timer() {
    let app = app::app();
    let (d, u) = app.sampler.sample(&app.cfg.ifaces);
    app.down_bps = d;
    app.up_bps = u;
    let mut changed = refresh_text(app);

    if app.cfg.show_cpu {
        app.sys.sample();
        changed |= refresh_text(app);
    }

    if changed && app.visible {
        // 尺寸是固定的，只需要重画，不需要重新布局
        unsafe {
            render::render(app);
        }
    }
}

pub fn on_fast_timer() {
    let app = app::app();
    let info = unsafe { taskbar_info() };

    unsafe {
        // 全屏视频/全屏游戏盖住这块屏幕时藏起来：不能在任务栏之上压住全屏画面。
        if foreground::foreground_fullscreen(app.hwnd) {
            if app.visible {
                ShowWindow(app.hwnd, SW_HIDE);
                app.visible = false;
            }
            return;
        }

        // 任务栏方向改变（横排↔竖排）时窗口尺寸和内容格式都要重算
        let mode_changed = matches!(&info, Some(i) if i.vertical != app.lay.vertical);

        if !app.visible {
            if mode_changed {
                layout::layout_with(app, info.as_ref());
                refresh_text(app);
            }
            render::render(app);
            if let Some(i) = &info {
                if show_above_taskbar_with(app, i) {
                    app.visible = true;
                }
            }
            return;
        }

        if mode_changed {
            layout::layout_with(app, info.as_ref());
            refresh_text(app);
            render::render(app);
        }

        // 任务栏移动/分辨率变化时跟着走；任务栏暂时消失（explorer 重启）就先藏起来。
        match &info {
            Some(i) => {
                if !sync_position(app, i) {
                    ShowWindow(app.hwnd, SW_HIDE);
                    app.visible = false;
                    return;
                }
                foreground::keep_on_top(app.hwnd, i.tb_hwnd);
            }
            None => {
                ShowWindow(app.hwnd, SW_HIDE);
                app.visible = false;
            }
        }
    }
}

fn refresh_text(app: &mut App) -> bool {
    let mut changed = false;

    let fmt = if app.lay.vertical {
        fmt_rate_compact
    } else {
        fmt_rate
    };
    let d = wide(&fmt(app.down_bps));
    let u = wide(&fmt(app.up_bps));
    if d != app.down_txt {
        app.down_txt = d;
        changed = true;
    }
    if u != app.up_txt {
        app.up_txt = u;
        changed = true;
    }

    if app.cfg.show_cpu {
        let c = wide(&format!("{:.0}%", app.sys.cpu_percent()));
        if c != app.cpu_txt {
            app.cpu_txt = c;
            changed = true;
        }
        let m = wide(&format!("{:.0}%", app.sys.mem_percent()));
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

// ---------------------------------------------------------------- 定位

unsafe fn show_above_taskbar(app: &App) -> bool {
    match taskbar_info() {
        Some(info) => show_above_taskbar_with(app, &info),
        None => false,
    }
}

unsafe fn show_above_taskbar_with(app: &App, info: &TaskbarInfo) -> bool {
    let (x, y) = place(info, app.buf_w, app.buf_h, app.dpi);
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

/// 只有在位置/尺寸真的变了才调用 SetWindowPos。
unsafe fn sync_position(app: &App, info: &TaskbarInfo) -> bool {
    let (x, y) = place(info, app.buf_w, app.buf_h, app.dpi);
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

// ---------------------------------------------------------------- DPI / 重排

pub fn on_dpi_changed() {
    let app = app::app();
    unsafe {
        app.dpi = GetDpiForWindow(app.hwnd).max(96);
        let px = app.font_px;
        layout::set_font(app, px);
    }
    relayout_and_redraw();
}

pub fn relayout_and_redraw() {
    let app = app::app();
    unsafe {
        layout::layout(app);
        if app.visible {
            render::render(app);
            show_above_taskbar(app);
        }
    }
}

// ---------------------------------------------------------------- 左键点击

pub fn on_mouse_up(x: i32, y: i32) {
    let app = app::app();
    if x < 0 || y < 0 || x >= app.buf_w || y >= app.buf_h {
        return;
    }
    on_click(x, y);
}

/// 点左列（网速）→ 进程 + I/O，按此刻较高的那个方向排序
/// 点右列（C/M）→ 进程 + CPU/内存，按此刻较高的那个指标排序
fn on_click(x: i32, y: i32) {
    let app = app::app();
    let lay = app.lay;

    if lay.vertical {
        // 单列从上到下：上传、下载、C、M
        let rows = if app.cfg.show_cpu { 4 } else { 2 };
        let row = ((y - lay.vpad).max(0) / lay.line_h).min(rows - 1) as usize;
        let key = match row {
            0 => processes::SortKey::Up,
            1 => processes::SortKey::Down,
            2 => processes::SortKey::Cpu,
            _ => processes::SortKey::Mem,
        };
        processes::open(app.hwnd, key);
        return;
    }

    let col2x = lay.col2x();

    // 点四宫格的哪一格，就用哪个指标作为默认排序
    let top = y < app.buf_h / 2;
    let key = if app.cfg.show_cpu && x >= col2x {
        if top {
            processes::SortKey::Cpu
        } else {
            processes::SortKey::Mem
        }
    } else if top {
        processes::SortKey::Down
    } else {
        processes::SortKey::Up
    };
    processes::open(app.hwnd, key);
}
