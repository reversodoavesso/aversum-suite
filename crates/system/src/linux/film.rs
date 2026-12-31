//! Stub MP4 encoder on Linux. Real encoding currently uses Windows Media Foundation.

use std::path::Path;

use anyhow::{Result, bail};

pub const RATE: u32 = 48_000;

pub struct Film;

impl Film {
    pub fn new(_path: &Path, _width: u32, _height: u32, _fps: f64, _sound: bool) -> Result<Self> {
        bail!("MP4 video encoding is not yet available on Linux")
    }

    pub fn picture(&self, _bgra: &[u8], _wide: u32, _at: f64) -> Result<()> {
        bail!("MP4 video encoding is not yet available on Linux")
    }

    pub fn sound(&self, _samples: &[f32], _at: f64) -> Result<()> {
        bail!("MP4 video encoding is not yet available on Linux")
    }

    pub fn finish(self) -> Result<()> {
        bail!("MP4 video encoding is not yet available on Linux")
    }
}
