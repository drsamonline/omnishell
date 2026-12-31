use std::collections::HashMap;
use std::sync::Mutex;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WinInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub topmost: bool,
    pub is_minimized: bool,
    pub is_visible: bool,
    pub rolled: bool,
    pub hidden_by_us: bool,
    pub alpha: u8,
}

static ROLLED_HEIGHTS: Mutex<Option<HashMap<isize, i32>>> = Mutex::new(None);
static HIDDEN_WINDOWS: Mutex<Option<Vec<isize>>> = Mutex::new(None);

#[cfg(windows)]
pub fn list_windows() -> Vec<WinInfo> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOPMOST,
    };

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        let title = String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string();
        if title.is_empty() || title == "Program Manager" {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut rc);
        let rolled = (rc.bottom - rc.top) <= 36;
        let out = &mut *(lparam as *mut Vec<WinInfo>);
        out.push(WinInfo {
            hwnd: hwnd as isize,
            pid,
            title,
            topmost: (ex & WS_EX_TOPMOST) != 0,
            is_minimized: IsIconic(hwnd) != 0,
            is_visible: true,
            rolled,
            hidden_by_us: false,
            alpha: 255,
        });
        1
    }

    let mut list = Vec::new();
    unsafe {
        EnumWindows(Some(enum_cb), &mut list as *mut Vec<WinInfo> as LPARAM);
    }
    list
}

#[cfg(not(windows))]
pub fn list_windows() -> Vec<WinInfo> { Vec::new() }

#[allow(dead_code)]
pub fn find_by_title(substr: &str) -> Option<WinInfo> {
    let q = substr.to_lowercase();
    list_windows().into_iter().find(|w| w.title.to_lowercase().contains(&q))
}

#[cfg(windows)]
pub fn toggle_pin(hwnd: isize) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowPos, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE,
        SWP_NOSIZE, WS_EX_TOPMOST,
    };
    unsafe {
        let h = hwnd as HWND;
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let is_top = (ex & WS_EX_TOPMOST) != 0;
        let target = if is_top { HWND_NOTOPMOST } else { HWND_TOPMOST };
        SetWindowPos(h, target, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        !is_top
    }
}

#[cfg(not(windows))]
pub fn toggle_pin(_hwnd: isize) -> bool { false }

#[cfg(windows)]
pub fn set_opacity(hwnd: isize, alpha: u8) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetLayeredWindowAttributes, SetWindowLongW, GWL_EXSTYLE, LWA_ALPHA,
        WS_EX_LAYERED,
    };
    unsafe {
        let h = hwnd as HWND;
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if alpha >= 255 {
            SetWindowLongW(h, GWL_EXSTYLE, (ex & !WS_EX_LAYERED) as i32);
        } else {
            SetWindowLongW(h, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
            SetLayeredWindowAttributes(h, 0, alpha, LWA_ALPHA);
        }
    }
}

#[cfg(not(windows))]
pub fn set_opacity(_hwnd: isize, _alpha: u8) {}

#[cfg(windows)]
pub fn toggle_roll(hwnd: isize) -> bool {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetWindowPos, SWP_NOMOVE, SWP_NOZORDER,
    };
    let mut guard = ROLLED_HEIGHTS.lock().unwrap();
    let map = guard.get_or_insert_with(HashMap::new);
    unsafe {
        let h = hwnd as HWND;
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(h, &mut rc) == 0 {
            return false;
        }
        let w = (rc.right - rc.left).max(120);
        let cur_h = rc.bottom - rc.top;
        if let Some(orig_h) = map.remove(&hwnd) {
            SetWindowPos(h, std::ptr::null_mut(), 0, 0, w, orig_h, SWP_NOMOVE | SWP_NOZORDER);
            false
        } else {
            map.insert(hwnd, cur_h);
            SetWindowPos(h, std::ptr::null_mut(), 0, 0, w, 30, SWP_NOMOVE | SWP_NOZORDER);
            true
        }
    }
}

#[cfg(not(windows))]
pub fn toggle_roll(_hwnd: isize) -> bool { false }

#[cfg(windows)]
pub fn force_resizable(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, WS_MAXIMIZEBOX, WS_THICKFRAME,
    };
    unsafe {
        let h = hwnd as HWND;
        let style = GetWindowLongW(h, GWL_STYLE) as u32;
        SetWindowLongW(h, GWL_STYLE, (style | WS_THICKFRAME | WS_MAXIMIZEBOX) as i32);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
}

#[cfg(not(windows))]
pub fn force_resizable(_hwnd: isize) {}

#[cfg(windows)]
pub fn hide_window(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    unsafe {
        ShowWindow(hwnd as HWND, SW_HIDE);
    }
    let mut guard = HIDDEN_WINDOWS.lock().unwrap();
    let vec = guard.get_or_insert_with(Vec::new);
    if !vec.contains(&hwnd) {
        vec.push(hwnd);
    }
}

#[cfg(not(windows))]
pub fn hide_window(_hwnd: isize) {}

#[cfg(windows)]
pub fn restore_all_hidden() -> usize {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOW};
    let mut guard = HIDDEN_WINDOWS.lock().unwrap();
    let vec = guard.get_or_insert_with(Vec::new);
    let n = vec.len();
    for hwnd in vec.drain(..) {
        unsafe {
            ShowWindow(hwnd as HWND, SW_SHOW);
        }
    }
    n
}

#[cfg(not(windows))]
pub fn restore_all_hidden() -> usize { 0 }

pub fn hidden_count() -> usize {
    HIDDEN_WINDOWS.lock().unwrap().as_ref().map(|v| v.len()).unwrap_or(0)
}

#[cfg(windows)]
pub fn resize_preset(hwnd: isize, width: i32, height: i32) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOMOVE, SWP_NOZORDER};
    unsafe {
        SetWindowPos(hwnd as HWND, std::ptr::null_mut(), 0, 0, width, height, SWP_NOMOVE | SWP_NOZORDER);
    }
}

#[cfg(not(windows))]
pub fn resize_preset(_hwnd: isize, _width: i32, _height: i32) {}

#[cfg(windows)]
pub fn minimize_all() -> usize {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_MINIMIZE};
    let wins = list_windows();
    let mut count = 0;
    for w in wins {
        if !w.is_minimized && !w.title.contains("OmniShell") {
            unsafe {
                ShowWindow(w.hwnd as HWND, SW_MINIMIZE);
            }
            count += 1;
        }
    }
    count
}

#[cfg(not(windows))]
pub fn minimize_all() -> usize { 0 }

#[cfg(windows)]
pub fn focus_window(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE};
    unsafe {
        let h = hwnd as HWND;
        ShowWindow(h, SW_RESTORE);
        SetForegroundWindow(h);
    }
}

#[cfg(not(windows))]
pub fn focus_window(_hwnd: isize) {}
