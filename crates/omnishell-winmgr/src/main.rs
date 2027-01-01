#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_btn, draw_icon_glyph, empty_working_set, get_theme,
    init_win32_app, to_wide, IconKind, ThemePalette,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClientRect, GetMessageW,
    GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, LoadCursorW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongW, SetWindowPos, ShowWindow,
    TranslateMessage, CW_USEDEFAULT, GWL_EXSTYLE, GWL_STYLE, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_ARROW, LWA_ALPHA, MSG, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
    SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEWHEEL,
    WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOPMOST, WS_MAXIMIZEBOX,
    WS_OVERLAPPEDWINDOW, WS_THICKFRAME, WS_VISIBLE,
};

const TIMER_REFRESH: usize = 1;
const TIMER_TRIM: usize = 2;

#[derive(Clone)]
struct WinEntry {
    hwnd: isize,
    pid: u32,
    title: String,
    w: i32,
    h: i32,
    topmost: bool,
    minimized: bool,
    rolled: bool,
    alpha: u8,
}

fn enum_visible_windows(self_hwnd: isize) -> Vec<WinEntry> {
    struct Ctx {
        self_hwnd: isize,
        out: Vec<WinEntry>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp as *mut Ctx);
        if hwnd as isize == ctx.self_hwnd || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
        let title = String::from_utf16_lossy(&buf[..n as usize]).trim().to_string();
        if title.is_empty() || title == "Program Manager" {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut rc);
        let w = (rc.right - rc.left).max(0);
        let h = (rc.bottom - rc.top).max(0);
        ctx.out.push(WinEntry {
            hwnd: hwnd as isize,
            pid,
            title,
            w,
            h,
            topmost: (ex & WS_EX_TOPMOST) != 0,
            minimized: IsIconic(hwnd) != 0,
            rolled: h > 0 && h <= 38,
            alpha: 255,
        });
        1
    }
    let mut ctx = Ctx { self_hwnd, out: Vec::new() };
    unsafe {
        EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.out
}

fn cycle_opacity(cur: u8) -> u8 {
    match cur {
        220..=255 => 195,
        160..=219 => 135,
        _ => 255,
    }
}

#[derive(Clone, Copy)]
enum Hit {
    Refresh,
    RestoreHidden,
    MinimizeAll,
    SelectRow(usize),
    Pin(usize),
    Roll(usize),
    Glass(usize),
    Resize(usize),
    Hide(usize),
    Focus(usize),
    ShelfPreset(i32, i32),
}

struct HitItem {
    rect: RECT,
    hit: Hit,
}

struct WinMgrState {
    cfg: OmniConfig,
    wins: Vec<WinEntry>,
    rolled_heights: HashMap<isize, i32>,
    hidden: Vec<isize>,
    alphas: HashMap<isize, u8>,
    selected: usize,
    scroll_y: i32,
    status: String,
    hits: Vec<HitItem>,
    self_hwnd: isize,
}

thread_local! {
    static STATE: RefCell<Option<WinMgrState>> = const { RefCell::new(None) };
}

fn refresh(st: &mut WinMgrState) {
    let mut list = enum_visible_windows(st.self_hwnd);
    for w in &mut list {
        if let Some(&a) = st.alphas.get(&w.hwnd) {
            w.alpha = a;
        }
    }
    st.wins = list;
    if st.selected >= st.wins.len() {
        st.selected = st.wins.len().saturating_sub(1);
    }
}

unsafe fn toggle_pin(h: isize) -> bool {
    let hwnd = h as HWND;
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let top = (ex & WS_EX_TOPMOST) != 0;
    SetWindowPos(hwnd, if top { HWND_NOTOPMOST } else { HWND_TOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    !top
}

unsafe fn toggle_roll(st: &mut WinMgrState, h: isize) -> bool {
    let hwnd = h as HWND;
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if GetWindowRect(hwnd, &mut rc) == 0 {
        return false;
    }
    let w = (rc.right - rc.left).max(160);
    let cur_h = rc.bottom - rc.top;
    if let Some(orig) = st.rolled_heights.remove(&h) {
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, w, orig, SWP_NOMOVE | SWP_NOZORDER);
        false
    } else {
        st.rolled_heights.insert(h, cur_h);
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, w, 32, SWP_NOMOVE | SWP_NOZORDER);
        true
    }
}

