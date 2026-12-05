//! 进程列表的纯数据模型：分组、排序、展开行、峰值统计。
//!
//! 这一层不碰 HWND / GDI，输入是采样结果，输出是可直接绘制的数据结构；
//! 分组与排序逻辑因此可以单元测试。

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::COLORREF;

use crate::metrics::procs::ProcInfo;
use crate::metrics::rate::fmt_rate;
use crate::theme;
use crate::util::gdi::color;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Pid,
    Down,
    Up,
    Cpu,
    Mem,
}

// ---------------------------------------------------------------- 分组

/// 按父进程树合并成的一组（任务管理器的 "应用名 (N)" 那种折叠），
/// 组行上的四项指标是根进程及其全部子孙之和。
pub struct Group {
    /// 归并键：多进程簇 p:根PID，单进程名字组合并 n:名字。选区和展开状态用它。
    pub key: String,
    /// 根进程名小写，只用于按名称排序
    pub name_lower: String,
    pub name: String,
    pub exe: String,
    pub min_pid: u32,
    pub members: Vec<ProcInfo>,
    pub down_bps: f64,
    pub up_bps: f64,
    pub cpu: f64,
    pub mem_mb: f64,
}

/// 列表里的一行：组标题，或组内某个进程（单进程的组直接就是一行成员）。
#[derive(Clone, Copy)]
pub enum Line {
    Group(usize),
    Member(usize, usize),
}

/// 选中目标：组按归并键记住（成员增删不会丢），单个进程按 PID 记住。
#[derive(Clone, PartialEq)]
pub enum Sel {
    None,
    Pid(u32),
    Group(String),
}

#[derive(Clone, Copy)]
pub enum Metric {
    Down,
    Up,
    Cpu,
    Mem,
}

// ---------------------------------------------------------------- 峰值统计

