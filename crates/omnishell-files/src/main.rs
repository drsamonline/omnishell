#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod icons;
mod overlays;
mod pane;
mod tree;

use icons::{IconCache, WM_APP_ICON_READY};
use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    dpi_scale, draw_icon_btn, empty_working_set, get_theme, init_win32_app, to_wide, IconKind,
};
use overlays::{
    apply_color_swatch, apply_icon_preset, ensure_xfind_selected_visible,
    overlay_search_edit_rect, paint_overlay, reset_folder_style, OverlayAction, OverlayHit,
    OverlayKind, OverlayState, OverlayWorkers, WM_APP_DISKMAP_READY, WM_APP_XFIND_READY,
    WM_APP_ZIP_DONE,
};
use pane::{
    compute_pane_rects, copy_paths_to_clipboard, delete_to_recycle_async, open_file_shell,
    paint_pane, pane_col_header_height, pane_header_height, pane_row_height, paste_clipboard_async,
    rename_edit_rect, take_last_file_op_status, PaneHit, PaneHitKind, PaneLayoutMode, PaneRect,
    PaneState, PaneWorker, WM_APP_PANE_LISTED, WM_APP_PANE_RELOAD,
};
use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tree::{
    enumerate_drives, enumerate_quick_access, paint_tree, FileTreeModel, TreeHit, TreeWorker,
    WM_APP_TREE_LOADED,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    LineTo, MoveToEx, RoundRect, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD,
    FW_NORMAL, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{EM_SETCUEBANNER, EM_SETSEL};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F2, VK_F5, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
    GetMessageW, GetParent, GetWindowTextW, LoadCursorW, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, TranslateMessage, CS_DBLCLKS, CW_USEDEFAULT, EN_CHANGE,
    ES_AUTOHSCROLL, GWLP_WNDPROC, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
    SW_SHOW, WM_APP, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_SIZE, WM_TIMER, WNDCLASSW, WNDPROC, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_TABSTOP,
    WS_VISIBLE,
};

const APP_CLASS: &str = "OmniShellFilesCls";
const IDC_ADDR_EDIT: usize = 3001;
const IDC_FILTER_EDIT: usize = 3002;
const IDC_OVERLAY_EDIT: usize = 3003;
const IDC_RENAME_EDIT: usize = 3004;
const TIMER_TRIM: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;
const WM_APP_INIT_OVERLAY: u32 = WM_APP + 108;

static ORIG_EDIT_PROC: AtomicUsize = AtomicUsize::new(0);
static SUPPRESS_EDIT_EVENTS: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    pub path: Option<PathBuf>,
    pub initial_overlay: OverlayKind,
}

pub fn parse_cli_args(args: &[String]) -> CliOptions {
    let mut opts = CliOptions {
        path: None,
        initial_overlay: OverlayKind::None,
    };
    let mut i = 1usize;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--xfind" => opts.initial_overlay = OverlayKind::XFind,
            "--diskmap" => opts.initial_overlay = OverlayKind::DiskMap,
            "--zip" => opts.initial_overlay = OverlayKind::Zip,
            "--color" => opts.initial_overlay = OverlayKind::FolderColor,
            "--path" => {
                if let Some(next) = args.get(i + 1) {
                    opts.path = Some(PathBuf::from(next));
                    i += 1;
                }
            }
            _ if !arg.starts_with('-') && opts.path.is_none() => {
                opts.path = Some(PathBuf::from(arg));
            }
            _ => {}
        }
        i += 1;
    }
    opts
}

fn attach_parent_console_if_cli(args: &[String]) {
    if args.len() > 1 {
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
    }
}

#[derive(Clone, Copy)]
enum ToolbarAction {
    Back,
    Forward,
    Up,
    Refresh,
    ToggleTree,
    Layout(PaneLayoutMode),
    Overlay(OverlayKind),
}

#[derive(Clone, Copy)]
struct ToolbarHit {
    rect: RECT,
    action: ToolbarAction,
}

struct RenameSession {
    pane_idx: usize,
    old_path: PathBuf,
}

struct ExplorerState {
    hwnd: HWND,
    cfg: OmniConfig,
    layout: PaneLayoutMode,
    active_pane: usize,
    panes: [PaneState; 4],
    tree: FileTreeModel,
    overlay: OverlayState,
    icons: IconCache,
    tree_worker: TreeWorker,
    pane_worker: PaneWorker,
    overlay_workers: OverlayWorkers,
    addr_edit: HWND,
    filter_edit: HWND,
    overlay_edit: HWND,
    rename_edit: HWND,
    edit_font: isize,
    edit_brush: (u32, isize),
    rename: Option<RenameSession>,
    status: String,
    hovered_pt: Option<POINT>,
    tracking_leave: bool,
    toolbar_hits: Vec<ToolbarHit>,
    tree_hits: Vec<TreeHit>,
    pane_hits: Vec<PaneHit>,
    overlay_hits: Vec<OverlayHit>,
    pane_rects: Vec<RECT>,
    tree_rect: RECT,
    initial_overlay: OverlayKind,
    initial_zip_file: Option<PathBuf>,
}

thread_local! {
    static STATE: RefCell<Option<ExplorerState>> = const { RefCell::new(None) };
}

fn default_start_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

fn pt_in_rect(rc: &RECT, pt: POINT) -> bool {
    pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom
}

unsafe fn read_edit_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

#[derive(Clone, Copy)]
enum FocusTarget {
    Main,
    Edit(HWND, bool),
}

struct EditPlacement {
    hwnd: HWND,
    rect: Option<RECT>,
    visible: bool,
}

#[derive(Default)]
struct UiEffects {
    placements: Vec<EditPlacement>,
    set_texts: Vec<(HWND, String)>,
    focus: Option<FocusTarget>,
    invalidate: bool,
    open_shell: Option<PathBuf>,
    set_font: Option<(isize, [HWND; 4])>,
}

unsafe fn set_edit_text_quiet(hwnd: HWND, text: &str) {
    if hwnd.is_null() {
        return;
    }
    SUPPRESS_EDIT_EVENTS.store(true, Ordering::SeqCst);
    let w = to_wide(text);
    SetWindowTextW(hwnd, w.as_ptr());
    SUPPRESS_EDIT_EVENTS.store(false, Ordering::SeqCst);
}

unsafe fn apply_effects(main_hwnd: HWND, eff: UiEffects) {
    if let Some((font, edits)) = eff.set_font {
        for ed in edits {
            if !ed.is_null() {
                SendMessageW(ed, 0x0030 /* WM_SETFONT */, font as WPARAM, 1);
            }
        }
    }
    for (ed, txt) in eff.set_texts {
        set_edit_text_quiet(ed, &txt);
    }
    for p in eff.placements {
        if p.hwnd.is_null() {
            continue;
        }
        if let Some(rc) = p.rect {
            MoveWindow(
                p.hwnd,
                rc.left,
                rc.top,
                (rc.right - rc.left).max(1),
                (rc.bottom - rc.top).max(1),
                1,
            );
        }
        ShowWindow(p.hwnd, if p.visible { SW_SHOW } else { SW_HIDE });
    }
    if let Some(target) = eff.focus {
        match target {
            FocusTarget::Main => {
                SetFocus(main_hwnd);
            }
            FocusTarget::Edit(ed, select_all) => {
                if !ed.is_null() {
                    SetFocus(ed);
                    if select_all {
                        SendMessageW(ed, EM_SETSEL, 0, -1);
                    }
                }
            }
        }
    }
    if let Some(path) = eff.open_shell {
        open_file_shell(&path);
    }
    if eff.invalidate {
        InvalidateRect(main_hwnd, ptr::null(), 0);
    }
}

