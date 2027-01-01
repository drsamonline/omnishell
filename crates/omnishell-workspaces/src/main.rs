#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::{FenceGroup, OmniConfig};
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_glyph, empty_working_set, get_theme, init_win32_app, to_wide,
    IconKind, ThemePalette,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, LRESULT, POINT, WPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, SwitchDesktop, DESKTOP_CREATEWINDOW, DESKTOP_SWITCHDESKTOP,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows_sys::Win32::UI::Controls::{
    LVM_GETITEMCOUNT, LVM_GETITEMPOSITION, LVM_SETITEMPOSITION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW,
    GetClientRect, GetMessageW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, LoadCursorW, PostQuitMessage, RegisterClassW, SendMessageW, SetTimer,
    ShowWindow, TranslateMessage, CW_USEDEFAULT, IDC_ARROW, MSG, SW_HIDE, SW_SHOW, WM_DESTROY,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

const TIMER_TRIM: usize = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct DesktopIconPos {
    index: usize,
    x: i32,
    y: i32,
}

fn layout_file() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("OmniShell")
        .join("desktop_icons.json")
}

unsafe fn find_desktop_listview() -> HWND {
    let progman = to_wide("Progman");
    let defview = to_wide("SHELLDLL_DefView");
    let lv = to_wide("SysListView32");
    let pm = FindWindowW(progman.as_ptr(), std::ptr::null());
    let dv = FindWindowExW(pm, std::ptr::null_mut(), defview.as_ptr(), std::ptr::null());
    if !dv.is_null() {
        return FindWindowExW(dv, std::ptr::null_mut(), lv.as_ptr(), std::ptr::null());
    }
    std::ptr::null_mut()
}

fn save_icon_layout() -> Result<usize, String> {
    unsafe {
        let lv = find_desktop_listview();
        if lv.is_null() {
            return Err("Desktop ListView not found".into());
        }
        let count = SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0) as usize;
        if count == 0 {
            return Ok(0);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(lv, &mut pid);
        let hproc = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, pid);
        if hproc.is_null() {
            return Err("Failed to open Explorer process".into());
        }
        let remote = VirtualAllocEx(
            hproc,
            std::ptr::null(),
            std::mem::size_of::<POINT>(),
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            CloseHandle(hproc);
            return Err("VirtualAllocEx failed".into());
        }
        let mut saved = Vec::with_capacity(count);
        for idx in 0..count {
            SendMessageW(lv, LVM_GETITEMPOSITION, idx, remote as isize);
            let mut pt = POINT { x: 0, y: 0 };
            ReadProcessMemory(
                hproc,
                remote,
                &mut pt as *mut POINT as *mut _,
                std::mem::size_of::<POINT>(),
                std::ptr::null_mut(),
            );
            saved.push(DesktopIconPos { index: idx, x: pt.x, y: pt.y });
        }
        VirtualFreeEx(hproc, remote, 0, MEM_RELEASE);
        CloseHandle(hproc);
        let p = layout_file();
        if let Some(par) = p.parent() {
            let _ = std::fs::create_dir_all(par);
        }
        let json = serde_json::to_string_pretty(&saved).map_err(|e| e.to_string())?;
        std::fs::write(&p, json).map_err(|e| e.to_string())?;
        Ok(saved.len())
    }
}

fn restore_icon_layout() -> Result<usize, String> {
    let txt = std::fs::read_to_string(layout_file()).map_err(|_| "No saved icon layout yet".to_string())?;
    let items: Vec<DesktopIconPos> = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    unsafe {
        let lv = find_desktop_listview();
        if lv.is_null() {
            return Err("Desktop ListView not found".into());
        }
        for it in &items {
            let lparam = ((it.y & 0xFFFF) << 16) | (it.x & 0xFFFF);
            SendMessageW(lv, LVM_SETITEMPOSITION, it.index, lparam as isize);
        }
    }
    Ok(items.len())
}

fn toggle_desktop_icons() -> bool {
    let progman = to_wide("Progman");
    let defview = to_wide("SHELLDLL_DefView");
    unsafe {
        let pm = FindWindowW(progman.as_ptr(), std::ptr::null());
        let dv = FindWindowExW(pm, std::ptr::null_mut(), defview.as_ptr(), std::ptr::null());
        if dv.is_null() {
            return false;
        }
        let vis = IsWindowVisible(dv) != 0;
        ShowWindow(dv, if vis { SW_HIDE } else { SW_SHOW });
        !vis
    }
}