/// 单指标在滑动窗口内的最大值。单调队列：值从队尾到队头递减，队头就是窗口内最大值。
pub struct Peak {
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

/// 一个应用（父进程组）在时间窗口内的四项峰值，以及用于显示的名字/图标。
/// 峰值按组统计：每秒把整棵进程树的合计值压进队列，取窗口内的最大值，
/// 所以卡片体现的是「哪个应用」而不是组里某个子进程。
pub struct PeakGroup {
    pub key: String,
    pub name: String,
    pub exe: String,
    pub count: usize,
    pub seen: Instant,
    down: Peak,
    up: Peak,
    cpu: Peak,
    mem: Peak,
}

pub struct TileData {
    pub caption: &'static str,
    /// 峰值所属应用（父进程组）的归并键；空 = 该项没有数据
    pub key: String,
    pub name: String,
    pub exe: String,
    pub value: String,
    pub color: COLORREF,
}

// ---------------------------------------------------------------- 排序

fn cmp_f64(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

impl SortKey {
    fn cmp_rows(self, a: &ProcInfo, b: &ProcInfo) -> Ordering {
        match self {
            SortKey::Name => a.name_lower.cmp(&b.name_lower),
            SortKey::Pid => a.pid.cmp(&b.pid),
            SortKey::Down => cmp_f64(a.down_bps, b.down_bps),
            SortKey::Up => cmp_f64(a.up_bps, b.up_bps),
            SortKey::Cpu => cmp_f64(a.cpu, b.cpu),
            SortKey::Mem => cmp_f64(a.mem_mb, b.mem_mb),
        }
    }

    fn cmp_groups(self, a: &Group, b: &Group) -> Ordering {
        match self {
            SortKey::Name => a.name_lower.cmp(&b.name_lower),
            SortKey::Pid => a.min_pid.cmp(&b.min_pid),
            SortKey::Down => cmp_f64(a.down_bps, b.down_bps),
            SortKey::Up => cmp_f64(a.up_bps, b.up_bps),
            SortKey::Cpu => cmp_f64(a.cpu, b.cpu),
            SortKey::Mem => cmp_f64(a.mem_mb, b.mem_mb),
        }
    }
}

/// 组按合计排序，组内成员按各自数值排序；数值相同时用 PID/名字兜底保证稳定。
pub fn sort_groups(groups: &mut [Group], key: SortKey, asc: bool) {
    for g in groups.iter_mut() {
        g.members.sort_by(|a, b| {
            let mut o = key.cmp_rows(a, b);
            if o == Ordering::Equal {
                o = a.pid.cmp(&b.pid);
            }
            if asc {
                o
            } else {
                o.reverse()
            }
        });
    }
    groups.sort_by(|a, b| {
        let mut o = key.cmp_groups(a, b);
        if o == Ordering::Equal {
            o = a.name_lower.cmp(&b.name_lower);
        }
        if asc {
            o
        } else {
            o.reverse()
        }
    });
}

// ---------------------------------------------------------------- 分组算法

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
///
/// `memo` 按样本下标存根 PID；走父链时用 `pid -> 下标` 直接索引，避免为每个进程
/// 克隆名字/父 PID。
fn root_pid(
    start: usize,
    samples: &[ProcInfo],
    idx_of: &HashMap<u32, usize>,
    has_children: &[bool],
    memo: &mut [Option<u32>],
) -> u32 {
    if let Some(r) = memo[start] {
        return r;
    }
    let mut path: Vec<usize> = Vec::new();
    let mut seen: HashSet<u32> = HashSet::new();
    let mut cur = start;
    let root = loop {
        if let Some(r) = memo[cur] {
            break r;
        }
        let pid = samples[cur].pid;
        if !seen.insert(pid) {
            break pid; // 防御自环/异常父链
        }
        path.push(cur);
        let ppid = samples[cur].ppid;
        if ppid == pid {
            break pid;
        }
        match idx_of.get(&ppid) {
            Some(&pi) if !is_anchor(&samples[pi].name_lower) => {
                if has_children[cur] && samples[pi].name_lower != samples[cur].name_lower {
                    break pid; // 多进程子簇：不并入父组
                }
                cur = pi;
            }
            _ => break pid,
        }
    };
    for i in path {
        memo[i] = Some(root);
    }
    root
}

/// 按父进程树把进程折叠成组：同一应用根（及其所有子孙）归一组，组行指标 = 成员之和。
/// 多进程簇按根 PID 分组，不同实例（如两个 WebView2 家族）各自成组，和任务管理器一致；
/// 单进程的同名根（如 83 个 svchost、多个 RuntimeBroker）按名字合并。
pub fn build_groups(samples: Vec<ProcInfo>) -> Vec<Group> {
    let n = samples.len();
    let mut idx_of: HashMap<u32, usize> = HashMap::with_capacity(n);
    for (i, p) in samples.iter().enumerate() {
        idx_of.insert(p.pid, i);
    }
    let mut has_children = vec![false; n];
    for p in &samples {
        if let Some(&pi) = idx_of.get(&p.ppid) {
            has_children[pi] = true;
        }
    }

    let mut memo: Vec<Option<u32>> = vec![None; n];
    let mut roots: Vec<u32> = Vec::with_capacity(n);
    for i in 0..n {
        roots.push(root_pid(i, &samples, &idx_of, &has_children, &mut memo));
    }

    let mut cluster_size: HashMap<u32, usize> = HashMap::with_capacity(n);
    for &r in &roots {
        *cluster_size.entry(r).or_insert(0) += 1;
    }

    let mut groups: Vec<Group> = Vec::new();
    let mut group_of: Vec<usize> = Vec::with_capacity(n);
    let mut root_map: HashMap<u32, usize> = HashMap::new();
    let mut name_map: HashMap<String, usize> = HashMap::new();

    for i in 0..n {
        let root = roots[i];
        let gi;
        if cluster_size.get(&root).copied().unwrap_or(0) > 1 {
            // 多进程簇：每个根实例独立成组
            if let Some(&g) = root_map.get(&root) {
                gi = g;
            } else {
                let (name, exe, name_lower) = match idx_of.get(&root) {
                    Some(&ri) => (
                        samples[ri].name.clone(),
                        samples[ri].exe.clone(),
                        samples[ri].name_lower.clone(),
                    ),
                    None => (
                        samples[i].name.clone(),
                        samples[i].exe.clone(),
                        samples[i].name_lower.clone(),
                    ),
                };
                gi = groups.len();
                groups.push(Group {
                    key: format!("p:{root}"),
                    name_lower,
                    name,
                    exe,
                    min_pid: root,
                    members: Vec::new(),
                    down_bps: 0.0,
                    up_bps: 0.0,
                    cpu: 0.0,
                    mem_mb: 0.0,
                });
                root_map.insert(root, gi);
            }
        } else {
            // 单进程：同名根合并
            let ri = idx_of.get(&root).copied().unwrap_or(i);
            let name_lower = samples[ri].name_lower.as_str();
            if let Some(&g) = name_map.get(name_lower) {
                gi = g;
            } else {
                gi = groups.len();
                groups.push(Group {
                    key: format!("n:{name_lower}"),
                    name_lower: name_lower.to_string(),
                    name: samples[ri].name.clone(),
                    exe: samples[ri].exe.clone(),
                    min_pid: root,
                    members: Vec::new(),
                    down_bps: 0.0,
                    up_bps: 0.0,
                    cpu: 0.0,
                    mem_mb: 0.0,
                });
                name_map.insert(name_lower.to_string(), gi);
            }
        }

        groups[gi].min_pid = groups[gi].min_pid.min(root);
        group_of.push(gi);
    }

    for (p, gi) in samples.into_iter().zip(group_of) {
        let g = &mut groups[gi];
        g.down_bps += p.down_bps;
        g.up_bps += p.up_bps;
        g.cpu += p.cpu;
        g.mem_mb += p.mem_mb;
        g.members.push(p);
    }

    groups
}

/// 由分组和展开状态生成可见行。只有 1 个成员的组不显示组标题，直接当普通进程行。
pub fn rebuild_lines(groups: &[Group], expanded: &HashSet<String>) -> Vec<Line> {
    let mut lines = Vec::with_capacity(groups.len() + 16);
    for (gi, g) in groups.iter().enumerate() {
        if g.members.len() <= 1 {
            lines.push(Line::Member(gi, 0));
        } else {
            lines.push(Line::Group(gi));
            if expanded.contains(&g.key) {
                for mi in 0..g.members.len() {
                    lines.push(Line::Member(gi, mi));
                }
            }
        }
    }
    lines
}

pub fn selected_line(lines: &[Line], groups: &[Group], sel: &Sel) -> Option<usize> {
    lines.iter().position(|&l| match (l, sel) {
        (Line::Group(gi), Sel::Group(key)) => groups[gi].key == *key,
        (Line::Member(gi, mi), Sel::Pid(pid)) => groups[gi].members[mi].pid == *pid,
        _ => false,
    })
}

// ---------------------------------------------------------------- 峰值

/// 把各应用（父进程组）本次采样的合计值压进峰值队列。
/// 只在进程窗口打开、且列表自动刷新时调用。
pub fn update_peaks(groups: &[Group], peaks: &mut HashMap<String, PeakGroup>, window: Duration) {
    let now = Instant::now();
    for g in groups {
        let t = peaks.entry(g.key.clone()).or_insert_with(|| PeakGroup {
            key: g.key.clone(),
            name: g.name.clone(),
            exe: g.exe.clone(),
            count: g.members.len(),
            seen: now,
            down: Peak::new(),
            up: Peak::new(),
            cpu: Peak::new(),
            mem: Peak::new(),
        });
        t.name = g.name.clone();
        t.exe = g.exe.clone();
        t.count = g.members.len();
        t.seen = now;
        t.down.push(now, g.down_bps, window);
        t.up.push(now, g.up_bps, window);
        t.cpu.push(now, g.cpu, window);
        t.mem.push(now, g.mem_mb, window);
    }
    prune_peaks(peaks, window);
}

/// 按窗口裁剪所有已记录应用的峰值（应用退出后峰值仍保留到窗口过期）。
pub fn prune_peaks(peaks: &mut HashMap<String, PeakGroup>, window: Duration) {
    let now = Instant::now();
    for t in peaks.values_mut() {
        t.down.prune(now, window);
        t.up.prune(now, window);
        t.cpu.prune(now, window);
        t.mem.prune(now, window);
    }
    peaks.retain(|_, t| {
        now.duration_since(t.seen) <= window
            || !t.down.is_empty()
            || !t.up.is_empty()
            || !t.cpu.is_empty()
            || !t.mem.is_empty()
    });
}

/// 在时间窗口内、所有应用（父进程组）里挑出该指标峰值最大的那个（并列时取最近一次峰值）。
fn best_peak<'a>(peaks: &'a HashMap<String, PeakGroup>, m: Metric) -> Option<(&'a PeakGroup, f64)> {
    let mut best: Option<(&PeakGroup, f64, Instant)> = None;
    for t in peaks.values() {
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

fn make_tile(peaks: &HashMap<String, PeakGroup>, m: Metric, caption: &'static str, c: COLORREF) -> TileData {
    match best_peak(peaks, m) {
        Some((t, val)) if val > 0.0 => TileData {
            caption,
            key: t.key.clone(),
            // 多进程应用显示 "根进程名 (N)"，和列表里的父行一致
            name: if t.count > 1 {
                format!("{} ({})", t.name, t.count)
            } else {
                t.name.clone()
            },
            exe: t.exe.clone(),
            value: match m {
                Metric::Down | Metric::Up => fmt_rate(val),
                Metric::Cpu => format!("{:.1}%", val),
                Metric::Mem => format!("{:.1} MB", val),
            },
            color: c,
        },
        _ => TileData {
            caption,
            key: String::new(),
            name: "—".to_string(),
            exe: String::new(),
            value: "—".to_string(),
            color: c,
        },
    }
}

pub fn current_tiles(peaks: &HashMap<String, PeakGroup>) -> [TileData; 4] {
    [
        make_tile(peaks, Metric::Down, "最高下载", color(theme::DOWN)),
        make_tile(peaks, Metric::Up, "最高上传", color(theme::UP)),
        make_tile(peaks, Metric::Cpu, "最高 CPU", color(theme::CPU)),
        make_tile(peaks, Metric::Mem, "最高内存", color(theme::MEM)),
    ]
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, ppid: u32, name: &str) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            name: name.to_string(),
            name_lower: name.to_lowercase(),
            exe: format!("C:\\{name}"),
            cpu: 0.0,
            mem_mb: 0.0,
            down_bps: 0.0,
            up_bps: 0.0,
        }
    }

