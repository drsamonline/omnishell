//! Floating pane-anchored overlays: X-Find, Disk Map (squarified treemap), ZIP Engine, and Folder Color/Icon.
//! Never separate tabs — every overlay renders as a sleek card inside the active pane and closes cleanly on Esc.

use crate::icons::{
    ensure_color_folder_ico, reset_folder_icon, set_folder_icon, FOLDER_COLOR_SWATCHES,
    FOLDER_ICON_PRESETS,
};
use crate::pane::PaneRect;
use crate::tree::{format_bytes_short, norm_path_str};
use omnishell_core::archive::{extract_zip, list_zip, pack_zip, ArchiveEntry};
use omnishell_core::search::{find_files, folder_usage};
use omnishell_ui::{dpi_scale, draw_icon_glyph, rgb, to_wide, IconKind, ThemePalette};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};

pub const WM_APP_XFIND_READY: u32 = 0x8000 + 105; // WM_APP + 105
pub const WM_APP_DISKMAP_READY: u32 = 0x8000 + 106; // WM_APP + 106
pub const WM_APP_ZIP_DONE: u32 = 0x8000 + 107; // WM_APP + 107
const SEARCH_PIPE: &str = r"\\.\pipe\omnishell-search";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    None,
    XFind,
    DiskMap,
    Zip,
    FolderColor,
}

#[derive(Debug, Clone)]
pub struct XFindHit {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub matched_line: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DiskMapItem {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub is_dir: bool,
    pub frac: f32,
}

/// Squarified treemap rectangle (Bruls, Huizing, van Wijk).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreemapRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl TreemapRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn area(self) -> f32 {
        self.w * self.h
    }
}

fn worst_aspect(row: &[f64], sum: f64, side: f64) -> f64 {
    if sum <= 0.0 || side <= 0.0 {
        return f64::MAX;
    }
    let (mut min, mut max) = (f64::MAX, 0.0f64);
    for &a in row {
        min = min.min(a);
        max = max.max(a);
    }
    let s2 = side * side;
    ((s2 * max) / (sum * sum)).max((sum * sum) / (s2 * min))
}

pub fn squarify(weights: &[u64], bounds: TreemapRect) -> Vec<TreemapRect> {
    let mut out = vec![TreemapRect::new(bounds.x, bounds.y, 0.0, 0.0); weights.len()];
    let total: f64 = weights.iter().map(|&w| w as f64).sum();
    if total <= 0.0 || bounds.w <= 0.0 || bounds.h <= 0.0 {
        return out;
    }
    let scale = bounds.area() as f64 / total;
    let (mut x, mut y, mut w, mut h) = (
        bounds.x as f64,
        bounds.y as f64,
        bounds.w as f64,
        bounds.h as f64,
    );
    let areas: Vec<f64> = weights.iter().map(|&v| v as f64 * scale).collect();
    let n = areas.iter().position(|&a| a <= 0.0).unwrap_or(areas.len());
    let mut i = 0;
    while i < n {
        let side = w.min(h);
        let mut j = i + 1;
        let mut sum = areas[i];
        while j < n {
            let next = sum + areas[j];
            if worst_aspect(&areas[i..=j], next, side) <= worst_aspect(&areas[i..j], sum, side) {
                sum = next;
                j += 1;
            } else {
                break;
            }
        }
        let last = j == n;
        if w >= h {
            let cw = if last { w } else { (sum / h).min(w) };
            let mut cy = y;
            for k in i..j {
                let ch = if k == j - 1 { y + h - cy } else { areas[k] / cw };
                out[k] = TreemapRect::new(x as f32, cy as f32, cw as f32, ch as f32);
                cy += ch;
            }
            x += cw;
            w -= cw;
        } else {
            let rh = if last { h } else { (sum / w).min(h) };
            let mut cx = x;
            for k in i..j {
                let cw = if k == j - 1 { x + w - cx } else { areas[k] / rh };
                out[k] = TreemapRect::new(cx as f32, y as f32, cw as f32, rh as f32);
                cx += cw;
            }
            y += rh;
            h -= rh;
        }
        i = j;
    }
    out
}

pub struct OverlayState {
    pub kind: OverlayKind,
    // X-Find
    pub xfind_root: PathBuf,
    pub xfind_query: String,
    pub xfind_hits: Vec<XFindHit>,
    pub xfind_selected: usize,
    pub xfind_loading: bool,
    pub xfind_source: String,
    pub xfind_gen: u64,
    pub xfind_scroll: i32,
    pub xfind_max_scroll: i32,
    // Disk Map
    pub disk_root: PathBuf,
    pub disk_items: Vec<DiskMapItem>,
    pub disk_total: u64,
    pub disk_loading: bool,
    pub disk_gen: u64,
    pub disk_scroll: i32,
    pub disk_max_scroll: i32,
    // ZIP
    pub zip_archive: Option<PathBuf>,
    pub zip_sources: Vec<PathBuf>,
    pub zip_entries: Vec<ArchiveEntry>,
    pub zip_loading: bool,
    pub zip_status: String,
    pub zip_scroll: i32,
    pub zip_max_scroll: i32,
    // Folder Color/Icon
    pub color_folder: PathBuf,
    pub color_status: String,
}

