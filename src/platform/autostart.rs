//! 开机自启：写 HKCU\...\Run，值名固定为 "Fennec"。
//!
//! 以注册表为准，不信配置文件 —— 用户可能在任务管理器里禁用了自启。

use windows_sys::Win32::System::Registry::*;

use crate::util::text::wide;

/// 查注册表里是否真的注册了自启。
pub unsafe fn enabled() -> bool {
    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let mut hkey: HKEY = std::ptr::null_mut();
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

pub unsafe fn set(enable: bool) {
    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let mut hkey: HKEY = std::ptr::null_mut();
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
