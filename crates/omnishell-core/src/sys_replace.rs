use crate::config::OmniConfig;
use std::collections::HashMap;

/// Toggle HKCU Run entry for OmniShell (`"<exe_dir>\tools\omnishell-tray.exe"`) on Windows boot.
#[cfg(windows)]
pub fn set_boot_autostart(enable: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = "OmniShell\0".encode_utf16().collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) != 0 {
            return Err("Failed to open HKCU Run key".into());
        }
        let rc = if enable {
            let tray_exe = OmniConfig::tools_exe_path("omnishell-tray");
            let cmd = format!("\"{}\"\0", tray_exe.display());
            let wide: Vec<u16> = cmd.encode_utf16().collect();
            RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                wide.as_ptr() as *const u8,
                (wide.len() * 2) as u32,
            )
        } else {
            let r = RegDeleteValueW(hkey, val_name.as_ptr());
            if r == 2 { 0 } else { r }
        };
        RegCloseKey(hkey);
        if rc != 0 {
            return Err(format!("Registry error code {rc}"));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn set_boot_autostart(_enable: bool) -> Result<(), String> { Ok(()) }

fn ifeo_tool_name(target_exe: &str) -> String {
    let stem = target_exe
        .strip_suffix(".exe")
        .or_else(|| target_exe.strip_suffix(".EXE"))
        .unwrap_or(target_exe)
        .to_ascii_lowercase();
    format!("omnishell-{stem}")
}

/// Reversible Image File Execution Options (IFEO) replacement for system tools (e.g. taskmgr.exe, notepad.exe, calc.exe, regedit.exe).
/// Validates that `tools\omnishell-<tool>.exe` exists before writing to HKLM.
/// Note: writing to HKLM requires Administrator privileges; returns a clear message if not elevated.
#[cfg(windows)]
pub fn set_ifeo_replace(
    target_exe: &str,
    enable: bool,
    backups: &mut HashMap<String, Option<String>>,
) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW,
        HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let tool_exe = OmniConfig::tools_exe_path(&ifeo_tool_name(target_exe));
    if enable && !tool_exe.exists() {
        return Err(format!(
            "Refusing IFEO hook for {target_exe}: tool binary not found at {}",
            tool_exe.display()
        ));
    }

    let sub_str = format!(
        "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options\\{target_exe}\0"
    );
    let sub: Vec<u16> = sub_str.encode_utf16().collect();
    let dbg_name: Vec<u16> = "Debugger\0".encode_utf16().collect();

    unsafe {
        let mut hkey = std::ptr::null_mut();
        let rc = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            sub.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        );
        if rc != 0 {
            return Err(format!("Needs Administrator rights for {target_exe} (err {rc})"));
        }

        if enable {
            if !backups.contains_key(target_exe) {
                let mut buf = [0u8; 1024];
                let mut len = 1024u32;
                let mut kind = 0u32;
                let q = RegQueryValueExW(
                    hkey,
                    dbg_name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    buf.as_mut_ptr(),
                    &mut len,
                );
                let prev = if q == 0 {
                    let sl = std::slice::from_raw_parts(buf.as_ptr() as *const u16, (len as usize) / 2);
                    Some(String::from_utf16_lossy(sl).trim_end_matches('\0').to_string())
                } else {
                    None
                };
                backups.insert(target_exe.to_string(), prev);
            }
            let cmd = format!("\"{}\"\0", tool_exe.display());
            let wide: Vec<u16> = cmd.encode_utf16().collect();
            let wrc = RegSetValueExW(
                hkey,
                dbg_name.as_ptr(),
                0,
                REG_SZ,
                wide.as_ptr() as *const u8,
                (wide.len() * 2) as u32,
            );
            RegCloseKey(hkey);
            if wrc != 0 {
                return Err(format!("Failed to write IFEO Debugger (err {wrc})"));
            }
        } else {
            let prev = backups.remove(target_exe).flatten();
            if let Some(old_val) = prev {
                let wide: Vec<u16> = format!("{old_val}\0").encode_utf16().collect();
                let _ = RegSetValueExW(
                    hkey,
                    dbg_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide.as_ptr() as *const u8,
                    (wide.len() * 2) as u32,
                );
            } else {
                let _ = RegDeleteValueW(hkey, dbg_name.as_ptr());
            }
            RegCloseKey(hkey);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn set_ifeo_replace(
    _target_exe: &str,
    _enable: bool,
    _backups: &mut HashMap<String, Option<String>>,
) -> Result<(), String> {
    Ok(())
}

fn context_menu_spec(entry_id: &str) -> Result<(&'static str, &'static str, &'static str), String> {
    match entry_id {
        "open_files" => Ok(("Open in OmniShell Files", "omnishell-files", "\"%V\"")),
        "xfind_here" => Ok(("X-Find Here (OmniShell)", "omnishell-files", "--xfind \"%V\"")),
        "disk_map" => Ok(("Disk Map Here (OmniShell)", "omnishell-files", "--diskmap \"%V\"")),
        "zip_pack" => Ok(("Pack to ZIP (OmniShell)", "omnishell-files", "--zip \"%V\"")),
        "folder_color" => Ok(("Folder Color & Icon (OmniShell)", "omnishell-files", "--color \"%V\"")),
        _ => Err(format!("Unknown context menu entry: {entry_id}")),
    }
}

/// Reversible HKCU Shell Context Menu integration for `Directory\shell\OmniShell_<entry_id>`
/// and `Directory\Background\shell\OmniShell_<entry_id>`.
#[cfg(windows)]
pub fn set_context_menu(entry_id: &str, enable: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY_CURRENT_USER,
        KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let (label, exe_name, args) = context_menu_spec(entry_id)?;
    let tool_exe = OmniConfig::tools_exe_path(exe_name);
    let icon_val = format!("{},0\0", tool_exe.display());
    let cmd_val = format!("\"{}\" {args}\0", tool_exe.display());
    let label_val = format!("{label}\0");

    let roots = [
        format!("Software\\Classes\\Directory\\shell\\OmniShell_{entry_id}"),
        format!("Software\\Classes\\Directory\\Background\\shell\\OmniShell_{entry_id}"),
    ];

    unsafe {
        for base_sub in &roots {
            if enable {
                let sub_w: Vec<u16> = format!("{base_sub}\0").encode_utf16().collect();
                let mut hkey = std::ptr::null_mut();
                let rc = RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    sub_w.as_ptr(),
                    0,
                    std::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    std::ptr::null(),
                    &mut hkey,
                    std::ptr::null_mut(),
                );
                if rc != 0 {
                    return Err(format!("Failed to create context menu key {base_sub} (err {rc})"));
                }
                let lbl_w: Vec<u16> = label_val.encode_utf16().collect();
                let _ = RegSetValueExW(
                    hkey,
                    std::ptr::null(),
                    0,
                    REG_SZ,
                    lbl_w.as_ptr() as *const u8,
                    (lbl_w.len() * 2) as u32,
                );
                let icon_name: Vec<u16> = "Icon\0".encode_utf16().collect();
                let icon_w: Vec<u16> = icon_val.encode_utf16().collect();
                let _ = RegSetValueExW(
                    hkey,
                    icon_name.as_ptr(),
                    0,
                    REG_SZ,
                    icon_w.as_ptr() as *const u8,
                    (icon_w.len() * 2) as u32,
                );
                RegCloseKey(hkey);

                let cmd_sub_w: Vec<u16> = format!("{base_sub}\\command\0").encode_utf16().collect();
                let mut hcmd = std::ptr::null_mut();
                let crc = RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    cmd_sub_w.as_ptr(),
                    0,
                    std::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    std::ptr::null(),
                    &mut hcmd,
                    std::ptr::null_mut(),
                );
                if crc != 0 {
                    return Err(format!("Failed to create command key {base_sub}\\command (err {crc})"));
                }
                let cmd_w: Vec<u16> = cmd_val.encode_utf16().collect();
                let wrc = RegSetValueExW(
                    hcmd,
                    std::ptr::null(),
                    0,
                    REG_SZ,
                    cmd_w.as_ptr() as *const u8,
                    (cmd_w.len() * 2) as u32,
                );
                RegCloseKey(hcmd);
                if wrc != 0 {
                    return Err(format!("Failed to write command value (err {wrc})"));
                }
            } else {
                let sub_w: Vec<u16> = format!("{base_sub}\0").encode_utf16().collect();
                let rc = RegDeleteTreeW(HKEY_CURRENT_USER, sub_w.as_ptr());
                if rc != 0 && rc != 2 {
                    return Err(format!("Failed to remove context menu key {base_sub} (err {rc})"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn set_context_menu(entry_id: &str, _enable: bool) -> Result<(), String> {
    let _ = context_menu_spec(entry_id)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ifeo_rejects_missing_binary() {
        let mut backups = HashMap::new();
        let res = set_ifeo_replace("nonexistent_tool_xyz.exe", true, &mut backups);
        assert!(res.is_err());
    }

    #[test]
    fn test_context_menu_rejects_unknown_entry() {
        let res = set_context_menu("unknown_entry_xyz", true);
        assert!(res.is_err());
    }
}
