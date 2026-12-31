use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub const RUN32_KEY: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartupScope {
    HkcuRun,
    HklmRun,
    HklmRun32,
    HkcuFolder,
    HklmFolder,
}

impl StartupScope {
    pub fn label(self) -> &'static str {
        match self {
            StartupScope::HkcuRun => "HKCU Run",
            StartupScope::HklmRun => "HKLM Run",
            StartupScope::HklmRun32 => "HKLM Run (32-bit)",
            StartupScope::HkcuFolder => "User Startup Folder",
            StartupScope::HklmFolder => "All Users Startup Folder",
        }
    }

    pub fn is_hklm(self) -> bool {
        matches!(
            self,
            StartupScope::HklmRun | StartupScope::HklmRun32 | StartupScope::HklmFolder
        )
    }

    pub fn approved_subkey(self) -> &'static str {
        match self {
            StartupScope::HkcuRun | StartupScope::HklmRun => {
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"
            }
            StartupScope::HklmRun32 => {
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32"
            }
            StartupScope::HkcuFolder | StartupScope::HklmFolder => {
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder"
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct StartupItem {
    pub name: String,
    pub scope: StartupScope,
    pub enabled: bool,
    pub command: String,
}

/// StartupApproved entries are enabled when absent or when byte[0] is even (`0x02`, `0x06`).
pub fn is_approved_flag(first_byte: Option<u8>) -> bool {
    first_byte.is_none_or(|b| (b & 1) == 0)
}

/// Encode the 12-byte `StartupApproved` `REG_BINARY` payload (`0x02` enabled, `0x03` + FILETIME disabled).
pub fn encode_approved_bytes(enabled: bool, filetime: u64) -> [u8; 12] {
    let mut bytes = [0u8; 12];
    bytes[0] = if enabled { 2 } else { 3 };
    if !enabled {
        bytes[4..12].copy_from_slice(&filetime.to_le_bytes());
    }
    bytes
}

/// Extract the target executable/file path from a Windows startup command line.
pub fn extract_exe_from_command(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    let raw = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or("").trim()
    } else {
        let lower = trimmed.to_ascii_lowercase();
        if let Some(pos) = [".exe ", ".bat ", ".cmd ", ".lnk ", ".vbs ", ".ps1 "]
            .iter()
            .filter_map(|ext| lower.find(ext))
            .min()
        {
            &trimmed[..pos + 4]
        } else {
            trimmed.split_whitespace().next().unwrap_or(trimmed)
        }
    };
    if raw.is_empty() {
        None
    } else {
        Some(expand_env_vars(raw))
    }
}

pub fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '%') {
                let var: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                if !var.is_empty() {
                    if let Ok(val) = std::env::var(&var) {
                        out.push_str(&val);
                        i += rel_end + 2;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(windows)]
fn startup_folder_path(scope: StartupScope) -> Option<PathBuf> {
    match scope {
        StartupScope::HkcuFolder => std::env::var_os("APPDATA")
            .map(|p| PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup")),
        StartupScope::HklmFolder => std::env::var_os("ProgramData")
            .map(|p| PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup")),
        _ => None,
    }
}

#[cfg(windows)]
fn read_approved_map(hklm: bool, subkey: &str) -> HashMap<String, bool> {
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_BINARY,
    };

    let mut map = HashMap::new();
    let root = if hklm { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
    let sub_w: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return map;
        }
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 260];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = [0u8; 64];
            let mut data_len = data_buf.len() as u32;
            let mut kind = 0u32;
            let rc = RegEnumValueW(
                hkey,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                &mut kind,
                data_buf.as_mut_ptr(),
                &mut data_len,
            );
            if rc == ERROR_MORE_DATA {
                idx += 1;
                continue;
            }
            if rc != 0 {
                break;
            }
            if kind == REG_BINARY {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]).to_lowercase();
                let first = (data_len > 0).then_some(data_buf[0]);
                map.insert(name, is_approved_flag(first));
            }
            idx += 1;
        }
        RegCloseKey(hkey);
    }
    map
}

