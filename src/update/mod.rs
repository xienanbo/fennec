// 自动更新：GitHub Releases + WinHTTP + BCrypt SHA-256。
//
// 检查流程：
//   1. GET api.github.com/repos/xienanbo/fennec/releases/latest
//   2. 从 tag_name 读版本，从 assets 里找 Fennec-Setup.exe，读 size / digest(sha256)
//   3. 版本更高 → 提示用户；确认后下载安装包、校验 SHA-256
//   4. 复制自身到 %TEMP%/ 作为重启助手，助手等待主进程退出后提权运行安装包，
//      安装完成再用普通权限拉起新版（Inno 从提权进程启动时拿不到原始用户令牌，
//      所以不能让安装器自己重启）。
//
// 只依赖 WinHTTP / BCrypt / shell32 / comctl32，都是系统组件。
//
// 模块划分：check（查版本）/ http / download / sha256 / progress（下载窗口）/
// installer（助手与提权安装）。本文件保留对外入口与用户提示。

mod check;
mod download;
mod http;
mod installer;
mod json;
mod progress;
mod sha256;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::text::wide;

pub use installer::helper_main;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WM_UPDATE_READY: u32 = WM_APP + 1;

pub(crate) const TITLE: &str = "Fennec 更新";
pub(crate) const MAX_INSTALLER: u64 = 64 * 1024 * 1024;
const STARTUP_DELAY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub(crate) struct UpdateInfo {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

pub(crate) enum CheckResult {
    UpToDate { current: String, manual: bool },
    Available { info: UpdateInfo },
    Skipped { manual: bool },
    Error { msg: String, manual: bool },
}

static CHECKING: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------- 入口

pub fn start_startup_check(hwnd: HWND) {
    cleanup_stale();
    let h = hwnd as usize;
    std::thread::spawn(move || {
        std::thread::sleep(STARTUP_DELAY);
        if CHECKING.swap(true, Ordering::SeqCst) {
            return;
        }
        let res = check::check(false);
        CHECKING.store(false, Ordering::SeqCst);
        let p = Box::into_raw(Box::new(res));
        unsafe {
            PostMessageW(h as HWND, WM_UPDATE_READY, 0, p as isize);
        }
    });
}

pub fn start_check(hwnd: HWND, manual: bool) {
    if CHECKING.swap(true, Ordering::SeqCst) {
        if manual {
            unsafe { msg_box("正在检查更新，请稍候…") };
        }
        return;
    }
    let h = hwnd as usize;
    std::thread::spawn(move || {
        let res = check::check(manual);
        CHECKING.store(false, Ordering::SeqCst);
        let p = Box::into_raw(Box::new(res));
        unsafe {
            PostMessageW(h as HWND, WM_UPDATE_READY, 0, p as isize);
        }
    });
}

/// 命令行诊断模式（无界面）：结果写 update.log，退出码 0=最新 3=有更新 4=失败
pub fn cli_check() -> ! {
    let code = match check::check(true) {
        CheckResult::UpToDate { current, .. } => {
            log(&format!("cli check: up to date v{current}"));
            0
        }
        CheckResult::Available { info } => {
            log(&format!(
                "cli check: update {} url={} size={} sha256={}",
                info.version, info.url, info.size, info.sha256
            ));
            3
        }
        CheckResult::Skipped { .. } => {
            log("cli check: skipped");
            0
        }
        CheckResult::Error { msg, .. } => {
            log(&format!("cli check: error {msg}"));
            4
        }
    };
    std::process::exit(code);
}

/// 命令行下载诊断（无界面）：校验并下载到 %TEMP%\Fennec\update，退出码 0=成功 5=失败
pub fn cli_download() -> ! {
    let code = match check::check(true) {
        CheckResult::Available { info } => match download::download_installer(&info, &mut |_, _| {}) {
            Ok(p) => {
                log(&format!("cli download: ok {}", p.display()));
                0
            }
            Err(e) => {
                log(&format!("cli download: error {e}"));
                5
            }
        },
        CheckResult::UpToDate { current, .. } => {
            log(&format!("cli download: up to date v{current}"));
            0
        }
        CheckResult::Skipped { .. } => {
            log("cli download: skipped");
            0
        }
        CheckResult::Error { msg, .. } => {
            log(&format!("cli download: check error {msg}"));
            5
        }
    };
    std::process::exit(code);
}

pub fn handle_result(ptr: isize) {
    let res = unsafe { *Box::from_raw(ptr as *mut CheckResult) };
    match res {
        CheckResult::UpToDate { current, manual } => {
            if manual {
                unsafe { msg_box(&format!("当前已是最新版本 v{}。", current)) };
            }
        }
        CheckResult::Skipped { manual } => {
            if manual {
                unsafe { msg_box("这个版本已被跳过。") };
            }
        }
        CheckResult::Error { msg, manual } => {
            if manual {
                unsafe { msg_err(&format!("检查更新失败：{}", msg)) };
            }
        }
        CheckResult::Available { info } => prompt(&info),
    }
}

fn prompt(info: &UpdateInfo) {
    // 两个确定性的问题：避免 MessageBox 的取消键/右上角 × 被误解为“跳过”
    let text = format!(
        "发现新版本 {}（当前 {}）。\n\n是：立即升级\n否：稍后提醒",
        info.version, VERSION
    );
    let r = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(&text).as_ptr(),
            wide(TITLE).as_ptr(),
            MB_YESNO | MB_ICONINFORMATION | MB_DEFBUTTON2 | MB_TOPMOST,
        )
    };
    if r == IDYES {
        if let Some(path) = progress::download_with_progress(info) {
            installer::apply_update(&path);
        }
        return;
    }

    let text2 = format!(
        "下次启动还要提醒 {} 吗？\n\n是：跳过这个版本（仍可在右键菜单手动检查）\n否：下次继续提醒",
        info.version
    );
    let r2 = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(&text2).as_ptr(),
            wide(TITLE).as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST,
        )
    };
    if r2 == IDYES {
        let app = crate::app::app();
        app.cfg.update_skip_version = info.version.clone();
        app.cfg.save();
    }
}

// ---------------------------------------------------------------- 杂项

pub(crate) fn update_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("Fennec").join("update");
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建更新目录: {e}"))?;
    Ok(dir)
}

pub(crate) fn log(s: &str) {
    if let Ok(dir) = update_dir() {
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("update.log"))
        {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = writeln!(f, "[{}] {}", secs, s);
        }
    }
}

pub fn cleanup_stale() {
    let Ok(dir) = update_dir() else { return };
    let Ok(rd) = fs::read_dir(&dir) else { return };
    let now = SystemTime::now();
    for entry in rd.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
        if ext != "exe" && ext != "part" {
            continue;
        }
        let old = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs() > 24 * 3600)
            .unwrap_or(false);
        if old {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) unsafe fn msg_box(text: &str) {
    MessageBoxW(
        std::ptr::null_mut(),
        wide(text).as_ptr(),
        wide(TITLE).as_ptr(),
        MB_OK | MB_ICONINFORMATION | MB_TOPMOST,
    );
}

pub(crate) unsafe fn msg_err(text: &str) {
    MessageBoxW(
        std::ptr::null_mut(),
        wide(text).as_ptr(),
        wide(TITLE).as_ptr(),
        MB_OK | MB_ICONWARNING | MB_TOPMOST,
    );
}
