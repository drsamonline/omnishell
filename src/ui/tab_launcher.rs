use crate::core::calc::eval_expr;
use crate::core::config::OmniConfig;
use crate::core::search::{find_files, SearchHit};
use crate::core::theme::{card_frame, OmniTheme};
use crate::win32;
use egui::RichText;

#[derive(Default)]
pub struct LauncherState {
    pub query: String,
    pub calc_result: String,
    pub search_root: String,
    pub hits: Vec<SearchHit>,
    pub show_add_forms: bool,
    pub new_hw_key: String,
    pub new_hw_target: String,
    pub new_tb_group: String,
    pub new_tb_name: String,
    pub new_tb_path: String,
}

pub fn ui(
    ui: &mut egui::Ui,
    config: &mut OmniConfig,
    state: &mut LauncherState,
    status: &mut String,
    theme: &OmniTheme,
) {
    if state.search_root.is_empty() {
        state.search_root = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
    }

    ui.horizontal(|ui| {
        ui.label(RichText::new("Command Launcher").size(19.0).strong().color(theme.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.toggle_value(&mut state.show_add_forms, "+ Add Shortcut / HotWord");
        });
    });
    ui.label(RichText::new("Run math expressions, HotWords, or search files instantly.").size(12.0).color(theme.muted));
    ui.add_space(8.0);

    card_frame(theme).show(ui, |ui| {
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .desired_width(420.0)
                    .hint_text("Type math (2+2*2), hotword (cmd), or filename..."),
            );
            if ui.button("Run / Eval").clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                let q = state.query.trim().to_string();
                if let Ok(val) = eval_expr(&q) {
                    state.calc_result = format!("= {val}");
                    *status = format!("Calc: {q} = {val}");
                } else if let Some(hw) = config.hotwords.iter().find(|h| h.keyword.eq_ignore_ascii_case(&q)) {
                    match win32::hotkeys::launch_target(&hw.target, &hw.args) {
                        Ok(_) => *status = format!("Launched HotWord '{}'", hw.keyword),
                        Err(e) => *status = format!("Launch error: {e}"),
                    }
                } else {
                    state.hits = find_files(std::path::Path::new(&state.search_root), &q, 60);
                    *status = format!("Found {} matches for '{q}'", state.hits.len());
                }
            }
            if !state.calc_result.is_empty() {
                ui.label(RichText::new(&state.calc_result).size(15.0).strong().color(theme.accent2));
            }
        });
    });

    ui.add_space(8.0);
    ui.columns(2, |cols| {
        card_frame(theme).show(&mut cols[0], |ui| {
            ui.label(RichText::new("Toolbox Quick-Launchers").strong().color(theme.accent2));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for item in &config.toolbox {
                    if ui.button(format!("[{}] {}", item.group, item.name)).clicked() {
                        match win32::hotkeys::launch_target(&item.path, &item.args) {
                            Ok(_) => *status = format!("Launched {}", item.name),
                            Err(e) => *status = format!("Failed {}: {e}", item.name),
                        }
                    }
                }
            });
            if state.show_add_forms {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut state.new_tb_group).desired_width(60.0).hint_text("Group"));
                    ui.add(egui::TextEdit::singleline(&mut state.new_tb_name).desired_width(80.0).hint_text("Name"));
                    ui.add(egui::TextEdit::singleline(&mut state.new_tb_path).desired_width(110.0).hint_text("Exe/URL"));
                    if ui.button("Add").clicked() && !state.new_tb_name.is_empty() && !state.new_tb_path.is_empty() {
                        config.toolbox.push(crate::core::config::ToolboxItem {
                            group: if state.new_tb_group.is_empty() { "General".into() } else { state.new_tb_group.clone() },
                            name: state.new_tb_name.clone(),
                            path: state.new_tb_path.clone(),
                            args: String::new(),
                        });
                        let _ = config.save();
                        state.new_tb_name.clear();
                        state.new_tb_path.clear();
                    }
                });
            }
        });

        card_frame(theme).show(&mut cols[1], |ui| {
            ui.label(RichText::new("HotWords (Keyword Triggers)").strong().color(theme.accent2));
            ui.add_space(4.0);
            for hw in &config.hotwords {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&hw.keyword).strong().color(theme.ok));
                    ui.label("->");
                    ui.label(&hw.target);
                });
            }
            if state.show_add_forms {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut state.new_hw_key).desired_width(70.0).hint_text("Keyword"));
                    ui.add(egui::TextEdit::singleline(&mut state.new_hw_target).desired_width(140.0).hint_text("Exe / URL"));
                    if ui.button("Add").clicked() && !state.new_hw_key.is_empty() && !state.new_hw_target.is_empty() {
                        config.hotwords.push(crate::core::config::HotWord {
                            keyword: state.new_hw_key.clone(),
                            target: state.new_hw_target.clone(),
                            args: String::new(),
                        });
                        let _ = config.save();
                        state.new_hw_key.clear();
                        state.new_hw_target.clear();
                    }
                });
            }
        });
    });

    if !state.hits.is_empty() {
        ui.add_space(8.0);
        card_frame(theme).show(ui, |ui| {
            ui.label(RichText::new(format!("Search Results ({})", state.hits.len())).strong().color(theme.accent2));
            for h in &state.hits {
                ui.horizontal(|ui| {
                    if ui.button("Open").clicked() {
                        let _ = win32::hotkeys::launch_target("explorer.exe", &h.path.to_string_lossy());
                    }
                    ui.label(h.path.to_string_lossy().as_ref());
                });
            }
        });
    }
}
