# KoDesk — Phase 0 Technical Spike Notes

> **Date:** 2026-12-31  
> **Host OS:** Windows 10 Pro 22H2 (Build 19045)  
> **Toolchain:** `rustc 1.101.0` / `cargo 1.101.0` (`D:\.rustup`, `D:\.cargo`), MSVC v143 `14.44.35207` (`D:\VSBuildTools`), Windows 10 SDK `10.0.19041.0`  
> **Spike crate:** [win-pip-spike](file:///D:/KoDesk/spikes/win-pip-spike/Cargo.toml)

---

## Measured Results (`cargo test && cargo run -- --check`)

- **Compiler / Warnings:** Clean build (`0` errors, `0` warnings).
- **Unit tests (`filter.rs`):** `6 passed; 0 failed` (`0.00s`).
  - Covers invisible/cloaked rejection, `WS_EX_TOOLWINDOW` vs `WS_EX_APPWINDOW`, own-PID/empty-title/zero-bounds filtering, aspect-ratio fitting, and monitor work-area clamping.

### 1. Window Enumeration & Filtering
`EnumWindows` returned **6 clean desktop windows** with zero cloaked UWP/Shell ghosts:
- `[0] Antigravity.exe (PID 13468, 160x28) [MINIMIZED]`
- `[1] Taskmgr.exe (PID 14012, 160x28) [MINIMIZED, ELEVATED/UIPI]`
- `[2] explorer.exe (PID 7204, 160x28) [MINIMIZED]`
- `[3] notepad.exe (PID 1964, 160x28) [MINIMIZED]`
- `[4] opencode-desktop.exe (PID 14340, 1936x1096)`
- `[5] opera.exe (PID 16504, 1936x1096)`

> **Observation:** Elevated/UIPI detection accurately flagged `Taskmgr.exe` without panics or errors.

### 2. DWM Thumbnail Live Mirror Self-Test
- Target: `[opencode-desktop.exe] OpenCode`
- Result: **OK** — `source=1920x1080`, `pip=420x236` (exact aspect-ratio fit), `minimized=false`.
- Clean teardown verified via `DwmUnregisterThumbnail` on `WM_DESTROY`.
- Spike process RSS (Working Set) during test: **11.63 MB**.

### 3. Windows Graphics Capture (WGC) Probe
- `GraphicsCaptureSession::IsSupported()` = **`true`**
- `IsBorderRequired` property (Win11 21H2+) = **`false`**

> **Decision:** Confirmed **DWM Thumbnail API** as the **primary Mode A PiP engine** on Windows. On Windows 10 22H2, WGC cannot disable its yellow capture border, whereas DWM Thumbnail mirrors smoothly with zero border and near-zero CPU/RAM overhead. Keep WGC + D3D11 SwapChain strictly as a secondary/fallback engine for pixel-access features.

### 4. Global Shortcut Probe (`Ctrl+Shift+Space`)
- Result: **OK** — registered with `MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT` + `VK_SPACE` and unregistered cleanly (no conflict on this machine).
- Phase 3 will still surface Win32 error `1409` (`ERROR_HOTKEY_ALREADY_REGISTERED`) conflict warnings for users with VS Code or IME bindings.

### 5. Pre-warmed Transparent Window Show Latency
- 5 consecutive show/position/hide cycles:
  - **min:** `0.418 ms`
  - **avg:** `0.466 ms`
  - **max:** `0.532 ms`
- Far below the `< 50 ms` perceived-latency target for the Radial Launcher.

---

## Locked-In Architectural Decisions for Phase 1–4

1. **Primary PiP Renderer:** Native Win32 borderless always-on-top `HWND` + **DWM Thumbnail API** (`WS_EX_NOACTIVATE` passive option, `WM_NCHITTEST` drag, double-click Mode B focus).
2. **Secondary PiP Renderer:** WGC + D3D11 SwapChain (Phase 2 fallback, respecting Win10 border limitations).
3. **Widget Hosting Strategy (Phase 4):** Because native Win32/DWM uses only `~11.6 MB` RSS while each extra WebView2 renderer adds `~30–60 MB`, **use a single pooled/overlay WebView2 host for lightweight widgets** (or strictly cap standalone widget WebView2 instances) to stay comfortably under the `< 150 MB` active budget.
4. **Drive D Storage Hygiene:** Always build with `RUSTUP_HOME=D:\.rustup` and `CARGO_HOME=D:\.cargo` so Drive C remains untouched.

---

## Phase 0 Exit Gate Status

- [x] Filtered window picker lists clean desktop apps (no cloaked ghosts).
- [x] DWM Thumbnail registers, queries real source size, renders aspect-fit, and tears down cleanly.
- [x] Elevated/UIPI and minimized states detected gracefully.
- [x] WGC runtime capability & `IsBorderRequired` availability confirmed.
- [x] `Ctrl+Shift+Space` global shortcut registration verified.
- [x] Pre-warmed window latency measured (`0.466 ms` avg).
- [x] Native PiP spike RSS measured (`11.63 MB`).
