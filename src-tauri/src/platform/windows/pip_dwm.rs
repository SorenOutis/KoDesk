use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::{mpsc, Arc};
use std::thread;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW,
    EndPaint, FillRect, InvalidateRect, LineTo, MoveToEx, ScreenToClient, SelectObject, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_DONTCARE, FW_MEDIUM, FW_NORMAL,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEINPUT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, GetWindowRect, IsIconic, IsWindow,
    KillTimer, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetCursorPos,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
    CS_DBLCLKS, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HWND_BOTTOM, HWND_TOPMOST, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE,
    SW_SHOWNOACTIVATE, TPM_RETURNCMD, TPM_RIGHTBUTTON, WNDCLASSW, WM_APP, WM_CHAR, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_SIZING,
    WM_TIMER, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderHit {
    None,
    Drag,
    Interactive,
    Focus,
    ResizePreset,
    Close,
}

/// Pure, unit-tested hit test for the 28px PiP header bar (4 button slots on the right).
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

/// Chromium and Electron apps ignore synthetic background PostMessage mouse clicks when unfocused,
/// so Interactive Mode briefly activates them to deliver a real mapped click.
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

        if let Some(ref mut wgc) = wgc_opt {
            wgc.resize(0, HEADER_HEIGHT, content_w, content_h);
            wgc.set_visible(!is_min);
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
            });
        });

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
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

unsafe fn restore_source_behind(hwnd: HWND) {
    if IsWindow(hwnd).as_bool() && IsIconic(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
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

unsafe fn toggle_interactive(hwnd: HWND) {
    let next_cb = STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.interactive = !st.interactive;
            Some((st.on_event.clone(), st.interactive))
        } else {
            None
        }
    });
    let _ = InvalidateRect(hwnd, None, true);
    if let Some((cb, val)) = next_cb {
        cb("interactive", val);
    }
}

unsafe fn set_interactive(hwnd: HWND, enabled: bool) {
    let cb_opt = STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            if st.interactive != enabled {
                st.interactive = enabled;
                return Some((st.on_event.clone(), enabled));
            }
        }
        None
    });
    let _ = InvalidateRect(hwnd, None, true);
    if let Some((cb, val)) = cb_opt {
        cb("interactive", val);
    }
}

unsafe fn forward_click_to_source(pip_hwnd: HWND, pip_x: i32, pip_y: i32, is_down: bool) {
    let info = STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|st| (st.source_hwnd, st.process_name.clone()))
    });
    let Some((src, proc_name)) = info else {
        return;
    };
    if !IsWindow(src).as_bool() || IsIconic(src).as_bool() {
        return;
    }

    let mut pip_rc = RECT::default();
    let mut src_rc = RECT::default();
    if GetClientRect(pip_hwnd, &mut pip_rc).is_err() || GetClientRect(src, &mut src_rc).is_err() {
        return;
    }
    let Some((sx, sy)) = map_pip_to_source_client(
        pip_x,
        pip_y,
        pip_rc.right - pip_rc.left,
        pip_rc.bottom - pip_rc.top,
        src_rc.right - src_rc.left,
        src_rc.bottom - src_rc.top,
    ) else {
        return;
    };

    if requires_foreground_click_assist(&proc_name) {
        if !is_down {
            return; // click pair sent on WM_LBUTTONDOWN
        }
        let mut saved_cursor = POINT::default();
        let _ = GetCursorPos(&mut saved_cursor);
        let mut target_pt = POINT { x: sx, y: sy };
        let _ = ClientToScreen(src, &mut target_pt);

        let _ = SetForegroundWindow(src);
        let _ = SetCursorPos(target_pt.x, target_pt.y);

        let inputs = [
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: MOUSEEVENTF_LEFTDOWN,
                        ..Default::default()
                    },
                },
            },
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dwFlags: MOUSEEVENTF_LEFTUP,
                        ..Default::default()
                    },
                },
            },
        ];
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        let _ = SetCursorPos(saved_cursor.x, saved_cursor.y);
        let _ = SetWindowPos(
            pip_hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    } else {
        let lp = LPARAM(((sy & 0xffff) << 16 | (sx & 0xffff)) as isize);
        let msg = if is_down {
            WM_LBUTTONDOWN
        } else {
            WM_LBUTTONUP
        };
        let wp = if is_down { WPARAM(1) } else { WPARAM(0) };
        let _ = PostMessageW(src, msg, wp, lp);
    }
}

