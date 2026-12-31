use std::cell::RefCell;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    IsIconic, IsWindow, KillTimer, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer,
    ShowWindow, TranslateMessage, HTCAPTION, MSG, SW_RESTORE, WNDCLASSW, WM_DESTROY,
    WM_KEYDOWN, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCRBUTTONUP, WM_SIZE, WM_TIMER,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::filter::{clamp_to_work_area, fit_aspect_ratio};

const TIMER_MONITOR_ID: usize = 1;
const TIMER_SELFTEST_CLOSE_ID: usize = 2;

struct PipState {
    source_hwnd: HWND,
    thumb_handle: isize,
    last_minimized: bool,
    selftest: bool,
}

thread_local! {
    static PIP_STATE: RefCell<Option<PipState>> = const { RefCell::new(None) };
}

pub struct DwmSelfTestResult {
    pub src_width: i32,
    pub src_height: i32,
    pub pip_width: i32,
    pub pip_height: i32,
    pub source_minimized: bool,
}

pub fn run_dwm_selftest(source_hwnd_raw: isize) -> windows::core::Result<DwmSelfTestResult> {
    let source_hwnd = HWND(source_hwnd_raw as *mut core::ffi::c_void);
    let src_size = run_pip_internal(source_hwnd, true)?;
    Ok(src_size)
}

pub fn run_pip_interactive(source_hwnd_raw: isize) -> windows::core::Result<()> {
    let source_hwnd = HWND(source_hwnd_raw as *mut core::ffi::c_void);
    println!("Opening live DWM Thumbnail PiP:");
    println!("  - Drag anywhere to move");
    println!("  - Double-click to focus original window (Mode B)");
    println!("  - Right-click or press Esc to close PiP (source stays open)");
    let _ = run_pip_internal(source_hwnd, false)?;
    Ok(())
}

fn run_pip_internal(source_hwnd: HWND, selftest: bool) -> windows::core::Result<DwmSelfTestResult> {
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("KoDeskPhase0DwmPip");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(pip_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let dest_hwnd = CreateWindowExW(
            ex_style,
            class_name,
            w!("KoDesk PiP Spike"),
            WS_POPUP | WS_VISIBLE,
            40,
            40,
            420,
            260,
            None,
            None,
            hinstance,
            None,
        )?;

        let thumb_handle = match DwmRegisterThumbnail(dest_hwnd, source_hwnd) {
            Ok(h) => h,
            Err(e) => {
                let _ = DestroyWindow(dest_hwnd);
                return Err(e);
            }
        };

        let src_size: SIZE = DwmQueryThumbnailSourceSize(thumb_handle).unwrap_or(SIZE {
            cx: 420,
            cy: 260,
        });
        let (pip_w, pip_h) = fit_aspect_ratio(src_size.cx, src_size.cy, 420);
        let (pos_x, pos_y) = clamp_to_work_area(40, 40, pip_w, pip_h, 0, 0, 1920, 1040);

        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
            dest_hwnd,
            windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST,
            pos_x,
            pos_y,
            pip_w,
            pip_h,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
        );

        let source_minimized = IsIconic(source_hwnd).as_bool();

        PIP_STATE.with(|s| {
            *s.borrow_mut() = Some(PipState {
                source_hwnd,
                thumb_handle,
                last_minimized: source_minimized,
                selftest,
            });
        });

        update_thumbnail_dest(dest_hwnd, thumb_handle);
        let _ = SetTimer(dest_hwnd, TIMER_MONITOR_ID, 250, None);
        if selftest {
            let _ = SetTimer(dest_hwnd, TIMER_SELFTEST_CLOSE_ID, 1200, None);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        Ok(DwmSelfTestResult {
            src_width: src_size.cx,
            src_height: src_size.cy,
            pip_width: pip_w,
            pip_height: pip_h,
            source_minimized,
        })
    }
}

unsafe fn update_thumbnail_dest(dest_hwnd: HWND, thumb_handle: isize) {
    let mut rc = RECT::default();
    if GetClientRect(dest_hwnd, &mut rc).is_err() {
        return;
    }
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_VISIBLE
            | DWM_TNP_RECTDESTINATION
            | DWM_TNP_OPACITY
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: rc,
        rcSource: RECT::default(),
        opacity: 255,
        fVisible: true.into(),
        fSourceClientAreaOnly: false.into(),
    };
    let _ = DwmUpdateThumbnailProperties(thumb_handle, &props);
}

unsafe extern "system" fn pip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTCAPTION as isize),
        WM_NCLBUTTONDBLCLK => {
            let source = PIP_STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd));
            if let Some(src) = source {
                if IsWindow(src).as_bool() {
                    if IsIconic(src).as_bool() {
                        let _ = ShowWindow(src, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(src);
                }
            }
            LRESULT(0)
        }
        WM_NCRBUTTONUP => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 == VK_ESCAPE.0 as usize {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let thumb = PIP_STATE.with(|s| s.borrow().as_ref().map(|st| st.thumb_handle));
            if let Some(t) = thumb {
                update_thumbnail_dest(hwnd, t);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_SELFTEST_CLOSE_ID {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            if wparam.0 == TIMER_MONITOR_ID {
                let mut should_close = false;
                PIP_STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        if !IsWindow(st.source_hwnd).as_bool() {
                            if !st.selftest {
                                println!("Source window closed — closing PiP cleanly.");
                            }
                            should_close = true;
                        } else {
                            let minimized = IsIconic(st.source_hwnd).as_bool();
                            if minimized != st.last_minimized && !st.selftest {
                                if minimized {
                                    println!("Source window minimized (live frames suspended).");
                                } else {
                                    println!("Source window restored (live frames resumed).");
                                }
                            }
                            st.last_minimized = minimized;
                        }
                    }
                });
                if should_close {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_MONITOR_ID);
            let _ = KillTimer(hwnd, TIMER_SELFTEST_CLOSE_ID);
            PIP_STATE.with(|s| {
                if let Some(st) = s.borrow_mut().take() {
                    let _ = DwmUnregisterThumbnail(st.thumb_handle);
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
