# KoDesk — Master Product & Architecture Specification (v1.0 Build-Ready)

> **Status:** Revised & tightened for implementation  
> **Scope:** v0.1 MVP (Windows 10 / 11) with clean architectural seams for v0.2+ and macOS  
> **Source Vision:** Revised from initial `KoDesk.md.txt` draft to resolve rendering architecture, memory budget, MVP scope, and Windows-specific edge cases.

---

## 1. Product Vision & Pillars

KoDesk is an independent, minimalist, Windows-first desktop companion that puts important windows, lightweight tools, and developer signals within immediate reach—without constant Alt+Tab switching.

**Core promise:** *Everything important, within reach.*  
**Flagship scenario:** *Open Codex. Keep ChatGPT in front. Watch Codex work in a floating PiP window. Never interrupt your workflow.*

KoDesk must remain an independent product (not a feature of Synra or any other project).

### Primary Product Pillars (in priority order)

1. **Universal Window Picture-in-Picture (PiP Engine)** — flagship differentiator.
2. **Radial Launcher** — instant global-shortcut entry point.
3. **Floating Desktop Widgets** — modular, low-memory utilities (4 distinct widgets in v0.1).
4. **Developer & AI Agent Integrations** — honest, tiered local signals (no fabricated data).
5. **Workspaces & Layout Management** — monitor-aware layout persistence and switching.
6. **System Tray & Background Operation** — quiet, local-first resident utility.

---

## 2. Target Platform & Design Philosophy

### Platform Targets
- **Phase 1 (v0.1 – v1.0):** Windows 10 (1903+) and Windows 11 (x64).
- **Phase 2 (Future):** macOS (via isolated platform backend using `ScreenCaptureKit`).

### Design Philosophy
Minimalist, high-craft desktop utility inspired by Apple HIG, Linear, Raycast, Things 3, and Arc—adapted cleanly to Windows desktop conventions without copying any existing product.

- **Do:** Clean typography, restrained shadows, generous spacing, subtle purposeful motion, balanced light & dark themes, crisp Lucide iconography, `prefers-reduced-motion` support.
- **Avoid:** Excessive gradients, heavy glassmorphism, neon accents, generic AI dashboard clutter, overly rounded cards everywhere, gratuitous animations.

---

## 3. Technology Stack & Architecture Boundaries

### Stack
| Layer | Technology |
| :--- | :--- |
| Desktop shell | **Tauri 2** |
| Native layer | **Rust** (`windows` crate for Win32 / DWM / WGC / D3D11) |
| Frontend UI | **Vue 3** (Composition API) + **TypeScript** |
| Styling | **Tailwind CSS** + CSS custom properties (design tokens) |
| State / Routing | **Pinia** + **Vue Router** |
| Icons / Validation | **Lucide Icons** + **Zod** |
| Local database | **SQLite via Rust (`rusqlite`)** with embedded versioned migrations |
| Secrets | **Windows Credential Manager** (via Rust `keyring` / Win32 Cred API) |
| Testing | **Rust `cargo test`**, **Vitest**, **Playwright**, plus Windows native checklist |

### Strict Layer Boundaries
- **Vue handles UI only.** All window enumeration, capture, rendering, shortcuts, SQLite access, filesystem watching, and credential storage live in Rust.
- **Never expose raw SQL to the frontend.** Every database read/write flows through typed Tauri commands validated with Zod (frontend) and Rust structs/validators (backend).
- **Platform isolation via Rust traits:** Define platform-agnostic interfaces so `src-tauri/src/platform/windows/` can later sit beside `src-tauri/src/platform/macos/`:
  - `WindowEnumerator`
  - `PipRenderer`
  - `GlobalShortcutManager`
  - `SecretStore`
  - `MonitorProvider`

