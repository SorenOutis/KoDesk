# KoDesk Architecture

## High-Level Layers

1. **Vue 3 + TypeScript UI (`src/`)**
   - Multi-entry Vite build:
     - `index.html` → Main management & settings window (`main`)
     - `launcher.html` → Pre-warmed transparent Radial Launcher (`launcher`)
     - `widget-host.html` → Floating widget frame (`widget-<id>`)
   - Validates IPC payloads with **Zod** (`src/types/kodesk.ts` + `src/services/ipc.ts`).
   - Zero raw SQL or direct Win32 logic in the frontend.

2. **Tauri 2 Native Core (`src-tauri/src/`)**
   - `platform/traits.rs` — Platform-agnostic traits (`WindowEnumerator`, `MonitorProvider`, `SecretStore`) enabling a future `platform/macos/` backend.
   - `platform/windows/` — Win32 enumeration & filtering (`DWMWA_CLOAKED`, `WS_EX_TOOLWINDOW`, own-PID exclusion, UIPI elevation check), DWM Thumbnail PiP renderer (`pip_dwm.rs`), WGC capability probe (`pip_wgc.rs`), monitor provider, and Windows Credential Manager store.
   - `capture/manager.rs` — Thread-safe PiP session lifecycle emitting `pip://updated` events.
   - `shortcuts/manager.rs` — Dedicated Win32 `RegisterHotKey` message-loop thread with `ERROR_HOTKEY_ALREADY_REGISTERED` (`1409`) conflict detection.
   - `widgets/` — SQLite-backed widget lifecycle manager + central `sysinfo` metrics collector.
   - `integrations/` — Tier 1 universal process tracker + Tier 2 read-only Git porcelain parser & local agent session watcher.
   - `storage/` — Rust-owned `rusqlite` database with embedded versioned schema (`001_initial.sql`).
   - `security/` — Input & absolute directory path validators.
   - `system/tray.rs` — System tray lifecycle and clean shutdown.

## PiP Rendering Pipeline

Live window previews **never** pass through WebView2 or base64 IPC:

```text
Source Window HWND  ──(DwmRegisterThumbnail)──▶  Native Borderless Topmost Win32 HWND
                                                 (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
```

- Zero-copy, compositor-native, near-zero CPU/GPU overhead.
- Works on Windows 10 and Windows 11 with **no yellow capture border**.
- Source occlusion behind Chrome/other apps continues rendering live.