impl Default for OverlayState {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayState {
    pub fn new() -> Self {
        Self {
            kind: OverlayKind::None,
            xfind_root: PathBuf::new(),
            xfind_query: String::new(),
            xfind_hits: Vec::new(),
            xfind_selected: 0,
            xfind_loading: false,
            xfind_source: String::new(),
            xfind_gen: 0,
            xfind_scroll: 0,
            xfind_max_scroll: 0,
            disk_root: PathBuf::new(),
            disk_items: Vec::new(),
            disk_total: 0,
            disk_loading: false,
            disk_gen: 0,
            disk_scroll: 0,
            disk_max_scroll: 0,
            zip_archive: None,
            zip_sources: Vec::new(),
            zip_entries: Vec::new(),
            zip_loading: false,
            zip_status: String::new(),
            zip_scroll: 0,
            zip_max_scroll: 0,
            color_folder: PathBuf::new(),
            color_status: String::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.kind != OverlayKind::None
    }

    /// Close active overlay on `Esc` without closing the Explorer window.
    /// Returns `true` if an overlay was open and closed.
    pub fn close_on_escape(&mut self) -> bool {
        if self.kind != OverlayKind::None {
            self.kind = OverlayKind::None;
            true
        } else {
            false
        }
    }
}

/// Compute floating overlay card bounds anchored inside the active pane.
pub fn compute_overlay_rect(pane: PaneRect, pad: i32, max_w: i32, max_h: i32) -> PaneRect {
    let avail_w = (pane.width() - pad * 2).max(160);
    let avail_h = (pane.height() - pad * 2).max(160);
    let w = avail_w.min(max_w);
    let h = avail_h.min(max_h);
    let left = pane.left + (pane.width() - w) / 2;
    let top = pane.top + ((pane.height() - h) / 2).max(pad);
    PaneRect {
        left,
        top,
        right: (left + w).min(pane.right - 2),
        bottom: (top + h).min(pane.bottom - 2),
    }
}

// --- Background Workers for Overlays ---

pub struct XFindReq {
    pub gen_id: u64,
    pub root: PathBuf,
    pub query: String,
    pub notify_hwnd: isize,
}

pub struct XFindResp {
    pub gen_id: u64,
    pub hits: Vec<XFindHit>,
    pub source: String,
}

pub struct DiskMapReq {
    pub gen_id: u64,
    pub root: PathBuf,
    pub notify_hwnd: isize,
}

pub struct DiskMapResp {
    pub gen_id: u64,
    pub root: PathBuf,
    pub items: Vec<DiskMapItem>,
    pub total: u64,
}

pub enum ZipJob {
    Pack {
        sources: Vec<PathBuf>,
        dst_zip: PathBuf,
        pane_idx: usize,
        notify_hwnd: isize,
    },
    List {
        zip_path: PathBuf,
        notify_hwnd: isize,
    },
    Extract {
        zip_path: PathBuf,
        dst_dir: PathBuf,
        pane_idx: usize,
        notify_hwnd: isize,
    },
}

pub enum ZipResult {
    Listed(PathBuf, Result<Vec<ArchiveEntry>, String>),
    Packed(usize, Result<(PathBuf, usize, Vec<ArchiveEntry>), String>),
    Extracted(usize, Result<(PathBuf, usize), String>),
}

pub struct OverlayWorkers {
    xfind_tx: Sender<XFindReq>,
    xfind_rx: Receiver<XFindResp>,
    disk_tx: Sender<DiskMapReq>,
    disk_rx: Receiver<DiskMapResp>,
    zip_tx: Sender<ZipJob>,
    zip_rx: Receiver<ZipResult>,
}

impl OverlayWorkers {
    pub fn new() -> Self {
        let (xfind_tx, xfind_rx_in) = mpsc::channel::<XFindReq>();
        let (xfind_tx_out, xfind_rx) = mpsc::channel::<XFindResp>();
        std::thread::Builder::new()
            .name("omnishell-xfind".into())
            .spawn(move || {
                while let Ok(req) = xfind_rx_in.recv() {
                    let (hits, source) = run_xfind_query(&req.root, &req.query);
                    let hwnd = req.notify_hwnd;
                    let _ = xfind_tx_out.send(XFindResp {
                        gen_id: req.gen_id,
                        hits,
                        source,
                    });
                    post_msg(hwnd, WM_APP_XFIND_READY);
                }
            })
            .ok();

        let (disk_tx, disk_rx_in) = mpsc::channel::<DiskMapReq>();
        let (disk_tx_out, disk_rx) = mpsc::channel::<DiskMapResp>();
        std::thread::Builder::new()
            .name("omnishell-diskmap".into())
            .spawn(move || {
                while let Ok(req) = disk_rx_in.recv() {
                    let raw = folder_usage(&req.root);
                    let total: u64 = raw.iter().map(|x| x.1).sum();
                    let max_item = raw.first().map(|x| x.1.max(1)).unwrap_or(1);
                    let items: Vec<DiskMapItem> = raw
                        .into_iter()
                        .map(|(name, size, is_dir)| DiskMapItem {
                            path: req.root.join(&name),
                            name,
                            size,
                            is_dir,
                            frac: (size as f32 / max_item as f32).clamp(0.02, 1.0),
                        })
                        .collect();
                    let hwnd = req.notify_hwnd;
                    let _ = disk_tx_out.send(DiskMapResp {
                        gen_id: req.gen_id,
                        root: req.root,
                        items,
                        total,
                    });
                    post_msg(hwnd, WM_APP_DISKMAP_READY);
                }
            })
            .ok();

        let (zip_tx, zip_rx_in) = mpsc::channel::<ZipJob>();
        let (zip_tx_out, zip_rx) = mpsc::channel::<ZipResult>();
        std::thread::Builder::new()
            .name("omnishell-zip".into())
            .spawn(move || {
                while let Ok(job) = zip_rx_in.recv() {
                    match job {
                        ZipJob::List { zip_path, notify_hwnd } => {
                            let res = list_zip(&zip_path);
                            let _ = zip_tx_out.send(ZipResult::Listed(zip_path, res));
                            post_msg(notify_hwnd, WM_APP_ZIP_DONE);
                        }
                        ZipJob::Pack {
                            sources,
                            dst_zip,
                            pane_idx,
                            notify_hwnd,
                        } => {
                            let res = pack_multiple(&sources, &dst_zip).map(|n| {
                                let entries = list_zip(&dst_zip).unwrap_or_default();
                                (dst_zip, n, entries)
                            });
                            let _ = zip_tx_out.send(ZipResult::Packed(pane_idx, res));
                            post_msg(notify_hwnd, WM_APP_ZIP_DONE);
                        }
                        ZipJob::Extract {
                            zip_path,
                            dst_dir,
                            pane_idx,
                            notify_hwnd,
                        } => {
                            let res = extract_zip(&zip_path, &dst_dir).map(|n| (dst_dir, n));
                            let _ = zip_tx_out.send(ZipResult::Extracted(pane_idx, res));
                            post_msg(notify_hwnd, WM_APP_ZIP_DONE);
                        }
                    }
                }
            })
            .ok();

        Self {
            xfind_tx,
            xfind_rx,
            disk_tx,
            disk_rx,
            zip_tx,
            zip_rx,
        }
    }

    pub fn request_xfind(&self, overlay: &mut OverlayState, root: PathBuf, query: String, hwnd: isize) {
        overlay.xfind_gen += 1;
        overlay.xfind_root = root.clone();
        overlay.xfind_query = query.clone();
        overlay.xfind_loading = true;
        overlay.xfind_selected = 0;
        overlay.xfind_scroll = 0;
        let _ = self.xfind_tx.send(XFindReq {
            gen_id: overlay.xfind_gen,
            root,
            query,
            notify_hwnd: hwnd,
        });
    }

    pub fn request_diskmap(&self, overlay: &mut OverlayState, root: PathBuf, hwnd: isize) {
        overlay.disk_gen += 1;
        overlay.disk_root = root.clone();
        overlay.disk_loading = true;
        overlay.disk_scroll = 0;
        let _ = self.disk_tx.send(DiskMapReq {
            gen_id: overlay.disk_gen,
            root,
            notify_hwnd: hwnd,
        });
    }

    pub fn request_zip_list(&self, overlay: &mut OverlayState, zip_path: PathBuf, hwnd: isize) {
        overlay.zip_loading = true;
        overlay.zip_archive = Some(zip_path.clone());
        overlay.zip_scroll = 0;
        let _ = self.zip_tx.send(ZipJob::List {
            zip_path,
            notify_hwnd: hwnd,
        });
    }

