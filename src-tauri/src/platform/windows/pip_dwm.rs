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
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, IsWindowEnabled, ReleaseCapture, SendInput, INPUT, INPUT_0, INPUT_MOUSE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, VK_CONTROL, VK_ESCAPE, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, EnumChildWindows, GetClassNameW, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsChild, IsIconic, IsWindow, IsWindowVisible, KillTimer, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, SendMessageTimeoutW, SendMessageW, SetCursor,
    SetCursorPos, SetForegroundWindow, SetTimer, SetWindowLongW, SetWindowPos, ShowWindow,
    ShowWindowAsync, TrackPopupMenu, TranslateMessage, WindowFromPoint, CS_DBLCLKS, GUITHREADINFO,
    GWL_EXSTYLE,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG,
    SMTO_ABORTIFHUNG, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_RESTORE, SW_SHOWNA, SW_SHOWNOACTIVATE, TPM_RETURNCMD, TPM_RIGHTBUTTON, WNDCLASSW, WM_APP,
    WM_CHAR, WM_DESTROY, WM_ERASEBKGND, WM_HSCROLL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NULL, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_SIZE,
    WM_SIZING, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT, WMSZ_LEFT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT,
    WM_TIMER, WM_VSCROLL, WS_CLIPCHILDREN, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_DESTROY, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use crate::platform::windows::enumerator::is_window_elevated;
use crate::platform::windows::filter::{clamp_to_work_area, fit_aspect_ratio};
use crate::platform::windows::monitors::primary_monitor_work_area;
use crate::platform::windows::pip_wgc::WgcRenderer;
use crate::platform::windows::source_lifecycle::{
    apply_hidden_mode, is_rect_offscreen, move_to_alternate_offscreen, move_to_primary_offscreen,
    restore_from_hidden_mode, virtual_screen_bounds, SourceLifecycleManager, SourceLifecyclePhase,
    TaskbarController,
};
use crate::storage::Database;

pub const HEADER_HEIGHT: i32 = 28;
const BTN_WIDTH: i32 = 28;
const WM_PIP_CMD: u32 = WM_APP + 42;
const WM_PIP_FRAME: u32 = WM_APP + 43;
const WM_PIP_SOURCE_EVENT: u32 = WM_APP + 44;
const TIMER_MONITOR_ID: usize = 1;
const TIMER_WGC_PUMP_ID: usize = 2;

/// Number of 250ms monitor timer ticks before retrying an uncompleted auto-restore (~1s).
const AUTO_RESTORE_RETRY_TICKS: u32 = 4;
/// Maximum automatic restore attempts per minimized episode before entering Failed.
const MAX_AUTO_RESTORE_ATTEMPTS: u32 = 2;
/// Cooldown window (in 250ms ticks) to detect rapid minimize/restore thrashing (~1s).
const RAPID_MINIMIZE_WINDOW_TICKS: u32 = 4;
/// Rapid minimize/restore cycles within the cooldown window before tripping the circuit-breaker.
const MAX_RAPID_MINIMIZE_CYCLES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestorePhase {
    Normal,
    Restoring { attempts: u32, ticks_waiting: u32 },
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MonitorTickOutcome {
    pub minimized_changed: bool,
    pub is_minimized: bool,
    pub trigger_restore_behind: bool,
    pub bury_source_behind: bool,
    pub repaint_needed: bool,
}

/// Deterministic state machine governing automatic background restoration of minimized PiP sources.
///
/// Tracks restore attempts, pending z-order burial after asynchronous `ShowWindowAsync`, and a
/// rapid-minimize circuit-breaker so misbehaving windows cannot trigger infinite restore loops.
#[derive(Debug, Clone)]
pub struct MinimizedRestoreState {
    phase: RestorePhase,
    pending_bury: bool,
    ticks_since_restore: u32,
    rapid_minimize_cycles: u32,
}

impl MinimizedRestoreState {
    pub fn new(initially_minimized: bool) -> (Self, bool) {
        if initially_minimized {
            (
                Self {
                    phase: RestorePhase::Restoring {
                        attempts: 1,
                        ticks_waiting: 0,
                    },
                    pending_bury: true,
                    ticks_since_restore: 0,
                    rapid_minimize_cycles: 0,
                },
                true,
            )
        } else {
            (
                Self {
                    phase: RestorePhase::Normal,
                    pending_bury: false,
                    ticks_since_restore: RAPID_MINIMIZE_WINDOW_TICKS,
                    rapid_minimize_cycles: 0,
                },
                false,
            )
        }
    }

    pub fn is_minimized(&self) -> bool {
        !matches!(self.phase, RestorePhase::Normal)
    }

    pub fn is_restore_failed(&self) -> bool {
        matches!(self.phase, RestorePhase::Failed)
    }

    #[allow(dead_code)]
    pub fn phase(&self) -> RestorePhase {
        self.phase
    }

    /// Suppresses pending z-order burial when the user explicitly focuses the source window.
    pub fn on_manual_focus(&mut self) {
        self.pending_bury = false;
    }

    /// Requests a manual background restore (e.g. context menu or retry click after failure).
    /// Returns false if the source is already unminimized.
    pub fn request_manual_restore(&mut self, currently_minimized: bool) -> bool {
        if !currently_minimized {
            return false;
        }
        self.rapid_minimize_cycles = 0;
        self.phase = RestorePhase::Restoring {
            attempts: 1,
            ticks_waiting: 0,
        };
        self.pending_bury = true;
        true
    }

    pub fn on_tick(
        &mut self,
        is_now_minimized: bool,
        source_is_foreground: bool,
    ) -> MonitorTickOutcome {
        match (self.phase, is_now_minimized) {
            (RestorePhase::Normal, false) => {
                self.ticks_since_restore = self.ticks_since_restore.saturating_add(1);
                if self.ticks_since_restore >= RAPID_MINIMIZE_WINDOW_TICKS {
                    self.rapid_minimize_cycles = 0;
                }
                MonitorTickOutcome {
                    is_minimized: false,
                    ..Default::default()
                }
            }
            (RestorePhase::Restoring { .. } | RestorePhase::Failed, false) => {
                let bury_source_behind = self.pending_bury && !source_is_foreground;
                self.phase = RestorePhase::Normal;
                self.pending_bury = false;
                self.ticks_since_restore = 0;
                MonitorTickOutcome {
                    minimized_changed: true,
                    is_minimized: false,
                    trigger_restore_behind: false,
                    bury_source_behind,
                    repaint_needed: true,
                }
            }
            (RestorePhase::Normal, true) => {
                if self.ticks_since_restore < RAPID_MINIMIZE_WINDOW_TICKS {
                    self.rapid_minimize_cycles = self.rapid_minimize_cycles.saturating_add(1);
                } else {
                    self.rapid_minimize_cycles = 0;
                }
                if self.rapid_minimize_cycles >= MAX_RAPID_MINIMIZE_CYCLES {
                    self.phase = RestorePhase::Failed;
                    self.pending_bury = false;
                    MonitorTickOutcome {
                        minimized_changed: true,
                        is_minimized: true,
                        trigger_restore_behind: false,
                        bury_source_behind: false,
                        repaint_needed: true,
                    }
                } else {
                    self.phase = RestorePhase::Restoring {
                        attempts: 1,
                        ticks_waiting: 0,
                    };
                    self.pending_bury = true;
                    MonitorTickOutcome {
                        minimized_changed: true,
                        is_minimized: true,
                        trigger_restore_behind: true,
                        bury_source_behind: false,
                        repaint_needed: true,
                    }
                }
            }
            (
                RestorePhase::Restoring {
                    attempts,
                    ticks_waiting,
                },
                true,
            ) => {
                let next_wait = ticks_waiting.saturating_add(1);
                if next_wait >= AUTO_RESTORE_RETRY_TICKS {
                    if attempts < MAX_AUTO_RESTORE_ATTEMPTS {
                        self.phase = RestorePhase::Restoring {
                            attempts: attempts + 1,
                            ticks_waiting: 0,
                        };
                        MonitorTickOutcome {
                            minimized_changed: false,
                            is_minimized: true,
                            trigger_restore_behind: true,
                            bury_source_behind: false,
                            repaint_needed: false,
                        }
                    } else {
                        self.phase = RestorePhase::Failed;
                        self.pending_bury = false;
                        MonitorTickOutcome {
                            minimized_changed: false,
                            is_minimized: true,
                            trigger_restore_behind: false,
                            bury_source_behind: false,
                            repaint_needed: true,
                        }
                    }
                } else {
                    self.phase = RestorePhase::Restoring {
                        attempts,
                        ticks_waiting: next_wait,
                    };
                    MonitorTickOutcome {
                        is_minimized: true,
                        ..Default::default()
                    }
                }
            }
            (RestorePhase::Failed, true) => MonitorTickOutcome {
                is_minimized: true,
                ..Default::default()
            },
        }
    }
}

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
const MENU_HIDDEN_MODE: u32 = 1010;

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
    SetHiddenMode(bool),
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
    on_lifecycle: Option<Arc<dyn Fn(bool, &str, Option<&str>) + Send + Sync>>,
    last_minimized: bool,
    has_first_frame: bool,
    lifecycle: SourceLifecycleManager,
    taskbar: Option<TaskbarController>,
    recovery_db: Option<Arc<Database>>,
    event_hooks: Vec<isize>,
    started_at: std::time::Instant,
    last_interactive_exit_at: Option<std::time::Instant>,
    last_wgc_frame_at: std::time::Instant,
    wheel_accum_x: i32,
    wheel_accum_y: i32,
    skip_next_mode_d_lbuttonup: bool,
    last_clicked_child_hwnd: isize,
}

thread_local! {
    static STATE: RefCell<Option<WindowState>> = const { RefCell::new(None) };
    // Lock-free pair (source_hwnd, pip_hwnd) read by the out-of-context WinEventHook callback.
    static HOOK_TARGET: std::cell::Cell<(isize, isize)> = const { std::cell::Cell::new((0, 0)) };
}

unsafe extern "system" fn source_win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if id_object != OBJID_WINDOW.0 {
        return;
    }
    let (src_raw, pip_raw) = HOOK_TARGET.with(|c| c.get());
    if pip_raw != 0 && hwnd.0 as isize == src_raw {
        let _ = PostMessageW(
            HWND(pip_raw as *mut c_void),
            WM_PIP_SOURCE_EVENT,
            WPARAM(0),
            LPARAM(0),
        );
    }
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
    spawn_dwm_pip_window_with_lifecycle(
        source_hwnd_raw,
        process_name,
        title,
        requested_engine,
        initial_width,
        initial_opacity,
        initial_locked,
        offset_index,
        false,
        None,
        on_event,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_dwm_pip_window_with_lifecycle(
    source_hwnd_raw: isize,
    process_name: String,
    title: String,
    requested_engine: String,
    initial_width: i32,
    initial_opacity: f64,
    initial_locked: bool,
    offset_index: i32,
    auto_hide_on_start: bool,
    recovery_db: Option<Arc<Database>>,
    on_event: Arc<dyn Fn(&str, bool) + Send + Sync>,
    on_lifecycle: Option<Arc<dyn Fn(bool, &str, Option<&str>) + Send + Sync>>,
) -> Result<(PipWindowHandle, i32, i32, bool, String, Option<String>), String> {
    let (ready_tx, ready_rx) =
        mpsc::channel::<Result<(isize, i32, i32, bool, String, Option<String>), String>>();
    let (cmd_tx, cmd_rx) = mpsc::channel::<PipCommand>();

    thread::spawn(move || unsafe {
        // Initialize COM STA TaskbarController BEFORE WgcRenderer initializes WinRT (MTA) on this
        // thread so ITaskbarList::DeleteTab / AddTab work reliably for WGC browser sessions.
        let taskbar = match TaskbarController::new() {
            Ok(tb) => Some(tb),
            Err(e) => {
                eprintln!("KoDesk PiP: TaskbarController unavailable: {e}");
                None
            }
        };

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
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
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
        let (mut lifecycle, should_restore_now) = SourceLifecycleManager::new(is_min);
        lifecycle.set_auto_hide_on_minimize(auto_hide_on_start);

        // Register out-of-context WinEvent hooks scoped to the source window's (pid, tid)
        // for sub-10ms response to minimize/restore, destroy, and location changes.
        let mut src_pid: u32 = 0;
        let src_tid = GetWindowThreadProcessId(source_hwnd, Some(&mut src_pid));
        HOOK_TARGET.with(|c| c.set((source_hwnd.0 as isize, dest_hwnd.0 as isize)));
        let hook_flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut event_hooks: Vec<isize> = Vec::new();
        if src_pid != 0 {
            for (min_ev, max_ev) in [
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
            ] {
                let h = SetWinEventHook(
                    min_ev,
                    max_ev,
                    None,
                    Some(source_win_event_proc),
                    src_pid,
                    src_tid,
                    hook_flags,
                );
                if !h.is_invalid() {
                    event_hooks.push(h.0 as isize);
                }
            }
        }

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
                on_lifecycle,
                last_minimized: is_min,
                has_first_frame,
                lifecycle,
                taskbar,
                recovery_db,
                event_hooks,
                started_at: std::time::Instant::now(),
                last_interactive_exit_at: None,
                last_wgc_frame_at: std::time::Instant::now(),
                wheel_accum_x: 0,
                wheel_accum_y: 0,
                skip_next_mode_d_lbuttonup: false,
                last_clicked_child_hwnd: 0,
            });
        });

        if auto_hide_on_start && !is_window_elevated(source_hwnd_raw) {
            enable_hidden_mode(dest_hwnd);
        } else if should_restore_now {
            restore_source_behind(source_hwnd, dest_hwnd);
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

/// Restore a minimized source window in the background without activating it or stealing focus,
/// place it at the bottom of the Z-order, and keep the PiP window topmost.
///
/// Uses `ShowWindowAsync(SW_SHOWNOACTIVATE)` and `SetWindowPos(HWND_BOTTOM, SWP_ASYNCWINDOWPOS)`
/// so cross-thread or temporarily busy source windows never block the PiP UI thread.
unsafe fn restore_source_behind(source_hwnd: HWND, pip_hwnd: HWND) -> bool {
    if !IsWindow(source_hwnd).as_bool() || !IsIconic(source_hwnd).as_bool() {
        return false;
    }

    let fg_before = GetForegroundWindow();
    let shown = ShowWindowAsync(source_hwnd, SW_SHOWNOACTIVATE).as_bool();
    if !shown {
        eprintln!(
            "KoDesk PiP: ShowWindowAsync(SW_SHOWNOACTIVATE) returned false for source HWND {:?}",
            source_hwnd
        );
    }

    if let Err(e) = SetWindowPos(
        source_hwnd,
        HWND_BOTTOM,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
    ) {
        eprintln!(
            "KoDesk PiP: SetWindowPos(HWND_BOTTOM) failed for source HWND {:?}: {}",
            source_hwnd, e
        );
    }

    if IsWindow(pip_hwnd).as_bool() {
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

    let fg_after = GetForegroundWindow();
    if fg_after == source_hwnd && fg_before != source_hwnd {
        eprintln!(
            "KoDesk PiP: warning - foreground shifted from {:?} to source HWND {:?} during background restore",
            fg_before, source_hwnd
        );
    }

    shown
}

/// Push an already-unminimized source window behind other windows without activating it,
/// unless the user has brought it to the foreground.
unsafe fn bury_source_behind(source_hwnd: HWND, pip_hwnd: HWND) {
    if !IsWindow(source_hwnd).as_bool()
        || IsIconic(source_hwnd).as_bool()
        || GetForegroundWindow() == source_hwnd
    {
        return;
    }

    if let Err(e) = SetWindowPos(
        source_hwnd,
        HWND_BOTTOM,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
    ) {
        eprintln!(
            "KoDesk PiP: bury SetWindowPos(HWND_BOTTOM) failed for source HWND {:?}: {}",
            source_hwnd, e
        );
    }

    if IsWindow(pip_hwnd).as_bool() {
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
}

unsafe fn emit_lifecycle_update() {
    let payload = STATE.with(|s| {
        s.try_borrow().ok().and_then(|g| {
            g.as_ref().map(|st| {
                (
                    st.on_lifecycle.clone(),
                    st.lifecycle.is_hidden_mode(),
                    st.lifecycle.phase().as_str(),
                    st.lifecycle.fallback_reason().map(|r| r.to_string()),
                )
            })
        })
    });
    if let Some((Some(cb), hidden_mode, state_str, reason)) = payload {
        cb(hidden_mode, state_str, reason.as_deref());
    }
}

unsafe fn enable_hidden_mode(pip_hwnd: HWND) {
    enable_hidden_mode_inner(pip_hwnd, false);
}

unsafe fn enable_hidden_mode_inner(pip_hwnd: HWND, force_apply: bool) {
    let (src_hwnd, should_hide) = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                let req = if force_apply {
                    st.lifecycle.snapshot().is_none()
                } else {
                    st.lifecycle.request_hide()
                };
                return (Some(st.source_hwnd), req);
            }
        }
        (None, false)
    });
    let Some(src) = src_hwnd else {
        return;
    };
    if !should_hide {
        emit_lifecycle_update();
        return;
    }

    let res = STATE.with(|s| {
        if let Ok(guard) = s.try_borrow() {
            if let Some(st) = guard.as_ref() {
                // Use layered invisible (alpha=1 + WS_EX_TRANSPARENT) for WGC browser sessions so
                // the GPU swap chain never resets/blacks out, while keeping DWM windows off-screen.
                let use_layered = st.wgc.is_some();
                return apply_hidden_mode(src, pip_hwnd, st.taskbar.as_ref(), use_layered);
            }
        }
        Err("PiP state unavailable.".to_string())
    });

    match res {
        Ok(snap) => {
            let mut r = RECT::default();
            let already_hidden = if snap.used_layered {
                !IsIconic(src).as_bool()
            } else {
                !IsIconic(src).as_bool()
                    && GetWindowRect(src, &mut r).is_ok()
                    && is_rect_offscreen((r.left, r.top, r.right, r.bottom), virtual_screen_bounds())
            };
            let db_opt = STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        if already_hidden {
                            st.lifecycle.mark_hide_succeeded(snap.clone());
                        } else {
                            // Keep phase in Hiding so tick 1 re-applies off-screen move after
                            // async unmaximize/unminimize settles.
                            st.lifecycle.set_snapshot(snap.clone());
                        }
                        st.last_minimized = false;
                        return st.recovery_db.clone();
                    }
                }
                None
            });
            if let Some(db) = db_opt {
                if let Err(e) = db.save_hidden_window_recovery(&snap.to_recovery_record()) {
                    eprintln!("KoDesk PiP: failed to persist hidden recovery record: {}", e);
                }
            }
        }
        Err(err) => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        st.lifecycle.mark_hide_failed(err);
                    }
                }
            });
        }
    }
    let _ = InvalidateRect(pip_hwnd, None, true);
    emit_lifecycle_update();
}

