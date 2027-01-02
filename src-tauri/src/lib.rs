pub mod capture;
pub mod commands;
pub mod integrations;
pub mod platform;
pub mod security;
pub mod shortcuts;
pub mod storage;
pub mod system;
pub mod widgets;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tauri::{Manager, RunEvent, WindowEvent};

use crate::capture::PipSessionManager;
use crate::shortcuts::ShortcutManager;
use crate::storage::Database;
use crate::system::tray;
use crate::widgets::metrics::MetricsCollector;
use crate::widgets::WidgetManager;

pub struct AppState {
    pub db: Arc<Database>,
    pub pip: PipSessionManager,
    pub shortcuts: ShortcutManager,
    pub widgets: WidgetManager,
    pub metrics: MetricsCollector,
    pub paused: AtomicBool,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data = app
                .path()
                .app_data_dir()
                .expect("failed to resolve app data dir");
            let db_path = app_data.join("kodesk.sqlite3");
            let db = Arc::new(Database::open(&db_path).expect("failed to initialize SQLite database"));

            // Crash-recovery: restore any third-party windows left hidden if a previous session aborted.
            crate::platform::windows::source_lifecycle::recover_stranded_hidden_windows(&db);

            let shortcuts = ShortcutManager::new();
            let initial_accel = db
                .list_shortcuts()
                .ok()
                .and_then(|list| {
                    list.into_iter()
                        .find(|s| s.action_id == "open_launcher" && s.enabled)
                        .map(|s| s.accelerator)
                })
                .unwrap_or_else(|| "Ctrl+Shift+Space".to_string());
            let _ = shortcuts.register(app.handle().clone(), initial_accel);

            let state = AppState {
                db: db.clone(),
                pip: PipSessionManager::new(Some(db.clone())),
                shortcuts,
                widgets: WidgetManager::new(),
                metrics: MetricsCollector::new(),
                paused: AtomicBool::new(false),
            };

            // Restore visible widgets on startup
            if let Ok(instances) = db.list_widget_instances() {
                for inst in instances {
                    if inst.visible {
                        let _ = state.widgets.ensure_window(app.handle(), &inst);
                    }
                }
            }

            app.manage(state);
            let _ = tray::setup_tray(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    let close_to_tray = window
                        .app_handle()
                        .state::<AppState>()
                        .db
                        .get_settings()
                        .map(|s| s.close_to_tray)
                        .unwrap_or(true);
                    if close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                } else if window.label() == "launcher" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::get_background_paused,
            commands::set_background_paused,
            commands::list_monitors,
            commands::open_main_window,
            commands::list_capturable_windows,
            commands::get_pip_capabilities,
            commands::list_pip_sessions,
            commands::start_pip,
            commands::update_pip_session,
            commands::focus_pip_source,
            commands::restore_pip_behind,
            commands::set_pip_hidden_mode,
            commands::focus_window,
            commands::relaunch_browser_pip_ready,
            commands::stop_pip,
            commands::stop_all_pip,
            commands::toggle_all_pip_visibility,
            commands::list_recent_targets,
            commands::get_shortcuts,
            commands::get_launcher_shortcut_status,
            commands::update_launcher_shortcut,
            commands::show_launcher,
            commands::close_launcher,
            commands::set_launcher_layout,
            commands::list_widget_instances,
            commands::get_widget_instance,
            commands::create_widget_instance,
            commands::update_widget_instance,
            commands::delete_widget_instance,
            commands::toggle_all_widgets,
            commands::get_system_metrics,
            commands::list_integrations,
            commands::list_integration_events,
            commands::update_integration_config,
            commands::list_workspaces,
            commands::create_workspace,
            commands::rename_workspace,
            commands::delete_workspace,
            commands::snapshot_workspace,
            commands::switch_workspace,
        ])
        .build(tauri::generate_context!())
        .expect("error while building KoDesk")
        .run(|app_handle, event| {
            if let RunEvent::Exit = event {
                app_handle.state::<AppState>().pip.stop_all(None);
            }
        });
}
