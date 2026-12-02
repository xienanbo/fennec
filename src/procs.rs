// 进程窗口：左键点小窗弹出，一个窗口同时展示四项指标，点表头切换排序。
//
// 关于"每进程网速"：Windows 没有免管理员权限的按进程网络字节接口
// （ETW 的 Kernel-Network 提供程序要提权）。这里用 GetProcessIoCounters 的
// 读写增量作为代理 —— socket 收发会走 I/O manager 计数，对联网进程基本准确，
// 但会把磁盘 I/O 也算进去。

use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::size_of;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::{
    SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON,
};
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
    pub ppid: u32,
    pub name: String,
    name_lower: String,
    pub exe: String,
    pub cpu: f64,
    pub mem_mb: f64,
    pub down_bps: f64,
    pub up_bps: f64,
}

/// 按父进程树合并成的一组（任务管理器的 "应用名 (N)" 那种折叠），
/// 组行上的四项指标是根进程及其全部子孙之和。
struct Group {
    /// 归并键：多进程簇 p:根PID，单进程名字组合并 n:名字。选区和展开状态用它。
    key: String,
    /// 根进程名小写，只用于按名称排序
    name_lower: String,
    name: String,
    exe: String,
    min_pid: u32,
    members: Vec<ProcInfo>,
    down_bps: f64,
    up_bps: f64,
    cpu: f64,
    mem_mb: f64,
}

/// 列表里的一行：组标题，或组内某个进程（单进程的组直接就是一行成员）。
#[derive(Clone, Copy)]
enum Line {
    Group(usize),
    Member(usize, usize),
}

/// 选中目标：组按归并键记住（成员增删不会丢），单个进程按 PID 记住。
#[derive(Clone, PartialEq)]
enum Sel {
    None,
    Pid(u32),
    Group(String),
}

// ---------------------------------------------------------------- 峰值统计

/// 单指标在滑动窗口内的最大值。单调队列：值从队尾到队头递减，队头就是窗口内最大值。
struct Peak {
    samples: VecDeque<(Instant, f64)>,
}

impl Peak {
    fn new() -> Self {
        Self {
            samples: VecDeque::new(),
        }
    }

    fn push(&mut self, now: Instant, v: f64, window: Duration) {
        if v > 0.0 {
            while let Some(&(_, back)) = self.samples.back() {
                if back <= v {
                    self.samples.pop_back();
                } else {
                    break;
                }
            }
            self.samples.push_back((now, v));
        }
        self.prune(now, window);
    }

