//! Cached background scanner for Start Menu `.lnk` shortcuts and Windows built-in tools.

use crate::query::{builtin_windows_apps, AppEntry};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

fn cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    Some(base.join("OmniShell").join("apps_cache.txt"))
}

/// Instant load from `%LOCALAPPDATA%\OmniShell\apps_cache.txt`, merged with built-in Windows tools.
pub fn load_cached_apps() -> Vec<AppEntry> {
    let mut apps = builtin_windows_apps();
    let mut seen: HashSet<String> = apps.iter().map(|a| a.name.to_ascii_lowercase()).collect();

    if let Some(p) = cache_path() {
        if let Ok(txt) = fs::read_to_string(p) {
            for line in txt.lines() {
                let mut parts = line.splitn(2, '\t');
                let Some(name) = parts.next() else {
                    continue;
                };
                let Some(target) = parts.next() else {
                    continue;
                };
                if name.is_empty() || target.is_empty() {
                    continue;
                }
                if seen.insert(name.to_ascii_lowercase()) {
                    apps.push(AppEntry {
                        name: name.to_string(),
                        target: target.to_string(),
                        args: String::new(),
                        keywords: "start menu app".into(),
                    });
                }
            }
        }
    }
    apps
}

/// Scan Start Menu `.lnk` / `.url` folders on a background thread and refresh the cache file.
pub fn scan_start_menu_apps() -> Vec<AppEntry> {
    let mut apps = builtin_windows_apps();
    let mut seen: HashSet<String> = apps.iter().map(|a| a.name.to_ascii_lowercase()).collect();
    let mut disk_entries: Vec<(String, String)> = Vec::new();

    let mut roots = Vec::new();
    if let Some(pd) = std::env::var_os("ProgramData") {
        roots.push(
            PathBuf::from(pd)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Some(ad) = std::env::var_os("APPDATA") {
        roots.push(
            PathBuf::from(ad)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }

    for root in roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(root)
            .max_depth(5)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext != "lnk" && ext != "url" && ext != "appref-ms" {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let name = stem.trim();
            if name.is_empty()
                || name.to_ascii_lowercase().contains("uninstall")
                || name.to_ascii_lowercase().contains("readme")
            {
                continue;
            }
            if seen.insert(name.to_ascii_lowercase()) {
                let target = p.to_string_lossy().to_string();
                disk_entries.push((name.to_string(), target.clone()));
                apps.push(AppEntry {
                    name: name.to_string(),
                    target,
                    args: String::new(),
                    keywords: "start menu app".into(),
                });
            }
        }
    }

    if let Some(cp) = cache_path() {
        save_cache(&cp, &disk_entries);
    }
    apps
}

fn save_cache(path: &Path, entries: &[(String, String)]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut out = String::with_capacity(entries.len() * 64);
    for (name, target) in entries {
        out.push_str(name);
        out.push('\t');
        out.push_str(target);
        out.push('\n');
    }
    let _ = fs::write(path, out);
}
