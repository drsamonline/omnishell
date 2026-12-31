use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProcPriority {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    Realtime,
    Unknown,
}

impl ProcPriority {
    pub fn label(self) -> &'static str {
        match self {
            ProcPriority::Idle => "Idle",
            ProcPriority::BelowNormal => "Below Normal",
            ProcPriority::Normal => "Normal",
            ProcPriority::AboveNormal => "Above Normal",
            ProcPriority::High => "High",
            ProcPriority::Realtime => "Realtime",
            ProcPriority::Unknown => "-",
        }
    }

    pub fn from_class(cls: u32) -> Self {
        match cls {
            0x0000_0040 => ProcPriority::Idle,
            0x0000_4000 => ProcPriority::BelowNormal,
            0x0000_0020 => ProcPriority::Normal,
            0x0000_8000 => ProcPriority::AboveNormal,
            0x0000_0080 => ProcPriority::High,
            0x0000_0100 => ProcPriority::Realtime,
            _ => ProcPriority::Unknown,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcEntry {
    pub pid: u32,
    pub name: String,
    pub publisher: String,
    pub path: String,
    pub cpu_pct: f32,
    pub ram_bytes: u64,
    pub priority: ProcPriority,
    pub efficiency_mode: bool,
    #[allow(dead_code)]
    pub threads: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcSortCol {
    Name,
    Pid,
    Cpu,
    Ram,
    Priority,
}

pub fn compute_cpu_pct(proc_delta: u64, sys_delta: u64, _num_cpus: u32) -> f32 {
    if sys_delta == 0 {
        return 0.0;
    }
    // GetSystemTimes kernel+user is across all logical CPUs, matching GetProcessTimes sum.
    let pct = (proc_delta as f64 / sys_delta as f64) * 100.0;
    (pct as f32).clamp(0.0, 100.0)
}

#[allow(dead_code)]
pub fn format_ram_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} MB ({:.2} GB)", mb, mb / 1024.0)
    } else {
        format!("{mb:.1} MB")
    }
}

pub fn short_ram_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    format!("{mb:.1} MB")
}

pub fn sort_processes(procs: &mut [ProcEntry], col: ProcSortCol, asc: bool) {
    procs.sort_by(|a, b| {
        let ord = match col {
            ProcSortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            ProcSortCol::Pid => a.pid.cmp(&b.pid),
            ProcSortCol::Cpu => a
                .cpu_pct
                .partial_cmp(&b.cpu_pct)
                .unwrap_or(std::cmp::Ordering::Equal),
            ProcSortCol::Ram => a.ram_bytes.cmp(&b.ram_bytes),
            ProcSortCol::Priority => a.priority.cmp(&b.priority),
        };
        let ord = if asc { ord } else { ord.reverse() };
        ord.then_with(|| a.pid.cmp(&b.pid))
    });
}

#[derive(Default)]
pub struct ProcSampler {
    prev_proc_ticks: HashMap<u32, u64>,
    prev_sys_ticks: u64,
    pub num_cpus: u32,
    publisher_cache: HashMap<String, String>,
}

impl ProcSampler {
    pub fn new() -> Self {
        Self {
            prev_proc_ticks: HashMap::new(),
            prev_sys_ticks: 0,
            num_cpus: logical_cpu_count(),
            publisher_cache: HashMap::new(),
        }
    }

