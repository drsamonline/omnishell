use crate::dpi::dpi_scale_for_dpi;
use crate::icons::{draw_icon_glyph, IconKind};
use crate::theme::ThemePalette;
use crate::window::to_wide;

#[cfg(windows)]
use windows_sys::Win32::Foundation::RECT;
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse, GetDeviceCaps,
    RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, HDC, LOGPIXELSX, OUT_DEFAULT_PRECIS, PS_SOLID,
    TRANSPARENT,
};

#[cfg(windows)]
fn hdc_dpi(hdc: HDC) -> u32 {
    let d = unsafe { GetDeviceCaps(hdc, LOGPIXELSX as i32) };
    if d <= 0 { 96 } else { d as u32 }
}

/// Draw a card with DPI-scaled rounded background, border, left accent stripe, bold title, and 1-line description.
#[cfg(windows)]
pub fn draw_card(
    hdc: HDC,
    rect: RECT,
    title: &str,
    desc: &str,
    accent: u32,
    palette: &ThemePalette,
) {
    unsafe {
        let dpi = hdc_dpi(hdc);
        let s = |px: i32| dpi_scale_for_dpi(px, dpi);
        let radius = if palette.id == "win98" || palette.id == "terminal" { s(4) } else { s(12) };

        let bg_brush = CreateSolidBrush(palette.card);
        let border_pen = CreatePen(PS_SOLID, 1, palette.border);
        let old_brush = SelectObject(hdc, bg_brush);
        let old_pen = SelectObject(hdc, border_pen);
        RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, radius, radius);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(bg_brush);
        DeleteObject(border_pen);

        // Left accent stripe
        let stripe_brush = CreateSolidBrush(accent);
        let stripe_pen = CreatePen(PS_SOLID, 1, accent);
        let ob = SelectObject(hdc, stripe_brush);
        let op = SelectObject(hdc, stripe_pen);
        let pad_v = s(6);
        let stripe_r = RECT {
            left: rect.left + 1,
            top: rect.top + pad_v,
            right: (rect.left + s(4)).min(rect.right - 1),
            bottom: (rect.bottom - pad_v).max(rect.top + pad_v + 1),
        };
        if stripe_r.bottom > stripe_r.top && stripe_r.right > stripe_r.left {
            RoundRect(hdc, stripe_r.left, stripe_r.top, stripe_r.right, stripe_r.bottom, s(2), s(2));
        }
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(stripe_brush);
        DeleteObject(stripe_pen);

        let old_bk = SetBkMode(hdc, TRANSPARENT as i32);
        let face = to_wide("Segoe UI");
        let pad_h = s(12);

        let title_font = CreateFontW(
            -s(15), 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
        );
        let old_font = SelectObject(hdc, title_font);
        SetTextColor(hdc, palette.text);
        let mut title_rect = RECT {
            left: rect.left + pad_h,
            top: rect.top + s(8),
            right: rect.right - pad_h,
            bottom: rect.top + s(30),
        };
        let title_w = to_wide(title);
        DrawTextW(
            hdc,
            title_w.as_ptr(),
            (title_w.len() - 1) as i32,
            &mut title_rect,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(hdc, old_font);
        DeleteObject(title_font);

        if !desc.is_empty() {
            let desc_font = CreateFontW(
                -s(12), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
            );
            let of = SelectObject(hdc, desc_font);
            SetTextColor(hdc, palette.muted);
            let mut desc_rect = RECT {
                left: rect.left + pad_h,
                top: rect.top + s(32),
                right: rect.right - pad_h,
                bottom: rect.bottom - s(8),
            };
            let desc_w = to_wide(desc);
            DrawTextW(
                hdc,
                desc_w.as_ptr(),
                (desc_w.len() - 1) as i32,
                &mut desc_rect,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(hdc, of);
            DeleteObject(desc_font);
        }

        SetBkMode(hdc, old_bk);
    }
}

/// Draw a pill-shaped ON/OFF toggle switch.
#[cfg(windows)]
pub fn draw_toggle_pill(hdc: HDC, rect: RECT, on: bool, palette: &ThemePalette) {
    unsafe {
        let dpi = hdc_dpi(hdc);
        let h = (rect.bottom - rect.top).max(dpi_scale_for_dpi(12, dpi));
        let track_color = if on { palette.ok } else { palette.border };
        let track_brush = CreateSolidBrush(track_color);
        let track_pen = CreatePen(PS_SOLID, 1, track_color);
        let ob = SelectObject(hdc, track_brush);
        let op = SelectObject(hdc, track_pen);
        RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, h, h);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(track_brush);
        DeleteObject(track_pen);

        let pad = dpi_scale_for_dpi(3, dpi).min(h / 4);
        let knob_d = (h - pad * 2).max(6);
        let knob_left = if on {
            rect.right - pad - knob_d
        } else {
            rect.left + pad
        };
        let knob_top = rect.top + pad;
        let knob_color = crate::theme::rgb(255, 255, 255);
        let knob_brush = CreateSolidBrush(knob_color);
        let knob_pen = CreatePen(PS_SOLID, 1, knob_color);
        let ob2 = SelectObject(hdc, knob_brush);
        let op2 = SelectObject(hdc, knob_pen);
        Ellipse(hdc, knob_left, knob_top, knob_left + knob_d, knob_top + knob_d);
        SelectObject(hdc, ob2);
        SelectObject(hdc, op2);
        DeleteObject(knob_brush);
        DeleteObject(knob_pen);
    }
}

/// Draw a toolbar/header icon button with hover & active states.
#[cfg(windows)]
pub fn draw_icon_btn(
    hdc: HDC,
    rect: RECT,
    kind: IconKind,
    hovered: bool,
    active: bool,
    palette: &ThemePalette,
) {
    unsafe {
        let dpi = hdc_dpi(hdc);
        let radius = if palette.id == "win98" || palette.id == "terminal" {
            dpi_scale_for_dpi(3, dpi)
        } else {
            dpi_scale_for_dpi(8, dpi)
        };
        let fill = if active {
            palette.accent
        } else if hovered {
            palette.hover
        } else {
            palette.panel
        };
        let border = if active || hovered { palette.accent2 } else { palette.border };
        let bg_brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let ob = SelectObject(hdc, bg_brush);
        let op = SelectObject(hdc, pen);
        RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, radius, radius);
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(bg_brush);
        DeleteObject(pen);

        let fg = if active { crate::theme::rgb(255, 255, 255) } else { palette.text };
        draw_icon_glyph(hdc, rect, kind, fg);
    }
}
