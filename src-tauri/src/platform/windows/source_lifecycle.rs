use std::ffi::c_void;

use chrono::Utc;
use windows::Win32::Foundation::{COLORREF, HWND, RECT, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowPlacement, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, ShowWindow, ShowWindowAsync,
    GWL_EXSTYLE, HWND_BOTTOM, HWND_TOP, HWND_TOPMOST, LWA_ALPHA, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_MAXIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
    WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

use crate::platform::windows::enumerator::is_window_elevated;
use crate::storage::{Database, HiddenWindowRecoveryRecord};

/// Number of 250ms monitor timer ticks before retrying an uncompleted auto-restore (~1s).
pub const AUTO_RESTORE_RETRY_TICKS: u32 = 4;
/// Maximum automatic restore attempts per minimized episode before entering Error/Failed.
pub const MAX_AUTO_RESTORE_ATTEMPTS: u32 = 2;
/// Cooldown window (in 250ms ticks) to detect rapid minimize/restore thrashing (~1s).
pub const RAPID_MINIMIZE_WINDOW_TICKS: u32 = 4;
/// Rapid minimize/restore cycles within the cooldown window before tripping the circuit-breaker.
pub const MAX_RAPID_MINIMIZE_CYCLES: u32 = 3;
/// Ticks allowed for an off-screen move to settle before falling back (~1.5s).
pub const HIDING_SETTLE_MAX_TICKS: u32 = 6;
/// Re-assert `ITaskbarList::DeleteTab` every ~1s (4 × 250ms) while hidden so apps that
/// recreate their taskbar button stay suppressed automatically.
pub const TASKBAR_REASSERT_TICKS: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceLifecyclePhase {
    Visible,
    Hiding { ticks_waiting: u32 },
    HiddenPassive,
    HiddenInteractive,
    CompatibilityFallback,
    Restoring { attempts: u32, ticks_waiting: u32 },
    Closed,
    Error,
}

impl SourceLifecyclePhase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hiding { .. } => "hiding",
            Self::HiddenPassive => "hidden_passive",
            Self::HiddenInteractive => "hidden_interactive",
            Self::CompatibilityFallback => "compatibility_fallback",
            Self::Restoring { .. } => "restoring",
            Self::Closed => "closed",
            Self::Error => "error",
        }
    }

    pub fn is_hidden(&self) -> bool {
        matches!(
            self,
            Self::Hiding { .. } | Self::HiddenPassive | Self::HiddenInteractive
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputCapability {
    FullBackground,
    PartialBackground,
    ForegroundRequired,
}

impl InputCapability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FullBackground => "full_background",
            Self::PartialBackground => "partial_background",
            Self::ForegroundRequired => "foreground_required",
        }
    }
}

