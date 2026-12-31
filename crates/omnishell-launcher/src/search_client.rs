//! Named-pipe client (`\\.\pipe\omnishell-search`) with non-blocking async fallback.

use omnishell_core::config::OmniConfig;
use omnishell_core::mft::{contains_ci, hit_key};
use omnishell_ui::to_wide;
use std::collections::BinaryHeap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use walkdir::WalkDir;

pub const SEARCH_PIPE: &str = r"\\.\pipe\omnishell-search";
const SNAP_MAGIC: &[u8; 8] = b"OMNIIDX1";
const SNAP_HEADER: usize = 8 + 6 * 8;
const FLAG_DIR: u16 = 1;

/// Query `\\.\pipe\omnishell-search` if the search service is running (<10ms).
pub fn query_pipe(query: &str, max_results: usize) -> Option<Vec<(bool, String)>> {
    let q = query.trim();
    if q.is_empty() {
        return Some(Vec::new());
    }
    let mut f = match OpenOptions::new().read(true).write(true).open(SEARCH_PIPE) {
        Ok(f) => f,
        Err(e) if e.raw_os_error() == Some(231) => {
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
                let wide = to_wide(SEARCH_PIPE);
                if unsafe { WaitNamedPipeW(wide.as_ptr(), 50) } == 0 {
                    return None;
                }
            }
            OpenOptions::new().read(true).write(true).open(SEARCH_PIPE).ok()?
        }
        Err(_) => return None,
    };
    f.write_all(format!("{q}\n").as_bytes()).ok()?;
    f.flush().ok()?;

    let mut resp = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match f.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => resp.extend_from_slice(&chunk[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::BrokenPipe
                    || e.kind() == std::io::ErrorKind::NotConnected
                    || matches!(e.raw_os_error(), Some(109) | Some(233)) =>
            {
                break;
            }
            Err(_) => return None,
        }
    }
    let text = String::from_utf8_lossy(&resp);
    let mut out = Vec::new();
    for line in text.lines() {
        if out.len() >= max_results {
            break;
        }
        if let Some(p) = line.strip_prefix("D\t") {
            out.push((true, p.to_string()));
        } else if let Some(p) = line.strip_prefix("F\t") {
            out.push((false, p.to_string()));
        } else if !line.is_empty() {
            out.push((false, line.to_string()));
        }
    }
    Some(out)
}

