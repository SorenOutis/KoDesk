use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager, State};

use crate::capture::PipSessionInfo;
use crate::integrations::{collect_all_events, list_adapters, AdapterInfo, IntegrationEvent};
use crate::platform::traits::{MonitorInfo, MonitorProvider, PipCapabilities, WindowEnumerator, WindowInfo};
use crate::platform::windows::enumerator::Win32WindowEnumerator;
use crate::platform::windows::monitors::Win32MonitorProvider;
use crate::platform::windows::pip_wgc;
use crate::security::validate_directory_path;
use crate::shortcuts::manager::{
    hide_launcher, set_launcher_layout as apply_launcher_layout, show_launcher_at_cursor,
    ShortcutStatus,
};
use crate::storage::{
    AppSettings, RecentTargetRecord, ShortcutBinding, WidgetInstanceRecord, WorkspaceRecord,
};
use crate::widgets::SystemMetrics;
use crate::AppState;

// ─── Settings & System ──────────────────────────────────────────────────────

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.db.get_settings()
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: AppSettings) -> Result<(), String> {
    state.db.save_settings(&settings)
}

#[tauri::command]
pub fn get_background_paused(state: State<'_, AppState>) -> bool {
    state.paused.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn set_background_paused(state: State<'_, AppState>, paused: bool) -> bool {
    state.paused.store(paused, Ordering::Relaxed);
    paused
}

#[tauri::command]
pub fn list_monitors() -> Vec<MonitorInfo> {
    Win32MonitorProvider.list_monitors()
}

#[tauri::command]
pub fn open_main_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

// ─── Window PiP ─────────────────────────────────────────────────────────────

#[tauri::command]
pub fn list_capturable_windows() -> Vec<WindowInfo> {
    Win32WindowEnumerator.list_windows()
}

#[tauri::command]
pub fn get_pip_capabilities() -> PipCapabilities {
    pip_wgc::probe_capabilities()
}

#[tauri::command]
pub fn list_pip_sessions(state: State<'_, AppState>) -> Vec<PipSessionInfo> {
    state.pip.list()
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_pip(
    app: AppHandle,
    state: State<'_, AppState>,
    source_hwnd: isize,
    process_name: String,
    title: String,
    width: Option<i32>,
    opacity: Option<f64>,
    locked: Option<bool>,
    engine: Option<String>,
) -> Result<PipSessionInfo, String> {
    let settings = state.db.get_settings().unwrap_or_default();
    let w = width.unwrap_or(settings.default_pip_width).clamp(200, 1280);
    let op = opacity.unwrap_or(settings.default_pip_opacity).clamp(0.3, 1.0);
    let l = locked.unwrap_or(false);
    let eng = engine.unwrap_or(settings.default_pip_engine);
    let session = state
        .pip
        .start(&app, source_hwnd, process_name.clone(), title.clone(), eng, w, op, l)?;
    let _ = state.db.record_recent_target(&process_name, &title);
    Ok(session)
}

#[tauri::command]
pub fn update_pip_session(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    width: Option<i32>,
    opacity: Option<f64>,
    locked: Option<bool>,
    interactive: Option<bool>,
    visible: Option<bool>,
) -> Result<PipSessionInfo, String> {
    state
        .pip
        .update(&app, &id, width, opacity, locked, interactive, visible)
}

#[tauri::command]
pub fn focus_pip_source(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.pip.focus_source(&id)
}

#[tauri::command]
pub fn restore_pip_behind(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.pip.restore_source_behind(&id)
}

#[tauri::command]
pub fn set_pip_hidden_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    hidden: bool,
) -> Result<PipSessionInfo, String> {
    state.pip.set_hidden_mode(&app, &id, hidden)
}

#[tauri::command]
pub fn focus_window(hwnd: isize) -> Result<(), String> {
    Win32WindowEnumerator.focus_window(hwnd)
}

/// Strictly allowlisted helper to relaunch a supported Chromium browser with
/// occlusion-free flags so background video keeps rendering inside KoDesk PiP.
#[tauri::command]
pub fn relaunch_browser_pip_ready(process_name: String) -> Result<String, String> {
    use std::path::PathBuf;
    use std::process::Command;

    let lower = process_name.to_lowercase();
    let local_app_data = std::env::var("LOCALAPPDATA").unwrap_or_default();

    let (exe_candidates, image_name): (Vec<PathBuf>, &str) = if lower.contains("opera") {
        (
            vec![
                PathBuf::from(&local_app_data).join(r"Programs\Opera GX\opera.exe"),
                PathBuf::from(&local_app_data).join(r"Programs\Opera\opera.exe"),
            ],
            "opera.exe",
        )
    } else if lower.contains("msedge") || lower.contains("edge") {
        (
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
                PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
            ],
            "msedge.exe",
        )
    } else if lower.contains("chrome") {
        (
            vec![
                PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
                PathBuf::from(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"),
            ],
            "chrome.exe",
        )
    } else {
        return Err("Only Opera, Edge, and Chrome are supported for automatic relaunch.".to_string());
    };

    let exe = exe_candidates
        .into_iter()
        .find(|p| p.exists())
        .ok_or_else(|| format!("Could not locate installed executable for {}.", image_name))?;

    // Terminate existing instances cleanly so Chromium applies the new launch flags.
    let _ = Command::new("taskkill")
        .args(["/IM", image_name, "/F", "/T"])
        .output();
    std::thread::sleep(std::time::Duration::from_millis(800));

    Command::new(&exe)
        .args([
            "--disable-features=CalculateNativeWinOcclusion",
            "--disable-backgrounding-occluded-windows",
            "--disable-background-timer-throttling",
            "--disable-renderer-backgrounding",
        ])
        .spawn()
        .map_err(|e| format!("Failed to relaunch {}: {}", image_name, e))?;

    Ok(format!("Relaunched {} with occlusion-free video flags.", image_name))
}

#[tauri::command]
pub fn stop_pip(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.pip.stop(&app, &id)
}

#[tauri::command]
pub fn stop_all_pip(app: AppHandle, state: State<'_, AppState>) {
    state.pip.stop_all(Some(&app));
}

#[tauri::command]
pub fn toggle_all_pip_visibility(app: AppHandle, state: State<'_, AppState>) -> bool {
    state.pip.toggle_all_visibility(&app)
}

#[tauri::command]
pub fn list_recent_targets(state: State<'_, AppState>) -> Result<Vec<RecentTargetRecord>, String> {
    state.db.list_recent_targets()
}

// ─── Shortcuts & Radial Launcher ────────────────────────────────────────────

#[tauri::command]
pub fn get_shortcuts(state: State<'_, AppState>) -> Result<Vec<ShortcutBinding>, String> {
    state.db.list_shortcuts()
}

#[tauri::command]
pub fn get_launcher_shortcut_status(state: State<'_, AppState>) -> ShortcutStatus {
    state.shortcuts.current_status()
}

#[tauri::command]
pub fn update_launcher_shortcut(
    app: AppHandle,
    state: State<'_, AppState>,
    accelerator: String,
) -> Result<ShortcutStatus, String> {
    let status = state.shortcuts.register(app, accelerator.clone());
    if status.registered {
        state.db.upsert_shortcut(&ShortcutBinding {
            action_id: "open_launcher".to_string(),
            accelerator,
            enabled: true,
        })?;
    }
    Ok(status)
}

#[tauri::command]
pub fn show_launcher(app: AppHandle) -> Result<(), String> {
    show_launcher_at_cursor(&app)
}

#[tauri::command]
pub fn close_launcher(app: AppHandle) {
    hide_launcher(&app);
}

#[tauri::command]
pub fn set_launcher_layout(app: AppHandle, layout: String) -> Result<(), String> {
    apply_launcher_layout(&app, &layout)
}

// ─── Widgets ────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn list_widget_instances(
    state: State<'_, AppState>,
) -> Result<Vec<WidgetInstanceRecord>, String> {
    state.db.list_widget_instances()
}

