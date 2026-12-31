pub mod pages;
pub mod render;
pub mod state;

use crate::hub::render::{layout_inputs, paint_hub};
use crate::hub::state::{HubPage, HubState};
use omnishell_core::panic::is_test_mode;
use omnishell_ui::{dpi_scale, empty_working_set, get_theme, init_win32_app, to_wide};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, EndPaint, InvalidateRect, SelectObject, SetBkColor, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, FF_SWISS, FW_NORMAL,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowTextW, LoadCursorW, PostQuitMessage, RegisterClassW, SendMessageW, SetWindowTextW,
    TranslateMessage, CW_USEDEFAULT, EN_CHANGE, ES_AUTOHSCROLL, IDC_ARROW, MSG, WM_COMMAND,
    WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP, WS_VISIBLE,
};

const IDC_SEARCH_EDIT: usize = 2001;
const IDC_INPUT_A: usize = 2002;
const IDC_INPUT_B: usize = 2003;
const IDC_INPUT_C: usize = 2004;
const WM_MOUSELEAVE: u32 = 0x02A3;

thread_local! {
    static HUB_STATE: RefCell<Option<HubState>> = const { RefCell::new(None) };
    static EDIT_BRUSH: RefCell<Option<(u32, isize)>> = const { RefCell::new(None) };
}

unsafe fn read_edit_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn pt_in_rect(rc: &RECT, pt: POINT) -> bool {
    pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom
}

unsafe extern "system" fn hub_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            HUB_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    layout_inputs(st, rc);
                }
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);

            let mem_dc = CreateCompatibleDC(hdc);
            let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
            let old_bmp = SelectObject(mem_dc, mem_bmp as _);

            HUB_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    paint_hub(mem_dc, rc, st);
                }
            });

            BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(mem_bmp as _);
            DeleteDC(mem_dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            let step = dpi_scale(hwnd, 48);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            HUB_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let prev = st.scroll_y;
                    if delta > 0 {
                        st.scroll_y = (st.scroll_y - step).max(0);
                    } else if delta < 0 {
                        st.scroll_y = (st.scroll_y + step).min(st.max_scroll);
                    }
                    if st.scroll_y != prev {
                        layout_inputs(st, rc);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let pt = POINT {
                x: (lp as i16) as i32,
                y: ((lp >> 16) as i16) as i32,
            };
            let (changed, need_track) = HUB_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let mut track = false;
                    if !st.tracking_leave {
                        st.tracking_leave = true;
                        track = true;
                    }
                    let new_hover = st.hits.iter().rposition(|h| pt_in_rect(&h.rect, pt));
                    if new_hover != st.hover_idx {
                        st.hover_idx = new_hover;
                        return (true, track);
                    }
                    return (false, track);
                }
                (false, false)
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
            if changed {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            let changed = HUB_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.tracking_leave = false;
                    if st.hover_idx.is_some() {
                        st.hover_idx = None;
                        return true;
                    }
                }
                false
            });
            if changed {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT {
                x: (lp as i16) as i32,
                y: ((lp >> 16) as i16) as i32,
            };
            let (a_hwnd, b_hwnd, c_hwnd, hit) = HUB_STATE.with(|cell| {
                let borrow = cell.borrow();
                if let Some(st) = borrow.as_ref() {
                    let target = st
                        .hits
                        .iter()
                        .rfind(|h| pt_in_rect(&h.rect, pt))
                        .map(|h| h.target.clone());
                    (st.input_a, st.input_b, st.input_c, target)
                } else {
                    (
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        None,
                    )
                }
            });
            if let Some(target) = hit {
                let a = read_edit_text(a_hwnd);
                let b = read_edit_text(b_hwnd);
                let c = read_edit_text(c_hwnd);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                HUB_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.handle_hit(target, &a, &b, &c);
                        layout_inputs(st, rc);
                    }
                });
                SetFocus(hwnd);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_COMMAND => {
            let id = wp & 0xFFFF;
            let code = ((wp >> 16) & 0xFFFF) as u32;
            if id == IDC_SEARCH_EDIT && code == EN_CHANGE {
                let q = read_edit_text(lp as HWND);
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rc);
                HUB_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.search = q;
                        st.scroll_y = 0;
                        layout_inputs(st, rc);
                    }
                });
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            let ctrl = (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            if ctrl && wp as u32 == 0x46 {
                HUB_STATE.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        if !st.search_edit.is_null() {
                            SetFocus(st.search_edit);
                        }
                    }
                });
            } else if wp as u16 == VK_ESCAPE {
                HUB_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if !st.search.is_empty() {
                            st.search.clear();
                            if !st.search_edit.is_null() {
                                SetWindowTextW(st.search_edit, to_wide("").as_ptr());
                            }
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                        }
                    }
                });
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let hdc = wp as windows_sys::Win32::Graphics::Gdi::HDC;
            let pal = HUB_STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|s| get_theme(&s.cfg.theme_id))
                    .unwrap_or_else(|| get_theme("slate_indigo"))
            });
            SetTextColor(hdc, pal.text);
            SetBkColor(hdc, pal.card);
            EDIT_BRUSH.with(|b| {
                let mut bm = b.borrow_mut();
                if let Some((col, br)) = *bm {
                    if col == pal.card {
                        return br as LRESULT;
                    }
                    DeleteObject(br as _);
                }
                let br = CreateSolidBrush(pal.card) as isize;
                *bm = Some((pal.card, br));
                br as LRESULT
            })
        }
        WM_DESTROY => {
            EDIT_BRUSH.with(|b| {
                if let Some((_, br)) = b.borrow_mut().take() {
                    DeleteObject(br as _);
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn run_hub(initial_page: HubPage) {
    init_win32_app();
    let state = HubState::new(initial_page);
    if is_test_mode() {
        let _ = get_theme(&state.cfg.theme_id);
        let _ = state.page.title();
        return;
    }

    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls_name = to_wide("OmniShellHubCls");
        RegisterClassW(&WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(hub_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
        });

        let w = dpi_scale(std::ptr::null_mut(), 980);
        let h = dpi_scale(std::ptr::null_mut(), 640);
        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            to_wide("OmniShell Settings & Control Hub").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );

        let edit_cls = to_wide("EDIT");
        let make_edit = |id: usize, visible: bool| -> HWND {
            let flags = WS_CHILD
                | WS_BORDER
                | WS_TABSTOP
                | (ES_AUTOHSCROLL as u32)
                | if visible { WS_VISIBLE } else { 0 };
            let ed = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                to_wide("").as_ptr(),
                flags,
                0,
                0,
                100,
                22,
                hwnd,
                id as _,
                hinst,
                std::ptr::null(),
            );
            let face = to_wide("Segoe UI");
            let font = CreateFontW(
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
            );
            SendMessageW(ed, 0x0030 /* WM_SETFONT */, font as WPARAM, 1);
            ed
        };

        let search_edit = make_edit(IDC_SEARCH_EDIT, true);
        let input_a = make_edit(IDC_INPUT_A, false);
        let input_b = make_edit(IDC_INPUT_B, false);
        let input_c = make_edit(IDC_INPUT_C, false);

        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        HUB_STATE.with(|cell| {
            let mut st = state;
            st.hwnd = hwnd;
            st.search_edit = search_edit;
            st.input_a = input_a;
            st.input_b = input_b;
            st.input_c = input_c;
            layout_inputs(&st, rc);
            *cell.borrow_mut() = Some(st);
        });

        InvalidateRect(hwnd, std::ptr::null(), 0);
        empty_working_set();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