    pub fn request_zip_pack(
        &self,
        overlay: &mut OverlayState,
        sources: Vec<PathBuf>,
        dst_zip: PathBuf,
        pane_idx: usize,
        hwnd: isize,
    ) {
        overlay.zip_loading = true;
        overlay.zip_status = "Packing archive...".into();
        let _ = self.zip_tx.send(ZipJob::Pack {
            sources,
            dst_zip,
            pane_idx,
            notify_hwnd: hwnd,
        });
    }

    pub fn request_zip_extract(
        &self,
        overlay: &mut OverlayState,
        zip_path: PathBuf,
        dst_dir: PathBuf,
        pane_idx: usize,
        hwnd: isize,
    ) {
        overlay.zip_loading = true;
        overlay.zip_status = "Extracting archive...".into();
        let _ = self.zip_tx.send(ZipJob::Extract {
            zip_path,
            dst_dir,
            pane_idx,
            notify_hwnd: hwnd,
        });
    }

    pub fn drain_xfind(&self, overlay: &mut OverlayState) -> bool {
        let mut any = false;
        while let Ok(resp) = self.xfind_rx.try_recv() {
            if resp.gen_id == overlay.xfind_gen {
                overlay.xfind_loading = false;
                overlay.xfind_hits = resp.hits;
                overlay.xfind_source = resp.source;
                overlay.xfind_selected = 0;
                overlay.xfind_scroll = 0;
                any = true;
            }
        }
        any
    }

    pub fn drain_diskmap(&self, overlay: &mut OverlayState) -> bool {
        let mut any = false;
        while let Ok(resp) = self.disk_rx.try_recv() {
            if resp.gen_id == overlay.disk_gen {
                overlay.disk_loading = false;
                overlay.disk_root = resp.root;
                overlay.disk_items = resp.items;
                overlay.disk_total = resp.total;
                overlay.disk_scroll = 0;
                any = true;
            }
        }
        any
    }

    pub fn drain_zip(&self, overlay: &mut OverlayState) -> (bool, Option<usize>) {
        let mut any = false;
        let mut reload_pane = None;
        while let Ok(res) = self.zip_rx.try_recv() {
            overlay.zip_loading = false;
            any = true;
            match res {
                ZipResult::Listed(path, Ok(entries)) => {
                    overlay.zip_status = format!(
                        "{}: {} entries",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        entries.len()
                    );
                    overlay.zip_entries = entries;
                    overlay.zip_archive = Some(path);
                }
                ZipResult::Listed(_, Err(e)) => {
                    overlay.zip_status = format!("ZIP error: {e}");
                    overlay.zip_entries.clear();
                }
                ZipResult::Packed(pane_idx, Ok((dst, n, entries))) => {
                    overlay.zip_status = format!(
                        "Packed {n} file(s) -> {}",
                        dst.file_name().unwrap_or_default().to_string_lossy()
                    );
                    overlay.zip_archive = Some(dst);
                    overlay.zip_entries = entries;
                    reload_pane = Some(pane_idx);
                }
                ZipResult::Packed(_, Err(e)) => {
                    overlay.zip_status = format!("Pack failed: {e}");
                }
                ZipResult::Extracted(pane_idx, Ok((dst, n))) => {
                    overlay.zip_status = format!("Extracted {n} file(s) -> {}", dst.display());
                    reload_pane = Some(pane_idx);
                }
                ZipResult::Extracted(_, Err(e)) => {
                    overlay.zip_status = format!("Extract failed: {e}");
                }
            }
        }
        (any, reload_pane)
    }
}

fn post_msg(hwnd: isize, msg: u32) {
    #[cfg(windows)]
    if hwnd != 0 {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(hwnd as HWND, msg, 0, 0);
        }
    }
}

fn pack_multiple(sources: &[PathBuf], dst_zip: &Path) -> Result<usize, String> {
    if sources.len() == 1 && !dst_zip.starts_with(&sources[0]) {
        return pack_zip(&sources[0], dst_zip);
    }
    let f = File::create(dst_zip).map_err(|e| e.to_string())?;
    let mut zw = ZipWriter::new(f);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut count = 0usize;
    for src in sources {
        let base = src.parent().unwrap_or(src);
        for entry in WalkDir::new(src).into_iter().filter_map(|e| e.ok()) {
            let p = entry.path();
            if p == dst_zip {
                continue;
            }
            let rel = p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/");
            if entry.file_type().is_dir() {
                if !rel.is_empty() {
                    zw.add_directory(&rel, opts).map_err(|e| e.to_string())?;
                }
            } else if entry.file_type().is_file() {
                zw.start_file(&rel, opts).map_err(|e| e.to_string())?;
                let mut rf = File::open(p).map_err(|e| e.to_string())?;
                std::io::copy(&mut rf, &mut zw).map_err(|e| e.to_string())?;
                count += 1;
            }
        }
    }
    zw.finish().map_err(|e| e.to_string())?;
    Ok(count)
}

fn query_search_pipe(query: &str, max_results: usize) -> Option<Vec<(bool, PathBuf)>> {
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
            out.push((true, PathBuf::from(p)));
        } else if let Some(p) = line.strip_prefix("F\t") {
            out.push((false, PathBuf::from(p)));
        }
    }
    Some(out)
}

fn run_xfind_query(root: &Path, query: &str) -> (Vec<XFindHit>, String) {
    let q = query.trim();
    if q.is_empty() {
        return (Vec::new(), "Ready".into());
    }
    // `text:` content queries go directly through `find_files`
    if !q.starts_with("text:") {
        if let Some(pipe_hits) = query_search_pipe(q, 120) {
            let root_norm = norm_path_str(root);
            let mut scoped: Vec<XFindHit> = Vec::new();
            let mut global: Vec<XFindHit> = Vec::new();
            for (is_dir, path) in pipe_hits {
                let pnorm = norm_path_str(&path);
                let hit = XFindHit {
                    path,
                    is_dir,
                    size: 0,
                    matched_line: None,
                };
                if pnorm.starts_with(&root_norm) {
                    scoped.push(hit);
                } else {
                    global.push(hit);
                }
            }
            if !scoped.is_empty() {
                return (scoped, "MFT Pipe (folder)".into());
            }
            if !global.is_empty() {
                return (global, "MFT Pipe (all drives)".into());
            }
        }
    }

    let walk_hits = find_files(root, q, 150);
    let hits = walk_hits
        .into_iter()
        .map(|h| XFindHit {
            path: h.path,
            is_dir: h.is_dir,
            size: h.size,
            matched_line: h.matched_line,
        })
        .collect();
    (hits, "Folder Walk".into())
}

pub fn apply_color_swatch(folder: &Path, id: &str, rgb_val: (u8, u8, u8)) -> Result<(), String> {
    let ico = ensure_color_folder_ico(id, rgb_val)?;
    set_folder_icon(folder, &ico.to_string_lossy(), 0)
}

