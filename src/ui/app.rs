use crate::core::config::OmniConfig;
use crate::core::theme::{apply_winrust_style, get_theme};
use crate::ui::radial::{show_radial_launcher, RadialAction};
use crate::ui::{
    tab_display, tab_files, tab_home, tab_launcher, tab_media, tab_settings, tab_system,
    tab_windows,
};
use crate::win32;
use egui::{Color32, RichText};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Home,
    Launcher,
    Files,
    Windows,
    Display,
    Media,
    System,
    Settings,
}

pub struct OmniApp {
    pub config: OmniConfig,
    pub tab: ActiveTab,
    pub nav_search: String,
    pub radial_open: bool,
    pub status: String,
    pub test_mode: bool,

    pub launcher_state: tab_launcher::LauncherState,
    pub files_state: tab_files::FilesState,
    pub windows_state: tab_windows::WindowsState,
    pub display_state: tab_display::DisplayState,
    pub media_state: tab_media::MediaState,
    pub system_state: tab_system::SystemState,
}

impl OmniApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial_tab: ActiveTab) -> Self {
        let config = OmniConfig::load();
        let theme = get_theme(&config.theme_id);
        apply_winrust_style(&cc.egui_ctx, theme);

        let test_mode = std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1")
            || std::env::var("GUI_TEST_MODE").as_deref() == Ok("1");

        Self {
            display_state: tab_display::DisplayState::from_config(&config),
            config,
            tab: initial_tab,
            nav_search: String::new(),
            radial_open: false,
            status: "Ready — Toggle any feature ON/OFF from Overview".into(),
            test_mode,
            launcher_state: tab_launcher::LauncherState::default(),
            files_state: tab_files::FilesState::default(),
            windows_state: tab_windows::WindowsState::refresh(),
            media_state: tab_media::MediaState::default(),
            system_state: tab_system::SystemState::default(),
        }
    }

    pub fn trigger_panic(&mut self) {
        if !self.config.features.panic_widget {
            self.status = "Boss/Panic feature is turned OFF in Overview".into();
            return;
        }
        win32::audio::set_mute(self.config.panic_mute_audio);
        let n = win32::window_mgr::minimize_all();
        if !self.config.panic_decoy_app.is_empty() {
            let _ = win32::hotkeys::launch_target(&self.config.panic_decoy_app, "");
        }
        self.status = format!("PANIC: minimized {n} windows, audio muted");
    }

    fn execute_radial(&mut self, act: RadialAction) {
        match act {
            RadialAction::QuickSearch => {
                self.tab = ActiveTab::Launcher;
                self.status = "Switched to Command Launcher".into();
            }
            RadialAction::PinActive => {
                if let Some(w) = win32::window_mgr::list_windows().into_iter().find(|w| !w.title.contains("OmniShell")) {
                    let pinned = win32::window_mgr::toggle_pin(w.hwnd);
                    self.status = format!("Pin '{}' -> {pinned}", w.title);
                }
            }
            RadialAction::RollActive => {
                if let Some(w) = win32::window_mgr::list_windows().into_iter().find(|w| !w.title.contains("OmniShell")) {
                    let rolled = win32::window_mgr::toggle_roll(w.hwnd);
                    self.status = format!("Roll '{}' -> {rolled}", w.title);
                }
            }
            RadialAction::Glass75 => {
                if let Some(w) = win32::window_mgr::list_windows().into_iter().find(|w| !w.title.contains("OmniShell")) {
                    win32::window_mgr::set_opacity(w.hwnd, 190);
                    self.status = format!("Set 75% Glass on '{}'", w.title);
                }
            }
            RadialAction::ToggleAwake => {
                self.config.keep_awake = !self.config.keep_awake;
                win32::power::set_keep_awake(self.config.keep_awake, self.config.block_screensaver, self.config.block_sleep);
                let _ = self.config.save();
                self.status = format!("Keep-Awake: {}", if self.config.keep_awake { "ON" } else { "OFF" });
            }
            RadialAction::NightLight => {
                self.config.kelvin = if self.config.kelvin > 4500 { 3400 } else { 6500 };
                win32::display::set_kelvin(self.config.kelvin, self.config.brightness_pct, self.config.invert_colors);
                let _ = self.config.save();
                self.status = format!("Screen Kelvin -> {}K", self.config.kelvin);
            }
            RadialAction::MinimizeAll => {
                let n = win32::window_mgr::minimize_all();
                self.status = format!("Minimized {n} windows");
            }
            RadialAction::Screenshot => {
                let out = std::env::temp_dir().join("omnishell_capture.png");
                match win32::capture::capture_screen_png(&out) {
                    Ok((w, h)) => self.status = format!("Captured {w}x{h} -> {}", out.display()),
                    Err(e) => self.status = format!("Capture error: {e}"),
                }
            }
            RadialAction::SwitchDesktop => {
                let next = if win32::desktops::current_workspace() == 1 { 2 } else { 1 };
                win32::desktops::switch_workspace(next);
                self.status = format!("Switched to Workspace {next}");
            }
            RadialAction::PanicBoss => self.trigger_panic(),
        }
    }
}

