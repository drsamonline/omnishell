#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_core::panic::{is_test_mode, spawn_hub, trigger_panic_action};
use omnishell_ui::{dpi_scale, empty_working_set, init_win32_app, to_wide};
use std::cell::RefCell;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, InvalidateRect, Rectangle, SelectObject, SetBkMode, SetTextColor, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SendInput, UnregisterHotKey, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_F15,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, EnumWindows, FindWindowW, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, LoadIconW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowLongW,
    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, GWL_EXSTYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, IDI_APPLICATION, LWA_ALPHA, MF_SEPARATOR, MF_STRING, MSG, SM_CXSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WM_USER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_TRAY: u32 = WM_USER + 1;
const SWP_SHOWWINDOW_FLAG: u32 = 0x0040;
const ID_OPEN: usize = 1001;
const ID_LAUNCHER: usize = 1002;
const ID_TASKMGR: usize = 1003;
const ID_FILES: usize = 1004;
const ID_WINMGR: usize = 1005;
const ID_NOTEPAD: usize = 1006;
const ID_CALC: usize = 1007;
const ID_DISPLAY: usize = 1008;
const ID_CAPTURE: usize = 1009;
const ID_AUDIO: usize = 1010;
const ID_WALLPAPER: usize = 1016;
const ID_PHOTO: usize = 1017;
const ID_WORKSPACES: usize = 1018;
const ID_SWAZZ: usize = 1019;
const ID_RADIAL: usize = 1020;
const ID_OVERLAY: usize = 1011;
const ID_EDGEFLIP: usize = 1012;
const ID_AWAKE: usize = 1013;
const ID_PANIC: usize = 1014;
const ID_EXIT: usize = 1015;

const HK_PANIC: i32 = 1;
const HK_PIN: i32 = 2;
const HK_ROLL: i32 = 3;
const HK_SEARCH: i32 = 4;
const HK_TASKMGR: i32 = 5;
const HK_FILES: i32 = 6;
const HK_WINMGR: i32 = 7;
const HK_RADIAL: i32 = 8;

const TIMER_TRACK: usize = 1;
const TIMER_TRIM: usize = 2;

struct ShelvedWin {
    hwnd: isize,
    title: String,
    thumb: isize,
    orig_rect: RECT,
}

struct TrayState {
    cfg: OmniConfig,
    target_hwnd: isize,
    overlay_enabled: bool,
    edgeflip_enabled: bool,
    awake_enabled: bool,
    cur_ws: usize,
    edge_cooldown: u32,
    rolled_map: HashMap<isize, i32>,
    alpha_map: HashMap<isize, u8>,
    ws_map: HashMap<isize, usize>,
    shelved: Vec<ShelvedWin>,
    overlay_hwnd: isize,
    shelf_hwnd: isize,
}

impl TrayState {
    fn new(cfg: OmniConfig) -> Self {
        Self {
            cfg,
            target_hwnd: 0,
            overlay_enabled: true,
            edgeflip_enabled: false,
            awake_enabled: false,
            cur_ws: 1,
            edge_cooldown: 0,
            rolled_map: HashMap::new(),
            alpha_map: HashMap::new(),
            ws_map: HashMap::new(),
            shelved: Vec::new(),
            overlay_hwnd: 0,
            shelf_hwnd: 0,
        }
    }
}

thread_local! {
    static TRAY_STATE: RefCell<Option<TrayState>> = const { RefCell::new(None) };
}

fn spawn_tool_if_enabled(enabled: bool, tool_name: &str) {
    if !enabled {
        return;
    }
    let path = OmniConfig::tools_exe_path(tool_name);
    if path.exists() {
        let _ = std::process::Command::new(path).spawn();
    }
}

fn launch_or_activate_launcher(cfg: &OmniConfig) {
    if !cfg.features.launcher {
        return;
    }
    unsafe {
        let cls = to_wide("OmniLauncherCls");
        let existing = FindWindowW(cls.as_ptr(), std::ptr::null());
        if !existing.is_null() {
            ShowWindow(existing, SW_SHOW);
            SetForegroundWindow(existing);
            PostMessageW(existing, WM_APP + 3, 0, 0);
            return;
        }
    }
    spawn_tool_if_enabled(true, "omnishell-launcher");
}

