//! 进程窗口的交互：选中、展开、滚动、结束进程。

use std::collections::HashSet;
use std::time::Duration;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, TerminateProcess, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::util::text::wide;

use super::layout::{button_at, header_at, row_at, tile_at, IDX_KILL, IDX_REFRESH, IDX_WINDOW};
use super::model::{self, Line, Sel};
use super::window::{refresh, resort};
use super::{view, View};

// ---------------------------------------------------------------- 鼠标

pub fn on_left_down(x: i32, y: i32) {
    let v = view();

    // 顶部峰值卡片：点一下选中对应的应用（父进程组；应用已退出就忽略）
    if let Some(ti) = tile_at(v, x, y) {
        let key = model::current_tiles(&v.peaks)[ti].key.clone();
        if !key.is_empty() && select_group(v, &key) {
            unsafe {
                SetForegroundWindow(v.hwnd);
                InvalidateRect(v.hwnd, std::ptr::null(), 0);
            }
        }
        return;
    }

    // 表头：点哪列按哪列排，再点同一列切换升降序
    if let Some(k) = header_at(v, x, y) {
        if v.key == k {
            v.asc = !v.asc;
        } else {
            v.key = k;
            v.asc = k == model::SortKey::Name;
        }
        resort(v);
        unsafe {
            InvalidateRect(v.hwnd, std::ptr::null(), 0);
        }
        return;
    }

    let b = button_at(v, x, y);
    if b == IDX_REFRESH {
        v.auto = !v.auto;
        if v.auto {
            refresh(v);
        }
        unsafe {
            SetForegroundWindow(v.hwnd);
            InvalidateRect(v.hwnd, std::ptr::null(), 0);
        }
    } else if b == IDX_WINDOW {
        let i = WINDOW_CHOICES
            .iter()
            .position(|&x| x == v.window_min)
            .unwrap_or(1);
        v.window_min = WINDOW_CHOICES[(i + 1) % WINDOW_CHOICES.len()];
        model::prune_peaks(&mut v.peaks, Duration::from_secs(v.window_min * 60));
        unsafe {
            SetForegroundWindow(v.hwnd);
            InvalidateRect(v.hwnd, std::ptr::null(), 0);
        }
    } else if b == IDX_KILL {
        unsafe {
            SetForegroundWindow(v.hwnd);
        }
        kill_selected(v);
    } else {
        let r = row_at(v, y);
        if r >= 0 {
            match v.lines[r as usize] {
                // 点组标题左边的三角：展开/折叠；点组标题其他地方：选中整组
                Line::Group(gi) => {
                    if x < v.lay.x_icon_group {
                        toggle_group(v, gi);
                    } else {
                        v.sel = Sel::Group(v.groups[gi].key.clone());
                        unsafe {
                            InvalidateRect(v.hwnd, std::ptr::null(), 0);
                        }
                    }
                }
                Line::Member(gi, mi) => {
                    v.sel = Sel::Pid(v.groups[gi].members[mi].pid);
                    unsafe {
                        InvalidateRect(v.hwnd, std::ptr::null(), 0);
                    }
                }
            }
        }
    }
}

pub fn on_double_click(x: i32, y: i32) {
    let v = view();
    unsafe {
        SetForegroundWindow(v.hwnd);
    }
    // 卡片上双击不结束进程（单击已经选中），避免误杀
    if y < v.lay.tile_h {
        return;
    }
    let r = row_at(v, y);
    // 组标题名字区域双击 = 展开/折叠（三角本身单击已切换，双击那里不再重复切）；
    // 进程行上双击仍是结束进程
    if r >= 0 {
        if let Line::Group(gi) = v.lines[r as usize] {
            if x >= v.lay.x_icon_group {
                toggle_group(v, gi);
            }
            return;
        }
    }
    kill_selected(v);
}

pub fn on_mouse_wheel(delta: i32) {
    let v = view();
    v.scroll -= delta / 120 * 3;
    if v.scroll < 0 {
        v.scroll = 0;
    }
    unsafe {
        InvalidateRect(v.hwnd, std::ptr::null(), 0);
    }
}

// ---------------------------------------------------------------- 选中 / 展开

