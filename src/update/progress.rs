//! 下载进度窗口（原生 STATIC + PROGRESS + BUTTON）。
//!
//! 后台线程只 PostMessage；窗口控件句柄放 thread-local，避免 `static mut`。

use std::cell::Cell;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::dpi::scale_round;
use crate::util::text::wide;

use super::download::{download_installer, PROG_CANCEL};
use super::{UpdateInfo, TITLE};

const PCLS: &str = "FennecUpdateProgress";
const WM_PROGRESS: u32 = WM_APP + 2;
const WM_PROGRESS_DONE: u32 = WM_APP + 3;

static PROG_DONE: AtomicBool = AtomicBool::new(false);
static PROG_RESULT: Mutex<Option<Result<PathBuf, String>>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct ProgUi {
    text: HWND,
    bar: HWND,
    font: HFONT,
}

impl ProgUi {
    const EMPTY: Self = Self {
        text: null_mut(),
        bar: null_mut(),
        font: null_mut(),
    };
}

thread_local! {
    static PROG_UI: Cell<ProgUi> = Cell::new(ProgUi::EMPTY);
}

fn ui() -> ProgUi {
    PROG_UI.with(|c| c.get())
}

fn set_ui(u: ProgUi) {
    PROG_UI.with(|c| c.set(u));
}

pub(super) fn download_with_progress(info: &UpdateInfo) -> Option<PathBuf> {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_PROGRESS_CLASS,
        };
        InitCommonControlsEx(&icc);
    }
    PROG_CANCEL.store(false, Ordering::SeqCst);
    PROG_DONE.store(false, Ordering::SeqCst);
    *PROG_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = None;

    let hwnd = unsafe { create_progress(&info.version) };
    if hwnd.is_null() {
        unsafe { super::msg_err("无法创建下载窗口。") };
        return None;
    }

    let info2 = info.clone();
    let h = hwnd as usize;
    std::thread::spawn(move || {
        let res = download_installer(&info2, &mut |got, total| {
            let pct = if total > 0 {
                (got.saturating_mul(100) / total).min(100)
            } else {
                0
            };
            unsafe {
                PostMessageW(h as HWND, WM_PROGRESS, pct as usize, 0);
            }
        });
        *PROG_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
        PROG_DONE.store(true, Ordering::SeqCst);
        unsafe {
            PostMessageW(h as HWND, WM_PROGRESS_DONE, 0, 0);
        }
    });

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let r = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if r <= 0 {
            if r == 0 {
                // 用户在此期间退出了程序：把 WM_QUIT 还给外层消息循环
                unsafe { PostQuitMessage(msg.wParam as i32) };
            }
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if PROG_DONE.load(Ordering::SeqCst) {
            break;
        }
    }
    unsafe {
        DestroyWindow(hwnd);
    }
    let res = PROG_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take();
    match res {
        Some(Ok(p)) => Some(p),
        Some(Err(e)) if e == "已取消" => None,
        Some(Err(e)) => {
            unsafe { super::msg_err(&format!("下载更新失败：{}", e)) };
            None
        }
        None => None,
    }
}

unsafe fn create_progress(version: &str) -> HWND {
    let hinst = GetModuleHandleW(null_mut());
    let cls = wide(PCLS);
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(prog_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
    };
    RegisterClassW(&wc); // 已注册时失败，忽略

    let dpi = GetDpiForSystem().max(96);
    let sc = |v: i32| scale_round(v, dpi);
    let w = sc(470);
    let h = sc(176);
    let mut wa: RECT = std::mem::zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut _, 0);
    let x = wa.left + (wa.right - wa.left - w) / 2;
    let y = wa.top + (wa.bottom - wa.top - h) / 2;

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST,
        cls.as_ptr(),
        wide(TITLE).as_ptr(),
        WS_POPUP | WS_CAPTION | WS_SYSMENU,
        x,
        y,
        w,
        h,
        null_mut(),
        null_mut(),
        hinst,
        null_mut(),
    );
    if hwnd.is_null() {
        return hwnd;
    }

    let face = wide("Microsoft YaHei UI");
    let font = CreateFontW(
        -sc(14), 0, 0, 0, 400, 0, 0, 0,
        DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face.as_ptr(),
    );

    let text = wide(&format!("正在下载新版本 {}…", version));
    let text_hwnd = CreateWindowExW(
        0,
        wide("STATIC").as_ptr(),
        text.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        sc(20),
        sc(20),
        w - sc(40),
        sc(24),
        hwnd,
        null_mut(),
        hinst,
        null_mut(),
    );
    let bar = CreateWindowExW(
        0,
        PROGRESS_CLASS,
        std::ptr::null(),
        WS_CHILD | WS_VISIBLE,
        sc(20),
        sc(54),
        w - sc(40),
        sc(20),
        hwnd,
        null_mut(),
        hinst,
        null_mut(),
    );
    let btn = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide("取消").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
        w - sc(110),
        sc(96),
        sc(90),
        sc(30),
        hwnd,
        1usize as HMENU,
        hinst,
        null_mut(),
    );
    if !font.is_null() {
        SendMessageW(text_hwnd, WM_SETFONT, font as usize, 1);
        SendMessageW(btn, WM_SETFONT, font as usize, 1);
    }

    set_ui(ProgUi {
        text: text_hwnd,
        bar,
        font,
    });

    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    hwnd
}

unsafe extern "system" fn prog_wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            if (w & 0xFFFF) == 1 {
                PROG_CANCEL.store(true, Ordering::SeqCst);
                let t = wide("正在取消…");
                SetWindowTextW(ui().text, t.as_ptr());
            }
            0
        }
        WM_CLOSE => {
            PROG_CANCEL.store(true, Ordering::SeqCst);
            0
        }
        WM_PROGRESS => {
            let pct = w as i32;
            let u = ui();
            SendMessageW(u.bar, PBM_SETPOS, pct.max(0) as usize, 0);
            let t = wide(&format!("正在下载新版本… {}%", pct));
            SetWindowTextW(u.text, t.as_ptr());
            0
        }
        WM_DESTROY => {
            let u = ui();
            if !u.font.is_null() {
                DeleteObject(u.font as _);
            }
            set_ui(ProgUi::EMPTY);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
