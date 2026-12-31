#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    InvalidateRect, SelectObject, SetBkColor, SetBkMode, SetTextColor, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::EM_SETSEL;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, ES_AUTOHSCROLL, GWLP_WNDPROC, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_KEYDOWN, WM_PAINT, WNDCLASSW,
    WNDPROC, WS_CHILD, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

static EDIT_HWND: Mutex<isize> = Mutex::new(0);
static ORIG_EDIT_PROC: Mutex<usize> = Mutex::new(0);
static RESULTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CALC_LINE: Mutex<String> = Mutex::new(String::new());
static BG_BRUSH: Mutex<usize> = Mutex::new(0);

fn eval_simple(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || "+-*/(). ".contains(c)) {
        return None;
    }
    if !s.contains('+') && !s.contains('-') && !s.contains('*') && !s.contains('/') {
        return None;
    }
    let tokens: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    let mut pos = 0;
    fn parse_expr(t: &[char], p: &mut usize) -> Option<f64> {
        let mut lhs = parse_term(t, p)?;
        while *p < t.len() && (t[*p] == '+' || t[*p] == '-') {
            let op = t[*p];
            *p += 1;
            let rhs = parse_term(t, p)?;
            lhs = if op == '+' { lhs + rhs } else { lhs - rhs };
        }
        Some(lhs)
    }
    fn parse_term(t: &[char], p: &mut usize) -> Option<f64> {
        let mut lhs = parse_factor(t, p)?;
        while *p < t.len() && (t[*p] == '*' || t[*p] == '/') {
            let op = t[*p];
            *p += 1;
            let rhs = parse_factor(t, p)?;
            if op == '/' && rhs == 0.0 { return None; }
            lhs = if op == '*' { lhs * rhs } else { lhs / rhs };
        }
        Some(lhs)
    }
    fn parse_factor(t: &[char], p: &mut usize) -> Option<f64> {
        if *p >= t.len() { return None; }
        if t[*p] == '(' {
            *p += 1;
            let v = parse_expr(t, p)?;
            if *p < t.len() && t[*p] == ')' { *p += 1; return Some(v); }
            return None;
        }
        let start = *p;
        if t[*p] == '-' { *p += 1; }
        while *p < t.len() && (t[*p].is_ascii_digit() || t[*p] == '.') { *p += 1; }
        let num_str: String = t[start..*p].iter().collect();
        num_str.parse::<f64>().ok()
    }
    let val = parse_expr(&tokens, &mut pos)?;
    if pos == tokens.len() { Some(val) } else { None }
}

fn quick_find(root: &Path, q: &str, out: &mut Vec<String>, depth: usize) {
    if depth > 4 || out.len() >= 10 { return; }
    let Ok(rd) = std::fs::read_dir(root) else { return; };
    let ql = q.to_lowercase();
    for e in rd.filter_map(|x| x.ok()) {
        if out.len() >= 10 { break; }
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.to_lowercase().contains(&ql) {
            out.push(p.to_string_lossy().to_string());
        }
        if p.is_dir() && !name.starts_with('.') {
            quick_find(&p, q, out, depth + 1);
        }
    }
}

fn run_query(q: &str) {
    let q = q.trim();
    if let Some(v) = eval_simple(q) {
        *CALC_LINE.lock().unwrap() = format!("= {v}");
    } else {
        *CALC_LINE.lock().unwrap() = String::new();
    }
    let mut hits = Vec::new();
    if q.len() >= 2 && eval_simple(q).is_none() {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
        quick_find(&PathBuf::from(home), q, &mut hits, 0);
    }
    *RESULTS.lock().unwrap() = hits;
}

