#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case)]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, empty_working_set, get_theme, init_win32_app, to_wide,
    ThemePalette,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Globalization::{
    MultiByteToWideChar, WideCharToMultiByte, CP_ACP,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    LineTo, MoveToEx, RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_SWISS,
    FW_BOLD, FW_NORMAL, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL, EM_SETCUEBANNER, NMHDR};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE,
    VK_F3, VK_MENU, VK_OEM_MINUS, VK_OEM_PLUS, VK_RETURN, VK_SHIFT, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowTextLengthW, GetWindowTextW, LoadCursorW, MessageBoxW, MoveWindow, PostQuitMessage,
    RegisterClassW, SendMessageW, SetTimer, SetWindowTextW, ShowWindow, TranslateMessage,
    EN_CHANGE, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_NOHIDESEL,
    ES_WANTRETURN, IDC_ARROW, IDNO, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_YESNOCANCEL,
    MSG, SW_HIDE, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_NOTIFY, WM_PAINT,
    WM_SETFONT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CHILD, WS_HSCROLL,
    WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const APP_CLASS: &str = "OmniShellNotepadCls";
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_TRIM: usize = 1;
const IDC_FIND_EDIT: usize = 4101;
const IDC_EDITOR_BASE: usize = 4200;

// RichEdit constants (MSFTEDIT_CLASS / RICHEDIT50W)
const WM_USER: u32 = 0x0400;
const EM_EXGETSEL: u32 = WM_USER + 52;
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const EM_EXLINEFROMCHAR: u32 = WM_USER + 54;
const EM_EXSETSEL: u32 = WM_USER + 55;
const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;
const EM_SETCHARFORMAT: u32 = WM_USER + 68;
const EM_SETEVENTMASK: u32 = WM_USER + 69;
const EM_SETTARGETDEVICE: u32 = WM_USER + 72;
const EM_SETUNDOLIMIT: u32 = WM_USER + 82;
const EM_SETTEXTMODE: u32 = WM_USER + 89;
const EM_SETZOOM: u32 = WM_USER + 225;
const EM_LINEINDEX: u32 = 0x00BB;
const EM_LINEFROMCHAR: u32 = 0x00C9;
const EM_SETMARGINS: u32 = 0x00D3;
const TM_PLAINTEXT: usize = 1;
const ENM_CHANGE: isize = 1;
const ENM_SELCHANGE: isize = 0x0008_0000;
const EN_SELCHANGE_NOTIFY: u32 = 0x0702;
const SCF_DEFAULT: usize = 0;
const SCF_ALL: usize = 4;
const CFM_COLOR: u32 = 0x4000_0000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CHARRANGE {
    cpMin: i32,
    cpMax: i32,
}

#[repr(C)]
struct CHARFORMATW {
    cbSize: u32,
    dwMask: u32,
    dwEffects: u32,
    yHeight: i32,
    yOffset: i32,
    crTextColor: u32,
    bCharSet: u8,
    bPitchAndFamily: u8,
    szFaceName: [u16; 32],
}

static SUPPRESS_CHANGE: AtomicBool = AtomicBool::new(false);
static NEXT_EDITOR_ID: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(IDC_EDITOR_BASE);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enc {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Ansi,
}

impl Enc {
    pub fn label(self) -> &'static str {
        match self {
            Enc::Utf8 => "UTF-8",
            Enc::Utf8Bom => "UTF-8 BOM",
            Enc::Utf16Le => "UTF-16 LE",
            Enc::Utf16Be => "UTF-16 BE",
            Enc::Ansi => "ANSI",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnd {
    Crlf,
    Lf,
}

impl LineEnd {
    pub fn label(self) -> &'static str {
        match self {
            LineEnd::Crlf => "CRLF",
            LineEnd::Lf => "LF",
        }
    }
}

pub fn detect_line_end(text: &str) -> LineEnd {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count();
    if lf > 2 * crlf {
        LineEnd::Lf
    } else {
        LineEnd::Crlf
    }
}

pub fn normalize_line_ends(text: &str, le: LineEnd) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    match le {
        LineEnd::Crlf => unified.replace('\n', "\r\n"),
        LineEnd::Lf => unified,
    }
}

pub fn decode_bytes(bytes: &[u8]) -> Option<(String, Enc, LineEnd)> {
    let utf16 = |b: &[u8], f: fn([u8; 2]) -> u16| -> Option<String> {
        if !b.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect();
        String::from_utf16(&units).ok()
    };

    let (text, enc) = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => (String::from_utf8(rest.to_vec()).ok()?, Enc::Utf8Bom),
        [0xFF, 0xFE, rest @ ..] => (utf16(rest, u16::from_le_bytes)?, Enc::Utf16Le),
        [0xFE, 0xFF, rest @ ..] => (utf16(rest, u16::from_be_bytes)?, Enc::Utf16Be),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_string(), Enc::Utf8),
            Err(_) => {
                let s = ansi_to_string(bytes);
                if s.contains('\u{FFFD}') {
                    return None;
                }
                (s, Enc::Ansi)
            }
        },
    };
    if text.contains('\0') {
        return None;
    }
    let le = detect_line_end(&text);
    Some((text, enc, le))
}

