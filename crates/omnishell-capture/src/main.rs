#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_glyph, empty_working_set, get_theme, init_win32_app, to_wide,
    IconKind, ThemePalette,
};
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetDIBits, InvalidateRect,
    ReleaseDC, RoundRect, SelectObject, SetBkMode, SetTextColor, BeginPaint, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HBITMAP, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, RGBQUAD,
    SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetLayeredWindowAttributes,
    SetTimer, ShowWindow, TranslateMessage, CW_USEDEFAULT, IDC_ARROW, IDC_CROSS, LWA_ALPHA, MSG,
    SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, WM_APP, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};

const WM_REC_DONE: u32 = WM_APP + 1;
const WM_REGION_DONE: u32 = WM_APP + 2;
const TIMER_DELAY: usize = 1;
const TIMER_TRIM: usize = 2;
const VK_ESCAPE: usize = 0x1B;
const CF_BITMAP: u32 = 2;

#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    debug_event_callback: usize,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

// image/png encoder CLSID {557CF406-1A04-11D3-9A73-0000F81EF32E}
const PNG_CLSID: Guid = Guid {
    data1: 0x557CF406,
    data2: 0x1A04,
    data3: 0x11D3,
    data4: [0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E],
};

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateBitmapFromHBITMAP(hbm: HBITMAP, hpal: *mut c_void, bitmap: *mut *mut c_void) -> i32;
    fn GdipSaveImageToFile(image: *mut c_void, filename: *const u16, clsid: *const Guid, params: *const c_void) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
}

fn default_capture_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("Pictures").join("OmniShell");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn timestamp_name(prefix: &str, ext: &str) -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{prefix}_{secs}.{ext}")
}

fn normalize_rect(a: POINT, b: POINT) -> RECT {
    RECT {
        left: a.x.min(b.x),
        top: a.y.min(b.y),
        right: a.x.max(b.x),
        bottom: a.y.max(b.y),
    }
}

unsafe fn capture_rect_hbm(rc: RECT) -> Result<(HBITMAP, i32, i32), String> {
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);
    let hdc_scr = GetDC(std::ptr::null_mut());
    if hdc_scr.is_null() {
        return Err("GetDC failed".into());
    }
    let hdc_mem = CreateCompatibleDC(hdc_scr);
    let hbm = CreateCompatibleBitmap(hdc_scr, w, h);
    let old = SelectObject(hdc_mem, hbm);
    BitBlt(hdc_mem, 0, 0, w, h, hdc_scr, rc.left, rc.top, SRCCOPY);
    SelectObject(hdc_mem, old);
    DeleteDC(hdc_mem);
    ReleaseDC(std::ptr::null_mut(), hdc_scr);
    Ok((hbm, w, h))
}

unsafe fn save_hbm_png(hbm: HBITMAP, out: &Path) -> Result<(), String> {
    let mut gdi_bm: *mut c_void = std::ptr::null_mut();
    let st = GdipCreateBitmapFromHBITMAP(hbm, std::ptr::null_mut(), &mut gdi_bm);
    if st != 0 || gdi_bm.is_null() {
        return Err(format!("GdipCreateBitmapFromHBITMAP failed ({st})"));
    }
    let wpath = to_wide(&out.to_string_lossy());
    let st2 = GdipSaveImageToFile(gdi_bm, wpath.as_ptr(), &PNG_CLSID, std::ptr::null());
    GdipDisposeImage(gdi_bm);
    if st2 != 0 {
        return Err(format!("GdipSaveImageToFile failed ({st2})"));
    }
    Ok(())
}

unsafe fn copy_hbm_to_clipboard(hwnd: HWND, hbm: HBITMAP) {
    if OpenClipboard(hwnd) != 0 {
        EmptyClipboard();
        SetClipboardData(CF_BITMAP, hbm as _);
        CloseClipboard();
    }
}

