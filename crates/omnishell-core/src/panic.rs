use crate::config::OmniConfig;

/// Returns true when headless smoke-test mode is requested via `OMNISHELL_TEST_MODE=1` or `GUI_TEST_MODE=1`.
pub fn is_test_mode() -> bool {
    std::env::var("OMNISHELL_TEST_MODE").as_deref() == Ok("1")
        || std::env::var("GUI_TEST_MODE").as_deref() == Ok("1")
}

/// Spawn `omnishell.exe` (Control Hub) from the current executable directory or its parent (`tools\..`).
pub fn spawn_hub() {
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let in_dir = dir.join("omnishell.exe");
            let in_parent = dir.parent().map(|p| p.join("omnishell.exe"));
            let target = if in_dir.exists() {
                in_dir
            } else if let Some(p) = in_parent.filter(|p| p.exists()) {
                p
            } else {
                "omnishell.exe".into()
            };
            let _ = std::process::Command::new(target).spawn();
        }
    }
}

/// Explicitly mute the Windows master audio endpoint (never toggles).
#[cfg(windows)]
pub fn mute_master_audio() {
    use std::ffi::c_void;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Media::Audio::{waveOutSetVolume, HWAVEOUT};
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };

    const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
    const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
    const IID_IAUDIO_ENDPOINT_VOLUME: GUID = GUID::from_u128(0x5CDF2C82_841E_4546_9722_0CF74078229A);

    #[repr(C)]
    struct ComObj {
        vtbl: *const *const c_void,
    }

    unsafe {
        let hr_init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut muted_via_com = false;

        let mut enumerator: *mut ComObj = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            std::ptr::null_mut(),
            CLSCTX_ALL,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut enumerator as *mut *mut ComObj as *mut *mut c_void,
        );
        if hr >= 0 && !enumerator.is_null() {
            let vtbl = (*enumerator).vtbl;
            let get_default: unsafe extern "system" fn(
                *mut ComObj,
                i32,
                i32,
                *mut *mut ComObj,
            ) -> i32 = std::mem::transmute(*vtbl.add(4));
            let release_enum: unsafe extern "system" fn(*mut ComObj) -> u32 =
                std::mem::transmute(*vtbl.add(2));

            let mut device: *mut ComObj = std::ptr::null_mut();
            if get_default(enumerator, 0, 0, &mut device) >= 0 && !device.is_null() {
                let d_vtbl = (*device).vtbl;
                let activate: unsafe extern "system" fn(
                    *mut ComObj,
                    *const GUID,
                    u32,
                    *const c_void,
                    *mut *mut ComObj,
                ) -> i32 = std::mem::transmute(*d_vtbl.add(3));
                let release_dev: unsafe extern "system" fn(*mut ComObj) -> u32 =
                    std::mem::transmute(*d_vtbl.add(2));

                let mut ep_vol: *mut ComObj = std::ptr::null_mut();
                if activate(
                    device,
                    &IID_IAUDIO_ENDPOINT_VOLUME,
                    CLSCTX_ALL,
                    std::ptr::null(),
                    &mut ep_vol,
                ) >= 0
                    && !ep_vol.is_null()
                {
                    let v_vtbl = (*ep_vol).vtbl;
                    let set_mute: unsafe extern "system" fn(*mut ComObj, i32, *const GUID) -> i32 =
                        std::mem::transmute(*v_vtbl.add(14));
                    let release_vol: unsafe extern "system" fn(*mut ComObj) -> u32 =
                        std::mem::transmute(*v_vtbl.add(2));

                    if set_mute(ep_vol, 1, std::ptr::null()) >= 0 {
                        muted_via_com = true;
                    }
                    release_vol(ep_vol);
                }
                release_dev(device);
            }
            release_enum(enumerator);
        }

        if hr_init >= 0 {
            CoUninitialize();
        }
        if !muted_via_com {
            let _ = waveOutSetVolume(0 as HWAVEOUT, 0);
        }
    }
}

#[cfg(not(windows))]
pub fn mute_master_audio() {}

/// Unified Panic Action:
/// 1. Explicitly mute master audio if `cfg.panic_mute_audio` is true.
/// 2. Minimize all visible top-level windows (excluding `self_hwnd`).
/// 3. Launch `cfg.panic_decoy_app` if configured and not `"none"`.
pub fn trigger_panic_action(cfg: &OmniConfig, self_hwnd: isize) -> usize {
    if cfg.panic_mute_audio {
        mute_master_audio();
    }

    let minimized = minimize_other_windows(self_hwnd);

    let decoy = cfg.panic_decoy_app.trim();
    if !decoy.is_empty() && !decoy.eq_ignore_ascii_case("none") {
        let lower = decoy.to_ascii_lowercase();
        let target = if lower == "notepad" || lower == "notepad.exe" {
            let omni = OmniConfig::tools_exe_path("omnishell-notepad");
            if omni.exists() {
                omni
            } else {
                "notepad.exe".into()
            }
        } else if lower == "calc" || lower == "calc.exe" {
            let omni = OmniConfig::tools_exe_path("omnishell-calc");
            if omni.exists() {
                omni
            } else {
                "calc.exe".into()
            }
        } else {
            decoy.into()
        };
        let _ = std::process::Command::new(target).spawn();
    }

    minimized
}

#[cfg(windows)]
fn minimize_other_windows(self_hwnd: isize) -> usize {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, IsWindowVisible, ShowWindow, SW_MINIMIZE,
    };

    struct Ctx {
        self_hwnd: isize,
        count: usize,
    }

    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> i32 {
        let ctx = &mut *(lp as *mut Ctx);
        if hwnd as isize == ctx.self_hwnd {
            return 1;
        }
        if IsWindowVisible(hwnd) == 0 || GetWindowTextLengthW(hwnd) <= 0 {
            return 1;
        }
        ShowWindow(hwnd, SW_MINIMIZE);
        ctx.count += 1;
        1
    }

    let mut ctx = Ctx {
        self_hwnd,
        count: 0,
    };
    unsafe {
        EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.count
}

#[cfg(not(windows))]
fn minimize_other_windows(_self_hwnd: isize) -> usize {
    0
}
