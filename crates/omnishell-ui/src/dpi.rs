#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;

/// Pure math DPI scaling helper: `round(px * dpi / 96)`.
pub fn dpi_scale_for_dpi(px: i32, dpi: u32) -> i32 {
    let d = if dpi == 0 { 96 } else { dpi } as i64;
    ((px as i64 * d + 48) / 96) as i32
}

#[cfg(windows)]
pub fn dpi_scale(hwnd: HWND, px: i32) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, ReleaseDC, LOGPIXELSX};
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

    let dpi = unsafe {
        let d = if !hwnd.is_null() { GetDpiForWindow(hwnd) } else { 0 };
        if d != 0 {
            d
        } else {
            let hdc = GetDC(std::ptr::null_mut());
            let caps = if !hdc.is_null() {
                let x = GetDeviceCaps(hdc, LOGPIXELSX as i32);
                ReleaseDC(std::ptr::null_mut(), hdc);
                x as u32
            } else {
                96
            };
            if caps == 0 { 96 } else { caps }
        }
    };
    dpi_scale_for_dpi(px, dpi)
}

#[cfg(not(windows))]
pub fn dpi_scale(_hwnd: isize, px: i32) -> i32 {
    dpi_scale_for_dpi(px, 96)
}

#[cfg(windows)]
pub fn enable_dpi_awareness() {
    use windows_sys::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;

    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDPIAware();
        }
    }
}

#[cfg(not(windows))]
pub fn enable_dpi_awareness() {}

#[cfg(windows)]
pub fn empty_working_set() {
    use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(not(windows))]
pub fn empty_working_set() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dpi_scale_math() {
        assert_eq!(dpi_scale_for_dpi(16, 96), 16);
        assert_eq!(dpi_scale_for_dpi(16, 144), 24);
        assert_eq!(dpi_scale_for_dpi(16, 192), 32);
        assert_eq!(dpi_scale_for_dpi(10, 120), 13);
        assert_eq!(dpi_scale_for_dpi(16, 0), 16);
    }
}