    fn prune(&mut self, now: Instant, window: Duration) {
        while let Some(&(t, _)) = self.samples.front() {
            if now.duration_since(t) > window {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    fn max(&self) -> Option<(Instant, f64)> {
        self.samples.front().copied()
    }

    fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

/// 单进程在时间窗口内的四项峰值，以及用于显示的名字/图标。
struct PeakProc {
    pid: u32,
    name: String,
    exe: String,
    seen: Instant,
    down: Peak,
    up: Peak,
    cpu: Peak,
    mem: Peak,
}

#[derive(Clone, Copy)]
enum Metric {
    Down,
    Up,
    Cpu,
    Mem,
}

struct TileData {
    caption: &'static str,
    /// 峰值所属进程；0 = 该项没有数据
    pid: u32,
    name: String,
    exe: String,
    value: String,
    color: COLORREF,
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
                            ppid: pe.th32ParentProcessID,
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

const TILE_H: i32 = 70; // 顶部四张峰值卡片
const HEAD_H: i32 = 26;
const ROW_H: i32 = 24;
const ROWS: i32 = 13;
const FOOT_H: i32 = 40;
const W: i32 = 670;

const X_ICON: i32 = 8;
const X_NAME: i32 = 30;
// 组行：三角 + 图标 + 名字；展开后的成员行向右缩进
const X_CHEV: i32 = 6;
const X_ICON_GROUP: i32 = 20;
const X_NAME_GROUP: i32 = 40;
const X_ICON_MEMBER: i32 = 30;
const X_NAME_MEMBER: i32 = 50;
const W_NAME: i32 = 180;
const X_PID: i32 = 244;
const W_PID: i32 = 62;
const X_DOWN: i32 = 310;
const W_DOWN: i32 = 88;
const X_UP: i32 = 402;
const W_UP: i32 = 88;
const X_CPU: i32 = 494;
const W_CPU: i32 = 62;
const X_MEM: i32 = 560;
const W_MEM: i32 = 78;

const IDX_KILL: usize = 1;
const IDX_REFRESH: usize = 2;
const IDX_CLOSE: usize = 3;
const IDX_WINDOW: usize = 4;

const WINDOW_CHOICES: [u64; 3] = [1, 3, 5];

struct View {
    hwnd: HWND,
    font: HFONT,
    font_small: HFONT,
    font_big: HFONT,
    memdc: HDC,
    membmp: HBITMAP,
    memold: HGDIOBJ,
    sampler: Sampler,
    groups: Vec<Group>,
    lines: Vec<Line>,
    /// 展开状态按组名记住，采样重建分组时不会丢
    expanded: HashSet<String>,
    /// 各进程在时间窗口内的峰值；窗口关闭时随 View 一起释放
    peaks: HashMap<u32, PeakProc>,
    /// 峰值统计窗口（分钟）：1 / 3 / 5
    window_min: u64,
    key: SortKey,
    asc: bool,
    /// 选中的是组名或进程 PID，不是行号
    sel: Sel,
    scroll: i32,
    hot: usize,
    /// 是否自动刷新
    auto: bool,
    icons: HashMap<String, HICON>,
    /// 顶部卡片用的 32px 大图标
    icons_big: HashMap<String, HICON>,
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
        let client_h = TILE_H + HEAD_H + ROW_H * ROWS + FOOT_H;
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
            font_big: null_mut(),
            memdc: null_mut(),
            membmp: null_mut(),
            memold: null_mut(),
            sampler: Sampler::new(),
            groups: Vec::new(),
            lines: Vec::new(),
            expanded: HashSet::new(),
            peaks: HashMap::new(),
            window_min: 3,
            key,
            asc: key == SortKey::Name,
            sel: Sel::None,
            scroll: 0,
            hot: 0,
            auto: true,
            icons: HashMap::new(),
            icons_big: HashMap::new(),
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
        v.font_big = CreateFontW(
            -16, 0, 0, 0, 600, 0, 0, 0,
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

fn group_cmp(a: &Group, b: &Group, key: SortKey) -> std::cmp::Ordering {
    let o = match key {
        SortKey::Name => a.name_lower.cmp(&b.name_lower),
        SortKey::Pid => a.min_pid.cmp(&b.min_pid),
        SortKey::Down => a
            .down_bps
            .partial_cmp(&b.down_bps)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortKey::Up => a
            .up_bps
            .partial_cmp(&b.up_bps)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortKey::Cpu => a
            .cpu
            .partial_cmp(&b.cpu)
            .unwrap_or(std::cmp::Ordering::Equal),
        SortKey::Mem => a
            .mem_mb
            .partial_cmp(&b.mem_mb)
            .unwrap_or(std::cmp::Ordering::Equal),
    };
    // 名字兜底，保证顺序稳定
    if o == std::cmp::Ordering::Equal {
        a.name_lower.cmp(&b.name_lower)
    } else {
        o
    }
}

/// 组按合计排序，组内成员按各自数值排序
fn sort_groups(v: &mut View) {
    let key = v.key;
    let asc = v.asc;
    for g in &mut v.groups {
        g.members.sort_by(|a, b| {
            let o = cmp_rows(a, b, key);
            if asc { o } else { o.reverse() }
        });
    }
    v.groups.sort_by(|a, b| {
        let o = group_cmp(a, b, key);
        if asc { o } else { o.reverse() }
    });
}

fn resort(v: &mut View) {
    sort_groups(v);
    rebuild_lines(v);
}

/// 系统 / 外壳进程：沿 ParentProcessId 向上归并时遇到它们就停下。
/// 否则 explorer.exe 会把所有用户程序、services.exe 会把全部服务进程吞成一个大组。
fn is_anchor(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "explorer.exe"
            | "services.exe"
            | "svchost.exe"
            | "wininit.exe"
            | "winlogon.exe"
            | "lsass.exe"
            | "csrss.exe"
            | "smss.exe"
            | "fontdrvhost.exe"
            | "dwm.exe"
            | "sihost.exe"
            | "userinit.exe"
            | "system"
            | "registry"
    )
}

/// 进程的"应用根"：沿 ParentProcessId 往上，直到父进程不存在或落在系统/外壳进程上。
/// 另外，如果当前进程自己已经有子进程、且父进程名不同，就停在这里 ——
/// 一个多进程的子应用簇（如 WebView2、内嵌浏览器）算独立应用，任务管理器也是单独成组的。
/// 结果带记忆化，整轮归并接近 O(n)。
fn root_pid(
    pid: u32,
    tree: &HashMap<u32, (String, u32)>,
    has_children: &HashSet<u32>,
    memo: &mut HashMap<u32, u32>,
) -> u32 {
    if let Some(&r) = memo.get(&pid) {
        return r;
    }
    let mut path: Vec<u32> = Vec::new();
    let mut seen: HashSet<u32> = HashSet::new();
    let mut cur = pid;
    let root = loop {
        if let Some(&r) = memo.get(&cur) {
            break r;
        }
        if !seen.insert(cur) {
            break cur; // 防御自环/异常父链
        }
        path.push(cur);
        let Some((cur_name, ppid)) = tree.get(&cur) else {
            break cur;
        };
        if *ppid == cur {
            break cur;
        }
        match tree.get(ppid) {
            Some((pname, _)) if !is_anchor(pname) => {
                if has_children.contains(&cur) && pname != cur_name {
                    break cur; // 多进程子簇：不并入父组
                }
                cur = *ppid;
            }
            _ => break cur,
        }
    };
    for x in path {
        memo.insert(x, root);
    }
    root
}

/// 按父进程树把进程折叠成组：同一应用根（及其所有子孙）归一组，组行指标 = 成员之和。
/// 多进程簇按根 PID 分组，不同实例（如两个 WebView2 家族）各自成组，和任务管理器一致；
/// 单进程的同名根（如 83 个 svchost、多个 RuntimeBroker）按名字合并。
fn build_groups(v: &mut View, samples: Vec<ProcInfo>) {
    // pid -> (name_lower, ppid)，用来向上走父链
    let mut tree: HashMap<u32, (String, u32)> = HashMap::with_capacity(samples.len());
    // pid -> (显示名, exe 路径)，用来给组标题/图标取根进程的信息
    let mut info: HashMap<u32, (String, String)> = HashMap::with_capacity(samples.len());
    let mut has_children: HashSet<u32> = HashSet::new();
    for p in &samples {
        tree.insert(p.pid, (p.name_lower.clone(), p.ppid));
        info.insert(p.pid, (p.name.clone(), p.exe.clone()));
    }
    for p in &samples {
        if tree.contains_key(&p.ppid) {
            has_children.insert(p.ppid);
        }
    }

    let mut memo: HashMap<u32, u32> = HashMap::with_capacity(samples.len());
    let roots: Vec<u32> = samples
        .iter()
        .map(|p| root_pid(p.pid, &tree, &has_children, &mut memo))
        .collect();

    let mut cluster_size: HashMap<u32, usize> = HashMap::with_capacity(samples.len());
    for &r in &roots {
        *cluster_size.entry(r).or_insert(0) += 1;
    }

    let mut map: HashMap<String, Group> = HashMap::with_capacity(samples.len());
    for (p, root) in samples.into_iter().zip(roots) {
        let (root_name, root_exe) = info
            .get(&root)
            .cloned()
            .unwrap_or_else(|| (p.name.clone(), p.exe.clone()));
        let root_name_lower = tree
            .get(&root)
            .map(|t| t.0.clone())
            .unwrap_or_else(|| p.name_lower.clone());
        // 多进程簇按根 PID 分开；单进程按名字合并
        let key = if cluster_size.get(&root).copied().unwrap_or(0) > 1 {
            format!("p:{root}")
        } else {
            format!("n:{root_name_lower}")
        };

        if let Some(g) = map.get_mut(&key) {
            g.down_bps += p.down_bps;
            g.up_bps += p.up_bps;
            g.cpu += p.cpu;
            g.mem_mb += p.mem_mb;
            g.min_pid = g.min_pid.min(root);
            g.members.push(p);
        } else {
            map.insert(
                key.clone(),
                Group {
                    key,
                    name_lower: root_name_lower,
                    name: root_name,
                    exe: root_exe,
                    min_pid: root,
                    down_bps: p.down_bps,
                    up_bps: p.up_bps,
                    cpu: p.cpu,
                    mem_mb: p.mem_mb,
                    members: vec![p],
                },
            );
        }
    }
    v.groups = map.into_values().collect();
}

/// 由分组和展开状态生成可见行。只有 1 个成员的组不显示组标题，直接当普通进程行。
fn rebuild_lines(v: &mut View) {
    let mut lines = Vec::with_capacity(v.groups.len() + 16);
    for (gi, g) in v.groups.iter().enumerate() {
        if g.members.len() <= 1 {
            lines.push(Line::Member(gi, 0));
        } else {
            lines.push(Line::Group(gi));
            if v.expanded.contains(&g.key) {
                for mi in 0..g.members.len() {
                    lines.push(Line::Member(gi, mi));
                }
            }
        }
    }
    v.lines = lines;
}

fn selected_line(v: &View) -> Option<usize> {
    v.lines.iter().position(|&l| match (l, &v.sel) {
        (Line::Group(gi), Sel::Group(key)) => v.groups[gi].key == key.as_str(),
        (Line::Member(gi, mi), Sel::Pid(pid)) => v.groups[gi].members[mi].pid == *pid,
        _ => false,
    })
}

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
    rebuild_lines(v);
    unsafe {
        InvalidateRect(v.hwnd, std::ptr::null(), 0);
    }
}

/// 按窗口裁剪所有已记录进程的峰值（已退出进程的峰值也会在窗口过期后丢掉）。
fn prune_peaks(v: &mut View) {
    let now = Instant::now();
    let window = Duration::from_secs(v.window_min * 60);
    for t in v.peaks.values_mut() {
        t.down.prune(now, window);
        t.up.prune(now, window);
        t.cpu.prune(now, window);
        t.mem.prune(now, window);
    }
    v.peaks.retain(|_, t| {
        now.duration_since(t.seen) <= window
            || !t.down.is_empty()
            || !t.up.is_empty()
            || !t.cpu.is_empty()
            || !t.mem.is_empty()
    });
}

/// 把本次采样压进各进程的峰值队列。只在进程窗口打开、且列表自动刷新时调用。
fn update_peaks(v: &mut View, samples: &[ProcInfo]) {
    let now = Instant::now();
    let window = Duration::from_secs(v.window_min * 60);
    for p in samples {
        let t = v.peaks.entry(p.pid).or_insert_with(|| PeakProc {
            pid: p.pid,
            name: p.name.clone(),
            exe: p.exe.clone(),
            seen: now,
            down: Peak::new(),
            up: Peak::new(),
            cpu: Peak::new(),
            mem: Peak::new(),
        });
        t.name = p.name.clone();
        t.exe = p.exe.clone();
        t.seen = now;
        t.down.push(now, p.down_bps, window);
        t.up.push(now, p.up_bps, window);
        t.cpu.push(now, p.cpu, window);
        t.mem.push(now, p.mem_mb, window);
    }
    prune_peaks(v);
}

fn refresh() {
    let v = view();
    let samples = v.sampler.sample();
    update_peaks(v, &samples);
    build_groups(v, samples);
    sort_groups(v);
    rebuild_lines(v);

    if v.sel != Sel::None {
        match selected_line(v) {
            Some(i) => {
                let i = i as i32;
                if i < v.scroll {
                    v.scroll = i;
                } else if i >= v.scroll + ROWS {
                    v.scroll = i - ROWS + 1;
                }
            }
            None => v.sel = Sel::None,
        }
    }

    unsafe {
        InvalidateRect(v.hwnd, std::ptr::null(), 0);
    }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe fn icon_for(v: &mut View, exe: &str) -> HICON {
    icon_lookup(v, exe, false)
}

unsafe fn icon_for_big(v: &mut View, exe: &str) -> HICON {
    icon_lookup(v, exe, true)
}

unsafe fn icon_lookup(v: &mut View, exe: &str, big: bool) -> HICON {
    if exe.is_empty() {
        return null_mut();
    }
    let cache = if big { &mut v.icons_big } else { &mut v.icons };
    if let Some(&h) = cache.get(exe) {
        return h;
    }
    let p = wide(exe);
    let mut shfi: SHFILEINFOW = std::mem::zeroed();
    let flag = if big {
        SHGFI_ICON | SHGFI_LARGEICON
    } else {
        SHGFI_ICON | SHGFI_SMALLICON
    };
    let r = SHGetFileInfoW(
        p.as_ptr(),
        0,
        &mut shfi,
        size_of::<SHFILEINFOW>() as u32,
        flag,
    );
    let h = if r != 0 { shfi.hIcon } else { null_mut() };
    cache.insert(exe.to_string(), h);
    h
}

/// 在时间窗口内、所有进程里挑出该指标峰值最大的那个（并列时取最近一次峰值）。
fn best_peak<'a>(v: &'a View, m: Metric) -> Option<(&'a PeakProc, f64)> {
    let mut best: Option<(&'a PeakProc, f64, Instant)> = None;
    for t in v.peaks.values() {
        let p = match m {
            Metric::Down => &t.down,
            Metric::Up => &t.up,
            Metric::Cpu => &t.cpu,
            Metric::Mem => &t.mem,
        };
        if let Some((ts, val)) = p.max() {
            let better = match best {
                None => true,
                Some((_, bv, bts)) => val > bv || (val == bv && ts > bts),
            };
            if better {
                best = Some((t, val, ts));
            }
        }
    }
    best.map(|(t, val, _)| (t, val))
}

fn make_tile(v: &View, m: Metric, caption: &'static str, color: COLORREF) -> TileData {
    match best_peak(v, m) {
        Some((t, val)) if val > 0.0 => TileData {
            caption,
            pid: t.pid,
            name: t.name.clone(),
            exe: t.exe.clone(),
            value: match m {
                Metric::Down | Metric::Up => crate::net::fmt_rate(val),
                Metric::Cpu => format!("{:.1}%", val),
                Metric::Mem => format!("{:.1} MB", val),
            },
            color,
        },
        _ => TileData {
            caption,
            pid: 0,
            name: "—".to_string(),
            exe: String::new(),
            value: "—".to_string(),
            color,
        },
    }
}

fn current_tiles(v: &View) -> [TileData; 4] {
    [
        make_tile(v, Metric::Down, "最高下载", rgb(126, 214, 140)),
        make_tile(v, Metric::Up, "最高上传", rgb(240, 176, 88)),
        make_tile(v, Metric::Cpu, "最高 CPU", rgb(150, 190, 235)),
        make_tile(v, Metric::Mem, "最高内存", rgb(190, 160, 220)),
    ]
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

    // 顶部四张峰值卡片：图标 32px，一行四张
    let tiles = current_tiles(v);
    let sel_pid = match &v.sel {
        Sel::Pid(p) => *p,
        _ => 0,
    };
    let tm = 8;
    let tg = 8;
    let tile_w = (w - tm * 2 - tg * 3) / 4;
    for (i, t) in tiles.iter().enumerate() {
        let x = tm + i as i32 * (tile_w + tg);
        let card = RECT {
            left: x,
            top: 2,
            right: x + tile_w,
            bottom: TILE_H - 2,
        };
        let brush = CreateSolidBrush(rgb(36, 36, 40));
        FillRect(dc, &card, brush);
        DeleteObject(brush as _);
        if sel_pid != 0 && t.pid == sel_pid {
            let frame = CreateSolidBrush(rgb(80, 130, 190));
            FrameRect(dc, &card, frame);
            DeleteObject(frame as _);
        }

        let hicon = icon_for_big(v, &t.exe);
        if !hicon.is_null() {
            DrawIconEx(dc, x + 10, 18, hicon, 32, 32, 0, null_mut(), 0x0003);
        }

        SelectObject(dc, v.font_small);
        SetTextColor(dc, rgb(150, 150, 158));
        draw_text(dc, t.caption, x + 52, 2, tile_w - 58, 16);
        SelectObject(dc, v.font);
        SetTextColor(dc, rgb(238, 238, 244));
        draw_text(dc, &t.name, x + 52, 16, tile_w - 58, 21);
        SelectObject(dc, v.font_big);
        SetTextColor(dc, t.color);
        draw_text(dc, &t.value, x + 52, 37, tile_w - 58, 24);
    }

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
    draw_text(dc, &format!("进程{}", arrow(SortKey::Name)), X_NAME_GROUP, TILE_H, W_NAME, HEAD_H);
    draw_text(dc, &format!("PID{}", arrow(SortKey::Pid)), X_PID, TILE_H, W_PID, HEAD_H);
    draw_text(dc, &format!("↓{}", arrow(SortKey::Down)), X_DOWN, TILE_H, W_DOWN, HEAD_H);
    draw_text(dc, &format!("↑{}", arrow(SortKey::Up)), X_UP, TILE_H, W_UP, HEAD_H);
    draw_text(dc, &format!("CPU%{}", arrow(SortKey::Cpu)), X_CPU, TILE_H, W_CPU, HEAD_H);
    draw_text(dc, &format!("内存MB{}", arrow(SortKey::Mem)), X_MEM, TILE_H, W_MEM, HEAD_H);

    SelectObject(dc, v.font);

    let n = v.lines.len() as i32;
    let max_scroll = (n - ROWS).max(0);
    if v.scroll > max_scroll {
        v.scroll = max_scroll;
    }
    let sel_idx = selected_line(v).map(|i| i as i32).unwrap_or(-1);

    for r in 0..ROWS {
        let idx = r + v.scroll;
        if idx >= n {
            break;
        }
        let y = TILE_H + HEAD_H + r * ROW_H;
        let rowrect = RECT { left: 0, top: y, right: w, bottom: y + ROW_H };
        if idx == sel_idx {
            let sel = CreateSolidBrush(rgb(45, 75, 110));
            FillRect(dc, &rowrect, sel);
            DeleteObject(sel as _);
        }

        match v.lines[idx as usize] {
            // 组标题：三角 + 图标 + "名字 (N)"，四项指标是成员之和
            Line::Group(gi) => {
                let (name, count, exe, down, up, cpu, mem, is_open) = {
                    let g = &v.groups[gi];
                    (
                        g.name.clone(),
                        g.members.len(),
                        g.exe.clone(),
                        g.down_bps,
                        g.up_bps,
                        g.cpu,
                        g.mem_mb,
                        v.expanded.contains(&g.key),
                    )
                };

                SetTextColor(dc, rgb(150, 150, 158));
                draw_text(
                    dc,
                    if is_open { "▼" } else { "▶" },
                    X_CHEV,
                    y,
                    14,
                    ROW_H,
                );

                let hicon = icon_for(v, &exe);
                if !hicon.is_null() {
                    DrawIconEx(
                        dc,
                        X_ICON_GROUP,
                        y + (ROW_H - 16) / 2,
                        hicon,
                        16,
                        16,
                        0,
                        null_mut(),
                        0x0003,
                    );
                }

                SetTextColor(dc, rgb(238, 238, 244));
                draw_text(
                    dc,
                    &format!("{} ({})", name, count),
                    X_NAME_GROUP,
                    y,
                    X_PID - X_NAME_GROUP - 4,
                    ROW_H,
                );
                // 组没有单一 PID，PID 列留空

                SetTextColor(dc, rgb(126, 214, 140));
                draw_text(dc, &crate::net::fmt_rate(down), X_DOWN, y, W_DOWN, ROW_H);
                SetTextColor(dc, rgb(240, 176, 88));
                draw_text(dc, &crate::net::fmt_rate(up), X_UP, y, W_UP, ROW_H);
                SetTextColor(dc, rgb(150, 190, 235));
                draw_text(dc, &format!("{:.1}", cpu), X_CPU, y, W_CPU, ROW_H);
                SetTextColor(dc, rgb(190, 160, 220));
                draw_text(dc, &format!("{:.1}", mem), X_MEM, y, W_MEM, ROW_H);
            }
            // 组内成员：展开后缩进显示
            Line::Member(gi, mi) => {
                let multi = v.groups[gi].members.len() > 1;
                let (pid, name, exe, down, up, cpu, mem) = {
                    let p = &v.groups[gi].members[mi];
                    (
                        p.pid,
                        p.name.clone(),
                        p.exe.clone(),
                        p.down_bps,
                        p.up_bps,
                        p.cpu,
                        p.mem_mb,
                    )
                };
                let (ix, nx) = if multi {
                    (X_ICON_MEMBER, X_NAME_MEMBER)
                } else {
                    (X_ICON_GROUP, X_NAME_GROUP)
                };

                let hicon = icon_for(v, &exe);
                if !hicon.is_null() {
                    DrawIconEx(dc, ix, y + (ROW_H - 16) / 2, hicon, 16, 16, 0, null_mut(), 0x0003);
                }

                SetTextColor(dc, rgb(226, 226, 232));
                draw_text(dc, &name, nx, y, X_PID - nx - 4, ROW_H);
                SetTextColor(dc, rgb(150, 150, 158));
                draw_text(dc, &pid.to_string(), X_PID, y, W_PID, ROW_H);

                SetTextColor(dc, rgb(126, 214, 140));
                draw_text(dc, &crate::net::fmt_rate(down), X_DOWN, y, W_DOWN, ROW_H);
                SetTextColor(dc, rgb(240, 176, 88));
                draw_text(dc, &crate::net::fmt_rate(up), X_UP, y, W_UP, ROW_H);
                SetTextColor(dc, rgb(150, 190, 235));
                draw_text(dc, &format!("{:.1}", cpu), X_CPU, y, W_CPU, ROW_H);
                SetTextColor(dc, rgb(190, 160, 220));
                draw_text(dc, &format!("{:.1}", mem), X_MEM, y, W_MEM, ROW_H);
            }
        }
    }

    // 底部按钮
    let by = h - FOOT_H + 7;
    let bh = FOOT_H - 16;
    button(dc, v, IDX_KILL, 10, by, 100, bh, "结束进程", true);
    let toggle_label = if v.auto { "停止刷新" } else { "继续刷新" };
    button(dc, v, IDX_REFRESH, 118, by, 92, bh, toggle_label, false);
    let win_label = format!("窗口 {} 分钟", v.window_min);
    button(dc, v, IDX_WINDOW, 218, by, 104, bh, &win_label, false);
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
    if x >= 218 && x <= 322 { return IDX_WINDOW; }
    if x >= rc.right - 90 && x <= rc.right - 10 { return IDX_CLOSE; }
    0
}

/// 表头命中：返回点中的排序键
fn header_at(x: i32, y: i32) -> Option<SortKey> {
    let y = y - TILE_H;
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

/// 顶部四张卡片的命中测试：返回卡片下标。
fn tile_at(v: &View, x: i32, y: i32) -> Option<usize> {
    if y < 0 || y >= TILE_H {
        return None;
    }
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetClientRect(v.hwnd, &mut rc);
    }
    let tm = 8;
    let tg = 8;
    let tile_w = (rc.right - tm * 2 - tg * 3) / 4;
    if tile_w <= 0 {
        return None;
    }
    let rel = x - tm;
    if rel < 0 || rel >= 4 * tile_w + 3 * tg {
        return None;
    }
    let i = rel / (tile_w + tg);
    if i >= 4 || rel - i * (tile_w + tg) >= tile_w {
        return None;
    }
    Some(i as usize)
}

fn pid_alive(v: &View, pid: u32) -> bool {
    v.groups
        .iter()
        .any(|g| g.members.iter().any(|p| p.pid == pid))
}

/// 选中某个进程；如果它在折叠的组里就自动展开，并滚动到那一行。
fn select_pid(v: &mut View, pid: u32) {
    for gi in 0..v.groups.len() {
        if v.groups[gi].members.iter().any(|p| p.pid == pid) {
            if v.groups[gi].members.len() > 1 {
                let key = v.groups[gi].key.clone();
                if v.expanded.insert(key) {
                    rebuild_lines(v);
                }
            }
            v.sel = Sel::Pid(pid);
            if let Some(i) = selected_line(v) {
                let i = i as i32;
                if i < v.scroll {
                    v.scroll = i;
                } else if i >= v.scroll + ROWS {
                    v.scroll = i - ROWS + 1;
                }
            }
            return;
        }
    }
}

unsafe fn row_at(v: &View, y: i32) -> i32 {
    if y < TILE_H + HEAD_H {
        return -1;
    }
    let r = (y - TILE_H - HEAD_H) / ROW_H;
    if r < 0 || r >= ROWS {
        return -1;
    }
    let idx = r + v.scroll;
    if idx >= v.lines.len() as i32 {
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
        || n == "svchost.exe" // 一组几十个服务宿主，误杀会拖垮系统
        || n == "lsass.exe"
        || n == "winlogon.exe"
        || n == "smss.exe"
        || pid == unsafe { GetCurrentProcessId() }
}

fn kill_selected() {
    let v = view();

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
        // 用户主动结束的进程，把它的峰值也从卡片统计里清掉
        for (pid, _) in &targets {
            v.peaks.remove(pid);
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

            // 顶部峰值卡片：点一下选中对应进程（进程已退出就忽略）
            if let Some(ti) = tile_at(v, x, y) {
                let pid = current_tiles(v)[ti].pid;
                if pid != 0 && pid_alive(v, pid) {
                    select_pid(v, pid);
                    SetForegroundWindow(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                return 0;
            }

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
            } else if b == IDX_WINDOW {
                let i = WINDOW_CHOICES
                    .iter()
                    .position(|&x| x == v.window_min)
                    .unwrap_or(1);
                v.window_min = WINDOW_CHOICES[(i + 1) % WINDOW_CHOICES.len()];
                prune_peaks(v);
                SetForegroundWindow(hwnd);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            } else if b == IDX_KILL {
                SetForegroundWindow(hwnd);
                kill_selected();
            } else {
                let r = row_at(v, y);
                if r >= 0 {
                    match v.lines[r as usize] {
                        // 点组标题左边的三角：展开/折叠；点组标题其他地方：选中整组
                        Line::Group(gi) => {
                            if x < X_ICON_GROUP {
                                toggle_group(v, gi);
                            } else {
                                v.sel = Sel::Group(v.groups[gi].key.clone());
                                InvalidateRect(hwnd, std::ptr::null(), 0);
                            }
                        }
                        Line::Member(gi, mi) => {
                            v.sel = Sel::Pid(v.groups[gi].members[mi].pid);
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        }
                    }
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let x = (l & 0xFFFF) as i16 as i32;
            let y = ((l >> 16) & 0xFFFF) as i16 as i32;
            let v = view();
            SetForegroundWindow(hwnd);
            // 卡片上双击不结束进程（单击已经选中），避免误杀
            if y < TILE_H {
                return 0;
            }
            let r = row_at(v, y);
            // 组标题名字区域双击 = 展开/折叠（三角本身单击已切换，双击那里不再重复切）；
            // 进程行上双击仍是结束进程
            if r >= 0 {
                if let Line::Group(gi) = v.lines[r as usize] {
                    if x >= X_ICON_GROUP {
                        toggle_group(v, gi);
                    }
                    return 0;
                }
            }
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
            if !v.font_big.is_null() { DeleteObject(v.font_big as _); }
            for (_, h) in v.icons.iter() {
                if !h.is_null() {
                    DestroyIcon(*h);
                }
            }
            for (_, h) in v.icons_big.iter() {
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