unsafe extern "system" fn edit_sub_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN {
        if wp as u16 == VK_ESCAPE {
            PostQuitMessage(0);
            return 0;
        }
        if wp as u16 == VK_RETURN {
            let len = GetWindowTextLengthW(hwnd);
            let mut buf = vec![0u16; (len + 1) as usize];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
            let txt = String::from_utf16_lossy(&buf[..n as usize]).trim().to_string();
            if let Some(first) = RESULTS.lock().unwrap().first().cloned() {
                let _ = std::process::Command::new("explorer.exe").arg(&first).spawn();
                PostQuitMessage(0);
            } else if !txt.is_empty() && eval_simple(&txt).is_none() {
                let _ = std::process::Command::new("cmd").args(["/C", "start", "", &txt]).spawn();
                PostQuitMessage(0);
            }
            return 0;
        }
    }
    let orig: WNDPROC = std::mem::transmute(*ORIG_EDIT_PROC.lock().unwrap());
    CallWindowProcW(orig, hwnd, msg, wp, lp)
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinst = GetModuleHandleW(std::ptr::null());
            let cls: Vec<u16> = "EDIT\0".encode_utf16().collect();
            let ed = CreateWindowExW(
                0, cls.as_ptr(), std::ptr::null(),
                WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
                16, 14, 568, 28, hwnd, 1 as _, hinst, std::ptr::null(),
            );
            let font_name: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let hf = CreateFontW(20, 0, 0, 0, 500, 0, 0, 0, 0, 0, 0, 0, 0, font_name.as_ptr());
            SendMessageW(ed, 0x0030, hf as WPARAM, 1); // WM_SETFONT
            let prev = SetWindowLongPtrW(ed, GWLP_WNDPROC, edit_sub_proc as *const () as isize);
            *ORIG_EDIT_PROC.lock().unwrap() = prev as usize;
            *EDIT_HWND.lock().unwrap() = ed as isize;
            SetFocus(ed);
            SendMessageW(ed, EM_SETSEL, 0, -1);
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as _;
            SetTextColor(hdc, 0x00FFEECC);
            SetBkColor(hdc, 0x002E1E17);
            *BG_BRUSH.lock().unwrap() as isize
        }
        WM_COMMAND => {
            if (wp >> 16) == 0x0300 {
                // EN_CHANGE
                let ed = *EDIT_HWND.lock().unwrap() as HWND;
                let len = GetWindowTextLengthW(ed);
                let mut buf = vec![0u16; (len + 1) as usize];
                let n = GetWindowTextW(ed, buf.as_mut_ptr(), len + 1);
                let txt = String::from_utf16_lossy(&buf[..n as usize]);
                run_query(&txt);
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(0x0020140F);
            FillRect(hdc, &rc, bg);
            DeleteObject(bg as _);

            let box_rc = RECT { left: 12, top: 10, right: rc.right - 12, bottom: 46 };
            let box_b = CreateSolidBrush(0x002E1E17);
            FillRect(hdc, &box_rc, box_b);
            DeleteObject(box_b as _);

            let font_name: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let hf = CreateFontW(15, 0, 0, 0, 500, 0, 0, 0, 0, 0, 0, 0, 0, font_name.as_ptr());
            let old_f = SelectObject(hdc, hf as _);
            SetBkMode(hdc, TRANSPARENT as i32);

            let calc = CALC_LINE.lock().unwrap().clone();
            if !calc.is_empty() {
                SetTextColor(hdc, 0x0081B910); // emerald
                let mut crc = RECT { left: 18, top: 54, right: rc.right - 18, bottom: 82 };
                let mut w: Vec<u16> = calc.encode_utf16().collect();
                DrawTextW(hdc, w.as_mut_ptr(), w.len() as i32, &mut crc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            }

            SetTextColor(hdc, 0x00FFEECC);
            let hits = RESULTS.lock().unwrap().clone();
            for (i, h) in hits.iter().enumerate() {
                let top = 56 + (i as i32) * 24;
                let mut rrc = RECT { left: 18, top, right: rc.right - 18, bottom: top + 22 };
                let mut w: Vec<u16> = h.encode_utf16().collect();
                DrawTextW(hdc, w.as_mut_ptr(), w.len() as i32, &mut rrc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
            }

            SelectObject(hdc, old_f);
            DeleteObject(hf as _);
            EndPaint(hwnd, &ps);
            0
        }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    if std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1") { return; }
    unsafe {
        *BG_BRUSH.lock().unwrap() = CreateSolidBrush(0x002E1E17) as usize;
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls: Vec<u16> = "OmniSearchWin32\0".encode_utf16().collect();
        RegisterClassW(&WNDCLASSW {
            style: 0, lpfnWndProc: Some(main_proc), cbClsExtra: 0, cbWndExtra: 0,
            hInstance: hinst, hIcon: std::ptr::null_mut(), hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        });
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let w = 600;
        let h = 320;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST, cls.as_ptr(), cls.as_ptr(), WS_POPUP,
            (sw - w) / 2, (sh - h) / 3, w, h,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );
        ShowWindow(hwnd, SW_SHOW);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = DestroyWindow;
    }
}