fn open_isolated_desktop(name: &str) -> Result<(), String> {
    let wide = to_wide(name);
    unsafe {
        let hdesk = CreateDesktopW(
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_SWITCHDESKTOP | 0x01FF,
            std::ptr::null(),
        );
        if hdesk.is_null() {
            return Err("CreateDesktopW failed".into());
        }
        let ok = SwitchDesktop(hdesk);
        CloseDesktop(hdesk);
        if ok == 0 {
            return Err("SwitchDesktop failed".into());
        }
    }
    Ok(())
}

fn list_normal_windows(self_hwnd: isize) -> Vec<(isize, String)> {
    struct Ctx {
        self_hwnd: isize,
        out: Vec<(isize, String)>,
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
        if !title.is_empty() && title != "Program Manager" && !title.contains("OmniShell") {
            ctx.out.push((hwnd as isize, title));
        }
        1
    }
    let mut ctx = Ctx { self_hwnd, out: Vec::new() };
    unsafe { EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM); }
    ctx.out
}

#[derive(Clone, Copy)]
enum Hit {
    SwitchWs(usize),
    ShowAllWs,
    IsolatedDesk,
    SaveIcons,
    RestoreIcons,
    ToggleIcons,
    ToggleFence(usize),
    AddFence,
    RemoveFence(usize),
}

struct HitItem {
    rect: RECT,
    hit: Hit,
}

struct WsState {
    cfg: OmniConfig,
    current_ws: usize,
    win_ws: HashMap<isize, usize>,
    saved_icon_count: usize,
    status: String,
    hits: Vec<HitItem>,
    self_hwnd: isize,
}

thread_local! {
    static STATE: RefCell<Option<WsState>> = const { RefCell::new(None) };
}

fn switch_ws(st: &mut WsState, target: usize) {
    let target = target.clamp(1, 4);
    let prev = st.current_ws;
    if prev == target {
        return;
    }
    for (hwnd, _) in list_normal_windows(st.self_hwnd) {
        let ws = *st.win_ws.entry(hwnd).or_insert(prev);
        unsafe {
            if ws == prev {
                ShowWindow(hwnd as HWND, SW_HIDE);
            } else if ws == target {
                ShowWindow(hwnd as HWND, SW_SHOW);
            }
        }
    }
    for (&hwnd, &ws) in &st.win_ws {
        if ws == target {
            unsafe { ShowWindow(hwnd as HWND, SW_SHOW); }
        }
    }
    st.current_ws = target;
    st.status = format!("Switched to Workspace {target}");
}

fn show_all_windows(st: &mut WsState) -> usize {
    let n = st.win_ws.len();
    for hwnd in st.win_ws.keys() {
        unsafe { ShowWindow(*hwnd as HWND, SW_SHOW); }
    }
    st.win_ws.clear();
    st.current_ws = 1;
    n
}

