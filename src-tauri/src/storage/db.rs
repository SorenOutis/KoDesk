use std::path::Path;
use std::sync::Mutex;

use chrono::Utc;
use rusqlite::{params, Connection};
use uuid::Uuid;

use crate::storage::models::{
    AppSettings, HiddenWindowRecoveryRecord, IntegrationConfigRecord, RecentTargetRecord,
    ShortcutBinding, WidgetInstanceRecord, WorkspaceItemRecord, WorkspaceRecord,
};

const MIGRATION_001: &str = include_str!("001_initial.sql");

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
            .map_err(|e| e.to_string())?;

        conn.execute_batch(MIGRATION_001)
            .map_err(|e| e.to_string())?;

        // Idempotent column migrations for existing hidden_window_recovery tables
        let _ = conn.execute(
            "ALTER TABLE hidden_window_recovery ADD COLUMN orig_ex_style INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE hidden_window_recovery ADD COLUMN used_layered INTEGER NOT NULL DEFAULT 0",
            [],
        );

        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![now],
        )
        .map_err(|e| e.to_string())?;

        // Seed default settings
        let defaults_json =
            serde_json::to_string(&AppSettings::default()).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR IGNORE INTO app_settings (key, value_json, updated_at) VALUES ('app', ?1, ?2)",
            params![defaults_json, now],
        )
        .map_err(|e| e.to_string())?;

        // Seed default global shortcuts
        conn.execute(
            "INSERT OR IGNORE INTO shortcuts (action_id, accelerator, enabled, updated_at) VALUES ('open_launcher', 'Ctrl+Shift+Space', 1, ?1)",
            params![now],
        )
        .map_err(|e| e.to_string())?;

        // Seed v0.1 preset workspaces
        let preset_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM workspaces", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if preset_count == 0 {
            for (id, name, active) in [
                ("preset-development", "Development", 1),
                ("preset-focus", "Focus", 0),
                ("preset-general", "General", 0),
            ] {
                conn.execute(
                    "INSERT INTO workspaces (id, name, is_preset, is_active, created_at, updated_at)
                     VALUES (?1, ?2, 1, ?3, ?4, ?4)",
                    params![id, name, active, now],
                )
                .map_err(|e| e.to_string())?;
            }
        }

        // Seed integration adapters
        for (adapter_id, cfg) in [
            ("process-tracker", "{}"),
            ("git-watcher", r#"{"repos":[]}"#),
            ("agent-log-watcher", "{}"),
        ] {
            conn.execute(
                "INSERT OR IGNORE INTO integration_configs (adapter_id, enabled, config_json, updated_at)
                 VALUES (?1, 1, ?2, ?3)",
                params![adapter_id, cfg, now],
            )
            .map_err(|e| e.to_string())?;
        }

        Ok(())
    }

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = 'app'",
                [],
                |r| r.get(0),
            )
            .ok();
        match raw {
            Some(json) => Ok(serde_json::from_str(&json).unwrap_or_default()),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let json = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at) VALUES ('app', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![json, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_shortcuts(&self) -> Result<Vec<ShortcutBinding>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT action_id, accelerator, enabled FROM shortcuts ORDER BY action_id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ShortcutBinding {
                    action_id: r.get(0)?,
                    accelerator: r.get(1)?,
                    enabled: r.get::<_, i64>(2)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn upsert_shortcut(&self, binding: &ShortcutBinding) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO shortcuts (action_id, accelerator, enabled, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(action_id) DO UPDATE SET
               accelerator = excluded.accelerator,
               enabled = excluded.enabled,
               updated_at = excluded.updated_at",
            params![
                binding.action_id,
                binding.accelerator,
                if binding.enabled { 1 } else { 0 },
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn record_recent_target(&self, process_name: &str, title_hint: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        let id = format!("{}:{}", process_name.to_lowercase(), title_hint.chars().take(48).collect::<String>());
        conn.execute(
            "INSERT INTO recent_targets (id, process_name, title_hint, last_used_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET last_used_at = excluded.last_used_at, title_hint = excluded.title_hint",
            params![id, process_name, title_hint, now],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM recent_targets WHERE id NOT IN (
                SELECT id FROM recent_targets ORDER BY last_used_at DESC LIMIT 12
            )",
            [],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_recent_targets(&self) -> Result<Vec<RecentTargetRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT id, process_name, title_hint, last_used_at FROM recent_targets ORDER BY last_used_at DESC LIMIT 12")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(RecentTargetRecord {
                    id: r.get(0)?,
                    process_name: r.get(1)?,
                    title_hint: r.get(2)?,
                    last_used_at: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn list_widget_instances(&self) -> Result<Vec<WidgetInstanceRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, widget_id, title, config_json, monitor_id, x, y, width, height, opacity, pinned, compact, visible, updated_at
                 FROM widget_instances ORDER BY updated_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(WidgetInstanceRecord {
                    id: r.get(0)?,
                    widget_id: r.get(1)?,
                    title: r.get(2)?,
                    config_json: r.get(3)?,
                    monitor_id: r.get(4)?,
                    x: r.get(5)?,
                    y: r.get(6)?,
                    width: r.get(7)?,
                    height: r.get(8)?,
                    opacity: r.get(9)?,
                    pinned: r.get::<_, i64>(10)? != 0,
                    compact: r.get::<_, i64>(11)? != 0,
                    visible: r.get::<_, i64>(12)? != 0,
                    updated_at: r.get(13)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn upsert_widget_instance(&self, item: &WidgetInstanceRecord) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO widget_instances
             (id, widget_id, title, config_json, monitor_id, x, y, width, height, opacity, pinned, compact, visible, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
               title = excluded.title,
               config_json = excluded.config_json,
               monitor_id = excluded.monitor_id,
               x = excluded.x,
               y = excluded.y,
               width = excluded.width,
               height = excluded.height,
               opacity = excluded.opacity,
               pinned = excluded.pinned,
               compact = excluded.compact,
               visible = excluded.visible,
               updated_at = excluded.updated_at",
            params![
                item.id,
                item.widget_id,
                item.title,
                item.config_json,
                item.monitor_id,
                item.x,
                item.y,
                item.width,
                item.height,
                item.opacity,
                if item.pinned { 1 } else { 0 },
                if item.compact { 1 } else { 0 },
                if item.visible { 1 } else { 0 },
                now
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_widget_instance(&self, id: &str) -> Result<Option<WidgetInstanceRecord>, String> {
        Ok(self
            .list_widget_instances()?
            .into_iter()
            .find(|w| w.id == id))
    }

    pub fn delete_widget_instance(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute("DELETE FROM widget_instances WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM workspace_items WHERE target_type = 'widget' AND target_ref = ?1",
            params![id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_integration_configs(&self) -> Result<Vec<IntegrationConfigRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT adapter_id, enabled, config_json, updated_at FROM integration_configs ORDER BY adapter_id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(IntegrationConfigRecord {
                    adapter_id: r.get(0)?,
                    enabled: r.get::<_, i64>(1)? != 0,
                    config_json: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn update_integration_config(
        &self,
        adapter_id: &str,
        enabled: bool,
        config_json: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO integration_configs (adapter_id, enabled, config_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(adapter_id) DO UPDATE SET
               enabled = excluded.enabled,
               config_json = excluded.config_json,
               updated_at = excluded.updated_at",
            params![adapter_id, if enabled { 1 } else { 0 }, config_json, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_workspaces(&self) -> Result<Vec<WorkspaceRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT w.id, w.name, w.is_preset, w.is_active, w.created_at, w.updated_at,
                        (SELECT COUNT(*) FROM workspace_items wi WHERE wi.workspace_id = w.id) AS item_count
                 FROM workspaces w
                 ORDER BY w.is_preset DESC, w.name ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(WorkspaceRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    is_preset: r.get::<_, i64>(2)? != 0,
                    is_active: r.get::<_, i64>(3)? != 0,
                    created_at: r.get(4)?,
                    updated_at: r.get(5)?,
                    item_count: r.get::<_, i64>(6)? as usize,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn create_workspace(&self, name: &str) -> Result<WorkspaceRecord, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Workspace name cannot be empty.".to_string());
        }
        let id = format!("ws-{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO workspaces (id, name, is_preset, is_active, created_at, updated_at)
             VALUES (?1, ?2, 0, 0, ?3, ?3)",
            params![id, trimmed, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(WorkspaceRecord {
            id,
            name: trimmed.to_string(),
            is_preset: false,
            is_active: false,
            item_count: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn rename_workspace(&self, id: &str, new_name: &str) -> Result<(), String> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("Workspace name cannot be empty.".to_string());
        }
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE workspaces SET name = ?1, updated_at = ?2 WHERE id = ?3",
            params![trimmed, now, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_workspace(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let is_preset: i64 = conn
            .query_row("SELECT is_preset FROM workspaces WHERE id = ?1", params![id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if is_preset != 0 {
            return Err("Built-in preset workspaces cannot be deleted.".to_string());
        }
        conn.execute("DELETE FROM workspaces WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_active_workspace(&self, id: &str) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let exists: i64 = conn
            .query_row("SELECT COUNT(*) FROM workspaces WHERE id = ?1", params![id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if exists == 0 {
            return Err("Workspace not found.".to_string());
        }
        let now = Utc::now().to_rfc3339();
        conn.execute("UPDATE workspaces SET is_active = 0", [])
            .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE workspaces SET is_active = 1, updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn snapshot_widgets_to_workspace(&self, workspace_id: &str) -> Result<usize, String> {
        let widgets = self.list_widget_instances()?;
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM workspace_items WHERE workspace_id = ?1 AND target_type = 'widget'",
            params![workspace_id],
        )
        .map_err(|e| e.to_string())?;
        let mut count = 0usize;
        for w in widgets {
            let item_id = format!("wi-{}", Uuid::new_v4().simple());
            conn.execute(
                "INSERT INTO workspace_items
                 (id, workspace_id, target_type, target_ref, monitor_id, x, y, width, height, opacity, locked, visible)
                 VALUES (?1, ?2, 'widget', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    item_id,
                    workspace_id,
                    w.id,
                    w.monitor_id,
                    w.x,
                    w.y,
                    w.width,
                    w.height,
                    w.opacity,
                    if w.pinned { 1 } else { 0 },
                    if w.visible { 1 } else { 0 },
                ],
            )
            .map_err(|e| e.to_string())?;
            count += 1;
        }
        Ok(count)
    }

    pub fn list_workspace_items(&self, workspace_id: &str) -> Result<Vec<WorkspaceItemRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT id, workspace_id, target_type, target_ref, monitor_id, x, y, width, height, opacity, locked, visible
                 FROM workspace_items WHERE workspace_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![workspace_id], |r| {
                Ok(WorkspaceItemRecord {
                    id: r.get(0)?,
                    workspace_id: r.get(1)?,
                    target_type: r.get(2)?,
                    target_ref: r.get(3)?,
                    monitor_id: r.get(4)?,
                    x: r.get(5)?,
                    y: r.get(6)?,
                    width: r.get(7)?,
                    height: r.get(8)?,
                    opacity: r.get(9)?,
                    locked: r.get::<_, i64>(10)? != 0,
                    visible: r.get::<_, i64>(11)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn save_hidden_window_recovery(
        &self,
        rec: &HiddenWindowRecoveryRecord,
    ) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO hidden_window_recovery
             (hwnd, pid, orig_x, orig_y, orig_w, orig_h, was_maximized, was_minimized, orig_ex_style, used_layered, saved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                rec.hwnd as i64,
                rec.pid as i64,
                rec.orig_x,
                rec.orig_y,
                rec.orig_w,
                rec.orig_h,
                if rec.was_maximized { 1 } else { 0 },
                if rec.was_minimized { 1 } else { 0 },
                rec.orig_ex_style as i64,
                if rec.used_layered { 1 } else { 0 },
                rec.saved_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn remove_hidden_window_recovery(&self, hwnd: isize) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM hidden_window_recovery WHERE hwnd = ?1",
            params![hwnd as i64],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_hidden_window_recoveries(
        &self,
    ) -> Result<Vec<HiddenWindowRecoveryRecord>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT hwnd, pid, orig_x, orig_y, orig_w, orig_h, was_maximized, was_minimized, orig_ex_style, used_layered, saved_at
                 FROM hidden_window_recovery",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(HiddenWindowRecoveryRecord {
                    hwnd: r.get::<_, i64>(0)? as isize,
                    pid: r.get::<_, i64>(1)? as u32,
                    orig_x: r.get(2)?,
                    orig_y: r.get(3)?,
                    orig_w: r.get(4)?,
                    orig_h: r.get(5)?,
                    was_maximized: r.get::<_, i64>(6)? != 0,
                    was_minimized: r.get::<_, i64>(7)? != 0,
                    orig_ex_style: r.get::<_, i64>(8)? as i32,
                    used_layered: r.get::<_, i64>(9)? != 0,
                    saved_at: r.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_defaults_and_persists_settings() {
        let db = Database::open_in_memory().unwrap();
        let mut settings = db.get_settings().unwrap();
        assert_eq!(settings.default_pip_engine, "auto");
        settings.theme = "light".to_string();
        settings.default_pip_width = 500;
        db.save_settings(&settings).unwrap();
        let reloaded = db.get_settings().unwrap();
        assert_eq!(reloaded.theme, "light");
        assert_eq!(reloaded.default_pip_width, 500);
    }

    #[test]
    fn seeds_three_presets_and_snapshots_widgets() {
        let db = Database::open_in_memory().unwrap();
        let ws = db.list_workspaces().unwrap();
        assert_eq!(ws.len(), 3);
        assert!(ws.iter().any(|w| w.name == "Development" && w.is_active));

        let custom = db.create_workspace("Streaming").unwrap();
        let widget = WidgetInstanceRecord {
            id: "w-1".to_string(),
            widget_id: "quick-notes".to_string(),
            title: "Quick Notes".to_string(),
            config_json: r#"{"text":"hello"}"#.to_string(),
            monitor_id: "primary".to_string(),
            x: 100,
            y: 120,
            width: 300,
            height: 220,
            opacity: 0.95,
            pinned: true,
            compact: false,
            visible: true,
            updated_at: Utc::now().to_rfc3339(),
        };
        db.upsert_widget_instance(&widget).unwrap();
        assert_eq!(db.snapshot_widgets_to_workspace(&custom.id).unwrap(), 1);
        let items = db.list_workspace_items(&custom.id).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].x, 100);
    }

    #[test]
    fn protects_preset_workspaces_from_deletion() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.delete_workspace("preset-development").is_err());
    }

    #[test]
    fn persists_and_clears_hidden_window_recovery_records() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.list_hidden_window_recoveries().unwrap().is_empty());

        let rec = HiddenWindowRecoveryRecord {
            hwnd: 0x12345,
            pid: 9876,
            orig_x: 100,
            orig_y: 120,
            orig_w: 800,
            orig_h: 600,
            was_maximized: true,
            was_minimized: false,
            orig_ex_style: 0x0004_0100,
            used_layered: true,
            saved_at: Utc::now().to_rfc3339(),
        };
        db.save_hidden_window_recovery(&rec).unwrap();

        let list = db.list_hidden_window_recoveries().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].hwnd, 0x12345);
        assert_eq!(list[0].pid, 9876);
        assert_eq!(list[0].orig_x, 100);
        assert_eq!(list[0].orig_w, 800);
        assert!(list[0].was_maximized);
        assert!(!list[0].was_minimized);

        db.remove_hidden_window_recovery(0x12345).unwrap();
        assert!(db.list_hidden_window_recoveries().unwrap().is_empty());
    }
}
