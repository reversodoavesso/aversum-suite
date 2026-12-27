//! The wallpaper: its picture and how it fills the screen.

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{DESKTOP_WALLPAPER_POSITION, DWPOS_CENTER, DWPOS_FILL, DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH, DWPOS_TILE, DesktopWallpaper, IDesktopWallpaper};
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
    /// One picture over all the monitors.
    Span,
}

impl Fill {
    pub const ALL: [Self; 6] = [Self::Fill, Self::Fit, Self::Stretch, Self::Center, Self::Tile, Self::Span];

    fn native(self) -> DESKTOP_WALLPAPER_POSITION {
        match self {
            Self::Fill => DWPOS_FILL,
            Self::Fit => DWPOS_FIT,
            Self::Stretch => DWPOS_STRETCH,
            Self::Center => DWPOS_CENTER,
            Self::Tile => DWPOS_TILE,
            Self::Span => DWPOS_SPAN,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// None for a plain colour, and when the monitors have different ones.
    pub file: Option<PathBuf>,
    pub fill: Fill,
}

/// The shell can hang; the settings do not hang with it.
const LIMIT: Duration = Duration::from_secs(5);

fn with<R: Send + 'static>(f: impl FnOnce(&IDesktopWallpaper) -> windows::core::Result<R> + Send + 'static) -> Result<R, String> {
    crate::sta::call(LIMIT, move || unsafe { CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL).and_then(|d| f(&d)) })
        .ok_or("the desktop did not answer")?
        .map_err(|e| e.message())
}

pub fn read() -> Result<Picture, String> {
    with(|d| unsafe {
        let place = d.GetPosition()?;
        // (an empty text, or an error, where the monitors differ)
        let file = d.GetWallpaper(PCWSTR::null()).ok().and_then(|p| {
            let file = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            file.filter(|f| !f.is_empty())
        });
        Ok(Picture { file: file.map(Into::into), fill: Fill::ALL.into_iter().find(|f| f.native() == place).unwrap_or(Fill::Fill) })
    })
}

/// On every monitor. Windows keeps a copy of its own, so the file can go afterwards.
pub fn set_file(file: &Path) -> Result<(), String> {
    let file = HSTRING::from(file);
    with(move |d| unsafe { d.SetWallpaper(PCWSTR::null(), &file) })
}

pub fn set_fill(fill: Fill) -> Result<(), String> {
    with(move |d| unsafe { d.SetPosition(fill.native()) })
}
