use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct FeatureFlags {
    pub files: bool,
    pub taskmgr: bool,
    pub notepad: bool,
    pub calc: bool,
    pub swazz: bool,
    pub display: bool,
    pub wallpaper: bool,
    pub capture: bool,
    pub photo: bool,
    pub audio: bool,
    pub winmgr: bool,
    pub workspaces: bool,
    pub launcher: bool,
    pub panic_widget: bool,
    pub radial: bool,
}

impl Default for FeatureFlags {
    fn default() -> Self {
        Self {
            files: true,
            taskmgr: true,
            notepad: true,
            calc: true,
            swazz: true,
            display: true,
            wallpaper: true,
            capture: true,
            photo: true,
            audio: true,
            winmgr: true,
            workspaces: true,
            launcher: true,
            panic_widget: true,
            radial: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ContextMenuConfig {
    pub open_files: bool,
    pub xfind_here: bool,
    pub disk_map: bool,
    pub zip_pack: bool,
    pub folder_color: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DebloatFlags {
    pub telemetry: bool,
    pub copilot: bool,
    pub ads: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotWord {
    pub keyword: String,
    pub target: String,
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub id: String,
    pub label: String,
    pub combo: String,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolboxItem {
    pub group: String,
    pub name: String,
    pub path: String,
    pub args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FenceGroup {
    pub name: String,
    pub paths: Vec<String>,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct OmniConfig {
    pub features: FeatureFlags,
    pub context_menu: ContextMenuConfig,
    pub run_on_boot: bool,
    pub minimize_to_tray: bool,
    pub replace_taskmgr: bool,
    pub replace_notepad: bool,
    pub replace_calc: bool,
    pub replace_regedit: bool,
    pub ifeo_backups: HashMap<String, Option<String>>,
    pub search_excludes: Vec<String>,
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
    pub panic_pos: Option<(i32, i32)>,
    pub hotwords: Vec<HotWord>,
    pub hotkeys: Vec<HotkeyBinding>,
    pub toolbox: Vec<ToolboxItem>,
    pub fences: Vec<FenceGroup>,
    pub pane_count: u8,
    pub debloat_flags: DebloatFlags,
}

impl Default for OmniConfig {
    fn default() -> Self {
        Self {
            features: FeatureFlags::default(),
            context_menu: ContextMenuConfig::default(),
            run_on_boot: false,
            minimize_to_tray: true,
            replace_taskmgr: false,
            replace_notepad: false,
            replace_calc: false,
            replace_regedit: false,
            ifeo_backups: HashMap::new(),
            search_excludes: vec![
                ".git".into(),
                "node_modules".into(),
                "target".into(),
                "$Recycle.Bin".into(),
                "System Volume Information".into(),
            ],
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
            panic_pos: None,
            hotwords: vec![
                HotWord { keyword: "calc".into(), target: "omnishell-calc".into(), args: String::new() },
                HotWord { keyword: "cmd".into(), target: "cmd.exe".into(), args: String::new() },
                HotWord { keyword: "ps".into(), target: "powershell.exe".into(), args: String::new() },
            ],
            hotkeys: vec![
                HotkeyBinding { id: "launcher".into(), label: "Toggle Instant Launcher".into(), combo: "Alt+Space".into(), action: "toggle_launcher".into() },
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
            debloat_flags: DebloatFlags::default(),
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

    /// Resolve `<exe_dir>\tools\<name>.exe`, falling back to `<exe_dir>\<name>.exe`.
    pub fn tools_exe_path(name: &str) -> PathBuf {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        Self::tools_exe_path_in(&exe_dir, name)
    }

    /// Deterministic version of `tools_exe_path` relative to a given directory.
    pub fn tools_exe_path_in(exe_dir: &Path, name: &str) -> PathBuf {
        let file_name = if name.to_ascii_lowercase().ends_with(".exe") {
            name.to_string()
        } else {
            format!("{name}.exe")
        };
        let in_tools = exe_dir.join("tools").join(&file_name);
        if in_tools.exists() {
            return in_tools;
        }
        let in_root = exe_dir.join(&file_name);
        if in_root.exists() {
            return in_root;
        }
        in_tools
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_roundtrip_all_flags() {
        let mut cfg = OmniConfig::default();
        assert!(cfg.features.files);
        assert!(cfg.features.taskmgr);
        assert!(cfg.features.notepad);
        assert!(cfg.features.calc);
        assert!(cfg.features.swazz);
        assert!(cfg.features.display);
        assert!(cfg.features.wallpaper);
        assert!(cfg.features.capture);
        assert!(cfg.features.photo);
        assert!(cfg.features.audio);
        assert!(cfg.features.winmgr);
        assert!(cfg.features.workspaces);
        assert!(cfg.features.launcher);
        assert!(cfg.features.panic_widget);
        assert!(cfg.features.radial);
        assert!(!cfg.replace_regedit);
        assert_eq!(cfg.panic_pos, None);
        assert!(!cfg.search_excludes.is_empty());

        cfg.features.files = false;
        cfg.features.taskmgr = false;
        cfg.features.notepad = false;
        cfg.features.calc = false;
        cfg.features.swazz = false;
        cfg.features.display = false;
        cfg.features.wallpaper = false;
        cfg.features.capture = false;
        cfg.features.photo = false;
        cfg.features.audio = false;
        cfg.features.winmgr = false;
        cfg.features.workspaces = false;
        cfg.features.launcher = false;
        cfg.features.panic_widget = false;
        cfg.features.radial = false;

        cfg.context_menu = ContextMenuConfig {
            open_files: true,
            xfind_here: true,
            disk_map: true,
            zip_pack: true,
            folder_color: true,
        };
        cfg.replace_regedit = true;
        cfg.search_excludes.push("dist".into());
        cfg.debloat_flags = DebloatFlags {
            telemetry: true,
            copilot: true,
            ads: true,
        };
        cfg.panic_pos = Some((120, 48));

        let json = serde_json::to_string_pretty(&cfg).expect("serialize config");
        let roundtrip: OmniConfig = serde_json::from_str(&json).expect("deserialize config");
        assert_eq!(cfg, roundtrip);
    }

    #[test]
    fn test_tools_exe_path_resolution() {
        let tmp = std::env::temp_dir().join("omnishell_tools_path_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let tools_dir = tmp.join("tools");
        std::fs::create_dir_all(&tools_dir).unwrap();

        let root_bin = tmp.join("omnishell-calc.exe");
        std::fs::write(&root_bin, b"").unwrap();
        assert_eq!(OmniConfig::tools_exe_path_in(&tmp, "omnishell-calc"), root_bin);

        let tools_bin = tools_dir.join("omnishell-calc.exe");
        std::fs::write(&tools_bin, b"").unwrap();
        assert_eq!(OmniConfig::tools_exe_path_in(&tmp, "omnishell-calc"), tools_bin);
        assert_eq!(OmniConfig::tools_exe_path_in(&tmp, "omnishell-calc.exe"), tools_bin);

        // Non-existent defaults to tools\
        assert_eq!(
            OmniConfig::tools_exe_path_in(&tmp, "omnishell-notepad"),
            tools_dir.join("omnishell-notepad.exe")
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