fn queue_toolbar_sync(st: &ExplorerState, eff: &mut UiEffects) {
    let active_path = st.panes[st.active_pane].path.to_string_lossy().to_string();
    let active_filter = st.panes[st.active_pane].filter.clone();
    eff.set_texts.push((st.addr_edit, active_path));
    eff.set_texts.push((st.filter_edit, active_filter));
}

fn compute_layout(st: &mut ExplorerState, client: RECT, eff: &mut UiEffects) {
    let hwnd = st.hwnd;
    let s = |px: i32| dpi_scale(hwnd, px);
    let tb_h = s(44);
    let status_h = s(24);
    let pad = s(8);
    let btn_sz = s(28);
    let gap = s(5);

    let left_x = pad + 5 * (btn_sz + gap);
    let mode_w = s(24);
    let right_btns_w = 3 * mode_w + 2 * s(2) + s(8) + 4 * (btn_sz + gap);
    let avail_mid = (client.right - pad - right_btns_w - left_x).max(s(140));
    let filter_w = (avail_mid / 4).clamp(s(96), s(170));
    let addr_w = (avail_mid - filter_w - s(10)).max(s(90));
    let edit_h = s(26);
    let edit_y = (tb_h - edit_h) / 2;

    if !st.addr_edit.is_null() {
        eff.placements.push(EditPlacement {
            hwnd: st.addr_edit,
            rect: Some(RECT {
                left: left_x,
                top: edit_y,
                right: left_x + addr_w,
                bottom: edit_y + edit_h,
            }),
            visible: true,
        });
    }
    if !st.filter_edit.is_null() {
        let fl = left_x + addr_w + s(6);
        eff.placements.push(EditPlacement {
            hwnd: st.filter_edit,
            rect: Some(RECT {
                left: fl,
                top: edit_y,
                right: fl + filter_w,
                bottom: edit_y + edit_h,
            }),
            visible: true,
        });
    }

    let content_top = tb_h;
    let content_bottom = (client.bottom - status_h).max(content_top + s(80));
    let tree_w = if st.tree.visible {
        s(216).min((client.right / 3).max(s(140)))
    } else {
        0
    };
    st.tree_rect = RECT {
        left: 0,
        top: content_top,
        right: tree_w,
        bottom: content_bottom,
    };

    let pane_area = PaneRect {
        left: tree_w,
        top: content_top,
        right: client.right,
        bottom: content_bottom,
    };
    st.pane_rects = compute_pane_rects(pane_area, st.layout, s(4))
        .into_iter()
        .map(|r| RECT {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
        .collect();

    if !st.overlay_edit.is_null() {
        if st.overlay.kind == OverlayKind::XFind {
            if let Some(&pr) = st.pane_rects.get(st.active_pane) {
                let erc = overlay_search_edit_rect(hwnd, pr);
                eff.placements.push(EditPlacement {
                    hwnd: st.overlay_edit,
                    rect: Some(RECT {
                        left: erc.left,
                        top: erc.top,
                        right: erc.left + (erc.right - erc.left).max(s(80)),
                        bottom: erc.top + (erc.bottom - erc.top).max(s(22)),
                    }),
                    visible: true,
                });
            }
        } else {
            eff.placements.push(EditPlacement {
                hwnd: st.overlay_edit,
                rect: None,
                visible: false,
            });
        }
    }

    if !st.rename_edit.is_null() {
        if let Some(ref ren) = st.rename {
            if let Some(&pr) = st.pane_rects.get(ren.pane_idx) {
                let pane = &st.panes[ren.pane_idx];
                if let Some(rrc) = rename_edit_rect(hwnd, pr, pane, pane.cursor) {
                    eff.placements.push(EditPlacement {
                        hwnd: st.rename_edit,
                        rect: Some(RECT {
                            left: rrc.left,
                            top: rrc.top,
                            right: rrc.left + (rrc.right - rrc.left).max(s(80)),
                            bottom: rrc.top + (rrc.bottom - rrc.top).max(s(18)),
                        }),
                        visible: true,
                    });
                } else {
                    eff.placements.push(EditPlacement {
                        hwnd: st.rename_edit,
                        rect: None,
                        visible: false,
                    });
                }
            }
        } else {
            eff.placements.push(EditPlacement {
                hwnd: st.rename_edit,
                rect: None,
                visible: false,
            });
        }
    }
}

unsafe fn navigate_pane(
    st: &mut ExplorerState,
    pane_idx: usize,
    target: PathBuf,
    eff: &mut UiEffects,
) {
    let req = st.panes[pane_idx].navigate_to(target.clone());
    st.pane_worker.request(req, st.hwnd as isize);
    if pane_idx == st.active_pane {
        st.tree.select_by_path(&target);
        queue_toolbar_sync(st, eff);
    }
}

unsafe fn open_overlay(st: &mut ExplorerState, kind: OverlayKind, client: RECT, eff: &mut UiEffects) {
    if kind == OverlayKind::None || st.overlay.kind == kind {
        st.overlay.kind = OverlayKind::None;
        compute_layout(st, client, eff);
        eff.focus = Some(FocusTarget::Main);
        eff.invalidate = true;
        return;
    }

    st.rename = None;
    st.overlay.kind = kind;
    let active_idx = st.active_pane;
    let active_path = st.panes[active_idx].path.clone();
    let selected_paths = st.panes[active_idx].selected_paths();
    let cursor_ent = st.panes[active_idx].cursor_entry().cloned();

    match kind {
        OverlayKind::XFind => {
            st.overlay.xfind_root = active_path.clone();
            let q = st.overlay.xfind_query.clone();
            eff.set_texts.push((st.overlay_edit, q.clone()));
            if !q.trim().is_empty() {
                st.overlay_workers
                    .request_xfind(&mut st.overlay, active_path, q, st.hwnd as isize);
            } else {
                st.overlay.xfind_hits.clear();
                st.overlay.xfind_source = "Type name or text:phrase".into();
            }
        }
        OverlayKind::DiskMap => {
            st.overlay_workers
                .request_diskmap(&mut st.overlay, active_path, st.hwnd as isize);
        }
        OverlayKind::Zip => {
            st.overlay.zip_sources = selected_paths.clone();
            let zip_sel = st
                .initial_zip_file
                .take()
                .or_else(|| {
                    selected_paths
                        .iter()
                        .find(|p| {
                            p.extension()
                                .and_then(|e| e.to_str())
                                .map(|e| e.eq_ignore_ascii_case("zip"))
                                .unwrap_or(false)
                        })
                        .cloned()
                })
                .or_else(|| {
                    cursor_ent
                        .as_ref()
                        .filter(|e| !e.is_dir && e.name.to_ascii_lowercase().ends_with(".zip"))
                        .map(|e| e.path.clone())
                });

            if let Some(zp) = zip_sel {
                st.overlay_workers
                    .request_zip_list(&mut st.overlay, zp, st.hwnd as isize);
            } else {
                st.overlay.zip_archive = None;
                st.overlay.zip_entries.clear();
                if selected_paths.is_empty() {
                    st.overlay.zip_sources = vec![active_path.clone()];
                    st.overlay.zip_status =
                        format!("Ready to pack folder: {}", active_path.to_string_lossy());
                } else {
                    st.overlay.zip_status =
                        format!("Ready to pack {} selected item(s)", selected_paths.len());
                }
            }
        }
        OverlayKind::FolderColor => {
            let folder = cursor_ent
                .filter(|e| e.is_dir)
                .map(|e| e.path)
                .unwrap_or(active_path);
            st.overlay.color_folder = folder;
            st.overlay.color_status.clear();
        }
        OverlayKind::None => {}
    }

    compute_layout(st, client, eff);
    if kind == OverlayKind::XFind && !st.overlay_edit.is_null() {
        eff.focus = Some(FocusTarget::Edit(st.overlay_edit, true));
    }
    eff.invalidate = true;
}

unsafe fn activate_xfind_hit(
    st: &mut ExplorerState,
    idx: usize,
    client: RECT,
    eff: &mut UiEffects,
) {
    let Some(hit) = st.overlay.xfind_hits.get(idx).cloned() else {
        return;
    };
    let active = st.active_pane;
    let nav_dir = if hit.is_dir {
        hit.path.clone()
    } else {
        hit.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| st.panes[active].path.clone())
    };
    if !hit.is_dir {
        st.panes[active].pending_select_path = Some(hit.path.clone());
    }
    st.overlay.kind = OverlayKind::None;
    navigate_pane(st, active, nav_dir, eff);
    compute_layout(st, client, eff);
    eff.focus = Some(FocusTarget::Main);
    st.status = format!("Jumped to {}", hit.path.to_string_lossy());
    eff.invalidate = true;
}

unsafe fn start_rename(st: &mut ExplorerState, client: RECT, eff: &mut UiEffects) {
    let active = st.active_pane;
    let Some(ent) = st.panes[active].cursor_entry().cloned() else {
        return;
    };
    st.rename = Some(RenameSession {
        pane_idx: active,
        old_path: ent.path.clone(),
    });
    eff.set_texts.push((st.rename_edit, ent.name));
    compute_layout(st, client, eff);
    eff.focus = Some(FocusTarget::Edit(st.rename_edit, true));
    eff.invalidate = true;
}

unsafe fn commit_rename(st: &mut ExplorerState, raw_name: &str, eff: &mut UiEffects) {
    let Some(ren) = st.rename.take() else {
        return;
    };
    let new_name = raw_name.trim().to_string();
    eff.placements.push(EditPlacement {
        hwnd: st.rename_edit,
        rect: None,
        visible: false,
    });
    eff.focus = Some(FocusTarget::Main);

    if new_name.is_empty() || new_name.contains('\\') || new_name.contains('/') {
        st.status = "Rename cancelled (invalid name)".into();
        eff.invalidate = true;
        return;
    }
    if let Some(parent) = ren.old_path.parent() {
        let new_path = parent.join(&new_name);
        if new_path != ren.old_path {
            match std::fs::rename(&ren.old_path, &new_path) {
                Ok(_) => {
                    st.panes[ren.pane_idx].pending_select_path = Some(new_path);
                    let req = st.panes[ren.pane_idx].refresh_req();
                    st.pane_worker.request(req, st.hwnd as isize);
                    st.status = format!("Renamed to {new_name}");
                }
                Err(e) => {
                    st.status = format!("Rename failed: {e}");
                }
            }
        }
    }
    eff.invalidate = true;
}

fn cancel_rename(st: &mut ExplorerState, eff: &mut UiEffects) {
    if st.rename.take().is_some() {
        eff.placements.push(EditPlacement {
            hwnd: st.rename_edit,
            rect: None,
            visible: false,
        });
        eff.focus = Some(FocusTarget::Main);
        eff.invalidate = true;
    }
}

unsafe fn open_pane_cursor_item(st: &mut ExplorerState, pane_idx: usize, eff: &mut UiEffects) {
    let Some(ent) = st.panes[pane_idx].cursor_entry().cloned() else {
        return;
    };
    if ent.is_dir {
        navigate_pane(st, pane_idx, ent.path, eff);
    } else {
        eff.open_shell = Some(ent.path);
        st.status = format!("Opened {}", ent.name);
    }
    eff.invalidate = true;
}

unsafe fn ensure_cursor_visible(st: &mut ExplorerState, pane_idx: usize) {
    let Some(&pr) = st.pane_rects.get(pane_idx) else {
        return;
    };
    let list_top = pr.top + pane_header_height(st.hwnd) + pane_col_header_height(st.hwnd) + 1;
    let list_h = (pr.bottom - 1 - list_top).max(1);
    let row_h = pane_row_height(st.hwnd);
    let pane = &mut st.panes[pane_idx];
    let top_y = (pane.cursor as i32) * row_h;
    let bot_y = top_y + row_h;
    if top_y < pane.scroll_y {
        pane.scroll_y = top_y;
    } else if bot_y > pane.scroll_y + list_h {
        pane.scroll_y = (bot_y - list_h).max(0);
    }
}

fn switch_active_pane(st: &mut ExplorerState, idx: usize, client: RECT, eff: &mut UiEffects) {
    let count = st.layout.count();
    let clamped = idx.min(count.saturating_sub(1));
    if clamped != st.active_pane {
        st.active_pane = clamped;
        queue_toolbar_sync(st, eff);
        let p = st.panes[clamped].path.clone();
        st.tree.select_by_path(&p);
        if st.overlay.is_open() {
            compute_layout(st, client, eff);
        }
    }
}

unsafe fn paint_all(hwnd: HWND, hdc: windows_sys::Win32::Graphics::Gdi::HDC) {
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp as _);

    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        let pal = *get_theme(&st.cfg.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);

        let bg_br = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &rc, bg_br);
        DeleteObject(bg_br as _);

        let face = to_wide("Segoe UI");
        let f_btn = CreateFontW(
            -s(12), 0, 0, 0, FW_BOLD as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
        );
        let f_status = CreateFontW(
            -s(11), 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
        );

        // --- Toolbar ---
        let tb_h = s(44);
        let tb_rc = RECT { left: 0, top: 0, right: rc.right, bottom: tb_h };
        let tb_br = CreateSolidBrush(pal.panel);
        FillRect(mem_dc, &tb_rc, tb_br);
        DeleteObject(tb_br as _);

        let sep_pen = CreatePen(PS_SOLID, 1, pal.border);
        let osp = SelectObject(mem_dc, sep_pen as _);
        MoveToEx(mem_dc, 0, tb_h - 1, ptr::null_mut());
        LineTo(mem_dc, rc.right, tb_h - 1);
        SelectObject(mem_dc, osp);
        DeleteObject(sep_pen as _);

        st.toolbar_hits.clear();
        let pad = s(8);
        let btn_sz = s(28);
        let gap = s(5);
        let btn_y = (tb_h - btn_sz) / 2;

        let left_btns = [
            (IconKind::Back, ToolbarAction::Back, false),
            (IconKind::Forward, ToolbarAction::Forward, false),
            (IconKind::Up, ToolbarAction::Up, false),
            (IconKind::Refresh, ToolbarAction::Refresh, false),
            (IconKind::Tree, ToolbarAction::ToggleTree, st.tree.visible),
        ];
        for (idx, (kind, act, active)) in left_btns.into_iter().enumerate() {
            let l = pad + (idx as i32) * (btn_sz + gap);
            let brc = RECT {
                left: l,
                top: btn_y,
                right: l + btn_sz,
                bottom: btn_y + btn_sz,
            };
            let hov = st.hovered_pt.map(|pt| pt_in_rect(&brc, pt)).unwrap_or(false);
            draw_icon_btn(mem_dc, brc, kind, hov, active, &pal);
            st.toolbar_hits.push(ToolbarHit { rect: brc, action: act });
        }

        // Right toolbar group: [1][2][4] + [XFind][DiskMap][ZIP][Color]
        let mode_w = s(24);
        let right_btns_w = 3 * mode_w + 2 * s(2) + s(8) + 4 * (btn_sz + gap);
        let mut rx = (rc.right - pad - right_btns_w + gap).max(pad);

        SetBkMode(mem_dc, TRANSPARENT as i32);
        let old_f = SelectObject(mem_dc, f_btn as _);
        for mode in [PaneLayoutMode::One, PaneLayoutMode::Two, PaneLayoutMode::Four] {
            let brc = RECT {
                left: rx,
                top: btn_y,
                right: rx + mode_w,
                bottom: btn_y + btn_sz,
            };
            let active = st.layout == mode;
            let hov = st.hovered_pt.map(|pt| pt_in_rect(&brc, pt)).unwrap_or(false);
            let fill = if active {
                pal.accent
            } else if hov {
                pal.hover
            } else {
                pal.card
            };
            let border = if active || hov { pal.accent2 } else { pal.border };
            let br = CreateSolidBrush(fill);
            let pn = CreatePen(PS_SOLID, 1, border);
            let obr = SelectObject(mem_dc, br as _);
            let opn = SelectObject(mem_dc, pn as _);
            RoundRect(mem_dc, brc.left, brc.top, brc.right, brc.bottom, s(6), s(6));
            SelectObject(mem_dc, obr);
            SelectObject(mem_dc, opn);
            DeleteObject(br as _);
            DeleteObject(pn as _);

            SetTextColor(mem_dc, if active { 0x00FFFFFF } else { pal.text });
            let mut tr = brc;
            let lbl = to_wide(&format!("{}", mode.count()));
            DrawTextW(
                mem_dc,
                lbl.as_ptr(),
                (lbl.len() - 1) as i32,
                &mut tr,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            st.toolbar_hits.push(ToolbarHit {
                rect: brc,
                action: ToolbarAction::Layout(mode),
            });
            rx += mode_w + s(2);
        }

        rx += s(6);
        let ov_btns = [
            (IconKind::Search, OverlayKind::XFind),
            (IconKind::DiskMap, OverlayKind::DiskMap),
            (IconKind::Zip, OverlayKind::Zip),
            (IconKind::Color, OverlayKind::FolderColor),
        ];
        for (kind, okind) in ov_btns {
            let brc = RECT {
                left: rx,
                top: btn_y,
                right: rx + btn_sz,
                bottom: btn_y + btn_sz,
            };
            let active = st.overlay.kind == okind;
            let hov = st.hovered_pt.map(|pt| pt_in_rect(&brc, pt)).unwrap_or(false);
            draw_icon_btn(mem_dc, brc, kind, hov, active, &pal);
            st.toolbar_hits.push(ToolbarHit {
                rect: brc,
                action: ToolbarAction::Overlay(okind),
            });
            rx += btn_sz + gap;
        }

        // --- File Tree ---
        let st = &mut *st;
        st.tree_hits.clear();
        if st.tree.visible && st.tree_rect.right > st.tree_rect.left {
            paint_tree(
                hwnd,
                mem_dc,
                st.tree_rect,
                &mut st.tree,
                &mut st.icons,
                &pal,
                st.hovered_pt,
                &mut st.tree_hits,
            );
        }

        // --- 1/2/4 Panes ---
        st.pane_hits.clear();
        let pane_count = st.layout.count();
        for idx in 0..pane_count {
            if let Some(&pr) = st.pane_rects.get(idx) {
                paint_pane(
                    hwnd,
                    mem_dc,
                    pr,
                    &mut st.panes[idx],
                    idx == st.active_pane,
                    &mut st.icons,
                    &pal,
                    st.hovered_pt,
                    &mut st.pane_hits,
                );
            }
        }

        // --- Floating Overlay Card (anchored inside active pane) ---
        st.overlay_hits.clear();
        if st.overlay.is_open() {
            if let Some(&active_rc) = st.pane_rects.get(st.active_pane) {
                paint_overlay(
                    hwnd,
                    mem_dc,
                    active_rc,
                    pane_count >= 2,
                    &mut st.overlay,
                    &pal,
                    st.hovered_pt,
                    &mut st.overlay_hits,
                );
            }
        }

        // --- Bottom Status Bar ---
        let status_h = s(24);
        let st_rc = RECT {
            left: 0,
            top: (rc.bottom - status_h).max(tb_h),
            right: rc.right,
            bottom: rc.bottom,
        };
        let st_br = CreateSolidBrush(pal.panel);
        FillRect(mem_dc, &st_rc, st_br);
        DeleteObject(st_br as _);
        let st_pen = CreatePen(PS_SOLID, 1, pal.border);
        let osp2 = SelectObject(mem_dc, st_pen as _);
        MoveToEx(mem_dc, 0, st_rc.top, ptr::null_mut());
        LineTo(mem_dc, rc.right, st_rc.top);
        SelectObject(mem_dc, osp2);
        DeleteObject(st_pen as _);

        SelectObject(mem_dc, f_status as _);
        SetTextColor(mem_dc, pal.muted);
        let mut s_text_rc = RECT {
            left: s(10),
            top: st_rc.top,
            right: rc.right - s(10),
            bottom: st_rc.bottom,
        };
        let st_w = to_wide(&st.status);
        DrawTextW(
            mem_dc,
            st_w.as_ptr(),
            (st_w.len() - 1) as i32,
            &mut s_text_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        SelectObject(mem_dc, old_f);
        DeleteObject(f_btn as _);
        DeleteObject(f_status as _);
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp as _);
    DeleteDC(mem_dc);
}

