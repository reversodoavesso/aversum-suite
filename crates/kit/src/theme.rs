//! The suite's own themes. Each one gives the glass its tone and brings an accent that suits it. The washes, the inks and
//! the status colours stay those of [`crate::Palette`], so any theme reads as well as the neutral one.

/// The grounds of one mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shade {
    /// The wash over the blurred desktop.
    pub window: u32,
    /// Menus, fields and cards: opaque.
    pub card: u32,
    /// None is the neutral accent.
    pub accent: Option<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Theme {
    /// Kept in `style.json`. Never changes, whatever the name becomes.
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub dark: Shade,
    /// None for a theme that is dark in either mode.
    pub light: Option<Shade>,
    /// Never lets anything behind the window through.
    pub solid: bool,
}

const fn shade(window: u32, card: u32, accent: u32) -> Shade {
    Shade { window, card, accent: Some(accent) }
}

/// The first one is the look of a suite that nobody changed.
pub const THEMES: [Theme; 8] = [
    Theme {
        id: "vidro", name: m!("Vidro"), about: m!("Neutro, com as cores do seu papel de parede"), solid: false,
        dark: Shade { window: 0x1C1C1E, card: 0x2A2A2C, accent: None },
        light: Some(Shade { window: 0xF7F7F8, card: 0xFCFCFD, accent: None }),
    },
    Theme {
        id: "breu", name: "Breu", about: m!("Preto puro, sempre escuro, para telas OLED"), solid: true,
        dark: Shade { window: 0x000000, card: 0x121213, accent: None },
        light: None,
    },
    Theme {
        id: "garoa", name: "Garoa", about: m!("Cinza azulado de dia nublado"), solid: false,
        dark: shade(0x1A212A, 0x262F3A, 0x8FB3D9),
        light: Some(shade(0xEEF2F6, 0xF8FAFC, 0x3E6A96)),
    },
    Theme {
        id: "mare", name: "Maré", about: m!("Verde-azul de água funda"), solid: false,
        dark: shade(0x0C262C, 0x16353C, 0x5CC4CC),
        light: Some(shade(0xE9F4F5, 0xF6FBFB, 0x0F7480)),
    },
    Theme {
        id: "mata", name: "Mata", about: m!("Verde fechado"), solid: false,
        dark: shade(0x16231A, 0x213126, 0x84C78D),
        light: Some(shade(0xEDF4EC, 0xF8FBF7, 0x2F7440)),
    },
    Theme {
        id: "ipe", name: "Ipê", about: m!("Amarelo de flor sobre madeira"), solid: false,
        dark: shade(0x25201A, 0x332D24, 0xEDBE4B),
        light: Some(shade(0xFAF5E8, 0xFDFBF5, 0x8A6200)),
    },
    Theme {
        id: "barro", name: "Barro", about: m!("Terra quente"), solid: false,
        dark: shade(0x291D19, 0x382A25, 0xE59A77),
        light: Some(shade(0xF8EFEA, 0xFDF9F7, 0xA24A24)),
    },
    Theme {
        id: "jabuticaba", name: "Jabuticaba", about: m!("Roxo quase preto"), solid: false,
        dark: shade(0x1F1828, 0x2D2438, 0xBC9CEB),
        light: Some(shade(0xF3EEF8, 0xFBF9FD, 0x6B43A8)),
    },
];

/// The theme of that id, or the first for one nobody knows.
pub fn by_id(id: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

impl Theme {
    /// Whether it is drawn dark when Windows is, or is not.
    pub fn is_dark(&self, system: bool) -> bool {
        system || self.light.is_none()
    }

    pub fn shade(&self, dark: bool) -> Shade {
        if dark { self.dark } else { self.light.unwrap_or(self.dark) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_theme_is_found_by_its_own_id() {
        for t in &THEMES {
            assert_eq!(by_id(t.id), t);
            assert!(t.id.is_ascii() && !t.about.is_empty());
        }
        assert_eq!(by_id("gone").id, "vidro");
    }
}
