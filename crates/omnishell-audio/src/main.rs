#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_glyph, draw_toggle_pill, empty_working_set, get_theme,
    init_win32_app, to_wide, IconKind, ThemePalette,
};
use std::cell::RefCell;
use std::ffi::c_void;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, LoadCursorW,
    PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, CW_USEDEFAULT, IDC_ARROW, MSG,
    WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const TIMER_TICK: usize = 1;
const TIMER_TRIM: usize = 2;
const PORTS: &[u16] = &[8080, 8888, 9090];

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
const IID_IAUDIO_ENDPOINT_VOLUME: GUID = GUID::from_u128(0x5CDF2C82_841E_4546_9722_0CF74078229A);

#[repr(C)]
struct ComObj {
    vtbl: *const *const c_void,
}

unsafe fn with_endpoint_vol<R>(f: impl FnOnce(*mut ComObj) -> R) -> Option<R> {
    let hr_init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
    let mut out = None;
    let mut enumerator: *mut ComObj = std::ptr::null_mut();
    if CoCreateInstance(
        &CLSID_MM_DEVICE_ENUMERATOR,
        std::ptr::null_mut(),
        CLSCTX_ALL,
        &IID_IMM_DEVICE_ENUMERATOR,
        &mut enumerator as *mut *mut ComObj as *mut *mut c_void,
    ) >= 0
        && !enumerator.is_null()
    {
        let ev = (*enumerator).vtbl;
        let get_default: unsafe extern "system" fn(*mut ComObj, i32, i32, *mut *mut ComObj) -> i32 =
            std::mem::transmute(*ev.add(4));
        let rel_enum: unsafe extern "system" fn(*mut ComObj) -> u32 = std::mem::transmute(*ev.add(2));
        let mut device: *mut ComObj = std::ptr::null_mut();
        if get_default(enumerator, 0, 0, &mut device) >= 0 && !device.is_null() {
            let dv = (*device).vtbl;
            let activate: unsafe extern "system" fn(*mut ComObj, *const GUID, u32, *const c_void, *mut *mut ComObj) -> i32 =
                std::mem::transmute(*dv.add(3));
            let rel_dev: unsafe extern "system" fn(*mut ComObj) -> u32 = std::mem::transmute(*dv.add(2));
            let mut ep: *mut ComObj = std::ptr::null_mut();
            if activate(device, &IID_IAUDIO_ENDPOINT_VOLUME, CLSCTX_ALL, std::ptr::null(), &mut ep) >= 0 && !ep.is_null() {
                out = Some(f(ep));
                let rel_ep: unsafe extern "system" fn(*mut ComObj) -> u32 = std::mem::transmute(*(*ep).vtbl.add(2));
                rel_ep(ep);
            }
            rel_dev(device);
        }
        rel_enum(enumerator);
    }
    if hr_init >= 0 {
        CoUninitialize();
    }
    out
}

fn get_master_volume() -> (f32, bool) {
    unsafe {
        with_endpoint_vol(|ep| {
            let vt = (*ep).vtbl;
            let get_scalar: unsafe extern "system" fn(*mut ComObj, *mut f32) -> i32 = std::mem::transmute(*vt.add(9));
            let get_mute: unsafe extern "system" fn(*mut ComObj, *mut i32) -> i32 = std::mem::transmute(*vt.add(15));
            let mut lvl = 0.5f32;
            let mut mute = 0i32;
            let _ = get_scalar(ep, &mut lvl);
            let _ = get_mute(ep, &mut mute);
            (lvl.clamp(0.0, 1.0), mute != 0)
        })
        .unwrap_or((0.5, false))
    }
}

fn set_master_volume(level: f32) {
    let clamped = level.clamp(0.0, 1.0);
    unsafe {
        let _ = with_endpoint_vol(|ep| {
            let set_scalar: unsafe extern "system" fn(*mut ComObj, f32, *const GUID) -> i32 =
                std::mem::transmute(*(*ep).vtbl.add(7));
            set_scalar(ep, clamped, std::ptr::null())
        });
    }
}

fn set_master_mute(mute: bool) {
    unsafe {
        let _ = with_endpoint_vol(|ep| {
            let set_m: unsafe extern "system" fn(*mut ComObj, i32, *const GUID) -> i32 =
                std::mem::transmute(*(*ep).vtbl.add(14));
            set_m(ep, if mute { 1 } else { 0 }, std::ptr::null())
        });
    }
}

fn is_audio_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("mp3" | "wav" | "flac" | "ogg" | "m4a" | "wma" | "aac")
    )
}

