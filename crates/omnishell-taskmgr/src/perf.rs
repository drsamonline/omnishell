use std::collections::VecDeque;
use std::time::Instant;

pub const MAX_SAMPLES: usize = 60;

#[derive(Debug, Clone, Default)]
pub struct PerfSnapshot {
    pub cpu_history: VecDeque<f32>,
    pub ram_history: VecDeque<f32>,
    pub disk_history: VecDeque<f32>,
    pub net_history: VecDeque<f32>,
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    pub disk_mb_s: f32,
    pub net_kbps: f32,
    pub net_rx_kbps: f32,
    pub net_tx_kbps: f32,
}

impl PerfSnapshot {
    pub fn push_sample(
        &mut self,
        cpu: f32,
        ram_pct: f32,
        ram_used_gb: f64,
        ram_total_gb: f64,
        disk_mb_s: f32,
        net_rx_kbps: f32,
        net_tx_kbps: f32,
    ) {
        self.cpu_pct = cpu.clamp(0.0, 100.0);
        self.ram_pct = ram_pct.clamp(0.0, 100.0);
        self.ram_used_gb = ram_used_gb;
        self.ram_total_gb = ram_total_gb;
        self.disk_mb_s = disk_mb_s.max(0.0);
        self.net_rx_kbps = net_rx_kbps.max(0.0);
        self.net_tx_kbps = net_tx_kbps.max(0.0);
        self.net_kbps = self.net_rx_kbps + self.net_tx_kbps;

        push_bounded(&mut self.cpu_history, self.cpu_pct);
        push_bounded(&mut self.ram_history, self.ram_pct);
        push_bounded(&mut self.disk_history, self.disk_mb_s);
        push_bounded(&mut self.net_history, self.net_kbps);
    }
}

fn push_bounded(buf: &mut VecDeque<f32>, val: f32) {
    if buf.len() >= MAX_SAMPLES {
        buf.pop_front();
    }
    buf.push_back(val);
}

pub struct PerfSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    prev_disk_bytes: Option<u64>,
    prev_net_in: Option<u64>,
    prev_net_out: Option<u64>,
    prev_time: Option<Instant>,
    pub snapshot: PerfSnapshot,
}

impl PerfSampler {
    pub fn new() -> Self {
        Self {
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
            prev_disk_bytes: None,
            prev_net_in: None,
            prev_net_out: None,
            prev_time: None,
            snapshot: PerfSnapshot::default(),
        }
    }

    pub fn sample(&mut self) -> PerfSnapshot {
        let now = Instant::now();
        let dt = self
            .prev_time
            .map(|t| (now - t).as_secs_f64().max(0.05))
            .unwrap_or(1.0);
        self.prev_time = Some(now);

        let cpu_pct = self.sample_cpu();
        let (ram_pct, ram_used_gb, ram_total_gb) = sample_ram();
        let disk_mb_s = self.sample_disk_mb_s(dt);
        let (rx_kbps, tx_kbps) = self.sample_net_kbps(dt);

        self.snapshot.push_sample(
            cpu_pct,
            ram_pct,
            ram_used_gb,
            ram_total_gb,
            disk_mb_s,
            rx_kbps,
            tx_kbps,
        );
        self.snapshot.clone()
    }

    #[cfg(windows)]
    fn sample_cpu(&mut self) -> f32 {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetSystemTimes;

        let ft_u64 = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | (f.dwLowDateTime as u64);
        unsafe {
            let mut idle = std::mem::zeroed::<FILETIME>();
            let mut kernel = std::mem::zeroed::<FILETIME>();
            let mut user = std::mem::zeroed::<FILETIME>();
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return 0.0;
            }
            let i = ft_u64(idle);
            let k = ft_u64(kernel);
            let u = ft_u64(user);
            let pct = if self.prev_kernel > 0 {
                let di = i.saturating_sub(self.prev_idle);
                let dk = k.saturating_sub(self.prev_kernel);
                let du = u.saturating_sub(self.prev_user);
                let total = dk.saturating_add(du);
                if total > 0 {
                    ((total.saturating_sub(di)) as f64 / total as f64 * 100.0) as f32
                } else {
                    0.0
                }
            } else {
                0.0
            };
            self.prev_idle = i;
            self.prev_kernel = k;
            self.prev_user = u;
            pct.clamp(0.0, 100.0)
        }
    }

    #[cfg(not(windows))]
    fn sample_cpu(&mut self) -> f32 {
        0.0
    }

    #[cfg(windows)]
    fn sample_disk_mb_s(&mut self, dt: f64) -> f32 {
        let cur = total_disk_io_bytes();
        let mb_s = if let (Some(prev), Some(cur_b)) = (self.prev_disk_bytes, cur) {
            let delta = cur_b.saturating_sub(prev) as f64;
            (delta / dt / (1024.0 * 1024.0)) as f32
        } else {
            0.0
        };
        if cur.is_some() {
            self.prev_disk_bytes = cur;
        }
        mb_s.max(0.0)
    }

    #[cfg(not(windows))]
    fn sample_disk_mb_s(&mut self, _dt: f64) -> f32 {
        0.0
    }

    #[cfg(windows)]
    fn sample_net_kbps(&mut self, dt: f64) -> (f32, f32) {
        let (in_b, out_b) = total_net_octets();
        let res = match (self.prev_net_in, self.prev_net_out) {
            (Some(pi), Some(po)) => {
                let di = in_b.saturating_sub(pi) as f64;
                let do_ = out_b.saturating_sub(po) as f64;
                ((di / dt / 1024.0) as f32, (do_ / dt / 1024.0) as f32)
            }
            _ => (0.0, 0.0),
        };
        self.prev_net_in = Some(in_b);
        self.prev_net_out = Some(out_b);
        res
    }

    #[cfg(not(windows))]
    fn sample_net_kbps(&mut self, _dt: f64) -> (f32, f32) {
        (0.0, 0.0)
    }
}

