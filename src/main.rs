#![windows_subsystem = "windows"]

mod app;
mod config;
mod metrics;
mod platform;
mod processes;
mod theme;
mod tray;
mod update;
mod util;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 更新助手 / 诊断模式：在创建界面、单实例互斥量之前处理
    if args.len() >= 2 {
        match args[1].as_str() {
            "--apply-update" => update::helper_main(&args[2..]),
            "--check-update" => update::cli_check(),
            "--download-update" => update::cli_download(),
            _ => {}
        }
    }

    tray::run();
}
