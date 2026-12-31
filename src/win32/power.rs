#[cfg(windows)]
pub fn set_keep_awake(enabled: bool, block_display: bool, block_sleep: bool) {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };
    unsafe {
        if !enabled {
            SetThreadExecutionState(ES_CONTINUOUS);
            return;
        }
        let mut flags = ES_CONTINUOUS;
        if block_sleep {
            flags |= ES_SYSTEM_REQUIRED;
        }
        if block_display {
            flags |= ES_DISPLAY_REQUIRED;
        }
        SetThreadExecutionState(flags);
    }
}

#[cfg(not(windows))]
pub fn set_keep_awake(_enabled: bool, _block_display: bool, _block_sleep: bool) {}

/// Caffeine-style periodic non-intrusive key-up pulse (VK_F15) for legacy apps/screensavers.
#[cfg(windows)]
pub fn pulse_f15() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_F15,
    };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F15,
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(not(windows))]
pub fn pulse_f15() {}