fn sync_panic_widget(cfg: &OmniConfig) {
    unsafe {
        let cls = to_wide("OmniPanicWidgetCls");
        let existing = FindWindowW(cls.as_ptr(), std::ptr::null());
        if cfg.features.panic_widget {
            if existing.is_null() {
                let path = OmniConfig::tools_exe_path("omnishell-panic");
                if path.exists() {
                    let _ = std::process::Command::new(path).spawn();
                }
            }
        } else if !existing.is_null() {
            PostMessageW(existing, WM_CLOSE, 0, 0);
        }
    }
}

unsafe fn toggle_pin(hwnd: isize) {
    let h = hwnd as HWND;
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    let target = if (ex & WS_EX_TOPMOST) != 0 {
        HWND_NOTOPMOST
    } else {
        HWND_TOPMOST
    };
    SetWindowPos(
        h,
        target,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );
}

unsafe fn toggle_roll(hwnd: isize) {
    let h = hwnd as HWND;
    let mut rc: RECT = std::mem::zeroed();
    if GetWindowRect(h, &mut rc) == 0 {
        return;
    }
    let w = (rc.right - rc.left).max(dpi_scale(h, 120));
    let cur_h = rc.bottom - rc.top;
    TRAY_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            if let Some(orig) = st.rolled_map.remove(&hwnd) {
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    0,
                    0,
                    w,
                    orig,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            } else {
                st.rolled_map.insert(hwnd, cur_h);
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    0,
                    0,
                    w,
                    dpi_scale(h, 30),
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    });
}

unsafe fn cycle_glass(hwnd: isize) {
    let h = hwnd as HWND;
    let next = TRAY_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            let n = match st.alpha_map.get(&hwnd).copied().unwrap_or(255) {
                255 => 205,
                205 => 150,
                _ => 255,
            };
            st.alpha_map.insert(hwnd, n);
            n
        } else {
            255
        }
    });
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    if next >= 255 {
        SetWindowLongW(
            h,
            GWL_EXSTYLE,
            (ex & !WS_EX_LAYERED & !WS_EX_TRANSPARENT) as i32,
        );
    } else {
        SetWindowLongW(h, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
        SetLayeredWindowAttributes(h, 0, next, LWA_ALPHA);
    }
}

unsafe fn toggle_xray(hwnd: isize) {
    let h = hwnd as HWND;
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    if (ex & WS_EX_TRANSPARENT) != 0 {
        SetWindowLongW(
            h,
            GWL_EXSTYLE,
            (ex & !WS_EX_TRANSPARENT & !WS_EX_LAYERED) as i32,
        );
    } else {
        SetWindowLongW(
            h,
            GWL_EXSTYLE,
            (ex | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST) as i32,
        );
        SetLayeredWindowAttributes(h, 0, 175, LWA_ALPHA);
    }
}

unsafe fn shelve_madotate(hwnd: isize) {
    let h = hwnd as HWND;
    let sh = TRAY_STATE.with(|c| c.borrow().as_ref().map(|s| s.shelf_hwnd).unwrap_or(0)) as HWND;
    if sh.is_null() {
        return;
    }

    let mut orig_rect: RECT = std::mem::zeroed();
    if GetWindowRect(h, &mut orig_rect) == 0 {
        return;
    }

    let len = GetWindowTextLengthW(h);
    let title = if len > 0 {
        let mut buf = vec![0u16; (len + 1) as usize];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), len + 1);
        String::from_utf16_lossy(&buf[..n as usize])
            .chars()
            .take(18)
            .collect()
    } else {
        "Window".into()
    };

    let mut thumb_id: isize = 0;
    let _ = DwmRegisterThumbnail(sh, h, &mut thumb_id);
    SetWindowPos(
        h,
        std::ptr::null_mut(),
        -32000,
        -32000,
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    );

    TRAY_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            if !st.shelved.iter().any(|s| s.hwnd == hwnd) {
                st.shelved.push(ShelvedWin {
                    hwnd,
                    title,
                    thumb: thumb_id,
                    orig_rect,
                });
            }
        }
    });
    update_shelf_window();
}

