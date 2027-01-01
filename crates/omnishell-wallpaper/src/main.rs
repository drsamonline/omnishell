#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_glyph, draw_toggle_pill, empty_working_set, get_theme,
    init_win32_app, to_wide, IconKind, ThemePalette,
};
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD,
    FW_NORMAL, HALFTONE, HBITMAP, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, CW_USEDEFAULT,
    IDC_ARROW, MSG, WM_APP, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_PAINT, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const WM_SCAN_DONE: u32 = WM_APP + 1;
const TIMER_SLIDE: usize = 1;
const TIMER_TRIM: usize = 2;

const INTERVALS: &[(u64, &str)] = &[(60, "1m"), (300, "5m"), (900, "15m"), (1800, "30m"), (3600, "1h")];
const STYLES: &[(&str, &str, &str)] = &[
    ("Fill", "10", "0"),
    ("Fit", "6", "0"),
    ("Stretch", "2", "0"),
    ("Center", "0", "0"),
    ("Tile", "0", "1"),
];

// Minimal GDI+ flat API for zero-bloat PNG/JPEG/BMP/GIF decoding.
#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    debug_event_callback: usize,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateBitmapFromFile(filename: *const u16, bitmap: *mut *mut c_void) -> i32;
    fn GdipCreateHBITMAPFromBitmap(bitmap: *mut c_void, hbm: *mut HBITMAP, background: u32) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
}

#[derive(Clone, Copy)]
enum Hit {
    PickFile,
    ApplyCurrent,
    PickFolder,
    ToggleSlideshow,
    PrevImage,
    NextImage,
    SetInterval(u64),
    SetStyle(usize),
}

struct HitItem {
    rect: RECT,
    hit: Hit,
}

struct WallState {
    cfg: OmniConfig,
    current_path: String,
    images: Vec<PathBuf>,
    index: usize,
    style_idx: usize,
    slideshow_on: bool,
    last_switch: Instant,
    preview_bm: HBITMAP,
    preview_w: i32,
    preview_h: i32,
    scan_rx: Option<Receiver<Vec<PathBuf>>>,
    status: String,
    hits: Vec<HitItem>,
    gdiplus_token: usize,
}

thread_local! {
    static STATE: RefCell<Option<WallState>> = const { RefCell::new(None) };
}

fn is_image_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp")
    )
}

fn step_index(cur: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    let l = len as isize;
    (((cur as isize + delta) % l) + l) as usize % len
}

unsafe fn load_preview_bitmap(path: &str) -> (HBITMAP, i32, i32) {
    if path.is_empty() || !Path::new(path).exists() {
        return (std::ptr::null_mut(), 0, 0);
    }
    let wide = to_wide(path);
    let mut img: *mut c_void = std::ptr::null_mut();
    if GdipCreateBitmapFromFile(wide.as_ptr(), &mut img) != 0 || img.is_null() {
        return (std::ptr::null_mut(), 0, 0);
    }
    let mut w = 0u32;
    let mut h = 0u32;
    GdipGetImageWidth(img, &mut w);
    GdipGetImageHeight(img, &mut h);
    let mut hbm: HBITMAP = std::ptr::null_mut();
    let st = GdipCreateHBITMAPFromBitmap(img, &mut hbm, 0xFF1A1E2E);
    GdipDisposeImage(img);
    if st != 0 || hbm.is_null() {
        return (std::ptr::null_mut(), 0, 0);
    }
    (hbm, w as i32, h as i32)
}

#[cfg(windows)]
fn read_current_wallpaper() -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER};
    let mut buf = [0u16; 1024];
    unsafe {
        if SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as *mut _, 0) != 0 {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            return String::from_utf16_lossy(&buf[..end]);
        }
    }
    String::new()
}

#[cfg(windows)]
fn apply_wallpaper_style(style_idx: usize) {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE, REG_SZ,
    };
    let &(_, ws, tile) = STYLES.get(style_idx).unwrap_or(&STYLES[0]);
    let sub = to_wide("Control Panel\\Desktop");
    unsafe {
        let mut hkey = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_WRITE, &mut hkey) == 0 {
            let set_sz = |name: &str, val: &str| {
                let n = to_wide(name);
                let v = to_wide(val);
                RegSetValueExW(hkey, n.as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
            };
            set_sz("WallpaperStyle", ws);
            set_sz("TileWallpaper", tile);
            RegCloseKey(hkey);
        }
    }
}

#[cfg(windows)]
fn apply_wallpaper(path: &str, style_idx: usize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
    };
    apply_wallpaper_style(style_idx);
    let mut wide = to_wide(path);
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide.as_mut_ptr() as *mut _,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        ) != 0
    }
}