fn capture_screen_rgba() -> Result<(u32, u32, Vec<u8>), String> {
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN);
        let h = GetSystemMetrics(SM_CYSCREEN);
        if w <= 0 || h <= 0 {
            return Err("Invalid screen size".into());
        }
        let (hbm, cw, ch) = capture_rect_hbm(RECT { left: 0, top: 0, right: w, bottom: h })?;
        let hdc_scr = GetDC(std::ptr::null_mut());
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cw,
                biHeight: -ch,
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
        let mut buf = vec![0u8; (cw * ch * 4) as usize];
        GetDIBits(hdc_scr, hbm, 0, ch as u32, buf.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS);
        ReleaseDC(std::ptr::null_mut(), hdc_scr);
        DeleteObject(hbm);
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Ok((cw as u32, ch as u32, buf))
    }
}

fn record_gif_worker(out: PathBuf, fps: u32, max_secs: u32, stop: Arc<AtomicBool>, hwnd: isize) {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{imageops::FilterType, Delay, Frame, RgbaImage};

    let delay_ms = (1000 / fps.max(1)).max(40);
    let max_frames = (fps.max(1) * max_secs.max(1)).max(1);
    let mut encoded = 0usize;
    let res = (|| -> Result<usize, String> {
        let f = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        let mut enc = GifEncoder::new_with_speed(f, 15);
        let _ = enc.set_repeat(Repeat::Infinite);
        for _ in 0..max_frames {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if let Ok((w, h, rgba)) = capture_screen_rgba() {
                if let Some(img) = RgbaImage::from_raw(w, h, rgba) {
                    let small = image::imageops::resize(&img, (w / 2).max(320), (h / 2).max(200), FilterType::Nearest);
                    let frame = Frame::from_parts(small, 0, 0, Delay::from_numer_denom_ms(delay_ms, 1));
                    if enc.encode_frame(frame).is_ok() {
                        encoded += 1;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(delay_ms as u64));
        }
        Ok(encoded)
    })();
    stop.store(true, Ordering::Relaxed);
    let ok = if res.is_ok() { encoded } else { 0 };
    unsafe {
        PostMessageW(hwnd as HWND, WM_REC_DONE, ok, 0);
    }
}

#[derive(Clone, Copy)]
enum Hit {
    CapFull,
    CapRegion,
    SetDelay(u32),
    ToggleGif,
    SetFps(u32),
    SetDur(u32),
    OpenFolder,
}

struct HitItem {
    rect: RECT,
    hit: Hit,
}

struct CaptureState {
    cfg: OmniConfig,
    delay_sec: u32,
    pending_region: bool,
    gif_fps: u32,
    gif_secs: u32,
    recording: bool,
    stop_flag: Arc<AtomicBool>,
    last_output: Option<PathBuf>,
    status: String,
    hits: Vec<HitItem>,
    gdiplus_token: usize,
    overlay_hwnd: HWND,
    drag_start: POINT,
    drag_cur: POINT,
    dragging: bool,
    main_hwnd: HWND,
}

thread_local! {
    static STATE: RefCell<Option<CaptureState>> = const { RefCell::new(None) };
}

unsafe fn do_fullscreen_capture(st: &mut CaptureState, hwnd: HWND) {
    ShowWindow(hwnd, SW_HIDE);
    std::thread::sleep(Duration::from_millis(180));
    let w = GetSystemMetrics(SM_CXSCREEN);
    let h = GetSystemMetrics(SM_CYSCREEN);
    let out = default_capture_dir().join(timestamp_name("shot", "png"));
    match capture_rect_hbm(RECT { left: 0, top: 0, right: w, bottom: h }) {
        Ok((hbm, cw, ch)) => {
            match save_hbm_png(hbm, &out) {
                Ok(()) => {
                    copy_hbm_to_clipboard(hwnd, hbm);
                    st.last_output = Some(out.clone());
                    st.status = format!("Saved {cw}x{ch} -> {} (copied)", out.file_name().unwrap_or_default().to_string_lossy());
                }
                Err(e) => {
                    DeleteObject(hbm);
                    st.status = format!("Save failed: {e}");
                }
            }
        }
        Err(e) => st.status = format!("Capture failed: {e}"),
    }
    ShowWindow(hwnd, SW_SHOW);
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(0x00111111);
            FillRect(hdc, &rc, bg);
            DeleteObject(bg);
            STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    if st.dragging {
                        let sel = normalize_rect(st.drag_start, st.drag_cur);
                        let br = CreateSolidBrush(0x00443322);
                        let pen = CreatePen(PS_SOLID, 2, 0x00FFAA22);
                        let ob = SelectObject(hdc, br);
                        let op = SelectObject(hdc, pen);
                        RoundRect(hdc, sel.left, sel.top, sel.right, sel.bottom, 2, 2);
                        SelectObject(hdc, ob);
                        SelectObject(hdc, op);
                        DeleteObject(br);
                        DeleteObject(pen);
                    }
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_KEYDOWN => {
            if wp == VK_ESCAPE {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.dragging = false;
                        st.status = "Region capture cancelled".into();
                        let mh = st.main_hwnd;
                        PostMessageW(mh, WM_REGION_DONE, 0, 0);
                    }
                });
                DestroyWindow(hwnd);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dragging = true;
                    st.drag_start = pt;
                    st.drag_cur = pt;
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            let mut paint_now = false;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging {
                        st.drag_cur = pt;
                        paint_now = true;
                    }
                }
            });
            if paint_now {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            let mut sel_opt: Option<(RECT, HWND)> = None;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging {
                        st.dragging = false;
                        sel_opt = Some((normalize_rect(st.drag_start, pt), st.main_hwnd));
                    }
                }
            });
            DestroyWindow(hwnd);
            if let Some((sel, mh)) = sel_opt {
                if sel.right - sel.left >= 8 && sel.bottom - sel.top >= 8 {
                    std::thread::sleep(Duration::from_millis(80));
                    let out = default_capture_dir().join(timestamp_name("region", "png"));
                    if let Ok((hbm, cw, ch)) = capture_rect_hbm(sel) {
                        if save_hbm_png(hbm, &out).is_ok() {
                            copy_hbm_to_clipboard(mh, hbm);
                            STATE.with(|cell| {
                                if let Some(st) = cell.borrow_mut().as_mut() {
                                    st.last_output = Some(out.clone());
                                    st.status = format!("Saved region {cw}x{ch} -> {} (copied)", out.file_name().unwrap_or_default().to_string_lossy());
                                }
                            });
                        } else {
                            DeleteObject(hbm);
                        }
                    }
                }
                PostMessageW(mh, WM_REGION_DONE, 0, 0);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn start_region_overlay(st: &mut CaptureState, main_hwnd: HWND) {
    ShowWindow(main_hwnd, SW_HIDE);
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls = to_wide("OmniCapOverlayCls");
    let w = GetSystemMetrics(SM_CXSCREEN);
    let h = GetSystemMetrics(SM_CYSCREEN);
    let ov = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        cls.as_ptr(),
        to_wide("Select Region").as_ptr(),
        WS_POPUP | WS_VISIBLE,
        0, 0, w, h,
        std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
    );
    SetLayeredWindowAttributes(ov, 0, 110, LWA_ALPHA);
    st.overlay_hwnd = ov;
}

