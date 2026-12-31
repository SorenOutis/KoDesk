# Known Limitations (v0.1.0)

1. **Minimized source windows:** Windows suspends live frame updates for minimized windows. KoDesk detects `IsIconic(hwnd)` and flags the session so users can restore the source window to resume live mirroring.
2. **DRM / Protected content:** Windows blocks capture of DRM-protected surfaces (e.g., certain streaming players or secure desktops). KoDesk never attempts to bypass OS content protection.
3. **Elevated (Administrator / UIPI) windows:** When KoDesk runs non-elevated, Windows UIPI blocks `SetForegroundWindow` (Mode B Focus) and input injection against elevated windows such as Task Manager or Admin terminals. KoDesk flags these as `Elevated` in the window picker.
4. **WGC capture border on Windows 10:** On Windows 10 22H2 (`Build 19045`), `GraphicsCaptureSession.IsBorderRequired` is unavailable, so WGC cannot hide its yellow border. KoDesk uses **DWM Thumbnail API** as the primary Mode A engine to avoid this border.
5. **Mode C (Interactive PiP):** Forwarding mouse and keyboard events into a mirrored window is intentionally deferred to post-v1 R&D.
6. **Multi-window WebView2 widgets:** Standalone floating widget windows each host a WebView2 view; keep active widgets minimal on low-RAM machines. A future release may consolidate lightweight widgets into a single per-monitor click-through overlay host.
7. **Tier 2 local agent signals:** Local session watchers only report verifiable file presence and timestamps from documented directories (`~/.claude/projects`, `~/.codex`)—never internal task state or fabricated completion percentages.
8. **macOS support:** Architecture seams exist in `src-tauri/src/platform/traits.rs`, but v0.1 ships Windows 10/11 only.
9. **Occluded browser video pauses or turns black while audio continues:** Chrome, Edge, Opera, and Firefox pause video rendering when a browser window is fully covered behind another window. KoDesk can only mirror what the browser actually draws.
   - **Chrome / Edge / Opera (recommended CLI flags — more reliable than `chrome://flags`):** Close the browser completely (check Task Manager for leftover background processes), then launch it with:
     ```text
     --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows --disable-background-timer-throttling --disable-renderer-backgrounding
     ```
     **Important:** On Windows, the **pinned Taskbar icon** is its own separate `.lnk` file (`%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\`). Run [`scripts/patch-browser-shortcuts.ps1`](file:///D:/KoDesk/scripts/patch-browser-shortcuts.ps1) to idempotently update Desktop, Start Menu, and pinned Taskbar shortcuts together.
   - **Firefox:** Open `about:config` and set `widget.windows.window_occlusion_tracking.enabled` to `false`.
   - **Note on DRM:** Protected streaming sites (Netflix, Prime Video, etc.) may appear black intentionally due to OS/browser content protection; KoDesk does not attempt to bypass DRM.
