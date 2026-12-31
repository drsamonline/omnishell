//! Background shell icon extraction cache and folder color/icon `desktop.ini` helpers.

use omnishell_ui::to_wide;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

#[cfg(windows)]
use windows_sys::Win32::Foundation::HWND;

pub const WM_APP_ICON_READY: u32 = 0x8000 + 101; // WM_APP + 101
const MAX_CACHED_ICONS: usize = 512;

#[derive(Debug, Clone, Copy)]
pub struct FolderColorSwatch {
    pub id: &'static str,
    pub label: &'static str,
    pub rgb: (u8, u8, u8),
}

pub const FOLDER_COLOR_SWATCHES: &[FolderColorSwatch] = &[
    FolderColorSwatch { id: "red", label: "Crimson", rgb: (220, 38, 38) },
    FolderColorSwatch { id: "orange", label: "Tangerine", rgb: (234, 88, 12) },
    FolderColorSwatch { id: "amber", label: "Amber", rgb: (217, 119, 6) },
    FolderColorSwatch { id: "emerald", label: "Emerald", rgb: (16, 185, 129) },
    FolderColorSwatch { id: "teal", label: "Teal", rgb: (13, 148, 136) },
    FolderColorSwatch { id: "sky", label: "Sky", rgb: (14, 165, 233) },
    FolderColorSwatch { id: "blue", label: "Cobalt", rgb: (37, 99, 235) },
    FolderColorSwatch { id: "indigo", label: "Indigo", rgb: (99, 102, 241) },
    FolderColorSwatch { id: "violet", label: "Violet", rgb: (147, 51, 234) },
    FolderColorSwatch { id: "rose", label: "Rose", rgb: (225, 29, 72) },
];

#[derive(Debug, Clone, Copy)]
pub struct FolderIconPreset {
    pub label: &'static str,
    pub dll_path: &'static str,
    pub index: i32,
}

pub const FOLDER_ICON_PRESETS: &[FolderIconPreset] = &[
    FolderIconPreset { label: "Star", dll_path: r"C:\Windows\System32\shell32.dll", index: 43 },
    FolderIconPreset { label: "Folder", dll_path: r"C:\Windows\System32\shell32.dll", index: 3 },
    FolderIconPreset { label: "Tree", dll_path: r"C:\Windows\System32\shell32.dll", index: 41 },
    FolderIconPreset { label: "Lock", dll_path: r"C:\Windows\System32\shell32.dll", index: 44 },
    FolderIconPreset { label: "Shield", dll_path: r"C:\Windows\System32\shell32.dll", index: 77 },
    FolderIconPreset { label: "Music", dll_path: r"C:\Windows\System32\shell32.dll", index: 116 },
];

/// Compute a stable cache key so regular extensions share one icon while folders/exes keep per-path icons.
pub fn icon_key_for_entry(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return format!("dir:{}", path.to_string_lossy().to_ascii_lowercase());
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url") {
        format!("path:{}", path.to_string_lossy().to_ascii_lowercase())
    } else if ext.is_empty() {
        "file:".to_string()
    } else {
        format!("ext:{ext}")
    }
}

struct IconReq {
    key: String,
    path: PathBuf,
    is_dir: bool,
    use_attrs: bool,
    notify_hwnd: isize,
}

struct IconResp {
    key: String,
    hicon: isize,
}

pub struct IconCache {
    icons: HashMap<String, isize>,
    order: Vec<String>,
    pending: HashSet<String>,
    req_tx: Sender<IconReq>,
    resp_rx: Receiver<IconResp>,
}

impl IconCache {
    pub fn new() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<IconReq>();
        let (resp_tx, resp_rx) = mpsc::channel::<IconResp>();

        std::thread::Builder::new()
            .name("omnishell-icons".into())
            .spawn(move || icon_worker(req_rx, resp_tx))
            .ok();

