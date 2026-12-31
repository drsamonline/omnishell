#[cfg(windows)]
use windows_sys::Win32::Foundation::RECT;

/// Convert a Rust `&str` to a null-terminated UTF-16 `Vec<u16>` for Win32 `*W` APIs.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn init_win32_app() {
    use windows_sys::Win32::UI::Controls::{
        InitCommonControlsEx, ICC_BAR_CLASSES, ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES,
        ICC_TREEVIEW_CLASSES, INITCOMMONCONTROLSEX,
    };

    crate::dpi::enable_dpi_awareness();
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES | ICC_BAR_CLASSES,
        };
        InitCommonControlsEx(&icc);
    }
}

#[cfg(not(windows))]
pub fn init_win32_app() {}

/// Clamp a window rectangle inside the active monitor's `rcWork` (multi-monitor & taskbar safe).
#[cfg(windows)]
pub fn clamp_to_monitor(rect: RECT) -> RECT {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };

    unsafe {
        let hmon = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            return rect;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            rcWork: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            dwFlags: 0,
        };
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return rect;
        }
        let work = mi.rcWork;
        let w = (rect.right - rect.left).min(work.right - work.left);
        let h = (rect.bottom - rect.top).min(work.bottom - work.top);
        let left = rect.left.clamp(work.left, (work.right - w).max(work.left));
        let top = rect.top.clamp(work.top, (work.bottom - h).max(work.top));
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    }
}
