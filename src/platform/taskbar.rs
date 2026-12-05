//! 任务栏探测与定位计算。
//!
//! 这里所有函数都是“读系统状态 → 算几何”，不碰小窗自己的状态，
//! 因此 `place` 可以直接单元测试。

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::dpi::scale;
use crate::util::text::wide;

#[derive(Clone, Copy)]
pub struct TaskbarInfo {
    pub tb_hwnd: HWND,
    pub tb: RECT,
    pub tray: RECT,
    /// 任务栏在屏幕左侧或右侧
    pub vertical: bool,
    /// 任务按钮是否居中排列（Win11 默认）
    pub centered: bool,
}

unsafe fn child_rect(parent: HWND, class: &str) -> Option<RECT> {
    let cls = wide(class);
    let h = FindWindowExW(parent, std::ptr::null_mut(), cls.as_ptr(), std::ptr::null());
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
    let rebar = FindWindowExW(
        tb,
        std::ptr::null_mut(),
        wide("ReBarWindow32").as_ptr(),
        std::ptr::null(),
    );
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
    let mut hkey: HKEY = std::ptr::null_mut();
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

/// 探测主任务栏；任务栏不存在（explorer 重启中）时返回 None。
pub unsafe fn taskbar_info() -> Option<TaskbarInfo> {
    let tb = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
    if tb.is_null() || IsWindowVisible(tb) == 0 {
        return None;
    }
    let mut tr: RECT = std::mem::zeroed();
    GetWindowRect(tb, &mut tr);
    if tr.right - tr.left < 40 || tr.bottom - tr.top < 20 {
        return None;
    }

    let notify = FindWindowExW(
        tb,
        std::ptr::null_mut(),
        wide("TrayNotifyWnd").as_ptr(),
        std::ptr::null(),
    );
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
        tb_hwnd: tb,
        tb: tr,
        tray: nr,
        vertical,
        centered,
    })
}

/// 按任务栏给窗口定位。
/// - 横向任务栏：图标居左 → 贴在托盘左侧（原策略）；图标居中 → 停在任务栏最左侧。
/// - 竖排任务栏：窗口排成一列，贴着托盘上方。
pub fn place(info: &TaskbarInfo, buf_w: i32, buf_h: i32, dpi: u32) -> (i32, i32) {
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
        return (info.tb.left + scale(4, dpi), y);
    }

    let x = (info.tray.left - buf_w).max(info.tb.left);
    (x, y)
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
            tb_hwnd: std::ptr::null_mut(),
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
