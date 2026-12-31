# KoDesk — End-to-End Phased Implementation Plan

> **Companion document:** [SPEC.md](file:///D:/KoDesk/docs/SPEC.md)  
> **Execution rule:** Autonomy stays **within each phase**. Do not advance to the next phase until the current phase's **Exit Gate** passes (automated checks + real Windows desktop verification).

---

## Phase Overview

| Phase | Name | Primary Outcome | Priority |
| :--- | :--- | :--- | :--- |
| **Phase 0** | Technical Spike & Feasibility Proof | De-risk native PiP rendering, window filtering, shortcuts, and launcher latency before committing architecture | Blocker |
| **Phase 1** | Core Foundation & App Shell | Runnable Tauri 2 + Vue 3 + Rust + SQLite + System Tray shell with design system | High |
| **Phase 2** | Universal Window PiP Engine | Working flagship live PiP using native Win32 HWND (DWM Thumbnail primary, WGC+D3D11 fallback) | Flagship |
| **Phase 3** | Radial Launcher | Instant pre-warmed global-shortcut radial menu wired to real PiP/Widgets/Workspaces/Settings | High |
| **Phase 4** | Floating Widget Engine (v0.1 MVP) | Modular registry, memory-budgeted floating host, 4 distinct MVP widgets with persistence | High |
| **Phase 5** | Developer & AI Agent Integrations | Adapter trait + event bus + Tier 1 process tracker + Tier 2 Git & local agent log watchers | Medium |
| **Phase 6** | Workspaces & Multi-Monitor Layouts | Workspace CRUD, presets (`Development`, `Focus`, `General`), DPI-safe monitor restore | Medium |
| **Phase 7** | Polish, Security Audit & Windows Beta | Performance profiling, capability/security audit, installer, Win 10/11 acceptance, docs | Release |
| **Backlog** | Post-v0.1 (v0.2+) | Deferred widgets, Tier 3 integrations, Mode C Interactive PiP R&D, macOS backend | Future |

---

## Phase 0: Technical Spike & Feasibility Proof

**Goal:** Prove the riskiest Windows-native assumptions in a minimal throwaway/isolated spike before building the full app shell.

### Deliverables
- Minimal Rust/Windows spike (under `spikes/win-pip-spike/` or `src-tauri` feature test) proving:
  1. `EnumWindows` filtering (`IsWindowVisible`, `!DWMWA_CLOAKED`, `!WS_EX_TOOLWINDOW`, non-zero bounds, exclude own PID, detect elevated/UIPI process).
  2. **DWM Thumbnail live mirror** into a borderless always-on-top native Win32 `HWND` while the source window (e.g., Notepad/Terminal/VS Code) is **occluded behind Chrome**.
  3. **WGC (`IGraphicsCaptureItemInterop::CreateForWindow`) → D3D11 SwapChain `HWND`** feasibility note & prototype (confirm Win11 `IsBorderRequired(false)` behavior if on Win11).
  4. **Global shortcut registration** (`Ctrl+Shift+Space`) with conflict detection and error reporting.
  5. **Pre-warmed hidden transparent window** show/hide latency check.
- Short decision memo in `docs/PHASE0_SPIKE_NOTES.md` recording:
  - Selected default PiP engine (expected: DWM Thumbnail primary, WGC fallback).
  - Observed CPU/RAM during 1 active PiP.
  - Any driver/Win10/Win11 quirks found.
  - Recommended widget windowing strategy (pooled/overlay vs capped standalone WebView2) based on measured idle RAM per extra webview.

### Technical Pitfalls
- Forgetting `DWMWA_CLOAKED` pulls in invisible UWP/System Settings shells.
- Attempting to capture a minimized window yields frozen/blank frames—verify `IsIconic` handling now.
- Testing only with the source window visible side-by-side misses occlusion bugs.

### Exit Gate
- [ ] Window picker lists clean, real desktop apps (no hidden system ghosts).
- [ ] Floating preview updates live while source window is completely covered by Chrome.
- [ ] Closing or minimizing the source window is detected cleanly without panics.
- [ ] `Ctrl+Shift+Space` conflict behavior is verified and documented.
- [ ] `docs/PHASE0_SPIKE_NOTES.md` confirms rendering + widget host decisions.

---

## Phase 1: Core Foundation & Application Shell

**Goal:** Establish a clean, runnable, well-structured Tauri 2 desktop foundation with Rust-owned SQLite, system tray lifecycle, and minimal design system.

### Deliverables
- Scaffold Tauri 2 + Vue 3 (Composition API) + TypeScript + Tailwind CSS + Pinia + Vue Router + Lucide + Zod.
- Create Rust module layout from `SPEC.md` Section 3:
  - `src-tauri/src/platform/traits.rs` (`WindowEnumerator`, `PipRenderer`, `GlobalShortcutManager`, `SecretStore`, `MonitorProvider`)
  - `src-tauri/src/platform/windows/` stub/wired implementations
  - `src-tauri/src/storage/` (`rusqlite` + embedded migrations covering all 9 tables in `SPEC.md` Section 9)
  - `src-tauri/src/security/` (input validation + Windows Credential Manager wrapper)
  - `src-tauri/src/system/` (tray, lifecycle, clean shutdown)
- Configure least-privilege `src-tauri/capabilities/default.json`.
- Build minimal Main Window shell with navigation (Overview, Window PiP, Widgets, Integrations, Workspaces, Settings) and light/dark/system theme tokens + reduced-motion support.
- System tray menu wired with working: Open Main Window, Pause Background (state flag), Exit KoDesk.
- Closing main window hides to tray (not process exit).
- Add test harnesses: `cargo test`, `Vitest`, `Playwright`.

### Technical Pitfalls
- Do not add `tauri-plugin-sql` to run raw SQL from Vue; keep SQLite strictly in Rust.
- Ensure tray icon double-click and Exit always release mutexes/handles cleanly.
- Keep `src-tauri` Cargo dependencies minimal to avoid slow compile times.

### Exit Gate
- [ ] `npm run tauri dev` launches cleanly with zero Rust warnings or console errors.
- [ ] Settings (theme, launch/tray behavior) persist across full Exit → relaunch via SQLite.
- [ ] Closing main window hides to tray; Exit terminates the process cleanly.
- [ ] `cargo test`, `npm run test` (Vitest), and `npm run typecheck` all pass.
- [ ] Baseline idle RAM and CPU recorded.

---

## Phase 2: Universal Window PiP Engine (Flagship Milestone)

**Goal:** Build the production-quality Universal Window PiP Engine ahead of Launcher and Widgets so the core differentiator is proven end-to-end early.

### Deliverables
- `src-tauri/src/platform/windows/enumerator.rs`: Filtered window list with title, process name, PID, icon handle/bitmap, bounds, monitor ID, `is_minimized`, `is_elevated`.
- `src-tauri/src/capture/manager.rs`: PiP session lifecycle (`start`, `stop`, `stop_all`, `pause/resume`, `focus_source`, `update_bounds`, `set_opacity`, `set_locked`).
- `src-tauri/src/platform/windows/pip_dwm.rs`: Primary Mode A renderer (`DwmRegisterThumbnail` / `DwmUpdateThumbnailProperties`) on borderless always-on-top Win32 `HWND` with `WS_EX_NOACTIVATE` passive option.
- `src-tauri/src/platform/windows/pip_wgc.rs`: Secondary/fallback WGC + D3D11 SwapChain renderer (selectable in settings/per-app pref).
- Thin hover controls overlay (Focus Original, Lock Position, Opacity slider/step, Compact/Expand preset, Close PiP).
- Event hooks / monitor for source window close (`EVENT_OBJECT_DESTROY`), minimize (`IsIconic`), and title/size changes.
- Multi-monitor + mixed-DPI logical coordinate persistence into `pip_preferences` and `recent_targets`.
- Wire **Window PiP** view in Main Window: available windows list, active PiP sessions, recent targets, error/warning badges (minimized, elevated/UIPI, DRM/unsupported).
- Rust unit tests for filtering, aspect-ratio resize math, and monitor clamping.

### Technical Pitfalls
- **Focus stealing:** Hovering/dragging passive PiP should not interrupt typing in Chrome/editor unless the user double-clicks for Mode B (Focus Original).
- **Source resize:** Keep aspect ratio locked when resizing the PiP window; update DWM destination rect dynamically on `WM_SIZE`.
- **Resource leaks:** Always unregister DWM thumbnail / stop WGC capture session / destroy `HWND` on close, source exit, or app shutdown.
- **UIPI:** Catch `SetForegroundWindow` failure on elevated windows and display an honest note.

### Exit Gate
- [ ] User can pick a running window (e.g., Codex / VS Code / Terminal) from the Main Window and spawn a floating PiP above Chrome.
- [ ] Live preview continues updating while the source window is completely covered.
- [ ] Dragging, aspect-ratio resizing, opacity adjustment, lock position, and compact/expand work smoothly.
- [ ] Double-clicking focuses the original app (Mode B).
- [ ] Closing PiP does **not** close the source app.
- [ ] Closing the source app is detected cleanly with zero orphan windows or resource leaks.
- [ ] Minimized, elevated/UIPI, and protected windows show graceful states (no crashes).
- [ ] Multi-monitor / mixed-DPI placement and restart clamping verified.

---

## Phase 3: Radial Launcher

**Goal:** Deliver the fast, cursor-anchored radial launcher summoned via global hotkey and wired to real Phase 2 PiP actions, tray actions, and settings.

### Deliverables
- `src-tauri/src/shortcuts/`: Global shortcut manager with conflict detection, runtime rebinding, and persistence in `shortcuts` table.
- Pre-warmed hidden borderless transparent Tauri window (`src/windows/launcher/`), kept alive for `< 50 ms` open latency.
- Cursor-anchored placement clamped to active monitor work area (`MonitorProvider`).
- Radial UI component:
  - Smooth, subtle open/close transition (`prefers-reduced-motion` aware).
  - Top-level ring: **Window PiP**, **Widgets** (placeholder disabled state until Phase 4 or opens Widgets view), **Workspaces**, **Quick Actions**, **Settings**.
  - Second-level quick pick for **Window PiP** (active/recent/open windows).
  - Full mouse + keyboard navigation (arrows, number keys, Enter, Tab, `Escape`, click-outside dismiss).
- Settings → Global Shortcuts UI with live conflict feedback and fallback suggestions if `Ctrl+Shift+Space` is taken.
- Tray → **Open Launcher** wired.

### Technical Pitfalls
- Windows foreground focus restrictions: ensure showing the launcher gives it keyboard focus reliably so `Escape` and arrows work immediately, and closing restores focus to the previous app.
- Monitor DPI mismatch between cursor physical coords (`GetCursorPos`) and Tauri logical coords—convert using the target monitor's scale factor.

### Exit Gate
- [ ] Pressing `Ctrl+Shift+Space` (or rebound key) opens the launcher near the cursor within `< 50 ms` perceived time.
- [ ] Never clips off-screen at monitor edges or behind the taskbar.
- [ ] Mouse click, keyboard navigation, `Escape`, and blur-dismiss all work reliably.
- [ ] Conflict detection fires if a hotkey is already registered by another app.
- [ ] Summon launcher → select Window PiP → select running app → PiP opens above active app works end-to-end.

---

## Phase 4: Floating Widget Engine (v0.1 MVP Set)

**Goal:** Build the modular widget architecture and ship the **4 distinct v0.1 MVP widgets** inside the `< 150 MB` active memory budget (3 active widgets).

### Deliverables
- Modular widget registry (`src/widgets/registry.ts` + Rust `src-tauri/src/widgets/`):
  - Clean separation of Definition, Instance, Config, Rendering, Lifecycle (`onMount`, `onPause`, `onResume`, `onDispose`), Persistence.
- Memory-budgeted floating host (following Phase 0 recommendation: pooled/overlay host or strictly capped lightweight window model).
- Widget chrome behaviors: drag, resize, pin/always-on-top, opacity, compact/expanded, hide/show, close, DPI-safe monitor clamping, position/size persistence in `widget_instances` / `workspace_items`.
- **4 MVP Widgets:**
  1. **Quick Notes** — debounced SQLite autosave, compact/expanded.
  2. **System Monitor** — CPU, RAM, Disk, Network, Battery (optional); low-frequency Rust collector paused when hidden/paused.
  3. **Focus / Pomodoro Timer** — countdown, focus, and Pomodoro presets in one widget; desktop notification on completion.
  4. **AI Agent Activity** — displays real normalized `IntegrationEvent` feed (shows honest empty state *"No active integrations"* until Phase 5).
- Wire **Widgets** view in Main Window, **Radial Launcher → Widgets**, and **Tray → Toggle Widgets**.
- Vitest tests for registry, config validation, timer state machine, and lifecycle pausing.

### Technical Pitfalls
- Avoid polling system metrics per widget instance—collect once centrally in Rust and emit only when visible widgets subscribe.
- Do not let hidden/paused widgets keep `setInterval` timers running.
- Check RSS RAM with 3 widgets open before marking this phase done.

### Exit Gate
- [ ] All 4 MVP widgets can be added, moved, resized, configured, hidden, restored, and closed.
- [ ] Positions, sizes, opacity, and content (notes/timer preset) persist across restart.
- [ ] Pause Background stops System Monitor sampling and reduces CPU to near zero.
- [ ] Total KoDesk RSS with 3 active widgets is measured and within `< 150 MB` target (or deviation documented & fixed).
- [ ] No overlapping placeholder/deferred widgets leaked into v0.1.

---

## Phase 5: Developer & AI Agent Integrations

**Goal:** Deliver honest, observable Tier 1 & Tier 2 developer signals wired into the AI Agent Activity widget and Integrations view.

### Deliverables
- `src-tauri/src/integrations/traits.rs` & event bus emitting normalized `IntegrationEvent` records.
- **Tier 1 Universal Adapter** (`process_tracker.rs`):
  - Tracks running state, window title, CPU/RAM, and provides one-click **Focus** or **Open PiP** for: Codex, VS Code, Cursor, Claude Code, OpenCode, JetBrains IDEs, Windows Terminal, PowerShell.
- **Tier 2 Local Signal Adapters:**
  - **Git Repo Watcher** (`git_watcher.rs`): watches user-configured repo paths via `notify`, reports real branch, dirty/staged file counts, and recent changed files (read-only; never executes arbitrary user commands).
  - **Local Agent Log / Hook Watcher** (`agent_log_watcher.rs`): supports documented local session logs/hooks (e.g., Claude Code / Codex local artifacts where present on disk) with safe path allowlisting and graceful "not detected" state.
- Integrations view in Main Window: adapter list, status, watched repo path picker, permissions/troubleshooting info.
- Optional completion/error desktop notifications (respecting quiet/paused mode).
- Strict unit tests verifying zero fabricated statuses and clean malformed-log handling.

### Technical Pitfalls
- Filesystem watchers can burst hundreds of events during `npm install` or builds—debounce and ignore `.git/objects`, `node_modules`, `target/`.
- Never fabricate "Working..." or fake % progress when only a process is open; show `active` / `running` with observable facts only.

### Exit Gate
- [ ] Opening VS Code, Terminal, or Codex is detected automatically via Tier 1 with one-click PiP launch.
- [ ] Editing a file in a watched Git repo updates the AI Agent Activity widget with real branch & changed files.
- [ ] If an agent log/hook file is absent or malformed, UI reports `unknown`/`not detected` honestly without errors.
- [ ] Debouncing prevents CPU spikes during builds/`git checkout`.
- [ ] Zero fabricated data anywhere in code or UI.

---

## Phase 6: Workspaces & Multi-Monitor Layouts

**Goal:** Let users save, switch, and recover complete desktop widget and PiP preference layouts across monitors and DPI scales.

### Deliverables
- Rust workspace repository & switcher (`src-tauri/src/storage/workspaces.rs`).
- Seeded v0.1 presets: **Development**, **Focus**, **General**.
- Full CRUD for custom workspaces (create, rename, duplicate, save current layout, delete).
- Snapshot & restore: widget instances, visibility, logical coordinates, sizes, opacity, monitor IDs, and PiP preferences.
- Monitor topology change listener: if a secondary monitor is disconnected or scaling changes, safely re-clamp windows to the primary monitor work area.
- Wire **Workspaces** view in Main Window, **Radial Launcher → Workspaces**, and **Tray → Switch Workspace**.

### Technical Pitfalls
- Switching workspaces rapidly must serialize transitions to avoid overlapping show/hide races or orphan widget windows.
- Store coordinates normalized/logical per monitor ID, not raw global physical pixels.

### Exit Gate
- [ ] Switching between `Development`, `Focus`, and `General` reliably toggles and positions widgets.
- [ ] Custom workspace persists across app restarts.
- [ ] Simulated or real monitor disconnect/DPI change recovers windows onto the primary monitor (never lost off-screen).
- [ ] Tray submenu and Radial Launcher switch workspaces in one click.

---

## Phase 7: Polish, Security Audit & Windows Beta Release

**Goal:** Harden performance, security, accessibility, packaging, and documentation for a stable Windows 10/11 beta.

### Deliverables
- **Performance pass:** Profile idle CPU (`< 1%`), idle RAM, 3-widget RAM (`< 150 MB`), 2–3 simultaneous PiP sessions, and launcher open latency (`< 50 ms`). Fix any leaks or hot loops.
- **UI/UX & Accessibility pass:** Keyboard navigation audit, visible focus rings, light/dark WCAG AA contrast, `prefers-reduced-motion`, consistent empty/loading/error states across all views.
- **Security audit:**
  - Verify Tauri 2 capabilities are strictly least-privilege per window.
  - Verify no raw SQL, shell exec, or unvalidated IPC paths exist.
  - Verify no captured frames or secrets touch disk plaintext or network.
- **Packaging & Installer:**
  - Configure Windows NSIS / MSI bundle in `tauri.conf.json`.
  - Test clean install, first launch, optional launch-at-startup, upgrade/uninstall cleanup.
- **Final Verification & Docs:**
  - Run full `cargo test`, `Vitest`, `Playwright`, `typecheck`, lint.
  - Execute full Windows 10/11 acceptance checklist from `SPEC.md`.
  - Write `README.md` (build/run/install instructions), `docs/KNOWN_LIMITATIONS.md`, and `docs/ARCHITECTURE.md`.

### Exit Gate
- [ ] All automated tests, type checks, and lint checks pass cleanly.
- [ ] Clean installer builds and installs/runs/uninstalls cleanly on Windows 10/11.
- [ ] All performance targets met or explicitly documented with root cause.
- [ ] Zero P0/P1 bugs open; security checklist signed off.

---

## Post-v0.1 Backlog (v0.2+)

Explicitly deferred until v0.1 beta ships cleanly:
- **Deferred Widgets:** Digital Clock/Date, Calendar, Task List/Checklist, Clipboard Utility, Localhost Shortcut Manager, Media Controls, Audio Device Info, standalone Git/Terminal/IDE cards.
- **Tier 3 Integrations:** Official IDE extensions, vendor local APIs/MCP integrations.
- **Mode C — Interactive PiP:** R&D into forwarding mouse/keyboard input to captured windows (handling DPI mapping, focus, and UIPI).
- **macOS Backend:** Implement `platform/macos/` using `ScreenCaptureKit`, Accessibility APIs, and Keychain.
- **Auto-updater & signed releases.**
