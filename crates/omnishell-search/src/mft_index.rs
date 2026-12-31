//! NTFS MFT + USN Journal arena indexer with binary snapshot cache,
//! `IoPriorityHintVeryLow` background I/O, and non-NTFS/unprivileged directory-walk fallback.
//!
//! Extends `omnishell_core::mft` (`contains_ci`, `hit_key`, `MftIndex`) with a compact
//! FRN-indexed slot table for O(1) USN journal insert/rename/delete and sub-10ms queries.

use omnishell_core::mft::{contains_ci, hit_key, MftIndex as CoreMftIndex};
use std::collections::BinaryHeap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

pub const PIPE_NAME: &str = r"\\.\pipe\omnishell-search";
pub const SNAPSHOT_MAGIC: &[u8; 8] = b"OMNIIDX1";
pub const SNAPSHOT_HEADER: usize = 8 + 6 * 8;

pub const REC_MASK: u64 = (1 << 48) - 1;
pub const MAX_REC: usize = 1 << 28;
pub const MAX_ARENA: usize = u32::MAX as usize;
const FLAG_DIR: u16 = 1;
const SAVE_STEP_BYTES: i64 = 16 << 20;
const SAVE_INTERVAL: Duration = Duration::from_secs(600);
const MAX_READ_RESERVE: usize = 512 << 20;

/// Compact 12-byte record slot indexed by low 48-bit MFT record number (or synthetic walk ID).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct SlotEnt {
    pub parent: u32,
    pub off: u32,
    pub len: u16,
    pub flags: u16,
}

impl SlotEnt {
    pub const fn is_dir(self) -> bool {
        (self.flags & FLAG_DIR) != 0
    }
}

/// Ranked search result produced by `VolumeIndex::search_ranked`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub path: String,
    pub is_dir: bool,
    pub rank: u8,
    pub place_tier: u8,
    pub rec: u32,
}

/// Compact arena + record-slot index for a single volume (`C:`, `D:`, ...).
#[derive(Debug, Clone)]
pub struct VolumeIndex {
    pub drive: char,
    pub ents: Vec<SlotEnt>,
    pub arena: Vec<u8>,
    pub live: usize,
    pub garbage: usize,
    pub settled: bool,
    pub is_ntfs: bool,
    pub complete: bool,
}

impl Default for VolumeIndex {
    fn default() -> Self {
        Self::new('C')
    }
}