/// Conservative capability classification based on empirical Windows testing.
pub fn classify_input_capability(process_name: &str, is_elevated: bool) -> InputCapability {
    if is_elevated {
        return InputCapability::ForegroundRequired;
    }
    let lower = process_name.to_lowercase();
    for needle in [
        "opera", "chrome", "msedge", "brave", "vivaldi", "arc", "firefox", "code", "cursor",
        "codex", "electron",
    ] {
        if lower.contains(needle) {
            return InputCapability::PartialBackground;
        }
    }
    for needle in ["applicationframehost", "calculatorapp", "calc"] {
        if lower.contains(needle) {
            return InputCapability::ForegroundRequired;
        }
    }
    InputCapability::FullBackground
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWindowSnapshot {
    pub hwnd: isize,
    pub pid: u32,
    pub orig_x: i32,
    pub orig_y: i32,
    pub orig_w: i32,
    pub orig_h: i32,
    pub was_visible: bool,
    pub was_minimized: bool,
    pub was_maximized: bool,
    pub orig_ex_style: i32,
    pub used_layered: bool,
    pub taskbar_removed: bool,
    pub moved_offscreen: bool,
}

impl SavedWindowSnapshot {
    pub fn to_recovery_record(&self) -> HiddenWindowRecoveryRecord {
        HiddenWindowRecoveryRecord {
            hwnd: self.hwnd,
            pid: self.pid,
            orig_x: self.orig_x,
            orig_y: self.orig_y,
            orig_w: self.orig_w,
            orig_h: self.orig_h,
            was_maximized: self.was_maximized,
            was_minimized: self.was_minimized,
            orig_ex_style: self.orig_ex_style,
            used_layered: self.used_layered,
            saved_at: Utc::now().to_rfc3339(),
        }
    }
}

/// Compute a hidden window origin keeping a 2×2px anchor tucked behind the bottom-right corner
/// of the virtual desktop (at `HWND_BOTTOM`).
///
/// Leaving 0 pixels intersecting any monitor causes Windows DWM / DirectComposition to stop
/// VSync-scheduling GPU swap-chain windows, freezing/blacking out Chromium/WGC video playback.
/// Keeping 2×2px inside the monitor corner keeps live compositing active while staying invisible
/// behind the taskbar.
pub fn compute_offscreen_origin(
    virtual_left: i32,
    virtual_top: i32,
    virtual_width: i32,
    _virtual_height: i32,
) -> (i32, i32) {
    (
        virtual_left
            .saturating_add(virtual_width.max(1024))
            .saturating_sub(2),
        virtual_top,
    )
}

/// Alternate hidden window origin keeping a 2px anchor tucked inside the left monitor edge
/// for apps that clamp against the right edge.
pub fn compute_alternate_offscreen_origin(
    virtual_left: i32,
    virtual_top: i32,
    _virtual_height: i32,
    window_width: i32,
) -> (i32, i32) {
    let raw_x = virtual_left
        .saturating_sub(window_width.max(200))
        .saturating_add(2);
    let safe_x = raw_x.max(-16_000);
    (safe_x, virtual_top)
}

/// Returns true when `rect` is hidden off-screen or tucked to a minimal corner anchor (<= 16px
/// overlap on either axis with `virtual_bounds` `(left, top, right, bottom)`).
pub fn is_rect_offscreen(
    rect: (i32, i32, i32, i32),
    virtual_bounds: (i32, i32, i32, i32),
) -> bool {
    let (rl, rt, rr, rb) = rect;
    let (vl, vt, vr, vb) = virtual_bounds;
    let inter_w = (rr.min(vr) - rl.max(vl)).max(0);
    let inter_h = (rb.min(vb) - rt.max(vt)).max(0);
    inter_w <= 16 || inter_h <= 16
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LifecycleTickOutcome {
    pub minimized_changed: bool,
    pub is_minimized: bool,
    pub trigger_restore_behind: bool,
    pub bury_source_behind: bool,
    pub enter_hidden_mode: bool,
    pub exit_hidden_mode: bool,
    pub reapply_primary_offscreen: bool,
    pub retry_alternate_offscreen: bool,
    pub reassert_taskbar_hide: bool,
    pub phase_changed: bool,
    pub repaint_needed: bool,
}

/// Centralized, deterministic state machine owning both automatic minimized background-restore
/// and reversible Fully Hidden mode for a single PiP source window.
#[derive(Debug, Clone)]
pub struct SourceLifecycleManager {
    phase: SourceLifecyclePhase,
    hidden_requested: bool,
    auto_hide_on_minimize: bool,
    interactive: bool,
    is_minimized_state: bool,
    restore_failed: bool,
    pending_bury: bool,
    ticks_since_restore: u32,
    rapid_minimize_cycles: u32,
    hidden_ticks: u32,
    tried_alt_offscreen: bool,
    fallback_reason: Option<String>,
    snapshot: Option<SavedWindowSnapshot>,
}

impl SourceLifecycleManager {
    /// Returns `(manager, should_restore_behind_immediately)`.
    pub fn new(initially_minimized: bool) -> (Self, bool) {
        if initially_minimized {
            (
                Self {
                    phase: SourceLifecyclePhase::Restoring {
                        attempts: 1,
                        ticks_waiting: 0,
                    },
                    hidden_requested: false,
                    auto_hide_on_minimize: false,
                    interactive: false,
                    is_minimized_state: true,
                    restore_failed: false,
                    pending_bury: true,
                    ticks_since_restore: 0,
                    rapid_minimize_cycles: 0,
                    hidden_ticks: 0,
                    tried_alt_offscreen: false,
                    fallback_reason: None,
                    snapshot: None,
                },
                true,
            )
        } else {
            (
                Self {
                    phase: SourceLifecyclePhase::Visible,
                    hidden_requested: false,
                    auto_hide_on_minimize: false,
                    interactive: false,
                    is_minimized_state: false,
                    restore_failed: false,
                    pending_bury: false,
                    ticks_since_restore: RAPID_MINIMIZE_WINDOW_TICKS,
                    rapid_minimize_cycles: 0,
                    hidden_ticks: 0,
                    tried_alt_offscreen: false,
                    fallback_reason: None,
                    snapshot: None,
                },
                false,
            )
        }
    }

    /// When enabled, clicking Minimize on the source window automatically hides it off-screen
    /// and removes its taskbar button instead of popping it back onto the visible desktop.
    pub fn set_auto_hide_on_minimize(&mut self, enabled: bool) {
        self.auto_hide_on_minimize = enabled;
    }

    pub fn phase(&self) -> SourceLifecyclePhase {
        self.phase
    }

    pub fn is_hidden_mode(&self) -> bool {
        self.phase.is_hidden() || self.hidden_requested
    }

    pub fn is_minimized(&self) -> bool {
        self.is_minimized_state
    }

    pub fn is_restore_failed(&self) -> bool {
        self.restore_failed
    }

    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback_reason.as_deref()
    }

    pub fn snapshot(&self) -> Option<&SavedWindowSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn take_snapshot(&mut self) -> Option<SavedWindowSnapshot> {
        self.snapshot.take()
    }

    pub fn set_snapshot(&mut self, snap: SavedWindowSnapshot) {
        self.snapshot = Some(snap);
    }

    /// Idempotently request Fully Hidden mode. Returns true when caller should invoke `apply_hidden_mode`.
    pub fn request_hide(&mut self) -> bool {
        if self.phase == SourceLifecyclePhase::Closed {
            return false;
        }
        self.hidden_requested = true;
        self.fallback_reason = None;
        self.tried_alt_offscreen = false;
        self.hidden_ticks = 0;
        if self.phase.is_hidden() {
            return false;
        }
        self.phase = SourceLifecyclePhase::Hiding { ticks_waiting: 0 };
        true
    }

    /// Idempotently request leaving Fully Hidden mode and restoring the source window.
    /// Returns true when caller should invoke `restore_from_hidden_mode`.
    pub fn request_unhide(&mut self) -> bool {
        self.hidden_requested = false;
        if self.phase == SourceLifecyclePhase::Closed {
            return false;
        }
        let had_snapshot = self.snapshot.is_some();
        self.fallback_reason = None;
        self.phase = SourceLifecyclePhase::Visible;
        had_snapshot
    }

    pub fn mark_hide_failed(&mut self, reason: String) {
        self.hidden_requested = false;
        self.fallback_reason = Some(reason);
        self.phase = SourceLifecyclePhase::CompatibilityFallback;
    }

    pub fn mark_hide_succeeded(&mut self, snap: SavedWindowSnapshot) {
        self.snapshot = Some(snap);
        self.fallback_reason = None;
        self.phase = if self.interactive {
            SourceLifecyclePhase::HiddenInteractive
        } else {
            SourceLifecyclePhase::HiddenPassive
        };
    }

    pub fn set_interactive(&mut self, enabled: bool) {
        self.interactive = enabled;
        self.phase = match self.phase {
            SourceLifecyclePhase::HiddenPassive if enabled => {
                SourceLifecyclePhase::HiddenInteractive
            }
            SourceLifecyclePhase::HiddenInteractive if !enabled => {
                SourceLifecyclePhase::HiddenPassive
            }
            other => other,
        };
    }

    /// Suppresses pending z-order burial when the user explicitly focuses the source window.
    pub fn on_manual_focus(&mut self) {
        self.pending_bury = false;
        self.hidden_requested = false;
        self.fallback_reason = None;
        if self.phase != SourceLifecyclePhase::Closed {
            self.phase = SourceLifecyclePhase::Visible;
        }
    }

    pub fn request_manual_restore(&mut self, currently_minimized: bool) -> bool {
        if !currently_minimized || self.phase == SourceLifecyclePhase::Closed {
            return false;
        }
        self.rapid_minimize_cycles = 0;
        self.restore_failed = false;
        self.is_minimized_state = true;
        self.pending_bury = true;
        self.phase = SourceLifecyclePhase::Restoring {
            attempts: 1,
            ticks_waiting: 0,
        };
        true
    }

    pub fn on_source_closed(&mut self) {
        self.phase = SourceLifecyclePhase::Closed;
        self.hidden_requested = false;
        self.is_minimized_state = false;
        self.pending_bury = false;
        self.snapshot = None;
    }

    pub fn on_tick(
        &mut self,
        is_now_minimized: bool,
        source_is_foreground: bool,
        is_offscreen: bool,
        capture_healthy: bool,
    ) -> LifecycleTickOutcome {
        let mut out = LifecycleTickOutcome {
            is_minimized: is_now_minimized,
            ..Default::default()
        };
        if self.phase == SourceLifecyclePhase::Closed {
            return out;
        }

        // 1. Handle hidden-mode settling & capture health monitoring
        if self.hidden_requested {
            match self.phase {
                SourceLifecyclePhase::Hiding { ticks_waiting } => {
                    if !capture_healthy && !is_now_minimized && ticks_waiting >= 2 {
                        self.mark_hide_failed(
                            "Capture stalled while source window was hidden.".to_string(),
                        );
                        out.exit_hidden_mode = self.snapshot.is_some();
                        out.phase_changed = true;
                        out.repaint_needed = true;
                        return out;
                    }
                    if is_offscreen && !is_now_minimized {
                        self.phase = if self.interactive {
                            SourceLifecyclePhase::HiddenInteractive
                        } else {
                            SourceLifecyclePhase::HiddenPassive
                        };
                        out.phase_changed = true;
                        out.repaint_needed = true;
                        return out;
                    }
                    let next = ticks_waiting.saturating_add(1);
                    if next <= 3 && !is_now_minimized {
                        // Re-apply primary off-screen move after async unmaximize/restore settles.
                        self.phase = SourceLifecyclePhase::Hiding {
                            ticks_waiting: next,
                        };
                        out.reapply_primary_offscreen = true;
                        return out;
                    }
                    if next == 4 && !self.tried_alt_offscreen {
                        self.tried_alt_offscreen = true;
                        self.phase = SourceLifecyclePhase::Hiding {
                            ticks_waiting: next,
                        };
                        out.retry_alternate_offscreen = true;
                        return out;
                    }
                    if next >= HIDING_SETTLE_MAX_TICKS {
                        self.mark_hide_failed(
                            "Source window refused off-screen placement.".to_string(),
                        );
                        out.exit_hidden_mode = self.snapshot.is_some();
                        out.phase_changed = true;
                        out.repaint_needed = true;
                        return out;
                    }
                    self.phase = SourceLifecyclePhase::Hiding {
                        ticks_waiting: next,
                    };
                    return out;
                }
                SourceLifecyclePhase::HiddenPassive | SourceLifecyclePhase::HiddenInteractive => {
                    if !capture_healthy {
                        self.mark_hide_failed(
                            "Live frames stopped arriving while source was hidden.".to_string(),
                        );
                        out.exit_hidden_mode = self.snapshot.is_some();
                        out.phase_changed = true;
                        out.repaint_needed = true;
                        return out;
                    }
                    if is_now_minimized {
                        // Source got minimized while hidden; restore non-activating and re-hide.
                        out.trigger_restore_behind = true;
                        self.is_minimized_state = true;
                        out.minimized_changed = true;
                        return out;
                    }
                    if !is_offscreen && source_is_foreground {
                        // User explicitly brought the source back to foreground externally.
                        self.hidden_requested = false;
                        self.phase = SourceLifecyclePhase::Visible;
                        out.exit_hidden_mode = true;
                        out.phase_changed = true;
                        out.repaint_needed = true;
                        return out;
                    }
                    if self.is_minimized_state && !is_now_minimized {
                        self.is_minimized_state = false;
                        out.minimized_changed = true;
                        out.enter_hidden_mode = !is_offscreen;
                        out.repaint_needed = true;
                    }
                    self.hidden_ticks = self.hidden_ticks.saturating_add(1);
                    if self.hidden_ticks % TASKBAR_REASSERT_TICKS == 0 {
                        out.reassert_taskbar_hide = true;
                    }
                    return out;
                }
                _ => {}
            }
        }

        // 2. Standard Visible / Restoring / Error automatic background-restore lifecycle
        match (self.is_minimized_state, is_now_minimized) {
            (false, false) => {
                self.ticks_since_restore = self.ticks_since_restore.saturating_add(1);
                if self.ticks_since_restore >= RAPID_MINIMIZE_WINDOW_TICKS {
                    self.rapid_minimize_cycles = 0;
                }
            }
            (true, false) => {
                out.bury_source_behind = self.pending_bury && !source_is_foreground;
                self.is_minimized_state = false;
                self.restore_failed = false;
                self.pending_bury = false;
                self.ticks_since_restore = 0;
                if matches!(
                    self.phase,
                    SourceLifecyclePhase::Restoring { .. } | SourceLifecyclePhase::Error
                ) {
                    self.phase = SourceLifecyclePhase::Visible;
                    out.phase_changed = true;
                }
                out.minimized_changed = true;
                out.repaint_needed = true;
            }
            (false, true) => {
                if self.ticks_since_restore < RAPID_MINIMIZE_WINDOW_TICKS {
                    self.rapid_minimize_cycles = self.rapid_minimize_cycles.saturating_add(1);
                } else {
                    self.rapid_minimize_cycles = 0;
                }
                self.is_minimized_state = true;
                out.minimized_changed = true;
                out.repaint_needed = true;
                if self.rapid_minimize_cycles >= MAX_RAPID_MINIMIZE_CYCLES {
                    self.restore_failed = true;
                    self.pending_bury = false;
                    self.phase = SourceLifecyclePhase::Error;
                    out.phase_changed = true;
                } else if self.auto_hide_on_minimize {
                    self.restore_failed = false;
                    self.pending_bury = true;
                    self.hidden_requested = true;
                    self.tried_alt_offscreen = false;
                    self.hidden_ticks = 0;
                    self.phase = SourceLifecyclePhase::Hiding { ticks_waiting: 0 };
                    out.trigger_restore_behind = true;
                    out.enter_hidden_mode = true;
                    out.phase_changed = true;
                } else {
                    self.restore_failed = false;
                    self.pending_bury = true;
                    self.phase = SourceLifecyclePhase::Restoring {
                        attempts: 1,
                        ticks_waiting: 0,
                    };
                    out.trigger_restore_behind = true;
                    out.phase_changed = true;
                }
            }
            (true, true) => {
                if self.restore_failed {
                    return out;
                }
                if let SourceLifecyclePhase::Restoring {
                    attempts,
                    ticks_waiting,
                } = self.phase
                {
                    let next_wait = ticks_waiting.saturating_add(1);
                    if next_wait >= AUTO_RESTORE_RETRY_TICKS {
                        if attempts < MAX_AUTO_RESTORE_ATTEMPTS {
                            self.phase = SourceLifecyclePhase::Restoring {
                                attempts: attempts + 1,
                                ticks_waiting: 0,
                            };
                            out.trigger_restore_behind = true;
                        } else {
                            self.restore_failed = true;
                            self.pending_bury = false;
                            self.phase = SourceLifecyclePhase::Error;
                            out.phase_changed = true;
                            out.repaint_needed = true;
                        }
                    } else {
                        self.phase = SourceLifecyclePhase::Restoring {
                            attempts,
                            ticks_waiting: next_wait,
                        };
                    }
                }
            }
        }
        out
    }
}

/// Thin COM wrapper over documented `ITaskbarList` to remove/restore taskbar buttons cleanly
/// without mutating third-party `GWL_EXSTYLE`.
pub struct TaskbarController {
    inner: ITaskbarList,
}

impl TaskbarController {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_err() && hr != RPC_E_CHANGED_MODE {
                return Err(format!("CoInitializeEx failed: {:?}", hr));
            }
            let inner: ITaskbarList = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance(TaskbarList) failed: {}", e))?;
            inner
                .HrInit()
                .map_err(|e| format!("ITaskbarList::HrInit failed: {}", e))?;
            Ok(Self { inner })
        }
    }

    pub fn delete_tab(&self, hwnd: HWND) -> Result<(), String> {
        unsafe {
            self.inner
                .DeleteTab(hwnd)
                .map_err(|e| format!("ITaskbarList::DeleteTab failed: {}", e))
        }
    }

    pub fn add_tab(&self, hwnd: HWND) -> Result<(), String> {
        unsafe {
            self.inner
                .AddTab(hwnd)
                .map_err(|e| format!("ITaskbarList::AddTab failed: {}", e))
        }
    }
}