unsafe extern "system" fn edit_sub_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN {
        let vk = wp as u16;
        let parent = GetParent(hwnd);
        let edit_txt = if vk == VK_RETURN {
            read_edit_text(hwnd)
        } else {
            String::new()
        };
        let mut client: RECT = zeroed();
        GetClientRect(parent, &mut client);

        let (handled, eff) = STATE.with(|cell| {
            let mut eff = UiEffects::default();
            let mut borrow = cell.borrow_mut();
            let Some(st) = borrow.as_mut() else {
                return (false, eff);
            };
            if hwnd == st.overlay_edit {
                match vk {
                    VK_ESCAPE => {
                        let _ = st.overlay.close_on_escape();
                        compute_layout(st, client, &mut eff);
                        eff.focus = Some(FocusTarget::Main);
                        eff.invalidate = true;
                        return (true, eff);
                    }
                    VK_DOWN => {
                        if !st.overlay.xfind_hits.is_empty() {
                            st.overlay.xfind_selected =
                                (st.overlay.xfind_selected + 1) % st.overlay.xfind_hits.len();
                            if let Some(&pr) = st.pane_rects.get(st.active_pane) {
                                ensure_xfind_selected_visible(parent, pr, &mut st.overlay);
                            }
                            eff.invalidate = true;
                        }
                        return (true, eff);
                    }
                    VK_UP => {
                        if !st.overlay.xfind_hits.is_empty() {
                            st.overlay.xfind_selected = if st.overlay.xfind_selected == 0 {
                                st.overlay.xfind_hits.len() - 1
                            } else {
                                st.overlay.xfind_selected - 1
                            };
                            if let Some(&pr) = st.pane_rects.get(st.active_pane) {
                                ensure_xfind_selected_visible(parent, pr, &mut st.overlay);
                            }
                            eff.invalidate = true;
                        }
                        return (true, eff);
                    }
                    VK_RETURN => {
                        if st.overlay.xfind_hits.is_empty() {
                            let root = st.panes[st.active_pane].path.clone();
                            st.overlay_workers.request_xfind(
                                &mut st.overlay,
                                root,
                                edit_txt,
                                parent as isize,
                            );
                            eff.invalidate = true;
                        } else {
                            activate_xfind_hit(st, st.overlay.xfind_selected, client, &mut eff);
                        }
                        return (true, eff);
                    }
                    _ => {}
                }
            } else if hwnd == st.rename_edit {
                match vk {
                    VK_ESCAPE => {
                        cancel_rename(st, &mut eff);
                        return (true, eff);
                    }
                    VK_RETURN => {
                        commit_rename(st, &edit_txt, &mut eff);
                        return (true, eff);
                    }
                    _ => {}
                }
            } else if hwnd == st.addr_edit {
                match vk {
                    VK_RETURN => {
                        let raw = edit_txt.trim().to_string();
                        if !raw.is_empty() {
                            let p = PathBuf::from(&raw);
                            if p.is_dir() {
                                let active = st.active_pane;
                                navigate_pane(st, active, p, &mut eff);
                                eff.focus = Some(FocusTarget::Main);
                                eff.invalidate = true;
                            } else if p.is_file() {
                                eff.open_shell = Some(p);
                            } else {
                                st.status = format!("Path not found: {raw}");
                                eff.invalidate = true;
                            }
                        }
                        return (true, eff);
                    }
                    VK_ESCAPE => {
                        queue_toolbar_sync(st, &mut eff);
                        eff.focus = Some(FocusTarget::Main);
                        return (true, eff);
                    }
                    _ => {}
                }
            } else if hwnd == st.filter_edit && vk == VK_ESCAPE {
                let active = st.active_pane;
                st.panes[active].set_filter("");
                eff.set_texts.push((st.filter_edit, String::new()));
                eff.focus = Some(FocusTarget::Main);
                eff.invalidate = true;
                return (true, eff);
            }
            (false, eff)
        });
        apply_effects(parent, eff);
        if handled {
            return 0;
        }
    }

    let orig: WNDPROC = std::mem::transmute(ORIG_EDIT_PROC.load(Ordering::Relaxed));
    CallWindowProcW(orig, hwnd, msg, wp, lp)
}

