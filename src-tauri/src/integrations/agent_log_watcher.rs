use std::env;
use std::path::PathBuf;

use chrono::{DateTime, Utc};

use crate::integrations::types::IntegrationEvent;

/// Safely inspects documented local agent directories if present.
/// Reports ONLY verifiable filesystem presence & latest modification time.
pub fn scan_local_agent_logs() -> Vec<IntegrationEvent> {
    let now = Utc::now().to_rfc3339();
    let Some(home) = env::var_os("USERPROFILE").map(PathBuf::from) else {
        return Vec::new();
    };

    let targets = [
        ("Claude Code", home.join(".claude").join("projects")),
        ("OpenAI Codex", home.join(".codex")),
    ];

    let mut events = Vec::new();
    for (name, dir) in targets {
        if !dir.exists() || !dir.is_dir() {
            continue;
        }
        let mut entry_count = 0usize;
        let mut latest_mod: Option<DateTime<Utc>> = None;
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten().take(200) {
                entry_count += 1;
                if let Ok(meta) = entry.metadata() {
                    if let Ok(modified) = meta.modified() {
                        let dt: DateTime<Utc> = modified.into();
                        if latest_mod.map(|m| dt > m).unwrap_or(true) {
                            latest_mod = Some(dt);
                        }
                    }
                }
            }
        }

        let summary = match latest_mod {
            Some(dt) => format!(
                "{} local session item(s) detected (last modified {})",
                entry_count,
                dt.format("%Y-%m-%d %H:%M UTC")
            ),
            None => format!("{} local directory detected", entry_count),
        };

        events.push(IntegrationEvent {
            id: format!("agent-log-{}", name.to_lowercase().replace(' ', "-")),
            adapter_id: "agent-log-watcher".to_string(),
            source_name: name.to_string(),
            tier: 2,
            status: if entry_count > 0 { "idle" } else { "unknown" }.to_string(),
            summary,
            changed_files: Vec::new(),
            hwnd: None,
            timestamp: now.clone(),
        });
    }

    events
}
