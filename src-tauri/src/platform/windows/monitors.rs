use windows::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFOEXW,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::platform::traits::{MonitorInfo, MonitorProvider};

pub struct Win32MonitorProvider;

impl MonitorProvider for Win32MonitorProvider {
    fn list_monitors(&self) -> Vec<MonitorInfo> {
        let mut out: Vec<MonitorInfo> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(enum_monitors_proc),
                LPARAM(&mut out as *mut Vec<MonitorInfo> as isize),
            );
        }
        out
    }

    fn monitor_at_cursor(&self) -> Option<MonitorInfo> {
        let (x, y) = self.cursor_position();
        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTOPRIMARY);
            read_monitor_info(hmon)
        }
    }

    fn cursor_position(&self) -> (i32, i32) {
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        (pt.x, pt.y)
    }
}

unsafe extern "system" fn enum_monitors_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
    if let Some(info) = read_monitor_info(hmon) {
        out.push(info);
    }
    BOOL(1)
}

unsafe fn read_monitor_info(hmon: HMONITOR) -> Option<MonitorInfo> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(hmon, &mut info.monitorInfo).as_bool() {
        return None;
    }
    let end = info
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDevice.len());
    let id = String::from_utf16_lossy(&info.szDevice[..end]);
    let rc = info.monitorInfo.rcMonitor;
    let work = info.monitorInfo.rcWork;
    let is_primary = (info.monitorInfo.dwFlags & 1) != 0;

    Some(MonitorInfo {
        name: id.clone(),
        id,
        x: rc.left,
        y: rc.top,
        width: rc.right - rc.left,
        height: rc.bottom - rc.top,
        work_left: work.left,
        work_top: work.top,
        work_right: work.right,
        work_bottom: work.bottom,
        scale_factor: 1.0,
        is_primary,
    })
}

pub fn primary_monitor_work_area() -> (i32, i32, i32, i32) {
    let provider = Win32MonitorProvider;
    let monitors = provider.list_monitors();
    if let Some(m) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) {
        (m.work_left, m.work_top, m.work_right, m.work_bottom)
    } else {
        (0, 0, 1920, 1040)
    }
}