        Self {
            icons: HashMap::new(),
            order: Vec::new(),
            pending: HashSet::new(),
            req_tx,
            resp_rx,
        }
    }

    /// Look up a cached `HICON`, or queue background extraction without blocking the UI thread.
    pub fn get_or_request(
        &mut self,
        key: &str,
        path: &Path,
        is_dir: bool,
        notify_hwnd: isize,
    ) -> Option<isize> {
        if let Some(&h) = self.icons.get(key) {
            return if h != 0 { Some(h) } else { None };
        }
        if !self.pending.contains(key) {
            self.pending.insert(key.to_string());
            let use_attrs = key.starts_with("ext:") || key == "file:";
            let _ = self.req_tx.send(IconReq {
                key: key.to_string(),
                path: path.to_path_buf(),
                is_dir,
                use_attrs,
                notify_hwnd,
            });
        }
        None
    }

    /// Drain newly extracted icons from the background worker. Returns `true` if any arrived.
    pub fn drain_ready(&mut self) -> bool {
        let mut any = false;
        while let Ok(resp) = self.resp_rx.try_recv() {
            self.pending.remove(&resp.key);
            if let Some(old) = self.icons.insert(resp.key.clone(), resp.hicon) {
                destroy_hicon(old);
            } else {
                self.order.push(resp.key);
            }
            while self.order.len() > MAX_CACHED_ICONS {
                let oldest = self.order.remove(0);
                if let Some(old) = self.icons.remove(&oldest) {
                    destroy_hicon(old);
                }
            }
            any = true;
        }
        any
    }

    /// Invalidate a folder's cached icon (e.g., after changing `desktop.ini`).
    pub fn invalidate_folder(&mut self, folder: &Path) {
        let key = icon_key_for_entry(folder, true);
        self.pending.remove(&key);
        if let Some(old) = self.icons.remove(&key) {
            destroy_hicon(old);
        }
        self.order.retain(|k| k != &key);
    }
}

impl Drop for IconCache {
    fn drop(&mut self) {
        for (_, h) in self.icons.drain() {
            destroy_hicon(h);
        }
    }
}

#[cfg(windows)]
fn destroy_hicon(h: isize) {
    if h != 0 {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(h as _);
        }
    }
}

#[cfg(not(windows))]
fn destroy_hicon(_h: isize) {}

#[cfg(windows)]
fn icon_worker(req_rx: Receiver<IconReq>, resp_tx: Sender<IconResp>) {
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{
        SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

    let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let com_init = hr == 0 || hr == 1;

    while let Ok(req) = req_rx.recv() {
        let hicon = unsafe {
            let mut sfi: SHFILEINFOW = std::mem::zeroed();
            let target = if req.use_attrs {
                let ext = req.path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if ext.is_empty() {
                    to_wide("file")
                } else {
                    to_wide(&format!("a.{ext}"))
                }
            } else {
                to_wide(&req.path.to_string_lossy())
            };
            let attrs = if req.is_dir {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                FILE_ATTRIBUTE_NORMAL
            };
            let mut flags = SHGFI_ICON | SHGFI_SMALLICON;
            if req.use_attrs {
                flags |= SHGFI_USEFILEATTRIBUTES;
            }
            let ok = SHGetFileInfoW(
                target.as_ptr(),
                attrs,
                &mut sfi,
                std::mem::size_of::<SHFILEINFOW>() as u32,
                flags,
            );
            if ok != 0 {
                sfi.hIcon as isize
            } else {
                0
            }
        };

        let hwnd = req.notify_hwnd;
        let _ = resp_tx.send(IconResp {
            key: req.key,
            hicon,
        });
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd as HWND, WM_APP_ICON_READY, 0, 0);
            }
        }
    }

    if com_init {
        unsafe {
            CoUninitialize();
        }
    }
}

