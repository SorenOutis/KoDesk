use std::time::Instant;

use windows::core::{w, HSTRING};
use windows::Foundation::Metadata::ApiInformation;
use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::Foundation::{GetLastError, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub struct WgcProbeResult {
    pub is_supported: bool,
    pub has_is_border_required: bool,
}

pub fn probe_wgc() -> WgcProbeResult {
    let is_supported = GraphicsCaptureSession::IsSupported().unwrap_or(false);
    let class_name = HSTRING::from("Windows.Graphics.Capture.GraphicsCaptureSession");
    let prop_name = HSTRING::from("IsBorderRequired");
    let has_is_border_required =
        ApiInformation::IsPropertyPresent(&class_name, &prop_name).unwrap_or(false);

    WgcProbeResult {
        is_supported,
        has_is_border_required,
    }
}

pub fn probe_global_shortcut() -> Result<(), u32> {
    unsafe {
        if RegisterHotKey(
            None,
            1,
            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
            VK_SPACE.0 as u32,
        )
        .is_ok()
        {
            let _ = UnregisterHotKey(None, 1);
            Ok(())
        } else {
            Err(GetLastError().0)
        }
    }
}

pub struct LatencyStats {
    pub min_ms: f64,
    pub avg_ms: f64,
    pub max_ms: f64,
}

pub fn probe_prewarmed_window_latency() -> windows::core::Result<LatencyStats> {
    unsafe extern "system" fn wnd_proc(
        hwnd: windows::Win32::Foundation::HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let class_name = w!("KoDeskPhase0LatencyProbe");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("KoDesk Latency Probe"),
            WS_POPUP,
            100,
            100,
            320,
            320,
            None,
            None,
            hinstance,
            None,
        )?;
        let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), 220, LWA_ALPHA);

        let mut samples = Vec::with_capacity(5);
        for i in 0..5 {
            let start = Instant::now();
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                200 + i * 10,
                200 + i * 10,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            samples.push(elapsed_ms);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }

        let _ = DestroyWindow(hwnd);

        let min_ms = samples.iter().copied().fold(f64::INFINITY, f64::min);
        let max_ms = samples.iter().copied().fold(0.0f64, f64::max);
        let avg_ms = samples.iter().sum::<f64>() / samples.len() as f64;
        Ok(LatencyStats {
            min_ms,
            avg_ms,
            max_ms,
        })
    }
}

pub fn current_rss_mb() -> f64 {
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb).as_bool() {
            pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}
