//! 1/2/4-pane virtualized file list model, background directory listing,
//! column sorting, filtering, and Windows file operations (F2 rename, Del recycle, Ctrl+C/X/V).

use crate::icons::{icon_key_for_entry, IconCache};
use crate::tree::{format_bytes_short, norm_path_str};
use omnishell_ui::{dpi_scale, draw_icon_glyph, to_wide, IconKind, ThemePalette};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

static LAST_FILE_OP_STATUS: Mutex<Option<String>> = Mutex::new(None);

fn set_last_file_op_status(msg: String) {
    if let Ok(mut g) = LAST_FILE_OP_STATUS.lock() {
        *g = Some(msg);
    }
}

pub fn take_last_file_op_status() -> Option<String> {
    LAST_FILE_OP_STATUS.lock().ok().and_then(|mut g| g.take())
}

/// Returns `true` if `dst_dir` is the same folder as `src` or a descendant of `src`.
pub fn is_same_or_descendant(src: &Path, dst_dir: &Path) -> bool {
    let src_resolved = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
    let dst_resolved = std::fs::canonicalize(dst_dir).unwrap_or_else(|_| dst_dir.to_path_buf());
    let s = norm_path_str(&src_resolved);
    let d = norm_path_str(&dst_resolved);
    if s == d {
        return true;
    }
    if s.ends_with('\\') {
        d.starts_with(&s)
    } else {
        d.len() > s.len() && d.starts_with(&s) && d.as_bytes()[s.len()] == b'\\'
    }
}

#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};

pub const WM_APP_PANE_LISTED: u32 = 0x8000 + 103; // WM_APP + 103
pub const WM_APP_PANE_RELOAD: u32 = 0x8000 + 104; // WM_APP + 104

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneLayoutMode {
    One = 1,
    Two = 2,
    Four = 4,
}

impl PaneLayoutMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::One,
            4 => Self::Four,
            _ => Self::Two,
        }
    }

    pub fn count(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Size,
    Modified,
    Type,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub name_lower: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified_unix: i64,
    pub modified_str: String,
    pub type_str: String,
    pub icon_key: String,
}

#[derive(Debug, Clone)]
pub struct PaneLoadRequest {
    pub pane_idx: usize,
    pub generation: u64,
    pub path: PathBuf,
}

pub struct PaneLoadResponse {
    pub pane_idx: usize,
    pub generation: u64,
    pub result: Result<Vec<FileEntry>, String>,
}

pub struct PaneState {
    pub id: usize,
    pub path: PathBuf,
    pub history: Vec<PathBuf>,
    pub history_idx: usize,
    pub entries: Vec<FileEntry>,
    pub filtered_indices: Vec<usize>,
    pub filter: String,
    pub sort_col: SortColumn,
    pub sort_asc: bool,
    pub selected: HashSet<usize>, // indices into `filtered_indices`
    pub anchor: Option<usize>,
    pub cursor: usize,
    pub scroll_y: i32,
    pub max_scroll: i32,
    pub loading: bool,
    pub load_gen: u64,
    pub error: Option<String>,
    pub pending_select_path: Option<PathBuf>,
}

impl PaneState {
    pub fn new(id: usize, initial_path: PathBuf) -> Self {
        Self {
            id,
            path: initial_path.clone(),
            history: vec![initial_path],
            history_idx: 0,
            entries: Vec::new(),
            filtered_indices: Vec::new(),
            filter: String::new(),
            sort_col: SortColumn::Name,
            sort_asc: true,
            selected: HashSet::new(),
            anchor: None,
            cursor: 0,
            scroll_y: 0,
            max_scroll: 0,
            loading: false,
            load_gen: 0,
            error: None,
            pending_select_path: None,
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.history_idx > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_idx + 1 < self.history.len()
    }

    pub fn can_go_up(&self) -> bool {
        self.path.parent().is_some()
    }

    pub fn navigate_to(&mut self, target: PathBuf) -> PaneLoadRequest {
        if norm_path_str(&target) != norm_path_str(&self.path) {
            self.history.truncate(self.history_idx + 1);
            self.history.push(target.clone());
            self.history_idx = self.history.len() - 1;
        }
        self.path = target;
        self.filter.clear();
        self.scroll_y = 0;
        self.selected.clear();
        self.anchor = None;
        self.cursor = 0;
        self.refresh_req()
    }

    pub fn go_back(&mut self) -> Option<PaneLoadRequest> {
        if !self.can_go_back() {
            return None;
        }
        self.history_idx -= 1;
        self.path = self.history[self.history_idx].clone();
        self.scroll_y = 0;
        self.selected.clear();
        self.anchor = None;
        self.cursor = 0;
        Some(self.refresh_req())
    }

    pub fn go_forward(&mut self) -> Option<PaneLoadRequest> {
        if !self.can_go_forward() {
            return None;
        }
        self.history_idx += 1;
        self.path = self.history[self.history_idx].clone();
        self.scroll_y = 0;
        self.selected.clear();
        self.anchor = None;
        self.cursor = 0;
        Some(self.refresh_req())
    }

    pub fn go_up(&mut self) -> Option<PaneLoadRequest> {
        if !self.can_go_up() {
            return None;
        }
        let parent = self.path.parent()?.to_path_buf();
        let prev = self.path.clone();
        let mut req = self.navigate_to(parent);
        self.pending_select_path = Some(prev);
        req.path = self.path.clone();
        Some(req)
    }

    pub fn refresh_req(&mut self) -> PaneLoadRequest {
        self.load_gen += 1;
        self.loading = true;
        self.error = None;
        PaneLoadRequest {
            pane_idx: self.id,
            generation: self.load_gen,
            path: self.path.clone(),
        }
    }

    pub fn apply_listing(
        &mut self,
        generation: u64,
        result: Result<Vec<FileEntry>, String>,
    ) -> bool {
        if generation != self.load_gen {
            return false;
        }
        self.loading = false;
        match result {
            Ok(items) => {
                self.entries = items;
                self.error = None;
                self.sort_entries();
                self.rebuild_filter();
                if let Some(target) = self.pending_select_path.take() {
                    self.select_by_path(&target);
                }
            }
            Err(e) => {
                self.entries.clear();
                self.filtered_indices.clear();
                self.selected.clear();
                self.error = Some(e);
            }
        }
        true
    }

    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_string();
        self.scroll_y = 0;
        self.rebuild_filter();
    }