unsafe fn handle_click(hwnd: HWND, pt: POINT, dbl_click: bool) {
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);

    let eff = STATE.with(|cell| {
        let mut eff = UiEffects::default();
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return eff;
        };

        // 1. Toolbar buttons
        if let Some(hit) = st.toolbar_hits.iter().rfind(|h| pt_in_rect(&h.rect, pt)).copied() {
            let active = st.active_pane;
            match hit.action {
                ToolbarAction::Back => {
                    if let Some(req) = st.panes[active].go_back() {
                        st.pane_worker.request(req, hwnd as isize);
                        queue_toolbar_sync(st, &mut eff);
                    }
                }
                ToolbarAction::Forward => {
                    if let Some(req) = st.panes[active].go_forward() {
                        st.pane_worker.request(req, hwnd as isize);
                        queue_toolbar_sync(st, &mut eff);
                    }
                }
                ToolbarAction::Up => {
                    if let Some(req) = st.panes[active].go_up() {
                        st.pane_worker.request(req, hwnd as isize);
                        queue_toolbar_sync(st, &mut eff);
                    }
                }
                ToolbarAction::Refresh => {
                    let req = st.panes[active].refresh_req();
                    st.pane_worker.request(req, hwnd as isize);
                }
                ToolbarAction::ToggleTree => {
                    st.tree.visible = !st.tree.visible;
                    compute_layout(st, client, &mut eff);
                }
                ToolbarAction::Layout(mode) => {
                    st.layout = mode;
                    st.cfg.pane_count = mode.count() as u8;
                    let _ = st.cfg.save();
                    if st.active_pane >= mode.count() {
                        switch_active_pane(st, mode.count() - 1, client, &mut eff);
                    }
                    compute_layout(st, client, &mut eff);
                }
                ToolbarAction::Overlay(okind) => {
                    open_overlay(st, okind, client, &mut eff);
                    return eff;
                }
            }
            eff.invalidate = true;
            return eff;
        }

        // 2. Overlay hits (highest priority inside active pane)
        if st.overlay.is_open() {
            if let Some(oh) = st.overlay_hits.iter().rfind(|h| pt_in_rect(&h.rect, pt)).cloned() {
                match oh.action {
                    OverlayAction::Close => {
                        let _ = st.overlay.close_on_escape();
                        compute_layout(st, client, &mut eff);
                        eff.focus = Some(FocusTarget::Main);
                    }
                    OverlayAction::XFindSelect(idx) => {
                        activate_xfind_hit(st, idx, client, &mut eff);
                        return eff;
                    }
                    OverlayAction::DiskMapUp => {
                        if let Some(parent) = st.overlay.disk_root.parent().map(Path::to_path_buf) {
                            let active = st.active_pane;
                            navigate_pane(st, active, parent.clone(), &mut eff);
                            st.overlay_workers.request_diskmap(&mut st.overlay, parent, hwnd as isize);
                        }
                    }
                    OverlayAction::DiskMapClick(path, is_dir) => {
                        let active = st.active_pane;
                        if is_dir {
                            navigate_pane(st, active, path.clone(), &mut eff);
                            st.overlay_workers.request_diskmap(&mut st.overlay, path, hwnd as isize);
                        } else {
                            st.panes[active].select_by_path(&path);
                            st.overlay.kind = OverlayKind::None;
                            compute_layout(st, client, &mut eff);
                        }
                    }
                    OverlayAction::ZipPackSelected => {
                        let active = st.active_pane;
                        let mut sources = st.panes[active].selected_paths();
                        let packing_active_dir = sources.is_empty();
                        if packing_active_dir {
                            sources.push(st.panes[active].path.clone());
                        }
                        let base_name = sources[0]
                            .file_stem()
                            .or_else(|| sources[0].file_name())
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "archive".into());
                        let dst_dir = if packing_active_dir {
                            st.panes[active]
                                .path
                                .parent()
                                .unwrap_or(&st.panes[active].path)
                                .to_path_buf()
                        } else {
                            st.panes[active].path.clone()
                        };
                        let dst = dst_dir.join(format!("{base_name}.zip"));
                        st.overlay_workers.request_zip_pack(
                            &mut st.overlay,
                            sources,
                            dst,
                            active,
                            hwnd as isize,
                        );
                    }
                    OverlayAction::ZipBrowseSelected => {
                        if let Some(zp) = st.overlay.zip_archive.clone() {
                            st.overlay_workers.request_zip_list(&mut st.overlay, zp, hwnd as isize);
                        }
                    }
                    OverlayAction::ZipExtractActive => {
                        if let Some(zp) = st.overlay.zip_archive.clone() {
                            let active = st.active_pane;
                            let stem = zp
                                .file_stem()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| "extracted".into());
                            let dst = st.panes[active].path.join(stem);
                            st.overlay_workers.request_zip_extract(
                                &mut st.overlay,
                                zp,
                                dst,
                                active,
                                hwnd as isize,
                            );
                        }
                    }
                    OverlayAction::ZipExtractOpposite => {
                        if let Some(zp) = st.overlay.zip_archive.clone() {
                            let target_pane = if st.active_pane == 0 { 1 } else { 0 };
                            let stem = zp
                                .file_stem()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| "extracted".into());
                            let dst = st.panes[target_pane].path.join(stem);
                            st.overlay_workers.request_zip_extract(
                                &mut st.overlay,
                                zp,
                                dst,
                                target_pane,
                                hwnd as isize,
                            );
                        }
                    }
                    OverlayAction::ApplyColor(id, rgb_val) => {
                        let folder = st.overlay.color_folder.clone();
                        match apply_color_swatch(&folder, id, rgb_val) {
                            Ok(_) => {
                                st.icons.invalidate_folder(&folder);
                                st.overlay.color_status = format!("Applied {id} color (desktop.ini)");
                                st.status = format!("Updated folder color: {}", folder.display());
                                let active = st.active_pane;
                                let req = st.panes[active].refresh_req();
                                st.pane_worker.request(req, hwnd as isize);
                            }
                            Err(e) => {
                                st.overlay.color_status = format!("Error: {e}");
                            }
                        }
                    }
                    OverlayAction::ApplyPreset(dll, idx) => {
                        let folder = st.overlay.color_folder.clone();
                        match apply_icon_preset(&folder, dll, idx) {
                            Ok(_) => {
                                st.icons.invalidate_folder(&folder);
                                st.overlay.color_status = format!("Applied shell icon #{idx}");
                                st.status = format!("Updated folder icon: {}", folder.display());
                                let active = st.active_pane;
                                let req = st.panes[active].refresh_req();
                                st.pane_worker.request(req, hwnd as isize);
                            }
                            Err(e) => {
                                st.overlay.color_status = format!("Error: {e}");
                            }
                        }
                    }
                    OverlayAction::ResetFolderColor => {
                        let folder = st.overlay.color_folder.clone();
                        match reset_folder_style(&folder) {
                            Ok(_) => {
                                st.icons.invalidate_folder(&folder);
                                st.overlay.color_status = "Reset to default icon".into();
                                st.status = format!("Reset folder icon: {}", folder.display());
                                let active = st.active_pane;
                                let req = st.panes[active].refresh_req();
                                st.pane_worker.request(req, hwnd as isize);
                            }
                            Err(e) => {
                                st.overlay.color_status = format!("Error: {e}");
                            }
                        }
                    }
                }
                eff.invalidate = true;
                return eff;
            }
            if let Some(&arc) = st.pane_rects.get(st.active_pane) {
                let card = overlays::overlay_card_rect(hwnd, arc);
                if pt_in_rect(&card, pt) {
                    return eff;
                }
            }
        }

        // 3. Tree clicks
        if st.tree.visible && pt_in_rect(&st.tree_rect, pt) {
            if let Some(th) = st.tree_hits.iter().rfind(|h| pt_in_rect(&h.rect, pt)).copied() {
                if th.is_chevron || dbl_click {
                    if let Some(req) = st.tree.toggle_expand(th.node_id) {
                        st.tree_worker.request(req, hwnd as isize);
                    }
                }
                if !th.is_chevron {
                    st.tree.selected = Some(th.node_id);
                    let path = st.tree.nodes[th.node_id].path.clone();
                    let active = st.active_pane;
                    navigate_pane(st, active, path, &mut eff);
                    eff.focus = Some(FocusTarget::Main);
                }
                eff.invalidate = true;
            }
            return eff;
        }

        // 4. Pane clicks
        if let Some(ph) = st.pane_hits.iter().rfind(|h| pt_in_rect(&h.rect, pt)).copied() {
            switch_active_pane(st, ph.pane_idx, client, &mut eff);
            match ph.kind {
                PaneHitKind::Activate => {}
                PaneHitKind::SortCol(col) => {
                    st.panes[ph.pane_idx].toggle_sort(col);
                }
                PaneHitKind::Row(vis_idx) => {
                    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                    let shift = GetKeyState(VK_SHIFT as i32) < 0;
                    if shift {
                        st.panes[ph.pane_idx].select_range(vis_idx);
                    } else if ctrl {
                        st.panes[ph.pane_idx].toggle_select(vis_idx);
                    } else {
                        st.panes[ph.pane_idx].select_single(vis_idx);
                    }
                    if dbl_click {
                        open_pane_cursor_item(st, ph.pane_idx, &mut eff);
                    }
                }
            }
            if eff.focus.is_none() {
                eff.focus = Some(FocusTarget::Main);
            }
            eff.invalidate = true;
        }
        eff
    });
    apply_effects(hwnd, eff);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let eff = STATE.with(|cell| {
                let mut eff = UiEffects::default();
                if let Some(st) = cell.borrow_mut().as_mut() {
                    compute_layout(st, rc, &mut eff);
                    eff.invalidate = true;
                }
                eff
            });
            apply_effects(hwnd, eff);
            0
        }
        WM_DPICHANGED => {
            if lp != 0 {
                let suggested = *(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            let face = to_wide("Segoe UI");
            let new_font = CreateFontW(
                -dpi_scale(hwnd, 12),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                (DEFAULT_PITCH | FF_SWISS) as u32,
                face.as_ptr(),
            ) as isize;
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let (old_font, eff) = STATE.with(|cell| {
                let mut eff = UiEffects::default();
                let mut old_f = 0isize;
                if let Some(st) = cell.borrow_mut().as_mut() {
                    old_f = st.edit_font;
                    st.edit_font = new_font;
                    eff.set_font = Some((
                        new_font,
                        [st.addr_edit, st.filter_edit, st.overlay_edit, st.rename_edit],
                    ));
                    compute_layout(st, rc, &mut eff);
                    eff.invalidate = true;
                }
                (old_f, eff)
            });
            apply_effects(hwnd, eff);
            if old_font != 0 {
                DeleteObject(old_font as _);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_all(hwnd, hdc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as windows_sys::Win32::Graphics::Gdi::HDC;
            STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else {
                    return 0;
                };
                let pal = get_theme(&st.cfg.theme_id);
                SetTextColor(hdc, pal.text);
                SetBkColor(hdc, pal.card);
                if st.edit_brush.0 != pal.card || st.edit_brush.1 == 0 {
                    if st.edit_brush.1 != 0 {
                        DeleteObject(st.edit_brush.1 as _);
                    }
                    st.edit_brush = (pal.card, CreateSolidBrush(pal.card) as isize);
                }
                st.edit_brush.1
            })
        }
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as usize;
            let code = ((wp >> 16) & 0xFFFF) as u16;
            if code == EN_CHANGE as u16 && !SUPPRESS_EDIT_EVENTS.load(Ordering::SeqCst) {
                let txt = read_edit_text(lp as HWND);
                let eff = STATE.with(|cell| {
                    let mut eff = UiEffects::default();
                    let mut borrow = cell.borrow_mut();
                    let Some(st) = borrow.as_mut() else {
                        return eff;
                    };
                    if id == IDC_FILTER_EDIT {
                        let active = st.active_pane;
                        st.panes[active].set_filter(&txt);
                        eff.invalidate = true;
                    } else if id == IDC_OVERLAY_EDIT && st.overlay.kind == OverlayKind::XFind {
                        let root = st.panes[st.active_pane].path.clone();
                        st.overlay_workers
                            .request_xfind(&mut st.overlay, root, txt, hwnd as isize);
                        eff.invalidate = true;
                    }
                    eff
                });
                apply_effects(hwnd, eff);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT {
                x: (lp as i16) as i32,
                y: ((lp >> 16) as i16) as i32,
            };
            handle_click(hwnd, pt, false);
            0
        }
        WM_LBUTTONDBLCLK => {
            let pt = POINT {
                x: (lp as i16) as i32,
                y: ((lp >> 16) as i16) as i32,
            };
            handle_click(hwnd, pt, true);
            0
        }
        WM_MOUSEMOVE => {
            let pt = POINT {
                x: (lp as i16) as i32,
                y: ((lp >> 16) as i16) as i32,
            };
            let need_track = STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.hovered_pt = Some(pt);
                    if !st.tracking_leave {
                        st.tracking_leave = true;
                        return true;
                    }
                }
                false
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_MOUSELEAVE => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.tracking_leave = false;
                    st.hovered_pt = None;
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            let step = dpi_scale(hwnd, 48);
            let mut pt = POINT {
                x: (lp as i16) as i32,
                y: ((lp >> 16) as i16) as i32,
            };
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else {
                    return;
                };
                let scroll_by = if delta > 0 { -step } else { step };
                if st.overlay.is_open() {
                    if let Some(&arc) = st.pane_rects.get(st.active_pane) {
                        let card = overlays::overlay_card_rect(hwnd, arc);
                        if pt_in_rect(&card, pt) {
                            match st.overlay.kind {
                                OverlayKind::XFind => {
                                    st.overlay.xfind_scroll = (st.overlay.xfind_scroll + scroll_by)
                                        .clamp(0, st.overlay.xfind_max_scroll);
                                }
                                OverlayKind::DiskMap => {
                                    st.overlay.disk_scroll = (st.overlay.disk_scroll + scroll_by)
                                        .clamp(0, st.overlay.disk_max_scroll);
                                }
                                OverlayKind::Zip => {
                                    st.overlay.zip_scroll = (st.overlay.zip_scroll + scroll_by)
                                        .clamp(0, st.overlay.zip_max_scroll);
                                }
                                _ => {}
                            }
                            InvalidateRect(hwnd, ptr::null(), 0);
                            return;
                        }
                    }
                }
                if st.tree.visible && pt_in_rect(&st.tree_rect, pt) {
                    st.tree.scroll_y = (st.tree.scroll_y + scroll_by).clamp(0, st.tree.max_scroll);
                    InvalidateRect(hwnd, ptr::null(), 0);
                    return;
                }
                for (idx, &pr) in st.pane_rects.iter().enumerate() {
                    if pt_in_rect(&pr, pt) {
                        st.panes[idx].scroll_y =
                            (st.panes[idx].scroll_y + scroll_by).clamp(0, st.panes[idx].max_scroll);
                        InvalidateRect(hwnd, ptr::null(), 0);
                        return;
                    }
                }
            });
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            let alt = GetKeyState(VK_MENU as i32) < 0;
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);

            let eff = STATE.with(|cell| {
                let mut eff = UiEffects::default();
                let mut borrow = cell.borrow_mut();
                let Some(st) = borrow.as_mut() else {
                    return eff;
                };
                let active = st.active_pane;

                if vk == VK_ESCAPE {
                    if st.rename.is_some() {
                        cancel_rename(st, &mut eff);
                        return eff;
                    }
                    if st.overlay.close_on_escape() {
                        compute_layout(st, client, &mut eff);
                        eff.focus = Some(FocusTarget::Main);
                        eff.invalidate = true;
                    }
                    return eff;
                }

                if alt && vk == VK_LEFT {
                    if let Some(req) = st.panes[active].go_back() {
                        st.pane_worker.request(req, hwnd as isize);
                        queue_toolbar_sync(st, &mut eff);
                    }
                    eff.invalidate = true;
                    return eff;
                }
                if alt && vk == VK_RIGHT {
                    if let Some(req) = st.panes[active].go_forward() {
                        st.pane_worker.request(req, hwnd as isize);
                        queue_toolbar_sync(st, &mut eff);
                    }
                    eff.invalidate = true;
                    return eff;
                }
                if (alt && vk == VK_UP) || vk == VK_BACK {
                    if let Some(req) = st.panes[active].go_up() {
                        st.pane_worker.request(req, hwnd as isize);
                        queue_toolbar_sync(st, &mut eff);
                    }
                    eff.invalidate = true;
                    return eff;
                }

                if ctrl && (vk == b'L' as u16) {
                    eff.focus = Some(FocusTarget::Edit(st.addr_edit, true));
                    return eff;
                }
                if ctrl && (vk == b'F' as u16) {
                    if shift {
                        open_overlay(st, OverlayKind::XFind, client, &mut eff);
                    } else {
                        eff.focus = Some(FocusTarget::Edit(st.filter_edit, true));
                    }
                    return eff;
                }
                if ctrl && (vk == b'C' as u16 || vk == b'X' as u16) {
                    let paths = st.panes[active].selected_paths();
                    let is_cut = vk == b'X' as u16;
                    if copy_paths_to_clipboard(&paths, is_cut) {
                        st.status = format!(
                            "{} {} item(s) to clipboard",
                            if is_cut { "Cut" } else { "Copied" },
                            paths.len()
                        );
                        eff.invalidate = true;
                    }
                    return eff;
                }
                if ctrl && (vk == b'V' as u16) {
                    let dest = st.panes[active].path.clone();
                    if paste_clipboard_async(dest, active, hwnd as isize) {
                        st.status = "Pasting clipboard items...".into();
                        eff.invalidate = true;
                    }
                    return eff;
                }

                match vk {
                    VK_F5 => {
                        let req = st.panes[active].refresh_req();
                        st.pane_worker.request(req, hwnd as isize);
                    }
                    VK_F2 => {
                        start_rename(st, client, &mut eff);
                        return eff;
                    }
                    VK_DELETE => {
                        let paths = st.panes[active].selected_paths();
                        if !paths.is_empty() {
                            st.status = format!("Moving {} item(s) to Recycle Bin...", paths.len());
                            delete_to_recycle_async(paths, active, hwnd as isize);
                        }
                    }
                    VK_RETURN => {
                        if st.overlay.kind == OverlayKind::XFind {
                            activate_xfind_hit(st, st.overlay.xfind_selected, client, &mut eff);
                            return eff;
                        }
                        open_pane_cursor_item(st, active, &mut eff);
                        return eff;
                    }
                    VK_TAB => {
                        if st.layout.count() > 1 {
                            let next = (active + 1) % st.layout.count();
                            switch_active_pane(st, next, client, &mut eff);
                        }
                    }
                    VK_UP => {
                        st.panes[active].move_cursor(-1, shift);
                        ensure_cursor_visible(st, active);
                    }
                    VK_DOWN => {
                        st.panes[active].move_cursor(1, shift);
                        ensure_cursor_visible(st, active);
                    }
                    VK_PRIOR => {
                        st.panes[active].move_cursor(-12, shift);
                        ensure_cursor_visible(st, active);
                    }
                    VK_NEXT => {
                        st.panes[active].move_cursor(12, shift);
                        ensure_cursor_visible(st, active);
                    }
                    VK_HOME => {
                        st.panes[active].move_cursor(isize::MIN / 2, shift);
                        ensure_cursor_visible(st, active);
                    }
                    VK_END => {
                        st.panes[active].move_cursor(isize::MAX / 2, shift);
                        ensure_cursor_visible(st, active);
                    }
                    _ => return eff,
                }
                eff.invalidate = true;
                eff
            });
            apply_effects(hwnd, eff);
            0
        }
        WM_APP_ICON_READY => {
            let changed = STATE.with(|c| {
                c.borrow_mut()
                    .as_mut()
                    .map(|st| st.icons.drain_ready())
                    .unwrap_or(false)
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_TREE_LOADED => {
            let changed = STATE.with(|c| {
                c.borrow_mut()
                    .as_mut()
                    .map(|st| st.tree_worker.drain_into(&mut st.tree))
                    .unwrap_or(false)
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_PANE_LISTED => {
            let changed = STATE.with(|c| {
                c.borrow_mut()
                    .as_mut()
                    .map(|st| {
                        let updated = st.pane_worker.drain_into(&mut st.panes);
                        !updated.is_empty()
                    })
                    .unwrap_or(false)
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_PANE_RELOAD => {
            let idx = (wp as usize).min(3);
            let op_msg = take_last_file_op_status();
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    if let Some(msg) = op_msg {
                        st.status = msg;
                    }
                    let req = st.panes[idx].refresh_req();
                    st.pane_worker.request(req, hwnd as isize);
                }
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_APP_XFIND_READY => {
            let changed = STATE.with(|c| {
                c.borrow_mut()
                    .as_mut()
                    .map(|st| st.overlay_workers.drain_xfind(&mut st.overlay))
                    .unwrap_or(false)
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_DISKMAP_READY => {
            let changed = STATE.with(|c| {
                c.borrow_mut()
                    .as_mut()
                    .map(|st| st.overlay_workers.drain_diskmap(&mut st.overlay))
                    .unwrap_or(false)
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_ZIP_DONE => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    let (changed, reload_pane) = st.overlay_workers.drain_zip(&mut st.overlay);
                    if let Some(pidx) = reload_pane {
                        if pidx < 4 {
                            let req = st.panes[pidx].refresh_req();
                            st.pane_worker.request(req, hwnd as isize);
                        }
                    }
                    if changed {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
            });
            0
        }
        WM_APP_INIT_OVERLAY => {
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            let eff = STATE.with(|c| {
                let mut eff = UiEffects::default();
                if let Some(st) = c.borrow_mut().as_mut() {
                    let kind = st.initial_overlay;
                    st.initial_overlay = OverlayKind::None;
                    if kind != OverlayKind::None {
                        open_overlay(st, kind, client, &mut eff);
                    }
                }
                eff
            });
            apply_effects(hwnd, eff);
            0
        }
        WM_TIMER => {
            if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_CREATE => 0,
        WM_DESTROY => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().take() {
                    if st.edit_font != 0 {
                        DeleteObject(st.edit_font as _);
                    }
                    if st.edit_brush.1 != 0 {
                        DeleteObject(st.edit_brush.1 as _);
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    attach_parent_console_if_cli(&args);

    if is_test_mode() {
        return;
    }

    let cli = parse_cli_args(&args);
    init_win32_app();

    let cfg = OmniConfig::load();
    let default_dir = default_start_dir();

    let mut initial_zip_file = None;
    let start_dir = if let Some(ref p) = cli.path {
        if p.is_file() {
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("zip"))
                .unwrap_or(false)
            {
                initial_zip_file = Some(p.clone());
            }
            p.parent().map(Path::to_path_buf).unwrap_or_else(|| default_dir.clone())
        } else if p.is_dir() {
            p.clone()
        } else {
            default_dir.clone()
        }
    } else {
        default_dir.clone()
    };

    let mut tree = FileTreeModel::new();
    tree.init_with_roots(enumerate_quick_access(), enumerate_drives());
    tree.select_by_path(&start_dir);

    let layout = PaneLayoutMode::from_u8(cfg.pane_count);
    let mut panes = [
        PaneState::new(0, start_dir.clone()),
        PaneState::new(1, default_dir.clone()),
        PaneState::new(2, default_dir.clone()),
        PaneState::new(3, default_dir),
    ];
    if let Some(ref f) = cli.path {
        if f.is_file() {
            panes[0].pending_select_path = Some(f.clone());
        }
    }

    unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let cls_w = to_wide(APP_CLASS);
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls_w.as_ptr(),
        };
        RegisterClassW(&wc);

        let title_w = to_wide("OmniShell Explorer");
        let w = dpi_scale(ptr::null_mut(), 1120);
        let h = dpi_scale(ptr::null_mut(), 680);
        let hwnd = CreateWindowExW(
            0,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            w,
            h,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }

        let edit_cls = to_wide("EDIT");
        let empty_w = to_wide("");
        let make_edit = |id: usize, visible: bool| -> HWND {
            let mut style = WS_CHILD | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32;
            if visible {
                style |= WS_VISIBLE;
            }
            CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                empty_w.as_ptr(),
                style,
                0,
                0,
                100,
                24,
                hwnd,
                id as _,
                hinst,
                ptr::null(),
            )
        };

        let addr_edit = make_edit(IDC_ADDR_EDIT, true);
        let filter_edit = make_edit(IDC_FILTER_EDIT, true);
        let overlay_edit = make_edit(IDC_OVERLAY_EDIT, false);
        let rename_edit = make_edit(IDC_RENAME_EDIT, false);

        let face = to_wide("Segoe UI");
        let edit_font = CreateFontW(
            -dpi_scale(hwnd, 12),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_SWISS) as u32,
            face.as_ptr(),
        ) as isize;

        for ed in [addr_edit, filter_edit, overlay_edit, rename_edit] {
            if !ed.is_null() {
                SendMessageW(ed, 0x0030 /* WM_SETFONT */, edit_font as WPARAM, 1);
                let prev = SetWindowLongPtrW(
                    ed,
                    GWLP_WNDPROC,
                    edit_sub_proc as *const () as usize as isize,
                );
                if ORIG_EDIT_PROC.load(Ordering::Relaxed) == 0 {
                    ORIG_EDIT_PROC.store(prev as usize, Ordering::Relaxed);
                }
            }
        }
        if !filter_edit.is_null() {
            let cue = to_wide("Filter...");
            SendMessageW(filter_edit, EM_SETCUEBANNER, 1, cue.as_ptr() as LPARAM);
        }
        if !overlay_edit.is_null() {
            let cue = to_wide("Search files or text:phrase...");
            SendMessageW(overlay_edit, EM_SETCUEBANNER, 1, cue.as_ptr() as LPARAM);
        }

        let tree_worker = TreeWorker::new();
        let pane_worker = PaneWorker::new();
        let overlay_workers = OverlayWorkers::new();

        // Trigger initial background listings for visible panes
        for idx in 0..layout.count() {
            let req = panes[idx].refresh_req();
            pane_worker.request(req, hwnd as isize);
        }

        let mut st = ExplorerState {
            hwnd,
            cfg,
            layout,
            active_pane: 0,
            panes,
            tree,
            overlay: OverlayState::new(),
            icons: IconCache::new(),
            tree_worker,
            pane_worker,
            overlay_workers,
            addr_edit,
            filter_edit,
            overlay_edit,
            rename_edit,
            edit_font,
            edit_brush: (0, 0),
            rename: None,
            status: "OmniShell Explorer Ready · F2 Rename · Del Recycle · Ctrl+C/X/V · Esc Close Overlay".into(),
            hovered_pt: None,
            tracking_leave: false,
            toolbar_hits: Vec::new(),
            tree_hits: Vec::new(),
            pane_hits: Vec::new(),
            overlay_hits: Vec::new(),
            pane_rects: Vec::new(),
            tree_rect: zeroed(),
            initial_overlay: cli.initial_overlay,
            initial_zip_file,
        };
        let mut eff = UiEffects::default();
        queue_toolbar_sync(&st, &mut eff);

        let mut rc: RECT = zeroed();
        GetClientRect(hwnd, &mut rc);
        compute_layout(&mut st, rc, &mut eff);

        STATE.with(|c| {
            *c.borrow_mut() = Some(st);
        });
        apply_effects(hwnd, eff);

        if cli.initial_overlay != OverlayKind::None {
            PostMessageW(hwnd, WM_APP_INIT_OVERLAY, 0, 0);
        }

        SetTimer(hwnd, TIMER_TRIM, 15_000, None);
        empty_working_set();

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_arg_parsing() {
        let opts = parse_cli_args(&[
            "omnishell-files.exe".into(),
            "--xfind".into(),
            "--path".into(),
            r"C:\Projects".into(),
        ]);
        assert_eq!(opts.initial_overlay, OverlayKind::XFind);
        assert_eq!(opts.path, Some(PathBuf::from(r"C:\Projects")));

        let pos = parse_cli_args(&[
            "omnishell-files.exe".into(),
            "--diskmap".into(),
            r"D:\Data".into(),
        ]);
        assert_eq!(pos.initial_overlay, OverlayKind::DiskMap);
        assert_eq!(pos.path, Some(PathBuf::from(r"D:\Data")));

        let zip_opts = parse_cli_args(&["omnishell-files.exe".into(), "--zip".into()]);
        assert_eq!(zip_opts.initial_overlay, OverlayKind::Zip);
        assert_eq!(zip_opts.path, None);

        let col_opts = parse_cli_args(&["omnishell-files.exe".into(), "--color".into()]);
        assert_eq!(col_opts.initial_overlay, OverlayKind::FolderColor);
    }
}
