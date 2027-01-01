#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use omnishell_core::color_temp::build_gamma_ramp;
use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_glyph, draw_toggle_pill, empty_working_set, get_theme,
    init_win32_app, to_wide, IconKind, ThemePalette,
};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, InvalidateRect,
    ReleaseDC, RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HDC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, LoadCursorW,
    PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, CW_USEDEFAULT, IDC_ARROW,
    IDC_HAND, MSG, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_LBUTTONUP,
    WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const TIMER_TICK: usize = 1;
const TIMER_TRIM: usize = 2;

const KELVIN_MIN: u32 = 1900;
const KELVIN_MAX: u32 = 6500;
const BRIGHT_MIN: u8 = 20;
const BRIGHT_MAX: u8 = 100;

const KELVIN_PRESETS: &[(u32, &str)] = &[
    (2700, "2700K"),
    (3400, "3400K"),
    (4500, "4500K"),
    (6500, "6500K"),
];

const TIMER_PRESETS: &[(u64, &str)] = &[
    (0, "Always"),
    (1800, "30m"),
    (3600, "1h"),
    (7200, "2h"),
    (14400, "4h"),
];

#[derive(Clone, Copy)]
enum Hit {
    KelvinBar,
    BrightBar,
    KelvinPreset(u32),
    ToggleInvert,
    ResetDisplay,
    ToggleAwake,
    ToggleBlockDisplay,
    ToggleBlockSleep,
    TogglePulseF15,
    TimerPreset(u64),
}

struct HitItem {
    rect: RECT,
    hit: Hit,
}

struct DisplayState {
    cfg: OmniConfig,
    pulse_f15: bool,
    awake_duration_sec: u64,
    awake_until: Option<Instant>,
    last_pulse: Instant,
    dragging: u8, // 0=none, 1=kelvin, 2=brightness
    kelvin_bar: RECT,
    bright_bar: RECT,
    hits: Vec<HitItem>,
    status: String,
    gamma_ok: bool,
}

thread_local! {
    static STATE: RefCell<Option<DisplayState>> = const { RefCell::new(None) };
}

fn format_remaining(rem_sec: u64) -> String {
    let h = rem_sec / 3600;
    let m = (rem_sec % 3600) / 60;
    let s = rem_sec % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn kelvin_from_ratio(t: f32) -> u32 {
    let clamped = t.clamp(0.0, 1.0);
    let raw = KELVIN_MIN as f32 + clamped * (KELVIN_MAX - KELVIN_MIN) as f32;
    ((raw / 50.0).round() as u32 * 50).clamp(KELVIN_MIN, KELVIN_MAX)
}

fn brightness_from_ratio(t: f32) -> u8 {
    let clamped = t.clamp(0.0, 1.0);
    (BRIGHT_MIN as f32 + clamped * (BRIGHT_MAX - BRIGHT_MIN) as f32)
        .round()
        .clamp(BRIGHT_MIN as f32, BRIGHT_MAX as f32) as u8
}

#[cfg(windows)]
fn apply_gamma(kelvin: u32, brightness_pct: u8, invert: bool) -> bool {
    use windows_sys::Win32::UI::ColorSystem::SetDeviceGammaRamp;
    let mut ramp = build_gamma_ramp(kelvin, brightness_pct, invert);
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return false;
        }
        let ok = SetDeviceGammaRamp(hdc, ramp.as_mut_ptr() as *mut _);
        ReleaseDC(std::ptr::null_mut(), hdc);
        ok != 0
    }
}

#[cfg(windows)]
fn apply_keep_awake(hwnd: HWND, enabled: bool, block_display: bool, block_sleep: bool) {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };
    use windows_sys::Win32::System::Shutdown::{
        ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy,
    };
    unsafe {
        if !enabled {
            SetThreadExecutionState(ES_CONTINUOUS);
            if !hwnd.is_null() {
                ShutdownBlockReasonDestroy(hwnd);
            }
            return;
        }
        let mut flags = ES_CONTINUOUS;
        if block_sleep {
            flags |= ES_SYSTEM_REQUIRED;
        }
        if block_display {
            flags |= ES_DISPLAY_REQUIRED;
        }
        SetThreadExecutionState(flags);
        if !hwnd.is_null() {
            let reason = to_wide("OmniShell Caffeine keep-awake is active");
            ShutdownBlockReasonCreate(hwnd, reason.as_ptr());
        }
    }
}

