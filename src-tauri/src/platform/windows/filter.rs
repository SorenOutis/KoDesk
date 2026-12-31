pub const WS_EX_TOOLWINDOW_FLAG: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW_FLAG: u32 = 0x0004_0000;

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
    if !visible || cloaked != 0 || pid == self_pid {
        return false;
    }
    let is_tool = (ex_style & WS_EX_TOOLWINDOW_FLAG) != 0;
    let is_app = (ex_style & WS_EX_APPWINDOW_FLAG) != 0;
    if is_tool && !is_app {
        return false;
    }
    if title.trim().is_empty() || width <= 0 || height <= 0 {
        return false;
    }
    true
}

pub fn fit_aspect_ratio(src_w: i32, src_h: i32, target_w: i32) -> (i32, i32) {
    let safe_w = target_w.max(160);
    if src_w <= 0 || src_h <= 0 {
        return (safe_w, (safe_w * 9) / 16);
    }
    let ratio = src_h as f64 / src_w as f64;
    let out_h = ((safe_w as f64) * ratio).round() as i32;
    (safe_w, out_h.max(90))
}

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
    fn rejects_invisible_cloaked_and_tool_windows() {
        assert!(!should_include_window(false, 0, 0, "A", 800, 600, 2, 1));
        assert!(!should_include_window(true, 1, 0, "A", 800, 600, 2, 1));
        assert!(!should_include_window(
            true,
            0,
            WS_EX_TOOLWINDOW_FLAG,
            "Tip",
            200,
            100,
            2,
            1
        ));
        assert!(should_include_window(
            true,
            0,
            WS_EX_TOOLWINDOW_FLAG | WS_EX_APPWINDOW_FLAG,
            "App",
            800,
            600,
            2,
            1
        ));
    }

    #[test]
    fn rejects_self_empty_and_zero_bounds() {
        assert!(!should_include_window(true, 0, 0, "KoDesk", 800, 600, 7, 7));
        assert!(!should_include_window(true, 0, 0, "   ", 800, 600, 2, 1));
        assert!(!should_include_window(true, 0, 0, "Zero", 0, 400, 2, 1));
    }

    #[test]
    fn aspect_and_clamp_math() {
        assert_eq!(fit_aspect_ratio(1920, 1080, 420), (420, 236));
        assert_eq!(fit_aspect_ratio(0, 0, 320), (320, 180));
        assert_eq!(
            clamp_to_work_area(-30, 950, 420, 236, 0, 0, 1920, 1040),
            (0, 804)
        );
    }
}
