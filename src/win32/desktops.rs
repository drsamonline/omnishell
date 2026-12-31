use std::collections::HashMap;
use std::sync::Mutex;

static CURRENT_WORKSPACE: Mutex<usize> = Mutex::new(1);
static WORKSPACE_WINDOWS: Mutex<Option<HashMap<isize, usize>>> = Mutex::new(None);

pub fn current_workspace() -> usize {
    *CURRENT_WORKSPACE.lock().unwrap()
}

pub fn assign_window_workspace(hwnd: isize, ws: usize) {
    let mut g = WORKSPACE_WINDOWS.lock().unwrap();
    g.get_or_insert_with(HashMap::new).insert(hwnd, ws);
}

#[allow(dead_code)]
pub fn get_window_workspace(hwnd: isize) -> usize {
    let g = WORKSPACE_WINDOWS.lock().unwrap();
    g.as_ref().and_then(|m| m.get(&hwnd).copied()).unwrap_or(1)
}

/// VirtuaWin-style fast workspace switcher: hides windows on other workspaces, shows windows on target workspace.
#[cfg(windows)]
pub fn switch_workspace(target: usize) -> usize {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOW};

    let target = target.clamp(1, 4);
    let prev = {
        let mut cur = CURRENT_WORKSPACE.lock().unwrap();
        let p = *cur;
        *cur = target;
        p
    };
    if prev == target {
        return target;
    }

    let wins = crate::win32::window_mgr::list_windows();
    let mut map_guard = WORKSPACE_WINDOWS.lock().unwrap();
    let map = map_guard.get_or_insert_with(HashMap::new);

    for w in &wins {
        if w.title.contains("OmniShell") {
            continue;
        }
        let ws = *map.entry(w.hwnd).or_insert(prev);
        unsafe {
            if ws == target {
                ShowWindow(w.hwnd as HWND, SW_SHOW);
            } else if ws == prev {
                ShowWindow(w.hwnd as HWND, SW_HIDE);
            }
        }
    }
    // Also restore any windows previously assigned to `target`
    for (&hwnd, &ws) in map.iter() {
        if ws == target {
            unsafe {
                ShowWindow(hwnd as HWND, SW_SHOW);
            }
        }
    }
    target
}

#[cfg(not(windows))]
pub fn switch_workspace(target: usize) -> usize { target.clamp(1, 4) }

/// Sysinternals Desktops-style isolated Windows desktop object (`CreateDesktopW` + `SwitchDesktop`).
#[cfg(windows)]
pub fn open_isolated_desktop(name: &str) -> Result<(), String> {
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, SwitchDesktop, DESKTOP_CREATEWINDOW, DESKTOP_SWITCHDESKTOP,
    };
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hdesk = CreateDesktopW(
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_SWITCHDESKTOP | 0x01FF,
            std::ptr::null(),
        );
        if hdesk.is_null() {
            return Err("CreateDesktopW failed (requires interactive window station)".into());
        }
        let ok = SwitchDesktop(hdesk);
        CloseDesktop(hdesk);
        if ok == 0 {
            return Err("SwitchDesktop failed".into());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn open_isolated_desktop(_name: &str) -> Result<(), String> { Ok(()) }
