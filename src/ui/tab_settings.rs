use crate::core::config::OmniConfig;
use crate::core::theme::{card_frame, OmniTheme, THEMES};
use crate::ui::widgets::setting_toggle_row;
use egui::RichText;

pub fn ui(ui: &mut egui::Ui, config: &mut OmniConfig, status: &mut String, theme: &OmniTheme) {
    ui.label(RichText::new("Settings & Personalization").size(19.0).strong().color(theme.text));
    ui.label(RichText::new("Choose a WinRust style, customize global hotkeys, and configure Boss/Panic behavior.").size(12.0).color(theme.muted));
    ui.add_space(6.0);

    ui.columns(2, |cols| {
        card_frame(theme).show(&mut cols[0], |ui| {
            ui.label(RichText::new("WinRust Styles & Themes").strong().color(theme.accent2));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for t in THEMES {
                    let sel = config.theme_id == t.id;
                    if ui.selectable_label(sel, t.name).clicked() {
                        config.theme_id = t.id.to_string();
                        let _ = config.save();
                        *status = format!("Theme -> {}", t.name);
                    }
                }
            });
            ui.separator();
            ui.label(RichText::new("Global Hotkeys (Active in Tray Worker)").strong().color(theme.accent2));
            for hk in &mut config.hotkeys {
                ui.horizontal(|ui| {
                    ui.label(&hk.label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::TextEdit::singleline(&mut hk.combo).desired_width(110.0));
                    });
                });
            }
        });

        card_frame(theme).show(&mut cols[1], |ui| {
            ui.label(RichText::new("Boss / Panic Key (Dont Panic)").strong().color(theme.accent2));
            ui.add_space(4.0);
            setting_toggle_row(ui, "Mute Master Volume on Panic", "Instantly mutes system audio on Boss key.", &mut config.panic_mute_audio, theme);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Decoy App:");
                ui.add(egui::TextEdit::singleline(&mut config.panic_decoy_app).desired_width(180.0));
            });
            if ui.button("Clear Temp Files (%TEMP%/*.tmp)").clicked() {
                let mut removed = 0usize;
                if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
                    for e in rd.filter_map(|x| x.ok()) {
                        let p = e.path();
                        if p.extension().and_then(|s| s.to_str()) == Some("tmp") && std::fs::remove_file(&p).is_ok() {
                            removed += 1;
                        }
                    }
                }
                *status = format!("Cleaned {removed} temporary .tmp files");
            }
            ui.separator();
            if ui.button("Save All Settings").clicked() {
                match config.save() {
                    Ok(_) => *status = format!("Saved config to {}", OmniConfig::config_path().display()),
                    Err(e) => *status = format!("Save error: {e}"),
                }
            }
        });
    });
}
