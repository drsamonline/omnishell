use crate::core::archive::{extract_zip, list_zip, pack_zip};
use crate::core::config::OmniConfig;
use crate::core::search::{find_files, folder_usage, SearchHit};
use crate::core::theme::{card_frame, OmniTheme};
use crate::win32::shell_ops::{reset_folder_icon, set_folder_icon};
use egui::RichText;
use std::path::{Path, PathBuf};

pub struct Pane {
    pub path: String,
    pub filter: String,
    pub selected: Option<PathBuf>,
    pub entries: Vec<(String, u64, bool)>,
}

impl Default for Pane {
    fn default() -> Self {
        let p = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
        let mut s = Self {
            path: p,
            filter: String::new(),
            selected: None,
            entries: Vec::new(),
        };
        s.reload();
        s
    }
}

impl Pane {
    pub fn reload(&mut self) {
        self.entries.clear();
        if let Ok(rd) = std::fs::read_dir(&self.path) {
            for e in rd.filter_map(|x| x.ok()) {
                let name = e.file_name().to_string_lossy().to_string();
                let meta = e.metadata().ok();
                let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let sz = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                self.entries.push((name, sz, is_dir));
            }
        }
        self.entries.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    }
}

#[derive(PartialEq, Eq)]
pub enum FileSubMode {
    Panes,
    XFind,
    DiskMap,
    ZipTool,
    FolderIcon,
}

pub struct FilesState {
    pub mode: FileSubMode,
    pub panes: [Pane; 4],
    pub new_dir_name: String,
    pub find_query: String,
    pub find_hits: Vec<SearchHit>,
    pub disk_items: Vec<(String, u64, bool)>,
    pub zip_src: String,
    pub zip_dst: String,
    pub zip_list: Vec<String>,
    pub icon_folder: String,
    pub icon_file: String,
    pub icon_index: i32,
}

impl Default for FilesState {
    fn default() -> Self {
        Self {
            mode: FileSubMode::Panes,
            panes: [Pane::default(), Pane::default(), Pane::default(), Pane::default()],
            new_dir_name: String::new(),
            find_query: String::new(),
            find_hits: Vec::new(),
            disk_items: Vec::new(),
            zip_src: String::new(),
            zip_dst: String::new(),
            zip_list: Vec::new(),
            icon_folder: String::new(),
            icon_file: "C:\\Windows\\System32\\shell32.dll".into(),
            icon_index: 43,
        }
    }
}

