use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::{mpsc, Arc};
use std::thread;

use windows::core::w;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWA_EXTENDED_FRAME_BOUNDS,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, InvalidateRect, LineTo, MoveToEx, ScreenToClient, SelectObject, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_DONTCARE, FW_MEDIUM,
    FW_NORMAL, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    IsWindowEnabled, ReleaseCapture, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_D, VK_ESCAPE, VK_LWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, EnumChildWindows, GetClassNameW, GetClientRect, GetCursorPos,
    GetGUIThreadInfo, GetMessageW, GetWindowRect, GetWindowThreadProcessId, IsChild, IsIconic,
    IsWindow, IsWindowVisible, KillTimer, PostMessageW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, ShowWindowAsync,
    TrackPopupMenu, TranslateMessage, WindowFromPoint, CS_DBLCLKS, GUITHREADINFO, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, HWND_BOTTOM, HWND_TOPMOST, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE, SW_SHOWNA, SW_SHOWNOACTIVATE,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WNDCLASSW, WM_APP, WM_CHAR, WM_DESTROY, WM_ERASEBKGND,
    WM_HSCROLL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
    WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_SIZING, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT,
    WMSZ_LEFT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WM_TIMER, WM_VSCROLL, WS_CLIPCHILDREN,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::platform::windows::filter::{clamp_to_work_area, fit_aspect_ratio};
use crate::platform::windows::monitors::primary_monitor_work_area;
use crate::platform::windows::pip_wgc::WgcRenderer;

pub const HEADER_HEIGHT: i32 = 28;
const BTN_WIDTH: i32 = 28;
const WM_PIP_CMD: u32 = WM_APP + 42;
const WM_PIP_FRAME: u32 = WM_APP + 43;
const TIMER_MONITOR_ID: usize = 1;
const TIMER_WGC_PUMP_ID: usize = 2;

const WHEEL_STEP: i32 = 120;
const MK_SHIFT_FLAG: usize = 0x0004;
const SB_LINE_PREV: usize = 0; // SB_LINEUP / SB_LINELEFT
const SB_LINE_NEXT: usize = 1; // SB_LINEDOWN / SB_LINERIGHT

const MENU_INTERACTIVE: u32 = 1000;
const MENU_FOCUS: u32 = 1001;
const MENU_RESTORE_BEHIND: u32 = 1002;
const MENU_COMPACT: u32 = 1003;
const MENU_EXPANDED: u32 = 1004;
const MENU_LOCK: u32 = 1005;
const MENU_OPACITY_100: u32 = 1006;
const MENU_OPACITY_85: u32 = 1007;
const MENU_OPACITY_65: u32 = 1008;
const MENU_CLOSE: u32 = 1009;
const MENU_SHOW_DESKTOP: u32 = 1010;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderHit {
    None,
    Drag,
    ShowDesktop,
    Interactive,
    Focus,
    ResizePreset,
    Close,
}

/// Pure, unit-tested hit test for the 28px PiP header bar (5 button slots on the right).
pub fn hit_test_header(x: i32, y: i32, width: i32) -> HeaderHit {
    if y < 0 || y >= HEADER_HEIGHT || x < 0 || x >= width {
        return HeaderHit::None;
    }
    if x >= width - BTN_WIDTH {
        HeaderHit::Close
    } else if x >= width - BTN_WIDTH * 2 {
        HeaderHit::ResizePreset
    } else if x >= width - BTN_WIDTH * 3 {
        HeaderHit::Focus
    } else if x >= width - BTN_WIDTH * 4 {
        HeaderHit::Interactive
    } else if x >= width - BTN_WIDTH * 5 {
        HeaderHit::ShowDesktop
    } else {
        HeaderHit::Drag
    }
}

/// Compute the DWM/WGC video destination rectangle below the header bar.
pub fn thumbnail_dest_rect(client_w: i32, client_h: i32) -> (i32, i32, i32, i32) {
    let top = HEADER_HEIGHT.min(client_h.max(0));
    (0, top, client_w.max(0), client_h.max(top))
}

/// Map a click inside the PiP video body (below HEADER_HEIGHT) into source client coordinates.
pub fn map_pip_to_source_client(
    pip_x: i32,
    pip_y: i32,
    pip_w: i32,
    pip_h: i32,
    src_w: i32,
    src_h: i32,
) -> Option<(i32, i32)> {
    let content_h = pip_h - HEADER_HEIGHT;
    if pip_w <= 0 || content_h <= 0 || src_w <= 0 || src_h <= 0 {
        return None;
    }
    if pip_x < 0 || pip_x >= pip_w || pip_y < HEADER_HEIGHT || pip_y >= pip_h {
        return None;
    }
    let rel_x = pip_x as f64 / pip_w as f64;
    let rel_y = (pip_y - HEADER_HEIGHT) as f64 / content_h as f64;
    let sx = (rel_x * src_w as f64).round().clamp(0.0, (src_w - 1) as f64) as i32;
    let sy = (rel_y * src_h as f64).round().clamp(0.0, (src_h - 1) as f64) as i32;
    Some((sx, sy))
}

/// Pure check deciding whether the WGC child surface should be visible.
pub fn should_show_wgc_surface(visible: bool, is_minimized: bool, has_first_frame: bool) -> bool {
    visible && !is_minimized && has_first_frame
}

/// Map a click inside the PiP video body into screen coordinates within the captured source rect.
#[allow(clippy::too_many_arguments)]
pub fn map_pip_to_screen_point(
    pip_x: i32,
    pip_y: i32,
    pip_w: i32,
    pip_h: i32,
    src_left: i32,
    src_top: i32,
    src_right: i32,
    src_bottom: i32,
) -> Option<(i32, i32)> {
    let (ox, oy) = map_pip_to_source_client(
        pip_x,
        pip_y,
        pip_w,
        pip_h,
        src_right - src_left,
        src_bottom - src_top,
    )?;
    Some((src_left + ox, src_top + oy))
}

/// Chromium and Electron apps ignore synthetic background PostMessage mouse clicks when unfocused,
/// so Interactive Mode briefly activates them to deliver a real mapped click.
#[allow(dead_code)]
pub fn requires_foreground_click_assist(process_name: &str) -> bool {
    let lower = process_name.to_lowercase();
    for needle in [
        "opera", "chrome", "msedge", "brave", "vivaldi", "arc", "code", "cursor", "codex",
        "electron",
    ] {
        if lower.contains(needle) {
            return true;
        }
    }
    false
}

/// Returns true for Chromium / Electron top-level or render-widget window classes.
pub fn is_chromium_class_name(class_name: &str) -> bool {
    class_name.starts_with("Chrome_WidgetWin_") || class_name == "Chrome_RenderWidgetHostHWND"
}

/// Accumulate wheel delta (including precision touchpad sub-120 deltas) into discrete scroll steps.
pub fn accumulate_wheel_steps(accum: &mut i32, delta: i32) -> i32 {
    if delta == 0 {
        return 0;
    }
    if (*accum > 0 && delta < 0) || (*accum < 0 && delta > 0) {
        *accum = 0;
    }
    *accum += delta;
    let steps = (*accum / WHEEL_STEP).clamp(-6, 6);
    *accum -= steps * WHEEL_STEP;
    steps
}

/// Pack signed 2D coordinates into a Win32 LPARAM.
pub fn pack_lparam_point(x: i32, y: i32) -> LPARAM {
    LPARAM((((y as u16 as u32) << 16) | (x as u16 as u32)) as usize as isize)
}

