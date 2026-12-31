use crate::core::calc::eval_expr;
use crate::core::theme::{card_frame, OmniTheme};
use crate::services::net_tools;
use crate::win32::system;
use egui::RichText;

#[derive(PartialEq, Eq)]
pub enum SysSubMode {
    TaskMgr,
    DrivesStartup,
    WinTools,
    SwazzNet,
}

pub struct SystemState {
    pub mode: SysSubMode,
    pub procs: Vec<(u32, String)>,
    pub proc_filter: String,
    pub drives: Vec<(String, f64, f64)>,
    pub startup_items: Vec<(String, String)>,
    pub notepad_text: String,
    pub notepad_path: String,
    pub calc_in: String,
    pub calc_out: String,
    pub ping_host: String,
    pub ping_port: u16,
    pub net_out: String,
    pub hash_in: String,
    pub hash_file_path: String,
    pub hash_out: String,
}

impl Default for SystemState {
    fn default() -> Self {
        Self {
            mode: SysSubMode::TaskMgr,
            procs: system::list_processes(),
            proc_filter: String::new(),
            drives: system::list_drives_gb(),
            startup_items: system::list_startup_entries(),
            notepad_text: String::new(),
            notepad_path: std::env::temp_dir().join("omnishell_note.txt").to_string_lossy().to_string(),
            calc_in: "2+2*2".into(),
            calc_out: "6".into(),
            ping_host: "1.1.1.1".into(),
            ping_port: 443,
            net_out: String::new(),
            hash_in: String::new(),
            hash_file_path: String::new(),
            hash_out: String::new(),
        }
    }
}