    pub fn toggle_sort(&mut self, col: SortColumn) {
        if self.sort_col == col {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_col = col;
            self.sort_asc = true;
        }
        let prev_paths: HashSet<String> = self
            .selected_paths()
            .into_iter()
            .map(|p| norm_path_str(&p))
            .collect();
        self.sort_entries();
        self.rebuild_filter();
        self.selected.clear();
        for (vis_idx, &ent_idx) in self.filtered_indices.iter().enumerate() {
            if prev_paths.contains(&norm_path_str(&self.entries[ent_idx].path)) {
                self.selected.insert(vis_idx);
            }
        }
    }

    fn sort_entries(&mut self) {
        let col = self.sort_col;
        let asc = self.sort_asc;
        self.entries.sort_by(|a, b| {
            // Folders always stay grouped before files
            let dir_ord = b.is_dir.cmp(&a.is_dir);
            if dir_ord != std::cmp::Ordering::Equal {
                return dir_ord;
            }
            let ord = match col {
                SortColumn::Name => a.name_lower.cmp(&b.name_lower),
                SortColumn::Size => a.size.cmp(&b.size).then(a.name_lower.cmp(&b.name_lower)),
                SortColumn::Modified => a
                    .modified_unix
                    .cmp(&b.modified_unix)
                    .then(a.name_lower.cmp(&b.name_lower)),
                SortColumn::Type => a
                    .type_str
                    .to_ascii_lowercase()
                    .cmp(&b.type_str.to_ascii_lowercase())
                    .then(a.name_lower.cmp(&b.name_lower)),
            };
            if asc { ord } else { ord.reverse() }
        });
    }

    pub fn rebuild_filter(&mut self) {
        let q = self.filter.trim().to_ascii_lowercase();
        self.filtered_indices.clear();
        for (idx, ent) in self.entries.iter().enumerate() {
            if q.is_empty() || ent.name_lower.contains(&q) {
                self.filtered_indices.push(idx);
            }
        }
        self.selected.clear();
        if !self.filtered_indices.is_empty() {
            self.cursor = self.cursor.min(self.filtered_indices.len() - 1);
        } else {
            self.cursor = 0;
        }
    }

    pub fn select_single(&mut self, vis_idx: usize) {
        if vis_idx < self.filtered_indices.len() {
            self.selected.clear();
            self.selected.insert(vis_idx);
            self.anchor = Some(vis_idx);
            self.cursor = vis_idx;
        }
    }

    pub fn toggle_select(&mut self, vis_idx: usize) {
        if vis_idx < self.filtered_indices.len() {
            if self.selected.contains(&vis_idx) {
                self.selected.remove(&vis_idx);
            } else {
                self.selected.insert(vis_idx);
            }
            self.anchor = Some(vis_idx);
            self.cursor = vis_idx;
        }
    }

    pub fn select_range(&mut self, vis_idx: usize) {
        if vis_idx >= self.filtered_indices.len() {
            return;
        }
        let start = self.anchor.unwrap_or(self.cursor).min(vis_idx);
        let end = self.anchor.unwrap_or(self.cursor).max(vis_idx);
        self.selected.clear();
        for i in start..=end {
            self.selected.insert(i);
        }
        self.cursor = vis_idx;
    }

    pub fn move_cursor(&mut self, delta: isize, extend: bool) {
        let len = self.filtered_indices.len();
        if len == 0 {
            return;
        }
        let next = (self.cursor as isize + delta).clamp(0, len as isize - 1) as usize;
        if extend {
            self.select_range(next);
        } else {
            self.select_single(next);
        }
    }

    pub fn select_by_path(&mut self, target: &Path) -> Option<usize> {
        let want = norm_path_str(target);
        for (vis_idx, &ent_idx) in self.filtered_indices.iter().enumerate() {
            if norm_path_str(&self.entries[ent_idx].path) == want {
                self.select_single(vis_idx);
                return Some(vis_idx);
            }
        }
        None
    }

    pub fn entry_at_vis(&self, vis_idx: usize) -> Option<&FileEntry> {
        let &ent_idx = self.filtered_indices.get(vis_idx)?;
        self.entries.get(ent_idx)
    }

    pub fn cursor_entry(&self) -> Option<&FileEntry> {
        if self.selected.contains(&self.cursor) {
            return self.entry_at_vis(self.cursor);
        }
        if let Some(&first) = self.selected.iter().min() {
            return self.entry_at_vis(first);
        }
        self.entry_at_vis(self.cursor)
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        let mut idxs: Vec<usize> = self.selected.iter().copied().collect();
        idxs.sort_unstable();
        idxs.into_iter()
            .filter_map(|vi| self.entry_at_vis(vi).map(|e| e.path.clone()))
            .collect()
    }
}

/// Pure rect geometry for 1 / 2 / 4 panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PaneRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

