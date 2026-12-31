use omnishell_core::config::{
    FeatureFlags, HotWord, HotkeyBinding, OmniConfig, ToolboxItem,
};
use omnishell_core::sys_replace;
use omnishell_ui::IconKind;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{HWND, RECT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPage {
    Tools,
    Appearance,
    Hotkeys,
    SystemHooks,
    Privacy,
    Backup,
}

impl HubPage {
    pub const ALL: &'static [(HubPage, &'static str, IconKind)] = &[
        (HubPage::Tools, "Tools Hub", IconKind::Folder),
        (HubPage::Appearance, "Appearance", IconKind::Color),
        (HubPage::Hotkeys, "Hotkeys & Words", IconKind::Play),
        (HubPage::SystemHooks, "Context & IFEO", IconKind::Settings),
        (HubPage::Privacy, "Privacy & Panic", IconKind::Panic),
        (HubPage::Backup, "Exclusions & Backup", IconKind::Zip),
    ];

    pub fn title(self) -> &'static str {
        match self {
            HubPage::Tools => "Tools Hub",
            HubPage::Appearance => "Appearance & Themes",
            HubPage::Hotkeys => "Hotkeys, HotWords & Toolbox",
            HubPage::SystemHooks => "Context Menu & IFEO",
            HubPage::Privacy => "Privacy, Debloat & Panic",
            HubPage::Backup => "Exclusions & Backup",
        }
    }
}

pub struct ToolDef {
    pub id: &'static str,
    pub exe: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub icon: IconKind,
    pub get: fn(&FeatureFlags) -> bool,
    pub set: fn(&mut FeatureFlags, bool),
}

pub const TOOLS: &[ToolDef] = &[
    ToolDef {
        id: "files",
        exe: "omnishell-files",
        title: "Files Explorer",
        desc: "Dual-pane file explorer with X-Find, Disk Map & ZIP",
        icon: IconKind::Folder,
        get: |f| f.files,
        set: |f, v| f.files = v,
    },
    ToolDef {
        id: "taskmgr",
        exe: "omnishell-taskmgr",
        title: "Task Manager",
        desc: "Processes, startup items, services & resource monitor",
        icon: IconKind::Settings,
        get: |f| f.taskmgr,
        set: |f, v| f.taskmgr = v,
    },
    ToolDef {
        id: "notepad",
        exe: "omnishell-notepad",
        title: "Notepad",
        desc: "Fast tabbed plain-text & code editor",
        icon: IconKind::File,
        get: |f| f.notepad,
        set: |f, v| f.notepad = v,
    },
    ToolDef {
        id: "calc",
        exe: "omnishell-calc",
        title: "Calculator",
        desc: "Scientific, programmer & unit-conversion calculator",
        icon: IconKind::Play,
        get: |f| f.calc,
        set: |f, v| f.calc = v,
    },
    ToolDef {
        id: "swazz",
        exe: "omnishell-swazz",
        title: "Swazz Notes",
        desc: "Instant markdown scratchpad & clipboard snippets",
        icon: IconKind::File,
        get: |f| f.swazz,
        set: |f, v| f.swazz = v,
    },
    ToolDef {
        id: "display",
        exe: "omnishell-display",
        title: "Display & Awake",
        desc: "Color temperature (Kelvin), brightness & keep-awake",
        icon: IconKind::Color,
        get: |f| f.display,
        set: |f, v| f.display = v,
    },
    ToolDef {
        id: "wallpaper",
        exe: "omnishell-wallpaper",
        title: "Wallpaper Engine",
        desc: "Rotating desktop wallpaper slideshow & folder picker",
        icon: IconKind::Color,
        get: |f| f.wallpaper,
        set: |f, v| f.wallpaper = v,
    },
    ToolDef {
        id: "capture",
        exe: "omnishell-capture",
        title: "Screen Capture",
        desc: "Region screenshot, annotation & screen recorder",
        icon: IconKind::Play,
        get: |f| f.capture,
        set: |f, v| f.capture = v,
    },
    ToolDef {
        id: "photo",
        exe: "omnishell-photo",
        title: "Photo Viewer",
        desc: "Fast lightweight image viewer & basic crop/rotate",
        icon: IconKind::Color,
        get: |f| f.photo,
        set: |f, v| f.photo = v,
    },
    ToolDef {
        id: "audio",
        exe: "omnishell-audio",
        title: "Audio Switcher",
        desc: "Quick output device switcher & per-app volume",
        icon: IconKind::Play,
        get: |f| f.audio,
        set: |f, v| f.audio = v,
    },
    ToolDef {
        id: "winmgr",
        exe: "omnishell-winmgr",
        title: "Window Manager",
        desc: "Pin, roll/shade, glass opacity & snap layouts",
        icon: IconKind::Pin,
        get: |f| f.winmgr,
        set: |f, v| f.winmgr = v,
    },
    ToolDef {
        id: "workspaces",
        exe: "omnishell-workspaces",
        title: "Workspaces",
        desc: "Virtual desktops & EdgeFlip workspace switcher",
        icon: IconKind::Tree,
        get: |f| f.workspaces,
        set: |f, v| f.workspaces = v,
    },
    ToolDef {
        id: "launcher",
        exe: "omnishell-launcher",
        title: "Instant Launcher",
        desc: "Alt+Space command, file & app quick launcher",
        icon: IconKind::Search,
        get: |f| f.launcher,
        set: |f, v| f.launcher = v,
    },
    ToolDef {
        id: "panic_widget",
        exe: "omnishell-panic",
        title: "Panic Widget",
        desc: "Floating 1-click boss key: mute audio & hide windows",
        icon: IconKind::Panic,
        get: |f| f.panic_widget,
        set: |f, v| f.panic_widget = v,
    },
    ToolDef {
        id: "radial",
        exe: "omnishell-radial",
        title: "Radial Menu",
        desc: "Ctrl+Space circular quick-action wheel",
        icon: IconKind::Refresh,
        get: |f| f.radial,
        set: |f, v| f.radial = v,
    },
];

