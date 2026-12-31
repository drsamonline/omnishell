#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use omnishell::core::config::OmniConfig;
use omnishell::core::theme::{apply_winrust_style, get_theme};
use omnishell::ui::tab_files::{self, FilesState};

struct FilesApp {
    config: OmniConfig,
    state: FilesState,
    status: String,
    test_mode: bool,
}

impl FilesApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = OmniConfig::load();
        apply_winrust_style(&cc.egui_ctx, get_theme(&config.theme_id));
        Self {
            config,
            state: FilesState::default(),
            status: "OmniShell Explorer Ready".into(),
            test_mode: std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1"),
        }
    }
}

impl eframe::App for FilesApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.test_mode {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let theme = get_theme(&self.config.theme_id);
        apply_winrust_style(ctx, theme);
        egui::TopBottomPanel::bottom("files_status").exact_height(22.0).show(ctx, |ui| {
            ui.label(egui::RichText::new(&self.status).size(11.0).color(theme.muted));
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                tab_files::ui(ui, &mut self.config, &mut self.state, &mut self.status, theme);
            });
        });
    }
}

fn main() {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([920.0, 580.0])
            .with_title("OmniShell Explorer (1/2/4-Pane + ZIP + X-Find)"),
        ..Default::default()
    };
    let _ = eframe::run_native("OmniFiles", opts, Box::new(|cc| Ok(Box::new(FilesApp::new(cc)))));
}
