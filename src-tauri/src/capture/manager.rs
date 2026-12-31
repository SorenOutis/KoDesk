use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

use crate::platform::windows::pip_dwm::{spawn_dwm_pip_window, PipCommand, PipWindowHandle};
use crate::platform::windows::pip_wgc::recommended_engine_for_process;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipSessionInfo {
    pub id: String,
    pub source_hwnd: isize,
    pub process_name: String,
    pub title: String,
    pub engine: String,
    pub width: i32,
    pub height: i32,
    pub opacity: f64,
    pub locked: bool,
    pub interactive: bool,
    pub visible: bool,
    pub is_minimized: bool,
    pub fallback_reason: Option<String>,
}

struct ActiveSession {
    info: PipSessionInfo,
    handle: PipWindowHandle,
}

pub struct PipSessionManager {
    sessions: Arc<Mutex<HashMap<String, ActiveSession>>>,
    all_visible: Arc<Mutex<bool>>,
}

impl Default for PipSessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PipSessionManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            all_visible: Arc::new(Mutex::new(true)),
        }
    }

    pub fn list(&self) -> Vec<PipSessionInfo> {
        let map = self.sessions.lock().unwrap();
        let mut out: Vec<PipSessionInfo> = map.values().map(|s| s.info.clone()).collect();
        out.sort_by(|a, b| a.process_name.cmp(&b.process_name));
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        app: &AppHandle,
        source_hwnd: isize,
        process_name: String,
        title: String,
        requested_engine: String,
        width: i32,
        opacity: f64,
        locked: bool,
    ) -> Result<PipSessionInfo, String> {
        // Reuse existing session if already mirroring the same HWND
        {
            let map = self.sessions.lock().unwrap();
            if let Some(existing) = map.values().find(|s| s.info.source_hwnd == source_hwnd) {
                let _ = existing.handle.send(PipCommand::SetVisible(true));
                return Ok(existing.info.clone());
            }
        }

        let session_id = format!("pip-{}", Uuid::new_v4().simple());
        let offset_index = self.sessions.lock().unwrap().len() as i32;

        let sessions_ref = self.sessions.clone();
        let app_clone = app.clone();
        let id_clone = session_id.clone();

        let callback: Arc<dyn Fn(&str, bool) + Send + Sync> = Arc::new(move |kind, val| {
            let changed = {
                let mut map = sessions_ref.lock().unwrap();
                match kind {
                    "closed" => map.remove(&id_clone).is_some(),
                    "minimized" => {
                        if let Some(entry) = map.get_mut(&id_clone) {
                            entry.info.is_minimized = val;
                            true
                        } else {
                            false
                        }
                    }
                    "interactive" => {
                        if let Some(entry) = map.get_mut(&id_clone) {
                            entry.info.interactive = val;
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            };
            if changed {
                let snapshot: Vec<PipSessionInfo> = sessions_ref
                    .lock()
                    .unwrap()
                    .values()
                    .map(|s| s.info.clone())
                    .collect();
                let _ = app_clone.emit("pip://updated", snapshot);
            }
        });

        let resolved_engine = if requested_engine == "auto" {
            recommended_engine_for_process(&process_name).to_string()
        } else {
            requested_engine
        };

        let (handle, actual_w, actual_h, is_min, active_engine, fallback_reason) =
            spawn_dwm_pip_window(
                source_hwnd,
                process_name.clone(),
                title.clone(),
                resolved_engine,
                width,
                opacity,
                locked,
                offset_index,
                callback,
            )?;

        let info = PipSessionInfo {
            id: session_id.clone(),
            source_hwnd,
            process_name,
            title,
            engine: active_engine,
            width: actual_w,
            height: actual_h,
            opacity: opacity.clamp(0.3, 1.0),
            locked,
            interactive: false,
            visible: true,
            is_minimized: is_min,
            fallback_reason,
        };

        self.sessions.lock().unwrap().insert(
            session_id,
            ActiveSession {
                info: info.clone(),
                handle,
            },
        );
        let _ = app.emit("pip://updated", self.list());
        Ok(info)
    }

    pub fn update(
        &self,
        app: &AppHandle,
        id: &str,
        width: Option<i32>,
        opacity: Option<f64>,
        locked: Option<bool>,
        interactive: Option<bool>,
        visible: Option<bool>,
    ) -> Result<PipSessionInfo, String> {
        let updated = {
            let mut map = self.sessions.lock().unwrap();
            let entry = map
                .get_mut(id)
                .ok_or_else(|| "PiP session not found.".to_string())?;
            if let Some(w) = width {
                entry.info.width = w.clamp(240, 1280);
                let _ = entry.handle.send(PipCommand::SetWidth(entry.info.width));
            }
            if let Some(op) = opacity {
                entry.info.opacity = op.clamp(0.3, 1.0);
                let _ = entry.handle.send(PipCommand::SetOpacity(entry.info.opacity));
            }
            if let Some(l) = locked {
                entry.info.locked = l;
                let _ = entry.handle.send(PipCommand::SetLocked(l));
            }
            if let Some(i) = interactive {
                entry.info.interactive = i;
                let _ = entry.handle.send(PipCommand::SetInteractive(i));
            }
            if let Some(v) = visible {
                entry.info.visible = v;
                let _ = entry.handle.send(PipCommand::SetVisible(v));
            }
            entry.info.clone()
        };
        let _ = app.emit("pip://updated", self.list());
        Ok(updated)
    }

    pub fn focus_source(&self, id: &str) -> Result<(), String> {
        let map = self.sessions.lock().unwrap();
        let entry = map
            .get(id)
            .ok_or_else(|| "PiP session not found.".to_string())?;
        entry.handle.send(PipCommand::FocusSource)
    }

    pub fn restore_source_behind(&self, id: &str) -> Result<(), String> {
        let map = self.sessions.lock().unwrap();
        let entry = map
            .get(id)
            .ok_or_else(|| "PiP session not found.".to_string())?;
        entry.handle.send(PipCommand::RestoreBehind)
    }

    pub fn stop(&self, app: &AppHandle, id: &str) -> Result<(), String> {
        let entry = self.sessions.lock().unwrap().remove(id);
        if let Some(s) = entry {
            let _ = s.handle.send(PipCommand::Close);
            let _ = app.emit("pip://updated", self.list());
        }
        Ok(())
    }

    pub fn stop_all(&self, app: Option<&AppHandle>) {
        let entries: Vec<ActiveSession> = {
            let mut map = self.sessions.lock().unwrap();
            map.drain().map(|(_, v)| v).collect()
        };
        for s in entries {
            let _ = s.handle.send(PipCommand::Close);
        }
        if let Some(a) = app {
            let _ = a.emit("pip://updated", Vec::<PipSessionInfo>::new());
        }
    }

    pub fn toggle_all_visibility(&self, app: &AppHandle) -> bool {
        let next = {
            let mut flag = self.all_visible.lock().unwrap();
            *flag = !*flag;
            *flag
        };
        {
            let mut map = self.sessions.lock().unwrap();
            for s in map.values_mut() {
                s.info.visible = next;
                let _ = s.handle.send(PipCommand::SetVisible(next));
            }
        }
        let _ = app.emit("pip://updated", self.list());
        next
    }
}