pub fn compute_pane_rects(area: PaneRect, mode: PaneLayoutMode, gap: i32) -> Vec<PaneRect> {
    let w = area.width();
    let h = area.height();
    match mode {
        PaneLayoutMode::One => vec![area],
        PaneLayoutMode::Two => {
            let left_w = ((w - gap) / 2).max(40);
            let p0 = PaneRect {
                left: area.left,
                top: area.top,
                right: (area.left + left_w).min(area.right),
                bottom: area.bottom,
            };
            let p1 = PaneRect {
                left: (p0.right + gap).min(area.right),
                top: area.top,
                right: area.right,
                bottom: area.bottom,
            };
            vec![p0, p1]
        }
        PaneLayoutMode::Four => {
            let left_w = ((w - gap) / 2).max(40);
            let top_h = ((h - gap) / 2).max(40);
            let mid_x = (area.left + left_w).min(area.right);
            let mid_y = (area.top + top_h).min(area.bottom);
            let r0_right = mid_x;
            let r1_left = (mid_x + gap).min(area.right);
            let c0_bottom = mid_y;
            let c1_top = (mid_y + gap).min(area.bottom);
            vec![
                PaneRect { left: area.left, top: area.top, right: r0_right, bottom: c0_bottom },
                PaneRect { left: r1_left, top: area.top, right: area.right, bottom: c0_bottom },
                PaneRect { left: area.left, top: c1_top, right: r0_right, bottom: area.bottom },
                PaneRect { left: r1_left, top: c1_top, right: area.right, bottom: area.bottom },
            ]
        }
    }
}

fn format_modified_time(st: std::time::SystemTime) -> (i64, String) {
    let secs = match st.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(_) => return (0, String::new()),
    };
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;

    // Howard Hinnant civil-from-days algorithm (UTC)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (secs, format!("{y:04}-{m:02}-{d:02} {hour:02}:{min:02}"))
}

/// Off-UI-thread directory listing.
pub fn list_directory_entries(path: &Path) -> Result<Vec<FileEntry>, String> {
    let rd = std::fs::read_dir(path).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for item in rd.filter_map(|e| e.ok()) {
        let name = item.file_name().to_string_lossy().to_string();
        let full_path = item.path();
        let meta = item.metadata().ok();
        let is_dir = meta
            .as_ref()
            .map(|m| m.is_dir())
            .unwrap_or_else(|| item.file_type().map(|t| t.is_dir()).unwrap_or(false));
        let size = if is_dir {
            0
        } else {
            meta.as_ref().map(|m| m.len()).unwrap_or(0)
        };
        let (modified_unix, modified_str) = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .map(format_modified_time)
            .unwrap_or((0, String::new()));

        let type_str = if is_dir {
            "Folder".to_string()
        } else {
            let ext = full_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            if ext.is_empty() {
                "File".to_string()
            } else {
                format!("{} File", ext.to_ascii_uppercase())
            }
        };

        let icon_key = icon_key_for_entry(&full_path, is_dir);
        entries.push(FileEntry {
            name_lower: name.to_ascii_lowercase(),
            name,
            path: full_path,
            is_dir,
            size,
            modified_unix,
            modified_str,
            type_str,
            icon_key,
        });
    }
    Ok(entries)
}

pub struct PaneWorker {
    req_tx: Sender<(PaneLoadRequest, isize)>,
    resp_rx: Receiver<PaneLoadResponse>,
}

impl PaneWorker {
    pub fn new() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<(PaneLoadRequest, isize)>();
        let (resp_tx, resp_rx) = mpsc::channel::<PaneLoadResponse>();

        std::thread::Builder::new()
            .name("omnishell-pane-list".into())
            .spawn(move || {
                while let Ok((req, notify_hwnd)) = req_rx.recv() {
                    let result = list_directory_entries(&req.path);
                    let _ = resp_tx.send(PaneLoadResponse {
                        pane_idx: req.pane_idx,
                        generation: req.generation,
                        result,
                    });
                    #[cfg(windows)]
                    if notify_hwnd != 0 {
                        unsafe {
                            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                                notify_hwnd as HWND,
                                WM_APP_PANE_LISTED,
                                0,
                                0,
                            );
                        }
                    }
                }
            })
            .ok();

        Self { req_tx, resp_rx }
    }

    pub fn request(&self, req: PaneLoadRequest, notify_hwnd: isize) {
        let _ = self.req_tx.send((req, notify_hwnd));
    }

    pub fn drain_into(&self, panes: &mut [PaneState; 4]) -> Vec<usize> {
        let mut updated = Vec::new();
        while let Ok(resp) = self.resp_rx.try_recv() {
            if let Some(pane) = panes.get_mut(resp.pane_idx) {
                if pane.apply_listing(resp.generation, resp.result) {
                    updated.push(resp.pane_idx);
                }
            }
        }
        updated
    }
}

#[cfg(windows)]
pub fn open_file_shell(path: &Path) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW;

    let verb = to_wide("open");
    let file = to_wide(&path.to_string_lossy());
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOW,
        );
    }
}

#[cfg(not(windows))]
pub fn open_file_shell(_path: &Path) {}

