use std::sync::{mpsc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize};
use windows::Win32::Foundation::{GetLastError, HWND};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetMessageW, PostThreadMessageW, SetForegroundWindow, MSG, WM_HOTKEY,
    WM_QUIT,
};

use crate::platform::traits::MonitorProvider;
use crate::platform::windows::filter::clamp_to_work_area;
use crate::platform::windows::monitors::Win32MonitorProvider;

const HOTKEY_ID: i32 = 101;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutStatus {
    pub accelerator: String,
    pub registered: bool,
    pub conflict: bool,
    pub message: String,
}

pub fn parse_accelerator(accel: &str) -> Result<(HOT_KEY_MODIFIERS, u32), String> {
    let mut mods = MOD_NOREPEAT;
    let mut vk: Option<u32> = None;

    for raw in accel.split('+') {
        let token = raw.trim().to_ascii_lowercase();
        match token.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "alt" => mods |= MOD_ALT,
            "win" | "super" | "meta" => mods |= MOD_WIN,
            "space" => vk = Some(VK_SPACE.0 as u32),
            "tab" => vk = Some(0x09),
            "enter" => vk = Some(0x0D),
            "escape" | "esc" => vk = Some(0x1B),
            s if s.len() == 1 => {
                let ch = s.chars().next().unwrap().to_ascii_uppercase();
                if ch.is_ascii_alphanumeric() {
                    vk = Some(ch as u32);
                } else {
                    return Err(format!("Unsupported key: {}", raw));
                }
            }
            s if s.starts_with('f') => {
                if let Ok(n) = s[1..].parse::<u32>() {
                    if (1..=12).contains(&n) {
                        vk = Some(0x70 + (n - 1));
                    } else {
                        return Err(format!("Unsupported function key: {}", raw));
                    }
                } else {
                    return Err(format!("Unsupported key: {}", raw));
                }
            }
            _ => return Err(format!("Unsupported key token: {}", raw)),
        }
    }

    match vk {
        Some(code) => Ok((mods, code)),
        None => Err("Shortcut must include a main key (e.g. Space, K, F1).".to_string()),
    }
}

pub struct ShortcutManager {
    thread_id: Mutex<Option<u32>>,
    status: Mutex<ShortcutStatus>,
}

impl Default for ShortcutManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ShortcutManager {
    pub fn new() -> Self {
        Self {
            thread_id: Mutex::new(None),
            status: Mutex::new(ShortcutStatus {
                accelerator: "Ctrl+Shift+Space".to_string(),
                registered: false,
                conflict: false,
                message: "Not initialized".to_string(),
            }),
        }
    }

    pub fn current_status(&self) -> ShortcutStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn stop(&self) {
        if let Some(tid) = self.thread_id.lock().unwrap().take() {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
            }
        }
    }

    pub fn register(&self, app: AppHandle, accelerator: String) -> ShortcutStatus {
        self.stop();

        let (mods, vk) = match parse_accelerator(&accelerator) {
            Ok(pair) => pair,
            Err(err) => {
                let st = ShortcutStatus {
                    accelerator,
                    registered: false,
                    conflict: false,
                    message: err,
                };
                *self.status.lock().unwrap() = st.clone();
                return st;
            }
        };

        let (tx, rx) = mpsc::channel::<(u32, ShortcutStatus)>();
        let accel_clone = accelerator.clone();

        thread::spawn(move || unsafe {
            let tid = windows::Win32::System::Threading::GetCurrentThreadId();
            let reg = RegisterHotKey(HWND::default(), HOTKEY_ID, mods, vk);
            if reg.is_err() {
                let err_code = GetLastError().0;
                let conflict = err_code == 1409;
                let msg = if conflict {
                    format!(
                        "Conflict: {} is already registered by another app (Win32 error 1409). Choose another shortcut.",
                        accel_clone
                    )
                } else {
                    format!("Failed to register {} (Win32 error {}).", accel_clone, err_code)
                };
                let _ = tx.send((
                    0,
                    ShortcutStatus {
                        accelerator: accel_clone,
                        registered: false,
                        conflict,
                        message: msg,
                    },
                ));
                return;
            }

            let _ = tx.send((
                tid,
                ShortcutStatus {
                    accelerator: accel_clone.clone(),
                    registered: true,
                    conflict: false,
                    message: format!("Active: {}", accel_clone),
                },
            ));

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
                    toggle_launcher_window(&app);
                }
            }

            let _ = UnregisterHotKey(HWND::default(), HOTKEY_ID);
        });

        match rx.recv() {
            Ok((tid, st)) => {
                if tid != 0 {
                    *self.thread_id.lock().unwrap() = Some(tid);
                }
                *self.status.lock().unwrap() = st.clone();
                st
            }
            Err(_) => {
                let st = ShortcutStatus {
                    accelerator,
                    registered: false,
                    conflict: false,
                    message: "Shortcut listener thread failed to start.".to_string(),
                };
                *self.status.lock().unwrap() = st.clone();
                st
            }
        }
    }
}

