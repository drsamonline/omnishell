use crate::hub::state::{
    HitRect, HitTarget, HubPage, HubState, CONTEXT_MENU_ITEMS, IFEO_ITEMS, TOOLS,
};
use omnishell_core::config::OmniConfig;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_glyph, draw_toggle_pill, get_theme, rgb, to_wide, ThemePalette,
    THEMES,
};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, FillRect, IntersectClipRect,
    RestoreDC, RoundRect, SaveDC, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, FW_SEMIBOLD,
    HDC, OUT_DEFAULT_PRECIS, PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MoveWindow, ShowWindow, SW_HIDE, SW_SHOW};

fn make_font(hwnd: windows_sys::Win32::Foundation::HWND, px: i32, weight: i32) -> isize {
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

unsafe fn draw_text(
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

unsafe fn draw_button(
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

fn matches_query(q: &str, haystacks: &[&str]) -> bool {
    if q.is_empty() {
        return true;
    }
    let ql = q.to_ascii_lowercase();
    haystacks.iter().any(|h| h.to_ascii_lowercase().contains(&ql))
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
        windows_sys::Win32::Graphics::Gdi::MoveToEx(hdc, sb_w - 1, 0, std::ptr::null_mut());
        windows_sys::Win32::Graphics::Gdi::LineTo(hdc, sb_w - 1, client.bottom);
        SelectObject(hdc, op);
        DeleteObject(sep_pen as _);

        // Brand Header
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

        // Position search EDIT in sidebar
        if !state.search_edit.is_null() {
            MoveWindow(
                state.search_edit,
                s(14),
                s(62),
                sb_w - s(28),
                s(24),
                1,
            );
            ShowWindow(state.search_edit, SW_SHOW);
        }

        // Sidebar Navigation Items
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

        // Sidebar footer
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

        // Status bar at bottom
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

        // Hide extra input boxes by default; pages that use them will show/position them
        let mut show_inputs = (false, false, false);

        // Clip scrollable content region
        let view_top = header_h;
        let view_bottom = (client.bottom - footer_h).max(view_top + s(40));
        let saved_dc = SaveDC(hdc);
        IntersectClipRect(hdc, sb_w, view_top, client.right, view_bottom);

        let y_start = view_top + s(6) - state.scroll_y;
        let mut y = y_start;
        let q = state.search.clone();
        let avail_w = content_right - content_left;

        match state.page {
            HubPage::Tools => {
                let cols = if avail_w >= s(780) {
                    3
                } else if avail_w >= s(480) {
                    2
                } else {
                    1
                };
                let gap = s(10);
                let card_w = (avail_w - gap * (cols - 1)) / cols;
                let card_h = s(92);

                let filtered: Vec<usize> = TOOLS
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| matches_query(&q, &[t.id, t.title, t.desc, t.exe]))
                    .map(|(i, _)| i)
                    .collect();

                for (pos, &idx) in filtered.iter().enumerate() {
                    let col = (pos as i32) % cols;
                    let row = (pos as i32) / cols;
                    let cx = content_left + col * (card_w + gap);
                    let cy = y + row * (card_h + gap);
                    let card_rc = RECT {
                        left: cx,
                        top: cy,
                        right: cx + card_w,
                        bottom: cy + card_h,
                    };
                    let tool = &TOOLS[idx];
                    let enabled = (tool.get)(&state.cfg.features);
                    let accent = if enabled { pal.accent } else { pal.border };

                    // Draw card background & title/desc
                    draw_card(hdc, card_rc, "", "", accent, &pal);

                    // Icon on left
                    let icon_rc = RECT {
                        left: card_rc.left + s(12),
                        top: card_rc.top + s(12),
                        right: card_rc.left + s(34),
                        bottom: card_rc.top + s(34),
                    };
                    draw_icon_glyph(
                        hdc,
                        icon_rc,
                        tool.icon,
                        if enabled { pal.accent2 } else { pal.muted },
                    );

                    // Title next to icon
                    draw_text(
                        hdc,
                        f_sub,
                        if enabled { pal.text } else { pal.muted },
                        RECT {
                            left: icon_rc.right + s(8),
                            top: card_rc.top + s(10),
                            right: card_rc.right - s(64),
                            bottom: card_rc.top + s(34),
                        },
                        tool.title,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );

                    // 1-line description
                    draw_text(
                        hdc,
                        f_small,
                        pal.muted,
                        RECT {
                            left: card_rc.left + s(12),
                            top: card_rc.top + s(36),
                            right: card_rc.right - s(12),
                            bottom: card_rc.top + s(56),
                        },
                        tool.desc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );

                    // ON/OFF toggle pill at top-right
                    let pill_rc = RECT {
                        left: card_rc.right - s(52),
                        top: card_rc.top + s(12),
                        right: card_rc.right - s(12),
                        bottom: card_rc.top + s(32),
                    };
                    draw_toggle_pill(hdc, pill_rc, enabled, &pal);
                    if card_rc.bottom > view_top && card_rc.top < view_bottom {
                        state.hits.push(HitRect {
                            rect: pill_rc,
                            target: HitTarget::ToggleTool(idx),
                        });
                    }

                    // Launch button at bottom-right
                    let btn_rc = RECT {
                        left: card_rc.right - s(86),
                        top: card_rc.bottom - s(32),
                        right: card_rc.right - s(12),
                        bottom: card_rc.bottom - s(8),
                    };
                    let hit_idx = state.hits.len();
                    let hovered = prev_hover == Some(hit_idx);
                    let (fill, bdr, txt) = if enabled {
                        (
                            if hovered { pal.accent2 } else { pal.accent },
                            pal.accent2,
                            rgb(255, 255, 255),
                        )
                    } else {
                        (pal.panel, pal.border, pal.muted)
                    };
                    draw_button(hdc, btn_rc, "Launch", f_small, fill, bdr, txt, radius);
                    if card_rc.bottom > view_top && card_rc.top < view_bottom {
                        state.hits.push(HitRect {
                            rect: btn_rc,
                            target: HitTarget::LaunchTool(idx),
                        });
                    }
                }
                let rows = ((filtered.len() as i32) + cols - 1) / cols;
                y += rows * (card_h + gap) + s(12);
            }

            HubPage::Appearance => {
                // Boot Autostart & Minimize to Tray toggles
                y = draw_toggle_row(
                    hdc,
                    hwnd,
                    &pal,
                    f_sub,
                    f_small,
                    content_left,
                    content_right,
                    y,
                    "Start OmniShell Tray on Windows Boot",
                    "Registers HKCU\\...\\Run pointing to tools\\omnishell-tray.exe",
                    state.cfg.run_on_boot,
                    HitTarget::ToggleBootAutostart,
                    view_top,
                    view_bottom,
                    &mut state.hits,
                );
                y = draw_toggle_row(
                    hdc,
                    hwnd,
                    &pal,
                    f_sub,
                    f_small,
                    content_left,
                    content_right,
                    y,
                    "Minimize Hub to System Tray",
                    "Keep background tray worker active when Hub is closed",
                    state.cfg.minimize_to_tray,
                    HitTarget::ToggleMinimizeToTray,
                    view_top,
                    view_bottom,
                    &mut state.hits,
                );
                y += s(8);
                draw_text(
                    hdc,
                    f_sub,
                    pal.text,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(24),
                    },
                    "13 Built-In Themes",
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                y += s(30);

                let cols = if avail_w >= s(660) { 3 } else { 2 };
                let gap = s(10);
                let cw = (avail_w - gap * (cols - 1)) / cols;
                let ch = s(68);
                let filtered: Vec<&ThemePalette> = THEMES
                    .iter()
                    .filter(|t| matches_query(&q, &[t.name, t.id]))
                    .collect();

                for (pos, theme) in filtered.iter().enumerate() {
                    let col = (pos as i32) % cols;
                    let row = (pos as i32) / cols;
                    let rc = RECT {
                        left: content_left + col * (cw + gap),
                        top: y + row * (ch + gap),
                        right: content_left + col * (cw + gap) + cw,
                        bottom: y + row * (ch + gap) + ch,
                    };
                    let selected = state.cfg.theme_id == theme.id;
                    let accent = if selected { theme.accent2 } else { theme.accent };
                    draw_card(
                        hdc,
                        rc,
                        theme.name,
                        if selected { "Active Theme" } else { theme.id },
                        accent,
                        &pal,
                    );
                    // Color swatch
                    let sw = RECT {
                        left: rc.right - s(46),
                        top: rc.top + s(16),
                        right: rc.right - s(14),
                        bottom: rc.top + s(40),
                    };
                    let sw_br = CreateSolidBrush(theme.accent);
                    let sw_pen = CreatePen(PS_SOLID, 2, theme.accent2);
                    let ob = SelectObject(hdc, sw_br as _);
                    let op2 = SelectObject(hdc, sw_pen as _);
                    RoundRect(hdc, sw.left, sw.top, sw.right, sw.bottom, s(6), s(6));
                    SelectObject(hdc, ob);
                    SelectObject(hdc, op2);
                    DeleteObject(sw_br as _);
                    DeleteObject(sw_pen as _);

                    if rc.bottom > view_top && rc.top < view_bottom {
                        state.hits.push(HitRect {
                            rect: rc,
                            target: HitTarget::SelectTheme(theme.id),
                        });
                    }
                }
                let rows = ((filtered.len() as i32) + cols - 1) / cols;
                y += rows * (ch + gap) + s(12);
            }

            HubPage::Hotkeys => {
                // Sub-tabs: Hotkeys | HotWords | Toolbox
                let tab_labels = ["Global Hotkeys", "HotWords", "Quick Toolbox"];
                let tw = s(140);
                for (i, lbl) in tab_labels.iter().enumerate() {
                    let rc = RECT {
                        left: content_left + (i as i32) * (tw + s(8)),
                        top: y,
                        right: content_left + (i as i32) * (tw + s(8)) + tw,
                        bottom: y + s(30),
                    };
                    let active = state.hotkey_subtab == i as u8;
                    draw_button(
                        hdc,
                        rc,
                        lbl,
                        f_body,
                        if active { pal.accent } else { pal.card },
                        if active { pal.accent2 } else { pal.border },
                        if active { rgb(255, 255, 255) } else { pal.text },
                        radius,
                    );
                    state.hits.push(HitRect {
                        rect: rc,
                        target: HitTarget::HotkeySubTab(i as u8),
                    });
                }
                y += s(40);

                // Inline Add bar using input_a, input_b, input_c
                let (ha, hb, hc) = match state.hotkey_subtab {
                    0 => ("Label", "Combo (e.g. Ctrl+Alt+K)", "Action"),
                    1 => ("Keyword", "Target exe/path", "Args (optional)"),
                    _ => ("Name", "Executable / Path", "Group"),
                };
                draw_text(
                    hdc,
                    f_small,
                    pal.muted,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(18),
                    },
                    &format!("Add / Update:  [1] {ha}   [2] {hb}   [3] {hc}"),
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                y += s(22);

                let add_btn_w = s(84);
                let field_w = ((avail_w - add_btn_w - s(24)) / 3).max(s(80));
                if y >= view_top && y + s(26) <= view_bottom {
                    show_inputs = (true, true, true);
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
                let add_rc = RECT {
                    left: content_right - add_btn_w,
                    top: y,
                    right: content_right,
                    bottom: y + s(24),
                };
                draw_button(
                    hdc,
                    add_rc,
                    "+ Add",
                    f_body,
                    pal.accent,
                    pal.accent2,
                    rgb(255, 255, 255),
                    radius,
                );
                state.hits.push(HitRect {
                    rect: add_rc,
                    target: HitTarget::AddHotkeyOrWord,
                });
                y += s(36);

                match state.hotkey_subtab {
                    0 => {
                        for (i, hk) in state.cfg.hotkeys.iter().enumerate() {
                            if !matches_query(&q, &[&hk.label, &hk.combo, &hk.action]) {
                                continue;
                            }
                            y = draw_list_row(
                                hdc,
                                hwnd,
                                &pal,
                                f_sub,
                                f_small,
                                content_left,
                                content_right,
                                y,
                                &format!("{}  [{}]", hk.label, hk.combo),
                                &format!("Action: {} (id: {})", hk.action, hk.id),
                                "Remove",
                                HitTarget::RemoveHotkey(i),
                                view_top,
                                view_bottom,
                                &mut state.hits,
                            );
                        }
                    }
                    1 => {
                        for (i, hw) in state.cfg.hotwords.iter().enumerate() {
                            if !matches_query(&q, &[&hw.keyword, &hw.target, &hw.args]) {
                                continue;
                            }
                            y = draw_list_row(
                                hdc,
                                hwnd,
                                &pal,
                                f_sub,
                                f_small,
                                content_left,
                                content_right,
                                y,
                                &format!("{}  ->  {}", hw.keyword, hw.target),
                                if hw.args.is_empty() {
                                    "No extra args"
                                } else {
                                    &hw.args
                                },
                                "Remove",
                                HitTarget::RemoveHotword(i),
                                view_top,
                                view_bottom,
                                &mut state.hits,
                            );
                        }
                    }
                    _ => {
                        for (i, tb) in state.cfg.toolbox.iter().enumerate() {
                            if !matches_query(&q, &[&tb.name, &tb.group, &tb.path]) {
                                continue;
                            }
                            y = draw_list_row(
                                hdc,
                                hwnd,
                                &pal,
                                f_sub,
                                f_small,
                                content_left,
                                content_right,
                                y,
                                &format!("[{}] {}", tb.group, tb.name),
                                &tb.path,
                                "Remove",
                                HitTarget::RemoveToolbox(i),
                                view_top,
                                view_bottom,
                                &mut state.hits,
                            );
                        }
                    }
                }
            }

            HubPage::SystemHooks => {
                // Restore All Windows Defaults button
                let rest_rc = RECT {
                    left: content_left,
                    top: y,
                    right: content_left + s(240),
                    bottom: y + s(32),
                };
                draw_button(
                    hdc,
                    rest_rc,
                    "Restore All Windows Defaults",
                    f_sub,
                    pal.danger,
                    pal.danger,
                    rgb(255, 255, 255),
                    radius,
                );
                state.hits.push(HitRect {
                    rect: rest_rc,
                    target: HitTarget::RestoreAllDefaults,
                });
                y += s(44);

                draw_text(
                    hdc,
                    f_sub,
                    pal.accent2,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(22),
                    },
                    "Windows Explorer Right-Click Context Menu (HKCU, Reversible)",
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                y += s(28);

                for item in CONTEXT_MENU_ITEMS {
                    if !matches_query(&q, &[item.label, item.desc, item.id]) {
                        continue;
                    }
                    let on = state.get_ctx_flag(item.id);
                    y = draw_toggle_row(
                        hdc,
                        hwnd,
                        &pal,
                        f_sub,
                        f_small,
                        content_left,
                        content_right,
                        y,
                        item.label,
                        item.desc,
                        on,
                        HitTarget::ToggleContextMenu(item.id),
                        view_top,
                        view_bottom,
                        &mut state.hits,
                    );
                }

                y += s(10);
                draw_text(
                    hdc,
                    f_sub,
                    pal.accent2,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(22),
                    },
                    "System Tool Replacements (IFEO — Requires Admin, 1-Click Reversible)",
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                y += s(28);

                for item in IFEO_ITEMS {
                    if !matches_query(&q, &[item.label, item.desc, item.exe]) {
                        continue;
                    }
                    let on = state.get_ifeo_flag(item.exe);
                    y = draw_toggle_row(
                        hdc,
                        hwnd,
                        &pal,
                        f_sub,
                        f_small,
                        content_left,
                        content_right,
                        y,
                        item.label,
                        item.desc,
                        on,
                        HitTarget::ToggleIfeo(item.exe),
                        view_top,
                        view_bottom,
                        &mut state.hits,
                    );
                }
            }

            HubPage::Privacy => {
                draw_text(
                    hdc,
                    f_sub,
                    pal.accent2,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(22),
                    },
                    "Windows Privacy & Debloat (Reversible HKCU Policies)",
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                y += s(28);

                let debloat_rows = [
                    (
                        "telemetry",
                        "Disable Tailored Diagnostic Telemetry",
                        "Turns off HKCU TailoredExperiencesWithDiagnosticDataEnabled",
                        state.cfg.debloat_flags.telemetry,
                    ),
                    (
                        "copilot",
                        "Disable Windows Copilot Policy",
                        "Sets HKCU TurnOffWindowsCopilot = 1",
                        state.cfg.debloat_flags.copilot,
                    ),
                    (
                        "ads",
                        "Disable Start/Lockscreen Content Ads",
                        "Turns off HKCU ContentDeliveryManager SubscribedContent-338389Enabled",
                        state.cfg.debloat_flags.ads,
                    ),
                ];
                for (kind, title, desc, on) in debloat_rows {
                    if !matches_query(&q, &[title, desc, kind]) {
                        continue;
                    }
                    y = draw_toggle_row(
                        hdc,
                        hwnd,
                        &pal,
                        f_sub,
                        f_small,
                        content_left,
                        content_right,
                        y,
                        title,
                        desc,
                        on,
                        HitTarget::ToggleDebloat(kind),
                        view_top,
                        view_bottom,
                        &mut state.hits,
                    );
                }

                y += s(10);
                draw_text(
                    hdc,
                    f_sub,
                    pal.accent2,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(22),
                    },
                    "Panic / Boss Key & Floating Widget",
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                y += s(28);

                y = draw_toggle_row(
                    hdc,
                    hwnd,
                    &pal,
                    f_sub,
                    f_small,
                    content_left,
                    content_right,
                    y,
                    "Show Floating Panic Widget",
                    "Auto-spawns tools\\omnishell-panic.exe via Tray Worker",
                    state.cfg.features.panic_widget,
                    HitTarget::TogglePanicWidget,
                    view_top,
                    view_bottom,
                    &mut state.hits,
                );
                y = draw_toggle_row(
                    hdc,
                    hwnd,
                    &pal,
                    f_sub,
                    f_small,
                    content_left,
                    content_right,
                    y,
                    "Mute Master Audio on Panic",
                    "Sends VK_VOLUME_MUTE when Panic button or Ctrl+Alt+P is triggered",
                    state.cfg.panic_mute_audio,
                    HitTarget::TogglePanicMute,
                    view_top,
                    view_bottom,
                    &mut state.hits,
                );
                y = draw_list_row(
                    hdc,
                    hwnd,
                    &pal,
                    f_sub,
                    f_small,
                    content_left,
                    content_right,
                    y,
                    &format!("Panic Decoy App: {}", state.cfg.panic_decoy_app),
                    "Click Cycle to switch between notepad.exe, calc.exe, or none",
                    "Cycle",
                    HitTarget::CyclePanicDecoy,
                    view_top,
                    view_bottom,
                    &mut state.hits,
                );
            }

            HubPage::Backup => {
                let cfg_path = OmniConfig::config_path();
                draw_card(
                    hdc,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(58),
                    },
                    "Active Configuration File",
                    &cfg_path.display().to_string(),
                    pal.accent,
                    &pal,
                );
                y += s(66);

                let bw = s(156);
                let btns = [
                    ("Open Config Folder", HitTarget::OpenConfigFolder, pal.accent),
                    ("Export Backup", HitTarget::ExportConfig, pal.panel),
                    ("Reset to Defaults", HitTarget::ResetConfig, pal.danger),
                ];
                for (i, (lbl, tgt, fill)) in btns.into_iter().enumerate() {
                    let rc = RECT {
                        left: content_left + (i as i32) * (bw + s(10)),
                        top: y,
                        right: content_left + (i as i32) * (bw + s(10)) + bw,
                        bottom: y + s(32),
                    };
                    draw_button(
                        hdc,
                        rc,
                        lbl,
                        f_body,
                        fill,
                        pal.border,
                        if fill == pal.panel { pal.text } else { rgb(255, 255, 255) },
                        radius,
                    );
                    state.hits.push(HitRect { rect: rc, target: tgt });
                }
                y += s(46);

                draw_text(
                    hdc,
                    f_sub,
                    pal.accent2,
                    RECT {
                        left: content_left,
                        top: y,
                        right: content_right,
                        bottom: y + s(22),
                    },
                    "Search Exclusions (Skipped by MFT / Directory Search)",
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                y += s(28);

                let add_w = s(120);
                if y >= view_top && y + s(26) <= view_bottom {
                    show_inputs.0 = true;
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
                let add_rc = RECT {
                    left: content_right - add_w,
                    top: y,
                    right: content_right,
                    bottom: y + s(24),
                };
                draw_button(
                    hdc,
                    add_rc,
                    "+ Add Exclusion",
                    f_small,
                    pal.accent,
                    pal.accent2,
                    rgb(255, 255, 255),
                    radius,
                );
                state.hits.push(HitRect {
                    rect: add_rc,
                    target: HitTarget::AddExclusion,
                });
                y += s(34);

                for (i, ex) in state.cfg.search_excludes.iter().enumerate() {
                    if !matches_query(&q, &[ex]) {
                        continue;
                    }
                    y = draw_list_row(
                        hdc,
                        hwnd,
                        &pal,
                        f_sub,
                        f_small,
                        content_left,
                        content_right,
                        y,
                        ex,
                        "Excluded folder/pattern",
                        "Remove",
                        HitTarget::RemoveExclusion(i),
                        view_top,
                        view_bottom,
                        &mut state.hits,
                    );
                }
            }
        }

        let content_h = (y - y_start).max(0);
        let view_h = (view_bottom - view_top).max(1);
        state.max_scroll = (content_h - view_h + s(16)).max(0);
        if state.scroll_y > state.max_scroll {
            state.scroll_y = state.max_scroll;
        }

        RestoreDC(hdc, saved_dc);

        // Apply input control visibility
        if !state.input_a.is_null() {
            ShowWindow(state.input_a, if show_inputs.0 { SW_SHOW } else { SW_HIDE });
        }
        if !state.input_b.is_null() {
            ShowWindow(state.input_b, if show_inputs.1 { SW_SHOW } else { SW_HIDE });
        }
        if !state.input_c.is_null() {
            ShowWindow(state.input_c, if show_inputs.2 { SW_SHOW } else { SW_HIDE });
        }

        DeleteObject(f_title as _);
        DeleteObject(f_sub as _);
        DeleteObject(f_body as _);
        DeleteObject(f_small as _);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_toggle_row(
    hdc: HDC,
    hwnd: windows_sys::Win32::Foundation::HWND,
    pal: &ThemePalette,
    _f_sub: isize,
    _f_small: isize,
    left: i32,
    right: i32,
    y: i32,
    title: &str,
    desc: &str,
    on: bool,
    target: HitTarget,
    view_top: i32,
    view_bottom: i32,
    hits: &mut Vec<HitRect>,
) -> i32 {
    let s = |px: i32| dpi_scale(hwnd, px);
    let h = s(56);
    let rc = RECT {
        left,
        top: y,
        right,
        bottom: y + h,
    };
    draw_card(
        hdc,
        rc,
        title,
        desc,
        if on { pal.ok } else { pal.border },
        pal,
    );
    let pill = RECT {
        left: rc.right - s(56),
        top: rc.top + s(18),
        right: rc.right - s(14),
        bottom: rc.top + s(38),
    };
    draw_toggle_pill(hdc, pill, on, pal);
    if rc.bottom > view_top && rc.top < view_bottom {
        hits.push(HitRect { rect: rc, target });
    }
    y + h + s(8)
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_list_row(
    hdc: HDC,
    hwnd: windows_sys::Win32::Foundation::HWND,
    pal: &ThemePalette,
    _f_sub: isize,
    f_small: isize,
    left: i32,
    right: i32,
    y: i32,
    title: &str,
    desc: &str,
    btn_label: &str,
    target: HitTarget,
    view_top: i32,
    view_bottom: i32,
    hits: &mut Vec<HitRect>,
) -> i32 {
    let s = |px: i32| dpi_scale(hwnd, px);
    let h = s(54);
    let rc = RECT {
        left,
        top: y,
        right,
        bottom: y + h,
    };
    draw_card(hdc, rc, title, desc, pal.accent, pal);
    let btn = RECT {
        left: rc.right - s(84),
        top: rc.top + s(14),
        right: rc.right - s(12),
        bottom: rc.bottom - s(14),
    };
    draw_button(
        hdc,
        btn,
        btn_label,
        f_small,
        pal.panel,
        pal.border,
        pal.text,
        s(6),
    );
    if rc.bottom > view_top && rc.top < view_bottom {
        hits.push(HitRect { rect: btn, target });
    }
    y + h + s(8)
}
