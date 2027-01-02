# Known Limitations (v0.1.0)

1. **Minimized source windows:** Windows suspends live frame updates for minimized windows. KoDesk automatically restores minimized PiP sources in the background (`ShowWindowAsync(SW_SHOWNOACTIVATE)` + `HWND_BOTTOM`) with retry bounds and a rapid-minimize circuit-breaker so your foreground app keeps focus.
2. **DRM / Protected content:** Windows blocks capture of DRM-protected surfaces (e.g., certain streaming players or secure desktops). KoDesk never attempts to bypass OS content protection.
3. **Elevated (Administrator / UIPI) windows:** When KoDesk runs non-elevated, Windows UIPI blocks hiding, `SetForegroundWindow` (Focus Original), and input injection against elevated windows such as Task Manager or Admin terminals. KoDesk flags these up-front with `Elevated (UIPI)` in the UI.
4. **WGC capture border on Windows 10:** On Windows 10 22H2 (`Build 19045`), `GraphicsCaptureSession.IsBorderRequired` is unavailable, so Windows displays a thin yellow border on WGC-captured windows (browsers and File Explorer). Native Win32/code apps stay on zero-border DWM Thumbnail API. On Windows 11, borderless WGC is supported.
5. **Interactive Mode (supported with OS caveats):**
   - Forwards clicks, double-clicks, hover (`WM_MOUSEMOVE`), wheel scrolling (including nested scrollable containers inside Mode D browsers via `LayeredWheelDispatchGuard`), and deduplicated keyboard input (`WM_CHAR` for printable keys, `WM_KEYDOWN`/`WM_KEYUP` for shortcuts/control keys).
   - Standard Win32 and File Explorer (`DirectUIHWND` / `SysTreeView32`) controls work directly after skipping `CtrlNotifySink` wrappers.
   - `ApplicationFrameHost.exe` (UWP apps like Settings and Calculator) delivers **0 WGC frames** even while visible on Windows 10 22H2, so UWP apps remain on **DWM** and are classified `foreground_required` for input due to Windows' sandboxed `CoreWindow`.
6. **Multi-window WebView2 widgets:** Standalone floating widget windows each host a WebView2 view; keep active widgets minimal on low-RAM machines. A future release may consolidate lightweight widgets into a single per-monitor click-through overlay host.
7. **Tier 2 local agent signals:** Local session watchers only report verifiable file presence and timestamps from documented directories (`~/.claude/projects`, `~/.codex`)—never internal task state or fabricated completion percentages.
8. **macOS support:** Architecture seams exist in `src-tauri/src/platform/traits.rs`, but v0.1 ships Windows 10/11 only.
9. **Occluded browser video & File Explorer rendering:**
   - **WGC + Mode D layered-invisible hide:** Browsers (Chrome, Edge, Opera, Firefox, Brave, Vivaldi, Arc) and File Explorer (`explorer.exe`, including Control Panel) use WGC with Mode D (`WS_EX_LAYERED | WS_EX_TRANSPARENT`, `alpha=1`, `HWND_BOTTOM`, `ITaskbarList::DeleteTab`). Keeping them at full size on-screen at `alpha=1` prevents GPU swap-chain resets, black/frozen browser video, and blank white File Explorer client areas.
   - **Legacy browser occlusion flags (optional):** If a browser still throttles background video when covered, launching with `--disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows --disable-background-timer-throttling --disable-renderer-backgrounding` (via [`scripts/patch-browser-shortcuts.ps1`](file:///D:/KoDesk/scripts/patch-browser-shortcuts.ps1)) disables Chromium occlusion throttling.
   - **Firefox:** Open `about:config` and set `widget.windows.window_occlusion_tracking.enabled` to `false`.
   - **Note on DRM:** Protected streaming sites (Netflix, Prime Video, etc.) may appear black intentionally due to OS/browser content protection; KoDesk does not attempt to bypass DRM.
10. **Fully Hidden Source Window Mode (empirical feasibility results on Windows 10/11):**
    - **`SW_HIDE` is NOT used for live capture:** Tested empirically — calling `SW_HIDE` collapses DWM thumbnail bounds (`386x293` → stale `202x145`), stops live WGC compositing, and alters foreground ownership.
    - **Dual strategy:**
      - **WGC sessions (browsers & File Explorer):** Mode D layered-invisible hide (`WS_EX_LAYERED | WS_EX_TRANSPARENT`, `alpha=1`, `HWND_BOTTOM`, `ITaskbarList::DeleteTab`).
      - **DWM sessions (Notepad, VS Code, Terminal, etc.):** 2px right-bezel anchor `(virtual_right - 2, virtual_top)` (with dual-edge left retry) + `HWND_BOTTOM` + COM `ITaskbarList::DeleteTab(hwnd)`. DWM thumbnails inherit window alpha, so they do not use `alpha=1`.
    - **Input capability classification:**
      - `full_background`: Standard Win32 apps (e.g., Notepad) accept `PostMessageW` mouse/scroll/`WM_CHAR` input without activation.
      - `partial_background`: Chromium/Electron apps (Chrome, Edge, Opera, VS Code) support coordinate-aware nested scrolling in Mode D; some background clicks may still vary by site.
      - `foreground_required`: Elevated/UIPI windows and UWP hosts (`ApplicationFrameHost`, Calculator, Settings) reject background input from non-elevated processes.
    - **Crash safety:** Before hiding any window, KoDesk persists `(hwnd, pid, orig_x, orig_y, orig_w, orig_h, was_maximized, was_minimized, orig_ex_style, used_layered)` into SQLite `hidden_window_recovery` (since release builds use `panic = "abort"`). Records are removed on restore and automatically recovered on KoDesk startup if a prior session aborted.
    - **Event-driven latency (`SetWinEventHook`):** Out-of-context hooks scoped to the source window's `(pid, tid)` trigger immediate state updates on minimize/restore and destroy (~40ms latency); the 250ms `WM_TIMER` remains as a low-overhead safety net.
    - **Taskbar re-assertion:** KoDesk re-asserts `ITaskbarList::DeleteTab` periodically while hidden so apps that recreate their taskbar button stay suppressed.
