#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apps;
mod query;
mod search_client;

use apps::{load_cached_apps, scan_start_menu_apps};
use omnishell_core::color_temp::build_gamma_ramp;
use omnishell_core::config::OmniConfig;
use omnishell_core::panic::{is_test_mode, spawn_hub, trigger_panic_action};
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, draw_icon_glyph, empty_working_set, get_theme, init_win32_app,
    rgb, to_wide, IconKind,
};
use query::{
    build_unified_results, AppEntry, LaunchTarget, LauncherItem, QuickActionKind, ResultKind,
};
use search_client::{
    ensure_search_service_background, fallback_walk_search, query_pipe, CachedSnapshot,
};
use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::os::windows::process::CommandExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use windows_sys::Win32::Foundation::{
    GlobalFree, BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ReleaseDC, RoundRect, SelectObject,
    SetBkColor, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::UI::ColorSystem::SetDeviceGammaRamp;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows_sys::Win32::UI::Controls::EM_SETSEL;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EnumWindows, FindWindowW, GetClientRect, GetCursorPos, GetMessageW, GetParent,
    GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, LoadCursorW, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, ES_AUTOHSCROLL, GWLP_WNDPROC, HWND_TOPMOST,
    IDC_ARROW, MSG, SWP_NOACTIVATE, SW_MINIMIZE, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_APP,
    WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_PAINT,
    WNDCLASSW, WNDPROC, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const LAUNCHER_CLASS: &str = "OmniLauncherCls";
const WM_APP_FILES_READY: u32 = WM_APP + 1;
const WM_APP_APPS_READY: u32 = WM_APP + 2;
const WM_APP_ACTIVATE: u32 = WM_APP + 3;
const MAX_RESULTS: usize = 8;
const CF_UNICODETEXT_ID: u32 = 13;

struct PendingFiles {
    gen_id: u64,
    hits: Vec<(bool, String)>,
}

struct LauncherState {
    cfg: OmniConfig,
    edit_hwnd: isize,
    orig_edit_proc: usize,
    edit_bg_brush: isize,
    edit_font: isize,
    query: String,
    apps: Vec<AppEntry>,
    file_hits: Vec<(bool, String)>,
    items: Vec<LauncherItem>,
    selected: usize,
    ever_active: bool,
    suppress_dismiss: bool,
    gen_counter: Arc<AtomicU64>,
    search_tx: Sender<(u64, String)>,
    pending_files: Arc<Mutex<Option<PendingFiles>>>,
    pending_apps: Arc<Mutex<Option<Vec<AppEntry>>>>,
    stop: Arc<AtomicBool>,
}

thread_local! {
    static STATE: RefCell<Option<LauncherState>> = const { RefCell::new(None) };
}

fn copy_to_clipboard(text: &str) {
    let wide = to_wide(text);
    let byte_len = wide.len() * size_of::<u16>();
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if !hmem.is_null() {
            let dst = GlobalLock(hmem) as *mut u16;
            if !dst.is_null() {
                ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                GlobalUnlock(hmem);
                if SetClipboardData(CF_UNICODETEXT_ID, hmem).is_null() {
                    GlobalFree(hmem);
                }
            } else {
                GlobalFree(hmem);
            }
        }
        CloseClipboard();
    }
}

fn minimize_visible_windows(self_hwnd: isize) {
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        if hwnd as isize == lp || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        if GetWindowTextLengthW(hwnd) > 0 {
            ShowWindow(hwnd, SW_MINIMIZE);
        }
        1
    }
    unsafe {
        EnumWindows(Some(cb), self_hwnd);
    }
}

fn toggle_night_light(cfg: &mut OmniConfig) {
    let next_kelvin = if cfg.kelvin <= 4500 { 6500 } else { 3400 };
    cfg.kelvin = next_kelvin;
    let mut ramp = build_gamma_ramp(next_kelvin, cfg.brightness_pct, cfg.invert_colors);
    unsafe {
        let hdc = GetDC(ptr::null_mut());
        if !hdc.is_null() {
            SetDeviceGammaRamp(hdc, ramp.as_mut_ptr() as *mut _);
            ReleaseDC(ptr::null_mut(), hdc);
        }
    }
    let _ = cfg.save();
}