#[tauri::command]
pub fn get_widget_instance(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<WidgetInstanceRecord>, String> {
    state.db.get_widget_instance(&id)
}

#[tauri::command]
pub async fn create_widget_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    widget_id: String,
    title: String,
    width: i32,
    height: i32,
    config_json: String,
) -> Result<WidgetInstanceRecord, String> {
    let existing_count = state.db.list_widget_instances()?.len() as i32;
    let id = format!("w-{}", uuid::Uuid::new_v4().simple());
    let record = WidgetInstanceRecord {
        id,
        widget_id,
        title,
        config_json,
        monitor_id: "primary".to_string(),
        x: 90 + (existing_count * 24) % 240,
        y: 90 + (existing_count * 24) % 240,
        width: width.clamp(220, 640),
        height: height.clamp(120, 560),
        opacity: 0.96,
        pinned: true,
        compact: false,
        visible: true,
        updated_at: chrono::Utc::now().to_rfc3339(),
    };
    state.db.upsert_widget_instance(&record)?;
    state.widgets.ensure_window(&app, &record)?;
    Ok(record)
}

#[tauri::command]
pub async fn update_widget_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    instance: WidgetInstanceRecord,
) -> Result<WidgetInstanceRecord, String> {
    state.db.upsert_widget_instance(&instance)?;
    state.widgets.ensure_window(&app, &instance)?;
    Ok(instance)
}

