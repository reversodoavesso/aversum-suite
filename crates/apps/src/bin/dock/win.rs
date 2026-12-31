//! The few Windows calls the dock makes itself.

use std::path::Path;
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{
            Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        },
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                GWL_EXSTYLE, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
                GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_SHOWNORMAL, SetWindowLongPtrW, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
};

/// The primary monitor in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

pub fn screen() -> Option<Screen> {
    let m = rf_win::dock::system::primary_monitor()?;
    let s = m.scale();
    Some(Screen {
        left: m.rect.left as f32 / s,
        top: m.rect.top as f32 / s,
        width: m.rect.width() as f32 / s,
        height: m.rect.height() as f32 / s,
        scale: s,
    })
}

/// All connected monitors in reading order, primary first, with logical bounds and raw `MonitorInfo`.
pub fn displays() -> Vec<rf_win::dock::monitors::Display> {
    rf_win::dock::monitors::displays()
}

pub fn screen_of(info: &rf_win::dock::system::MonitorInfo) -> Screen {
    let s = info.scale();
    Screen {
        left: info.rect.left as f32 / s,
        top: info.rect.top as f32 / s,
        width: info.rect.width() as f32 / s,
        height: info.rect.height() as f32 / s,
        scale: s,
    }
}

/// A click must not take the keyboard from the app in front.
pub fn never_activate(hwnd: isize) {
    let h = HWND(hwnd as _);
    // SAFETY: plain style calls on a window of this process.
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE) | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize;
        SetWindowLongPtrW(h, GWL_EXSTYLE, style);
    }
}

pub fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    // SAFETY: writes one POINT.
    unsafe { GetCursorPos(&mut p) }.ok().map(|_| (p.x, p.y))
}

pub type Edges = [i32; 4];

pub fn holds(r: Edges, (x, y): (i32, i32)) -> bool {
    x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
}

/// The frame people see, and the window's rectangle, which also has an invisible border to grab.
pub fn frames(h: HWND) -> Option<(RECT, RECT)> {
    let (mut seen, mut whole) = (RECT::default(), RECT::default());
    // SAFETY: both calls write one RECT.
    unsafe {
        DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut seen).cast(), size_of::<RECT>() as u32).ok()?;
        GetWindowRect(h, &mut whole).ok()?;
    }
    Some((seen, whole))
}

/// Move one of our windows so that the frame people see fills `to`.
pub fn place(hwnd: isize, to: Edges) {
    let border = frames(HWND(hwnd as _)).map_or([0; 4], |(seen, whole)| {
        [whole.left - seen.left, whole.top - seen.top, whole.right - seen.right, whole.bottom - seen.bottom]
    });
    rf_win::window::place_quietly(hwnd, std::array::from_fn(|i| to[i] + border[i]));
}

fn overlap(a: Edges, b: Edges) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Front {
    /// The window in front lies over the dock's place.
    pub covers: bool,
    /// It fills its whole monitor: a film or a game, which the dock must not disturb.
    pub fullscreen: bool,
}

/// What the window in front does to `place`. Our own windows and the desktop do nothing.
pub fn front(place: Edges) -> Front {
    // SAFETY: queries that write into local buffers of the size they are told.
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return Front::default();
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let mut class = [0u16; 64];
        let n = GetClassNameW(h, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if pid == std::process::id() || matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return Front::default();
        }
        let mut r = RECT::default();
        let size = size_of::<RECT>() as u32;
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size).is_err() {
            return Front::default();
        }
        let edges = [r.left, r.top, r.right, r.bottom];
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let known = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).as_bool();
        let m = info.rcMonitor;
        let covers = overlap(edges, place);
        let fills = known && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        Front { covers, fullscreen: covers && fills }
    }
}

/// Open a file or folder as a double click would. Blocks: call it off the interface thread.
pub fn open_path(path: &Path) {
    let path = HSTRING::from(path.as_os_str());
    // SAFETY: the strings outlive the call.
    unsafe {
        ShellExecuteW(None, w!("open"), &path, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

pub use apps::reveal;

/// Hide Windows' taskbar. A small watcher program beside this one brings it back if the dock ends badly. Without
/// the watcher nothing is hidden.
pub fn hide_taskbar() -> Option<rf_win::taskbar_hide::TaskbarHider> {
    use rf_win::taskbar_hide::{Config, TaskbarHider, guard_next_to_exe, install_panic_restore};
    let guard_exe = guard_next_to_exe();
    if !guard_exe.exists() {
        eprintln!("the taskbar stays: {} is missing", guard_exe.display());
        return None;
    }
    install_panic_restore();
    let config = Config { state_dir: apps::data_dir(), guard_exe, band_px: None, band_known: true };
    match TaskbarHider::start(config) {
        Ok(hider) => {
            hider.set_wanted(true);
            Some(hider)
        }
        Err(e) => {
            eprintln!("the taskbar stays: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touching_edges_do_not_overlap() {
        assert!(overlap([0, 0, 10, 10], [9, 9, 20, 20]));
        assert!(!overlap([0, 0, 10, 10], [10, 0, 20, 10]));
        assert!(holds([0, 0, 10, 10], (0, 9)));
        assert!(!holds([0, 0, 10, 10], (10, 9)));
    }
}
