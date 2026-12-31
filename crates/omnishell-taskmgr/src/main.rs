#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod drives;
mod perf;
mod procs;
mod startup;

use drives::{enumerate_drives, format_gb, launch_files_at, usage_fraction, DriveCard};
use omnishell_core::config::OmniConfig;
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{
    clamp_to_monitor, dpi_scale, empty_working_set, get_theme, init_win32_app, to_wide,
    ThemePalette,
};
use perf::{PerfSampler, PerfSnapshot, MAX_SAMPLES};
use procs::{
    kill_process, open_file_location, set_efficiency_mode, short_ram_mb, sort_processes,
    suspend_or_resume_process, trim_working_set, ProcEntry, ProcSampler, ProcSortCol,
};
use startup::{
    add_hkcu_run_item, delete_startup_item, extract_exe_from_command, list_startup_items,
    set_startup_enabled, StartupItem,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    LineTo, MoveToEx, Polygon, Rectangle, RoundRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    FF_SWISS, FW_BOLD, FW_NORMAL, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::EM_SETCUEBANNER;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DELETE, VK_DOWN, VK_END, VK_HOME,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetClientRect, GetCursorPos, GetMessageW, GetWindowTextW, LoadCursorW, MessageBoxW,
    MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetTimer, SetWindowTextW, ShowWindow, TrackPopupMenu, TranslateMessage, CS_DBLCLKS,
    EN_CHANGE, ES_AUTOHSCROLL, IDC_ARROW, MB_ICONERROR, MB_ICONWARNING, MB_OK,
    MB_YESNO, MF_SEPARATOR, MF_STRING, MSG, SW_HIDE, SW_SHOW, TPM_LEFTALIGN, TPM_TOPALIGN, WM_APP,
    WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP,
    WM_SIZE, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const APP_CLASS: &str = "OmniShellTaskMgrCls";
const WM_APP_WORKER: u32 = WM_APP + 201;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_POLL: usize = 1;
const TIMER_TRIM: usize = 2;

const IDC_SEARCH_EDIT: usize = 4001;
const IDC_ADD_NAME_EDIT: usize = 4002;
const IDC_ADD_CMD_EDIT: usize = 4003;

const IDM_PROC_KILL: usize = 5001;
const IDM_PROC_TRIM: usize = 5002;
const IDM_PROC_ECO: usize = 5003;
const IDM_PROC_SUSPEND: usize = 5004;
const IDM_PROC_RESUME: usize = 5005;
const IDM_PROC_LOC: usize = 5006;

const IDM_START_TOGGLE: usize = 5101;
const IDM_START_LOC: usize = 5102;
const IDM_START_DEL: usize = 5103;

static SUPPRESS_EDIT: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Processes,
    Drives,
    Startup,
    Performance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitId {
    Tab(Tab),
    Action(ActionId),
    ColHeader(ProcSortCol),
    ProcRow(usize),
    DriveOpen(usize),
    DriveDiskMap(usize),
    StartupRow(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionId {
    Refresh,
    KillProc,
    TrimProc,
    EcoProc,
    SuspendProc,
    ResumeProc,
    OpenProcLoc,
    ToggleStartup,
    DeleteStartup,
    OpenStartupLoc,
    ToggleAddPanel,
    SaveAddStartup,
    CancelAddStartup,
    TogglePausePerf,
}

#[derive(Clone)]
struct HitRect {
    rect: RECT,
    id: HitId,
}

enum WorkerCmd {
    SampleFast,
    RefreshDrives,
    RefreshStartup,
    Quit,
}

enum WorkerMsg {
    Fast {
        procs: Vec<ProcEntry>,
        perf: PerfSnapshot,
    },
    Drives(Vec<DriveCard>),
    Startup(Vec<StartupItem>),
}

struct TaskMgrState {
    theme_id: String,
    active_tab: Tab,
    search_edit: HWND,
    add_name_edit: HWND,
    add_cmd_edit: HWND,
    edit_font: HFONT,
    edit_bg_brush: isize,
    show_add_startup: bool,

    // Data
    all_procs: Vec<ProcEntry>,
    filtered_procs: Vec<usize>,
    proc_filter: String,
    proc_sort_col: ProcSortCol,
    proc_sort_asc: bool,
    proc_scroll: usize,
    selected_pid: Option<u32>,

    drives: Vec<DriveCard>,
    drives_scroll: i32,

    all_startup: Vec<StartupItem>,
    filtered_startup: Vec<usize>,
    startup_scroll: usize,
    selected_startup: Option<(String, startup::StartupScope)>,

    perf: PerfSnapshot,
    perf_paused: bool,

    status: String,
    hits: Vec<HitRect>,
    hovered: Option<HitId>,
    tracking_leave: bool,
    content_rect: RECT,
    row_h: i32,

    worker_tx: Sender<WorkerCmd>,
    worker_rx: Receiver<WorkerMsg>,
}

thread_local! {
    static STATE: RefCell<Option<TaskMgrState>> = const { RefCell::new(None) };
}

fn attach_console_if_cli() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() {
    attach_console_if_cli();
    init_win32_app();
    let cfg = OmniConfig::load();
    if is_test_mode() {
        let _ = cfg.theme_id.as_str();
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = to_wide(APP_CLASS);
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let w = dpi_scale(std::ptr::null_mut(), 980);
        let h = dpi_scale(std::ptr::null_mut(), 660);
        let rc = clamp_to_monitor(RECT {
            left: 120,
            top: 80,
            right: 120 + w,
            bottom: 80 + h,
        });

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            to_wide("OmniShell Task Manager").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn spawn_worker(hwnd: HWND) -> (Sender<WorkerCmd>, Receiver<WorkerMsg>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCmd>();
    let (msg_tx, msg_rx) = mpsc::channel::<WorkerMsg>();
    let hwnd_raw = hwnd as usize;

    std::thread::spawn(move || {
        let mut proc_sampler = ProcSampler::new();
        let mut perf_sampler = PerfSampler::new();

        // Initial eager load of all tabs on background thread
        let _ = msg_tx.send(WorkerMsg::Fast {
            procs: proc_sampler.sample(),
            perf: perf_sampler.sample(),
        });
        unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };

        let _ = msg_tx.send(WorkerMsg::Drives(enumerate_drives()));
        unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };

        let _ = msg_tx.send(WorkerMsg::Startup(list_startup_items()));
        unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };

        while let Ok(cmd) = cmd_rx.recv() {
            // Coalesce bursty SampleFast commands
            let mut do_fast = matches!(cmd, WorkerCmd::SampleFast);
            let mut do_drives = matches!(cmd, WorkerCmd::RefreshDrives);
            let mut do_startup = matches!(cmd, WorkerCmd::RefreshStartup);
            if matches!(cmd, WorkerCmd::Quit) {
                break;
            }
            while let Ok(next) = cmd_rx.try_recv() {
                match next {
                    WorkerCmd::SampleFast => do_fast = true,
                    WorkerCmd::RefreshDrives => do_drives = true,
                    WorkerCmd::RefreshStartup => do_startup = true,
                    WorkerCmd::Quit => return,
                }
            }
            if do_fast {
                let procs = proc_sampler.sample();
                let perf = perf_sampler.sample();
                let _ = msg_tx.send(WorkerMsg::Fast { procs, perf });
                unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };
            }
            if do_drives {
                let _ = msg_tx.send(WorkerMsg::Drives(enumerate_drives()));
                unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };
            }
            if do_startup {
                let _ = msg_tx.send(WorkerMsg::Startup(list_startup_items()));
                unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_WORKER, 0, 0) };
            }
        }
    });

    (cmd_tx, msg_rx)
}

impl TaskMgrState {
    fn rebuild_filtered_procs(&mut self) {
        sort_processes(
            &mut self.all_procs,
            self.proc_sort_col,
            self.proc_sort_asc,
        );
        let q = self.proc_filter.trim().to_ascii_lowercase();
        self.filtered_procs.clear();
        for (idx, p) in self.all_procs.iter().enumerate() {
            if q.is_empty()
                || p.name.to_ascii_lowercase().contains(&q)
                || p.publisher.to_ascii_lowercase().contains(&q)
                || p.path.to_ascii_lowercase().contains(&q)
                || p.pid.to_string().contains(&q)
            {
                self.filtered_procs.push(idx);
            }
        }
        let max_scroll = self.filtered_procs.len().saturating_sub(1);
        if self.proc_scroll > max_scroll {
            self.proc_scroll = max_scroll;
        }
    }

    fn rebuild_filtered_startup(&mut self) {
        let q = self.proc_filter.trim().to_ascii_lowercase();
        self.filtered_startup.clear();
        for (idx, it) in self.all_startup.iter().enumerate() {
            if q.is_empty()
                || it.name.to_ascii_lowercase().contains(&q)
                || it.command.to_ascii_lowercase().contains(&q)
                || it.scope.label().to_ascii_lowercase().contains(&q)
            {
                self.filtered_startup.push(idx);
            }
        }
        let max_scroll = self.filtered_startup.len().saturating_sub(1);
        if self.startup_scroll > max_scroll {
            self.startup_scroll = max_scroll;
        }
    }

