use std::ffi::c_void;
use std::path::Path;

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, ERROR_ACCESS_DENIED, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow,
    ShowWindow, GWL_EXSTYLE, SW_RESTORE,
};

use crate::platform::traits::{WindowEnumerator, WindowInfo};
use crate::platform::windows::filter::should_include_window;

pub struct Win32WindowEnumerator;

struct EnumState {
    self_pid: u32,
    results: Vec<WindowInfo>,
}

impl WindowEnumerator for Win32WindowEnumerator {
    fn list_windows(&self) -> Vec<WindowInfo> {
        let self_pid = unsafe { GetCurrentProcessId() };
        let mut state = EnumState {
            self_pid,
            results: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(
                Some(enum_windows_proc),
                LPARAM(&mut state as *mut EnumState as isize),
            );
        }
        state.results.sort_by(|a, b| {
            a.is_minimized
                .cmp(&b.is_minimized)
                .then_with(|| a.process_name.to_lowercase().cmp(&b.process_name.to_lowercase()))
        });
        state.results
    }

    fn focus_window(&self, hwnd_raw: isize) -> Result<(), String> {
        unsafe {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err("Source window is no longer open.".to_string());
            }
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if SetForegroundWindow(hwnd).as_bool() {
                Ok(())
            } else {
                Err("Windows blocked bringing this window to the foreground (it may be elevated/UIPI protected).".to_string())
            }
        }
    }
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam.0 as *mut EnumState);

    let visible = IsWindowVisible(hwnd).as_bool();
    if !visible {
        return BOOL(1);
    }

    let mut cloaked: u32 = 0;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut c_void,
        std::mem::size_of::<u32>() as u32,
    );

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let title = read_window_title(hwnd);

    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return BOOL(1);
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));

    if !should_include_window(
        visible,
        cloaked,
        ex_style,
        &title,
        width,
        height,
        pid,
        state.self_pid,
    ) {
        return BOOL(1);
    }

    let is_minimized = IsIconic(hwnd).as_bool();
    let (process_name, is_elevated) = inspect_process(pid);
    let monitor_id = get_monitor_id_for_window(hwnd);

    state.results.push(WindowInfo {
        hwnd: hwnd.0 as isize,
        pid,
        process_name,
        title,
        x: rect.left,
        y: rect.top,
        width,
        height,
        is_minimized,
        is_elevated,
        monitor_id,
    });

    BOOL(1)
}

unsafe fn read_window_title(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize])
}

unsafe fn get_monitor_id_for_window(hwnd: HWND) -> String {
    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info.monitorInfo).as_bool() {
        let end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        return String::from_utf16_lossy(&info.szDevice[..end]);
    }
    "primary".to_string()
}

unsafe fn inspect_process(pid: u32) -> (String, bool) {
    let handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
        Ok(h) => h,
        Err(err) => {
            let elevated = err.code() == ERROR_ACCESS_DENIED.to_hresult();
            return ("<restricted>".to_string(), elevated);
        }
    };

    let mut name_buf = vec![0u16; 260];
    let mut name_len = name_buf.len() as u32;
    let process_name = if QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        PWSTR(name_buf.as_mut_ptr()),
        &mut name_len,
    )
    .is_ok()
    {
        let full = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(full)
    } else {
        "<unknown>".to_string()
    };

    let mut is_elevated = false;
    let mut token = HANDLE::default();
    if OpenProcessToken(handle, TOKEN_QUERY, &mut token).is_ok() {
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        if GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok()
        {
            is_elevated = elevation.TokenIsElevated != 0;
        }
        let _ = CloseHandle(token);
    } else {
        is_elevated = true;
    }

    let _ = CloseHandle(handle);
    (process_name, is_elevated)
}

/// Returns true if the process owning `hwnd_raw` is elevated (Administrator / UIPI).
pub fn is_window_elevated(hwnd_raw: isize) -> bool {
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        if !IsWindow(hwnd).as_bool() {
            return false;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        let (_, elevated) = inspect_process(pid);
        elevated
    }
}
