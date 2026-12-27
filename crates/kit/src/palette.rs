//! One neutral glass palette per appearance. Fills are washes of white or black
//! over the window's blur, so the wallpaper gives the colour and the kit adds none.
//! Hue is kept for meaning: danger, success and warning.

use gpui::{App, Global, Hsla, Rgba, WindowAppearance, rgb};
use rf_ui::{Theme, look::Material, theme};

use crate::{style::Motion, theme::Theme as Look};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Wash over the blurred desktop.
    pub window: Hsla,
    /// Fill of a pane inside the window, such as a sidebar.
    pub pane: Hsla,
    /// Opaque surface for menus, tooltips and fields.
    pub card: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    /// Decoration and disabled labels only: too faint for text people must read.
    pub text_faint: Hsla,
    /// Marks what is on, current or in focus.
    pub accent: Hsla,
    pub on_accent: Hsla,
    /// Glass fill of the main action, under `text` and `text_muted`. Status colours do not go on it.
    pub primary: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,
    pub key: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
}

impl Global for Palette {}

const INK: u32 = 0x1B1B1D;
const ACCENT_DARK: u32 = 0xE8E8EA;
const ACCENT_LIGHT: u32 = 0x3A3A3D;

/// How a value moves with the transparency: at 0, at the usual 50 and at 100.
fn along(clear: u8, [solid, usual, clearest]: [f32; 3]) -> f32 {
    let t = f32::from(clear.min(100)) / 50.;
    if t <= 1. { solid + (usual - solid) * t } else { usual + (clearest - usual) * (t - 1.) }
}

/// The shade of a chosen colour that can be told from `ground`. The hue stays the user's.
fn fit(mut color: Hsla, ground: Hsla, dark: bool) -> Hsla {
    for _ in 0..50 {
        if contrast(color, ground) >= 3. {
            break;
        }
        color.l = (color.l + if dark { 0.02 } else { -0.02 }).clamp(0., 1.);
    }
    color
}

