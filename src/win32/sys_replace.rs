use std::collections::HashMap;

/// Toggle HKCU Run entry for OmniShell (`"<exe>" --tray`) on Windows boot.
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
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let tray_exe = exe.parent().map(|d| d.join("omnishell-tray.exe")).unwrap_or(exe);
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

/// Reversible Image File Execution Options (IFEO) replacement for system tools (e.g. taskmgr.exe, notepad.exe, calc.exe).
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
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" --system-launch {target_exe}\0", exe.display());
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