### Security & Privacy (Local-First)
- No mandatory user account, cloud backend, or telemetry in v0.1.
- No automatic upload or disk persistence of captured window frames.
- Least-privilege Tauri 2 capabilities (`capabilities/default.json` scoped per window label).
- No arbitrary shell execution or unrestricted filesystem commands exposed via IPC.
- Third-party widget code execution is explicitly **out of scope** for v0.1.
- Users must always be able to see and immediately terminate any active PiP session.

### Directory Layout
```text
KoDesk/
├── docs/
│   ├── SPEC.md
│   └── IMPLEMENTATION_PLAN.md
├── src/                        # Vue 3 + TypeScript frontend
│   ├── assets/
│   ├── components/             # Shared UI primitives
│   ├── composables/
│   ├── layouts/
│   ├── services/               # Typed Tauri IPC wrappers + Zod schemas
│   ├── stores/                 # Pinia stores
│   ├── styles/                 # Design tokens, light/dark themes
│   ├── types/
│   ├── utils/
│   ├── views/                  # Overview, WindowPiP, Widgets, Integrations, Workspaces, Settings
│   ├── windows/                # Entrypoints for Launcher & Widget windows
│   └── widgets/                # Registry + 4 MVP widgets
└── src-tauri/
    └── src/
        ├── commands/           # Typed Tauri commands
        ├── capture/            # PiP session lifecycle & renderer abstraction
        ├── platform/
        │   ├── traits.rs
        │   └── windows/        # Win32 enum, DWM thumbnail, WGC+D3D11, DPI, UIPI
        ├── widgets/            # Widget instance state & window pooling
        ├── shortcuts/          # Global shortcut manager + conflict detection
        ├── integrations/       # Adapter trait, event bus, Tier 1 & Tier 2 adapters
        ├── storage/            # rusqlite connection, migrations, repositories
        ├── system/             # Tray, startup, monitor watcher, lifecycle
        └── security/           # Input validation, Credential Manager wrapper
```

---

## 4. Flagship Feature: Universal Window PiP Engine

### 4.1 Objective
Allow users to select any capturable open application window and mirror it inside a floating, always-on-top mini-player while the source window continues running behind other applications.

### 4.2 Rendering Architecture (Resolved)
**Hard rule:** Never stream frames as base64 or raw pixel buffers over Tauri IPC into WebView2.

Live PiP previews render directly on a **native Win32 borderless `HWND`**:

1. **Primary Mode A Engine — DWM Thumbnail API (`DwmRegisterThumbnail` / `DwmUpdateThumbnailProperties`)**
   - Default for live mirroring.
   - Zero-copy, compositor-native, near-zero CPU/GPU overhead.
   - **No yellow capture border** on Windows 10 or Windows 11.
   - Mirrors occluded (covered) windows reliably as long as they are not minimized.
2. **Secondary / Fallback Engine — Windows Graphics Capture (`Windows.Graphics.Capture` + `IGraphicsCaptureItemInterop::CreateForWindow`) → Direct3D 11 / DXGI SwapChain `HWND`**
   - Used when DWM Thumbnail is unsuitable or when pixel-level features (cropping, rounding, snapshots, effects) are requested.
   - On Windows 11 21H2+, request `IsBorderRequired(false)` where permitted by OS policy.
   - On Windows 10 or restricted builds, respect the OS capture border and indicator—never bypass Windows security indicators.
3. **Controls Chrome**
   - Lightweight hover-only overlay (native Win32/Direct2D layered overlay or tightly synced transparent child window) showing Pin/Lock, Opacity, Compact/Expand, Focus Original, and Close PiP.
   - Controls stay hidden during passive viewing.

### 4.3 Window Enumeration & Filtering
Raw `EnumWindows` returns dozens of invisible system/UWP helper windows. Filter candidates strictly:
- `IsWindowVisible(hwnd) == true`
- Not cloaked: `DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED)` == `0`
- Exclude tool windows (`WS_EX_TOOLWINDOW`) unless explicitly marked as an app window (`WS_EX_APPWINDOW`)
- Non-empty window title (or known process icon/name fallback)
- Non-zero window bounds (`rect.right > rect.left && rect.bottom > rect.top`)
- Exclude KoDesk's own process ID (`GetWindowThreadProcessId` != current PID)
- Flag elevated (Administrator) processes so the UI can warn about UIPI limits before selection.

