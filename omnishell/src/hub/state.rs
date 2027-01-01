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
    About,
}

impl HubPage {
    pub const ALL: &'static [(HubPage, &'static str, IconKind)] = &[
        (HubPage::Tools, "Tools Hub", IconKind::Folder),
        (HubPage::Appearance, "Appearance", IconKind::Color),
        (HubPage::Hotkeys, "Hotkeys & Words", IconKind::Play),
        (HubPage::SystemHooks, "Context & IFEO", IconKind::Settings),
        (HubPage::Privacy, "Privacy & Panic", IconKind::Panic),
        (HubPage::Backup, "Exclusions & Backup", IconKind::Zip),
        (HubPage::About, "About", IconKind::Info),
    ];

    pub fn title(self) -> &'static str {
        match self {
            HubPage::Tools => "Tools Hub",
            HubPage::Appearance => "Appearance & Themes",
            HubPage::Hotkeys => "Hotkeys, HotWords & Toolbox",
            HubPage::SystemHooks => "Context Menu & IFEO",
            HubPage::Privacy => "Privacy, Debloat & Panic",
            HubPage::Backup => "Exclusions & Backup",
            HubPage::About => "About OmniShell",
        }
    }
}