/// Send files/folders to Recycle Bin on a worker thread and trigger pane reload.
#[cfg(windows)]
pub fn delete_to_recycle_async(paths: Vec<PathBuf>, pane_idx: usize, notify_hwnd: isize) {
    if paths.is_empty() {
        return;
    }
    let count = paths.len();
    std::thread::spawn(move || {
        use windows_sys::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        use windows_sys::Win32::UI::Shell::{
            SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
            FO_DELETE, SHFILEOPSTRUCTW,
        };
        let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let com_init = hr == 0 || hr == 1;

        let mut buf: Vec<u16> = Vec::new();
        for p in &paths {
            buf.extend(p.to_string_lossy().encode_utf16());
            buf.push(0);
        }
        buf.push(0);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: std::ptr::null_mut(),
            wFunc: FO_DELETE,
            pFrom: buf.as_ptr(),
            pTo: std::ptr::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
            fAnyOperationsAborted: 0,
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: std::ptr::null(),
        };
        let rc = unsafe { SHFileOperationW(&mut op) };
        let aborted = op.fAnyOperationsAborted != 0;
        if com_init {
            unsafe {
                CoUninitialize();
            }
        }

        if rc != 0 {
            set_last_file_op_status(format!("Delete failed (shell error 0x{rc:X})"));
        } else if aborted {
            set_last_file_op_status("Delete operation aborted".into());
        } else {
            set_last_file_op_status(format!("Moved {count} item(s) to Recycle Bin"));
        }

        unsafe {
            if notify_hwnd != 0 {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    notify_hwnd as HWND,
                    WM_APP_PANE_RELOAD,
                    pane_idx,
                    0,
                );
            }
        }
    });
}

#[cfg(not(windows))]
pub fn delete_to_recycle_async(_paths: Vec<PathBuf>, _pane_idx: usize, _notify_hwnd: isize) {}

/// Copy or cut file paths onto the Windows clipboard (`CF_HDROP` + `Preferred DropEffect`).
#[cfg(windows)]
pub fn copy_paths_to_clipboard(paths: &[PathBuf], is_cut: bool) -> bool {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    use windows_sys::Win32::UI::Shell::DROPFILES;

    if paths.is_empty() {
        return false;
    }

    let mut wide_list: Vec<u16> = Vec::new();
    for p in paths {
        wide_list.extend(p.to_string_lossy().encode_utf16());
        wide_list.push(0);
    }
    wide_list.push(0);

    const CF_HDROP_ID: u32 = 15;
    let hdr_size = std::mem::size_of::<DROPFILES>();
    let total_bytes = hdr_size + wide_list.len() * 2;

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();

        let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes);
        if hmem.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        let df = ptr as *mut DROPFILES;
        (*df).pFiles = hdr_size as u32;
        (*df).fWide = 1;
        std::ptr::copy_nonoverlapping(
            wide_list.as_ptr() as *const u8,
            ptr.add(hdr_size),
            wide_list.len() * 2,
        );
        GlobalUnlock(hmem);

        if SetClipboardData(CF_HDROP_ID, hmem).is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }

        // Write Preferred DropEffect (1 = copy, 2 = move)
        let fmt_name = to_wide("Preferred DropEffect");
        let fmt = RegisterClipboardFormatW(fmt_name.as_ptr());
        if fmt != 0 {
            let eff_mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
            if !eff_mem.is_null() {
                let eff_ptr = GlobalLock(eff_mem) as *mut u32;
                if !eff_ptr.is_null() {
                    *eff_ptr = if is_cut { 2 } else { 1 };
                    GlobalUnlock(eff_mem);
                    if SetClipboardData(fmt, eff_mem).is_null() {
                        GlobalFree(eff_mem);
                    }
                } else {
                    GlobalFree(eff_mem);
                }
            }
        }

        CloseClipboard();
        true
    }
}

#[cfg(windows)]
fn read_clipboard_hdrop() -> Option<(Vec<PathBuf>, bool)> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};

    const CF_HDROP_ID: u32 = 15;
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP_ID) == 0 {
            return None;
        }
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let hdrop = GetClipboardData(CF_HDROP_ID) as HDROP;
        let mut paths = Vec::new();
        if !hdrop.is_null() {
            let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
                if len > 0 {
                    let mut buf = vec![0u16; len as usize + 1];
                    DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..end])));
                }
            }
        }

        let mut is_cut = false;
        let fmt_name = to_wide("Preferred DropEffect");
        let fmt = RegisterClipboardFormatW(fmt_name.as_ptr());
        if fmt != 0 && IsClipboardFormatAvailable(fmt) != 0 {
            let heff = GetClipboardData(fmt);
            if !heff.is_null() {
                let p = GlobalLock(heff) as *const u32;
                if !p.is_null() {
                    is_cut = (*p & 2) != 0;
                    GlobalUnlock(heff);
                }
            }
        }
        CloseClipboard();
        if paths.is_empty() {
            None
        } else {
            Some((paths, is_cut))
        }
    }
}

fn unique_dest_path(dest_dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let candidate = dest_dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let name_str = name.to_string_lossy();
    let (stem, ext) = match name_str.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name_str.to_string(), String::new()),
    };
    for i in 1..1000 {
        let alt = if i == 1 {
            dest_dir.join(format!("{stem} - Copy{ext}"))
        } else {
            dest_dir.join(format!("{stem} - Copy ({i}){ext}"))
        };
        if !alt.exists() {
            return alt;
        }
    }
    candidate
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let target = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &target)?;
        } else {
            std::fs::copy(&p, &target)?;
        }
    }
    Ok(())
}