### 4.4 PiP Window Behaviors & Modes
- **Mode A — Live Mirror (v0.1 primary):** Live visual output of source window.
- **Mode B — Focus Original (v0.1):** Double-click preview or click Focus control to bring the original window to the foreground (restore if minimized).
- **Mode C — Interactive PiP (Deferred to post-v1):** Forwarding mouse/keyboard events into the source window is a separate R&D track due to focus, coordinate mapping, and UIPI constraints.

Required v0.1 PiP controls:
- Always-on-top floating window.
- Drag anywhere on surface; lock/unlock position toggle.
- Aspect-ratio-preserving resize; compact and expanded size presets.
- Adjustable opacity (where supported).
- Optional minimal border/title bar on hover.
- Hide/show toggle via global shortcut or tray.
- Close PiP **without** closing the source application.
- Restore previous position across restarts (clamped to available monitors).
- Passive non-stealing behavior (`WS_EX_NOACTIVATE` where appropriate so hovering/dragging does not steal keyboard focus from Chrome/editor).

### 4.5 Capture & OS Limitations (Must Handle Gracefully)
- **Minimized windows:** Windows suspends rendering for minimized windows. Detect `IsIconic(hwnd)` and show a clean inline state (*"Window is minimized — restore to resume live preview"* with a **Restore Window** button).
- **DRM / protected content:** Show a clear unsupported-content message; never attempt bypasses.
- **Elevated (UIPI) windows:** A non-elevated KoDesk cannot send `SetForegroundWindow` (Mode B) reliably to Admin windows or inject input (Mode C). Surface a clear permission note in the UI.
- **Closed source window:** Detect via `IsWindow(hwnd)` / `WinEventHook` (`EVENT_OBJECT_DESTROY`), release DWM/WGC/D3D11 resources immediately, and cleanly show *"Window closed"* or auto-dismiss per user preference.
- **Secure desktop / UAC / GPU reset:** Catch device loss and capture session errors without crashing the app; allow one-click retry.

---

## 5. Radial Launcher

### 5.1 Activation & Performance
- Customizable global shortcut. Default: **`Ctrl + Shift + Space`**.
- **Conflict detection:** On registration, detect OS/app shortcut collisions (e.g., VS Code parameter hints or IME toggles) and prompt the user to pick an alternative or override if supported.
- **Speed target:** Pre-warmed hidden borderless transparent window shown on shortcut press (`< 50 ms` perceived open time). Never cold-create the WebView2 window on every keypress.

### 5.2 Placement & Interaction
- Anchor centered at the current cursor position, clamped to the active monitor's **work area** so rings are never clipped off-screen or behind the taskbar.
- Support mouse hover/click, keyboard navigation (arrow keys / number keys / Tab / Enter), and `Escape` or focus loss to dismiss.
- Subtle open/close transitions respecting `prefers-reduced-motion`.

### 5.3 Top-Level Categories (Lean)
1. **Window PiP** (active/recent/pick window)
2. **Widgets** (toggle/add MVP widgets)
3. **Workspaces** (switch saved layout)
4. **Quick Actions** (hide/show all PiP, pause background)
5. **Settings / Main Window**

---

## 6. Floating Desktop Widget Engine

### 6.1 Memory Budget & Windowing Strategy
Each standalone Tauri `WebviewWindow` consumes ~30–60 MB of WebView2 renderer RAM. To protect low idle memory:
- **Memory budget target:** **`< 150 MB` total RSS** with **3 active widgets** open (excluding OS-shared runtime overhead where measured separately; document exact measurement methodology in Phase 7).
- **Strategy:** Support a **pooled or single per-monitor transparent overlay host** for lightweight widgets (preferred when click-through/region hit-testing passes Phase 0/4 verification), or strictly cap standalone WebView2 widget windows and share/lazy-destroy hidden ones. Do not blindly spawn 8+ separate WebView2 processes.