#[cfg(windows)]
fn pick_image_file(hwnd: HWND) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let mut file_buf = [0u16; 1024];
    let filter: Vec<u16> = "Images\0*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp\0All Files\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = to_wide("Select Wallpaper Image");
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    unsafe {
        if GetOpenFileNameW(&mut ofn) != 0 {
            let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            return Some(String::from_utf16_lossy(&file_buf[..end]));
        }
    }
    None
}

#[cfg(windows)]
fn pick_folder(hwnd: HWND) -> Option<String> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW};
    let title = to_wide("Select Wallpaper Slideshow Folder");
    let mut bi: BROWSEINFOW = unsafe { std::mem::zeroed() };
    bi.hwndOwner = hwnd;
    bi.lpszTitle = title.as_ptr();
    bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    unsafe {
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
        CoTaskMemFree(pidl as *const _);
        if ok != 0 {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            return Some(String::from_utf16_lossy(&buf[..end]));
        }
    }
    None
}

fn spawn_folder_scan(hwnd: HWND, folder: String) -> Receiver<Vec<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    let hwnd_raw = hwnd as isize;
    std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&folder) {
            for e in rd.filter_map(|x| x.ok()) {
                let p = e.path();
                if p.is_file() && is_image_ext(&p) {
                    out.push(p);
                }
            }
        }
        out.sort();
        let _ = tx.send(out);
        unsafe {
            PostMessageW(hwnd_raw as HWND, WM_SCAN_DONE, 0, 0);
        }
    });
    rx
}

