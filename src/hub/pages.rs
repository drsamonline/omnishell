use crate::hub::render::{draw_button, draw_list_row, draw_text, draw_toggle_row, matches_query};
use crate::hub::state::{
    HitRect, HitTarget, HubState, CONTEXT_MENU_ITEMS, IFEO_ITEMS, TOOLS,
};
use omnishell_core::config::OmniConfig;
use omnishell_ui::{
    dpi_scale, draw_card, draw_icon_glyph, draw_toggle_pill, rgb, ThemePalette, THEMES,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DeleteObject, RoundRect, SelectObject, DT_END_ELLIPSIS, DT_LEFT,
    DT_SINGLELINE, DT_VCENTER, HDC, PS_SOLID,
};

pub struct PageCtx<'a> {
    pub hdc: HDC,
    pub hwnd: HWND,
    pub pal: &'a ThemePalette,
    pub f_sub: isize,
    pub f_body: isize,
    pub f_small: isize,
    pub left: i32,
    pub right: i32,
    pub view_top: i32,
    pub view_bottom: i32,
    pub radius: i32,
    pub prev_hover: Option<usize>,
    pub q: &'a str,
}

impl<'a> PageCtx<'a> {
    pub fn s(&self, px: i32) -> i32 {
        dpi_scale(self.hwnd, px)
    }

    pub fn push_hit(&self, hits: &mut Vec<HitRect>, rc: RECT, target: HitTarget) {
        if rc.bottom > self.view_top && rc.top < self.view_bottom {
            let clipped = RECT {
                left: rc.left,
                top: rc.top.max(self.view_top),
                right: rc.right,
                bottom: rc.bottom.min(self.view_bottom),
            };
            if clipped.bottom > clipped.top {
                hits.push(HitRect {
                    rect: clipped,
                    target,
                });
            }
        }
    }
}

