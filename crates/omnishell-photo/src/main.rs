#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_icon_btn, empty_working_set, get_theme, init_win32_app, to_wide, IconKind,
    ThemePalette,
};
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchBlt,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD,
    FW_NORMAL, HALFTONE, HBITMAP, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, LoadCursorW,
    MessageBoxW, PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, CW_USEDEFAULT,
    IDC_ARROW, MB_ICONWARNING, MB_OKCANCEL, IDOK, MSG, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WM_TIMER,
    WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const TIMER_TRIM: usize = 1;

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
    fn GdipImageRotateFlip(image: *mut c_void, rotate_flip_type: i32) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
}

const ROTATE_90: i32 = 1;
const ROTATE_270: i32 = 3;

#[derive(Clone, Copy)]
enum Hit {
    Open,
    Prev,
    Next,
    ZoomOut,
    ZoomIn,
    Fit,
    Actual,
    RotLeft,
    RotRight,
    Delete,
}

struct HitItem {
    rect: RECT,
    hit: Hit,
}

struct PhotoState {
    cfg: OmniConfig,
    siblings: Vec<PathBuf>,
    index: usize,
    current_path: Option<PathBuf>,
    file_size_bytes: u64,
    gdi_img: *mut c_void,
    hbm: HBITMAP,
    img_w: i32,
    img_h: i32,
    zoom: f32,
    fit_mode: bool,
    pan_x: i32,
    pan_y: i32,
    dragging: bool,
    drag_start: POINT,
    pan_start: POINT,
    hits: Vec<HitItem>,
    gdiplus_token: usize,
}

thread_local! {
    static STATE: RefCell<Option<PhotoState>> = const { RefCell::new(None) };
}

fn is_image_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("jpg" | "jpeg" | "png" | "bmp" | "gif" | "tif" | "tiff" | "webp")
    )
}

fn clamp_zoom(z: f32) -> f32 {
    z.clamp(0.1, 12.0)
}

fn step_idx(cur: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    let l = len as isize;
    (((cur as isize + delta) % l) + l) as usize % len
}

unsafe fn rebuild_hbm(st: &mut PhotoState) {
    if !st.hbm.is_null() {
        DeleteObject(st.hbm);
        st.hbm = std::ptr::null_mut();
    }
    if st.gdi_img.is_null() {
        st.img_w = 0;
        st.img_h = 0;
        return;
    }
    let mut w = 0u32;
    let mut h = 0u32;
    GdipGetImageWidth(st.gdi_img, &mut w);
    GdipGetImageHeight(st.gdi_img, &mut h);
    let mut hbm: HBITMAP = std::ptr::null_mut();
    if GdipCreateHBITMAPFromBitmap(st.gdi_img, &mut hbm, 0xFF0E121B) == 0 {
        st.hbm = hbm;
        st.img_w = w as i32;
        st.img_h = h as i32;
    }
}

unsafe fn load_image(st: &mut PhotoState, path: &Path, rescan_dir: bool) {
    if !st.gdi_img.is_null() {
        GdipDisposeImage(st.gdi_img);
        st.gdi_img = std::ptr::null_mut();
    }
    let wpath = to_wide(&path.to_string_lossy());
    let mut img: *mut c_void = std::ptr::null_mut();
    if GdipCreateBitmapFromFile(wpath.as_ptr(), &mut img) == 0 && !img.is_null() {
        st.gdi_img = img;
        st.current_path = Some(path.to_path_buf());
        st.file_size_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        st.fit_mode = true;
        st.zoom = 1.0;
        st.pan_x = 0;
        st.pan_y = 0;
    }
    rebuild_hbm(st);

    if rescan_dir {
        st.siblings.clear();
        if let Some(dir) = path.parent() {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.filter_map(|x| x.ok()) {
                    let p = e.path();
                    if p.is_file() && is_image_ext(&p) {
                        st.siblings.push(p);
                    }
                }
            }
            st.siblings.sort();
            st.index = st.siblings.iter().position(|p| p == path).unwrap_or(0);
        }
    }
}

