// 进程窗口：左键点小窗弹出，一个窗口同时展示四项指标，点表头切换排序。
//
// 关于"每进程网速"：Windows 没有免管理员权限的按进程网络字节接口
// （ETW 的 Kernel-Network 提供程序要提权）。这里用 GetProcessIoCounters 的
// 读写增量作为代理 —— socket 收发会走 I/O manager 计数，对联网进程基本准确，
// 但会把磁盘 I/O 也算进去。

use std::collections::HashMap;
use std::mem::size_of;
use std::ptr::null_mut;
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::wide;

#[derive(Clone, Copy, PartialEq)]
pub enum SortKey {
    Name,
    Pid,
    Down,
    Up,
    Cpu,
    Mem,
}

pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    name_lower: String,
    pub exe: String,
    pub cpu: f64,
    pub mem_mb: f64,
    pub down_bps: f64,
    pub up_bps: f64,
}

pub struct Sampler {
    prev: HashMap<u32, (u64, u64, u64)>, // cpu100ns, read, write
    last: Instant,
    ncpu: f64,
}

impl Sampler {
    pub fn new() -> Self {
        let mut si: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut si) };
        Self {
            prev: HashMap::new(),
            last: Instant::now(),
            ncpu: (si.dwNumberOfProcessors.max(1)) as f64,
        }
    }

    pub fn sample(&mut self) -> Vec<ProcInfo> {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64().max(0.001);
        self.last = now;
        let wall_100ns = dt * 1e7;

        let mut out = Vec::with_capacity(256);
        let mut next: HashMap<u32, (u64, u64, u64)> = HashMap::with_capacity(256);

        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut pe: PROCESSENTRY32W = std::mem::zeroed();
            pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut pe);

            while ok != 0 {
                let pid = pe.th32ProcessID;
                let name = {
                    let mut end = pe.szExeFile.len();
                    for (i, &c) in pe.szExeFile.iter().enumerate() {
                        if c == 0 {
                            end = i;
                            break;
                        }
                    }
                    String::from_utf16_lossy(&pe.szExeFile[..end])
                };

                if pid != 0 {
                    if let Some((cpu, rd, wr, exe, mem)) = read_one(pid) {
                        let key = (cpu, rd, wr);
                        let (mut pct, mut down, mut up) = (0.0, 0.0, 0.0);
                        if let Some(&(pc, pr, pw)) = self.prev.get(&pid) {
                            if key.0 >= pc {
                                pct = (key.0 - pc) as f64 / wall_100ns * 100.0 / self.ncpu;
                            }
                            if key.1 >= pr {
                                down = (key.1 - pr) as f64 / dt;
                            }
                            if key.2 >= pw {
                                up = (key.2 - pw) as f64 / dt;
                            }
                        }
                        next.insert(pid, key);
                        out.push(ProcInfo {
                            pid,
                            name_lower: name.to_lowercase(),
                            name,
                            exe,
                            cpu: pct.clamp(0.0, 100.0),
                            mem_mb: mem,
                            down_bps: down,
                            up_bps: up,
                        });
                    }
                }
                ok = Process32NextW(snap, &mut pe);
            }
            CloseHandle(snap);
        }

        self.prev = next;
        out
    }
}

/// 返回 (cpu100ns, read, write, exe路径, 工作集MB)
unsafe fn read_one(pid: u32) -> Option<(u64, u64, u64, String, f64)> {
    let mut h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
    if h.is_null() {
        h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    }
    if h.is_null() {
        return None;
    }

    let mut c: FILETIME = std::mem::zeroed();
    let mut e: FILETIME = std::mem::zeroed();
    let mut k: FILETIME = std::mem::zeroed();
    let mut u: FILETIME = std::mem::zeroed();
    let mut cpu = 0u64;
    if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0 {
        let f = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        cpu = f(k) + f(u);
    }

    let mut io: IO_COUNTERS = std::mem::zeroed();
    let (mut rd, mut wr) = (0u64, 0u64);
    if GetProcessIoCounters(h, &mut io) != 0 {
        rd = io.ReadTransferCount;
        wr = io.WriteTransferCount;
    }

    let mut mem = 0.0;
    let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
    pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    if GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
        mem = pmc.WorkingSetSize as f64 / (1024.0 * 1024.0);
    }

    // 取可执行文件路径（用来找图标）
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let exe = if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    };

    CloseHandle(h);
    Some((cpu, rd, wr, exe, mem))
}

