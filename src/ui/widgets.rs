use crate::core::theme::OmniTheme;
use egui::{Color32, Pos2, Rect, Response, RichText, Sense, Stroke, Vec2};

/// WinRust-style animated/crisp pill toggle switch (replaces plain checkboxes).
pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool, theme: &OmniTheme) -> Response {
    let desired = Vec2::new(38.0, 20.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(resp.id, *on);
        let bg = if *on {
            theme.accent
        } else if resp.hovered() {
            theme.border
        } else {
            theme.panel
        };
        let r = rect.height() * 0.5;
        let painter = ui.painter();
        painter.rect_filled(rect, r, bg);
        painter.rect_stroke(rect, r, Stroke::new(1.0_f32, if *on { theme.accent2 } else { theme.border }), egui::StrokeKind::Inside);

        let knob_x = egui::lerp((rect.left() + r)..=(rect.right() - r), how_on);
        let knob_center = Pos2::new(knob_x, rect.center().y);
        painter.circle_filled(knob_center, r - 3.0, Color32::WHITE);
    }
    resp
}

/// Clean WinRust-style setting row: title + 1-line subtitle on left, pill toggle on right.
pub fn setting_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    desc: &str,
    on: &mut bool,
    theme: &OmniTheme,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(13.0).strong().color(theme.text));
            ui.label(RichText::new(desc).size(11.0).color(theme.muted));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, on, theme).changed() {
                changed = true;
            }
        });
    });
    changed
}

/// Launch a sibling OmniShell binary (`omnishell-search.exe`, `omnishell-taskmgr.exe`, etc.)
/// located next to the current executable.
pub fn launch_sibling(bin_name: &str, extra_arg: Option<&str>) -> Result<(), String> {
    let cur = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = cur.parent().ok_or_else(|| "No exe parent dir".to_string())?;
    let target = dir.join(bin_name);
    let mut cmd = std::process::Command::new(if target.exists() { target } else { bin_name.into() });
    if let Some(arg) = extra_arg {
        cmd.arg(arg);
    }
    cmd.spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// Helper for a clean card container with Rect.
pub fn card_row(ui: &mut egui::Ui, theme: &OmniTheme, add_contents: impl FnOnce(&mut egui::Ui)) {
    crate::core::theme::card_frame(theme).show(ui, |ui| {
        ui.set_min_width(ui.available_width().max(120.0));
        add_contents(ui);
    });
    let _ = Rect::NOTHING;
}