fn solid(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn wash(hex: u32, a: f32) -> Hsla {
    Hsla { a, ..solid(hex) }
}

fn luminance(color: Hsla) -> f32 {
    let c = Rgba::from(color);
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The ink that reads best on a fill.
pub(crate) fn ink_on(fill: Hsla) -> Hsla {
    if contrast(fill, solid(INK)) >= contrast(fill, gpui::white()) { solid(INK) } else { gpui::white() }
}

/// What the user chose, or "Animation effects" in Windows' accessibility settings.
fn animations() -> bool {
    match crate::style::current().motion {
        Motion::On => return true,
        Motion::Off => return false,
        Motion::System => {}
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
        };
        let mut on = 1i32;
        // SAFETY: this query writes one BOOL, which `on` has room for.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        read.is_err() || on != 0
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// The interface font of the suite where the system has none of its own to count on: every Linux has another one.
#[cfg(target_os = "linux")]
const FONT: &str = "Inal Sans";

/// Before the first window.
pub(crate) fn bring_font(_cx: &App) {
    #[cfg(target_os = "linux")]
    if let Err(e) = _cx.text_system().add_fonts(vec![
        include_bytes!("../../rf-app/assets/fonts/InalSans-Regular.ttf").as_slice().into(),
        include_bytes!("../../rf-app/assets/fonts/InalSans-SemiBold.ttf").as_slice().into(),
    ]) {
        eprintln!("the font of the suite cannot be used: {e}");
    }
}

fn usual_font(cx: &App) -> gpui::SharedString {
    #[cfg(target_os = "linux")]
    if let Some(ours) = theme::installed_font(cx, FONT) {
        return ours;
    }
    theme::system_font(cx)
}

impl Palette {
    /// The palette at the shared transparency. `accent` replaces the neutral one.
    pub fn new(dark: bool, accent: Option<u32>) -> Self {
        let style = crate::style::current();
        let it = Self::with(style.theme(), dark, accent, style.glass());
        if crate::style::films() { it.filmed() } else { it }
    }

    /// A theme's palette at a transparency from 0, solid, to 100. Text gains strength as the glass clears. A theme that is always
    /// dark is so whatever `dark` says.
    pub fn with(look: &Look, dark: bool, accent: Option<u32>, clear: u8) -> Self {
        let dark = look.is_dark(dark);
        let shade = look.shade(dark);
        let clear = if look.solid { 0 } else { clear };
        let accent = match accent.or(shade.accent) {
            Some(c) => fit(solid(c), solid(if dark { shade.card } else { shade.window }), dark),
            None => solid(if dark { ACCENT_DARK } else { ACCENT_LIGHT }),
        };
        let on_accent = ink_on(accent);
        if dark {
            Self {
                dark,
                window: wash(shade.window, along(clear, [1., 0.62, 0.45])),
                pane: wash(0xFFFFFF, 0.035),
                card: solid(shade.card),
                border: wash(0xFFFFFF, 0.08),
                text: solid(0xF5F5F7),
                text_muted: wash(0xEBEBF0, along(clear, [0.76, 0.76, 0.94])),
                text_faint: wash(0xEBEBF0, 0.42),
                accent,
                on_accent,
                primary: wash(0xFFFFFF, 0.20),
                hover: wash(0xFFFFFF, 0.065),
                pressed: wash(0xFFFFFF, 0.10),
                selected: wash(0xFFFFFF, 0.12),
                key: wash(0x000000, 0.35),
                danger: solid(0xFF99A4),
                success: solid(0x8FD6A4),
                warning: solid(0xF5B36A),
            }
        } else {
            Self {
                dark,
                window: wash(shade.window, along(clear, [1., 0.55, 0.38])),
                pane: wash(0x000000, 0.03),
                card: solid(shade.card),
                border: wash(0x000000, 0.08),
                text: solid(INK),
                text_muted: solid(0x545459),
                text_faint: wash(0x5A5A5F, 0.70),
                accent,
                on_accent,
                primary: wash(0x000000, 0.14),
                hover: wash(0x000000, 0.05),
                pressed: wash(0x000000, 0.09),
                selected: wash(0x000000, 0.10),
                key: wash(0x000000, 0.08),
                danger: solid(0xB52618),
                success: solid(0x1A6C3D),
                warning: solid(0x983C07),
            }
        }
    }

    /// The same glass where what is behind is blurred and no more: with the film that Windows' acrylic lays between the two. The dark one
    /// makes a white window #939393, as measured on Windows.
    fn filmed(mut self) -> Self {
        let (film, strength) = if self.dark { (0x3A3A3A, 0.55) } else { (0xF9F9F9, 0.72) };
        let (film, glass) = (gpui::rgb(film), gpui::Rgba::from(self.window));
        let under = strength * (1. - glass.a);
        let a = glass.a + under;
        let mix = |glass_part: f32, film_part: f32| (glass_part * glass.a + film_part * under) / a;
        self.window = gpui::Rgba { r: mix(glass.r, film.r), g: mix(glass.g, film.g), b: mix(glass.b, film.b), a }.into();
        self
    }

    pub fn get(cx: &App) -> Self {
        *cx.global::<Self>()
    }

    /// Restyle every window for `appearance`. Does nothing when it is already in use.
    pub fn follow(appearance: WindowAppearance, cx: &mut App) {
        let style = crate::style::current();
        let next = Self::new(theme::dark(appearance), style.accent);
        let dark = next.dark;
        let font_family = style.font.as_ref().and_then(|f| theme::installed_font(cx, f)).unwrap_or_else(|| usual_font(cx));
        if cx.try_global::<Self>() == Some(&next) && cx.try_global::<Theme>().is_some_and(|t| t.font_family == font_family) {
            return;
        }
        cx.set_global(next);
        cx.set_global(Theme {
            dark,
            material: Material::Automatic,
            card: next.card,
            text: next.text,
            text_secondary: next.text_muted,
            border: next.border,
            accent: next.accent,
            font_family,
            animations,
        });
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme as themes;

    #[test]
    fn readable_text_meets_wcag_aa_on_every_opaque_surface() {
        for (look, dark) in every() {
            let p = Palette::with(look, dark, None, 50);
            let window = Hsla { a: 1., ..p.window };
            for ground in [p.card, window, window.blend(p.pane), window.blend(p.selected)] {
                for (name, ink) in [("text", p.text), ("muted", p.text_muted), ("danger", p.danger),
                    ("success", p.success), ("warning", p.warning)] {
                    let ratio = contrast(ground.blend(ink), ground);
                    assert!(ratio >= 4.5, "{name} is {ratio:.2} in {} (dark: {dark})", look.name);
                }
            }
            let ground = window.blend(p.primary);
            for ink in [p.text, p.text_muted] {
                let ratio = contrast(ground.blend(ink), ground);
                assert!(ratio >= 4.5, "primary is {ratio:.2} (dark: {dark})");
            }
        }
    }

    /// Windows' dark acrylic over a white window measures #939393: the lightest ground dark glass gets.
    #[test]
    fn dark_glass_stays_readable_over_a_white_window() {
        for (look, clear) in themes::THEMES.iter().flat_map(|t| (0..=100).map(move |c| (t, c))) {
            let p = Palette::with(look, true, None, clear);
            let window = solid(0x939393).blend(p.window);
            for ground in [window, window.blend(p.pane)] {
                for (name, ink) in [("text", p.text), ("muted", p.text_muted)] {
                    let ratio = contrast(ground.blend(ink), ground);
                    assert!(ratio >= 4.5, "{name} is {ratio:.2} at {clear}");
                }
            }
        }
    }

    #[test]
    fn glass_with_its_own_film_stays_readable_over_anything() {
        for ((look, dark), clear) in every().flat_map(|t| (0..=100).map(move |c| (t, c))) {
            let p = Palette::with(look, dark, None, clear).filmed();
            for behind in [gpui::black(), gpui::white()] {
                let ground = behind.blend(p.window);
                for (name, ink) in [("text", p.text), ("muted", p.text_muted)] {
                    let ratio = contrast(ground.blend(ink), ground);
                    assert!(ratio >= 4.5, "{name} is {ratio:.2} at {clear} in {} (dark: {dark})", look.name);
                }
            }
        }
    }

    /// Where nothing blurs what is behind, a letter may lie on anything, and the glass is nearly closed.
    #[test]
    fn closed_glass_stays_readable_over_anything() {
        for (look, dark) in every() {
            for clear in 0..=crate::style::closed(100) {
                let p = Palette::with(look, dark, None, clear);
                for behind in [gpui::black(), gpui::white()] {
                    let ground = behind.blend(p.window);
                    for (name, ink) in [("text", p.text), ("muted", p.text_muted)] {
                        let ratio = contrast(ground.blend(ink), ground);
                        assert!(ratio >= 4.5, "{name} is {ratio:.2} at {clear} in {} (dark: {dark})", look.name);
                    }
                }
            }
        }
    }

    #[test]
    fn labels_stay_readable_on_any_accent() {
        for accent in [0xFFB900, 0x0078D4, 0x000000, 0xFFFFFF, 0x808080, 0xE81123] {
            let p = Palette::new(true, Some(accent));
            assert!(contrast(p.accent, p.on_accent) >= 4., "{accent:06X}");
        }
    }

    #[test]
    fn a_chosen_accent_can_be_told_from_the_window() {
        for (look, dark) in every() {
            for accent in crate::style::ACCENTS.into_iter().chain([0x000000, 0xFFFFFF, 0x0000FF, 0xFFFF00]).map(Some).chain([None]) {
                let p = Palette::with(look, dark, accent, 50);
                let ratio = contrast(p.accent, Hsla { a: 1., ..p.window });
                assert!(ratio >= 2.9, "{accent:?} is {ratio:.2} in {} (dark: {dark})", look.name);
            }
        }
    }

    #[test]
    fn no_transparency_is_solid() {
        let [glass, pitch, ..] = &themes::THEMES;
        assert_eq!(Palette::with(glass, true, None, 0).window.a, 1.);
        assert_eq!(Palette::with(glass, false, None, 0).window.a, 1.);
        assert!(Palette::with(glass, true, None, 100).window.a < Palette::with(glass, true, None, 50).window.a);
        let p = Palette::with(pitch, false, None, 100);
        assert!(p.dark && p.window == gpui::black(), "always dark and solid");
    }

    fn every() -> impl Iterator<Item = (&'static Look, bool)> {
        themes::THEMES.iter().flat_map(|t| [(t, true), (t, false)])
    }
}
