//! Collapsible Open File Tree: Quick Access, Drives (Volume Labels + free space),
//! and lazy-loaded expandable folder hierarchy computed off the UI thread.

use crate::icons::{icon_key_for_entry, IconCache};
use omnishell_ui::{dpi_scale, draw_icon_glyph, to_wide, IconKind, ThemePalette};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};

pub const WM_APP_TREE_LOADED: u32 = 0x8000 + 102; // WM_APP + 102

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeNodeKind {
    QuickAccess,
    Drive,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveInfo {
    pub letter: char,
    pub path: PathBuf,
    pub label: String,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

impl DriveInfo {
    pub fn display_name(&self) -> String {
        if self.label.is_empty() {
            format!("Local Disk ({}:)", self.letter)
        } else {
            format!("{} ({}:)", self.label, self.letter)
        }
    }

    pub fn sublabel(&self) -> String {
        match (self.free_bytes, self.total_bytes) {
            (Some(free), Some(total)) if total > 0 => {
                format!("{} free / {}", format_bytes_short(free), format_bytes_short(total))
            }
            _ => "Not ready".to_string(),
        }
    }

    pub fn used_frac(&self) -> Option<f32> {
        match (self.free_bytes, self.total_bytes) {
            (Some(free), Some(total)) if total > 0 => {
                let used = total.saturating_sub(free) as f64 / total as f64;
                Some(used.clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }
}

pub fn format_bytes_short(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.1} TB", b / TB)
    } else if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub id: usize,
    pub kind: TreeNodeKind,
    pub label: String,
    pub sublabel: String,
    pub path: PathBuf,
    pub depth: u16,
    pub expanded: bool,
    pub loaded: bool,
    pub loading: bool,
    pub has_children_hint: bool,
    pub children: Vec<usize>,
    pub used_frac: Option<f32>,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRow {
    pub node_id: usize,
    pub depth: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeLoadRequest {
    pub node_id: usize,
    pub generation: u64,
    pub path: PathBuf,
}

pub struct TreeLoadResponse {
    pub node_id: usize,
    pub generation: u64,
    pub subdirs: Vec<(String, PathBuf, bool)>,
}

pub struct FileTreeModel {
    pub nodes: Vec<TreeNode>,
    pub roots: Vec<usize>,
    pub rows: Vec<TreeRow>,
    pub selected: Option<usize>,
    pub visible: bool,
    pub scroll_y: i32,
    pub max_scroll: i32,
    next_gen: u64,
}

impl Default for FileTreeModel {
    fn default() -> Self {
        Self::new()
    }
}

impl FileTreeModel {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            roots: Vec::new(),
            rows: Vec::new(),
            selected: None,
            visible: true,
            scroll_y: 0,
            max_scroll: 0,
            next_gen: 1,
        }
    }

    pub fn init_with_roots(
        &mut self,
        quick_access: Vec<(String, PathBuf)>,
        drives: Vec<DriveInfo>,
    ) {
        self.nodes.clear();
        self.roots.clear();
        self.rows.clear();
        self.selected = None;

        for (label, path) in quick_access {
            let id = self.nodes.len();
            self.nodes.push(TreeNode {
                id,
                kind: TreeNodeKind::QuickAccess,
                label,
                sublabel: String::new(),
                path,
                depth: 0,
                expanded: false,
                loaded: false,
                loading: false,
                has_children_hint: true,
                children: Vec::new(),
                used_frac: None,
                generation: 0,
            });
            self.roots.push(id);
        }

        for drv in drives {
            let id = self.nodes.len();
            let ready = drv.total_bytes.unwrap_or(0) > 0;
            self.nodes.push(TreeNode {
                id,
                kind: TreeNodeKind::Drive,
                label: drv.display_name(),
                sublabel: drv.sublabel(),
                path: drv.path.clone(),
                depth: 0,
                expanded: false,
                loaded: false,
                loading: false,
                has_children_hint: ready,
                children: Vec::new(),
                used_frac: drv.used_frac(),
                generation: 0,
            });
            self.roots.push(id);
        }

        self.rebuild_rows();
    }

    pub fn toggle_expand(&mut self, node_id: usize) -> Option<TreeLoadRequest> {
        let node = self.nodes.get_mut(node_id)?;
        if node.expanded {
            node.expanded = false;
            self.rebuild_rows();
            return None;
        }
        node.expanded = true;
        let req = if !node.loaded && !node.loading {
            self.next_gen += 1;
            let gen_id = self.next_gen;
            let path = node.path.clone();
            node.loading = true;
            node.generation = gen_id;
            Some(TreeLoadRequest {
                node_id,
                generation: gen_id,
                path,
            })
        } else {
            None
        };
        self.rebuild_rows();
        req
    }

    pub fn apply_loaded(
        &mut self,
        node_id: usize,
        generation: u64,
        subdirs: Vec<(String, PathBuf, bool)>,
    ) -> bool {
        let Some(parent) = self.nodes.get(node_id) else {
            return false;
        };
        if parent.generation != generation {
            return false;
        }
        let child_depth = parent.depth.saturating_add(1);
        let mut child_ids = Vec::with_capacity(subdirs.len());
        for (name, path, has_sub) in subdirs {
            let cid = self.nodes.len();
            self.nodes.push(TreeNode {
                id: cid,
                kind: TreeNodeKind::Folder,
                label: name,
                sublabel: String::new(),
                path,
                depth: child_depth,
                expanded: false,
                loaded: false,
                loading: false,
                has_children_hint: has_sub,
                children: Vec::new(),
                used_frac: None,
                generation: 0,
            });
            child_ids.push(cid);
        }

        let parent_mut = &mut self.nodes[node_id];
        parent_mut.children = child_ids;
        parent_mut.loaded = true;
        parent_mut.loading = false;
        parent_mut.has_children_hint = !parent_mut.children.is_empty();
        self.rebuild_rows();
        true
    }

    pub fn select_by_path(&mut self, path: &Path) -> Option<usize> {
        let target = norm_path_str(path);
        // Prefer deepest visible match, or any match
        let mut found = None;
        for row in &self.rows {
            if norm_path_str(&self.nodes[row.node_id].path) == target {
                found = Some(row.node_id);
                break;
            }
        }
        if found.is_none() {
            for node in &self.nodes {
                if norm_path_str(&node.path) == target {
                    found = Some(node.id);
                    break;
                }
            }
        }
        self.selected = found;
        found
    }

    pub fn rebuild_rows(&mut self) {
        self.rows.clear();
        let roots = self.roots.clone();
        for r in roots {
            self.push_visible_subtree(r);
        }
    }

    fn push_visible_subtree(&mut self, node_id: usize) {
        let Some(node) = self.nodes.get(node_id) else {
            return;
        };
        self.rows.push(TreeRow {
            node_id,
            depth: node.depth,
        });
        if node.expanded {
            let children = node.children.clone();
            for c in children {
                self.push_visible_subtree(c);
            }
        }
    }
}

pub fn norm_path_str(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let t = s.trim_end_matches('\\');
    if t.len() == 2 && t.ends_with(':') {
        format!("{t}\\")
    } else {
        t.to_string()
    }
}

pub fn enumerate_quick_access() -> Vec<(String, PathBuf)> {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\"));
    let mut out = Vec::new();
    for label in ["Desktop", "Documents", "Downloads", "Pictures"] {
        let p = home.join(label);
        if p.is_dir() {
            out.push((label.to_string(), p));
        }
    }
    if out.is_empty() {
        out.push(("Home".to_string(), home));
    }
    out
}

#[cfg(windows)]
pub fn enumerate_drives() -> Vec<DriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };

    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for bit in 0..26u32 {
        if (mask & (1 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let root_str = format!("{letter}:\\");
        let root_w = to_wide(&root_str);
        let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
        if dtype == 1 {
            // DRIVE_NO_ROOT_DIR
            continue;
        }

        let mut vol_buf = [0u16; 128];
        let mut serial = 0u32;
        let mut max_comp = 0u32;
        let mut flags = 0u32;
        let ok_vol = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                vol_buf.as_mut_ptr(),
                vol_buf.len() as u32,
                &mut serial,
                &mut max_comp,
                &mut flags,
                std::ptr::null_mut(),
                0,
            )
        };
        let label = if ok_vol != 0 {
            let end = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
            String::from_utf16_lossy(&vol_buf[..end]).trim().to_string()
        } else {
            String::new()
        };

        let mut avail = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        let ok_space = unsafe {
            GetDiskFreeSpaceExW(
                root_w.as_ptr(),
                &mut avail,
                &mut total,
                &mut free,
            )
        };
        let (free_bytes, total_bytes) = if ok_space != 0 {
            (Some(avail), Some(total))
        } else {
            (None, None)
        };

        out.push(DriveInfo {
            letter,
            path: PathBuf::from(root_str),
            label,
            free_bytes,
            total_bytes,
        });
    }
    out
}

#[cfg(not(windows))]
pub fn enumerate_drives() -> Vec<DriveInfo> {
    vec![DriveInfo {
        letter: 'C',
        path: PathBuf::from(r"C:\"),
        label: "System".into(),
        free_bytes: Some(64 * 1024 * 1024 * 1024),
        total_bytes: Some(256 * 1024 * 1024 * 1024),
    }]
}

/// Off-UI-thread directory listing for tree children.
pub fn list_subdirs_for_tree(path: &Path) -> Vec<(String, PathBuf, bool)> {
    let mut subdirs = Vec::new();
    let Ok(rd) = std::fs::read_dir(path) else {
        return subdirs;
    };
    for entry in rd.filter_map(|e| e.ok()) {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case("$Recycle.Bin")
            || name.eq_ignore_ascii_case("System Volume Information")
        {
            continue;
        }
        let child_path = entry.path();
        let has_sub = std::fs::read_dir(&child_path)
            .map(|mut it| {
                it.by_ref()
                    .take(32)
                    .filter_map(|x| x.ok())
                    .any(|x| x.file_type().map(|t| t.is_dir()).unwrap_or(false))
            })
            .unwrap_or(false);
        subdirs.push((name, child_path, has_sub));
    }
    subdirs.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    subdirs
}

pub struct TreeWorker {
    req_tx: Sender<(TreeLoadRequest, isize)>,
    resp_rx: Receiver<TreeLoadResponse>,
}

impl TreeWorker {
    pub fn new() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<(TreeLoadRequest, isize)>();
        let (resp_tx, resp_rx) = mpsc::channel::<TreeLoadResponse>();

        std::thread::Builder::new()
            .name("omnishell-tree".into())
            .spawn(move || {
                while let Ok((req, notify_hwnd)) = req_rx.recv() {
                    let subdirs = list_subdirs_for_tree(&req.path);
                    let _ = resp_tx.send(TreeLoadResponse {
                        node_id: req.node_id,
                        generation: req.generation,
                        subdirs,
                    });
                    #[cfg(windows)]
                    if notify_hwnd != 0 {
                        unsafe {
                            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                                notify_hwnd as HWND,
                                WM_APP_TREE_LOADED,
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

    pub fn request(&self, req: TreeLoadRequest, notify_hwnd: isize) {
        let _ = self.req_tx.send((req, notify_hwnd));
    }

    pub fn drain_into(&self, model: &mut FileTreeModel) -> bool {
        let mut any = false;
        while let Ok(resp) = self.resp_rx.try_recv() {
            if model.apply_loaded(resp.node_id, resp.generation, resp.subdirs) {
                any = true;
            }
        }
        any
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
pub struct TreeHit {
    pub rect: RECT,
    pub node_id: usize,
    pub is_chevron: bool,
}

#[cfg(windows)]
pub unsafe fn paint_tree(
    hwnd: HWND,
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    area: RECT,
    model: &mut FileTreeModel,
    icons: &mut IconCache,
    pal: &ThemePalette,
    hovered_pt: Option<POINT>,
    hits: &mut Vec<TreeHit>,
) {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, FillRect,
        IntersectClipRect, LineTo, MoveToEx, RestoreDC, RoundRect, SaveDC, SelectObject,
        SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
        DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
        FF_SWISS, FW_BOLD, FW_NORMAL, OUT_DEFAULT_PRECIS, PS_SOLID, TRANSPARENT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{DrawIconEx, DI_NORMAL};

    hits.clear();
    let s = |px: i32| dpi_scale(hwnd, px);

    let panel_br = CreateSolidBrush(pal.panel);
    FillRect(hdc, &area, panel_br);
    DeleteObject(panel_br as _);

    let border_pen = CreatePen(PS_SOLID, 1, pal.border);
    let op = SelectObject(hdc, border_pen as _);
    MoveToEx(hdc, area.right - 1, area.top, std::ptr::null_mut());
    LineTo(hdc, area.right - 1, area.bottom);
    SelectObject(hdc, op);
    DeleteObject(border_pen as _);

    let saved = SaveDC(hdc);
    IntersectClipRect(hdc, area.left, area.top, area.right - 1, area.bottom);

    let face = to_wide("Segoe UI");
    let f_header = CreateFontW(
        -s(11), 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );
    let f_row = CreateFontW(
        -s(12), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );
    let f_sub = CreateFontW(
        -s(10), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );

    SetBkMode(hdc, TRANSPARENT as i32);

    let header_h = s(28);
    let hdr_rc = RECT {
        left: area.left + s(10),
        top: area.top,
        right: area.right - s(8),
        bottom: area.top + header_h,
    };
    let of = SelectObject(hdc, f_header as _);
    SetTextColor(hdc, pal.muted);
    let hdr_w = to_wide("QUICK ACCESS & DRIVES");
    let mut hdr_mut = hdr_rc;
    DrawTextW(
        hdc,
        hdr_w.as_ptr(),
        (hdr_w.len() - 1) as i32,
        &mut hdr_mut,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let list_top = area.top + header_h;
    let list_h = (area.bottom - list_top).max(1);

    // Compute total content height
    let mut total_h = 0i32;
    for r in &model.rows {
        let node = &model.nodes[r.node_id];
        total_h += if node.kind == TreeNodeKind::Drive {
            s(36)
        } else {
            s(26)
        };
    }
    model.max_scroll = (total_h - list_h).max(0);
    model.scroll_y = model.scroll_y.clamp(0, model.max_scroll);

    let list_save = SaveDC(hdc);
    IntersectClipRect(hdc, area.left, list_top, area.right - 1, area.bottom);

    let mut y = list_top - model.scroll_y;
    for row in &model.rows {
        let node = &model.nodes[row.node_id];
        let row_h = if node.kind == TreeNodeKind::Drive {
            s(36)
        } else {
            s(26)
        };
        if y + row_h < list_top {
            y += row_h;
            continue;
        }
        if y > area.bottom {
            break;
        }

        let row_rc = RECT {
            left: area.left + s(4),
            top: y + s(1),
            right: area.right - s(6),
            bottom: y + row_h - s(1),
        };
        let is_selected = model.selected == Some(node.id);
        let is_hovered = hovered_pt
            .map(|pt| pt.x >= row_rc.left && pt.x < row_rc.right && pt.y >= row_rc.top && pt.y < row_rc.bottom)
            .unwrap_or(false);

        if is_selected || is_hovered {
            let fill = if is_selected { pal.accent } else { pal.hover };
            let br = CreateSolidBrush(fill);
            let pn = CreatePen(PS_SOLID, 1, fill);
            let ob = SelectObject(hdc, br as _);
            let op2 = SelectObject(hdc, pn as _);
            RoundRect(hdc, row_rc.left, row_rc.top, row_rc.right, row_rc.bottom, s(5), s(5));
            SelectObject(hdc, ob);
            SelectObject(hdc, op2);
            DeleteObject(br as _);
            DeleteObject(pn as _);
        }

        let indent = (row.depth as i32) * s(14);
        let chev_rc = RECT {
            left: row_rc.left + s(4) + indent,
            top: row_rc.top,
            right: row_rc.left + s(20) + indent,
            bottom: row_rc.top + s(24),
        };
        if node.has_children_hint || !node.children.is_empty() {
            let chev_col = if is_selected { 0x00FFFFFF } else { pal.muted };
            let chev_pen = CreatePen(PS_SOLID, s(1).max(1), chev_col);
            let ocp = SelectObject(hdc, chev_pen as _);
            let cx = (chev_rc.left + chev_rc.right) / 2;
            let cy = (chev_rc.top + chev_rc.bottom) / 2;
            let arm = s(3);
            if node.expanded {
                MoveToEx(hdc, cx - arm, cy - arm / 2, std::ptr::null_mut());
                LineTo(hdc, cx, cy + arm / 2 + 1);
                LineTo(hdc, cx + arm, cy - arm / 2);
            } else {
                MoveToEx(hdc, cx - arm / 2, cy - arm, std::ptr::null_mut());
                LineTo(hdc, cx + arm / 2 + 1, cy);
                LineTo(hdc, cx - arm / 2, cy + arm);
            }
            SelectObject(hdc, ocp);
            DeleteObject(chev_pen as _);
            hits.push(TreeHit {
                rect: chev_rc,
                node_id: node.id,
                is_chevron: true,
            });
        }

        let icon_x = chev_rc.right + s(2);
        let icon_sz = s(16);
        let icon_y = row_rc.top + (s(24) - icon_sz) / 2;
        let key = icon_key_for_entry(&node.path, true);
        if let Some(hicon) = icons.get_or_request(&key, &node.path, true, hwnd as isize) {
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
                IconKind::Folder,
                if is_selected { 0x00FFFFFF } else { pal.accent2 },
            );
        }

        let text_left = icon_x + icon_sz + s(6);
        let text_col = if is_selected { 0x00FFFFFF } else { pal.text };
        SelectObject(hdc, f_row as _);
        SetTextColor(hdc, text_col);
        let mut lbl_rc = RECT {
            left: text_left,
            top: row_rc.top + s(1),
            right: row_rc.right - s(6),
            bottom: row_rc.top + s(20),
        };
        let label_text = if node.loading {
            format!("{} ...", node.label)
        } else {
            node.label.clone()
        };
        let lbl_w = to_wide(&label_text);
        DrawTextW(
            hdc,
            lbl_w.as_ptr(),
            (lbl_w.len() - 1) as i32,
            &mut lbl_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        if node.kind == TreeNodeKind::Drive {
            SelectObject(hdc, f_sub as _);
            SetTextColor(hdc, if is_selected { 0x00E2E8F0 } else { pal.muted });
            let bar_w = s(56);
            let mut sub_rc = RECT {
                left: text_left,
                top: row_rc.top + s(19),
                right: (row_rc.right - bar_w - s(10)).max(text_left + s(40)),
                bottom: row_rc.bottom - s(2),
            };
            let sub_w = to_wide(&node.sublabel);
            DrawTextW(
                hdc,
                sub_w.as_ptr(),
                (sub_w.len() - 1) as i32,
                &mut sub_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            if let Some(frac) = node.used_frac {
                let bar_rc = RECT {
                    left: row_rc.right - bar_w - s(6),
                    top: row_rc.top + s(24),
                    right: row_rc.right - s(6),
                    bottom: row_rc.top + s(29),
                };
                if bar_rc.right > bar_rc.left + s(10) {
                    let bg_br = CreateSolidBrush(pal.border);
                    FillRect(hdc, &bar_rc, bg_br);
                    DeleteObject(bg_br as _);

                    let fill_w = ((bar_rc.right - bar_rc.left) as f32 * frac) as i32;
                    let fill_rc = RECT {
                        left: bar_rc.left,
                        top: bar_rc.top,
                        right: (bar_rc.left + fill_w.max(2)).min(bar_rc.right),
                        bottom: bar_rc.bottom,
                    };
                    let fill_col = if frac > 0.9 { pal.danger } else { pal.accent2 };
                    let fl_br = CreateSolidBrush(fill_col);
                    FillRect(hdc, &fill_rc, fl_br);
                    DeleteObject(fl_br as _);
                }
            }
        }

        hits.push(TreeHit {
            rect: row_rc,
            node_id: node.id,
            is_chevron: false,
        });

        y += row_h;
    }

    RestoreDC(hdc, list_save);
    SelectObject(hdc, of);
    DeleteObject(f_header as _);
    DeleteObject(f_row as _);
    DeleteObject(f_sub as _);
    RestoreDC(hdc, saved);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tree_expansion_and_lazy_load() {
        let mut tree = FileTreeModel::new();
        tree.init_with_roots(
            vec![("Desktop".into(), PathBuf::from(r"C:\Users\Test\Desktop"))],
            vec![DriveInfo {
                letter: 'C',
                path: PathBuf::from(r"C:\"),
                label: "Windows".into(),
                free_bytes: Some(50 * 1024 * 1024 * 1024),
                total_bytes: Some(100 * 1024 * 1024 * 1024),
            }],
        );
        assert_eq!(tree.rows.len(), 2);
        assert_eq!(tree.nodes[1].label, "Windows (C:)");

        // Expanding C:\ emits a load request once
        let req = tree.toggle_expand(1).expect("expected lazy load request");
        assert_eq!(req.node_id, 1);
        assert_eq!(req.path, PathBuf::from(r"C:\"));
        assert!(tree.nodes[1].loading);
        assert_eq!(tree.rows.len(), 2);

        // Stale generation is ignored
        assert!(!tree.apply_loaded(
            1,
            req.generation + 99,
            vec![("Windows".into(), PathBuf::from(r"C:\Windows"), true)],
        ));
        assert_eq!(tree.rows.len(), 2);

        // Matching generation populates visible child rows
        assert!(tree.apply_loaded(
            1,
            req.generation,
            vec![
                ("Program Files".into(), PathBuf::from(r"C:\Program Files"), true),
                ("Users".into(), PathBuf::from(r"C:\Users"), true),
            ],
        ));
        assert!(!tree.nodes[1].loading);
        assert_eq!(tree.rows.len(), 4);
        assert_eq!(tree.rows[2].depth, 1);
        assert_eq!(tree.nodes[tree.rows[2].node_id].label, "Program Files");

        // Collapsing hides children without reloading; re-expanding reuses loaded children
        assert!(tree.toggle_expand(1).is_none());
        assert_eq!(tree.rows.len(), 2);
        assert!(tree.toggle_expand(1).is_none());
        assert_eq!(tree.rows.len(), 4);
    }

    #[test]
    fn test_drive_unready_formatting() {
        let drv = DriveInfo {
            letter: 'D',
            path: PathBuf::from(r"D:\"),
            label: String::new(),
            free_bytes: None,
            total_bytes: None,
        };
        assert_eq!(drv.display_name(), "Local Disk (D:)");
        assert_eq!(drv.sublabel(), "Not ready");
        assert_eq!(drv.used_frac(), None);
    }
}
