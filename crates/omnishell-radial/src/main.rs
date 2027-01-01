#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::{FeatureFlags, OmniConfig};
use omnishell_core::panic::{is_test_mode, spawn_hub, trigger_panic_action};
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, draw_icon_glyph, empty_working_set, get_theme, init_win32_app,
    to_wide, IconKind,
};
use std::cell::RefCell;
use std::f32::consts::TAU;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
    InvalidateRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS,
    FW_BOLD, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, LoadCursorW, PostQuitMessage, RegisterClassW, SetForegroundWindow, TranslateMessage,
    IDC_HAND, MSG, WM_ACTIVATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_PAINT, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

struct RadialItem {
    label: &'static str,
    exe: &'static str,
    icon: IconKind,
    is_panic: bool,
    enabled: fn(&FeatureFlags) -> bool,
}

const ITEMS: &[RadialItem] = &[
    RadialItem { label: "Files", exe: "omnishell-files", icon: IconKind::Folder, is_panic: false, enabled: |f| f.files },
    RadialItem { label: "Tasks", exe: "omnishell-taskmgr", icon: IconKind::Settings, is_panic: false, enabled: |f| f.taskmgr },
    RadialItem { label: "Notes", exe: "omnishell-notepad", icon: IconKind::File, is_panic: false, enabled: |f| f.notepad },
    RadialItem { label: "Calc", exe: "omnishell-calc", icon: IconKind::Play, is_panic: false, enabled: |f| f.calc },
    RadialItem { label: "Display", exe: "omnishell-display", icon: IconKind::Color, is_panic: false, enabled: |f| f.display },
    RadialItem { label: "Capture", exe: "omnishell-capture", icon: IconKind::DiskMap, is_panic: false, enabled: |f| f.capture },
    RadialItem { label: "WinMgr", exe: "omnishell-winmgr", icon: IconKind::Pin, is_panic: false, enabled: |f| f.winmgr },
    RadialItem { label: "Panic", exe: "omnishell-panic", icon: IconKind::Panic, is_panic: true, enabled: |f| f.panic_widget },
];

struct RadialState {
    cfg: OmniConfig,
    hover: Option<isize>, // -1 = center hub, 0..N = ring item
    active_items: Vec<usize>,
}

thread_local! {
    static STATE: RefCell<Option<RadialState>> = const { RefCell::new(None) };
}

fn node_center(cx: i32, cy: i32, radius: i32, idx: usize, total: usize) -> (i32, i32) {
    if total == 0 {
        return (cx, cy);
    }
    let angle = -std::f32::consts::FRAC_PI_2 + (idx as f32 / total as f32) * TAU;
    (
        cx + (angle.cos() * radius as f32).round() as i32,
        cy + (angle.sin() * radius as f32).round() as i32,
    )
}

fn hit_test(st: &RadialState, w: i32, h: i32, hwnd: HWND, pt: POINT) -> Option<isize> {
    let cx = w / 2;
    let cy = h / 2;
    let center_r = dpi_scale(hwnd, 32);
    let dx = pt.x - cx;
    let dy = pt.y - cy;
    if dx * dx + dy * dy <= center_r * center_r {
        return Some(-1);
    }
    let ring_r = dpi_scale(hwnd, 112);
    let node_r = dpi_scale(hwnd, 32);
    for (pos, _) in st.active_items.iter().enumerate() {
        let (nx, ny) = node_center(cx, cy, ring_r, pos, st.active_items.len());
        let ndx = pt.x - nx;
        let ndy = pt.y - ny;
        if ndx * ndx + ndy * ndy <= node_r * node_r {
            return Some(pos as isize);
        }
    }
    None
}

