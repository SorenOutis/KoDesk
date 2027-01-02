# KoDesk Compatibility Guide

> Buyer-facing compatibility summary for Windows 10 & Windows 11.

## Supported Operating Systems

| OS | Status | Notes |
|---|---|---|
| **Windows 11 (x64)** | Supported | Borderless WGC capture (`IsBorderRequired = false`) supported for browsers and File Explorer. |
| **Windows 10 22H2 (x64)** | Supported | Uses DWM for native apps and WGC + layered-invisible hide for browsers/File Explorer (Windows 10 shows a thin yellow OS capture border on WGC windows). |
| **macOS / Linux** | Not yet available | Architecture seams exist, but v0.1 ships Windows x64 only. |

---

## Application Compatibility Matrix

| App Category | Examples | Live Mirror | Hidden Mode | Interactive Control |
|---|---|---|---|---|
| **Browsers & Electron** | Chrome, Edge, Opera, Firefox, Brave, Vivaldi, Arc, VS Code | Yes (WGC / DWM) | Yes (Mode D layered-invisible — stays live, no taskbar button) | Yes — clicks, hover, nested scrollable containers (chat popups/comments), deduplicated typing |
| **File Explorer & Control Panel** | Windows Explorer, This PC, Control Panel | Yes (WGC) | Yes (Mode D layered-invisible — prevents blank white client area) | Yes — resolves through `CtrlNotifySink` to `DirectUIHWND` and `SysTreeView32` |
| **Classic Win32 & Dev Tools** | Notepad, Windows Terminal, PowerShell, standard dialogs | Yes (DWM) | Yes (2px virtual-bezel anchor + taskbar suppression) | Yes — full background mouse, wheel, and keyboard forwarding |
| **UWP / WinUI Apps** | Windows Settings, Calculator, Photos, Store, Clock | View-focused (DWM) | Limited (may clamp or stay visible) | Limited — Windows sandboxes `CoreWindow` input (`ForegroundRequired`) |
| **Elevated / Admin Tools** | Task Manager, Regedit, Device Manager, MMC, Admin Terminal | Viewable when elevated | Requires running KoDesk as Admin | Protected by Windows **UIPI** unless KoDesk is also elevated |
| **DRM-Protected Video** | Netflix, Prime Video, protected players | No (black by design) | — | KoDesk respects OS content protection and never bypasses DRM |

---

## Display, DPI & Multi-Monitor Notes
- Works across single and multi-monitor setups with automatic work-area clamping.
- If you encounter pointer offset on laptops using **125% / 150% DPI scaling**, please report your Windows version, display scaling percentage, and target app.

---

## Safety, Privacy & Recovery
- **100% local-first:** No frame streaming over the internet, no telemetry, and SQLite storage lives locally on your machine.
- **Crash recovery:** Before hiding any source window, KoDesk saves its original placement and extended window styles in SQLite (`hidden_window_recovery`). If KoDesk ever closes unexpectedly, stranded windows are automatically restored on the next launch.
- **No accidental app closing:** Pressing `Esc` or closing a PiP window never closes the original application — it restores it cleanly.