unsafe fn update_shelf_window() {
    let sh = TRAY_STATE.with(|c| c.borrow().as_ref().map(|s| s.shelf_hwnd).unwrap_or(0)) as HWND;
    if sh.is_null() {
        return;
    }

    let card_w = dpi_scale(sh, 136);
    let card_h = dpi_scale(sh, 84);
    let hdr_h = dpi_scale(sh, 18);
    let pad = dpi_scale(sh, 4);

    let count = TRAY_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return 0usize;
        };
        // Prune destroyed windows and unregister their DWM thumbnails
        st.shelved.retain(|item| {
            if IsWindow(item.hwnd as HWND) == 0 {
                if item.thumb != 0 {
                    let _ = DwmUnregisterThumbnail(item.thumb);
                }
                false
            } else {
                true
            }
        });
        if st.shelved.is_empty() {
            return 0usize;
        }
        let total_w = (st.shelved.len() as i32 * card_w).min(dpi_scale(sh, 1100));
        SetWindowPos(
            sh,
            HWND_TOPMOST,
            dpi_scale(sh, 16),
            pad,
            total_w,
            card_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW_FLAG,
        );
        ShowWindow(sh, SW_SHOW);

        for (i, item) in st.shelved.iter().enumerate() {
            if item.thumb != 0 {
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                    rcDestination: RECT {
                        left: (i as i32) * card_w + pad,
                        top: hdr_h,
                        right: ((i as i32) + 1) * card_w - pad,
                        bottom: card_h - pad,
                    },
                    rcSource: RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    },
                    opacity: 245,
                    fVisible: 1,
                    fSourceClientAreaOnly: 0,
                };
                DwmUpdateThumbnailProperties(item.thumb, &props);
            }
        }
        st.shelved.len()
    });

    if count == 0 {
        ShowWindow(sh, SW_HIDE);
    } else {
        InvalidateRect(sh, std::ptr::null(), 1);
    }
}

unsafe fn flip_workspace(delta: i32) {
    let (prev, next, ov, sh) = TRAY_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut().unwrap();
        let prev = st.cur_ws;
        let next = (((prev as i32 - 1 + delta).rem_euclid(4)) + 1) as usize;
        st.cur_ws = next;
        (prev, next, st.overlay_hwnd, st.shelf_hwnd)
    });

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        if IsWindowVisible(hwnd) == 0 || GetWindowTextLengthW(hwnd) <= 0 {
            return 1;
        }
        let vec = &mut *(lparam as *mut Vec<isize>);
        vec.push(hwnd as isize);
        1
    }
    let mut wins = Vec::new();
    EnumWindows(Some(enum_cb), &mut wins as *mut Vec<isize> as LPARAM);

    TRAY_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            for h in wins {
                if h == ov || h == sh {
                    continue;
                }
                let ws = *st.ws_map.entry(h).or_insert(prev);
                if ws == prev {
                    ShowWindow(h as HWND, SW_HIDE);
                }
            }
            for (&h, &ws) in st.ws_map.iter() {
                if ws == next && IsWindow(h as HWND) != 0 {
                    ShowWindow(h as HWND, SW_SHOW);
                }
            }
        }
    });
}

