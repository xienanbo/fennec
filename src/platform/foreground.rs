//! 前台窗口相关：全屏遮挡检测、Z 序保持、前台切换钩子。

use std::mem::size_of;
use std::sync::atomic::{AtomicPtr, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::text::wide;
use crate::util::win::class_name;

/// 前台窗口切换钩子。用来在任务栏被点击时立刻把小窗提回任务栏上面。
static WIN_EVENT_HOOK: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

pub fn install_hook() {
    unsafe {
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        WIN_EVENT_HOOK.store(hook, Ordering::SeqCst);
    }
}

pub fn uninstall_hook() {
    let hook = WIN_EVENT_HOOK.swap(std::ptr::null_mut(), Ordering::SeqCst);
    if !hook.is_null() {
        unsafe { UnhookWinEvent(hook as HWINEVENTHOOK) };
    }
}

/// 任务栏本身也是 topmost，点它一下就会把自己提到最上面，把我们的小窗压到下面。
/// 只要任务栏跑到了我们上面，就重新提回顶层。
pub unsafe fn keep_on_top(app_hwnd: HWND, tray_hwnd: HWND) {
    let tb = if tray_hwnd.is_null() {
        FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null())
    } else {
        tray_hwnd
    };
    if tb.is_null() || tb == app_hwnd {
        return;
    }
    let mut h = GetWindow(app_hwnd, GW_HWNDPREV);
    while !h.is_null() {
        if h == tb {
            SetWindowPos(
                app_hwnd,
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
    if event != EVENT_SYSTEM_FOREGROUND || !crate::app::is_initialized() || hwnd.is_null() {
        return;
    }
    let app = crate::app::app();
    if app.hwnd.is_null() || hwnd == app.hwnd {
        return;
    }

    let tb = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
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
        keep_on_top(app.hwnd, tb);
    }
}

/// 前台窗口是否正以全屏方式覆盖小窗所在的那块屏幕（全屏视频、全屏游戏、任务视图等）。
/// 任务栏、桌面等 explorer 窗口和本进程自己的窗口不算。
pub unsafe fn foreground_fullscreen(hwnd: HWND) -> bool {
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