impl eframe::App for OmniApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.test_mode {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let theme = get_theme(&self.config.theme_id);
        apply_winrust_style(ctx, theme);

        if self.config.features.radial && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Space)) {
            self.radial_open = !self.radial_open;
        }

        // WinRust-inspired clean Left Sidebar
        egui::SidePanel::left("winrust_sidebar")
            .resizable(false)
            .exact_width(205.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                if ui.selectable_label(false, RichText::new("OmniShell").size(18.0).strong().color(theme.accent2)).clicked() {
                    self.tab = ActiveTab::Home;
                }
                ui.label(RichText::new("Unified Utility Suite").size(11.0).color(theme.muted));
                ui.add_space(6.0);

                ui.add(
                    egui::TextEdit::singleline(&mut self.nav_search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search tools..."),
                );
                ui.add_space(8.0);

                let q = self.nav_search.to_lowercase();
                let nav_items = [
                    (ActiveTab::Home, "Overview & Modules", "home overview modules boot", true),
                    (ActiveTab::Launcher, "Command & Calc", "launcher search calc hotword", true),
                    (ActiveTab::Files, "Files & Disk Map", "files explorer zip find folder", self.config.features.files),
                    (ActiveTab::Windows, "Windows & Desktops", "windows pin roll glass resize desktop", self.config.features.winmgr),
                    (ActiveTab::Display, "Display & Keep-Awake", "display night light kelvin awake wallpaper", self.config.features.display),
                    (ActiveTab::Media, "Capture & Media", "media screenshot photo audio music", self.config.features.capture || self.config.features.photo || self.config.features.audio),
                    (ActiveTab::System, "TaskMgr & WinTools", "system taskmgr process startup net ping hash", self.config.features.taskmgr),
                    (ActiveTab::Settings, "Settings & Privacy", "settings theme hotkeys panic privacy", true),
                ];

                for (t, label, keywords, enabled) in nav_items {
                    if !enabled {
                        continue;
                    }
                    if !q.is_empty() && !label.to_lowercase().contains(&q) && !keywords.contains(&q) {
                        continue;
                    }
                    let active = self.tab == t;
                    let fill = if active { theme.accent } else { Color32::TRANSPARENT };
                    let txt_col = if active { Color32::WHITE } else { theme.text };
                    let btn = egui::Button::new(RichText::new(label).size(12.5).color(txt_col))
                        .fill(fill)
                        .min_size(egui::vec2(182.0, 28.0));
                    if ui.add(btn).clicked() {
                        self.tab = t;
                    }
                }

                // Bottom quick-action strip inside sidebar
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if self.config.features.radial
                            && ui.add(egui::Button::new(RichText::new("Radial Ring").size(11.0)).fill(theme.accent.gamma_multiply(0.45))).clicked()
                        {
                            self.radial_open = !self.radial_open;
                        }
                        if self.config.features.panic_widget
                            && ui.add(egui::Button::new(RichText::new("PANIC").size(11.0).color(Color32::WHITE)).fill(theme.danger)).clicked()
                        {
                            self.trigger_panic();
                        }
                    });
                    if self.config.features.display {
                        let awake_lbl = if self.config.keep_awake { "Keep-Awake: ON" } else { "Keep-Awake: OFF" };
                        if ui.add(egui::Button::new(RichText::new(awake_lbl).size(11.0)).fill(if self.config.keep_awake { theme.ok } else { theme.card })).clicked() {
                            self.execute_radial(RadialAction::ToggleAwake);
                        }
                    }
                });
            });

        // Bottom clean status bar
        egui::TopBottomPanel::bottom("omni_status_bar")
            .exact_height(24.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new(&self.status).size(11.0).color(theme.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (used_mb, total_mb) = win32::system::memory_status_mb();
                        ui.label(
                            RichText::new(format!(
                                "WS {} | RAM {used_mb}/{total_mb} MB | {}K",
                                win32::desktops::current_workspace(),
                                self.config.kelvin
                            ))
                            .size(11.0)
                            .color(theme.accent2),
                        );
                    });
                });
            });

        // Spacious Central Panel
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                ActiveTab::Home => tab_home::ui(ui, &mut self.config, &mut self.tab, &mut self.radial_open, &mut self.status, theme),
                ActiveTab::Launcher => tab_launcher::ui(ui, &mut self.config, &mut self.launcher_state, &mut self.status, theme),
                ActiveTab::Files => tab_files::ui(ui, &mut self.config, &mut self.files_state, &mut self.status, theme),
                ActiveTab::Windows => tab_windows::ui(ui, &mut self.config, &mut self.windows_state, &mut self.status, theme),
                ActiveTab::Display => tab_display::ui(ui, &mut self.config, &mut self.display_state, &mut self.status, theme),
                ActiveTab::Media => tab_media::ui(ui, &mut self.media_state, &mut self.status, theme),
                ActiveTab::System => tab_system::ui(ui, &mut self.system_state, &mut self.status, theme),
                ActiveTab::Settings => tab_settings::ui(ui, &mut self.config, &mut self.status, theme),
            });
        });

        if self.config.features.radial {
            if let Some(act) = show_radial_launcher(ctx, &mut self.radial_open, theme) {
                self.execute_radial(act);
            }
        }
    }
}