    pub fn sample(&mut self) -> Vec<ProcEntry> {
        #[cfg(windows)]
        {
            self.sample_win32()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }

    #[cfg(windows)]
    fn sample_win32(&mut self) -> Vec<ProcEntry> {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::{
            GetPriorityClass, GetProcessInformation, GetProcessTimes, GetSystemTimes, OpenProcess,
            ProcessPowerThrottling, QueryFullProcessImageNameW,
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
        };

        let ft_u64 = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | (f.dwLowDateTime as u64);

        let sys_ticks = unsafe {
            let mut idle = std::mem::zeroed::<FILETIME>();
            let mut kernel = std::mem::zeroed::<FILETIME>();
            let mut user = std::mem::zeroed::<FILETIME>();
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
                ft_u64(kernel).saturating_add(ft_u64(user))
            } else {
                0
            }
        };
        let sys_delta = if self.prev_sys_ticks > 0 {
            sys_ticks.saturating_sub(self.prev_sys_ticks)
        } else {
            0
        };
        self.prev_sys_ticks = sys_ticks;

        let mut next_proc_ticks = HashMap::new();
        let mut out = Vec::new();

        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut pe: PROCESSENTRY32W = std::mem::zeroed();
            pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut pe) != 0 {
                loop {
                    let pid = pe.th32ProcessID;
                    let end = pe
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(pe.szExeFile.len());
                    let name = String::from_utf16_lossy(&pe.szExeFile[..end]);
                    let threads = pe.cntThreads;

                    let mut path = String::new();
                    let mut ram_bytes = 0u64;
                    let mut proc_ticks = 0u64;
                    let mut priority = ProcPriority::Unknown;
                    let mut efficiency_mode = false;

                    if pid > 0 {
                        let mut h = OpenProcess(
                            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                            0,
                            pid,
                        );
                        if h.is_null() {
                            h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                        }
                        if !h.is_null() {
                            let mut pbuf = [0u16; 520];
                            let mut plen = pbuf.len() as u32;
                            if QueryFullProcessImageNameW(h, 0, pbuf.as_mut_ptr(), &mut plen) != 0 {
                                path = String::from_utf16_lossy(&pbuf[..plen as usize]);
                            }

                            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                            if GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
                                ram_bytes = pmc.WorkingSetSize as u64;
                            }

                            let mut c = std::mem::zeroed::<FILETIME>();
                            let mut e = std::mem::zeroed::<FILETIME>();
                            let mut k = std::mem::zeroed::<FILETIME>();
                            let mut u = std::mem::zeroed::<FILETIME>();
                            if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0 {
                                proc_ticks = ft_u64(k).saturating_add(ft_u64(u));
                            }

                            let cls = GetPriorityClass(h);
                            if cls != 0 {
                                priority = ProcPriority::from_class(cls);
                            }

                            let mut pstate = PROCESS_POWER_THROTTLING_STATE {
                                Version: 1,
                                ControlMask: 0,
                                StateMask: 0,
                            };
                            if GetProcessInformation(
                                h,
                                ProcessPowerThrottling,
                                &mut pstate as *mut _ as *mut _,
                                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                            ) != 0
                            {
                                efficiency_mode = (pstate.ControlMask
                                    & PROCESS_POWER_THROTTLING_EXECUTION_SPEED)
                                    != 0
                                    && (pstate.StateMask
                                        & PROCESS_POWER_THROTTLING_EXECUTION_SPEED)
                                        != 0;
                            }
                            if !efficiency_mode && priority == ProcPriority::Idle {
                                efficiency_mode = true;
                            }

                            CloseHandle(h);
                        }
                    }

                    let cpu_pct = if let Some(&prev) = self.prev_proc_ticks.get(&pid) {
                        compute_cpu_pct(proc_ticks.saturating_sub(prev), sys_delta, self.num_cpus)
                    } else {
                        0.0
                    };
                    if proc_ticks > 0 {
                        next_proc_ticks.insert(pid, proc_ticks);
                    }

                    let publisher = self.lookup_publisher(&path, pid);
                    out.push(ProcEntry {
                        pid,
                        name,
                        publisher,
                        path,
                        cpu_pct,
                        ram_bytes,
                        priority,
                        efficiency_mode,
                        threads,
                    });

                    if Process32NextW(snap, &mut pe) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }

        self.prev_proc_ticks = next_proc_ticks;
        out
    }

    #[cfg(windows)]
    fn lookup_publisher(&mut self, path: &str, pid: u32) -> String {
        if pid == 0 || pid == 4 {
            return "Microsoft Windows".into();
        }
        if path.is_empty() {
            return "System / Protected".into();
        }
        let key = path.to_ascii_lowercase();
        if let Some(cached) = self.publisher_cache.get(&key) {
            return cached.clone();
        }
        let company = query_company_name(path).unwrap_or_else(|| {
            std::path::Path::new(path)
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string())
        });
        if self.publisher_cache.len() > 2048 {
            self.publisher_cache.clear();
        }
        self.publisher_cache.insert(key, company.clone());
        company
    }
}

