//! 进程采样。
//!
//! 关于"每进程网速"：Windows 没有免管理员权限的按进程网络字节接口
//! （ETW 的 Kernel-Network 提供程序要提权）。这里用 GetProcessIoCounters 的
//! 读写增量作为代理 —— socket 收发会走 I/O manager 计数，对联网进程基本准确，
//! 但会把磁盘 I/O 也算进去。

use std::collections::HashMap;
use std::mem::size_of;
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows_sys::Win32::System::Threading::*;

use crate::util::gdi::filetime_to_u64;
use crate::util::text::decode_utf16_z;

pub struct ProcInfo {
    pub(crate) pid: u32,
    pub(crate) ppid: u32,
    pub(crate) name: String,
    pub(crate) name_lower: String,
    pub(crate) exe: String,
    pub(crate) cpu: f64,
    pub(crate) mem_mb: f64,
    pub(crate) down_bps: f64,
    pub(crate) up_bps: f64,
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
                        let name = decode_utf16_z(&pe.szExeFile);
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

/// 返回 (cpu100ns, read, write, exe路径, 私有工作集MB)。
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
        cpu = filetime_to_u64(k) + filetime_to_u64(u);
    }

    let mut io: IO_COUNTERS = std::mem::zeroed();
    let (mut rd, mut wr) = (0u64, 0u64);
    if GetProcessIoCounters(h, &mut io) != 0 {
        rd = io.ReadTransferCount;
        wr = io.WriteTransferCount;
    }

    // 任务管理器的“内存”列是私有工作集（PrivateWorkingSet），不是总工作集。
    // 总工作集把共享的 DLL/映射页也算进去，比任务管理器大一个数量级。
    let mut mem = 0.0;
    let mut pmc2: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
    pmc2.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    let cb2 = pmc2.cb;
    if GetProcessMemoryInfo(h, &mut pmc2 as *mut _ as *mut PROCESS_MEMORY_COUNTERS, cb2) != 0 {
        let bytes = if pmc2.PrivateWorkingSetSize > 0 {
            pmc2.PrivateWorkingSetSize
        } else {
            pmc2.WorkingSetSize
        };
        mem = bytes as f64 / (1024.0 * 1024.0);
    } else {
        // 老系统不支持 EX2 时退回总工作集
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
            mem = pmc.WorkingSetSize as f64 / (1024.0 * 1024.0);
        }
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