    fn with_io(mut p: ProcInfo, down: f64, up: f64) -> ProcInfo {
        p.down_bps = down;
        p.up_bps = up;
        p
    }

    #[test]
    fn children_fold_into_root_and_metrics_sum() {
        let groups = build_groups(vec![
            with_io(proc(100, 1, "app.exe"), 100.0, 10.0),
            with_io(proc(101, 100, "helper.exe"), 50.0, 5.0),
        ]);
        assert_eq!(groups.len(), 1);
        let g = &groups[0];
        assert_eq!(g.key, "p:100");
        assert_eq!(g.name, "app.exe");
        assert_eq!(g.members.len(), 2);
        assert_eq!(g.down_bps, 150.0);
        assert_eq!(g.up_bps, 15.0);
        assert_eq!(g.min_pid, 100);
    }

    #[test]
    fn shell_anchor_stops_walk() {
        let groups = build_groups(vec![
            proc(200, 1, "explorer.exe"),
            proc(201, 200, "app.exe"),
        ]);
        assert_eq!(groups.len(), 2);
        let app = groups.iter().find(|g| g.name == "app.exe").unwrap();
        assert_eq!(app.key, "n:app.exe");
        assert_eq!(app.members.len(), 1);
    }

    #[test]
    fn multi_process_subcluster_splits_from_parent() {
        // child 自己也有子进程、且父进程名不同 → 子簇独立成组
        let groups = build_groups(vec![
            proc(300, 1, "parent.exe"),
            proc(301, 300, "webview.exe"),
            proc(302, 301, "renderer.exe"),
        ]);
        let parent = groups.iter().find(|g| g.name == "parent.exe").unwrap();
        let wv = groups.iter().find(|g| g.name == "webview.exe").unwrap();
        assert_eq!(parent.members.len(), 1);
        assert_eq!(wv.members.len(), 2);
        assert!(wv.key.starts_with("p:301"));
    }

