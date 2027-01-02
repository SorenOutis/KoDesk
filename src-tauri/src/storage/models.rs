use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: String,
    pub reduced_motion: bool,
    pub close_to_tray: bool,
    pub launch_on_startup: bool,
    pub default_pip_engine: String,
    pub default_pip_opacity: f64,
    pub default_pip_width: i32,
    pub notifications_enabled: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            reduced_motion: false,
            close_to_tray: true,
            launch_on_startup: false,
            default_pip_engine: "auto".to_string(),
            default_pip_opacity: 1.0,
            default_pip_width: 420,
            notifications_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutBinding {
    pub action_id: String,
    pub accelerator: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetInstanceRecord {
    pub id: String,
    pub widget_id: String,
    pub title: String,
    pub config_json: String,
    pub monitor_id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub opacity: f64,
    pub pinned: bool,
    pub compact: bool,
    pub visible: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: String,
    pub name: String,
    pub is_preset: bool,
    pub is_active: bool,
    pub item_count: usize,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceItemRecord {
    pub id: String,
    pub workspace_id: String,
    pub target_type: String,
    pub target_ref: String,
    pub monitor_id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub opacity: f64,
    pub locked: bool,
    pub visible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentTargetRecord {
    pub id: String,
    pub process_name: String,
    pub title_hint: String,
    pub last_used_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationConfigRecord {
    pub adapter_id: String,
    pub enabled: bool,
    pub config_json: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenWindowRecoveryRecord {
    pub hwnd: isize,
    pub pid: u32,
    pub orig_x: i32,
    pub orig_y: i32,
    pub orig_w: i32,
    pub orig_h: i32,
    pub was_maximized: bool,
    pub was_minimized: bool,
    pub orig_ex_style: i32,
    pub used_layered: bool,
    pub saved_at: String,
}
