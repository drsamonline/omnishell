#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use omnishell::core::calc::eval_expr;
use omnishell::core::config::OmniConfig;
use omnishell::core::search::{find_files, SearchHit};
use omnishell::core::theme::{apply_winrust_style, card_frame, get_theme};
use omnishell::win32;

struct SearchPopup {
    config: OmniConfig,
    query: String,
    calc_out: String,
    hits: Vec<SearchHit>,
    root: String,
    focused_once: bool,
    test_mode: bool,
}

impl SearchPopup {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = OmniConfig::load();
        apply_winrust_style(&cc.egui_ctx, get_theme(&config.theme_id));
        Self {
            config,
            query: String::new(),
            calc_out: String::new(),
            hits: Vec::new(),
            root: std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into()),
            focused_once: false,
            test_mode: std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1"),
        }
    }
}

impl eframe::App for SearchPopup {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.test_mode || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let theme = get_theme(&self.config.theme_id);
        apply_winrust_style(ctx, theme);

        egui::CentralPanel::default().show(ctx, |ui| {
            card_frame(theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("OmniSearch").strong().color(theme.accent2));
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .desired_width(430.0)
                            .hint_text("Math (2+2*2), HotWord (cmd), text:<phrase>, or filename..."),
                    );
                    if !self.focused_once {
                        resp.request_focus();
                        self.focused_once = true;
                    }
                    if resp.changed() {
                        let q = self.query.trim();
                        self.calc_out = eval_expr(q).map(|v| format!("= {v}")).unwrap_or_default();
                    }
                    if ui.button("Go").clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        let q = self.query.trim().to_string();
                        if let Some(hw) = self.config.hotwords.iter().find(|h| h.keyword.eq_ignore_ascii_case(&q)) {
                            let _ = win32::hotkeys::launch_target(&hw.target, &hw.args);
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        } else if !q.is_empty() {
                            self.hits = find_files(std::path::Path::new(&self.root), &q, 40);
                        }
                    }
                });
                if !self.calc_out.is_empty() {
                    ui.label(egui::RichText::new(&self.calc_out).size(18.0).strong().color(theme.ok));
                }
            });

            if !self.hits.is_empty() {
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for h in &self.hits {
                        ui.horizontal(|ui| {
                            if ui.button("Open").clicked() {
                                let _ = win32::hotkeys::launch_target("explorer.exe", &h.path.to_string_lossy());
                            }
                            ui.label(h.path.to_string_lossy().as_ref());
                        });
                    }
                });
            }
        });
    }
}

fn main() {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([620.0, 360.0])
            .with_always_on_top()
            .with_title("OmniShell Search"),
        ..Default::default()
    };
    let _ = eframe::run_native("OmniSearch", opts, Box::new(|cc| Ok(Box::new(SearchPopup::new(cc)))));
}