/// Spawn `tools\omnishell-search.exe --serve` silently in the background if available and not running.
pub fn ensure_search_service_background() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let wide = to_wide(SEARCH_PIPE);
        if unsafe { WaitNamedPipeW(wide.as_ptr(), 10) } != 0 {
            return;
        }
        let exe = OmniConfig::tools_exe_path("omnishell-search");
        if exe.exists() {
            let _ = std::process::Command::new(exe)
                .arg("--serve")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

/// Lightweight read-only view of a cached `%LOCALAPPDATA%\OmniShell\index_<drive>.bin` snapshot.
pub struct CachedSnapshot {
    pub drive: char,
    pub ents: Vec<(u32, u32, u16, u16)>, // (parent, off, len, flags)
    pub arena: Vec<u8>,
}

impl CachedSnapshot {
    pub fn load_all() -> Vec<Self> {
        let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
            return Vec::new();
        };
        let dir = base.join("OmniShell");
        let Ok(rd) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in rd.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.len() == 11
                && name.starts_with("index_")
                && name.ends_with(".bin")
            {
                let drive = name.as_bytes()[6] as char;
                if let Ok(bytes) = fs::read(entry.path()) {
                    if let Some(snap) = Self::parse(drive, &bytes) {
                        out.push(snap);
                    }
                }
            }
        }
        out
    }

    fn parse(drive: char, b: &[u8]) -> Option<Self> {
        if b.len() < SNAP_HEADER || &b[..8] != SNAP_MAGIC {
            return None;
        }
        let num = |i: usize| -> u64 {
            u64::from_le_bytes(b[8 + i * 8..16 + i * 8].try_into().unwrap())
        };
        let n_ents = usize::try_from(num(2)).ok()?;
        let arena_len = usize::try_from(num(3)).ok()?;
        let ents_end = SNAP_HEADER.checked_add(n_ents.checked_mul(12)?)?;
        if ents_end.checked_add(arena_len) != Some(b.len()) {
            return None;
        }
        let arena = b[ents_end..].to_vec();
        let mut ents = Vec::with_capacity(n_ents);
        for c in b[SNAP_HEADER..ents_end].chunks_exact(12) {
            let parent = u32::from_le_bytes(c[0..4].try_into().unwrap());
            let off = u32::from_le_bytes(c[4..8].try_into().unwrap());
            let len = u16::from_le_bytes(c[8..10].try_into().unwrap());
            let flags = u16::from_le_bytes(c[10..12].try_into().unwrap());
            let end = (off as usize).checked_add(len as usize)?;
            let slice = arena.get(off as usize..end)?;
            if len > 0 && std::str::from_utf8(slice).is_err() {
                return None;
            }
            ents.push((parent, off, len, flags));
        }
        Some(Self {
            drive: drive.to_ascii_uppercase(),
            ents,
            arena,
        })
    }

    fn name_of(&self, off: u32, len: u16) -> &str {
        let s = off as usize;
        std::str::from_utf8(&self.arena[s..s + len as usize]).unwrap_or("")
    }

    fn full_path(&self, mut rec: u32) -> String {
        let mut parts = Vec::with_capacity(12);
        let mut depth = 0usize;
        while let Some(&(parent, off, len, _)) = self.ents.get(rec as usize) {
            if len == 0 {
                break;
            }
            parts.push(self.name_of(off, len));
            if parent == 0 || parent == rec || depth >= 256 {
                break;
            }
            rec = parent;
            depth += 1;
        }
        parts.reverse();
        format!("{}:\\{}", self.drive, parts.join("\\"))
    }

    pub fn search(&self, query: &str, excludes: &[String], max_results: usize) -> Vec<(bool, String)> {
        let terms: Vec<String> = query.split_whitespace().map(|s| s.to_lowercase()).collect();
        if terms.is_empty() || max_results == 0 {
            return Vec::new();
        }
        let mut heap: BinaryHeap<(u8, usize, bool, u32)> = BinaryHeap::with_capacity(max_results + 1);
        for (i, &(_, off, len, flags)) in self.ents.iter().enumerate() {
            if len == 0 {
                continue;
            }
            let name = self.name_of(off, len);
            if !terms.iter().all(|t| contains_ci(name, t)) {
                continue;
            }
            let rank = if name.eq_ignore_ascii_case(&terms[0]) {
                0
            } else if name.to_lowercase().starts_with(&terms[0]) {
                1
            } else {
                2
            };
            let cand = (rank, name.len(), (flags & FLAG_DIR) != 0, i as u32);
            if heap.len() < max_results * 2 {
                heap.push(cand);
            } else if let Some(mut worst) = heap.peek_mut() {
                if cand < *worst {
                    *worst = cand;
                }
            }
        }
        let mut items: Vec<(u8, usize, bool, String)> = heap
            .into_vec()
            .into_iter()
            .map(|(rank, _, is_dir, rec)| {
                let path = self.full_path(rec);
                let _ = hit_key(&path, is_dir);
                (rank, path.len(), is_dir, path)
            })
            .filter(|(_, _, _, p)| !excludes.iter().any(|ex| !ex.is_empty() && contains_ci(p, ex)))
            .collect();
        items.sort_by(|a, b| (a.0, a.1, &a.3).cmp(&(b.0, b.1, &b.3)));
        items.truncate(max_results);
        items.into_iter().map(|(_, _, d, p)| (d, p)).collect()
    }
}

/// Non-blocking fallback walk over user profile folders when neither the pipe nor a snapshot exists.
/// Aborts immediately if `gen_id != current_gen` or `stop` is signaled.
pub fn fallback_walk_search(
    query: &str,
    excludes: &[String],
    max_results: usize,
    gen_id: u64,
    current_gen: &Arc<AtomicU64>,
    stop: &Arc<AtomicBool>,
) -> Vec<(bool, String)> {
    let terms: Vec<String> = query.split_whitespace().map(|s| s.to_lowercase()).collect();
    if terms.is_empty() || max_results == 0 {
        return Vec::new();
    }
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
    let mut out = Vec::new();
    for entry in WalkDir::new(Path::new(&home))
        .max_depth(6)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !excludes.iter().any(|ex| !ex.is_empty() && contains_ci(&name, ex))
        })
        .filter_map(|e| e.ok())
    {
        if stop.load(Ordering::Relaxed) || current_gen.load(Ordering::Relaxed) != gen_id {
            break;
        }
        let name = entry.file_name().to_string_lossy();
        if !terms.iter().all(|t| contains_ci(&name, t)) {
            continue;
        }
        let p = entry.path().to_string_lossy().to_string();
        if excludes.iter().any(|ex| !ex.is_empty() && contains_ci(&p, ex)) {
            continue;
        }
        out.push((entry.file_type().is_dir(), p));
        if out.len() >= max_results {
            break;
        }
    }
    out
}
