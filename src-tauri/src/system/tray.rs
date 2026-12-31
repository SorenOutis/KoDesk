use std::sync::atomic::Ordering;

use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

use crate::shortcuts::manager::show_launcher_at_cursor;
use crate::AppState;

pub fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let open_launcher = MenuItem::with_id(app, "open_launcher", "Open Launcher", true, None::<&str>)?;
    let toggle_pip = MenuItem::with_id(app, "toggle_pip", "Toggle PiP Windows", true, None::<&str>)?;
    let toggle_widgets = MenuItem::with_id(app, "toggle_widgets", "Toggle Widgets", true, None::<&str>)?;
    let open_main = MenuItem::with_id(app, "open_main", "Open KoDesk", true, None::<&str>)?;
    let pause_bg = MenuItem::with_id(app, "pause_bg", "Pause / Resume Background", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Exit KoDesk", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_launcher,
            &sep1,
            &toggle_pip,
            &toggle_widgets,
            &open_main,
            &pause_bg,
            &sep2,
            &quit,
        ],
    )?;

    let icon = app.default_window_icon().cloned().expect("default icon missing");

    TrayIconBuilder::with_id("kodesk-tray")
        .icon(icon)
        .tooltip("KoDesk — Everything important, within reach")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let state = app.state::<AppState>();
            match event.id.as_ref() {
                "open_launcher" => {
                    let _ = show_launcher_at_cursor(app);
                }
                "toggle_pip" => {
                    state.pip.toggle_all_visibility(app);
                }
                "toggle_widgets" => {
                    if let Ok(instances) = state.db.list_widget_instances() {
                        state.widgets.toggle_all_visibility(app, &instances);
                    }
                }
                "open_main" => {
                    if let Some(win) = app.get_webview_window("main") {
                        let _ = win.show();
                        let _ = win.set_focus();
                    }
                }
                "pause_bg" => {
                    let prev = state.paused.load(Ordering::Relaxed);
                    state.paused.store(!prev, Ordering::Relaxed);
                }
                "quit" => {
                    state.pip.stop_all(None);
                    state.shortcuts.stop();
                    app.exit(0);
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }
        })
        .build(app)?;

    Ok(())
}