/// Pure hit test for all 8 PiP window resize edges and corners.
/// Top-right corner stays compact (8×8px) so the 28×28 header Close button remains easy to click.
pub fn hit_test_resize_border(
    x: i32,
    y: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) -> u32 {
    const EDGE: i32 = 6;
    const CORNER_BOTTOM: i32 = 12;
    const CORNER_TL_X: i32 = 10;
    const CORNER_TR_X: i32 = 8;
    const CORNER_TOP_Y: i32 = 8;

    let near_left = x < left + EDGE;
    let near_right = x >= right - EDGE;
    let near_top = y < top + EDGE;
    let near_bottom = y >= bottom - EDGE;

    if x < left + CORNER_TL_X && y < top + CORNER_TOP_Y {
        HTTOPLEFT
    } else if x >= right - CORNER_TR_X && y < top + CORNER_TOP_Y {
        HTTOPRIGHT
    } else if x < left + CORNER_BOTTOM && y >= bottom - CORNER_BOTTOM {
        HTBOTTOMLEFT
    } else if x >= right - CORNER_BOTTOM && y >= bottom - CORNER_BOTTOM {
        HTBOTTOMRIGHT
    } else if near_left {
        HTLEFT
    } else if near_right {
        HTRIGHT
    } else if near_top {
        HTTOP
    } else if near_bottom {
        HTBOTTOM
    } else {
        HTCLIENT
    }
}

/// Constrain a WM_SIZING rectangle to the source aspect ratio while anchoring the opposite edge.
pub fn constrain_sizing_rect(
    edge: u32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    aspect_ratio: f64,
) -> (i32, i32, i32, i32) {
    let ar = if aspect_ratio.is_finite() && aspect_ratio > 0.05 {
        aspect_ratio
    } else {
        0.5625
    };
    let calc_h = |w: i32| ((w as f64) * ar).round().max(110.0) as i32 + HEADER_HEIGHT;

    if edge == WMSZ_TOP || edge == WMSZ_BOTTOM {
        let content_h = (bottom - top - HEADER_HEIGHT).max(110);
        let w = ((content_h as f64) / ar).round().clamp(240.0, 1280.0) as i32;
        let h = calc_h(w);
        if edge == WMSZ_TOP {
            (left, bottom - h, left + w, bottom)
        } else {
            (left, top, left + w, top + h)
        }
    } else {
        let w = (right - left).clamp(240, 1280);
        let h = calc_h(w);
        let new_left = if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
            right - w
        } else {
            left
        };
        let new_right = new_left + w;
        let new_top = if matches!(edge, WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
            bottom - h
        } else {
            top
        };
        let new_bottom = new_top + h;
        (new_left, new_top, new_right, new_bottom)
    }
}

#[derive(Debug, Clone)]
pub enum PipCommand {
    SetWidth(i32),
    SetOpacity(f64),
    SetLocked(bool),
    SetInteractive(bool),
    SetVisible(bool),
    FocusSource,
    RestoreBehind,
    Close,
}

pub struct PipWindowHandle {
    hwnd_raw: isize,
    cmd_tx: mpsc::Sender<PipCommand>,
}

impl PipWindowHandle {
    pub fn send(&self, cmd: PipCommand) -> Result<(), String> {
        self.cmd_tx
            .send(cmd)
            .map_err(|_| "PiP session already closed".to_string())?;
        unsafe {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if IsWindow(hwnd).as_bool() {
                let _ = PostMessageW(hwnd, WM_PIP_CMD, WPARAM(0), LPARAM(0));
            }
        }
        Ok(())
    }
}

struct WindowState {
    source_hwnd: HWND,
    thumb_handle: Option<isize>,
    wgc: Option<WgcRenderer>,
    #[allow(dead_code)]
    process_name: String,
    title: String,
    aspect_ratio: f64,
    last_src_size: (i32, i32),
    opacity: f64,
    locked: bool,
    interactive: bool,
    visible: bool,
    cmd_rx: mpsc::Receiver<PipCommand>,
    on_event: Arc<dyn Fn(&str, bool) + Send + Sync>,
    last_minimized: bool,
    has_first_frame: bool,
    pending_bury_after_restore: bool,
    wheel_accum_x: i32,
    wheel_accum_y: i32,
}

thread_local! {
    static STATE: RefCell<Option<WindowState>> = const { RefCell::new(None) };
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_dwm_pip_window(
    source_hwnd_raw: isize,
    process_name: String,
    title: String,
    requested_engine: String,
    initial_width: i32,
    initial_opacity: f64,
    initial_locked: bool,
    offset_index: i32,
    on_event: Arc<dyn Fn(&str, bool) + Send + Sync>,
) -> Result<(PipWindowHandle, i32, i32, bool, String, Option<String>), String> {
    let (ready_tx, ready_rx) =
        mpsc::channel::<Result<(isize, i32, i32, bool, String, Option<String>), String>>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<PipCommand>();

    thread::spawn(move || unsafe {
        let source_hwnd = HWND(source_hwnd_raw as *mut c_void);
        if !IsWindow(source_hwnd).as_bool() {
            let _ = ready_tx.send(Err("Source window is no longer open.".to_string()));
            return;
        }

        let hinstance = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready_tx.send(Err(e.to_string()));
                return;
            }
        };

        let class_name = w!("KoDeskDwmPipWindowV3");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(pip_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let dest_hwnd = match CreateWindowExW(
            ex_style,
            class_name,
            w!("KoDesk PiP"),
            WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
            40,
            40,
            initial_width.max(240),
            240,
            None,
            None,
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready_tx.send(Err(e.to_string()));
                return;
            }
        };

        let is_min = IsIconic(source_hwnd).as_bool();
        let mut active_engine = "dwm".to_string();
        let mut fallback_reason: Option<String> = None;
        let mut wgc_opt: Option<WgcRenderer> = None;
        let mut thumb_opt: Option<isize> = None;
        let mut valid_src = (1280, 720);

        if requested_engine == "wgc" {
            let (content_w_init, content_h_init) = fit_aspect_ratio(1280, 720, initial_width);
            match WgcRenderer::new(
                dest_hwnd,
                source_hwnd,
                0,
                HEADER_HEIGHT,
                content_w_init,
                content_h_init,
                WM_PIP_FRAME,
            ) {
                Ok(renderer) => {
                    let (sw, sh) = renderer.source_size();
                    if !is_min && sw > 200 && sh > 100 {
                        valid_src = (sw, sh);
                    }
                    wgc_opt = Some(renderer);
                    active_engine = "wgc".to_string();
                }
                Err(e) => {
                    eprintln!("WGC failed, falling back to DWM: {e}");
                    fallback_reason = Some(e);
                }
            }
        }

        if wgc_opt.is_none() {
            let thumb_handle = match DwmRegisterThumbnail(dest_hwnd, source_hwnd) {
                Ok(t) => t,
                Err(e) => {
                    let _ = DestroyWindow(dest_hwnd);
                    let _ = ready_tx.send(Err(format!("DWM Thumbnail failed: {}", e)));
                    return;
                }
            };
            let src_size: SIZE = DwmQueryThumbnailSourceSize(thumb_handle).unwrap_or(SIZE {
                cx: 1280,
                cy: 720,
            });
            if !is_min && src_size.cx > 200 && src_size.cy > 100 {
                valid_src = (src_size.cx, src_size.cy);
            }
            thumb_opt = Some(thumb_handle);
        }

        let (content_w, content_h) = fit_aspect_ratio(valid_src.0, valid_src.1, initial_width);
        let pip_w = content_w;
        let pip_h = content_h + HEADER_HEIGHT;
        let aspect_ratio = if content_w > 0 {
            content_h as f64 / content_w as f64
        } else {
            9.0 / 16.0
        };

        let (wl, wt, wr, wb) = primary_monitor_work_area();
        let default_x = wr - pip_w - 24 - (offset_index * 28);
        let default_y = wb - pip_h - 24 - (offset_index * 28);
        let (px, py) = clamp_to_work_area(default_x, default_y, pip_w, pip_h, wl, wt, wr, wb);
        let _ = SetWindowPos(dest_hwnd, HWND_TOPMOST, px, py, pip_w, pip_h, SWP_NOACTIVATE);

        let has_first_frame = wgc_opt.is_none();
        if let Some(ref mut wgc) = wgc_opt {
            wgc.resize(0, HEADER_HEIGHT, content_w, content_h);
            wgc.set_visible(false);
        }

        let opacity = initial_opacity.clamp(0.3, 1.0);
        let using_wgc = wgc_opt.is_some();

        STATE.with(|s| {
            *s.borrow_mut() = Some(WindowState {
                source_hwnd,
                thumb_handle: thumb_opt,
                wgc: wgc_opt,
                process_name,
                title,
                aspect_ratio,
                last_src_size: valid_src,
                opacity,
                locked: initial_locked,
                interactive: false,
                visible: true,
                cmd_rx,
                on_event: on_event.clone(),
                last_minimized: is_min,
                has_first_frame,
                pending_bury_after_restore: is_min,
                wheel_accum_x: 0,
                wheel_accum_y: 0,
            });
        });

        if is_min {
            restore_source_behind(source_hwnd);
            let _ = SetWindowPos(
                dest_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }

        if let Some(t) = thumb_opt {
            apply_thumbnail(dest_hwnd, t, opacity, !is_min);
        }
        let _ = InvalidateRect(dest_hwnd, None, true);
        let _ = SetTimer(dest_hwnd, TIMER_MONITOR_ID, 250, None);
        if using_wgc {
            let _ = SetTimer(dest_hwnd, TIMER_WGC_PUMP_ID, 33, None);
        }
        let _ = ready_tx.send(Ok((
            dest_hwnd.0 as isize,
            pip_w,
            pip_h,
            is_min,
            active_engine,
            fallback_reason,
        )));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });

    let (hwnd_raw, width, height, is_min, active_engine, fallback_reason) = ready_rx
        .recv()
        .map_err(|_| "Failed to start PiP window thread.".to_string())??;

    Ok((
        PipWindowHandle { hwnd_raw, cmd_tx },
        width,
        height,
        is_min,
        active_engine,
        fallback_reason,
    ))
}