/// Returns `(left, top, right, bottom)` spanning all attached monitors.
pub fn virtual_screen_bounds() -> (i32, i32, i32, i32) {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1024);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(768);
        (left, top, left + width, top + height)
    }
}

/// Captures exact window bounds, PID, and placement before hiding.
pub unsafe fn capture_window_snapshot(hwnd: HWND) -> Option<SavedWindowSnapshot> {
    if !IsWindow(hwnd).as_bool() {
        return None;
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let was_visible = IsWindowVisible(hwnd).as_bool();
    let was_minimized = IsIconic(hwnd).as_bool();
    let mut wp = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let has_wp = GetWindowPlacement(hwnd, &mut wp).is_ok();
    let was_maximized = IsZoomed(hwnd).as_bool()
        || (was_minimized && has_wp && (wp.flags.0 & WPF_RESTORETOMAXIMIZED.0) != 0);
    let (x, y, w, h) = if has_wp {
        let rc = wp.rcNormalPosition;
        if rc.right > rc.left && rc.bottom > rc.top {
            (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top)
        } else {
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return None;
            }
            (wr.left, wr.top, (wr.right - wr.left).max(100), (wr.bottom - wr.top).max(80))
        }
    } else {
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return None;
        }
        (wr.left, wr.top, (wr.right - wr.left).max(100), (wr.bottom - wr.top).max(80))
    };

    let orig_ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
    Some(SavedWindowSnapshot {
        hwnd: hwnd.0 as isize,
        pid,
        orig_x: x,
        orig_y: y,
        orig_w: w,
        orig_h: h,
        was_visible,
        was_minimized,
        was_maximized,
        orig_ex_style,
        used_layered: false,
        taskbar_removed: false,
        moved_offscreen: false,
    })
}

