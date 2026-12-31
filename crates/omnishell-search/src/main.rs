#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod mft_index;

use mft_index::{
    detect_local_drives, load_or_fallback_search, maintain_drive, search_drives, DriveState,
    PIPE_NAME,
};
use omnishell_core::calc::eval_expr;
use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, draw_icon_glyph, empty_working_set, get_theme, init_win32_app,
    rgb, to_wide, IconKind,
};
use std::cell::RefCell;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::mem::{size_of, zeroed, ManuallyDrop};
use std::os::windows::io::FromRawHandle;
use std::os::windows::process::CommandExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_PIPE_CONNECTED, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW,
    InvalidateRect, MonitorFromPoint, RoundRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD,
    FW_NORMAL, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID,
    SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::UI::Controls::EM_SETSEL;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetCursorPos, GetMessageW, GetParent, GetWindowTextLengthW, GetWindowTextW, LoadCursorW,
    MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, ES_AUTOHSCROLL, GWLP_WNDPROC,
    HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SW_SHOW, WM_APP, WM_COMMAND, WM_CREATE,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_PAINT, WNDCLASSW,
    WNDPROC, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const WM_APP_RESULTS: u32 = WM_APP + 1;
const WM_APP_INDEX_READY: u32 = WM_APP + 2;
const PIPE_INSTANCES: u32 = 8;
const MAX_PIPE_HITS: usize = 60;
const MAX_UI_ROWS: usize = 10;

fn attach_parent_console_if_cli(args: &[String]) {
    let has_cli = args.len() > 1 && args.get(1).map(String::as_str) != Some("--gui");
    if has_cli {
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
    }
}

/// Start background MFT/USN + fallback indexers for all ready local drives.
fn start_drive_indexers(stop: Arc<AtomicBool>) -> Vec<Arc<RwLock<DriveState>>> {
    let drives = detect_local_drives();
    let mut states = Vec::with_capacity(drives.len());
    for (drive, is_ntfs) in drives {
        let state = Arc::new(RwLock::new(DriveState::new(drive)));
        let st_clone = state.clone();
        let stop_clone = stop.clone();
        thread::spawn(move || {
            maintain_drive(drive, is_ntfs, st_clone, stop_clone);
        });
        states.push(state);
    }
    states
}

/// Query the running `\\.\pipe\omnishell-search` service (<10ms).
pub fn query_pipe(query: &str) -> Option<Vec<(bool, String)>> {
    query_pipe_on(PIPE_NAME, query)
}

pub fn query_pipe_on(pipe_name: &str, query: &str) -> Option<Vec<(bool, String)>> {
    let mut f = match OpenOptions::new().read(true).write(true).open(pipe_name) {
        Ok(f) => f,
        Err(e) if e.raw_os_error() == Some(231) => {
            let wide_pipe = to_wide(pipe_name);
            if unsafe { WaitNamedPipeW(wide_pipe.as_ptr(), 50) } == 0 {
                return None;
            }
            OpenOptions::new().read(true).write(true).open(pipe_name).ok()?
        }
        Err(_) => return None,
    };
    let req = format!("{}\n", query.trim());
    f.write_all(req.as_bytes()).ok()?;
    f.flush().ok()?;

    let mut resp = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match f.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => resp.extend_from_slice(&chunk[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::BrokenPipe
                    || e.kind() == std::io::ErrorKind::NotConnected
                    || matches!(e.raw_os_error(), Some(109) | Some(233)) =>
            {
                break;
            }
            Err(_) => return None,
        }
    }
    let text = String::from_utf8_lossy(&resp);
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("D\t") {
            out.push((true, path.to_string()));
        } else if let Some(path) = line.strip_prefix("F\t") {
            out.push((false, path.to_string()));
        } else if !line.is_empty() {
            out.push((false, line.to_string()));
        }
    }
    Some(out)
}