unsafe fn apply_thumbnail(dest_hwnd: HWND, thumb_handle: isize, opacity: f64, visible: bool) {
    let mut rc = RECT::default();
    if GetClientRect(dest_hwnd, &mut rc).is_err() {
        return;
    }
    let (left, top, right, bottom) = thumbnail_dest_rect(rc.right - rc.left, rc.bottom - rc.top);
    let props = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_VISIBLE
            | DWM_TNP_RECTDESTINATION
            | DWM_TNP_OPACITY
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: RECT {
            left,
            top,
            right,
            bottom,
        },
        rcSource: RECT::default(),
        opacity: (opacity.clamp(0.3, 1.0) * 255.0).round() as u8,
        fVisible: visible.into(),
        fSourceClientAreaOnly: false.into(),
    };
    let _ = DwmUpdateThumbnailProperties(thumb_handle, &props);
}

unsafe fn resize_to_width(hwnd: HWND, target_w: i32, aspect_ratio: f64) {
    let w = target_w.clamp(240, 1280);
    let h = ((w as f64) * aspect_ratio).round().max(110.0) as i32 + HEADER_HEIGHT;
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE);
}

unsafe fn focus_source(hwnd: HWND) {
    if IsWindow(hwnd).as_bool() {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

unsafe fn restore_source_behind(hwnd: HWND) {
    if IsWindow(hwnd).as_bool() && IsIconic(hwnd).as_bool() {
        let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
}

unsafe fn toggle_show_desktop(pip_hwnd: HWND) {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LWIN,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_D,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_D,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LWIN,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    let _ = SetWindowPos(
        pip_hwnd,
        HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
    );
}

unsafe fn toggle_interactive(hwnd: HWND) {
    let next_cb = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                st.interactive = !st.interactive;
                if !st.interactive {
                    st.wheel_accum_x = 0;
                    st.wheel_accum_y = 0;
                }
                return Some((st.on_event.clone(), st.interactive));
            }
        }
        None
    });
    if let Some((_, true)) = next_cb {
        let _ = SetForegroundWindow(hwnd);
    }
    let _ = InvalidateRect(hwnd, None, true);
    if let Some((cb, val)) = next_cb {
        cb("interactive", val);
    }
}

unsafe fn set_interactive(hwnd: HWND, enabled: bool) {
    let cb_opt = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                if st.interactive != enabled {
                    st.interactive = enabled;
                    if !enabled {
                        st.wheel_accum_x = 0;
                        st.wheel_accum_y = 0;
                    }
                    return Some((st.on_event.clone(), enabled));
                }
            }
        }
        None
    });
    if let Some((_, true)) = cb_opt {
        let _ = SetForegroundWindow(hwnd);
    }
    let _ = InvalidateRect(hwnd, None, true);
    if let Some((cb, val)) = cb_opt {
        cb("interactive", val);
    }
}

unsafe fn source_capture_rect(src: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    if DwmGetWindowAttribute(
        src,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut rect as *mut RECT as *mut c_void,
        std::mem::size_of::<RECT>() as u32,
    )
    .is_ok()
        && rect.right > rect.left
        && rect.bottom > rect.top
    {
        return Some(rect);
    }
    if GetWindowRect(src, &mut rect).is_ok() && rect.right > rect.left && rect.bottom > rect.top {
        return Some(rect);
    }
    None
}

unsafe fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, &mut buf);
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

struct ChildHitSearch {
    pt: POINT,
    prefer_chrome_render_host: bool,
    best: Option<(HWND, i64)>,
    chrome_render_host: Option<HWND>,
}

unsafe extern "system" fn enum_child_hit_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut ChildHitSearch);
    if !IsWindowVisible(hwnd).as_bool() || !IsWindowEnabled(hwnd).as_bool() {
        return BOOL(1);
    }
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err() {
        return BOOL(1);
    }
    let pt = search.pt;
    if pt.x < rc.left || pt.x >= rc.right || pt.y < rc.top || pt.y >= rc.bottom {
        return BOOL(1);
    }

    let cls = window_class_name(hwnd);
    if cls == "Chrome_RenderWidgetHostHWND" {
        if search.prefer_chrome_render_host {
            search.chrome_render_host = Some(hwnd);
            return BOOL(0);
        }
        // Chrome_RenderWidgetHostHWND is HTTRANSPARENT for clicks and drops WM_LBUTTONDOWN;
        // skipping it lets clicks route to Chrome_WidgetWin_1 (the root window).
        return BOOL(1);
    }

    let area = (rc.right - rc.left) as i64 * (rc.bottom - rc.top) as i64;
    if search.best.map_or(true, |(_, best_area)| area < best_area) {
        search.best = Some((hwnd, area));
    }
    BOOL(1)
}

unsafe fn resolve_child_hwnd_at_screen_pt(
    root: HWND,
    screen_pt: POINT,
    prefer_chrome_render_host: bool,
) -> HWND {
    let mut search = ChildHitSearch {
        pt: screen_pt,
        prefer_chrome_render_host,
        best: None,
        chrome_render_host: None,
    };
    let _ = EnumChildWindows(
        root,
        Some(enum_child_hit_proc),
        LPARAM(&mut search as *mut ChildHitSearch as isize),
    );
    if prefer_chrome_render_host {
        if let Some(rwh) = search.chrome_render_host {
            return rwh;
        }
    }
    search.best.map(|(h, _)| h).unwrap_or(root)
}

