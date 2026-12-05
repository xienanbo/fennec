//! 进程窗口生命周期与消息分发。

use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::metrics::procs::Sampler;
use crate::platform::icon::load_app_icon;
use crate::util::dpi::scale_round;
use crate::util::text::{unpack_point, wide};
use crate::util::win::enable_dark_title;

use super::layout::{default_client_size, min_track_size, Layout};
use super::model::{self, Sel, SortKey};
use super::{actions, render, set_view, view, View};

const CLS: &str = "FennecProcs";

/// 打开（或复用）进程窗口。`host` 是任务栏小窗的 HWND，用来取它所在监视器的
/// DPI 与工作区；由调用方传入，避免进程窗口反过来依赖任务栏小窗的全局状态。
pub fn open(host: HWND, key: SortKey) {
    unsafe {
        let existing = FindWindowW(wide(CLS).as_ptr(), std::ptr::null());
        if !existing.is_null() {
            if IsIconic(existing) != 0 {
                ShowWindow(existing, SW_RESTORE);
            }
            let v = view();
            v.key = key;
            v.asc = key == SortKey::Name;
            resort(v);
            // 非置顶窗口：重新点小窗时把它提到普通窗口的顶层并激活；
            // 若前台锁让 SetForegroundWindow 失败，至少也要抬到 Z 序最上面。
            SetWindowPos(
                existing,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            SetForegroundWindow(existing);
            InvalidateRect(existing, std::ptr::null(), 0);
            return;
        }

        let hinst = GetModuleHandleW(null_mut());
        let cls = wide(CLS);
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
        RegisterClassW(&wc);

        // 当前监视器的 DPI：窗口小窗就在任务栏上，取它所在显示器的缩放比例
        let dpi = if host.is_null() {
            96
        } else {
            GetDpiForWindow(host).max(96)
        };

        // 屏幕工作区正中，尺寸按工作区 + DPI 计算
        let mut wa: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut _, 0);
        let (client_w, client_h) = default_client_size(host, dpi);

        // 系统标准标题栏：左上角显示应用图标（WM_SETICON），右上角是最小化/最大化/关闭
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        AdjustWindowRectExForDpi(&mut rc, style, 0, 0, dpi);
        let win_w = rc.right - rc.left;
        let win_h = rc.bottom - rc.top;
        let x = wa.left + (wa.right - wa.left - win_w) / 2;
        let y = wa.top + (wa.bottom - wa.top - win_h) / 2;

        let title = wide("Fennec · 进程");
        // 普通窗口的 Z 序：点谁谁到前面，不再强制置顶（任务栏小窗仍保持 topmost）
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            win_w,
            win_h,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        let icon_small = GetSystemMetricsForDpi(SM_CXSMICON, dpi);
        let icon_big = GetSystemMetricsForDpi(SM_CXICON, dpi);
        let hicon_small = load_app_icon(icon_small);
        let hicon_big = load_app_icon(icon_big);
        if !hicon_small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, hicon_small as LPARAM);
        }
        if !hicon_big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, hicon_big as LPARAM);
        }
        enable_dark_title(hwnd);

        let v = set_view(View {
            hwnd,
            dpi,
            lay: Layout::new(dpi, client_w, client_h),
            hicon_small,
            hicon_big,
            font: null_mut(),
            font_small: null_mut(),
            font_big: null_mut(),
            memdc: null_mut(),
            membmp: null_mut(),
            memold: null_mut(),
            buf_w: 0,
            buf_h: 0,
            sampler: Sampler::new(),
            groups: Vec::new(),
            lines: Vec::new(),
            expanded: std::collections::HashSet::new(),
            peaks: std::collections::HashMap::new(),
            window_min: 1,
            key,
            asc: key == SortKey::Name,
            sel: Sel::None,
            scroll: 0,
            hot: 0,
            auto: true,
            icons: std::collections::HashMap::new(),
            icons_big: std::collections::HashMap::new(),
        });

        make_fonts(v);
        refresh(v);

        // 不用 ShowWindow(SW_SHOW)：Windows 会拿启动进程时的 STARTUPINFO.wShowWindow
        // 覆盖「进程内第一次 ShowWindow」的参数，从隐藏/最小化的宿主拉起时弹窗会以
        // 最小化状态出现。SetWindowPos + SWP_SHOWWINDOW 不受这个规则影响。
        SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, 1, 1000, None);
    }
}