#[tauri::command]
pub async fn delete_widget_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.widgets.destroy_window(&app, &id);
    state.db.delete_widget_instance(&id)
}

#[tauri::command]
pub fn toggle_all_widgets(app: AppHandle, state: State<'_, AppState>) -> Result<bool, String> {
    let instances = state.db.list_widget_instances()?;
    Ok(state.widgets.toggle_all_visibility(&app, &instances))
}

#[tauri::command]
pub fn get_system_metrics(state: State<'_, AppState>) -> SystemMetrics {
    state.metrics.sample()
}

// ─── Integrations ───────────────────────────────────────────────────────────

#[tauri::command]
pub fn list_integrations(state: State<'_, AppState>) -> Vec<AdapterInfo> {
    list_adapters(&state.db)
}

#[tauri::command]
pub fn list_integration_events(state: State<'_, AppState>) -> Vec<IntegrationEvent> {
    if state.paused.load(Ordering::Relaxed) {
        return Vec::new();
    }
    collect_all_events(&state.db)
}

#[tauri::command]
pub fn update_integration_config(
    state: State<'_, AppState>,
    adapter_id: String,
    enabled: bool,
    config_json: String,
) -> Result<(), String> {
    if adapter_id == "git-watcher" {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&config_json) {
            if let Some(repos) = v.get("repos").and_then(|r| r.as_array()) {
                for r in repos {
                    if let Some(p) = r.as_str() {
                        validate_directory_path(p)?;
                    }
                }
            }
        }
    }
    state
        .db
        .update_integration_config(&adapter_id, enabled, &config_json)
}

// ─── Workspaces ─────────────────────────────────────────────────────────────

#[tauri::command]
pub fn list_workspaces(state: State<'_, AppState>) -> Result<Vec<WorkspaceRecord>, String> {
    state.db.list_workspaces()
}

#[tauri::command]
pub fn create_workspace(
    state: State<'_, AppState>,
    name: String,
) -> Result<WorkspaceRecord, String> {
    state.db.create_workspace(&name)
}

#[tauri::command]
pub fn rename_workspace(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<(), String> {
    state.db.rename_workspace(&id, &name)
}

#[tauri::command]
pub fn delete_workspace(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.delete_workspace(&id)
}

#[tauri::command]
pub fn snapshot_workspace(state: State<'_, AppState>, id: String) -> Result<usize, String> {
    state.db.snapshot_widgets_to_workspace(&id)
}

#[tauri::command]
pub async fn switch_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    state.db.set_active_workspace(&id)?;
    let items = state.db.list_workspace_items(&id)?;
    if !items.is_empty() {
        for item in items {
            if item.target_type != "widget" {
                continue;
            }
            if let Some(mut w) = state.db.get_widget_instance(&item.target_ref)? {
                w.monitor_id = item.monitor_id;
                w.x = item.x;
                w.y = item.y;
                w.width = item.width;
                w.height = item.height;
                w.opacity = item.opacity;
                w.pinned = item.locked;
                w.visible = item.visible;
                state.db.upsert_widget_instance(&w)?;
                state.widgets.ensure_window(&app, &w)?;
            }
        }
    }
    Ok(())
}