pub fn ui(ui: &mut egui::Ui, state: &mut SystemState, status: &mut String, theme: &OmniTheme) {
    ui.label(RichText::new("Task Manager & WinTools").size(19.0).strong().color(theme.text));
    ui.label(RichText::new("Process control, RAM trim, drive storage, startup apps, Notepad, Calc, and SWAZZ Net.").size(12.0).color(theme.muted));
    ui.add_space(6.0);

    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut state.mode, SysSubMode::TaskMgr, "Task Manager");
        ui.selectable_value(&mut state.mode, SysSubMode::DrivesStartup, "Drives & Startup");
        ui.selectable_value(&mut state.mode, SysSubMode::WinTools, "WinTools (Pad/Calc)");
        ui.selectable_value(&mut state.mode, SysSubMode::SwazzNet, "SWAZZ Net & Hash");
    });
    ui.add_space(6.0);

    match state.mode {
        SysSubMode::TaskMgr => {
            card_frame(theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Refresh Procs").clicked() {
                        state.procs = system::list_processes();
                        *status = format!("Refreshed {} processes", state.procs.len());
                    }
                    ui.add(egui::TextEdit::singleline(&mut state.proc_filter).desired_width(220.0).hint_text("Filter process..."));
                    if ui.button("Trim Friendly RAM").clicked() {
                        let mut n = 0;
                        for (pid, _) in state.procs.iter().take(40) {
                            if system::trim_working_set(*pid) { n += 1; }
                        }
                        *status = format!("Trimmed working set on {n} processes");
                    }
                });
                ui.separator();
                let filt = state.proc_filter.to_lowercase();
                let mut killed_pid = None;
                for (pid, name) in &state.procs {
                    if !filt.is_empty() && !name.to_lowercase().contains(&filt) { continue; }
                    ui.horizontal(|ui| {
                        if ui.button("Trim").clicked() { system::trim_working_set(*pid); }
                        if ui.button("Eco").clicked() {
                            system::set_efficiency_mode(*pid, true);
                            *status = format!("Efficiency mode -> {name} ({pid})");
                        }
                        if ui.button("Kill").clicked() && system::kill_process(*pid) {
                            killed_pid = Some(*pid);
                            *status = format!("Terminated {name} ({pid})");
                        }
                        ui.label(RichText::new(format!("[{pid}] {name}")).size(11.5));
                    });
                }
                if let Some(kp) = killed_pid { state.procs.retain(|(p, _)| *p != kp); }
            });
        }
        SysSubMode::DrivesStartup => {
            card_frame(theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Mounted Drives").strong().color(theme.accent2));
                    if ui.button("Refresh").clicked() {
                        state.drives = system::list_drives_gb();
                        state.startup_items = system::list_startup_entries();
                    }
                });
                for (drv, free, total) in &state.drives {
                    let used = (total - free).max(0.0);
                    let frac = if *total > 0.0 { (used / total) as f32 } else { 0.0 };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(drv).strong());
                        ui.add(egui::ProgressBar::new(frac).desired_width(260.0).text(format!("{used:.1} / {total:.1} GB ({free:.1} GB free)")));
                    });
                }
                ui.separator();
                ui.label(RichText::new("Startup Entries (HKCU Run)").strong().color(theme.accent2));
                for (k, v) in &state.startup_items {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(k).strong().color(theme.accent2));
                        ui.label(v);
                    });
                }
            });
        }
        SysSubMode::WinTools => {
            ui.columns(2, |cols| {
                card_frame(theme).show(&mut cols[0], |ui| {
                    ui.label(RichText::new("WinTools Quick Notepad").strong().color(theme.accent2));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut state.notepad_path).desired_width(180.0));
                        if ui.button("Save").clicked() {
                            match std::fs::write(&state.notepad_path, &state.notepad_text) {
                                Ok(_) => *status = format!("Saved note -> {}", state.notepad_path),
                                Err(e) => *status = format!("Save error: {e}"),
                            }
                        }
                        if ui.button("Load").clicked() {
                            if let Ok(t) = std::fs::read_to_string(&state.notepad_path) {
                                state.notepad_text = t;
                            }
                        }
                    });
                    ui.add(egui::TextEdit::multiline(&mut state.notepad_text).desired_rows(12).desired_width(f32::INFINITY));
                });
                card_frame(theme).show(&mut cols[1], |ui| {
                    ui.label(RichText::new("WinTools Calculator").strong().color(theme.accent2));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut state.calc_in).desired_width(180.0));
                        if ui.button("=").clicked() {
                            state.calc_out = eval_expr(&state.calc_in).map(|v| v.to_string()).unwrap_or_else(|e| e);
                        }
                    });
                    ui.label(RichText::new(&state.calc_out).size(20.0).strong().color(theme.ok));
                });
            });
        }
        SysSubMode::SwazzNet => {
            card_frame(theme).show(ui, |ui| {
                ui.label(RichText::new("SWAZZ Network & Hash Toolkit").strong().color(theme.accent2));
                ui.horizontal(|ui| {
                    ui.label("Host:");
                    ui.add(egui::TextEdit::singleline(&mut state.ping_host).desired_width(180.0));
                    ui.label("Port:");
                    ui.add(egui::DragValue::new(&mut state.ping_port).range(1..=65535));
                    if ui.button("TCP Ping").clicked() {
                        state.net_out = match net_tools::tcp_ping(&state.ping_host, state.ping_port, 1500) {
                            Ok(ms) => format!("Connected to {}:{} in {ms} ms", state.ping_host, state.ping_port),
                            Err(e) => format!("Ping failed: {e}"),
                        };
                    }
                    if ui.button("DNS Resolve").clicked() {
                        state.net_out = match net_tools::resolve_dns(&state.ping_host) {
                            Ok(ips) => format!("IPs: {}", ips.join(", ")),
                            Err(e) => format!("DNS error: {e}"),
                        };
                    }
                    if ui.button("Port Scan").clicked() {
                        let open = net_tools::scan_common_ports(&state.ping_host);
                        state.net_out = if open.is_empty() {
                            "No common ports open".into()
                        } else {
                            format!("Open ports: {:?}", open)
                        };
                    }
                    if ui.button("Gen GUID").clicked() {
                        state.hash_out = net_tools::pseudo_guid();
                    }
                });
                if !state.net_out.is_empty() { ui.label(RichText::new(&state.net_out).color(theme.ok)); }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("SHA-256 Text:");
                    ui.add(egui::TextEdit::singleline(&mut state.hash_in).desired_width(240.0));
                    if ui.button("Hash Text").clicked() { state.hash_out = net_tools::sha256_text(&state.hash_in); }
                });
                ui.horizontal(|ui| {
                    ui.label("SHA-256 File:");
                    ui.add(egui::TextEdit::singleline(&mut state.hash_file_path).desired_width(240.0));
                    if ui.button("Hash File").clicked() {
                        state.hash_out = net_tools::sha256_file(std::path::Path::new(&state.hash_file_path)).unwrap_or_else(|e| e);
                    }
                });
                if !state.hash_out.is_empty() { ui.label(RichText::new(&state.hash_out).monospace().size(11.0)); }
            });
        }
    }
}