unsafe fn disable_hidden_mode(pip_hwnd: HWND, activate: bool, sync_move: bool) {
    let extracted = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                let _ = st.lifecycle.request_unhide();
                let snap = st.lifecycle.take_snapshot();
                return Some((snap, st.recovery_db.clone()));
            }
        }
        None
    });
    if let Some((Some(snap), db_opt)) = extracted {
        STATE.with(|s| {
            if let Ok(guard) = s.try_borrow() {
                if let Some(st) = guard.as_ref() {
                    let _ = restore_from_hidden_mode(
                        &snap,
                        pip_hwnd,
                        st.taskbar.as_ref(),
                        activate,
                        sync_move,
                    );
                }
            }
        });
        if let Some(db) = db_opt {
            let _ = db.remove_hidden_window_recovery(snap.hwnd);
        }
    }
    let _ = InvalidateRect(pip_hwnd, None, true);
    emit_lifecycle_update();
}

unsafe fn request_manual_restore_behind(pip_hwnd: HWND) {
    let src_opt = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                if IsIconic(st.source_hwnd).as_bool()
                    && st.lifecycle.request_manual_restore(true)
                {
                    st.last_minimized = st.lifecycle.is_minimized();
                    return Some(st.source_hwnd);
                }
            }
        }
        None
    });
    if let Some(src) = src_opt {
        restore_source_behind(src, pip_hwnd);
        let _ = InvalidateRect(pip_hwnd, None, true);
    }
}

unsafe fn focus_source_with_state(pip_hwnd: HWND, src: HWND) {
    let had_hidden_snap = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                st.lifecycle.on_manual_focus();
                return st.lifecycle.snapshot().is_some();
            }
        }
        false
    });
    if had_hidden_snap {
        disable_hidden_mode(pip_hwnd, true, true);
    } else {
        focus_source(src);
        emit_lifecycle_update();
    }
}

unsafe fn toggle_interactive(hwnd: HWND) {
    let next_cb = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                st.interactive = !st.interactive;
                st.lifecycle.set_interactive(st.interactive);
                if !st.interactive {
                    st.wheel_accum_x = 0;
                    st.wheel_accum_y = 0;
                    st.last_interactive_exit_at = Some(std::time::Instant::now());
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
    emit_lifecycle_update();
}

unsafe fn set_interactive(hwnd: HWND, enabled: bool) {
    let cb_opt = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                if st.interactive != enabled {
                    st.interactive = enabled;
                    st.lifecycle.set_interactive(enabled);
                    if !enabled {
                        st.wheel_accum_x = 0;
                        st.wheel_accum_y = 0;
                        st.last_interactive_exit_at = Some(std::time::Instant::now());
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
    emit_lifecycle_update();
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

/// Returns true when a child window class is a non-interactive wrapper/overlay that
/// should be skipped during click/double-click hit-testing so messages reach the real
/// underlying control (e.g., Explorer's `DirectUIHWND` / `SysTreeView32`, or Chromium's
/// root `Chrome_WidgetWin_1`).
fn should_skip_child_class(class_name: &str, prefer_chrome_render_host: bool) -> bool {
    if class_name == "CtrlNotifySink" {
        return true;
    }
    if class_name == "Chrome_RenderWidgetHostHWND" && !prefer_chrome_render_host {
        // Chrome_RenderWidgetHostHWND is HTTRANSPARENT for clicks and drops WM_LBUTTONDOWN;
        // skipping it lets clicks route to Chrome_WidgetWin_1 (the root window).
        return true;
    }
    false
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
    if cls == "Chrome_RenderWidgetHostHWND" && search.prefer_chrome_render_host {
        search.chrome_render_host = Some(hwnd);
        return BOOL(0);
    }
    if should_skip_child_class(&cls, search.prefer_chrome_render_host) {
        return BOOL(1);
    }

    let area = (rc.right - rc.left) as i64 * (rc.bottom - rc.top) as i64;
    // Use `<=` so deeper child controls in EnumChildWindows pre-order traversal win over
    // equal-sized parent wrappers (e.g., DirectUIHWND over SHELLDLL_DefView, SysTreeView32
    // over NamespaceTreeControl).
    if search.best.map_or(true, |(_, best_area)| area <= best_area) {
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

/// Returns true for standard Win32 / Notepad / Scintilla text input child window classes
/// so keyboard forwarding can route directly to the editor control when unfocused.
fn is_text_input_class_name(cls: &str) -> bool {
    matches!(
        cls.to_ascii_lowercase().as_str(),
        "edit" | "richeditd2dpt" | "richedit50w" | "richedit20w" | "scintilla"
    )
}

unsafe extern "system" fn enum_find_text_input_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() || !IsWindowEnabled(hwnd).as_bool() {
        return BOOL(1);
    }
    let cls = window_class_name(hwnd);
    if is_text_input_class_name(&cls) {
        let out = &mut *(lparam.0 as *mut isize);
        *out = hwnd.0 as isize;
        return BOOL(0);
    }
    BOOL(1)
}

unsafe fn resolve_keyboard_target_hwnd(root: HWND) -> HWND {
    // 1. Prefer the thread's real focused child control when available.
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

    // 2. Fall back to the last child control clicked via PiP Interactive Mode.
    let last_clicked_raw = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|st| st.last_clicked_child_hwnd))
            .unwrap_or(0)
    });
    if last_clicked_raw != 0 {
        let last_clicked = HWND(last_clicked_raw as *mut c_void);
        if IsWindow(last_clicked).as_bool()
            && IsWindowVisible(last_clicked).as_bool()
            && IsWindowEnabled(last_clicked).as_bool()
            && IsChild(root, last_clicked).as_bool()
            && window_class_name(last_clicked) != "Chrome_RenderWidgetHostHWND"
        {
            return last_clicked;
        }
    }

    // 3. Fall back to the first visible enabled text input child (e.g., Notepad Edit / RichEditD2DPT).
    let mut found_text_input: isize = 0;
    let _ = EnumChildWindows(
        root,
        Some(enum_find_text_input_proc),
        LPARAM(&mut found_text_input as *mut isize as isize),
    );
    if found_text_input != 0 {
        return HWND(found_text_input as *mut c_void);
    }

    // 4. Default to root window.
    root
}

/// Returns true when a double-click inside the PiP window should be forwarded to the
/// source application instead of toggling Interactive Mode.
fn should_forward_double_click(interactive: bool, y: i32) -> bool {
    interactive && y >= HEADER_HEIGHT
}

enum MouseForwardEvent {
    LeftDown,
    LeftUp,
    LeftDoubleClick,
    Move(WPARAM),
}

thread_local! {
    static IN_SYNTHETIC_MOUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct SyntheticMouseGuard;
impl SyntheticMouseGuard {
    fn try_enter() -> Option<Self> {
        IN_SYNTHETIC_MOUSE.with(|flag| {
            if flag.get() {
                None
            } else {
                flag.set(true);
                Some(Self)
            }
        })
    }
}
impl Drop for SyntheticMouseGuard {
    fn drop(&mut self) {
        IN_SYNTHETIC_MOUSE.with(|flag| flag.set(false));
    }
}

struct PipClickThroughGuard {
    hwnd: HWND,
    orig_ex_style: i32,
}

impl PipClickThroughGuard {
    unsafe fn enter(hwnd: HWND) -> Self {
        let orig_ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        let _ = SetWindowLongW(
            hwnd,
            GWL_EXSTYLE,
            orig_ex_style | (WS_EX_TRANSPARENT.0 as i32),
        );
        Self { hwnd, orig_ex_style }
    }
}

impl Drop for PipClickThroughGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = SetWindowLongW(self.hwnd, GWL_EXSTYLE, self.orig_ex_style);
        }
    }
}

/// Maps virtual desktop screen coordinates into normalized `[0, 65535]` coordinates
#[cfg(test)]
fn normalize_virtual_screen_coord(x: i32, y: i32, vl: i32, vt: i32, vw: i32, vh: i32) -> (i32, i32) {
    let w = (vw - 1).max(1) as f64;
    let h = (vh - 1).max(1) as f64;
    let nx = (((x - vl) as f64) * 65535.0 / w).round().clamp(0.0, 65535.0) as i32;
    let ny = (((y - vt) as f64) * 65535.0 / h).round().clamp(0.0, 65535.0) as i32;
    (nx, ny)
}

/// Delivers real OS mouse clicks/double-clicks as a single atomic `SendInput` batch to a
/// Mode D (`alpha=1` invisible) source window (e.g., File Explorer `SysTreeView32` /
/// `DirectUIHWND` or browsers) that ignores background `PostMessageW` clicks.
///
/// Firing on `LeftUp` (and atomically moving -> clicking -> restoring cursor in one batch)
/// prevents the target app from entering `SetCapture` drag mode while the user's physical
/// button is still held and guarantees zero cursor jump or drift.
unsafe fn dispatch_mode_d_mouse_input(
    src: HWND,
    pip_hwnd: Option<HWND>,
    ex_style: i32,
    screen_pt: POINT,
    event: &MouseForwardEvent,
) {
    match event {
        MouseForwardEvent::LeftDown | MouseForwardEvent::Move(_) => return,
        MouseForwardEvent::LeftUp => {
            if pip_hwnd.is_some() {
                let skip = STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            if st.skip_next_mode_d_lbuttonup {
                                st.skip_next_mode_d_lbuttonup = false;
                                return true;
                            }
                        }
                    }
                    false
                });
                if skip {
                    return;
                }
            }
        }
        MouseForwardEvent::LeftDoubleClick => {
            if pip_hwnd.is_some() {
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(st) = guard.as_mut() {
                            st.skip_next_mode_d_lbuttonup = true;
                        }
                    }
                });
            }
        }
    }

    let Some(_reentry) = SyntheticMouseGuard::try_enter() else {
        return;
    };

    let mut orig_cursor = POINT::default();
    let have_orig = GetCursorPos(&mut orig_cursor).is_ok();

    let mut inputs = vec![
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

    if matches!(event, MouseForwardEvent::LeftDoubleClick) {
        inputs.push(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_LEFTDOWN,
                    ..Default::default()
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_LEFTUP,
                    ..Default::default()
                },
            },
        });
    }

    {
        // Keep LayeredWheelDispatchGuard active AND make pip_hwnd temporarily click-through
        // so SendInput passes straight into `src` even when pip_hwnd overlaps the target point.
        let _pip_ct = pip_hwnd.map(|p| PipClickThroughGuard::enter(p));
        let _guard = LayeredWheelDispatchGuard::enter(src, ex_style);
        let _ = SetCursorPos(screen_pt.x, screen_pt.y);
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        thread::sleep(std::time::Duration::from_millis(12));
        let mut _res = 0usize;
        let _ = SendMessageTimeoutW(
            src,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            30,
            Some(&mut _res),
        );
    }

    if have_orig {
        let _ = SetCursorPos(orig_cursor.x, orig_cursor.y);
    }

    if let Some(pip) = pip_hwnd {
        if IsWindow(pip).as_bool() {
            let _ = SetForegroundWindow(pip);
        }
    }
}

/// Only Windows File Explorer / Control Panel (`CabinetWClass`) empirically ignored
/// background `PostMessageW` clicks and required real `SendInput` cursor delivery.
/// Keeping Notepad, browsers, and other Mode D apps on `PostMessageW` guarantees zero
/// physical cursor teleporting.
fn requires_mode_d_sendinput_click(root_class_name: &str) -> bool {
    root_class_name == "CabinetWClass"
}

unsafe fn forward_mouse_to_source(
    pip_hwnd: HWND,
    pip_x: i32,
    pip_y: i32,
    event: MouseForwardEvent,
) {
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

    if !matches!(event, MouseForwardEvent::Move(_)) {
        let ex_style = GetWindowLongW(src, GWL_EXSTYLE);
        if is_layered_invisible_style(ex_style)
            && requires_mode_d_sendinput_click(&window_class_name(src))
        {
            dispatch_mode_d_mouse_input(src, Some(pip_hwnd), ex_style, target_screen_pt, &event);
            return;
        }
    }

    let target_hwnd = resolve_child_hwnd_at_screen_pt(src, target_screen_pt, false);
    if !matches!(event, MouseForwardEvent::Move(_)) && target_hwnd != src {
        STATE.with(|s| {
            if let Ok(mut guard) = s.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    st.last_clicked_child_hwnd = target_hwnd.0 as isize;
                }
            }
        });
    }
    let mut client_pt = target_screen_pt;
    let _ = ScreenToClient(target_hwnd, &mut client_pt);

    let lp = pack_lparam_point(client_pt.x, client_pt.y);
    match event {
        MouseForwardEvent::LeftDown => {
            let _ = PostMessageW(target_hwnd, WM_MOUSEMOVE, WPARAM(0), lp);
            let _ = PostMessageW(target_hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
        }
        MouseForwardEvent::LeftUp => {
            let _ = PostMessageW(target_hwnd, WM_LBUTTONUP, WPARAM(0), lp);
        }
        MouseForwardEvent::LeftDoubleClick => {
            let _ = PostMessageW(target_hwnd, WM_MOUSEMOVE, WPARAM(0), lp);
            let _ = PostMessageW(target_hwnd, WM_LBUTTONDBLCLK, WPARAM(1), lp);
        }
        MouseForwardEvent::Move(wp) => {
            let _ = PostMessageW(target_hwnd, WM_MOUSEMOVE, wp, lp);
        }
    }
}

unsafe fn forward_click_to_source(pip_hwnd: HWND, pip_x: i32, pip_y: i32, is_down: bool) {
    forward_mouse_to_source(
        pip_hwnd,
        pip_x,
        pip_y,
        if is_down {
            MouseForwardEvent::LeftDown
        } else {
            MouseForwardEvent::LeftUp
        },
    );
}

unsafe fn forward_dblclk_to_source(pip_hwnd: HWND, pip_x: i32, pip_y: i32) {
    forward_mouse_to_source(pip_hwnd, pip_x, pip_y, MouseForwardEvent::LeftDoubleClick);
}

unsafe fn forward_mouse_move_to_source(pip_hwnd: HWND, pip_x: i32, pip_y: i32, wparam: WPARAM) {
    forward_mouse_to_source(pip_hwnd, pip_x, pip_y, MouseForwardEvent::Move(wparam));
}

unsafe fn is_point_occluded_for_window(root: HWND, screen_pt: POINT) -> bool {
    let hit = WindowFromPoint(screen_pt);
    if hit.is_invalid() {
        return true;
    }
    !(hit == root || IsChild(root, hit).as_bool())
}

/// Returns true when a window has Mode D layered-invisible click-through styles applied
/// (`WS_EX_LAYERED | WS_EX_TRANSPARENT`), meaning it is visually transparent at alpha=1
/// and can safely be raised invisibly with `SWP_NOACTIVATE` for coordinate-aware wheel hit-testing.
fn is_layered_invisible_style(ex_style: i32) -> bool {
    let flags = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32;
    (ex_style & flags) == flags
}

/// Temporarily clears `WS_EX_TRANSPARENT` and raises a Mode D invisible window to
/// `HWND_TOPMOST` (with `SWP_NOACTIVATE`) so Chromium's `WindowFromPoint` wheel hit-test
/// succeeds for nested scrollable containers (chat popups, drawers, modals, iframes).
/// Always restores the original style and `HWND_BOTTOM` on drop.
struct LayeredWheelDispatchGuard {
    hwnd: HWND,
    orig_ex_style: i32,
}

impl LayeredWheelDispatchGuard {
    unsafe fn enter(hwnd: HWND, orig_ex_style: i32) -> Self {
        let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, orig_ex_style & !(WS_EX_TRANSPARENT.0 as i32));
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        Self { hwnd, orig_ex_style }
    }
}