unsafe fn resolve_keyboard_target_hwnd(root: HWND) -> HWND {
    let tid = GetWindowThreadProcessId(root, None);
    if tid != 0 {
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut info).is_ok() {
            let focus = info.hwndFocus;
            if !focus.is_invalid()
                && IsWindow(focus).as_bool()
                && (focus == root || IsChild(root, focus).as_bool())
            {
                if window_class_name(focus) == "Chrome_RenderWidgetHostHWND" {
                    return root;
                }
                return focus;
            }
        }
    }
    root
}

unsafe fn forward_click_to_source(pip_hwnd: HWND, pip_x: i32, pip_y: i32, is_down: bool) {
    let Some(src) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
    }) else {
        return;
    };
    if !IsWindow(src).as_bool() || IsIconic(src).as_bool() {
        return;
    }

    let mut pip_rc = RECT::default();
    if GetClientRect(pip_hwnd, &mut pip_rc).is_err() {
        return;
    }
    let Some(src_rc) = source_capture_rect(src) else {
        return;
    };
    let Some((screen_x, screen_y)) = map_pip_to_screen_point(
        pip_x,
        pip_y,
        pip_rc.right - pip_rc.left,
        pip_rc.bottom - pip_rc.top,
        src_rc.left,
        src_rc.top,
        src_rc.right,
        src_rc.bottom,
    ) else {
        return;
    };

    let target_screen_pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    let target_hwnd = resolve_child_hwnd_at_screen_pt(src, target_screen_pt, false);
    let mut client_pt = target_screen_pt;
    let _ = ScreenToClient(target_hwnd, &mut client_pt);

    let lp = LPARAM(((client_pt.y & 0xffff) << 16 | (client_pt.x & 0xffff)) as isize);
    if is_down {
        let _ = PostMessageW(target_hwnd, WM_MOUSEMOVE, WPARAM(0), lp);
        let _ = PostMessageW(target_hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
    } else {
        let _ = PostMessageW(target_hwnd, WM_LBUTTONUP, WPARAM(0), lp);
    }
}

unsafe fn is_point_occluded_for_window(root: HWND, screen_pt: POINT) -> bool {
    let hit = WindowFromPoint(screen_pt);
    if hit.is_invalid() {
        return true;
    }
    !(hit == root || IsChild(root, hit).as_bool())
}

unsafe fn forward_wheel_to_source(pip_hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    let Some(src) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
    }) else {
        return;
    };
    if !IsWindow(src).as_bool() || IsIconic(src).as_bool() {
        return;
    }

    let screen_x = (lparam.0 & 0xffff) as i16 as i32;
    let screen_y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    let _ = ScreenToClient(pip_hwnd, &mut pt);

    let mut pip_rc = RECT::default();
    if GetClientRect(pip_hwnd, &mut pip_rc).is_err() {
        return;
    }
    let Some(src_rc) = source_capture_rect(src) else {
        return;
    };
    let Some((target_x, target_y)) = map_pip_to_screen_point(
        pt.x,
        pt.y,
        pip_rc.right - pip_rc.left,
        pip_rc.bottom - pip_rc.top,
        src_rc.left,
        src_rc.top,
        src_rc.right,
        src_rc.bottom,
    ) else {
        return;
    };

    let target_screen_pt = POINT {
        x: target_x,
        y: target_y,
    };
    let target_hwnd = resolve_child_hwnd_at_screen_pt(src, target_screen_pt, true);
    let is_chromium = is_chromium_class_name(&window_class_name(src))
        || is_chromium_class_name(&window_class_name(target_hwnd));
    let occluded = is_point_occluded_for_window(src, target_screen_pt);

    if is_chromium && occluded {
        let delta = ((wparam.0 >> 16) as u16 as i16) as i32;
        let is_horizontal = msg == WM_MOUSEHWHEEL || (wparam.0 & MK_SHIFT_FLAG) != 0;
        let steps = STATE.with(|s| {
            if let Ok(mut guard) = s.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    return if is_horizontal {
                        accumulate_wheel_steps(&mut st.wheel_accum_x, delta)
                    } else {
                        accumulate_wheel_steps(&mut st.wheel_accum_y, delta)
                    };
                }
            }
            0
        });
        if steps != 0 {
            if is_horizontal {
                let sb_cmd = if msg == WM_MOUSEHWHEEL {
                    if steps > 0 {
                        SB_LINE_NEXT
                    } else {
                        SB_LINE_PREV
                    }
                } else if steps > 0 {
                    SB_LINE_PREV
                } else {
                    SB_LINE_NEXT
                };
                for _ in 0..steps.abs() {
                    let _ = PostMessageW(target_hwnd, WM_HSCROLL, WPARAM(sb_cmd), LPARAM(0));
                }
            } else {
                let sb_cmd = if steps > 0 {
                    SB_LINE_PREV
                } else {
                    SB_LINE_NEXT
                };
                for _ in 0..steps.abs() {
                    let _ = PostMessageW(target_hwnd, WM_VSCROLL, WPARAM(sb_cmd), LPARAM(0));
                }
            }
        }
    } else {
        let lp = pack_lparam_point(target_screen_pt.x, target_screen_pt.y);
        let _ = PostMessageW(target_hwnd, msg, wparam, lp);
    }
}

unsafe fn forward_key_to_source(msg: u32, wparam: WPARAM, lparam: LPARAM) {
    let Some(src) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
    }) else {
        return;
    };
    if IsWindow(src).as_bool() && !IsIconic(src).as_bool() {
        let target_hwnd = resolve_keyboard_target_hwnd(src);
        let _ = PostMessageW(target_hwnd, msg, wparam, lparam);
    }
}

