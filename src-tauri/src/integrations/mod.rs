pub mod agent_log_watcher;
pub mod git_watcher;
pub mod process_tracker;
pub mod types;

pub use types::{AdapterInfo, IntegrationEvent};

use crate::storage::Database;

pub fn collect_all_events(db: &Database) -> Vec<IntegrationEvent> {
    let configs = db.list_integration_configs().unwrap_or_default();
    let mut events = Vec::new();

    for cfg in configs {
        if !cfg.enabled {
            continue;
        }
        match cfg.adapter_id.as_str() {
            "process-tracker" => {
                events.extend(process_tracker::scan_running_dev_apps());
            }
            "git-watcher" => {
                let repos: Vec<String> = serde_json::from_str::<serde_json::Value>(&cfg.config_json)
                    .ok()
                    .and_then(|v| {
                        v.get("repos")
                            .and_then(|r| r.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|i| i.as_str().map(str::to_string))
                                    .collect()
                            })
                    })
                    .unwrap_or_default();
                if !repos.is_empty() {
                    events.extend(git_watcher::inspect_repositories(&repos));
                }
            }
            "agent-log-watcher" => {
                events.extend(agent_log_watcher::scan_local_agent_logs());
            }
            _ => {}
        }
    }

    events
}

pub fn list_adapters(db: &Database) -> Vec<AdapterInfo> {
    let configs = db.list_integration_configs().unwrap_or_default();
    let find = |id: &str| configs.iter().find(|c| c.adapter_id == id);

    let pt = find("process-tracker");
    let gw = find("git-watcher");
    let al = find("agent-log-watcher");

    vec![
        AdapterInfo {
            id: "process-tracker".to_string(),
            name: "Developer Process & Window Tracker".to_string(),
            tier: 1,
            enabled: pt.map(|c| c.enabled).unwrap_or(true),
            status: if pt.map(|c| c.enabled).unwrap_or(true) {
                "connected"
            } else {
                "disabled"
            }
            .to_string(),
            description: "Observes running Codex, VS Code, Cursor, Claude Code, OpenCode, JetBrains, Terminal, and PowerShell windows with one-click Focus/PiP.".to_string(),
            config_json: pt.map(|c| c.config_json.clone()).unwrap_or_else(|| "{}".to_string()),
        },
        AdapterInfo {
            id: "git-watcher".to_string(),
            name: "Git Repository Watcher".to_string(),
            tier: 2,
            enabled: gw.map(|c| c.enabled).unwrap_or(true),
            status: if gw.map(|c| c.enabled).unwrap_or(true) {
                "ready"
            } else {
                "disabled"
            }
            .to_string(),
            description: "Read-only inspection of branch and modified files in user-configured local Git repositories.".to_string(),
            config_json: gw
                .map(|c| c.config_json.clone())
                .unwrap_or_else(|| r#"{"repos":[]}"#.to_string()),
        },
        AdapterInfo {
            id: "agent-log-watcher".to_string(),
            name: "Local AI Agent Session Watcher".to_string(),
            tier: 2,
            enabled: al.map(|c| c.enabled).unwrap_or(true),
            status: if al.map(|c| c.enabled).unwrap_or(true) {
                "ready"
            } else {
                "disabled"
            }
            .to_string(),
            description: "Checks local session directories (~/.claude/projects, ~/.codex) for verifiable presence and modification timestamps. Never fabricates progress.".to_string(),
            config_json: al.map(|c| c.config_json.clone()).unwrap_or_else(|| "{}".to_string()),
        },
    ]
}
