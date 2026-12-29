//! RDA Design System tokens shared across Aversum Creative apps.
//!
//! Matches `identidade.md` and `2026-11-07-glass-extended-colors-design.md`:
//! 6 official semantic accents (never membership tier names), 3 glass
//! densities, and Archivo / Inter / Fira Code typography.

use serde::{Deserialize, Serialize};

pub const FONT_DISPLAY: &str = "Archivo";
pub const FONT_BODY: &str = "Inter";
pub const FONT_MONO: &str = "Fira Code";

/// Light or dark color scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

/// Official RDA Design System accent families.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Primary,
    Nebula,
    Magma,
    Lotus,
    Aurora,
    Cobalt,
}

/// Resolved RGB hex tokens for an accent inside a theme mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentTokens {
    pub solid: &'static str,
    pub on_solid: &'static str,
    pub text: &'static str,
    pub subtle: &'static str,
    pub border: &'static str,
    pub focus: &'static str,
}

impl Accent {
    pub const ALL: [Self; 6] = [
        Self::Primary,
        Self::Nebula,
        Self::Magma,
        Self::Lotus,
        Self::Aurora,
        Self::Cobalt,
    ];

    /// CSS / JSON token slug (`primary`, `nebula`, ...).
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Nebula => "nebula",
            Self::Magma => "magma",
            Self::Lotus => "lotus",
            Self::Aurora => "aurora",
            Self::Cobalt => "cobalt",
        }
    }

    /// Resolve tokens for either dark or light mode.
    pub const fn tokens(self, mode: ThemeMode) -> AccentTokens {
        match (self, mode) {
            (Self::Primary, ThemeMode::Dark) => AccentTokens {
                solid: "#06b6d4", on_solid: "#0a0a0a", text: "#67e8f9",
                subtle: "#083344", border: "#0e7490", focus: "#22d3ee",
            },
            (Self::Primary, ThemeMode::Light) => AccentTokens {
                solid: "#0e7490", on_solid: "#fafafa", text: "#155e75",
                subtle: "#ecfeff", border: "#67e8f9", focus: "#0891b2",
            },
            (Self::Nebula, ThemeMode::Dark) => AccentTokens {
                solid: "#a78bfa", on_solid: "#0a0a0a", text: "#c4b5fd",
                subtle: "#2e1065", border: "#6d28d9", focus: "#a78bfa",
            },
            (Self::Nebula, ThemeMode::Light) => AccentTokens {
                solid: "#6d28d9", on_solid: "#fafafa", text: "#5b21b6",
                subtle: "#f5f3ff", border: "#c4b5fd", focus: "#7c3aed",
            },
            (Self::Magma, ThemeMode::Dark) => AccentTokens {
                solid: "#f97316", on_solid: "#0a0a0a", text: "#fdba74",
                subtle: "#431407", border: "#c2410c", focus: "#fb923c",
            },
            (Self::Magma, ThemeMode::Light) => AccentTokens {
                solid: "#c2410c", on_solid: "#fafafa", text: "#9a3412",
                subtle: "#fff7ed", border: "#fdba74", focus: "#ea580c",
            },
            (Self::Lotus, ThemeMode::Dark) => AccentTokens {
                solid: "#fb7185", on_solid: "#0a0a0a", text: "#fda4af",
                subtle: "#4c0519", border: "#be123c", focus: "#fb7185",
            },
            (Self::Lotus, ThemeMode::Light) => AccentTokens {
                solid: "#be123c", on_solid: "#fafafa", text: "#9f1239",
                subtle: "#fff1f2", border: "#fda4af", focus: "#e11d48",
            },
            (Self::Aurora, ThemeMode::Dark) => AccentTokens {
                solid: "#2dd4bf", on_solid: "#0a0a0a", text: "#5eead4",
                subtle: "#042f2e", border: "#0f766e", focus: "#2dd4bf",
            },
            (Self::Aurora, ThemeMode::Light) => AccentTokens {
                solid: "#0f766e", on_solid: "#fafafa", text: "#115e59",
                subtle: "#f0fdfa", border: "#5eead4", focus: "#14b8a6",
            },
            (Self::Cobalt, ThemeMode::Dark) => AccentTokens {
                solid: "#60a5fa", on_solid: "#0a0a0a", text: "#93c5fd",
                subtle: "#172554", border: "#1d4ed8", focus: "#60a5fa",
            },
            (Self::Cobalt, ThemeMode::Light) => AccentTokens {
                solid: "#1d4ed8", on_solid: "#fafafa", text: "#1e40af",
                subtle: "#eff6ff", border: "#93c5fd", focus: "#2563eb",
            },
        }
    }
}

/// Official RDA DS glass surface densities.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GlassDensity {
    Clear,
    #[default]
    Regular,
    Frosted,
}

/// Numeric material recipe for a glass surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassSpec {
    pub background_alpha: f32,
    pub blur_px: f32,
    pub saturation: f32,
}

impl GlassDensity {
    pub const fn spec(self) -> GlassSpec {
        match self {
            Self::Clear => GlassSpec { background_alpha: 0.24, blur_px: 12.0, saturation: 1.25 },
            Self::Regular => GlassSpec { background_alpha: 0.56, blur_px: 18.0, saturation: 1.35 },
            Self::Frosted => GlassSpec { background_alpha: 0.82, blur_px: 26.0, saturation: 1.40 },
        }
    }
}