unsafe fn set_alpha(st: &mut WinMgrState, h: isize, alpha: u8) {
    let hwnd = h as HWND;
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if alpha >= 255 {
        SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED) as i32);
        st.alphas.remove(&h);
    } else {
        SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
        st.alphas.insert(h, alpha);
    }
}

unsafe fn force_resize_frame(h: isize) {
    let hwnd = h as HWND;
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    SetWindowLongW(hwnd, GWL_STYLE, (style | WS_THICKFRAME | WS_MAXIMIZEBOX) as i32);
    SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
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

unsafe fn draw_btn(hdc: HDC, hwnd: HWND, rc: RECT, label: &str, active: bool, accent: u32, pal: &ThemePalette) {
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
        let gap = s(6);

        let bg = CreateSolidBrush(pal.bg);
        FillRect(hdc, &rc, bg);
        DeleteObject(bg);
        SetBkMode(hdc, TRANSPARENT as i32);

        let f_title = make_font(hwnd, 18, true);
        let f_sub = make_font(hwnd, 12, false);
        let f_row = make_font(hwnd, 13, false);
        let f_btn = make_font(hwnd, 11, true);

        draw_icon_glyph(hdc, RECT { left: pad, top: pad, right: pad + s(28), bottom: pad + s(28) }, IconKind::Pin, pal.accent2);
        let of = SelectObject(hdc, f_title);
        draw_text(hdc, RECT { left: pad + s(38), top: pad - s(2), right: w - s(310), bottom: pad + s(24) }, "Window Manager", pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad + s(38), top: pad + s(22), right: w - s(310), bottom: pad + s(40) }, "Pin topmost, roll/shade, glass opacity, force-resize, hide & quick size presets", pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        SelectObject(hdc, f_btn);
        let b_ref = RECT { left: w - pad - s(34), top: pad + s(6), right: w - pad, bottom: pad + s(36) };
        let b_min = RECT { left: b_ref.left - gap - s(92), top: pad + s(6), right: b_ref.left - gap, bottom: pad + s(36) };
        let b_res = RECT { left: b_min.left - gap - s(136), top: pad + s(6), right: b_min.left - gap, bottom: pad + s(36) };
        draw_icon_btn(hdc, b_ref, IconKind::Refresh, false, false, &pal);
        draw_btn(hdc, hwnd, b_min, "Minimize All", false, pal.accent, &pal);
        draw_btn(hdc, hwnd, b_res, &format!("Restore Hidden ({})", st.hidden.len()), !st.hidden.is_empty(), pal.ok, &pal);
        st.hits.push(HitItem { rect: b_ref, hit: Hit::Refresh });
        st.hits.push(HitItem { rect: b_min, hit: Hit::MinimizeAll });
        st.hits.push(HitItem { rect: b_res, hit: Hit::RestoreHidden });

        // Quick Resize Presets Card
        let q_top = pad + s(48);
        let q_bot = q_top + s(84);
        let q_rc = RECT { left: pad, top: q_top, right: w - pad, bottom: q_bot };
        draw_card(hdc, q_rc, "Force-Resize Presets (Selected Window)", "Applies WS_THICKFRAME and resizes active row", pal.accent, &pal);
        let presets: &[(i32, i32, &str)] = &[(1280, 720, "1280×720"), (1366, 768, "1366×768"), (1600, 900, "1600×900"), (1920, 1080, "1920×1080")];
        let pw = ((q_rc.right - q_rc.left - s(32)) - gap * 3) / 4;
        for (i, &(rw, rh, lbl)) in presets.iter().enumerate() {
            let brc = RECT { left: q_rc.left + s(16) + i as i32 * (pw + gap), top: q_rc.top + s(50), right: q_rc.left + s(16) + i as i32 * (pw + gap) + pw, bottom: q_rc.top + s(74) };
            draw_btn(hdc, hwnd, brc, lbl, false, pal.accent2, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::ShelfPreset(rw, rh) });
        }

        // Window list
        let list_top = q_bot + s(10);
        let list_bot = h - s(28);
        let row_h = s(40);
        let mut y = list_top - st.scroll_y;
        for (i, win) in st.wins.iter().enumerate() {
            let ry = y;
            y += row_h + s(4);
            if ry + row_h < list_top || ry > list_bot {
                continue;
            }
            let rrc = RECT { left: pad, top: ry.max(list_top), right: w - pad, bottom: (ry + row_h).min(list_bot) };
            if rrc.bottom - rrc.top < s(24) {
                continue;
            }
            let is_sel = i == st.selected;
            let br = CreateSolidBrush(if is_sel { pal.hover } else { pal.card });
            let pen = CreatePen(PS_SOLID, 1, if is_sel { pal.accent } else { pal.border });
            let ob = SelectObject(hdc, br);
            let op = SelectObject(hdc, pen);
            RoundRect(hdc, rrc.left, rrc.top, rrc.right, rrc.bottom, s(8), s(8));
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(br);
            DeleteObject(pen);

            // Right-side action buttons: Focus | Pin | Roll | Glass | Size | Hide
            let btn_y = rrc.top + s(6);
            let btn_h = (rrc.bottom - rrc.top - s(12)).max(s(18));
            let mut bx = rrc.right - s(8);
            let actions: &[(Hit, &str, i32, bool, u32)] = &[
                (Hit::Hide(i), "Hide", 44, false, pal.danger),
                (Hit::Resize(i), "Fix", 38, false, pal.accent),
                (Hit::Glass(i), &format!("{}%", (win.alpha as f32 / 255.0 * 100.0).round() as i32), 46, win.alpha < 255, pal.accent2),
                (Hit::Roll(i), if win.rolled { "Unroll" } else { "Roll" }, 48, win.rolled, pal.accent),
                (Hit::Pin(i), if win.topmost { "Unpin" } else { "Pin" }, 48, win.topmost, pal.ok),
                (Hit::Focus(i), "Focus", 50, false, pal.accent),
            ];
            SelectObject(hdc, f_btn);
            for &(hit, lbl, bw, active, acc) in actions {
                let brc = RECT { left: bx - s(bw), top: btn_y, right: bx, bottom: btn_y + btn_h };
                draw_btn(hdc, hwnd, brc, lbl, active, acc, &pal);
                st.hits.push(HitItem { rect: brc, hit });
                bx = brc.left - s(5);
            }

            SelectObject(hdc, f_row);
            let meta = format!("{}  [{}×{} | PID {}]", win.title, win.w, win.h, win.pid);
            let trc = RECT { left: rrc.left + s(12), top: rrc.top, right: bx - s(6), bottom: rrc.bottom };
            draw_text(hdc, trc, &meta, pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            st.hits.push(HitItem { rect: RECT { left: rrc.left, top: rrc.top, right: bx, bottom: rrc.bottom }, hit: Hit::SelectRow(i) });
        }

        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad, top: h - s(24), right: w - pad, bottom: h - s(4) }, &format!("{} windows | {}", st.wins.len(), st.status), pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        SelectObject(hdc, of);
        DeleteObject(f_title);
        DeleteObject(f_sub);
        DeleteObject(f_row);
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
        WM_SIZE => { InvalidateRect(hwnd, std::ptr::null(), 0); 0 }
        WM_PAINT => { paint(hwnd); 0 }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let max_s = (st.wins.len() as i32 * dpi_scale(hwnd, 44) - dpi_scale(hwnd, 260)).max(0);
                    st.scroll_y = (st.scroll_y - delta / 2).clamp(0, max_s);
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                if let Some(hit) = st.hits.iter().find(|it| pt.x >= it.rect.left && pt.x <= it.rect.right && pt.y >= it.rect.top && pt.y <= it.rect.bottom).map(|it| it.hit) {
                    match hit {
                        Hit::Refresh => { refresh(st); st.status = "Window list refreshed".into(); }
                        Hit::RestoreHidden => {
                            let n = st.hidden.len();
                            for h in st.hidden.drain(..) {
                                ShowWindow(h as HWND, SW_SHOW);
                            }
                            refresh(st);
                            st.status = format!("Restored {n} hidden windows");
                        }
                        Hit::MinimizeAll => {
                            let mut n = 0;
                            for w in &st.wins {
                                if !w.minimized && !w.title.contains("OmniShell") {
                                    ShowWindow(w.hwnd as HWND, SW_MINIMIZE);
                                    n += 1;
                                }
                            }
                            refresh(st);
                            st.status = format!("Minimized {n} windows");
                        }
                        Hit::SelectRow(i) => st.selected = i,
                        Hit::Focus(i) => {
                            if let Some(w) = st.wins.get(i) {
                                ShowWindow(w.hwnd as HWND, SW_RESTORE);
                                SetForegroundWindow(w.hwnd as HWND);
                                st.status = format!("Focused '{}'", w.title);
                            }
                        }
                        Hit::Pin(i) => {
                            if let Some(w) = st.wins.get(i) {
                                let on = toggle_pin(w.hwnd);
                                st.status = format!("{} '{}'", if on { "Pinned" } else { "Unpinned" }, w.title);
                                refresh(st);
                            }
                        }
                        Hit::Roll(i) => {
                            if let Some(w) = st.wins.get(i).cloned() {
                                let r = toggle_roll(st, w.hwnd);
                                st.status = format!("{} '{}'", if r { "Rolled up" } else { "Unrolled" }, w.title);
                                refresh(st);
                            }
                        }
                        Hit::Glass(i) => {
                            if let Some(w) = st.wins.get(i).cloned() {
                                let next = cycle_opacity(w.alpha);
                                set_alpha(st, w.hwnd, next);
                                st.status = format!("Opacity {}% on '{}'", (next as f32 / 255.0 * 100.0).round() as i32, w.title);
                                refresh(st);
                            }
                        }
                        Hit::Resize(i) => {
                            if let Some(w) = st.wins.get(i) {
                                force_resize_frame(w.hwnd);
                                st.status = format!("Unlocked resizable border on '{}'", w.title);
                            }
                        }
                        Hit::Hide(i) => {
                            if let Some(w) = st.wins.get(i).cloned() {
                                ShowWindow(w.hwnd as HWND, SW_HIDE);
                                if !st.hidden.contains(&w.hwnd) {
                                    st.hidden.push(w.hwnd);
                                }
                                st.status = format!("Hidden '{}' (click Restore Hidden to bring back)", w.title);
                                refresh(st);
                            }
                        }
                        Hit::ShelfPreset(rw, rh) => {
                            if let Some(w) = st.wins.get(st.selected).cloned() {
                                force_resize_frame(w.hwnd);
                                SetWindowPos(w.hwnd as HWND, std::ptr::null_mut(), 0, 0, rw, rh, SWP_NOMOVE | SWP_NOZORDER);
                                st.status = format!("Resized '{}' to {rw}×{rh}", w.title);
                                refresh(st);
                            }
                        }
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            0
        }
        WM_TIMER => {
            if wp == TIMER_REFRESH {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        refresh(st);
                    }
                });
                InvalidateRect(hwnd, std::ptr::null(), 0);
            } else if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    init_win32_app();
    if is_test_mode() {
        assert_eq!(cycle_opacity(255), 195);
        assert_eq!(cycle_opacity(135), 255);
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OmniWinMgrCls");
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 860);
        let h = dpi_scale(std::ptr::null_mut(), 560);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), to_wide("OmniShell Window Manager").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, w, h,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );

        let mut st = WinMgrState {
            cfg: OmniConfig::load(),
            wins: Vec::new(),
            rolled_heights: HashMap::new(),
            hidden: Vec::new(),
            alphas: HashMap::new(),
            selected: 0,
            scroll_y: 0,
            status: "Ready".into(),
            hits: Vec::new(),
            self_hwnd: hwnd as isize,
        };
        refresh(&mut st);
        STATE.with(|cell| *cell.borrow_mut() = Some(st));
        SetTimer(hwnd, TIMER_REFRESH, 3000, None);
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
    fn test_opacity_cycle() {
        assert_eq!(cycle_opacity(255), 195);
        assert_eq!(cycle_opacity(195), 135);
        assert_eq!(cycle_opacity(135), 255);
    }
}