fn toggle_keep_awake(cfg: &mut OmniConfig) {
    cfg.keep_awake = !cfg.keep_awake;
    let flags = if cfg.keep_awake {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe {
        SetThreadExecutionState(flags);
    }
    let _ = cfg.save();
}

fn execute_item(hwnd: HWND, cfg: &mut OmniConfig, item: &LauncherItem, reveal_folder: bool) {
    match &item.target {
        LaunchTarget::CopyText(val) => {
            copy_to_clipboard(val);
        }
        LaunchTarget::OmniTool(exe) => {
            let path = OmniConfig::tools_exe_path(exe);
            if path.exists() {
                let _ = std::process::Command::new(path).spawn();
            } else {
                let _ = std::process::Command::new(exe).spawn();
            }
        }
        LaunchTarget::QuickAction(kind) => match kind {
            QuickActionKind::Panic => {
                let _ = trigger_panic_action(cfg, hwnd as isize);
            }
            QuickActionKind::NightLight => toggle_night_light(cfg),
            QuickActionKind::KeepAwake => toggle_keep_awake(cfg),
            QuickActionKind::MinimizeAll => minimize_visible_windows(hwnd as isize),
            QuickActionKind::OpenHub => spawn_hub(),
        },
        LaunchTarget::ShellTarget { target, args } => {
            let verb = to_wide("open");
            let file = to_wide(target);
            let params = to_wide(args);
            unsafe {
                ShellExecuteW(
                    ptr::null_mut(),
                    verb.as_ptr(),
                    file.as_ptr(),
                    if args.is_empty() {
                        ptr::null()
                    } else {
                        params.as_ptr()
                    },
                    ptr::null(),
                    SW_SHOW,
                );
            }
        }
        LaunchTarget::FilePath(path) => {
            if reveal_folder {
                let _ = std::process::Command::new("explorer.exe")
                    .raw_arg(format!("/select,\"{path}\""))
                    .spawn();
            } else {
                let verb = to_wide("open");
                let file = to_wide(path);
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
        }
    }
}

unsafe fn activate_selected(hwnd: HWND, reveal_folder: bool) {
    let payload = STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let st = borrow.as_mut()?;
        st.suppress_dismiss = true;
        let item = st.items.get(st.selected)?.clone();
        Some((st.cfg.clone(), item))
    });
    if let Some((mut cfg, item)) = payload {
        execute_item(hwnd, &mut cfg, &item, reveal_folder);
        DestroyWindow(hwnd);
    }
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
            let parent = GetParent(hwnd);
            DestroyWindow(parent);
            return 0;
        }
        if vk == VK_DOWN || vk == VK_TAB {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if !st.items.is_empty() {
                        st.selected = (st.selected + 1) % st.items.len();
                    }
                }
            });
            InvalidateRect(GetParent(hwnd), ptr::null(), 0);
            return 0;
        }
        if vk == VK_UP {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if !st.items.is_empty() {
                        st.selected = if st.selected == 0 {
                            st.items.len() - 1
                        } else {
                            st.selected - 1
                        };
                    }
                }
            });
            InvalidateRect(GetParent(hwnd), ptr::null(), 0);
            return 0;
        }
        if vk == VK_RETURN {
            let reveal = GetKeyState(VK_CONTROL as i32) < 0;
            let parent = GetParent(hwnd);
            activate_selected(parent, reveal);
            return 0;
        }
    }
    let orig: WNDPROC = STATE.with(|c| {
        std::mem::transmute(c.borrow().as_ref().map_or(0, |s| s.orig_edit_proc))
    });
    CallWindowProcW(orig, hwnd, msg, wp, lp)
}

