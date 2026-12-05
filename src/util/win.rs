//! 零散的 Win32 窗口工具。

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;

/// 读取窗口类名；失败返回空串。
pub unsafe fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// Windows 11 深色标题栏，和自定义的深色客户区一致；老系统上失败无所谓。
pub unsafe fn enable_dark_title(hwnd: HWND) {
    let on: i32 = 1;
    let p = &on as *const i32 as *const std::ffi::c_void;
    DwmSetWindowAttribute(hwnd, 20, p, std::mem::size_of::<i32>() as u32);
    DwmSetWindowAttribute(hwnd, 19, p, std::mem::size_of::<i32>() as u32);
}