pub fn encode_text(text: &str, enc: Enc, le: LineEnd) -> Vec<u8> {
    let norm = normalize_line_ends(text, le);
    match enc {
        Enc::Utf8 => norm.into_bytes(),
        Enc::Utf8Bom => [&[0xEF, 0xBB, 0xBF], norm.as_bytes()].concat(),
        Enc::Utf16Le => [0xFFu8, 0xFE]
            .into_iter()
            .chain(norm.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Enc::Utf16Be => [0xFEu8, 0xFF]
            .into_iter()
            .chain(norm.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
        Enc::Ansi => string_to_ansi(&norm).unwrap_or_else(|| norm.into_bytes()),
    }
}

fn ansi_to_string(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    unsafe {
        let n = MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, std::ptr::null_mut(), 0);
        if n <= 0 {
            return String::new();
        }
        let mut u = vec![0u16; n as usize];
        MultiByteToWideChar(CP_ACP, 0, b.as_ptr(), b.len() as i32, u.as_mut_ptr(), n);
        String::from_utf16_lossy(&u)
    }
}

fn string_to_ansi(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() {
        return Some(Vec::new());
    }
    let u: Vec<u16> = s.encode_utf16().collect();
    let mut b = vec![0u8; u.len() * 4];
    let n = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            u.as_ptr(),
            u.len() as i32,
            b.as_mut_ptr(),
            b.len() as i32,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if n <= 0 {
        return None;
    }
    b.truncate(n as usize);
    (ansi_to_string(&b) == s).then_some(b)
}

/// Parse CLI file paths, handling Windows IFEO replacement where `args[1]` is `notepad.exe`.
pub fn parse_cli_paths(args: &[String]) -> Vec<PathBuf> {
    let mut slice = if args.len() > 1 { &args[1..] } else { &[] };
    if let Some(first) = slice.first() {
        let fname = Path::new(first)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if fname.eq_ignore_ascii_case("notepad.exe") {
            slice = &slice[1..];
        }
    }
    slice
        .iter()
        .filter(|a| !a.starts_with('/') && !a.starts_with('-'))
        .map(PathBuf::from)
        .collect()
}

pub fn find_in_utf16(
    haystack: &[u16],
    needle: &[u16],
    cursor: usize,
    case_sensitive: bool,
    forward: bool,
) -> Option<(usize, usize)> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let eq_unit = |a: u16, b: u16| -> bool {
        if case_sensitive || a == b {
            return a == b;
        }
        let ca = char::from_u32(a as u32);
        let cb = char::from_u32(b as u32);
        match (ca, cb) {
            (Some(xa), Some(xb)) => xa.to_ascii_lowercase() == xb.to_ascii_lowercase(),
            _ => false,
        }
    };
    let matches_at = |idx: usize| -> bool {
        (0..needle.len()).all(|j| eq_unit(haystack[idx + j], needle[j]))
    };

    let max_start = haystack.len() - needle.len();
    if forward {
        let start = cursor.min(haystack.len());
        for i in start..=max_start {
            if matches_at(i) {
                return Some((i, i + needle.len()));
            }
        }
        for i in 0..start.min(max_start + 1) {
            if matches_at(i) {
                return Some((i, i + needle.len()));
            }
        }
    } else {
        let before = cursor.min(max_start + 1);
        for i in (0..before).rev() {
            if matches_at(i) {
                return Some((i, i + needle.len()));
            }
        }
        for i in (before..=max_start).rev() {
            if matches_at(i) {
                return Some((i, i + needle.len()));
            }
        }
    }
    None
}

struct DocTab {
    edit: HWND,
    path: Option<PathBuf>,
    dirty: bool,
    enc: Enc,
    line_end: LineEnd,
    line: usize,
    col: usize,
    char_count: usize,
}

impl DocTab {
    fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string());
        if self.dirty {
            format!("{name} *")
        } else {
            name
        }
    }
}