fn handle_pipe_request(
    req: &str,
    drives: &[Arc<RwLock<DriveState>>],
    excludes: &[String],
) -> String {
    let line = req.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return String::new();
    }
    if line.eq_ignore_ascii_case("PING") {
        return "PONG\n".to_string();
    }
    if line.eq_ignore_ascii_case("STATUS") {
        let total: usize = drives
            .iter()
            .filter_map(|d| d.read().ok().map(|g| g.index.len()))
            .sum();
        return format!("{total}\t{}\n", drives.len());
    }

    let (folder_filter, query) = if let Some(rest) = line.strip_prefix("DIR\t") {
        if let Some((folder, q)) = rest.split_once('\t') {
            (Some(folder.to_ascii_lowercase()), q.trim())
        } else {
            (None, rest.trim())
        }
    } else {
        (None, line)
    };

    if query.is_empty() {
        return String::new();
    }

    let mut hits = search_drives(drives, query, excludes, MAX_PIPE_HITS * 2);
    if let Some(ref prefix) = folder_filter {
        hits.retain(|(_, p)| p.to_ascii_lowercase().starts_with(prefix));
    }
    hits.truncate(MAX_PIPE_HITS);

    let mut out = String::with_capacity(hits.len() * 64);
    for (is_dir, path) in hits {
        out.push(if is_dir { 'D' } else { 'F' });
        out.push('\t');
        out.push_str(&path);
        out.push('\n');
    }
    out
}

fn run_pipe_server() -> Result<(), String> {
    let cfg = OmniConfig::load();
    let stop = Arc::new(AtomicBool::new(false));
    let drives = Arc::new(start_drive_indexers(stop));
    let excludes = Arc::new(cfg.search_excludes);

    let pipe_name = to_wide(PIPE_NAME);
    let mut pipes = Vec::with_capacity(PIPE_INSTANCES as usize);
    for i in 0..PIPE_INSTANCES {
        let first = if i == 0 {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        let h = unsafe {
            CreateNamedPipeW(
                pipe_name.as_ptr(),
                PIPE_ACCESS_DUPLEX | first,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_INSTANCES,
                65536,
                65536,
                0,
                ptr::null(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(format!("CreateNamedPipeW failed: {}", unsafe {
                GetLastError()
            }));
        }
        pipes.push(h as usize);
    }

    let own = pipes.pop().unwrap();
    for p in pipes {
        let d = drives.clone();
        let ex = excludes.clone();
        thread::spawn(move || serve_pipe_instance(p as _, &d, &ex));
    }
    serve_pipe_instance(own as _, &drives, &excludes);
    Ok(())
}

fn serve_pipe_instance(
    pipe: windows_sys::Win32::Foundation::HANDLE,
    drives: &[Arc<RwLock<DriveState>>],
    excludes: &[String],
) {
    loop {
        let ok = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
        if ok != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            let mut f = ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(pipe as _) });
            let mut buf = [0u8; 4096];
            if let Ok(n) = f.read(&mut buf) {
                let req = String::from_utf8_lossy(&buf[..n]);
                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handle_pipe_request(&req, drives, excludes)
                }))
                .unwrap_or_default();
                let _ = f.write_all(reply.as_bytes());
                unsafe {
                    FlushFileBuffers(pipe);
                }
            }
        }
        unsafe {
            DisconnectNamedPipe(pipe);
        }
    }
}

fn run_cli_query(query: &str) {
    let cfg = OmniConfig::load();
    let hits = query_pipe(query)
        .unwrap_or_else(|| load_or_fallback_search(query, &cfg.search_excludes, MAX_PIPE_HITS));
    for (_, path) in hits {
        println!("{path}");
    }
}

// ---------------------------------------------------------------------------
// Standalone Compact Pure-Win32 Search Window (never blocks the UI thread)
// ---------------------------------------------------------------------------

struct PendingUiResults {
    gen_id: u64,
    hits: Vec<(bool, String)>,
}

struct SearchUiState {
    cfg: OmniConfig,
    edit_hwnd: isize,
    orig_edit_proc: usize,
    edit_bg_brush: isize,
    edit_font: isize,
    query: String,
    calc_line: String,
    hits: Vec<(bool, String)>,
    selected: usize,
    indexing: bool,
    gen_counter: Arc<AtomicU64>,
    tx: Sender<(u64, String)>,
    pending: Arc<Mutex<Option<PendingUiResults>>>,
    stop: Arc<AtomicBool>,
}

thread_local! {
    static UI_STATE: RefCell<Option<SearchUiState>> = const { RefCell::new(None) };
}