### 6.2 Modular Widget Architecture
Separate six concerns cleanly:
1. **Widget Definition** (`id`, `name`, `category`, `defaultSize`, `minSize`, `capabilities`)
2. **Widget Instance** (runtime `instanceId`, `widgetId`, `workspaceId`, `visible`, `pinned`)
3. **Widget Configuration** (validated JSON schema per widget)
4. **Widget Rendering** (Vue component mounted in widget host)
5. **Widget Lifecycle** (`onMount`, `onPause`, `onResume`, `onDispose` — paused widgets stop timers/listeners)
6. **Widget Persistence** (position, size, monitor ID, logical coordinates, opacity, config in SQLite)

### 6.3 Scope Split: v0.1 MVP vs v0.2+

**v0.1 MVP — 4 Distinct, High-Value Widgets:**
1. **Quick Notes** — fast scratchpad with local autosave.
2. **System Monitor** — CPU, RAM, Disk, Network activity, Battery (when present), event-driven/low-frequency sampling paused when hidden.
3. **Focus / Pomodoro Timer** — combines countdown, focus session, and Pomodoro presets in one cohesive widget.
4. **AI Agent Activity** — displays real Tier 1 & Tier 2 signals from Developer Integrations (never fabricated status).

**Deferred to v0.2+ (Avoid v0.1 bloat & overlap):**
- Standalone Digital Clock / Date & Time
- Calendar
- Task List / Quick Checklist
- Clipboard Utility
- Git Activity standalone card (exposed via AI Agent Activity / Integrations first in v0.1)
- Localhost Shortcut Manager
- Media Controls & Audio Device Info
- Standalone Terminal / IDE Shortcut widgets (handled by Radial Launcher first)

---

## 7. Developer & AI Agent Integrations

### 7.1 Strict Honesty Rule
Only surface information backed by an observable process, window, git repository, log file, or documented local hook. **Never fabricate progress percentages, fake tasks, or unverified "completed" states.**

### 7.2 Three-Tier Capability Model
| Tier | Mechanism | Examples | Target |
| :--- | :--- | :--- | :--- |
| **Tier 1 (Universal)** | Process running state, window title, CPU/RAM, one-click Focus & PiP | Codex, VS Code, Cursor, Claude Code, OpenCode, JetBrains IDEs, Windows Terminal, PowerShell | v0.1 |
| **Tier 2 (Local Signals)** | Filesystem watcher (`notify`) + Git status/diff (`git2` or read-only git inspection), documented local agent hooks/session log parsers | Git repositories, Claude Code / Codex local session logs where present | v0.1 (Git + 1–2 log/hook adapters) |
| **Tier 3 (Official APIs)** | Vendor extensions, local MCP/RPC APIs | IDE plugins, official agent APIs | v0.2+ |

### 7.3 Normalized Event Format
Each adapter implements a common Rust trait and emits normalized `IntegrationEvent` records:
```ts
interface IntegrationEvent {
  id: string;
  adapterId: string;
  sourceName: string;          // e.g., "Claude Code", "Git", "VS Code"
  tier: 1 | 2 | 3;
  status: 'idle' | 'active' | 'waiting' | 'error' | 'exited' | 'unknown';
  summary: string;             // Observable fact only (e.g., "3 modified files")
  changedFiles?: string[];
  timestamp: string;           // ISO-8601
}
```

---

## 8. Workspaces, System Tray & Main Window

### 8.1 Workspaces
- **v0.1 presets:** `Development`, `Focus`, `General` (+ custom user workspaces).
- Stores: widget instances, positions, sizes, opacity, visibility, PiP preferences, and monitor metadata.
- **Monitor & DPI resilience:** Persist `monitor_id` + logical coordinates (DPI-independent, relative to monitor origin/work area). If a monitor is disconnected or scaling changes, clamp safely to the primary monitor work area. Do not promise moving arbitrary third-party native windows across Windows virtual desktops.