    fn selected_proc(&self) -> Option<&ProcEntry> {
        let pid = self.selected_pid?;
        self.all_procs.iter().find(|p| p.pid == pid)
    }

    fn selected_startup_item(&self) -> Option<&StartupItem> {
        let (ref name, scope) = self.selected_startup.as_ref()?;
        self.all_startup
            .iter()
            .find(|s| s.scope == *scope && s.name == *name)
    }
}

fn layout_child_edits(hwnd: HWND) {
    let mut rc: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut rc) };
    let s = |px: i32| dpi_scale(hwnd, px);

    let mut search_pos: Option<(HWND, i32, i32, i32, i32, bool)> = None;
    let mut add_pos: Option<(HWND, HWND, i32, i32, i32, i32, bool)> = None;

    STATE.with(|cell| {
        if let Some(st) = cell.borrow().as_ref() {
            let show_search = matches!(st.active_tab, Tab::Processes | Tab::Startup);
            let y = s(56);
            let h = s(26);
            let x = s(12);
            let w = s(230).min((rc.right - rc.left) / 3).max(s(120));
            search_pos = Some((st.search_edit, x, y, w, h, show_search));

            let show_add = st.active_tab == Tab::Startup && st.show_add_startup;
            let ay = s(92);
            let nw = s(160);
            let cw = ((rc.right - rc.left) - s(12) * 2 - nw - s(180)).max(s(140));
            add_pos = Some((
                st.add_name_edit,
                st.add_cmd_edit,
                s(12),
                ay,
                nw,
                cw,
                show_add,
            ));
        }
    });

    unsafe {
        if let Some((h, x, y, w, height, vis)) = search_pos {
            ShowWindow(h, if vis { SW_SHOW } else { SW_HIDE });
            if vis {
                MoveWindow(h, x, y, w, height, 1);
            }
        }
        if let Some((hn, hc, x, y, nw, cw, vis)) = add_pos {
            let h = s(26);
            ShowWindow(hn, if vis { SW_SHOW } else { SW_HIDE });
            ShowWindow(hc, if vis { SW_SHOW } else { SW_HIDE });
            if vis {
                MoveWindow(hn, x, y, nw, h, 1);
                MoveWindow(hc, x + nw + s(8), y, cw, h, 1);
            }
        }
    }
}

fn read_edit_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

unsafe fn make_font(hwnd: HWND, pt: i32, bold: bool) -> HFONT {
    let face = to_wide("Segoe UI");
    CreateFontW(
        -dpi_scale(hwnd, pt),
        0,
        0,
        0,
        if bold { FW_BOLD } else { FW_NORMAL } as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32,
        face.as_ptr(),
    )
}

unsafe fn draw_pill_btn(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    rect: RECT,
    label: &str,
    active: bool,
    hovered: bool,
    danger: bool,
    pal: &ThemePalette,
    font: HFONT,
) {
    let r = dpi_scale(hwnd, 7);
    let fill = if active {
        pal.accent
    } else if danger && hovered {
        pal.danger
    } else if hovered {
        pal.hover
    } else {
        pal.card
    };
    let border = if active {
        pal.accent2
    } else if danger {
        pal.danger
    } else if hovered {
        pal.accent2
    } else {
        pal.border
    };
    let br = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, r, r);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);

    let of = SelectObject(hdc, font as _);
    let old_bk = SetBkMode(hdc, TRANSPARENT as i32);
    let fg = if active || (danger && hovered) {
        omnishell_ui::rgb(255, 255, 255)
    } else {
        pal.text
    };
    SetTextColor(hdc, fg);
    let mut tr = rect;
    let w = to_wide(label);
    DrawTextW(
        hdc,
        w.as_ptr(),
        (w.len() - 1) as i32,
        &mut tr,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SetBkMode(hdc, old_bk);
    SelectObject(hdc, of);
}