#[cfg(windows)]
fn query_company_name(path: &str) -> Option<String> {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type FnGetSize = unsafe extern "system" fn(*const u16, *mut u32) -> u32;
    type FnGetInfo = unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> i32;
    type FnVerQuery =
        unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> i32;

    static VERSION_FNS: std::sync::OnceLock<Option<(FnGetSize, FnGetInfo, FnVerQuery)>> =
        std::sync::OnceLock::new();

    let fns = VERSION_FNS.get_or_init(|| unsafe {
        let dll: Vec<u16> = "version.dll\0".encode_utf16().collect();
        let h = LoadLibraryW(dll.as_ptr());
        if h.is_null() {
            return None;
        }
        let p1 = GetProcAddress(h, b"GetFileVersionInfoSizeW\0".as_ptr())?;
        let p2 = GetProcAddress(h, b"GetFileVersionInfoW\0".as_ptr())?;
        let p3 = GetProcAddress(h, b"VerQueryValueW\0".as_ptr())?;
        Some((
            std::mem::transmute(p1),
            std::mem::transmute(p2),
            std::mem::transmute(p3),
        ))
    });
    let (get_size, get_info, ver_query) = (*fns)?;

    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let mut handle = 0u32;
    let sz = unsafe { get_size(wide.as_ptr(), &mut handle) };
    if sz == 0 || sz > 256 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; sz as usize];
    if unsafe { get_info(wide.as_ptr(), 0, sz, buf.as_mut_ptr() as *mut c_void) } == 0 {
        return None;
    }

    let trans_q: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
    let mut ptr_trans: *mut c_void = std::ptr::null_mut();
    let mut len_trans = 0u32;
    let (lang, cp) = if unsafe {
        ver_query(
            buf.as_ptr() as *const c_void,
            trans_q.as_ptr(),
            &mut ptr_trans,
            &mut len_trans,
        )
    } != 0
        && len_trans >= 4
        && !ptr_trans.is_null()
    {
        let vals = unsafe { std::slice::from_raw_parts(ptr_trans as *const u16, 2) };
        (vals[0], vals[1])
    } else {
        (0x0409u16, 0x04B0u16)
    };

    for sub in [
        format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\CompanyName\0"),
        "\\StringFileInfo\\040904B0\\CompanyName\0".to_string(),
        format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription\0"),
    ] {
        let q: Vec<u16> = sub.encode_utf16().collect();
        let mut val_ptr: *mut c_void = std::ptr::null_mut();
        let mut val_len = 0u32;
        if unsafe {
            ver_query(
                buf.as_ptr() as *const c_void,
                q.as_ptr(),
                &mut val_ptr,
                &mut val_len,
            )
        } != 0
            && val_len > 1
            && !val_ptr.is_null()
        {
            let slice =
                unsafe { std::slice::from_raw_parts(val_ptr as *const u16, val_len as usize) };
            let text = String::from_utf16_lossy(slice)
                .trim_end_matches('\0')
                .trim()
                .to_string();
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

fn logical_cpu_count() -> u32 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
        let mut si: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut si);
        si.dwNumberOfProcessors.max(1)
    }
    #[cfg(not(windows))]
    {
        1
    }
}

#[cfg(windows)]
pub fn kill_process(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return Err(format!("OpenProcess denied (err {})", GetLastError()));
        }
        let ok = TerminateProcess(h, 1) != 0;
        let err = GetLastError();
        CloseHandle(h);
        if ok {
            Ok(())
        } else {
            Err(format!("TerminateProcess failed (err {err})"))
        }
    }
}

#[cfg(windows)]
pub fn trim_working_set(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA, 0, pid);
        if h.is_null() {
            return Err(format!("OpenProcess denied (err {})", GetLastError()));
        }
        let ok = EmptyWorkingSet(h) != 0;
        let err = GetLastError();
        CloseHandle(h);
        if ok {
            Ok(())
        } else {
            Err(format!("EmptyWorkingSet failed (err {err})"))
        }
    }
}