pub fn ui(
    ui: &mut egui::Ui,
    config: &mut OmniConfig,
    state: &mut FilesState,
    status: &mut String,
    theme: &OmniTheme,
) {
    ui.label(RichText::new("Files & Search").size(19.0).strong().color(theme.text));
    ui.label(RichText::new("1/2/4-pane explorer, X-Find content search, Disk Map, ZIP engine, and folder icons.").size(12.0).color(theme.muted));
    ui.add_space(6.0);

    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut state.mode, FileSubMode::Panes, "Explorer Panes");
        ui.selectable_value(&mut state.mode, FileSubMode::XFind, "X-Find");
        ui.selectable_value(&mut state.mode, FileSubMode::DiskMap, "Disk Map");
        ui.selectable_value(&mut state.mode, FileSubMode::ZipTool, "ZIP Engine");
        ui.selectable_value(&mut state.mode, FileSubMode::FolderIcon, "Folder Color/Icon");
        if state.mode == FileSubMode::Panes {
            ui.separator();
            for n in [1u8, 2, 4] {
                if ui.selectable_label(config.pane_count == n, format!("{n}-Pane")).clicked() {
                    config.pane_count = n;
                }
            }
            if ui.button("Swap 1<->2").clicked() {
                let p0 = state.panes[0].path.clone();
                state.panes[0].path = state.panes[1].path.clone();
                state.panes[1].path = p0;
                state.panes[0].reload();
                state.panes[1].reload();
                *status = "Swapped Panes 1 & 2".into();
            }
            if ui.button("Compare 1 vs 2").clicked() {
                let set2: std::collections::HashSet<String> = state.panes[1].entries.iter().map(|e| e.0.clone()).collect();
                let diff: Vec<String> = state.panes[0].entries.iter().filter(|e| !set2.contains(&e.0)).map(|e| e.0.clone()).collect();
                *status = format!("Pane 1 has {} items not in Pane 2", diff.len());
            }
        }
    });
    ui.add_space(6.0);

    match state.mode {
        FileSubMode::Panes => {
            // File action bar for Pane 1 selection
            card_frame(theme).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let sel_str = state.panes[0].selected.as_ref().map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string()).unwrap_or_else(|| "None".into());
                    ui.label(RichText::new(format!("Selected (Pane 1): {sel_str}")).size(11.5).color(theme.accent2));
                    if let Some(sel) = state.panes[0].selected.clone() {
                        if ui.button("Open").clicked() {
                            let _ = crate::win32::hotkeys::launch_target("explorer.exe", &sel.to_string_lossy());
                        }
                        if ui.button("Copy -> Pane 2").clicked() {
                            if let Some(fname) = sel.file_name() {
                                let dst = Path::new(&state.panes[1].path).join(fname);
                                match std::fs::copy(&sel, &dst) {
                                    Ok(_) => { state.panes[1].reload(); *status = format!("Copied to {}", dst.display()); }
                                    Err(e) => *status = format!("Copy error: {e}"),
                                }
                            }
                        }
                        if ui.button("Delete").clicked() {
                            match std::fs::remove_file(&sel) {
                                Ok(_) => { state.panes[0].selected = None; state.panes[0].reload(); *status = "Deleted file".into(); }
                                Err(e) => *status = format!("Delete error: {e}"),
                            }
                        }
                    }
                    ui.separator();
                    ui.add(egui::TextEdit::singleline(&mut state.new_dir_name).desired_width(110.0).hint_text("New folder..."));
                    if ui.button("Create").clicked() && !state.new_dir_name.is_empty() {
                        let p = Path::new(&state.panes[0].path).join(&state.new_dir_name);
                        match std::fs::create_dir_all(&p) {
                            Ok(_) => { state.new_dir_name.clear(); state.panes[0].reload(); *status = "Created folder".into(); }
                            Err(e) => *status = format!("Error: {e}"),
                        }
                    }
                });
            });
            ui.add_space(6.0);

            let count = (config.pane_count as usize).clamp(1, 4);
            ui.columns(count, |cols| {
                for idx in 0..count {
                    let p = &mut state.panes[idx];
                    card_frame(theme).show(&mut cols[idx], |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("^").clicked() {
                                if let Some(parent) = Path::new(&p.path).parent() {
                                    p.path = parent.to_string_lossy().to_string();
                                    p.reload();
                                }
                            }
                            let resp = ui.add(egui::TextEdit::singleline(&mut p.path).desired_width(150.0));
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                p.reload();
                            }
                            if ui.button("Go").clicked() { p.reload(); }
                        });
                        ui.add(egui::TextEdit::singleline(&mut p.filter).desired_width(f32::INFINITY).hint_text("Filter..."));
                        egui::ScrollArea::vertical().id_salt(("pane", idx)).max_height(330.0).show(ui, |ui| {
                            let filt = p.filter.to_lowercase();
                            let mut nav_to: Option<String> = None;
                            for (name, sz, is_dir) in &p.entries {
                                if !filt.is_empty() && !name.to_lowercase().contains(&filt) { continue; }
                                let color = if *is_dir { theme.accent2 } else if name.ends_with(".exe") { theme.danger } else if name.ends_with(".zip") { theme.ok } else { theme.text };
                                let label = if *is_dir { format!("[D] {name}") } else { format!("{name} ({sz} B)") };
                                let is_sel = p.selected.as_ref().and_then(|s| s.file_name()).map(|n| n == name.as_str()).unwrap_or(false);
                                if ui.selectable_label(is_sel, RichText::new(label).color(color).size(11.5)).clicked() {
                                    let full = Path::new(&p.path).join(name);
                                    if *is_dir { nav_to = Some(full.to_string_lossy().to_string()); } else { p.selected = Some(full); }
                                }
                            }
                            if let Some(next) = nav_to { p.path = next; p.reload(); }
                        });
                    });
                }
            });
        }
        FileSubMode::XFind => {
            card_frame(theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Root:");
                    ui.add(egui::TextEdit::singleline(&mut state.panes[0].path).desired_width(200.0));
                    ui.label("Query:");
                    ui.add(egui::TextEdit::singleline(&mut state.find_query).desired_width(200.0).hint_text("name or text:phrase"));
                    if ui.button("Find").clicked() {
                        state.find_hits = find_files(Path::new(&state.panes[0].path), &state.find_query, 200);
                        *status = format!("X-Find: {} results", state.find_hits.len());
                    }
                });
                ui.separator();
                for h in &state.find_hits {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(h.path.to_string_lossy().as_ref()).size(11.5));
                        if let Some(ref line) = h.matched_line {
                            ui.label(RichText::new(line).color(theme.accent2).size(11.0));
                        }
                    });
                }
            });
        }
        FileSubMode::DiskMap => {
            card_frame(theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Folder:");
                    ui.add(egui::TextEdit::singleline(&mut state.panes[0].path).desired_width(280.0));
                    if ui.button("Analyze Usage").clicked() {
                        state.disk_items = folder_usage(Path::new(&state.panes[0].path));
                        *status = format!("Analyzed {} items", state.disk_items.len());
                    }
                });
                ui.separator();
                let max_sz = state.disk_items.first().map(|x| x.1.max(1)).unwrap_or(1) as f32;
                for (name, sz, is_dir) in &state.disk_items {
                    let mb = *sz as f64 / (1024.0 * 1024.0);
                    let frac = (*sz as f32 / max_sz).clamp(0.02, 1.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{}{name}", if *is_dir { "[D] " } else { "" })).size(11.5));
                        ui.add(egui::ProgressBar::new(frac).desired_width(220.0).text(format!("{mb:.2} MB")));
                    });
                }
            });
        }
        FileSubMode::ZipTool => {
            card_frame(theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Source:");
                    ui.add(egui::TextEdit::singleline(&mut state.zip_src).desired_width(200.0));
                    ui.label("Target:");
                    ui.add(egui::TextEdit::singleline(&mut state.zip_dst).desired_width(200.0));
                });
                ui.horizontal(|ui| {
                    if ui.button("Pack ZIP").clicked() {
                        match pack_zip(Path::new(&state.zip_src), Path::new(&state.zip_dst)) {
                            Ok(n) => *status = format!("Packed {n} files"),
                            Err(e) => *status = format!("ZIP error: {e}"),
                        }
                    }
                    if ui.button("Extract ZIP").clicked() {
                        match extract_zip(Path::new(&state.zip_src), Path::new(&state.zip_dst)) {
                            Ok(n) => *status = format!("Extracted {n} files"),
                            Err(e) => *status = format!("Unzip error: {e}"),
                        }
                    }
                    if ui.button("List ZIP").clicked() {
                        match list_zip(Path::new(&state.zip_src)) {
                            Ok(v) => {
                                state.zip_list = v.into_iter().map(|e| format!("{} ({} B)", e.name, e.size)).collect();
                                *status = format!("Listed {} ZIP entries", state.zip_list.len());
                            }
                            Err(e) => *status = format!("List error: {e}"),
                        }
                    }
                });
                for line in &state.zip_list { ui.label(line); }
            });
        }
        FileSubMode::FolderIcon => {
            card_frame(theme).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Folder:");
                    ui.add(egui::TextEdit::singleline(&mut state.icon_folder).desired_width(240.0));
                    ui.label("Icon DLL/ICO:");
                    ui.add(egui::TextEdit::singleline(&mut state.icon_file).desired_width(200.0));
                    ui.add(egui::DragValue::new(&mut state.icon_index).range(0..=300));
                });
                ui.horizontal(|ui| {
                    for (lbl, idx) in [("Star", 43), ("Folder", 3), ("Tree", 41), ("Lock", 44), ("Shield", 77)] {
                        if ui.button(lbl).clicked() { state.icon_index = idx; }
                    }
                    if ui.button("Apply Icon").clicked() {
                        match set_folder_icon(Path::new(&state.icon_folder), &state.icon_file, state.icon_index) {
                            Ok(_) => *status = "Folder icon updated (desktop.ini)".into(),
                            Err(e) => *status = format!("Error: {e}"),
                        }
                    }
                    if ui.button("Reset Default").clicked() {
                        match reset_folder_icon(Path::new(&state.icon_folder)) {
                            Ok(_) => *status = "Folder icon reset".into(),
                            Err(e) => *status = format!("Error: {e}"),
                        }
                    }
                });
            });
        }
    }
}