impl VolumeIndex {
    pub fn new(drive: char) -> Self {
        Self {
            drive: drive.to_ascii_uppercase(),
            ents: Vec::new(),
            arena: Vec::new(),
            live: 0,
            garbage: 0,
            settled: false,
            is_ntfs: false,
            complete: false,
        }
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    fn slack(&self, chunk: usize, len: usize) -> usize {
        if self.settled {
            chunk
        } else {
            chunk.max(len / 2)
        }
    }

    fn push_name(&mut self, name: &str) -> u32 {
        if self.arena.capacity() - self.arena.len() < name.len() {
            self.arena
                .reserve_exact(self.slack(1 << 20, self.arena.len()));
        }
        let off = self.arena.len() as u32;
        self.arena.extend_from_slice(name.as_bytes());
        off
    }

    /// Insert or update a record (handles both initial MFT enumeration and USN create/rename).
    pub fn insert(&mut self, frn: u64, parent_frn: u64, name: &str, is_dir: bool) {
        let rec = (frn & REC_MASK) as usize;
        if rec >= MAX_REC || name.is_empty() || name.len() > u16::MAX as usize {
            return;
        }
        let old_len = self.ents.get(rec).map_or(0, |e| e.len as usize);
        if self.arena.len().saturating_add(name.len()) > MAX_ARENA {
            if self.garbage == 0 && old_len == 0 {
                return;
            }
            if old_len > 0 {
                self.ents[rec].len = 0;
                self.garbage += old_len;
                self.live = self.live.saturating_sub(1);
            }
            self.compact();
            if self.arena.len().saturating_add(name.len()) > MAX_ARENA {
                return;
            }
        }

        if rec >= self.ents.len() {
            if rec >= self.ents.capacity() {
                let extra = rec + 1 - self.ents.len() + self.slack(1 << 16, self.ents.len());
                self.ents.reserve_exact(extra);
            }
            self.ents.resize(rec + 1, SlotEnt::default());
        }

        let cur_len = self.ents[rec].len as usize;
        if cur_len > 0 {
            self.garbage += cur_len;
        } else {
            self.live += 1;
        }

        let off = self.push_name(name);
        let parent = (parent_frn & REC_MASK) as u32;
        self.ents[rec] = SlotEnt {
            parent,
            off,
            len: name.len() as u16,
            flags: if is_dir { FLAG_DIR } else { 0 },
        };

        if self.garbage > (2 << 20) && self.garbage * 8 > self.arena.len() {
            self.compact();
        }
    }

    /// Rename or move an existing FRN to a new parent and name.
    pub fn rename(&mut self, frn: u64, new_parent_frn: u64, new_name: &str, is_dir: bool) {
        self.insert(frn, new_parent_frn, new_name, is_dir);
    }

    /// Remove a deleted FRN from the index.
    pub fn remove(&mut self, frn: u64) {
        let rec = (frn & REC_MASK) as usize;
        if let Some(e) = self.ents.get_mut(rec) {
            if e.len > 0 {
                self.garbage += e.len as usize;
                e.len = 0;
                e.flags = 0;
                self.live = self.live.saturating_sub(1);
            }
        }
    }

    pub fn name_of(&self, e: &SlotEnt) -> &str {
        let start = e.off as usize;
        let end = start + e.len as usize;
        std::str::from_utf8(&self.arena[start..end]).unwrap_or("")
    }

    pub fn get(&self, rec: u32) -> Option<(u32, &str, bool)> {
        let e = self.ents.get(rec as usize).copied()?;
        if e.len == 0 {
            return None;
        }
        Some((e.parent, self.name_of(&e), e.is_dir()))
    }

    /// Reconstruct full Windows path (`C:\...`) with cycle guard.
    pub fn full_path(&self, mut rec: u32) -> String {
        let mut parts = Vec::with_capacity(12);
        let mut depth = 0usize;
        while let Some((parent, name, _)) = self.get(rec) {
            parts.push(name);
            if parent == 0 || parent == rec || depth >= 256 {
                break;
            }
            rec = parent;
            depth += 1;
        }
        parts.reverse();
        if parts.is_empty() {
            format!("{}:\\", self.drive)
        } else {
            format!("{}:\\{}", self.drive, parts.join("\\"))
        }
    }

    /// Check if any ancestor folder or full path matches an exclusion rule without building a path string first when possible.
    pub fn is_excluded(&self, mut rec: u32, excludes: &[String]) -> bool {
        if excludes.is_empty() {
            return false;
        }
        let mut depth = 0usize;
        let mut segs: Vec<&str> = Vec::with_capacity(12);
        while let Some((parent, name, _)) = self.get(rec) {
            if excludes
                .iter()
                .any(|ex| !ex.is_empty() && !ex.contains('\\') && !ex.contains('/') && !ex.contains(':') && contains_ci(name, ex))
            {
                return true;
            }
            segs.push(name);
            if parent == 0 || parent == rec || depth >= 256 {
                break;
            }
            rec = parent;
            depth += 1;
        }
        // Check rules that include path separators or drive letters
        let has_path_rule = excludes
            .iter()
            .any(|ex| ex.contains('\\') || ex.contains('/') || ex.contains(':'));
        if has_path_rule {
            segs.reverse();
            let path = format!("{}:\\{}", self.drive, segs.join("\\"));
            return excludes
                .iter()
                .any(|ex| !ex.is_empty() && contains_ci(&path, ex));
        }
        false
    }

    /// Compact dead/renamed bytes out of the UTF-8 name arena.
    pub fn compact(&mut self) {
        let mut new_arena = Vec::with_capacity(self.arena.len().saturating_sub(self.garbage));
        for e in self.ents.iter_mut().filter(|e| e.len > 0) {
            let s = e.off as usize;
            let len = e.len as usize;
            let off = new_arena.len() as u32;
            new_arena.extend_from_slice(&self.arena[s..s + len]);
            e.off = off;
        }
        self.arena = new_arena;
        self.garbage = 0;
    }

    /// Shrink internal buffers after initial volume enumeration completes.
    pub fn shrink(&mut self) {
        self.compact();
        self.ents.shrink_to_fit();
        self.arena.shrink_to_fit();
        self.settled = true;
    }

    /// Export live records to `omnishell_core::mft::MftIndex`.
    #[allow(dead_code)]
    pub fn to_core_mft_index(&self) -> CoreMftIndex {
        let mut out = CoreMftIndex::new();
        let drive_byte = self.drive as u8;
        for (rec, e) in self.ents.iter().enumerate() {
            if e.len > 0 {
                out.push(
                    drive_byte,
                    rec as u64,
                    e.parent as u64,
                    self.name_of(e),
                    e.is_dir(),
                );
            }
        }
        out
    }

    /// Ranked search across this volume using `omnishell_core::mft::{contains_ci, hit_key}`.
    pub fn search_ranked(
        &self,
        query: &str,
        excludes: &[String],
        max_results: usize,
    ) -> Vec<SearchMatch> {
        let q = query.trim();
        if q.is_empty() || max_results == 0 {
            return Vec::new();
        }
        let terms: Vec<String> = q.split_whitespace().map(|t| t.to_lowercase()).collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let primary = terms[0].trim_start_matches('*');

        // Bounded max-heap of (rank, place_tier, name_len, is_dir, rec) so we keep the best `max_results`
        // without sorting millions of matches.
        type Cand = (u8, u8, usize, bool, u32);
        let mut heap: BinaryHeap<Cand> = BinaryHeap::with_capacity(max_results + 1);

        for (i, e) in self.ents.iter().enumerate() {
            if e.len == 0 {
                continue;
            }
            let name = self.name_of(e);
            if !terms.iter().all(|t| term_matches(name, t)) {
                continue;
            }
            let rec = i as u32;
            if self.is_excluded(rec, excludes) {
                continue;
            }
            let (rank, stem_len) = score_name(name, primary);
            let cand: Cand = (rank, 1, stem_len, e.is_dir(), rec);
            if heap.len() < max_results * 3 {
                heap.push(cand);
            } else if let Some(mut worst) = heap.peek_mut() {
                if cand < *worst {
                    *worst = cand;
                }
            }
        }

        let mut matches: Vec<SearchMatch> = heap
            .into_vec()
            .into_iter()
            .map(|(rank, _, _, is_dir, rec)| {
                let path = self.full_path(rec);
                let place_tier = compute_place_tier(&path);
                let _hk = hit_key(&path, is_dir);
                SearchMatch {
                    path,
                    is_dir,
                    rank,
                    place_tier,
                    rec,
                }
            })
            .collect();

        matches.sort_unstable_by(|a, b| {
            (a.rank, a.place_tier, a.is_dir, a.path.len(), a.rec)
                .cmp(&(b.rank, b.place_tier, b.is_dir, b.path.len(), b.rec))
        });
        matches.truncate(max_results);
        matches
    }

    /// Serialize snapshot (`OMNIIDX1`) for instant startup.
    pub fn write_to(&self, w: &mut impl Write, jid: u64, usn: i64) -> io::Result<()> {
        w.write_all(SNAPSHOT_MAGIC)?;
        let flags_u64 = u64::from(self.is_ntfs);
        for v in [
            jid,
            usn as u64,
            self.ents.len() as u64,
            self.arena.len() as u64,
            self.live as u64,
            flags_u64,
        ] {
            w.write_all(&v.to_le_bytes())?;
        }
        for e in &self.ents {
            w.write_all(&e.parent.to_le_bytes())?;
            w.write_all(&e.off.to_le_bytes())?;
            w.write_all(&e.len.to_le_bytes())?;
            w.write_all(&e.flags.to_le_bytes())?;
        }
        w.write_all(&self.arena)
    }

    /// Validate and deserialize a binary snapshot (`OMNIIDX1`). Rejects any corrupt or truncated data.
    pub fn read_from(drive: char, b: &[u8]) -> Option<(Self, u64, i64)> {
        if b.len() < SNAPSHOT_HEADER || &b[..8] != SNAPSHOT_MAGIC {
            return None;
        }
        let num = |i: usize| -> u64 {
            u64::from_le_bytes(b[8 + i * 8..16 + i * 8].try_into().unwrap())
        };
        let jid = num(0);
        let usn = num(1) as i64;
        let n_ents = usize::try_from(num(2)).ok()?;
        let arena_len = usize::try_from(num(3)).ok()?;
        let live = usize::try_from(num(4)).ok()?;
        let is_ntfs = (num(5) & 1) != 0;

        if n_ents > MAX_REC || arena_len > MAX_ARENA {
            return None;
        }
        let ents_end = SNAPSHOT_HEADER.checked_add(n_ents.checked_mul(12)?)?;
        if ents_end.checked_add(arena_len) != Some(b.len()) {
            return None;
        }

        let arena = b[ents_end..].to_vec();
        let mut ents = Vec::with_capacity(n_ents);
        let mut used = 0usize;
        let mut counted_live = 0usize;

        for chunk in b[SNAPSHOT_HEADER..ents_end].chunks_exact(12) {
            let parent = u32::from_le_bytes(chunk[0..4].try_into().unwrap());
            let off = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            let len = u16::from_le_bytes(chunk[8..10].try_into().unwrap());
            let flags = u16::from_le_bytes(chunk[10..12].try_into().unwrap());
            let start = off as usize;
            let end = start.checked_add(len as usize)?;
            let slice = arena.get(start..end)?;
            if len > 0 {
                std::str::from_utf8(slice).ok()?;
                counted_live += 1;
            }
            used = used.checked_add(len as usize)?;
            ents.push(SlotEnt {
                parent,
                off,
                len,
                flags,
            });
        }

        if counted_live != live {
            return None;
        }
        let garbage = arena_len.checked_sub(used)?;

        Some((
            Self {
                drive: drive.to_ascii_uppercase(),
                ents,
                arena,
                live,
                garbage,
                settled: true,
                is_ntfs,
                complete: true,
            },
            jid,
            usn,
        ))
    }
}

/// Match plain terms via `omnishell_core::mft::contains_ci`, or `*suffix` anchoring.
pub fn term_matches(name: &str, term_lower: &str) -> bool {
    if let Some(suffix) = term_lower.strip_prefix('*').filter(|s| !s.is_empty()) {
        if name.is_ascii() && suffix.is_ascii() {
            return name.len() >= suffix.len()
                && name.as_bytes()[name.len() - suffix.len()..]
                    .eq_ignore_ascii_case(suffix.as_bytes());
        }
        return name.to_lowercase().ends_with(suffix);
    }
    contains_ci(name, term_lower)
}

/// Score a filename match: `0 = exact/stem exact`, `1 = prefix`, `2 = substring`.
pub fn score_name(name: &str, query_lower: &str) -> (u8, usize) {
    if query_lower.is_empty() {
        return (2, name.len());
    }
    let stem = strip_ext(name);
    if name.is_ascii() && query_lower.is_ascii() {
        let qb = query_lower.as_bytes();
        let nb = name.as_bytes();
        let sb = stem.as_bytes();
        let rank = if sb.eq_ignore_ascii_case(qb) || nb.eq_ignore_ascii_case(qb) {
            0
        } else if nb.len() >= qb.len() && nb[..qb.len()].eq_ignore_ascii_case(qb) {
            1
        } else {
            2
        };
        return (rank, stem.len());
    }
    let nl = name.to_lowercase();
    let sl = strip_ext(&nl);
    let rank = if sl == query_lower || nl == query_lower {
        0
    } else if nl.starts_with(query_lower) {
        1
    } else {
        2
    };
    (rank, stem.len())
}

fn strip_ext(name: &str) -> &str {
    for ext in [".lnk", ".exe", ".url", ".cmd", ".bat"] {
        if name.len() > ext.len()
            && name.as_bytes()[name.len() - ext.len()..].eq_ignore_ascii_case(ext.as_bytes())
        {
            return &name[..name.len() - ext.len()];
        }
    }
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

fn compute_place_tier(path: &str) -> u8 {
    if contains_ci(path, "\\Start Menu\\") {
        0
    } else if contains_ci(path, "\\Desktop\\")
        || contains_ci(path, "\\Documents\\")
        || contains_ci(path, "\\Downloads\\")
    {
        1
    } else if contains_ci(path, "\\Windows\\WinSxS\\")
        || contains_ci(path, "\\Windows\\System32\\")
        || contains_ci(path, "\\$Recycle.Bin\\")
    {
        4
    } else if contains_ci(path, "\\AppData\\") || contains_ci(path, "\\Windows\\") {
        3
    } else {
        2
    }
}

/// Snapshot path: `%LOCALAPPDATA%\OmniShell\index_<drive>.bin`.
pub fn snapshot_path(drive: char) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    Some(
        base.join("OmniShell")
            .join(format!("index_{}.bin", drive.to_ascii_uppercase())),
    )
}

/// Shared state for one drive's live index and USN cursor.
pub struct DriveState {
    pub index: VolumeIndex,
    pub jid: u64,
    pub usn: i64,
    pub saved_usn: Option<i64>,
    pub indexing: bool,
}

impl DriveState {
    pub fn new(drive: char) -> Self {
        Self {
            index: VolumeIndex::new(drive),
            jid: 0,
            usn: 0,
            saved_usn: None,
            indexing: true,
        }
    }
}

/// Search across all active drive states, returning `(is_dir, full_path)` pairs ranked globally.
pub fn search_drives(
    drives: &[Arc<RwLock<DriveState>>],
    query: &str,
    excludes: &[String],
    max_results: usize,
) -> Vec<(bool, String)> {
    let mut all: Vec<SearchMatch> = Vec::new();
    for ds in drives {
        if let Ok(guard) = ds.read() {
            all.extend(guard.index.search_ranked(query, excludes, max_results));
        }
    }
    all.sort_unstable_by(|a, b| {
        (a.rank, a.place_tier, a.is_dir, a.path.len(), a.rec)
            .cmp(&(b.rank, b.place_tier, b.is_dir, b.path.len(), b.rec))
    });
    all.truncate(max_results);
    all.into_iter().map(|m| (m.is_dir, m.path)).collect()
}

/// Load cached `%LOCALAPPDATA%\OmniShell\index_<drive>.bin` if valid.
pub fn load_snapshot_for_drive(drive: char) -> Option<(VolumeIndex, u64, i64)> {
    let path = snapshot_path(drive)?;
    let bytes = read_snapshot_sequential(&path).ok()?;
    VolumeIndex::read_from(drive, &bytes)
}

/// Save snapshot atomically to `%LOCALAPPDATA%\OmniShell\index_<drive>.bin`.
pub fn save_snapshot_for_drive(
    drive: char,
    idx: &VolumeIndex,
    jid: u64,
    usn: i64,
) -> io::Result<()> {
    let Some(path) = snapshot_path(drive) else {
        return Ok(());
    };
    let mut bytes = Vec::new();
    idx.write_to(&mut bytes, jid, usn)?;
    write_snapshot_atomic(&path, &bytes)
}

#[cfg(windows)]
mod win_io {
    use super::*;
    use std::mem::{size_of, zeroed};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_HANDLE_EOF, ERROR_INVALID_HANDLE,
        ERROR_JOURNAL_NOT_ACTIVE, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_SEQUENTIAL_SCAN,
        FILE_IO_PRIORITY_HINT_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileIoPriorityHintInfo, IoPriorityHintVeryLow, OPEN_EXISTING,
        SetFileInformationByHandle,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        CREATE_USN_JOURNAL_DATA, FSCTL_CREATE_USN_JOURNAL, FSCTL_ENUM_USN_DATA,
        FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V0,
        READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0, USN_REASON_FILE_CREATE,
        USN_REASON_FILE_DELETE, USN_REASON_HARD_LINK_CHANGE, USN_REASON_RENAME_NEW_NAME,
    };