fn audio_mime(name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    if low.ends_with(".mp3") { "audio/mpeg" }
    else if low.ends_with(".wav") { "audio/wav" }
    else if low.ends_with(".flac") { "audio/flac" }
    else if low.ends_with(".ogg") { "audio/ogg" }
    else if low.ends_with(".m4a") || low.ends_with(".aac") { "audio/mp4" }
    else { "application/octet-stream" }
}

fn sanitize_rel_name(raw: &str) -> Option<String> {
    let dec = url_decode(raw);
    if dec.is_empty() || dec.contains("..") || dec.contains('/') || dec.contains('\\') {
        return None;
    }
    Some(dec)
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(hex) = std::str::from_utf8(&b[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn local_lan_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

fn default_music_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join("Music"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn list_tracks(folder: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(folder) {
        for e in rd.filter_map(|x| x.ok()) {
            let p = e.path();
            if p.is_file() && is_audio_ext(&p) {
                if let Some(n) = p.file_name().and_then(|x| x.to_str()) {
                    out.push(n.to_string());
                }
            }
        }
    }
    out.sort();
    out
}

fn parse_range_header(req: &str, total: u64) -> Option<(u64, u64)> {
    for line in req.lines() {
        if let Some(rest) = line.strip_prefix("Range: bytes=").or_else(|| line.strip_prefix("range: bytes=")) {
            let spec = rest.trim();
            let (a, b) = spec.split_once('-')?;
            let start = a.trim().parse::<u64>().ok()?;
            if start >= total {
                return None;
            }
            let end = if b.trim().is_empty() {
                total.saturating_sub(1)
            } else {
                b.trim().parse::<u64>().ok()?.min(total.saturating_sub(1))
            };
            if end >= start {
                return Some((start, end));
            }
        }
    }
    None
}

struct ServerHandle {
    running: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
}

fn start_server(folder: PathBuf, port: u16) -> Result<ServerHandle, String> {
    let listener = TcpListener::bind(("0.0.0.0", port)).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let running = Arc::new(AtomicBool::new(true));
    let requests = Arc::new(AtomicUsize::new(0));
    let r_flag = running.clone();
    let req_cnt = requests.clone();

    std::thread::spawn(move || {
        while r_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let f = folder.clone();
                    let rc = req_cnt.clone();
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 4096];
                        let Ok(n) = stream.read(&mut buf) else { return };
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let first = req.lines().next().unwrap_or("");
                        let path_part = first.split_whitespace().nth(1).unwrap_or("/");
                        rc.fetch_add(1, Ordering::Relaxed);

                        if path_part == "/" {
                            let tracks = list_tracks(&f);
                            let mut html = String::from("<!doctype html><html><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'><title>OmniShell Audio</title><style>body{background:#0f1420;color:#ecf2ff;font-family:Segoe UI,sans-serif;padding:20px;max-width:720px;margin:auto}h2{color:#38bdf8}.row{display:flex;flex-direction:column;background:#1a2234;border:1px solid #2b3854;border-radius:10px;padding:12px;margin:10px 0}audio{width:100%;margin-top:8px}a{color:#7dd3fc;text-decoration:none}</style></head><body><h2>OmniShell Audio Stream</h2>");
                            if tracks.is_empty() {
                                html.push_str("<p>No audio files found in shared folder.</p>");
                            }
                            for t in &tracks {
                                let esc = t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                                html.push_str(&format!("<div class='row'><a href='/file/{esc}'>{esc}</a><audio controls preload='none' src='/file/{esc}'></audio></div>"));
                            }
                            html.push_str("</body></html>");
                            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", html.len(), html);
                            let _ = stream.write_all(resp.as_bytes());
                        } else if let Some(raw_name) = path_part.strip_prefix("/file/") {
                            let Some(clean) = sanitize_rel_name(raw_name) else {
                                let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
                                return;
                            };
                            let target = f.join(&clean);
                            let Ok(mut file) = std::fs::File::open(&target) else {
                                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                                return;
                            };
                            let total = file.metadata().map(|m| m.len()).unwrap_or(0);
                            let mime = audio_mime(&clean);
                            if let Some((start, end)) = parse_range_header(&req, total) {
                                let len = end - start + 1;
                                let hdr = format!("HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
                                if stream.write_all(hdr.as_bytes()).is_ok() && file.seek(SeekFrom::Start(start)).is_ok() {
                                    let _ = std::io::copy(&mut file.take(len), &mut stream);
                                }
                            } else {
                                let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n");
                                if stream.write_all(hdr.as_bytes()).is_ok() {
                                    let _ = std::io::copy(&mut file, &mut stream);
                                }
                            }
                        } else {
                            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                }
                Err(_) => break,
            }
        }
    });

    Ok(ServerHandle { running, requests })
}

#[cfg(windows)]
fn pick_folder(hwnd: HWND) -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW};
    let title = to_wide("Select Audio Library Folder");
    let mut bi: BROWSEINFOW = unsafe { std::mem::zeroed() };
    bi.hwndOwner = hwnd;
    bi.lpszTitle = title.as_ptr();
    bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
    unsafe {
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() { return None; }
        let mut buf = [0u16; 1024];
        let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
        CoTaskMemFree(pidl as *const _);
        if ok != 0 {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])));
        }
    }
    None
}

