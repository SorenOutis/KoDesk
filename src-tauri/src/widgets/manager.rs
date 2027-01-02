use std::sync::Mutex;

use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::platform::windows::filter::clamp_to_work_area;
use crate::platform::windows::monitors::primary_monitor_work_area;
use crate::storage::WidgetInstanceRecord;

pub struct WidgetManager {
    all_visible: Mutex<bool>,
}

impl Default for WidgetManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WidgetManager {
    pub fn new() -> Self {
        Self {
            all_visible: Mutex::new(true),
        }
    }

    pub fn window_label(instance_id: &str) -> String {
        format!("widget-{}", instance_id)
    }

    pub fn ensure_window(&self, app: &AppHandle, record: &WidgetInstanceRecord) -> Result<(), String> {
        let label = Self::window_label(&record.id);
        let (wl, wt, wr, wb) = primary_monitor_work_area();
        let (cx, cy) = clamp_to_work_area(
            record.x,
            record.y,
            record.width,
            record.height,
            wl,
            wt,
            wr,
            wb,
        );

        if let Some(existing) = app.get_webview_window(&label) {
            let _ = existing.set_size(LogicalSize::new(record.width as f64, record.height as f64));
            let _ = existing.set_position(LogicalPosition::new(cx as f64, cy as f64));
            let _ = existing.set_always_on_top(record.pinned);
            if record.visible {
                let _ = existing.show();
            } else {
                let _ = existing.hide();
            }
            return Ok(());
        }

        if !record.visible {
            return Ok(());
        }

        let url = format!("widget-host.html?id={}", record.id);
        let win = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
            .title(&record.title)
            .inner_size(record.width as f64, record.height as f64)
            .position(cx as f64, cy as f64)
            .decorations(false)
            .transparent(true)
            .always_on_top(record.pinned)
            .skip_taskbar(true)
            .resizable(true)
            .shadow(false)
            .visible(true)
            .build()
            .map_err(|e| e.to_string())?;
        let _ = win.show();

        Ok(())
    }

    pub fn destroy_window(&self, app: &AppHandle, instance_id: &str) {
        let label = Self::window_label(instance_id);
        if let Some(win) = app.get_webview_window(&label) {
            let _ = win.destroy();
        }
    }

    pub fn toggle_all_visibility(&self, app: &AppHandle, instances: &[WidgetInstanceRecord]) -> bool {
        let next = {
            let mut flag = self.all_visible.lock().unwrap();
            *flag = !*flag;
            *flag
        };
        for inst in instances {
            if !inst.visible {
                continue;
            }
            let label = Self::window_label(&inst.id);
            if let Some(win) = app.get_webview_window(&label) {
                if next {
                    let _ = win.show();
                } else {
                    let _ = win.hide();
                }
            }
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_widget_window_label_consistently() {
        assert_eq!(WidgetManager::window_label("w-abc123"), "widget-w-abc123");
    }

    #[test]
    fn tracks_global_visibility_flag_toggle() {
        let mgr = WidgetManager::new();
        assert!(*mgr.all_visible.lock().unwrap());
        *mgr.all_visible.lock().unwrap() = false;
        assert!(!*mgr.all_visible.lock().unwrap());
    }
}
