//! 整机 CPU / 内存采样（任务栏小窗的 C / M 两行）。

use std::mem::size_of;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;

use crate::util::gdi::filetime_to_u64;

pub struct SystemSampler {
    prev: (u64, u64, u64), // idle, kernel, user
    cpu_pct: f64,
    mem_pct: f64,
}

impl SystemSampler {
    pub fn new() -> Self {
        Self {
            prev: (0, 0, 0),
            cpu_pct: 0.0,
            mem_pct: 0.0,
        }
    }

    pub fn cpu_percent(&self) -> f64 {
        self.cpu_pct
    }

    pub fn mem_percent(&self) -> f64 {
        self.mem_pct
    }

    /// 采样一次；与上次调用之间的差值即本周期占用率。
    pub fn sample(&mut self) {
        unsafe {
            let mut idle: FILETIME = std::mem::zeroed();
            let mut kern: FILETIME = std::mem::zeroed();
            let mut user: FILETIME = std::mem::zeroed();
            if GetSystemTimes(&mut idle, &mut kern, &mut user) != 0 {
                let cur = (
                    filetime_to_u64(idle),
                    filetime_to_u64(kern),
                    filetime_to_u64(user),
                );
                let (pi, pk, pu) = self.prev;
                if pk != 0 {
                    let d_idle = cur.0.saturating_sub(pi);
                    let d_total =
                        cur.1.saturating_sub(pk) + cur.2.saturating_sub(pu);
                    if d_total > 0 {
                        self.cpu_pct = 100.0 * (1.0 - d_idle as f64 / d_total as f64);
                    }
                }
                self.prev = cur;
            }

            let mut ms: MEMORYSTATUSEX = std::mem::zeroed();
            ms.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut ms) != 0 && ms.ullTotalPhys > 0 {
                self.mem_pct = 100.0 * (ms.ullTotalPhys - ms.ullAvailPhys) as f64
                    / ms.ullTotalPhys as f64;
            }
        }
    }
}