unsafe extern "system" fn overlay_proc(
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
            let bg = CreateSolidBrush(0x00261814);
            FillRect(hdc, &rc, bg);
            DeleteObject(bg as _);
            let pen = CreatePen(PS_SOLID, 1, 0x00FF6C5B);
            let old_p = SelectObject(hdc, pen as _);
            let old_b = SelectObject(hdc, CreateSolidBrush(0x002E1E17) as _);
            Rectangle(hdc, 0, 0, rc.right, rc.bottom);
            DeleteObject(SelectObject(hdc, old_b) as _);
            SelectObject(hdc, old_p);
            DeleteObject(pen as _);

            let font_name = to_wide("Segoe UI");
            let hf = CreateFontW(
                -dpi_scale(hwnd, 11),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                font_name.as_ptr(),
            );
            let old_f = SelectObject(hdc, hf as _);
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, 0x00FFEECC);
            let cell_w = dpi_scale(hwnd, 36);
            for (i, lbl) in ["Pin", "Roll", "3D", "Glass", "XRay"].iter().enumerate() {
                let mut cell = RECT {
                    left: (i as i32) * cell_w,
                    top: 0,
                    right: ((i as i32) + 1) * cell_w,
                    bottom: rc.bottom,
                };
                let w = to_wide(lbl);
                DrawTextW(
                    hdc,
                    w.as_ptr(),
                    (w.len() - 1) as i32,
                    &mut cell,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            SelectObject(hdc, old_f);
            DeleteObject(hf as _);
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp as i16) as i32;
            let cell_w = dpi_scale(hwnd, 36).max(1);
            let target = TRAY_STATE.with(|c| c.borrow().as_ref().map(|s| s.target_hwnd).unwrap_or(0));
            if target != 0 {
                match x / cell_w {
                    0 => toggle_pin(target),
                    1 => toggle_roll(target),
                    2 => shelve_madotate(target),
                    3 => cycle_glass(target),
                    _ => toggle_xray(target),
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn shelf_proc(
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
            let bg = CreateSolidBrush(0x00241812);
            FillRect(hdc, &rc, bg);
            DeleteObject(bg as _);
            let font_name = to_wide("Segoe UI");
            let hf = CreateFontW(
                -dpi_scale(hwnd, 11),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                font_name.as_ptr(),
            );
            let old_f = SelectObject(hdc, hf as _);
            SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, 0x00FFEECC);
            let card_w = dpi_scale(hwnd, 136);
            let pad = dpi_scale(hwnd, 4);
            let hdr_h = dpi_scale(hwnd, 18);
            TRAY_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    for (i, item) in st.shelved.iter().enumerate() {
                        let mut hdr = RECT {
                            left: (i as i32) * card_w + pad,
                            top: 2,
                            right: ((i as i32) + 1) * card_w - pad,
                            bottom: hdr_h,
                        };
                        let b = CreateSolidBrush(0x00FF6C5B);
                        FillRect(hdc, &hdr, b);
                        DeleteObject(b as _);
                        let w = to_wide(&item.title);
                        DrawTextW(
                            hdc,
                            w.as_ptr(),
                            (w.len() - 1) as i32,
                            &mut hdr,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                }
            });
            SelectObject(hdc, old_f);
            DeleteObject(hf as _);
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let card_w = dpi_scale(hwnd, 136).max(1);
            let idx = ((lp as i16) as i32 / card_w).max(0) as usize;
            let restored = TRAY_STATE.with(|cell| {
                cell.borrow_mut().as_mut().and_then(|st| {
                    if idx < st.shelved.len() {
                        Some(st.shelved.remove(idx))
                    } else {
                        None
                    }
                })
            });
            if let Some(item) = restored {
                if item.thumb != 0 {
                    let _ = DwmUnregisterThumbnail(item.thumb);
                }
                let target = item.hwnd as HWND;
                if IsWindow(target) != 0 {
                    let w = (item.orig_rect.right - item.orig_rect.left).max(200);
                    let h = (item.orig_rect.bottom - item.orig_rect.top).max(120);
                    SetWindowPos(
                        target,
                        std::ptr::null_mut(),
                        item.orig_rect.left,
                        item.orig_rect.top,
                        w,
                        h,
                        SWP_NOZORDER,
                    );
                    ShowWindow(target, SW_RESTORE);
                    SetForegroundWindow(target);
                }
                update_shelf_window();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_TRAY => {
            let ev = lp as u32;
            if ev == WM_LBUTTONDBLCLK {
                spawn_hub();
            } else if ev == WM_RBUTTONUP {
                let cfg = OmniConfig::load();
                sync_panic_widget(&cfg);
                TRAY_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.cfg = cfg.clone();
                    }
                });

                let hmenu = CreatePopupMenu();
                let add = |id: usize, txt: &str| {
                    let w = to_wide(txt);
                    AppendMenuW(hmenu, MF_STRING, id, w.as_ptr());
                };
                add(ID_OPEN, "Open Settings Hub");
                AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());

                if cfg.features.launcher {
                    add(ID_LAUNCHER, "Instant Launcher (Alt+Space)");
                }
                if cfg.features.files {
                    add(ID_FILES, "Files Explorer (Ctrl+Alt+E)");
                }
                if cfg.features.taskmgr {
                    add(ID_TASKMGR, "Task Manager (Ctrl+Alt+M)");
                }
                if cfg.features.winmgr {
                    add(ID_WINMGR, "Window Manager (Ctrl+Alt+W)");
                }
                if cfg.features.notepad {
                    add(ID_NOTEPAD, "Notepad");
                }
                if cfg.features.calc {
                    add(ID_CALC, "Calculator");
                }
                if cfg.features.display {
                    add(ID_DISPLAY, "Display & Awake");
                }
                if cfg.features.capture {
                    add(ID_CAPTURE, "Screen Capture");
                }
                if cfg.features.audio {
                    add(ID_AUDIO, "Audio Switcher");
                }
                if cfg.features.wallpaper {
                    add(ID_WALLPAPER, "Wallpaper Studio");
                }
                if cfg.features.photo {
                    add(ID_PHOTO, "Photo Viewer");
                }
                if cfg.features.workspaces {
                    add(ID_WORKSPACES, "Workspaces & Desktop");
                }
                if cfg.features.swazz {
                    add(ID_SWAZZ, "Swazz Net Toolkit");
                }
                if cfg.features.radial {
                    add(ID_RADIAL, "Radial Menu (Ctrl+Space)");
                }

                AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                add(ID_OVERLAY, "Toggle Titlebar Pin/Roll/3D/XRay Bar");
                add(ID_EDGEFLIP, "Toggle EdgeFlip Workspaces");
                add(ID_AWAKE, "Toggle Keep-Awake");
                add(ID_PANIC, "Boss / Panic Key (Ctrl+Alt+P)");
                add(ID_EXIT, "Exit Tray Worker");

                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                TrackPopupMenu(
                    hmenu,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    std::ptr::null(),
                );
                DestroyMenu(hmenu);
            }
            0
        }
        WM_SETTINGCHANGE => {
            let cfg = OmniConfig::load();
            sync_panic_widget(&cfg);
            TRAY_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.cfg = cfg;
                }
            });
            0
        }
        WM_HOTKEY => {
            let cfg = TRAY_STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| s.cfg.clone())
                    .unwrap_or_else(OmniConfig::load)
            });
            match wp as i32 {
                HK_PANIC => {
                    let _ = trigger_panic_action(&cfg, hwnd as isize);
                }
                HK_PIN => {
                    let fg = GetForegroundWindow();
                    if !fg.is_null() {
                        toggle_pin(fg as isize);
                    }
                }
                HK_ROLL => {
                    let fg = GetForegroundWindow();
                    if !fg.is_null() {
                        toggle_roll(fg as isize);
                    }
                }
                HK_SEARCH => {
                    let fresh_cfg = OmniConfig::load();
                    launch_or_activate_launcher(&fresh_cfg);
                }
                HK_TASKMGR => spawn_tool_if_enabled(cfg.features.taskmgr, "omnishell-taskmgr"),
                HK_FILES => spawn_tool_if_enabled(cfg.features.files, "omnishell-files"),
                HK_WINMGR => spawn_tool_if_enabled(cfg.features.winmgr, "omnishell-winmgr"),
                HK_RADIAL => spawn_tool_if_enabled(cfg.features.radial, "omnishell-radial"),
                _ => {}
            }
            0
        }
        WM_COMMAND => {
            let cfg = TRAY_STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| s.cfg.clone())
                    .unwrap_or_else(OmniConfig::load)
            });
            match wp & 0xFFFF {
                ID_OPEN => spawn_hub(),
                ID_LAUNCHER => launch_or_activate_launcher(&cfg),
                ID_TASKMGR => spawn_tool_if_enabled(cfg.features.taskmgr, "omnishell-taskmgr"),
                ID_FILES => spawn_tool_if_enabled(cfg.features.files, "omnishell-files"),
                ID_WINMGR => spawn_tool_if_enabled(cfg.features.winmgr, "omnishell-winmgr"),
                ID_NOTEPAD => spawn_tool_if_enabled(cfg.features.notepad, "omnishell-notepad"),
                ID_CALC => spawn_tool_if_enabled(cfg.features.calc, "omnishell-calc"),
                ID_DISPLAY => spawn_tool_if_enabled(cfg.features.display, "omnishell-display"),
                ID_CAPTURE => spawn_tool_if_enabled(cfg.features.capture, "omnishell-capture"),
                ID_AUDIO => spawn_tool_if_enabled(cfg.features.audio, "omnishell-audio"),
                ID_WALLPAPER => spawn_tool_if_enabled(cfg.features.wallpaper, "omnishell-wallpaper"),
                ID_PHOTO => spawn_tool_if_enabled(cfg.features.photo, "omnishell-photo"),
                ID_WORKSPACES => spawn_tool_if_enabled(cfg.features.workspaces, "omnishell-workspaces"),
                ID_SWAZZ => spawn_tool_if_enabled(cfg.features.swazz, "omnishell-swazz"),
                ID_RADIAL => spawn_tool_if_enabled(cfg.features.radial, "omnishell-radial"),
                ID_OVERLAY => {
                    let ov = TRAY_STATE.with(|cell| {
                        let mut borrow = cell.borrow_mut();
                        let st = borrow.as_mut().unwrap();
                        st.overlay_enabled = !st.overlay_enabled;
                        if !st.overlay_enabled {
                            st.overlay_hwnd
                        } else {
                            0
                        }
                    }) as HWND;
                    if !ov.is_null() {
                        ShowWindow(ov, SW_HIDE);
                    }
                }
                ID_EDGEFLIP => {
                    TRAY_STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            st.edgeflip_enabled = !st.edgeflip_enabled;
                        }
                    });
                }
                ID_AWAKE => {
                    let aw = TRAY_STATE.with(|cell| {
                        let mut borrow = cell.borrow_mut();
                        let st = borrow.as_mut().unwrap();
                        st.awake_enabled = !st.awake_enabled;
                        st.awake_enabled
                    });
                    let flags = if aw {
                        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                    } else {
                        ES_CONTINUOUS
                    };
                    SetThreadExecutionState(flags);
                }
                ID_PANIC => {
                    let _ = trigger_panic_action(&cfg, hwnd as isize);
                }
                ID_EXIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if wp == TIMER_TRACK {
                let (ov_enabled, ov, sh, edge_enabled) = TRAY_STATE.with(|cell| {
                    let b = cell.borrow();
                    let st = b.as_ref().unwrap();
                    (
                        st.overlay_enabled,
                        st.overlay_hwnd as HWND,
                        st.shelf_hwnd as HWND,
                        st.edgeflip_enabled,
                    )
                });
                if ov_enabled && !ov.is_null() {
                    let fg = GetForegroundWindow();
                    if !fg.is_null()
                        && fg != ov
                        && fg != sh
                        && fg != hwnd
                        && IsWindowVisible(fg) != 0
                        && IsIconic(fg) == 0
                    {
                        let mut rc: RECT = std::mem::zeroed();
                        let min_w = dpi_scale(fg, 380);
                        if GetWindowRect(fg, &mut rc) != 0 && (rc.right - rc.left) > min_w {
                            TRAY_STATE.with(|cell| {
                                if let Some(st) = cell.borrow_mut().as_mut() {
                                    st.target_hwnd = fg as isize;
                                }
                            });
                            let ov_w = dpi_scale(fg, 180);
                            let ov_h = dpi_scale(fg, 22);
                            let off_x = dpi_scale(fg, 330);
                            let off_y = dpi_scale(fg, 5);
                            SetWindowPos(
                                ov,
                                HWND_TOPMOST,
                                rc.right - off_x,
                                rc.top + off_y,
                                ov_w,
                                ov_h,
                                SWP_NOACTIVATE | SWP_SHOWWINDOW_FLAG,
                            );
                        } else {
                            ShowWindow(ov, SW_HIDE);
                        }
                    }
                }
                if edge_enabled {
                    let flip_dir = TRAY_STATE.with(|cell| {
                        let mut b = cell.borrow_mut();
                        let st = b.as_mut().unwrap();
                        if st.edge_cooldown > 0 {
                            st.edge_cooldown -= 1;
                            0
                        } else {
                            let mut pt = POINT { x: 0, y: 0 };
                            GetCursorPos(&mut pt);
                            let sw = GetSystemMetrics(SM_CXSCREEN);
                            if pt.x <= 1 {
                                st.edge_cooldown = 6;
                                -1
                            } else if pt.x >= sw - 2 {
                                st.edge_cooldown = 6;
                                1
                            } else {
                                0
                            }
                        }
                    });
                    if flip_dir != 0 {
                        flip_workspace(flip_dir);
                    }
                }
            } else if wp == TIMER_TRIM {
                let awake = TRAY_STATE.with(|c| {
                    c.borrow()
                        .as_ref()
                        .map(|s| s.awake_enabled)
                        .unwrap_or(false)
                });
                if awake {
                    let inp = INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_F15,
                                wScan: 0,
                                dwFlags: KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    };
                    SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32);
                }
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
        let _ = OmniConfig::tools_exe_path("omnishell-panic");
        let _ = cfg.features.panic_widget;
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls_tray = to_wide("OmniTrayCls");
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_tray.as_ptr(),
        });
        let cls_ov = to_wide("OmniTitleOvCls");
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(overlay_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_ov.as_ptr(),
        });
        let cls_sh = to_wide("OmniShelfCls");
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(shelf_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_sh.as_ptr(),
        });

        let hwnd = CreateWindowExW(
            0,
            cls_tray.as_ptr(),
            cls_tray.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        let ov = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            cls_ov.as_ptr(),
            cls_ov.as_ptr(),
            WS_POPUP,
            0,
            0,
            dpi_scale(hwnd, 180),
            dpi_scale(hwnd, 22),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        let sh = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            cls_sh.as_ptr(),
            cls_sh.as_ptr(),
            WS_POPUP,
            dpi_scale(hwnd, 16),
            dpi_scale(hwnd, 4),
            dpi_scale(hwnd, 140),
            dpi_scale(hwnd, 84),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        let mut st = TrayState::new(cfg.clone());
        st.overlay_hwnd = ov as isize;
        st.shelf_hwnd = sh as isize;
        TRAY_STATE.with(|cell| {
            *cell.borrow_mut() = Some(st);
        });

        RegisterHotKey(hwnd, HK_PANIC, MOD_CONTROL | MOD_ALT, 0x50);
        RegisterHotKey(hwnd, HK_PIN, MOD_CONTROL | MOD_ALT, 0x54);
        RegisterHotKey(hwnd, HK_ROLL, MOD_CONTROL | MOD_ALT, 0x52);
        RegisterHotKey(hwnd, HK_SEARCH, MOD_ALT | MOD_NOREPEAT, 0x20);
        RegisterHotKey(hwnd, HK_TASKMGR, MOD_CONTROL | MOD_ALT, 0x4D);
        RegisterHotKey(hwnd, HK_FILES, MOD_CONTROL | MOD_ALT, 0x45);
        RegisterHotKey(hwnd, HK_WINMGR, MOD_CONTROL | MOD_ALT, 0x57);
        RegisterHotKey(hwnd, HK_RADIAL, MOD_CONTROL | MOD_NOREPEAT, 0x20);

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        let tip = to_wide("OmniShell Tray & DWM Madotate Overlay");
        for (i, &c) in tip.iter().take(127).enumerate() {
            nid.szTip[i] = c;
        }
        Shell_NotifyIconW(NIM_ADD, &mut nid);

        sync_panic_widget(&cfg);

        SetTimer(hwnd, TIMER_TRACK, 160, None);
        SetTimer(hwnd, TIMER_TRIM, 30_000, None);
        empty_working_set();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for id in [
            HK_PANIC, HK_PIN, HK_ROLL, HK_SEARCH, HK_TASKMGR, HK_FILES, HK_WINMGR, HK_RADIAL,
        ] {
            UnregisterHotKey(hwnd, id);
        }
        Shell_NotifyIconW(NIM_DELETE, &mut nid);
    }
}
