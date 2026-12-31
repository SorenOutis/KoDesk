use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationEvent {
    pub id: String,
    pub adapter_id: String,
    pub source_name: String,
    pub tier: u8,
    pub status: String, // idle | active | waiting | error | exited | unknown
    pub summary: String,
    pub changed_files: Vec<String>,
    pub hwnd: Option<isize>,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterInfo {
    pub id: String,
    pub name: String,
    pub tier: u8,
    pub enabled: bool,
    pub status: String,
    pub description: String,
    pub config_json: String,
}