unsafe fn paint_pip_window(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    let (title, is_min, locked, interactive, has_wgc, has_first_frame) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| {
                g.as_ref().map(|st| {
                    (
                        st.title.clone(),
                        st.last_minimized,
                        st.locked,
                        st.interactive,
                        st.wgc.is_some(),
                        st.has_first_frame,
                    )
                })
            })
            .unwrap_or_else(|| ("PiP".to_string(), false, false, false, false, true))
    });

    // Only fill header when WGC child surface is active, unminimized, and has presented a frame.
    let fill_rc = if has_wgc && !is_min && has_first_frame {
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: HEADER_HEIGHT,
        }
    } else {
        rc
    };
    let bg_color = if interactive {
        COLORREF(0x00ff840a) // Apple System Blue #0A84FF in BGR
    } else {
        COLORREF(0x001d1818) // #18181d in BGR
    };
    let bg_brush = CreateSolidBrush(bg_color);
    let _ = FillRect(hdc, &fill_rc, bg_brush);
    let _ = DeleteObject(bg_brush);

    // If minimized or waiting for first frame while interactive, paint the body dark instead of blue.
    if interactive && (is_min || (has_wgc && !has_first_frame)) {
        let body_rc = RECT {
            left: 0,
            top: HEADER_HEIGHT,
            right: w,
            bottom: h,
        };
        let dark_brush = CreateSolidBrush(COLORREF(0x001d1818));
        let _ = FillRect(hdc, &body_rc, dark_brush);
        let _ = DeleteObject(dark_brush);
    }

    // Header subtle bottom divider
    let pen = CreatePen(
        PS_SOLID,
        1,
        if interactive {
            COLORREF(0x00e07000)
        } else {
            COLORREF(0x00362e2e)
        },
    );
    let old_pen = SelectObject(hdc, pen);
    let _ = MoveToEx(hdc, 0, HEADER_HEIGHT - 1, None);
    let _ = LineTo(hdc, w, HEADER_HEIGHT - 1);
    let _ = SelectObject(hdc, old_pen);
    let _ = DeleteObject(pen);

    let font = CreateFontW(
        -12,
        0,
        0,
        0,
        FW_MEDIUM.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        0,
        CLEARTYPE_QUALITY.0 as u32,
        DEFAULT_PITCH.0 as u32 | FF_DONTCARE.0 as u32,
        w!("Segoe UI"),
    );
    let old_font = SelectObject(hdc, font);
    let _ = SetBkMode(hdc, TRANSPARENT);
    let _ = SetTextColor(hdc, COLORREF(0x00ffffff));

    let display_title = if interactive {
        format!("Interactive · {} (Esc to exit)", title)
    } else if locked {
        format!("[Locked] {}", title)
    } else {
        title
    };
    let mut title_utf16: Vec<u16> = display_title.encode_utf16().collect();
    let mut title_rc = RECT {
        left: 10,
        top: 0,
        right: (w - BTN_WIDTH * 5 - 6).max(20),
        bottom: HEADER_HEIGHT,
    };
    let _ = DrawTextW(
        hdc,
        &mut title_utf16,
        &mut title_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );

    // 5 Header buttons: Show Desktop (▭), Interactive (●/◎), Focus (↗), Size toggle (⊞), Close (×)
    let muted_color = if interactive {
        COLORREF(0x00ffffff)
    } else {
        COLORREF(0x00b4a9a1)
    };
    let _ = SetTextColor(hdc, muted_color);
    let mut btn_desk_rc = RECT {
        left: w - BTN_WIDTH * 5,
        top: 0,
        right: w - BTN_WIDTH * 4,
        bottom: HEADER_HEIGHT,
    };
    let mut desk_glyph: Vec<u16> = "▭".encode_utf16().collect();
    let _ = DrawTextW(
        hdc,
        &mut desk_glyph,
        &mut btn_desk_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    let mut btn_int_rc = RECT {
        left: w - BTN_WIDTH * 4,
        top: 0,
        right: w - BTN_WIDTH * 3,
        bottom: HEADER_HEIGHT,
    };
    let mut int_glyph: Vec<u16> = if interactive { "●" } else { "◎" }
        .encode_utf16()
        .collect();
    let _ = DrawTextW(
        hdc,
        &mut int_glyph,
        &mut btn_int_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    let mut btn_focus_rc = RECT {
        left: w - BTN_WIDTH * 3,
        top: 0,
        right: w - BTN_WIDTH * 2,
        bottom: HEADER_HEIGHT,
    };
    let mut focus_glyph: Vec<u16> = "↗".encode_utf16().collect();
    let _ = DrawTextW(
        hdc,
        &mut focus_glyph,
        &mut btn_focus_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    let mut btn_size_rc = RECT {
        left: w - BTN_WIDTH * 2,
        top: 0,
        right: w - BTN_WIDTH,
        bottom: HEADER_HEIGHT,
    };
    let mut size_glyph: Vec<u16> = "⊞".encode_utf16().collect();
    let _ = DrawTextW(
        hdc,
        &mut size_glyph,
        &mut btn_size_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    let _ = SetTextColor(hdc, COLORREF(0x00ffffff));
    let mut btn_close_rc = RECT {
        left: w - BTN_WIDTH,
        top: 0,
        right: w,
        bottom: HEADER_HEIGHT,
    };
    let mut close_glyph: Vec<u16> = "×".encode_utf16().collect();
    let _ = DrawTextW(
        hdc,
        &mut close_glyph,
        &mut btn_close_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    // Minimized / waiting-for-frames state overlay card
    if (is_min || (has_wgc && !has_first_frame)) && h > HEADER_HEIGHT + 24 {
        let _ = SelectObject(hdc, old_font);
        let _ = DeleteObject(font);

        let body_font = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            0,
            CLEARTYPE_QUALITY.0 as u32,
            DEFAULT_PITCH.0 as u32 | FF_DONTCARE.0 as u32,
            w!("Segoe UI"),
        );
        let prev = SelectObject(hdc, body_font);
        let _ = SetTextColor(hdc, COLORREF(0x00e4e4e7));
        let mut msg_rc = RECT {
            left: 16,
            top: HEADER_HEIGHT + ((h - HEADER_HEIGHT) / 2 - 22).max(12),
            right: (w - 16).max(32),
            bottom: (h - 12).max(HEADER_HEIGHT + 40),
        };
        let overlay = if is_min {
            "Source window is minimized\nClick here to restore behind & resume live"
        } else {
            "Waiting for live frames...\nSource window may be occluded"
        };
        let mut msg_text: Vec<u16> = overlay.encode_utf16().collect();
        let _ = DrawTextW(
            hdc,
            &mut msg_text,
            &mut msg_rc,
            DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
        );
        let _ = SelectObject(hdc, prev);
        let _ = DeleteObject(body_font);
    } else {
        let _ = SelectObject(hdc, old_font);
        let _ = DeleteObject(font);
    }

    let _ = EndPaint(hwnd, &ps);
}

unsafe fn process_commands(hwnd: HWND) {
    let cmds: Vec<PipCommand> = STATE.with(|s| {
        if let Ok(guard) = s.try_borrow() {
            if let Some(st) = guard.as_ref() {
                let mut list = Vec::new();
                while let Ok(c) = st.cmd_rx.try_recv() {
                    list.push(c);
                }
                return list;
            }
        }
        Vec::new()
    });

    for cmd in cmds {
        match cmd {
            PipCommand::SetWidth(w) => {
                let ar = STATE.with(|s| {
                    s.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|st| st.aspect_ratio))
                        .unwrap_or(0.5625)
                });
                resize_to_width(hwnd, w, ar);
            }
            PipCommand::SetOpacity(op) => {
                let clamped = op.clamp(0.3, 1.0);
                let thumb_info = STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            st.opacity = clamped;
                            return st
                                .thumb_handle
                                .map(|t| (t, st.opacity, st.visible && !st.last_minimized));
                        }
                    }
                    None
                });
                if let Some((t, opacity, show)) = thumb_info {
                    apply_thumbnail(hwnd, t, opacity, show);
                }
            }
            PipCommand::SetLocked(locked) => {
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            st.locked = locked;
                        }
                    }
                });
                let _ = InvalidateRect(hwnd, None, true);
            }
            PipCommand::SetInteractive(enabled) => {
                set_interactive(hwnd, enabled);
            }
            PipCommand::SetVisible(visible) => {
                let info = STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            st.visible = visible;
                            return Some((
                                st.thumb_handle,
                                st.opacity,
                                visible && !st.last_minimized,
                                st.wgc.as_ref().map(|w| w.child_hwnd()),
                                should_show_wgc_surface(
                                    visible,
                                    st.last_minimized,
                                    st.has_first_frame,
                                ),
                            ));
                        }
                    }
                    None
                });
                if let Some((thumb_opt, opacity, show_thumb, wgc_hwnd_opt, show_wgc)) = info {
                    if let Some(t) = thumb_opt {
                        apply_thumbnail(hwnd, t, opacity, show_thumb);
                    }
                    if let Some(child_hwnd) = wgc_hwnd_opt {
                        let _ = ShowWindow(
                            child_hwnd,
                            if show_wgc { SW_SHOWNA } else { SW_HIDE },
                        );
                    }
                }
                let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            PipCommand::FocusSource => {
                if let Some(src) = STATE.with(|s| {
                    s.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
                }) {
                    focus_source(src);
                }
            }
            PipCommand::RestoreBehind => {
                if let Some(src) = STATE.with(|s| {
                    s.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
                }) {
                    restore_source_behind(src);
                }
            }
            PipCommand::Close => {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

unsafe fn show_context_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let (locked, interactive, opacity, is_min) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| {
                g.as_ref()
                    .map(|st| (st.locked, st.interactive, st.opacity, st.last_minimized))
            })
            .unwrap_or((false, false, 1.0, false))
    });

    let _ = AppendMenuW(
        menu,
        if interactive {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        },
        MENU_INTERACTIVE as usize,
        w!("Interactive Mode (Control Inside)"),
    );
    if is_min {
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_RESTORE_BEHIND as usize,
            w!("Restore Behind (Keep Live)"),
        );
    }
    let _ = AppendMenuW(menu, MF_STRING, MENU_FOCUS as usize, w!("Focus Original Window"));
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_SHOW_DESKTOP as usize,
        w!("Show Desktop (Keep PiP Live)"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, MENU_COMPACT as usize, w!("Compact (320px)"));
    let _ = AppendMenuW(menu, MF_STRING, MENU_EXPANDED as usize, w!("Expanded (560px)"));
    let _ = AppendMenuW(
        menu,
        if locked {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        },
        MENU_LOCK as usize,
        w!("Lock Position"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(
        menu,
        if (opacity - 1.0).abs() < 0.05 {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        },
        MENU_OPACITY_100 as usize,
        w!("Opacity 100%"),
    );
    let _ = AppendMenuW(
        menu,
        if (opacity - 0.85).abs() < 0.05 {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        },
        MENU_OPACITY_85 as usize,
        w!("Opacity 85%"),
    );
    let _ = AppendMenuW(
        menu,
        if (opacity - 0.65).abs() < 0.05 {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        },
        MENU_OPACITY_65 as usize,
        w!("Opacity 65%"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, MENU_CLOSE as usize, w!("Close PiP"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let chosen = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, pt.x, pt.y, 0, hwnd, None);
    let _ = DestroyMenu(menu);

    match chosen.0 as u32 {
        MENU_INTERACTIVE => toggle_interactive(hwnd),
        MENU_RESTORE_BEHIND => {
            if let Some(src) = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
            }) {
                restore_source_behind(src);
            }
        }
        MENU_FOCUS => {
            if let Some(src) = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
            }) {
                focus_source(src);
            }
        }
        MENU_SHOW_DESKTOP => {
            toggle_show_desktop(hwnd);
        }
        MENU_COMPACT => {
            let ar = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.aspect_ratio))
                    .unwrap_or(0.5625)
            });
            resize_to_width(hwnd, 320, ar);
        }
        MENU_EXPANDED => {
            let ar = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.aspect_ratio))
                    .unwrap_or(0.5625)
            });
            resize_to_width(hwnd, 560, ar);
        }
        MENU_LOCK => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.locked = !st.locked;
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, true);
        }
        MENU_OPACITY_100 | MENU_OPACITY_85 | MENU_OPACITY_65 => {
            let op = match chosen.0 as u32 {
                MENU_OPACITY_85 => 0.85,
                MENU_OPACITY_65 => 0.65,
                _ => 1.0,
            };
            let thumb_info = STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.opacity = op;
                        return st
                            .thumb_handle
                            .map(|t| (t, st.opacity, st.visible && !st.last_minimized));
                    }
                }
                None
            });
            if let Some((t, opacity, show)) = thumb_info {
                apply_thumbnail(hwnd, t, opacity, show);
            }
        }
        MENU_CLOSE => {
            let _ = DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe fn pump_wgc_frame(hwnd: HWND) {
    let taken = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                if let Some(wgc) = st.wgc.take() {
                    return Some((wgc, st.visible, st.last_minimized, st.has_first_frame));
                }
            }
        }
        None
    });
    let Some((mut wgc, visible, is_min, had_first_frame)) = taken else {
        return;
    };

    let present_res = if visible && !is_min {
        wgc.present_latest_frame()
    } else {
        wgc.drain_without_present();
        None
    };

    let child_hwnd = wgc.child_hwnd();
    let mut show_surface_now = false;

    STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                if let Some(resized_opt) = present_res {
                    if let Some((nw, nh)) = resized_opt {
                        if nw > 200 && nh > 100 {
                            st.last_src_size = (nw, nh);
                            st.aspect_ratio = nh as f64 / nw as f64;
                        }
                    }
                    if !had_first_frame {
                        st.has_first_frame = true;
                        show_surface_now = should_show_wgc_surface(
                            st.visible,
                            st.last_minimized,
                            st.has_first_frame,
                        );
                    }
                }
                st.wgc = Some(wgc);
                return;
            }
        }
        // State is gone (window destroyed mid-frame); drop wgc cleanly outside borrow.
        drop(wgc);
    });

    if show_surface_now {
        let _ = ShowWindow(child_hwnd, SW_SHOWNA);
        let _ = InvalidateRect(hwnd, None, true);
    }
}