#[cfg(windows)]
fn pulse_f15_key() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_F15,
    };
    let input = INPUT {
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
    unsafe {
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

unsafe fn make_font(hwnd: HWND, px: i32, bold: bool) -> *mut core::ffi::c_void {
    let face = to_wide("Segoe UI");
    CreateFontW(
        -dpi_scale(hwnd, px),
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

unsafe fn draw_text(hdc: HDC, mut rc: RECT, text: &str, color: u32, flags: u32) {
    SetTextColor(hdc, color);
    let w = to_wide(text);
    DrawTextW(hdc, w.as_ptr(), (w.len() - 1) as i32, &mut rc, flags | DT_NOPREFIX);
}

unsafe fn draw_button(
    hdc: HDC,
    hwnd: HWND,
    rc: RECT,
    label: &str,
    active: bool,
    pal: &ThemePalette,
) {
    let r = dpi_scale(hwnd, 6);
    let fill = if active { pal.accent } else { pal.panel };
    let border = if active { pal.accent2 } else { pal.border };
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let ob = SelectObject(hdc, br);
    let op = SelectObject(hdc, pen);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, r, r);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br);
    DeleteObject(pen);
    let fg = if active { 0x00FFFFFF } else { pal.text };
    draw_text(hdc, rc, label, fg, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
}

unsafe fn draw_slider(
    hdc: HDC,
    hwnd: HWND,
    rc: RECT,
    ratio: f32,
    fill_color: u32,
    pal: &ThemePalette,
) {
    let h = rc.bottom - rc.top;
    let cy = (rc.top + rc.bottom) / 2;
    let th = dpi_scale(hwnd, 8).max(6);
    let track = RECT {
        left: rc.left,
        top: cy - th / 2,
        right: rc.right,
        bottom: cy + th / 2,
    };
    let br_bg = CreateSolidBrush(pal.border);
    let pen_bg = CreatePen(PS_SOLID, 1, pal.border);
    let ob = SelectObject(hdc, br_bg);
    let op = SelectObject(hdc, pen_bg);
    RoundRect(hdc, track.left, track.top, track.right, track.bottom, th, th);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br_bg);
    DeleteObject(pen_bg);

    let frac = ratio.clamp(0.0, 1.0);
    let fill_w = ((rc.right - rc.left) as f32 * frac).round() as i32;
    let knob_x = (rc.left + fill_w).clamp(rc.left + h / 3, rc.right - h / 3);
    if fill_w > 2 {
        let br_f = CreateSolidBrush(fill_color);
        let pen_f = CreatePen(PS_SOLID, 1, fill_color);
        let ob2 = SelectObject(hdc, br_f);
        let op2 = SelectObject(hdc, pen_f);
        RoundRect(hdc, track.left, track.top, (track.left + fill_w).min(track.right), track.bottom, th, th);
        SelectObject(hdc, ob2);
        SelectObject(hdc, op2);
        DeleteObject(br_f);
        DeleteObject(pen_f);
    }

    let kr = dpi_scale(hwnd, 9).max(7);
    let br_k = CreateSolidBrush(0x00FFFFFF);
    let pen_k = CreatePen(PS_SOLID, dpi_scale(hwnd, 2).max(1), fill_color);
    let ob3 = SelectObject(hdc, br_k);
    let op3 = SelectObject(hdc, pen_k);
    RoundRect(hdc, knob_x - kr, cy - kr, knob_x + kr, cy + kr, kr * 2, kr * 2);
    SelectObject(hdc, ob3);
    SelectObject(hdc, op3);
    DeleteObject(br_k);
    DeleteObject(pen_k);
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
        let mut guard = cell.borrow_mut();
        let Some(st) = guard.as_mut() else { return };
        st.hits.clear();

        let pal = get_theme(&st.cfg.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);
        let pad = s(14);

        let bg = CreateSolidBrush(pal.bg);
        FillRect(hdc, &rc, bg);
        DeleteObject(bg);
        SetBkMode(hdc, TRANSPARENT as i32);

        let f_title = make_font(hwnd, 18, true);
        let f_sub = make_font(hwnd, 12, false);
        let f_lbl = make_font(hwnd, 13, true);
        let f_btn = make_font(hwnd, 12, true);

        // Header
        let ico_rc = RECT { left: pad, top: pad, right: pad + s(28), bottom: pad + s(28) };
        draw_icon_glyph(hdc, ico_rc, IconKind::Color, pal.accent2);

        let of = SelectObject(hdc, f_title);
        draw_text(
            hdc,
            RECT { left: ico_rc.right + s(10), top: pad - s(2), right: w - pad, bottom: pad + s(24) },
            "Display & Keep-Awake",
            pal.text,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(hdc, f_sub);
        draw_text(
            hdc,
            RECT { left: ico_rc.right + s(10), top: pad + s(22), right: w - pad, bottom: pad + s(40) },
            "Kelvin night light, hardware gamma brightness, color invert & Caffeine sleep blocker",
            pal.muted,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // Card 1: Night Light & Display
        let c1_top = pad + s(50);
        let c1_bot = c1_top + s(212);
        let c1 = RECT { left: pad, top: c1_top, right: w - pad, bottom: c1_bot };
        draw_card(
            hdc,
            c1,
            "Night Light & Gamma",
            if st.gamma_ok { "Live GPU gamma ramp active" } else { "Gamma ramp unavailable on this display driver" },
            pal.accent,
            &pal,
        );

        let inner_l = c1.left + s(16);
        let inner_r = c1.right - s(16);
        SelectObject(hdc, f_lbl);
        draw_text(
            hdc,
            RECT { left: inner_l, top: c1.top + s(58), right: inner_r, bottom: c1.top + s(78) },
            &format!("Color Temperature: {} K", st.cfg.kelvin),
            pal.text,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        let k_bar = RECT { left: inner_l, top: c1.top + s(80), right: inner_r, bottom: c1.top + s(104) };
        let k_ratio = (st.cfg.kelvin.saturating_sub(KELVIN_MIN)) as f32 / (KELVIN_MAX - KELVIN_MIN) as f32;
        draw_slider(hdc, hwnd, k_bar, k_ratio, 0x004499FF, &pal);
        st.kelvin_bar = k_bar;
        st.hits.push(HitItem { rect: k_bar, hit: Hit::KelvinBar });

        // Kelvin presets
        SelectObject(hdc, f_btn);
        let gap = s(8);
        let pw = ((inner_r - inner_l) - gap * (KELVIN_PRESETS.len() as i32 - 1)) / KELVIN_PRESETS.len() as i32;
        let py = c1.top + s(108);
        for (i, &(kv, lbl)) in KELVIN_PRESETS.iter().enumerate() {
            let brc = RECT {
                left: inner_l + i as i32 * (pw + gap),
                top: py,
                right: inner_l + i as i32 * (pw + gap) + pw,
                bottom: py + s(26),
            };
            draw_button(hdc, hwnd, brc, lbl, st.cfg.kelvin == kv, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::KelvinPreset(kv) });
        }

        // Brightness slider
        SelectObject(hdc, f_lbl);
        draw_text(
            hdc,
            RECT { left: inner_l, top: c1.top + s(142), right: inner_r - s(160), bottom: c1.top + s(162) },
            &format!("Brightness: {}%", st.cfg.brightness_pct),
            pal.text,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        let b_bar = RECT { left: inner_l, top: c1.top + s(164), right: inner_r, bottom: c1.top + s(188) };
        let b_ratio = (st.cfg.brightness_pct.saturating_sub(BRIGHT_MIN)) as f32 / (BRIGHT_MAX - BRIGHT_MIN) as f32;
        draw_slider(hdc, hwnd, b_bar, b_ratio, pal.accent2, &pal);
        st.bright_bar = b_bar;
        st.hits.push(HitItem { rect: b_bar, hit: Hit::BrightBar });

        // Invert + Reset row
        SelectObject(hdc, f_btn);
        let rst_rc = RECT { left: inner_r - s(88), top: c1.top + s(14), right: inner_r, bottom: c1.top + s(40) };
        draw_button(hdc, hwnd, rst_rc, "Reset", false, &pal);
        st.hits.push(HitItem { rect: rst_rc, hit: Hit::ResetDisplay });

        let inv_lbl_rc = RECT { left: inner_r - s(185), top: c1.top + s(14), right: inner_r - s(144), bottom: c1.top + s(40) };
        draw_text(hdc, inv_lbl_rc, "Invert", pal.muted, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let inv_pill = RECT { left: inner_r - s(142), top: c1.top + s(16), right: inner_r - s(98), bottom: c1.top + s(38) };
        draw_toggle_pill(hdc, inv_pill, st.cfg.invert_colors, &pal);
        st.hits.push(HitItem { rect: inv_pill, hit: Hit::ToggleInvert });

        // Card 2: Caffeine Keep-Awake
        let c2_top = c1_bot + s(12);
        let c2_bot = c2_top + s(168);
        let c2 = RECT { left: pad, top: c2_top, right: w - pad, bottom: c2_bot };
        let awake_desc = if st.cfg.keep_awake {
            match st.awake_until {
                Some(t) => {
                    let rem = t.saturating_duration_since(Instant::now()).as_secs();
                    format!("ACTIVE — remaining {} (shutdown guard on)", format_remaining(rem))
                }
                None => "ACTIVE — keeping system & display awake indefinitely".into(),
            }
        } else {
            "Off — normal Windows power & screensaver policy".into()
        };
        draw_card(hdc, c2, "Caffeine Keep-Awake", &awake_desc, if st.cfg.keep_awake { pal.ok } else { pal.muted }, &pal);

        let main_pill = RECT { left: inner_r - s(48), top: c2.top + s(16), right: inner_r, bottom: c2.top + s(38) };
        draw_toggle_pill(hdc, main_pill, st.cfg.keep_awake, &pal);
        st.hits.push(HitItem { rect: main_pill, hit: Hit::ToggleAwake });

        // 3 sub-toggles row
        SelectObject(hdc, f_btn);
        let tw = ((inner_r - inner_l) - gap * 2) / 3;
        let ty = c2.top + s(66);
        let sub_opts = [
            ("Keep Display On", st.cfg.block_screensaver, Hit::ToggleBlockDisplay),
            ("Block Sleep", st.cfg.block_sleep, Hit::ToggleBlockSleep),
            ("F15 Legacy Pulse", st.pulse_f15, Hit::TogglePulseF15),
        ];
        for (i, &(lbl, on, hit)) in sub_opts.iter().enumerate() {
            let brc = RECT {
                left: inner_l + i as i32 * (tw + gap),
                top: ty,
                right: inner_l + i as i32 * (tw + gap) + tw,
                bottom: ty + s(30),
            };
            draw_button(hdc, hwnd, brc, lbl, on, &pal);
            st.hits.push(HitItem { rect: brc, hit });
        }

        // Countdown preset row
        SelectObject(hdc, f_sub);
        draw_text(
            hdc,
            RECT { left: inner_l, top: c2.top + s(106), right: inner_r, bottom: c2.top + s(124) },
            "Auto-off timer:",
            pal.muted,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(hdc, f_btn);
        let dpw = ((inner_r - inner_l) - gap * (TIMER_PRESETS.len() as i32 - 1)) / TIMER_PRESETS.len() as i32;
        let dpy = c2.top + s(126);
        for (i, &(sec, lbl)) in TIMER_PRESETS.iter().enumerate() {
            let brc = RECT {
                left: inner_l + i as i32 * (dpw + gap),
                top: dpy,
                right: inner_l + i as i32 * (dpw + gap) + dpw,
                bottom: dpy + s(28),
            };
            draw_button(hdc, hwnd, brc, lbl, st.awake_duration_sec == sec, &pal);
            st.hits.push(HitItem { rect: brc, hit: Hit::TimerPreset(sec) });
        }

        // Status footer
        SelectObject(hdc, f_sub);
        draw_text(
            hdc,
            RECT { left: pad, top: h - s(26), right: w - pad, bottom: h - s(6) },
            &st.status,
            pal.muted,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        SelectObject(hdc, of);
        DeleteObject(f_title);
        DeleteObject(f_sub);
        DeleteObject(f_lbl);
        DeleteObject(f_btn);
    });

    BitBlt(hdc_win, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
    SelectObject(hdc, old_bmp);
    DeleteObject(bmp);
    DeleteDC(hdc);
    EndPaint(hwnd, &ps);
}

fn pt_in_rect(rc: &RECT, pt: POINT) -> bool {
    pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom
}

fn update_slider(st: &mut DisplayState, which: u8, x: i32) {
    let rc = if which == 1 { st.kelvin_bar } else { st.bright_bar };
    let span = (rc.right - rc.left).max(1) as f32;
    let ratio = ((x - rc.left) as f32 / span).clamp(0.0, 1.0);
    if which == 1 {
        st.cfg.kelvin = kelvin_from_ratio(ratio);
        st.gamma_ok = apply_gamma(st.cfg.kelvin, st.cfg.brightness_pct, st.cfg.invert_colors);
        st.status = format!("Kelvin set to {}K", st.cfg.kelvin);
    } else {
        st.cfg.brightness_pct = brightness_from_ratio(ratio);
        st.gamma_ok = apply_gamma(st.cfg.kelvin, st.cfg.brightness_pct, st.cfg.invert_colors);
        st.status = format!("Brightness set to {}%", st.cfg.brightness_pct);
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT {
                x: (lp & 0xFFFF) as i16 as i32,
                y: ((lp >> 16) & 0xFFFF) as i16 as i32,
            };
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                let hit = st.hits.iter().find(|it| pt_in_rect(&it.rect, pt)).map(|it| it.hit);
                if let Some(h) = hit {
                    match h {
                        Hit::KelvinBar => {
                            st.dragging = 1;
                            update_slider(st, 1, pt.x);
                        }
                        Hit::BrightBar => {
                            st.dragging = 2;
                            update_slider(st, 2, pt.x);
                        }
                        Hit::KelvinPreset(k) => {
                            st.cfg.kelvin = k;
                            st.gamma_ok = apply_gamma(k, st.cfg.brightness_pct, st.cfg.invert_colors);
                            let _ = st.cfg.save();
                            st.status = format!("Preset applied: {k}K");
                        }
                        Hit::ToggleInvert => {
                            st.cfg.invert_colors = !st.cfg.invert_colors;
                            st.gamma_ok = apply_gamma(st.cfg.kelvin, st.cfg.brightness_pct, st.cfg.invert_colors);
                            let _ = st.cfg.save();
                            st.status = format!("Invert colors: {}", if st.cfg.invert_colors { "ON" } else { "OFF" });
                        }
                        Hit::ResetDisplay => {
                            st.cfg.kelvin = 6500;
                            st.cfg.brightness_pct = 100;
                            st.cfg.invert_colors = false;
                            st.gamma_ok = apply_gamma(6500, 100, false);
                            let _ = st.cfg.save();
                            st.status = "Display reset to 6500K / 100%".into();
                        }
                        Hit::ToggleAwake => {
                            st.cfg.keep_awake = !st.cfg.keep_awake;
                            st.awake_until = if st.cfg.keep_awake && st.awake_duration_sec > 0 {
                                Some(Instant::now() + Duration::from_secs(st.awake_duration_sec))
                            } else {
                                None
                            };
                            apply_keep_awake(hwnd, st.cfg.keep_awake, st.cfg.block_screensaver, st.cfg.block_sleep);
                            let _ = st.cfg.save();
                            st.status = if st.cfg.keep_awake { "Caffeine active" } else { "Caffeine stopped" }.into();
                        }
                        Hit::ToggleBlockDisplay => {
                            st.cfg.block_screensaver = !st.cfg.block_screensaver;
                            if st.cfg.keep_awake {
                                apply_keep_awake(hwnd, true, st.cfg.block_screensaver, st.cfg.block_sleep);
                            }
                            let _ = st.cfg.save();
                        }
                        Hit::ToggleBlockSleep => {
                            st.cfg.block_sleep = !st.cfg.block_sleep;
                            if st.cfg.keep_awake {
                                apply_keep_awake(hwnd, true, st.cfg.block_screensaver, st.cfg.block_sleep);
                            }
                            let _ = st.cfg.save();
                        }
                        Hit::TogglePulseF15 => {
                            st.pulse_f15 = !st.pulse_f15;
                            st.status = format!("F15 pulse: {}", if st.pulse_f15 { "ON" } else { "OFF" });
                        }
                        Hit::TimerPreset(sec) => {
                            st.awake_duration_sec = sec;
                            if st.cfg.keep_awake {
                                st.awake_until = if sec > 0 {
                                    Some(Instant::now() + Duration::from_secs(sec))
                                } else {
                                    None
                                };
                            }
                            st.status = if sec == 0 {
                                "Keep-awake timer: Always on".into()
                            } else {
                                format!("Keep-awake timer: {}", format_remaining(sec))
                            };
                        }
                    }
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as i32;
            STATE.with(|cell| {
                let mut g = cell.borrow_mut();
                let Some(st) = g.as_mut() else { return };
                if st.dragging != 0 {
                    update_slider(st, st.dragging, x);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            0
        }
        WM_LBUTTONUP => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging != 0 {
                        st.dragging = 0;
                        let _ = st.cfg.save();
                    }
                }
            });
            0
        }
        WM_TIMER => {
            if wp == TIMER_TICK {
                STATE.with(|cell| {
                    let mut g = cell.borrow_mut();
                    let Some(st) = g.as_mut() else { return };
                    if st.cfg.keep_awake {
                        if let Some(until) = st.awake_until {
                            if Instant::now() >= until {
                                st.cfg.keep_awake = false;
                                st.awake_until = None;
                                apply_keep_awake(hwnd, false, false, false);
                                let _ = st.cfg.save();
                                st.status = "Caffeine timer ended — normal power restored".into();
                            }
                        }
                        if st.pulse_f15 && st.last_pulse.elapsed() >= Duration::from_secs(55) {
                            pulse_f15_key();
                            st.last_pulse = Instant::now();
                        }
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                });
            } else if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_DESTROY => {
            apply_keep_awake(hwnd, false, false, false);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    init_win32_app();
    if is_test_mode() {
        let _ = build_gamma_ramp(4500, 90, false);
        return;
    }

    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 {
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
        match args[1].as_str() {
            "--kelvin" if args.len() >= 3 => {
                let k = args[2].parse::<u32>().unwrap_or(6500).clamp(KELVIN_MIN, KELVIN_MAX);
                let b = args.get(3).and_then(|s| s.parse::<u8>().ok()).unwrap_or(100).clamp(BRIGHT_MIN, BRIGHT_MAX);
                let ok = apply_gamma(k, b, false);
                println!("Kelvin {k}K @ {b}% -> {ok}");
                return;
            }
            "--awake" if args.len() >= 3 => {
                let on = matches!(args[2].to_lowercase().as_str(), "on" | "1" | "true");
                apply_keep_awake(std::ptr::null_mut(), on, true, true);
                println!("Keep-Awake: {on}");
                return;
            }
            _ => {}
        }
    }

    let cfg = OmniConfig::load();
    let gamma_ok = if cfg.kelvin != 6500 || cfg.brightness_pct != 100 || cfg.invert_colors {
        apply_gamma(cfg.kelvin, cfg.brightness_pct, cfg.invert_colors)
    } else {
        true
    };

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide("OmniDisplayCls");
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
        let _ = IDC_HAND;
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 600);
        let h = dpi_scale(std::ptr::null_mut(), 510);
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            to_wide("OmniShell Display & Awake").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        let initial_awake = cfg.keep_awake;
        let bd = cfg.block_screensaver;
        let bs = cfg.block_sleep;
        STATE.with(|cell| {
            *cell.borrow_mut() = Some(DisplayState {
                cfg,
                pulse_f15: false,
                awake_duration_sec: 0,
                awake_until: None,
                last_pulse: Instant::now(),
                dragging: 0,
                kelvin_bar: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                bright_bar: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                hits: Vec::new(),
                status: "Ready — drag sliders to adjust color temperature & brightness live".into(),
                gamma_ok,
            });
        });
        if initial_awake {
            apply_keep_awake(hwnd, true, bd, bs);
        }

        SetTimer(hwnd, TIMER_TICK, 1000, None);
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
    fn test_slider_math_and_timer_format() {
        assert_eq!(kelvin_from_ratio(0.0), KELVIN_MIN);
        assert_eq!(kelvin_from_ratio(1.0), KELVIN_MAX);
        assert_eq!(kelvin_from_ratio(-1.0), KELVIN_MIN);
        assert_eq!(kelvin_from_ratio(2.0), KELVIN_MAX);
        assert_eq!(brightness_from_ratio(0.0), BRIGHT_MIN);
        assert_eq!(brightness_from_ratio(1.0), BRIGHT_MAX);
        assert_eq!(format_remaining(65), "01:05");
        assert_eq!(format_remaining(3661), "01:01:01");
    }
}
