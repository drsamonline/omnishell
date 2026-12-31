#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::{is_test_mode, spawn_hub, trigger_panic_action};
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, draw_icon_glyph, empty_working_set, get_theme, init_win32_app,
    to_wide, IconKind,
};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetMonitorInfoW, InvalidateRect, MonitorFromRect, MonitorFromWindow, RoundRect,
    SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS,
    FW_BOLD, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, GetWindowRect, LoadCursorW,
    MessageBoxW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos,
    TrackPopupMenu, TranslateMessage, HWND_TOPMOST, IDC_HAND, MB_ICONERROR, MB_OK, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    TPM_LEFTALIGN, TPM_TOPALIGN, WM_COMMAND, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const IDM_TRIGGER: usize = 101;
const IDM_TOGGLE_MUTE: usize = 102;
const IDM_OPEN_HUB: usize = 103;
const IDM_HIDE_WIDGET: usize = 104;
const IDM_CLOSE: usize = 105;
const TIMER_TRIM: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

struct PanicState {
    cfg: OmniConfig,
    hovered: bool,
    tracking_leave: bool,
    dragging: bool,
    moved: bool,
    drag_start_cursor: POINT,
    drag_start_win: POINT,
}

thread_local! {
    static STATE: RefCell<Option<PanicState>> = const { RefCell::new(None) };
}