#[derive(Clone)]
struct ClosedTab {
    path: Option<PathBuf>,
    content: String,
    enc: Enc,
    line_end: LineEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitId {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Action(Act),
    ToggleLineEnd,
    ToggleWrap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Open,
    Save,
    SaveAs,
    ReopenClosed,
    ToggleFind,
    FindNext,
    FindPrev,
    ToggleMatchCase,
    CloseFind,
}

struct HitRect {
    rect: RECT,
    id: HitId,
}

struct NotepadState {
    theme_id: String,
    richedit_available: bool,
    tabs: Vec<DocTab>,
    active: usize,
    closed_stack: Vec<ClosedTab>,
    word_wrap: bool,
    zoom_pct: i32,
    find_visible: bool,
    find_case: bool,
    find_edit: HWND,
    find_bg_brush: isize,
    ui_font: HFONT,
    editor_font: HFONT,
    hits: Vec<HitRect>,
    hovered: Option<HitId>,
    tracking_leave: bool,
    status_msg: String,
}

thread_local! {
    static STATE: RefCell<Option<NotepadState>> = const { RefCell::new(None) };
}

fn attach_console_if_cli() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() {
    attach_console_if_cli();
    init_win32_app();
    let cfg = OmniConfig::load();
    if is_test_mode() {
        let _ = cfg.theme_id.as_str();
        return;
    }

    let richedit_ok = unsafe { !LoadLibraryW(to_wide("Msftedit.dll").as_ptr()).is_null() };
    let args: Vec<String> = std::env::args().collect();
    let cli_paths = parse_cli_paths(&args);

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide(APP_CLASS);
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 920);
        let h = dpi_scale(std::ptr::null_mut(), 640);
        let rc = clamp_to_monitor(RECT {
            left: 140,
            top: 90,
            right: 140 + w,
            bottom: 90 + h,
        });

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            to_wide("OmniShell Notepad").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            (&richedit_ok) as *const bool as *const _,
        );
        if hwnd.is_null() {
            return;
        }

        if cli_paths.is_empty() {
            create_new_tab(hwnd, None, None, Enc::Utf8, LineEnd::Crlf);
        } else {
            for p in cli_paths {
                if p.exists() {
                    open_path_in_tab(hwnd, p);
                } else {
                    create_new_tab(hwnd, Some(p), Some(String::new()), Enc::Utf8, LineEnd::Crlf);
                }
            }
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if handle_shortcut_message(hwnd, &msg) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn handle_shortcut_message(main_hwnd: HWND, msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let vk = msg.wParam as u16;
    let ctrl = (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
    let shift = (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
    let alt = (GetKeyState(VK_MENU as i32) as u16 & 0x8000) != 0;

    if vk == VK_ESCAPE {
        let find_vis = STATE.with(|c| c.borrow().as_ref().is_some_and(|s| s.find_visible));
        if find_vis {
            toggle_find_bar(main_hwnd, false);
            return true;
        }
    }

    if vk == VK_F3 && !ctrl && !alt {
        run_find(main_hwnd, !shift);
        return true;
    }

    if vk == VK_RETURN && !ctrl && !alt {
        let find_hwnd = STATE.with(|c| c.borrow().as_ref().map(|s| s.find_edit));
        if let Some(fh) = find_hwnd {
            if msg.hwnd == fh {
                run_find(main_hwnd, !shift);
                return true;
            }
        }
    }

    if !ctrl || alt {
        return false;
    }

    match vk {
        x if x == b'N' as u16 && !shift => {
            create_new_tab(main_hwnd, None, None, Enc::Utf8, LineEnd::Crlf);
            true
        }
        x if x == b'O' as u16 && !shift => {
            action_open(main_hwnd);
            true
        }
        x if x == b'S' as u16 && !shift => {
            action_save(main_hwnd, false);
            true
        }
        x if x == b'S' as u16 && shift => {
            action_save(main_hwnd, true);
            true
        }
        x if x == b'W' as u16 && !shift => {
            let idx = STATE.with(|c| c.borrow().as_ref().map(|s| s.active));
            if let Some(i) = idx {
                close_tab(main_hwnd, i);
            }
            true
        }
        x if x == b'T' as u16 && shift => {
            reopen_closed_tab(main_hwnd);
            true
        }
        x if x == b'F' as u16 && !shift => {
            toggle_find_bar(main_hwnd, true);
            true
        }
        x if x == VK_TAB => {
            let next = STATE.with(|c| {
                let b = c.borrow();
                let st = b.as_ref()?;
                if st.tabs.len() <= 1 {
                    return None;
                }
                let n = st.tabs.len();
                Some(if shift {
                    (st.active + n - 1) % n
                } else {
                    (st.active + 1) % n
                })
            });
            if let Some(idx) = next {
                switch_tab(main_hwnd, idx);
            }
            true
        }
        x if x == VK_OEM_PLUS || x == 0x6B /*VK_ADD*/ => {
            adjust_zoom(main_hwnd, 10);
            true
        }
        x if x == VK_OEM_MINUS || x == 0x6D /*VK_SUBTRACT*/ => {
            adjust_zoom(main_hwnd, -10);
            true
        }
        x if x == b'0' as u16 => {
            reset_zoom(main_hwnd);
            true
        }
        _ => false,
    }
}

unsafe fn make_font(hwnd: HWND, face_name: &str, pt: i32, bold: bool) -> HFONT {
    let face = to_wide(face_name);
    CreateFontW(
        -dpi_scale(hwnd, pt),
        0,
        0,
        0,
        if bold { FW_BOLD } else { FW_NORMAL } as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32,
        face.as_ptr(),
    )
}

unsafe fn create_editor_control(hwnd: HWND, pal: &ThemePalette, richedit: bool, wrap: bool, font: HFONT) -> HWND {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls = to_wide(if richedit { "RICHEDIT50W" } else { "EDIT" });
    let mut style = WS_CHILD | WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL | ES_WANTRETURN) as u32;
    if !wrap {
        style |= WS_HSCROLL | ES_AUTOHSCROLL as u32;
    }
    let id = NEXT_EDITOR_ID.fetch_add(1, Ordering::Relaxed);
    let edit = CreateWindowExW(
        0,
        cls.as_ptr(),
        to_wide("").as_ptr(),
        style,
        0,
        0,
        100,
        100,
        hwnd,
        id as _,
        hinst,
        std::ptr::null(),
    );

    if richedit {
        SendMessageW(edit, EM_SETTEXTMODE, TM_PLAINTEXT, 0);
        SendMessageW(edit, EM_EXLIMITTEXT, 0, 16 * 1024 * 1024);
        SendMessageW(edit, EM_SETUNDOLIMIT, 1000, 0);
        SendMessageW(edit, EM_SETEVENTMASK, 0, ENM_CHANGE | ENM_SELCHANGE);
        let pad = dpi_scale(hwnd, 10) as isize;
        SendMessageW(edit, EM_SETMARGINS, 3, pad | (pad << 16));
        SendMessageW(edit, EM_SETBKGNDCOLOR, 0, pal.card as isize);
        SendMessageW(edit, EM_SETTARGETDEVICE, 0, if wrap { 0 } else { 1 });
        SendMessageW(edit, WM_SETFONT, font as WPARAM, 1);

        let mut cf: CHARFORMATW = std::mem::zeroed();
        cf.cbSize = std::mem::size_of::<CHARFORMATW>() as u32;
        cf.dwMask = CFM_COLOR;
        cf.crTextColor = pal.text;
        SendMessageW(edit, EM_SETCHARFORMAT, SCF_DEFAULT, &cf as *const _ as LPARAM);
        SendMessageW(edit, EM_SETCHARFORMAT, SCF_ALL, &cf as *const _ as LPARAM);
    } else {
        SendMessageW(edit, WM_SETFONT, font as WPARAM, 1);
    }
    edit
}

unsafe fn get_editor_text(edit: HWND) -> String {
    let len = GetWindowTextLengthW(edit);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

unsafe fn set_editor_text(edit: HWND, text: &str, richedit: bool, text_color: u32) {
    SUPPRESS_CHANGE.store(true, Ordering::SeqCst);
    let w = to_wide(text);
    SetWindowTextW(edit, w.as_ptr());
    if richedit {
        let mut cf: CHARFORMATW = std::mem::zeroed();
        cf.cbSize = std::mem::size_of::<CHARFORMATW>() as u32;
        cf.dwMask = CFM_COLOR;
        cf.crTextColor = text_color;
        SendMessageW(edit, EM_SETCHARFORMAT, SCF_ALL, &cf as *const _ as LPARAM);
    }
    SUPPRESS_CHANGE.store(false, Ordering::SeqCst);
}

unsafe fn refresh_caret_metrics(hwnd: HWND) {
    let info = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        let tab = st.tabs.get(st.active)?;
        Some((tab.edit, st.richedit_available, st.active))
    });
    let Some((edit, richedit, active_idx)) = info else {
        return;
    };

    let (line, col, total_chars) = if richedit {
        let mut cr = CHARRANGE::default();
        SendMessageW(edit, EM_EXGETSEL, 0, &mut cr as *mut _ as LPARAM);
        let pos = cr.cpMax.max(0);
        let ln = SendMessageW(edit, EM_EXLINEFROMCHAR, 0, pos as LPARAM).max(0) as usize;
        let ln_start = SendMessageW(edit, EM_LINEINDEX, ln as WPARAM, 0).max(0);
        let col = (pos as isize - ln_start).max(0) as usize;
        let total = GetWindowTextLengthW(edit).max(0) as usize;
        (ln + 1, col + 1, total)
    } else {
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(edit, EM_GETSEL, &mut start as *mut _ as WPARAM, &mut end as *mut _ as LPARAM);
        let pos = end as i32;
        let ln = SendMessageW(edit, EM_LINEFROMCHAR, pos as WPARAM, 0).max(0) as usize;
        let ln_start = SendMessageW(edit, EM_LINEINDEX, ln as WPARAM, 0).max(0);
        let col = (pos as isize - ln_start).max(0) as usize;
        let total = GetWindowTextLengthW(edit).max(0) as usize;
        (ln + 1, col + 1, total)
    };

    STATE.with(|c| {
        if let Some(st) = c.borrow_mut().as_mut() {
            if let Some(tab) = st.tabs.get_mut(active_idx) {
                tab.line = line;
                tab.col = col;
                tab.char_count = total_chars;
            }
        }
    });
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

unsafe fn layout_children(hwnd: HWND) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let s = |px: i32| dpi_scale(hwnd, px);
    let w = (rc.right - rc.left).max(100);
    let h = (rc.bottom - rc.top).max(100);

    let tab_bar_h = s(36);
    let toolbar_h = s(34);
    let status_h = s(24);
    let find_h = s(34);

    let (edits, active, find_vis, find_edit) = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref().unwrap();
        let edits: Vec<HWND> = st.tabs.iter().map(|t| t.edit).collect();
        (edits, st.active, st.find_visible, st.find_edit)
    });

    let editor_top = tab_bar_h + toolbar_h;
    let editor_bottom = h - status_h - if find_vis { find_h } else { 0 };
    let editor_h = (editor_bottom - editor_top).max(40);

    for (idx, edit) in edits.into_iter().enumerate() {
        if idx == active {
            MoveWindow(edit, 0, editor_top, w, editor_h, 1);
            ShowWindow(edit, SW_SHOW);
        } else {
            ShowWindow(edit, SW_HIDE);
        }
    }

    if find_vis {
        let fy = editor_bottom + s(4);
        let fw = s(260).min((w - s(280)).max(s(120)));
        MoveWindow(find_edit, s(56), fy, fw, s(26), 1);
        ShowWindow(find_edit, SW_SHOW);
    } else {
        ShowWindow(find_edit, SW_HIDE);
    }
}

