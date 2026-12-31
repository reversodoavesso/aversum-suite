//! Captures the rendered contents of a single top-level window belonging to a given process ID.
//!
//! Used by the suite's MCP server (`agent.exe`) so agents can inspect allowed app windows in memory
//! without capturing the rest of the desktop or writing temporary image files to disk.

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};
use windows::core::BOOL;

/// Raw RGBA pixels captured from a single window, top-down.
#[derive(Clone, Debug)]
pub struct CapturedWindow {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct Search {
    pid: u32,
    best: Option<(HWND, RECT, i64)>,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = unsafe { &mut *(lparam.0 as *mut Search) };
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != search.pid || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return BOOL(1);
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return BOOL(1);
        }
        let w = (r.right - r.left).max(0) as i64;
        let h = (r.bottom - r.top).max(0) as i64;
        let area = w * h;
        if w >= 16 && h >= 16 && search.best.is_none_or(|(_, _, best_area)| area > best_area) {
            search.best = Some((hwnd, r, area));
        }
    }
    BOOL(1)
}

fn find_window(pid: u32) -> Option<(HWND, RECT)> {
    let mut search = Search { pid, best: None };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut search as *mut Search as isize));
    }
    search.best.map(|(h, r, _)| (h, r))
}

/// Captures the main visible top-level window of `pid` into an in-memory RGBA buffer.
///
/// Never substitute desktop pixels on failure. They may belong to an unrelated window.
pub fn capture_pid(pid: u32) -> Result<CapturedWindow, String> {
    let (hwnd, win_rect) = find_window(pid).ok_or_else(|| format!("no visible window found for process {pid}"))?;
    let w = win_rect.right - win_rect.left;
    let h = win_rect.bottom - win_rect.top;
    if w <= 0 || h <= 0 {
        return Err("window has zero size".into());
    }
    if u64::from(w as u32) * u64::from(h as u32) > 8192 * 4320 {
        return Err("window exceeds capture budget".into());
    }

    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err("GetDC failed".into());
        }
        let mem = CreateCompatibleDC(Some(screen));
        if mem.is_invalid() {
            ReleaseDC(None, screen);
            return Err("CreateCompatibleDC failed".into());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = match CreateDIBSection(Some(screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) if !bits.is_null() => b,
            _ => {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return Err("CreateDIBSection failed".into());
            }
        };
        let old = SelectObject(mem, HGDIOBJ(dib.0));

        // An HWND can be reused while the bitmap is being allocated.
        let mut owner = 0;
        let n = w as usize * h as usize * 4;
        std::ptr::write_bytes(bits.cast::<u8>(), 0, n);
        let ok = !old.is_invalid()
            && GetWindowThreadProcessId(hwnd, Some(&mut owner)) != 0 && owner == pid
            && PrintWindow(hwnd, mem, PRINT_WINDOW_FLAGS(2)).as_bool()
            && GdiFlush().as_bool()
            && GetWindowThreadProcessId(hwnd, Some(&mut owner)) != 0 && owner == pid;

        let result = if ok {
            let src = std::slice::from_raw_parts(bits as *const u8, n);
            let mut rgba = Vec::with_capacity(n);
            for bgra in src.chunks_exact(4) {
                rgba.push(bgra[2]);
                rgba.push(bgra[1]);
                rgba.push(bgra[0]);
                rgba.push(255);
            }
            Ok(CapturedWindow { width: w as u32, height: h as u32, rgba })
        } else {
            Err("window capture failed".into())
        };

        if !old.is_invalid() {
            SelectObject(mem, old);
        }
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        result
    }
}

#[test]
fn missing_window_cannot_capture_the_desktop() {
    assert!(capture_pid(u32::MAX).unwrap_err().contains("no visible window"));
}