#[cfg(windows)]
pub fn set_efficiency_mode(pid: u32, enable: bool) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
        IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
        if h.is_null() {
            return Err(format!("OpenProcess denied (err {})", GetLastError()));
        }
        let cls = if enable {
            IDLE_PRIORITY_CLASS
        } else {
            NORMAL_PRIORITY_CLASS
        };
        let p_ok = SetPriorityClass(h, cls) != 0;
        let mut pstate = PROCESS_POWER_THROTTLING_STATE {
            Version: 1,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if enable {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
        };
        let t_ok = SetProcessInformation(
            h,
            ProcessPowerThrottling,
            &mut pstate as *mut _ as *mut _,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        ) != 0;
        let err = GetLastError();
        CloseHandle(h);
        if p_ok || t_ok {
            Ok(())
        } else {
            Err(format!("Efficiency mode failed (err {err})"))
        }
    }
}

#[cfg(windows)]
pub fn suspend_or_resume_process(pid: u32, suspend: bool) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SUSPEND_RESUME};

    type NtProcFn = unsafe extern "system" fn(windows_sys::Win32::Foundation::HANDLE) -> i32;

    unsafe {
        let ntdll: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        let hmod = GetModuleHandleW(ntdll.as_ptr());
        if hmod.is_null() {
            return Err("ntdll.dll not loaded".into());
        }
        let sym: &[u8] = if suspend {
            b"NtSuspendProcess\0"
        } else {
            b"NtResumeProcess\0"
        };
        let proc_ptr = GetProcAddress(hmod, sym.as_ptr())
            .ok_or_else(|| "NtSuspendProcess/NtResumeProcess unavailable".to_string())?;
        let func: NtProcFn = std::mem::transmute(proc_ptr);

        let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
        if h.is_null() {
            return Err(format!("OpenProcess denied (err {})", GetLastError()));
        }
        let status = func(h);
        CloseHandle(h);
        if status >= 0 {
            Ok(())
        } else {
            Err(format!("NTSTATUS 0x{status:08X}"))
        }
    }
}

#[cfg(windows)]
pub fn open_file_location(path: &str) -> Result<(), String> {
    use omnishell_ui::to_wide;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    if path.is_empty() {
        return Err("Process path unavailable".into());
    }
    let op = to_wide("open");
    let exe = to_wide("explorer.exe");
    let args = to_wide(&format!("/select,\"{path}\""));
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            exe.as_ptr(),
            args.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as usize;
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW failed ({rc})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cpu_and_ram_formatting() {
        assert_eq!(compute_cpu_pct(0, 0, 8), 0.0);
        assert!((compute_cpu_pct(250, 1000, 8) - 25.0).abs() < 0.01);
        assert_eq!(compute_cpu_pct(5000, 1000, 8), 100.0);
        assert_eq!(short_ram_mb(512 * 1024 * 1024), "512.0 MB");
        assert_eq!(format_ram_mb(2 * 1024 * 1024 * 1024), "2048.0 MB (2.00 GB)");
        assert_eq!(ProcPriority::from_class(0x80).label(), "High");
        assert_eq!(ProcPriority::from_class(0x20).label(), "Normal");
    }

    #[test]
    fn test_sort_processes_by_ram_and_name() {
        let mut procs = vec![
            ProcEntry {
                pid: 20,
                name: "zeta.exe".into(),
                publisher: String::new(),
                path: String::new(),
                cpu_pct: 1.0,
                ram_bytes: 100,
                priority: ProcPriority::Normal,
                efficiency_mode: false,
                threads: 1,
            },
            ProcEntry {
                pid: 10,
                name: "Alpha.exe".into(),
                publisher: String::new(),
                path: String::new(),
                cpu_pct: 5.0,
                ram_bytes: 500,
                priority: ProcPriority::High,
                efficiency_mode: false,
                threads: 2,
            },
        ];
        sort_processes(&mut procs, ProcSortCol::Name, true);
        assert_eq!(procs[0].name, "Alpha.exe");
        sort_processes(&mut procs, ProcSortCol::Ram, false);
        assert_eq!(procs[0].pid, 10);
    }
}
