#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use omnishell::core::config::OmniConfig;
use omnishell::core::theme::{apply_winrust_style, get_theme};
use omnishell::ui::tab_windows::{self, WindowsState};

struct WinMgrApp {
    config: OmniConfig,
    state: WindowsState,
    status: String,
    test_mode: bool,
}

impl WinMgrApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = OmniConfig::load();
        apply_winrust_style(&cc.egui_ctx, get_theme(&config.theme_id));
        Self {
            config,
            state: WindowsState::refresh(),
            status: "OmniShell Window Manager Ready".into(),
            test_mode: std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1"),
        }
    }
}

impl eframe::App for WinMgrApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.test_mode {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let theme = get_theme(&self.config.theme_id);
        apply_winrust_style(ctx, theme);
        egui::TopBottomPanel::bottom("wm_status").exact_height(22.0).show(ctx, |ui| {
            ui.label(egui::RichText::new(&self.status).size(11.0).color(theme.muted));
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                tab_windows::ui(ui, &mut self.config, &mut self.state, &mut self.status, theme);
            });
        });
    }
}

fn main() {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([840.0, 540.0])
            .with_title("OmniShell Window & Workspace Manager"),
        ..Default::default()
    };
    let _ = eframe::run_native("OmniWinMgr", opts, Box::new(|cc| Ok(Box::new(WinMgrApp::new(cc)))));
}