/// Paste `CF_HDROP` clipboard files/folders into `dest_dir` on a background thread.
#[cfg(windows)]
pub fn paste_clipboard_async(dest_dir: PathBuf, pane_idx: usize, notify_hwnd: isize) -> bool {
    let Some((sources, is_cut)) = read_clipboard_hdrop() else {
        return false;
    };
    std::thread::spawn(move || {
        let mut done = 0usize;
        let mut skipped_self = 0usize;
        let mut errors = 0usize;
        for src in sources {
            if src.is_dir() && is_same_or_descendant(&src, &dest_dir) {
                skipped_self += 1;
                continue;
            }
            let Some(name) = src.file_name() else { continue };
            let dst = unique_dest_path(&dest_dir, name);
            if src.is_dir() && is_same_or_descendant(&src, &dst) {
                skipped_self += 1;
                continue;
            }
            let res = if is_cut {
                if std::fs::rename(&src, &dst).is_ok() {
                    Ok(())
                } else if src.is_dir() {
                    copy_dir_recursive(&src, &dst).and_then(|_| std::fs::remove_dir_all(&src))
                } else {
                    std::fs::copy(&src, &dst)
                        .map(|_| ())
                        .and_then(|_| std::fs::remove_file(&src))
                }
            } else if src.is_dir() {
                copy_dir_recursive(&src, &dst)
            } else {
                std::fs::copy(&src, &dst).map(|_| ())
            };
            match res {
                Ok(_) => done += 1,
                Err(_) => errors += 1,
            }
        }

        let verb = if is_cut { "Moved" } else { "Copied" };
        if skipped_self > 0 && done == 0 && errors == 0 {
            set_last_file_op_status("Skipped pasting folder into itself or a subfolder".into());
        } else if errors > 0 || skipped_self > 0 {
            set_last_file_op_status(format!(
                "{verb} {done} item(s) ({skipped_self} skipped, {errors} failed)"
            ));
        } else {
            set_last_file_op_status(format!("{verb} {done} item(s)"));
        }

        unsafe {
            if notify_hwnd != 0 {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    notify_hwnd as HWND,
                    WM_APP_PANE_RELOAD,
                    pane_idx,
                    0,
                );
            }
        }
    });
    true
}

#[cfg(not(windows))]
pub fn paste_clipboard_async(_dest_dir: PathBuf, _pane_idx: usize, _notify_hwnd: isize) -> bool {
    false
}

#[cfg(windows)]
#[derive(Clone, Copy)]
pub enum PaneHitKind {
    Activate,
    SortCol(SortColumn),
    Row(usize),
}

#[cfg(windows)]
#[derive(Clone, Copy)]
pub struct PaneHit {
    pub rect: RECT,
    pub pane_idx: usize,
    pub kind: PaneHitKind,
}

#[cfg(windows)]
pub fn pane_row_height(hwnd: HWND) -> i32 {
    dpi_scale(hwnd, 24)
}

#[cfg(windows)]
pub fn pane_header_height(hwnd: HWND) -> i32 {
    dpi_scale(hwnd, 28)
}

#[cfg(windows)]
pub fn pane_col_header_height(hwnd: HWND) -> i32 {
    dpi_scale(hwnd, 24)
}

/// Compute screen rect for inline F2 rename box inside `pane_rect`.
#[cfg(windows)]
pub fn rename_edit_rect(hwnd: HWND, pane_rect: RECT, pane: &PaneState, vis_idx: usize) -> Option<RECT> {
    let s = |px: i32| dpi_scale(hwnd, px);
    let hdr_h = pane_header_height(hwnd);
    let col_h = pane_col_header_height(hwnd);
    let row_h = pane_row_height(hwnd);
    let list_top = pane_rect.top + hdr_h + col_h;
    let y = list_top + (vis_idx as i32) * row_h - pane.scroll_y;
    if y + row_h < list_top || y > pane_rect.bottom {
        return None;
    }
    let w = pane_rect.right - pane_rect.left;
    let size_w = s(76);
    let mod_w = s(114);
    let type_w = if w > s(460) { s(96) } else { 0 };
    let name_right = (pane_rect.right - size_w - mod_w - type_w - s(14)).max(pane_rect.left + s(120));
    Some(RECT {
        left: pane_rect.left + s(28),
        top: y + s(2),
        right: name_right,
        bottom: y + row_h - s(2),
    })
}