fn toggle_group(v: &mut View, gi: usize) {
    let key = v.groups[gi].key.clone();
    if v.expanded.contains(&key) {
        v.expanded.remove(&key);
        // 折叠时如果选中的是组内成员，把选中移到组标题上
        let member_selected = match &v.sel {
            Sel::Pid(pid) => v.groups[gi].members.iter().any(|p| p.pid == *pid),
            _ => false,
        };
        if member_selected {
            v.sel = Sel::Group(key);
        }
    } else {
        v.expanded.insert(key);
    }
    v.lines = model::rebuild_lines(&v.groups, &v.expanded);
    unsafe {
        InvalidateRect(v.hwnd, std::ptr::null(), 0);
    }
}

/// 选中卡片对应的应用（父进程组）：多进程组选中组标题行，单进程组选中该进程行；
/// 并把它滚动到可见区域。
fn select_group(v: &mut View, key: &str) -> bool {
    let Some(gi) = v.groups.iter().position(|g| g.key == key) else {
        return false;
    };
    if v.groups[gi].members.len() > 1 {
        v.sel = Sel::Group(key.to_string());
    } else {
        v.sel = Sel::Pid(v.groups[gi].members[0].pid);
    }
    if let Some(i) = model::selected_line(&v.lines, &v.groups, &v.sel) {
        let i = i as i32;
        let rows = v.lay.rows.max(1);
        if i < v.scroll {
            v.scroll = i;
        } else if i >= v.scroll + rows {
            v.scroll = i - rows + 1;
        }
    }
    true
}

// ---------------------------------------------------------------- 结束进程

pub(crate) const WINDOW_CHOICES: [u64; 3] = [1, 3, 5];

fn is_protected(pid: u32, name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(pid, 0 | 4)
        || n == "system"
        || n == "csrss.exe"
        || n == "wininit.exe"
        || n == "services.exe"
        || n == "svchost.exe" // 一组几十个服务宿主，误杀会拖垮系统
        || n == "lsass.exe"
        || n == "winlogon.exe"
        || n == "smss.exe"
        || pid == unsafe { GetCurrentProcessId() }
}

fn kill_selected(v: &mut View) {
    // 选中组标题 = 结束整组（任务管理器里结束一个应用组的语义）；选中成员 = 只结束该进程。
    let mut targets: Vec<(u32, String)> = Vec::new();
    let mut group_name: Option<String> = None;
    match &v.sel {
        Sel::None => return,
        Sel::Pid(pid) => {
            'find: for g in &v.groups {
                for p in &g.members {
                    if p.pid == *pid {
                        targets.push((p.pid, p.name.clone()));
                        break 'find;
                    }
                }
            }
        }
        Sel::Group(name) => {
            if let Some(g) = v.groups.iter().find(|g| g.key == name.as_str()) {
                group_name = Some(g.name.clone());
                for p in &g.members {
                    targets.push((p.pid, p.name.clone()));
                }
            }
        }
    }
    if targets.is_empty() {
        return;
    }

    if targets.iter().any(|(pid, name)| is_protected(*pid, name)) {
        unsafe {
            MessageBoxW(
                v.hwnd,
                wide("这是系统关键进程，拒绝结束。").as_ptr(),
                wide("Fennec").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
        return;
    }

    let text = match &group_name {
        Some(name) => format!(
            "确定结束 {} 的 {} 个进程吗？\n未保存的数据会丢失。",
            name,
            targets.len()
        ),
        None => format!(
            "确定结束 {} (PID {}) 吗？\n未保存的数据会丢失。",
            targets[0].1, targets[0].0
        ),
    };
    let msg = wide(&text);
    let r = unsafe {
        MessageBoxW(
            v.hwnd,
            msg.as_ptr(),
            wide("结束进程").as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if r != IDYES {
        return;
    }

    // 卡片是按应用聚合的：结束的进程可能只是组内成员，所以清掉受影响应用的全部峰值
    let affected: HashSet<String> = targets
        .iter()
        .filter_map(|(pid, _)| {
            v.groups
                .iter()
                .find(|g| g.members.iter().any(|p| p.pid == *pid))
                .map(|g| g.key.clone())
        })
        .collect();

    let mut ok = 0usize;
    for (pid, _) in &targets {
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, *pid);
            if !h.is_null() {
                if TerminateProcess(h, 1) != 0 {
                    ok += 1;
                }
                CloseHandle(h);
            }
        }
    }
    if ok == 0 {
        unsafe {
            MessageBoxW(
                v.hwnd,
                wide("结束失败：权限不足（系统进程需要管理员）。").as_ptr(),
                wide("Fennec").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
    } else {
        // 用户主动结束的进程，把它所属应用的峰值也从卡片统计里清掉
        for key in &affected {
            v.peaks.remove(key);
        }
    }
    refresh(v);
}
