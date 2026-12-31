use std::ffi::c_void;
use std::path::Path;

use windows::core::PWSTR;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, BOOL, HWND, LPARAM, RECT,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE,
};

use crate::filter::should_include_window;

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub width: i32,
    pub height: i32,
    pub is_minimized: bool,
    pub is_elevated: bool,
}

struct EnumState {
    self_pid: u32,
    results: Vec<WindowInfo>,
}

pub fn enumerate_capturable_windows() -> Vec<WindowInfo> {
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
    state.results.sort_by(|a, b| a.process_name.cmp(&b.process_name));
    state.results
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

    state.results.push(WindowInfo {
        hwnd: hwnd.0 as isize,
        pid,
        process_name,
        title,
        width,
        height,
        is_minimized,
        is_elevated,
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
    let mut token = windows::Win32::Foundation::HANDLE::default();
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
        // Unable to inspect token usually indicates higher integrity / protected process.
        is_elevated = true;
    }

    let _ = CloseHandle(handle);
    (process_name, is_elevated)
}