/// Snap a rectangle to monitor work-area edges within `snap_px` and clamp inside `rcWork`.
unsafe fn snap_and_clamp(hwnd: HWND, rect: RECT) -> RECT {
    let clamped = clamp_to_monitor(rect);
    let hmon = MonitorFromRect(&clamped, MONITOR_DEFAULTTONEAREST);
    if hmon.is_null() {
        return clamped;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: std::mem::zeroed(),
        rcWork: std::mem::zeroed(),
        dwFlags: 0,
    };
    if GetMonitorInfoW(hmon, &mut mi) == 0 {
        return clamped;
    }
    let work = mi.rcWork;
    let snap = dpi_scale(hwnd, 16);
    let w = clamped.right - clamped.left;
    let h = clamped.bottom - clamped.top;
    let mut left = clamped.left;
    let mut top = clamped.top;

    if (left - work.left).abs() <= snap {
        left = work.left;
    } else if (work.right - (left + w)).abs() <= snap {
        left = work.right - w;
    }
    if (top - work.top).abs() <= snap {
        top = work.top;
    } else if (work.bottom - (top + h)).abs() <= snap {
        top = work.bottom - h;
    }

    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn save_or_report(hwnd: HWND, cfg: &OmniConfig) {
    if let Err(err) = cfg.save() {
        let msg = to_wide(&format!("Failed to save Panic Widget config:\n{err}"));
        let title = to_wide("OmniShell Panic");
        unsafe {
            MessageBoxW(hwnd, msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
}

unsafe extern "system" fn panic_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);

            STATE.with(|cell| {
                let borrow = cell.borrow();
                let (theme_id, hovered) = match borrow.as_ref() {
                    Some(st) => (st.cfg.theme_id.as_str(), st.hovered),
                    None => ("slate_indigo", false),
                };
                let pal = get_theme(theme_id);
                let bg = CreateSolidBrush(pal.bg);
                FillRect(hdc, &rc, bg);
                DeleteObject(bg as _);

                let fill = if hovered { pal.hover } else { pal.card };
                let border = if hovered { pal.danger } else { pal.border };
                let brush = CreateSolidBrush(fill);
                let pen = CreatePen(PS_SOLID, dpi_scale(hwnd, 1).max(1), border);
                let ob = SelectObject(hdc, brush as _);
                let op = SelectObject(hdc, pen as _);
                let r = dpi_scale(hwnd, 14);
                RoundRect(hdc, rc.left + 1, rc.top + 1, rc.right - 1, rc.bottom - 1, r, r);
                SelectObject(hdc, ob);
                SelectObject(hdc, op);
                DeleteObject(brush as _);
                DeleteObject(pen as _);

                let pad = dpi_scale(hwnd, 8);
                let icon_sz = (rc.bottom - rc.top - pad * 2).max(12);
                let icon_rc = RECT {
                    left: rc.left + pad,
                    top: rc.top + pad,
                    right: rc.left + pad + icon_sz,
                    bottom: rc.top + pad + icon_sz,
                };
                draw_icon_glyph(hdc, icon_rc, IconKind::Panic, pal.danger);

                let face = to_wide("Segoe UI");
                let font = CreateFontW(
                    -dpi_scale(hwnd, 13),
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
                let of = SelectObject(hdc, font as _);
                SetBkMode(hdc, TRANSPARENT as i32);
                SetTextColor(hdc, pal.text);
                let mut text_rc = RECT {
                    left: icon_rc.right + dpi_scale(hwnd, 6),
                    top: rc.top,
                    right: rc.right - pad,
                    bottom: rc.bottom,
                };
                let label = to_wide("PANIC");
                DrawTextW(
                    hdc,
                    label.as_ptr(),
                    (label.len() - 1) as i32,
                    &mut text_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(hdc, of);
                DeleteObject(font as _);
            });

            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let mut wrc: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut wrc);
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.dragging = true;
                    st.moved = false;
                    st.drag_start_cursor = pt;
                    st.drag_start_win = POINT {
                        x: wrc.left,
                        y: wrc.top,
                    };
                }
            });
            SetCapture(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let mut need_paint = false;
            let mut need_track = false;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if !st.hovered {
                        st.hovered = true;
                        need_paint = true;
                    }
                    if !st.tracking_leave {
                        st.tracking_leave = true;
                        need_track = true;
                    }
                    if st.dragging {
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        let dx = pt.x - st.drag_start_cursor.x;
                        let dy = pt.y - st.drag_start_cursor.y;
                        if dx.abs() > 4 || dy.abs() > 4 {
                            st.moved = true;
                        }
                        if st.moved {
                            let mut wrc: RECT = std::mem::zeroed();
                            GetWindowRect(hwnd, &mut wrc);
                            let w = wrc.right - wrc.left;
                            let h = wrc.bottom - wrc.top;
                            let target = RECT {
                                left: st.drag_start_win.x + dx,
                                top: st.drag_start_win.y + dy,
                                right: st.drag_start_win.x + dx + w,
                                bottom: st.drag_start_win.y + dy + h,
                            };
                            let snapped = snap_and_clamp(hwnd, target);
                            SetWindowPos(
                                hwnd,
                                HWND_TOPMOST,
                                snapped.left,
                                snapped.top,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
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
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.hovered = false;
                    st.tracking_leave = false;
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let mut do_panic = false;
            let mut cfg_copy: Option<OmniConfig> = None;
            let mut save_cfg: Option<OmniConfig> = None;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let was_dragging = st.dragging;
                    let was_moved = st.moved;
                    st.dragging = false;
                    st.moved = false;
                    if was_dragging && was_moved {
                        let mut wrc: RECT = std::mem::zeroed();
                        GetWindowRect(hwnd, &mut wrc);
                        let snapped = snap_and_clamp(hwnd, wrc);
                        SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            snapped.left,
                            snapped.top,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                        st.cfg.panic_pos = Some((snapped.left, snapped.top));
                        save_cfg = Some(st.cfg.clone());
                    } else if was_dragging {
                        do_panic = true;
                        cfg_copy = Some(st.cfg.clone());
                    }
                }
            });
            if let Some(cfg) = save_cfg {
                save_or_report(hwnd, &cfg);
            }
            if do_panic {
                if let Some(cfg) = cfg_copy {
                    trigger_panic_action(&cfg, hwnd as isize);
                }
            }
            0
        }
        WM_RBUTTONUP => {
            let hmenu = CreatePopupMenu();
            let mute_checked = STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|s| s.cfg.panic_mute_audio)
                    .unwrap_or(true)
            });
            let add = |flags: u32, id: usize, txt: &str| {
                let w = to_wide(txt);
                AppendMenuW(hmenu, flags, id, w.as_ptr());
            };
            add(MF_STRING, IDM_TRIGGER, "Trigger Panic Now");
            add(
                MF_STRING | if mute_checked { MF_CHECKED } else { MF_UNCHECKED },
                IDM_TOGGLE_MUTE,
                "Mute Audio on Panic",
            );
            AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
            add(MF_STRING, IDM_OPEN_HUB, "Open OmniShell Hub");
            add(MF_STRING, IDM_HIDE_WIDGET, "Hide Panic Widget");
            add(MF_STRING, IDM_CLOSE, "Close");

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(hwnd);
            TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            DestroyMenu(hmenu);
            0
        }
        WM_COMMAND => {
            match wp & 0xFFFF {
                IDM_TRIGGER => {
                    let cfg = STATE.with(|c| c.borrow().as_ref().map(|s| s.cfg.clone()));
                    if let Some(c) = cfg {
                        trigger_panic_action(&c, hwnd as isize);
                    }
                }
                IDM_TOGGLE_MUTE => {
                    let save_cfg = STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.cfg.panic_mute_audio = !st.cfg.panic_mute_audio;
                            Some(st.cfg.clone())
                        } else {
                            None
                        }
                    });
                    if let Some(cfg) = save_cfg {
                        save_or_report(hwnd, &cfg);
                    }
                }
                IDM_OPEN_HUB => spawn_hub(),
                IDM_HIDE_WIDGET => {
                    let save_cfg = STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.cfg.features.panic_widget = false;
                            Some(st.cfg.clone())
                        } else {
                            None
                        }
                    });
                    if let Some(cfg) = save_cfg {
                        save_or_report(hwnd, &cfg);
                    }
                    DestroyWindow(hwnd);
                }
                IDM_CLOSE => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if wp == TIMER_TRIM {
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
    let cfg = OmniConfig::load();
    if is_test_mode() {
        let _ = cfg.theme_id.as_str();
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls_name = to_wide("OmniPanicWidgetCls");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(panic_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 108);
        let h = dpi_scale(std::ptr::null_mut(), 34);
        let (init_x, init_y) = cfg.panic_pos.unwrap_or((100, 16));

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls_name.as_ptr(),
            to_wide("OmniShell Panic").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            init_x,
            init_y,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        let final_rc = if cfg.panic_pos.is_some() {
            snap_and_clamp(
                hwnd,
                RECT {
                    left: init_x,
                    top: init_y,
                    right: init_x + w,
                    bottom: init_y + h,
                },
            )
        } else {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: std::mem::zeroed(),
                rcWork: std::mem::zeroed(),
                dwFlags: 0,
            };
            if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
                let x = (mi.rcWork.right - w - dpi_scale(hwnd, 16)).max(mi.rcWork.left);
                let y = mi.rcWork.top + dpi_scale(hwnd, 16);
                RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                }
            } else {
                RECT {
                    left: 100,
                    top: 16,
                    right: 100 + w,
                    bottom: 16 + h,
                }
            }
        };

        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            final_rc.left,
            final_rc.top,
            final_rc.right - final_rc.left,
            final_rc.bottom - final_rc.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(PanicState {
                cfg,
                hovered: false,
                tracking_leave: false,
                dragging: false,
                moved: false,
                drag_start_cursor: POINT { x: 0, y: 0 },
                drag_start_win: POINT { x: 0, y: 0 },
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
