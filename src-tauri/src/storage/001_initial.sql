CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS shortcuts (
    action_id TEXT PRIMARY KEY,
    accelerator TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS widget_instances (
    id TEXT PRIMARY KEY,
    widget_id TEXT NOT NULL,
    title TEXT NOT NULL,
    config_json TEXT NOT NULL,
    monitor_id TEXT NOT NULL DEFAULT 'primary',
    x INTEGER NOT NULL DEFAULT 80,
    y INTEGER NOT NULL DEFAULT 80,
    width INTEGER NOT NULL DEFAULT 280,
    height INTEGER NOT NULL DEFAULT 220,
    opacity REAL NOT NULL DEFAULT 1.0,
    pinned INTEGER NOT NULL DEFAULT 1,
    compact INTEGER NOT NULL DEFAULT 0,
    visible INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS workspaces (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    is_preset INTEGER NOT NULL DEFAULT 0,
    is_active INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS workspace_items (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    target_type TEXT NOT NULL,
    target_ref TEXT NOT NULL,
    monitor_id TEXT NOT NULL DEFAULT 'primary',
    x INTEGER NOT NULL DEFAULT 80,
    y INTEGER NOT NULL DEFAULT 80,
    width INTEGER NOT NULL DEFAULT 280,
    height INTEGER NOT NULL DEFAULT 220,
    opacity REAL NOT NULL DEFAULT 1.0,
    locked INTEGER NOT NULL DEFAULT 0,
    visible INTEGER NOT NULL DEFAULT 1,
    FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS pip_preferences (
    match_key TEXT PRIMARY KEY,
    engine TEXT NOT NULL DEFAULT 'dwm',
    width INTEGER NOT NULL DEFAULT 420,
    opacity REAL NOT NULL DEFAULT 1.0,
    locked INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS integration_configs (
    adapter_id TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL DEFAULT 1,
    config_json TEXT NOT NULL DEFAULT '{}',
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS recent_targets (
    id TEXT PRIMARY KEY,
    process_name TEXT NOT NULL,
    title_hint TEXT NOT NULL,
    last_used_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS hidden_window_recovery (
    hwnd INTEGER PRIMARY KEY,
    pid INTEGER NOT NULL,
    orig_x INTEGER NOT NULL,
    orig_y INTEGER NOT NULL,
    orig_w INTEGER NOT NULL,
    orig_h INTEGER NOT NULL,
    was_maximized INTEGER NOT NULL DEFAULT 0,
    was_minimized INTEGER NOT NULL DEFAULT 0,
    orig_ex_style INTEGER NOT NULL DEFAULT 0,
    used_layered INTEGER NOT NULL DEFAULT 0,
    saved_at TEXT NOT NULL
);
