//! Pages drawn as pictures, to a printer. The dialog and the drawing block: use a thread of their own.

use std::{ffi::c_void, path::Path};

use anyhow::{Result, ensure};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HWND},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDCW, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HALFTONE, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, SRCCOPY,
            SetStretchBltMode, StretchDIBits, VERTRES,
        },
        Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage},
        UI::Controls::Dialogs::{PD_ALLPAGES, PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW, PrintDlgW},
    },
    core::{HSTRING, PCWSTR},
};

use crate::thumbs::Bgra;

/// More than this is not seen on paper, and a page would take hundreds of megabytes.
const MOST_DPI: f32 = 300.;

/// A printer and what to print on it.
pub struct Job {
    dc: HDC,
    /// The first and the last page, counted from 0.
    pub pages: (u32, u32),
    copies: u32,
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = unsafe { DeleteDC(self.dc) };
    }
}

/// Windows' own dialog, over the window `owner`. None when it was cancelled.
pub fn ask(owner: isize, count: u32) -> Option<Job> {
    let most = count.clamp(1, u16::MAX.into()) as u16;
    let mut d = PRINTDLGW {
        lStructSize: size_of::<PRINTDLGW>() as u32,
        hwndOwner: HWND(owner as *mut c_void),
        Flags: PD_ALLPAGES | PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | PD_NOSELECTION,
        nFromPage: 1,
        nToPage: most,
        nMinPage: 1,
        nMaxPage: most,
        nCopies: 1,
        ..Default::default()
    };
    let chosen = unsafe { PrintDlgW(&mut d) }.as_bool();
    for memory in [d.hDevMode, d.hDevNames] {
        if !memory.is_invalid() {
            let _ = unsafe { GlobalFree(Some(memory)) };
        }
    }
    if !chosen || d.hDC.is_invalid() {
        return None;
    }
    let pages = if d.Flags.contains(PD_PAGENUMS) { (u32::from(d.nFromPage.min(d.nToPage)) - 1, u32::from(d.nFromPage.max(d.nToPage)) - 1) } else { (0, count.saturating_sub(1)) };
    Some(Job { dc: d.hDC, pages, copies: u32::from(d.nCopies.max(1)) })
}

impl Job {
    /// Without asking, on the printer of this name.
    pub fn on(printer: &str, pages: (u32, u32)) -> Result<Self> {
        let dc = unsafe { CreateDCW(windows::core::w!("WINSPOOL"), &HSTRING::from(printer), PCWSTR::null(), None) };
        ensure!(!dc.is_invalid(), "{printer} did not answer");
        Ok(Self { dc, pages, copies: 1 })
    }

    /// `size` is a page's in 1/96 inch, `draw` makes it so many pixels wide, and `go_on` hears how many are done and may stop it.
    /// `to` is a file, for printers that write one and would ask for its name.
    pub fn run(&self, title: &str, to: Option<&Path>, size: impl Fn(u32) -> Result<(f32, f32)>, draw: impl Fn(u32, u32) -> Result<Bgra>, go_on: impl Fn(u32) -> bool) -> Result<bool> {
        let (title, to) = (HSTRING::from(title), to.map(|p| HSTRING::from(p.as_os_str())));
        let about = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(title.as_ptr()),
            lpszOutput: to.as_ref().map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr())),
            ..Default::default()
        };
        ensure!(unsafe { StartDocW(self.dc, &about) } > 0, "the printer did not take the document");
        let printed = self.pages(size, draw, go_on);
        unsafe {
            match printed {
                Ok(true) => ensure!(EndDoc(self.dc) > 0, "the printer did not finish the document"),
                _ => {
                    AbortDoc(self.dc);
                }
            }
        }
        printed
    }

    fn pages(&self, size: impl Fn(u32) -> Result<(f32, f32)>, draw: impl Fn(u32, u32) -> Result<Bgra>, go_on: impl Fn(u32) -> bool) -> Result<bool> {
        let [across, down, dpi_x, dpi_y] = [HORZRES, VERTRES, LOGPIXELSX, LOGPIXELSY].map(|what| unsafe { GetDeviceCaps(Some(self.dc), what) }.max(1) as f32);
        let mut done = 0;
        for _ in 0..self.copies {
            for n in self.pages.0..=self.pages.1 {
                if !go_on(done) {
                    return Ok(false);
                }
                let (w, h) = size(n)?;
                let turned = (w > h) != (across > down);
                let (w, h) = if turned { (h, w) } else { (w, h) };
                let [x, y, w, h] = place((w, h), (across, down), (dpi_x, dpi_y));
                let wide = if turned { h as f32 * MOST_DPI.min(dpi_y) / dpi_y } else { w as f32 * MOST_DPI.min(dpi_x) / dpi_x };
                let mut picture = draw(n, (wide as u32).max(16))?;
                if turned {
                    picture = turn(picture);
                }
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: picture.width as i32,
                        // From the top down.
                        biHeight: -(picture.height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                unsafe {
                    ensure!(StartPage(self.dc) > 0, "the printer stopped at page {}", n + 1);
                    SetStretchBltMode(self.dc, HALFTONE);
                    let bits = Some(picture.data.as_ptr().cast());
                    let lines = StretchDIBits(self.dc, x, y, w, h, 0, 0, picture.width as i32, picture.height as i32, bits, &info, DIB_RGB_COLORS, SRCCOPY);
                    ensure!(lines != 0, "page {} was not drawn", n + 1);
                    ensure!(EndPage(self.dc) > 0, "the printer stopped at page {}", n + 1);
                }
                done += 1;
            }
        }
        Ok(true)
    }
}

/// In its real size when the paper has the room, made smaller when not, in the middle: left, top, width, height in the printer's dots.
fn place(size: (f32, f32), room: (f32, f32), dpi: (f32, f32)) -> [i32; 4] {
    let (w, h) = (size.0 / 96. * dpi.0, size.1 / 96. * dpi.1);
    let k = (room.0 / w).min(room.1 / h).min(1.);
    let (w, h) = (w * k, h * k);
    [(room.0 - w) / 2., (room.1 - h) / 2., w, h].map(|n| n.round() as i32)
}

/// A quarter to the right.
fn turn(picture: Bgra) -> Bgra {
    let (w, h) = (picture.width as usize, picture.height as usize);
    let mut data = vec![0; picture.data.len()];
    for (y, line) in picture.data.chunks_exact(w * 4).enumerate() {
        for (x, dot) in line.chunks_exact(4).enumerate() {
            let to = (x * h + (h - 1 - y)) * 4;
            data[to..to + 4].copy_from_slice(dot);
        }
    }
    Bgra { width: picture.height, height: picture.width, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_keeps_its_size_or_shrinks_to_the_paper() {
        assert_eq!(place((96., 192.), (1000., 1000.), (100., 100.)), [450, 400, 100, 200]);
        assert_eq!(place((960., 1920.), (500., 1000.), (100., 100.)), [0, 0, 500, 1000]);
    }

    #[test]
    fn a_picture_turns_to_the_right() {
        let dots = |list: &[u8]| list.iter().flat_map(|n| [*n; 4]).collect::<Vec<_>>();
        let turned = turn(Bgra { width: 3, height: 2, data: dots(&[1, 2, 3, 4, 5, 6]) });
        assert_eq!((turned.width, turned.height, turned.data), (2, 3, dots(&[4, 1, 5, 2, 6, 3])));
    }
}