/// Hide `source_hwnd` without activating it, remove its taskbar tab via `ITaskbarList::DeleteTab`,
/// and keep `pip_hwnd` topmost.
///
/// When `use_layered_hide` is true (WGC browser sessions), the window stays at its exact
/// on-screen position and size and becomes 99.6% invisible + click-through (`WS_EX_LAYERED`
/// alpha=1 + `WS_EX_TRANSPARENT`). Empirically verified on Windows 10 that WGC still receives
/// full-brightness live frames (144/144 non-black, 30+ fps) with zero GPU swap-chain reset.
pub unsafe fn apply_hidden_mode(
    source_hwnd: HWND,
    pip_hwnd: HWND,
    taskbar: Option<&TaskbarController>,
    use_layered_hide: bool,
) -> Result<SavedWindowSnapshot, String> {
    if !IsWindow(source_hwnd).as_bool() {
        return Err("Source window is no longer open.".to_string());
    }
    if is_window_elevated(source_hwnd.0 as isize) {
        return Err(
            "Source window is elevated (Administrator / Windows UIPI). Run KoDesk as Administrator to hide or control it."
                .to_string(),
        );
    }

    let mut snap = capture_window_snapshot(source_hwnd)
        .ok_or_else(|| "Failed to capture source window snapshot.".to_string())?;
    let fg_before = GetForegroundWindow();

    if use_layered_hide {
        // Restore non-activating only if currently minimized; never unmaximize/resize a browser!
        if snap.was_minimized {
            let _ = ShowWindowAsync(source_hwnd, SW_SHOWNOACTIVATE);
        }
        let next_ex = snap.orig_ex_style | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32;
        let _ = SetWindowLongW(source_hwnd, GWL_EXSTYLE, next_ex);
        let _ = SetLayeredWindowAttributes(source_hwnd, COLORREF(0), 1, LWA_ALPHA);
        let _ = SetWindowPos(
            source_hwnd,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS,
        );
        snap.used_layered = true;
    } else {
        // Ensure minimized/maximized windows are in normal state (non-activating) so off-screen move works.
        if snap.was_minimized || snap.was_maximized {
            let _ = ShowWindowAsync(source_hwnd, SW_SHOWNOACTIVATE);
        }

        let (vl, vt, vr, vb) = virtual_screen_bounds();
        let (off_x, off_y) = compute_offscreen_origin(vl, vt, vr - vl, vb - vt);

        SetWindowPos(
            source_hwnd,
            HWND_BOTTOM,
            off_x,
            off_y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
        )
        .map_err(|e| format!("Failed to move source window off-screen: {}", e))?;
        snap.moved_offscreen = true;
    }

    if let Some(tb) = taskbar {
        match tb.delete_tab(source_hwnd) {
            Ok(()) => snap.taskbar_removed = true,
            Err(e) => eprintln!("KoDesk PiP: {}", e),
        }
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
            "KoDesk PiP: warning - foreground shifted from {:?} to source {:?} during hide",
            fg_before, source_hwnd
        );
    }

    Ok(snap)
}