pub struct CtxMenuDef {
    pub id: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
}

pub const CONTEXT_MENU_ITEMS: &[CtxMenuDef] = &[
    CtxMenuDef {
        id: "open_files",
        label: "Open in OmniShell Files",
        desc: "Add folder right-click entry to open in dual-pane Files Explorer",
    },
    CtxMenuDef {
        id: "xfind_here",
        label: "X-Find Here (OmniShell)",
        desc: "Search inside the clicked folder with instant MFT/walk search",
    },
    CtxMenuDef {
        id: "disk_map",
        label: "Disk Map Here (OmniShell)",
        desc: "Visualize folder disk space usage from Explorer context menu",
    },
    CtxMenuDef {
        id: "zip_pack",
        label: "Pack to ZIP (OmniShell)",
        desc: "Compress folder directly to a .zip archive",
    },
    CtxMenuDef {
        id: "folder_color",
        label: "Folder Color & Icon (OmniShell)",
        desc: "Customize folder icon & tint from right-click menu",
    },
];

pub struct IfeoDef {
    pub exe: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
}

pub const IFEO_ITEMS: &[IfeoDef] = &[
    IfeoDef {
        exe: "taskmgr.exe",
        label: "Replace Task Manager (taskmgr.exe)",
        desc: "Launch tools\\omnishell-taskmgr.exe whenever Windows Task Manager is opened",
    },
    IfeoDef {
        exe: "notepad.exe",
        label: "Replace Notepad (notepad.exe)",
        desc: "Launch tools\\omnishell-notepad.exe whenever Windows Notepad is opened",
    },
    IfeoDef {
        exe: "calc.exe",
        label: "Replace Calculator (calc.exe)",
        desc: "Launch tools\\omnishell-calc.exe whenever Windows Calculator is opened",
    },
    IfeoDef {
        exe: "regedit.exe",
        label: "Replace Registry Editor (regedit.exe)",
        desc: "Launch tools\\omnishell-regedit.exe whenever Registry Editor is opened",
    },
];

