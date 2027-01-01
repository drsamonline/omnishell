use omnishell_core::config::OmniConfig;
use crate::win32::{audio, display, power, window_mgr};

fn spawn_sibling(name: &str) {
    let path = OmniConfig::tools_exe_path(name);
    let _ = std::process::Command::new(if path.exists() { path } else { name.into() }).spawn();
}

/// Background Tray Worker (`--tray` mode):
/// Native Win32 system tray icon + context menu + Global Hotkeys (`RegisterHotKey`) + Keep-Awake timer.
#[cfg(windows)]
pub fn run_tray_worker() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL,
    };
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW, LoadIconW,
        PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, TrackPopupMenu,
        TranslateMessage, IDI_APPLICATION, MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
        WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WM_USER,
        WNDCLASSW,
    };

    const WM_TRAY: u32 = WM_USER + 1;
    const ID_OPEN: usize = 1001;
    const ID_SEARCH: usize = 1002;
    const ID_TASKMGR: usize = 1003;
    const ID_FILES: usize = 1004;
    const ID_WINMGR: usize = 1005;
    const ID_TOOLS: usize = 1006;
    const ID_AWAKE: usize = 1007;
    const ID_NIGHT: usize = 1008;
    const ID_PANIC: usize = 1009;
    const ID_EXIT: usize = 1010;

    const HK_PANIC: i32 = 1;  // Ctrl+Alt+P
    const HK_PIN: i32 = 2;    // Ctrl+Alt+T
    const HK_ROLL: i32 = 3;   // Ctrl+Alt+R
    const HK_SEARCH: i32 = 4; // Ctrl+Alt+Space
    const HK_TASKMGR: i32 = 5;// Ctrl+Alt+M
    const HK_FILES: i32 = 6;  // Ctrl+Alt+E
    const HK_WINMGR: i32 = 7; // Ctrl+Alt+W

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TRAY => {
                let ev = lparam as u32;
                if ev == WM_LBUTTONDBLCLK {
                    spawn_sibling("omnishell.exe");
                } else if ev == WM_RBUTTONUP {
                    let hmenu = CreatePopupMenu();
                    let add = |id: usize, txt: &str| {
                        let w: Vec<u16> = txt.encode_utf16().chain(Some(0)).collect();
                        AppendMenuW(hmenu, MF_STRING, id, w.as_ptr());
                    };
                    add(ID_OPEN, "Open Settings Hub");
                    add(ID_SEARCH, "Quick Search Popup (Ctrl+Alt+Space)");
                    add(ID_TASKMGR, "Task Manager (Ctrl+Alt+M)");
                    add(ID_FILES, "File Explorer (Ctrl+Alt+E)");
                    add(ID_WINMGR, "Window Manager (Ctrl+Alt+W)");
                    add(ID_TOOLS, "Display & Media Studio");
                    add(ID_AWAKE, "Toggle Keep-Awake");
                    add(ID_NIGHT, "Toggle Night Light (3400K)");
                    add(ID_PANIC, "Boss / Panic Key (Ctrl+Alt+P)");
                    add(ID_EXIT, "Exit Tray Worker");

                    let mut pt = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut pt);
                    SetForegroundWindow(hwnd);
                    TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
                    DestroyMenu(hmenu);
                }
                0
            }
            WM_HOTKEY => {
                match wparam as i32 {
                    HK_PANIC => {
                        let cfg = OmniConfig::load();
                        if cfg.features.panic_widget {
                            audio::set_mute(cfg.panic_mute_audio);
                            window_mgr::minimize_all();
                        }
                    }
                    HK_PIN => {
                        let fg = GetForegroundWindow();
                        if !fg.is_null() { window_mgr::toggle_pin(fg as isize); }
                    }
                    HK_ROLL => {
                        let fg = GetForegroundWindow();
                        if !fg.is_null() { window_mgr::toggle_roll(fg as isize); }
                    }
                    HK_SEARCH => spawn_sibling("omnishell-search.exe"),
                    HK_TASKMGR => spawn_sibling("omnishell-taskmgr.exe"),
                    HK_FILES => spawn_sibling("omnishell-files.exe"),
                    HK_WINMGR => spawn_sibling("omnishell-winmgr.exe"),
                    _ => {}
                }
                0
            }
            WM_COMMAND => {
                match wparam & 0xFFFF {
                    ID_OPEN => spawn_sibling("omnishell.exe"),
                    ID_SEARCH => spawn_sibling("omnishell-search.exe"),
                    ID_TASKMGR => spawn_sibling("omnishell-taskmgr.exe"),
                    ID_FILES => spawn_sibling("omnishell-files.exe"),
                    ID_WINMGR => spawn_sibling("omnishell-winmgr.exe"),
                    ID_TOOLS => spawn_sibling("omnishell-tools.exe"),
                    ID_AWAKE => {
                        let mut cfg = OmniConfig::load();
                        cfg.keep_awake = !cfg.keep_awake;
                        power::set_keep_awake(cfg.keep_awake, cfg.block_screensaver, cfg.block_sleep);
                        let _ = cfg.save();
                    }
                    ID_NIGHT => {
                        let mut cfg = OmniConfig::load();
                        cfg.kelvin = if cfg.kelvin > 4500 { 3400 } else { 6500 };
                        display::set_kelvin(cfg.kelvin, cfg.brightness_pct, cfg.invert_colors);
                        let _ = cfg.save();
                    }
                    ID_PANIC => {
                        let cfg = OmniConfig::load();
                        audio::set_mute(cfg.panic_mute_audio);
                        window_mgr::minimize_all();
                    }
                    ID_EXIT => { DestroyWindow(hwnd); }
                    _ => {}
                }
                0
            }
            WM_TIMER => {
                let cfg = OmniConfig::load();
                if cfg.keep_awake { power::pulse_f15(); }
                0
            }
            WM_DESTROY => { PostQuitMessage(0); 0 }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls: Vec<u16> = "OmniShellTrayCls\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), cls.as_ptr(), 0, 0, 0, 0, 0,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );

        RegisterHotKey(hwnd, HK_PANIC, MOD_CONTROL | MOD_ALT, 0x50);   // Ctrl+Alt+P
        RegisterHotKey(hwnd, HK_PIN, MOD_CONTROL | MOD_ALT, 0x54);     // Ctrl+Alt+T
        RegisterHotKey(hwnd, HK_ROLL, MOD_CONTROL | MOD_ALT, 0x52);    // Ctrl+Alt+R
        RegisterHotKey(hwnd, HK_SEARCH, MOD_CONTROL | MOD_ALT, 0x20);  // Ctrl+Alt+Space
        RegisterHotKey(hwnd, HK_TASKMGR, MOD_CONTROL | MOD_ALT, 0x4D); // Ctrl+Alt+M
        RegisterHotKey(hwnd, HK_FILES, MOD_CONTROL | MOD_ALT, 0x45);   // Ctrl+Alt+E
        RegisterHotKey(hwnd, HK_WINMGR, MOD_CONTROL | MOD_ALT, 0x57);  // Ctrl+Alt+W

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        let tip: Vec<u16> = "OmniShell Tray Worker (Double-click to open)".encode_utf16().collect();
        for (i, &c) in tip.iter().take(127).enumerate() { nid.szTip[i] = c; }
        Shell_NotifyIconW(NIM_ADD, &mut nid);
        SetTimer(hwnd, 1, 55_000, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for id in [HK_PANIC, HK_PIN, HK_ROLL, HK_SEARCH, HK_TASKMGR, HK_FILES, HK_WINMGR] {
            UnregisterHotKey(hwnd, id);
        }
        Shell_NotifyIconW(NIM_DELETE, &mut nid);
    }
}

#[cfg(not(windows))]
pub fn run_tray_worker() {}
