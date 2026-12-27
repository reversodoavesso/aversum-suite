//! Text as a picture: how much of each dot its letters cover.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows::core::PCWSTR;

pub struct Mask {
    pub width: usize,
    pub height: usize,
    /// From 0 to 255, the top row first.
    pub cover: Vec<u8>,
}

/// More than this on a side is not made.
const MOST: i32 = 16_384;

/// `size` is the height of a line's letters, in dots. Lines end where the text says.
pub fn draw(text: &str, font: &str, size: i32) -> Option<Mask> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let name: Vec<u16> = font.encode_utf16().chain([0]).collect();
    if wide.is_empty() {
        return None;
    }
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let face = CreateFontW(-size.clamp(1, 2000), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, PCWSTR(name.as_ptr()));
        let old_face = SelectObject(dc, face.into());
        let how = DT_NOPREFIX | DT_NOCLIP | DT_EXPANDTABS;
        let mut room = RECT::default();
        DrawTextW(dc, &mut wide, &mut room, how | DT_CALCRECT);
        // Slanted letters reach out of their place.
        let edge = size / 4 + 1;
        let (w, h) = (room.right + 2 * edge, room.bottom + 2 * edge);
        let mut out = None;
        if (1..=MOST).contains(&w) && (1..=MOST).contains(&h) {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            if let Ok(map) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                let old_map = SelectObject(dc, map.into());
                SetTextColor(dc, windows::Win32::Foundation::COLORREF(0x00ff_ffff));
                SetBkMode(dc, TRANSPARENT);
                let mut at = RECT { left: edge, top: edge, right: w, bottom: h };
                DrawTextW(dc, &mut wide, &mut at, how);
                let _ = GdiFlush();
                let dots = std::slice::from_raw_parts(bits as *const u8, w as usize * h as usize * 4);
                out = Some(Mask { width: w as usize, height: h as usize, cover: dots.chunks_exact(4).map(|d| d[1]).collect() });
                SelectObject(dc, old_map);
                let _ = DeleteObject(map.into());
            }
        }
        SelectObject(dc, old_face);
        let _ = DeleteObject(face.into());
        let _ = DeleteDC(dc);
        out
    }
}

/// How far the letters are from the corner of their mask.
pub fn edge(size: i32) -> i32 {
    size / 4 + 1
}

#[cfg(test)]
mod tests {
    #[test]
    fn letters_cover_some_dots() {
        let one = super::draw("Olá", "Segoe UI", 40).unwrap();
        assert!(one.cover.iter().any(|&c| c > 200) && one.cover.iter().filter(|&&c| c == 0).count() > one.cover.len() / 2);
        let two = super::draw("Olá\nmundo", "Segoe UI", 40).unwrap();
        assert!(two.height > one.height + 30 && two.width > one.width);
        assert!(super::draw("", "Segoe UI", 40).is_none());
    }
}
