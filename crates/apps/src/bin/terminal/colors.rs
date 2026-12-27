//! The colours that programs ask for, in light and dark. Every one can be read on the window's ground.

use gpui::{Hsla, Rgba, rgb};
use kit::Palette;
use librio::{AnsiColor, ColorRgb, NamedColor, Style, StyleFlags, TermColors};

/// Black, red, green, yellow, blue, magenta, cyan and white, then their bright forms.
const DARK: [u32; 16] = [
    0x48484C, 0xFF8A94, 0x8FD6A4, 0xF0C674, 0x8AB4F8, 0xD3A4F0, 0x7FD4DE, 0xD6D6DA, //
    0x98989F, 0xFFA9B0, 0xACE5BC, 0xFAD98F, 0xADCBFA, 0xE2C2F7, 0xA3E4EB, 0xF5F5F7,
];
/// White is dark here: programs write with it and expect it to show.
const LIGHT: [u32; 16] = [
    0x1B1B1D, 0xB52618, 0x1A6C3D, 0x7A5200, 0x1F56B5, 0x7D3AA8, 0x0B6472, 0x5A5A5F, //
    0x66666C, 0xC42B1C, 0x1B7340, 0x855800, 0x2A62C4, 0x8A43B8, 0x0E6B7A, 0x2E2E31,
];
const GROUND: [u32; 2] = [0xF7F7F8, 0x1C1C1E];
const INK: [u32; 2] = [0x1B1B1D, 0xF5F5F7];

const FOREGROUND: usize = NamedColor::Foreground as usize;
const BACKGROUND: usize = NamedColor::Background as usize;
const CURSOR: usize = NamedColor::Cursor as usize;

/// The colour with this number in the engine's table, when the program has not changed it.
pub fn standard(index: usize, dark: bool) -> Option<u32> {
    let at = usize::from(dark);
    Some(match index {
        0..=15 => (if dark { DARK } else { LIGHT })[index],
        16..=231 => {
            let n = index as u32 - 16;
            let part = |v: u32| if v == 0 { 0 } else { 55 + 40 * v };
            part(n / 36) << 16 | part(n / 6 % 6) << 8 | part(n % 6)
        }
        232..=255 => (8 + 10 * (index as u32 - 232)) * 0x01_01_01,
        FOREGROUND | CURSOR => INK[at],
        BACKGROUND => GROUND[at],
        _ => return None,
    })
}

/// The same, for a program that asks.
pub fn answer(index: usize, dark: bool) -> Option<ColorRgb> {
    let [_, r, g, b] = standard(index, dark)?.to_be_bytes();
    Some(ColorRgb { r, g, b })
}

/// What a cell is painted with. No background means that the glass shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub text: Hsla,
    pub ground: Option<Hsla>,
}

fn color(c: AnsiColor, own: &TermColors, p: &Palette) -> Option<Hsla> {
    let index = match c {
        AnsiColor::Spec(c) => return Some(rgb(u32::from_be_bytes([0, c.r, c.g, c.b])).into()),
        AnsiColor::Indexed(i) => usize::from(i),
        AnsiColor::Named(n) => n as usize,
    };
    if let Some([r, g, b, a]) = own[index] {
        return Some(Rgba { r, g, b, a }.into());
    }
    match index {
        FOREGROUND => Some(p.text),
        BACKGROUND => None,
        _ => standard(index, p.dark).map(|hex| rgb(hex).into()),
    }
}

pub fn paint(style: &Style, own: &TermColors, p: &Palette) -> Paint {
    let mut text = color(style.fg, own, p).unwrap_or(p.text);
    let mut ground = color(style.bg, own, p);
    if style.flags.contains(StyleFlags::INVERSE) {
        let below = ground.unwrap_or_else(|| rgb(GROUND[usize::from(p.dark)]).into());
        ground = Some(text);
        text = below;
    }
    // Two colours of ours can meet that were made for the window and not for each other.
    let exact = |c: AnsiColor| matches!(c, AnsiColor::Spec(_));
    if let Some(below) = ground
        && !(exact(style.fg) && exact(style.bg))
        && contrast(text, below) < 3.
    {
        text = if contrast(gpui::white(), below) > contrast(gpui::black(), below) { gpui::white() } else { gpui::black() };
    }
    if style.flags.contains(StyleFlags::DIM) {
        text.a *= 0.66;
    }
    if style.flags.contains(StyleFlags::HIDDEN) {
        text.a = 0.;
    }
    Paint { text, ground }
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let light = |c: Hsla| {
        let c = Rgba::from(c);
        let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_every_colour_can_be_read_on_the_window() {
        for (dark, set) in [(true, DARK), (false, LIGHT)] {
            let ground: Hsla = rgb(GROUND[usize::from(dark)]).into();
            // Black on a dark window is a fill, not a text colour.
            for (i, hex) in set.iter().enumerate().skip(usize::from(dark)) {
                let found = contrast(rgb(*hex).into(), ground);
                assert!(found >= 4.5, "colour {i}, dark {dark}: {found}");
            }
        }
    }

    #[test]
    fn the_cube_and_the_greys_are_the_usual_ones() {
        assert_eq!(standard(16, true), Some(0x000000));
        assert_eq!(standard(196, true), Some(0xFF0000));
        assert_eq!(standard(231, false), Some(0xFFFFFF));
        assert_eq!(standard(232, false), Some(0x080808));
        assert_eq!(standard(255, true), Some(0xEEEEEE));
        assert_eq!(standard(300, true), None);
    }

    #[test]
    fn a_program_can_tell_light_from_dark() {
        let sum = |c: ColorRgb| u32::from(c.r) + u32::from(c.g) + u32::from(c.b);
        for dark in [true, false] {
            let (ink, ground) = (sum(answer(FOREGROUND, dark).unwrap()), sum(answer(BACKGROUND, dark).unwrap()));
            assert_eq!(ink > ground, dark);
        }
    }

    #[test]
    fn a_cell_with_a_fill_stays_readable() {
        for dark in [true, false] {
            let p = Palette::new(dark, None);
            for fg in 0..16 {
                for bg in 0..16 {
                    let style = Style { fg: AnsiColor::Indexed(fg), bg: AnsiColor::Indexed(bg), ..Style::default() };
                    let made = paint(&style, &TermColors::default(), &p);
                    assert!(contrast(made.text, made.ground.unwrap()) >= 3., "{fg} on {bg}, dark {dark}");
                }
            }
            assert_eq!(paint(&Style::default(), &TermColors::default(), &p), Paint { text: p.text, ground: None });
        }
    }
}