pub fn set_launcher_layout(app: &AppHandle, layout: &str) -> Result<(), String> {
    let win = app
        .get_webview_window("launcher")
        .ok_or_else(|| "Launcher window not found.".to_string())?;
    let provider = Win32MonitorProvider;
    let (wl, wt, wr, wb) = if let Some(m) = provider.monitor_at_cursor() {
        (m.work_left, m.work_top, m.work_right, m.work_bottom)
    } else {
        (0, 0, 1920, 1040)
    };
    let work_w = (wr - wl).max(440);
    let work_h = (wb - wt).max(440);

    if layout == "cards" {
        let w = ((work_w as f64) * 0.78).round().clamp(760.0, 1080.0) as u32;
        let h = ((work_h as f64) * 0.78).round().clamp(520.0, 740.0) as u32;
        let px = wl + (work_w - w as i32) / 2;
        let py = wt + (work_h - h as i32) / 2;
        let _ = win.set_size(PhysicalSize::new(w, h));
        let _ = win.set_position(PhysicalPosition::new(px, py));
    } else {
        let _ = win.set_size(LogicalSize::new(440.0, 440.0));
        let size = win.outer_size().unwrap_or(PhysicalSize {
            width: 440,
            height: 440,
        });
        let px = wl + (work_w - size.width as i32) / 2;
        let py = wt + (work_h - size.height as i32) / 2;
        let _ = win.set_position(PhysicalPosition::new(px, py));
    }
    Ok(())
}

pub fn show_launcher_at_cursor(app: &AppHandle) -> Result<(), String> {
    let win = app
        .get_webview_window("launcher")
        .ok_or_else(|| "Launcher window not found.".to_string())?;
    let _ = win.set_size(LogicalSize::new(440.0, 440.0));
    let provider = Win32MonitorProvider;
    let (cx, cy) = provider.cursor_position();
    let size = win.outer_size().unwrap_or(PhysicalSize {
        width: 440,
        height: 440,
    });
    let (wl, wt, wr, wb) = if let Some(m) = provider.monitor_at_cursor() {
        (m.work_left, m.work_top, m.work_right, m.work_bottom)
    } else {
        (0, 0, 1920, 1040)
    };
    let target_x = cx - (size.width as i32 / 2);
    let target_y = cy - (size.height as i32 / 2);
    let (px, py) = clamp_to_work_area(
        target_x,
        target_y,
        size.width as i32,
        size.height as i32,
        wl,
        wt,
        wr,
        wb,
    );
    let _ = win.set_ignore_cursor_events(false);
    let _ = win.set_position(PhysicalPosition::new(px, py));
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
    if let Ok(hwnd) = win.hwnd() {
        unsafe {
            let h = HWND(hwnd.0 as *mut std::ffi::c_void);
            let _ = BringWindowToTop(h);
            let _ = SetForegroundWindow(h);
        }
    }
    let _ = win.emit("launcher://shown", ());
    Ok(())
}

pub fn hide_launcher(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("launcher") {
        let _ = win.hide();
    }
}

pub fn toggle_launcher_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("launcher") {
        if win.is_visible().unwrap_or(false) {
            let _ = win.hide();
        } else {
            let _ = show_launcher_at_cursor(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_accelerators() {
        let (mods, vk) = parse_accelerator("Ctrl+Shift+Space").unwrap();
        assert_eq!(vk, VK_SPACE.0 as u32);
        assert!(mods.0 & MOD_CONTROL.0 != 0);
        assert!(mods.0 & MOD_SHIFT.0 != 0);

        let (_, vk_k) = parse_accelerator("Alt+K").unwrap();
        assert_eq!(vk_k, 'K' as u32);
    }

    #[test]
    fn rejects_invalid_accelerators() {
        assert!(parse_accelerator("Ctrl+Shift").is_err());
        assert!(parse_accelerator("Ctrl+UnknownKey").is_err());
    }
}