#[cfg(not(windows))]
fn icon_worker(req_rx: Receiver<IconReq>, resp_tx: Sender<IconResp>) {
    while let Ok(req) = req_rx.recv() {
        let _ = resp_tx.send(IconResp {
            key: req.key,
            hicon: 0,
        });
    }
}

/// Build a crisp 32x32 32-bpp BGRA Windows `.ico` depicting a shaded folder in `(r, g, b)`.
pub fn build_folder_ico_bytes(r: u8, g: u8, b: u8) -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    let pixel_bytes = W * H * 4;
    let mask_bytes = (W / 8) * H; // 4 bytes/row * 32 rows = 128
    let dib_size = 40 + pixel_bytes + mask_bytes;
    let total_size = 6 + 16 + dib_size;
    let mut out = Vec::with_capacity(total_size);

    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    out.extend_from_slice(&1u16.to_le_bytes()); // count = 1

    // ICONDIRENTRY
    out.push(W as u8);
    out.push(H as u8);
    out.push(0); // color count
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&(dib_size as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // offset = 6 + 16

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&((H * 2) as i32).to_le_bytes()); // color + mask height
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((pixel_bytes + mask_bytes) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let dark = (
        (r as u16 * 72 / 100) as u8,
        (g as u16 * 72 / 100) as u8,
        (b as u16 * 72 / 100) as u8,
    );
    let light = (
        r.saturating_add(((255 - r) as u16 * 26 / 100) as u8),
        g.saturating_add(((255 - g) as u16 * 26 / 100) as u8),
        b.saturating_add(((255 - b) as u16 * 26 / 100) as u8),
    );

    // DIB pixels are bottom-up (row 0 in buffer is y = 31 on screen)
    for row in 0..H {
        let y = H - 1 - row;
        for x in 0..W {
            let in_tab = (3..=13).contains(&x) && (5..=9).contains(&y);
            let in_back = (2..=29).contains(&x) && (8..=26).contains(&y);
            let in_front = (2..=29).contains(&x) && (11..=27).contains(&y);
            let is_border = (in_tab && (x == 3 || x == 13 || y == 5))
                || (in_front && (x == 2 || x == 29 || y == 11 || y == 27));

            let (pr, pg, pb, pa) = if is_border {
                (dark.0, dark.1, dark.2, 255)
            } else if in_front {
                let shade = if y <= 14 { light } else { (r, g, b) };
                (shade.0, shade.1, shade.2, 255)
            } else if in_tab || in_back {
                (dark.0, dark.1, dark.2, 255)
            } else {
                (0, 0, 0, 0)
            };
            // BGRA
            out.push(pb);
            out.push(pg);
            out.push(pr);
            out.push(pa);
        }
    }

    // 1-bpp AND mask (0 = opaque/alpha-blended)
    out.resize(total_size, 0);
    out
}

pub fn ensure_color_folder_ico(id: &str, rgb: (u8, u8, u8)) -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("OmniShell").join("folder_icons");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ico_path = dir.join(format!("folder_{id}.ico"));
    if !ico_path.exists() {
        let bytes = build_folder_ico_bytes(rgb.0, rgb.1, rgb.2);
        std::fs::write(&ico_path, bytes).map_err(|e| e.to_string())?;
    }
    Ok(ico_path)
}