fn saved_count_on_disk() -> usize {
    std::fs::read_to_string(layout_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<DesktopIconPos>>(&s).ok())
        .map(|v| v.len())
        .unwrap_or(0)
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
        let gap = s(8);

        let bg = CreateSolidBrush(pal.bg);
        FillRect(hdc, &rc, bg);
        DeleteObject(bg);
        SetBkMode(hdc, TRANSPARENT as i32);

        let f_title = make_font(hwnd, 18, true);
        let f_sub = make_font(hwnd, 12, false);
        let f_btn = make_font(hwnd, 12, true);

        draw_icon_glyph(hdc, RECT { left: pad, top: pad, right: pad + s(28), bottom: pad + s(28) }, IconKind::Tree, pal.accent2);
        let of = SelectObject(hdc, f_title);
        draw_text(hdc, RECT { left: pad + s(38), top: pad - s(2), right: w - pad, bottom: pad + s(24) }, "Workspaces & Desktop", pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        SelectObject(hdc, f_sub);
        draw_text(hdc, RECT { left: pad + s(38), top: pad + s(22), right: w - pad, bottom: pad + s(40) }, "Virtual desktops, DesktopOK icon layout backup & desktop fence groups", pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        // Card 1: Virtual Workspaces
        let c1_top = pad + s(50);
        let c1_bot = c1_top + s(134);
        let c1 = RECT { left: pad, top: c1_top, right: w - pad, bottom: c1_bot };
        draw_card(hdc, c1, &format!("Virtual Workspaces (Active: #{})", st.current_ws), "Group windows across 4 lightweight desktops — restored safely on exit", pal.accent, &pal);
        let il = c1.left + s(16);
        let ir = c1.right - s(16);
        SelectObject(hdc, f_btn);
        let bw = ((ir - il) - gap * 3) / 4;
        for ws in 1..=4usize {
            let brc = RECT { left: il + (ws - 1) as i32 * (bw + gap), top: c1.top + s(56), right: il + (ws - 1) as i32 * (bw + gap) + bw, bottom: c1.top + s(88) };
            draw_btn(hdc, hwnd, brc, &format!("Desktop {ws}"), st.current_ws == ws, pal.accent, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::SwitchWs(ws) });
        }
        let b_all = RECT { left: il, top: c1.top + s(96), right: il + ((ir - il) - gap) / 2, bottom: c1.top + s(124) };
        let b_iso = RECT { left: b_all.right + gap, top: c1.top + s(96), right: ir, bottom: c1.top + s(124) };
        draw_btn(hdc, hwnd, b_all, "Show All Hidden Windows", false, pal.ok, &pal);
        draw_btn(hdc, hwnd, b_iso, "Open Isolated Win32 Desktop", false, pal.accent2, &pal);
        st.hits.push(HitItem { rect: b_all, hit: Hit::ShowAllWs });
        st.hits.push(HitItem { rect: b_iso, hit: Hit::IsolatedDesk });

        // Card 2: DesktopOK Icons
        let c2_top = c1_bot + s(12);
        let c2_bot = c2_top + s(100);
        let c2 = RECT { left: pad, top: c2_top, right: w - pad, bottom: c2_bot };
        draw_card(hdc, c2, "DesktopOK Icon Layout", &format!("Saved snapshot: {} desktop icon positions", st.saved_icon_count), pal.accent2, &pal);
        let iw = ((ir - il) - gap * 2) / 3;
        let ibtns = [(Hit::SaveIcons, "Save Layout", true), (Hit::RestoreIcons, "Restore Layout", false), (Hit::ToggleIcons, "Toggle Icons", false)];
        for (i, &(hit, lbl, primary)) in ibtns.iter().enumerate() {
            let brc = RECT { left: il + i as i32 * (iw + gap), top: c2.top + s(58), right: il + i as i32 * (iw + gap) + iw, bottom: c2.top + s(88) };
            draw_btn(hdc, hwnd, brc, lbl, primary, pal.accent2, &pal);
            st.hits.push(HitItem { rect: brc, hit });
        }

        // Card 3: Desktop Fences
        let c3_top = c2_bot + s(12);
        let c3_bot = (h - s(30)).max(c3_top + s(110));
        let c3 = RECT { left: pad, top: c3_top, right: w - pad, bottom: c3_bot };
        draw_card(hdc, c3, "Desktop Fence Groups", &format!("{} groups stored in config.json", st.cfg.fences.len()), pal.ok, &pal);
        let b_add = RECT { left: ir - s(104), top: c3.top + s(14), right: ir, bottom: c3.top + s(40) };
        draw_btn(hdc, hwnd, b_add, "+ New Fence", false, pal.ok, &pal);
        st.hits.push(HitItem { rect: b_add, hit: Hit::AddFence });

        let mut fy = c3.top + s(56);
        for (i, fg) in st.cfg.fences.iter().enumerate() {
            if fy + s(30) > c3.bottom - s(6) {
                break;
            }
            let rrc = RECT { left: il, top: fy, right: ir, bottom: fy + s(28) };
            let br = CreateSolidBrush(pal.panel);
            let pen = CreatePen(PS_SOLID, 1, pal.border);
            let ob = SelectObject(hdc, br);
            let op = SelectObject(hdc, pen);
            RoundRect(hdc, rrc.left, rrc.top, rrc.right, rrc.bottom, s(6), s(6));
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            DeleteObject(br);
            DeleteObject(pen);

            let del_rc = RECT { left: rrc.right - s(56), top: rrc.top + s(3), right: rrc.right - s(4), bottom: rrc.bottom - s(3) };
            draw_btn(hdc, hwnd, del_rc, "Remove", false, pal.danger, &pal);
            st.hits.push(HitItem { rect: del_rc, hit: Hit::RemoveFence(i) });

            let tag = if fg.collapsed { "[+]" } else { "[-]" };
            draw_text(hdc, RECT { left: rrc.left + s(10), top: rrc.top, right: del_rc.left - s(6), bottom: rrc.bottom }, &format!("{tag} {} ({} items)", fg.name, fg.paths.len()), pal.text, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            st.hits.push(HitItem { rect: RECT { left: rrc.left, top: rrc.top, right: del_rc.left, bottom: rrc.bottom }, hit: Hit::ToggleFence(i) });
            fy += s(34);
        }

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
        WM_SIZE => { InvalidateRect(hwnd, std::ptr::null(), 0); 0 }
        WM_PAINT => { paint(hwnd); 0 }
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                if let Some(hit) = st.hits.iter().find(|it| pt.x >= it.rect.left && pt.x <= it.rect.right && pt.y >= it.rect.top && pt.y <= it.rect.bottom).map(|it| it.hit) {
                    match hit {
                        Hit::SwitchWs(ws) => switch_ws(st, ws),
                        Hit::ShowAllWs => {
                            let n = show_all_windows(st);
                            st.status = format!("Restored {n} tracked windows to Desktop 1");
                        }
                        Hit::IsolatedDesk => match open_isolated_desktop("OmniShell_IsoDesk") {
                            Ok(()) => st.status = "Switched to isolated desktop".into(),
                            Err(e) => st.status = e,
                        },
                        Hit::SaveIcons => match save_icon_layout() {
                            Ok(n) => {
                                st.saved_icon_count = n;
                                st.status = format!("Saved {n} desktop icon positions");
                            }
                            Err(e) => st.status = e,
                        },
                        Hit::RestoreIcons => match restore_icon_layout() {
                            Ok(n) => st.status = format!("Restored {n} desktop icon positions"),
                            Err(e) => st.status = e,
                        },
                        Hit::ToggleIcons => {
                            let vis = toggle_desktop_icons();
                            st.status = format!("Desktop icons {}", if vis { "shown" } else { "hidden" });
                        }
                        Hit::AddFence => {
                            let n = st.cfg.fences.len() + 1;
                            st.cfg.fences.push(FenceGroup { name: format!("Fence {n}"), paths: vec![], collapsed: false });
                            let _ = st.cfg.save();
                            st.status = format!("Added Fence {n}");
                        }
                        Hit::ToggleFence(i) => {
                            if let Some(f) = st.cfg.fences.get_mut(i) {
                                f.collapsed = !f.collapsed;
                                let _ = st.cfg.save();
                            }
                        }
                        Hit::RemoveFence(i) => {
                            if i < st.cfg.fences.len() {
                                let rem = st.cfg.fences.remove(i);
                                let _ = st.cfg.save();
                                st.status = format!("Removed fence '{}'", rem.name);
                            }
                        }
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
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
                if let Some(mut st) = cell.borrow_mut().take() {
                    show_all_windows(&mut st);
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
        let sample = vec![DesktopIconPos { index: 0, x: 10, y: 20 }];
        let json = serde_json::to_string(&sample).unwrap();
        let back: Vec<DesktopIconPos> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, sample);
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OmniWorkspacesCls");
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 640);
        let h = dpi_scale(std::ptr::null_mut(), 560);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), to_wide("OmniShell Workspaces & Desktop").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE, CW_USEDEFAULT, CW_USEDEFAULT, w, h,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(WsState {
                cfg: OmniConfig::load(),
                current_ws: 1,
                win_ws: HashMap::new(),
                saved_icon_count: saved_count_on_disk(),
                status: "Ready".into(),
                hits: Vec::new(),
                self_hwnd: hwnd as isize,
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
    fn test_icon_pos_roundtrip() {
        let v = vec![
            DesktopIconPos { index: 0, x: 12, y: 34 },
            DesktopIconPos { index: 1, x: 100, y: 200 },
        ];
        let s = serde_json::to_string(&v).unwrap();
        let d: Vec<DesktopIconPos> = serde_json::from_str(&s).unwrap();
        assert_eq!(d, v);
    }
}
