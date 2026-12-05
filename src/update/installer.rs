//! 更新应用与重启助手。
//!
//! 主进程把自身复制到 %TEMP%\Fennec\update 作为助手，助手等待主进程退出后
//! 用 runas 提权运行安装包；安装完成再用普通权限拉起新版。

use std::fs;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::text::wide;

use super::{log, msg_err, update_dir};

pub(super) fn apply_update(installer: &Path) -> bool {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            unsafe { msg_err(&format!("无法定位当前程序：{}", e)) };
            return false;
        }
    };
    let dir = match update_dir() {
        Ok(d) => d,
        Err(e) => {
            unsafe { msg_err(&e) };
            return false;
        }
    };
    let helper = dir.join(format!("fennec-helper-{}.exe", std::process::id()));
    if let Err(e) = fs::copy(&exe, &helper) {
        unsafe { msg_err(&format!("无法创建更新助手：{}", e)) };
        return false;
    }

    let mut cmd = std::process::Command::new(&helper);
    cmd.arg("--apply-update")
        .arg(installer)
        .arg(&exe)
        .arg(std::process::id().to_string());
    match cmd.spawn() {
        Ok(_) => {
            log("主进程退出，等待助手安装");
            unsafe { PostQuitMessage(0) };
            true
        }
        Err(e) => {
            unsafe { msg_err(&format!("无法启动更新助手：{}", e)) };
            false
        }
    }
}

// ---------------------------------------------------------------- 重启助手模式

pub fn helper_main(args: &[String]) -> ! {
    let code = run_helper(args);
    std::process::exit(code);
}

fn run_helper(a: &[String]) -> i32 {
    if a.len() < 3 {
        return 2;
    }
    let installer = PathBuf::from(&a[0]);
    let app = PathBuf::from(&a[1]);
    let pid: u32 = a[2].parse().unwrap_or(0);
    log(&format!(
        "helper start: pid={pid} installer={} app={}",
        installer.display(),
        app.display()
    ));

    if pid != 0 {
        unsafe { wait_pid(pid, 60_000) };
    }

    const PARAMS: &str = "/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS";
    match unsafe { shell_exec_runas(&installer, PARAMS) } {
        Ok(code) => {
            log(&format!("installer exit code = {code}"));
            if code == 0 {
                let _ = fs::remove_file(&installer);
            }
            launch(&app);
            if code == 0 {
                0
            } else {
                1
            }
        }
        Err(e) => {
            log(&format!("installer launch failed: {e}"));
            unsafe {
                msg_err(&format!("更新未能开始：{}\n\n程序将继续使用当前版本。", e))
            };
            launch(&app);
            1
        }
    }
}

fn launch(app: &Path) {
    match std::process::Command::new(app).spawn() {
        Ok(_) => log("relaunched app"),
        Err(e) => {
            log(&format!("relaunch failed: {e}"));
            unsafe { msg_err(&format!("无法启动 Fennec：{}", e)) };
        }
    }
}

unsafe fn wait_pid(pid: u32, ms: u32) {
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let h = OpenProcess(SYNCHRONIZE, 0, pid);
    if !h.is_null() {
        WaitForSingleObject(h, ms);
        CloseHandle(h);
    }
}

unsafe fn shell_exec_runas(file: &Path, params: &str) -> Result<u32, String> {
    let verb = wide("runas");
    let file_w = wide(&file.to_string_lossy());
    let params_w = wide(params);
    let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file_w.as_ptr();
    sei.lpParameters = params_w.as_ptr();
    sei.nShow = SW_SHOWNORMAL;

    if ShellExecuteExW(&mut sei) == 0 {
        let err = std::io::Error::last_os_error();
        let code = err.raw_os_error().unwrap_or(0) as u32;
        if code == ERROR_CANCELLED {
            return Err("用户取消了管理员授权".into());
        }
        return Err(format!("{}", err));
    }
    if sei.hProcess.is_null() {
        return Err("安装程序没有返回进程句柄".into());
    }
    WaitForSingleObject(sei.hProcess, 10 * 60 * 1000);
    let mut code: u32 = 1;
    GetExitCodeProcess(sei.hProcess, &mut code);
    CloseHandle(sei.hProcess);
    Ok(code)
}
