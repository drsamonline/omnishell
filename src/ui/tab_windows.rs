use crate::core::config::OmniConfig;
use crate::core::theme::{card_frame, OmniTheme};
use crate::win32::{desktops, shell_ops, window_mgr};
use egui::RichText;

pub struct WindowsState {
    pub windows: Vec<window_mgr::WinInfo>,
    pub filter: String,
    pub alpha_slider: u8,
}

impl WindowsState {
    pub fn refresh() -> Self {
        Self {
            windows: window_mgr::list_windows(),
            filter: String::new(),
            alpha_slider: 200,
        }
    }
}

pub fn ui(
    ui: &mut egui::Ui,
    _config: &mut OmniConfig,
    state: &mut WindowsState,
    status: &mut String,
    theme: &OmniTheme,
) {
    ui.label(RichText::new("Windows & Workspaces").size(19.0).strong().color(theme.text));
    ui.label(RichText::new("Pin on top, roll to titlebar, set glass opacity, force resize, or switch workspaces.").size(12.0).color(theme.muted));
    ui.add_space(6.0);

    card_frame(theme).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Refresh").clicked() {
                state.windows = window_mgr::list_windows();
                *status = format!("Listed {} open windows", state.windows.len());
            }
            if ui.button("Minimize All").clicked() {
                let n = window_mgr::minimize_all();
                *status = format!("Minimized {n} windows");
            }
            if ui.button(format!("Restore Hidden ({})", window_mgr::hidden_count())).clicked() {
                let n = window_mgr::restore_all_hidden();
                state.windows = window_mgr::list_windows();
                *status = format!("Restored {n} hidden windows");
            }
            if ui.button("Toggle Desktop Icons").clicked() {
                let vis = shell_ops::toggle_desktop_icons();
                *status = format!("Desktop icons visible: {vis}");
            }
            if ui.button("Save Icons").clicked() {
                match shell_ops::save_desktop_icon_layout() {
                    Ok(n) => *status = format!("Saved {n} desktop icon positions"),
                    Err(e) => *status = e,
                }
            }
            if ui.button("Restore Icons").clicked() {
                match shell_ops::restore_desktop_icon_layout() {
                    Ok(n) => *status = format!("Restored {n} desktop icon positions"),
                    Err(e) => *status = e,
                }
            }
            ui.separator();
            ui.label("Workspaces:");
            let cur_ws = desktops::current_workspace();
            for ws in 1..=4 {
                if ui.selectable_label(cur_ws == ws, format!("D{ws}")).clicked() {
                    desktops::switch_workspace(ws);
                    *status = format!("Switched to Workspace {ws}");
                }
            }
            if ui.button("Isolated Desk").clicked() {
                match desktops::open_isolated_desktop("OmniDesk2") {
                    Ok(_) => *status = "Opened isolated desktop".into(),
                    Err(e) => *status = e,
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Filter:");
            ui.add(egui::TextEdit::singleline(&mut state.filter).desired_width(200.0));
            ui.label("Glass Alpha:");
            ui.add(egui::Slider::new(&mut state.alpha_slider, 40..=255));
        });
    });

    ui.add_space(6.0);
    let filt = state.filter.to_lowercase();
    card_frame(theme).show(ui, |ui| {
        for w in &state.windows {
            if !filt.is_empty() && !w.title.to_lowercase().contains(&filt) {
                continue;
            }
            ui.horizontal(|ui| {
                if ui.button("Focus").clicked() { window_mgr::focus_window(w.hwnd); }
                if ui.button(if w.topmost { "Unpin" } else { "Pin" }).clicked() {
                    let p = window_mgr::toggle_pin(w.hwnd);
                    *status = format!("Pin '{}' -> {p}", w.title);
                }
                if ui.button("Roll").clicked() {
                    let r = window_mgr::toggle_roll(w.hwnd);
                    *status = format!("Roll '{}' -> {r}", w.title);
                }
                if ui.button("Glass").clicked() {
                    window_mgr::set_opacity(w.hwnd, state.alpha_slider);
                }
                if ui.button("Solid").clicked() { window_mgr::set_opacity(w.hwnd, 255); }
                if ui.button("Resize").clicked() { window_mgr::force_resizable(w.hwnd); }
                if ui.button("1280x720").clicked() { window_mgr::resize_preset(w.hwnd, 1280, 720); }
                if ui.button("Hide").clicked() { window_mgr::hide_window(w.hwnd); }
                if ui.button("->D2").clicked() {
                    desktops::assign_window_workspace(w.hwnd, 2);
                    *status = format!("Assigned '{}' to Workspace 2", w.title);
                }
                ui.label(RichText::new(&w.title).size(11.5).color(if w.topmost { theme.accent2 } else { theme.text }));
            });
        }
    });
}