// ---------------------------------------------------------------- 列布局

const CLS: &str = "FennecProcs";

const HEAD_H: i32 = 26;
const ROW_H: i32 = 24;
const ROWS: i32 = 13;
const FOOT_H: i32 = 40;
const W: i32 = 640;

const X_ICON: i32 = 8;
const X_NAME: i32 = 30;
const W_NAME: i32 = 180;
const X_PID: i32 = 214;
const W_PID: i32 = 62;
const X_DOWN: i32 = 280;
const W_DOWN: i32 = 88;
const X_UP: i32 = 372;
const W_UP: i32 = 88;
const X_CPU: i32 = 464;
const W_CPU: i32 = 62;
const X_MEM: i32 = 530;
const W_MEM: i32 = 78;

const IDX_KILL: usize = 1;
const IDX_REFRESH: usize = 2;
const IDX_CLOSE: usize = 3;

struct View {
    hwnd: HWND,
    font: HFONT,
    font_small: HFONT,
    memdc: HDC,
    membmp: HBITMAP,
    memold: HGDIOBJ,
    sampler: Sampler,
    rows: Vec<ProcInfo>,
    key: SortKey,
    asc: bool,
    /// 选中的是"进程"本身（PID），不是行号
    sel_pid: u32,
    scroll: i32,
    hot: usize,
    /// 是否自动刷新
    auto: bool,
    icons: HashMap<String, HICON>,
}

static mut VIEW: *mut View = null_mut();

fn view() -> &'static mut View {
    unsafe { &mut *VIEW }
}

pub fn open(key: SortKey) {
    unsafe {
        // 已经开着就复用：只换排序规则，不重建窗口
        let existing = FindWindowW(wide(CLS).as_ptr(), std::ptr::null());
        if !existing.is_null() {
            let v = view();
            v.key = key;
            v.asc = key == SortKey::Name;
            resort(v);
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

        // 屏幕工作区正中
        let mut wa: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as *mut _, 0);

        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let client_h = HEAD_H + ROW_H * ROWS + FOOT_H;
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: W,
            bottom: client_h,
        };
        AdjustWindowRectEx(&mut rc, style, 0, WS_EX_TOPMOST);
        let win_w = rc.right - rc.left;
        let win_h = rc.bottom - rc.top;
        let x = wa.left + (wa.right - wa.left - win_w) / 2;
        let y = wa.top + (wa.bottom - wa.top - win_h) / 2;

        let title = wide("Fennec · 进程");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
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

        let boxed = Box::new(View {
            hwnd,
            font: null_mut(),
            font_small: null_mut(),
            memdc: null_mut(),
            membmp: null_mut(),
            memold: null_mut(),
            sampler: Sampler::new(),
            rows: Vec::new(),
            key,
            asc: key == SortKey::Name,
            sel_pid: 0,
            scroll: 0,
            hot: 0,
            auto: true,
            icons: HashMap::new(),
        });
        VIEW = Box::into_raw(boxed);

        let v = view();
        let face = wide("Microsoft YaHei UI");
        v.font = CreateFontW(
            -14, 0, 0, 0, 400, 0, 0, 0,
            DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        );
        v.font_small = CreateFontW(
            -12, 0, 0, 0, 400, 0, 0, 0,
            DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        );

        refresh();
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, 1, 1000, None);
    }
}

fn cmp_rows(a: &ProcInfo, b: &ProcInfo, key: SortKey) -> std::cmp::Ordering {
    let o = match key {
        SortKey::Name => a.name_lower.cmp(&b.name_lower),
        SortKey::Pid => a.pid.cmp(&b.pid),
        SortKey::Down => a.down_bps.partial_cmp(&b.down_bps).unwrap_or(std::cmp::Ordering::Equal),
        SortKey::Up => a.up_bps.partial_cmp(&b.up_bps).unwrap_or(std::cmp::Ordering::Equal),
        SortKey::Cpu => a.cpu.partial_cmp(&b.cpu).unwrap_or(std::cmp::Ordering::Equal),
        SortKey::Mem => a.mem_mb.partial_cmp(&b.mem_mb).unwrap_or(std::cmp::Ordering::Equal),
    };
    // 用 PID 兜底保证顺序稳定、不会每次刷新乱跳
    if o == std::cmp::Ordering::Equal {
        a.pid.cmp(&b.pid)
    } else {
        o
    }
}