#[cfg(windows)]
pub unsafe fn paint_pane(
    hwnd: HWND,
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    rect: RECT,
    pane: &mut PaneState,
    active: bool,
    icons: &mut IconCache,
    pal: &ThemePalette,
    hovered_pt: Option<POINT>,
    hits: &mut Vec<PaneHit>,
) {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, FillRect,
        IntersectClipRect, LineTo, MoveToEx, RestoreDC, RoundRect, SaveDC, SelectObject,
        SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
        DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
        DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, OUT_DEFAULT_PRECIS, PS_SOLID,
        TRANSPARENT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL};

    let s = |px: i32| dpi_scale(hwnd, px);
    let saved = SaveDC(hdc);
    IntersectClipRect(hdc, rect.left, rect.top, rect.right, rect.bottom);

    let bg_br = CreateSolidBrush(pal.bg);
    FillRect(hdc, &rect, bg_br);
    DeleteObject(bg_br as _);

    let border_col = if active { pal.accent } else { pal.border };
    let border_pen = CreatePen(PS_SOLID, if active { s(2).max(1) } else { 1 }, border_col);
    let null_br = windows_sys::Win32::Graphics::Gdi::GetStockObject(
        windows_sys::Win32::Graphics::Gdi::NULL_BRUSH as i32,
    );
    let op = SelectObject(hdc, border_pen as _);
    let ob = SelectObject(hdc, null_br);
    windows_sys::Win32::Graphics::Gdi::Rectangle(hdc, rect.left, rect.top, rect.right, rect.bottom);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    DeleteObject(border_pen as _);

    hits.push(PaneHit {
        rect,
        pane_idx: pane.id,
        kind: PaneHitKind::Activate,
    });

    let face = to_wide("Segoe UI");
    let f_hdr = CreateFontW(
        -s(12), 0, 0, 0, FW_SEMIBOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );
    let f_col = CreateFontW(
        -s(11), 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );
    let f_row = CreateFontW(
        -s(12), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );

    SetBkMode(hdc, TRANSPARENT as i32);

    // Pane title bar
    let hdr_h = pane_header_height(hwnd);
    let hdr_rc = RECT {
        left: rect.left + 1,
        top: rect.top + 1,
        right: rect.right - 1,
        bottom: rect.top + hdr_h,
    };
    let hdr_br = CreateSolidBrush(if active { pal.card } else { pal.panel });
    FillRect(hdc, &hdr_rc, hdr_br);
    DeleteObject(hdr_br as _);

    let of = SelectObject(hdc, f_hdr as _);
    SetTextColor(hdc, if active { pal.accent2 } else { pal.text });
    let count_txt = if pane.loading {
        "Loading...".to_string()
    } else if !pane.selected.is_empty() {
        format!("{} items ({} sel)", pane.filtered_indices.len(), pane.selected.len())
    } else {
        format!("{} items", pane.filtered_indices.len())
    };
    let count_w = s(120);
    let mut path_rc = RECT {
        left: hdr_rc.left + s(10),
        top: hdr_rc.top,
        right: (hdr_rc.right - count_w - s(8)).max(hdr_rc.left + s(40)),
        bottom: hdr_rc.bottom,
    };
    let path_str = format!("Pane {}: {}", pane.id + 1, pane.path.to_string_lossy());
    let path_w = to_wide(&path_str);
    DrawTextW(
        hdc,
        path_w.as_ptr(),
        (path_w.len() - 1) as i32,
        &mut path_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    SetTextColor(hdc, pal.muted);
    let mut cnt_rc = RECT {
        left: path_rc.right + s(4),
        top: hdr_rc.top,
        right: hdr_rc.right - s(10),
        bottom: hdr_rc.bottom,
    };
    let cnt_w = to_wide(&count_txt);
    DrawTextW(
        hdc,
        cnt_w.as_ptr(),
        (cnt_w.len() - 1) as i32,
        &mut cnt_rc,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    // Column headers (Name, Size, Modified, Type)
    let col_h = pane_col_header_height(hwnd);
    let col_top = rect.top + hdr_h;
    let col_rc = RECT {
        left: rect.left + 1,
        top: col_top,
        right: rect.right - 1,
        bottom: col_top + col_h,
    };
    let col_br = CreateSolidBrush(pal.panel);
    FillRect(hdc, &col_rc, col_br);
    DeleteObject(col_br as _);

    let sep_pen = CreatePen(PS_SOLID, 1, pal.border);
    let osp = SelectObject(hdc, sep_pen as _);
    MoveToEx(hdc, rect.left + 1, col_rc.bottom, std::ptr::null_mut());
    LineTo(hdc, rect.right - 1, col_rc.bottom);
    SelectObject(hdc, osp);
    DeleteObject(sep_pen as _);

    let pane_w = rect.right - rect.left;
    let sb_reserve = s(10);
    let size_w = s(76);
    let mod_w = s(114);
    let type_w = if pane_w > s(460) { s(96) } else { 0 };
    let name_left = rect.left + s(8);
    let type_right = rect.right - sb_reserve - s(6);
    let type_left = type_right - type_w;
    let mod_right = if type_w > 0 { type_left - s(4) } else { type_right };
    let mod_left = mod_right - mod_w;
    let size_right = mod_left - s(6);
    let size_left = size_right - size_w;
    let name_right = (size_left - s(6)).max(name_left + s(80));

    SelectObject(hdc, f_col as _);
    let col_specs = [
        (SortColumn::Name, "Name", name_left, name_right, DT_LEFT),
        (SortColumn::Size, "Size", size_left, size_right, DT_RIGHT),
        (SortColumn::Modified, "Modified", mod_left, mod_right, DT_LEFT),
        (SortColumn::Type, "Type", type_left, type_right, DT_LEFT),
    ];
    for (col_kind, label, l, r, align) in col_specs {
        if r <= l + s(8) {
            continue;
        }
        let crc = RECT {
            left: l,
            top: col_rc.top,
            right: r,
            bottom: col_rc.bottom,
        };
        let is_sort = pane.sort_col == col_kind;
        SetTextColor(hdc, if is_sort { pal.accent2 } else { pal.muted });
        let txt = if is_sort {
            format!("{label} {}", if pane.sort_asc { "v" } else { "^" })
        } else {
            label.to_string()
        };
        let w = to_wide(&txt);
        let mut draw_rc = crc;
        DrawTextW(
            hdc,
            w.as_ptr(),
            (w.len() - 1) as i32,
            &mut draw_rc,
            align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        hits.push(PaneHit {
            rect: crc,
            pane_idx: pane.id,
            kind: PaneHitKind::SortCol(col_kind),
        });
    }

    // Virtualized file rows
    let list_top = col_rc.bottom + 1;
    let list_bottom = rect.bottom - 1;
    let list_h = (list_bottom - list_top).max(1);
    let row_h = pane_row_height(hwnd);
    let total_rows = pane.filtered_indices.len();
    let total_h = (total_rows as i32) * row_h;
    pane.max_scroll = (total_h - list_h).max(0);
    pane.scroll_y = pane.scroll_y.clamp(0, pane.max_scroll);

    let list_save = SaveDC(hdc);
    IntersectClipRect(hdc, rect.left + 1, list_top, rect.right - 1, list_bottom);
    SelectObject(hdc, f_row as _);

    if let Some(ref err) = pane.error {
        SetTextColor(hdc, pal.danger);
        let mut erc = RECT {
            left: rect.left + s(16),
            top: list_top + s(14),
            right: rect.right - s(16),
            bottom: list_top + s(40),
        };
        let ew = to_wide(&format!("Cannot open folder: {err}"));
        DrawTextW(
            hdc,
            ew.as_ptr(),
            (ew.len() - 1) as i32,
            &mut erc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    } else if total_rows == 0 && !pane.loading {
        SetTextColor(hdc, pal.muted);
        let mut erc = RECT {
            left: rect.left + s(16),
            top: list_top + s(14),
            right: rect.right - s(16),
            bottom: list_top + s(40),
        };
        let ew = to_wide(if pane.filter.is_empty() {
            "Empty folder"
        } else {
            "No items match filter"
        });
        DrawTextW(
            hdc,
            ew.as_ptr(),
            (ew.len() - 1) as i32,
            &mut erc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    } else {
        let first_vis = ((pane.scroll_y / row_h).max(0) as usize).min(total_rows);
        let last_vis = (((pane.scroll_y + list_h + row_h - 1) / row_h).max(0) as usize).min(total_rows);
        let icon_sz = s(16);

        for vis_idx in first_vis..last_vis {
            let ent = &pane.entries[pane.filtered_indices[vis_idx]];
            let y = list_top + (vis_idx as i32) * row_h - pane.scroll_y;
            let row_rc = RECT {
                left: rect.left + s(4),
                top: y + s(1),
                right: rect.right - sb_reserve - s(2),
                bottom: y + row_h - s(1),
            };

            let is_sel = pane.selected.contains(&vis_idx);
            let is_cursor = active && pane.cursor == vis_idx;
            let is_hover = hovered_pt
                .map(|pt| {
                    pt.x >= row_rc.left
                        && pt.x < row_rc.right
                        && pt.y >= row_rc.top
                        && pt.y < row_rc.bottom
                })
                .unwrap_or(false);

            if is_sel || is_hover {
                let fill = if is_sel { pal.accent } else { pal.hover };
                let br = CreateSolidBrush(fill);
                let pn = CreatePen(PS_SOLID, 1, if is_cursor { pal.accent2 } else { fill });
                let obr = SelectObject(hdc, br as _);
                let opn = SelectObject(hdc, pn as _);
                RoundRect(hdc, row_rc.left, row_rc.top, row_rc.right, row_rc.bottom, s(4), s(4));
                SelectObject(hdc, obr);
                SelectObject(hdc, opn);
                DeleteObject(br as _);
                DeleteObject(pn as _);
            } else if is_cursor {
                let pn = CreatePen(PS_SOLID, 1, pal.border);
                let opn = SelectObject(hdc, pn as _);
                let obr = SelectObject(hdc, null_br);
                RoundRect(hdc, row_rc.left, row_rc.top, row_rc.right, row_rc.bottom, s(4), s(4));
                SelectObject(hdc, obr);
                SelectObject(hdc, opn);
                DeleteObject(pn as _);
            }

            let icon_x = name_left;
            let icon_y = row_rc.top + ((row_rc.bottom - row_rc.top) - icon_sz) / 2;
            if let Some(hicon) =
                icons.get_or_request(&ent.icon_key, &ent.path, ent.is_dir, hwnd as isize)
            {
                DrawIconEx(
                    hdc,
                    icon_x,
                    icon_y,
                    hicon as _,
                    icon_sz,
                    icon_sz,
                    0,
                    std::ptr::null_mut(),
                    DI_NORMAL,
                );
            } else {
                let irc = RECT {
                    left: icon_x,
                    top: icon_y,
                    right: icon_x + icon_sz,
                    bottom: icon_y + icon_sz,
                };
                draw_icon_glyph(
                    hdc,
                    irc,
                    if ent.is_dir { IconKind::Folder } else { IconKind::File },
                    if is_sel {
                        0x00FFFFFF
                    } else if ent.is_dir {
                        pal.accent2
                    } else {
                        pal.muted
                    },
                );
            }

            let text_col = if is_sel {
                0x00FFFFFF
            } else if ent.is_dir {
                pal.text
            } else {
                pal.text
            };
            let muted_col = if is_sel { 0x00E2E8F0 } else { pal.muted };

            SetTextColor(hdc, text_col);
            let mut nrc = RECT {
                left: icon_x + icon_sz + s(6),
                top: row_rc.top,
                right: name_right,
                bottom: row_rc.bottom,
            };
            let nw = to_wide(&ent.name);
            DrawTextW(
                hdc,
                nw.as_ptr(),
                (nw.len() - 1) as i32,
                &mut nrc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            SetTextColor(hdc, muted_col);
            if size_right > size_left + s(16) {
                let size_str = if ent.is_dir {
                    "<DIR>".to_string()
                } else {
                    format_bytes_short(ent.size)
                };
                let mut src = RECT {
                    left: size_left,
                    top: row_rc.top,
                    right: size_right,
                    bottom: row_rc.bottom,
                };
                let sw = to_wide(&size_str);
                DrawTextW(
                    hdc,
                    sw.as_ptr(),
                    (sw.len() - 1) as i32,
                    &mut src,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }

            if mod_right > mod_left + s(30) {
                let mut mrc = RECT {
                    left: mod_left,
                    top: row_rc.top,
                    right: mod_right,
                    bottom: row_rc.bottom,
                };
                let mw = to_wide(&ent.modified_str);
                DrawTextW(
                    hdc,
                    mw.as_ptr(),
                    (mw.len() - 1) as i32,
                    &mut mrc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }

            if type_w > 0 && type_right > type_left + s(20) {
                let mut trc = RECT {
                    left: type_left,
                    top: row_rc.top,
                    right: type_right,
                    bottom: row_rc.bottom,
                };
                let tw = to_wide(&ent.type_str);
                DrawTextW(
                    hdc,
                    tw.as_ptr(),
                    (tw.len() - 1) as i32,
                    &mut trc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }

            hits.push(PaneHit {
                rect: row_rc,
                pane_idx: pane.id,
                kind: PaneHitKind::Row(vis_idx),
            });
        }
    }

    // Minimal scrollbar thumb
    if pane.max_scroll > 0 && list_h > s(24) {
        let thumb_h = ((list_h as i64 * list_h as i64) / total_h.max(1) as i64)
            .clamp(s(24) as i64, list_h as i64) as i32;
        let thumb_y = list_top
            + ((pane.scroll_y as i64 * (list_h - thumb_h) as i64) / pane.max_scroll.max(1) as i64)
                as i32;
        let thumb_rc = RECT {
            left: rect.right - s(7),
            top: thumb_y,
            right: rect.right - s(2),
            bottom: thumb_y + thumb_h,
        };
        let tbr = CreateSolidBrush(if active { pal.accent } else { pal.border });
        let tpn = CreatePen(PS_SOLID, 1, if active { pal.accent } else { pal.border });
        let ob2 = SelectObject(hdc, tbr as _);
        let op2 = SelectObject(hdc, tpn as _);
        RoundRect(hdc, thumb_rc.left, thumb_rc.top, thumb_rc.right, thumb_rc.bottom, s(4), s(4));
        SelectObject(hdc, ob2);
        SelectObject(hdc, op2);
        DeleteObject(tbr as _);
        DeleteObject(tpn as _);
    }

    RestoreDC(hdc, list_save);
    SelectObject(hdc, of);
    DeleteObject(f_hdr as _);
    DeleteObject(f_col as _);
    DeleteObject(f_row as _);
    RestoreDC(hdc, saved);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entry(name: &str, is_dir: bool, size: u64) -> FileEntry {
        FileEntry {
            name: name.into(),
            name_lower: name.to_ascii_lowercase(),
            path: PathBuf::from(format!(r"C:\test\{name}")),
            is_dir,
            size,
            modified_unix: 1_700_000_000,
            modified_str: "2023-11-14 22:13".into(),
            type_str: if is_dir { "Folder".into() } else { "TXT File".into() },
            icon_key: String::new(),
        }
    }

    #[test]
    fn test_pane_navigation_history_and_up() {
        let mut p = PaneState::new(0, PathBuf::from(r"C:\Users\Test"));
        assert!(!p.can_go_back());
        assert!(!p.can_go_forward());
        assert!(p.can_go_up());

        let r1 = p.navigate_to(PathBuf::from(r"C:\Users\Test\Docs"));
        assert_eq!(r1.path, PathBuf::from(r"C:\Users\Test\Docs"));
        assert!(p.can_go_back());
        assert!(!p.can_go_forward());

        let r_back = p.go_back().expect("can go back");
        assert_eq!(r_back.path, PathBuf::from(r"C:\Users\Test"));
        assert!(p.can_go_forward());

        let r_fwd = p.go_forward().expect("can go forward");
        assert_eq!(r_fwd.path, PathBuf::from(r"C:\Users\Test\Docs"));

        let r_up = p.go_up().expect("can go up");
        assert_eq!(r_up.path, PathBuf::from(r"C:\Users\Test"));
        assert_eq!(p.pending_select_path, Some(PathBuf::from(r"C:\Users\Test\Docs")));
    }

    #[test]
    fn test_pane_filter_sort_and_layout_rects() {
        let mut p = PaneState::new(0, PathBuf::from(r"C:\test"));
        let req = p.refresh_req();
        assert!(p.apply_listing(
            req.generation,
            Ok(vec![
                mk_entry("zebra.txt", false, 50),
                mk_entry("alpha", true, 0),
                mk_entry("beta.txt", false, 500),
            ]),
        ));
        // Directories always first, then sorted by name ascending
        assert_eq!(p.entry_at_vis(0).unwrap().name, "alpha");
        assert_eq!(p.entry_at_vis(1).unwrap().name, "beta.txt");
        assert_eq!(p.entry_at_vis(2).unwrap().name, "zebra.txt");

        p.toggle_sort(SortColumn::Size);
        assert_eq!(p.entry_at_vis(0).unwrap().name, "alpha");
        assert_eq!(p.entry_at_vis(1).unwrap().name, "zebra.txt");

        p.set_filter("beta");
        assert_eq!(p.filtered_indices.len(), 1);
        assert_eq!(p.entry_at_vis(0).unwrap().name, "beta.txt");

        let area = PaneRect { left: 0, top: 0, right: 1000, bottom: 600 };
        assert_eq!(compute_pane_rects(area, PaneLayoutMode::One, 6).len(), 1);
        let two = compute_pane_rects(area, PaneLayoutMode::Two, 6);
        assert_eq!(two.len(), 2);
        assert!(two[0].right < two[1].left);
        let four = compute_pane_rects(area, PaneLayoutMode::Four, 6);
        assert_eq!(four.len(), 4);
        assert!(four[0].bottom < four[2].top);
    }

    #[test]
    fn test_is_same_or_descendant_guard() {
        assert!(is_same_or_descendant(
            Path::new(r"C:\Foo\Bar"),
            Path::new(r"C:\Foo\Bar")
        ));
        assert!(is_same_or_descendant(
            Path::new(r"C:\Foo\Bar"),
            Path::new(r"c:\foo\bar\sub\deep")
        ));
        assert!(is_same_or_descendant(
            Path::new(r"C:\Foo\Bar\"),
            Path::new(r"C:\Foo\Bar\sub")
        ));
        assert!(!is_same_or_descendant(
            Path::new(r"C:\Foo\Bar"),
            Path::new(r"C:\Foo\Bar2")
        ));
        assert!(!is_same_or_descendant(
            Path::new(r"C:\Foo\Bar"),
            Path::new(r"C:\Foo\Other")
        ));
        assert!(is_same_or_descendant(
            Path::new(r"C:\"),
            Path::new(r"C:\Users")
        ));
    }
}
