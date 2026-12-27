//! The icons of programs, as pictures to draw.

use gpui::RenderImage;
use rf_win::{dock::{iconload, model::IconSource}, thumbs::Bgra};
use std::sync::Arc;

pub fn to_image(b: Bgra) -> Option<Arc<RenderImage>> {
    // The buffer type says RGBA, but the renderer reads BGRA from it.
    let buffer = image::RgbaImage::from_raw(b.width, b.height, b.data)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// The first of the sources that has one. Reads files: off the interface thread.
pub fn load(sources: &[IconSource], side: f32, scale: f32) -> Option<Bgra> {
    let px = (side * scale).round() as u32;
    iconload::load_levels(sources, &[px]).ok()?.levels.into_iter().next()
}