fn resort(v: &mut View) {
    let key = v.key;
    let asc = v.asc;
    v.rows.sort_by(|a, b| {
        let o = cmp_rows(a, b, key);
        if asc {
            o
        } else {
            o.reverse()
        }
    });
}

fn refresh() {
    let v = view();
    let mut rows = v.sampler.sample();
    let key = v.key;
    let asc = v.asc;
    rows.sort_by(|a, b| {
        let o = cmp_rows(a, b, key);
        if asc { o } else { o.reverse() }
    });
    v.rows = rows;

    if v.sel_pid != 0 {
        match v.rows.iter().position(|p| p.pid == v.sel_pid) {
            Some(i) => {
                let i = i as i32;
                if i < v.scroll {
                    v.scroll = i;
                } else if i >= v.scroll + ROWS {
                    v.scroll = i - ROWS + 1;
                }
            }
            None => v.sel_pid = 0,
        }
    }

    unsafe {
        InvalidateRect(v.hwnd, std::ptr::null(), 0);
    }
}

fn sel_index(v: &View) -> i32 {
    if v.sel_pid == 0 {
        return -1;
    }
    v.rows
        .iter()
        .position(|p| p.pid == v.sel_pid)
        .map(|i| i as i32)
        .unwrap_or(-1)
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe fn icon_for(v: &mut View, exe: &str) -> HICON {
    if exe.is_empty() {
        return null_mut();
    }
    if let Some(&h) = v.icons.get(exe) {
        return h;
    }
    let p = wide(exe);
    let mut shfi: SHFILEINFOW = std::mem::zeroed();
    let r = SHGetFileInfoW(
        p.as_ptr(),
        0,
        &mut shfi,
        size_of::<SHFILEINFOW>() as u32,
        SHGFI_ICON | SHGFI_SMALLICON,
    );
    let h = if r != 0 { shfi.hIcon } else { null_mut() };
    v.icons.insert(exe.to_string(), h);
    h
}

unsafe fn draw(v: &mut View) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(v.hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(v.hwnd, &mut rc);
    let w = rc.right;
    let h = rc.bottom;

    if v.memdc.is_null() {
        v.memdc = CreateCompatibleDC(hdc);
        v.membmp = CreateCompatibleBitmap(hdc, w, h);
        v.memold = SelectObject(v.memdc, v.membmp as _);
    }
    let dc = v.memdc;

    let bg = CreateSolidBrush(rgb(28, 28, 30));
    FillRect(dc, &rc, bg);
    DeleteObject(bg as _);
    SetBkMode(dc, TRANSPARENT as i32);

    // 表头
    SetTextColor(dc, rgb(160, 160, 168));
    SelectObject(dc, v.font_small);
    let key = v.key;
    let arrow = |k: SortKey| -> &'static str {
        if k != key {
            ""
        } else if v.asc {
            " ▲"
        } else {
            " ▼"
        }
    };
    draw_text(dc, &format!("进程{}", arrow(SortKey::Name)), X_NAME, 0, W_NAME, HEAD_H);
    draw_text(dc, &format!("PID{}", arrow(SortKey::Pid)), X_PID, 0, W_PID, HEAD_H);
    draw_text(dc, &format!("↓{}", arrow(SortKey::Down)), X_DOWN, 0, W_DOWN, HEAD_H);
    draw_text(dc, &format!("↑{}", arrow(SortKey::Up)), X_UP, 0, W_UP, HEAD_H);
    draw_text(dc, &format!("CPU%{}", arrow(SortKey::Cpu)), X_CPU, 0, W_CPU, HEAD_H);
    draw_text(dc, &format!("内存MB{}", arrow(SortKey::Mem)), X_MEM, 0, W_MEM, HEAD_H);

    SelectObject(dc, v.font);

    let n = v.rows.len() as i32;
    let max_scroll = (n - ROWS).max(0);
    if v.scroll > max_scroll {
        v.scroll = max_scroll;
    }

    for r in 0..ROWS {
        let idx = r + v.scroll;
        if idx >= n {
            break;
        }
        let y = HEAD_H + r * ROW_H;
        let rowrect = RECT { left: 0, top: y, right: w, bottom: y + ROW_H };
        let pid = v.rows[idx as usize].pid;
        if pid == v.sel_pid {
            let sel = CreateSolidBrush(rgb(45, 75, 110));
            FillRect(dc, &rowrect, sel);
            DeleteObject(sel as _);
        }

        // 图标 + 名字
        let p_exe = v.rows[idx as usize].exe.clone();
        let hicon = icon_for(v, &p_exe);
        if !hicon.is_null() {
            DrawIconEx(dc, X_ICON, y + (ROW_H - 16) / 2, hicon, 16, 16, 0, null_mut(), 0x0003);
        }

        let p = &v.rows[idx as usize];
        SetTextColor(dc, rgb(226, 226, 232));
        draw_text(dc, &p.name, X_NAME, y, W_NAME, ROW_H);
        SetTextColor(dc, rgb(150, 150, 158));
        draw_text(dc, &p.pid.to_string(), X_PID, y, W_PID, ROW_H);

        SetTextColor(dc, rgb(126, 214, 140));
        draw_text(dc, &crate::net::fmt_rate(p.down_bps), X_DOWN, y, W_DOWN, ROW_H);
        SetTextColor(dc, rgb(240, 176, 88));
        draw_text(dc, &crate::net::fmt_rate(p.up_bps), X_UP, y, W_UP, ROW_H);
        SetTextColor(dc, rgb(150, 190, 235));
        draw_text(dc, &format!("{:.1}", p.cpu), X_CPU, y, W_CPU, ROW_H);
        SetTextColor(dc, rgb(190, 160, 220));
        draw_text(dc, &format!("{:.1}", p.mem_mb), X_MEM, y, W_MEM, ROW_H);
    }

    // 底部按钮
    let by = h - FOOT_H + 7;
    let bh = FOOT_H - 16;
    button(dc, v, IDX_KILL, 10, by, 100, bh, "结束进程", true);
    let toggle_label = if v.auto { "停止刷新" } else { "继续刷新" };
    button(dc, v, IDX_REFRESH, 118, by, 92, bh, toggle_label, false);
    button(dc, v, IDX_CLOSE, w - 90, by, 80, bh, "关闭", false);

    BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
    EndPaint(v.hwnd, &ps);
}

