//! 右键菜单：字号、C/M 开关、统计网卡、开机自启、检查更新、退出。

use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::app::{self, App};
use crate::metrics::net;
use crate::platform::autostart;
use crate::update;
use crate::util::text::wide;

use super::{layout, refresh_text, render, show_above_taskbar};

const ID_AUTOSTART: usize = 1003;
const ID_CPU: usize = 1005;
const ID_EXIT: usize = 1006;
const ID_UPDATE: usize = 1007;
const ID_FONT_BASE: usize = 1100;
const ID_NIC_BASE: usize = 1300;

const FONT_CHOICES: [i32; 5] = [10, 12, 13, 15, 17];

pub fn show_menu() {
    unsafe {
        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);

        let adapters = net::list_adapters();

        // 菜单构建期间需要 App；TrackPopupMenu 会跑一个模态消息循环，
        // 期间定时器会再次取 App，所以必须在弹出菜单前结束这次借用。
        let (menu, hwnd, ex) = {
            let app = app::app();
            SetForegroundWindow(app.hwnd);
            let menu = build_menu(app, &adapters);

            // 关键：WS_EX_NOACTIVATE 的窗口无法被激活，菜单就不会在点别处时自动收起。
            // 弹菜单前临时去掉这个样式并激活自己，弹完再恢复。
            let ex = GetWindowLongW(app.hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongW(app.hwnd, GWL_EXSTYLE, (ex & !WS_EX_NOACTIVATE) as i32);
            SetForegroundWindow(app.hwnd);
            (menu, app.hwnd, ex)
        };

        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex as i32);

        if cmd != 0 {
            handle_cmd(cmd as usize, &adapters);
        }
    }
}

unsafe fn build_menu(app: &App, adapters: &[(u64, String)]) -> HMENU {
    let menu = CreatePopupMenu();

    // 字号
    let font_menu = CreatePopupMenu();
    for (i, px) in FONT_CHOICES.iter().enumerate() {
        let mut flags = MF_STRING;
        if *px == app.font_px {
            flags |= MF_CHECKED;
        }
        AppendMenuW(
            font_menu,
            flags,
            ID_FONT_BASE + i,
            wide(&format!("{} px", px)).as_ptr(),
        );
    }
    AppendMenuW(menu, MF_POPUP, font_menu as usize, wide("字号").as_ptr());

    let mut cpu_flags = MF_STRING;
    if app.cfg.show_cpu {
        cpu_flags |= MF_CHECKED;
    }
    AppendMenuW(menu, cpu_flags, ID_CPU, wide("显示 C / M").as_ptr());

    // 统计网卡
    let nic_menu = CreatePopupMenu();
    let all_selected = app.cfg.ifaces.is_empty();
    for (i, (luid, name)) in adapters.iter().enumerate() {
        let selected = all_selected || app.cfg.ifaces.contains(luid);
        let mut flags = MF_STRING;
        if selected {
            flags |= MF_CHECKED;
        }
        AppendMenuW(nic_menu, flags, ID_NIC_BASE + i, wide(name).as_ptr());
    }
    if adapters.is_empty() {
        AppendMenuW(
            nic_menu,
            MF_STRING | MF_GRAYED,
            0,
            wide("(无活动网卡)").as_ptr(),
        );
    }
    AppendMenuW(menu, MF_POPUP, nic_menu as usize, wide("统计网卡").as_ptr());

    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    let mut auto_flags = MF_STRING;
    if app.cfg.autostart {
        auto_flags |= MF_CHECKED;
    }
    AppendMenuW(menu, auto_flags, ID_AUTOSTART, wide("开机自启").as_ptr());

    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(
        menu,
        MF_STRING,
        ID_UPDATE,
        wide(&format!("检查更新（当前 v{}）…", update::VERSION)).as_ptr(),
    );

    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(menu, MF_STRING, ID_EXIT, wide("退出").as_ptr());

    menu
}

unsafe fn handle_cmd(cmd: usize, adapters: &[(u64, String)]) {
    match cmd {
        ID_AUTOSTART => {
            let app = app::app();
            app.cfg.autostart = !app.cfg.autostart;
            autostart::set(app.cfg.autostart);
            app.cfg.save();
        }
        ID_CPU => {
            let app = app::app();
            app.cfg.show_cpu = !app.cfg.show_cpu;
            app.cfg.save();
            refresh_text(app);
            layout::layout(app);
            render::render(app);
            if app.visible {
                show_above_taskbar(app);
            }
        }
        ID_EXIT => {
            let app = app::app();
            DestroyWindow(app.hwnd);
            return;
        }
        ID_UPDATE => {
            // 只借到 hwnd 为止：start_check 在“正在检查”时可能弹模态框
            let hwnd = app::app().hwnd;
            update::start_check(hwnd, true);
        }
        _ => {
            let app = app::app();
            let i = cmd;
            if i >= ID_FONT_BASE && i < ID_FONT_BASE + FONT_CHOICES.len() {
                layout::set_font(app, FONT_CHOICES[i - ID_FONT_BASE]);
                app.cfg.font_px = app.font_px;
                app.cfg.save();
                layout::layout(app);
                render::render(app);
                if app.visible {
                    show_above_taskbar(app);
                }
            } else if i >= ID_NIC_BASE && i < ID_NIC_BASE + adapters.len() {
                let luid = adapters[i - ID_NIC_BASE].0;
                if app.cfg.ifaces.is_empty() {
                    // 从“全选”切到逐项选择
                    app.cfg.ifaces = adapters.iter().map(|a| a.0).collect();
                }
                if let Some(pos) = app.cfg.ifaces.iter().position(|x| *x == luid) {
                    app.cfg.ifaces.remove(pos);
                } else {
                    app.cfg.ifaces.push(luid);
                }
                if app.cfg.ifaces.len() == adapters.len() {
                    app.cfg.ifaces.clear();
                }
                app.cfg.save();
            }
        }
    }
}
