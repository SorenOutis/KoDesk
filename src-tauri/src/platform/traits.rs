use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_minimized: bool,
    pub is_elevated: bool,
    pub monitor_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
    pub scale_factor: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipCapabilities {
    pub platform: String,
    pub primary_engine: String,
    pub dwm_available: bool,
    pub wgc_supported: bool,
    pub wgc_borderless_supported: bool,
    pub notes: String,
}

pub trait WindowEnumerator: Send + Sync {
    fn list_windows(&self) -> Vec<WindowInfo>;
    fn focus_window(&self, hwnd: isize) -> Result<(), String>;
}

pub trait MonitorProvider: Send + Sync {
    fn list_monitors(&self) -> Vec<MonitorInfo>;
    fn monitor_at_cursor(&self) -> Option<MonitorInfo>;
    fn cursor_position(&self) -> (i32, i32);
}

pub trait SecretStore: Send + Sync {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), String>;
    fn get_secret(&self, key: &str) -> Result<Option<String>, String>;
    fn delete_secret(&self, key: &str) -> Result<(), String>;
}
