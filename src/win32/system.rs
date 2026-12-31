#[cfg(windows)]
pub fn memory_status_mb() -> (u64, u64) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut st: MEMORYSTATUSEX = std::mem::zeroed();
        st.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut st) != 0 {
            let total = st.ullTotalPhys / (1024 * 1024);
            let avail = st.ullAvailPhys / (1024 * 1024);
            return (total.saturating_sub(avail), total);
        }
    }
    (0, 0)
}

#[cfg(not(windows))]
pub fn memory_status_mb() -> (u64, u64) { (0, 0) }

/// List mounted drive letters with (drive, free_gb, total_gb) via GetDiskFreeSpaceExW.
#[cfg(windows)]
pub fn list_drives_gb() -> Vec<(String, f64, f64)> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
    let mut out = Vec::new();
    for letter in b'A'..=b'Z' {
        let root_str = format!("{}:\\\0", letter as char);
        let wide: Vec<u16> = root_str.encode_utf16().collect();
        unsafe {
            let kind = GetDriveTypeW(wide.as_ptr());
            if kind <= 1 {
                continue;
            }
            let mut free_avail = 0u64;
            let mut total_bytes = 0u64;
            let mut total_free = 0u64;
            if GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_avail, &mut total_bytes, &mut total_free) != 0 {
                let gb = 1024.0 * 1024.0 * 1024.0;
                out.push((
                    format!("{}:\\", letter as char),
                    total_free as f64 / gb,
                    total_bytes as f64 / gb,
                ));
            }
        }
    }
    out
}

#[cfg(not(windows))]
pub fn list_drives_gb() -> Vec<(String, f64, f64)> { Vec::new() }

#[cfg(windows)]
pub fn list_processes() -> Vec<(u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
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
                let end = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..end]);
                out.push((pe.th32ProcessID, name));
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    out
}

#[cfg(not(windows))]
pub fn list_processes() -> Vec<(u32, String)> { Vec::new() }

#[cfg(windows)]
pub fn kill_process(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = TerminateProcess(h, 1) != 0;
        CloseHandle(h);
        ok
    }
}

#[cfg(not(windows))]
pub fn kill_process(_pid: u32) -> bool { false }

#[cfg(windows)]
pub fn trim_working_set(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_SET_QUOTA,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = EmptyWorkingSet(h) != 0;
        CloseHandle(h);
        ok
    }
}

#[cfg(not(windows))]
pub fn trim_working_set(_pid: u32) -> bool { false }

#[cfg(windows)]
pub fn set_efficiency_mode(pid: u32, enable: bool) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, SetPriorityClass, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        PROCESS_SET_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let cls = if enable { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS };
        let ok = SetPriorityClass(h, cls) != 0;
        CloseHandle(h);
        ok
    }
}

#[cfg(not(windows))]
pub fn set_efficiency_mode(_pid: u32, _enable: bool) -> bool { false }

#[cfg(windows)]
pub fn list_startup_entries() -> Vec<(String, String)> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_READ,
    };
    let mut out = Vec::new();
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return out;
        }
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = 256u32;
            let mut data_buf = [0u8; 1024];
            let mut data_len = 1024u32;
            let mut kind = 0u32;
            let rc = RegEnumValueW(
                hkey, idx, name_buf.as_mut_ptr(), &mut name_len,
                std::ptr::null_mut(), &mut kind, data_buf.as_mut_ptr(), &mut data_len,
            );
            if rc != 0 {
                break;
            }
            let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let u16_slice = std::slice::from_raw_parts(data_buf.as_ptr() as *const u16, (data_len as usize) / 2);
            let val = String::from_utf16_lossy(u16_slice).trim_end_matches('\0').to_string();
            out.push((name, val));
            idx += 1;
        }
        RegCloseKey(hkey);
    }
    out
}

#[cfg(not(windows))]
pub fn list_startup_entries() -> Vec<(String, String)> { Vec::new() }