#[cfg(windows)]
fn read_run_values(hklm: bool, subkey: &str) -> Vec<(String, String)> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let mut out = Vec::new();
    let root = if hklm { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
    let sub_w: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return out;
        }
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 260];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = vec![0u8; 2048];
            let mut data_len = data_buf.len() as u32;
            let mut kind = 0u32;
            let rc = RegEnumValueW(
                hkey,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                &mut kind,
                data_buf.as_mut_ptr(),
                &mut data_len,
            );
            if rc != 0 {
                break;
            }
            if kind == REG_SZ || kind == REG_EXPAND_SZ {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let u16_slice = std::slice::from_raw_parts(
                    data_buf.as_ptr() as *const u16,
                    (data_len as usize) / 2,
                );
                let val = String::from_utf16_lossy(u16_slice)
                    .trim_end_matches('\0')
                    .trim()
                    .to_string();
                if !val.is_empty() {
                    out.push((name, val));
                }
            }
            idx += 1;
        }
        RegCloseKey(hkey);
    }
    out
}

#[cfg(windows)]
pub fn list_startup_items() -> Vec<StartupItem> {
    let mut items = Vec::new();

    for (scope, subkey) in [
        (StartupScope::HkcuRun, RUN_KEY),
        (StartupScope::HklmRun, RUN_KEY),
        (StartupScope::HklmRun32, RUN32_KEY),
    ] {
        let approved = read_approved_map(scope.is_hklm(), scope.approved_subkey());
        for (name, command) in read_run_values(scope.is_hklm(), subkey) {
            let enabled = approved
                .get(&name.to_lowercase())
                .copied()
                .unwrap_or(true);
            items.push(StartupItem {
                name,
                scope,
                enabled,
                command,
            });
        }
    }

    for scope in [StartupScope::HkcuFolder, StartupScope::HklmFolder] {
        let Some(dir) = startup_folder_path(scope) else {
            continue;
        };
        let approved = read_approved_map(scope.is_hklm(), scope.approved_subkey());
        if let Ok(rd) = std::fs::read_dir(dir) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let enabled = approved
                    .get(&name.to_lowercase())
                    .copied()
                    .unwrap_or(true);
                items.push(StartupItem {
                    name,
                    scope,
                    enabled,
                    command: entry.path().display().to_string(),
                });
            }
        }
    }

    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    items
}

#[cfg(not(windows))]
pub fn list_startup_items() -> Vec<StartupItem> {
    Vec::new()
}

