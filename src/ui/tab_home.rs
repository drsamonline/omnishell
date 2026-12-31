use crate::core::config::OmniConfig;
use crate::core::theme::{card_frame, OmniTheme};
use crate::ui::app::ActiveTab;
use crate::ui::widgets::{launch_sibling, setting_toggle_row, toggle_switch};
use crate::win32::sys_replace::{set_boot_autostart, set_ifeo_replace};
use egui::RichText;

pub fn ui(
    ui: &mut egui::Ui,
    config: &mut OmniConfig,
    tab: &mut ActiveTab,
    radial_open: &mut bool,
    status: &mut String,
    theme: &OmniTheme,
) {
    ui.label(RichText::new("Overview").size(20.0).strong().color(theme.text));
    ui.label(RichText::new("Each tool can run as its own standalone window or inside this hub. Toggle non-essential features anytime.").size(12.0).color(theme.muted));
    ui.add_space(8.0);

    ui.columns(2, |cols| {
        app_card(
            &mut cols[0], "Quick Search Popup", "Ctrl+Alt+Space · Instant math, HotWords, file search.",
            None, "omnishell-search.exe", ActiveTab::Launcher, tab, status, theme,
        );
        cols[0].add_space(6.0);
        app_card(
            &mut cols[0], "Files & Disk Map", "Ctrl+Alt+E · 1/2/4-pane explorer, X-Find, ZIP, Folder Icons.",
            Some(&mut config.features.files), "omnishell-files.exe", ActiveTab::Files, tab, status, theme,
        );
        cols[0].add_space(6.0);
        app_card(
            &mut cols[0], "Task Manager & WinTools", "Ctrl+Alt+M · Processes, RAM trim, Drives, Notepad, Calc, Ping.",
            Some(&mut config.features.taskmgr), "omnishell-taskmgr.exe", ActiveTab::System, tab, status, theme,
        );

        app_card(
            &mut cols[1], "Windows & Workspaces", "Ctrl+Alt+W · Pin, Roll, Glass, Force-Resize, 4 Workspaces.",
            Some(&mut config.features.winmgr), "omnishell-winmgr.exe", ActiveTab::Windows, tab, status, theme,
        );
        cols[1].add_space(6.0);
        app_card(
            &mut cols[1], "Display, Keep-Awake & Media", "Night Light Kelvin, Sleep guard, Snap/Burst, PhotoView, Audio.",
            Some(&mut config.features.display), "omnishell-tools.exe", ActiveTab::Display, tab, status, theme,
        );
        cols[1].add_space(6.0);

        card_frame(theme).show(&mut cols[1], |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Radial Circle Launcher").size(13.0).strong().color(theme.accent2));
                    ui.label(RichText::new("Ctrl+Space · Circular quick-action ring.").size(11.0).color(theme.muted));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut config.features.radial, theme).changed() {
                        let _ = config.save();
                    }
                    if config.features.radial && ui.button("Pop Ring").clicked() {
                        *radial_open = true;
                    }
                });
            });
        });
    });

    ui.add_space(10.0);
    card_frame(theme).show(ui, |ui| {
        ui.label(RichText::new("Background Service, Boot & Windows Defaults").size(14.0).strong().color(theme.accent2));
        ui.add_space(6.0);

        if setting_toggle_row(ui, "Start Tray Worker on Windows Boot", "Runs lightweight background service (~2 MB RAM) with global hotkeys.", &mut config.run_on_boot, theme) {
            match set_boot_autostart(config.run_on_boot) {
                Ok(_) => { let _ = config.save(); *status = format!("Boot autostart -> {}", config.run_on_boot); }
                Err(e) => { config.run_on_boot = !config.run_on_boot; *status = e; }
            }
        }
        ui.separator();
        if setting_toggle_row(ui, "Boss / Panic Key (Ctrl+Alt+P)", "Instantly mute audio and minimize all open windows.", &mut config.features.panic_widget, theme) {
            let _ = config.save();
        }
        ui.separator();

        ui.horizontal_wrapped(|ui| {
            if ui.button("Start Tray Worker Now").clicked() {
                match launch_sibling("omnishell-tray.exe", None) {
                    Ok(_) => *status = "Tray Worker & Titlebar Overlay started".into(),
                    Err(e) => *status = e,
                }
            }
            ui.separator();
            ui.label(RichText::new("Replace Windows Default (Admin):").size(11.5).color(theme.muted));
            let mut dirty = false;
            for (exe, flag, label) in [
                ("taskmgr.exe", &mut config.replace_taskmgr, "TaskMgr"),
                ("notepad.exe", &mut config.replace_notepad, "Notepad"),
                ("calc.exe", &mut config.replace_calc, "Calc"),
            ] {
                ui.label(label);
                if toggle_switch(ui, flag, theme).changed() {
                    match set_ifeo_replace(exe, *flag, &mut config.ifeo_backups) {
                        Ok(_) => { dirty = true; *status = format!("{label} default -> {}", if *flag { "OmniShell" } else { "Windows" }); }
                        Err(e) => { *flag = !*flag; *status = e; }
                    }
                }
            }
            if dirty { let _ = config.save(); }
            if ui.button("Restore All Defaults").clicked() {
                let _ = set_boot_autostart(false);
                let _ = set_ifeo_replace("taskmgr.exe", false, &mut config.ifeo_backups);
                let _ = set_ifeo_replace("notepad.exe", false, &mut config.ifeo_backups);
                let _ = set_ifeo_replace("calc.exe", false, &mut config.ifeo_backups);
                config.run_on_boot = false;
                config.replace_taskmgr = false;
                config.replace_notepad = false;
                config.replace_calc = false;
                let _ = config.save();
                *status = "Restored all Windows defaults".into();
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn app_card(
    ui: &mut egui::Ui,
    title: &str,
    desc: &str,
    enabled: Option<&mut bool>,
    bin_name: &str,
    target_tab: ActiveTab,
    active_tab: &mut ActiveTab,
    status: &mut String,
    theme: &OmniTheme,
) {
    card_frame(theme).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(13.0).strong().color(theme.accent2));
                ui.label(RichText::new(desc).size(11.0).color(theme.muted));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let is_on = enabled.as_deref().copied().unwrap_or(true);
                if let Some(flag) = enabled {
                    if toggle_switch(ui, flag, theme).changed() {
                        *status = format!("{title} -> {}", if *flag { "Enabled" } else { "Disabled" });
                    }
                }
                if is_on {
                    if ui.button("Window").clicked() {
                        if let Err(e) = launch_sibling(bin_name, None) {
                            *status = format!("Launch {bin_name}: {e}");
                        }
                    }
                    if ui.button("Open").clicked() {
                        *active_tab = target_tab;
                    }
                }
            });
        });
    });
}