unsafe fn set_preview(st: &mut WallState, path: String) {
    if !st.preview_bm.is_null() {
        DeleteObject(st.preview_bm);
        st.preview_bm = std::ptr::null_mut();
    }
    st.current_path = path;
    let (bm, pw, ph) = load_preview_bitmap(&st.current_path);
    st.preview_bm = bm;
    st.preview_w = pw;
    st.preview_h = ph;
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

unsafe fn draw_button(hdc: HDC, hwnd: HWND, rc: RECT, label: &str, active: bool, pal: &ThemePalette) {
    let r = dpi_scale(hwnd, 6);
    let br = CreateSolidBrush(if active { pal.accent } else { pal.panel });
    let pen = CreatePen(PS_SOLID, 1, if active { pal.accent2 } else { pal.border });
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

        // Header
        draw_icon_glyph(hdc, RECT { left: pad, top: pad, right: pad + s(28), bottom: pad + s(28) }, IconKind::Color, pal.accent2);
        let of = SelectObject(hdc, f_title);
        draw_text(hdc, RECT { left: pad + s(38), top: pad - s(2), right: w - pad, bottom: pad + s(24) }, "Wallpaper Studio", pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad + s(38), top: pad + s(22), right: w - pad, bottom: pad + s(40) }, "Preview, fit styles, and scheduled desktop folder slideshow", pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        // Card 1: Preview
        let c1_top = pad + s(50);
        let prev_h = (h - s(330)).clamp(s(140), s(300));
        let c1_bot = c1_top + s(66) + prev_h;
        let c1 = RECT { left: pad, top: c1_top, right: w - pad, bottom: c1_bot };
        let fname = if st.current_path.is_empty() {
            "No wallpaper selected".to_string()
        } else {
            Path::new(&st.current_path).file_name().and_then(|n| n.to_str()).unwrap_or(&st.current_path).to_string()
        };
        draw_card(hdc, c1, "Preview", &fname, pal.accent, &pal);

        let inner_l = c1.left + s(16);
        let inner_r = c1.right - s(16);
        let p_rc = RECT { left: inner_l, top: c1.top + s(54), right: inner_r, bottom: c1.bottom - s(12) };
        let p_bg = CreateSolidBrush(pal.panel);
        FillRect(hdc, &p_rc, p_bg);
        DeleteObject(p_bg);
        if !st.preview_bm.is_null() && st.preview_w > 0 && st.preview_h > 0 {
            let box_w = (p_rc.right - p_rc.left).max(1) as f32;
            let box_h = (p_rc.bottom - p_rc.top).max(1) as f32;
            let scale = (box_w / st.preview_w as f32).min(box_h / st.preview_h as f32);
            let dw = (st.preview_w as f32 * scale).round() as i32;
            let dh = (st.preview_h as f32 * scale).round() as i32;
            let dx = p_rc.left + ((p_rc.right - p_rc.left) - dw) / 2;
            let dy = p_rc.top + ((p_rc.bottom - p_rc.top) - dh) / 2;
            let src_dc = CreateCompatibleDC(hdc);
            let obm = SelectObject(src_dc, st.preview_bm);
            SetStretchBltMode(hdc, HALFTONE as i32);
            StretchBlt(hdc, dx, dy, dw, dh, src_dc, 0, 0, st.preview_w, st.preview_h, SRCCOPY);
            SelectObject(src_dc, obm);
            DeleteDC(src_dc);
        } else {
            draw_text(hdc, p_rc, "No preview available — pick an image or folder", pal.muted, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }

        SelectObject(hdc, f_btn);
        let b_pick = RECT { left: inner_r - s(184), top: c1.top + s(14), right: inner_r - s(92), bottom: c1.top + s(40) };
        let b_apply = RECT { left: inner_r - s(84), top: c1.top + s(14), right: inner_r, bottom: c1.top + s(40) };
        draw_button(hdc, hwnd, b_pick, "Pick Image", false, &pal);
        draw_button(hdc, hwnd, b_apply, "Apply Now", true, &pal);
        st.hits.push(HitItem { rect: b_pick, hit: Hit::PickFile });
        st.hits.push(HitItem { rect: b_apply, hit: Hit::ApplyCurrent });

        // Card 2: Fit Style
        let c2_top = c1_bot + s(10);
        let c2_bot = c2_top + s(96);
        let c2 = RECT { left: pad, top: c2_top, right: w - pad, bottom: c2_bot };
        draw_card(hdc, c2, "Wallpaper Fit Style", "Choose how the image scales onto your desktop", pal.accent2, &pal);
        let sw = ((inner_r - inner_l) - gap * (STYLES.len() as i32 - 1)) / STYLES.len() as i32;
        for (i, &(label, _, _)) in STYLES.iter().enumerate() {
            let brc = RECT { left: inner_l + i as i32 * (sw + gap), top: c2.top + s(56), right: inner_l + i as i32 * (sw + gap) + sw, bottom: c2.top + s(84) };
            draw_button(hdc, hwnd, brc, label, st.style_idx == i, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::SetStyle(i) });
        }

        // Card 3: Folder Slideshow
        let c3_top = c2_bot + s(10);
        let c3_bot = c3_top + s(126);
        let c3 = RECT { left: pad, top: c3_top, right: w - pad, bottom: c3_bot };
        let fdesc = if st.cfg.wallpaper_folder.is_empty() {
            "Pick a folder of images to rotate automatically".to_string()
        } else {
            format!("{} ({} images)", st.cfg.wallpaper_folder, st.images.len())
        };
        draw_card(hdc, c3, "Folder Slideshow", &fdesc, if st.slideshow_on { pal.ok } else { pal.muted }, &pal);

        let slide_pill = RECT { left: inner_r - s(48), top: c3.top + s(16), right: inner_r, bottom: c3.top + s(38) };
        draw_toggle_pill(hdc, slide_pill, st.slideshow_on, &pal);
        st.hits.push(HitItem { rect: slide_pill, hit: Hit::ToggleSlideshow });

        let b_folder = RECT { left: inner_l, top: c3.top + s(56), right: inner_l + s(124), bottom: c3.top + s(82) };
        let b_prev = RECT { left: b_folder.right + gap, top: c3.top + s(56), right: b_folder.right + gap + s(72), bottom: c3.top + s(82) };
        let b_next = RECT { left: b_prev.right + gap, top: c3.top + s(56), right: b_prev.right + gap + s(72), bottom: c3.top + s(82) };
        draw_button(hdc, hwnd, b_folder, "Pick Folder", false, &pal);
        draw_button(hdc, hwnd, b_prev, "Prev", false, &pal);
        draw_button(hdc, hwnd, b_next, "Next", false, &pal);
        st.hits.push(HitItem { rect: b_folder, hit: Hit::PickFolder });
        st.hits.push(HitItem { rect: b_prev, hit: Hit::PrevImage });
        st.hits.push(HitItem { rect: b_next, hit: Hit::NextImage });

        let iw = ((inner_r - inner_l) - gap * (INTERVALS.len() as i32 - 1)) / INTERVALS.len() as i32;
        for (i, &(sec, lbl)) in INTERVALS.iter().enumerate() {
            let brc = RECT { left: inner_l + i as i32 * (iw + gap), top: c3.top + s(90), right: inner_l + i as i32 * (iw + gap) + iw, bottom: c3.top + s(116) };
            draw_button(hdc, hwnd, brc, lbl, st.cfg.wallpaper_interval_sec == sec, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::SetInterval(sec) });
        }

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

unsafe fn cycle_slideshow(st: &mut WallState, delta: isize) {
    if st.images.is_empty() {
        st.status = "No images in selected folder".into();
        return;
    }
    st.index = step_index(st.index, st.images.len(), delta);
    let p = st.images[st.index].to_string_lossy().to_string();
    set_preview(st, p.clone());
    let ok = apply_wallpaper(&p, st.style_idx);
    st.last_switch = Instant::now();
    st.status = if ok {
        format!("Applied [{}/{}] {}", st.index + 1, st.images.len(), p)
    } else {
        format!("Failed to set wallpaper: {p}")
    };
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
        WM_SCAN_DONE => {
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                if let Some(rx) = st.scan_rx.take() {
                    if let Ok(list) = rx.try_recv() {
                        st.status = format!("Found {} images in slideshow folder", list.len());
                        st.images = list;
                        st.index = 0;
                        if let Some(first) = st.images.first() {
                            if st.current_path.is_empty() {
                                set_preview(st, first.to_string_lossy().to_string());
                            }
                        }
                    }
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
            });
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
                        Hit::PickFile => {
                            if let Some(p) = pick_image_file(hwnd) {
                                set_preview(st, p.clone());
                                st.status = format!("Selected {p}");
                            }
                        }
                        Hit::ApplyCurrent => {
                            if st.current_path.is_empty() {
                                st.status = "Pick an image first".into();
                            } else if apply_wallpaper(&st.current_path, st.style_idx) {
                                st.status = format!("Wallpaper applied ({})", STYLES[st.style_idx].0);
                            } else {
                                st.status = "Failed to apply wallpaper".into();
                            }
                        }
                        Hit::PickFolder => {
                            if let Some(dir) = pick_folder(hwnd) {
                                st.cfg.wallpaper_folder = dir.clone();
                                let _ = st.cfg.save();
                                st.scan_rx = Some(spawn_folder_scan(hwnd, dir.clone()));
                                st.status = format!("Scanning {dir}...");
                            }
                        }
                        Hit::ToggleSlideshow => {
                            st.slideshow_on = !st.slideshow_on;
                            st.last_switch = Instant::now();
                            st.status = if st.slideshow_on { "Slideshow running" } else { "Slideshow paused" }.into();
                        }
                        Hit::PrevImage => cycle_slideshow(st, -1),
                        Hit::NextImage => cycle_slideshow(st, 1),
                        Hit::SetInterval(sec) => {
                            st.cfg.wallpaper_interval_sec = sec;
                            let _ = st.cfg.save();
                            st.status = format!("Interval set to {sec}s");
                        }
                        Hit::SetStyle(idx) => {
                            st.style_idx = idx;
                            if !st.current_path.is_empty() {
                                let _ = apply_wallpaper(&st.current_path, idx);
                            }
                            st.status = format!("Fit style: {}", STYLES[idx].0);
                        }
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            0
        }
        WM_TIMER => {
            if wp == TIMER_SLIDE {
                STATE.with(|cell| {
                    let mut g = cell.borrow_mut();
                    let Some(st) = g.as_mut() else { return };
                    if st.slideshow_on
                        && !st.images.is_empty()
                        && st.last_switch.elapsed() >= Duration::from_secs(st.cfg.wallpaper_interval_sec.max(10))
                    {
                        cycle_slideshow(st, 1);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                });
            } else if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_DESTROY => {
            STATE.with(|cell| {
                if let Some(mut st) = cell.borrow_mut().take() {
                    if !st.preview_bm.is_null() {
                        DeleteObject(st.preview_bm);
                        st.preview_bm = std::ptr::null_mut();
                    }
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
        assert_eq!(step_index(0, 3, -1), 2);
        return;
    }

    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--set") && args.len() >= 3 {
        let ok = apply_wallpaper(&args[2], 0);
        if !ok {
            std::process::exit(1);
        }
        return;
    }

    unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput { version: 1, debug_event_callback: 0, suppress_background_thread: 0, suppress_external_codecs: 0 };
        let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());

        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OmniWallpaperCls");
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 660);
        let h = dpi_scale(std::ptr::null_mut(), 620);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), to_wide("OmniShell Wallpaper Studio").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, w, h,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );

        let cfg = OmniConfig::load();
        let cur = read_current_wallpaper();
        let (preview_bm, preview_w, preview_h) = load_preview_bitmap(&cur);
        let scan_rx = if !cfg.wallpaper_folder.is_empty() {
            Some(spawn_folder_scan(hwnd, cfg.wallpaper_folder.clone()))
        } else {
            None
        };

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(WallState {
                cfg,
                current_path: cur,
                images: Vec::new(),
                index: 0,
                style_idx: 0,
                slideshow_on: false,
                last_switch: Instant::now(),
                preview_bm,
                preview_w,
                preview_h,
                scan_rx,
                status: "Ready".into(),
                hits: Vec::new(),
                gdiplus_token: token,
            });
        });

        SetTimer(hwnd, TIMER_SLIDE, 1000, None);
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
    fn test_image_ext_and_step_index() {
        assert!(is_image_ext(Path::new("a.PNG")));
        assert!(is_image_ext(Path::new("b.webp")));
        assert!(!is_image_ext(Path::new("c.txt")));
        assert_eq!(step_index(0, 4, -1), 3);
        assert_eq!(step_index(3, 4, 1), 0);
        assert_eq!(step_index(0, 0, 1), 0);
    }
}