unsafe extern "system" fn pip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PIP_CMD => {
            process_commands(hwnd);
            LRESULT(0)
        }
        WM_PIP_FRAME => {
            pump_wgc_frame(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint_pip_window(hwnd);
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let locked = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.locked))
                    .unwrap_or(false)
            });
            if !locked {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                let x = (lparam.0 & 0xffff) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
                return LRESULT(
                    hit_test_resize_border(x, y, rc.left, rc.top, rc.right, rc.bottom) as isize,
                );
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right - rc.left;

            match hit_test_header(x, y, w) {
                HeaderHit::Close => {
                    let _ = DestroyWindow(hwnd);
                }
                HeaderHit::ShowDesktop => {
                    toggle_show_desktop(hwnd);
                }
                HeaderHit::Interactive => {
                    toggle_interactive(hwnd);
                }
                HeaderHit::Focus => {
                    if let Some(src) = STATE.with(|s| {
                        s.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
                    }) {
                        focus_source(src);
                    }
                }
                HeaderHit::ResizePreset => {
                    let ar = STATE.with(|s| {
                        s.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|st| st.aspect_ratio))
                            .unwrap_or(0.5625)
                    });
                    let next_w = if w < 480 { 560 } else { 360 };
                    resize_to_width(hwnd, next_w, ar);
                }
                HeaderHit::Drag => {
                    let locked = STATE.with(|s| {
                        s.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|st| st.locked))
                            .unwrap_or(false)
                    });
                    if !locked {
                        let _ = ReleaseCapture();
                        let _ = SendMessageW(
                            hwnd,
                            WM_NCLBUTTONDOWN,
                            WPARAM(HTCAPTION as usize),
                            LPARAM(0),
                        );
                    }
                }
                HeaderHit::None => {
                    let (is_min, locked, interactive, src) = STATE.with(|s| {
                        s.try_borrow()
                            .ok()
                            .and_then(|g| {
                                g.as_ref().map(|st| {
                                    (st.last_minimized, st.locked, st.interactive, st.source_hwnd)
                                })
                            })
                            .unwrap_or((false, false, false, HWND::default()))
                    });
                    if is_min {
                        STATE.with(|s| {
                            if let Ok(mut guard) = s.try_borrow_mut() {
                                if let Some(st) = guard.as_mut() {
                                    st.pending_bury_after_restore = true;
                                }
                            }
                        });
                        restore_source_behind(src);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                        );
                    } else if interactive {
                        forward_click_to_source(hwnd, x, y, true);
                    } else if !locked {
                        let _ = ReleaseCapture();
                        let _ = SendMessageW(
                            hwnd,
                            WM_NCLBUTTONDOWN,
                            WPARAM(HTCAPTION as usize),
                            LPARAM(0),
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if interactive && y >= HEADER_HEIGHT {
                forward_click_to_source(hwnd, x, y, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK | WM_NCLBUTTONDBLCLK => {
            toggle_interactive(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if interactive {
                forward_wheel_to_source(hwnd, msg, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_SIZING => {
            let ar = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.aspect_ratio))
                    .unwrap_or(0.5625)
            });
            let rc = &mut *(lparam.0 as *mut RECT);
            let (l, t, r, b) = constrain_sizing_rect(
                wparam.0 as u32,
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                ar,
            );
            rc.left = l;
            rc.top = t;
            rc.right = r;
            rc.bottom = b;
            LRESULT(1)
        }
        WM_KEYDOWN => {
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if wparam.0 == VK_ESCAPE.0 as usize {
                if interactive {
                    set_interactive(hwnd, false);
                } else {
                    let _ = DestroyWindow(hwnd);
                }
            } else if interactive {
                forward_key_to_source(WM_KEYDOWN, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_CHAR => {
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if interactive {
                forward_key_to_source(msg, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let (left, top, right, bottom) =
                thumbnail_dest_rect(rc.right - rc.left, rc.bottom - rc.top);
            let extracted = STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        return Some((
                            st.thumb_handle,
                            st.opacity,
                            st.visible && !st.last_minimized,
                            st.wgc.take(),
                        ));
                    }
                }
                None
            });
            if let Some((thumb_opt, opacity, show_thumb, wgc_opt)) = extracted {
                if let Some(t) = thumb_opt {
                    apply_thumbnail(hwnd, t, opacity, show_thumb);
                }
                if let Some(mut wgc) = wgc_opt {
                    wgc.resize(left, top, right - left, bottom - top);
                    STATE.with(|s| {
                        if let Ok(mut guard) = s.try_borrow_mut() {
                            if let Some(st) = guard.as_mut() {
                                st.wgc = Some(wgc);
                                return;
                            }
                        }
                        drop(wgc);
                    });
                }
            }
            let _ = InvalidateRect(hwnd, None, true);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_WGC_PUMP_ID {
                pump_wgc_frame(hwnd);
                return LRESULT(0);
            }
            if wparam.0 == TIMER_MONITOR_ID {
                let snapshot = STATE.with(|s| {
                    s.try_borrow().ok().and_then(|g| {
                        g.as_ref().map(|st| {
                            (
                                st.source_hwnd,
                                st.last_minimized,
                                st.thumb_handle,
                                st.opacity,
                                st.visible,
                                st.has_first_frame,
                                st.wgc.as_ref().map(|w| w.child_hwnd()),
                                st.last_src_size,
                                st.on_event.clone(),
                            )
                        })
                    })
                });
                let Some((
                    source_hwnd,
                    last_minimized,
                    thumb_handle,
                    opacity,
                    visible,
                    has_first_frame,
                    wgc_child_hwnd,
                    last_src_size,
                    on_event,
                )) = snapshot
                else {
                    return LRESULT(0);
                };

                if !IsWindow(source_hwnd).as_bool() {
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }

                let is_min = IsIconic(source_hwnd).as_bool();
                if is_min != last_minimized {
                    let bury_now = STATE.with(|s| {
                        if let Ok(mut guard) = s.try_borrow_mut() {
                            if let Some(st) = guard.as_mut() {
                                st.last_minimized = is_min;
                                if !is_min && st.pending_bury_after_restore {
                                    st.pending_bury_after_restore = false;
                                    return true;
                                }
                            }
                        }
                        false
                    });
                    if bury_now {
                        let _ = SetWindowPos(
                            source_hwnd,
                            HWND_BOTTOM,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                        );
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                        );
                    }
                    if let Some(t) = thumb_handle {
                        apply_thumbnail(hwnd, t, opacity, visible && !is_min);
                    }
                    if let Some(child_hwnd) = wgc_child_hwnd {
                        let show = should_show_wgc_surface(visible, is_min, has_first_frame);
                        let _ = ShowWindow(child_hwnd, if show { SW_SHOWNA } else { SW_HIDE });
                    }
                    let _ = InvalidateRect(hwnd, None, true);
                    on_event("minimized", is_min);
                } else if !is_min {
                    if let Some(t) = thumb_handle {
                        if let Ok(sz) = DwmQueryThumbnailSourceSize(t) {
                            if sz.cx > 200 && sz.cy > 100 && (sz.cx, sz.cy) != last_src_size {
                                STATE.with(|s| {
                                    if let Ok(mut guard) = s.try_borrow_mut() {
                                        if let Some(st) = guard.as_mut() {
                                            st.last_src_size = (sz.cx, sz.cy);
                                            st.aspect_ratio = sz.cy as f64 / sz.cx as f64;
                                        }
                                    }
                                });
                                apply_thumbnail(hwnd, t, opacity, visible);
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_MONITOR_ID);
            let _ = KillTimer(hwnd, TIMER_WGC_PUMP_ID);
            if let Some(st) = STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.take())) {
                drop(st.wgc);
                if let Some(t) = st.thumb_handle {
                    let _ = DwmUnregisterThumbnail(t);
                }
                (st.on_event)("closed", true);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_hit_testing_matches_five_button_slots() {
        assert_eq!(hit_test_header(10, 10, 420), HeaderHit::Drag);
        assert_eq!(hit_test_header(420 - 10, 10, 420), HeaderHit::Close);
        assert_eq!(hit_test_header(420 - 40, 10, 420), HeaderHit::ResizePreset);
        assert_eq!(hit_test_header(420 - 70, 10, 420), HeaderHit::Focus);
        assert_eq!(hit_test_header(420 - 98, 10, 420), HeaderHit::Interactive);
        assert_eq!(hit_test_header(420 - 126, 10, 420), HeaderHit::ShowDesktop);
        assert_eq!(hit_test_header(10, HEADER_HEIGHT + 5, 420), HeaderHit::None);
    }

    #[test]
    fn thumbnail_rect_starts_below_header() {
        assert_eq!(thumbnail_dest_rect(420, 264), (0, HEADER_HEIGHT, 420, 264));
        assert_eq!(thumbnail_dest_rect(420, 10), (0, 10, 420, 10));
    }

    #[test]
    fn maps_pip_coordinates_to_source_client_accurately() {
        assert_eq!(
            map_pip_to_source_client(210, HEADER_HEIGHT + 118, 420, HEADER_HEIGHT + 236, 1920, 1080),
            Some((960, 540))
        );
        assert_eq!(
            map_pip_to_source_client(0, HEADER_HEIGHT, 420, HEADER_HEIGHT + 236, 1920, 1080),
            Some((0, 0))
        );
        // Header clicks are ignored by video coordinate mapping
        assert_eq!(
            map_pip_to_source_client(50, 10, 420, HEADER_HEIGHT + 236, 1920, 1080),
            None
        );
    }

    #[test]
    fn detects_foreground_click_assist_apps() {
        assert!(requires_foreground_click_assist("opera.exe"));
        assert!(requires_foreground_click_assist("chrome.exe"));
        assert!(requires_foreground_click_assist("Code.exe"));
        assert!(!requires_foreground_click_assist("notepad.exe"));
        assert!(!requires_foreground_click_assist("powershell.exe"));
    }

    #[test]
    fn maps_pip_coordinates_to_screen_point_with_offset() {
        assert_eq!(
            map_pip_to_screen_point(
                210,
                HEADER_HEIGHT + 118,
                420,
                HEADER_HEIGHT + 236,
                100,
                50,
                2020,
                1130,
            ),
            Some((1060, 590))
        );
        assert_eq!(
            map_pip_to_screen_point(50, 10, 420, HEADER_HEIGHT + 236, 100, 50, 2020, 1130),
            None
        );
    }

    #[test]
    fn wgc_surface_visibility_requires_visible_unminimized_first_frame() {
        assert!(should_show_wgc_surface(true, false, true));
        assert!(!should_show_wgc_surface(true, false, false));
        assert!(!should_show_wgc_surface(true, true, true));
        assert!(!should_show_wgc_surface(false, false, true));
    }

    #[test]
    fn detects_chromium_window_classes() {
        assert!(is_chromium_class_name("Chrome_WidgetWin_1"));
        assert!(is_chromium_class_name("Chrome_WidgetWin_0"));
        assert!(is_chromium_class_name("Chrome_RenderWidgetHostHWND"));
        assert!(!is_chromium_class_name("MozillaWindowClass"));
        assert!(!is_chromium_class_name("Notepad"));
        assert!(!is_chromium_class_name(""));
    }

    #[test]
    fn accumulates_wheel_deltas_and_clamps_steps() {
        let mut accum = 0;
        assert_eq!(accumulate_wheel_steps(&mut accum, 0), 0);
        assert_eq!(accumulate_wheel_steps(&mut accum, 120), 1);
        assert_eq!(accum, 0);

        assert_eq!(accumulate_wheel_steps(&mut accum, -120), -1);
        assert_eq!(accum, 0);

        assert_eq!(accumulate_wheel_steps(&mut accum, -240), -2);
        assert_eq!(accum, 0);

        // Precision touchpad sub-120 accumulation
        assert_eq!(accumulate_wheel_steps(&mut accum, -40), 0);
        assert_eq!(accum, -40);
        assert_eq!(accumulate_wheel_steps(&mut accum, -40), 0);
        assert_eq!(accum, -80);
        assert_eq!(accumulate_wheel_steps(&mut accum, -40), -1);
        assert_eq!(accum, 0);

        // Direction reversal resets stale partial delta
        assert_eq!(accumulate_wheel_steps(&mut accum, -60), 0);
        assert_eq!(accumulate_wheel_steps(&mut accum, 120), 1);
        assert_eq!(accum, 0);

        // Large bursts clamp to [-6, 6]
        let mut burst_accum = 0;
        assert_eq!(accumulate_wheel_steps(&mut burst_accum, 1200), 6);
        assert_eq!(burst_accum, 480);
        burst_accum = 0;
        assert_eq!(accumulate_wheel_steps(&mut burst_accum, -1200), -6);
        assert_eq!(burst_accum, -480);
    }

    #[test]
    fn packs_positive_and_negative_lparam_points() {
        let pos = pack_lparam_point(100, 200);
        assert_eq!((pos.0 & 0xffff) as i16 as i32, 100);
        assert_eq!(((pos.0 >> 16) & 0xffff) as i16 as i32, 200);

        let neg = pack_lparam_point(-100, -50);
        assert_eq!((neg.0 & 0xffff) as i16 as i32, -100);
        assert_eq!(((neg.0 >> 16) & 0xffff) as i16 as i32, -50);
    }

    #[test]
    fn hit_tests_all_eight_resize_borders_and_keeps_close_clickable() {
        let (l, t, r, b) = (100, 100, 500, 360);
        assert_eq!(hit_test_resize_border(l, t, l, t, r, b), HTTOPLEFT);
        assert_eq!(hit_test_resize_border(r - 1, t, l, t, r, b), HTTOPRIGHT);
        assert_eq!(hit_test_resize_border(l, b - 1, l, t, r, b), HTBOTTOMLEFT);
        assert_eq!(hit_test_resize_border(r - 1, b - 1, l, t, r, b), HTBOTTOMRIGHT);
        assert_eq!(hit_test_resize_border(l + 2, t + 100, l, t, r, b), HTLEFT);
        assert_eq!(hit_test_resize_border(r - 2, t + 100, l, t, r, b), HTRIGHT);
        assert_eq!(hit_test_resize_border(l + 200, t + 2, l, t, r, b), HTTOP);
        assert_eq!(hit_test_resize_border(l + 200, b - 2, l, t, r, b), HTBOTTOM);
        // Center of the 28×28 Close button (r - 14, t + 14) must remain clickable HTCLIENT.
        assert_eq!(hit_test_resize_border(r - 14, t + 14, l, t, r, b), HTCLIENT);
        // Body center
        assert_eq!(hit_test_resize_border(l + 200, t + 150, l, t, r, b), HTCLIENT);
    }

    #[test]
    fn constrains_sizing_rect_and_anchors_opposite_edge() {
        let ar = 0.5625;
        let expected_h = |w: i32| ((w as f64) * ar).round().max(110.0) as i32 + HEADER_HEIGHT;

        // Left edge anchors right (500)
        assert_eq!(
            constrain_sizing_rect(WMSZ_LEFT, 100, 100, 500, 300, ar),
            (100, 100, 500, 100 + expected_h(400))
        );
        // Right edge anchors left (100)
        assert_eq!(
            constrain_sizing_rect(windows::Win32::UI::WindowsAndMessaging::WMSZ_RIGHT, 100, 100, 500, 300, ar),
            (100, 100, 500, 100 + expected_h(400))
        );
        // Bottom-left anchors right (500) and top (100)
        assert_eq!(
            constrain_sizing_rect(WMSZ_BOTTOMLEFT, 100, 100, 500, 400, ar),
            (100, 100, 500, 100 + expected_h(400))
        );
        // Bottom-right anchors left (100) and top (100)
        assert_eq!(
            constrain_sizing_rect(windows::Win32::UI::WindowsAndMessaging::WMSZ_BOTTOMRIGHT, 100, 100, 500, 400, ar),
            (100, 100, 500, 100 + expected_h(400))
        );
        // Top-left anchors right (500) and bottom (400)
        assert_eq!(
            constrain_sizing_rect(WMSZ_TOPLEFT, 100, 100, 500, 400, ar),
            (100, 400 - expected_h(400), 500, 400)
        );
        // Top-right anchors left (100) and bottom (400)
        assert_eq!(
            constrain_sizing_rect(WMSZ_TOPRIGHT, 100, 100, 500, 400, ar),
            (100, 400 - expected_h(400), 500, 400)
        );
        // Top edge anchors bottom (400) and left (100)
        let (_, t_top, r_top, b_top) = constrain_sizing_rect(WMSZ_TOP, 100, 100, 500, 400, ar);
        assert_eq!(b_top, 400);
        assert_eq!(b_top - t_top, expected_h(r_top - 100));
        // Bottom edge anchors top (100) and left (100)
        let (l_bot, t_bot, r_bot, b_bot) = constrain_sizing_rect(WMSZ_BOTTOM, 100, 100, 500, 400, ar);
        assert_eq!((l_bot, t_bot), (100, 100));
        assert_eq!(b_bot - t_bot, expected_h(r_bot - l_bot));
        // Width clamps to [240, 1280]
        let (l_min, _, r_min, _) = constrain_sizing_rect(WMSZ_LEFT, 400, 100, 500, 300, ar);
        assert_eq!(r_min - l_min, 240);
        assert_eq!(r_min, 500);
        let (l_max, _, r_max, _) = constrain_sizing_rect(windows::Win32::UI::WindowsAndMessaging::WMSZ_RIGHT, 100, 100, 2000, 300, ar);
        assert_eq!(r_max - l_max, 1280);
        assert_eq!(l_max, 100);
    }
}