unsafe fn forward_wheel_to_source(pip_hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let Some(src) = STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd)) else {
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
    let mut src_rc = RECT::default();
    if GetClientRect(pip_hwnd, &mut pip_rc).is_err() || GetClientRect(src, &mut src_rc).is_err() {
        return;
    }
    let Some((sx, sy)) = map_pip_to_source_client(
        pt.x,
        pt.y,
        pip_rc.right - pip_rc.left,
        pip_rc.bottom - pip_rc.top,
        src_rc.right - src_rc.left,
        src_rc.bottom - src_rc.top,
    ) else {
        return;
    };

    let mut target_pt = POINT { x: sx, y: sy };
    let _ = ClientToScreen(src, &mut target_pt);
    let lp = LPARAM(((target_pt.y & 0xffff) << 16 | (target_pt.x & 0xffff)) as isize);
    let _ = PostMessageW(src, WM_MOUSEWHEEL, wparam, lp);
}

unsafe fn forward_key_to_source(msg: u32, wparam: WPARAM, lparam: LPARAM) {
    let Some(src) = STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd)) else {
        return;
    };
    if IsWindow(src).as_bool() && !IsIconic(src).as_bool() {
        let _ = PostMessageW(src, msg, wparam, lparam);
    }
}

unsafe fn paint_pip_window(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    let (title, is_min, locked, interactive, has_wgc) = STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|st| {
                (
                    st.title.clone(),
                    st.last_minimized,
                    st.locked,
                    st.interactive,
                    st.wgc.is_some(),
                )
            })
            .unwrap_or_else(|| ("PiP".to_string(), false, false, false, false))
    });

    // Only fill header when WGC child surface is active and visible so we never overpaint video.
    let fill_rc = if has_wgc && !is_min {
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

    // If minimized while interactive, paint the body dark instead of blue.
    if interactive && is_min {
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
        right: (w - BTN_WIDTH * 4 - 6).max(20),
        bottom: HEADER_HEIGHT,
    };
    let _ = DrawTextW(
        hdc,
        &mut title_utf16,
        &mut title_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );

    // 4 Header buttons: Interactive (●/◎), Focus (↗), Size toggle (⊞), Close (×)
    let muted_color = if interactive {
        COLORREF(0x00ffffff)
    } else {
        COLORREF(0x00b4a9a1)
    };
    let _ = SetTextColor(hdc, muted_color);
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

    // Minimized state overlay card
    if is_min && h > HEADER_HEIGHT + 24 {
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
        let mut msg_text: Vec<u16> =
            "Source window is minimized\nClick here to restore behind & resume live"
                .encode_utf16()
                .collect();
        let _ = DrawTextW(hdc, &mut msg_text, &mut msg_rc, DT_CENTER | DT_WORDBREAK);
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
        if let Some(st) = s.borrow().as_ref() {
            let mut list = Vec::new();
            while let Ok(c) = st.cmd_rx.try_recv() {
                list.push(c);
            }
            list
        } else {
            Vec::new()
        }
    });

    for cmd in cmds {
        match cmd {
            PipCommand::SetWidth(w) => {
                let ar = STATE.with(|s| {
                    s.borrow()
                        .as_ref()
                        .map(|st| st.aspect_ratio)
                        .unwrap_or(0.5625)
                });
                resize_to_width(hwnd, w, ar);
            }
            PipCommand::SetOpacity(op) => {
                let clamped = op.clamp(0.3, 1.0);
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        st.opacity = clamped;
                        if let Some(t) = st.thumb_handle {
                            apply_thumbnail(hwnd, t, st.opacity, st.visible && !st.last_minimized);
                        }
                    }
                });
            }
            PipCommand::SetLocked(locked) => {
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        st.locked = locked;
                    }
                });
                let _ = InvalidateRect(hwnd, None, true);
            }
            PipCommand::SetInteractive(enabled) => {
                set_interactive(hwnd, enabled);
            }
            PipCommand::SetVisible(visible) => {
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        st.visible = visible;
                        if let Some(t) = st.thumb_handle {
                            apply_thumbnail(hwnd, t, st.opacity, visible && !st.last_minimized);
                        }
                        if let Some(ref wgc) = st.wgc {
                            wgc.set_visible(visible && !st.last_minimized);
                        }
                    }
                });
                let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            PipCommand::FocusSource => {
                if let Some(src) = STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd)) {
                    focus_source(src);
                }
            }
            PipCommand::RestoreBehind => {
                if let Some(src) = STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd)) {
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
        s.borrow()
            .as_ref()
            .map(|st| (st.locked, st.interactive, st.opacity, st.last_minimized))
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
            if let Some(src) = STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd)) {
                restore_source_behind(src);
            }
        }
        MENU_FOCUS => {
            if let Some(src) = STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd)) {
                focus_source(src);
            }
        }
        MENU_COMPACT => {
            let ar = STATE.with(|s| s.borrow().as_ref().map(|st| st.aspect_ratio).unwrap_or(0.5625));
            resize_to_width(hwnd, 320, ar);
        }
        MENU_EXPANDED => {
            let ar = STATE.with(|s| s.borrow().as_ref().map(|st| st.aspect_ratio).unwrap_or(0.5625));
            resize_to_width(hwnd, 560, ar);
        }
        MENU_LOCK => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.locked = !st.locked;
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
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.opacity = op;
                    if let Some(t) = st.thumb_handle {
                        apply_thumbnail(hwnd, t, st.opacity, st.visible && !st.last_minimized);
                    }
                }
            });
        }
        MENU_CLOSE => {
            let _ = DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe fn pump_wgc_frame() {
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            if let Some(ref mut wgc) = st.wgc {
                if st.visible && !st.last_minimized {
                    if let Some((nw, nh)) = wgc.present_latest_frame() {
                        if nw > 200 && nh > 100 {
                            st.last_src_size = (nw, nh);
                            st.aspect_ratio = nh as f64 / nw as f64;
                        }
                    }
                } else {
                    wgc.drain_without_present();
                }
            }
        }
    });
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
            pump_wgc_frame();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint_pip_window(hwnd);
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let locked = STATE.with(|s| s.borrow().as_ref().map(|st| st.locked).unwrap_or(false));
            if !locked {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                let x = (lparam.0 & 0xffff) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
                if x >= rc.right - 12 && y >= rc.bottom - 12 {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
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
                HeaderHit::Interactive => {
                    toggle_interactive(hwnd);
                }
                HeaderHit::Focus => {
                    if let Some(src) = STATE.with(|s| s.borrow().as_ref().map(|st| st.source_hwnd)) {
                        focus_source(src);
                    }
                }
                HeaderHit::ResizePreset => {
                    let ar = STATE.with(|s| {
                        s.borrow()
                            .as_ref()
                            .map(|st| st.aspect_ratio)
                            .unwrap_or(0.5625)
                    });
                    let next_w = if w < 480 { 560 } else { 360 };
                    resize_to_width(hwnd, next_w, ar);
                }
                HeaderHit::Drag => {
                    let locked = STATE.with(|s| {
                        s.borrow().as_ref().map(|st| st.locked).unwrap_or(false)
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
                        s.borrow()
                            .as_ref()
                            .map(|st| (st.last_minimized, st.locked, st.interactive, st.source_hwnd))
                            .unwrap_or((false, false, false, HWND::default()))
                    });
                    if is_min {
                        restore_source_behind(src);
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
            let interactive =
                STATE.with(|s| s.borrow().as_ref().map(|st| st.interactive).unwrap_or(false));
            if interactive && y >= HEADER_HEIGHT {
                forward_click_to_source(hwnd, x, y, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            toggle_interactive(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let interactive =
                STATE.with(|s| s.borrow().as_ref().map(|st| st.interactive).unwrap_or(false));
            if interactive {
                forward_wheel_to_source(hwnd, wparam, lparam);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_SIZING => {
            let ar = STATE.with(|s| s.borrow().as_ref().map(|st| st.aspect_ratio).unwrap_or(0.5625));
            let rc = &mut *(lparam.0 as *mut RECT);
            let w = (rc.right - rc.left).max(240);
            rc.right = rc.left + w;
            rc.bottom = rc.top + ((w as f64) * ar).round().max(110.0) as i32 + HEADER_HEIGHT;
            LRESULT(1)
        }
        WM_KEYDOWN => {
            let interactive =
                STATE.with(|s| s.borrow().as_ref().map(|st| st.interactive).unwrap_or(false));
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
            let interactive =
                STATE.with(|s| s.borrow().as_ref().map(|st| st.interactive).unwrap_or(false));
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
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    if let Some(t) = st.thumb_handle {
                        apply_thumbnail(hwnd, t, st.opacity, st.visible && !st.last_minimized);
                    }
                    if let Some(ref mut wgc) = st.wgc {
                        wgc.resize(left, top, right - left, bottom - top);
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, true);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_WGC_PUMP_ID {
                pump_wgc_frame();
                return LRESULT(0);
            }
            if wparam.0 == TIMER_MONITOR_ID {
                let mut closed = false;
                let mut repaint = false;
                let mut notify_min: Option<(Arc<dyn Fn(&str, bool) + Send + Sync>, bool)> = None;

                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        if !IsWindow(st.source_hwnd).as_bool() {
                            closed = true;
                            return;
                        }
                        let is_min = IsIconic(st.source_hwnd).as_bool();
                        if is_min != st.last_minimized {
                            st.last_minimized = is_min;
                            if let Some(t) = st.thumb_handle {
                                apply_thumbnail(hwnd, t, st.opacity, st.visible && !is_min);
                            }
                            if let Some(ref wgc) = st.wgc {
                                wgc.set_visible(st.visible && !is_min);
                            }
                            repaint = true;
                            notify_min = Some((st.on_event.clone(), is_min));
                        } else if !is_min {
                            if let Some(t) = st.thumb_handle {
                                if let Ok(sz) = DwmQueryThumbnailSourceSize(t) {
                                    if sz.cx > 200
                                        && sz.cy > 100
                                        && (sz.cx, sz.cy) != st.last_src_size
                                    {
                                        st.last_src_size = (sz.cx, sz.cy);
                                        st.aspect_ratio = sz.cy as f64 / sz.cx as f64;
                                        apply_thumbnail(hwnd, t, st.opacity, st.visible);
                                    }
                                }
                            }
                        }
                    }
                });

                if repaint {
                    let _ = InvalidateRect(hwnd, None, true);
                }
                if let Some((cb, is_min)) = notify_min {
                    cb("minimized", is_min);
                }
                if closed {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_MONITOR_ID);
            let _ = KillTimer(hwnd, TIMER_WGC_PUMP_ID);
            if let Some(st) = STATE.with(|s| s.borrow_mut().take()) {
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
    fn header_hit_testing_matches_four_button_slots() {
        assert_eq!(hit_test_header(10, 10, 420), HeaderHit::Drag);
        assert_eq!(hit_test_header(420 - 10, 10, 420), HeaderHit::Close);
        assert_eq!(hit_test_header(420 - 40, 10, 420), HeaderHit::ResizePreset);
        assert_eq!(hit_test_header(420 - 70, 10, 420), HeaderHit::Focus);
        assert_eq!(hit_test_header(420 - 98, 10, 420), HeaderHit::Interactive);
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
}
