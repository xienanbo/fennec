// 流量采集：GetIfTable2 一次系统调用拿回所有网卡累计字节数。
// 不用 WMI / PDH —— 那两个单次查询要几十毫秒 CPU，这里只要几十微秒。

use std::time::Instant;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
};

const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_IEEE80211: u32 = 71;
const IF_TYPE_WWANPP: u32 = 243;
const IF_TYPE_WWANPP2: u32 = 244;
const IF_OPER_STATUS_UP: i32 = 1;

fn is_realtime_nic(row: &MIB_IF_ROW2) -> bool {
    let ok_type = matches!(
        row.Type,
        IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211 | IF_TYPE_WWANPP | IF_TYPE_WWANPP2
    );
    ok_type && (row.OperStatus as i32) == IF_OPER_STATUS_UP
}

fn alias_of(row: &MIB_IF_ROW2) -> String {
    let mut end = row.Alias.len();
    for (i, &c) in row.Alias.iter().enumerate() {
        if c == 0 {
            end = i;
            break;
        }
    }
    String::from_utf16_lossy(&row.Alias[..end])
}

/// 遍历所有网卡，对每个实时网卡调用闭包。
unsafe fn for_each_nic<F: FnMut(&MIB_IF_ROW2)>(mut f: F) -> bool {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if GetIfTable2(&mut table) != 0 || table.is_null() {
        return false;
    }
    let rows = std::ptr::addr_of!((*table).Table) as *const MIB_IF_ROW2;
    let n = (*table).NumEntries as usize;
    for i in 0..n {
        f(&*rows.add(i));
    }
    FreeMibTable(table as *const _);
    true
}

/// 菜单用：列出所有物理实时网卡 (LUID, 显示名)
pub fn list_adapters() -> Vec<(u64, String)> {
    let mut out = Vec::new();
    unsafe {
        for_each_nic(|row| {
            if is_realtime_nic(row) {
                let luid = row.InterfaceLuid.Value;
                out.push((luid, alias_of(row)));
            }
        });
    }
    out
}

pub struct Sampler {
    prev: Vec<(u64, u64, u64)>, // (luid, in, out)
    last: Instant,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            prev: Vec::with_capacity(8),
            last: Instant::now(),
        }
    }

    /// 返回 (下载 B/s, 上传 B/s)，同时把本次增量累加进 totals。
    pub fn sample(&mut self, filter: &[u64], totals: &mut (u64, u64)) -> (f64, f64) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64().max(0.001);
        self.last = now;

        let mut next: Vec<(u64, u64, u64)> = Vec::with_capacity(8);
        let mut d_in: u64 = 0;
        let mut d_out: u64 = 0;

        unsafe {
            for_each_nic(|row| {
                if !is_realtime_nic(row) {
                    return;
                }
                let luid = row.InterfaceLuid.Value;
                if !filter.is_empty() && !filter.contains(&luid) {
                    return;
                }
                let cur = (luid, row.InOctets, row.OutOctets);
                if let Some(&(_, pi, po)) = self.prev.iter().find(|p| p.0 == luid) {
                    // 网卡重连会导致计数清零，负增量按 0 处理
                    if cur.1 >= pi {
                        d_in = d_in.saturating_add(cur.1 - pi);
                    }
                    if cur.2 >= po {
                        d_out = d_out.saturating_add(cur.2 - po);
                    }
                }
                next.push(cur);
            });
        }

        // 新插上的网卡下一轮才开始计数，避免把一整天流量算成 1 秒
        self.prev = next;
        totals.0 = totals.0.saturating_add(d_in);
        totals.1 = totals.1.saturating_add(d_out);
        (d_in as f64 / dt, d_out as f64 / dt)
    }
}

/// 把字节/秒格式化成人类可读文本
pub fn fmt_rate(bps: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bps < KB * 0.95 {
        format!("{} B/s", bps.round() as u64)
    } else if bps < MB * 0.95 {
        format!("{:.1} KB/s", bps / KB)
    } else if bps < GB * 0.95 {
        format!("{:.1} MB/s", bps / MB)
    } else {
        format!("{:.2} GB/s", bps / GB)
    }
}

/// 累计流量（本次运行）
pub fn fmt_total(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b < MB {
        format!("{:.0} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}