fn activate(st: &RadialState, target: isize, hwnd: HWND) {
    if target == -1 {
        spawn_hub();
        return;
    }
    if let Some(&idx) = st.active_items.get(target as usize) {
        let item = &ITEMS[idx];
        if item.is_panic {
            trigger_panic_action(&st.cfg, hwnd as isize);
        } else {
            let p = OmniConfig::tools_exe_path(item.exe);
            if p.exists() {
                let _ = std::process::Command::new(p).spawn();
            } else {
                spawn_hub();
            }
        }
    }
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
        let g = cell.borrow();
        let Some(st) = g.as_ref() else { return };
        let pal = get_theme(&st.cfg.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);
        let cx = w / 2;
        let cy = h / 2;

        // Clear background with solid color matching theme
        let bg = CreateSolidBrush(pal.bg);
        FillRect(hdc, &rc, bg);
        DeleteObject(bg);
        SetBkMode(hdc, TRANSPARENT as i32);

        // Outer halo ring
        let outer_r = s(152);
        let br_o = CreateSolidBrush(pal.panel);
        let pen_o = CreatePen(PS_SOLID, s(2).max(1), pal.border);
        let ob = SelectObject(hdc, br_o);
        let op = SelectObject(hdc, pen_o);
        Ellipse(hdc, cx - outer_r, cy - outer_r, cx + outer_r, cy + outer_r);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(br_o);
        DeleteObject(pen_o);

        let face = to_wide("Segoe UI");
        let f_lbl = CreateFontW(
            -s(11), 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
        );
        let of = SelectObject(hdc, f_lbl);

        // Radial nodes
        let ring_r = s(112);
        let node_r = s(32);
        for (pos, &idx) in st.active_items.iter().enumerate() {
            let item = &ITEMS[idx];
            let (nx, ny) = node_center(cx, cy, ring_r, pos, st.active_items.len());
            let hovered = st.hover == Some(pos as isize);
            let fill = if hovered {
                if item.is_panic { pal.danger } else { pal.accent }
            } else {
                pal.card
            };
            let border = if hovered { pal.accent2 } else { pal.border };
            let br = CreateSolidBrush(fill);
            let pen = CreatePen(PS_SOLID, if hovered { s(2).max(1) } else { 1 }, border);
            let obn = SelectObject(hdc, br);
            let opn = SelectObject(hdc, pen);
            Ellipse(hdc, nx - node_r, ny - node_r, nx + node_r, ny + node_r);
            SelectObject(hdc, obn);
            SelectObject(hdc, opn);
            DeleteObject(br);
            DeleteObject(pen);

            let fg = if hovered { 0x00FFFFFF } else if item.is_panic { pal.danger } else { pal.text };
            draw_icon_glyph(hdc, RECT { left: nx - s(10), top: ny - s(18), right: nx + s(10), bottom: ny + s(2) }, item.icon, fg);
            let wlbl = to_wide(item.label);
            SetTextColor(hdc, fg);
            let mut lrc = RECT { left: nx - node_r + s(2), top: ny + s(3), right: nx + node_r - s(2), bottom: ny + s(21) };
            DrawTextW(hdc, wlbl.as_ptr(), (wlbl.len() - 1) as i32, &mut lrc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }

        // Center Hub button
        let center_r = s(34);
        let chov = st.hover == Some(-1);
        let br_c = CreateSolidBrush(if chov { pal.accent } else { pal.card });
        let pen_c = CreatePen(PS_SOLID, s(2).max(1), pal.accent2);
        let obc = SelectObject(hdc, br_c);
        let opc = SelectObject(hdc, pen_c);
        Ellipse(hdc, cx - center_r, cy - center_r, cx + center_r, cy + center_r);
        SelectObject(hdc, obc);
        SelectObject(hdc, opc);
        DeleteObject(br_c);
        DeleteObject(pen_c);

        SetTextColor(hdc, if chov { 0x00FFFFFF } else { pal.text });
        let htxt = to_wide("HUB");
        let mut hrc = RECT { left: cx - center_r, top: cy - center_r, right: cx + center_r, bottom: cy + center_r };
        DrawTextW(hdc, htxt.as_ptr(), (htxt.len() - 1) as i32, &mut hrc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

        SelectObject(hdc, of);
        DeleteObject(f_lbl);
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
        WM_PAINT => { paint(hwnd); 0 }
        WM_MOUSEMOVE => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let mut changed = false;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let h = hit_test(st, rc.right - rc.left, rc.bottom - rc.top, hwnd, pt);
                    if h != st.hover {
                        st.hover = h;
                        changed = true;
                    }
                }
            });
            if changed {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let target = STATE.with(|cell| {
                cell.borrow().as_ref().and_then(|st| {
                    let hit = hit_test(st, rc.right - rc.left, rc.bottom - rc.top, hwnd, pt)?;
                    activate(st, hit, hwnd);
                    Some(hit)
                })
            });
            if target.is_some() {
                DestroyWindow(hwnd);
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_KEYDOWN => {
            if wp == 0x1B {
                DestroyWindow(hwnd);
            } else if wp >= 0x31 && wp <= 0x38 {
                let idx = (wp - 0x31) as isize;
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        activate(st, idx, hwnd);
                    }
                });
                DestroyWindow(hwnd);
            }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xFFFF) == 0 {
                DestroyWindow(hwnd);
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
        let (x, y) = node_center(160, 160, 100, 0, 8);
        assert_eq!((x, y), (160, 60));
        return;
    }

    let cfg = OmniConfig::load();
    let active_items: Vec<usize> = ITEMS
        .iter()
        .enumerate()
        .filter(|(_, it)| (it.enabled)(&cfg.features))
        .map(|(i, _)| i)
        .collect();

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OmniRadialCls");
        let wc = WNDCLASSW {
            style: 0, lpfnWndProc: Some(wnd_proc), cbClsExtra: 0, cbWndExtra: 0, hInstance: hinst,
            hIcon: std::ptr::null_mut(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
            hbrBackground: std::ptr::null_mut(), lpszMenuName: std::ptr::null(), lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let sz = dpi_scale(std::ptr::null_mut(), 320);
        let mut pt = POINT { x: 400, y: 300 };
        GetCursorPos(&mut pt);
        let target = clamp_to_monitor(RECT {
            left: pt.x - sz / 2,
            top: pt.y - sz / 2,
            right: pt.x + sz / 2,
            bottom: pt.y + sz / 2,
        });

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            to_wide("OmniShell Radial").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            target.left,
            target.top,
            sz,
            sz,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(RadialState {
                cfg,
                hover: None,
                active_items,
            });
        });

        SetForegroundWindow(hwnd);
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
    fn test_node_center_geometry() {
        assert_eq!(node_center(100, 100, 50, 0, 4), (100, 50));
        assert_eq!(node_center(100, 100, 50, 1, 4), (150, 100));
        assert_eq!(node_center(100, 100, 50, 2, 4), (100, 150));
        assert_eq!(node_center(100, 100, 50, 3, 4), (50, 100));
    }
}