unsafe fn paint_window(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_bmp_dc(mem_dc), mem_bmp as _);

    STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(st) = borrow.as_mut() else {
            return;
        };
        st.hits.clear();
        let pal = get_theme(&st.theme_id);
        let s = |px: i32| dpi_scale(hwnd, px);

        let bg_br = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &rc, bg_br);
        DeleteObject(bg_br as _);

        let font_title = make_font(hwnd, 16, true);
        let font_bold = make_font(hwnd, 12, true);
        let font_reg = make_font(hwnd, 12, false);
        let font_sm = make_font(hwnd, 11, false);
        let old_bk = SetBkMode(mem_dc, TRANSPARENT as i32);

        // Header panel
        let header_h = s(48);
        let header_rc = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: header_h,
        };
        let panel_br = CreateSolidBrush(pal.panel);
        FillRect(mem_dc, &header_rc, panel_br);

        let of = SelectObject(mem_dc, font_title as _);
        SetTextColor(mem_dc, pal.text);
        let mut title_rc = RECT {
            left: s(14),
            top: s(4),
            right: s(320),
            bottom: s(28),
        };
        let title_w = to_wide("OmniShell Task Manager");
        DrawTextW(
            mem_dc,
            title_w.as_ptr(),
            (title_w.len() - 1) as i32,
            &mut title_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.muted);
        let mut sub_rc = RECT {
            left: s(14),
            top: s(27),
            right: s(380),
            bottom: header_h - s(2),
        };
        let sub_w = to_wide("Processes, Drive Cards, Startup Control & Live Performance");
        DrawTextW(
            mem_dc,
            sub_w.as_ptr(),
            (sub_w.len() - 1) as i32,
            &mut sub_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        // Tab pills right-aligned
        let tabs = [
            (Tab::Processes, "Processes"),
            (Tab::Drives, "Drives"),
            (Tab::Startup, "Startup"),
            (Tab::Performance, "Performance"),
        ];
        let mut tx = w - s(12);
        let tab_h = s(30);
        let tab_y = (header_h - tab_h) / 2;
        for &(tab, label) in tabs.iter().rev() {
            let tw = s(96);
            let r = RECT {
                left: tx - tw,
                top: tab_y,
                right: tx,
                bottom: tab_y + tab_h,
            };
            let id = HitId::Tab(tab);
            draw_pill_btn(
                mem_dc,
                hwnd,
                r,
                label,
                st.active_tab == tab,
                st.hovered == Some(id),
                false,
                pal,
                font_bold,
            );
            st.hits.push(HitRect { rect: r, id });
            tx -= tw + s(8);
        }

        // Action bar
        let bar_top = header_h;
        let bar_h = s(40);
        let bar_rc = RECT {
            left: 0,
            top: bar_top,
            right: w,
            bottom: bar_top + bar_h,
        };
        let bar_br = CreateSolidBrush(pal.bg);
        FillRect(mem_dc, &bar_rc, bar_br);
        DeleteObject(bar_br as _);

        let mut bx = if matches!(st.active_tab, Tab::Processes | Tab::Startup) {
            s(12) + s(230).min(w / 3).max(s(120)) + s(10)
        } else {
            s(12)
        };
        let by = bar_top + s(7);
        let bh = s(26);

        let mut push_btn = |x: &mut i32, label: &str, bw: i32, action: ActionId, danger: bool| {
            let r = RECT {
                left: *x,
                top: by,
                right: *x + bw,
                bottom: by + bh,
            };
            let id = HitId::Action(action);
            draw_pill_btn(
                mem_dc,
                hwnd,
                r,
                label,
                false,
                st.hovered == Some(id),
                danger,
                pal,
                font_sm,
            );
            st.hits.push(HitRect { rect: r, id });
            *x += bw + s(6);
        };

        match st.active_tab {
            Tab::Processes => {
                push_btn(&mut bx, "End Task", s(74), ActionId::KillProc, true);
                push_btn(&mut bx, "Trim RAM", s(74), ActionId::TrimProc, false);
                push_btn(&mut bx, "Eco Mode", s(74), ActionId::EcoProc, false);
                push_btn(&mut bx, "Suspend", s(68), ActionId::SuspendProc, false);
                push_btn(&mut bx, "Resume", s(68), ActionId::ResumeProc, false);
                push_btn(&mut bx, "Location", s(70), ActionId::OpenProcLoc, false);
                push_btn(&mut bx, "Refresh", s(66), ActionId::Refresh, false);
            }
            Tab::Drives => {
                SelectObject(mem_dc, font_bold as _);
                SetTextColor(mem_dc, pal.text);
                let mut info_rc = RECT {
                    left: bx,
                    top: by,
                    right: w - s(130),
                    bottom: by + bh,
                };
                let msg = to_wide(&format!(
                    "{} mounted storage volumes (NVMe / SSD / HDD / USB / Network)",
                    st.drives.len()
                ));
                DrawTextW(
                    mem_dc,
                    msg.as_ptr(),
                    (msg.len() - 1) as i32,
                    &mut info_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                bx = w - s(106);
                push_btn(&mut bx, "Refresh", s(94), ActionId::Refresh, false);
            }
            Tab::Startup => {
                push_btn(&mut bx, "Enable/Disable", s(102), ActionId::ToggleStartup, false);
                push_btn(&mut bx, "Delete", s(64), ActionId::DeleteStartup, true);
                push_btn(&mut bx, "Location", s(72), ActionId::OpenStartupLoc, false);
                push_btn(
                    &mut bx,
                    if st.show_add_startup { "Close Add" } else { "+ Add New" },
                    s(82),
                    ActionId::ToggleAddPanel,
                    false,
                );
                push_btn(&mut bx, "Refresh", s(68), ActionId::Refresh, false);
            }
            Tab::Performance => {
                push_btn(
                    &mut bx,
                    if st.perf_paused { "Resume Live" } else { "Pause Live" },
                    s(92),
                    ActionId::TogglePausePerf,
                    false,
                );
                SelectObject(mem_dc, font_sm as _);
                SetTextColor(mem_dc, pal.muted);
                let mut info_rc = RECT {
                    left: bx + s(8),
                    top: by,
                    right: w - s(12),
                    bottom: by + bh,
                };
                let msg = to_wide(&format!(
                    "CPU {:.1}%   |   RAM {:.1} / {:.1} GB   |   Disk {:.1} MB/s   |   Net {:.0} KB/s",
                    st.perf.cpu_pct,
                    st.perf.ram_used_gb,
                    st.perf.ram_total_gb,
                    st.perf.disk_mb_s,
                    st.perf.net_kbps
                ));
                DrawTextW(
                    mem_dc,
                    msg.as_ptr(),
                    (msg.len() - 1) as i32,
                    &mut info_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
        }

        // Optional Add Startup bar buttons
        let mut content_top = bar_top + bar_h + s(2);
        if st.active_tab == Tab::Startup && st.show_add_startup {
            let nw = s(160);
            let cw = (w - s(12) * 2 - nw - s(180)).max(s(140));
            let ay = s(92);
            let save_r = RECT {
                left: s(12) + nw + s(8) + cw + s(8),
                top: ay,
                right: s(12) + nw + s(8) + cw + s(8) + s(76),
                bottom: ay + s(26),
            };
            let cancel_r = RECT {
                left: save_r.right + s(6),
                top: ay,
                right: save_r.right + s(6) + s(68),
                bottom: ay + s(26),
            };
            let sid = HitId::Action(ActionId::SaveAddStartup);
            let cid = HitId::Action(ActionId::CancelAddStartup);
            draw_pill_btn(mem_dc, hwnd, save_r, "Add HKCU", true, st.hovered == Some(sid), false, pal, font_sm);
            draw_pill_btn(mem_dc, hwnd, cancel_r, "Cancel", false, st.hovered == Some(cid), false, pal, font_sm);
            st.hits.push(HitRect { rect: save_r, id: sid });
            st.hits.push(HitRect { rect: cancel_r, id: cid });
            content_top = ay + s(34);
        }

        let status_h = s(26);
        let content_rc = RECT {
            left: s(10),
            top: content_top,
            right: w - s(10),
            bottom: h - status_h - s(4),
        };
        st.content_rect = content_rc;
        st.row_h = s(26);

        match st.active_tab {
            Tab::Processes => paint_procs_table(
                mem_dc,
                hwnd,
                st,
                content_rc,
                pal,
                font_bold,
                font_reg,
                font_sm,
            ),
            Tab::Drives => paint_drives_grid(
                mem_dc,
                hwnd,
                st,
                content_rc,
                pal,
                font_bold,
                font_reg,
                font_sm,
            ),
            Tab::Startup => paint_startup_table(
                mem_dc,
                hwnd,
                st,
                content_rc,
                pal,
                font_bold,
                font_reg,
                font_sm,
            ),
            Tab::Performance => paint_perf_cards(
                mem_dc,
                hwnd,
                st,
                content_rc,
                pal,
                font_title,
                font_bold,
                font_sm,
            ),
        }

        // Status bar
        let st_rc = RECT {
            left: 0,
            top: h - status_h,
            right: w,
            bottom: h,
        };
        FillRect(mem_dc, &st_rc, panel_br);
        DeleteObject(panel_br as _);

        let bpen = CreatePen(PS_SOLID, 1, pal.border);
        let op = SelectObject(mem_dc, bpen as _);
        MoveToEx(mem_dc, 0, st_rc.top, std::ptr::null_mut());
        LineTo(mem_dc, w, st_rc.top);
        SelectObject(mem_dc, op);
        DeleteObject(bpen as _);

        SelectObject(mem_dc, font_sm as _);
        SetTextColor(mem_dc, pal.muted);
        let mut st_txt_rc = RECT {
            left: s(12),
            top: st_rc.top,
            right: w - s(12),
            bottom: st_rc.bottom,
        };
        let st_line = format!(
            "{}   |   Procs: {}   |   CPU: {:.1}%   |   RAM: {:.1}/{:.1} GB",
            st.status,
            st.all_procs.len(),
            st.perf.cpu_pct,
            st.perf.ram_used_gb,
            st.perf.ram_total_gb
        );
        let st_w = to_wide(&st_line);
        DrawTextW(
            mem_dc,
            st_w.as_ptr(),
            (st_w.len() - 1) as i32,
            &mut st_txt_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        SelectObject(mem_dc, of);
        SetBkMode(mem_dc, old_bk);
        DeleteObject(font_title as _);
        DeleteObject(font_bold as _);
        DeleteObject(font_reg as _);
        DeleteObject(font_sm as _);
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp as _);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &mut ps);
}

#[inline(always)]
fn mem_bmp_dc(dc: windows_sys::Win32::Graphics::Gdi::HDC) -> windows_sys::Win32::Graphics::Gdi::HDC {
    dc
}

unsafe fn paint_procs_table(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    st: &mut TaskMgrState,
    rc: RECT,
    pal: &ThemePalette,
    font_bold: HFONT,
    font_reg: HFONT,
    font_sm: HFONT,
) {
    let s = |px: i32| dpi_scale(hwnd, px);
    let card_br = CreateSolidBrush(pal.card);
    let border_pen = CreatePen(PS_SOLID, 1, pal.border);
    let ob = SelectObject(hdc, card_br as _);
    let op = SelectObject(hdc, border_pen as _);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, s(8), s(8));
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(card_br as _);
    DeleteObject(border_pen as _);

    let cw = (rc.right - rc.left - s(12)).max(200);
    let hdr_h = s(28);
    let hdr_rc = RECT {
        left: rc.left + 1,
        top: rc.top + 1,
        right: rc.right - 1,
        bottom: rc.top + hdr_h,
    };
    let panel_br = CreateSolidBrush(pal.panel);
    FillRect(hdc, &hdr_rc, panel_br);
    DeleteObject(panel_br as _);

    let w_name = (cw * 22 / 100).max(s(130));
    let w_pub = (cw * 32 / 100).max(s(140));
    let w_pid = s(68);
    let w_cpu = s(68);
    let w_ram = s(96);
    let w_prio = s(96);
    let w_eco = (cw - w_name - w_pub - w_pid - w_cpu - w_ram - w_prio).max(s(60));

    let cols = [
        ("Name", w_name, Some(ProcSortCol::Name), false),
        ("Publisher / Path", w_pub, None, false),
        ("PID", w_pid, Some(ProcSortCol::Pid), true),
        ("CPU%", w_cpu, Some(ProcSortCol::Cpu), true),
        ("RAM MB", w_ram, Some(ProcSortCol::Ram), true),
        ("Priority", w_prio, Some(ProcSortCol::Priority), false),
        ("Efficiency", w_eco, None, false),
    ];

    let mut cx = rc.left + s(8);
    SelectObject(hdc, font_bold as _);
    for (title, col_w, sort_col, right_align) in cols {
        let col_rc = RECT {
            left: cx,
            top: hdr_rc.top,
            right: cx + col_w - s(6),
            bottom: hdr_rc.bottom,
        };
        let label = if let Some(sc) = sort_col {
            st.hits.push(HitRect {
                rect: col_rc,
                id: HitId::ColHeader(sc),
            });
            if st.proc_sort_col == sc {
                format!("{title} {}", if st.proc_sort_asc { "▲" } else { "▼" })
            } else {
                title.to_string()
            }
        } else {
            title.to_string()
        };
        SetTextColor(hdc, pal.accent2);
        let mut tr = col_rc;
        let tw = to_wide(&label);
        let align = if right_align { DT_RIGHT } else { DT_LEFT };
        DrawTextW(
            hdc,
            tw.as_ptr(),
            (tw.len() - 1) as i32,
            &mut tr,
            align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        cx += col_w;
    }

    let list_top = rc.top + hdr_h;
    let row_h = st.row_h.max(18);
    let visible_rows = ((rc.bottom - list_top - s(4)) / row_h).max(1) as usize;
    let total = st.filtered_procs.len();
    let start = st.proc_scroll.min(total);
    let end = (start + visible_rows).min(total);

    for (vis_idx, &proc_idx) in st.filtered_procs[start..end].iter().enumerate() {
        let p = &st.all_procs[proc_idx];
        let y0 = list_top + (vis_idx as i32) * row_h;
        let row_rc = RECT {
            left: rc.left + 2,
            top: y0,
            right: rc.right - s(10),
            bottom: y0 + row_h,
        };
        let selected = st.selected_pid == Some(p.pid);
        let row_id = HitId::ProcRow(proc_idx);
        let hovered = st.hovered == Some(row_id);

        if selected {
            let br = CreateSolidBrush(pal.accent);
            FillRect(hdc, &row_rc, br);
            DeleteObject(br as _);
        } else if hovered {
            let br = CreateSolidBrush(pal.hover);
            FillRect(hdc, &row_rc, br);
            DeleteObject(br as _);
        } else if vis_idx % 2 == 1 {
            let br = CreateSolidBrush(pal.panel);
            FillRect(hdc, &row_rc, br);
            DeleteObject(br as _);
        }

        st.hits.push(HitRect {
            rect: row_rc,
            id: row_id,
        });

        let fg = if selected {
            omnishell_ui::rgb(255, 255, 255)
        } else {
            pal.text
        };
        let fg_muted = if selected {
            omnishell_ui::rgb(235, 240, 255)
        } else {
            pal.muted
        };

        let mut x = rc.left + s(8);
        let pub_or_path = if p.publisher.is_empty() {
            &p.path
        } else {
            &p.publisher
        };
        let pid_s = p.pid.to_string();
        let cpu_s = format!("{:.1}%", p.cpu_pct);
        let ram_s = short_ram_mb(p.ram_bytes);
        let prio_s = p.priority.label();
        let eco_s = if p.efficiency_mode { "Eco" } else { "-" };

        let cells = [
            (p.name.as_str(), w_name, false, true, fg),
            (pub_or_path.as_str(), w_pub, false, false, fg_muted),
            (pid_s.as_str(), w_pid, true, false, fg_muted),
            (
                cpu_s.as_str(),
                w_cpu,
                true,
                p.cpu_pct >= 10.0,
                if !selected && p.cpu_pct >= 25.0 {
                    pal.danger
                } else {
                    fg
                },
            ),
            (ram_s.as_str(), w_ram, true, false, fg),
            (prio_s, w_prio, false, false, fg_muted),
            (
                eco_s,
                w_eco,
                false,
                p.efficiency_mode,
                if !selected && p.efficiency_mode {
                    pal.ok
                } else {
                    fg_muted
                },
            ),
        ];

        for (txt, col_w, right_align, bold, color) in cells {
            SelectObject(hdc, if bold { font_bold } else { font_reg } as _);
            SetTextColor(hdc, color);
            let mut cr = RECT {
                left: x,
                top: y0,
                right: x + col_w - s(6),
                bottom: y0 + row_h,
            };
            let wtxt = to_wide(txt);
            let align = if right_align { DT_RIGHT } else { DT_LEFT };
            DrawTextW(
                hdc,
                wtxt.as_ptr(),
                (wtxt.len() - 1) as i32,
                &mut cr,
                align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            x += col_w;
        }
    }

    draw_scrollbar(hdc, hwnd, rc.right - s(8), list_top, rc.bottom - s(4), total, visible_rows, start, pal);
    let _ = font_sm;
}

unsafe fn paint_drives_grid(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    st: &mut TaskMgrState,
    rc: RECT,
    pal: &ThemePalette,
    font_bold: HFONT,
    font_reg: HFONT,
    font_sm: HFONT,
) {
    let s = |px: i32| dpi_scale(hwnd, px);
    let avail_w = (rc.right - rc.left).max(200);
    let cols = if avail_w >= s(860) { 3 } else { 2 };
    let gap = s(10);
    let card_w = (avail_w - gap * (cols - 1)) / cols;
    let card_h = s(146);

    let total_rows = (st.drives.len() as i32 + cols - 1) / cols;
    let total_h = total_rows * (card_h + gap);
    let view_h = (rc.bottom - rc.top).max(1);
    let max_scroll = (total_h - view_h).max(0);
    st.drives_scroll = st.drives_scroll.clamp(0, max_scroll);

    for (idx, drv) in st.drives.iter().enumerate() {
        let col = (idx as i32) % cols;
        let row = (idx as i32) / cols;
        let x0 = rc.left + col * (card_w + gap);
        let y0 = rc.top + row * (card_h + gap) - st.drives_scroll;
        let card_rc = RECT {
            left: x0,
            top: y0,
            right: x0 + card_w,
            bottom: y0 + card_h,
        };
        if card_rc.bottom < rc.top || card_rc.top > rc.bottom {
            continue;
        }

        let br = CreateSolidBrush(pal.card);
        let pen = CreatePen(PS_SOLID, 1, pal.border);
        let ob = SelectObject(hdc, br as _);
        let op = SelectObject(hdc, pen as _);
        RoundRect(hdc, card_rc.left, card_rc.top, card_rc.right, card_rc.bottom, s(10), s(10));
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        DeleteObject(br as _);
        DeleteObject(pen as _);

        let pad = s(12);
        // Header: Letter + Label
        SelectObject(hdc, font_bold as _);
        SetTextColor(hdc, pal.text);
        let title = format!("{}  {}", drv.letter, drv.label);
        let mut tr = RECT {
            left: card_rc.left + pad,
            top: card_rc.top + s(10),
            right: card_rc.right - s(130),
            bottom: card_rc.top + s(32),
        };
        let tw = to_wide(&title);
        DrawTextW(
            hdc,
            tw.as_ptr(),
            (tw.len() - 1) as i32,
            &mut tr,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        // Badges: Media/Bus + Filesystem
        let badge_txt = format!("{}  •  {}", drv.media_bus, drv.filesystem);
        SelectObject(hdc, font_sm as _);
        SetTextColor(hdc, pal.accent2);
        let mut br_rc = RECT {
            left: card_rc.right - s(132),
            top: card_rc.top + s(10),
            right: card_rc.right - pad,
            bottom: card_rc.top + s(32),
        };
        let bw = to_wide(&badge_txt);
        DrawTextW(
            hdc,
            bw.as_ptr(),
            (bw.len() - 1) as i32,
            &mut br_rc,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        // Usage text
        let frac = usage_fraction(drv.used_bytes, drv.total_bytes);
        let usage_txt = if drv.ready {
            format!(
                "{} used  /  {} free  /  {} total ({:.0}%)",
                format_gb(drv.used_bytes),
                format_gb(drv.free_bytes),
                format_gb(drv.total_bytes),
                frac * 100.0
            )
        } else {
            "Unformatted / Media Not Ready".to_string()
        };
        SelectObject(hdc, font_reg as _);
        SetTextColor(hdc, pal.muted);
        let mut ur = RECT {
            left: card_rc.left + pad,
            top: card_rc.top + s(38),
            right: card_rc.right - pad,
            bottom: card_rc.top + s(58),
        };
        let uw = to_wide(&usage_txt);
        DrawTextW(
            hdc,
            uw.as_ptr(),
            (uw.len() - 1) as i32,
            &mut ur,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        // Usage bar
        let bar_rc = RECT {
            left: card_rc.left + pad,
            top: card_rc.top + s(66),
            right: card_rc.right - pad,
            bottom: card_rc.top + s(80),
        };
        let track_br = CreateSolidBrush(pal.panel);
        let track_pen = CreatePen(PS_SOLID, 1, pal.border);
        let ob1 = SelectObject(hdc, track_br as _);
        let op1 = SelectObject(hdc, track_pen as _);
        RoundRect(hdc, bar_rc.left, bar_rc.top, bar_rc.right, bar_rc.bottom, s(6), s(6));
        SelectObject(hdc, ob1);
        SelectObject(hdc, op1);
        DeleteObject(track_br as _);
        DeleteObject(track_pen as _);

        if drv.ready && frac > 0.0 {
            let fill_w = (((bar_rc.right - bar_rc.left - 2) as f32) * frac) as i32;
            if fill_w > 2 {
                let bar_color = if frac >= 0.9 {
                    pal.danger
                } else if frac >= 0.75 {
                    pal.accent2
                } else {
                    pal.accent
                };
                let fill_br = CreateSolidBrush(bar_color);
                let fill_pen = CreatePen(PS_SOLID, 1, bar_color);
                let ob2 = SelectObject(hdc, fill_br as _);
                let op2 = SelectObject(hdc, fill_pen as _);
                RoundRect(
                    hdc,
                    bar_rc.left + 1,
                    bar_rc.top + 1,
                    (bar_rc.left + 1 + fill_w).min(bar_rc.right - 1),
                    bar_rc.bottom - 1,
                    s(5),
                    s(5),
                );
                SelectObject(hdc, ob2);
                SelectObject(hdc, op2);
                DeleteObject(fill_br as _);
                DeleteObject(fill_pen as _);
            }
        }

        // Open & Disk Map buttons
        let btn_y = card_rc.bottom - s(38);
        let btn_h = s(26);
        let open_r = RECT {
            left: card_rc.left + pad,
            top: btn_y,
            right: card_rc.left + pad + s(86),
            bottom: btn_y + btn_h,
        };
        let dm_r = RECT {
            left: open_r.right + s(8),
            top: btn_y,
            right: open_r.right + s(8) + s(96),
            bottom: btn_y + btn_h,
        };
        let oid = HitId::DriveOpen(idx);
        let did = HitId::DriveDiskMap(idx);
        draw_pill_btn(hdc, hwnd, open_r, "Open", false, st.hovered == Some(oid), false, pal, font_sm);
        draw_pill_btn(hdc, hwnd, dm_r, "Disk Map", false, st.hovered == Some(did), false, pal, font_sm);
        st.hits.push(HitRect { rect: open_r, id: oid });
        st.hits.push(HitRect { rect: dm_r, id: did });
    }
}

unsafe fn paint_startup_table(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    st: &mut TaskMgrState,
    rc: RECT,
    pal: &ThemePalette,
    font_bold: HFONT,
    font_reg: HFONT,
    font_sm: HFONT,
) {
    let s = |px: i32| dpi_scale(hwnd, px);
    let card_br = CreateSolidBrush(pal.card);
    let border_pen = CreatePen(PS_SOLID, 1, pal.border);
    let ob = SelectObject(hdc, card_br as _);
    let op = SelectObject(hdc, border_pen as _);
    RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, s(8), s(8));
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(card_br as _);
    DeleteObject(border_pen as _);

    let cw = (rc.right - rc.left - s(12)).max(200);
    let hdr_h = s(28);
    let hdr_rc = RECT {
        left: rc.left + 1,
        top: rc.top + 1,
        right: rc.right - 1,
        bottom: rc.top + hdr_h,
    };
    let panel_br = CreateSolidBrush(pal.panel);
    FillRect(hdc, &hdr_rc, panel_br);
    DeleteObject(panel_br as _);

    let w_name = (cw * 22 / 100).max(s(120));
    let w_src = (cw * 20 / 100).max(s(120));
    let w_status = s(92);
    let w_cmd = (cw - w_name - w_src - w_status).max(s(140));

    let cols = [
        ("Name", w_name),
        ("Source", w_src),
        ("Status", w_status),
        ("Command", w_cmd),
    ];
    let mut cx = rc.left + s(8);
    SelectObject(hdc, font_bold as _);
    SetTextColor(hdc, pal.accent2);
    for (label, col_w) in cols {
        let mut tr = RECT {
            left: cx,
            top: hdr_rc.top,
            right: cx + col_w - s(6),
            bottom: hdr_rc.bottom,
        };
        let tw = to_wide(label);
        DrawTextW(
            hdc,
            tw.as_ptr(),
            (tw.len() - 1) as i32,
            &mut tr,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        cx += col_w;
    }

    let list_top = rc.top + hdr_h;
    let row_h = st.row_h.max(18);
    let visible_rows = ((rc.bottom - list_top - s(4)) / row_h).max(1) as usize;
    let total = st.filtered_startup.len();
    let start = st.startup_scroll.min(total);
    let end = (start + visible_rows).min(total);

    for (vis_idx, &item_idx) in st.filtered_startup[start..end].iter().enumerate() {
        let it = &st.all_startup[item_idx];
        let y0 = list_top + (vis_idx as i32) * row_h;
        let row_rc = RECT {
            left: rc.left + 2,
            top: y0,
            right: rc.right - s(10),
            bottom: y0 + row_h,
        };
        let selected = st
            .selected_startup
            .as_ref()
            .is_some_and(|(n, sc)| *sc == it.scope && n == &it.name);
        let row_id = HitId::StartupRow(item_idx);
        let hovered = st.hovered == Some(row_id);

        if selected {
            let br = CreateSolidBrush(pal.accent);
            FillRect(hdc, &row_rc, br);
            DeleteObject(br as _);
        } else if hovered {
            let br = CreateSolidBrush(pal.hover);
            FillRect(hdc, &row_rc, br);
            DeleteObject(br as _);
        } else if vis_idx % 2 == 1 {
            let br = CreateSolidBrush(pal.panel);
            FillRect(hdc, &row_rc, br);
            DeleteObject(br as _);
        }
        st.hits.push(HitRect {
            rect: row_rc,
            id: row_id,
        });

        let fg = if selected {
            omnishell_ui::rgb(255, 255, 255)
        } else {
            pal.text
        };
        let fg_muted = if selected {
            omnishell_ui::rgb(235, 240, 255)
        } else {
            pal.muted
        };
        let status_col = if selected {
            fg
        } else if it.enabled {
            pal.ok
        } else {
            pal.danger
        };

        let mut x = rc.left + s(8);
        let cells = [
            (it.name.as_str(), w_name, true, fg),
            (it.scope.label(), w_src, false, fg_muted),
            (if it.enabled { "Enabled" } else { "Disabled" }, w_status, true, status_col),
            (it.command.as_str(), w_cmd, false, fg_muted),
        ];
        for (txt, col_w, bold, color) in cells {
            SelectObject(hdc, if bold { font_bold } else { font_reg } as _);
            SetTextColor(hdc, color);
            let mut cr = RECT {
                left: x,
                top: y0,
                right: x + col_w - s(6),
                bottom: y0 + row_h,
            };
            let tw = to_wide(txt);
            DrawTextW(
                hdc,
                tw.as_ptr(),
                (tw.len() - 1) as i32,
                &mut cr,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            x += col_w;
        }
    }

    draw_scrollbar(hdc, hwnd, rc.right - s(8), list_top, rc.bottom - s(4), total, visible_rows, start, pal);
    let _ = font_sm;
}

unsafe fn paint_perf_cards(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    st: &TaskMgrState,
    rc: RECT,
    pal: &ThemePalette,
    font_title: HFONT,
    font_bold: HFONT,
    font_sm: HFONT,
) {
    let s = |px: i32| dpi_scale(hwnd, px);
    let gap = s(10);
    let card_w = (rc.right - rc.left - gap) / 2;
    let card_h = (rc.bottom - rc.top - gap) / 2;

    let disk_peak = st
        .perf
        .disk_history
        .iter()
        .copied()
        .fold(1.0_f32, f32::max);
    let net_peak = st
        .perf
        .net_history
        .iter()
        .copied()
        .fold(64.0_f32, f32::max);

    let cards: [(&str, String, String, &VecDeque<f32>, f32, u32); 4] = [
        (
            "CPU Utilization",
            format!("{:.1}%", st.perf.cpu_pct),
            format!("{} running processes", st.all_procs.len()),
            &st.perf.cpu_history,
            100.0,
            pal.accent,
        ),
        (
            "Memory (RAM)",
            format!("{:.1}%", st.perf.ram_pct),
            format!("{:.2} / {:.2} GB used", st.perf.ram_used_gb, st.perf.ram_total_gb),
            &st.perf.ram_history,
            100.0,
            pal.accent2,
        ),
        (
            "Disk I/O Throughput",
            format!("{:.2} MB/s", st.perf.disk_mb_s),
            format!("Peak window: {:.2} MB/s", disk_peak),
            &st.perf.disk_history,
            disk_peak,
            pal.ok,
        ),
        (
            "Network Throughput",
            format!("{:.1} KB/s", st.perf.net_kbps),
            format!("↓ {:.1} KB/s   ↑ {:.1} KB/s", st.perf.net_rx_kbps, st.perf.net_tx_kbps),
            &st.perf.net_history,
            net_peak,
            pal.accent,
        ),
    ];

    for (idx, (title, value, sub, hist, max_scale, color)) in cards.iter().enumerate() {
        let col = (idx % 2) as i32;
        let row = (idx / 2) as i32;
        let cr = RECT {
            left: rc.left + col * (card_w + gap),
            top: rc.top + row * (card_h + gap),
            right: rc.left + col * (card_w + gap) + card_w,
            bottom: rc.top + row * (card_h + gap) + card_h,
        };
        draw_sparkline_card(
            hdc,
            hwnd,
            cr,
            title,
            value,
            sub,
            hist,
            *max_scale,
            *color,
            pal,
            font_title,
            font_bold,
            font_sm,
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_sparkline_card(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    cr: RECT,
    title: &str,
    value: &str,
    sub: &str,
    hist: &VecDeque<f32>,
    max_scale: f32,
    color: u32,
    pal: &ThemePalette,
    font_title: HFONT,
    font_bold: HFONT,
    font_sm: HFONT,
) {
    let s = |px: i32| dpi_scale(hwnd, px);
    let br = CreateSolidBrush(pal.card);
    let pen = CreatePen(PS_SOLID, 1, pal.border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    RoundRect(hdc, cr.left, cr.top, cr.right, cr.bottom, s(10), s(10));
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);

    let pad = s(14);
    SelectObject(hdc, font_bold as _);
    SetTextColor(hdc, pal.text);
    let mut tr = RECT {
        left: cr.left + pad,
        top: cr.top + s(10),
        right: cr.right - s(110),
        bottom: cr.top + s(30),
    };
    let tw = to_wide(title);
    DrawTextW(hdc, tw.as_ptr(), (tw.len() - 1) as i32, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

    SelectObject(hdc, font_title as _);
    SetTextColor(hdc, color);
    let mut vr = RECT {
        left: cr.right - s(140),
        top: cr.top + s(8),
        right: cr.right - pad,
        bottom: cr.top + s(32),
    };
    let vw = to_wide(value);
    DrawTextW(hdc, vw.as_ptr(), (vw.len() - 1) as i32, &mut vr, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

    SelectObject(hdc, font_sm as _);
    SetTextColor(hdc, pal.muted);
    let mut sr = RECT {
        left: cr.left + pad,
        top: cr.top + s(32),
        right: cr.right - pad,
        bottom: cr.top + s(50),
    };
    let sw = to_wide(sub);
    DrawTextW(hdc, sw.as_ptr(), (sw.len() - 1) as i32, &mut sr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);

    // Plot area
    let plot = RECT {
        left: cr.left + pad,
        top: cr.top + s(56),
        right: cr.right - pad,
        bottom: cr.bottom - pad,
    };
    let pbr = CreateSolidBrush(pal.panel);
    let ppen = CreatePen(PS_SOLID, 1, pal.border);
    let ob2 = SelectObject(hdc, pbr as _);
    let op2 = SelectObject(hdc, ppen as _);
    Rectangle(hdc, plot.left, plot.top, plot.right, plot.bottom);

    // Grid lines (25%, 50%, 75%)
    let pw = (plot.right - plot.left).max(2);
    let ph = (plot.bottom - plot.top).max(2);
    for q in 1..=3 {
        let gy = plot.top + ph * q / 4;
        MoveToEx(hdc, plot.left + 1, gy, std::ptr::null_mut());
        LineTo(hdc, plot.right - 1, gy);
    }
    SelectObject(hdc, ob2);
    SelectObject(hdc, op2);
    DeleteObject(pbr as _);
    DeleteObject(ppen as _);

    if hist.len() >= 2 && max_scale > 0.0 {
        let n = hist.len();
        let mut pts = Vec::with_capacity(n + 2);
        let x_offset = MAX_SAMPLES.saturating_sub(n);
        for (i, &val) in hist.iter().enumerate() {
            let frac_x = (x_offset + i) as f32 / (MAX_SAMPLES - 1) as f32;
            let frac_y = (val / max_scale).clamp(0.0, 1.0);
            let px = plot.left + 1 + ((pw - 2) as f32 * frac_x) as i32;
            let py = plot.bottom - 1 - ((ph - 2) as f32 * frac_y) as i32;
            pts.push(POINT { x: px, y: py });
        }

        // Shaded polygon fill under curve
        let mut poly = pts.clone();
        poly.push(POINT {
            x: pts.last().map(|p| p.x).unwrap_or(plot.right - 1),
            y: plot.bottom - 1,
        });
        poly.push(POINT {
            x: pts.first().map(|p| p.x).unwrap_or(plot.left + 1),
            y: plot.bottom - 1,
        });
        let fill_color = blend_color(color, pal.panel, 0.25);
        let fbr = CreateSolidBrush(fill_color);
        let fpen = CreatePen(PS_SOLID, 1, fill_color);
        let ob3 = SelectObject(hdc, fbr as _);
        let op3 = SelectObject(hdc, fpen as _);
        Polygon(hdc, poly.as_ptr(), poly.len() as i32);
        SelectObject(hdc, ob3);
        SelectObject(hdc, op3);
        DeleteObject(fbr as _);
        DeleteObject(fpen as _);

        // Crisp 2px sparkline stroke
        let lpen = CreatePen(PS_SOLID, s(2).max(1), color);
        let op4 = SelectObject(hdc, lpen as _);
        MoveToEx(hdc, pts[0].x, pts[0].y, std::ptr::null_mut());
        for pt in &pts[1..] {
            LineTo(hdc, pt.x, pt.y);
        }
        SelectObject(hdc, op4);
        DeleteObject(lpen as _);
    }
}

fn blend_color(fg: u32, bg: u32, alpha: f32) -> u32 {
    let r1 = (fg & 0xFF) as f32;
    let g1 = ((fg >> 8) & 0xFF) as f32;
    let b1 = ((fg >> 16) & 0xFF) as f32;
    let r2 = (bg & 0xFF) as f32;
    let g2 = ((bg >> 8) & 0xFF) as f32;
    let b2 = ((bg >> 16) & 0xFF) as f32;
    let r = (r1 * alpha + r2 * (1.0 - alpha)) as u8;
    let g = (g1 * alpha + g2 * (1.0 - alpha)) as u8;
    let b = (b1 * alpha + b2 * (1.0 - alpha)) as u8;
    omnishell_ui::rgb(r, g, b)
}

unsafe fn draw_scrollbar(
    hdc: windows_sys::Win32::Graphics::Gdi::HDC,
    hwnd: HWND,
    x: i32,
    top: i32,
    bottom: i32,
    total: usize,
    visible: usize,
    pos: usize,
    pal: &ThemePalette,
) {
    if total <= visible || bottom <= top + 8 {
        return;
    }
    let track_h = bottom - top;
    let thumb_h = ((visible as f32 / total as f32) * track_h as f32).max(dpi_scale(hwnd, 20) as f32) as i32;
    let max_pos = (total - visible).max(1);
    let thumb_y = top + ((pos as f32 / max_pos as f32) * (track_h - thumb_h) as f32) as i32;
    let br = CreateSolidBrush(pal.border);
    let pen = CreatePen(PS_SOLID, 1, pal.border);
    let ob = SelectObject(hdc, br as _);
    let op = SelectObject(hdc, pen as _);
    let w = dpi_scale(hwnd, 6).max(4);
    RoundRect(hdc, x, thumb_y, x + w, thumb_y + thumb_h, w, w);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(br as _);
    DeleteObject(pen as _);
}

fn pt_in_rect(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn hit_test(x: i32, y: i32) -> Option<HitId> {
    STATE.with(|cell| {
        let borrow = cell.borrow();
        let st = borrow.as_ref()?;
        st.hits
            .iter()
            .rev()
            .find(|h| pt_in_rect(&h.rect, x, y))
            .map(|h| h.id)
    })
}

fn perform_action(hwnd: HWND, action: ActionId) {
    match action {
        ActionId::Refresh => {
            let (tx, tab) = STATE.with(|c| {
                let b = c.borrow();
                let st = b.as_ref().unwrap();
                (st.worker_tx.clone(), st.active_tab)
            });
            let _ = match tab {
                Tab::Drives => tx.send(WorkerCmd::RefreshDrives),
                Tab::Startup => tx.send(WorkerCmd::RefreshStartup),
                _ => tx.send(WorkerCmd::SampleFast),
            };
        }
        ActionId::KillProc => {
            let target = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_proc().map(|p| (p.pid, p.name.clone())))
            });
            if let Some((pid, name)) = target {
                let msg = to_wide(&format!("End process \"{name}\" (PID {pid})?"));
                let title = to_wide("End Task");
                let ans = unsafe { MessageBoxW(hwnd, msg.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING) };
                if ans == 6 {
                    let res = kill_process(pid);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            match &res {
                                Ok(_) => {
                                    st.status = format!("Terminated {name} ({pid})");
                                    let _ = st.worker_tx.send(WorkerCmd::SampleFast);
                                }
                                Err(e) => st.status = format!("End Task failed: {e}"),
                            }
                        }
                    });
                }
            }
        }
        ActionId::TrimProc => {
            let target = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_proc().map(|p| (p.pid, p.name.clone())))
            });
            if let Some((pid, name)) = target {
                let res = trim_working_set(pid);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        match &res {
                            Ok(_) => {
                                st.status = format!("Trimmed working set for {name} ({pid})");
                                let _ = st.worker_tx.send(WorkerCmd::SampleFast);
                            }
                            Err(e) => st.status = format!("Trim RAM failed: {e}"),
                        }
                    }
                });
            }
        }
        ActionId::EcoProc => {
            let target = STATE.with(|c| {
                c.borrow().as_ref().and_then(|s| {
                    s.selected_proc()
                        .map(|p| (p.pid, p.name.clone(), !p.efficiency_mode))
                })
            });
            if let Some((pid, name, enable)) = target {
                let res = set_efficiency_mode(pid, enable);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        match &res {
                            Ok(_) => {
                                st.status = format!(
                                    "Efficiency Mode {} for {name} ({pid})",
                                    if enable { "ON" } else { "OFF" }
                                );
                                let _ = st.worker_tx.send(WorkerCmd::SampleFast);
                            }
                            Err(e) => st.status = format!("Efficiency Mode failed: {e}"),
                        }
                    }
                });
            }
        }
        ActionId::SuspendProc => {
            let target = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_proc().map(|p| (p.pid, p.name.clone())))
            });
            if let Some((pid, name)) = target {
                let res = suspend_or_resume_process(pid, true);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        st.status = match res {
                            Ok(_) => format!("Suspended {name} ({pid})"),
                            Err(e) => format!("Suspend failed: {e}"),
                        };
                    }
                });
            }
        }
        ActionId::ResumeProc => {
            let target = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_proc().map(|p| (p.pid, p.name.clone())))
            });
            if let Some((pid, name)) = target {
                let res = suspend_or_resume_process(pid, false);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        st.status = match res {
                            Ok(_) => format!("Resumed {name} ({pid})"),
                            Err(e) => format!("Resume failed: {e}"),
                        };
                    }
                });
            }
        }
        ActionId::OpenProcLoc => {
            let path = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_proc().map(|p| p.path.clone()))
            });
            if let Some(p) = path {
                let res = open_file_location(&p);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        if let Err(e) = res {
                            st.status = e;
                        }
                    }
                });
            }
        }
        ActionId::ToggleStartup => {
            let item = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_startup_item().cloned())
            });
            if let Some(it) = item {
                let next = !it.enabled;
                let res = set_startup_enabled(&it, next);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        match res {
                            Ok(_) => {
                                st.status = format!(
                                    "{} startup item \"{}\"",
                                    if next { "Enabled" } else { "Disabled" },
                                    it.name
                                );
                                let _ = st.worker_tx.send(WorkerCmd::RefreshStartup);
                            }
                            Err(e) => st.status = e,
                        }
                    }
                });
            }
        }
        ActionId::DeleteStartup => {
            let item = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_startup_item().cloned())
            });
            if let Some(it) = item {
                let msg = to_wide(&format!(
                    "Delete startup entry \"{}\" ({})?\nA backup is saved to %LOCALAPPDATA%\\OmniShell\\startup_deleted_backup.json.",
                    it.name,
                    it.scope.label()
                ));
                let title = to_wide("Delete Startup Item");
                let ans = unsafe { MessageBoxW(hwnd, msg.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING) };
                if ans == 6 {
                    let res = delete_startup_item(&it);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            match res {
                                Ok(_) => {
                                    st.status = format!("Deleted startup entry \"{}\"", it.name);
                                    let _ = st.worker_tx.send(WorkerCmd::RefreshStartup);
                                }
                                Err(e) => st.status = e,
                            }
                        }
                    });
                }
            }
        }
        ActionId::OpenStartupLoc => {
            let cmd = STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .and_then(|s| s.selected_startup_item().map(|i| i.command.clone()))
            });
            if let Some(cstr) = cmd {
                let exe = extract_exe_from_command(&cstr).unwrap_or(cstr);
                let res = open_file_location(&exe);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        if let Err(e) = res {
                            st.status = e;
                        }
                    }
                });
            }
        }
        ActionId::ToggleAddPanel => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.show_add_startup = !st.show_add_startup;
                }
            });
            layout_child_edits(hwnd);
        }
        ActionId::CancelAddStartup => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.show_add_startup = false;
                }
            });
            layout_child_edits(hwnd);
        }
        ActionId::SaveAddStartup => {
            let (hn, hc) = STATE.with(|c| {
                let b = c.borrow();
                let st = b.as_ref().unwrap();
                (st.add_name_edit, st.add_cmd_edit)
            });
            let name = read_edit_text(hn);
            let cmd = read_edit_text(hc);
            match add_hkcu_run_item(&name, &cmd) {
                Ok(_) => {
                    SUPPRESS_EDIT.store(true, Ordering::SeqCst);
                    unsafe {
                        SetWindowTextW(hn, to_wide("").as_ptr());
                        SetWindowTextW(hc, to_wide("").as_ptr());
                    }
                    SUPPRESS_EDIT.store(false, Ordering::SeqCst);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.show_add_startup = false;
                            st.status = format!("Added HKCU Run entry \"{}\"", name.trim());
                            let _ = st.worker_tx.send(WorkerCmd::RefreshStartup);
                        }
                    });
                    layout_child_edits(hwnd);
                }
                Err(e) => {
                    let msg = to_wide(&e);
                    let title = to_wide("Add Startup Item");
                    unsafe { MessageBoxW(hwnd, msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
                }
            }
        }
        ActionId::TogglePausePerf => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.perf_paused = !st.perf_paused;
                    st.status = if st.perf_paused {
                        "Performance sampling paused".into()
                    } else {
                        "Performance sampling resumed".into()
                    };
                }
            });
        }
    }
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cfg = OmniConfig::load();
            let pal = get_theme(&cfg.theme_id);
            let hinst = GetModuleHandleW(std::ptr::null());
            let edit_cls = to_wide("EDIT");

            let search_edit = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                to_wide("").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                12,
                56,
                220,
                26,
                hwnd,
                IDC_SEARCH_EDIT as _,
                hinst,
                std::ptr::null(),
            );
            let add_name_edit = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                to_wide("").as_ptr(),
                WS_CHILD | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                12,
                92,
                160,
                26,
                hwnd,
                IDC_ADD_NAME_EDIT as _,
                hinst,
                std::ptr::null(),
            );
            let add_cmd_edit = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                to_wide("").as_ptr(),
                WS_CHILD | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                180,
                92,
                320,
                26,
                hwnd,
                IDC_ADD_CMD_EDIT as _,
                hinst,
                std::ptr::null(),
            );

            let cue_search = to_wide("Filter process, path, or PID...");
            SendMessageW(search_edit, EM_SETCUEBANNER, 1, cue_search.as_ptr() as LPARAM);
            let cue_name = to_wide("Entry Name (e.g. MyApp)");
            SendMessageW(add_name_edit, EM_SETCUEBANNER, 1, cue_name.as_ptr() as LPARAM);
            let cue_cmd = to_wide("Command (e.g. \"C:\\Path\\app.exe\" --tray)");
            SendMessageW(add_cmd_edit, EM_SETCUEBANNER, 1, cue_cmd.as_ptr() as LPARAM);

            let font = make_font(hwnd, 12, false);
            SendMessageW(search_edit, 0x0030 /*WM_SETFONT*/, font as WPARAM, 1);
            SendMessageW(add_name_edit, 0x0030, font as WPARAM, 1);
            SendMessageW(add_cmd_edit, 0x0030, font as WPARAM, 1);

            let edit_bg_brush = CreateSolidBrush(pal.panel) as isize;
            let (worker_tx, worker_rx) = spawn_worker(hwnd);

            STATE.with(|cell| {
                *cell.borrow_mut() = Some(TaskMgrState {
                    theme_id: cfg.theme_id,
                    active_tab: Tab::Processes,
                    search_edit,
                    add_name_edit,
                    add_cmd_edit,
                    edit_font: font,
                    edit_bg_brush,
                    show_add_startup: false,
                    all_procs: Vec::new(),
                    filtered_procs: Vec::new(),
                    proc_filter: String::new(),
                    proc_sort_col: ProcSortCol::Cpu,
                    proc_sort_asc: false,
                    proc_scroll: 0,
                    selected_pid: None,
                    drives: Vec::new(),
                    drives_scroll: 0,
                    all_startup: Vec::new(),
                    filtered_startup: Vec::new(),
                    startup_scroll: 0,
                    selected_startup: None,
                    perf: PerfSnapshot::default(),
                    perf_paused: false,
                    status: "Loading system telemetry...".into(),
                    hits: Vec::new(),
                    hovered: None,
                    tracking_leave: false,
                    content_rect: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                    row_h: 26,
                    worker_tx,
                    worker_rx,
                });
            });

            layout_child_edits(hwnd);
            SetTimer(hwnd, TIMER_POLL, 1000, None);
            SetTimer(hwnd, TIMER_TRIM, 30_000, None);
            empty_working_set();
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            layout_child_edits(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as windows_sys::Win32::Graphics::Gdi::HDC;
            let (theme_id, brush) = STATE.with(|c| {
                let b = c.borrow();
                let st = b.as_ref().unwrap();
                (st.theme_id.clone(), st.edit_bg_brush)
            });
            let pal = get_theme(&theme_id);
            SetTextColor(hdc, pal.text);
            SetBkColor(hdc, pal.panel);
            brush
        }
        WM_PAINT => {
            paint_window(hwnd);
            0
        }
        WM_TIMER => {
            if wp == TIMER_POLL {
                let (tx, should_poll) = STATE.with(|c| {
                    let b = c.borrow();
                    if let Some(st) = b.as_ref() {
                        let need = !st.perf_paused
                            && matches!(st.active_tab, Tab::Processes | Tab::Performance);
                        (Some(st.worker_tx.clone()), need)
                    } else {
                        (None, false)
                    }
                });
                if should_poll {
                    if let Some(t) = tx {
                        let _ = t.send(WorkerCmd::SampleFast);
                    }
                }
            } else if wp == TIMER_TRIM {
                empty_working_set();
            }
            0
        }
        WM_APP_WORKER => {
            let mut changed = false;
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    while let Ok(msg) = st.worker_rx.try_recv() {
                        changed = true;
                        match msg {
                            WorkerMsg::Fast { procs, perf } => {
                                st.all_procs = procs;
                                st.perf = perf;
                                st.rebuild_filtered_procs();
                                if st.status == "Loading system telemetry..." {
                                    st.status = "Ready".into();
                                }
                            }
                            WorkerMsg::Drives(d) => {
                                st.drives = d;
                            }
                            WorkerMsg::Startup(s) => {
                                st.all_startup = s;
                                st.rebuild_filtered_startup();
                            }
                        }
                    }
                }
            });
            if changed {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_test(x, y);
            let mut need_track = false;
            let mut need_paint = false;
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    if !st.tracking_leave {
                        st.tracking_leave = true;
                        need_track = true;
                    }
                    if st.hovered != hit {
                        st.hovered = hit;
                        need_paint = true;
                    }
                }
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            if need_paint {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    st.hovered = None;
                    st.tracking_leave = false;
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_test(x, y);
            let mut relayout = false;
            let mut pending_action: Option<ActionId> = None;
            let mut pending_drive: Option<(String, bool)> = None;

            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    match hit {
                        Some(HitId::Tab(tab)) => {
                            if st.active_tab != tab {
                                st.active_tab = tab;
                                relayout = true;
                                match tab {
                                    Tab::Drives => {
                                        let _ = st.worker_tx.send(WorkerCmd::RefreshDrives);
                                    }
                                    Tab::Startup => {
                                        let _ = st.worker_tx.send(WorkerCmd::RefreshStartup);
                                    }
                                    _ => {
                                        let _ = st.worker_tx.send(WorkerCmd::SampleFast);
                                    }
                                }
                            }
                        }
                        Some(HitId::Action(a)) => {
                            pending_action = Some(a);
                        }
                        Some(HitId::ColHeader(col)) => {
                            if st.proc_sort_col == col {
                                st.proc_sort_asc = !st.proc_sort_asc;
                            } else {
                                st.proc_sort_col = col;
                                st.proc_sort_asc = matches!(col, ProcSortCol::Name | ProcSortCol::Pid);
                            }
                            st.rebuild_filtered_procs();
                        }
                        Some(HitId::ProcRow(idx)) => {
                            if let Some(p) = st.all_procs.get(idx) {
                                st.selected_pid = Some(p.pid);
                            }
                        }
                        Some(HitId::StartupRow(idx)) => {
                            if let Some(it) = st.all_startup.get(idx) {
                                st.selected_startup = Some((it.name.clone(), it.scope));
                            }
                        }
                        Some(HitId::DriveOpen(idx)) => {
                            if let Some(d) = st.drives.get(idx) {
                                pending_drive = Some((d.letter.clone(), false));
                            }
                        }
                        Some(HitId::DriveDiskMap(idx)) => {
                            if let Some(d) = st.drives.get(idx) {
                                pending_drive = Some((d.letter.clone(), true));
                            }
                        }
                        None => {}
                    }
                }
            });

            if relayout {
                layout_child_edits(hwnd);
            }
            if let Some(act) = pending_action {
                perform_action(hwnd, act);
            }
            if let Some((path, dm)) = pending_drive {
                let res = launch_files_at(&path, dm);
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        st.status = match res {
                            Ok(_) => format!(
                                "Opened {} in OmniShell Files",
                                path
                            ),
                            Err(e) => e,
                        };
                    }
                });
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_LBUTTONDBLCLK => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            if let Some(HitId::StartupRow(idx)) = hit_test(x, y) {
                STATE.with(|c| {
                    if let Some(st) = c.borrow_mut().as_mut() {
                        if let Some(it) = st.all_startup.get(idx) {
                            st.selected_startup = Some((it.name.clone(), it.scope));
                        }
                    }
                });
                perform_action(hwnd, ActionId::ToggleStartup);
            }
            0
        }
        WM_RBUTTONUP => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = hit_test(x, y);
            let tab = STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    match hit {
                        Some(HitId::ProcRow(idx)) => {
                            if let Some(p) = st.all_procs.get(idx) {
                                st.selected_pid = Some(p.pid);
                            }
                        }
                        Some(HitId::StartupRow(idx)) => {
                            if let Some(it) = st.all_startup.get(idx) {
                                st.selected_startup = Some((it.name.clone(), it.scope));
                            }
                        }
                        _ => {}
                    }
                    st.active_tab
                } else {
                    Tab::Processes
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);

            if tab == Tab::Processes && matches!(hit, Some(HitId::ProcRow(_))) {
                let hmenu = CreatePopupMenu();
                let add = |id: usize, txt: &str| {
                    let w = to_wide(txt);
                    AppendMenuW(hmenu, MF_STRING, id, w.as_ptr());
                };
                add(IDM_PROC_TRIM, "Trim RAM (EmptyWorkingSet)");
                add(IDM_PROC_ECO, "Toggle Efficiency Mode");
                add(IDM_PROC_SUSPEND, "Suspend Process");
                add(IDM_PROC_RESUME, "Resume Process");
                add(IDM_PROC_LOC, "Open File Location");
                AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                add(IDM_PROC_KILL, "End Task (Kill)");
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
                DestroyMenu(hmenu);
            } else if tab == Tab::Startup && matches!(hit, Some(HitId::StartupRow(_))) {
                let hmenu = CreatePopupMenu();
                let add = |id: usize, txt: &str| {
                    let w = to_wide(txt);
                    AppendMenuW(hmenu, MF_STRING, id, w.as_ptr());
                };
                add(IDM_START_TOGGLE, "Enable / Disable");
                add(IDM_START_LOC, "Open File Location");
                AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                add(IDM_START_DEL, "Delete Entry");
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
                DestroyMenu(hmenu);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            let lines = -(delta / 120) * 3;
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    match st.active_tab {
                        Tab::Processes => {
                            let max_s = st.filtered_procs.len().saturating_sub(1);
                            st.proc_scroll = (st.proc_scroll as isize + lines as isize).clamp(0, max_s as isize) as usize;
                        }
                        Tab::Startup => {
                            let max_s = st.filtered_startup.len().saturating_sub(1);
                            st.startup_scroll = (st.startup_scroll as isize + lines as isize).clamp(0, max_s as isize) as usize;
                        }
                        Tab::Drives => {
                            st.drives_scroll = (st.drives_scroll + lines * 18).max(0);
                        }
                        Tab::Performance => {}
                    }
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            if vk == VK_DELETE {
                let tab = STATE.with(|c| c.borrow().as_ref().map(|s| s.active_tab));
                if tab == Some(Tab::Processes) {
                    perform_action(hwnd, ActionId::KillProc);
                } else if tab == Some(Tab::Startup) {
                    perform_action(hwnd, ActionId::DeleteStartup);
                }
                return 0;
            }
            if vk == VK_RETURN {
                let tab = STATE.with(|c| c.borrow().as_ref().map(|s| s.active_tab));
                if tab == Some(Tab::Startup) {
                    perform_action(hwnd, ActionId::ToggleStartup);
                    return 0;
                }
            }
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().as_mut() {
                    if st.active_tab == Tab::Processes && !st.filtered_procs.is_empty() {
                        let cur = st
                            .selected_pid
                            .and_then(|pid| {
                                st.filtered_procs
                                    .iter()
                                    .position(|&i| st.all_procs[i].pid == pid)
                            })
                            .unwrap_or(0);
                        let next = match vk {
                            x if x == VK_UP => cur.saturating_sub(1),
                            x if x == VK_DOWN => (cur + 1).min(st.filtered_procs.len() - 1),
                            x if x == VK_PRIOR => cur.saturating_sub(12),
                            x if x == VK_NEXT => (cur + 12).min(st.filtered_procs.len() - 1),
                            x if x == VK_HOME => 0,
                            x if x == VK_END => st.filtered_procs.len() - 1,
                            _ => cur,
                        };
                        if next != cur || st.selected_pid.is_none() {
                            let idx = st.filtered_procs[next];
                            st.selected_pid = Some(st.all_procs[idx].pid);
                            let vis = ((st.content_rect.bottom - st.content_rect.top) / st.row_h.max(18)).max(2) as usize - 1;
                            if next < st.proc_scroll {
                                st.proc_scroll = next;
                            } else if next >= st.proc_scroll + vis {
                                st.proc_scroll = next + 1 - vis;
                            }
                        }
                    }
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xFFFF) as usize;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if id == IDC_SEARCH_EDIT && code == EN_CHANGE && !SUPPRESS_EDIT.load(Ordering::SeqCst) {
                let edit_hwnd = STATE.with(|c| c.borrow().as_ref().map(|s| s.search_edit));
                if let Some(eh) = edit_hwnd {
                    let txt = read_edit_text(eh);
                    STATE.with(|c| {
                        if let Some(st) = c.borrow_mut().as_mut() {
                            st.proc_filter = txt;
                            st.rebuild_filtered_procs();
                            st.rebuild_filtered_startup();
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                return 0;
            }
            match id {
                IDM_PROC_KILL => perform_action(hwnd, ActionId::KillProc),
                IDM_PROC_TRIM => perform_action(hwnd, ActionId::TrimProc),
                IDM_PROC_ECO => perform_action(hwnd, ActionId::EcoProc),
                IDM_PROC_SUSPEND => perform_action(hwnd, ActionId::SuspendProc),
                IDM_PROC_RESUME => perform_action(hwnd, ActionId::ResumeProc),
                IDM_PROC_LOC => perform_action(hwnd, ActionId::OpenProcLoc),
                IDM_START_TOGGLE => perform_action(hwnd, ActionId::ToggleStartup),
                IDM_START_LOC => perform_action(hwnd, ActionId::OpenStartupLoc),
                IDM_START_DEL => perform_action(hwnd, ActionId::DeleteStartup),
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            STATE.with(|c| {
                if let Some(st) = c.borrow_mut().take() {
                    let _ = st.worker_tx.send(WorkerCmd::Quit);
                    if st.edit_bg_brush != 0 {
                        DeleteObject(st.edit_bg_brush as _);
                    }
                    if !st.edit_font.is_null() {
                        DeleteObject(st.edit_font as _);
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
