//! 安装包下载：流式写盘 + SHA-256 校验 + 原子改名。

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use super::http::http_request;
use super::sha256::Sha256;
use super::{update_dir, UpdateInfo, MAX_INSTALLER};

/// 下载窗口的“取消”按钮会置位；无界面 CLI 下载时保持 false。
pub(super) static PROG_CANCEL: AtomicBool = AtomicBool::new(false);

pub(super) fn download_installer(
    info: &UpdateInfo,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let dir = update_dir()?;
    let final_path = dir.join(format!("Fennec-Setup-{}.exe", info.version));
    let part = dir.join("Fennec-Setup.part");
    let _ = fs::remove_file(&part);

    let mut file = File::create(&part).map_err(|e| format!("无法创建临时文件: {e}"))?;
    let mut hash = Sha256::new()?;
    let mut got: u64 = 0;

    let res = http_request(&info.url, false, &mut |chunk| {
        if PROG_CANCEL.load(Ordering::SeqCst) {
            return Err("已取消".into());
        }
        got += chunk.len() as u64;
        if got > MAX_INSTALLER {
            return Err("安装包超过大小上限".into());
        }
        file.write_all(chunk).map_err(|e| format!("写入失败: {e}"))?;
        hash.update(chunk)?;
        progress(got, info.size);
        Ok(())
    });

    let _ = file.flush();
    drop(file);
    if let Err(e) = res {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    if got != info.size {
        let _ = fs::remove_file(&part);
        return Err(format!("大小不符：收到 {} 字节，清单为 {} 字节", got, info.size));
    }
    let digest = hash.finish()?;
    if digest != info.sha256 {
        let _ = fs::remove_file(&part);
        return Err("SHA-256 校验失败，安装包可能已损坏".into());
    }
    let _ = fs::remove_file(&final_path);
    fs::rename(&part, &final_path).map_err(|e| format!("保存安装包失败: {e}"))?;
    Ok(final_path)
}