unsafe fn update_window_title(hwnd: HWND) {
    let title = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        let t = st.tabs.get(st.active)?;
        Some(format!("{} — OmniShell Notepad", t.title()))
    });
    if let Some(t) = title {
        SetWindowTextW(hwnd, to_wide(&t).as_ptr());
    }
}

unsafe fn switch_tab(hwnd: HWND, idx: usize) {
    let edit_to_focus = STATE.with(|c| {
        let mut b = c.borrow_mut();
        let st = b.as_mut()?;
        if idx >= st.tabs.len() {
            return None;
        }
        st.active = idx;
        Some(st.tabs[idx].edit)
    });
    layout_children(hwnd);
    update_window_title(hwnd);
    refresh_caret_metrics(hwnd);
    if let Some(e) = edit_to_focus {
        SetFocus(e);
    }
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

unsafe fn create_new_tab(
    hwnd: HWND,
    path: Option<PathBuf>,
    content: Option<String>,
    enc: Enc,
    line_end: LineEnd,
) {
    let (theme_id, richedit, wrap, font) = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref().unwrap();
        (st.theme_id.clone(), st.richedit_available, st.word_wrap, st.editor_font)
    });
    let pal = get_theme(&theme_id);
    let edit = create_editor_control(hwnd, pal, richedit, wrap, font);
    let text_str = content.unwrap_or_default();
    if !text_str.is_empty() {
        set_editor_text(edit, &text_str, richedit, pal.text);
    }
    let char_count = text_str.encode_utf16().count();

    let new_idx = STATE.with(|c| {
        let mut b = c.borrow_mut();
        let st = b.as_mut().unwrap();
        st.tabs.push(DocTab {
            edit,
            path,
            dirty: false,
            enc,
            line_end,
            line: 1,
            col: 1,
            char_count,
        });
        st.tabs.len() - 1
    });

    switch_tab(hwnd, new_idx);
}

unsafe fn open_path_in_tab(hwnd: HWND, path: PathBuf) {
    // Check if already open
    let existing = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        st.tabs.iter().position(|t| {
            t.path.as_ref().is_some_and(|p| {
                p.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy())
            })
        })
    });
    if let Some(idx) = existing {
        switch_tab(hwnd, idx);
        return;
    }

    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            let msg = to_wide(&format!("Cannot open {}:\n{e}", path.display()));
            MessageBoxW(hwnd, msg.as_ptr(), to_wide("Open Error").as_ptr(), MB_OK | MB_ICONERROR);
            return;
        }
    };
    let Some((text, enc, le)) = decode_bytes(&bytes) else {
        let msg = to_wide(&format!(
            "{} appears to be a binary or unsupported file.",
            path.display()
        ));
        MessageBoxW(hwnd, msg.as_ptr(), to_wide("Unsupported File").as_ptr(), MB_OK | MB_ICONERROR);
        return;
    };

    // Reuse single clean empty Untitled tab if present
    let reuse_empty = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        if st.tabs.len() == 1 && st.tabs[0].path.is_none() && !st.tabs[0].dirty && st.tabs[0].char_count == 0 {
            Some((st.tabs[0].edit, st.theme_id.clone(), st.richedit_available))
        } else {
            None
        }
    });

    if let Some((edit, theme_id, richedit)) = reuse_empty {
        let pal = get_theme(&theme_id);
        set_editor_text(edit, &text, richedit, pal.text);
        STATE.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                let t = &mut st.tabs[0];
                t.path = Some(path.clone());
                t.dirty = false;
                t.enc = enc;
                t.line_end = le;
                st.status_msg = format!("Opened {}", path.display());
            }
        });
        update_window_title(hwnd);
        refresh_caret_metrics(hwnd);
    } else {
        create_new_tab(hwnd, Some(path.clone()), Some(text), enc, le);
        STATE.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                st.status_msg = format!("Opened {}", path.display());
            }
        });
    }
}

unsafe fn action_open(hwnd: HWND) {
    let mut file_buf = [0u16; 520];
    let filter: Vec<u16> = "Text & Code (*.txt;*.rs;*.md;*.json;*.log)\0*.txt;*.rs;*.md;*.json;*.log\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let mut ofn: OPENFILENAMEW = std::mem::zeroed();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = hwnd;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
    if GetOpenFileNameW(&mut ofn) != 0 {
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        let path = PathBuf::from(String::from_utf16_lossy(&file_buf[..end]));
        open_path_in_tab(hwnd, path);
    }
}

unsafe fn action_save(hwnd: HWND, save_as: bool) -> bool {
    let info = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        let t = st.tabs.get(st.active)?;
        Some((st.active, t.edit, t.path.clone(), t.enc, t.line_end))
    });
    let Some((idx, edit, mut path, enc, le)) = info else {
        return false;
    };

    if save_as || path.is_none() {
        let mut file_buf = [0u16; 520];
        if let Some(ref p) = path {
            let w: Vec<u16> = p.to_string_lossy().encode_utf16().collect();
            let n = w.len().min(file_buf.len() - 1);
            file_buf[..n].copy_from_slice(&w[..n]);
        }
        let filter: Vec<u16> = "Text Files (*.txt)\0*.txt\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let def_ext = to_wide("txt");
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = hwnd;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrDefExt = def_ext.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;
        if GetSaveFileNameW(&mut ofn) == 0 {
            return false;
        }
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
        path = Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..end])));
    }

    let Some(target) = path else {
        return false;
    };
    let content = get_editor_text(edit);
    let encoded = encode_text(&content, enc, le);
    if let Err(e) = std::fs::write(&target, &encoded) {
        let msg = to_wide(&format!("Save failed:\n{e}"));
        MessageBoxW(hwnd, msg.as_ptr(), to_wide("Save Error").as_ptr(), MB_OK | MB_ICONERROR);
        return false;
    }

    STATE.with(|c| {
        if let Some(st) = c.borrow_mut().as_mut() {
            if let Some(t) = st.tabs.get_mut(idx) {
                t.path = Some(target.clone());
                t.dirty = false;
            }
            st.status_msg = format!("Saved {}", target.display());
        }
    });
    update_window_title(hwnd);
    InvalidateRect(hwnd, std::ptr::null(), 0);
    true
}

