#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::config::OmniConfig;
use omnishell_ui::{empty_working_set, to_wide};
use std::collections::HashMap;
use std::sync::Mutex;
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
    KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, VK_F15, VK_VOLUME_MUTE,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, EnumWindows, FindWindowW, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsIconic, IsWindowVisible, LoadIconW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowLongW,
    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, GWL_EXSTYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, IDI_APPLICATION, LWA_ALPHA, MF_SEPARATOR, MF_STRING, MSG, SM_CXSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_HOTKEY,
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

const TIMER_TRACK: usize = 1;
const TIMER_TRIM: usize = 2;

struct ShelvedWin {
    hwnd: isize,
    title: String,
    thumb: isize,
}

static TARGET_HWND: Mutex<isize> = Mutex::new(0);
static OVERLAY_ENABLED: Mutex<bool> = Mutex::new(true);
static EDGEFLIP_ENABLED: Mutex<bool> = Mutex::new(false);
static AWAKE_ENABLED: Mutex<bool> = Mutex::new(false);
static CUR_WS: Mutex<usize> = Mutex::new(1);
static EDGE_COOLDOWN: Mutex<u32> = Mutex::new(0);
static ROLLED_MAP: Mutex<Option<HashMap<isize, i32>>> = Mutex::new(None);
static ALPHA_MAP: Mutex<Option<HashMap<isize, u8>>> = Mutex::new(None);
static WS_MAP: Mutex<Option<HashMap<isize, usize>>> = Mutex::new(None);
static SHELVED_LIST: Mutex<Option<Vec<ShelvedWin>>> = Mutex::new(None);
static OVERLAY_HWND: Mutex<isize> = Mutex::new(0);
static SHELF_HWND: Mutex<isize> = Mutex::new(0);