/// 按 View 当前 DPI 重建三套字体（正文 / 小字 / 大数字）。
/// 进程窗口是 per-monitor DPI aware 的，拖到不同缩放比例的显示器上要重新建。
unsafe fn make_fonts(v: &mut View) {
    if !v.font.is_null() {
        DeleteObject(v.font as _);
    }
    if !v.font_small.is_null() {
        DeleteObject(v.font_small as _);
    }
    if !v.font_big.is_null() {
        DeleteObject(v.font_big as _);
    }
    let dpi = v.dpi.max(96);
    let px = |x: i32| scale_round(x, dpi);
    let face = wide("Microsoft YaHei UI");
    v.font = CreateFontW(
        -px(14), 0, 0, 0, 400, 0, 0, 0,
        DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face.as_ptr(),
    );
    v.font_small = CreateFontW(
        -px(12), 0, 0, 0, 400, 0, 0, 0,
        DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face.as_ptr(),
    );
    v.font_big = CreateFontW(
        -px(16), 0, 0, 0, 600, 0, 0, 0,
        DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face.as_ptr(),
    );
}

/// 重新分组、排序、生成可见行、更新峰值。
pub(super) fn refresh(v: &mut View) {
    let samples = v.sampler.sample();
    v.groups = model::build_groups(samples);
    model::sort_groups(&mut v.groups, v.key, v.asc);
    v.lines = model::rebuild_lines(&v.groups, &v.expanded);
    model::update_peaks(
        &v.groups,
        &mut v.peaks,
        Duration::from_secs(v.window_min * 60),
    );

    // 刷新只负责清掉已经消失的选中项，不再把选中项拉回视窗：
    // 用户滚走之后应该能继续看别的行，方向由列表右上/右下的气泡提示。
    if v.sel != Sel::None && model::selected_line(&v.lines, &v.groups, &v.sel).is_none() {
        v.sel = Sel::None;
    }

    unsafe {
        InvalidateRect(v.hwnd, std::ptr::null(), 0);
    }
}

pub(super) fn resort(v: &mut View) {
    model::sort_groups(&mut v.groups, v.key, v.asc);
    v.lines = model::rebuild_lines(&v.groups, &v.expanded);
}

unsafe fn update_layout(v: &mut View) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(v.hwnd, &mut rc);
    v.lay = Layout::new(v.dpi, rc.right, rc.bottom);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // CreateWindowExW 期间（WM_NCCREATE / WM_SIZE / WM_GETMINMAXINFO 等）View 还没建立，
    // 这些消息直接交给系统默认处理，避免空指针。
    if !super::is_open() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    match msg {
        WM_PAINT => {
            render::draw(view());
            0
        }
        WM_ERASEBKGND => 1,
        // 最大化 / 还原 / DPI 变化后重算布局与行数
        WM_SIZE => {
            update_layout(view());
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_GETMINMAXINFO => {
            let (mw, mh) = min_track_size(view().dpi);
            let mmi = &mut *(l as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = mw;
            mmi.ptMinTrackSize.y = mh;
            0
        }
        WM_DPICHANGED => {
            let v = view();
            let new_dpi = (w & 0xFFFF) as u32;
            if new_dpi >= 96 {
                v.dpi = new_dpi;
            }
            let suggested = &*(l as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            make_fonts(v);
            update_layout(v);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_TIMER => {
            let v = view();
            if v.auto {
                refresh(v);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) & 0xFFFF) as i16 as i32;
            actions::on_mouse_wheel(delta);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = unpack_point(l);
            actions::on_left_down(x, y);
            0
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = unpack_point(l);
            actions::on_double_click(x, y);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = unpack_point(l);
            let v = view();
            let b = super::layout::button_at(v, x, y);
            if b != v.hot {
                v.hot = b;
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            if w == 0x1B {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            let v = view();
            KillTimer(hwnd, 1);
            if !v.memdc.is_null() {
                SelectObject(v.memdc, v.memold);
                DeleteObject(v.membmp as _);
                DeleteDC(v.memdc);
            }
            if !v.font.is_null() {
                DeleteObject(v.font as _);
            }
            if !v.font_small.is_null() {
                DeleteObject(v.font_small as _);
            }
            if !v.font_big.is_null() {
                DeleteObject(v.font_big as _);
            }
            for (_, h) in v.icons.iter() {
                if !h.is_null() {
                    DestroyIcon(*h);
                }
            }
            for (_, h) in v.icons_big.iter() {
                if !h.is_null() {
                    DestroyIcon(*h);
                }
            }
            if !v.hicon_small.is_null() {
                DestroyIcon(v.hicon_small);
            }
            if !v.hicon_big.is_null() && v.hicon_big != v.hicon_small {
                DestroyIcon(v.hicon_big);
            }
            let p = super::clear_view();
            drop(Box::from_raw(p));
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