unsafe fn prompt_save_if_dirty(hwnd: HWND, idx: usize) -> bool {
    let info = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        let t = st.tabs.get(idx)?;
        Some((t.dirty, t.title()))
    });
    let Some((dirty, title)) = info else {
        return true;
    };
    if !dirty {
        return true;
    }
    switch_tab(hwnd, idx);
    let msg = to_wide(&format!("Save changes to {}?", title.trim_end_matches(" *")));
    let ans = MessageBoxW(
        hwnd,
        msg.as_ptr(),
        to_wide("OmniShell Notepad").as_ptr(),
        MB_YESNOCANCEL | MB_ICONQUESTION,
    );
    match ans {
        IDYES => action_save(hwnd, false),
        IDNO => true,
        _ => false,
    }
}

unsafe fn close_tab(hwnd: HWND, idx: usize) {
    if !prompt_save_if_dirty(hwnd, idx) {
        return;
    }
    let info = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        let t = st.tabs.get(idx)?;
        Some((t.edit, t.path.clone(), t.enc, t.line_end, st.tabs.len()))
    });
    let Some((edit, path, enc, line_end, len)) = info else {
        return;
    };
    let content = get_editor_text(edit);
    if len == 1 {
        DestroyWindow(hwnd);
        return;
    }

    let next_active = STATE.with(|c| {
        let mut b = c.borrow_mut();
        let st = b.as_mut().unwrap();
        if path.is_some() || !content.is_empty() {
            if st.closed_stack.len() >= 16 {
                st.closed_stack.remove(0);
            }
            st.closed_stack.push(ClosedTab {
                path,
                content,
                enc,
                line_end,
            });
        }
        st.tabs.remove(idx);
        if st.active >= st.tabs.len() {
            st.tabs.len() - 1
        } else if idx < st.active {
            st.active - 1
        } else {
            st.active
        }
    });

    DestroyWindow(edit);
    switch_tab(hwnd, next_active);
}

unsafe fn reopen_closed_tab(hwnd: HWND) {
    let popped = STATE.with(|c| c.borrow_mut().as_mut().and_then(|s| s.closed_stack.pop()));
    if let Some(tab) = popped {
        create_new_tab(hwnd, tab.path, Some(tab.content), tab.enc, tab.line_end);
        STATE.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                st.status_msg = "Reopened closed tab".into();
            }
        });
    } else {
        STATE.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                st.status_msg = "No recently closed tabs".into();
            }
        });
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

unsafe fn toggle_find_bar(hwnd: HWND, show: bool) {
    let find_edit = STATE.with(|c| {
        let mut b = c.borrow_mut();
        let st = b.as_mut().unwrap();
        st.find_visible = show;
        (st.find_edit, st.tabs.get(st.active).map(|t| t.edit))
    });
    layout_children(hwnd);
    if show {
        SetFocus(find_edit.0);
        SendMessageW(find_edit.0, EM_SETSEL, 0, -1);
    } else if let Some(ed) = find_edit.1 {
        SetFocus(ed);
    }
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

unsafe fn run_find(hwnd: HWND, forward: bool) {
    let info = STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        let t = st.tabs.get(st.active)?;
        Some((st.find_edit, t.edit, st.richedit_available, st.find_case))
    });
    let Some((find_edit, edit, richedit, case_sensitive)) = info else {
        return;
    };

    let q = get_editor_text(find_edit);
    if q.is_empty() {
        toggle_find_bar(hwnd, true);
        return;
    }
    let text = get_editor_text(edit);
    let hay_u16: Vec<u16> = text.encode_utf16().collect();
    let needle_u16: Vec<u16> = q.encode_utf16().collect();

    let (sel_start, sel_end) = if richedit {
        let mut cr = CHARRANGE::default();
        SendMessageW(edit, EM_EXGETSEL, 0, &mut cr as *mut _ as LPARAM);
        (cr.cpMin.max(0) as usize, cr.cpMax.max(0) as usize)
    } else {
        let mut s = 0u32;
        let mut e = 0u32;
        SendMessageW(edit, EM_GETSEL, &mut s as *mut _ as WPARAM, &mut e as *mut _ as LPARAM);
        (s as usize, e as usize)
    };

    let cursor = if forward { sel_end } else { sel_start };
    if let Some((a, b)) = find_in_utf16(&hay_u16, &needle_u16, cursor, case_sensitive, forward) {
        if richedit {
            let cr = CHARRANGE {
                cpMin: a as i32,
                cpMax: b as i32,
            };
            SendMessageW(edit, EM_EXSETSEL, 0, &cr as *const _ as LPARAM);
        } else {
            SendMessageW(edit, EM_SETSEL, a, b as LPARAM);
        }
        SendMessageW(edit, 0x00B7 /*EM_SCROLLCARET*/, 0, 0);
        SetFocus(edit);
        refresh_caret_metrics(hwnd);
        STATE.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                st.status_msg = format!("Found \"{q}\"");
            }
        });
    } else {
        STATE.with(|c| {
            if let Some(st) = c.borrow_mut().as_mut() {
                st.status_msg = format!("No matches for \"{q}\"");
            }
        });
    }
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

