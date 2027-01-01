#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod hub;

use crate::hub::state::HubPage;
use omnishell::win32;
use omnishell_core::{archive, calc, config::OmniConfig, search};

// Check if UPX is available for binary compression
fn check_upx() -> bool {
    #[cfg(windows)]
    {
        let upx_path = std::env::var_os("PATH")
            .map(|p| format!("{p}/upx.exe"))
            .unwrap_or_default();
        std::process::Command::new("upx.exe")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("upx")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
    }
    false
}

fn attach_parent_console_if_cli() {
    #[cfg(windows)]
    {
        if std::env::args_os().len() > 1 {
            unsafe {
                windows_sys::Win32::System::Console::AttachConsole(
                    windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
                );
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.get(1).map(|s| s.as_str()) == Some("--tray") {
        let tray_exe = OmniConfig::tools_exe_path("omnishell-tray");
        if tray_exe.exists() {
            let _ = std::process::Command::new(tray_exe).spawn();
        } else {
            win32::tray::run_tray_worker();
        }
        return;
    }

    let mut initial_page = HubPage::Tools;
    if args.get(1).map(|s| s.as_str()) == Some("--system-launch") {
        let target = args.get(2).map(|s| s.to_lowercase()).unwrap_or_default();
        if target.contains("taskmgr")
            || target.contains("notepad")
            || target.contains("calc")
            || target.contains("regedit")
        {
            initial_page = HubPage::SystemHooks;
        }
    } else if args.len() > 1 {
        attach_parent_console_if_cli();
        if run_cli(&args[1..]) {
            return;
        }
    }

    hub::run_hub(initial_page);
}

fn run_cli(args: &[String]) -> bool {
    let as_json = args.iter().any(|a| a == "--json");
    let cmd = args[0].as_str();
    match cmd {
        "status" => {
            let wins = win32::window_mgr::list_windows().len();
            let (used, total) = win32::system::memory_status_mb();
            if as_json {
                println!(
                    "{{\"status\":\"ok\",\"windows\":{wins},\"ram_used_mb\":{used},\"ram_total_mb\":{total}}}"
                );
            } else {
                println!("OmniShell OK | Windows: {wins} | RAM: {used}/{total} MB");
            }
            true
        }
        "calc" if args.len() >= 2 => {
            match calc::eval_expr(&args[1]) {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "search" if args.len() >= 3 => {
            for h in search::find_files(std::path::Path::new(&args[1]), &args[2], 100) {
                println!("{} ({} B)", h.path.display(), h.size);
            }
            true
        }
        "zip" if args.len() >= 3 => {
            match archive::pack_zip(std::path::Path::new(&args[1]), std::path::Path::new(&args[2])) {
                Ok(n) => println!("Packed {n} files"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "unzip" if args.len() >= 3 => {
            match archive::extract_zip(
                std::path::Path::new(&args[1]),
                std::path::Path::new(&args[2]),
            ) {
                Ok(n) => println!("Extracted {n} files"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            true
        }
        "kelvin" if args.len() >= 2 => {
            let k: u32 = args[1].parse().unwrap_or(6500);
            let b: u8 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(100);
            println!(
                "Kelvin {k}K @ {b}% -> {}",
                win32::display::set_kelvin(k, b, false)
            );
            true
        }
        "awake" if args.len() >= 2 => {
            let on = matches!(args[1].to_lowercase().as_str(), "on" | "1" | "true");
            win32::power::set_keep_awake(on, true, true);
            println!("Keep-Awake: {on}");
            true
        }
        "windows" => {
            for w in win32::window_mgr::list_windows() {
                println!("[{}] {} (topmost={})", w.hwnd, w.title, w.topmost);
            }
            true
        }
        "minimize-all" => {
            println!("Minimized {} windows", win32::window_mgr::minimize_all());
            true
        }
        "panic" => {
            let cfg = OmniConfig::load();
            let n = omnishell_core::panic::trigger_panic_action(&cfg, 0);
            println!("Panic executed (minimized {n})");
            true
        }
        "list-features" => {
            let cfg = OmniConfig::load();
            println!("Features enabled:");
            if cfg.features.files {
                println!("  - files");
            }
            if cfg.features.windows {
                println!("  - windows");
            }
            if cfg.features.display {
                println!("  - display");
            }
            if cfg.features.media {
                println!("  - media");
            }
            if cfg.features.system {
                println!("  - system");
            }
            if cfg.features.panic {
                println!("  - panic");
            }
            if cfg.features.radial {
                println!("  - radial");
            }
            true
        }
        "--help" | "-h" | "help" => {
            println!("OmniShell CLI: status [--json] | calc <expr> | search <root> <q> | zip <src> <dst> | unzip <zip> <dst> | kelvin <K> [B] | awake <on|off> | windows | minimize-all | panic | list-features | --tray");
            true
        }
        _ => false,
    }
}