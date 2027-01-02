# KoDesk

**Everything important, within reach.**

KoDesk is a minimalist, local-first Windows desktop companion built with **Tauri 2**, **Rust**, **Vue 3**, **TypeScript**, and **SQLite**. Its flagship feature is the **Universal Window PiP Engine**—mirror any supported open application window into a floating, always-on-top mini-player while keeping your active app in front.

---

## What's Built (v0.1.0)

- **Universal Window PiP Engine (`src-tauri/src/platform/windows/pip_dwm.rs`, `pip_wgc.rs`, `source_lifecycle.rs`):**
  - Hybrid zero-copy **DWM Thumbnail API** (Win32/dev apps) and **Windows Graphics Capture** (browsers & File Explorer/Control Panel) with **Mode D layered-invisible hiding** (`WS_EX_LAYERED | WS_EX_TRANSPARENT`, `alpha=1`, `HWND_BOTTOM`, `ITaskbarList::DeleteTab`).
  - **Interactive Mode** with `IDC_ARROW` cursor handling, forwarded clicks/double-clicks/hover (`DirectUIHWND` / `SysTreeView32`), coordinate-aware nested scrollable wheel forwarding (`LayeredWheelDispatchGuard`), and deduplicated typing (`WM_CHAR` / `WM_KEYDOWN` routing).
  - Never streams frames as base64 over Tauri IPC.
  - Drag anywhere to move, 8-way aspect-ratio resize, right-click menu (Interactive, Hide Source, Focus, Compact 360px, Expanded 560px, Lock/Unlock, Opacity, Close), `Esc` to exit Interactive Mode or close PiP without closing the source app.
  - Automatic background restore for minimized sources, `SetWinEventHook` event-driven detection, SQLite crash-recovery journal (`hidden_window_recovery`), and up-front UIPI/elevation detection.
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

## Development & Build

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
- [COMPATIBILITY.md](file:///D:/KoDesk/docs/COMPATIBILITY.md) — Buyer-facing OS & app compatibility matrix
- [WINDOWS_CODE_SIGNING.md](file:///D:/KoDesk/docs/WINDOWS_CODE_SIGNING.md) — Azure Trusted Signing & PFX code-signing guide
- [KNOWN_LIMITATIONS.md](file:///D:/KoDesk/docs/KNOWN_LIMITATIONS.md) — Windows OS & v0.1 limitations