impl Drop for LayeredWheelDispatchGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = SetWindowLongW(self.hwnd, GWL_EXSTYLE, self.orig_ex_style);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }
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
        let ex_style = GetWindowLongW(src, GWL_EXSTYLE);
        if is_layered_invisible_style(ex_style) {
            // Mode D (alpha=1 invisible browser): deliver coordinate-aware WM_MOUSEWHEEL /
            // WM_MOUSEHWHEEL while temporarily non-transparent & topmost (no activate) so
            // Chromium hit-tests nested scrollables accurately without any visual flash.
            let mut client_pt = target_screen_pt;
            let _ = ScreenToClient(target_hwnd, &mut client_pt);
            let client_lp = pack_lparam_point(client_pt.x, client_pt.y);
            let screen_lp = pack_lparam_point(target_screen_pt.x, target_screen_pt.y);
            let _guard = LayeredWheelDispatchGuard::enter(src, ex_style);
            let mut _res = 0usize;
            let _ = SendMessageTimeoutW(
                target_hwnd,
                WM_MOUSEMOVE,
                WPARAM(0),
                client_lp,
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut _res),
            );
            let _ = SendMessageTimeoutW(
                target_hwnd,
                msg,
                wparam,
                screen_lp,
                SMTO_ABORTIFHUNG,
                50,
                Some(&mut _res),
            );
            return;
        }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyForwardAction {
    /// Forward WM_KEYDOWN / WM_KEYUP and let the target app's TranslateMessage
    /// generate any WM_CHAR (used for shortcuts, Space, Enter, Backspace, Tab,
    /// navigation, function keys, and modifiers).
    ForwardKeyDownUp,
    /// Forward WM_CHAR only; skip WM_KEYDOWN / WM_KEYUP so the target app's
    /// TranslateMessage does not generate a duplicate WM_CHAR.
    ForwardCharOnly,
}

/// Decides whether a keystroke should be forwarded as WM_KEYDOWN/WM_KEYUP or
/// solely as WM_CHAR. Forwarding both causes every printable character to be
/// typed twice because both KoDesk's PiP message loop and the target window's
/// message loop call TranslateMessage.
fn classify_key_forwarding(vk: u16, ctrl_down: bool, alt_down: bool) -> KeyForwardAction {
    // Ctrl-only or Alt-only combinations are shortcuts/accelerators, not plain text.
    // AltGr reports both Ctrl and Alt down simultaneously, so treat that as text.
    if ctrl_down ^ alt_down {
        return KeyForwardAction::ForwardKeyDownUp;
    }

    match vk {
        0x30..=0x39 // '0'..'9'
        | 0x41..=0x5A // 'A'..'Z'
        | 0x60..=0x6F // VK_NUMPAD0..=VK_DIVIDE
        | 0xBA..=0xC0 // VK_OEM_1..=VK_OEM_3
        | 0xDB..=0xDF // VK_OEM_4..=VK_OEM_8
        | 0xE2 // VK_OEM_102
        | 0xE7 => KeyForwardAction::ForwardCharOnly, // VK_PACKET
        _ => KeyForwardAction::ForwardKeyDownUp,
    }
}