fn spawn_hub() {
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let in_dir = dir.join("omnishell.exe");
            let in_parent = dir.parent().map(|p| p.join("omnishell.exe"));
            let target = if in_dir.exists() {
                in_dir
            } else if let Some(p) = in_parent.filter(|p| p.exists()) {
                p
            } else {
                "omnishell.exe".into()
            };
            let _ = std::process::Command::new(target).spawn();
        }
    }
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
    let w = (rc.right - rc.left).max(120);
    let cur_h = rc.bottom - rc.top;
    let mut g = ROLLED_MAP.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(orig) = map.remove(&hwnd) {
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
        map.insert(hwnd, cur_h);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            0,
            0,
            w,
            30,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

unsafe fn cycle_glass(hwnd: isize) {
    let h = hwnd as HWND;
    let mut g = ALPHA_MAP.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    let next = match map.get(&hwnd).copied().unwrap_or(255) {
        255 => 205,
        205 => 150,
        _ => 255,
    };
    map.insert(hwnd, next);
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
    let sh = *SHELF_HWND.lock().unwrap() as HWND;
    if sh.is_null() {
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

    let mut g = SHELVED_LIST.lock().unwrap();
    let vec = g.get_or_insert_with(Vec::new);
    if !vec.iter().any(|s| s.hwnd == hwnd) {
        vec.push(ShelvedWin {
            hwnd,
            title,
            thumb: thumb_id,
        });
    }
    drop(g);
    update_shelf_window();
}

unsafe fn update_shelf_window() {
    let sh = *SHELF_HWND.lock().unwrap() as HWND;
    if sh.is_null() {
        return;
    }
    let mut g = SHELVED_LIST.lock().unwrap();
    let vec = g.get_or_insert_with(Vec::new);
    if vec.is_empty() {
        ShowWindow(sh, SW_HIDE);
        return;
    }
    let card_w = 136i32;
    let card_h = 84i32;
    let total_w = (vec.len() as i32 * card_w).min(1100);
    SetWindowPos(
        sh,
        HWND_TOPMOST,
        16,
        4,
        total_w,
        card_h,
        SWP_NOACTIVATE | SWP_SHOWWINDOW_FLAG,
    );
    ShowWindow(sh, SW_SHOW);

    for (i, item) in vec.iter().enumerate() {
        if item.thumb != 0 {
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT {
                    left: (i as i32) * card_w + 4,
                    top: 18,
                    right: ((i as i32) + 1) * card_w - 4,
                    bottom: card_h - 4,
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
    InvalidateRect(sh, std::ptr::null(), 1);
}

unsafe fn flip_workspace(delta: i32) {
    let mut cur = CUR_WS.lock().unwrap();
    let prev = *cur;
    let next = (((prev as i32 - 1 + delta).rem_euclid(4)) + 1) as usize;
    *cur = next;
    drop(cur);

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let vec = &mut *(lparam as *mut Vec<isize>);
        vec.push(hwnd as isize);
        1
    }
    let mut wins = Vec::new();
    EnumWindows(Some(enum_cb), &mut wins as *mut Vec<isize> as LPARAM);

    let ov = *OVERLAY_HWND.lock().unwrap();
    let sh = *SHELF_HWND.lock().unwrap();
    let mut g = WS_MAP.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    for h in wins {
        if h == ov || h == sh {
            continue;
        }
        let ws = *map.entry(h).or_insert(prev);
        if ws == prev {
            ShowWindow(h as HWND, SW_HIDE);
        }
    }
    for (&h, &ws) in map.iter() {
        if ws == next {
            ShowWindow(h as HWND, SW_SHOW);
        }
    }
}

unsafe fn send_mute_and_min_all(mute_audio: bool) {
    if mute_audio {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_VOLUME_MUTE,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_VOLUME_MUTE,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
    let fg = GetForegroundWindow();
    if !fg.is_null() {
        ShowWindow(fg, SW_MINIMIZE);
    }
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
                12,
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
            for (i, lbl) in ["Pin", "Roll", "3D", "Glass", "XRay"].iter().enumerate() {
                let mut cell = RECT {
                    left: (i as i32) * 36,
                    top: 0,
                    right: ((i as i32) + 1) * 36,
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
            let target = *TARGET_HWND.lock().unwrap();
            if target != 0 {
                match x / 36 {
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
                12,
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
            if let Some(vec) = SHELVED_LIST.lock().unwrap().as_ref() {
                for (i, item) in vec.iter().enumerate() {
                    let mut hdr = RECT {
                        left: (i as i32) * 136 + 4,
                        top: 2,
                        right: ((i as i32) + 1) * 136 - 4,
                        bottom: 18,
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
            SelectObject(hdc, old_f);
            DeleteObject(hf as _);
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let idx = ((lp as i16) as i32 / 136).max(0) as usize;
            let restored = {
                let mut g = SHELVED_LIST.lock().unwrap();
                let vec = g.get_or_insert_with(Vec::new);
                if idx < vec.len() {
                    Some(vec.remove(idx))
                } else {
                    None
                }
            };
            if let Some(item) = restored {
                if item.thumb != 0 {
                    let _ = DwmUnregisterThumbnail(item.thumb);
                }
                SetWindowPos(
                    item.hwnd as HWND,
                    std::ptr::null_mut(),
                    120,
                    80,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER,
                );
                ShowWindow(item.hwnd as HWND, SW_RESTORE);
                SetForegroundWindow(item.hwnd as HWND);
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
            0
        }
        WM_HOTKEY => {
            let cfg = OmniConfig::load();
            match wp as i32 {
                HK_PANIC => send_mute_and_min_all(cfg.panic_mute_audio),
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
                HK_SEARCH => spawn_tool_if_enabled(cfg.features.launcher, "omnishell-launcher"),
                HK_TASKMGR => spawn_tool_if_enabled(cfg.features.taskmgr, "omnishell-taskmgr"),
                HK_FILES => spawn_tool_if_enabled(cfg.features.files, "omnishell-files"),
                HK_WINMGR => spawn_tool_if_enabled(cfg.features.winmgr, "omnishell-winmgr"),
                _ => {}
            }
            0
        }
        WM_COMMAND => {
            let cfg = OmniConfig::load();
            match wp & 0xFFFF {
                ID_OPEN => spawn_hub(),
                ID_LAUNCHER => spawn_tool_if_enabled(cfg.features.launcher, "omnishell-launcher"),
                ID_TASKMGR => spawn_tool_if_enabled(cfg.features.taskmgr, "omnishell-taskmgr"),
                ID_FILES => spawn_tool_if_enabled(cfg.features.files, "omnishell-files"),
                ID_WINMGR => spawn_tool_if_enabled(cfg.features.winmgr, "omnishell-winmgr"),
                ID_NOTEPAD => spawn_tool_if_enabled(cfg.features.notepad, "omnishell-notepad"),
                ID_CALC => spawn_tool_if_enabled(cfg.features.calc, "omnishell-calc"),
                ID_DISPLAY => spawn_tool_if_enabled(cfg.features.display, "omnishell-display"),
                ID_CAPTURE => spawn_tool_if_enabled(cfg.features.capture, "omnishell-capture"),
                ID_AUDIO => spawn_tool_if_enabled(cfg.features.audio, "omnishell-audio"),
                ID_OVERLAY => {
                    let mut en = OVERLAY_ENABLED.lock().unwrap();
                    *en = !*en;
                    if !*en {
                        let ov = *OVERLAY_HWND.lock().unwrap() as HWND;
                        if !ov.is_null() {
                            ShowWindow(ov, SW_HIDE);
                        }
                    }
                }
                ID_EDGEFLIP => {
                    let mut ef = EDGEFLIP_ENABLED.lock().unwrap();
                    *ef = !*ef;
                }
                ID_AWAKE => {
                    let mut aw = AWAKE_ENABLED.lock().unwrap();
                    *aw = !*aw;
                    let flags = if *aw {
                        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                    } else {
                        ES_CONTINUOUS
                    };
                    SetThreadExecutionState(flags);
                }
                ID_PANIC => send_mute_and_min_all(cfg.panic_mute_audio),
                ID_EXIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if wp == TIMER_TRACK {
                let ov = *OVERLAY_HWND.lock().unwrap() as HWND;
                let sh = *SHELF_HWND.lock().unwrap() as HWND;
                if *OVERLAY_ENABLED.lock().unwrap() && !ov.is_null() {
                    let fg = GetForegroundWindow();
                    if !fg.is_null()
                        && fg != ov
                        && fg != sh
                        && fg != hwnd
                        && IsWindowVisible(fg) != 0
                        && IsIconic(fg) == 0
                    {
                        let mut rc: RECT = std::mem::zeroed();
                        if GetWindowRect(fg, &mut rc) != 0 && (rc.right - rc.left) > 380 {
                            *TARGET_HWND.lock().unwrap() = fg as isize;
                            SetWindowPos(
                                ov,
                                HWND_TOPMOST,
                                rc.right - 330,
                                rc.top + 5,
                                180,
                                22,
                                SWP_NOACTIVATE | SWP_SHOWWINDOW_FLAG,
                            );
                        } else {
                            ShowWindow(ov, SW_HIDE);
                        }
                    }
                }
                if *EDGEFLIP_ENABLED.lock().unwrap() {
                    let mut cd = EDGE_COOLDOWN.lock().unwrap();
                    if *cd > 0 {
                        *cd -= 1;
                    } else {
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        let sw = GetSystemMetrics(SM_CXSCREEN);
                        if pt.x <= 1 {
                            flip_workspace(-1);
                            *cd = 6;
                        } else if pt.x >= sw - 2 {
                            flip_workspace(1);
                            *cd = 6;
                        }
                    }
                }
            } else if wp == TIMER_TRIM {
                if *AWAKE_ENABLED.lock().unwrap() {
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
                let cfg = OmniConfig::load();
                sync_panic_widget(&cfg);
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
    let cfg = OmniConfig::load();
    if std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1") {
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
            180,
            22,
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
            16,
            4,
            140,
            84,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        *OVERLAY_HWND.lock().unwrap() = ov as isize;
        *SHELF_HWND.lock().unwrap() = sh as isize;

        RegisterHotKey(hwnd, HK_PANIC, MOD_CONTROL | MOD_ALT, 0x50);
        RegisterHotKey(hwnd, HK_PIN, MOD_CONTROL | MOD_ALT, 0x54);
        RegisterHotKey(hwnd, HK_ROLL, MOD_CONTROL | MOD_ALT, 0x52);
        RegisterHotKey(hwnd, HK_SEARCH, MOD_CONTROL | MOD_ALT, 0x20);
        RegisterHotKey(hwnd, HK_TASKMGR, MOD_CONTROL | MOD_ALT, 0x4D);
        RegisterHotKey(hwnd, HK_FILES, MOD_CONTROL | MOD_ALT, 0x45);
        RegisterHotKey(hwnd, HK_WINMGR, MOD_CONTROL | MOD_ALT, 0x57);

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
            HK_PANIC, HK_PIN, HK_ROLL, HK_SEARCH, HK_TASKMGR, HK_FILES, HK_WINMGR,
        ] {
            UnregisterHotKey(hwnd, id);
        }
        Shell_NotifyIconW(NIM_DELETE, &mut nid);
    }
}