/// Apply folder icon/color via `desktop.ini` (`IconResource`) + shell notification.
pub fn set_folder_icon(folder: &Path, icon_path: &str, icon_index: i32) -> Result<(), String> {
    if !folder.is_dir() {
        return Err("Target is not a directory".into());
    }
    let ini_path = folder.join("desktop.ini");
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_NORMAL};
        if ini_path.exists() {
            let w_ini = to_wide(&ini_path.to_string_lossy());
            unsafe {
                SetFileAttributesW(w_ini.as_ptr(), FILE_ATTRIBUTE_NORMAL);
            }
        }
    }

    let content = format!(
        "[.ShellClassInfo]\r\nIconResource={icon_path},{icon_index}\r\nConfirmFileOp=0\r\n"
    );
    std::fs::write(&ini_path, content).map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN,
            FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM, INVALID_FILE_ATTRIBUTES,
        };
        use windows_sys::Win32::UI::Shell::{
            SHChangeNotify, SHCNE_ATTRIBUTES, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_PATHW,
        };
        let w_folder = to_wide(&folder.to_string_lossy());
        let w_ini = to_wide(&ini_path.to_string_lossy());
        unsafe {
            let cur = GetFileAttributesW(w_folder.as_ptr());
            let next = if cur == INVALID_FILE_ATTRIBUTES {
                FILE_ATTRIBUTE_READONLY
            } else {
                cur | FILE_ATTRIBUTE_READONLY
            };
            SetFileAttributesW(w_folder.as_ptr(), next);
            SetFileAttributesW(w_ini.as_ptr(), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
            SHChangeNotify(
                (SHCNE_UPDATEITEM | SHCNE_ATTRIBUTES) as i32,
                SHCNF_PATHW,
                w_folder.as_ptr() as *const _,
                std::ptr::null(),
            );
            SHChangeNotify(
                SHCNE_UPDATEDIR as i32,
                SHCNF_PATHW,
                w_folder.as_ptr() as *const _,
                std::ptr::null(),
            );
        }
    }
    Ok(())
}

pub fn reset_folder_icon(folder: &Path) -> Result<(), String> {
    if !folder.is_dir() {
        return Err("Target is not a directory".into());
    }
    let ini_path = folder.join("desktop.ini");
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM, INVALID_FILE_ATTRIBUTES,
        };
        use windows_sys::Win32::UI::Shell::{
            SHChangeNotify, SHCNE_ATTRIBUTES, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_PATHW,
        };
        if ini_path.exists() {
            let w_ini = to_wide(&ini_path.to_string_lossy());
            unsafe {
                SetFileAttributesW(w_ini.as_ptr(), FILE_ATTRIBUTE_NORMAL);
            }
            std::fs::remove_file(&ini_path).map_err(|e| e.to_string())?;
        }
        let w_folder = to_wide(&folder.to_string_lossy());
        unsafe {
            let cur = GetFileAttributesW(w_folder.as_ptr());
            if cur != INVALID_FILE_ATTRIBUTES {
                let next = cur & !(FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_SYSTEM);
                SetFileAttributesW(w_folder.as_ptr(), next);
            }
            SHChangeNotify(
                (SHCNE_UPDATEITEM | SHCNE_ATTRIBUTES) as i32,
                SHCNF_PATHW,
                w_folder.as_ptr() as *const _,
                std::ptr::null(),
            );
            SHChangeNotify(
                SHCNE_UPDATEDIR as i32,
                SHCNF_PATHW,
                w_folder.as_ptr() as *const _,
                std::ptr::null(),
            );
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        if ini_path.exists() {
            std::fs::remove_file(&ini_path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_icon_key_rules() {
        assert!(icon_key_for_entry(Path::new(r"C:\Users\Test"), true).starts_with("dir:"));
        assert_eq!(
            icon_key_for_entry(Path::new(r"C:\Docs\Report.PDF"), false),
            "ext:pdf"
        );
        assert_eq!(
            icon_key_for_entry(Path::new(r"C:\Docs\Makefile"), false),
            "file:"
        );
        assert!(icon_key_for_entry(Path::new(r"C:\Bin\App.exe"), false).starts_with("path:"));
    }

    #[test]
    fn test_folder_ico_header_valid() {
        let bytes = build_folder_ico_bytes(37, 99, 235);
        assert_eq!(&bytes[0..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(bytes[6], 32);
        assert_eq!(bytes[7], 32);
        assert_eq!(bytes.len(), 6 + 16 + 40 + 32 * 32 * 4 + 32 * 4);
    }
}