#[cfg(windows)]
fn sample_ram() -> (f32, f64, f64) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut st: MEMORYSTATUSEX = std::mem::zeroed();
        st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut st) != 0 && st.ullTotalPhys > 0 {
            let gb = 1024.0 * 1024.0 * 1024.0;
            let total = st.ullTotalPhys as f64 / gb;
            let used = st.ullTotalPhys.saturating_sub(st.ullAvailPhys) as f64 / gb;
            let pct = (used / total * 100.0) as f32;
            return (pct.clamp(0.0, 100.0), used, total);
        }
    }
    (0.0, 0.0, 0.0)
}

#[cfg(not(windows))]
fn sample_ram() -> (f32, f64, f64) {
    (0.0, 0.0, 0.0)
}

#[cfg(windows)]
fn total_disk_io_bytes() -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Threading::{
        GetProcessIoCounters, OpenProcess, IO_COUNTERS, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // Try physical disk performance counters first across PhysicalDrive0..3
    let mut disk_sum = 0u64;
    let mut got_disk = false;
    for n in 0..4u32 {
        let p: Vec<u16> = format!("\\\\.\\PhysicalDrive{n}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let h = unsafe {
            CreateFileW(
                p.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            continue;
        }
        let mut perf: DISK_PERFORMANCE = unsafe { std::mem::zeroed() };
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                h,
                IOCTL_DISK_PERFORMANCE,
                std::ptr::null(),
                0,
                &mut perf as *mut _ as *mut _,
                std::mem::size_of::<DISK_PERFORMANCE>() as u32,
                &mut ret,
                std::ptr::null_mut(),
            ) != 0
        };
        unsafe { CloseHandle(h) };
        if ok {
            let b = (perf.BytesRead.max(0) as u64).saturating_add(perf.BytesWritten.max(0) as u64);
            if b > 0 {
                got_disk = true;
                disk_sum = disk_sum.saturating_add(b);
            }
        }
    }
    if got_disk {
        return Some(disk_sum);
    }

    // Fallback: sum GetProcessIoCounters across running processes (works unprivileged)
    let mut proc_io_sum = 0u64;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                if pe.th32ProcessID > 0 {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pe.th32ProcessID);
                    if !h.is_null() {
                        let mut io: IO_COUNTERS = std::mem::zeroed();
                        if GetProcessIoCounters(h, &mut io) != 0 {
                            proc_io_sum = proc_io_sum
                                .saturating_add(io.ReadTransferCount)
                                .saturating_add(io.WriteTransferCount);
                        }
                        CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    Some(proc_io_sum)
}

#[cfg(windows)]
fn total_net_octets() -> (u64, u64) {
    use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetIfTable, MIB_IFROW, MIB_IFTABLE, MIB_IF_TYPE_LOOPBACK,
    };

    unsafe {
        let mut size = 0u32;
        let rc = GetIfTable(std::ptr::null_mut(), &mut size, 0);
        if rc != ERROR_INSUFFICIENT_BUFFER || size == 0 {
            return (0, 0);
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let table = buf.as_mut_ptr() as *mut MIB_IFTABLE;
        if GetIfTable(table, &mut size, 0) != 0 {
            return (0, 0);
        }
        let num = (*table).dwNumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).table.as_ptr(), num);
        let mut in_total = 0u64;
        let mut out_total = 0u64;
        for row in rows {
            if row.dwType == MIB_IF_TYPE_LOOPBACK {
                continue;
            }
            in_total = in_total.saturating_add(row.dwInOctets as u64);
            out_total = out_total.saturating_add(row.dwOutOctets as u64);
        }
        let _ = std::mem::size_of::<MIB_IFROW>();
        (in_total, out_total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_perf_history_bounded_and_clamped() {
        let mut snap = PerfSnapshot::default();
        for i in 0..80 {
            snap.push_sample(i as f32 * 2.0, 55.0, 8.8, 16.0, 12.5, 100.0, 25.0);
        }
        assert_eq!(snap.cpu_history.len(), MAX_SAMPLES);
        assert_eq!(snap.cpu_pct, 100.0);
        assert_eq!(snap.net_kbps, 125.0);
    }
}
