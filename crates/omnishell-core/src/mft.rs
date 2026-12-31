use std::collections::HashMap;

/// Compact arena entry for NTFS MFT/USN or background directory-walk indexing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ent {
    pub frn: u64,
    pub parent_frn: u64,
    pub name_off: u32,
    pub name_len: u16,
    pub drive: u8,
    pub is_dir: bool,
}

/// Contiguous UTF-8 arena index for instant filename search and path reconstruction.
#[derive(Debug, Default, Clone)]
pub struct MftIndex {
    pub entries: Vec<Ent>,
    pub names: Vec<u8>,
    pub frn_map: HashMap<(u8, u64), usize>,
}

impl MftIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, drive: u8, frn: u64, parent_frn: u64, name: &str, is_dir: bool) -> usize {
        let off = self.names.len() as u32;
        let bytes = name.as_bytes();
        let len = bytes.len().min(u16::MAX as usize);
        self.names.extend_from_slice(&bytes[..len]);
        let idx = self.entries.len();
        self.entries.push(Ent {
            frn,
            parent_frn,
            name_off: off,
            name_len: len as u16,
            drive,
            is_dir,
        });
        if frn != 0 {
            self.frn_map.insert((drive, frn), idx);
        }
        idx
    }

    pub fn name(&self, ent: &Ent) -> &str {
        let start = ent.name_off as usize;
        let end = start + ent.name_len as usize;
        std::str::from_utf8(&self.names[start..end]).unwrap_or("")
    }

    pub fn full_path(&self, idx: usize) -> String {
        let Some(first) = self.entries.get(idx) else {
            return String::new();
        };
        let drive_ch = (first.drive as char).to_ascii_uppercase();
        let mut parts: Vec<&str> = Vec::new();
        let mut cur = Some(first);
        let mut depth = 0usize;
        while let Some(ent) = cur {
            if depth >= 64 {
                break;
            }
            let n = self.name(ent);
            if !n.is_empty() {
                parts.push(n);
            }
            if ent.parent_frn == 0 || ent.parent_frn == ent.frn {
                break;
            }
            cur = self
                .frn_map
                .get(&(ent.drive, ent.parent_frn))
                .and_then(|&pidx| self.entries.get(pidx));
            depth += 1;
        }
        parts.reverse();
        if parts.is_empty() {
            format!("{drive_ch}:\\")
        } else {
            format!("{drive_ch}:\\{}", parts.join("\\"))
        }
    }

    pub fn search(&self, query: &str, excludes: &[String], max_results: usize) -> Vec<(usize, String)> {
        let q = query.trim();
        let mut out = Vec::new();
        if q.is_empty() || max_results == 0 {
            return out;
        }
        for (idx, ent) in self.entries.iter().enumerate() {
            if out.len() >= max_results {
                break;
            }
            let n = self.name(ent);
            if !contains_ci(n, q) {
                continue;
            }
            let path = self.full_path(idx);
            if excludes.iter().any(|ex| !ex.is_empty() && contains_ci(&path, ex)) {
                continue;
            }
            out.push((idx, path));
        }
        out
    }
}

/// Fast ASCII-first case-insensitive substring check with UTF-8 fallback.
pub fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle.as_bytes();
        if nb.len() > hb.len() {
            return false;
        }
        return hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb));
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Canonical deduplication/sort key for search hits.
pub fn hit_key(path: &str, is_dir: bool) -> String {
    let tag = if is_dir { 'd' } else { 'f' };
    format!("{tag}:{}", path.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mft_index_path_and_search() {
        let mut idx = MftIndex::new();
        idx.push(b'C', 10, 0, "Users", true);
        idx.push(b'C', 20, 10, "Admin", true);
        let target = idx.push(b'C', 30, 20, "Notes.txt", false);
        idx.push(b'C', 40, 10, "node_modules", true);
        idx.push(b'C', 50, 40, "Notes_dep.txt", false);

        assert_eq!(idx.full_path(target), "C:\\Users\\Admin\\Notes.txt");
        assert!(contains_ci("Notes.txt", "notes"));
        assert!(!contains_ci("Notes.txt", "other"));
        assert_eq!(hit_key("C:\\Users\\Notes.txt", false), "f:c:\\users\\notes.txt");
        assert_eq!(hit_key("C:\\Users", true), "d:c:\\users");

        let hits = idx.search("notes", &[String::from("node_modules")], 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, "C:\\Users\\Admin\\Notes.txt");
    }
}