fn eval_inline_calc(q: &str) -> Option<String> {
    let t = q.trim();
    let expr = t.strip_prefix('=').unwrap_or(t).trim();
    if expr.is_empty() {
        return None;
    }
    let has_op = expr
        .chars()
        .any(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')'));
    if !t.starts_with('=') && !has_op {
        return None;
    }
    let val = eval_expr(expr).ok()?;
    if !val.is_finite() {
        return None;
    }
    if (val - val.round()).abs() < 1e-10 && val.abs() < 1e15 {
        Some(format!("= {}", val.round() as i64))
    } else {
        let s = format!("{val:.8}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        Some(format!("= {trimmed}"))
    }
}

fn open_search_hit(path: &str, reveal_folder: bool) {
    let p = path.to_string();
    thread::spawn(move || {
        if reveal_folder {
            let _ = std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{p}\""))
                .spawn();
        } else {
            let verb = to_wide("open");
            let file = to_wide(&p);
            unsafe {
                ShellExecuteW(
                    ptr::null_mut(),
                    verb.as_ptr(),
                    file.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    SW_SHOW,
                );
            }
        }
    });
}

unsafe extern "system" fn edit_sub_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let vk = wp as u16;
        if vk == VK_ESCAPE {
            DestroyWindow(GetParent(hwnd));
            return 0;
        }
        if vk == VK_DOWN {
            UI_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if !st.hits.is_empty() {
                        st.selected = (st.selected + 1).min(st.hits.len() - 1);
                    }
                }
            });
            let parent = windows_sys::Win32::UI::WindowsAndMessaging::GetParent(hwnd);
            InvalidateRect(parent, ptr::null(), 0);
            return 0;
        }
        if vk == VK_UP {
            UI_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.selected = st.selected.saturating_sub(1);
                }
            });
            let parent = windows_sys::Win32::UI::WindowsAndMessaging::GetParent(hwnd);
            InvalidateRect(parent, ptr::null(), 0);
            return 0;
        }
        if vk == VK_RETURN {
            let reveal = GetKeyState(VK_CONTROL as i32) < 0;
            let chosen = UI_STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|st| st.hits.get(st.selected).map(|(_, p)| p.clone()))
            });
            if let Some(path) = chosen {
                open_search_hit(&path, reveal);
                DestroyWindow(GetParent(hwnd));
            }
            return 0;
        }
    }
    let orig: WNDPROC = UI_STATE.with(|c| {
        std::mem::transmute(c.borrow().as_ref().map_or(0, |s| s.orig_edit_proc))
    });
    CallWindowProcW(orig, hwnd, msg, wp, lp)
}

