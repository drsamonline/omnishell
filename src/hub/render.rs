use crate::hub::pages::{
    paint_appearance_page, paint_backup_page, paint_hotkeys_page, paint_privacy_page,
    paint_system_hooks_page, paint_tools_page, PageCtx,
};
use crate::hub::state::{HitRect, HitTarget, HubPage, HubState};
use omnishell_ui::{dpi_scale, draw_card, draw_icon_glyph, draw_toggle_pill, get_theme, rgb, to_wide};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, IntersectClipRect,
    LineTo, MoveToEx, RestoreDC, RoundRect, SaveDC, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD,
    FW_NORMAL, FW_SEMIBOLD, HDC, OUT_DEFAULT_PRECIS, PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MoveWindow, ShowWindow, SW_HIDE, SW_SHOW};

fn make_font(hwnd: HWND, px: i32, weight: i32) -> isize {
    let face = to_wide("Segoe UI");
    unsafe {
        CreateFontW(
            -dpi_scale(hwnd, px),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        ) as isize
    }
}

pub unsafe fn draw_text(
    hdc: HDC,
    font: isize,
    color: u32,
    mut rc: RECT,
    text: &str,
    flags: u32,
) {
    let old = SelectObject(hdc, font as _);
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, color);
    let w = to_wide(text);
    DrawTextW(
        hdc,
        w.as_ptr(),
        (w.len() - 1) as i32,
        &mut rc,
        flags | DT_NOPREFIX,
    );
    SelectObject(hdc, old);
}

