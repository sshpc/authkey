//! 多显示器截图：先判断主窗口在哪块屏，把窗口挪到屏幕外，
//! 截取那块屏，再把冻结画面交给独立全屏覆盖窗口框选（类似 Windows 截图工具）。

use image::{DynamicImage, RgbaImage};

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> isize;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetWindowRect(hwnd: isize, rect: *mut RECT) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
    }

    #[repr(C)]
    pub struct RECT {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn find_window(title: &str) -> Option<isize> {
        let t = wide(title);
        let h = unsafe { FindWindowW(std::ptr::null(), t.as_ptr()) };
        if h == 0 {
            None
        } else {
            Some(h)
        }
    }

    pub fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
            return None;
        }
        Some((r.left, r.top, r.right, r.bottom))
    }

    /// 把窗口挪到虚拟桌面之外：窗口仍然“可见”，事件循环照常刷新，
    /// 但不会出现在截图里，也不会闪烁。
    pub fn move_offscreen(hwnd: isize) -> Option<(i32, i32)> {
        let (x, y, _, _) = window_rect(hwnd)?;
        unsafe {
            SetWindowPos(hwnd, 0, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        Some((x, y))
    }

    pub fn move_back(hwnd: isize, x: i32, y: i32) {
        unsafe {
            SetWindowPos(hwnd, 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(windows)]
pub use win::{find_window, move_back, move_offscreen};

/// 单个显示器的画面。
pub struct DesktopCapture {
    pub image: RgbaImage,
    /// 该显示器在虚拟桌面中的左上角坐标（物理像素）。
    pub origin_x: i32,
    pub origin_y: i32,
}

/// 主窗口中心点落在哪块显示器上（返回 Monitor::all() 的下标）。
pub fn monitor_index_for_window() -> Option<usize> {
    let monitors = xcap::Monitor::all().ok()?;
    if monitors.is_empty() {
        return None;
    }
    let center = main_window_center();
    if let Some((cx, cy)) = center {
        if let Some(i) = monitors.iter().position(|m| {
            let (x, y) = (m.x().unwrap_or(0), m.y().unwrap_or(0));
            let (w, h) = (m.width().unwrap_or(0) as i32, m.height().unwrap_or(0) as i32);
            cx >= x && cx < x + w && cy >= y && cy < y + h
        }) {
            return Some(i);
        }
    }
    monitors
        .iter()
        .position(|m| m.is_primary().unwrap_or(false))
        .or(Some(0))
}

/// 截取指定下标的显示器。
pub fn capture_monitor(index: usize) -> Result<DesktopCapture, String> {
    let monitors = xcap::Monitor::all().map_err(|e| format!("枚举显示器失败: {e}"))?;
    let target = monitors
        .get(index)
        .or_else(|| monitors.iter().find(|m| m.is_primary().unwrap_or(false)))
        .or_else(|| monitors.first())
        .ok_or_else(|| "未找到可用显示器".to_string())?;

    let (x, y) = (target.x().unwrap_or(0), target.y().unwrap_or(0));
    let img = target.capture_image().map_err(|e| format!("截图失败: {e}"))?;
    Ok(DesktopCapture {
        image: img,
        origin_x: x,
        origin_y: y,
    })
}

/// 主窗口中心点的屏幕坐标（物理像素）。
#[cfg(windows)]
fn main_window_center() -> Option<(i32, i32)> {
    let hwnd = win::find_window(crate::WINDOW_TITLE)?;
    let (l, t, r, b) = win::window_rect(hwnd)?;
    Some(((l + r) / 2, (t + b) / 2))
}

#[cfg(not(windows))]
fn main_window_center() -> Option<(i32, i32)> {
    None
}

/// 在冻结画面中识别指定区域的二维码（坐标为画面内像素）。
pub fn decode_region(cap: &DesktopCapture, x: u32, y: u32, w: u32, h: u32) -> Vec<String> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let cropped = image::imageops::crop_imm(&cap.image, x, y, w, h).to_image();
    crate::scan::decode_image(&DynamicImage::ImageRgba8(cropped))
}