#[cfg(windows)]
fn pick_image_file(hwnd: HWND) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let mut file_buf = [0u16; 1024];
    let filter: Vec<u16> = "Images\0*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff;*.webp\0All Files\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = to_wide("Open Image");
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
            return Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..end])));
        }
    }
    None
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

unsafe fn draw_pill_btn(hdc: HDC, hwnd: HWND, rc: RECT, lbl: &str, pal: &ThemePalette) {
    let r = dpi_scale(hwnd, 6);
    let br = CreateSolidBrush(pal.panel);
    let pen = CreatePen(PS_SOLID, 1, pal.border);
    let ob = SelectObject(hdc, br);
    let op = SelectObject(hdc, pen);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r, r);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br);
    DeleteObject(pen);
    draw_text(hdc, rc, lbl, pal.text, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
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
        let bar_h = s(44);
        let foot_h = s(28);

        let bg = CreateSolidBrush(pal.bg);
        FillRect(hdc, &rc, bg);
        DeleteObject(bg);
        SetBkMode(hdc, TRANSPARENT as i32);

        // Top toolbar
        let top_rc = RECT { left: 0, top: 0, right: w, bottom: bar_h };
        let tb = CreateSolidBrush(pal.card);
        FillRect(hdc, &top_rc, tb);
        DeleteObject(tb);

        let f_btn = make_font(hwnd, 12, true);
        let f_sub = make_font(hwnd, 12, false);
        let of = SelectObject(hdc, f_btn);

        let mut x = s(10);
        let y = s(7);
        let bh = s(30);
        let gap = s(6);
        let btns: &[(Hit, &str, i32, Option<IconKind>)] = &[
            (Hit::Open, "Open", 60, None),
            (Hit::Prev, "", 32, Some(IconKind::Back)),
            (Hit::Next, "", 32, Some(IconKind::Forward)),
            (Hit::ZoomOut, "-", 30, None),
            (Hit::ZoomIn, "+", 30, None),
            (Hit::Fit, "Fit", 44, None),
            (Hit::Actual, "100%", 50, None),
            (Hit::RotLeft, "Rot L", 52, None),
            (Hit::RotRight, "Rot R", 52, None),
            (Hit::Delete, "Delete", 62, None),
        ];
        for &(hit, lbl, bw, ico) in btns {
            let brc = RECT { left: x, top: y, right: x + s(bw), bottom: y + bh };
            if let Some(k) = ico {
                draw_icon_btn(hdc, brc, k, false, false, &pal);
            } else {
                draw_pill_btn(hdc, hwnd, brc, lbl, &pal);
            }
            st.hits.push(HitItem { rect: brc, hit });
            x = brc.right + gap;
        }

        // Image canvas
        let cv = RECT { left: 0, top: bar_h, right: w, bottom: (h - foot_h).max(bar_h + 1) };
        if !st.hbm.is_null() && st.img_w > 0 && st.img_h > 0 {
            let cw = (cv.right - cv.left).max(1) as f32;
            let ch = (cv.bottom - cv.top).max(1) as f32;
            let zoom = if st.fit_mode {
                let z = (cw / st.img_w as f32).min(ch / st.img_h as f32).min(1.0);
                st.zoom = z;
                z
            } else {
                st.zoom
            };
            let dw = (st.img_w as f32 * zoom).round().max(1.0) as i32;
            let dh = (st.img_h as f32 * zoom).round().max(1.0) as i32;
            let dx = cv.left + ((cv.right - cv.left) - dw) / 2 + st.pan_x;
            let dy = cv.top + ((cv.bottom - cv.top) - dh) / 2 + st.pan_y;

            let src_dc = CreateCompatibleDC(hdc);
            let obm = SelectObject(src_dc, st.hbm);
            SetStretchBltMode(hdc, HALFTONE as i32);
            StretchBlt(hdc, dx, dy, dw, dh, src_dc, 0, 0, st.img_w, st.img_h, SRCCOPY);
            SelectObject(src_dc, obm);
            DeleteDC(src_dc);
        } else {
            SelectObject(hdc, f_sub);
            draw_text(hdc, cv, "Click Open (Ctrl+O) or launch with an image path", pal.muted, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }

        // Footer status bar
        let foot_rc = RECT { left: 0, top: h - foot_h, right: w, bottom: h };
        let fb = CreateSolidBrush(pal.card);
        FillRect(hdc, &foot_rc, fb);
        DeleteObject(fb);
        SelectObject(hdc, f_sub);
        let left_txt = match &st.current_path {
            Some(p) => format!(
                "[{}/{}] {}",
                if st.siblings.is_empty() { 1 } else { st.index + 1 },
                st.siblings.len().max(1),
                p.file_name().unwrap_or_default().to_string_lossy()
            ),
            None => "OmniShell Photo Viewer — no image loaded".into(),
        };
        let right_txt = if st.img_w > 0 {
            let kb = (st.file_size_bytes as f64 / 1024.0).max(0.1);
            format!("{}x{}  |  {:.1} KB  |  {:.0}%", st.img_w, st.img_h, kb, st.zoom * 100.0)
        } else {
            String::new()
        };
        draw_text(hdc, RECT { left: s(12), top: h - foot_h, right: w - s(240), bottom: h }, &left_txt, pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        draw_text(hdc, RECT { left: w - s(240), top: h - foot_h, right: w - s(12), bottom: h }, &right_txt, pal.muted, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);

        SelectObject(hdc, of);
        DeleteObject(f_btn);
        DeleteObject(f_sub);
    });

    BitBlt(hdc_win, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
    SelectObject(hdc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(hdc);
    EndPaint(hwnd, &ps);
}

unsafe fn navigate(st: &mut PhotoState, delta: isize) {
    if st.siblings.is_empty() {
        return;
    }
    st.index = step_idx(st.index, st.siblings.len(), delta);
    let next = st.siblings[st.index].clone();
    load_image(st, &next, false);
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
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.fit_mode = false;
                    let factor = if delta > 0 { 1.15 } else { 1.0 / 1.15 };
                    st.zoom = clamp_zoom(st.zoom * factor);
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match wp as u32 {
                        0x25 => navigate(st, -1), // VK_LEFT
                        0x27 => navigate(st, 1),  // VK_RIGHT
                        0xBB | 0x6B => { st.fit_mode = false; st.zoom = clamp_zoom(st.zoom * 1.2); } // +
                        0xBD | 0x6D => { st.fit_mode = false; st.zoom = clamp_zoom(st.zoom / 1.2); } // -
                        0x30 => { st.fit_mode = true; st.pan_x = 0; st.pan_y = 0; } // 0
                        0x31 => { st.fit_mode = false; st.zoom = 1.0; st.pan_x = 0; st.pan_y = 0; } // 1
                        _ => return,
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                if let Some(hit) = st.hits.iter().find(|it| pt.x >= it.rect.left && pt.x <= it.rect.right && pt.y >= it.rect.top && pt.y <= it.rect.bottom).map(|it| it.hit) {
                    match hit {
                        Hit::Open => {
                            if let Some(p) = pick_image_file(hwnd) {
                                load_image(st, &p, true);
                            }
                        }
                        Hit::Prev => navigate(st, -1),
                        Hit::Next => navigate(st, 1),
                        Hit::ZoomOut => { st.fit_mode = false; st.zoom = clamp_zoom(st.zoom / 1.2); }
                        Hit::ZoomIn => { st.fit_mode = false; st.zoom = clamp_zoom(st.zoom * 1.2); }
                        Hit::Fit => { st.fit_mode = true; st.pan_x = 0; st.pan_y = 0; }
                        Hit::Actual => { st.fit_mode = false; st.zoom = 1.0; st.pan_x = 0; st.pan_y = 0; }
                        Hit::RotLeft => {
                            if !st.gdi_img.is_null() {
                                GdipImageRotateFlip(st.gdi_img, ROTATE_270);
                                rebuild_hbm(st);
                            }
                        }
                        Hit::RotRight => {
                            if !st.gdi_img.is_null() {
                                GdipImageRotateFlip(st.gdi_img, ROTATE_90);
                                rebuild_hbm(st);
                            }
                        }
                        Hit::Delete => {
                            if let Some(p) = st.current_path.clone() {
                                let msg_w = to_wide(&format!("Permanently delete?\n{}", p.display()));
                                if MessageBoxW(hwnd, msg_w.as_ptr(), to_wide("Delete Image").as_ptr(), MB_OKCANCEL | MB_ICONWARNING) == IDOK {
                                    if std::fs::remove_file(&p).is_ok() {
                                        st.siblings.retain(|x| x != &p);
                                        if let Some(next) = st.siblings.get(st.index.min(st.siblings.len().saturating_sub(1))).cloned() {
                                            load_image(st, &next, false);
                                        } else {
                                            st.current_path = None;
                                            if !st.gdi_img.is_null() { GdipDisposeImage(st.gdi_img); st.gdi_img = std::ptr::null_mut(); }
                                            rebuild_hbm(st);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                } else {
                    st.dragging = true;
                    st.drag_start = pt;
                    st.pan_start = POINT { x: st.pan_x, y: st.pan_y };
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging {
                        st.pan_x = st.pan_start.x + (pt.x - st.drag_start.x);
                        st.pan_y = st.pan_start.y + (pt.y - st.drag_start.y);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dragging = false;
                }
            });
            0
        }
        WM_TIMER => {
            if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_DESTROY => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().take() {
                    if !st.hbm.is_null() { DeleteObject(st.hbm); }
                    if !st.gdi_img.is_null() { GdipDisposeImage(st.gdi_img); }
                    if st.gdiplus_token != 0 { GdiplusShutdown(st.gdiplus_token); }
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
        assert_eq!(step_idx(0, 5, -1), 4);
        assert!((clamp_zoom(50.0) - 12.0).abs() < 1e-6);
        return;
    }

    unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput { version: 1, debug_event_callback: 0, suppress_background_thread: 0, suppress_external_codecs: 0 };
        let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());

        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OmniPhotoCls");
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 960);
        let h = dpi_scale(std::ptr::null_mut(), 660);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), to_wide("OmniShell Photo Viewer").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, w, h,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );

        let mut st = PhotoState {
            cfg: OmniConfig::load(),
            siblings: Vec::new(),
            index: 0,
            current_path: None,
            file_size_bytes: 0,
            gdi_img: std::ptr::null_mut(),
            hbm: std::ptr::null_mut(),
            img_w: 0,
            img_h: 0,
            zoom: 1.0,
            fit_mode: true,
            pan_x: 0,
            pan_y: 0,
            dragging: false,
            drag_start: POINT { x: 0, y: 0 },
            pan_start: POINT { x: 0, y: 0 },
            hits: Vec::new(),
            gdiplus_token: token,
        };
        if let Some(arg) = std::env::args().nth(1) {
            let p = PathBuf::from(arg);
            if p.exists() {
                load_image(&mut st, &p, true);
            }
        }
        STATE.with(|cell| *cell.borrow_mut() = Some(st));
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
    fn test_zoom_clamp_and_sibling_nav() {
        assert!((clamp_zoom(0.01) - 0.1).abs() < 1e-6);
        assert!((clamp_zoom(99.0) - 12.0).abs() < 1e-6);
        assert_eq!(step_idx(0, 3, -1), 2);
        assert_eq!(step_idx(2, 3, 1), 0);
        assert!(is_image_ext(Path::new("photo.JPEG")));
        assert!(!is_image_ext(Path::new("notes.md")));
    }
}
