use std::path::Path;

#[cfg(windows)]
pub fn capture_screen_rgba() -> Result<(u32, u32, Vec<u8>), String> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        RGBQUAD, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
    };

    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN);
        let h = GetSystemMetrics(SM_CYSCREEN);
        if w <= 0 || h <= 0 {
            return Err("Invalid screen metrics".into());
        }
        let hdc_screen = GetDC(std::ptr::null_mut());
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbm = CreateCompatibleBitmap(hdc_screen, w, h);
        let old = SelectObject(hdc_mem, hbm);
        BitBlt(hdc_mem, 0, 0, w, h, hdc_screen, 0, 0, SRCCOPY);

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
        };

        let mut bgra = vec![0u8; (w * h * 4) as usize];
        GetDIBits(hdc_mem, hbm, 0, h as u32, bgra.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS);

        SelectObject(hdc_mem, old);
        DeleteObject(hbm);
        DeleteDC(hdc_mem);
        ReleaseDC(std::ptr::null_mut(), hdc_screen);

        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok((w as u32, h as u32, bgra))
    }
}

#[cfg(not(windows))]
pub fn capture_screen_rgba() -> Result<(u32, u32, Vec<u8>), String> {
    Err("Windows only".into())
}

pub fn capture_screen_png(out_path: &Path) -> Result<(u32, u32), String> {
    let (w, h, rgba) = capture_screen_rgba()?;
    let img = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| "Failed to construct image buffer".to_string())?;
    img.save(out_path).map_err(|e| e.to_string())?;
    Ok((w, h))
}

/// Record `frames` screen frames at `delay_ms` into a single animated GIF (`Desktop 2 Record` / `vTuteRecorder`).
pub fn record_gif(out_path: &Path, frames: u32, delay_ms: u64) -> Result<usize, String> {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, imageops::FilterType};
    let file = std::fs::File::create(out_path).map_err(|e| e.to_string())?;
    let mut enc = GifEncoder::new_with_speed(file, 15);
    let _ = enc.set_repeat(Repeat::Infinite);
    let mut count = 0usize;
    for _ in 0..frames.max(1) {
        if let Ok((w, h, rgba)) = capture_screen_rgba() {
            if let Some(img) = image::RgbaImage::from_raw(w, h, rgba) {
                // Downscale 50% for fast, compact GIF output
                let small = image::imageops::resize(&img, (w / 2).max(320), (h / 2).max(200), FilterType::Nearest);
                let frame = Frame::from_parts(small, 0, 0, Delay::from_numer_denom_ms(delay_ms as u32, 1));
                if enc.encode_frame(frame).is_ok() {
                    count += 1;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
    }
    Ok(count)
}
