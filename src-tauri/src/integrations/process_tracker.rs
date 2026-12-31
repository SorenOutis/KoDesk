use chrono::Utc;

use crate::integrations::types::IntegrationEvent;
use crate::platform::traits::WindowEnumerator;
use crate::platform::windows::enumerator::Win32WindowEnumerator;

const TRACKED_APPS: &[(&str, &str)] = &[
    ("codex", "OpenAI Codex"),
    ("code.exe", "VS Code"),
    ("cursor.exe", "Cursor"),
    ("claude", "Claude Code"),
    ("opencode", "OpenCode"),
    ("idea64.exe", "IntelliJ IDEA"),
    ("pycharm64.exe", "PyCharm"),
    ("webstorm64.exe", "WebStorm"),
    ("rider64.exe", "Rider"),
    ("windowsterminal.exe", "Windows Terminal"),
    ("powershell.exe", "PowerShell"),
    ("pwsh.exe", "PowerShell 7"),
];

pub fn scan_running_dev_apps() -> Vec<IntegrationEvent> {
    let enumerator = Win32WindowEnumerator;
    let windows = enumerator.list_windows();
    let now = Utc::now().to_rfc3339();
    let mut events = Vec::new();

    for w in windows {
        let lower_proc = w.process_name.to_lowercase();
        let lower_title = w.title.to_lowercase();
        if let Some((_, label)) = TRACKED_APPS
            .iter()
            .find(|(needle, _)| lower_proc.contains(needle) || lower_title.contains(needle))
        {
            let state = if w.is_minimized { "idle" } else { "active" };
            events.push(IntegrationEvent {
                id: format!("tier1-{}-{}", w.pid, w.hwnd),
                adapter_id: "process-tracker".to_string(),
                source_name: (*label).to_string(),
                tier: 1,
                status: state.to_string(),
                summary: format!(
                    "{} ({}){}",
                    w.title,
                    w.process_name,
                    if w.is_minimized { " — minimized" } else { "" }
                ),
                changed_files: Vec::new(),
                hwnd: Some(w.hwnd),
                timestamp: now.clone(),
            });
        }
    }

    events
}