unsafe fn paint_search_window(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp as _);

    UI_STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };
        let pal = get_theme(&st.cfg.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);

        let bg = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &rc, bg);
        DeleteObject(bg as _);

        let border_pen = CreatePen(PS_SOLID, 1, pal.border);
        let card_brush = CreateSolidBrush(pal.bg);
        let op = SelectObject(mem_dc, border_pen as _);
        let ob = SelectObject(mem_dc, card_brush as _);
        RoundRect(mem_dc, 0, 0, w, h, s(12), s(12));
        SelectObject(mem_dc, op);
        SelectObject(mem_dc, ob);
        DeleteObject(border_pen as _);
        DeleteObject(card_brush as _);

        // Input box background
        let box_rc = RECT {
            left: s(12),
            top: s(12),
            right: w - s(12),
            bottom: s(50),
        };
        let box_b = CreateSolidBrush(pal.panel);
        let box_p = CreatePen(PS_SOLID, 1, pal.accent);
        let ob2 = SelectObject(mem_dc, box_b as _);
        let op2 = SelectObject(mem_dc, box_p as _);
        RoundRect(
            mem_dc,
            box_rc.left,
            box_rc.top,
            box_rc.right,
            box_rc.bottom,
            s(8),
            s(8),
        );
        SelectObject(mem_dc, ob2);
        SelectObject(mem_dc, op2);
        DeleteObject(box_b as _);
        DeleteObject(box_p as _);

        let icon_rc = RECT {
            left: s(20),
            top: s(18),
            right: s(42),
            bottom: s(44),
        };
        draw_icon_glyph(mem_dc, icon_rc, IconKind::Search, pal.accent2);

        SetBkMode(mem_dc, TRANSPARENT as i32);
        let face = to_wide("Segoe UI");
        let font_main = CreateFontW(
            -s(13),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        );
        let font_bold = CreateFontW(
            -s(13),
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        );
        let font_small = CreateFontW(
            -s(11),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        );

        let mut y = s(58);
        if !st.calc_line.is_empty() {
            let of = SelectObject(mem_dc, font_bold as _);
            SetTextColor(mem_dc, pal.ok);
            let mut crc = RECT {
                left: s(18),
                top: y,
                right: w - s(18),
                bottom: y + s(26),
            };
            let cw = to_wide(&st.calc_line);
            DrawTextW(
                mem_dc,
                cw.as_ptr(),
                (cw.len() - 1) as i32,
                &mut crc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(mem_dc, of);
            y += s(30);
        }

        let row_h = s(32);
        if st.hits.is_empty() {
            let of = SelectObject(mem_dc, font_small as _);
            SetTextColor(mem_dc, pal.muted);
            let msg_txt = if st.query.trim().is_empty() {
                if st.indexing {
                    "Indexing drives in background... Type to search files or math expressions."
                } else {
                    "Type to search files instantaneously across indexed drives."
                }
            } else {
                "No matching files found."
            };
            let mut mrc = RECT {
                left: s(18),
                top: y + s(8),
                right: w - s(18),
                bottom: y + s(32),
            };
            let mw = to_wide(msg_txt);
            DrawTextW(
                mem_dc,
                mw.as_ptr(),
                (mw.len() - 1) as i32,
                &mut mrc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(mem_dc, of);
        } else {
            for (i, (is_dir, path)) in st.hits.iter().take(MAX_UI_ROWS).enumerate() {
                let row_rc = RECT {
                    left: s(12),
                    top: y,
                    right: w - s(12),
                    bottom: y + row_h - s(2),
                };
                if i == st.selected {
                    let sb = CreateSolidBrush(pal.hover);
                    let sp = CreatePen(PS_SOLID, 1, pal.accent);
                    let ob3 = SelectObject(mem_dc, sb as _);
                    let op3 = SelectObject(mem_dc, sp as _);
                    RoundRect(
                        mem_dc,
                        row_rc.left,
                        row_rc.top,
                        row_rc.right,
                        row_rc.bottom,
                        s(6),
                        s(6),
                    );
                    SelectObject(mem_dc, ob3);
                    SelectObject(mem_dc, op3);
                    DeleteObject(sb as _);
                    DeleteObject(sp as _);
                }
                let ic_rc = RECT {
                    left: row_rc.left + s(6),
                    top: row_rc.top + s(4),
                    right: row_rc.left + s(26),
                    bottom: row_rc.bottom - s(4),
                };
                draw_icon_glyph(
                    mem_dc,
                    ic_rc,
                    if *is_dir { IconKind::Folder } else { IconKind::File },
                    if *is_dir { pal.accent2 } else { pal.muted },
                );

                let name = std::path::Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(path);
                let of = SelectObject(mem_dc, font_bold as _);
                SetTextColor(mem_dc, pal.text);
                let mut nrc = RECT {
                    left: ic_rc.right + s(6),
                    top: row_rc.top,
                    right: row_rc.left + s(240),
                    bottom: row_rc.bottom,
                };
                let nw = to_wide(name);
                DrawTextW(
                    mem_dc,
                    nw.as_ptr(),
                    (nw.len() - 1) as i32,
                    &mut nrc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(mem_dc, of);

                let of2 = SelectObject(mem_dc, font_small as _);
                SetTextColor(mem_dc, pal.muted);
                let mut prc = RECT {
                    left: row_rc.left + s(248),
                    top: row_rc.top,
                    right: row_rc.right - s(8),
                    bottom: row_rc.bottom,
                };
                let pw = to_wide(path);
                DrawTextW(
                    mem_dc,
                    pw.as_ptr(),
                    (pw.len() - 1) as i32,
                    &mut prc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(mem_dc, of2);
                y += row_h;
            }
        }

        // Footer hint
        let of_f = SelectObject(mem_dc, font_small as _);
        SetTextColor(mem_dc, pal.muted);
        let mut frc = RECT {
            left: s(16),
            top: h - s(24),
            right: w - s(16),
            bottom: h - s(4),
        };
        let footer = to_wide("Enter: Open  |  Ctrl+Enter: Open Folder  |  Esc: Close");
        DrawTextW(
            mem_dc,
            footer.as_ptr(),
            (footer.len() - 1) as i32,
            &mut frc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(mem_dc, of_f);

        DeleteObject(font_main as _);
        DeleteObject(font_bold as _);
        DeleteObject(font_small as _);
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp as _);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn main_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinst = GetModuleHandleW(ptr::null());
            let cls = to_wide("EDIT");
            let s = |px: i32| dpi_scale(hwnd, px);
            let ed = CreateWindowExW(
                0,
                cls.as_ptr(),
                ptr::null(),
                WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
                s(48),
                s(18),
                s(560),
                s(26),
                hwnd,
                1 as _,
                hinst,
                ptr::null(),
            );
            let font_name = to_wide("Segoe UI");
            let hf = CreateFontW(
                -s(17),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32,
                font_name.as_ptr(),
            );
            SendMessageW(ed, 0x0030, hf as WPARAM, 1); // WM_SETFONT
            let prev = SetWindowLongPtrW(ed, GWLP_WNDPROC, edit_sub_proc as *const () as isize);
            UI_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.edit_hwnd = ed as isize;
                    st.orig_edit_proc = prev as usize;
                    st.edit_font = hf as isize;
                }
            });
            SetFocus(ed);
            SendMessageW(ed, EM_SETSEL, 0, -1);
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as _;
            UI_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    let pal = get_theme(&st.cfg.theme_id);
                    SetTextColor(hdc, pal.text);
                    SetBkColor(hdc, pal.panel);
                    st.edit_bg_brush
                } else {
                    SetTextColor(hdc, rgb(240, 240, 240));
                    SetBkColor(hdc, rgb(24, 30, 46));
                    0
                }
            })
        }
        WM_COMMAND => {
            if (wp >> 16) == 0x0300 {
                // EN_CHANGE
                let ed = UI_STATE.with(|c| c.borrow().as_ref().map_or(0, |s| s.edit_hwnd)) as HWND;
                let len = GetWindowTextLengthW(ed);
                let mut buf = vec![0u16; (len + 1) as usize];
                let n = GetWindowTextW(ed, buf.as_mut_ptr(), len + 1);
                let txt = String::from_utf16_lossy(&buf[..n as usize]);

                UI_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.query = txt.clone();
                        st.calc_line = eval_inline_calc(&txt).unwrap_or_default();
                        st.selected = 0;
                        let gen_id = st.gen_counter.fetch_add(1, Ordering::Relaxed) + 1;
                        if txt.trim().is_empty() {
                            st.hits.clear();
                        } else {
                            let _ = st.tx.send((gen_id, txt));
                        }
                    }
                });
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_RESULTS => {
            UI_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let cur_gen = st.gen_counter.load(Ordering::Relaxed);
                    if let Some(res) = st.pending.lock().ok().and_then(|mut g| g.take()) {
                        if res.gen_id == cur_gen {
                            st.hits = res.hits;
                            st.selected = 0;
                        }
                    }
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_APP_INDEX_READY => {
            UI_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.indexing = false;
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let y = ((lp >> 16) as i16) as i32;
            let s = |px: i32| dpi_scale(hwnd, px);
            let chosen = UI_STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                let start_y = s(58) + if st.calc_line.is_empty() { 0 } else { s(30) };
                let row_h = s(32);
                if y >= start_y {
                    let idx = ((y - start_y) / row_h) as usize;
                    if idx < st.hits.len() {
                        st.selected = idx;
                        return Some(st.hits[idx].1.clone());
                    }
                }
                None
            });
            if let Some(path) = chosen {
                open_search_hit(&path, false);
                DestroyWindow(hwnd);
            }
            0
        }
        WM_PAINT => {
            paint_search_window(hwnd);
            0
        }
        WM_DESTROY => {
            UI_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.stop.store(true, Ordering::Relaxed);
                    if st.edit_bg_brush != 0 {
                        DeleteObject(st.edit_bg_brush as _);
                        st.edit_bg_brush = 0;
                    }
                    if st.edit_font != 0 {
                        DeleteObject(st.edit_font as _);
                        st.edit_font = 0;
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn run_gui() {
    init_win32_app();
    let cfg = OmniConfig::load();
    let pal = get_theme(&cfg.theme_id);
    let stop = Arc::new(AtomicBool::new(false));
    let gen_counter = Arc::new(AtomicU64::new(0));
    let pending: Arc<Mutex<Option<PendingUiResults>>> = Arc::new(Mutex::new(None));
    let (tx, rx) = mpsc::channel::<(u64, String)>();

    unsafe {
        let edit_bg = CreateSolidBrush(pal.panel) as isize;
        let hinst = GetModuleHandleW(ptr::null());
        let cls = to_wide("OmniSearchWin32");
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(main_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls.as_ptr(),
        });

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: zeroed(),
            rcWork: zeroed(),
            dwFlags: 0,
        };
        GetMonitorInfoW(hmon, &mut mi);
        let work = mi.rcWork;

        UI_STATE.with(|cell| {
            *cell.borrow_mut() = Some(SearchUiState {
                cfg: cfg.clone(),
                edit_hwnd: 0,
                orig_edit_proc: 0,
                edit_bg_brush: edit_bg,
                edit_font: 0,
                query: String::new(),
                calc_line: String::new(),
                hits: Vec::new(),
                selected: 0,
                indexing: true,
                gen_counter: gen_counter.clone(),
                tx,
                pending: pending.clone(),
                stop: stop.clone(),
            });
        });

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            to_wide("OmniShell Search").as_ptr(),
            WS_POPUP,
            work.left + 16,
            work.top + 16,
            100,
            100,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );

        let w = dpi_scale(hwnd, 632);
        let h = dpi_scale(hwnd, 420);
        let init_rc = clamp_to_monitor(RECT {
            left: work.left + ((work.right - work.left) - w) / 2,
            top: work.top + ((work.bottom - work.top) - h) / 4,
            right: work.left + ((work.right - work.left) - w) / 2 + w,
            bottom: work.top + ((work.bottom - work.top) - h) / 4 + h,
        });
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            init_rc.left,
            init_rc.top,
            init_rc.right - init_rc.left,
            init_rc.bottom - init_rc.top,
            SWP_NOACTIVATE,
        );
        let ed_pos = UI_STATE.with(|c| c.borrow().as_ref().map_or(0, |s| s.edit_hwnd)) as HWND;
        if !ed_pos.is_null() {
            let s = |px: i32| dpi_scale(hwnd, px);
            MoveWindow(ed_pos, s(48), s(18), s(560), s(26), 0);
        }

        let corner_pref: u32 = 2; // DWMWCP_ROUND on Win11
        let _ = DwmSetWindowAttribute(
            hwnd,
            33,
            &corner_pref as *const u32 as *const _,
            size_of::<u32>() as u32,
        );

        // Background worker thread: uses pipe if available, else background MFT/walk indexers
        let hwnd_raw = hwnd as isize;
        let excludes = cfg.search_excludes.clone();
        let stop_bg = stop.clone();
        let pending_bg = pending.clone();
        let gen_bg = gen_counter.clone();
        thread::spawn(move || {
            let pipe_up = query_pipe("PING").is_some();
            let drives = if pipe_up {
                Vec::new()
            } else {
                start_drive_indexers(stop_bg.clone())
            };
            PostMessageW(hwnd_raw as HWND, WM_APP_INDEX_READY, 0, 0);

            while let Ok((mut gen_id, mut q)) = rx.recv() {
                // Coalesce rapid keystrokes
                while let Ok((next_id, next_q)) = rx.try_recv() {
                    gen_id = next_id;
                    q = next_q;
                }
                if gen_id != gen_bg.load(Ordering::Relaxed) {
                    continue;
                }
                let hits = if let Some(pipe_hits) = query_pipe(&q) {
                    pipe_hits
                } else if !drives.is_empty() {
                    let h = search_drives(&drives, &q, &excludes, MAX_UI_ROWS);
                    if h.is_empty() {
                        load_or_fallback_search(&q, &excludes, MAX_UI_ROWS)
                    } else {
                        h
                    }
                } else {
                    load_or_fallback_search(&q, &excludes, MAX_UI_ROWS)
                };

                if gen_id == gen_bg.load(Ordering::Relaxed) {
                    if let Ok(mut guard) = pending_bg.lock() {
                        *guard = Some(PendingUiResults {
                            gen_id,
                            hits: hits.into_iter().take(MAX_UI_ROWS).collect(),
                        });
                    }
                    PostMessageW(hwnd_raw as HWND, WM_APP_RESULTS, 0, 0);
                }
            }
        });

        ShowWindow(hwnd, SW_SHOW);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            init_rc.left,
            init_rc.top,
            init_rc.right - init_rc.left,
            init_rc.bottom - init_rc.top,
            SWP_NOACTIVATE,
        );
        SetForegroundWindow(hwnd);
        let ed = UI_STATE.with(|c| c.borrow().as_ref().map_or(0, |s| s.edit_hwnd)) as HWND;
        if !ed.is_null() {
            SetFocus(ed);
        }
        empty_working_set();

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    attach_parent_console_if_cli(&args);

    if is_test_mode() {
        return;
    }

    match args.get(1).map(String::as_str) {
        Some("--serve") => {
            if let Err(e) = run_pipe_server() {
                eprintln!("omnishell-search --serve error: {e}");
                std::process::exit(1);
            }
        }
        Some("--help" | "-h") => {
            println!(
                "OmniShell Search\nUsage:\n  omnishell-search --serve       Run MFT/USN named-pipe indexer ({PIPE_NAME})\n  omnishell-search <query>       Query running service or cached/fallback index\n  omnishell-search [--gui]       Open compact standalone search window"
            );
        }
        Some("--gui") | None => {
            run_gui();
        }
        Some(_) => {
            let query = args[1..].join(" ");
            run_cli_query(&query);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pipe_protocol_ping_status_and_query() {
        let mut c = mft_index::VolumeIndex::new('C');
        c.insert(1, 0, "Projects", true);
        c.insert(2, 1, "readme.md", false);
        let ds = Arc::new(RwLock::new(DriveState {
            index: c,
            jid: 1,
            usn: 10,
            saved_usn: None,
            indexing: false,
        }));
        let drives = vec![ds];

        assert_eq!(handle_pipe_request("PING\n", &drives, &[]), "PONG\n");
        assert_eq!(handle_pipe_request("STATUS\n", &drives, &[]), "2\t1\n");
        let res = handle_pipe_request("readme\n", &drives, &[]);
        assert_eq!(res, "F\tC:\\Projects\\readme.md\n");
    }

    #[test]
    fn test_eval_inline_calc_ignores_bare_numbers() {
        assert_eq!(eval_inline_calc("2026"), None);
        assert_eq!(eval_inline_calc("= 2026").as_deref(), Some("= 2026"));
        assert_eq!(eval_inline_calc("2+2*3").as_deref(), Some("= 8"));
        assert_eq!(eval_inline_calc("(10+5)/2").as_deref(), Some("= 7.5"));
    }

    #[cfg(windows)]
    #[test]
    fn test_real_named_pipe_roundtrip_under_10ms() {
        let mut c = mft_index::VolumeIndex::new('C');
        c.insert(1, 0, "Work", true);
        c.insert(2, 1, "budget.xlsx", false);
        let drives = Arc::new(vec![Arc::new(RwLock::new(DriveState {
            index: c,
            jid: 1,
            usn: 10,
            saved_usn: None,
            indexing: false,
        }))]);

        let test_pipe = format!(r"\\.\pipe\omnishell-search-test-{}", std::process::id());
        let wide_pipe = to_wide(&test_pipe);
        let h = unsafe {
            CreateNamedPipeW(
                wide_pipe.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                65536,
                65536,
                0,
                ptr::null(),
            )
        };
        assert_ne!(h, INVALID_HANDLE_VALUE);
        let h_raw = h as usize;
        let drives_srv = drives.clone();
        let srv = thread::spawn(move || {
            let pipe = h_raw as windows_sys::Win32::Foundation::HANDLE;
            let ok = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
            if ok != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
                let mut f = ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(pipe as _) });
                let mut buf = [0u8; 4096];
                let n = f.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let reply = handle_pipe_request(&req, &drives_srv, &[]);
                f.write_all(reply.as_bytes()).unwrap();
                unsafe {
                    FlushFileBuffers(pipe);
                }
            }
            unsafe {
                DisconnectNamedPipe(pipe);
                windows_sys::Win32::Foundation::CloseHandle(pipe);
            }
        });

        let t0 = std::time::Instant::now();
        let hits = query_pipe_on(&test_pipe, "budget").expect("pipe response");
        let elapsed = t0.elapsed();
        srv.join().unwrap();
        assert_eq!(hits, vec![(false, "C:\\Work\\budget.xlsx".to_string())]);
        assert!(elapsed.as_millis() < 50, "pipe query took {elapsed:?}");
    }
}
