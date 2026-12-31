use std::path::Path;
use std::process::Command;

use chrono::Utc;

use crate::integrations::types::IntegrationEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusSummary {
    pub branch: String,
    pub changed_files: Vec<String>,
}

/// Pure, unit-tested parser for `git status --porcelain -b`.
pub fn parse_git_status_porcelain(output: &str) -> GitStatusSummary {
    let mut branch = "unknown".to_string();
    let mut changed_files = Vec::new();

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            // Examples: "main...origin/main", "No commits yet on main", "HEAD (no branch)"
            let raw = rest.split("...").next().unwrap_or(rest).trim();
            branch = raw
                .strip_prefix("No commits yet on ")
                .unwrap_or(raw)
                .to_string();
        } else if line.len() >= 4 {
            let file_part = line[3..].trim();
            if !file_part.is_empty() {
                changed_files.push(file_part.to_string());
            }
        }
    }

    GitStatusSummary {
        branch,
        changed_files,
    }
}

pub fn inspect_repositories(repos: &[String]) -> Vec<IntegrationEvent> {
    let now = Utc::now().to_rfc3339();
    let mut events = Vec::new();

    for repo in repos {
        let path = Path::new(repo);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| repo.clone());

        if !path.exists() || !path.is_dir() {
            events.push(IntegrationEvent {
                id: format!("git-{}", repo),
                adapter_id: "git-watcher".to_string(),
                source_name: format!("Git · {}", name),
                tier: 2,
                status: "error".to_string(),
                summary: "Configured repository path was not found.".to_string(),
                changed_files: Vec::new(),
                hwnd: None,
                timestamp: now.clone(),
            });
            continue;
        }

        // Safe read-only git inspection with explicit argv (never shell-interpolated).
        match Command::new("git")
            .arg("-C")
            .arg(path)
            .arg("status")
            .arg("--porcelain")
            .arg("-b")
            .output()
        {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                let parsed = parse_git_status_porcelain(&text);
                let status = if parsed.changed_files.is_empty() {
                    "idle"
                } else {
                    "active"
                };
                let summary = if parsed.changed_files.is_empty() {
                    format!("Branch '{}' — clean working tree", parsed.branch)
                } else {
                    format!(
                        "Branch '{}' — {} modified file(s)",
                        parsed.branch,
                        parsed.changed_files.len()
                    )
                };
                events.push(IntegrationEvent {
                    id: format!("git-{}", repo),
                    adapter_id: "git-watcher".to_string(),
                    source_name: format!("Git · {}", name),
                    tier: 2,
                    status: status.to_string(),
                    summary,
                    changed_files: parsed.changed_files.into_iter().take(8).collect(),
                    hwnd: None,
                    timestamp: now.clone(),
                });
            }
            _ => {
                events.push(IntegrationEvent {
                    id: format!("git-{}", repo),
                    adapter_id: "git-watcher".to_string(),
                    source_name: format!("Git · {}", name),
                    tier: 2,
                    status: "unknown".to_string(),
                    summary: "Not a git repository or git CLI unavailable.".to_string(),
                    changed_files: Vec::new(),
                    hwnd: None,
                    timestamp: now.clone(),
                });
            }
        }
    }

    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_clean_and_dirty_porcelain_output() {
        let clean = "## main...origin/main\n";
        let s1 = parse_git_status_porcelain(clean);
        assert_eq!(s1.branch, "main");
        assert!(s1.changed_files.is_empty());

        let dirty = "## feature/pip...origin/feature/pip [ahead 1]\n M src/main.rs\n?? docs/SPEC.md\n";
        let s2 = parse_git_status_porcelain(dirty);
        assert_eq!(s2.branch, "feature/pip");
        assert_eq!(s2.changed_files, vec!["src/main.rs", "docs/SPEC.md"]);
    }
}