unsafe fn make_font(hwnd: HWND, px: i32, bold: bool) -> *mut c_void {
    let face = to_wide("Segoe UI");
    CreateFontW(
        -dpi_scale(hwnd, px), 0, 0, 0, if bold { FW_BOLD } else { FW_NORMAL } as i32, 0, 0, 0,
        DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32, (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    )
}

unsafe fn draw_text(hdc: HDC, mut rc: RECT, text: &str, color: u32, flags: u32) {
    SetTextColor(hdc, color);
    let w = to_wide(text);
    DrawTextW(hdc, w.as_ptr(), (w.len() - 1) as i32, &mut rc, flags | DT_NOPREFIX);
}

unsafe fn draw_button(hdc: HDC, hwnd: HWND, rc: RECT, label: &str, active: bool, accent: u32, pal: &ThemePalette) {
    let r = dpi_scale(hwnd, 6);
    let br = CreateSolidBrush(if active { accent } else { pal.panel });
    let pen = CreatePen(PS_SOLID, 1, if active { accent } else { pal.border });
    let ob = SelectObject(hdc, br);
    let op = SelectObject(hdc, pen);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r, r);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br);
    DeleteObject(pen);
    draw_text(hdc, rc, label, if active { 0x00FFFFFF } else { pal.text }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc_win = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let hdc = CreateCompatibleDC(hdc_win);
    let bmp = CreateCompatibleBitmap(hdc_win, w, h);
    let old_bmp = SelectObject(hdc, bmp);

    STATE.with(|cell| {
        let mut g = cell.borrow_mut();
        let Some(st) = g.as_mut() else { return };
        st.hits.clear();

        let pal = get_theme(&st.cfg.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);
        let pad = s(14);
        let gap = s(8);

        let bg = CreateSolidBrush(pal.bg);
        FillRect(hdc, &rc, bg);
        DeleteObject(bg);
        SetBkMode(hdc, TRANSPARENT as i32);

        let f_title = make_font(hwnd, 18, true);
        let f_sub = make_font(hwnd, 12, false);
        let f_btn = make_font(hwnd, 12, true);

        draw_icon_glyph(hdc, RECT { left: pad, top: pad, right: pad + s(28), bottom: pad + s(28) }, IconKind::Play, pal.accent2);
        let of = SelectObject(hdc, f_title);
        draw_text(hdc, RECT { left: pad + s(38), top: pad - s(2), right: w - pad, bottom: pad + s(24) }, "Screen Capture & GIF", pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad + s(38), top: pad + s(22), right: w - pad, bottom: pad + s(40) }, "Fullscreen/region PNG screenshots to clipboard + animated GIF recorder", pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        // Card 1: Screenshot
        let c1_top = pad + s(50);
        let c1_bot = c1_top + s(138);
        let c1 = RECT { left: pad, top: c1_top, right: w - pad, bottom: c1_bot };
        draw_card(hdc, c1, "Screenshot (PNG + Clipboard)", "Saved to Pictures\\OmniShell", pal.accent, &pal);
        let il = c1.left + s(16);
        let ir = c1.right - s(16);

        SelectObject(hdc, f_btn);
        let bw = ((ir - il) - gap) / 2;
        let b_full = RECT { left: il, top: c1.top + s(56), right: il + bw, bottom: c1.top + s(90) };
        let b_reg = RECT { left: b_full.right + gap, top: c1.top + s(56), right: ir, bottom: c1.top + s(90) };
        draw_button(hdc, hwnd, b_full, "Capture Fullscreen", true, pal.accent, &pal);
        draw_button(hdc, hwnd, b_reg, "Capture Region", false, pal.accent, &pal);
        st.hits.push(HitItem { rect: b_full, hit: Hit::CapFull });
        st.hits.push(HitItem { rect: b_reg, hit: Hit::CapRegion });

        let delays = [(0u32, "No Delay"), (3, "3s Delay"), (5, "5s Delay")];
        let dw = ((ir - il) - gap * 2) / 3;
        for (i, &(d, lbl)) in delays.iter().enumerate() {
            let brc = RECT { left: il + i as i32 * (dw + gap), top: c1.top + s(98), right: il + i as i32 * (dw + gap) + dw, bottom: c1.top + s(124) };
            draw_button(hdc, hwnd, brc, lbl, st.delay_sec == d, pal.accent2, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::SetDelay(d) });
        }

        // Card 2: GIF Recorder
        let c2_top = c1_bot + s(12);
        let c2_bot = c2_top + s(142);
        let c2 = RECT { left: pad, top: c2_top, right: w - pad, bottom: c2_bot };
        draw_card(
            hdc,
            c2,
            "Animated GIF Recorder",
            if st.recording { "RECORDING — click Stop to finalize GIF" } else { "Records downscaled 50% compact looping GIF" },
            if st.recording { pal.danger } else { pal.ok },
            &pal,
        );
        let b_gif = RECT { left: il, top: c2.top + s(56), right: ir, bottom: c2.top + s(90) };
        draw_button(
            hdc,
            hwnd,
            b_gif,
            if st.recording { "Stop Recording" } else { "Start GIF Recording" },
            true,
            if st.recording { pal.danger } else { pal.ok },
            &pal,
        );
        st.hits.push(HitItem { rect: b_gif, hit: Hit::ToggleGif });

        let opts: [(Hit, &str, bool); 6] = [
            (Hit::SetFps(5), "5 fps", st.gif_fps == 5),
            (Hit::SetFps(10), "10 fps", st.gif_fps == 10),
            (Hit::SetFps(15), "15 fps", st.gif_fps == 15),
            (Hit::SetDur(5), "5s max", st.gif_secs == 5),
            (Hit::SetDur(10), "10s max", st.gif_secs == 10),
            (Hit::SetDur(30), "30s max", st.gif_secs == 30),
        ];
        let ow = ((ir - il) - gap * 5) / 6;
        for (i, &(hit, lbl, active)) in opts.iter().enumerate() {
            let brc = RECT { left: il + i as i32 * (ow + gap), top: c2.top + s(98), right: il + i as i32 * (ow + gap) + ow, bottom: c2.top + s(126) };
            draw_button(hdc, hwnd, brc, lbl, active, pal.accent, &pal);
            st.hits.push(HitItem { rect: brc, hit });
        }

        // Open output folder button
        let b_dir = RECT { left: pad, top: c2_bot + s(12), right: pad + s(160), bottom: c2_bot + s(42) };
        draw_button(hdc, hwnd, b_dir, "Open Captures Folder", false, pal.accent, &pal);
        st.hits.push(HitItem { rect: b_dir, hit: Hit::OpenFolder });

        // Status footer
        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad, top: h - s(24), right: w - pad, bottom: h - s(4) }, &st.status, pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        SelectObject(hdc, of);
        DeleteObject(f_title);
        DeleteObject(f_sub);
        DeleteObject(f_btn);
    });

    BitBlt(hdc_win, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
    SelectObject(hdc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(hdc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_REGION_DONE => {
            ShowWindow(hwnd, SW_SHOW);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_REC_DONE => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.recording = false;
                    let name = st.last_output.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    st.status = format!("GIF saved ({wp} frames): {name}");
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_TIMER => {
            if wp == TIMER_DELAY {
                windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_DELAY);
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if st.pending_region {
                            st.pending_region = false;
                            start_region_overlay(st, hwnd);
                        } else {
                            do_fullscreen_capture(st, hwnd);
                        }
                    }
                });
                InvalidateRect(hwnd, std::ptr::null(), 0);
            } else if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                let hit = st.hits.iter().find(|it| pt.x >= it.rect.left && pt.x <= it.rect.right && pt.y >= it.rect.top && pt.y <= it.rect.bottom).map(|it| it.hit);
                if let Some(h) = hit {
                    match h {
                        Hit::CapFull => {
                            if st.delay_sec > 0 {
                                st.pending_region = false;
                                st.status = format!("Capturing fullscreen in {}s...", st.delay_sec);
                                SetTimer(hwnd, TIMER_DELAY, st.delay_sec * 1000, None);
                            } else {
                                do_fullscreen_capture(st, hwnd);
                            }
                        }
                        Hit::CapRegion => {
                            if st.delay_sec > 0 {
                                st.pending_region = true;
                                st.status = format!("Starting region selector in {}s...", st.delay_sec);
                                SetTimer(hwnd, TIMER_DELAY, st.delay_sec * 1000, None);
                            } else {
                                start_region_overlay(st, hwnd);
                            }
                        }
                        Hit::SetDelay(d) => st.delay_sec = d,
                        Hit::SetFps(f) => st.gif_fps = f,
                        Hit::SetDur(s) => st.gif_secs = s,
                        Hit::ToggleGif => {
                            if st.recording {
                                st.stop_flag.store(true, Ordering::Relaxed);
                                st.status = "Finalizing GIF...".into();
                            } else {
                                let out = default_capture_dir().join(timestamp_name("rec", "gif"));
                                st.last_output = Some(out.clone());
                                st.recording = true;
                                st.stop_flag = Arc::new(AtomicBool::new(false));
                                let flag = st.stop_flag.clone();
                                let fps = st.gif_fps;
                                let secs = st.gif_secs;
                                let mh = hwnd as isize;
                                st.status = format!("Recording GIF ({fps} fps, max {secs}s)...");
                                std::thread::spawn(move || record_gif_worker(out, fps, secs, flag, mh));
                            }
                        }
                        Hit::OpenFolder => {
                            let dir = default_capture_dir();
                            let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                        }
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            0
        }
        WM_DESTROY => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().take() {
                    st.stop_flag.store(true, Ordering::Relaxed);
                    if st.gdiplus_token != 0 {
                        GdiplusShutdown(st.gdiplus_token);
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    init_win32_app();
    if is_test_mode() {
        let rc = normalize_rect(POINT { x: 100, y: 80 }, POINT { x: 20, y: 10 });
        assert_eq!((rc.left, rc.top, rc.right, rc.bottom), (20, 10, 100, 80));
        return;
    }

    unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput { version: 1, debug_event_callback: 0, suppress_background_thread: 0, suppress_external_codecs: 0 };
        let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());

        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(|s| s.as_str()) == Some("--fullscreen") && args.len() >= 3 {
            let w = GetSystemMetrics(SM_CXSCREEN);
            let h = GetSystemMetrics(SM_CYSCREEN);
            if let Ok((hbm, _, _)) = capture_rect_hbm(RECT { left: 0, top: 0, right: w, bottom: h }) {
                let res = save_hbm_png(hbm, Path::new(&args[2]));
                DeleteObject(hbm);
                GdiplusShutdown(token);
                if res.is_err() {
                    std::process::exit(1);
                }
                return;
            }
        }

        let hinst = GetModuleHandleW(std::ptr::null());
        let ov_cls = to_wide("OmniCapOverlayCls");
        let ov_wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(overlay_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_CROSS),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: ov_cls.as_ptr(),
        };
        RegisterClassW(&ov_wc);

        let cls = to_wide("OmniCaptureCls");
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 560);
        let h = dpi_scale(std::ptr::null_mut(), 480);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), to_wide("OmniShell Screen Capture").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, w, h,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(CaptureState {
                cfg: OmniConfig::load(),
                delay_sec: 0,
                pending_region: false,
                gif_fps: 10,
                gif_secs: 10,
                recording: false,
                stop_flag: Arc::new(AtomicBool::new(false)),
                last_output: None,
                status: "Ready — screenshots save to Pictures\\OmniShell & clipboard".into(),
                hits: Vec::new(),
                gdiplus_token: token,
                overlay_hwnd: std::ptr::null_mut(),
                drag_start: POINT { x: 0, y: 0 },
                drag_cur: POINT { x: 0, y: 0 },
                dragging: false,
                main_hwnd: hwnd,
            });
        });

        SetTimer(hwnd, TIMER_TRIM, 30_000, None);
        empty_working_set();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_rect_and_timestamp() {
        let r = normalize_rect(POINT { x: 50, y: 90 }, POINT { x: 10, y: 20 });
        assert_eq!((r.left, r.top, r.right, r.bottom), (10, 20, 50, 90));
        let n = timestamp_name("shot", "png");
        assert!(n.starts_with("shot_") && n.ends_with(".png"));
    }
}