#[cfg(windows)]
pub fn set_startup_enabled(item: &StartupItem, enable: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

    let mut ft = unsafe { std::mem::zeroed() };
    unsafe { GetSystemTimeAsFileTime(&mut ft) };
    let filetime = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    let payload = encode_approved_bytes(enable, filetime);

    let root = if item.scope.is_hklm() {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };
    let sub_w: Vec<u16> = item
        .scope
        .approved_subkey()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let name_w: Vec<u16> = item.name.encode_utf16().chain(Some(0)).collect();

    unsafe {
        let mut hkey = std::ptr::null_mut();
        let rc = RegCreateKeyExW(
            root,
            sub_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        );
        if rc == 5 {
            return Err(format!(
                "Requires Administrator rights to modify {} ({})",
                item.scope.label(),
                item.name
            ));
        }
        if rc != 0 {
            return Err(format!("Registry open failed (err {rc})"));
        }
        let wrc = RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_BINARY,
            payload.as_ptr(),
            payload.len() as u32,
        );
        RegCloseKey(hkey);
        if wrc != 0 {
            return Err(format!("Registry write failed (err {wrc})"));
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct DeletedBackup {
    name: String,
    scope: StartupScope,
    command: String,
}

fn backup_deleted_entry(item: &StartupItem) {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("OmniShell");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("startup_deleted_backup.json");
    let mut entries: Vec<DeletedBackup> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    entries.push(DeletedBackup {
        name: item.name.clone(),
        scope: item.scope,
        command: item.command.clone(),
    });
    if let Ok(json) = serde_json::to_string_pretty(&entries) {
        let _ = std::fs::write(&path, json);
    }
}

#[cfg(windows)]
pub fn delete_startup_item(item: &StartupItem) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_SET_VALUE,
    };

    backup_deleted_entry(item);

    match item.scope {
        StartupScope::HkcuFolder | StartupScope::HklmFolder => {
            std::fs::remove_file(&item.command).map_err(|e| {
                if item.scope.is_hklm() {
                    format!("Delete failed (may require Admin): {e}")
                } else {
                    format!("Delete failed: {e}")
                }
            })?;
            Ok(())
        }
        StartupScope::HkcuRun | StartupScope::HklmRun | StartupScope::HklmRun32 => {
            let root = if item.scope.is_hklm() {
                HKEY_LOCAL_MACHINE
            } else {
                HKEY_CURRENT_USER
            };
            let sub = if item.scope == StartupScope::HklmRun32 {
                RUN32_KEY
            } else {
                RUN_KEY
            };
            let sub_w: Vec<u16> = sub.encode_utf16().chain(Some(0)).collect();
            let name_w: Vec<u16> = item.name.encode_utf16().chain(Some(0)).collect();
            unsafe {
                let mut hkey = std::ptr::null_mut();
                let rc = RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
                if rc == 5 {
                    return Err("Requires Administrator rights to delete HKLM entry".into());
                }
                if rc != 0 {
                    return Err(format!("Registry open failed (err {rc})"));
                }
                let drc = RegDeleteValueW(hkey, name_w.as_ptr());
                RegCloseKey(hkey);
                if drc != 0 {
                    return Err(format!("RegDeleteValueW failed (err {drc})"));
                }
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
pub fn add_hkcu_run_item(name: &str, command: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let name = name.trim();
    let command = command.trim();
    if name.is_empty() || command.is_empty() {
        return Err("Both Name and Command are required".into());
    }
    let sub_w: Vec<u16> = RUN_KEY.encode_utf16().chain(Some(0)).collect();
    let name_w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let cmd_w: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();

    unsafe {
        let mut hkey = std::ptr::null_mut();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        );
        if rc != 0 {
            return Err(format!("Failed to open HKCU Run (err {rc})"));
        }
        let wrc = RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_SZ,
            cmd_w.as_ptr() as *const u8,
            (cmd_w.len() * 2) as u32,
        );
        RegCloseKey(hkey);
        if wrc != 0 {
            return Err(format!("Failed to write HKCU Run (err {wrc})"));
        }
    }

    let item = StartupItem {
        name: name.to_string(),
        scope: StartupScope::HkcuRun,
        enabled: true,
        command: command.to_string(),
    };
    let _ = set_startup_enabled(&item, true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_startup_approved_codec() {
        assert!(is_approved_flag(None));
        assert!(is_approved_flag(Some(2)));
        assert!(is_approved_flag(Some(6)));
        assert!(!is_approved_flag(Some(3)));
        assert!(!is_approved_flag(Some(7)));

        let en = encode_approved_bytes(true, 0x11223344);
        assert_eq!(en[0], 2);
        assert!(is_approved_flag(Some(en[0])));

        let dis = encode_approved_bytes(false, 0x0102030405060708);
        assert_eq!(dis[0], 3);
        assert_eq!(&dis[4..12], &0x0102030405060708u64.to_le_bytes());
        assert!(!is_approved_flag(Some(dis[0])));
    }

    #[test]
    fn test_extract_exe_from_command() {
        assert_eq!(
            extract_exe_from_command(r#""C:\Program Files\App\tool.exe" --minimized"#).as_deref(),
            Some(r"C:\Program Files\App\tool.exe")
        );
        assert_eq!(
            extract_exe_from_command(r"C:\Tools\helper.exe /tray").as_deref(),
            Some(r"C:\Tools\helper.exe")
        );
        assert_eq!(extract_exe_from_command("   "), None);
    }
}
