use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct SearchHit {
    pub path: PathBuf,
    pub size: u64,
    pub is_dir: bool,
    pub matched_line: Option<String>,
}

/// Fast recursive file & optional content finder (`X FIND` + `rust-search` `text:` query).
pub fn find_files(root: &Path, query: &str, max_results: usize) -> Vec<SearchHit> {
    let q = query.trim();
    let (content_q, name_q) = if let Some(rest) = q.strip_prefix("text:") {
        (Some(rest.trim().to_lowercase()), String::new())
    } else {
        (None, q.to_lowercase())
    };

    let mut hits = Vec::new();
    for entry in WalkDir::new(root).max_depth(8).into_iter().filter_map(|e| e.ok()) {
        if hits.len() >= max_results {
            break;
        }
        let name = entry.file_name().to_string_lossy();
        if !name_q.is_empty() && !name.to_lowercase().contains(&name_q) {
            continue;
        }
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);

        if let Some(ref cq) = content_q {
            if is_dir || size > 4 * 1024 * 1024 {
                continue;
            }
            if let Ok(txt) = std::fs::read_to_string(entry.path()) {
                if let Some(line) = txt.lines().find(|l| l.to_lowercase().contains(cq)) {
                    hits.push(SearchHit {
                        path: entry.path().to_path_buf(),
                        size,
                        is_dir,
                        matched_line: Some(line.trim().chars().take(120).collect()),
                    });
                }
            }
        } else {
            hits.push(SearchHit {
                path: entry.path().to_path_buf(),
                size,
                is_dir,
                matched_line: None,
            });
        }
    }
    hits
}

/// Disk-usage breakdown of immediate children of `root` (`wiztree` / `rs-du` style).
pub fn folder_usage(root: &Path) -> Vec<(String, u64, bool)> {
    let mut items = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else { return items; };
    for entry in rd.filter_map(|e| e.ok()) {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = p.is_dir();
        let size = if is_dir {
            WalkDir::new(&p)
                .max_depth(4)
                .into_iter()
                .filter_map(|e| e.ok())
                .filter_map(|e| e.metadata().ok())
                .filter(|m| m.is_file())
                .map(|m| m.len())
                .sum()
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        items.push((name, size, is_dir));
    }
    items.sort_by(|a, b| b.1.cmp(&a.1));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_find_files() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let hits = find_files(&src_dir, "calc.rs", 20);
        assert!(hits.iter().any(|h| h.path.ends_with("calc.rs")));
    }
}