/// Primary hidden move targeting the bottom-right virtual corner (2×2px anchor,
/// non-activating). Unmaximizes first when zoomed (without calling `SetWindowPlacement`, which
/// clamps windows back inside the monitor work area).
pub unsafe fn move_to_primary_offscreen(source_hwnd: HWND, pip_hwnd: HWND) {
    if !IsWindow(source_hwnd).as_bool() {
        return;
    }
    if IsZoomed(source_hwnd).as_bool() {
        let _ = ShowWindowAsync(source_hwnd, SW_SHOWNOACTIVATE);
        return;
    }
    let (vl, vt, vr, vb) = virtual_screen_bounds();
    let (off_x, off_y) = compute_offscreen_origin(vl, vt, vr - vl, vb - vt);
    let _ = SetWindowPos(
        source_hwnd,
        HWND_BOTTOM,
        off_x,
        off_y,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
    );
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

/// Alternate off-screen move targeting the left edge when a window clamps against the right edge.
pub unsafe fn move_to_alternate_offscreen(source_hwnd: HWND, pip_hwnd: HWND) {
    if !IsWindow(source_hwnd).as_bool() {
        return;
    }
    if IsZoomed(source_hwnd).as_bool() {
        let _ = ShowWindowAsync(source_hwnd, SW_SHOWNOACTIVATE);
    }
    let mut rc = RECT::default();
    let w = if GetWindowRect(source_hwnd, &mut rc).is_ok() {
        (rc.right - rc.left).max(200)
    } else {
        800
    };
    let (vl, vt, _vr, vb) = virtual_screen_bounds();
    let (alt_x, alt_y) = compute_alternate_offscreen_origin(vl, vt, vb - vt, w);
    let _ = SetWindowPos(
        source_hwnd,
        HWND_BOTTOM,
        alt_x,
        alt_y,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
    );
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

/// Restore a previously hidden source window back to its saved bounds and taskbar button.
/// Never restores a window that has already been closed.
pub unsafe fn restore_from_hidden_mode(
    snap: &SavedWindowSnapshot,
    pip_hwnd: HWND,
    taskbar: Option<&TaskbarController>,
    activate: bool,
    sync_move: bool,
) -> Result<(), String> {
    let source_hwnd = HWND(snap.hwnd as *mut c_void);
    if !IsWindow(source_hwnd).as_bool() {
        return Ok(());
    }

    // Validate PID still matches to avoid touching a recycled HWND.
    let mut cur_pid: u32 = 0;
    GetWindowThreadProcessId(source_hwnd, Some(&mut cur_pid));
    if snap.pid != 0 && cur_pid != snap.pid {
        return Ok(());
    }

    if snap.used_layered {
        let _ = SetLayeredWindowAttributes(source_hwnd, COLORREF(0), 255, LWA_ALPHA);
        let _ = SetWindowLongW(source_hwnd, GWL_EXSTYLE, snap.orig_ex_style);
        let flags = if sync_move {
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED
        } else {
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS
        };
        let insert_after = if activate { HWND_TOP } else { HWND_BOTTOM };
        let _ = SetWindowPos(source_hwnd, insert_after, 0, 0, 0, 0, flags);
    } else {
        let flags = if sync_move {
            SWP_NOACTIVATE
        } else {
            SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS
        };
        let insert_after = if activate { HWND_TOP } else { HWND_BOTTOM };
        let _ = SetWindowPos(
            source_hwnd,
            insert_after,
            snap.orig_x,
            snap.orig_y,
            snap.orig_w.max(100),
            snap.orig_h.max(80),
            flags,
        );
    }

    if let Some(tb) = taskbar {
        if snap.taskbar_removed {
            if let Err(e) = tb.add_tab(source_hwnd) {
                eprintln!("KoDesk PiP: {}", e);
            }
        }
    }

    if activate {
        let _ = ShowWindow(source_hwnd, SW_RESTORE);
        if snap.was_maximized {
            let _ = ShowWindow(source_hwnd, SW_MAXIMIZE);
        }
        let _ = SetForegroundWindow(source_hwnd);
    } else if snap.was_maximized {
        let _ = ShowWindowAsync(source_hwnd, SW_MAXIMIZE);
    } else if IsIconic(source_hwnd).as_bool() {
        let _ = ShowWindowAsync(source_hwnd, SW_SHOWNOACTIVATE);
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
    Ok(())
}

/// Crash-recovery hook executed on KoDesk startup: restores any windows left off-screen/taskbar-less
/// in SQLite `hidden_window_recovery` whose HWND and PID still match, then removes those records.
pub fn recover_stranded_hidden_windows(db: &Database) -> usize {
    let records = match db.list_hidden_window_recoveries() {
        Ok(list) => list,
        Err(e) => {
            eprintln!("KoDesk PiP recovery: failed to read journal: {}", e);
            return 0;
        }
    };
    if records.is_empty() {
        return 0;
    }

    let taskbar = TaskbarController::new().ok();
    let mut restored = 0usize;
    for rec in records {
        let snap = SavedWindowSnapshot {
            hwnd: rec.hwnd,
            pid: rec.pid,
            orig_x: rec.orig_x,
            orig_y: rec.orig_y,
            orig_w: rec.orig_w,
            orig_h: rec.orig_h,
            was_visible: true,
            was_minimized: rec.was_minimized,
            was_maximized: rec.was_maximized,
            orig_ex_style: rec.orig_ex_style,
            used_layered: rec.used_layered,
            taskbar_removed: true,
            moved_offscreen: !rec.used_layered,
        };
        unsafe {
            let hwnd = HWND(rec.hwnd as *mut c_void);
            if IsWindow(hwnd).as_bool() {
                let _ = restore_from_hidden_mode(
                    &snap,
                    HWND::default(),
                    taskbar.as_ref(),
                    false,
                    true,
                );
                restored += 1;
            }
        }
        let _ = db.remove_hidden_window_recovery(rec.hwnd);
    }
    if restored > 0 {
        eprintln!(
            "KoDesk PiP recovery: restored {} stranded hidden window(s)",
            restored
        );
    }
    restored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_offscreen_origin_outside_virtual_bounds() {
        let (x, y) = compute_offscreen_origin(0, 0, 1920, 1080);
        assert_eq!((x, y), (1918, 0));
        assert!(is_rect_offscreen((x, y, x + 400, y + 300), (0, 0, 1920, 1080)));
        assert!(!is_rect_offscreen((100, 100, 500, 400), (0, 0, 1920, 1080)));
    }

    #[test]
    fn classifies_input_capability_conservatively() {
        assert_eq!(
            classify_input_capability("notepad.exe", false),
            InputCapability::FullBackground
        );
        assert_eq!(
            classify_input_capability("chrome.exe", false),
            InputCapability::PartialBackground
        );
        assert_eq!(
            classify_input_capability("Code.exe", false),
            InputCapability::PartialBackground
        );
        assert_eq!(
            classify_input_capability("ApplicationFrameHost.exe", false),
            InputCapability::ForegroundRequired
        );
        assert_eq!(
            classify_input_capability("notepad.exe", true),
            InputCapability::ForegroundRequired
        );
    }

    #[test]
    fn hide_lifecycle_transitions_and_idempotency() {
        let (mut m, _) = SourceLifecycleManager::new(false);
        assert!(m.request_hide());
        assert_eq!(m.phase(), SourceLifecyclePhase::Hiding { ticks_waiting: 0 });

        // Settling on-screen transitions eventually to CompatibilityFallback
        for _ in 0..(HIDING_SETTLE_MAX_TICKS - 1) {
            let o = m.on_tick(false, false, false, true);
            assert!(!o.phase_changed);
        }
        let fb = m.on_tick(false, false, false, true);
        assert!(fb.phase_changed);
        assert_eq!(m.phase(), SourceLifecyclePhase::CompatibilityFallback);

        // Retry hide and succeed
        assert!(m.request_hide());
        let ok = m.on_tick(false, false, true, true);
        assert!(ok.phase_changed);
        assert_eq!(m.phase(), SourceLifecyclePhase::HiddenPassive);
        // Second hide request while already hidden is idempotent no-op
        assert!(!m.request_hide());

        // Interactive toggles cleanly between HiddenPassive and HiddenInteractive
        m.set_interactive(true);
        assert_eq!(m.phase(), SourceLifecyclePhase::HiddenInteractive);
        m.set_interactive(false);
        assert_eq!(m.phase(), SourceLifecyclePhase::HiddenPassive);

        // Capture failure while hidden enters CompatibilityFallback
        let stale = m.on_tick(false, false, true, false);
        assert!(stale.phase_changed);
        assert_eq!(m.phase(), SourceLifecyclePhase::CompatibilityFallback);
        assert!(m.fallback_reason().is_some());
    }

    #[test]
    fn minimized_auto_restore_and_circuit_breaker_work_inside_lifecycle() {
        let (mut m, should_restore) = SourceLifecycleManager::new(false);
        assert!(!should_restore);

        let min = m.on_tick(true, false, false, true);
        assert!(min.trigger_restore_behind);
        assert!(min.minimized_changed);
        assert!(min.is_minimized);

        let res = m.on_tick(false, false, false, true);
        assert!(res.bury_source_behind);
        assert!(res.minimized_changed);
        assert!(!res.is_minimized);

        // Rapid minimize cycles trip circuit-breaker to Error
        let mut tripped = false;
        for _ in 0..(MAX_RAPID_MINIMIZE_CYCLES + 2) {
            let o = m.on_tick(true, false, false, true);
            if m.is_restore_failed() {
                assert!(!o.trigger_restore_behind);
                assert_eq!(m.phase(), SourceLifecyclePhase::Error);
                tripped = true;
                break;
            }
            let _ = m.on_tick(false, false, false, true);
        }
        assert!(tripped);

        // External restore clears Error without burying
        let ext = m.on_tick(false, false, false, true);
        assert!(!ext.bury_source_behind);
        assert_eq!(m.phase(), SourceLifecyclePhase::Visible);
    }

    #[test]
    fn closed_source_ignores_subsequent_commands() {
        let (mut m, _) = SourceLifecycleManager::new(false);
        m.on_source_closed();
        assert!(!m.request_hide());
        assert!(!m.request_unhide());
        assert!(!m.request_manual_restore(true));
        assert_eq!(m.phase(), SourceLifecyclePhase::Closed);
    }

    #[test]
    fn alternate_offscreen_and_periodic_taskbar_reassert() {
        let (ax, ay) = compute_alternate_offscreen_origin(0, 0, 1080, 800);
        assert_eq!((ax, ay), (-798, 0));
        assert!(ax > -32_000);
        assert!(is_rect_offscreen((ax, ay, ax + 800, ay + 600), (0, 0, 1920, 1080)));

        let (mut m, _) = SourceLifecycleManager::new(false);
        assert!(m.request_hide());
        for _ in 0..3 {
            let reapply = m.on_tick(false, false, false, true);
            assert!(reapply.reapply_primary_offscreen);
        }
        let alt = m.on_tick(false, false, false, true);
        assert!(alt.retry_alternate_offscreen);

        // Settle hidden and verify periodic taskbar re-assertion
        let settled = m.on_tick(false, false, true, true);
        assert_eq!(settled.phase_changed, true);
        assert_eq!(m.phase(), SourceLifecyclePhase::HiddenPassive);

        let mut reasserts = 0;
        for _ in 0..TASKBAR_REASSERT_TICKS {
            if m.on_tick(false, false, true, true).reassert_taskbar_hide {
                reasserts += 1;
            }
        }
        assert_eq!(reasserts, 1);
    }

    #[test]
    fn auto_hide_on_minimize_transitions_into_hidden_mode() {
        let (mut m, _) = SourceLifecycleManager::new(false);
        m.set_auto_hide_on_minimize(true);

        let min = m.on_tick(true, false, false, true);
        assert!(min.trigger_restore_behind);
        assert!(min.enter_hidden_mode);
        assert!(min.phase_changed);
        assert_eq!(m.phase(), SourceLifecyclePhase::Hiding { ticks_waiting: 0 });

        // Tick 1 after unminimize re-applies primary off-screen move
        let reapply = m.on_tick(false, false, false, true);
        assert!(reapply.reapply_primary_offscreen);

        // Once off-screen, settles into HiddenPassive
        let hidden = m.on_tick(false, false, true, true);
        assert!(hidden.phase_changed);
        assert_eq!(m.phase(), SourceLifecyclePhase::HiddenPassive);
    }
}