unsafe fn adjust_zoom(hwnd: HWND, delta: i32) {
    let info = STATE.with(|c| {
        let mut b = c.borrow_mut();
        let st = b.as_mut()?;
        st.zoom_pct = (st.zoom_pct + delta).clamp(50, 300);
        let pct = st.zoom_pct;
        let edits: Vec<HWND> = st.tabs.iter().map(|t| t.edit).collect();
        Some((pct, edits, st.richedit_available))
    });
    if let Some((pct, edits, richedit)) = info {
        if richedit {
            for e in edits {
                SendMessageW(e, EM_SETZOOM, pct as WPARAM, 100);
            }
        }
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

unsafe fn reset_zoom(hwnd: HWND) {
    let info = STATE.with(|c| {
        let mut b = c.borrow_mut();
        let st = b.as_mut()?;
        st.zoom_pct = 100;
        let edits: Vec<HWND> = st.tabs.iter().map(|t| t.edit).collect();
        Some((edits, st.richedit_available))
    });
    if let Some((edits, richedit)) = info {
        if richedit {
            for e in edits {
                SendMessageW(e, EM_SETZOOM, 1, 1);
            }
        }
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

unsafe fn draw_btn(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    rect: RECT,
    label: &str,
    active: bool,
    hovered: bool,
    pal: &ThemePalette,
    font: HFONT,
) {
    let r = dpi_scale(hwnd, 6);
    let fill = if active {
        pal.accent
    } else if hovered {
        pal.hover
    } else {
        pal.card
    };
    let border = if active || hovered { pal.accent2 } else { pal.border };
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, r, r);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);

    let of = SelectObject(hdc, font as _);
    let old_bk = SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(
        hdc,
        if active {
            omnishell_ui::rgb(255, 255, 255)
        } else {
            pal.text
        },
    );
    let mut tr = rect;
    let w = to_wide(label);
    DrawTextW(
        hdc,
        w.as_ptr(),
        (w.len() - 1) as i32,
        &mut tr,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SetBkMode(hdc, old_bk);
    SelectObject(hdc, of);
}

unsafe fn paint_window(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp as _);

    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        st.hits.clear();
        let pal = get_theme(&st.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);

        let bg_br = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &rc, bg_br);
        DeleteObject(bg_br as _);

        let font_bold = make_font(hwnd, "Segoe UI", 12, true);
        let font_sm = make_font(hwnd, "Segoe UI", 11, false);
        let old_bk = SetBkMode(mem_dc, TRANSPARENT as i32);

        // Tab strip
        let tab_bar_h = s(36);
        let panel_br = CreateSolidBrush(pal.panel);
        let tab_bar_rc = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: tab_bar_h,
        };
        FillRect(mem_dc, &tab_bar_rc, panel_br);

        let mut tx = s(8);
        let ty = s(5);
        let th = s(28);
        let tab_count = st.tabs.len().max(1);
        let tab_w = ((w - s(56)) / tab_count as i32).clamp(s(95), s(190));

        for (idx, tab) in st.tabs.iter().enumerate() {
            let tr = RECT {
                left: tx,
                top: ty,
                right: tx + tab_w,
                bottom: ty + th,
            };
            let active = idx == st.active;
            let hovered = st.hovered == Some(HitId::Tab(idx));
            let fill = if active {
                pal.card
            } else if hovered {
                pal.hover
            } else {
                pal.panel
            };
            let border = if active { pal.accent } else { pal.border };
            let br = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, 1, border);
            let ob = SelectObject(mem_dc, br as _);
            let op = SelectObject(mem_dc, pen as _);
            RoundRect(mem_dc, tr.left, tr.top, tr.right, tr.bottom, s(7), s(7));
            SelectObject(mem_dc, ob);
            SelectObject(mem_dc, op);
            DeleteObject(br as _);
            DeleteObject(pen as _);

            let close_sz = s(18);
            let close_r = RECT {
                left: tr.right - close_sz - s(5),
                top: tr.top + (th - close_sz) / 2,
                right: tr.right - s(5),
                bottom: tr.top + (th - close_sz) / 2 + close_sz,
            };

            let of = SelectObject(mem_dc, if active { font_bold } else { font_sm } as _);
            SetTextColor(mem_dc, if active { pal.text } else { pal.muted });
            let mut lbl_rc = RECT {
                left: tr.left + s(8),
                top: tr.top,
                right: close_r.left - s(2),
                bottom: tr.bottom,
            };
            let tw = to_wide(&tab.title());
            DrawTextW(
                mem_dc,
                tw.as_ptr(),
                (tw.len() - 1) as i32,
                &mut lbl_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(mem_dc, of);

            // Close x
            let c_hov = st.hovered == Some(HitId::CloseTab(idx));
            if c_hov {
                let cbr = CreateSolidBrush(pal.danger);
                let cpen = CreatePen(PS_SOLID, 1, pal.danger);
                let obc = SelectObject(mem_dc, cbr as _);
                let opc = SelectObject(mem_dc, cpen as _);
                RoundRect(mem_dc, close_r.left, close_r.top, close_r.right, close_r.bottom, s(4), s(4));
                SelectObject(mem_dc, obc);
                SelectObject(mem_dc, opc);
                DeleteObject(cbr as _);
                DeleteObject(cpen as _);
            }
            let ofx = SelectObject(mem_dc, font_sm as _);
            SetTextColor(
                mem_dc,
                if c_hov {
                    omnishell_ui::rgb(255, 255, 255)
                } else {
                    pal.muted
                },
            );
            let mut cr_txt = close_r;
            let xw = to_wide("×");
            DrawTextW(mem_dc, xw.as_ptr(), 1, &mut cr_txt, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(mem_dc, ofx);

            st.hits.push(HitRect {
                rect: tr,
                id: HitId::Tab(idx),
            });
            st.hits.push(HitRect {
                rect: close_r,
                id: HitId::CloseTab(idx),
            });
            tx += tab_w + s(4);
        }

        // "+" New tab button
        let plus_r = RECT {
            left: tx + s(2),
            top: ty + s(2),
            right: tx + s(2) + s(26),
            bottom: ty + th - s(2),
        };
        draw_btn(
            mem_dc,
            hwnd,
            plus_r,
            "+",
            false,
            st.hovered == Some(HitId::NewTab),
            pal,
            font_bold,
        );
        st.hits.push(HitRect {
            rect: plus_r,
            id: HitId::NewTab,
        });

        // Toolbar row
        let toolbar_top = tab_bar_h;
        let toolbar_h = s(34);
        let tb_rc = RECT {
            left: 0,
            top: toolbar_top,
            right: w,
            bottom: toolbar_top + toolbar_h,
        };
        let bg2 = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &tb_rc, bg2);
        DeleteObject(bg2 as _);

        let mut bx = s(8);
        let by = toolbar_top + s(4);
        let bh = s(25);
        let mut add_tb = |label: &str, bw: i32, act: Act, active: bool| {
            let r = RECT {
                left: bx,
                top: by,
                right: bx + bw,
                bottom: by + bh,
            };
            let id = HitId::Action(act);
            draw_btn(mem_dc, hwnd, r, label, active, st.hovered == Some(id), pal, font_sm);
            st.hits.push(HitRect { rect: r, id });
            bx += bw + s(6);
        };
        add_tb("Open", s(60), Act::Open, false);
        add_tb("Save", s(60), Act::Save, false);
        add_tb("Save As", s(68), Act::SaveAs, false);
        add_tb("Reopen Tab", s(86), Act::ReopenClosed, false);
        add_tb("Find (Ctrl+F)", s(96), Act::ToggleFind, st.find_visible);

        // Status msg on right side of toolbar
        let of_msg = SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.muted);
        let mut msg_rc = RECT {
            left: bx + s(8),
            top: by,
            right: w - s(10),
            bottom: by + bh,
        };
        let mw = to_wide(&st.status_msg);
        DrawTextW(
            mem_dc,
            mw.as_ptr(),
            (mw.len() - 1) as i32,
            &mut msg_rc,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(mem_dc, of_msg);

        // Find bar (above status bar)
        let status_h = s(24);
        if st.find_visible {
            let find_h = s(34);
            let fy0 = h - status_h - find_h;
            let f_rc = RECT {
                left: 0,
                top: fy0,
                right: w,
                bottom: fy0 + find_h,
            };
            FillRect(mem_dc, &f_rc, panel_br);

            let of_f = SelectObject(mem_dc, font_sm as _);
            SetTextColor(mem_dc, pal.text);
            let mut lbl_rc = RECT {
                left: s(10),
                top: fy0,
                right: s(52),
                bottom: fy0 + find_h,
            };
            let fw = to_wide("Find:");
            DrawTextW(mem_dc, fw.as_ptr(), (fw.len() - 1) as i32, &mut lbl_rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            SelectObject(mem_dc, of_f);

            let edit_w = s(260).min((w - s(280)).max(s(120)));
            let mut fx = s(56) + edit_w + s(8);
            let fby = fy0 + s(4);
            let fbh = s(26);
            let mut add_fb = |lbl: &str, bw: i32, act: Act, active: bool| {
                let r = RECT {
                    left: fx,
                    top: fby,
                    right: fx + bw,
                    bottom: fby + fbh,
                };
                let id = HitId::Action(act);
                draw_btn(mem_dc, hwnd, r, lbl, active, st.hovered == Some(id), pal, font_sm);
                st.hits.push(HitRect { rect: r, id });
                fx += bw + s(6);
            };
            add_fb("Next", s(56), Act::FindNext, false);
            add_fb("Prev", s(56), Act::FindPrev, false);
            add_fb("Aa", s(36), Act::ToggleMatchCase, st.find_case);
            add_fb("×", s(28), Act::CloseFind, false);
        }

        // Status bar
        let st_rc = RECT {
            left: 0,
            top: h - status_h,
            right: w,
            bottom: h,
        };
        FillRect(mem_dc, &st_rc, panel_br);
        DeleteObject(panel_br as _);

        let bpen = CreatePen(PS_SOLID, 1, pal.border);
        let op = SelectObject(mem_dc, bpen as _);
        MoveToEx(mem_dc, 0, st_rc.top, std::ptr::null_mut());
        LineTo(mem_dc, w, st_rc.top);
        SelectObject(mem_dc, op);
        DeleteObject(bpen as _);

        if let Some(tab) = st.tabs.get(st.active) {
            let of_s = SelectObject(mem_dc, font_sm as _);
            SetTextColor(mem_dc, pal.muted);
            let mut left_rc = RECT {
                left: s(10),
                top: st_rc.top,
                right: w - s(310),
                bottom: st_rc.bottom,
            };
            let left_txt = format!(
                "Ln {}, Col {}   |   {} chars   |   Zoom {}%",
                tab.line, tab.col, tab.char_count, st.zoom_pct
            );
            let lw = to_wide(&left_txt);
            DrawTextW(
                mem_dc,
                lw.as_ptr(),
                (lw.len() - 1) as i32,
                &mut left_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            // Right clickable segments: Wrap, LineEnd, Encoding
            let wrap_rc = RECT {
                left: w - s(290),
                top: st_rc.top + s(2),
                right: w - s(205),
                bottom: st_rc.bottom - s(2),
            };
            let le_rc = RECT {
                left: w - s(200),
                top: st_rc.top + s(2),
                right: w - s(135),
                bottom: st_rc.bottom - s(2),
            };
            let enc_rc = RECT {
                left: w - s(130),
                top: st_rc.top + s(2),
                right: w - s(10),
                bottom: st_rc.bottom - s(2),
            };
            let wrap_lbl = if st.word_wrap { "Wrap: On" } else { "Wrap: Off" };
            SetTextColor(mem_dc, if st.hovered == Some(HitId::ToggleWrap) { pal.accent2 } else { pal.text });
            let mut wr = wrap_rc;
            let ww = to_wide(wrap_lbl);
            DrawTextW(mem_dc, ww.as_ptr(), (ww.len() - 1) as i32, &mut wr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            SetTextColor(mem_dc, if st.hovered == Some(HitId::ToggleLineEnd) { pal.accent2 } else { pal.text });
            let mut lr = le_rc;
            let lew = to_wide(tab.line_end.label());
            DrawTextW(mem_dc, lew.as_ptr(), (lew.len() - 1) as i32, &mut lr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            SetTextColor(mem_dc, pal.muted);
            let mut er = enc_rc;
            let ew = to_wide(tab.enc.label());
            DrawTextW(mem_dc, ew.as_ptr(), (ew.len() - 1) as i32, &mut er, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);

            st.hits.push(HitRect { rect: wrap_rc, id: HitId::ToggleWrap });
            st.hits.push(HitRect { rect: le_rc, id: HitId::ToggleLineEnd });
            SelectObject(mem_dc, of_s);
        }

        SetBkMode(mem_dc, old_bk);
        DeleteObject(font_bold as _);
        DeleteObject(font_sm as _);
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp as _);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &mut ps);
}

fn hit_test(x: i32, y: i32) -> Option<HitId> {
    STATE.with(|c| {
        let b = c.borrow();
        let st = b.as_ref()?;
        st.hits
            .iter()
            .rev()
            .find(|h| x >= h.rect.left && x < h.rect.right && y >= h.rect.top && y < h.rect.bottom)
            .map(|h| h.id)
    })
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lp as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            let richedit_available = if !cs.lpCreateParams.is_null() {
                *(cs.lpCreateParams as *const bool)
            } else {
                false
            };
            let cfg = OmniConfig::load();
            let pal = get_theme(&cfg.theme_id);
            let hinst = GetModuleHandleW(std::ptr::null());
            let find_edit = CreateWindowExW(
                0,
                to_wide("EDIT").as_ptr(),
                to_wide("").as_ptr(),
                WS_CHILD | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                200,
                26,
                hwnd,
                IDC_FIND_EDIT as _,
                hinst,
                std::ptr::null(),
            );
            let cue = to_wide("Search text... (Enter = Next, Esc = Close)");
            SendMessageW(find_edit, EM_SETCUEBANNER, 1, cue.as_ptr() as LPARAM);
            let ui_font = make_font(hwnd, "Segoe UI", 12, false);
            SendMessageW(find_edit, WM_SETFONT, ui_font as WPARAM, 1);

            let editor_font = make_font(hwnd, "Consolas", 12, false);
            let find_bg_brush = CreateSolidBrush(pal.card) as isize;

            STATE.with(|c| {
                *c.borrow_mut() = Some(NotepadState {
                    theme_id: cfg.theme_id,
                    richedit_available,
                    tabs: Vec::new(),
                    active: 0,
                    closed_stack: Vec::new(),
                    word_wrap: false,
                    zoom_pct: 100,
                    find_visible: false,
                    find_case: false,
                    find_edit,
                    find_bg_brush,
                    ui_font,
                    editor_font,
                    hits: Vec::new(),
                    hovered: None,
                    tracking_leave: false,
                    status_msg: if richedit_available {
                        "RichEdit 5.0 Ready".into()
                    } else {
                        "Standard Edit Ready".into()
                    },
                });
            });
            SetTimer(hwnd, TIMER_TRIM, 30_000, None);
            empty_working_set();
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            layout_children(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as windows_sys::Win32::Graphics::Gdi::HDC;
            let (theme_id, brush) = STATE.with(|c| {
                let b = c.borrow();
                let st = b.as_ref().unwrap();
                (st.theme_id.clone(), st.find_bg_brush)
            });
            let pal = get_theme(&theme_id);
            SetTextColor(hdc, pal.text);
            SetBkColor(hdc, pal.card);
            brush
        }
        WM_PAINT => {
            paint_window(hwnd);
            0
        }
        WM_NOTIFY => {
            if lp != 0 {
                let hdr = &*(lp as *const NMHDR);
                if hdr.code == EN_SELCHANGE_NOTIFY {
                    refresh_caret_metrics(hwnd);
                }
            }
            0
        }
        WM_COMMAND => {
            let code = ((wp >> 16) & 0xFFFF) as u32;
            let child_hwnd = lp as HWND;
            if code == EN_CHANGE && !SUPPRESS_CHANGE.load(Ordering::SeqCst) {
                let matched_tab = STATE.with(|c| {
                    let mut b = c.borrow_mut();
                    let st = b.as_mut()?;
                    let idx = st.tabs.iter().position(|t| t.edit == child_hwnd)?;
                    let was_dirty = st.tabs[idx].dirty;
                    st.tabs[idx].dirty = true;
                    Some(!was_dirty)
                });
                if let Some(title_changed) = matched_tab {
                    refresh_caret_metrics(hwnd);
                    if title_changed {
                        update_window_title(hwnd);
                    }
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_test(x, y);
            let mut need_track = false;
            let mut need_paint = false;
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    if !st.tracking_leave {
                        st.tracking_leave = true;
                        need_track = true;
                    }
                    if st.hovered != hit {
                        st.hovered = hit;
                        need_paint = true;
                    }
                }
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            if need_paint {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.hovered = None;
                    st.tracking_leave = false;
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_MBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            if let Some(HitId::Tab(idx) | HitId::CloseTab(idx)) = hit_test(x, y) {
                close_tab(hwnd, idx);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            match hit_test(x, y) {
                Some(HitId::CloseTab(idx)) => close_tab(hwnd, idx),
                Some(HitId::Tab(idx)) => switch_tab(hwnd, idx),
                Some(HitId::NewTab) => {
                    create_new_tab(hwnd, None, None, Enc::Utf8, LineEnd::Crlf);
                }
                Some(HitId::Action(act)) => match act {
                    Act::Open => action_open(hwnd),
                    Act::Save => {
                        action_save(hwnd, false);
                    }
                    Act::SaveAs => {
                        action_save(hwnd, true);
                    }
                    Act::ReopenClosed => reopen_closed_tab(hwnd),
                    Act::ToggleFind => {
                        let cur = STATE.with(|c| c.borrow().as_ref().is_some_and(|s| s.find_visible));
                        toggle_find_bar(hwnd, !cur);
                    }
                    Act::FindNext => run_find(hwnd, true),
                    Act::FindPrev => run_find(hwnd, false),
                    Act::ToggleMatchCase => {
                        STATE.with(|c| {
                            if let Some(st) = c.borrow_mut().as_mut() {
                                st.find_case = !st.find_case;
                            }
                        });
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    Act::CloseFind => toggle_find_bar(hwnd, false),
                },
                Some(HitId::ToggleLineEnd) => {
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            if let Some(t) = st.tabs.get_mut(st.active) {
                                t.line_end = match t.line_end {
                                    LineEnd::Crlf => LineEnd::Lf,
                                    LineEnd::Lf => LineEnd::Crlf,
                                };
                                t.dirty = true;
                            }
                        }
                    });
                    update_window_title(hwnd);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                Some(HitId::ToggleWrap) => {
                    let info = STATE.with(|c| {
                        let mut b = c.borrow_mut();
                        let st = b.as_mut()?;
                        st.word_wrap = !st.word_wrap;
                        let edits: Vec<HWND> = st.tabs.iter().map(|t| t.edit).collect();
                        Some((st.word_wrap, edits, st.richedit_available))
                    });
                    if let Some((wrap, edits, richedit)) = info {
                        if richedit {
                            for e in edits {
                                SendMessageW(e, EM_SETTARGETDEVICE, 0, if wrap { 0 } else { 1 });
                            }
                        }
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                None => {}
            }
            0
        }
        WM_TIMER => {
            if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_CLOSE => {
            let count = STATE.with(|c| c.borrow().as_ref().map(|s| s.tabs.len()).unwrap_or(0));
            for idx in 0..count {
                if !prompt_save_if_dirty(hwnd, idx) {
                    return 0;
                }
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().take() {
                    if st.find_bg_brush != 0 {
                        DeleteObject(st.find_bg_brush as _);
                    }
                    if !st.ui_font.is_null() {
                        DeleteObject(st.ui_font as _);
                    }
                    if !st.editor_font.is_null() {
                        DeleteObject(st.editor_font as _);
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_codec_roundtrip_and_line_end() {
        for enc in [Enc::Utf8, Enc::Utf8Bom, Enc::Utf16Le, Enc::Utf16Be] {
            let bytes = encode_text("hello\nworld", enc, LineEnd::Crlf);
            let (txt, dec_enc, le) = decode_bytes(&bytes).expect("decode");
            assert_eq!(txt, "hello\r\nworld");
            assert_eq!(dec_enc, enc);
            assert_eq!(le, LineEnd::Crlf);
        }
        assert_eq!(decode_bytes(&[0x4D, 0x5A, 0x00, 0x01]), None);
    }

    #[test]
    fn test_ifeo_cli_path_parsing() {
        let args = vec![
            "omnishell-notepad.exe".into(),
            r"C:\Windows\System32\notepad.exe".into(),
            r"C:\notes\todo.txt".into(),
        ];
        assert_eq!(parse_cli_paths(&args), vec![PathBuf::from(r"C:\notes\todo.txt")]);

        let direct = vec!["omnishell-notepad.exe".into(), "readme.md".into()];
        assert_eq!(parse_cli_paths(&direct), vec![PathBuf::from("readme.md")]);
    }

    #[test]
    fn test_find_in_utf16_wrap_and_case() {
        let hay: Vec<u16> = "Hello OmniShell hello".encode_utf16().collect();
        let needle: Vec<u16> = "hello".encode_utf16().collect();
        assert_eq!(find_in_utf16(&hay, &needle, 0, false, true), Some((0, 5)));
        assert_eq!(find_in_utf16(&hay, &needle, 1, false, true), Some((16, 21)));
        assert_eq!(find_in_utf16(&hay, &needle, 17, false, true), Some((0, 5)));
        assert_eq!(find_in_utf16(&hay, &needle, 0, true, true), Some((16, 21)));
        assert_eq!(find_in_utf16(&hay, &needle, 16, false, false), Some((0, 5)));
    }
}
