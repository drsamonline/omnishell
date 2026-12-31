//! Pure query classification, scoring, and unified result builder for `omnishell-launcher`.

use omnishell_core::calc::eval_expr;
use omnishell_core::config::{FeatureFlags, OmniConfig};
use omnishell_core::mft::{contains_ci, hit_key};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultKind {
    Calc,
    Tool,
    Action,
    App,
    Folder,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickActionKind {
    Panic,
    NightLight,
    KeepAwake,
    MinimizeAll,
    OpenHub,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchTarget {
    CopyText(String),
    OmniTool(String),
    QuickAction(QuickActionKind),
    ShellTarget { target: String, args: String },
    FilePath(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherItem {
    pub kind: ResultKind,
    pub title: String,
    pub subtitle: String,
    pub badge: &'static str,
    pub target: LaunchTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub name: String,
    pub target: String,
    pub args: String,
    pub keywords: String,
}

struct ToolSpec {
    exe: &'static str,
    title: &'static str,
    desc: &'static str,
    keywords: &'static str,
    enabled: fn(&FeatureFlags) -> bool,
}

const TOOL_SPECS: &[ToolSpec] = &[
    ToolSpec {
        exe: "omnishell-files",
        title: "Files Explorer",
        desc: "Dual/quad-pane explorer, X-Find, Disk Map & ZIP",
        keywords: "files explorer folder dir browse zip disk",
        enabled: |f| f.files,
    },
    ToolSpec {
        exe: "omnishell-taskmgr",
        title: "Task Manager",
        desc: "Processes, drives, startup editor & performance",
        keywords: "taskmgr task manager processes cpu ram startup drives",
        enabled: |f| f.taskmgr,
    },
    ToolSpec {
        exe: "omnishell-notepad",
        title: "Notepad",
        desc: "Tabbed RichEdit text & code editor",
        keywords: "notepad editor text notes",
        enabled: |f| f.notepad,
    },
    ToolSpec {
        exe: "omnishell-calc",
        title: "Calculator",
        desc: "Standard, scientific, programmer & unit converter",
        keywords: "calc calculator math hex bin converter",
        enabled: |f| f.calc,
    },
    ToolSpec {
        exe: "omnishell-swazz",
        title: "Swazz Net Toolkit",
        desc: "Ping, port scan, DNS, IP, hash & GUID utilities",
        keywords: "swazz network ping port dns ip hash guid",
        enabled: |f| f.swazz,
    },
    ToolSpec {
        exe: "omnishell-display",
        title: "Display & Awake",
        desc: "Color temperature (Kelvin), brightness & caffeine",
        keywords: "display kelvin brightness monitor color screen",
        enabled: |f| f.display,
    },
    ToolSpec {
        exe: "omnishell-wallpaper",
        title: "Wallpaper Studio",
        desc: "Desktop wallpaper slideshow & folder picker",
        keywords: "wallpaper background slideshow",
        enabled: |f| f.wallpaper,
    },
    ToolSpec {
        exe: "omnishell-capture",
        title: "Screen Capture",
        desc: "Region screenshot & animated GIF recorder",
        keywords: "capture screenshot snip gif record",
        enabled: |f| f.capture,
    },
    ToolSpec {
        exe: "omnishell-photo",
        title: "Photo Viewer",
        desc: "Fast lightweight image viewer",
        keywords: "photo image viewer picture",
        enabled: |f| f.photo,
    },
    ToolSpec {
        exe: "omnishell-audio",
        title: "Audio Switcher",
        desc: "LAN audio server & device volume control",
        keywords: "audio sound volume speaker device",
        enabled: |f| f.audio,
    },
    ToolSpec {
        exe: "omnishell-winmgr",
        title: "Window Manager",
        desc: "Pin, roll/shade, glass opacity & window shelf",
        keywords: "winmgr window pin roll glass transparency",
        enabled: |f| f.winmgr,
    },
    ToolSpec {
        exe: "omnishell-workspaces",
        title: "Workspaces",
        desc: "Virtual desktops, DesktopOK & Fences",
        keywords: "workspaces virtual desktop fences",
        enabled: |f| f.workspaces,
    },
    ToolSpec {
        exe: "omnishell-search",
        title: "File Search Window",
        desc: "Standalone MFT/USN instant file finder",
        keywords: "search find mft files",
        enabled: |_| true,
    },
    ToolSpec {
        exe: "omnishell-panic",
        title: "Panic Widget",
        desc: "Floating desktop panic / boss-key pill",
        keywords: "panic widget floating boss",
        enabled: |f| f.panic_widget,
    },
    ToolSpec {
        exe: "omnishell-radial",
        title: "Radial Launcher",
        desc: "Ctrl+Space circular quick launcher ring",
        keywords: "radial ring launcher",
        enabled: |f| f.radial,
    },
];

struct ActionSpec {
    kind: QuickActionKind,
    title: &'static str,
    desc: &'static str,
    keywords: &'static str,
}

const ACTION_SPECS: &[ActionSpec] = &[
    ActionSpec {
        kind: QuickActionKind::Panic,
        title: "Panic / Boss Key",
        desc: "Mute audio, minimize windows & open decoy app",
        keywords: "panic boss mute hide decoy emergency",
    },
    ActionSpec {
        kind: QuickActionKind::NightLight,
        title: "Toggle Night Light",
        desc: "Switch display color temperature (3400K warm / 6500K day)",
        keywords: "night light kelvin warm blue filter tint",
    },
    ActionSpec {
        kind: QuickActionKind::KeepAwake,
        title: "Toggle Keep Awake",
        desc: "Prevent display sleep and idle screensaver",
        keywords: "keep awake caffeine sleep display stay",
    },
    ActionSpec {
        kind: QuickActionKind::MinimizeAll,
        title: "Minimize All Windows",
        desc: "Clear desktop by minimizing all visible windows",
        keywords: "minimize all show desktop clear windows",
    },
    ActionSpec {
        kind: QuickActionKind::OpenHub,
        title: "Open OmniShell Hub",
        desc: "Open Control Hub & all OmniShell settings",
        keywords: "open hub omnishell settings preferences config",
    },
];

/// Evaluate inline math expressions (`2+2*2`, `(10+5)/3`, `2^10`, or `= 42`).
/// Returns `Some(formatted_number)` only when an operator/parens or leading `=` is present.
pub fn try_eval_calc(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let explicit_eq = trimmed.starts_with('=');
    let expr = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
    if expr.is_empty() {
        return None;
    }
    let has_math_op = expr
        .chars()
        .any(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')'));
    if !explicit_eq && !has_math_op {
        return None;
    }
    let val = eval_expr(expr).ok()?;
    if !val.is_finite() {
        return None;
    }
    if (val - val.round()).abs() < 1e-10 && val.abs() < 1e15 {
        Some(format!("{}", val.round() as i64))
    } else {
        let s = format!("{val:.8}");
        Some(s.trim_end_matches('0').trim_end_matches('.').to_string())
    }
}

/// Built-in Windows commands, Control Panel applets, and `ms-settings:` / `shell:` targets.
pub fn builtin_windows_apps() -> Vec<AppEntry> {
    vec![
        AppEntry {
            name: "Command Prompt".into(),
            target: "cmd.exe".into(),
            args: String::new(),
            keywords: "cmd command prompt terminal console".into(),
        },
        AppEntry {
            name: "PowerShell".into(),
            target: "powershell.exe".into(),
            args: String::new(),
            keywords: "ps powershell terminal shell".into(),
        },
        AppEntry {
            name: "Windows Terminal".into(),
            target: "wt.exe".into(),
            args: String::new(),
            keywords: "wt terminal console".into(),
        },
        AppEntry {
            name: "Control Panel".into(),
            target: "control.exe".into(),
            args: String::new(),
            keywords: "control panel settings".into(),
        },
        AppEntry {
            name: "Windows Settings".into(),
            target: "ms-settings:".into(),
            args: String::new(),
            keywords: "ms-settings settings windows preferences".into(),
        },
        AppEntry {
            name: "Display Settings".into(),
            target: "ms-settings:display".into(),
            args: String::new(),
            keywords: "ms-settings:display monitor resolution scale".into(),
        },
        AppEntry {
            name: "Installed Apps (Shell)".into(),
            target: "shell:AppsFolder".into(),
            args: String::new(),
            keywords: "shell:appsfolder programs apps".into(),
        },
        AppEntry {
            name: "Registry Editor".into(),
            target: "regedit.exe".into(),
            args: String::new(),
            keywords: "regedit registry".into(),
        },
        AppEntry {
            name: "Services".into(),
            target: "services.msc".into(),
            args: String::new(),
            keywords: "services msc".into(),
        },
        AppEntry {
            name: "Device Manager".into(),
            target: "devmgmt.msc".into(),
            args: String::new(),
            keywords: "devmgmt device manager drivers".into(),
        },
        AppEntry {
            name: "Resource Monitor".into(),
            target: "resmon.exe".into(),
            args: String::new(),
            keywords: "resmon resource monitor cpu disk network".into(),
        },
        AppEntry {
            name: "Paint".into(),
            target: "mspaint.exe".into(),
            args: String::new(),
            keywords: "mspaint paint draw".into(),
        },
        AppEntry {
            name: "Snipping Tool".into(),
            target: "snippingtool.exe".into(),
            args: String::new(),
            keywords: "snipping tool screenshot".into(),
        },
    ]
}

fn score_match(title: &str, keywords: &str, q: &str) -> Option<(u8, usize)> {
    let ql = q.to_lowercase();
    if title.eq_ignore_ascii_case(q) {
        return Some((0, title.len()));
    }
    if contains_ci(title, &ql) {
        let rank = if title.to_lowercase().starts_with(&ql) {
            1
        } else {
            2
        };
        return Some((rank, title.len()));
    }
    if keywords
        .split_whitespace()
        .all(|kw| !contains_ci(kw, &ql))
        && !ql.split_whitespace().all(|term| contains_ci(title, term) || contains_ci(keywords, term))
    {
        return None;
    }
    let rank = if keywords
        .split_whitespace()
        .any(|kw| kw.eq_ignore_ascii_case(q))
    {
        1
    } else {
        3
    };
    Some((rank, title.len()))
}

/// Match enabled OmniShell tools, quick actions, configured HotWords, and Toolbox entries.
pub fn match_tools_and_actions(query: &str, cfg: &OmniConfig) -> Vec<(u8, usize, LauncherItem)> {
    let q = query.trim();
    let mut scored: Vec<(u8, usize, LauncherItem)> = Vec::new();

    if q.is_empty() {
        // Default quick-launch suggestions when the launcher first opens
        for act in ACTION_SPECS {
            scored.push((
                1,
                act.title.len(),
                LauncherItem {
                    kind: ResultKind::Action,
                    title: act.title.into(),
                    subtitle: act.desc.into(),
                    badge: "ACTION",
                    target: LaunchTarget::QuickAction(act.kind),
                },
            ));
        }
        for spec in TOOL_SPECS.iter().take(4) {
            if (spec.enabled)(&cfg.features) {
                scored.push((
                    2,
                    spec.title.len(),
                    LauncherItem {
                        kind: ResultKind::Tool,
                        title: spec.title.into(),
                        subtitle: spec.desc.into(),
                        badge: "TOOL",
                        target: LaunchTarget::OmniTool(spec.exe.into()),
                    },
                ));
            }
        }
        return scored;
    }

    for act in ACTION_SPECS {
        if let Some((rank, len)) = score_match(act.title, act.keywords, q) {
            scored.push((
                rank,
                len,
                LauncherItem {
                    kind: ResultKind::Action,
                    title: act.title.into(),
                    subtitle: act.desc.into(),
                    badge: "ACTION",
                    target: LaunchTarget::QuickAction(act.kind),
                },
            ));
        }
    }

    for spec in TOOL_SPECS {
        if !(spec.enabled)(&cfg.features) {
            continue;
        }
        if let Some((rank, len)) = score_match(spec.title, spec.keywords, q) {
            scored.push((
                rank,
                len,
                LauncherItem {
                    kind: ResultKind::Tool,
                    title: spec.title.into(),
                    subtitle: spec.desc.into(),
                    badge: "TOOL",
                    target: LaunchTarget::OmniTool(spec.exe.into()),
                },
            ));
        }
    }

    for hw in &cfg.hotwords {
        if let Some((rank, len)) = score_match(&hw.keyword, &hw.target, q) {
            let target = if hw.target.starts_with("omnishell-") {
                LaunchTarget::OmniTool(hw.target.clone())
            } else {
                LaunchTarget::ShellTarget {
                    target: hw.target.clone(),
                    args: hw.args.clone(),
                }
            };
            scored.push((
                rank,
                len,
                LauncherItem {
                    kind: ResultKind::Action,
                    title: format!("{} ({})", hw.keyword, hw.target),
                    subtitle: format!("HotWord -> {}", hw.target),
                    badge: "WORD",
                    target,
                },
            ));
        }
    }

    for item in &cfg.toolbox {
        if let Some((rank, len)) = score_match(&item.name, &item.group, q) {
            scored.push((
                rank,
                len,
                LauncherItem {
                    kind: ResultKind::App,
                    title: item.name.clone(),
                    subtitle: format!("Toolbox [{}] - {}", item.group, item.path),
                    badge: "TOOLBOX",
                    target: LaunchTarget::ShellTarget {
                        target: item.path.clone(),
                        args: item.args.clone(),
                    },
                },
            ));
        }
    }

    scored.sort_by(|a, b| (a.0, a.1, &a.2.title).cmp(&(b.0, b.1, &b.2.title)));
    scored
}

/// Match installed Start Menu apps & Windows built-in tools.
pub fn match_apps(query: &str, apps: &[AppEntry]) -> Vec<(u8, usize, LauncherItem)> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let ql = q.to_lowercase();
    for app in apps {
        if let Some((rank, len)) = score_match(&app.name, &app.keywords, &ql) {
            out.push((
                rank,
                len,
                LauncherItem {
                    kind: ResultKind::App,
                    title: app.name.clone(),
                    subtitle: app.target.clone(),
                    badge: "APP",
                    target: LaunchTarget::ShellTarget {
                        target: app.target.clone(),
                        args: app.args.clone(),
                    },
                },
            ));
        }
    }
    out.sort_by(|a, b| (a.0, a.1, &a.2.title).cmp(&(b.0, b.1, &b.2.title)));
    out
}

/// Classify and merge all 4 result categories into a single ranked list.
pub fn build_unified_results(
    query: &str,
    cfg: &OmniConfig,
    apps: &[AppEntry],
    file_hits: &[(bool, String)],
    max_total: usize,
) -> Vec<LauncherItem> {
    let mut results = Vec::with_capacity(max_total);
    let mut seen: HashSet<String> = HashSet::new();

    // 1. Inline Calculator always sits at index 0 when valid
    if let Some(calc_val) = try_eval_calc(query) {
        results.push(LauncherItem {
            kind: ResultKind::Calc,
            title: format!("= {calc_val}"),
            subtitle: "Press Enter to copy result to clipboard".into(),
            badge: "CALC",
            target: LaunchTarget::CopyText(calc_val),
        });
    }

    // 2. OmniShell Tools & Actions + Installed Apps ranked together by match quality
    let mut combined_commands = match_tools_and_actions(query, cfg);
    combined_commands.extend(match_apps(query, apps));
    combined_commands.sort_by(|a, b| (a.0, a.1, &a.2.title).cmp(&(b.0, b.1, &b.2.title)));

    let cmd_cap = if file_hits.is_empty() {
        max_total
    } else {
        max_total.saturating_sub(4).max(3)
    };
    for (_, _, item) in combined_commands {
        if results.len() >= max_total || results.len() >= cmd_cap + usize::from(try_eval_calc(query).is_some()) {
            break;
        }
        let key = format!("cmd:{}", item.title.to_ascii_lowercase());
        if seen.insert(key) {
            results.push(item);
        }
    }

    // 3. Instant MFT/Fallback File & Folder results
    for (is_dir, path) in file_hits {
        if results.len() >= max_total {
            break;
        }
        let hk = hit_key(path, *is_dir);
        if !seen.insert(hk) {
            continue;
        }
        let title = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(path)
            .to_string();
        results.push(LauncherItem {
            kind: if *is_dir {
                ResultKind::Folder
            } else {
                ResultKind::File
            },
            title,
            subtitle: path.clone(),
            badge: if *is_dir { "DIR" } else { "FILE" },
            target: LaunchTarget::FilePath(path.clone()),
        });
    }

    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calc_query_classification() {
        assert_eq!(try_eval_calc("2+2*2").as_deref(), Some("6"));
        assert_eq!(try_eval_calc("(10+5)/3").as_deref(), Some("5"));
        assert_eq!(try_eval_calc("2^10").as_deref(), Some("1024"));
        assert_eq!(try_eval_calc("7/2").as_deref(), Some("3.5"));
        assert_eq!(try_eval_calc("= 42").as_deref(), Some("42"));
        // Bare numbers without '=' should not hijack file/app search
        assert_eq!(try_eval_calc("2026"), None);
        assert_eq!(try_eval_calc("notes"), None);
        assert_eq!(try_eval_calc("1/0"), None);
    }

    #[test]
    fn test_tool_and_action_matching_respects_feature_flags() {
        let mut cfg = OmniConfig::default();
        let panic_hits = match_tools_and_actions("panic", &cfg);
        assert!(panic_hits
            .iter()
            .any(|(_, _, item)| item.target == LaunchTarget::QuickAction(QuickActionKind::Panic)));

        let night_hits = match_tools_and_actions("night", &cfg);
        assert!(night_hits.iter().any(|(_, _, item)| item.target
            == LaunchTarget::QuickAction(QuickActionKind::NightLight)));

        // Disabling files must filter out Files Explorer from launcher results
        cfg.features.files = false;
        let files_hits = match_tools_and_actions("files", &cfg);
        assert!(!files_hits
            .iter()
            .any(|(_, _, item)| item.target == LaunchTarget::OmniTool("omnishell-files".into())));
    }

    #[test]
    fn test_unified_results_calc_apps_tools_and_files() {
        let cfg = OmniConfig::default();
        let apps = builtin_windows_apps();

        // Calc query places Calc first
        let calc_res = build_unified_results("2+2", &cfg, &apps, &[], 8);
        assert_eq!(calc_res[0].kind, ResultKind::Calc);
        assert_eq!(calc_res[0].title, "= 4");
        assert_eq!(calc_res[0].target, LaunchTarget::CopyText("4".into()));

        // App query matches Windows built-ins
        let cmd_res = build_unified_results("cmd", &cfg, &apps, &[], 8);
        assert!(cmd_res.iter().any(|r| {
            matches!(&r.target, LaunchTarget::ShellTarget { target, .. } if target == "cmd.exe")
        }));

        // File search query integrates file & folder hits without duplicates
        let files = vec![
            (false, "C:\\Users\\Admin\\report.pdf".into()),
            (false, "C:\\Users\\Admin\\report.pdf".into()),
            (true, "C:\\Users\\Admin\\Reports".into()),
        ];
        let file_res = build_unified_results("report", &cfg, &apps, &files, 8);
        let file_count = file_res
            .iter()
            .filter(|r| matches!(r.kind, ResultKind::File | ResultKind::Folder))
            .count();
        assert_eq!(file_count, 2);
    }
}