unsafe fn draw_text(dc: HDC, s: &str, x: i32, y: i32, w: i32, h: i32) {
    let t = wide(s);
    let mut r = RECT { left: x, top: y, right: x + w, bottom: y + h };
    DrawTextW(dc, t.as_ptr(), (t.len() - 1) as i32, &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
}

unsafe fn button(dc: HDC, v: &View, id: usize, x: i32, y: i32, w: i32, h: i32, label: &str, primary: bool) {
    let (bgc, fgc) = if v.hot == id {
        if primary { (rgb(180, 60, 60), rgb(255, 255, 255)) } else { (rgb(70, 70, 78), rgb(255, 255, 255)) }
    } else if primary {
        (rgb(120, 40, 40), rgb(245, 220, 220))
    } else {
        (rgb(52, 52, 58), rgb(210, 210, 216))
    };
    let b = CreateSolidBrush(bgc);
    let r = RECT { left: x, top: y, right: x + w, bottom: y + h };
    FillRect(dc, &r, b);
    DeleteObject(b as _);
    SetTextColor(dc, fgc);
    let mut tr = r;
    tr.left += 4;
    tr.right -= 4;
    let t = wide(label);
    DrawTextW(dc, t.as_ptr(), (t.len() - 1) as i32, &mut tr,
        DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX);
}

unsafe fn button_at(v: &View, x: i32, y: i32) -> usize {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(v.hwnd, &mut rc);
    let by = rc.bottom - FOOT_H + 7;
    let bh = FOOT_H - 16;
    if y < by || y > by + bh {
        return 0;
    }
    if x >= 10 && x <= 110 { return IDX_KILL; }
    if x >= 118 && x <= 210 { return IDX_REFRESH; }
    if x >= rc.right - 90 && x <= rc.right - 10 { return IDX_CLOSE; }
    0
}

/// 表头命中：返回点中的排序键
fn header_at(x: i32, y: i32) -> Option<SortKey> {
    if y < 0 || y >= HEAD_H {
        return None;
    }
    if x >= X_NAME && x < X_PID { return Some(SortKey::Name); }
    if x >= X_PID && x < X_DOWN { return Some(SortKey::Pid); }
    if x >= X_DOWN && x < X_UP { return Some(SortKey::Down); }
    if x >= X_UP && x < X_CPU { return Some(SortKey::Up); }
    if x >= X_CPU && x < X_MEM { return Some(SortKey::Cpu); }
    if x >= X_MEM { return Some(SortKey::Mem); }
    None
}

unsafe fn row_at(v: &View, y: i32) -> i32 {
    if y < HEAD_H {
        return -1;
    }
    let r = (y - HEAD_H) / ROW_H;
    if r < 0 || r >= ROWS {
        return -1;
    }
    let idx = r + v.scroll;
    if idx >= v.rows.len() as i32 {
        return -1;
    }
    idx
}

fn is_protected(pid: u32, name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(pid, 0 | 4)
        || n == "system"
        || n == "csrss.exe"
        || n == "wininit.exe"
        || n == "services.exe"
        || n == "lsass.exe"
        || n == "winlogon.exe"
        || n == "smss.exe"
        || pid == unsafe { GetCurrentProcessId() }
}

fn kill_selected() {
    let v = view();
    let idx = sel_index(v);
    if idx < 0 || idx as usize >= v.rows.len() {
        return;
    }
    let p = &v.rows[idx as usize];
    if is_protected(p.pid, &p.name) {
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
    let msg = wide(&format!("确定结束 {} (PID {}) 吗？\n未保存的数据会丢失。", p.name, p.pid));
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
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, p.pid);
        if !h.is_null() {
            if TerminateProcess(h, 1) == 0 {
                MessageBoxW(
                    v.hwnd,
                    wide("结束失败：权限不足（系统进程需要管理员）。").as_ptr(),
                    wide("Fennec").as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
            CloseHandle(h);
        } else {
            MessageBoxW(
                v.hwnd,
                wide("结束失败：无法打开进程（权限不足）。").as_ptr(),
                wide("Fennec").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    refresh();
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            draw(view());
            0
        }
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            if view().auto {
                refresh();
            }
            0
        }
        WM_MOUSEWHEEL => {
            let v = view();
            let delta = ((w >> 16) & 0xFFFF) as i16 as i32;
            v.scroll -= delta / 120 * 3;
            if v.scroll < 0 {
                v.scroll = 0;
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (l & 0xFFFF) as i16 as i32;
            let y = ((l >> 16) & 0xFFFF) as i16 as i32;
            let v = view();

            // 表头：点哪列按哪列排，再点同一列切换升降序
            if let Some(k) = header_at(x, y) {
                if v.key == k {
                    v.asc = !v.asc;
                } else {
                    v.key = k;
                    v.asc = k == SortKey::Name;
                }
                resort(v);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                return 0;
            }

            let b = button_at(v, x, y);
            if b == IDX_CLOSE {
                DestroyWindow(hwnd);
                return 0;
            } else if b == IDX_REFRESH {
                v.auto = !v.auto;
                if v.auto {
                    refresh();
                }
                SetForegroundWindow(hwnd);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            } else if b == IDX_KILL {
                SetForegroundWindow(hwnd);
                kill_selected();
            } else {
                let r = row_at(v, y);
                if r >= 0 {
                    v.sel_pid = v.rows[r as usize].pid;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            SetForegroundWindow(hwnd);
            kill_selected();
            0
        }
        WM_MOUSEMOVE => {
            let x = (l & 0xFFFF) as i16 as i32;
            let y = ((l >> 16) & 0xFFFF) as i16 as i32;
            let v = view();
            let b = button_at(v, x, y);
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
            if !v.font.is_null() { DeleteObject(v.font as _); }
            if !v.font_small.is_null() { DeleteObject(v.font_small as _); }
            for (_, h) in v.icons.iter() {
                if !h.is_null() {
                    DestroyIcon(*h);
                }
            }
            VIEW = null_mut();
            let _ = Box::from_raw(v as *mut View);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