    #[test]
    fn same_name_single_processes_merge() {
        let groups = build_groups(vec![
            proc(400, 1, "RuntimeBroker.exe"),
            proc(401, 1, "RuntimeBroker.exe"),
        ]);
        assert_eq!(groups.len(), 1);
        let g = &groups[0];
        assert_eq!(g.key, "n:runtimebroker.exe");
        assert_eq!(g.members.len(), 2);
        assert_eq!(g.min_pid, 400);
    }

    #[test]
    fn sorting_orders_groups_and_members() {
        let mut groups = build_groups(vec![
            with_io(proc(500, 1, "a.exe"), 10.0, 0.0),
            with_io(proc(501, 1, "b.exe"), 30.0, 0.0),
            with_io(proc(600, 1, "c.exe"), 20.0, 0.0),
            with_io(proc(601, 600, "d.exe"), 40.0, 0.0),
        ]);
        sort_groups(&mut groups, SortKey::Down, false);
        // c 组合计 60 > b 30 > a 10
        assert_eq!(groups[0].name, "c.exe");
        assert_eq!(groups[1].name, "b.exe");
        assert_eq!(groups[2].name, "a.exe");
        // 组内按下载降序：d(40) 在 c(20) 前
        assert_eq!(groups[0].members[0].name, "d.exe");
        assert_eq!(groups[0].members[1].name, "c.exe");
    }

    #[test]
    fn expanded_group_emits_member_lines() {
        let groups = build_groups(vec![
            proc(700, 1, "app.exe"),
            proc(701, 700, "helper.exe"),
        ]);
        let empty = HashSet::new();
        let lines = rebuild_lines(&groups, &empty);
        assert_eq!(lines.len(), 1);
        assert!(matches!(lines[0], Line::Group(0)));

        let mut expanded = HashSet::new();
        expanded.insert(groups[0].key.clone());
        let lines = rebuild_lines(&groups, &expanded);
        assert_eq!(lines.len(), 3);
        assert!(matches!(lines[1], Line::Member(0, _)));
    }

    #[test]
    fn peak_keeps_window_maximum() {
        let now = Instant::now();
        let window = Duration::from_secs(10);
        let mut p = Peak::new();
        p.push(now, 5.0, window);
        p.push(now, 9.0, window);
        p.push(now, 3.0, window);
        assert_eq!(p.max().map(|(_, v)| v), Some(9.0));
    }
}
