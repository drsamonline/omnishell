use omnishell_core::color_temp::build_gamma_ramp;

#[cfg(windows)]
pub fn set_kelvin(kelvin: u32, brightness_pct: u8, invert: bool) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
    use windows_sys::Win32::UI::ColorSystem::SetDeviceGammaRamp;
    let mut ramp = build_gamma_ramp(kelvin, brightness_pct, invert);
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return false;
        }
        let ok = SetDeviceGammaRamp(hdc, ramp.as_mut_ptr() as *mut _);
        ReleaseDC(std::ptr::null_mut(), hdc);
        ok != 0
    }
}

#[cfg(not(windows))]
pub fn set_kelvin(_kelvin: u32, _brightness_pct: u8, _invert: bool) -> bool { false }

#[cfg(windows)]
pub fn set_wallpaper(path: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
    };
    let mut wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide.as_mut_ptr() as *mut _,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        ) != 0
    }
}

#[cfg(not(windows))]
pub fn set_wallpaper(_path: &str) -> bool { false }