#[cfg(windows)]
fn copy_text(hwnd: HWND, text: &str) {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let wide = to_wide(text);
    unsafe {
        if OpenClipboard(hwnd) == 0 { return; }
        EmptyClipboard();
        let bytes = wide.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if !hmem.is_null() {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                GlobalUnlock(hmem);
                SetClipboardData(13, hmem as _); // CF_UNICODETEXT
            }
        }
        CloseClipboard();
    }
}

#[derive(Clone, Copy)]
enum Hit {
    VolBar,
    ToggleMute,
    PickFolder,
    ToggleServer,
    SetPort(u16),
    OpenUrl,
    CopyUrl,
}

struct HitItem {
    rect: RECT,
    hit: Hit,
}

struct AudioState {
    cfg: OmniConfig,
    volume: f32,
    muted: bool,
    dragging_vol: bool,
    vol_bar: RECT,
    folder: PathBuf,
    track_count: usize,
    port: u16,
    lan_ip: String,
    server: Option<ServerHandle>,
    status: String,
    hits: Vec<HitItem>,
}

thread_local! {
    static STATE: RefCell<Option<AudioState>> = const { RefCell::new(None) };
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
        let f_lbl = make_font(hwnd, 13, true);
        let f_btn = make_font(hwnd, 12, true);

        draw_icon_glyph(hdc, RECT { left: pad, top: pad, right: pad + s(28), bottom: pad + s(28) }, IconKind::Play, pal.accent2);
        let of = SelectObject(hdc, f_title);
        draw_text(hdc, RECT { left: pad + s(38), top: pad - s(2), right: w - pad, bottom: pad + s(24) }, "Audio & LAN Streamer", pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad + s(38), top: pad + s(22), right: w - pad, bottom: pad + s(40) }, "Master volume control + AjooBlast LAN HTTP audio server with range seeking", pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        // Card 1: Master Volume
        let c1_top = pad + s(50);
        let c1_bot = c1_top + s(112);
        let c1 = RECT { left: pad, top: c1_top, right: w - pad, bottom: c1_bot };
        let pct = (st.volume * 100.0).round() as i32;
        draw_card(
            hdc,
            c1,
            "Master Output Volume",
            if st.muted { "MUTED (click pill to unmute)" } else { "Windows Core Audio endpoint" },
            if st.muted { pal.danger } else { pal.accent },
            &pal,
        );
        let il = c1.left + s(16);
        let ir = c1.right - s(16);

        let m_pill = RECT { left: ir - s(48), top: c1.top + s(16), right: ir, bottom: c1.top + s(38) };
        draw_toggle_pill(hdc, m_pill, !st.muted, &pal);
        st.hits.push(HitItem { rect: m_pill, hit: Hit::ToggleMute });

        SelectObject(hdc, f_lbl);
        draw_text(hdc, RECT { left: il, top: c1.top + s(60), right: il + s(60), bottom: c1.top + s(90) }, &format!("{pct}%"), pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let bar = RECT { left: il + s(58), top: c1.top + s(62), right: ir, bottom: c1.top + s(88) };
        let cy = (bar.top + bar.bottom) / 2;
        let th = s(8).max(6);
        let br_bg = CreateSolidBrush(pal.border);
        let pen_bg = CreatePen(PS_SOLID, 1, pal.border);
        let ob = SelectObject(hdc, br_bg);
        let op = SelectObject(hdc, pen_bg);
        RoundRect(hdc, bar.left, cy - th / 2, bar.right, cy + th / 2, th, th);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(br_bg);
        DeleteObject(pen_bg);
        let fw = ((bar.right - bar.left) as f32 * st.volume.clamp(0.0, 1.0)).round() as i32;
        if fw > 2 {
            let fc = if st.muted { pal.muted } else { pal.accent2 };
            let br_f = CreateSolidBrush(fc);
            let pen_f = CreatePen(PS_SOLID, 1, fc);
            let ob2 = SelectObject(hdc, br_f);
            let op2 = SelectObject(hdc, pen_f);
            RoundRect(hdc, bar.left, cy - th / 2, bar.left + fw, cy + th / 2, th, th);
            SelectObject(hdc, ob2);
            SelectObject(hdc, op2);
            DeleteObject(br_f);
            DeleteObject(pen_f);
        }
        st.vol_bar = bar;
        st.hits.push(HitItem { rect: bar, hit: Hit::VolBar });

        // Card 2: AjooBlast LAN Audio Server
        let c2_top = c1_bot + s(12);
        let c2_bot = c2_top + s(172);
        let c2 = RECT { left: pad, top: c2_top, right: w - pad, bottom: c2_bot };
        let srv_on = st.server.is_some();
        let reqs = st.server.as_ref().map(|s| s.requests.load(Ordering::Relaxed)).unwrap_or(0);
        let srv_desc = if srv_on {
            format!("STREAMING on http://{}:{}  ({} tracks, {} reqs)", st.lan_ip, st.port, st.track_count, reqs)
        } else {
            format!("Stopped — {} ({} audio tracks)", st.folder.display(), st.track_count)
        };
        draw_card(hdc, c2, "AjooBlast LAN Audio Server", &srv_desc, if srv_on { pal.ok } else { pal.muted }, &pal);

        let srv_pill = RECT { left: ir - s(48), top: c2.top + s(16), right: ir, bottom: c2.top + s(38) };
        draw_toggle_pill(hdc, srv_pill, srv_on, &pal);
        st.hits.push(HitItem { rect: srv_pill, hit: Hit::ToggleServer });

        SelectObject(hdc, f_btn);
        let b_dir = RECT { left: il, top: c2.top + s(58), right: il + s(130), bottom: c2.top + s(86) };
        let b_open = RECT { left: b_dir.right + gap, top: c2.top + s(58), right: b_dir.right + gap + s(128), bottom: c2.top + s(86) };
        let b_copy = RECT { left: b_open.right + gap, top: c2.top + s(58), right: ir, bottom: c2.top + s(86) };
        draw_button(hdc, hwnd, b_dir, "Pick Folder", false, pal.accent, &pal);
        draw_button(hdc, hwnd, b_open, "Open in Browser", srv_on, pal.ok, &pal);
        draw_button(hdc, hwnd, b_copy, "Copy URL", false, pal.accent, &pal);
        st.hits.push(HitItem { rect: b_dir, hit: Hit::PickFolder });
        st.hits.push(HitItem { rect: b_open, hit: Hit::OpenUrl });
        st.hits.push(HitItem { rect: b_copy, hit: Hit::CopyUrl });

        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: il, top: c2.top + s(96), right: ir, bottom: c2.top + s(116) }, "Server Port:", pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        SelectObject(hdc, f_btn);
        let pw = ((ir - il) - gap * 2) / 3;
        for (i, &p) in PORTS.iter().enumerate() {
            let brc = RECT { left: il + i as i32 * (pw + gap), top: c2.top + s(118), right: il + i as i32 * (pw + gap) + pw, bottom: c2.top + s(148) };
            draw_button(hdc, hwnd, brc, &format!(":{p}"), st.port == p, pal.accent, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::SetPort(p) });
        }

        // Status footer
        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad, top: h - s(24), right: w - pad, bottom: h - s(4) }, &st.status, pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        SelectObject(hdc, of);
        DeleteObject(f_title);
        DeleteObject(f_sub);
        DeleteObject(f_lbl);
        DeleteObject(f_btn);
    });

    BitBlt(hdc_win, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
    SelectObject(hdc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(hdc);
    EndPaint(hwnd, &ps);
}

fn update_vol_from_x(st: &mut AudioState, x: i32) {
    let span = (st.vol_bar.right - st.vol_bar.left).max(1) as f32;
    let lvl = ((x - st.vol_bar.left) as f32 / span).clamp(0.0, 1.0);
    st.volume = lvl;
    set_master_volume(lvl);
    st.status = format!("Volume set to {}%", (lvl * 100.0).round() as i32);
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
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                if let Some(hit) = st.hits.iter().find(|it| pt.x >= it.rect.left && pt.x <= it.rect.right && pt.y >= it.rect.top && pt.y <= it.rect.bottom).map(|it| it.hit) {
                    match hit {
                        Hit::VolBar => {
                            st.dragging_vol = true;
                            update_vol_from_x(st, pt.x);
                        }
                        Hit::ToggleMute => {
                            st.muted = !st.muted;
                            set_master_mute(st.muted);
                            st.status = if st.muted { "Audio muted" } else { "Audio unmuted" }.into();
                        }
                        Hit::PickFolder => {
                            if let Some(p) = pick_folder(hwnd) {
                                st.track_count = list_tracks(&p).len();
                                st.folder = p;
                                if let Some(s) = st.server.take() {
                                    s.running.store(false, Ordering::Relaxed);
                                    if let Ok(ns) = start_server(st.folder.clone(), st.port) {
                                        st.server = Some(ns);
                                    }
                                }
                                st.status = format!("Folder set: {} ({} tracks)", st.folder.display(), st.track_count);
                            }
                        }
                        Hit::ToggleServer => {
                            if let Some(s) = st.server.take() {
                                s.running.store(false, Ordering::Relaxed);
                                st.status = "Audio server stopped".into();
                            } else {
                                match start_server(st.folder.clone(), st.port) {
                                    Ok(s) => {
                                        st.status = format!("Streaming at http://{}:{}", st.lan_ip, st.port);
                                        st.server = Some(s);
                                    }
                                    Err(e) => st.status = format!("Server error: {e}"),
                                }
                            }
                        }
                        Hit::SetPort(p) => {
                            st.port = p;
                            if let Some(s) = st.server.take() {
                                s.running.store(false, Ordering::Relaxed);
                                if let Ok(ns) = start_server(st.folder.clone(), st.port) {
                                    st.server = Some(ns);
                                }
                            }
                            st.status = format!("Port set to {p}");
                        }
                        Hit::OpenUrl => {
                            let url = format!("http://{}:{}", st.lan_ip, st.port);
                            let _ = std::process::Command::new("cmd.exe").args(["/C", "start", "", &url]).spawn();
                        }
                        Hit::CopyUrl => {
                            let url = format!("http://{}:{}", st.lan_ip, st.port);
                            copy_text(hwnd, &url);
                            st.status = format!("Copied {url}");
                        }
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as i32;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging_vol {
                        update_vol_from_x(st, x);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dragging_vol = false;
                }
            });
            0
        }
        WM_TIMER => {
            if wp == TIMER_TICK {
                let (v, m) = get_master_volume();
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if !st.dragging_vol {
                            st.volume = v;
                            st.muted = m;
                        }
                    }
                });
                InvalidateRect(hwnd, std::ptr::null(), 0);
            } else if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_DESTROY => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().take() {
                    if let Some(s) = st.server {
                        s.running.store(false, Ordering::Relaxed);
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
        assert_eq!(sanitize_rel_name("../secret.mp3"), None);
        assert_eq!(audio_mime("song.mp3"), "audio/mpeg");
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OmniAudioCls");
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 560);
        let h = dpi_scale(std::ptr::null_mut(), 440);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), to_wide("OmniShell Audio & Streamer").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, w, h,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );

        let folder = default_music_dir();
        let track_count = list_tracks(&folder).len();
        let (volume, muted) = get_master_volume();
        STATE.with(|cell| {
            *cell.borrow_mut() = Some(AudioState {
                cfg: OmniConfig::load(),
                volume,
                muted,
                dragging_vol: false,
                vol_bar: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                folder,
                track_count,
                port: PORTS[0],
                lan_ip: local_lan_ip(),
                server: None,
                status: "Ready".into(),
                hits: Vec::new(),
            });
        });
        SetTimer(hwnd, TIMER_TICK, 1500, None);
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
    fn test_audio_helpers_and_range() {
        assert!(is_audio_ext(Path::new("track.MP3")));
        assert!(is_audio_ext(Path::new("clip.flac")));
        assert!(!is_audio_ext(Path::new("doc.pdf")));
        assert_eq!(audio_mime("a.ogg"), "audio/ogg");
        assert_eq!(sanitize_rel_name("..%2Fsecret.mp3"), None);
        assert_eq!(sanitize_rel_name("My%20Song.mp3").as_deref(), Some("My Song.mp3"));
        assert_eq!(parse_range_header("GET / HTTP/1.1\r\nRange: bytes=10-99\r\n", 1000), Some((10, 99)));
        assert_eq!(parse_range_header("Range: bytes=500-\r\n", 1000), Some((500, 999)));
    }
}