### 8.2 System Tray & Lifecycle
- Closing the main window hides it to the system tray (configurable in Settings).
- Tray menu actions:
  - Open Launcher
  - Toggle Widgets
  - Toggle PiP Windows
  - Switch Workspace (submenu)
  - Open Main Window / Settings
  - Pause Background Features
  - Exit KoDesk (guaranteed clean shutdown releasing all hooks, capture sessions, and SQLite handles)

### 8.3 Main Application Window
The main window is for configuration and management—not the primary daily surface.
Navigation items:
1. **Overview** — active PiP sessions, active widgets, current workspace, integration statuses, quick actions (no vanity analytics charts).
2. **Window PiP** — open capturable windows, active sessions, recent targets, engine & default PiP prefs.
3. **Widgets** — installed MVP widgets, active instances, per-widget config.
4. **Integrations** — Tier 1/2 adapters, connection state, watched repo paths, troubleshooting info.
5. **Workspaces** — create, duplicate, rename, delete, switch presets.
6. **Settings** — General, Appearance (Light/Dark/System, Reduced Motion), Global Shortcuts, PiP Engine, Startup, Notifications, Privacy, About.

---

## 9. SQLite Database Schema (Rust-Owned)

Owned exclusively by `src-tauri/src/storage/` using `rusqlite` and embedded migrations.

| Table | Purpose |
| :--- | :--- |
| `schema_migrations` | Applied migration version tracking |
| `app_settings` | Key/value typed JSON settings (theme, launch on startup, tray behavior, default PiP engine) |
| `shortcuts` | Global shortcut bindings, action IDs, enabled flag |
| `widget_instances` | Instance ID, widget definition ID, JSON config, visibility, pinned state |
| `workspaces` | Workspace ID, name, is_preset, is_active, timestamps |
| `workspace_items` | Per-workspace layout: target type (`widget`/`pip`), target ref, `monitor_id`, logical `x, y, width, height`, opacity, locked, visible |
| `pip_preferences` | Per-app/title-pattern defaults (engine preference, compact size, opacity, auto-focus) |
| `integration_configs` | Adapter ID, enabled flag, non-secret JSON config (e.g., watched repo paths) |
| `recent_targets` | Recently PiP'd apps/windows (process name, title hint, last_used_at) |

Sensitive values (future API keys/tokens) are stored in **Windows Credential Manager**, never in SQLite plaintext.

---

## 10. Testing & Quality Strategy

Clear separation of test layers:

| Layer | Tooling | What It Covers |
| :--- | :--- | :--- |
| Rust unit tests | `cargo test` | Window filtering logic, coordinate clamping/DPI math, SQLite migrations & CRUD, shortcut parser, integration event normalization |
| Frontend unit tests | `Vitest` | Pinia stores, Zod IPC schemas, widget lifecycle/config, timer logic, launcher keyboard nav |
| UI E2E tests | `Playwright` | Main window navigation, settings persistence, widget config forms, empty/error states |
| Native Windows checklist | Manual + spike harness | DWM/WGC capture while occluded, minimized/closed/DRM/UIPI behavior, mixed-DPI & multi-monitor unplug, global shortcut conflict, idle RAM/CPU |

A feature is **not complete** just because its UI compiles—it must pass its real desktop behavior check.

---

## 11. Performance & Accessibility Targets

- **Idle CPU (no active PiP, no active animations):** `< 1%` average.
- **Idle RAM (tray + main window closed, 0 widgets):** document baseline in Phase 1; target lean footprint.
- **Active Memory (3 MVP widgets open):** `< 150 MB` total KoDesk RSS target (measured in Phase 4 & 7).
- **Radial Launcher open latency:** `< 50 ms` perceived show time from global hotkey press.
- **Accessibility:** Keyboard navigation on all interactive UIs, visible focus rings, WCAG AA contrast in light & dark themes, ARIA labels, logical tab order, `prefers-reduced-motion` respected.
