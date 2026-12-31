use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureFlags {
    pub files: bool,
    pub windows: bool,
    pub display: bool,
    pub media: bool,
    pub system: bool,
    pub panic: bool,
    pub radial: bool,
}

impl Default for FeatureFlags {
    fn default() -> Self {
        Self {
            files: true,
            windows: true,
            display: true,
            media: true,
            system: true,
            panic: true,
            radial: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotWord {
    pub keyword: String,
    pub target: String,
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub id: String,
    pub label: String,
    pub combo: String,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolboxItem {
    pub group: String,
    pub name: String,
    pub path: String,
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FenceGroup {
    pub name: String,
    pub paths: Vec<String>,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OmniConfig {
    pub features: FeatureFlags,
    pub run_on_boot: bool,
    pub minimize_to_tray: bool,
    pub replace_taskmgr: bool,
    pub replace_notepad: bool,
    pub replace_calc: bool,
    pub ifeo_backups: HashMap<String, Option<String>>,
    pub theme_id: String,
    pub kelvin: u32,
    pub brightness_pct: u8,
    pub invert_colors: bool,
    pub keep_awake: bool,
    pub block_screensaver: bool,
    pub block_sleep: bool,
    pub wallpaper_folder: String,
    pub wallpaper_interval_sec: u64,
    pub panic_mute_audio: bool,
    pub panic_decoy_app: String,
    pub hotwords: Vec<HotWord>,
    pub hotkeys: Vec<HotkeyBinding>,
    pub toolbox: Vec<ToolboxItem>,
    pub fences: Vec<FenceGroup>,
    pub pane_count: u8,
}

impl Default for OmniConfig {
    fn default() -> Self {
        Self {
            features: FeatureFlags::default(),
            run_on_boot: false,
            minimize_to_tray: true,
            replace_taskmgr: false,
            replace_notepad: false,
            replace_calc: false,
            ifeo_backups: HashMap::new(),
            theme_id: "slate_indigo".into(),
            kelvin: 6500,
            brightness_pct: 100,
            invert_colors: false,
            keep_awake: false,
            block_screensaver: true,
            block_sleep: true,
            wallpaper_folder: String::new(),
            wallpaper_interval_sec: 300,
            panic_mute_audio: true,
            panic_decoy_app: "notepad.exe".into(),
            hotwords: vec![
                HotWord { keyword: "calc".into(), target: "omnishell:calc".into(), args: String::new() },
                HotWord { keyword: "cmd".into(), target: "cmd.exe".into(), args: String::new() },
                HotWord { keyword: "ps".into(), target: "powershell.exe".into(), args: String::new() },
            ],
            hotkeys: vec![
                HotkeyBinding { id: "radial".into(), label: "Toggle Radial Launcher".into(), combo: "Ctrl+Space".into(), action: "toggle_radial".into() },
                HotkeyBinding { id: "panic".into(), label: "Boss / Panic Key".into(), combo: "Ctrl+Alt+P".into(), action: "panic".into() },
                HotkeyBinding { id: "pin".into(), label: "Pin Active Window".into(), combo: "Ctrl+Alt+T".into(), action: "pin_active".into() },
                HotkeyBinding { id: "roll".into(), label: "Roll/Shade Active Window".into(), combo: "Ctrl+Alt+R".into(), action: "roll_active".into() },
            ],
            toolbox: vec![
                ToolboxItem { group: "System".into(), name: "Terminal".into(), path: "cmd.exe".into(), args: String::new() },
                ToolboxItem { group: "System".into(), name: "PowerShell".into(), path: "powershell.exe".into(), args: String::new() },
                ToolboxItem { group: "System".into(), name: "Control Panel".into(), path: "control.exe".into(), args: String::new() },
            ],
            fences: vec![
                FenceGroup { name: "Quick Work".into(), paths: vec![], collapsed: false },
                FenceGroup { name: "Utilities".into(), paths: vec![], collapsed: false },
            ],
            pane_count: 2,
        }
    }
}

impl OmniConfig {
    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("OmniShell").join("config.json")
    }

    pub fn load() -> Self {
        let p = Self::config_path();
        if let Ok(txt) = std::fs::read_to_string(&p) {
            if let Ok(cfg) = serde_json::from_str(&txt) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let p = Self::config_path();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&p, json).map_err(|e| e.to_string())
    }
}