pub unsafe fn paint_tools_page(ctx: &PageCtx, state: &mut HubState, mut y: i32) -> i32 {
    let avail_w = ctx.right - ctx.left;
    let cols = if avail_w >= ctx.s(780) {
        3
    } else if avail_w >= ctx.s(480) {
        2
    } else {
        1
    };
    let gap = ctx.s(10);
    let card_w = (avail_w - gap * (cols - 1)) / cols;
    let card_h = ctx.s(92);

    let filtered: Vec<usize> = TOOLS
        .iter()
        .enumerate()
        .filter(|(_, t)| matches_query(ctx.q, &[t.id, t.title, t.desc, t.exe]))
        .map(|(i, _)| i)
        .collect();

    for (pos, &idx) in filtered.iter().enumerate() {
        let col = (pos as i32) % cols;
        let row = (pos as i32) / cols;
        let cx = ctx.left + col * (card_w + gap);
        let cy = y + row * (card_h + gap);
        let card_rc = RECT {
            left: cx,
            top: cy,
            right: cx + card_w,
            bottom: cy + card_h,
        };
        let tool = &TOOLS[idx];
        let enabled = (tool.get)(&state.cfg.features);
        let accent = if enabled {
            ctx.pal.accent
        } else {
            ctx.pal.border
        };

        draw_card(ctx.hdc, card_rc, "", "", accent, ctx.pal);

        let icon_rc = RECT {
            left: card_rc.left + ctx.s(12),
            top: card_rc.top + ctx.s(12),
            right: card_rc.left + ctx.s(34),
            bottom: card_rc.top + ctx.s(34),
        };
        draw_icon_glyph(
            ctx.hdc,
            icon_rc,
            tool.icon,
            if enabled {
                ctx.pal.accent2
            } else {
                ctx.pal.muted
            },
        );

        draw_text(
            ctx.hdc,
            ctx.f_sub,
            if enabled { ctx.pal.text } else { ctx.pal.muted },
            RECT {
                left: icon_rc.right + ctx.s(8),
                top: card_rc.top + ctx.s(10),
                right: card_rc.right - ctx.s(64),
                bottom: card_rc.top + ctx.s(34),
            },
            tool.title,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        draw_text(
            ctx.hdc,
            ctx.f_small,
            ctx.pal.muted,
            RECT {
                left: card_rc.left + ctx.s(12),
                top: card_rc.top + ctx.s(36),
                right: card_rc.right - ctx.s(12),
                bottom: card_rc.top + ctx.s(56),
            },
            tool.desc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        let pill_rc = RECT {
            left: card_rc.right - ctx.s(52),
            top: card_rc.top + ctx.s(12),
            right: card_rc.right - ctx.s(12),
            bottom: card_rc.top + ctx.s(32),
        };
        draw_toggle_pill(ctx.hdc, pill_rc, enabled, ctx.pal);
        ctx.push_hit(&mut state.hits, pill_rc, HitTarget::ToggleTool(idx));

        let btn_rc = RECT {
            left: card_rc.right - ctx.s(86),
            top: card_rc.bottom - ctx.s(32),
            right: card_rc.right - ctx.s(12),
            bottom: card_rc.bottom - ctx.s(8),
        };
        let hit_idx = state.hits.len();
        let hovered = ctx.prev_hover == Some(hit_idx);
        let (fill, bdr, txt) = if enabled {
            (
                if hovered {
                    ctx.pal.accent2
                } else {
                    ctx.pal.accent
                },
                ctx.pal.accent2,
                rgb(255, 255, 255),
            )
        } else {
            (ctx.pal.panel, ctx.pal.border, ctx.pal.muted)
        };
        draw_button(
            ctx.hdc,
            btn_rc,
            "Launch",
            ctx.f_small,
            fill,
            bdr,
            txt,
            ctx.radius,
        );
        ctx.push_hit(&mut state.hits, btn_rc, HitTarget::LaunchTool(idx));
    }

    let rows = ((filtered.len() as i32) + cols - 1) / cols;
    y += rows * (card_h + gap) + ctx.s(12);
    y
}

pub unsafe fn paint_appearance_page(ctx: &PageCtx, state: &mut HubState, mut y: i32) -> i32 {
    y = draw_toggle_row(
        ctx,
        y,
        "Start OmniShell Tray on Windows Boot",
        "Registers HKCU\\...\\Run pointing to tools\\omnishell-tray.exe",
        state.cfg.run_on_boot,
        HitTarget::ToggleBootAutostart,
        &mut state.hits,
    );
    y = draw_toggle_row(
        ctx,
        y,
        "Minimize Hub to System Tray",
        "Keep background tray worker active when Hub is closed",
        state.cfg.minimize_to_tray,
        HitTarget::ToggleMinimizeToTray,
        &mut state.hits,
    );
    y += ctx.s(8);
    draw_text(
        ctx.hdc,
        ctx.f_sub,
        ctx.pal.text,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(24),
        },
        "13 Built-In Themes",
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    y += ctx.s(30);

    let avail_w = ctx.right - ctx.left;
    let cols = if avail_w >= ctx.s(660) { 3 } else { 2 };
    let gap = ctx.s(10);
    let cw = (avail_w - gap * (cols - 1)) / cols;
    let ch = ctx.s(68);
    let filtered: Vec<&ThemePalette> = THEMES
        .iter()
        .filter(|t| matches_query(ctx.q, &[t.name, t.id]))
        .collect();

    for (pos, theme) in filtered.iter().enumerate() {
        let col = (pos as i32) % cols;
        let row = (pos as i32) / cols;
        let rc = RECT {
            left: ctx.left + col * (cw + gap),
            top: y + row * (ch + gap),
            right: ctx.left + col * (cw + gap) + cw,
            bottom: y + row * (ch + gap) + ch,
        };
        let selected = state.cfg.theme_id == theme.id;
        let accent = if selected {
            theme.accent2
        } else {
            theme.accent
        };
        draw_card(
            ctx.hdc,
            rc,
            theme.name,
            if selected { "Active Theme" } else { theme.id },
            accent,
            ctx.pal,
        );
        let sw = RECT {
            left: rc.right - ctx.s(46),
            top: rc.top + ctx.s(16),
            right: rc.right - ctx.s(14),
            bottom: rc.top + ctx.s(40),
        };
        let sw_br = CreateSolidBrush(theme.accent);
        let sw_pen = CreatePen(PS_SOLID, 2, theme.accent2);
        let ob = SelectObject(ctx.hdc, sw_br as _);
        let op2 = SelectObject(ctx.hdc, sw_pen as _);
        RoundRect(
            ctx.hdc,
            sw.left,
            sw.top,
            sw.right,
            sw.bottom,
            ctx.s(6),
            ctx.s(6),
        );
        SelectObject(ctx.hdc, ob);
        SelectObject(ctx.hdc, op2);
        DeleteObject(sw_br as _);
        DeleteObject(sw_pen as _);

        ctx.push_hit(&mut state.hits, rc, HitTarget::SelectTheme(theme.id));
    }
    let rows = ((filtered.len() as i32) + cols - 1) / cols;
    y += rows * (ch + gap) + ctx.s(12);
    y
}

pub unsafe fn paint_hotkeys_page(ctx: &PageCtx, state: &mut HubState, mut y: i32) -> i32 {
    let tab_labels = ["Global Hotkeys", "HotWords", "Quick Toolbox"];
    let tw = ctx.s(140);
    for (i, lbl) in tab_labels.iter().enumerate() {
        let rc = RECT {
            left: ctx.left + (i as i32) * (tw + ctx.s(8)),
            top: y,
            right: ctx.left + (i as i32) * (tw + ctx.s(8)) + tw,
            bottom: y + ctx.s(30),
        };
        let active = state.hotkey_subtab == i as u8;
        draw_button(
            ctx.hdc,
            rc,
            lbl,
            ctx.f_body,
            if active {
                ctx.pal.accent
            } else {
                ctx.pal.card
            },
            if active {
                ctx.pal.accent2
            } else {
                ctx.pal.border
            },
            if active {
                rgb(255, 255, 255)
            } else {
                ctx.pal.text
            },
            ctx.radius,
        );
        ctx.push_hit(&mut state.hits, rc, HitTarget::HotkeySubTab(i as u8));
    }
    y += ctx.s(40);

    let (ha, hb, hc) = match state.hotkey_subtab {
        0 => ("Label", "Combo (e.g. Ctrl+Alt+K)", "Action"),
        1 => ("Keyword", "Target exe/path", "Args (optional)"),
        _ => ("Name", "Executable / Path", "Group"),
    };
    draw_text(
        ctx.hdc,
        ctx.f_small,
        ctx.pal.muted,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(18),
        },
        &format!("Add / Update:  [1] {ha}   [2] {hb}   [3] {hc}"),
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    y += ctx.s(22);

    let add_btn_w = ctx.s(84);
    let add_rc = RECT {
        left: ctx.right - add_btn_w,
        top: y,
        right: ctx.right,
        bottom: y + ctx.s(24),
    };
    draw_button(
        ctx.hdc,
        add_rc,
        "+ Add",
        ctx.f_body,
        ctx.pal.accent,
        ctx.pal.accent2,
        rgb(255, 255, 255),
        ctx.radius,
    );
    ctx.push_hit(&mut state.hits, add_rc, HitTarget::AddHotkeyOrWord);
    y += ctx.s(36);

    match state.hotkey_subtab {
        0 => {
            for (i, hk) in state.cfg.hotkeys.iter().enumerate() {
                if !matches_query(ctx.q, &[&hk.label, &hk.combo, &hk.action]) {
                    continue;
                }
                y = draw_list_row(
                    ctx,
                    y,
                    &format!("{}  [{}]", hk.label, hk.combo),
                    &format!("Action: {} (id: {})", hk.action, hk.id),
                    "Remove",
                    HitTarget::RemoveHotkey(i),
                    &mut state.hits,
                );
            }
        }
        1 => {
            for (i, hw) in state.cfg.hotwords.iter().enumerate() {
                if !matches_query(ctx.q, &[&hw.keyword, &hw.target, &hw.args]) {
                    continue;
                }
                y = draw_list_row(
                    ctx,
                    y,
                    &format!("{}  ->  {}", hw.keyword, hw.target),
                    if hw.args.is_empty() {
                        "No extra args"
                    } else {
                        &hw.args
                    },
                    "Remove",
                    HitTarget::RemoveHotword(i),
                    &mut state.hits,
                );
            }
        }
        _ => {
            for (i, tb) in state.cfg.toolbox.iter().enumerate() {
                if !matches_query(ctx.q, &[&tb.name, &tb.group, &tb.path]) {
                    continue;
                }
                y = draw_list_row(
                    ctx,
                    y,
                    &format!("[{}] {}", tb.group, tb.name),
                    &tb.path,
                    "Remove",
                    HitTarget::RemoveToolbox(i),
                    &mut state.hits,
                );
            }
        }
    }
    y
}

pub unsafe fn paint_system_hooks_page(ctx: &PageCtx, state: &mut HubState, mut y: i32) -> i32 {
    let rest_rc = RECT {
        left: ctx.left,
        top: y,
        right: ctx.left + ctx.s(240),
        bottom: y + ctx.s(32),
    };
    draw_button(
        ctx.hdc,
        rest_rc,
        "Restore All Windows Defaults",
        ctx.f_sub,
        ctx.pal.danger,
        ctx.pal.danger,
        rgb(255, 255, 255),
        ctx.radius,
    );
    ctx.push_hit(&mut state.hits, rest_rc, HitTarget::RestoreAllDefaults);
    y += ctx.s(44);

    draw_text(
        ctx.hdc,
        ctx.f_sub,
        ctx.pal.accent2,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(22),
        },
        "Windows Explorer Right-Click Context Menu (HKCU, Reversible)",
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    y += ctx.s(28);

    for item in CONTEXT_MENU_ITEMS {
        if !matches_query(ctx.q, &[item.label, item.desc, item.id]) {
            continue;
        }
        let on = state.get_ctx_flag(item.id);
        y = draw_toggle_row(
            ctx,
            y,
            item.label,
            item.desc,
            on,
            HitTarget::ToggleContextMenu(item.id),
            &mut state.hits,
        );
    }

    y += ctx.s(10);
    draw_text(
        ctx.hdc,
        ctx.f_sub,
        ctx.pal.accent2,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(22),
        },
        "System Tool Replacements (IFEO — Requires Admin, 1-Click Reversible)",
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    y += ctx.s(28);

    for item in IFEO_ITEMS {
        if !matches_query(ctx.q, &[item.label, item.desc, item.exe]) {
            continue;
        }
        let on = state.get_ifeo_flag(item.exe);
        y = draw_toggle_row(
            ctx,
            y,
            item.label,
            item.desc,
            on,
            HitTarget::ToggleIfeo(item.exe),
            &mut state.hits,
        );
    }
    y
}

pub unsafe fn paint_privacy_page(ctx: &PageCtx, state: &mut HubState, mut y: i32) -> i32 {
    draw_text(
        ctx.hdc,
        ctx.f_sub,
        ctx.pal.accent2,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(22),
        },
        "Windows Privacy & Debloat (Reversible HKCU Policies)",
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    y += ctx.s(28);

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
        if !matches_query(ctx.q, &[title, desc, kind]) {
            continue;
        }
        y = draw_toggle_row(
            ctx,
            y,
            title,
            desc,
            on,
            HitTarget::ToggleDebloat(kind),
            &mut state.hits,
        );
    }

    y += ctx.s(10);
    draw_text(
        ctx.hdc,
        ctx.f_sub,
        ctx.pal.accent2,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(22),
        },
        "Panic / Boss Key & Floating Widget",
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    y += ctx.s(28);

    y = draw_toggle_row(
        ctx,
        y,
        "Show Floating Panic Widget",
        "Auto-spawns tools\\omnishell-panic.exe via Tray Worker",
        state.cfg.features.panic_widget,
        HitTarget::TogglePanicWidget,
        &mut state.hits,
    );
    y = draw_toggle_row(
        ctx,
        y,
        "Mute Master Audio on Panic",
        "Explicitly mutes master audio endpoint when Panic button or Ctrl+Alt+P is triggered",
        state.cfg.panic_mute_audio,
        HitTarget::TogglePanicMute,
        &mut state.hits,
    );
    y = draw_list_row(
        ctx,
        y,
        &format!("Panic Decoy App: {}", state.cfg.panic_decoy_app),
        "Click Cycle to switch between notepad.exe, calc.exe, or none",
        "Cycle",
        HitTarget::CyclePanicDecoy,
        &mut state.hits,
    );
    y
}

pub unsafe fn paint_backup_page(ctx: &PageCtx, state: &mut HubState, mut y: i32) -> i32 {
    let cfg_path = OmniConfig::config_path();
    draw_card(
        ctx.hdc,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(58),
        },
        "Active Configuration File",
        &cfg_path.display().to_string(),
        ctx.pal.accent,
        ctx.pal,
    );
    y += ctx.s(66);

    let bw = ctx.s(156);
    let btns = [
        (
            "Open Config Folder",
            HitTarget::OpenConfigFolder,
            ctx.pal.accent,
        ),
        ("Export Backup", HitTarget::ExportConfig, ctx.pal.panel),
        ("Reset to Defaults", HitTarget::ResetConfig, ctx.pal.danger),
    ];
    for (i, (lbl, tgt, fill)) in btns.into_iter().enumerate() {
        let rc = RECT {
            left: ctx.left + (i as i32) * (bw + ctx.s(10)),
            top: y,
            right: ctx.left + (i as i32) * (bw + ctx.s(10)) + bw,
            bottom: y + ctx.s(32),
        };
        draw_button(
            ctx.hdc,
            rc,
            lbl,
            ctx.f_body,
            fill,
            ctx.pal.border,
            if fill == ctx.pal.panel {
                ctx.pal.text
            } else {
                rgb(255, 255, 255)
            },
            ctx.radius,
        );
        ctx.push_hit(&mut state.hits, rc, tgt);
    }
    y += ctx.s(46);

    draw_text(
        ctx.hdc,
        ctx.f_sub,
        ctx.pal.accent2,
        RECT {
            left: ctx.left,
            top: y,
            right: ctx.right,
            bottom: y + ctx.s(22),
        },
        "Search Exclusions (Skipped by MFT / Directory Search)",
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    y += ctx.s(28);

    let add_w = ctx.s(120);
    let add_rc = RECT {
        left: ctx.right - add_w,
        top: y,
        right: ctx.right,
        bottom: y + ctx.s(24),
    };
    draw_button(
        ctx.hdc,
        add_rc,
        "+ Add Exclusion",
        ctx.f_small,
        ctx.pal.accent,
        ctx.pal.accent2,
        rgb(255, 255, 255),
        ctx.radius,
    );
    ctx.push_hit(&mut state.hits, add_rc, HitTarget::AddExclusion);
    y += ctx.s(34);

    for (i, ex) in state.cfg.search_excludes.iter().enumerate() {
        if !matches_query(ctx.q, &[ex]) {
            continue;
        }
        y = draw_list_row(
            ctx,
            y,
            ex,
            "Excluded folder/pattern",
            "Remove",
            HitTarget::RemoveExclusion(i),
            &mut state.hits,
        );
    }
    y
}
