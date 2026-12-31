use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopIconPos {
    pub index: usize,
    pub x: i32,
    pub y: i32,
}

fn layout_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("OmniShell").join("desktop_icons.json")
}

#[cfg(windows)]
fn find_desktop_listview() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW};
    let progman: Vec<u16> = "Progman\0".encode_utf16().collect();
    let defview: Vec<u16> = "SHELLDLL_DefView\0".encode_utf16().collect();
    let lv: Vec<u16> = "SysListView32\0".encode_utf16().collect();
    unsafe {
        let pm = FindWindowW(progman.as_ptr(), std::ptr::null());
        let dv = FindWindowExW(pm, std::ptr::null_mut(), defview.as_ptr(), std::ptr::null());
        if !dv.is_null() {
            return FindWindowExW(dv, std::ptr::null_mut(), lv.as_ptr(), std::ptr::null());
        }
        std::ptr::null_mut()
    }
}

/// DesktopOK: Save all desktop icon X/Y positions via cross-process LVM_GETITEMPOSITION.
#[cfg(windows)]
pub fn save_desktop_icon_layout() -> Result<usize, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, POINT};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Memory::{
        VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
    };
    use windows_sys::Win32::UI::Controls::{LVM_GETITEMCOUNT, LVM_GETITEMPOSITION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, SendMessageW};

    unsafe {
        let lv = find_desktop_listview();
        if lv.is_null() { return Err("Desktop ListView not found".into()); }
        let count = SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0) as usize;
        if count == 0 { return Ok(0); }

        let mut pid = 0u32;
        GetWindowThreadProcessId(lv, &mut pid);
        let hproc = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, pid);
        if hproc.is_null() { return Err("Failed to open Explorer process".into()); }

        let remote = VirtualAllocEx(hproc, std::ptr::null(), std::mem::size_of::<POINT>(), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if remote.is_null() {
            CloseHandle(hproc);
            return Err("VirtualAllocEx failed".into());
        }

        let mut saved = Vec::with_capacity(count);
        for idx in 0..count {
            SendMessageW(lv, LVM_GETITEMPOSITION, idx, remote as isize);
            let mut pt = POINT { x: 0, y: 0 };
            ReadProcessMemory(hproc, remote, &mut pt as *mut POINT as *mut _, std::mem::size_of::<POINT>(), std::ptr::null_mut());
            saved.push(DesktopIconPos { index: idx, x: pt.x, y: pt.y });
        }
        VirtualFreeEx(hproc, remote, 0, MEM_RELEASE);
        CloseHandle(hproc);

        let p = layout_file();
        if let Some(par) = p.parent() { let _ = std::fs::create_dir_all(par); }
        let json = serde_json::to_string_pretty(&saved).map_err(|e| e.to_string())?;
        std::fs::write(&p, json).map_err(|e| e.to_string())?;
        Ok(saved.len())
    }
}

#[cfg(not(windows))]
pub fn save_desktop_icon_layout() -> Result<usize, String> { Ok(0) }

/// DesktopOK: Restore saved desktop icon X/Y positions via LVM_SETITEMPOSITION.
#[cfg(windows)]
pub fn restore_desktop_icon_layout() -> Result<usize, String> {
    use windows_sys::Win32::UI::Controls::LVM_SETITEMPOSITION;
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    let txt = std::fs::read_to_string(layout_file()).map_err(|_| "No saved icon layout found".to_string())?;
    let items: Vec<DesktopIconPos> = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    unsafe {
        let lv = find_desktop_listview();
        if lv.is_null() { return Err("Desktop ListView not found".into()); }
        for it in &items {
            let lparam = ((it.y & 0xFFFF) << 16) | (it.x & 0xFFFF);
            SendMessageW(lv, LVM_SETITEMPOSITION, it.index, lparam as isize);
        }
    }
    Ok(items.len())
}

#[cfg(not(windows))]
pub fn restore_desktop_icon_layout() -> Result<usize, String> { Ok(0) }

/// Apply iColor Folder / Folder Icon style via `desktop.ini` (`IconResource`).
pub fn set_folder_icon(folder: &Path, icon_path: &str, icon_index: i32) -> Result<(), String> {
    if !folder.is_dir() {
        return Err("Target is not a directory".into());
    }
    let ini_path = folder.join("desktop.ini");
    let content = format!(
        "[.ShellClassInfo]\r\nIconResource={icon_path},{icon_index}\r\nConfirmFileOp=0\r\n"
    );
    std::fs::write(&ini_path, content).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY,
            FILE_ATTRIBUTE_SYSTEM,
        };
        let w_folder: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
        let w_ini: Vec<u16> = ini_path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            SetFileAttributesW(w_folder.as_ptr(), FILE_ATTRIBUTE_READONLY);
            SetFileAttributesW(w_ini.as_ptr(), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
        }
    }
    Ok(())
}

pub fn reset_folder_icon(folder: &Path) -> Result<(), String> {
    let ini_path = folder.join("desktop.ini");
    if ini_path.exists() {
        std::fs::remove_file(&ini_path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Toggle desktop icon visibility (Fences quick-hide / DesktopOK).
#[cfg(windows)]
pub fn toggle_desktop_icons() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOW,
    };
    let progman: Vec<u16> = "Progman\0".encode_utf16().collect();
    let defview: Vec<u16> = "SHELLDLL_DefView\0".encode_utf16().collect();
    unsafe {
        let pm = FindWindowW(progman.as_ptr(), std::ptr::null());
        let dv = FindWindowExW(pm, std::ptr::null_mut(), defview.as_ptr(), std::ptr::null());
        if dv.is_null() { return false; }
        let vis = IsWindowVisible(dv) != 0;
        ShowWindow(dv, if vis { SW_HIDE } else { SW_SHOW });
        !vis
    }
}

#[cfg(not(windows))]
pub fn toggle_desktop_icons() -> bool { false }