unsafe fn paint_launcher(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp as _);

    STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(st) = borrow.as_ref() else {
            return;
        };
        let pal = get_theme(&st.cfg.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);

        let bg = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &rc, bg);
        DeleteObject(bg as _);

        // Outer floating card border
        let border_pen = CreatePen(PS_SOLID, s(1).max(1), pal.border);
        let card_brush = CreateSolidBrush(pal.bg);
        let op = SelectObject(mem_dc, border_pen as _);
        let ob = SelectObject(mem_dc, card_brush as _);
        RoundRect(mem_dc, 0, 0, w, h, s(14), s(14));
        SelectObject(mem_dc, op);
        SelectObject(mem_dc, ob);
        DeleteObject(border_pen as _);
        DeleteObject(card_brush as _);

        // Search input card
        let input_rc = RECT {
            left: s(14),
            top: s(14),
            right: w - s(14),
            bottom: s(56),
        };
        let in_b = CreateSolidBrush(pal.panel);
        let in_p = CreatePen(PS_SOLID, s(1).max(1), pal.accent);
        let ob2 = SelectObject(mem_dc, in_b as _);
        let op2 = SelectObject(mem_dc, in_p as _);
        RoundRect(
            mem_dc,
            input_rc.left,
            input_rc.top,
            input_rc.right,
            input_rc.bottom,
            s(10),
            s(10),
        );
        SelectObject(mem_dc, ob2);
        SelectObject(mem_dc, op2);
        DeleteObject(in_b as _);
        DeleteObject(in_p as _);

        let icon_rc = RECT {
            left: s(22),
            top: s(21),
            right: s(46),
            bottom: s(49),
        };
        draw_icon_glyph(mem_dc, icon_rc, IconKind::Search, pal.accent2);

        SetBkMode(mem_dc, TRANSPARENT as i32);
        let face = to_wide("Segoe UI");
        let font_title = CreateFontW(
            -s(14),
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
        let font_sub = CreateFontW(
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
        let font_badge = CreateFontW(
            -s(10),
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

        let mut y = s(66);
        let row_h = s(42);

        if st.items.is_empty() {
            let of = SelectObject(mem_dc, font_sub as _);
            SetTextColor(mem_dc, pal.muted);
            let mut mrc = RECT {
                left: s(20),
                top: y + s(10),
                right: w - s(20),
                bottom: y + s(34),
            };
            let msg_w = to_wide("No matching apps, tools, or files.");
            DrawTextW(
                mem_dc,
                msg_w.as_ptr(),
                (msg_w.len() - 1) as i32,
                &mut mrc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(mem_dc, of);
        } else {
            for (i, item) in st.items.iter().take(MAX_RESULTS).enumerate() {
                let row_rc = RECT {
                    left: s(14),
                    top: y,
                    right: w - s(14),
                    bottom: y + row_h - s(4),
                };
                let selected = i == st.selected;
                if selected {
                    let rb = CreateSolidBrush(pal.hover);
                    let rp = CreatePen(PS_SOLID, 1, pal.accent);
                    let obr = SelectObject(mem_dc, rb as _);
                    let opr = SelectObject(mem_dc, rp as _);
                    RoundRect(
                        mem_dc,
                        row_rc.left,
                        row_rc.top,
                        row_rc.right,
                        row_rc.bottom,
                        s(8),
                        s(8),
                    );
                    SelectObject(mem_dc, obr);
                    SelectObject(mem_dc, opr);
                    DeleteObject(rb as _);
                    DeleteObject(rp as _);

                    // Left selection accent pill
                    let ab = CreateSolidBrush(pal.accent);
                    let ap = CreatePen(PS_SOLID, 1, pal.accent);
                    let oba = SelectObject(mem_dc, ab as _);
                    let opa = SelectObject(mem_dc, ap as _);
                    RoundRect(
                        mem_dc,
                        row_rc.left + s(3),
                        row_rc.top + s(6),
                        row_rc.left + s(6),
                        row_rc.bottom - s(6),
                        s(2),
                        s(2),
                    );
                    SelectObject(mem_dc, oba);
                    SelectObject(mem_dc, opa);
                    DeleteObject(ab as _);
                    DeleteObject(ap as _);
                }

                let (icon_kind, accent_col) = match item.kind {
                    ResultKind::Calc => (IconKind::Play, pal.ok),
                    ResultKind::Tool => (IconKind::Settings, pal.accent2),
                    ResultKind::Action => (IconKind::Panic, pal.accent),
                    ResultKind::App => (IconKind::Play, pal.accent2),
                    ResultKind::Folder => (IconKind::Folder, pal.accent2),
                    ResultKind::File => (IconKind::File, pal.muted),
                };
                let ic_rc = RECT {
                    left: row_rc.left + s(12),
                    top: row_rc.top + s(7),
                    right: row_rc.left + s(34),
                    bottom: row_rc.bottom - s(7),
                };
                draw_icon_glyph(mem_dc, ic_rc, icon_kind, accent_col);

                // Category badge on the right
                let badge_w = s(58);
                let mut badge_rc = RECT {
                    left: row_rc.right - badge_w - s(10),
                    top: row_rc.top + s(8),
                    right: row_rc.right - s(10),
                    bottom: row_rc.bottom - s(8),
                };
                let badge_bg = CreateSolidBrush(pal.panel);
                let badge_pen = CreatePen(PS_SOLID, 1, pal.border);
                let obb = SelectObject(mem_dc, badge_bg as _);
                let opb = SelectObject(mem_dc, badge_pen as _);
                RoundRect(
                    mem_dc,
                    badge_rc.left,
                    badge_rc.top,
                    badge_rc.right,
                    badge_rc.bottom,
                    s(6),
                    s(6),
                );
                SelectObject(mem_dc, obb);
                SelectObject(mem_dc, opb);
                DeleteObject(badge_bg as _);
                DeleteObject(badge_pen as _);

                let obf = SelectObject(mem_dc, font_badge as _);
                SetTextColor(mem_dc, accent_col);
                let bw = to_wide(item.badge);
                DrawTextW(
                    mem_dc,
                    bw.as_ptr(),
                    (bw.len() - 1) as i32,
                    &mut badge_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(mem_dc, obf);

                // Title + subtitle
                let text_right = badge_rc.left - s(10);
                let otf = SelectObject(mem_dc, font_title as _);
                SetTextColor(
                    mem_dc,
                    if item.kind == ResultKind::Calc {
                        pal.ok
                    } else {
                        pal.text
                    },
                );
                let mut trc = RECT {
                    left: ic_rc.right + s(10),
                    top: row_rc.top + s(2),
                    right: text_right,
                    bottom: row_rc.top + s(21),
                };
                let tw = to_wide(&item.title);
                DrawTextW(
                    mem_dc,
                    tw.as_ptr(),
                    (tw.len() - 1) as i32,
                    &mut trc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(mem_dc, otf);

                let osf = SelectObject(mem_dc, font_sub as _);
                SetTextColor(mem_dc, pal.muted);
                let mut src = RECT {
                    left: ic_rc.right + s(10),
                    top: row_rc.top + s(20),
                    right: text_right,
                    bottom: row_rc.bottom - s(2),
                };
                let sw = to_wide(&item.subtitle);
                DrawTextW(
                    mem_dc,
                    sw.as_ptr(),
                    (sw.len() - 1) as i32,
                    &mut src,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(mem_dc, osf);

                y += row_h;
            }
        }

        // Footer hints
        let off = SelectObject(mem_dc, font_sub as _);
        SetTextColor(mem_dc, pal.muted);
        let mut frc = RECT {
            left: s(18),
            top: h - s(26),
            right: w - s(18),
            bottom: h - s(6),
        };
        let footer =
            to_wide("Alt+Space Launcher  |  Enter: Open / Copy  |  Ctrl+Enter: Folder  |  Esc: Close");
        DrawTextW(
            mem_dc,
            footer.as_ptr(),
            (footer.len() - 1) as i32,
            &mut frc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(mem_dc, off);

        DeleteObject(font_title as _);
        DeleteObject(font_sub as _);
        DeleteObject(font_badge as _);
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp as _);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn launcher_proc(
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
                s(52),
                s(21),
                s(572),
                s(28),
                hwnd,
                1 as _,
                hinst,
                ptr::null(),
            );
            let face = to_wide("Segoe UI");
            let hf = CreateFontW(
                -s(18),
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
            SendMessageW(ed, 0x0030, hf as WPARAM, 1); // WM_SETFONT
            let prev = SetWindowLongPtrW(ed, GWLP_WNDPROC, edit_sub_proc as *const () as isize);
            STATE.with(|cell| {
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
            STATE.with(|cell| {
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
        WM_ACTIVATE => {
            let state_flag = (wp & 0xFFFF) as u32;
            if state_flag == WA_INACTIVE {
                let should_close = STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .is_some_and(|st| st.ever_active && !st.suppress_dismiss)
                });
                if should_close {
                    DestroyWindow(hwnd);
                }
            } else {
                let ed = STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.ever_active = true;
                        st.edit_hwnd
                    } else {
                        0
                    }
                }) as HWND;
                if !ed.is_null() {
                    SetFocus(ed);
                }
            }
            0
        }
        WM_APP_ACTIVATE => {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            let ed = STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.ever_active = true;
                    st.edit_hwnd
                } else {
                    0
                }
            }) as HWND;
            if !ed.is_null() {
                SetFocus(ed);
                SendMessageW(ed, EM_SETSEL, 0, -1);
            }
            0
        }
        WM_COMMAND => {
            if (wp >> 16) == 0x0300 {
                // EN_CHANGE
                let ed = STATE.with(|c| c.borrow().as_ref().map_or(0, |s| s.edit_hwnd)) as HWND;
                let len = GetWindowTextLengthW(ed);
                let mut buf = vec![0u16; (len + 1) as usize];
                let n = GetWindowTextW(ed, buf.as_mut_ptr(), len + 1);
                let txt = String::from_utf16_lossy(&buf[..n as usize]);

                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.ever_active = true;
                        st.query = txt.clone();
                        st.selected = 0;
                        let gen_id = st.gen_counter.fetch_add(1, Ordering::Relaxed) + 1;
                        if txt.trim().is_empty() {
                            st.file_hits.clear();
                        } else {
                            let _ = st.search_tx.send((gen_id, txt));
                        }
                        st.items = build_unified_results(
                            &st.query,
                            &st.cfg,
                            &st.apps,
                            &st.file_hits,
                            MAX_RESULTS,
                        );
                    }
                });
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_FILES_READY => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let cur_gen = st.gen_counter.load(Ordering::Relaxed);
                    if let Some(res) = st.pending_files.lock().ok().and_then(|mut g| g.take()) {
                        if res.gen_id == cur_gen {
                            st.file_hits = res.hits;
                            st.items = build_unified_results(
                                &st.query,
                                &st.cfg,
                                &st.apps,
                                &st.file_hits,
                                MAX_RESULTS,
                            );
                            if st.selected >= st.items.len() {
                                st.selected = 0;
                            }
                        }
                    }
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_APP_APPS_READY => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if let Some(apps) = st.pending_apps.lock().ok().and_then(|mut g| g.take()) {
                        st.apps = apps;
                        st.items = build_unified_results(
                            &st.query,
                            &st.cfg,
                            &st.apps,
                            &st.file_hits,
                            MAX_RESULTS,
                        );
                    }
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            let y = ((lp >> 16) as i16) as i32;
            let s = |px: i32| dpi_scale(hwnd, px);
            let start_y = s(66);
            let row_h = s(42);
            let clicked = STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let st = borrow.as_mut()?;
                st.ever_active = true;
                if y >= start_y {
                    let idx = ((y - start_y) / row_h) as usize;
                    if idx < st.items.len() {
                        st.selected = idx;
                        return Some(true);
                    }
                }
                None
            });
            if clicked.is_some() {
                let reveal = GetKeyState(VK_CONTROL as i32) < 0;
                activate_selected(hwnd, reveal);
            }
            0
        }
        WM_PAINT => {
            paint_launcher(hwnd);
            0
        }
        WM_DESTROY => {
            STATE.with(|cell| {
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

fn main() {
    init_win32_app();
    if is_test_mode() {
        let _ = query::try_eval_calc("2+2");
        return;
    }

    unsafe {
        let cls_w = to_wide(LAUNCHER_CLASS);
        let existing = FindWindowW(cls_w.as_ptr(), ptr::null());
        if !existing.is_null() {
            ShowWindow(existing, SW_SHOW);
            SetForegroundWindow(existing);
            PostMessageW(existing, WM_APP_ACTIVATE, 0, 0);
            return;
        }

        let cfg = OmniConfig::load();
        let pal = get_theme(&cfg.theme_id);
        let edit_bg = CreateSolidBrush(pal.panel) as isize;
        let cached_apps = load_cached_apps();
        let init_items = build_unified_results("", &cfg, &cached_apps, &[], MAX_RESULTS);

        let stop = Arc::new(AtomicBool::new(false));
        let gen_counter = Arc::new(AtomicU64::new(0));
        let pending_files: Arc<Mutex<Option<PendingFiles>>> = Arc::new(Mutex::new(None));
        let pending_apps: Arc<Mutex<Option<Vec<AppEntry>>>> = Arc::new(Mutex::new(None));
        let (search_tx, search_rx) = mpsc::channel::<(u64, String)>();

        let hinst = GetModuleHandleW(ptr::null());
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(launcher_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls_w.as_ptr(),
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

        STATE.with(|cell| {
            *cell.borrow_mut() = Some(LauncherState {
                cfg: cfg.clone(),
                edit_hwnd: 0,
                orig_edit_proc: 0,
                edit_bg_brush: edit_bg,
                edit_font: 0,
                query: String::new(),
                apps: cached_apps,
                file_hits: Vec::new(),
                items: init_items,
                selected: 0,
                ever_active: false,
                suppress_dismiss: false,
                gen_counter: gen_counter.clone(),
                search_tx,
                pending_files: pending_files.clone(),
                pending_apps: pending_apps.clone(),
                stop: stop.clone(),
            });
        });

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls_w.as_ptr(),
            to_wide("OmniShell Launcher").as_ptr(),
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

        let w = dpi_scale(hwnd, 652);
        let h = dpi_scale(hwnd, 436);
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
        let ed_pos = STATE.with(|c| c.borrow().as_ref().map_or(0, |s| s.edit_hwnd)) as HWND;
        if !ed_pos.is_null() {
            let s = |px: i32| dpi_scale(hwnd, px);
            MoveWindow(ed_pos, s(52), s(21), s(572), s(28), 0);
        }

        let corner_pref: u32 = 2; // DWMWCP_ROUND on Win11
        let _ = DwmSetWindowAttribute(
            hwnd,
            33,
            &corner_pref as *const u32 as *const _,
            size_of::<u32>() as u32,
        );

        let hwnd_raw = hwnd as isize;

        // Background thread 1: refresh Start Menu .lnk catalog
        let pa = pending_apps.clone();
        thread::spawn(move || {
            let fresh = scan_start_menu_apps();
            if let Ok(mut g) = pa.lock() {
                *g = Some(fresh);
            }
            PostMessageW(hwnd_raw as HWND, WM_APP_APPS_READY, 0, 0);
        });

        // Background thread 2: query \\.\pipe\omnishell-search or cached snapshots / async walk fallback
        let excludes = cfg.search_excludes.clone();
        let pf = pending_files.clone();
        let gc = gen_counter.clone();
        let stp = stop.clone();
        thread::spawn(move || {
            ensure_search_service_background();
            let snapshots = CachedSnapshot::load_all();
            while let Ok((mut gen_id, mut q)) = search_rx.recv() {
                while let Ok((next_id, next_q)) = search_rx.try_recv() {
                    gen_id = next_id;
                    q = next_q;
                }
                if gen_id != gc.load(Ordering::Relaxed) || stp.load(Ordering::Relaxed) {
                    continue;
                }
                let hits = if let Some(pipe_hits) = query_pipe(&q, 10) {
                    pipe_hits
                } else if !snapshots.is_empty() {
                    let mut snap_hits = Vec::new();
                    for snap in &snapshots {
                        snap_hits.extend(snap.search(&q, &excludes, 8));
                    }
                    snap_hits.truncate(8);
                    snap_hits
                } else {
                    fallback_walk_search(&q, &excludes, 8, gen_id, &gc, &stp)
                };
                if gen_id == gc.load(Ordering::Relaxed) {
                    if let Ok(mut g) = pf.lock() {
                        *g = Some(PendingFiles { gen_id, hits });
                    }
                    PostMessageW(hwnd_raw as HWND, WM_APP_FILES_READY, 0, 0);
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
        let ed = STATE.with(|c| c.borrow().as_ref().map_or(0, |s| s.edit_hwnd)) as HWND;
        if !ed.is_null() {
            SetFocus(ed);
            SendMessageW(ed, EM_SETSEL, 0, -1);
        }
        empty_working_set();

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
