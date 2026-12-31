#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use omnishell::core::config::OmniConfig;
use omnishell::core::theme::{apply_winrust_style, get_theme};
use omnishell::ui::tab_display::{self, DisplayState};
use omnishell::ui::tab_media::{self, MediaState};

struct ToolsApp {
    config: OmniConfig,
    display: DisplayState,
    media: MediaState,
    show_media: bool,
    status: String,
    test_mode: bool,
}

impl ToolsApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = OmniConfig::load();
        apply_winrust_style(&cc.egui_ctx, get_theme(&config.theme_id));
        Self {
            display: DisplayState::from_config(&config),
            config,
            media: MediaState::default(),
            show_media: false,
            status: "OmniShell Display & Media Studio".into(),
            test_mode: std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1"),
        }
    }
}

impl eframe::App for ToolsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.test_mode {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let theme = get_theme(&self.config.theme_id);
        apply_winrust_style(ctx, theme);
        egui::TopBottomPanel::top("tools_top").exact_height(32.0).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.selectable_value(&mut self.show_media, false, "Display & Keep-Awake");
                ui.selectable_value(&mut self.show_media, true, "Capture, Photos & Audio");
            });
        });
        egui::TopBottomPanel::bottom("tools_status").exact_height(22.0).show(ctx, |ui| {
            ui.label(egui::RichText::new(&self.status).size(11.0).color(theme.muted));
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.show_media {
                    tab_media::ui(ui, &mut self.media, &mut self.status, theme);
                } else {
                    tab_display::ui(ui, &mut self.config, &mut self.display, &mut self.status, theme);
                }
            });
        });
    }
}

fn main() {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([840.0, 560.0])
            .with_title("OmniShell Display & Media Studio"),
        ..Default::default()
    };
    let _ = eframe::run_native("OmniTools", opts, Box::new(|cc| Ok(Box::new(ToolsApp::new(cc)))));
}
