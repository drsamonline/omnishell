use crate::core::config::OmniConfig;
use crate::core::theme::{card_frame, OmniTheme};
use crate::ui::widgets::setting_toggle_row;
use crate::win32::{display, power};
use egui::RichText;

pub struct DisplayState {
    pub wallpaper_path: String,
    pub timer_minutes: u32,
}

impl DisplayState {
    pub fn from_config(_cfg: &OmniConfig) -> Self {
        Self {
            wallpaper_path: String::new(),
            timer_minutes: 60,
        }
    }
}

pub fn ui(
    ui: &mut egui::Ui,
    config: &mut OmniConfig,
    state: &mut DisplayState,
    status: &mut String,
    theme: &OmniTheme,
) {
    ui.label(RichText::new("Display & Keep-Awake").size(19.0).strong().color(theme.text));
    ui.label(RichText::new("Adjust screen Kelvin color temperature, prevent sleep/lock, and manage wallpapers.").size(12.0).color(theme.muted));
    ui.add_space(6.0);

    ui.columns(2, |cols| {
        card_frame(theme).show(&mut cols[0], |ui| {
            ui.label(RichText::new("Color Temperature & Brightness (Flux / Sunset)").strong().color(theme.accent2));
            ui.add_space(4.0);
            let mut changed = false;
            changed |= ui.add(egui::Slider::new(&mut config.kelvin, 1900..=6600).text("Kelvin")).changed();
            changed |= ui.add(egui::Slider::new(&mut config.brightness_pct, 20..=100).text("Brightness %")).changed();
            changed |= setting_toggle_row(ui, "Invert Display Colors", "High-contrast inverted gamma ramp.", &mut config.invert_colors, theme);
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (lbl, k) in [("Candle 2300K", 2300), ("Warm 3400K", 3400), ("Moon 4100K", 4100), ("Day 6500K", 6500)] {
                    if ui.button(lbl).clicked() { config.kelvin = k; changed = true; }
                }
            });
            if changed {
                let ok = display::set_kelvin(config.kelvin, config.brightness_pct, config.invert_colors);
                *status = format!("Gamma {}K @ {}% -> {ok}", config.kelvin, config.brightness_pct);
            }
        });

        card_frame(theme).show(&mut cols[1], |ui| {
            ui.label(RichText::new("Keep-Awake & Power Guard (Caffeine / Dont Sleep)").strong().color(theme.accent2));
            ui.add_space(4.0);
            if setting_toggle_row(ui, "Prevent Sleep & Screen Lock", "Keep display and system awake.", &mut config.keep_awake, theme) {
                power::set_keep_awake(config.keep_awake, config.block_screensaver, config.block_sleep);
                *status = format!("Keep-Awake: {}", config.keep_awake);
            }
            setting_toggle_row(ui, "Block Screensaver / Display Off", "Keep monitor powered on.", &mut config.block_screensaver, theme);
            setting_toggle_row(ui, "Block System Standby / Sleep", "Prevent idle sleep.", &mut config.block_sleep, theme);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Timer (min):");
                ui.add(egui::DragValue::new(&mut state.timer_minutes).range(1..=1440));
                if ui.button("Send F15 Pulse").clicked() {
                    power::pulse_f15();
                    *status = "Sent non-intrusive F15 keep-awake pulse".into();
                }
            });
        });
    });

    ui.add_space(8.0);
    card_frame(theme).show(ui, |ui| {
        ui.label(RichText::new("Wallpaper Studio & Slideshow (Spews / Lucidity)").strong().color(theme.accent2));
        ui.horizontal(|ui| {
            ui.label("Image Path:");
            ui.add(egui::TextEdit::singleline(&mut state.wallpaper_path).desired_width(320.0));
            if ui.button("Set Wallpaper").clicked() {
                let ok = display::set_wallpaper(&state.wallpaper_path);
                *status = format!("Set wallpaper -> {ok}");
            }
        });
        ui.horizontal(|ui| {
            ui.label("Slideshow Folder:");
            ui.add(egui::TextEdit::singleline(&mut config.wallpaper_folder).desired_width(240.0));
            ui.label("Interval (s):");
            ui.add(egui::DragValue::new(&mut config.wallpaper_interval_sec).range(10..=86400));
            if ui.button("Next Wallpaper").clicked() {
                if let Ok(rd) = std::fs::read_dir(&config.wallpaper_folder) {
                    if let Some(first) = rd.filter_map(|e| e.ok()).find(|e| {
                        let s = e.file_name().to_string_lossy().to_lowercase();
                        s.ends_with(".jpg") || s.ends_with(".png") || s.ends_with(".bmp")
                    }) {
                        let p = first.path().to_string_lossy().to_string();
                        display::set_wallpaper(&p);
                        *status = format!("Applied wallpaper: {p}");
                    }
                }
            }
        });
    });
}