pub fn apply_icon_preset(folder: &Path, dll_path: &str, index: i32) -> Result<(), String> {
    set_folder_icon(folder, dll_path, index)
}

pub fn reset_folder_style(folder: &Path) -> Result<(), String> {
    reset_folder_icon(folder)
}

#[cfg(windows)]
#[derive(Clone)]
pub enum OverlayAction {
    Close,
    XFindSelect(usize),
    DiskMapUp,
    DiskMapClick(PathBuf, bool),
    ZipPackSelected,
    ZipBrowseSelected,
    ZipExtractActive,
    ZipExtractOpposite,
    ApplyColor(&'static str, (u8, u8, u8)),
    ApplyPreset(&'static str, i32),
    ResetFolderColor,
}

#[cfg(windows)]
#[derive(Clone)]
pub struct OverlayHit {
    pub rect: RECT,
    pub action: OverlayAction,
}

#[cfg(windows)]
pub fn overlay_card_rect(hwnd: HWND, pane_rect: RECT) -> RECT {
    let s = |px: i32| dpi_scale(hwnd, px);
    let pr = PaneRect {
        left: pane_rect.left,
        top: pane_rect.top,
        right: pane_rect.right,
        bottom: pane_rect.bottom,
    };
    let card = compute_overlay_rect(pr, s(12), s(560), s(430));
    RECT {
        left: card.left,
        top: card.top,
        right: card.right,
        bottom: card.bottom,
    }
}

#[cfg(windows)]
pub fn ensure_xfind_selected_visible(
    hwnd: HWND,
    pane_rect: RECT,
    overlay: &mut OverlayState,
) {
    let s = |px: i32| dpi_scale(hwnd, px);
    let card = overlay_card_rect(hwnd, pane_rect);
    let list_top = card.top + s(98);
    let list_bottom = card.bottom - s(12);
    let list_h = (list_bottom - list_top).max(1);
    let row_h = s(34);
    let total_h = (overlay.xfind_hits.len() as i32) * row_h;
    overlay.xfind_max_scroll = (total_h - list_h).max(0);
    let top_y = (overlay.xfind_selected as i32) * row_h;
    let bot_y = top_y + row_h;
    if top_y < overlay.xfind_scroll {
        overlay.xfind_scroll = top_y;
    } else if bot_y > overlay.xfind_scroll + list_h {
        overlay.xfind_scroll = (bot_y - list_h).max(0);
    }
    overlay.xfind_scroll = overlay.xfind_scroll.clamp(0, overlay.xfind_max_scroll);
}

#[cfg(windows)]
pub fn overlay_search_edit_rect(hwnd: HWND, pane_rect: RECT) -> RECT {
    let s = |px: i32| dpi_scale(hwnd, px);
    let card = overlay_card_rect(hwnd, pane_rect);
    RECT {
        left: card.left + s(14),
        top: card.top + s(46),
        right: card.right - s(14),
        bottom: card.top + s(72),
    }
}

#[cfg(windows)]
unsafe fn draw_pill_btn(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    rc: RECT,
    label: &str,
    font: windows_sys::Win32::Graphics::Gdi::HFONT,
    fill: u32,
    border: u32,
    text_col: u32,
    radius: i32,
) {
    use windows_sys::Win32::Graphics::Gdi::{
        CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, RoundRect, SelectObject,
        SetTextColor, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, PS_SOLID,
    };
    let br = CreateSolidBrush(fill);
    let pn = CreatePen(PS_SOLID, 1, border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pn as _);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pn as _);

    let of = SelectObject(hdc, font as _);
    SetTextColor(hdc, text_col);
    let w = to_wide(label);
    let mut r = rc;
    DrawTextW(
        hdc,
        w.as_ptr(),
        (w.len() - 1) as i32,
        &mut r,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(hdc, of);
}

#[cfg(windows)]
pub unsafe fn paint_overlay(
    hwnd: HWND,
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    pane_rect: RECT,
    can_extract_opposite: bool,
    overlay: &mut OverlayState,
    pal: &ThemePalette,
    hovered_pt: Option<POINT>,
    hits: &mut Vec<OverlayHit>,
) {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, FillRect,
        IntersectClipRect, LineTo, MoveToEx, Rectangle, RestoreDC, RoundRect, SaveDC,
        SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
        DEFAULT_CHARSET, DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
        DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL, FW_SEMIBOLD,
        OUT_DEFAULT_PRECIS, PS_SOLID, TRANSPARENT,
    };

    hits.clear();
    if !overlay.is_open() {
        return;
    }

    let s = |px: i32| dpi_scale(hwnd, px);
    let card = overlay_card_rect(hwnd, pane_rect);

    let saved = SaveDC(hdc);
    IntersectClipRect(hdc, pane_rect.left, pane_rect.top, pane_rect.right, pane_rect.bottom);

    // Card shadow + surface
    let sh_rc = RECT {
        left: card.left + s(3),
        top: card.top + s(4),
        right: (card.right + s(3)).min(pane_rect.right),
        bottom: (card.bottom + s(4)).min(pane_rect.bottom),
    };
    let sh_br = CreateSolidBrush(pal.panel);
    let sh_pn = CreatePen(PS_SOLID, 1, pal.border);
    let ob0 = SelectObject(hdc, sh_br as _);
    let op0 = SelectObject(hdc, sh_pn as _);
    RoundRect(hdc, sh_rc.left, sh_rc.top, sh_rc.right, sh_rc.bottom, s(12), s(12));
    SelectObject(hdc, ob0);
    SelectObject(hdc, op0);
    DeleteObject(sh_br as _);
    DeleteObject(sh_pn as _);

    let card_br = CreateSolidBrush(pal.card);
    let card_pn = CreatePen(PS_SOLID, s(2).max(1), pal.accent);
    let ob = SelectObject(hdc, card_br as _);
    let op = SelectObject(hdc, card_pn as _);
    RoundRect(hdc, card.left, card.top, card.right, card.bottom, s(12), s(12));
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(card_br as _);
    DeleteObject(card_pn as _);

    let face = to_wide("Segoe UI");
    let f_title = CreateFontW(
        -s(14), 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );
    let f_btn = CreateFontW(
        -s(12), 0, 0, 0, FW_SEMIBOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );
    let f_body = CreateFontW(
        -s(12), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );
    let f_small = CreateFontW(
        -s(10), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
    );

    SetBkMode(hdc, TRANSPARENT as i32);

    // Header row inside overlay card
    let (title, icon_kind) = match overlay.kind {
        OverlayKind::XFind => ("X-Find Instant Search", IconKind::Search),
        OverlayKind::DiskMap => ("Disk Map Analyzer", IconKind::DiskMap),
        OverlayKind::Zip => ("ZIP Archive Engine", IconKind::Zip),
        OverlayKind::FolderColor => ("Folder Color & Icon", IconKind::Color),
        OverlayKind::None => ("", IconKind::File),
    };

    let icon_rc = RECT {
        left: card.left + s(14),
        top: card.top + s(10),
        right: card.left + s(34),
        bottom: card.top + s(32),
    };
    draw_icon_glyph(hdc, icon_rc, icon_kind, pal.accent2);

    let close_rc = RECT {
        left: card.right - s(36),
        top: card.top + s(9),
        right: card.right - s(12),
        bottom: card.top + s(33),
    };
    let close_hov = hovered_pt
        .map(|pt| pt.x >= close_rc.left && pt.x < close_rc.right && pt.y >= close_rc.top && pt.y < close_rc.bottom)
        .unwrap_or(false);
    draw_pill_btn(
        hdc,
        close_rc,
        "X",
        f_btn,
        if close_hov { pal.danger } else { pal.panel },
        pal.border,
        if close_hov { 0x00FFFFFF } else { pal.text },
        s(6),
    );
    hits.push(OverlayHit {
        rect: close_rc,
        action: OverlayAction::Close,
    });

    let of = SelectObject(hdc, f_title as _);
    SetTextColor(hdc, pal.text);
    let mut trc = RECT {
        left: icon_rc.right + s(8),
        top: card.top + s(8),
        right: close_rc.left - s(8),
        bottom: card.top + s(34),
    };
    let tw = to_wide(title);
    DrawTextW(
        hdc,
        tw.as_ptr(),
        (tw.len() - 1) as i32,
        &mut trc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );

    let sep_pen = CreatePen(PS_SOLID, 1, pal.border);
    let osp = SelectObject(hdc, sep_pen as _);
    MoveToEx(hdc, card.left + s(10), card.top + s(38), std::ptr::null_mut());
    LineTo(hdc, card.right - s(10), card.top + s(38));
    SelectObject(hdc, osp);
    DeleteObject(sep_pen as _);

    match overlay.kind {
        OverlayKind::XFind => {
            SelectObject(hdc, f_small as _);
            SetTextColor(hdc, pal.muted);
            let status = if overlay.xfind_loading {
                "Searching...".to_string()
            } else {
                format!(
                    "{} · {} hits (Enter jumps to file, Esc closes)",
                    overlay.xfind_source,
                    overlay.xfind_hits.len()
                )
            };
            let mut src_rc = RECT {
                left: card.left + s(14),
                top: card.top + s(76),
                right: card.right - s(14),
                bottom: card.top + s(94),
            };
            let sw = to_wide(&status);
            DrawTextW(
                hdc,
                sw.as_ptr(),
                (sw.len() - 1) as i32,
                &mut src_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            let list_top = card.top + s(98);
            let list_bottom = card.bottom - s(12);
            let list_h = (list_bottom - list_top).max(1);
            let row_h = s(34);
            let total_h = (overlay.xfind_hits.len() as i32) * row_h;
            overlay.xfind_max_scroll = (total_h - list_h).max(0);
            overlay.xfind_scroll = overlay.xfind_scroll.clamp(0, overlay.xfind_max_scroll);

            let ls = SaveDC(hdc);
            IntersectClipRect(hdc, card.left + s(8), list_top, card.right - s(8), list_bottom);
            for (idx, hit) in overlay.xfind_hits.iter().enumerate() {
                let y = list_top + (idx as i32) * row_h - overlay.xfind_scroll;
                if y + row_h < list_top {
                    continue;
                }
                if y > list_bottom {
                    break;
                }
                let rrc = RECT {
                    left: card.left + s(12),
                    top: y + s(1),
                    right: card.right - s(12),
                    bottom: y + row_h - s(2),
                };
                let is_sel = idx == overlay.xfind_selected;
                let is_hov = hovered_pt
                    .map(|pt| pt.x >= rrc.left && pt.x < rrc.right && pt.y >= rrc.top && pt.y < rrc.bottom)
                    .unwrap_or(false);
                if is_sel || is_hov {
                    let fill = if is_sel { pal.accent } else { pal.hover };
                    let br = CreateSolidBrush(fill);
                    let pn = CreatePen(PS_SOLID, 1, fill);
                    let obr = SelectObject(hdc, br as _);
                    let opn = SelectObject(hdc, pn as _);
                    RoundRect(hdc, rrc.left, rrc.top, rrc.right, rrc.bottom, s(6), s(6));
                    SelectObject(hdc, obr);
                    SelectObject(hdc, opn);
                    DeleteObject(br as _);
                    DeleteObject(pn as _);
                }
                let irc = RECT {
                    left: rrc.left + s(6),
                    top: rrc.top + s(4),
                    right: rrc.left + s(22),
                    bottom: rrc.top + s(20),
                };
                draw_icon_glyph(
                    hdc,
                    irc,
                    if hit.is_dir { IconKind::Folder } else { IconKind::File },
                    if is_sel { 0x00FFFFFF } else { pal.accent2 },
                );

                let name = hit
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| hit.path.to_string_lossy().to_string());
                SelectObject(hdc, f_body as _);
                SetTextColor(hdc, if is_sel { 0x00FFFFFF } else { pal.text });
                let size_w = if !hit.is_dir && hit.size > 0 { s(62) } else { 0 };
                let mut nrc = RECT {
                    left: irc.right + s(6),
                    top: rrc.top + s(1),
                    right: rrc.right - s(8) - size_w,
                    bottom: rrc.top + s(17),
                };
                let nw = to_wide(&name);
                DrawTextW(
                    hdc,
                    nw.as_ptr(),
                    (nw.len() - 1) as i32,
                    &mut nrc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                if size_w > 0 {
                    SelectObject(hdc, f_small as _);
                    SetTextColor(hdc, if is_sel { 0x00E2E8F0 } else { pal.muted });
                    let mut szrc = RECT {
                        left: nrc.right + s(4),
                        top: rrc.top + s(1),
                        right: rrc.right - s(6),
                        bottom: rrc.top + s(17),
                    };
                    let szw = to_wide(&format_bytes_short(hit.size));
                    DrawTextW(
                        hdc,
                        szw.as_ptr(),
                        (szw.len() - 1) as i32,
                        &mut szrc,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }

                SelectObject(hdc, f_small as _);
                SetTextColor(hdc, if is_sel { 0x00E2E8F0 } else { pal.muted });
                let sub = if let Some(ref line) = hit.matched_line {
                    format!("{} — {}", hit.path.to_string_lossy(), line)
                } else {
                    hit.path.to_string_lossy().to_string()
                };
                let mut prc = RECT {
                    left: irc.right + s(6),
                    top: rrc.top + s(16),
                    right: rrc.right - s(8),
                    bottom: rrc.bottom - s(1),
                };
                let pw = to_wide(&sub);
                DrawTextW(
                    hdc,
                    pw.as_ptr(),
                    (pw.len() - 1) as i32,
                    &mut prc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                hits.push(OverlayHit {
                    rect: rrc,
                    action: OverlayAction::XFindSelect(idx),
                });
            }
            RestoreDC(hdc, ls);
        }
        OverlayKind::DiskMap => {
            let up_rc = RECT {
                left: card.left + s(14),
                top: card.top + s(44),
                right: card.left + s(64),
                bottom: card.top + s(68),
            };
            let has_parent = overlay.disk_root.parent().is_some();
            if has_parent {
                draw_pill_btn(hdc, up_rc, "Up", f_btn, pal.panel, pal.border, pal.text, s(6));
                hits.push(OverlayHit {
                    rect: up_rc,
                    action: OverlayAction::DiskMapUp,
                });
            }
            SelectObject(hdc, f_small as _);
            SetTextColor(hdc, pal.muted);
            let info = if overlay.disk_loading {
                format!("Scanning {}...", overlay.disk_root.to_string_lossy())
            } else {
                format!(
                    "{} · Total {} ({} items)",
                    overlay.disk_root.to_string_lossy(),
                    format_bytes_short(overlay.disk_total),
                    overlay.disk_items.len()
                )
            };
            let mut irc = RECT {
                left: if has_parent { up_rc.right + s(8) } else { card.left + s(14) },
                top: card.top + s(44),
                right: card.right - s(14),
                bottom: card.top + s(68),
            };
            let iw = to_wide(&info);
            DrawTextW(
                hdc,
                iw.as_ptr(),
                (iw.len() - 1) as i32,
                &mut irc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            // Squarified treemap area
            let map_rc = RECT {
                left: card.left + s(14),
                top: card.top + s(74),
                right: card.right - s(14),
                bottom: card.top + s(210),
            };
            let map_bg = CreateSolidBrush(pal.panel);
            FillRect(hdc, &map_rc, map_bg);
            DeleteObject(map_bg as _);

            if !overlay.disk_items.is_empty() {
                let top_n = overlay.disk_items.len().min(14);
                let weights: Vec<u64> = overlay.disk_items[..top_n]
                    .iter()
                    .map(|it| it.size.max(1))
                    .collect();
                let bounds = TreemapRect::new(
                    map_rc.left as f32,
                    map_rc.top as f32,
                    (map_rc.right - map_rc.left) as f32,
                    (map_rc.bottom - map_rc.top) as f32,
                );
                let rects = squarify(&weights, bounds);
                let block_colors = [
                    rgb(37, 99, 235),
                    rgb(13, 148, 136),
                    rgb(217, 119, 6),
                    rgb(147, 51, 234),
                    rgb(225, 29, 72),
                    rgb(16, 185, 129),
                    rgb(99, 102, 241),
                    rgb(14, 165, 233),
                ];
                let ms = SaveDC(hdc);
                IntersectClipRect(hdc, map_rc.left, map_rc.top, map_rc.right, map_rc.bottom);
                SelectObject(hdc, f_small as _);
                for (idx, tr) in rects.iter().enumerate() {
                    let rc = RECT {
                        left: tr.x.round() as i32 + 1,
                        top: tr.y.round() as i32 + 1,
                        right: (tr.x + tr.w).round() as i32 - 1,
                        bottom: (tr.y + tr.h).round() as i32 - 1,
                    };
                    if rc.right <= rc.left + 2 || rc.bottom <= rc.top + 2 {
                        continue;
                    }
                    let item = &overlay.disk_items[idx];
                    let col = block_colors[idx % block_colors.len()];
                    let br = CreateSolidBrush(col);
                    let pn = CreatePen(PS_SOLID, 1, pal.bg);
                    let obr = SelectObject(hdc, br as _);
                    let opn = SelectObject(hdc, pn as _);
                    Rectangle(hdc, rc.left, rc.top, rc.right, rc.bottom);
                    SelectObject(hdc, obr);
                    SelectObject(hdc, opn);
                    DeleteObject(br as _);
                    DeleteObject(pn as _);

                    if rc.right - rc.left > s(48) && rc.bottom - rc.top > s(18) {
                        SetTextColor(hdc, 0x00FFFFFF);
                        let mut lrc = RECT {
                            left: rc.left + s(4),
                            top: rc.top + s(2),
                            right: rc.right - s(4),
                            bottom: rc.bottom - s(2),
                        };
                        let lw = to_wide(&format!(
                            "{} ({})",
                            item.name,
                            format_bytes_short(item.size)
                        ));
                        DrawTextW(
                            hdc,
                            lw.as_ptr(),
                            (lw.len() - 1) as i32,
                            &mut lrc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );
                    }
                    hits.push(OverlayHit {
                        rect: rc,
                        action: OverlayAction::DiskMapClick(item.path.clone(), item.is_dir),
                    });
                }
                RestoreDC(hdc, ms);
            }

            // Ranked list below treemap
            let list_top = map_rc.bottom + s(8);
            let list_bottom = card.bottom - s(12);
            let list_h = (list_bottom - list_top).max(1);
            let row_h = s(26);
            let total_h = (overlay.disk_items.len() as i32) * row_h;
            overlay.disk_max_scroll = (total_h - list_h).max(0);
            overlay.disk_scroll = overlay.disk_scroll.clamp(0, overlay.disk_max_scroll);

            let ls = SaveDC(hdc);
            IntersectClipRect(hdc, card.left + s(10), list_top, card.right - s(10), list_bottom);
            for (idx, item) in overlay.disk_items.iter().enumerate() {
                let y = list_top + (idx as i32) * row_h - overlay.disk_scroll;
                if y + row_h < list_top {
                    continue;
                }
                if y > list_bottom {
                    break;
                }
                let rrc = RECT {
                    left: card.left + s(14),
                    top: y + s(1),
                    right: card.right - s(14),
                    bottom: y + row_h - s(2),
                };
                let is_hov = hovered_pt
                    .map(|pt| pt.x >= rrc.left && pt.x < rrc.right && pt.y >= rrc.top && pt.y < rrc.bottom)
                    .unwrap_or(false);
                if is_hov {
                    let br = CreateSolidBrush(pal.hover);
                    FillRect(hdc, &rrc, br);
                    DeleteObject(br as _);
                }

                SelectObject(hdc, f_body as _);
                SetTextColor(hdc, if item.is_dir { pal.accent2 } else { pal.text });
                let name_right = rrc.right - s(140);
                let mut nrc = RECT {
                    left: rrc.left + s(4),
                    top: rrc.top,
                    right: name_right.max(rrc.left + s(60)),
                    bottom: rrc.bottom,
                };
                let nw = to_wide(&item.name);
                DrawTextW(
                    hdc,
                    nw.as_ptr(),
                    (nw.len() - 1) as i32,
                    &mut nrc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );

                // Bar + size
                let bar_rc = RECT {
                    left: nrc.right + s(6),
                    top: rrc.top + s(7),
                    right: rrc.right - s(66),
                    bottom: rrc.bottom - s(7),
                };
                if bar_rc.right > bar_rc.left + s(12) {
                    let bbg = CreateSolidBrush(pal.border);
                    FillRect(hdc, &bar_rc, bbg);
                    DeleteObject(bbg as _);
                    let fw = ((bar_rc.right - bar_rc.left) as f32 * item.frac) as i32;
                    let frc = RECT {
                        left: bar_rc.left,
                        top: bar_rc.top,
                        right: (bar_rc.left + fw.max(2)).min(bar_rc.right),
                        bottom: bar_rc.bottom,
                    };
                    let fbr = CreateSolidBrush(pal.accent);
                    FillRect(hdc, &frc, fbr);
                    DeleteObject(fbr as _);
                }

                SelectObject(hdc, f_small as _);
                SetTextColor(hdc, pal.muted);
                let mut src = RECT {
                    left: rrc.right - s(64),
                    top: rrc.top,
                    right: rrc.right - s(4),
                    bottom: rrc.bottom,
                };
                let sw = to_wide(&format_bytes_short(item.size));
                DrawTextW(
                    hdc,
                    sw.as_ptr(),
                    (sw.len() - 1) as i32,
                    &mut src,
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );

                hits.push(OverlayHit {
                    rect: rrc,
                    action: OverlayAction::DiskMapClick(item.path.clone(), item.is_dir),
                });
            }
            RestoreDC(hdc, ls);
        }
        OverlayKind::Zip => {
            SelectObject(hdc, f_small as _);
            SetTextColor(hdc, pal.muted);
            let mut s_rc = RECT {
                left: card.left + s(14),
                top: card.top + s(44),
                right: card.right - s(14),
                bottom: card.top + s(64),
            };
            let st_txt = if overlay.zip_status.is_empty() {
                "Select files/folders to pack, or select a .zip to browse/extract."
            } else {
                &overlay.zip_status
            };
            let sw = to_wide(st_txt);
            DrawTextW(
                hdc,
                sw.as_ptr(),
                (sw.len() - 1) as i32,
                &mut s_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            // Action buttons row
            let btn_y = card.top + s(70);
            let btn_h = s(28);
            let gap = s(6);
            let avail = (card.right - card.left - s(28)).max(s(120));
            let btn_specs: Vec<(&str, OverlayAction, bool)> = vec![
                ("Pack Selected", OverlayAction::ZipPackSelected, !overlay.zip_sources.is_empty()),
                ("Browse .zip", OverlayAction::ZipBrowseSelected, overlay.zip_archive.is_some()),
                ("Extract Here", OverlayAction::ZipExtractActive, overlay.zip_archive.is_some()),
                (
                    "Extract -> Other Pane",
                    OverlayAction::ZipExtractOpposite,
                    overlay.zip_archive.is_some() && can_extract_opposite,
                ),
            ];
            let bw = ((avail - gap * 3) / 4).max(s(60));
            for (i, (lbl, act, enabled)) in btn_specs.into_iter().enumerate() {
                let l = card.left + s(14) + (i as i32) * (bw + gap);
                let brc = RECT {
                    left: l,
                    top: btn_y,
                    right: (l + bw).min(card.right - s(14)),
                    bottom: btn_y + btn_h,
                };
                let hov = enabled
                    && hovered_pt
                        .map(|pt| pt.x >= brc.left && pt.x < brc.right && pt.y >= brc.top && pt.y < brc.bottom)
                        .unwrap_or(false);
                let fill = if !enabled {
                    pal.panel
                } else if hov {
                    pal.accent
                } else {
                    pal.hover
                };
                draw_pill_btn(
                    hdc,
                    brc,
                    lbl,
                    f_small,
                    fill,
                    if enabled { pal.accent2 } else { pal.border },
                    if !enabled {
                        pal.muted
                    } else if hov {
                        0x00FFFFFF
                    } else {
                        pal.text
                    },
                    s(6),
                );
                if enabled {
                    hits.push(OverlayHit {
                        rect: brc,
                        action: act,
                    });
                }
            }

            // Archive contents list
            let list_top = btn_y + btn_h + s(10);
            let list_bottom = card.bottom - s(12);
            let list_h = (list_bottom - list_top).max(1);
            let row_h = s(22);
            let total_h = (overlay.zip_entries.len() as i32) * row_h;
            overlay.zip_max_scroll = (total_h - list_h).max(0);
            overlay.zip_scroll = overlay.zip_scroll.clamp(0, overlay.zip_max_scroll);

            let ls = SaveDC(hdc);
            IntersectClipRect(hdc, card.left + s(12), list_top, card.right - s(12), list_bottom);
            if overlay.zip_entries.is_empty() {
                SelectObject(hdc, f_body as _);
                SetTextColor(hdc, pal.muted);
                let mut erc = RECT {
                    left: card.left + s(16),
                    top: list_top + s(10),
                    right: card.right - s(16),
                    bottom: list_top + s(34),
                };
                let ew = to_wide(if overlay.zip_loading {
                    "Working..."
                } else {
                    "No archive opened yet."
                });
                DrawTextW(
                    hdc,
                    ew.as_ptr(),
                    (ew.len() - 1) as i32,
                    &mut erc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            } else {
                for (idx, ent) in overlay.zip_entries.iter().enumerate() {
                    let y = list_top + (idx as i32) * row_h - overlay.zip_scroll;
                    if y + row_h < list_top {
                        continue;
                    }
                    if y > list_bottom {
                        break;
                    }
                    SelectObject(hdc, f_body as _);
                    SetTextColor(hdc, if ent.is_dir { pal.accent2 } else { pal.text });
                    let mut nrc = RECT {
                        left: card.left + s(14),
                        top: y,
                        right: card.right - s(80),
                        bottom: y + row_h,
                    };
                    let nw = to_wide(&ent.name);
                    DrawTextW(
                        hdc,
                        nw.as_ptr(),
                        (nw.len() - 1) as i32,
                        &mut nrc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );

                    SelectObject(hdc, f_small as _);
                    SetTextColor(hdc, pal.muted);
                    let mut zrc = RECT {
                        left: card.right - s(76),
                        top: y,
                        right: card.right - s(14),
                        bottom: y + row_h,
                    };
                    let sz_txt = if ent.is_dir {
                        "<DIR>".to_string()
                    } else {
                        format_bytes_short(ent.size)
                    };
                    let zw = to_wide(&sz_txt);
                    DrawTextW(
                        hdc,
                        zw.as_ptr(),
                        (zw.len() - 1) as i32,
                        &mut zrc,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
            }
            RestoreDC(hdc, ls);
        }
        OverlayKind::FolderColor => {
            SelectObject(hdc, f_body as _);
            SetTextColor(hdc, pal.text);
            let mut tr = RECT {
                left: card.left + s(14),
                top: card.top + s(46),
                right: card.right - s(14),
                bottom: card.top + s(68),
            };
            let target_str = format!("Target: {}", overlay.color_folder.to_string_lossy());
            let tsw = to_wide(&target_str);
            DrawTextW(
                hdc,
                tsw.as_ptr(),
                (tsw.len() - 1) as i32,
                &mut tr,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );

            // Swatches grid (5 per row)
            SelectObject(hdc, f_small as _);
            SetTextColor(hdc, pal.muted);
            let mut lbl1 = RECT {
                left: card.left + s(14),
                top: card.top + s(76),
                right: card.right - s(14),
                bottom: card.top + s(94),
            };
            let l1w = to_wide("Folder Color Swatches (applies desktop.ini):");
            DrawTextW(
                hdc,
                l1w.as_ptr(),
                (l1w.len() - 1) as i32,
                &mut lbl1,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            let cols = 5i32;
            let gap = s(8);
            let avail_w = (card.right - card.left - s(28)).max(s(120));
            let sw_w = ((avail_w - gap * (cols - 1)) / cols).max(s(36));
            let sw_h = s(32);
            for (idx, sw) in FOLDER_COLOR_SWATCHES.iter().enumerate() {
                let row = (idx as i32) / cols;
                let col = (idx as i32) % cols;
                let l = card.left + s(14) + col * (sw_w + gap);
                let t = card.top + s(98) + row * (sw_h + gap);
                let rc = RECT {
                    left: l,
                    top: t,
                    right: l + sw_w,
                    bottom: t + sw_h,
                };
                let c_ref = rgb(sw.rgb.0, sw.rgb.1, sw.rgb.2);
                let hov = hovered_pt
                    .map(|pt| pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom)
                    .unwrap_or(false);
                draw_pill_btn(
                    hdc,
                    rc,
                    sw.label,
                    f_small,
                    c_ref,
                    if hov { 0x00FFFFFF } else { pal.border },
                    0x00FFFFFF,
                    s(6),
                );
                hits.push(OverlayHit {
                    rect: rc,
                    action: OverlayAction::ApplyColor(sw.id, sw.rgb),
                });
            }

            // Icon presets
            let preset_top = card.top + s(188);
            SetTextColor(hdc, pal.muted);
            let mut lbl2 = RECT {
                left: card.left + s(14),
                top: preset_top,
                right: card.right - s(14),
                bottom: preset_top + s(18),
            };
            let l2w = to_wide("Shell Icon Presets:");
            DrawTextW(
                hdc,
                l2w.as_ptr(),
                (l2w.len() - 1) as i32,
                &mut lbl2,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            let pcols = 3i32;
            let pw = ((avail_w - gap * (pcols - 1)) / pcols).max(s(60));
            let ph = s(28);
            for (idx, preset) in FOLDER_ICON_PRESETS.iter().enumerate() {
                let row = (idx as i32) / pcols;
                let col = (idx as i32) % pcols;
                let l = card.left + s(14) + col * (pw + gap);
                let t = preset_top + s(22) + row * (ph + gap);
                let rc = RECT {
                    left: l,
                    top: t,
                    right: l + pw,
                    bottom: t + ph,
                };
                let hov = hovered_pt
                    .map(|pt| pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom)
                    .unwrap_or(false);
                draw_pill_btn(
                    hdc,
                    rc,
                    preset.label,
                    f_btn,
                    if hov { pal.accent } else { pal.panel },
                    pal.border,
                    if hov { 0x00FFFFFF } else { pal.text },
                    s(6),
                );
                hits.push(OverlayHit {
                    rect: rc,
                    action: OverlayAction::ApplyPreset(preset.dll_path, preset.index),
                });
            }

            let reset_rc = RECT {
                left: card.left + s(14),
                top: preset_top + s(96),
                right: card.left + s(160),
                bottom: preset_top + s(126),
            };
            let rhov = hovered_pt
                .map(|pt| pt.x >= reset_rc.left && pt.x < reset_rc.right && pt.y >= reset_rc.top && pt.y < reset_rc.bottom)
                .unwrap_or(false);
            draw_pill_btn(
                hdc,
                reset_rc,
                "Reset to Default",
                f_btn,
                if rhov { pal.danger } else { pal.panel },
                pal.border,
                if rhov { 0x00FFFFFF } else { pal.text },
                s(6),
            );
            hits.push(OverlayHit {
                rect: reset_rc,
                action: OverlayAction::ResetFolderColor,
            });

            if !overlay.color_status.is_empty() {
                SelectObject(hdc, f_small as _);
                SetTextColor(hdc, pal.ok);
                let mut st_rc = RECT {
                    left: reset_rc.right + s(12),
                    top: reset_rc.top,
                    right: card.right - s(14),
                    bottom: reset_rc.bottom,
                };
                let stw = to_wide(&overlay.color_status);
                DrawTextW(
                    hdc,
                    stw.as_ptr(),
                    (stw.len() - 1) as i32,
                    &mut st_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
        OverlayKind::None => {}
    }

    SelectObject(hdc, of);
    DeleteObject(f_title as _);
    DeleteObject(f_btn as _);
    DeleteObject(f_body as _);
    DeleteObject(f_small as _);
    RestoreDC(hdc, saved);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_overlay_escape_closes_cleanly() {
        let mut ov = OverlayState::new();
        assert!(!ov.is_open());
        assert!(!ov.close_on_escape());

        ov.kind = OverlayKind::XFind;
        assert!(ov.is_open());
        assert!(ov.close_on_escape());
        assert!(!ov.is_open());

        ov.kind = OverlayKind::DiskMap;
        assert!(ov.close_on_escape());
        assert_eq!(ov.kind, OverlayKind::None);
    }

    #[test]
    fn test_squarify_tiles_bounds_without_overflow() {
        let bounds = TreemapRect::new(10.0, 20.0, 400.0, 200.0);
        let rects = squarify(&[100, 50, 25, 25], bounds);
        assert_eq!(rects.len(), 4);
        let total_area: f32 = rects.iter().map(|r| r.area()).sum();
        assert!((total_area - bounds.area()).abs() < 1.0);
        for r in rects {
            assert!(r.x >= bounds.x - 0.1);
            assert!(r.y >= bounds.y - 0.1);
            assert!(r.x + r.w <= bounds.x + bounds.w + 0.1);
            assert!(r.y + r.h <= bounds.y + bounds.h + 0.1);
        }
    }

    #[test]
    fn test_overlay_card_stays_anchored_inside_pane() {
        let pane = PaneRect { left: 220, top: 60, right: 820, bottom: 560 };
        let card = compute_overlay_rect(pane, 12, 560, 430);
        assert!(card.left >= pane.left);
        assert!(card.top >= pane.top);
        assert!(card.right <= pane.right);
        assert!(card.bottom <= pane.bottom);
    }
}