pub unsafe fn draw_button(
    hdc: HDC,
    rc: RECT,
    label: &str,
    font: isize,
    fill: u32,
    border: u32,
    text_col: u32,
    radius: i32,
) {
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);
    draw_text(
        hdc,
        font,
        text_col,
        rc,
        label,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

pub fn matches_query(q: &str, haystacks: &[&str]) -> bool {
    if q.is_empty() {
        return true;
    }
    let ql = q.to_ascii_lowercase();
    haystacks.iter().any(|h| h.to_ascii_lowercase().contains(&ql))
}

/// Position and show/hide child `EDIT` controls outside `WM_PAINT` (on `WM_SIZE`, page switch, or scroll).
pub fn layout_inputs(state: &HubState, client: RECT) {
    let hwnd = state.hwnd;
    let s = |px: i32| dpi_scale(hwnd, px);
    let sb_w = s(212);
    let content_left = sb_w + s(18);
    let content_right = (client.right - s(18)).max(content_left + s(200));
    let avail_w = content_right - content_left;
    let header_h = s(54);
    let footer_h = s(30);
    let view_top = header_h;
    let view_bottom = (client.bottom - footer_h).max(view_top + s(40));

    unsafe {
        if !state.search_edit.is_null() {
            MoveWindow(state.search_edit, s(14), s(62), sb_w - s(28), s(24), 1);
            ShowWindow(state.search_edit, SW_SHOW);
        }

        let mut show = (false, false, false);
        let y_start = view_top + s(6) - state.scroll_y;

        match state.page {
            HubPage::Hotkeys => {
                let y = y_start + s(40) + s(22);
                if y >= view_top && y + s(26) <= view_bottom {
                    show = (true, true, true);
                    let add_btn_w = s(84);
                    let field_w = ((avail_w - add_btn_w - s(24)) / 3).max(s(80));
                    if !state.input_a.is_null() {
                        MoveWindow(state.input_a, content_left, y, field_w, s(24), 1);
                    }
                    if !state.input_b.is_null() {
                        MoveWindow(
                            state.input_b,
                            content_left + field_w + s(6),
                            y,
                            field_w,
                            s(24),
                            1,
                        );
                    }
                    if !state.input_c.is_null() {
                        MoveWindow(
                            state.input_c,
                            content_left + (field_w + s(6)) * 2,
                            y,
                            field_w,
                            s(24),
                            1,
                        );
                    }
                }
            }
            HubPage::Backup => {
                let y = y_start + s(66) + s(46) + s(28);
                if y >= view_top && y + s(26) <= view_bottom {
                    show.0 = true;
                    let add_w = s(120);
                    if !state.input_a.is_null() {
                        MoveWindow(
                            state.input_a,
                            content_left,
                            y,
                            (avail_w - add_w - s(10)).max(s(120)),
                            s(24),
                            1,
                        );
                    }
                }
            }
            _ => {}
        }

        if !state.input_a.is_null() {
            ShowWindow(state.input_a, if show.0 { SW_SHOW } else { SW_HIDE });
        }
        if !state.input_b.is_null() {
            ShowWindow(state.input_b, if show.1 { SW_SHOW } else { SW_HIDE });
        }
        if !state.input_c.is_null() {
            ShowWindow(state.input_c, if show.2 { SW_SHOW } else { SW_HIDE });
        }
    }
}

pub fn paint_hub(hdc: HDC, client: RECT, state: &mut HubState) {
    let hwnd = state.hwnd;
    let pal = *get_theme(&state.cfg.theme_id);
    let s = |px: i32| dpi_scale(hwnd, px);
    let radius = if pal.id == "win98" || pal.id == "terminal" {
        s(4)
    } else {
        s(8)
    };

    // Clamp scroll_y before rendering
    state.scroll_y = state.scroll_y.clamp(0, state.max_scroll.max(0));
    state.hits.clear();
    let prev_hover = state.hover_idx;

    unsafe {
        let bg_br = CreateSolidBrush(pal.bg);
        FillRect(hdc, &client, bg_br);
        DeleteObject(bg_br as _);

        let f_title = make_font(hwnd, 18, FW_BOLD as i32);
        let f_sub = make_font(hwnd, 13, FW_SEMIBOLD as i32);
        let f_body = make_font(hwnd, 12, FW_NORMAL as i32);
        let f_small = make_font(hwnd, 11, FW_NORMAL as i32);

        // --- Left Sidebar ---
        let sb_w = s(212);
        let sb_rc = RECT {
            left: 0,
            top: 0,
            right: sb_w,
            bottom: client.bottom,
        };
        let sb_br = CreateSolidBrush(pal.panel);
        FillRect(hdc, &sb_rc, sb_br);
        DeleteObject(sb_br as _);

        let sep_pen = CreatePen(PS_SOLID, 1, pal.border);
        let op = SelectObject(hdc, sep_pen as _);
        MoveToEx(hdc, sb_w - 1, 0, std::ptr::null_mut());
        LineTo(hdc, sb_w - 1, client.bottom);
        SelectObject(hdc, op);
        DeleteObject(sep_pen as _);

        draw_text(
            hdc,
            f_title,
            pal.accent2,
            RECT {
                left: s(16),
                top: s(14),
                right: sb_w - s(12),
                bottom: s(40),
            },
            "OmniShell",
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        draw_text(
            hdc,
            f_small,
            pal.muted,
            RECT {
                left: s(16),
                top: s(38),
                right: sb_w - s(12),
                bottom: s(54),
            },
            "Control Hub  (Ctrl+F)",
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let mut ny = s(100);
        for &(page, label, icon) in HubPage::ALL {
            let item_rc = RECT {
                left: s(10),
                top: ny,
                right: sb_w - s(10),
                bottom: ny + s(34),
            };
            let active = state.page == page;
            let hit_idx = state.hits.len();
            let hovered = prev_hover == Some(hit_idx);
            if active || hovered {
                let fill = if active { pal.accent } else { pal.hover };
                let br = CreateSolidBrush(fill);
                let pen = CreatePen(PS_SOLID, 1, if active { pal.accent2 } else { pal.border });
                let ob = SelectObject(hdc, br as _);
                let op2 = SelectObject(hdc, pen as _);
                RoundRect(
                    hdc,
                    item_rc.left,
                    item_rc.top,
                    item_rc.right,
                    item_rc.bottom,
                    radius,
                    radius,
                );
                SelectObject(hdc, ob);
                SelectObject(hdc, op2);
                DeleteObject(br as _);
                DeleteObject(pen as _);
            }
            let icon_rc = RECT {
                left: item_rc.left + s(8),
                top: item_rc.top + s(7),
                right: item_rc.left + s(28),
                bottom: item_rc.bottom - s(7),
            };
            let fg = if active { rgb(255, 255, 255) } else { pal.text };
            draw_icon_glyph(hdc, icon_rc, icon, fg);
            draw_text(
                hdc,
                f_sub,
                fg,
                RECT {
                    left: icon_rc.right + s(8),
                    top: item_rc.top,
                    right: item_rc.right - s(8),
                    bottom: item_rc.bottom,
                },
                label,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            state.hits.push(HitRect {
                rect: item_rc,
                target: HitTarget::NavPage(page),
            });
            ny += s(40);
        }

        draw_text(
            hdc,
            f_small,
            pal.muted,
            RECT {
                left: s(14),
                top: client.bottom - s(28),
                right: sb_w - s(14),
                bottom: client.bottom - s(8),
            },
            &format!("Theme: {}", pal.name),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // --- Main Content Header & Status Bar ---
        let content_left = sb_w + s(18);
        let content_right = (client.right - s(18)).max(content_left + s(200));
        let header_h = s(54);
        let footer_h = s(30);

        draw_text(
            hdc,
            f_title,
            pal.text,
            RECT {
                left: content_left,
                top: s(12),
                right: content_right,
                bottom: header_h,
            },
            state.page.title(),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        let status_rc = RECT {
            left: sb_w,
            top: client.bottom - footer_h,
            right: client.right,
            bottom: client.bottom,
        };
        let st_br = CreateSolidBrush(pal.panel);
        FillRect(hdc, &status_rc, st_br);
        DeleteObject(st_br as _);
        draw_text(
            hdc,
            f_small,
            pal.accent2,
            RECT {
                left: content_left,
                top: status_rc.top,
                right: content_right,
                bottom: status_rc.bottom,
            },
            &state.status,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let view_top = header_h;
        let view_bottom = (client.bottom - footer_h).max(view_top + s(40));
        let saved_dc = SaveDC(hdc);
        IntersectClipRect(hdc, sb_w, view_top, client.right, view_bottom);

        let y_start = view_top + s(6) - state.scroll_y;
        let q = state.search.clone();
        let ctx = PageCtx {
            hdc,
            hwnd,
            pal: &pal,
            f_sub,
            f_body,
            f_small,
            left: content_left,
            right: content_right,
            view_top,
            view_bottom,
            radius,
            prev_hover,
            q: &q,
        };

        let y_end = match state.page {
            HubPage::Tools => paint_tools_page(&ctx, state, y_start),
            HubPage::Appearance => paint_appearance_page(&ctx, state, y_start),
            HubPage::Hotkeys => paint_hotkeys_page(&ctx, state, y_start),
            HubPage::SystemHooks => paint_system_hooks_page(&ctx, state, y_start),
            HubPage::Privacy => paint_privacy_page(&ctx, state, y_start),
            HubPage::Backup => paint_backup_page(&ctx, state, y_start),
        };

        let content_h = (y_end - y_start).max(0);
        let view_h = (view_bottom - view_top).max(1);
        state.max_scroll = (content_h - view_h + s(16)).max(0);

        RestoreDC(hdc, saved_dc);

        DeleteObject(f_title as _);
        DeleteObject(f_sub as _);
        DeleteObject(f_body as _);
        DeleteObject(f_small as _);
    }
}

pub unsafe fn draw_toggle_row(
    ctx: &PageCtx,
    y: i32,
    title: &str,
    desc: &str,
    on: bool,
    target: HitTarget,
    hits: &mut Vec<HitRect>,
) -> i32 {
    let h = ctx.s(56);
    let rc = RECT {
        left: ctx.left,
        top: y,
        right: ctx.right,
        bottom: y + h,
    };
    draw_card(
        ctx.hdc,
        rc,
        title,
        desc,
        if on { ctx.pal.ok } else { ctx.pal.border },
        ctx.pal,
    );
    let pill = RECT {
        left: rc.right - ctx.s(56),
        top: rc.top + ctx.s(18),
        right: rc.right - ctx.s(14),
        bottom: rc.top + ctx.s(38),
    };
    draw_toggle_pill(ctx.hdc, pill, on, ctx.pal);
    ctx.push_hit(hits, rc, target);
    y + h + ctx.s(8)
}

pub unsafe fn draw_list_row(
    ctx: &PageCtx,
    y: i32,
    title: &str,
    desc: &str,
    btn_label: &str,
    target: HitTarget,
    hits: &mut Vec<HitRect>,
) -> i32 {
    let h = ctx.s(54);
    let rc = RECT {
        left: ctx.left,
        top: y,
        right: ctx.right,
        bottom: y + h,
    };
    draw_card(ctx.hdc, rc, title, desc, ctx.pal.accent, ctx.pal);
    let btn = RECT {
        left: rc.right - ctx.s(84),
        top: rc.top + ctx.s(14),
        right: rc.right - ctx.s(12),
        bottom: rc.bottom - ctx.s(14),
    };
    draw_button(
        ctx.hdc,
        btn,
        btn_label,
        ctx.f_small,
        ctx.pal.panel,
        ctx.pal.border,
        ctx.pal.text,
        ctx.s(6),
    );
    ctx.push_hit(hits, btn, target);
    y + h + ctx.s(8)
}