    const DRIVE_REMOVABLE_TYPE: u32 = 2;
    const DRIVE_FIXED_TYPE: u32 = 3;

    /// Win32 requires `FILE_IO_PRIORITY_HINT_INFO` aligned on an 8-byte boundary.
    #[repr(C, align(8))]
    struct AlignedIoPriorityHint(FILE_IO_PRIORITY_HINT_INFO);

    pub fn set_very_low_io_priority(handle: HANDLE) -> Result<(), u32> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(ERROR_INVALID_HANDLE);
        }
        let hint = AlignedIoPriorityHint(FILE_IO_PRIORITY_HINT_INFO {
            PriorityHint: IoPriorityHintVeryLow,
        });
        let ok = unsafe {
            SetFileInformationByHandle(
                handle,
                FileIoPriorityHintInfo,
                (&hint.0 as *const FILE_IO_PRIORITY_HINT_INFO).cast(),
                size_of::<FILE_IO_PRIORITY_HINT_INFO>() as u32,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            Err(unsafe { GetLastError() })
        }
    }

    pub fn read_snapshot_sequential(path: &Path) -> io::Result<Vec<u8>> {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
            .open(path)?;
        let reserve = file
            .metadata()
            .ok()
            .and_then(|m| usize::try_from(m.len()).ok())
            .map_or(0, |n| n.min(MAX_READ_RESERVE));
        let mut buf = Vec::new();
        let _ = buf.try_reserve_exact(reserve);
        file.read_to_end(&mut buf)?;
        Ok(buf)
    }

    pub fn write_snapshot_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let name = path.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "snapshot path has no filename")
        })?;
        let mut tmp_name = name.to_os_string();
        tmp_name.push(".tmp");
        let tmp = path.with_file_name(tmp_name);

        let write_res = (|| -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
                .open(&tmp)?;
            let _ = set_very_low_io_priority(file.as_raw_handle() as HANDLE);
            file.write_all(bytes)?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }

    /// Detect ready local drives (`DRIVE_FIXED` or ready `DRIVE_REMOVABLE`) and whether each is NTFS.
    pub fn detect_local_drives() -> Vec<(char, bool)> {
        let mut buf = [0u16; 256];
        let len = unsafe { GetLogicalDriveStringsW(buf.len() as u32, buf.as_mut_ptr()) };
        if len == 0 {
            return vec![('C', true)];
        }
        let mut out = Vec::new();
        for slice in buf[..len as usize].split(|&c| c == 0) {
            if slice.is_empty() {
                continue;
            }
            let dtype = unsafe { GetDriveTypeW(slice.as_ptr()) };
            if dtype != DRIVE_FIXED_TYPE && dtype != DRIVE_REMOVABLE_TYPE {
                continue;
            }
            let Some(&first) = slice.first() else {
                continue;
            };
            let ch = char::from_u32(first as u32)
                .unwrap_or('C')
                .to_ascii_uppercase();
            if let Some(is_ntfs) = check_volume_fs(slice) {
                out.push((ch, is_ntfs));
            }
        }
        out
    }

    fn check_volume_fs(root_wide_nul: &[u16]) -> Option<bool> {
        let mut root = root_wide_nul.to_vec();
        if !root.ends_with(&[0]) {
            root.push(0);
        }
        let mut fs_name = [0u16; 32];
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                fs_name.as_mut_ptr(),
                fs_name.len() as u32,
            )
        };
        if ok == 0 {
            return None;
        }
        let end = fs_name.iter().position(|&c| c == 0).unwrap_or(fs_name.len());
        let fs_str = String::from_utf16_lossy(&fs_name[..end]);
        Some(fs_str.eq_ignore_ascii_case("NTFS"))
    }

    pub fn open_volume_bg(drive: char) -> Result<HANDLE, u32> {
        let path: Vec<u16> = format!("\\\\.\\{}:", drive.to_ascii_uppercase())
            .encode_utf16()
            .chain([0])
            .collect();
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(unsafe { GetLastError() });
        }
        let _ = set_very_low_io_priority(h);
        Ok(h)
    }

    /// Parse `USN_RECORD_V2` entries from an ioctl reply buffer (first 8 bytes = next USN/FRN cursor).
    pub fn parse_usn_records(
        b: &[u8],
        mut f: impl FnMut(u64, u64, u32, u32, String),
    ) {
        let mut off = 8usize;
        while off + 60 <= b.len() {
            let r = &b[off..];
            let len = u32::from_le_bytes(r[0..4].try_into().unwrap()) as usize;
            let major = u16::from_le_bytes(r[4..6].try_into().unwrap());
            if len < 60 || len > r.len() || major != 2 {
                break;
            }
            let frn = u64::from_le_bytes(r[8..16].try_into().unwrap());
            let parent = u64::from_le_bytes(r[16..24].try_into().unwrap());
            let reason = u32::from_le_bytes(r[40..44].try_into().unwrap());
            let attrs = u32::from_le_bytes(r[52..56].try_into().unwrap());
            let nlen = u16::from_le_bytes(r[56..58].try_into().unwrap()) as usize;
            let noff = u16::from_le_bytes(r[58..60].try_into().unwrap()) as usize;
            if noff.saturating_add(nlen) <= len {
                let name_u16: Vec<u16> = r[noff..noff + nlen]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                f(
                    frn,
                    parent,
                    reason,
                    attrs,
                    String::from_utf16_lossy(&name_u16),
                );
            }
            off += len;
        }
    }

    pub fn query_or_create_journal(h: HANDLE) -> Result<USN_JOURNAL_DATA_V0, u32> {
        let mut j: USN_JOURNAL_DATA_V0 = unsafe { zeroed() };
        let mut n = 0u32;
        let query = |j: &mut USN_JOURNAL_DATA_V0, n: &mut u32| unsafe {
            DeviceIoControl(
                h,
                FSCTL_QUERY_USN_JOURNAL,
                ptr::null(),
                0,
                j as *mut _ as _,
                size_of::<USN_JOURNAL_DATA_V0>() as u32,
                n,
                ptr::null_mut(),
            ) != 0
        };
        if query(&mut j, &mut n) {
            return Ok(j);
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_JOURNAL_NOT_ACTIVE {
            return Err(err);
        }
        let create = CREATE_USN_JOURNAL_DATA {
            MaximumSize: 32 << 20,
            AllocationDelta: 8 << 20,
        };
        let created = unsafe {
            DeviceIoControl(
                h,
                FSCTL_CREATE_USN_JOURNAL,
                &create as *const _ as _,
                size_of::<CREATE_USN_JOURNAL_DATA>() as u32,
                ptr::null_mut(),
                0,
                &mut n,
                ptr::null_mut(),
            ) != 0
        };
        if created && query(&mut j, &mut n) {
            Ok(j)
        } else {
            Err(unsafe { GetLastError() })
        }
    }

    pub fn enumerate_ntfs(drive: char, h: HANDLE, stop: &AtomicBool) -> Result<VolumeIndex, u32> {
        let mut idx = VolumeIndex::new(drive);
        idx.is_ntfs = true;
        let mut med = MFT_ENUM_DATA_V0 {
            StartFileReferenceNumber: 0,
            LowUsn: 0,
            HighUsn: i64::MAX,
        };
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(0);
            }
            let mut n = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    h,
                    FSCTL_ENUM_USN_DATA,
                    &med as *const _ as _,
                    size_of::<MFT_ENUM_DATA_V0>() as u32,
                    buf.as_mut_ptr() as _,
                    buf.len() as u32,
                    &mut n,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                let e = unsafe { GetLastError() };
                if e == ERROR_HANDLE_EOF {
                    idx.shrink();
                    idx.complete = true;
                    return Ok(idx);
                }
                return Err(e);
            }
            if (n as usize) < 8 {
                break;
            }
            let b = &buf[..n as usize];
            med.StartFileReferenceNumber = u64::from_le_bytes(b[..8].try_into().unwrap());
            parse_usn_records(b, |frn, parent, _, attrs, name| {
                let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                idx.insert(frn, parent, &name, is_dir);
            });
        }
        idx.shrink();
        idx.complete = true;
        Ok(idx)
    }

    fn apply_usn_event(
        idx: &mut VolumeIndex,
        frn: u64,
        parent: u64,
        reason: u32,
        attrs: u32,
        name: &str,
    ) {
        let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
        if (reason & USN_REASON_FILE_DELETE) != 0 && (reason & USN_REASON_RENAME_NEW_NAME) == 0 {
            idx.remove(frn);
        } else if (reason & USN_REASON_RENAME_NEW_NAME) != 0 {
            idx.rename(frn, parent, name, is_dir);
        } else if (reason & (USN_REASON_FILE_CREATE | USN_REASON_HARD_LINK_CHANGE)) != 0 {
            idx.insert(frn, parent, name, is_dir);
        }
    }

    fn tail_usn_journal(
        drive: char,
        h: HANDLE,
        shared: &Arc<RwLock<DriveState>>,
        stop: &AtomicBool,
    ) -> Result<(), u32> {
        let mask = USN_REASON_HARD_LINK_CHANGE
            | USN_REASON_FILE_CREATE
            | USN_REASON_FILE_DELETE
            | USN_REASON_RENAME_NEW_NAME;
        let mut buf = vec![0u8; 64 << 10];
        let (jid, mut usn) = shared.read().map(|g| (g.jid, g.usn)).map_err(|_| 0u32)?;
        let mut last_save = Instant::now();

        while !stop.load(Ordering::Relaxed) {
            let rd = READ_USN_JOURNAL_DATA_V0 {
                StartUsn: usn,
                ReasonMask: mask,
                ReturnOnlyOnClose: 0,
                Timeout: 1,
                BytesToWaitFor: 1,
                UsnJournalID: jid,
            };
            let mut n = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    h,
                    FSCTL_READ_USN_JOURNAL,
                    &rd as *const _ as _,
                    size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                    buf.as_mut_ptr() as _,
                    buf.len() as u32,
                    &mut n,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(unsafe { GetLastError() });
            }
            let n = n as usize;
            if n < 8 {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            let b = &buf[..n];
            let from = usn;
            usn = i64::from_le_bytes(b[..8].try_into().unwrap());
            let caught_up = (usn - from) < (buf.len() as i64);

            if b.len() > 8 {
                if let Ok(mut g) = shared.write() {
                    parse_usn_records(b, |frn, parent, reason, attrs, name| {
                        apply_usn_event(&mut g.index, frn, parent, reason, attrs, &name);
                    });
                    g.usn = usn;
                    g.index.complete = caught_up;
                }
            } else if let Ok(mut g) = shared.write() {
                g.usn = usn;
                g.index.complete = caught_up;
            }

            // Periodic non-blocking snapshot save when USN advances enough
            let should_save = {
                shared
                    .read()
                    .ok()
                    .map(|g| {
                        g.saved_usn.is_none_or(|s| g.usn - s >= SAVE_STEP_BYTES)
                            && last_save.elapsed() >= SAVE_INTERVAL
                    })
                    .unwrap_or(false)
            };
            if should_save {
                let snap_bytes = shared.read().ok().and_then(|g| {
                    let mut v = Vec::new();
                    g.index.write_to(&mut v, g.jid, g.usn).ok()?;
                    Some((v, g.usn))
                });
                if let Some((bytes, snap_usn)) = snap_bytes {
                    if let Some(p) = snapshot_path(drive) {
                        if write_snapshot_atomic(&p, &bytes).is_ok() {
                            if let Ok(mut g) = shared.write() {
                                g.saved_usn = Some(snap_usn);
                            }
                        }
                    }
                    last_save = Instant::now();
                }
            }

            if caught_up {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        Ok(())
    }

    /// Non-blocking directory-walk fallback for non-NTFS volumes (FAT32/exFAT/network)
    /// or unprivileged execution (`ERROR_ACCESS_DENIED` on `\\.\X:`).
    pub fn walk_drive_fallback(
        drive: char,
        is_ntfs: bool,
        shared: &Arc<RwLock<DriveState>>,
        stop: &AtomicBool,
    ) {
        let mut idx = VolumeIndex::new(drive);
        idx.is_ntfs = is_ntfs;
        let root = PathBuf::from(format!("{}:\\", drive.to_ascii_uppercase()));
        let mut stack: Vec<(u64, PathBuf)> = vec![(0, root)];
        let mut next_rec = 1u64;
        let mut batch_count = 0usize;

        while let Some((parent_rec, dir)) = stack.pop() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Ok(rd) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.filter_map(|e| e.ok()) {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if name.is_empty() {
                    continue;
                }
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                let is_dir = ft.is_dir();
                // Skip NTFS junction/reparse points to avoid infinite traversal cycles
                if let Ok(meta) = entry.metadata() {
                    if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                        continue;
                    }
                }
                let rec = next_rec;
                next_rec += 1;
                idx.insert(rec, parent_rec, &name, is_dir);
                batch_count += 1;

                if is_dir
                    && !name.eq_ignore_ascii_case("$Recycle.Bin")
                    && !name.eq_ignore_ascii_case("System Volume Information")
                {
                    stack.push((rec, entry.path()));
                }

                // Publish partial results periodically so queries work while walking
                if batch_count >= 2500 {
                    batch_count = 0;
                    if let Ok(mut g) = shared.write() {
                        g.index = idx.clone();
                        g.indexing = true;
                    }
                    std::thread::yield_now();
                }
            }
        }

        idx.shrink();
        idx.complete = true;
        if let Ok(mut g) = shared.write() {
            g.index = idx.clone();
            g.indexing = false;
        }
        let _ = save_snapshot_for_drive(drive, &idx, 0, 0);
    }

    pub fn journal_snapshot_valid(jid: u64, usn: i64, j: &USN_JOURNAL_DATA_V0) -> bool {
        jid != 0 && jid == j.UsnJournalID && usn <= j.NextUsn && usn >= j.FirstUsn
    }

    /// Background drive maintainer: loads snapshot immediately, tries NTFS MFT + USN journal,
    /// and seamlessly falls back to background directory-walk when unprivileged or non-NTFS.
    pub fn maintain_drive(
        drive: char,
        is_ntfs: bool,
        shared: Arc<RwLock<DriveState>>,
        stop: Arc<AtomicBool>,
    ) {
        // 1. Instant startup from %LOCALAPPDATA%\OmniShell\index_<drive>.bin
        if let Some((snap_idx, snap_jid, snap_usn)) = load_snapshot_for_drive(drive) {
            if let Ok(mut g) = shared.write() {
                g.index = snap_idx;
                g.jid = snap_jid;
                g.usn = snap_usn;
                g.saved_usn = Some(snap_usn);
                g.indexing = false;
            }
        }

        if !is_ntfs {
            while !stop.load(Ordering::Relaxed) {
                walk_drive_fallback(drive, false, &shared, &stop);
                for _ in 0..300 {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            return;
        }

        // 2. Try NTFS MFT + USN Journal with IoPriorityHintVeryLow
        let mut backoff = 5u64;
        while !stop.load(Ordering::Relaxed) {
            match open_volume_bg(drive) {
                Ok(h) => {
                    let j_res = query_or_create_journal(h);
                    match j_res {
                        Ok(j) => {
                            let can_resume = {
                                shared
                                    .read()
                                    .ok()
                                    .map(|g| {
                                        !g.index.is_empty()
                                            && journal_snapshot_valid(g.jid, g.usn, &j)
                                    })
                                    .unwrap_or(false)
                            };
                            if !can_resume {
                                match enumerate_ntfs(drive, h, &stop) {
                                    Ok(idx) => {
                                        let _ = save_snapshot_for_drive(
                                            drive,
                                            &idx,
                                            j.UsnJournalID,
                                            j.NextUsn,
                                        );
                                        if let Ok(mut g) = shared.write() {
                                            g.index = idx;
                                            g.jid = j.UsnJournalID;
                                            g.usn = j.NextUsn;
                                            g.saved_usn = Some(j.NextUsn);
                                            g.indexing = false;
                                        }
                                    }
                                    Err(_) => {
                                        unsafe { CloseHandle(h) };
                                        walk_drive_fallback(drive, true, &shared, &stop);
                                        return;
                                    }
                                }
                            }
                            let t0 = Instant::now();
                            let tail_res = tail_usn_journal(drive, h, &shared, &stop);
                            unsafe { CloseHandle(h) };
                            if let Err(err) = tail_res {
                                // ERROR_JOURNAL_ENTRY_DELETED (1181) / ERROR_JOURNAL_NOT_ACTIVE (1179)
                                if err == 1181 || err == 1179 {
                                    if let Ok(mut g) = shared.write() {
                                        g.jid = 0;
                                        g.usn = 0;
                                        g.saved_usn = None;
                                        g.index = VolumeIndex::new(drive);
                                        g.indexing = true;
                                    }
                                    if let Some(p) = snapshot_path(drive) {
                                        let _ = fs::remove_file(p);
                                    }
                                }
                            }
                            if t0.elapsed() >= Duration::from_secs(60) {
                                backoff = 5;
                            }
                        }
                        Err(_) => {
                            unsafe { CloseHandle(h) };
                            walk_drive_fallback(drive, true, &shared, &stop);
                            return;
                        }
                    }
                }
                Err(_) => {
                    // ERROR_ACCESS_DENIED (5) or unprivileged: seamless non-blocking fallback walk
                    walk_drive_fallback(drive, is_ntfs, &shared, &stop);
                    return;
                }
            }
            for _ in 0..backoff {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            backoff = (backoff * 2).min(60);
        }
    }

    pub fn load_or_fallback_search(query: &str, excludes: &[String], max_results: usize) -> Vec<(bool, String)> {
        let drives = detect_local_drives();
        let mut results = Vec::new();
        let mut had_snapshot = false;
        for (d, _) in &drives {
            if let Some((idx, _, _)) = load_snapshot_for_drive(*d) {
                had_snapshot = true;
                for m in idx.search_ranked(query, excludes, max_results) {
                    results.push((m.is_dir, m.path));
                }
            }
        }
        if had_snapshot {
            results.truncate(max_results);
            return results;
        }
        // Quick bounded fallback when neither pipe nor snapshot is present
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
        let hits = omnishell_core::search::find_files(Path::new(&home), query, max_results);
        hits.into_iter()
            .filter(|h| {
                let ps = h.path.to_string_lossy();
                !excludes.iter().any(|ex| !ex.is_empty() && contains_ci(&ps, ex))
            })
            .map(|h| (h.is_dir, h.path.to_string_lossy().to_string()))
            .collect()
    }
}

#[cfg(not(windows))]
mod win_io {
    use super::*;
    pub fn read_snapshot_sequential(path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }
    pub fn write_snapshot_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        fs::write(path, bytes)
    }
    pub fn detect_local_drives() -> Vec<(char, bool)> {
        vec![('C', false)]
    }
    pub fn maintain_drive(
        _drive: char,
        _is_ntfs: bool,
        _shared: Arc<RwLock<DriveState>>,
        _stop: Arc<AtomicBool>,
    ) {
    }
    pub fn load_or_fallback_search(
        _query: &str,
        _excludes: &[String],
        _max_results: usize,
    ) -> Vec<(bool, String)> {
        Vec::new()
    }
}

pub use win_io::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_volume() -> VolumeIndex {
        let mut idx = VolumeIndex::new('C');
        idx.insert(5, 0, "Users", true);
        idx.insert(6, 5, "Admin", true);
        idx.insert(7, 6, "Report Final.txt", false);
        idx.insert(8, 6, "report", false);
        idx.insert(9, 0, "Windows", true);
        idx.insert(10, 9, "WinSxS", true);
        idx.insert(11, 10, "hosts", false);
        idx.insert(12, 6, "hosts", false);
        idx
    }

    #[test]
    fn test_mft_index_insert_rename_delete_and_path() {
        let mut idx = sample_volume();
        assert_eq!(idx.len(), 8);
        // FRNs on NTFS carry a 16-bit sequence number in top bits
        idx.insert((4 << 48) | 20, (9 << 48) | 6, "draft.md", false);
        assert_eq!(idx.full_path(20), "C:\\Users\\Admin\\draft.md");
        assert_eq!(idx.len(), 9);

        // Rename record 20 to new parent & name
        idx.rename((5 << 48) | 20, 5, "published.md", false);
        assert_eq!(idx.full_path(20), "C:\\Users\\published.md");
        assert_eq!(idx.len(), 9);
        assert!(idx.garbage > 0);

        // Delete record 7
        idx.remove((2 << 48) | 7);
        assert_eq!(idx.len(), 8);
        assert!(idx.get(7).is_none());

        // Bridge to omnishell_core::mft::MftIndex
        let core = idx.to_core_mft_index();
        assert_eq!(core.len(), 8);
        let core_hits = core.search("published", &[], 10);
        assert_eq!(core_hits.len(), 1);
        assert_eq!(core_hits[0].1, "C:\\Users\\published.md");
    }

    #[test]
    fn test_mft_index_ranking_and_exclusions() {
        let mut idx = sample_volume();
        idx.insert(30, 0, "ProgramData", true);
        idx.insert(31, 30, "Start Menu", true);
        idx.insert(32, 31, "Programs", true);
        idx.insert(33, 32, "OmniNotes.lnk", false);
        idx.insert(34, 6, "omninotes-guide.pdf", false);
        idx.insert(35, 6, "my_omninotes_backup.txt", false);

        let hits = idx.search_ranked("report", &[], 10);
        assert_eq!(hits.len(), 2);
        // Exact match "report" ranks before substring/prefix "Report Final.txt"
        assert_eq!(hits[0].path, "C:\\Users\\Admin\\report");
        assert_eq!(hits[1].path, "C:\\Users\\Admin\\Report Final.txt");

        // Start Menu shortcut / exact stem vs prefix vs substring
        let note_hits = idx.search_ranked("omninotes", &[], 10);
        assert_eq!(note_hits[0].path, "C:\\ProgramData\\Start Menu\\Programs\\OmniNotes.lnk");
        assert_eq!(note_hits[1].path, "C:\\Users\\Admin\\omninotes-guide.pdf");
        assert_eq!(note_hits[2].path, "C:\\Users\\Admin\\my_omninotes_backup.txt");

        // Exclusions filter out WinSxS / Windows
        let filtered = idx.search_ranked("hosts", &[String::from("WinSxS")], 10);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].path, "C:\\Users\\Admin\\hosts");
    }

    #[test]
    fn test_mft_index_snapshot_roundtrip_and_corruption_guard() {
        let mut idx = sample_volume();
        idx.is_ntfs = true;
        idx.rename(8, 6, "report_v2", false); // leaves garbage
        idx.remove(11);

        let mut bytes = Vec::new();
        idx.write_to(&mut bytes, 777, 123456).unwrap();

        let (back, jid, usn) = VolumeIndex::read_from('C', &bytes).expect("valid snapshot");
        assert_eq!(jid, 777);
        assert_eq!(usn, 123456);
        assert_eq!(back.len(), idx.len());
        assert_eq!(back.garbage, idx.garbage);
        assert!(back.is_ntfs);
        assert_eq!(back.full_path(8), "C:\\Users\\Admin\\report_v2");
        assert!(back.get(11).is_none());

        // Corrupt/truncated snapshots must be rejected cleanly
        assert!(VolumeIndex::read_from('C', &[]).is_none());
        assert!(VolumeIndex::read_from('C', &bytes[..bytes.len() - 1]).is_none());
        let mut bad_magic = bytes.clone();
        bad_magic[0] ^= 0xFF;
        assert!(VolumeIndex::read_from('C', &bad_magic).is_none());
        let mut bad_utf8 = bytes.clone();
        *bad_utf8.last_mut().unwrap() = 0xFF;
        assert!(VolumeIndex::read_from('C', &bad_utf8).is_none());
    }

    #[test]
    fn test_search_across_multiple_drives() {
        let mut c = VolumeIndex::new('C');
        c.insert(1, 0, "Users", true);
        c.insert(2, 1, "notes.txt", false);
        let mut d = VolumeIndex::new('D');
        d.insert(1, 0, "Work", true);
        d.insert(2, 1, "notes", false);

        let ds_c = Arc::new(RwLock::new(DriveState {
            index: c,
            jid: 1,
            usn: 10,
            saved_usn: None,
            indexing: false,
        }));
        let ds_d = Arc::new(RwLock::new(DriveState {
            index: d,
            jid: 2,
            usn: 20,
            saved_usn: None,
            indexing: false,
        }));

        let hits = search_drives(&[ds_c, ds_d], "notes", &[], 10);
        assert_eq!(hits.len(), 2);
        // Exact match "notes" on D: outranks prefix "notes.txt" on C:
        assert_eq!(hits[0], (false, "D:\\Work\\notes".to_string()));
        assert_eq!(hits[1], (false, "C:\\Users\\notes.txt".to_string()));
    }

    #[cfg(windows)]
    #[test]
    fn test_io_priority_hint_and_atomic_snapshot_file() {
        use std::os::windows::io::AsRawHandle;
        let tmp_dir = std::env::temp_dir().join(format!("omnishell_mft_snap_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).unwrap();
        let snap_file = tmp_dir.join("index_C.bin");

        let idx = sample_volume();
        let mut bytes = Vec::new();
        idx.write_to(&mut bytes, 99, 5000).unwrap();
        write_snapshot_atomic(&snap_file, &bytes).unwrap();
        assert!(!tmp_dir.join("index_C.bin.tmp").exists());

        let loaded = read_snapshot_sequential(&snap_file).unwrap();
        let (back, jid, usn) = VolumeIndex::read_from('C', &loaded).unwrap();
        assert_eq!((jid, usn, back.len()), (99, 5000, idx.len()));

        let f = OpenOptions::new().read(true).open(&snap_file).unwrap();
        assert!(set_very_low_io_priority(f.as_raw_handle() as _).is_ok());
        drop(f);

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[cfg(windows)]
    #[test]
    fn test_journal_snapshot_valid_requires_first_usn() {
        use windows_sys::Win32::System::Ioctl::USN_JOURNAL_DATA_V0;
        let j = USN_JOURNAL_DATA_V0 {
            UsnJournalID: 42,
            FirstUsn: 1000,
            NextUsn: 5000,
            ..unsafe { std::mem::zeroed() }
        };
        assert!(journal_snapshot_valid(42, 1000, &j));
        assert!(journal_snapshot_valid(42, 3000, &j));
        assert!(journal_snapshot_valid(42, 5000, &j));
        assert!(!journal_snapshot_valid(42, 500, &j));
        assert!(!journal_snapshot_valid(42, 0, &j));
        assert!(!journal_snapshot_valid(42, 5001, &j));
        assert!(!journal_snapshot_valid(99, 3000, &j));
        assert!(!journal_snapshot_valid(0, 3000, &j));
    }
}
