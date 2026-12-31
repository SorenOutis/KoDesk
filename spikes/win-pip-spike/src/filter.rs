/// Pure window filtering and layout math helpers (platform-agnostic, unit-tested).

pub const WS_EX_TOOLWINDOW_FLAG: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW_FLAG: u32 = 0x0004_0000;

/// Decide whether a top-level window should appear in the KoDesk Window PiP picker.
#[allow(clippy::too_many_arguments)]
pub fn should_include_window(
    visible: bool,
    cloaked: u32,
    ex_style: u32,
    title: &str,
    width: i32,
    height: i32,
    pid: u32,
    self_pid: u32,
) -> bool {
    if !visible {
        return false;
    }
    if cloaked != 0 {
        return false;
    }
    if pid == self_pid {
        return false;
    }
    let is_tool = (ex_style & WS_EX_TOOLWINDOW_FLAG) != 0;
    let is_app = (ex_style & WS_EX_APPWINDOW_FLAG) != 0;
    if is_tool && !is_app {
        return false;
    }
    if title.trim().is_empty() {
        return false;
    }
    if width <= 0 || height <= 0 {
        return false;
    }
    true
}

/// Fit a source rectangle inside a target width while preserving aspect ratio.
pub fn fit_aspect_ratio(src_w: i32, src_h: i32, target_w: i32) -> (i32, i32) {
    let safe_target_w = target_w.max(120);
    if src_w <= 0 || src_h <= 0 {
        return (safe_target_w, (safe_target_w * 9) / 16);
    }
    let ratio = src_h as f64 / src_w as f64;
    let out_h = ((safe_target_w as f64) * ratio).round() as i32;
    (safe_target_w, out_h.max(80))
}

/// Clamp a floating window position so it remains completely inside a monitor work area.
#[allow(clippy::too_many_arguments)]
pub fn clamp_to_work_area(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
) -> (i32, i32) {
    let max_x = (work_right - w).max(work_left);
    let max_y = (work_bottom - h).max(work_top);
    (x.clamp(work_left, max_x), y.clamp(work_top, max_y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invisible_and_cloaked_windows() {
        assert!(!should_include_window(
            false, 0, 0, "Notepad", 800, 600, 100, 1
        ));
        assert!(!should_include_window(
            true, 1, 0, "Settings", 800, 600, 100, 1
        ));
        assert!(!should_include_window(
            true, 2, 0, "ShellHost", 800, 600, 100, 1
        ));
    }

    #[test]
    fn rejects_tool_windows_unless_appwindow_is_set() {
        assert!(!should_include_window(
            true,
            0,
            WS_EX_TOOLWINDOW_FLAG,
            "Floating Tooltip",
            200,
            100,
            100,
            1
        ));
        assert!(should_include_window(
            true,
            0,
            WS_EX_TOOLWINDOW_FLAG | WS_EX_APPWINDOW_FLAG,
            "Custom App Window",
            800,
            600,
            100,
            1
        ));
    }

    #[test]
    fn rejects_self_pid_empty_title_and_zero_bounds() {
        assert!(!should_include_window(true, 0, 0, "KoDesk", 800, 600, 42, 42));
        assert!(!should_include_window(true, 0, 0, "   ", 800, 600, 100, 1));
        assert!(!should_include_window(true, 0, 0, "Tiny", 0, 600, 100, 1));
        assert!(!should_include_window(true, 0, 0, "Tiny", 800, -5, 100, 1));
    }

    #[test]
    fn accepts_normal_desktop_window() {
        assert!(should_include_window(
            true,
            0,
            WS_EX_APPWINDOW_FLAG,
            "Visual Studio Code",
            1280,
            720,
            100,
            1
        ));
    }

    #[test]
    fn fits_aspect_ratio_cleanly() {
        assert_eq!(fit_aspect_ratio(1920, 1080, 420), (420, 236));
        assert_eq!(fit_aspect_ratio(1000, 1000, 300), (300, 300));
        assert_eq!(fit_aspect_ratio(0, 0, 320), (320, 180));
        assert_eq!(fit_aspect_ratio(4000, 100, 320), (320, 80));
    }

    #[test]
    fn clamps_to_work_area_edges() {
        assert_eq!(clamp_to_work_area(-50, -10, 420, 236, 0, 0, 1920, 1040), (0, 0));
        assert_eq!(
            clamp_to_work_area(1800, 950, 420, 236, 0, 0, 1920, 1040),
            (1500, 804)
        );
        assert_eq!(
            clamp_to_work_area(200, 150, 420, 236, 0, 0, 1920, 1040),
            (200, 150)
        );
    }
}
