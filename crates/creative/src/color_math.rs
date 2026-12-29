//! Pure-Rust color science, WCAG contrast checking and `.cube` LUT export for
//! `Cromel Surface`, `Glifora Vector` and `Skendor Studio`.

use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::bridge::ColorGrade;

/// Normalized RGB color triplet (`0.0..=1.0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Rgb {
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    /// Parse `#RRGGBB` or `RRGGBB` hex string.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let clean = hex.trim().trim_start_matches('#');
        if clean.len() != 6 {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&clean[i..i + 2], 16).ok().map(|v| v as f32 / 255.0);
        Some(Self { r: byte(0)?, g: byte(2)?, b: byte(4)? })
    }

    /// Format clamped sRGB triplet as lowercase `#rrggbb`.
    pub fn to_hex(self) -> String {
        let c = self.clamp01();
        let to_u8 = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        format!("#{:02x}{:02x}{:02x}", to_u8(c.r), to_u8(c.g), to_u8(c.b))
    }

    pub fn clamp01(self) -> Self {
        Self {
            r: self.r.clamp(0.0, 1.0),
            g: self.g.clamp(0.0, 1.0),
            b: self.b.clamp(0.0, 1.0),
        }
    }

    /// Convert IEC 61966-2-1 sRGB to scene-linear RGB.
    pub fn srgb_to_linear(self) -> Self {
        fn ch(v: f32) -> f32 {
            let v = v.clamp(0.0, 1.0);
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        }
        Self { r: ch(self.r), g: ch(self.g), b: ch(self.b) }
    }

    /// Convert scene-linear RGB to IEC 61966-2-1 sRGB.
    pub fn linear_to_srgb(self) -> Self {
        fn ch(v: f32) -> f32 {
            let v = v.clamp(0.0, 1.0);
            if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
        }
        Self { r: ch(self.r), g: ch(self.g), b: ch(self.b) }
    }

    /// Relative luminance (Rec.709 / WCAG 2.x) assuming input is sRGB.
    pub fn luminance(self) -> f32 {
        let lin = self.srgb_to_linear();
        0.2126 * lin.r + 0.7152 * lin.g + 0.0722 * lin.b
    }
}

/// WCAG 2.x contrast ratio between two sRGB colors (`1.0..=21.0`).
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let la = a.luminance();
    let lb = b.luminance();
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// True when `a` and `b` meet WCAG AA normal-text contrast (`>= 4.5:1`).
pub fn passes_wcag_aa(a: Rgb, b: Rgb) -> bool {
    contrast_ratio(a, b) >= 4.5
}

/// Apply exposure, contrast, saturation and warm/cool temperature shift to an sRGB color.
pub fn apply_grade(srgb: Rgb, grade: &ColorGrade) -> Rgb {
    let mut lin = srgb.srgb_to_linear();
    // Exposure in EV stops.
    let exp = 2.0_f32.powf(grade.exposure.clamp(-6.0, 6.0));
    lin.r *= exp;
    lin.g *= exp;
    lin.b *= exp;

    // Temperature shift (-1 cool blue .. +1 warm amber).
    let t = grade.temperature.clamp(-1.0, 1.0) * 0.18;
    lin.r *= (1.0 + t).max(0.1);
    lin.b *= (1.0 - t).max(0.1);

    // Contrast around 18% linear mid-gray.
    const PIVOT: f32 = 0.18;
    let c = grade.contrast.clamp(0.1, 4.0);
    lin.r = (lin.r - PIVOT) * c + PIVOT;
    lin.g = (lin.g - PIVOT) * c + PIVOT;
    lin.b = (lin.b - PIVOT) * c + PIVOT;

    // Saturation around Rec.709 luminance.
    let luma = 0.2126 * lin.r + 0.7152 * lin.g + 0.0722 * lin.b;
    let sat = grade.saturation.clamp(0.0, 3.0);
    lin.r = luma + (lin.r - luma) * sat;
    lin.g = luma + (lin.g - luma) * sat;
    lin.b = luma + (lin.b - luma) * sat;

    lin.clamp01().linear_to_srgb()
}

/// Export an Adobe/Resolve-compatible 3D `.cube` LUT file for a [`ColorGrade`].
pub fn export_cube_lut(title: &str, size: usize, grade: &ColorGrade) -> String {
    let size = size.clamp(2, 65);
    let mut out = String::with_capacity(size * size * size * 28 + 128);
    let _ = writeln!(out, "TITLE \"{}\"", title.replace('"', "'"));
    let _ = writeln!(out, "LUT_3D_SIZE {size}");
    let _ = writeln!(out, "DOMAIN_MIN 0.0 0.0 0.0");
    let _ = writeln!(out, "DOMAIN_MAX 1.0 1.0 1.0");
    let denom = (size - 1) as f32;
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let graded = apply_grade(
                    Rgb::new(r as f32 / denom, g as f32 / denom, b as f32 / denom),
                    grade,
                );
                let _ = writeln!(out, "{:.6} {:.6} {:.6}", graded.r, graded.g, graded.b);
            }
        }
    }
    out
}