#[derive(Debug, Clone)]
pub enum HitTarget {
    NavPage(HubPage),
    ToggleTool(usize),
    LaunchTool(usize),
    SelectTheme(&'static str),
    ToggleBootAutostart,
    ToggleMinimizeToTray,
    HotkeySubTab(u8),
    AddHotkeyOrWord,
    RemoveHotkey(usize),
    RemoveHotword(usize),
    RemoveToolbox(usize),
    ToggleContextMenu(&'static str),
    ToggleIfeo(&'static str),
    RestoreAllDefaults,
    ToggleDebloat(&'static str),
    TogglePanicWidget,
    TogglePanicMute,
    CyclePanicDecoy,
    AddExclusion,
    RemoveExclusion(usize),
    OpenConfigFolder,
    ExportConfig,
    ResetConfig,
}

pub struct HitRect {
    pub rect: RECT,
    pub target: HitTarget,
}

pub struct HubState {
    pub cfg: OmniConfig,
    pub page: HubPage,
    pub hotkey_subtab: u8, // 0 = Hotkeys, 1 = HotWords, 2 = Toolbox
    pub search: String,
    pub scroll_y: i32,
    pub max_scroll: i32,
    pub status: String,
    pub hits: Vec<HitRect>,
    pub hover_idx: Option<usize>,
    pub tracking_leave: bool,
    pub hwnd: HWND,
    pub search_edit: HWND,
    pub input_a: HWND,
    pub input_b: HWND,
    pub input_c: HWND,
}

impl HubState {
    pub fn new(initial_page: HubPage) -> Self {
        Self {
            cfg: OmniConfig::load(),
            page: initial_page,
            hotkey_subtab: 0,
            search: String::new(),
            scroll_y: 0,
            max_scroll: 0,
            status: "Ready".into(),
            hits: Vec::new(),
            hover_idx: None,
            tracking_leave: false,
            hwnd: std::ptr::null_mut(),
            search_edit: std::ptr::null_mut(),
            input_a: std::ptr::null_mut(),
            input_b: std::ptr::null_mut(),
            input_c: std::ptr::null_mut(),
        }
    }

    pub fn save_cfg(&mut self, msg: &str) {
        if cfg!(test) {
            self.status = msg.to_string();
            return;
        }
        match self.cfg.save() {
            Ok(()) => {
                self.status = msg.to_string();
                notify_tray_config_changed();
            }
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }

    pub fn launch_tool(&mut self, idx: usize) {
        let tool = &TOOLS[idx];
        if !(tool.get)(&self.cfg.features) {
            self.status = format!("{} is disabled. Toggle ON to launch.", tool.title);
            return;
        }
        let path = OmniConfig::tools_exe_path(tool.exe);
        if !path.exists() {
            self.status = format!("Binary not built yet: {}", path.display());
            return;
        }
        match std::process::Command::new(&path).spawn() {
            Ok(_) => self.status = format!("Launched {}", tool.title),
            Err(e) => self.status = format!("Failed to launch {}: {e}", tool.title),
        }
    }

    pub fn get_ctx_flag(&self, id: &str) -> bool {
        match id {
            "open_files" => self.cfg.context_menu.open_files,
            "xfind_here" => self.cfg.context_menu.xfind_here,
            "disk_map" => self.cfg.context_menu.disk_map,
            "zip_pack" => self.cfg.context_menu.zip_pack,
            "folder_color" => self.cfg.context_menu.folder_color,
            _ => false,
        }
    }

    pub fn set_ctx_flag(&mut self, id: &str, v: bool) {
        match id {
            "open_files" => self.cfg.context_menu.open_files = v,
            "xfind_here" => self.cfg.context_menu.xfind_here = v,
            "disk_map" => self.cfg.context_menu.disk_map = v,
            "zip_pack" => self.cfg.context_menu.zip_pack = v,
            "folder_color" => self.cfg.context_menu.folder_color = v,
            _ => {}
        }
    }

    pub fn get_ifeo_flag(&self, exe: &str) -> bool {
        match exe {
            "taskmgr.exe" => self.cfg.replace_taskmgr,
            "notepad.exe" => self.cfg.replace_notepad,
            "calc.exe" => self.cfg.replace_calc,
            "regedit.exe" => self.cfg.replace_regedit,
            _ => false,
        }
    }

    pub fn set_ifeo_flag(&mut self, exe: &str, v: bool) {
        match exe {
            "taskmgr.exe" => self.cfg.replace_taskmgr = v,
            "notepad.exe" => self.cfg.replace_notepad = v,
            "calc.exe" => self.cfg.replace_calc = v,
            "regedit.exe" => self.cfg.replace_regedit = v,
            _ => {}
        }
    }

    pub fn restore_all_defaults(&mut self) {
        let mut errs = Vec::new();
        for item in CONTEXT_MENU_ITEMS {
            if let Err(e) = sys_replace::set_context_menu(item.id, false) {
                errs.push(e);
            }
            self.set_ctx_flag(item.id, false);
        }
        for item in IFEO_ITEMS {
            if self.get_ifeo_flag(item.exe) {
                if let Err(e) =
                    sys_replace::set_ifeo_replace(item.exe, false, &mut self.cfg.ifeo_backups)
                {
                    errs.push(e);
                } else {
                    self.set_ifeo_flag(item.exe, false);
                }
            }
        }
        let msg = if errs.is_empty() {
            "Restored all Context Menu & IFEO Windows defaults".to_string()
        } else {
            format!("Partial restore: {}", errs.join("; "))
        };
        self.save_cfg(&msg);
    }

    pub fn apply_debloat(&mut self, kind: &str) {
        let next = match kind {
            "telemetry" => !self.cfg.debloat_flags.telemetry,
            "copilot" => !self.cfg.debloat_flags.copilot,
            "ads" => !self.cfg.debloat_flags.ads,
            _ => return,
        };
        match apply_hkcu_debloat(kind, next) {
            Ok(()) => {
                match kind {
                    "telemetry" => self.cfg.debloat_flags.telemetry = next,
                    "copilot" => self.cfg.debloat_flags.copilot = next,
                    "ads" => self.cfg.debloat_flags.ads = next,
                    _ => {}
                }
                self.save_cfg(&format!(
                    "Privacy '{kind}' {}",
                    if next { "enabled" } else { "reverted" }
                ));
            }
            Err(e) => {
                self.status = format!("Failed to apply privacy policy '{kind}': {e}");
            }
        }
    }

    pub fn open_config_folder(&mut self) {
        let path = OmniConfig::config_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
            self.status = format!("Opened {}", dir.display());
        }
    }

    pub fn export_config(&mut self) {
        let dst = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Desktop")
            .join("OmniShell-config-backup.json");
        match serde_json::to_string_pretty(&self.cfg) {
            Ok(json) => match std::fs::write(&dst, json) {
                Ok(()) => self.status = format!("Exported backup to {}", dst.display()),
                Err(e) => self.status = format!("Export failed: {e}"),
            },
            Err(e) => self.status = format!("Serialize failed: {e}"),
        }
    }

    pub fn reset_config(&mut self) {
        self.cfg = OmniConfig::default();
        self.save_cfg("Reset all settings to defaults");
    }

    pub fn handle_hit(&mut self, target: HitTarget, a: &str, b: &str, c: &str) {
        match target {
            HitTarget::NavPage(p) => {
                if self.page != p {
                    self.page = p;
                    self.scroll_y = 0;
                    self.status = format!("Viewing {}", p.title());
                }
            }
            HitTarget::ToggleTool(idx) => {
                let tool = &TOOLS[idx];
                let cur = (tool.get)(&self.cfg.features);
                (tool.set)(&mut self.cfg.features, !cur);
                self.save_cfg(&format!(
                    "{} {}",
                    tool.title,
                    if !cur { "enabled" } else { "disabled" }
                ));
            }
            HitTarget::LaunchTool(idx) => self.launch_tool(idx),
            HitTarget::SelectTheme(id) => {
                self.cfg.theme_id = id.to_string();
                self.save_cfg(&format!("Theme switched to {id}"));
            }
            HitTarget::ToggleBootAutostart => {
                let next = !self.cfg.run_on_boot;
                match sys_replace::set_boot_autostart(next) {
                    Ok(()) => {
                        self.cfg.run_on_boot = next;
                        self.save_cfg(if next {
                            "Boot autostart enabled"
                        } else {
                            "Boot autostart disabled"
                        });
                    }
                    Err(e) => self.status = e,
                }
            }
            HitTarget::ToggleMinimizeToTray => {
                self.cfg.minimize_to_tray = !self.cfg.minimize_to_tray;
                let on = self.cfg.minimize_to_tray;
                self.save_cfg(if on {
                    "Minimize to Tray enabled"
                } else {
                    "Minimize to Tray disabled"
                });
            }
            HitTarget::HotkeySubTab(t) => {
                self.hotkey_subtab = t;
                self.scroll_y = 0;
            }
            HitTarget::AddHotkeyOrWord => {
                let ka = a.trim();
                let kb = b.trim();
                let kc = c.trim();
                if ka.is_empty() || kb.is_empty() {
                    self.status = "Fill in the required fields before adding".into();
                    return;
                }
                match self.hotkey_subtab {
                    0 => {
                        if let Some(existing) =
                            self.cfg.hotkeys.iter_mut().find(|h| h.id == ka || h.label == ka)
                        {
                            existing.combo = kb.to_string();
                            if !kc.is_empty() {
                                existing.action = kc.to_string();
                            }
                            self.save_cfg(&format!("Updated hotkey {ka}"));
                        } else {
                            self.cfg.hotkeys.push(HotkeyBinding {
                                id: ka.to_lowercase().replace(' ', "_"),
                                label: ka.to_string(),
                                combo: kb.to_string(),
                                action: if kc.is_empty() {
                                    "custom".into()
                                } else {
                                    kc.to_string()
                                },
                            });
                            self.save_cfg(&format!("Added hotkey {ka}"));
                        }
                    }
                    1 => {
                        self.cfg.hotwords.push(HotWord {
                            keyword: ka.to_string(),
                            target: kb.to_string(),
                            args: kc.to_string(),
                        });
                        self.save_cfg(&format!("Added hotword '{ka}'"));
                    }
                    _ => {
                        self.cfg.toolbox.push(ToolboxItem {
                            group: if kc.is_empty() {
                                "Custom".into()
                            } else {
                                kc.to_string()
                            },
                            name: ka.to_string(),
                            path: kb.to_string(),
                            args: String::new(),
                        });
                        self.save_cfg(&format!("Added toolbox item '{ka}'"));
                    }
                }
            }
            HitTarget::RemoveHotkey(i) => {
                if i < self.cfg.hotkeys.len() {
                    let removed = self.cfg.hotkeys.remove(i);
                    self.save_cfg(&format!("Removed hotkey '{}'", removed.label));
                }
            }
            HitTarget::RemoveHotword(i) => {
                if i < self.cfg.hotwords.len() {
                    let removed = self.cfg.hotwords.remove(i);
                    self.save_cfg(&format!("Removed hotword '{}'", removed.keyword));
                }
            }
            HitTarget::RemoveToolbox(i) => {
                if i < self.cfg.toolbox.len() {
                    let removed = self.cfg.toolbox.remove(i);
                    self.save_cfg(&format!("Removed toolbox item '{}'", removed.name));
                }
            }
            HitTarget::ToggleContextMenu(id) => {
                let next = !self.get_ctx_flag(id);
                match sys_replace::set_context_menu(id, next) {
                    Ok(()) => {
                        self.set_ctx_flag(id, next);
                        self.save_cfg(&format!(
                            "Context menu '{id}' {}",
                            if next { "enabled" } else { "removed" }
                        ));
                    }
                    Err(e) => self.status = e,
                }
            }
            HitTarget::ToggleIfeo(exe) => {
                let next = !self.get_ifeo_flag(exe);
                match sys_replace::set_ifeo_replace(exe, next, &mut self.cfg.ifeo_backups) {
                    Ok(()) => {
                        self.set_ifeo_flag(exe, next);
                        self.save_cfg(&format!(
                            "IFEO '{exe}' {}",
                            if next { "enabled" } else { "restored" }
                        ));
                    }
                    Err(e) => self.status = e,
                }
            }
            HitTarget::RestoreAllDefaults => self.restore_all_defaults(),
            HitTarget::ToggleDebloat(kind) => self.apply_debloat(kind),
            HitTarget::TogglePanicWidget => {
                self.cfg.features.panic_widget = !self.cfg.features.panic_widget;
                let on = self.cfg.features.panic_widget;
                self.save_cfg(if on {
                    "Floating Panic Widget enabled"
                } else {
                    "Floating Panic Widget disabled"
                });
            }
            HitTarget::TogglePanicMute => {
                self.cfg.panic_mute_audio = !self.cfg.panic_mute_audio;
                let on = self.cfg.panic_mute_audio;
                self.save_cfg(if on {
                    "Panic will mute audio"
                } else {
                    "Panic will not mute audio"
                });
            }
            HitTarget::CyclePanicDecoy => {
                let next = match self.cfg.panic_decoy_app.as_str() {
                    "notepad.exe" => "calc.exe",
                    "calc.exe" => "none",
                    _ => "notepad.exe",
                };
                self.cfg.panic_decoy_app = next.to_string();
                self.save_cfg(&format!("Panic decoy app: {next}"));
            }
            HitTarget::AddExclusion => {
                let ex = a.trim();
                if ex.is_empty() {
                    self.status = "Enter a folder or pattern to exclude".into();
                    return;
                }
                if !self.cfg.search_excludes.iter().any(|x| x == ex) {
                    self.cfg.search_excludes.push(ex.to_string());
                    self.save_cfg(&format!("Added exclusion '{ex}'"));
                }
            }
            HitTarget::RemoveExclusion(i) => {
                if i < self.cfg.search_excludes.len() {
                    let removed = self.cfg.search_excludes.remove(i);
                    self.save_cfg(&format!("Removed exclusion '{removed}'"));
                }
            }
            HitTarget::OpenConfigFolder => self.open_config_folder(),
            HitTarget::ExportConfig => self.export_config(),
            HitTarget::ResetConfig => self.reset_config(),
        }
    }
}

#[cfg(windows)]
fn notify_tray_config_changed() {
    use omnishell_ui::to_wide;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, PostMessageW, WM_SETTINGCHANGE,
    };

    unsafe {
        let cls = to_wide("OmniTrayCls");
        let tray = FindWindowW(cls.as_ptr(), std::ptr::null());
        if !tray.is_null() {
            PostMessageW(tray, WM_SETTINGCHANGE, 0, 0);
        }
    }
}

#[cfg(not(windows))]
fn notify_tray_config_changed() {}

#[cfg(windows)]
fn apply_hkcu_debloat(kind: &str, enable: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE,
        REG_DWORD, REG_OPTION_NON_VOLATILE,
    };

    let (sub, val_name, val_data): (&str, &str, u32) = match kind {
        "telemetry" => (
            "Software\\Microsoft\\Windows\\CurrentVersion\\Privacy",
            "TailoredExperiencesWithDiagnosticDataEnabled",
            if enable { 0 } else { 1 },
        ),
        "copilot" => (
            "Software\\Policies\\Microsoft\\Windows\\WindowsCopilot",
            "TurnOffWindowsCopilot",
            if enable { 1 } else { 0 },
        ),
        "ads" => (
            "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager",
            "SubscribedContent-338389Enabled",
            if enable { 0 } else { 1 },
        ),
        _ => return Ok(()),
    };

    let sub_w: Vec<u16> = format!("{sub}\0").encode_utf16().collect();
    let name_w: Vec<u16> = format!("{val_name}\0").encode_utf16().collect();
    unsafe {
        let mut hkey = std::ptr::null_mut();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut hkey,
            std::ptr::null_mut(),
        );
        if rc != 0 {
            return Err(format!("HKCU open err {rc}"));
        }
        let wrc = RegSetValueExW(
            hkey,
            name_w.as_ptr(),
            0,
            REG_DWORD,
            &val_data as *const u32 as *const u8,
            4,
        );
        RegCloseKey(hkey);
        if wrc != 0 {
            return Err(format!("HKCU write err {wrc}"));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn apply_hkcu_debloat(_kind: &str, _enable: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hub_tools_and_state_actions() {
        assert_eq!(TOOLS.len(), 15);
        let mut st = HubState::new(HubPage::Tools);
        st.cfg = OmniConfig::default();

        // Toggle every tool off and back on
        for (i, tool) in TOOLS.iter().enumerate() {
            assert!((tool.get)(&st.cfg.features));
            st.handle_hit(HitTarget::ToggleTool(i), "", "", "");
            assert!(!(tool.get)(&st.cfg.features));
            st.handle_hit(HitTarget::ToggleTool(i), "", "", "");
            assert!((tool.get)(&st.cfg.features));
        }

        // Theme selection
        st.handle_hit(HitTarget::SelectTheme("win11_dark"), "", "", "");
        assert_eq!(st.cfg.theme_id, "win11_dark");

        // Hotkey add & remove
        let before_hk = st.cfg.hotkeys.len();
        st.hotkey_subtab = 0;
        st.handle_hit(HitTarget::AddHotkeyOrWord, "My Key", "Ctrl+Alt+Z", "custom_act");
        assert_eq!(st.cfg.hotkeys.len(), before_hk + 1);
        st.handle_hit(HitTarget::RemoveHotkey(before_hk), "", "", "");
        assert_eq!(st.cfg.hotkeys.len(), before_hk);

        // Exclusion add & remove
        let before_ex = st.cfg.search_excludes.len();
        st.handle_hit(HitTarget::AddExclusion, "build_tmp", "", "");
        assert_eq!(st.cfg.search_excludes.len(), before_ex + 1);
        st.handle_hit(HitTarget::RemoveExclusion(before_ex), "", "", "");
        assert_eq!(st.cfg.search_excludes.len(), before_ex);
    }
}
