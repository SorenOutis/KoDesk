# KoDesk

**Everything important, within reach.**

KoDesk is a minimalist, local-first Windows desktop companion built with **Tauri 2**, **Rust**, **Vue 3**, **TypeScript**, and **SQLite**. Its flagship feature is the **Universal Window PiP Engine**—mirror any supported open application window into a floating, always-on-top mini-player while keeping your active app in front.

---

## What's Built (v0.1.0)

- **Universal Window PiP Engine (`src-tauri/src/platform/windows/pip_dwm.rs`):**
  - Zero-copy, zero-border native **DWM Thumbnail API** mirroring on a Win32 borderless always-on-top `HWND` (`WS_EX_NOACTIVATE` passive mode).
  - Never streams frames as base64 over Tauri IPC.
  - Drag anywhere to move, corner-drag aspect-ratio resize, double-click to focus original (Mode B), right-click menu (Focus, Compact 320px, Expanded 560px, Lock/Unlock, Opacity, Close), `Esc` to close PiP without closing the source app.
  - Automatic detection of source window close (`!IsWindow`), minimize (`IsIconic`), and elevated/UIPI protection.
- **Radial Launcher (`src/windows/launcher/`):**
  - Pre-warmed transparent borderless window summoned via global shortcut (**`Ctrl+Shift+Space`** default, configurable with conflict detection).
  - Cursor-anchored, clamped to the active monitor work area.
  - Full mouse & keyboard navigation (`Arrow` keys, `1`–`5`, `Enter`, `Esc`).
- **Floating Widget Engine (v0.1 MVP Set — 4 distinct widgets):**
  - **Quick Notes** (debounced SQLite autosave)
  - **System Monitor** (CPU, RAM, Disk, Network RX/TX — pauses when hidden/paused)
  - **Focus / Pomodoro Timer** (5m / 25m / 50m presets)
  - **AI Agent Activity** (live normalized Tier 1 & Tier 2 events)
- **Developer & AI Agent Integrations (Honest Tiered Model):**
  - **Tier 1 Universal:** Detects running Codex, VS Code, Cursor, Claude Code, OpenCode, JetBrains IDEs, Windows Terminal, and PowerShell with one-click Focus/PiP.
  - **Tier 2 Local Signals:** Read-only Git repository watcher (`git status --porcelain -b`) and local session directory watcher (`~/.claude/projects`, `~/.codex`). Never fabricates progress.
- **Workspaces & Multi-Monitor Layouts:**
  - Seeded presets (`Development`, `Focus`, `General`) + custom workspaces with snapshot/restore and monitor work-area clamping.
- **System Tray & Local-First Storage:**
  - Closing the main window hides to the system tray (configurable); guaranteed clean exit.
  - SQLite (`rusqlite` with embedded migrations) strictly owned by Rust; secrets use Windows Credential Manager.

---

## Development & Build (Drive D Hygiene)

```powershell
$env:RUSTUP_HOME = "D:\.rustup"
$env:CARGO_HOME = "D:\.cargo"
$env:PATH = "D:\.cargo\bin;$env:PATH"
$env:npm_config_cache = "D:\.npm-cache"

cd D:\KoDesk
npm install
npm run tauri dev
```

### Verification Commands

```powershell
npm run typecheck
npm run test
npm run build
cd src-tauri && cargo test
```

### Release Build

```powershell
npm run tauri build -- --no-bundle
# Or with NSIS installer:
npm run tauri build
```

---

## Documentation

- [SPEC.md](file:///D:/KoDesk/docs/SPEC.md) — Master Product & Architecture Specification
- [IMPLEMENTATION_PLAN.md](file:///D:/KoDesk/docs/IMPLEMENTATION_PLAN.md) — Phase-gated roadmap (Phase 0–7)
- [PHASE0_SPIKE_NOTES.md](file:///D:/KoDesk/docs/PHASE0_SPIKE_NOTES.md) — Measured spike results on Windows 10 22H2
- [ARCHITECTURE.md](file:///D:/KoDesk/docs/ARCHITECTURE.md) — Module boundaries & data flow
- [KNOWN_LIMITATIONS.md](file:///D:/KoDesk/docs/KNOWN_LIMITATIONS.md) — Windows OS & v0.1 limitations