/// Returns true for WM_CHAR values that should be forwarded to the target window.
/// Control characters (< 0x20), Space (0x20), and DEL/Ctrl+Backspace (0x7F) are
/// already produced on the target side from the forwarded WM_KEYDOWN event.
fn should_forward_wm_char(ch: u32) -> bool {
    ch > 0x20 && ch != 0x7F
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

    let (title, is_min, restore_failed, lifecycle_phase, locked, interactive, has_wgc, has_first_frame) =
        STATE.with(|s| {
            s.try_borrow()
                .ok()
                .and_then(|g| {
                    g.as_ref().map(|st| {
                        (
                            st.title.clone(),
                            st.last_minimized,
                            st.lifecycle.is_restore_failed(),
                            st.lifecycle.phase(),
                            st.locked,
                            st.interactive,
                            st.wgc.is_some(),
                            st.has_first_frame,
                        )
                    })
                })
                .unwrap_or_else(|| {
                    (
                        "PiP".to_string(),
                        false,
                        false,
                        SourceLifecyclePhase::Visible,
                        false,
                        false,
                        false,
                        true,
                    )
                })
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
        right: (w - BTN_WIDTH * 4 - 6).max(20),
        bottom: HEADER_HEIGHT,
    };
    let _ = DrawTextW(
        hdc,
        &mut title_utf16,
        &mut title_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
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
        let overlay = if is_min && restore_failed {
            "Source window is minimized\nClick here to retry restoring behind"
        } else if is_min {
            "Restoring source in background..."
        } else if matches!(lifecycle_phase, SourceLifecyclePhase::Hiding { .. }) {
            "Hiding source..."
        } else if lifecycle_phase == SourceLifecyclePhase::CompatibilityFallback {
            "Capture unavailable while hidden\nRunning in background-visible mode"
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
                    focus_source_with_state(hwnd, src);
                }
            }
            PipCommand::RestoreBehind => {
                request_manual_restore_behind(hwnd);
            }
            PipCommand::SetHiddenMode(hidden) => {
                if hidden {
                    enable_hidden_mode(hwnd);
                } else {
                    disable_hidden_mode(hwnd, false, false);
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
    let (locked, interactive, opacity, is_min, hidden_mode) = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| {
                g.as_ref().map(|st| {
                    (
                        st.locked,
                        st.interactive,
                        st.opacity,
                        st.last_minimized,
                        st.lifecycle.is_hidden_mode(),
                    )
                })
            })
            .unwrap_or((false, false, 1.0, false, false))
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
    let _ = AppendMenuW(
        menu,
        if hidden_mode {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        },
        MENU_HIDDEN_MODE as usize,
        w!("Hide Source Window (Fully Hidden)"),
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
        MENU_HIDDEN_MODE => {
            if hidden_mode {
                disable_hidden_mode(hwnd, false, false);
            } else {
                enable_hidden_mode(hwnd);
            }
        }
        MENU_RESTORE_BEHIND => {
            request_manual_restore_behind(hwnd);
        }
        MENU_FOCUS => {
            if let Some(src) = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
            }) {
                focus_source_with_state(hwnd, src);
            }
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
                    st.last_wgc_frame_at = std::time::Instant::now();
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

unsafe fn run_monitor_tick(hwnd: HWND) {
    let snapshot = STATE.with(|s| {
        s.try_borrow().ok().and_then(|g| {
            g.as_ref().map(|st| {
                (
                    st.source_hwnd,
                    st.thumb_handle,
                    st.opacity,
                    st.visible,
                    st.has_first_frame,
                    st.started_at,
                    st.wgc.as_ref().map(|w| w.child_hwnd()),
                    st.last_src_size,
                    st.on_event.clone(),
                )
            })
        })
    });
    let Some((
        source_hwnd,
        thumb_handle,
        opacity,
        visible,
        has_first_frame,
        started_at,
        wgc_child_hwnd,
        last_src_size,
        on_event,
    )) = snapshot
    else {
        return;
    };

    if !IsWindow(source_hwnd).as_bool() {
        STATE.with(|s| {
            if let Ok(mut guard) = s.try_borrow_mut() {
                if let Some(st) = guard.as_mut() {
                    st.lifecycle.on_source_closed();
                    if let Some(db) = st.recovery_db.clone() {
                        let _ = db.remove_hidden_window_recovery(source_hwnd.0 as isize);
                    }
                }
            }
        });
        let _ = DestroyWindow(hwnd);
        return;
    }

    let is_min = IsIconic(source_hwnd).as_bool();
    let src_is_fg = GetForegroundWindow() == source_hwnd;
    let used_layered = STATE.with(|s| {
        s.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().and_then(|st| st.lifecycle.snapshot().map(|sn| sn.used_layered)))
            .unwrap_or(false)
    });
    let mut is_offscreen = used_layered && !is_min;
    if !used_layered {
        let mut src_rect = RECT::default();
        if GetWindowRect(source_hwnd, &mut src_rect).is_ok() {
            let vb = virtual_screen_bounds();
            is_offscreen = is_rect_offscreen(
                (src_rect.left, src_rect.top, src_rect.right, src_rect.bottom),
                vb,
            );
        }
    }
    let capture_healthy = if let Some(t) = thumb_handle {
        DwmQueryThumbnailSourceSize(t)
            .map(|sz| sz.cx > 0 && sz.cy > 0)
            .unwrap_or(false)
    } else {
        // Give WGC a startup grace period before the first WM_PIP_FRAME arrives so browsers
        // are not immediately kicked out of hidden mode on tick 0.
        has_first_frame || started_at.elapsed() < std::time::Duration::from_secs(5)
    };

    let outcome = STATE.with(|s| {
        if let Ok(mut guard) = s.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                let o = st
                    .lifecycle
                    .on_tick(is_min, src_is_fg, is_offscreen, capture_healthy);
                st.last_minimized = o.is_minimized;
                return Some(o);
            }
        }
        None
    });
    let Some(outcome) = outcome else {
        return;
    };

    if outcome.trigger_restore_behind {
        restore_source_behind(source_hwnd, hwnd);
    }
    if outcome.bury_source_behind {
        bury_source_behind(source_hwnd, hwnd);
    }
    if outcome.reapply_primary_offscreen {
        move_to_primary_offscreen(source_hwnd, hwnd);
        STATE.with(|s| {
            if let Ok(guard) = s.try_borrow() {
                if let Some(st) = guard.as_ref() {
                    if let Some(tb) = st.taskbar.as_ref() {
                        let _ = tb.delete_tab(source_hwnd);
                    }
                }
            }
        });
    }
    if outcome.retry_alternate_offscreen {
        move_to_alternate_offscreen(source_hwnd, hwnd);
    }
    if outcome.reassert_taskbar_hide {
        STATE.with(|s| {
            if let Ok(guard) = s.try_borrow() {
                if let Some(st) = guard.as_ref() {
                    if let Some(tb) = st.taskbar.as_ref() {
                        let _ = tb.delete_tab(source_hwnd);
                    }
                }
            }
        });
    }
    if outcome.enter_hidden_mode {
        enable_hidden_mode_inner(hwnd, true);
    }
    if outcome.exit_hidden_mode {
        disable_hidden_mode(hwnd, false, false);
    }
    if outcome.minimized_changed {
        if let Some(t) = thumb_handle {
            apply_thumbnail(hwnd, t, opacity, visible && !outcome.is_minimized);
        }
        if let Some(child_hwnd) = wgc_child_hwnd {
            let show = should_show_wgc_surface(visible, outcome.is_minimized, has_first_frame);
            let _ = ShowWindow(child_hwnd, if show { SW_SHOWNA } else { SW_HIDE });
        }
        on_event("minimized", outcome.is_minimized);
    } else if !outcome.is_minimized {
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
    if outcome.phase_changed {
        emit_lifecycle_update();
    }
    if outcome.repaint_needed {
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
        WM_PIP_SOURCE_EVENT => {
            // Do not burn Hiding settle ticks on burst WinEventHook notifications; let the
            // steady 250ms WM_TIMER drive Hiding/retry pacing.
            let is_hiding = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| {
                        g.as_ref()
                            .map(|st| matches!(st.lifecycle.phase(), SourceLifecyclePhase::Hiding { .. }))
                    })
                    .unwrap_or(false)
            });
            if !is_hiding {
                run_monitor_tick(hwnd);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint_pip_window(hwnd);
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let ht = (lparam.0 & 0xffff) as u32;
            if ht == HTCLIENT {
                if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
                    SetCursor(arrow);
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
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
                HeaderHit::Interactive => {
                    toggle_interactive(hwnd);
                }
                HeaderHit::Focus => {
                    if let Some(src) = STATE.with(|s| {
                        s.try_borrow()
                            .ok()
                            .and_then(|g| g.as_ref().map(|st| st.source_hwnd))
                    }) {
                        focus_source_with_state(hwnd, src);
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
                    let (is_min, restore_failed, locked, interactive) = STATE.with(|s| {
                        s.try_borrow()
                            .ok()
                            .and_then(|g| {
                                g.as_ref().map(|st| {
                                    (
                                        st.last_minimized,
                                        st.lifecycle.is_restore_failed(),
                                        st.locked,
                                        st.interactive,
                                    )
                                })
                            })
                            .unwrap_or((false, false, false, false))
                    });
                    if is_min && restore_failed {
                        request_manual_restore_behind(hwnd);
                    } else if is_min {
                        // Automatic background restoration is already in flight; allow dragging if unlocked.
                        if !locked {
                            let _ = ReleaseCapture();
                            let _ = SendMessageW(
                                hwnd,
                                WM_NCLBUTTONDOWN,
                                WPARAM(HTCAPTION as usize),
                                LPARAM(0),
                            );
                        }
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
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if interactive && y >= HEADER_HEIGHT {
                forward_mouse_move_to_source(hwnd, x, y, wparam);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if should_forward_double_click(interactive, y) {
                forward_dblclk_to_source(hwnd, x, y);
            } else {
                toggle_interactive(hwnd);
            }
            LRESULT(0)
        }
        WM_NCLBUTTONDBLCLK => {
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
            let (interactive, recently_exited_interactive) = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|st| {
                            let recent = st
                                .last_interactive_exit_at
                                .map(|t| t.elapsed() < std::time::Duration::from_millis(750))
                                .unwrap_or(false);
                            (st.interactive, recent)
                        })
                    })
                    .unwrap_or((false, false))
            });
            if wparam.0 == VK_ESCAPE.0 as usize {
                if interactive {
                    set_interactive(hwnd, false);
                } else if !recently_exited_interactive {
                    let _ = DestroyWindow(hwnd);
                }
            } else if interactive {
                let ctrl_down = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                let alt_down = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                if classify_key_forwarding(wparam.0 as u16, ctrl_down, alt_down)
                    == KeyForwardAction::ForwardKeyDownUp
                {
                    forward_key_to_source(WM_KEYDOWN, wparam, lparam);
                }
            }
            LRESULT(0)
        }
        WM_KEYUP => {
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if interactive {
                let ctrl_down = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                let alt_down = (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
                if classify_key_forwarding(wparam.0 as u16, ctrl_down, alt_down)
                    == KeyForwardAction::ForwardKeyDownUp
                {
                    forward_key_to_source(WM_KEYUP, wparam, lparam);
                }
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let interactive = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|st| st.interactive))
                    .unwrap_or(false)
            });
            if interactive && should_forward_wm_char(wparam.0 as u32) {
                forward_key_to_source(WM_CHAR, wparam, lparam);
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
                run_monitor_tick(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_MONITOR_ID);
            let _ = KillTimer(hwnd, TIMER_WGC_PUMP_ID);
            HOOK_TARGET.with(|c| c.set((0, 0)));
            if let Some(mut st) =
                STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.take()))
            {
                for h_raw in st.event_hooks.drain(..) {
                    let _ = UnhookWinEvent(HWINEVENTHOOK(h_raw as *mut c_void));
                }
                if let Some(snap) = st.lifecycle.take_snapshot() {
                    let _ = restore_from_hidden_mode(
                        &snap,
                        hwnd,
                        st.taskbar.as_ref(),
                        false,
                        true,
                    );
                    if let Some(db) = st.recovery_db.as_ref() {
                        let _ = db.remove_hidden_window_recovery(snap.hwnd);
                    }
                }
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

    // ─── MinimizedRestoreState Unit Tests ─────────────────────────────────────

    #[test]
    fn restore_state_initially_minimized_triggers_restore_and_buries_on_unminimize() {
        let (mut st, should_restore) = MinimizedRestoreState::new(true);
        assert!(should_restore);
        assert!(st.is_minimized());
        assert!(!st.is_restore_failed());
        assert_eq!(
            st.phase(),
            RestorePhase::Restoring {
                attempts: 1,
                ticks_waiting: 0
            }
        );

        let out = st.on_tick(false, false);
        assert!(out.minimized_changed);
        assert!(!out.is_minimized);
        assert!(out.bury_source_behind);
        assert!(!out.trigger_restore_behind);
        assert!(out.repaint_needed);
        assert_eq!(st.phase(), RestorePhase::Normal);
    }

    #[test]
    fn restore_state_minimized_during_pip_auto_restores_and_buries() {
        let (mut st, should_restore) = MinimizedRestoreState::new(false);
        assert!(!should_restore);
        assert!(!st.is_minimized());

        let min_out = st.on_tick(true, false);
        assert!(min_out.minimized_changed);
        assert!(min_out.is_minimized);
        assert!(min_out.trigger_restore_behind);
        assert!(!min_out.bury_source_behind);
        assert!(min_out.repaint_needed);

        // Next tick while still waiting does not spam restore calls
        let wait_out = st.on_tick(true, false);
        assert!(!wait_out.minimized_changed);
        assert!(!wait_out.trigger_restore_behind);
        assert!(!wait_out.repaint_needed);

        // Once unminimized, buries source behind and resumes live
        let res_out = st.on_tick(false, false);
        assert!(res_out.minimized_changed);
        assert!(!res_out.is_minimized);
        assert!(res_out.bury_source_behind);
        assert!(res_out.repaint_needed);
    }

    #[test]
    fn restore_state_external_restore_after_failure_and_foreground_skips_bury() {
        let (mut st, _) = MinimizedRestoreState::new(false);
        let _ = st.on_tick(true, false);
        // Advance until retry and then failure
        for _ in 0..(AUTO_RESTORE_RETRY_TICKS * MAX_AUTO_RESTORE_ATTEMPTS) {
            let _ = st.on_tick(true, false);
        }
        assert!(st.is_restore_failed());

        // External restore after failure clears Failed and does NOT bury
        let out = st.on_tick(false, false);
        assert!(out.minimized_changed);
        assert!(!out.is_minimized);
        assert!(!out.bury_source_behind);
        assert_eq!(st.phase(), RestorePhase::Normal);

        // If source is foreground when unminimized, do NOT bury it
        let _ = st.on_tick(true, false);
        let fg_out = st.on_tick(false, true);
        assert!(fg_out.minimized_changed);
        assert!(!fg_out.bury_source_behind);
    }

    #[test]
    fn restore_state_manual_focus_suppresses_bury() {
        let (mut st, _) = MinimizedRestoreState::new(true);
        st.on_manual_focus();
        let out = st.on_tick(false, false);
        assert!(out.minimized_changed);
        assert!(!out.is_minimized);
        assert!(!out.bury_source_behind);
    }

    #[test]
    fn restore_state_repeated_spaced_cycles_stay_healthy() {
        let (mut st, _) = MinimizedRestoreState::new(false);
        for _ in 0..5 {
            let min_out = st.on_tick(true, false);
            assert!(min_out.trigger_restore_behind);
            assert!(!st.is_restore_failed());
            let res_out = st.on_tick(false, false);
            assert!(!res_out.is_minimized);
            for _ in 0..RAPID_MINIMIZE_WINDOW_TICKS {
                let noop = st.on_tick(false, false);
                assert!(!noop.minimized_changed);
                assert!(!noop.trigger_restore_behind);
            }
        }
        assert_eq!(st.phase(), RestorePhase::Normal);
    }

    #[test]
    fn restore_state_rapid_minimize_loop_trips_circuit_breaker() {
        let (mut st, _) = MinimizedRestoreState::new(false);
        let mut tripped = false;
        for _ in 0..(MAX_RAPID_MINIMIZE_CYCLES + 2) {
            let min_out = st.on_tick(true, false);
            if st.is_restore_failed() {
                assert!(!min_out.trigger_restore_behind);
                tripped = true;
                break;
            }
            assert!(min_out.trigger_restore_behind);
            let _ = st.on_tick(false, false);
        }
        assert!(tripped, "rapid minimize loop must trip circuit breaker to Failed");
        // Additional ticks in Failed state remain silent no-ops
        let idle = st.on_tick(true, false);
        assert!(!idle.trigger_restore_behind);
        assert!(!idle.repaint_needed);
    }

    #[test]
    fn restore_state_retries_once_then_fails_and_manual_retry_resets() {
        let (mut st, _) = MinimizedRestoreState::new(false);
        let first = st.on_tick(true, false);
        assert!(first.trigger_restore_behind);

        // Wait until first retry fires
        let mut retries = 0;
        for _ in 0..AUTO_RESTORE_RETRY_TICKS {
            if st.on_tick(true, false).trigger_restore_behind {
                retries += 1;
            }
        }
        assert_eq!(retries, 1);
        assert_eq!(
            st.phase(),
            RestorePhase::Restoring {
                attempts: 2,
                ticks_waiting: 0
            }
        );

        // Wait until Failed state
        for _ in 0..(AUTO_RESTORE_RETRY_TICKS - 1) {
            let o = st.on_tick(true, false);
            assert!(!o.trigger_restore_behind);
            assert!(!st.is_restore_failed());
        }
        let fail_out = st.on_tick(true, false);
        assert!(st.is_restore_failed());
        assert!(!fail_out.trigger_restore_behind);
        assert!(fail_out.repaint_needed);

        // Manual retry resets state cleanly
        assert!(st.request_manual_restore(true));
        assert_eq!(
            st.phase(),
            RestorePhase::Restoring {
                attempts: 1,
                ticks_waiting: 0
            }
        );
    }

    #[test]
    fn restore_state_already_restored_is_noop() {
        let (mut st, should_restore) = MinimizedRestoreState::new(false);
        assert!(!should_restore);
        assert!(!st.request_manual_restore(false));
        for _ in 0..10 {
            let out = st.on_tick(false, false);
            assert!(!out.minimized_changed);
            assert!(!out.trigger_restore_behind);
            assert!(!out.bury_source_behind);
            assert!(!out.repaint_needed);
        }
    }

    // ─── Real Windows Win32 Integration Tests ─────────────────────────────────

    mod win32_integration {
        use super::*;
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Mutex,
        };
        use std::time::{Duration, Instant};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindow, GetWindowLongW, GWL_EXSTYLE, GW_HWNDNEXT, SW_MINIMIZE, WS_OVERLAPPEDWINDOW,
        };

        // Serialize Win32 window/foreground tests so parallel cargo test threads don't collide.
        static WIN32_TEST_LOCK: Mutex<()> = Mutex::new(());

        struct TestWindow {
            hwnd_raw: isize,
            thread: Option<thread::JoinHandle<()>>,
        }

        impl TestWindow {
            fn spawn(title: &str) -> Self {
                let (tx, rx) = mpsc::channel::<isize>();
                let title_owned = title.to_string();
                let handle = thread::spawn(move || unsafe {
                    unsafe extern "system" fn test_wnd_proc(
                        hwnd: HWND,
                        msg: u32,
                        wparam: WPARAM,
                        lparam: LPARAM,
                    ) -> LRESULT {
                        if msg == WM_DESTROY {
                            PostQuitMessage(0);
                            return LRESULT(0);
                        }
                        DefWindowProcW(hwnd, msg, wparam, lparam)
                    }

                    let hinst = GetModuleHandleW(None).expect("GetModuleHandleW");
                    let class_name = w!("KoDeskPipTestSourceWnd");
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(test_wnd_proc),
                        hInstance: hinst.into(),
                        lpszClassName: class_name,
                        ..Default::default()
                    };
                    let _ = RegisterClassW(&wc);

                    let title_w: Vec<u16> = title_owned
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                    let hwnd = CreateWindowExW(
                        Default::default(),
                        class_name,
                        windows::core::PCWSTR(title_w.as_ptr()),
                        WS_OVERLAPPEDWINDOW,
                        120,
                        120,
                        480,
                        320,
                        None,
                        None,
                        hinst,
                        None,
                    )
                    .expect("CreateWindowExW test window");
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

                    let _ = tx.send(hwnd.0 as isize);

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                });

                let hwnd_raw = rx.recv().expect("test window hwnd");
                Self {
                    hwnd_raw,
                    thread: Some(handle),
                }
            }

            fn hwnd(&self) -> HWND {
                HWND(self.hwnd_raw as *mut c_void)
            }

            fn destroy(mut self) {
                unsafe {
                    let h = self.hwnd();
                    if IsWindow(h).as_bool() {
                        let _ = PostMessageW(h, windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                if let Some(t) = self.thread.take() {
                    let _ = t.join();
                }
            }
        }

        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    let h = self.hwnd();
                    if IsWindow(h).as_bool() {
                        let _ = PostMessageW(h, windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                if let Some(t) = self.thread.take() {
                    let _ = t.join();
                }
            }
        }

        unsafe fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
            let start = Instant::now();
            while start.elapsed() < timeout {
                if pred() {
                    return true;
                }
                thread::sleep(Duration::from_millis(40));
            }
            pred()
        }

        unsafe fn is_above_in_z_order(upper: HWND, lower: HWND) -> bool {
            let mut cur = GetWindow(upper, GW_HWNDNEXT);
            while let Ok(next) = cur {
                if next.is_invalid() {
                    return false;
                }
                if next == lower {
                    return true;
                }
                cur = GetWindow(next, GW_HWNDNEXT);
            }
            false
        }

        #[test]
        fn win32_auto_restores_minimized_source_during_dwm_pip_without_stealing_focus() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let anchor = TestWindow::spawn("KoDesk Test Anchor");
                let src = TestWindow::spawn("KoDesk Test Source DWM");
                let _ = SetForegroundWindow(anchor.hwnd());
                let fg_anchor_ok = GetForegroundWindow() == anchor.hwnd();

                let events: Arc<Mutex<Vec<(String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
                let events_cb = events.clone();
                let on_event: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |k, v| {
                    events_cb.lock().unwrap().push((k.to_string(), v));
                });

                let (pip, _, _, initially_min, engine, _) = spawn_dwm_pip_window(
                    src.hwnd_raw,
                    "notepad.exe".to_string(),
                    "KoDesk Test Source DWM".to_string(),
                    "dwm".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    on_event,
                )
                .expect("spawn_dwm_pip_window");
                assert_eq!(engine, "dwm");
                assert!(!initially_min);
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                // Minimize source window after PiP is active — NO manual click performed!
                let _ = ShowWindowAsync(src.hwnd(), SW_MINIMIZE);
                assert!(
                    wait_until(Duration::from_secs(2), || IsIconic(src.hwnd()).as_bool()),
                    "source window did not minimize"
                );

                // Verify KoDesk automatically restores source behind PiP
                assert!(
                    wait_until(Duration::from_secs(3), || !IsIconic(src.hwnd()).as_bool()),
                    "source window was NOT automatically restored behind PiP"
                );

                // Foreground ownership check
                let fg_after = GetForegroundWindow();
                assert_ne!(
                    fg_after,
                    src.hwnd(),
                    "automatic background restore must NOT steal foreground focus to source"
                );
                if fg_anchor_ok {
                    assert_eq!(
                        fg_after,
                        anchor.hwnd(),
                        "anchor window should retain foreground focus"
                    );
                }

                // PiP must remain topmost and above source in Z-order
                let ex_style = GetWindowLongW(pip_hwnd, GWL_EXSTYLE) as u32;
                assert_ne!(ex_style & WS_EX_TOPMOST.0, 0, "PiP window must stay WS_EX_TOPMOST");
                assert!(
                    is_above_in_z_order(pip_hwnd, src.hwnd()),
                    "PiP window must stay above restored source window in Z-order"
                );

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                src.destroy();
                anchor.destroy();
            }
        }

        #[test]
        fn win32_initially_minimized_source_auto_restores_behind_pip() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let anchor = TestWindow::spawn("KoDesk Test Anchor InitMin");
                let src = TestWindow::spawn("KoDesk Test Initially Minimized");
                let _ = ShowWindowAsync(src.hwnd(), SW_MINIMIZE);
                assert!(wait_until(Duration::from_secs(2), || {
                    IsIconic(src.hwnd()).as_bool()
                }));
                let _ = SetForegroundWindow(anchor.hwnd());
                let fg_before = GetForegroundWindow();
                eprintln!(
                    "InitMin fg_before={fg_before:?} anchor={:?} src={:?}",
                    anchor.hwnd(),
                    src.hwnd()
                );

                let resumed = Arc::new(AtomicBool::new(false));
                let resumed_cb = resumed.clone();
                let on_event: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |k, v| {
                    if k == "minimized" && !v {
                        resumed_cb.store(true, Ordering::Release);
                    }
                });

                let (pip, _, _, initially_min, _, _) = spawn_dwm_pip_window(
                    src.hwnd_raw,
                    "notepad.exe".to_string(),
                    "KoDesk Test Initially Minimized".to_string(),
                    "dwm".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    on_event,
                )
                .expect("spawn_dwm_pip_window");
                assert!(initially_min);
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                assert!(
                    wait_until(Duration::from_secs(3), || !IsIconic(src.hwnd()).as_bool()),
                    "initially minimized source window did not auto-restore"
                );
                assert!(
                    wait_until(Duration::from_secs(2), || resumed.load(Ordering::Acquire)),
                    "expected minimized=false event after auto-restore"
                );
                let fg_after = GetForegroundWindow();
                eprintln!("InitMin fg_after={fg_after:?}");
                if fg_before != src.hwnd() {
                    assert_ne!(
                        fg_after,
                        src.hwnd(),
                        "automatic background restore must NOT steal foreground focus to source"
                    );
                }

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                src.destroy();
                anchor.destroy();
            }
        }

        #[test]
        fn win32_multiple_simultaneous_pip_sessions_restore_independently() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let src1 = TestWindow::spawn("KoDesk Test Multi 1");
                let src2 = TestWindow::spawn("KoDesk Test Multi 2");
                let noop: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(|_, _| {});

                let (pip1, _, _, _, _, _) = spawn_dwm_pip_window(
                    src1.hwnd_raw,
                    "notepad.exe".to_string(),
                    "Multi 1".to_string(),
                    "dwm".to_string(),
                    320,
                    1.0,
                    false,
                    0,
                    noop.clone(),
                )
                .expect("spawn pip1");
                let (pip2, _, _, _, _, _) = spawn_dwm_pip_window(
                    src2.hwnd_raw,
                    "notepad.exe".to_string(),
                    "Multi 2".to_string(),
                    "dwm".to_string(),
                    320,
                    1.0,
                    false,
                    1,
                    noop,
                )
                .expect("spawn pip2");

                let _ = ShowWindowAsync(src1.hwnd(), SW_MINIMIZE);
                let _ = ShowWindowAsync(src2.hwnd(), SW_MINIMIZE);

                assert!(
                    wait_until(Duration::from_secs(3), || {
                        !IsIconic(src1.hwnd()).as_bool() && !IsIconic(src2.hwnd()).as_bool()
                    }),
                    "both simultaneous PiP source windows must auto-restore independently"
                );

                let p1_hwnd = HWND(pip1.hwnd_raw as *mut c_void);
                let p2_hwnd = HWND(pip2.hwnd_raw as *mut c_void);
                let _ = pip1.send(PipCommand::Close);
                let _ = pip2.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || {
                    !IsWindow(p1_hwnd).as_bool() && !IsWindow(p2_hwnd).as_bool()
                });
                src1.destroy();
                src2.destroy();
            }
        }

        #[test]
        fn win32_source_closed_cleans_up_pip_session() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let src = TestWindow::spawn("KoDesk Test Close Cleanup");
                let closed = Arc::new(AtomicBool::new(false));
                let closed_cb = closed.clone();
                let on_event: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |k, v| {
                    if k == "closed" && v {
                        closed_cb.store(true, Ordering::Release);
                    }
                });

                let (pip, _, _, _, _, _) = spawn_dwm_pip_window(
                    src.hwnd_raw,
                    "notepad.exe".to_string(),
                    "Close Cleanup".to_string(),
                    "dwm".to_string(),
                    320,
                    1.0,
                    false,
                    0,
                    on_event,
                )
                .expect("spawn_dwm_pip_window");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                src.destroy();

                assert!(
                    wait_until(Duration::from_secs(2), || closed.load(Ordering::Acquire)),
                    "PiP session did not emit closed event after source window closed"
                );
                assert!(
                    wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool()),
                    "PiP HWND was not destroyed after source window closed"
                );
            }
        }

        #[test]
        fn win32_wgc_auto_restores_minimized_source() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let anchor = TestWindow::spawn("KoDesk Test Anchor WGC");
                let src = TestWindow::spawn("KoDesk Test WGC Auto Restore");
                let _ = SetForegroundWindow(anchor.hwnd());
                let fg_before = GetForegroundWindow();
                let noop: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(|_, _| {});
                let (pip, _, _, _, active_engine, fallback) = spawn_dwm_pip_window(
                    src.hwnd_raw,
                    "chrome.exe".to_string(),
                    "KoDesk Test WGC Auto Restore".to_string(),
                    "wgc".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    noop,
                )
                .expect("spawn WGC pip");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                eprintln!(
                    "WGC test active_engine={active_engine} fallback={fallback:?} fg_before={fg_before:?} anchor={:?} src={:?}",
                    anchor.hwnd(),
                    src.hwnd()
                );

                let _ = ShowWindowAsync(src.hwnd(), SW_MINIMIZE);
                assert!(wait_until(Duration::from_secs(2), || {
                    IsIconic(src.hwnd()).as_bool()
                }));
                assert!(
                    wait_until(Duration::from_secs(3), || !IsIconic(src.hwnd()).as_bool()),
                    "WGC PiP source window did not auto-restore"
                );
                let fg_after = GetForegroundWindow();
                eprintln!("WGC test fg_after={fg_after:?}");
                if fg_before != src.hwnd() {
                    assert_ne!(
                        fg_after,
                        src.hwnd(),
                        "WGC automatic background restore must NOT steal foreground focus to source"
                    );
                }

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                src.destroy();
                anchor.destroy();
            }
        }

        struct ExternalTestWindow {
            child: std::process::Child,
            hwnd_raw: isize,
        }

        impl ExternalTestWindow {
            fn spawn(title: &str) -> Self {
                use std::io::{BufRead, BufReader};
                use std::process::{Command, Stdio};

                let script = format!(
                    "Add-Type -AssemblyName System.Windows.Forms; \
                     Add-Type -Namespace W -Name U -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool ShowWindow(IntPtr h, int c);'; \
                     $f = New-Object System.Windows.Forms.Form; \
                     $f.Text = '{}'; $f.Width = 420; $f.Height = 280; \
                     $f.StartPosition = 'Manual'; $f.Left = 180; $f.Top = 180; \
                     $h = $f.Handle; \
                     [W.U]::ShowWindow($h, 4) | Out-Null; \
                     [System.Windows.Forms.Application]::DoEvents(); \
                     [Console]::Out.WriteLine($h.ToInt64()); \
                     [Console]::Out.Flush(); \
                     [System.Windows.Forms.Application]::Run([System.Windows.Forms.ApplicationContext]::new($f));",
                    title.replace('\'', "''")
                );
                let mut child = Command::new("powershell.exe")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
                    .stdout(Stdio::piped())
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("spawn external PowerShell WinForms window");

                let stdout = child.stdout.take().expect("child stdout");
                let mut line = String::new();
                BufReader::new(stdout)
                    .read_line(&mut line)
                    .expect("read external window HWND");
                let hwnd_raw: isize = line
                    .trim()
                    .parse()
                    .expect("parse external window HWND");

                Self { child, hwnd_raw }
            }

            fn hwnd(&self) -> HWND {
                HWND(self.hwnd_raw as *mut c_void)
            }
        }

        impl Drop for ExternalTestWindow {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        #[test]
        fn win32_cross_process_auto_restore_preserves_foreground_focus() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let ext = ExternalTestWindow::spawn("KoDesk External PiP Test");
                assert!(
                    wait_until(Duration::from_secs(3), || IsWindow(ext.hwnd()).as_bool()),
                    "external test window did not appear"
                );

                let min_seen = Arc::new(AtomicBool::new(false));
                let resumed_seen = Arc::new(AtomicBool::new(false));
                let min_cb = min_seen.clone();
                let res_cb = resumed_seen.clone();
                let on_event: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |k, v| {
                    if k == "minimized" {
                        if v {
                            min_cb.store(true, Ordering::Release);
                        } else {
                            res_cb.store(true, Ordering::Release);
                        }
                    }
                });
                let (pip, _, _, initially_min, engine, _) = spawn_dwm_pip_window(
                    ext.hwnd_raw,
                    "powershell.exe".to_string(),
                    "KoDesk External PiP Test".to_string(),
                    "dwm".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    on_event,
                )
                .expect("spawn_dwm_pip_window for external window");
                assert_eq!(engine, "dwm");
                assert!(!initially_min);
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                // Minimize external window and capture foreground ownership before auto-restore.
                // Give the newly spawned WinForms window a moment to finish initial activation.
                thread::sleep(Duration::from_millis(120));
                let fg_before = GetForegroundWindow();
                let _ = ShowWindowAsync(ext.hwnd(), SW_MINIMIZE);
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        min_seen.load(Ordering::Acquire) || IsIconic(ext.hwnd()).as_bool()
                    }),
                    "external window did not minimize"
                );

                // KoDesk must automatically restore external window behind PiP without any click
                assert!(
                    wait_until(Duration::from_secs(4), || {
                        !IsIconic(ext.hwnd()).as_bool() && resumed_seen.load(Ordering::Acquire)
                    }),
                    "external window was NOT automatically restored behind PiP"
                );

                let fg_after = GetForegroundWindow();
                eprintln!(
                    "CrossProc fg_before={fg_before:?} fg_after={fg_after:?} ext={:?}",
                    ext.hwnd()
                );
                assert_ne!(
                    fg_after,
                    ext.hwnd(),
                    "automatic background restore must NOT steal foreground focus back to external source"
                );
                if fg_before != ext.hwnd() {
                    assert_eq!(
                        fg_after, fg_before,
                        "foreground window must remain unchanged across cross-process background restore"
                    );
                }

                let ex_style = GetWindowLongW(pip_hwnd, GWL_EXSTYLE) as u32;
                assert_ne!(ex_style & WS_EX_TOPMOST.0, 0, "PiP window must stay WS_EX_TOPMOST");
                assert!(
                    is_above_in_z_order(pip_hwnd, ext.hwnd()),
                    "PiP window must stay above restored external window in Z-order"
                );

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                drop(ext);
            }
        }

        #[test]
        fn win32_hidden_mode_hides_preserves_focus_and_restores_on_close() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let db = Arc::new(Database::open_in_memory().expect("in-memory db"));
                let ext = ExternalTestWindow::spawn("KoDesk Hidden Mode Test");
                assert!(wait_until(Duration::from_secs(3), || {
                    IsWindow(ext.hwnd()).as_bool()
                }));

                let mut orig_rc = RECT::default();
                GetWindowRect(ext.hwnd(), &mut orig_rc).expect("orig rect");
                let fg_before = GetForegroundWindow();

                let noop: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(|_, _| {});
                let (pip, _, _, _, _, _) = spawn_dwm_pip_window_with_lifecycle(
                    ext.hwnd_raw,
                    "powershell.exe".to_string(),
                    "KoDesk Hidden Mode Test".to_string(),
                    "dwm".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    false,
                    Some(db.clone()),
                    noop,
                    None,
                )
                .expect("spawn pip");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                // Enable Fully Hidden Mode
                pip.send(PipCommand::SetHiddenMode(true)).expect("hide cmd");
                let vb = virtual_screen_bounds();
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        let mut r = RECT::default();
                        GetWindowRect(ext.hwnd(), &mut r).is_ok()
                            && is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                    }),
                    "external window did not move off-screen in hidden mode"
                );

                // Recovery journal must contain the hidden window
                assert_eq!(db.list_hidden_window_recoveries().unwrap().len(), 1);
                // Foreground focus must remain unchanged (and never shift to hidden source)
                let fg_after = GetForegroundWindow();
                eprintln!(
                    "HiddenMode fg_before={fg_before:?} fg_after={fg_after:?} ext={:?}",
                    ext.hwnd()
                );
                assert_eq!(fg_after, fg_before);
                if fg_before != ext.hwnd() {
                    assert_ne!(fg_after, ext.hwnd());
                }
                // PiP must stay topmost
                let ex_style = GetWindowLongW(pip_hwnd, GWL_EXSTYLE) as u32;
                assert_ne!(ex_style & WS_EX_TOPMOST.0, 0);

                // Focus Original restores source back on-screen and clears journal
                pip.send(PipCommand::FocusSource).expect("focus cmd");
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        let mut r = RECT::default();
                        GetWindowRect(ext.hwnd(), &mut r).is_ok()
                            && !is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                    }),
                    "FocusSource did not restore hidden window on-screen"
                );
                assert!(
                    wait_until(Duration::from_secs(2), || {
                        db.list_hidden_window_recoveries().unwrap().is_empty()
                    }),
                    "recovery record was not cleared after FocusSource"
                );

                // Hide again, then close PiP — window must restore automatically and journal clear
                pip.send(PipCommand::SetHiddenMode(true)).expect("re-hide cmd");
                assert!(wait_until(Duration::from_secs(3), || {
                    let mut r = RECT::default();
                    GetWindowRect(ext.hwnd(), &mut r).is_ok()
                        && is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                }));
                let _ = pip.send(PipCommand::Close);
                assert!(wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool()));
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        let mut r = RECT::default();
                        GetWindowRect(ext.hwnd(), &mut r).is_ok()
                            && (r.left - orig_rc.left).abs() < 40
                            && (r.top - orig_rc.top).abs() < 40
                    }),
                    "closing PiP did not restore hidden window back to original position"
                );
                assert!(db.list_hidden_window_recoveries().unwrap().is_empty());
                drop(ext);
            }
        }

        #[test]
        fn win32_crash_recovery_restores_stranded_offscreen_window() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let db = Database::open_in_memory().expect("in-memory db");
                let ext = ExternalTestWindow::spawn("KoDesk Recovery Test");
                assert!(wait_until(Duration::from_secs(3), || {
                    IsWindow(ext.hwnd()).as_bool()
                }));

                let mut orig_rc = RECT::default();
                GetWindowRect(ext.hwnd(), &mut orig_rc).expect("orig rect");
                let snap = apply_hidden_mode(ext.hwnd(), HWND::default(), None, false)
                    .expect("apply_hidden_mode");
                db.save_hidden_window_recovery(&snap.to_recovery_record())
                    .expect("save recovery");

                let vb = virtual_screen_bounds();
                assert!(wait_until(Duration::from_secs(2), || {
                    let mut r = RECT::default();
                    GetWindowRect(ext.hwnd(), &mut r).is_ok()
                        && is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                }));

                let restored = crate::platform::windows::source_lifecycle::recover_stranded_hidden_windows(&db);
                assert_eq!(restored, 1);
                assert!(db.list_hidden_window_recoveries().unwrap().is_empty());
                assert!(wait_until(Duration::from_secs(3), || {
                    let mut r = RECT::default();
                    GetWindowRect(ext.hwnd(), &mut r).is_ok()
                        && (r.left - orig_rc.left).abs() < 40
                        && (r.top - orig_rc.top).abs() < 40
                }));
                drop(ext);
            }
        }

        #[test]
        fn win32_hidden_source_closed_cleans_up_without_errors() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let db = Arc::new(Database::open_in_memory().expect("in-memory db"));
                let ext = ExternalTestWindow::spawn("KoDesk Hidden Close Test");
                assert!(wait_until(Duration::from_secs(3), || {
                    IsWindow(ext.hwnd()).as_bool()
                }));
                let closed = Arc::new(AtomicBool::new(false));
                let closed_cb = closed.clone();
                let on_event: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |k, v| {
                    if k == "closed" && v {
                        closed_cb.store(true, Ordering::Release);
                    }
                });
                let (pip, _, _, _, _, _) = spawn_dwm_pip_window_with_lifecycle(
                    ext.hwnd_raw,
                    "powershell.exe".to_string(),
                    "KoDesk Hidden Close Test".to_string(),
                    "dwm".to_string(),
                    320,
                    1.0,
                    false,
                    0,
                    false,
                    Some(db.clone()),
                    on_event,
                    None,
                )
                .expect("spawn pip");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                let _ = pip.send(PipCommand::SetHiddenMode(true));
                let vb = virtual_screen_bounds();
                assert!(wait_until(Duration::from_secs(3), || {
                    let mut r = RECT::default();
                    GetWindowRect(ext.hwnd(), &mut r).is_ok()
                        && is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                }));

                // Kill source while hidden
                drop(ext);
                assert!(wait_until(Duration::from_secs(3), || {
                    closed.load(Ordering::Acquire)
                }));
                assert!(wait_until(Duration::from_secs(2), || {
                    !IsWindow(pip_hwnd).as_bool()
                }));
                assert!(db.list_hidden_window_recoveries().unwrap().is_empty());
            }
        }

        #[test]
        fn win32_event_driven_minimize_restore_is_fast() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let ext = ExternalTestWindow::spawn("KoDesk Fast Hook Test");
                assert!(wait_until(Duration::from_secs(3), || {
                    IsWindow(ext.hwnd()).as_bool()
                }));
                let min_seen = Arc::new(AtomicBool::new(false));
                let resumed_seen = Arc::new(AtomicBool::new(false));
                let min_cb = min_seen.clone();
                let res_cb = resumed_seen.clone();
                let on_event: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |k, v| {
                    if k == "minimized" {
                        if v {
                            min_cb.store(true, Ordering::Release);
                        } else {
                            res_cb.store(true, Ordering::Release);
                        }
                    }
                });
                let (pip, _, _, _, _, _) = spawn_dwm_pip_window(
                    ext.hwnd_raw,
                    "powershell.exe".to_string(),
                    "KoDesk Fast Hook Test".to_string(),
                    "dwm".to_string(),
                    320,
                    1.0,
                    false,
                    0,
                    on_event,
                )
                .expect("spawn pip");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                let start = Instant::now();
                let _ = ShowWindowAsync(ext.hwnd(), SW_MINIMIZE);
                assert!(
                    wait_until(Duration::from_secs(2), || {
                        resumed_seen.load(Ordering::Acquire) && !IsIconic(ext.hwnd()).as_bool()
                    }),
                    "expected event-driven minimize -> auto-restore cycle"
                );
                let total = start.elapsed();
                assert!(min_seen.load(Ordering::Acquire));
                eprintln!("Event-driven minimize->restore total latency={total:?}");
                assert!(
                    total < Duration::from_secs(2),
                    "expected rapid event-driven restore, got {total:?}"
                );

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                drop(ext);
            }
        }

        #[test]
        #[ignore = "spawns external msedge.exe; run with --ignored"]
        fn win32_third_party_chromium_edge_hidden_and_auto_restore() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let edge_path = [
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            ]
            .into_iter()
            .find(|p| std::path::Path::new(p).exists());
            let Some(edge_exe) = edge_path else {
                eprintln!("Edge not installed; skipping Chromium Edge integration test");
                return;
            };

            let profile_dir = std::env::temp_dir().join(format!(
                "kodesk-edge-test-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&profile_dir);
            let _ = std::fs::create_dir_all(&profile_dir);

            let mut child = std::process::Command::new(edge_exe)
                .args([
                    "--new-window",
                    "--no-first-run",
                    "--no-default-browser-check",
                    &format!("--user-data-dir={}", profile_dir.display()),
                    "about:blank",
                ])
                .spawn()
                .expect("spawn isolated Edge window");
            let root_pid = child.id();

            unsafe {
                struct EdgeSearch {
                    pid: u32,
                    found: isize,
                }
                unsafe extern "system" fn enum_edge(hwnd: HWND, lp: LPARAM) -> BOOL {
                    let s = &mut *(lp.0 as *mut EdgeSearch);
                    if !IsWindowVisible(hwnd).as_bool() {
                        return BOOL(1);
                    }
                    let mut p = 0u32;
                    GetWindowThreadProcessId(hwnd, Some(&mut p));
                    if p == s.pid && window_class_name(hwnd).starts_with("Chrome_WidgetWin_") {
                        let mut rc = RECT::default();
                        if GetWindowRect(hwnd, &mut rc).is_ok()
                            && (rc.right - rc.left) > 200
                            && (rc.bottom - rc.top) > 150
                        {
                            s.found = hwnd.0 as isize;
                            return BOOL(0);
                        }
                    }
                    BOOL(1)
                }

                let mut edge_hwnd_raw = 0isize;
                let deadline = Instant::now() + Duration::from_secs(8);
                while Instant::now() < deadline {
                    let mut search = EdgeSearch {
                        pid: root_pid,
                        found: 0,
                    };
                    let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
                        Some(enum_edge),
                        LPARAM(&mut search as *mut EdgeSearch as isize),
                    );
                    if search.found != 0 {
                        edge_hwnd_raw = search.found;
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }

                if edge_hwnd_raw != 0 {
                    let edge_hwnd = HWND(edge_hwnd_raw as *mut c_void);
                    // Maximize Edge first to match real production Opera/Edge browser usage.
                    let _ = ShowWindowAsync(
                        edge_hwnd,
                        windows::Win32::UI::WindowsAndMessaging::SW_MAXIMIZE,
                    );
                    let _ = wait_until(Duration::from_secs(2), || {
                        windows::Win32::UI::WindowsAndMessaging::IsZoomed(edge_hwnd).as_bool()
                    });
                    let db = Arc::new(Database::open_in_memory().expect("in-memory db"));
                    let min_seen = Arc::new(AtomicBool::new(false));
                    let resumed_seen = Arc::new(AtomicBool::new(false));
                    let closed_seen = Arc::new(AtomicBool::new(false));
                    let min_cb = min_seen.clone();
                    let res_cb = resumed_seen.clone();
                    let cls_cb = closed_seen.clone();
                    let on_event: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |k, v| {
                        match k {
                            "minimized" => {
                                if v {
                                    min_cb.store(true, Ordering::Release);
                                } else {
                                    res_cb.store(true, Ordering::Release);
                                }
                            }
                            "closed" if v => {
                                cls_cb.store(true, Ordering::Release);
                            }
                            _ => {}
                        }
                    });
                    let (pip, _, _, _, engine, fallback) = spawn_dwm_pip_window_with_lifecycle(
                        edge_hwnd_raw,
                        "msedge.exe".to_string(),
                        "Edge Test".to_string(),
                        "wgc".to_string(),
                        360,
                        1.0,
                        false,
                        0,
                        true,
                        Some(db.clone()),
                        on_event,
                        None,
                    )
                    .expect("spawn WGC pip for Edge");
                    let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                    eprintln!("Edge PiP engine={engine} fallback={fallback:?} hwnd={edge_hwnd:?}");

                    // 1. Maximized Edge must enter layered-invisible hidden mode (WS_EX_LAYERED |
                    //    WS_EX_TRANSPARENT) while staying on-screen so WGC stays live & non-black.
                    let layered_flags = (windows::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED.0
                        | windows::Win32::UI::WindowsAndMessaging::WS_EX_TRANSPARENT.0)
                        as i32;
                    let is_layered_hidden = wait_until(Duration::from_secs(3), || {
                        let ex = windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
                            edge_hwnd,
                            windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
                        );
                        !IsIconic(edge_hwnd).as_bool() && (ex & layered_flags) == layered_flags
                    });
                    eprintln!("Edge maximized auto-hide layered_hidden={is_layered_hidden}");
                    assert!(
                        is_layered_hidden,
                        "maximized Edge window did not enter layered-invisible hidden mode"
                    );
                    assert_eq!(db.list_hidden_window_recoveries().unwrap().len(), 1);

                    // 2. FocusSource restores Edge style (removes WS_EX_TRANSPARENT) and clears journal
                    pip.send(PipCommand::FocusSource).expect("focus Edge");
                    assert!(
                        wait_until(Duration::from_secs(3), || {
                            let ex = windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
                                edge_hwnd,
                                windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
                            );
                            (ex & layered_flags) != layered_flags
                        }),
                        "FocusSource did not restore Edge ex_style"
                    );
                    assert!(wait_until(Duration::from_secs(2), || {
                        db.list_hidden_window_recoveries().unwrap().is_empty()
                    }));

                    // 3. Minimizing Edge re-enters layered-invisible hidden mode
                    let _ = ShowWindowAsync(edge_hwnd, SW_MINIMIZE);
                    assert!(
                        wait_until(Duration::from_secs(4), || {
                            let ex = windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
                                edge_hwnd,
                                windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
                            );
                            !IsIconic(edge_hwnd).as_bool() && (ex & layered_flags) == layered_flags
                        }),
                        "Edge window did not re-enter layered-invisible hidden mode on minimize"
                    );

                    // 4. Closing PiP restores Edge ex_style and clears recovery journal
                    let _ = pip.send(PipCommand::Close);
                    let _ = wait_until(Duration::from_secs(3), || {
                        closed_seen.load(Ordering::Acquire) && !IsWindow(pip_hwnd).as_bool()
                    });
                    assert!(
                        wait_until(Duration::from_secs(3), || {
                            let ex = windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
                                edge_hwnd,
                                windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
                            );
                            (ex & layered_flags) != layered_flags
                        }),
                        "Edge window ex_style was not restored after closing PiP"
                    );
                    assert!(db.list_hidden_window_recoveries().unwrap().is_empty());
                    // Let Edge PiP WinRT teardown settle before subsequent WGC tests run.
                    thread::sleep(Duration::from_millis(150));
                } else {
                    eprintln!("Edge spawned under a delegated PID; skipping HWND assertions");
                }
            }

            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&profile_dir);
        }

        #[test]
        fn win32_auto_hide_on_start_and_minimize_hides_maximized_window() {
            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                let db = Arc::new(Database::open_in_memory().expect("in-memory db"));
                let ext = ExternalTestWindow::spawn("KoDesk Max AutoHide Test");
                assert!(wait_until(Duration::from_secs(3), || {
                    IsWindow(ext.hwnd()).as_bool()
                }));

                // Maximize source window first (like user's maximized Antigravity window)
                let _ = ShowWindowAsync(ext.hwnd(), windows::Win32::UI::WindowsAndMessaging::SW_MAXIMIZE);
                assert!(wait_until(Duration::from_secs(2), || {
                    windows::Win32::UI::WindowsAndMessaging::IsZoomed(ext.hwnd()).as_bool()
                }));

                let noop: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(|_, _| {});
                let (pip, _, _, _, _, _) = spawn_dwm_pip_window_with_lifecycle(
                    ext.hwnd_raw,
                    "powershell.exe".to_string(),
                    "KoDesk Max AutoHide Test".to_string(),
                    "dwm".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    true,
                    Some(db.clone()),
                    noop,
                    None,
                )
                .expect("spawn auto-hide pip");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                let vb = virtual_screen_bounds();

                // 1. Auto-hidden off-screen immediately on PiP start even though maximized
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        let mut r = RECT::default();
                        GetWindowRect(ext.hwnd(), &mut r).is_ok()
                            && is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                    }),
                    "maximized source window was NOT auto-hidden off-screen on PiP start"
                );
                assert_eq!(db.list_hidden_window_recoveries().unwrap().len(), 1);

                // 2. FocusSource brings it back on-screen
                pip.send(PipCommand::FocusSource).expect("focus");
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        let mut r = RECT::default();
                        GetWindowRect(ext.hwnd(), &mut r).is_ok()
                            && !is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                    }),
                    "FocusSource did not restore maximized window on-screen"
                );

                // 3. Minimizing it auto-hides it off-screen (unminimized, NOT stuck at -32000!)
                let _ = ShowWindowAsync(ext.hwnd(), SW_MINIMIZE);
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        let mut r = RECT::default();
                        !IsIconic(ext.hwnd()).as_bool()
                            && GetWindowRect(ext.hwnd(), &mut r).is_ok()
                            && is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                    }),
                    "minimizing source did NOT auto-hide it off-screen"
                );

                // 4. Closing PiP restores source back on-screen and clears journal
                let _ = pip.send(PipCommand::Close);
                assert!(wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool()));
                assert!(
                    wait_until(Duration::from_secs(3), || {
                        let mut r = RECT::default();
                        GetWindowRect(ext.hwnd(), &mut r).is_ok()
                            && !is_rect_offscreen((r.left, r.top, r.right, r.bottom), vb)
                    }),
                    "closing PiP did not restore source back on-screen"
                );
                assert!(db.list_hidden_window_recoveries().unwrap().is_empty());
                drop(ext);
            }
        }

        #[test]
        fn classify_key_forwarding_routes_printable_to_char_and_control_to_keydown_up() {
            // Printable keys without Ctrl/Alt-only modifier -> ForwardCharOnly
            assert_eq!(classify_key_forwarding(b'A' as u16, false, false), KeyForwardAction::ForwardCharOnly);
            assert_eq!(classify_key_forwarding(b'Z' as u16, false, false), KeyForwardAction::ForwardCharOnly);
            assert_eq!(classify_key_forwarding(b'0' as u16, false, false), KeyForwardAction::ForwardCharOnly);
            assert_eq!(classify_key_forwarding(b'9' as u16, false, false), KeyForwardAction::ForwardCharOnly);
            assert_eq!(classify_key_forwarding(0x60, false, false), KeyForwardAction::ForwardCharOnly); // VK_NUMPAD0
            assert_eq!(classify_key_forwarding(0x6F, false, false), KeyForwardAction::ForwardCharOnly); // VK_DIVIDE
            assert_eq!(classify_key_forwarding(0xBA, false, false), KeyForwardAction::ForwardCharOnly); // VK_OEM_1
            assert_eq!(classify_key_forwarding(0xC0, false, false), KeyForwardAction::ForwardCharOnly); // VK_OEM_3
            assert_eq!(classify_key_forwarding(0xDB, false, false), KeyForwardAction::ForwardCharOnly); // VK_OEM_4
            assert_eq!(classify_key_forwarding(0xDF, false, false), KeyForwardAction::ForwardCharOnly); // VK_OEM_8
            assert_eq!(classify_key_forwarding(0xE2, false, false), KeyForwardAction::ForwardCharOnly); // VK_OEM_102
            assert_eq!(classify_key_forwarding(0xE7, false, false), KeyForwardAction::ForwardCharOnly); // VK_PACKET

            // Ctrl-only / Alt-only shortcuts -> ForwardKeyDownUp
            assert_eq!(classify_key_forwarding(b'C' as u16, true, false), KeyForwardAction::ForwardKeyDownUp);
            assert_eq!(classify_key_forwarding(b'A' as u16, true, false), KeyForwardAction::ForwardKeyDownUp);
            assert_eq!(classify_key_forwarding(b'V' as u16, true, false), KeyForwardAction::ForwardKeyDownUp);
            assert_eq!(classify_key_forwarding(b'F' as u16, false, true), KeyForwardAction::ForwardKeyDownUp);

            // AltGr (both Ctrl and Alt down) -> ForwardCharOnly
            assert_eq!(classify_key_forwarding(b'E' as u16, true, true), KeyForwardAction::ForwardCharOnly);
            assert_eq!(classify_key_forwarding(b'2' as u16, true, true), KeyForwardAction::ForwardCharOnly);

            // Space, Enter, Backspace, Tab, arrows, Delete, F5, modifiers -> ForwardKeyDownUp
            for vk in [0x20u16, 0x0D, 0x08, 0x09, 0x25, 0x26, 0x27, 0x28, 0x2E, 0x74, 0x10] {
                assert_eq!(
                    classify_key_forwarding(vk, false, false),
                    KeyForwardAction::ForwardKeyDownUp,
                    "expected vk=0x{:X} to use ForwardKeyDownUp",
                    vk
                );
            }

            // should_forward_wm_char
            assert!(should_forward_wm_char('a' as u32));
            assert!(should_forward_wm_char('A' as u32));
            assert!(should_forward_wm_char('!' as u32));
            assert!(should_forward_wm_char('é' as u32));
            assert!(should_forward_wm_char('中' as u32));

            assert!(!should_forward_wm_char(0));
            assert!(!should_forward_wm_char('\x08' as u32));
            assert!(!should_forward_wm_char('\t' as u32));
            assert!(!should_forward_wm_char('\r' as u32));
            assert!(!should_forward_wm_char(0x1B));
            assert!(!should_forward_wm_char(' ' as u32));
            assert!(!should_forward_wm_char(0x7F));
        }

        #[test]
        fn win32_keyboard_forwarding_does_not_double_characters() {
            use windows::Win32::UI::WindowsAndMessaging::{
                ES_MULTILINE, WM_GETTEXT, WS_OVERLAPPEDWINDOW,
            };

            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let (ready_tx, ready_rx) = mpsc::channel::<isize>();
            let edit_thread = thread::spawn(move || unsafe {
                let hinst = GetModuleHandleW(None).unwrap();
                let hwnd = CreateWindowExW(
                    Default::default(),
                    w!("EDIT"),
                    w!(""),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_MULTILINE as u32),
                    100,
                    100,
                    320,
                    200,
                    None,
                    None,
                    hinst,
                    None,
                )
                .expect("create EDIT window");
                let _ = ready_tx.send(hwnd.0 as isize);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_CLOSE {
                        let _ = DestroyWindow(hwnd);
                        break;
                    }
                }
            });

            unsafe {
                let edit_hwnd = HWND(ready_rx.recv().expect("edit hwnd") as *mut c_void);
                let _ = ShowWindow(edit_hwnd, SW_SHOWNA);

                let (pip, _, _, _, _, _) = spawn_dwm_pip_window_with_lifecycle(
                    edit_hwnd.0 as isize,
                    "test.exe".to_string(),
                    "KeyboardTest".to_string(),
                    "dwm".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    false,
                    None,
                    Arc::new(|_, _| {}),
                    None,
                )
                .expect("spawn pip for edit");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                pip.send(PipCommand::SetInteractive(true)).expect("enable interactive");
                thread::sleep(Duration::from_millis(100));

                // Post realistic WM_KEYDOWN + WM_KEYUP pairs (pip's TranslateMessage generates WM_CHAR)
                let post_vk = |vk: u16| {
                    let _ = PostMessageW(pip_hwnd, WM_KEYDOWN, WPARAM(vk as usize), LPARAM(0));
                    let _ = PostMessageW(pip_hwnd, WM_KEYUP, WPARAM(vk as usize), LPARAM(0xC000_0001u32 as isize));
                    thread::sleep(Duration::from_millis(10));
                };

                for vk in [b'H', b'E', b'L', b'L', b'O'] {
                    post_vk(vk as u16);
                }
                post_vk(0x20); // VK_SPACE
                for vk in [b'W', b'O', b'R', b'L', b'D'] {
                    post_vk(vk as u16);
                }
                post_vk(0x08); // VK_BACK (removes 'd')
                // Shifted / Unicode chars delivered via WM_CHAR directly
                let _ = PostMessageW(pip_hwnd, WM_CHAR, WPARAM('!' as usize), LPARAM(0));
                thread::sleep(Duration::from_millis(10));
                let _ = PostMessageW(pip_hwnd, WM_CHAR, WPARAM('A' as usize), LPARAM(0));

                thread::sleep(Duration::from_millis(250));

                let mut buf = vec![0u16; 128];
                let len = SendMessageW(
                    edit_hwnd,
                    WM_GETTEXT,
                    WPARAM(buf.len()),
                    LPARAM(buf.as_mut_ptr() as isize),
                )
                .0 as usize;
                let text = String::from_utf16_lossy(&buf[..len]);
                assert_eq!(text, "hello worl!A", "typed characters were doubled or dropped: {text:?}");

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                let _ = PostMessageW(edit_hwnd, windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, WPARAM(0), LPARAM(0));
                let _ = edit_thread.join();
            }
        }

        #[test]
        #[ignore = "spawns external msedge.exe to empirically probe nested scrollable wheel forwarding"]
        fn win32_chromium_nested_scrollable_wheel_forwarding() {
            use windows::Win32::UI::WindowsAndMessaging::{
                GetWindowLongW, GetWindowTextW, SendMessageTimeoutW, SetLayeredWindowAttributes,
                SetWindowLongW, GWL_EXSTYLE, HWND_TOP, LWA_ALPHA, SMTO_ABORTIFHUNG,
                SWP_NOZORDER, WS_EX_LAYERED, WS_EX_TRANSPARENT,
            };

            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let edge_path = [
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            ]
            .into_iter()
            .find(|p| std::path::Path::new(p).exists());
            let Some(edge_exe) = edge_path else {
                eprintln!("Edge not installed; skipping nested scrollable probe");
                return;
            };

            let profile_dir = std::env::temp_dir().join(format!(
                "kodesk-edge-scroll-{}",
                std::process::id()
            ));
            let html_path = profile_dir.join("scroll_test.html");
            let _ = std::fs::remove_dir_all(&profile_dir);
            let _ = std::fs::create_dir_all(&profile_dir);

            let html = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>SCROLL:0:0</title>
<style>
  html, body { margin: 0; padding: 0; background: #18191a; color: #fff; font-family: sans-serif; }
  #main { height: 3000px; padding: 20px; }
  #chat {
    position: fixed;
    right: 20px;
    bottom: 20px;
    width: 320px;
    height: 300px;
    overflow-y: auto;
    background: #242526;
    border: 2px solid #08f;
    padding: 12px;
    box-sizing: border-box;
  }
  .msg { height: 60px; margin-bottom: 10px; background: #3a3b3c; }
</style>
</head>
<body>
  <div id="main"><h1>Main Feed</h1><p>Scroll me</p></div>
  <div id="chat"></div>
  <script>
    const chat = document.getElementById('chat');
    for (let i = 0; i < 30; i++) {
      const d = document.createElement('div');
      d.className = 'msg';
      d.textContent = 'Msg ' + i;
      chat.appendChild(d);
    }
    function upd() {
      document.title = 'SCROLL:' + Math.round(window.scrollY) + ':' + Math.round(chat.scrollTop);
    }
    window.addEventListener('scroll', upd, { passive: true });
    chat.addEventListener('scroll', upd, { passive: true });
    upd();
  </script>
</body>
</html>"#;
            std::fs::write(&html_path, html).expect("write scroll_test.html");
            let file_url = format!(
                "file:///{}",
                html_path.to_string_lossy().replace('\\', "/")
            );

            let mut child = std::process::Command::new(edge_exe)
                .args([
                    "--new-window",
                    "--no-first-run",
                    "--no-default-browser-check",
                    &format!("--user-data-dir={}", profile_dir.display()),
                    "--window-size=900,650",
                    "--window-position=80,80",
                    &file_url,
                ])
                .spawn()
                .expect("spawn isolated Edge scroll window");
            let root_pid = child.id();

            unsafe {
                struct EdgeSearch {
                    pid: u32,
                    found: isize,
                }
                unsafe extern "system" fn enum_edge(hwnd: HWND, lp: LPARAM) -> BOOL {
                    let s = &mut *(lp.0 as *mut EdgeSearch);
                    if !IsWindowVisible(hwnd).as_bool() {
                        return BOOL(1);
                    }
                    let mut p = 0u32;
                    GetWindowThreadProcessId(hwnd, Some(&mut p));
                    if p == s.pid && window_class_name(hwnd).starts_with("Chrome_WidgetWin_") {
                        let mut rc = RECT::default();
                        if GetWindowRect(hwnd, &mut rc).is_ok()
                            && (rc.right - rc.left) > 400
                            && (rc.bottom - rc.top) > 300
                        {
                            s.found = hwnd.0 as isize;
                            return BOOL(0);
                        }
                    }
                    BOOL(1)
                }

                let read_scroll = |h: HWND| -> (i32, i32, String) {
                    let mut buf = [0u16; 256];
                    let n = GetWindowTextW(h, &mut buf) as usize;
                    let title = String::from_utf16_lossy(&buf[..n]);
                    if let Some(rest) = title.split("SCROLL:").nth(1) {
                        let nums: Vec<&str> = rest.split(' ').next().unwrap_or("").split(':').collect();
                        if nums.len() >= 2 {
                            let m = nums[0].parse::<i32>().unwrap_or(-1);
                            let c = nums[1].parse::<i32>().unwrap_or(-1);
                            return (m, c, title);
                        }
                    }
                    (-1, -1, title)
                };

                let mut edge_hwnd_raw = 0isize;
                let deadline = Instant::now() + Duration::from_secs(10);
                while Instant::now() < deadline {
                    let mut search = EdgeSearch {
                        pid: root_pid,
                        found: 0,
                    };
                    let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
                        Some(enum_edge),
                        LPARAM(&mut search as *mut EdgeSearch as isize),
                    );
                    if search.found != 0 {
                        let h = HWND(search.found as *mut c_void);
                        let (m, c, _) = read_scroll(h);
                        if m >= 0 && c >= 0 {
                            edge_hwnd_raw = search.found;
                            break;
                        }
                    }
                    thread::sleep(Duration::from_millis(120));
                }

                assert_ne!(edge_hwnd_raw, 0, "Edge scroll test page did not load");
                let edge_hwnd = HWND(edge_hwnd_raw as *mut c_void);
                let mut rc = RECT::default();
                let _ = GetWindowRect(edge_hwnd, &mut rc);

                // Points inside #chat (fixed right:20 bottom:20 width:320 height:300) and #main
                let chat_pt = POINT {
                    x: rc.right - 140,
                    y: rc.bottom - 140,
                };
                let main_pt = POINT {
                    x: rc.left + 160,
                    y: rc.top + 260,
                };
                let rwh = resolve_child_hwnd_at_screen_pt(edge_hwnd, chat_pt, true);
                let mut chat_client_pt = chat_pt;
                let _ = ScreenToClient(rwh, &mut chat_client_pt);
                let mut main_client_pt = main_pt;
                let _ = ScreenToClient(rwh, &mut main_client_pt);
                eprintln!(
                    "edge={edge_hwnd:?} rwh={rwh:?} rwh_class={} rc=({},{},{},{}) chat_pt=({},{}) main_pt=({},{})",
                    window_class_name(rwh),
                    rc.left,
                    rc.top,
                    rc.right,
                    rc.bottom,
                    chat_pt.x,
                    chat_pt.y,
                    main_pt.x,
                    main_pt.y
                );

                // Enter Mode D (layered-invisible, click-through, HWND_BOTTOM)
                let orig_ex = GetWindowLongW(edge_hwnd, GWL_EXSTYLE);
                let _ = SetWindowLongW(
                    edge_hwnd,
                    GWL_EXSTYLE,
                    orig_ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32,
                );
                let _ = SetLayeredWindowAttributes(edge_hwnd, COLORREF(0), 1, LWA_ALPHA);
                let _ = SetWindowPos(
                    edge_hwnd,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                thread::sleep(Duration::from_millis(700));
                let fg_before_scroll = GetForegroundWindow();

                let wheel_down_wp = WPARAM((-360i16 as u16 as usize) << 16);

                // Strategy B via production LayeredWheelDispatchGuard
                let dispatch_b = |target: HWND, screen_pt: POINT, client_pt: POINT| {
                    let cur_ex = GetWindowLongW(edge_hwnd, GWL_EXSTYLE);
                    assert!(is_layered_invisible_style(cur_ex));
                    let _guard = LayeredWheelDispatchGuard::enter(edge_hwnd, cur_ex);
                    let mut _res = 0usize;
                    let _ = SendMessageTimeoutW(
                        target,
                        WM_MOUSEMOVE,
                        WPARAM(0),
                        pack_lparam_point(client_pt.x, client_pt.y),
                        SMTO_ABORTIFHUNG,
                        50,
                        Some(&mut _res),
                    );
                    let _ = SendMessageTimeoutW(
                        target,
                        WM_MOUSEWHEEL,
                        wheel_down_wp,
                        pack_lparam_point(screen_pt.x, screen_pt.y),
                        SMTO_ABORTIFHUNG,
                        50,
                        Some(&mut _res),
                    );
                };

                dispatch_b(rwh, chat_pt, chat_client_pt);
                thread::sleep(Duration::from_millis(250));
                let (m_b_chat, c_b_chat, _) = read_scroll(edge_hwnd);
                eprintln!("LayeredWheelDispatchGuard chat: main={m_b_chat} chat={c_b_chat}");
                assert!(c_b_chat > 0, "nested #chat container did not scroll: main={m_b_chat} chat={c_b_chat}");
                assert_eq!(m_b_chat, 0, "scrolling over #chat leaked to main page: main={m_b_chat} chat={c_b_chat}");

                dispatch_b(rwh, main_pt, main_client_pt);
                thread::sleep(Duration::from_millis(250));
                let (m_b_main, c_b_main, _) = read_scroll(edge_hwnd);
                eprintln!("LayeredWheelDispatchGuard main: main={m_b_main} chat={c_b_main}");
                assert!(m_b_main > 0, "main page did not scroll: main={m_b_main} chat={c_b_main}");
                assert_eq!(c_b_main, c_b_chat, "scrolling over #main leaked to #chat");

                let fg_after_scroll = GetForegroundWindow();
                let ex_after = GetWindowLongW(edge_hwnd, GWL_EXSTYLE);
                let _ = (SWP_NOZORDER, HWND_TOP);
                eprintln!(
                    "fg_before_scroll={fg_before_scroll:?} fg_after_scroll={fg_after_scroll:?} ex_after_has_transparent={}",
                    is_layered_invisible_style(ex_after)
                );
                assert_eq!(fg_before_scroll, fg_after_scroll, "scrolling stole foreground focus");
                assert!(is_layered_invisible_style(ex_after), "Mode D WS_EX_LAYERED | WS_EX_TRANSPARENT was not restored");

                // Restore Edge cleanly before exit
                let _ = SetWindowLongW(edge_hwnd, GWL_EXSTYLE, orig_ex);
            }

            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&profile_dir);
        }

        #[test]
        fn layered_invisible_style_detection() {
            let layered = WS_EX_LAYERED.0 as i32;
            let transparent = WS_EX_TRANSPARENT.0 as i32;
            assert!(is_layered_invisible_style(layered | transparent));
            assert!(!is_layered_invisible_style(layered));
            assert!(!is_layered_invisible_style(transparent));
            assert!(!is_layered_invisible_style(0));
        }

        #[test]
        fn double_click_routing_forwards_in_interactive_body_and_toggles_otherwise() {
            assert!(!should_forward_double_click(false, HEADER_HEIGHT + 20));
            assert!(!should_forward_double_click(false, 10));
            assert!(!should_forward_double_click(true, HEADER_HEIGHT - 1));
            assert!(should_forward_double_click(true, HEADER_HEIGHT));
            assert!(should_forward_double_click(true, HEADER_HEIGHT + 120));
        }

        #[test]
        fn win32_interactive_double_click_and_cursor_arrow() {
            use std::sync::atomic::AtomicUsize;

            static DOWN_COUNT: AtomicUsize = AtomicUsize::new(0);
            static UP_COUNT: AtomicUsize = AtomicUsize::new(0);
            static DBLCLK_COUNT: AtomicUsize = AtomicUsize::new(0);
            static MOVE_COUNT: AtomicUsize = AtomicUsize::new(0);

            DOWN_COUNT.store(0, Ordering::SeqCst);
            UP_COUNT.store(0, Ordering::SeqCst);
            DBLCLK_COUNT.store(0, Ordering::SeqCst);
            MOVE_COUNT.store(0, Ordering::SeqCst);

            unsafe extern "system" fn target_child_proc(
                h: HWND,
                m: u32,
                w: WPARAM,
                l: LPARAM,
            ) -> LRESULT {
                match m {
                    WM_LBUTTONDOWN => {
                        DOWN_COUNT.fetch_add(1, Ordering::SeqCst);
                        LRESULT(0)
                    }
                    WM_LBUTTONUP => {
                        UP_COUNT.fetch_add(1, Ordering::SeqCst);
                        LRESULT(0)
                    }
                    WM_LBUTTONDBLCLK => {
                        DBLCLK_COUNT.fetch_add(1, Ordering::SeqCst);
                        LRESULT(0)
                    }
                    WM_MOUSEMOVE => {
                        MOVE_COUNT.fetch_add(1, Ordering::SeqCst);
                        LRESULT(0)
                    }
                    _ => DefWindowProcW(h, m, w, l),
                }
            }

            unsafe extern "system" fn target_parent_proc(
                h: HWND,
                m: u32,
                w: WPARAM,
                l: LPARAM,
            ) -> LRESULT {
                DefWindowProcW(h, m, w, l)
            }

            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let (ready_tx, ready_rx) = mpsc::channel::<isize>();
            let target_thread = thread::spawn(move || unsafe {
                let hinst = GetModuleHandleW(None).unwrap();
                let parent_cls = w!("KoDeskMouseTargetParent");
                let child_cls = w!("KoDeskMouseTargetChild");
                let _ = RegisterClassW(&WNDCLASSW {
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(target_parent_proc),
                    hInstance: hinst.into(),
                    lpszClassName: parent_cls,
                    ..Default::default()
                });
                let _ = RegisterClassW(&WNDCLASSW {
                    style: CS_DBLCLKS,
                    lpfnWndProc: Some(target_child_proc),
                    hInstance: hinst.into(),
                    lpszClassName: child_cls,
                    ..Default::default()
                });
                let parent = CreateWindowExW(
                    Default::default(),
                    parent_cls,
                    w!("MouseTarget"),
                    windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    120,
                    120,
                    400,
                    300,
                    None,
                    None,
                    hinst,
                    None,
                )
                .expect("create mouse target parent");
                let _child = CreateWindowExW(
                    Default::default(),
                    child_cls,
                    w!("Child"),
                    windows::Win32::UI::WindowsAndMessaging::WS_CHILD | WS_VISIBLE,
                    0,
                    0,
                    380,
                    260,
                    parent,
                    None,
                    hinst,
                    None,
                )
                .expect("create mouse target child");
                let _ = ready_tx.send(parent.0 as isize);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                    if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_CLOSE {
                        let _ = DestroyWindow(parent);
                        break;
                    }
                }
            });

            unsafe {
                let parent_hwnd = HWND(ready_rx.recv().expect("parent hwnd") as *mut c_void);
                let _ = ShowWindow(parent_hwnd, SW_SHOWNA);

                let interactive_state = Arc::new(AtomicBool::new(false));
                let int_cb = interactive_state.clone();
                let (pip, _, _, _, _, _) = spawn_dwm_pip_window_with_lifecycle(
                    parent_hwnd.0 as isize,
                    "test.exe".to_string(),
                    "MouseTarget".to_string(),
                    "dwm".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    false,
                    None,
                    Arc::new(move |k, v| {
                        if k == "interactive" {
                            int_cb.store(v, Ordering::Release);
                        }
                    }),
                    None,
                )
                .expect("spawn pip for mouse target");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);

                // 1. WM_SETCURSOR on HTCLIENT must return 1 (handled with IDC_ARROW).
                let sc_res = SendMessageW(
                    pip_hwnd,
                    WM_SETCURSOR,
                    WPARAM(pip_hwnd.0 as usize),
                    LPARAM(HTCLIENT as isize),
                );
                assert_eq!(sc_res.0, 1, "WM_SETCURSOR(HTCLIENT) should set IDC_ARROW and return 1");

                // 2. Double-clicking body when NOT interactive enters Interactive Mode.
                let body_lp = pack_lparam_point(120, HEADER_HEIGHT + 80);
                let _ = PostMessageW(pip_hwnd, WM_LBUTTONDBLCLK, WPARAM(1), body_lp);
                assert!(
                    wait_until(Duration::from_secs(2), || interactive_state.load(Ordering::Acquire)),
                    "double-click on non-interactive body should enable Interactive Mode"
                );
                assert_eq!(DBLCLK_COUNT.load(Ordering::SeqCst), 0);

                // 3. Move, click, and double-click inside body while interactive forward to child
                //    AND keep Interactive Mode active.
                let _ = PostMessageW(pip_hwnd, WM_MOUSEMOVE, WPARAM(0), body_lp);
                let _ = PostMessageW(pip_hwnd, WM_LBUTTONDOWN, WPARAM(1), body_lp);
                let _ = PostMessageW(pip_hwnd, WM_LBUTTONUP, WPARAM(0), body_lp);
                let _ = PostMessageW(pip_hwnd, WM_LBUTTONDBLCLK, WPARAM(1), body_lp);
                assert!(
                    wait_until(Duration::from_secs(2), || DBLCLK_COUNT.load(Ordering::SeqCst) == 1),
                    "double-click in interactive body was not forwarded to source child"
                );
                assert!(DOWN_COUNT.load(Ordering::SeqCst) >= 1, "WM_LBUTTONDOWN not forwarded");
                assert!(UP_COUNT.load(Ordering::SeqCst) >= 1, "WM_LBUTTONUP not forwarded");
                assert!(MOVE_COUNT.load(Ordering::SeqCst) >= 1, "WM_MOUSEMOVE not forwarded");
                assert!(
                    interactive_state.load(Ordering::Acquire),
                    "double-clicking inside interactive body must NOT exit Interactive Mode"
                );

                // 4. Double-clicking the header bar exits Interactive Mode.
                let header_lp = pack_lparam_point(120, HEADER_HEIGHT / 2);
                let _ = PostMessageW(pip_hwnd, WM_LBUTTONDBLCLK, WPARAM(1), header_lp);
                assert!(
                    wait_until(Duration::from_secs(2), || !interactive_state.load(Ordering::Acquire)),
                    "double-clicking PiP header should exit Interactive Mode"
                );

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                let _ = PostMessageW(
                    parent_hwnd,
                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
                let _ = target_thread.join();
            }
        }

        #[test]
        fn child_class_skip_rules() {
            assert!(should_skip_child_class("CtrlNotifySink", false));
            assert!(should_skip_child_class("CtrlNotifySink", true));
            assert!(should_skip_child_class("Chrome_RenderWidgetHostHWND", false));
            assert!(!should_skip_child_class("Chrome_RenderWidgetHostHWND", true));
            assert!(!should_skip_child_class("DirectUIHWND", false));
            assert!(!should_skip_child_class("SysTreeView32", false));
            assert!(!should_skip_child_class("Edit", false));
        }

        #[test]
        #[ignore = "spawns real File Explorer (explorer.exe) to empirically verify double-click navigation"]
        fn win32_file_explorer_double_click_navigation() {
            use windows::Win32::UI::WindowsAndMessaging::{
                GetWindowTextW, SetLayeredWindowAttributes, LWA_ALPHA, SWP_FRAMECHANGED,
            };

            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let root_dir = std::env::temp_dir().join(format!(
                "kodesk-explorer-test-{}",
                std::process::id()
            ));
            let sub_dir = root_dir.join("KoDeskSubFolder");
            let _ = std::fs::remove_dir_all(&root_dir);
            std::fs::create_dir_all(&sub_dir).expect("create test subfolder");

            let _ = std::process::Command::new("explorer.exe")
                .arg(root_dir.as_os_str())
                .spawn()
                .expect("spawn explorer.exe");

            unsafe {
                struct ExpSearch {
                    needle: String,
                    found: isize,
                }
                unsafe extern "system" fn enum_exp(hwnd: HWND, lp: LPARAM) -> BOOL {
                    let s = &mut *(lp.0 as *mut ExpSearch);
                    if !IsWindowVisible(hwnd).as_bool() {
                        return BOOL(1);
                    }
                    if window_class_name(hwnd) == "CabinetWClass" {
                        let mut buf = [0u16; 512];
                        let n = GetWindowTextW(hwnd, &mut buf) as usize;
                        let title = String::from_utf16_lossy(&buf[..n]);
                        if title.contains(&s.needle) {
                            s.found = hwnd.0 as isize;
                            return BOOL(0);
                        }
                    }
                    BOOL(1)
                }

                let read_title = |h: HWND| -> String {
                    let mut buf = [0u16; 512];
                    let n = GetWindowTextW(h, &mut buf) as usize;
                    String::from_utf16_lossy(&buf[..n])
                };

                let needle = root_dir
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_string();
                let mut exp_hwnd_raw = 0isize;
                let deadline = Instant::now() + Duration::from_secs(8);
                while Instant::now() < deadline {
                    let mut search = ExpSearch {
                        needle: needle.clone(),
                        found: 0,
                    };
                    let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
                        Some(enum_exp),
                        LPARAM(&mut search as *mut ExpSearch as isize),
                    );
                    if search.found != 0 {
                        exp_hwnd_raw = search.found;
                        break;
                    }
                    thread::sleep(Duration::from_millis(120));
                }

                assert_ne!(exp_hwnd_raw, 0, "File Explorer window for test dir did not appear");
                let exp_hwnd = HWND(exp_hwnd_raw as *mut c_void);
                let orig_ex = GetWindowLongW(exp_hwnd, GWL_EXSTYLE);
                let mut exp_rc = RECT::default();
                let _ = GetWindowRect(exp_hwnd, &mut exp_rc);
                let initial_title = read_title(exp_hwnd);
                eprintln!(
                    "Explorer hwnd={exp_hwnd:?} title={initial_title:?} rc=({},{},{},{})",
                    exp_rc.left, exp_rc.top, exp_rc.right, exp_rc.bottom
                );

                // Wait briefly for DirectUIHWND / SysTreeView32 to finish laying out
                thread::sleep(Duration::from_millis(500));

                // 1. Resolve child at the file list area and left navigation tree
                let list_pt = POINT {
                    x: exp_rc.left + 320,
                    y: exp_rc.top + 220,
                };
                let tree_pt = POINT {
                    x: exp_rc.left + 80,
                    y: exp_rc.top + 220,
                };
                let list_child = resolve_child_hwnd_at_screen_pt(exp_hwnd, list_pt, false);
                let tree_child = resolve_child_hwnd_at_screen_pt(exp_hwnd, tree_pt, false);
                let list_cls = window_class_name(list_child);
                let tree_cls = window_class_name(tree_child);
                eprintln!(
                    "Explorer list child at ({},{}) => {list_child:?} class={list_cls}",
                    list_pt.x, list_pt.y
                );
                eprintln!(
                    "Explorer tree child at ({},{}) => {tree_child:?} class={tree_cls}",
                    tree_pt.x, tree_pt.y
                );
                assert_ne!(list_cls, "CtrlNotifySink", "list hit-test must skip CtrlNotifySink");
                assert_ne!(tree_cls, "CtrlNotifySink", "tree hit-test must skip CtrlNotifySink");

                // 2. Enter Mode D (alpha=1, WS_EX_LAYERED | WS_EX_TRANSPARENT, HWND_BOTTOM)
                let _ = SetWindowLongW(
                    exp_hwnd,
                    GWL_EXSTYLE,
                    orig_ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32,
                );
                let _ = SetLayeredWindowAttributes(exp_hwnd, COLORREF(0), 1, LWA_ALPHA);
                let _ = SetWindowPos(
                    exp_hwnd,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
                );
                thread::sleep(Duration::from_millis(300));

                // Dump all visible children under list_pt / tree_pt so we see exact hierarchy
                struct ChildDump {
                    pt: POINT,
                }
                unsafe extern "system" fn dump_proc(h: HWND, lp: LPARAM) -> BOOL {
                    let d = &*(lp.0 as *const ChildDump);
                    if !IsWindowVisible(h).as_bool() {
                        return BOOL(1);
                    }
                    let mut r = RECT::default();
                    if GetWindowRect(h, &mut r).is_ok()
                        && d.pt.x >= r.left
                        && d.pt.x < r.right
                        && d.pt.y >= r.top
                        && d.pt.y < r.bottom
                    {
                        eprintln!(
                            "  chain: {h:?} class={} rc=({},{},{},{})",
                            window_class_name(h),
                            r.left,
                            r.top,
                            r.right,
                            r.bottom
                        );
                    }
                    BOOL(1)
                }
                eprintln!("Children covering list_pt:");
                let _ = EnumChildWindows(exp_hwnd, Some(dump_proc), LPARAM(&ChildDump { pt: list_pt } as *const _ as isize));

                // 3. Spawn a REAL PiP window overlapping File Explorer (reproducing real user
                //    layout) and click "This PC" / sibling tree item THROUGH pip_hwnd.
                let mut tree_rc = RECT::default();
                let _ = GetWindowRect(tree_child, &mut tree_rc);
                let (pip, pip_w, pip_h, _, eng, _) = spawn_dwm_pip_window_with_lifecycle(
                    exp_hwnd_raw,
                    "explorer.exe".to_string(),
                    initial_title.clone(),
                    "wgc".to_string(),
                    640,
                    1.0,
                    false,
                    0,
                    true,
                    None,
                    Arc::new(|_, _| {}),
                    None,
                )
                .expect("spawn Explorer PiP");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                assert_eq!(eng, "wgc");

                // Place PiP directly ON TOP of Explorer so PipClickThroughGuard is truly exercised!
                let _ = SetWindowPos(
                    pip_hwnd,
                    HWND_TOPMOST,
                    exp_rc.left + 20,
                    exp_rc.top + 20,
                    pip_w,
                    pip_h,
                    SWP_NOACTIVATE,
                );
                thread::sleep(Duration::from_millis(500));
                pip.send(PipCommand::SetInteractive(true)).expect("enable interactive");
                thread::sleep(Duration::from_millis(150));

                let mut pip_rc = RECT::default();
                let _ = GetClientRect(pip_hwnd, &mut pip_rc);
                let content_w = (pip_rc.right - pip_rc.left).max(1) as f64;
                let content_h = (pip_rc.bottom - pip_rc.top - HEADER_HEIGHT).max(1) as f64;
                let src_rc = source_capture_rect(exp_hwnd).unwrap_or(exp_rc);
                let src_w = (src_rc.right - src_rc.left).max(1) as f64;
                let src_h = (src_rc.bottom - src_rc.top).max(1) as f64;

                let mut navigated_title = initial_title.clone();
                for dy in [40, 64, 88] {
                    let screen_x = tree_rc.left + 80;
                    let screen_y = tree_rc.top + dy;
                    let px = (((screen_x - src_rc.left) as f64) * content_w / src_w).round() as i32;
                    let py = HEADER_HEIGHT
                        + (((screen_y - src_rc.top) as f64) * content_h / src_h).round() as i32;
                    let lp = pack_lparam_point(px, py);
                    let _ = PostMessageW(pip_hwnd, WM_LBUTTONDOWN, WPARAM(1), lp);
                    let _ = PostMessageW(pip_hwnd, WM_LBUTTONUP, WPARAM(0), lp);
                    thread::sleep(Duration::from_millis(350));
                    let t = read_title(exp_hwnd);
                    eprintln!("overlapping PiP click through pip_hwnd dy={dy} ({px},{py}) title={t:?}");
                    if t != initial_title {
                        navigated_title = t;
                        break;
                    }
                }

                let pip_ex_after = GetWindowLongW(pip_hwnd, GWL_EXSTYLE);
                assert_eq!(
                    pip_ex_after & (WS_EX_TRANSPARENT.0 as i32),
                    0,
                    "PipClickThroughGuard did not restore pip_hwnd clickability"
                );
                let ex_after = GetWindowLongW(exp_hwnd, GWL_EXSTYLE);
                assert!(
                    is_layered_invisible_style(ex_after),
                    "Mode D WS_EX_LAYERED | WS_EX_TRANSPARENT was not restored on Explorer"
                );
                assert_ne!(
                    navigated_title, initial_title,
                    "Clicking SysTreeView32 THROUGH overlapping pip_hwnd did not navigate File Explorer"
                );

                // Cleanly close PiP (restores Explorer) and close test Explorer window
                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                let _ = SetWindowLongW(exp_hwnd, GWL_EXSTYLE, orig_ex);
                let _ = PostMessageW(
                    exp_hwnd,
                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            let _ = std::fs::remove_dir_all(&root_dir);
        }

        #[test]
        fn normalizes_virtual_screen_coords_for_sendinput() {
            assert_eq!(normalize_virtual_screen_coord(0, 0, 0, 0, 1920, 1080), (0, 0));
            assert_eq!(normalize_virtual_screen_coord(1919, 1079, 0, 0, 1920, 1080), (65535, 65535));
            // Negative-origin left monitor in multi-monitor setup
            assert_eq!(normalize_virtual_screen_coord(-1920, 0, -1920, 0, 3840, 1080), (0, 0));
            assert_eq!(normalize_virtual_screen_coord(1919, 1079, -1920, 0, 3840, 1080), (65535, 65535));
        }

        #[test]
        fn text_input_class_name_detection() {
            assert!(is_text_input_class_name("Edit"));
            assert!(is_text_input_class_name("EDIT"));
            assert!(is_text_input_class_name("RichEditD2DPT"));
            assert!(is_text_input_class_name("RICHEDIT50W"));
            assert!(is_text_input_class_name("RichEdit20W"));
            assert!(is_text_input_class_name("Scintilla"));
            assert!(!is_text_input_class_name("Notepad"));
            assert!(!is_text_input_class_name("DirectUIHWND"));
            assert!(!is_text_input_class_name("CtrlNotifySink"));
        }

        #[test]
        fn mode_d_sendinput_click_is_restricted_to_explorer_cabinet() {
            assert!(requires_mode_d_sendinput_click("CabinetWClass"));
            assert!(!requires_mode_d_sendinput_click("Notepad"));
            assert!(!requires_mode_d_sendinput_click("Chrome_WidgetWin_1"));
            assert!(!requires_mode_d_sendinput_click("MozillaWindowClass"));
            assert!(!requires_mode_d_sendinput_click("ApplicationFrameWindow"));
        }

        #[test]
        #[ignore = "spawns real notepad.exe to verify typing inside hidden PiP Interactive Mode"]
        fn win32_notepad_typing_in_pip() {
            use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, WM_CLOSE, WM_GETTEXT};

            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut child = std::process::Command::new("notepad.exe")
                .spawn()
                .expect("spawn notepad.exe");
            let pid = child.id();

            unsafe {
                struct Search {
                    pid: u32,
                    found: isize,
                }
                unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
                    let s = &mut *(lp.0 as *mut Search);
                    if !IsWindowVisible(hwnd).as_bool() {
                        return BOOL(1);
                    }
                    let mut p = 0u32;
                    GetWindowThreadProcessId(hwnd, Some(&mut p));
                    if p == s.pid && window_class_name(hwnd) == "Notepad" {
                        s.found = hwnd.0 as isize;
                        return BOOL(0);
                    }
                    BOOL(1)
                }

                let mut np_raw = 0isize;
                let deadline = Instant::now() + Duration::from_secs(6);
                while Instant::now() < deadline {
                    let mut s = Search { pid, found: 0 };
                    let _ = EnumWindows(Some(enum_proc), LPARAM(&mut s as *mut Search as isize));
                    if s.found != 0 {
                        np_raw = s.found;
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                assert_ne!(np_raw, 0, "Notepad window did not appear");
                let np_hwnd = HWND(np_raw as *mut c_void);

                // Find child Edit / RichEditD2DPT control for WM_GETTEXT verification
                let mut edit_raw: isize = 0;
                let _ = EnumChildWindows(
                    np_hwnd,
                    Some(enum_find_text_input_proc),
                    LPARAM(&mut edit_raw as *mut isize as isize),
                );
                assert_ne!(edit_raw, 0, "Notepad text input child control not found");
                let edit_hwnd = HWND(edit_raw as *mut c_void);
                eprintln!("Notepad hwnd={np_hwnd:?} edit={edit_hwnd:?} class={}", window_class_name(edit_hwnd));

                let (pip, _, _, _, engine, _) = spawn_dwm_pip_window_with_lifecycle(
                    np_raw,
                    "notepad.exe".to_string(),
                    "Untitled - Notepad".to_string(),
                    "wgc".to_string(),
                    360,
                    1.0,
                    false,
                    0,
                    true,
                    None,
                    Arc::new(|_, _| {}),
                    None,
                )
                .expect("spawn pip for Notepad");
                let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                eprintln!("Notepad PiP engine={engine}");

                // Wait for auto-hide to settle
                thread::sleep(Duration::from_millis(500));
                pip.send(PipCommand::SetInteractive(true)).expect("enable interactive");
                thread::sleep(Duration::from_millis(150));

                // Click inside pip_hwnd before typing and verify physical cursor never moves.
                let mut cursor_before = POINT::default();
                let _ = GetCursorPos(&mut cursor_before);
                let body_lp = pack_lparam_point(120, HEADER_HEIGHT + 80);
                let _ = PostMessageW(pip_hwnd, WM_LBUTTONDOWN, WPARAM(1), body_lp);
                let _ = PostMessageW(pip_hwnd, WM_LBUTTONUP, WPARAM(0), body_lp);
                thread::sleep(Duration::from_millis(100));
                let mut cursor_after = POINT::default();
                let _ = GetCursorPos(&mut cursor_after);
                eprintln!(
                    "Notepad click cursor before=({},{}) after=({},{})",
                    cursor_before.x, cursor_before.y, cursor_after.x, cursor_after.y
                );
                assert_eq!(
                    (cursor_after.x, cursor_after.y),
                    (cursor_before.x, cursor_before.y),
                    "clicking inside Notepad PiP must NOT move the physical cursor"
                );

                // Type into pip_hwnd (NO foreground focus on Notepad!)
                let post_vk = |vk: u16| {
                    let _ = PostMessageW(pip_hwnd, WM_KEYDOWN, WPARAM(vk as usize), LPARAM(0));
                    let _ = PostMessageW(pip_hwnd, WM_KEYUP, WPARAM(vk as usize), LPARAM(0xC000_0001u32 as isize));
                    thread::sleep(Duration::from_millis(15));
                };
                for vk in [b'H', b'E', b'L', b'L', b'O'] {
                    post_vk(vk as u16);
                }
                post_vk(0x20); // Space
                for vk in [b'K', b'O', b'D', b'E', b'S', b'K'] {
                    post_vk(vk as u16);
                }
                post_vk(0x08); // Backspace (removes 'k')
                let _ = PostMessageW(pip_hwnd, WM_CHAR, WPARAM('!' as usize), LPARAM(0));
                thread::sleep(Duration::from_millis(300));

                let mut buf = vec![0u16; 128];
                let len = SendMessageW(
                    edit_hwnd,
                    WM_GETTEXT,
                    WPARAM(buf.len()),
                    LPARAM(buf.as_mut_ptr() as isize),
                )
                .0 as usize;
                let text = String::from_utf16_lossy(&buf[..len]);
                eprintln!("Notepad text={text:?}");
                assert_eq!(text, "hello kodes!", "Notepad did not receive exact typed text: {text:?}");

                let _ = pip.send(PipCommand::Close);
                let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                let _ = PostMessageW(np_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            let _ = child.kill();
            let _ = child.wait();
        }

        #[test]
        #[ignore = "spawns real cmd.exe, control.exe, and calc.exe to verify built-in Windows apps"]
        fn win32_builtin_windows_apps_matrix() {
            use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, WM_CLOSE};

            let _guard = WIN32_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

            // 1. cmd.exe (DWM)
            {
                let mut cmd = std::process::Command::new("cmd.exe")
                    .args(["/K", "title KoDeskCmdTest"])
                    .spawn()
                    .expect("spawn cmd.exe");
                unsafe {
                    struct S { pid: u32, found: isize }
                    unsafe extern "system" fn ep(h: HWND, lp: LPARAM) -> BOOL {
                        let s = &mut *(lp.0 as *mut S);
                        if !IsWindowVisible(h).as_bool() { return BOOL(1); }
                        let mut p = 0u32;
                        GetWindowThreadProcessId(h, Some(&mut p));
                        if p == s.pid {
                            let mut b = [0u16; 128];
                            let n = GetWindowTextW(h, &mut b) as usize;
                            if String::from_utf16_lossy(&b[..n]).contains("KoDeskCmdTest") {
                                s.found = h.0 as isize;
                                return BOOL(0);
                            }
                        }
                        BOOL(1)
                    }
                    let mut raw = 0isize;
                    let dl = Instant::now() + Duration::from_secs(5);
                    while Instant::now() < dl {
                        let mut s = S { pid: cmd.id(), found: 0 };
                        let _ = EnumWindows(Some(ep), LPARAM(&mut s as *mut S as isize));
                        if s.found != 0 { raw = s.found; break; }
                        thread::sleep(Duration::from_millis(100));
                    }
                    if raw != 0 {
                        let (pip, _, _, _, eng, _) = spawn_dwm_pip_window_with_lifecycle(
                            raw,
                            "cmd.exe".to_string(),
                            "KoDeskCmdTest".to_string(),
                            "dwm".to_string(),
                            360,
                            1.0,
                            false,
                            0,
                            true,
                            None,
                            Arc::new(|_, _| {}),
                            None,
                        )
                        .expect("cmd pip");
                        let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                        thread::sleep(Duration::from_millis(400));
                        eprintln!("MATRIX | cmd.exe | engine={eng} | ok");
                        let _ = pip.send(PipCommand::Close);
                        let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                        let _ = PostMessageW(HWND(raw as *mut c_void), WM_CLOSE, WPARAM(0), LPARAM(0));
                    } else {
                        eprintln!("MATRIX | cmd.exe | skipped (delegated to Windows Terminal)");
                    }
                }
                let _ = cmd.kill();
                let _ = cmd.wait();
            }

            // 2. control.exe (Control Panel — hosted in explorer.exe CabinetWClass -> WGC)
            {
                let _ = std::process::Command::new("control.exe").spawn().expect("spawn control.exe");
                unsafe {
                    struct S { found: isize }
                    unsafe extern "system" fn ep(h: HWND, lp: LPARAM) -> BOOL {
                        let s = &mut *(lp.0 as *mut S);
                        if !IsWindowVisible(h).as_bool() { return BOOL(1); }
                        if window_class_name(h) == "CabinetWClass" {
                            let mut b = [0u16; 256];
                            let n = GetWindowTextW(h, &mut b) as usize;
                            if String::from_utf16_lossy(&b[..n]).contains("Control Panel") {
                                s.found = h.0 as isize;
                                return BOOL(0);
                            }
                        }
                        BOOL(1)
                    }
                    let mut raw = 0isize;
                    let dl = Instant::now() + Duration::from_secs(6);
                    while Instant::now() < dl {
                        let mut s = S { found: 0 };
                        let _ = EnumWindows(Some(ep), LPARAM(&mut s as *mut S as isize));
                        if s.found != 0 { raw = s.found; break; }
                        thread::sleep(Duration::from_millis(120));
                    }
                    assert_ne!(raw, 0, "Control Panel window did not appear");
                    let (pip, _, _, _, eng, _) = spawn_dwm_pip_window_with_lifecycle(
                        raw,
                        "explorer.exe".to_string(),
                        "Control Panel".to_string(),
                        "wgc".to_string(),
                        360,
                        1.0,
                        false,
                        0,
                        true,
                        None,
                        Arc::new(|_, _| {}),
                        None,
                    )
                    .expect("control panel pip");
                    let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                    thread::sleep(Duration::from_millis(400));
                    assert_eq!(eng, "wgc");
                    eprintln!("MATRIX | control.exe | engine={eng} | ok");
                    let _ = pip.send(PipCommand::Close);
                    let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                    let _ = PostMessageW(HWND(raw as *mut c_void), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }

            // 3. calc.exe (UWP ApplicationFrameHost.exe -> DWM)
            {
                let _ = std::process::Command::new("calc.exe").spawn().expect("spawn calc.exe");
                unsafe {
                    struct S { found: isize }
                    unsafe extern "system" fn ep(h: HWND, lp: LPARAM) -> BOOL {
                        let s = &mut *(lp.0 as *mut S);
                        if !IsWindowVisible(h).as_bool() { return BOOL(1); }
                        if window_class_name(h) == "ApplicationFrameWindow" {
                            let mut b = [0u16; 256];
                            let n = GetWindowTextW(h, &mut b) as usize;
                            if String::from_utf16_lossy(&b[..n]).contains("Calculator") {
                                s.found = h.0 as isize;
                                return BOOL(0);
                            }
                        }
                        BOOL(1)
                    }
                    let mut raw = 0isize;
                    let dl = Instant::now() + Duration::from_secs(6);
                    while Instant::now() < dl {
                        let mut s = S { found: 0 };
                        let _ = EnumWindows(Some(ep), LPARAM(&mut s as *mut S as isize));
                        if s.found != 0 { raw = s.found; break; }
                        thread::sleep(Duration::from_millis(120));
                    }
                    assert_ne!(raw, 0, "Calculator window did not appear");
                    let (pip, _, _, _, eng, _) = spawn_dwm_pip_window_with_lifecycle(
                        raw,
                        "ApplicationFrameHost.exe".to_string(),
                        "Calculator".to_string(),
                        "dwm".to_string(),
                        360,
                        1.0,
                        false,
                        0,
                        false,
                        None,
                        Arc::new(|_, _| {}),
                        None,
                    )
                    .expect("calc pip");
                    let pip_hwnd = HWND(pip.hwnd_raw as *mut c_void);
                    thread::sleep(Duration::from_millis(400));
                    assert_eq!(eng, "dwm");
                    eprintln!("MATRIX | calc.exe | engine={eng} | ok");
                    let _ = pip.send(PipCommand::Close);
                    let _ = wait_until(Duration::from_secs(2), || !IsWindow(pip_hwnd).as_bool());
                    let _ = PostMessageW(HWND(raw as *mut c_void), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}
