//! Shared `resvg` SVG rasterizer and `image` decoder producing BGRA buffers ready for GPUI `RenderImage`.

use std::sync::{Arc, OnceLock};

use image::ImageReader;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree, fontdb},
};

use crate::model::RasterImage;

fn font_db() -> Arc<fontdb::Database> {
    static DB: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    })
    .clone()
}

/// Parses an SVG's intrinsic `(width, height)` in pixels.
pub fn svg_size(svg: &str) -> Option<(f32, f32)> {
    let opt = Options::default();
    let tree = Tree::from_str(svg, &opt).ok()?;
    let size = tree.size();
    Some((size.width().max(1.), size.height().max(1.)))
}

/// Rasterizes an SVG string into a BGRA image buffer using cached system fonts.
pub fn render_svg_bgra(svg: &str, scale: f32, max_width: Option<u32>) -> Result<RasterImage, String> {
    let opt = Options { fontdb: font_db(), ..Options::default() };
    let tree = Tree::from_str(svg, &opt).map_err(|e| format!("SVG parse error: {e}"))?;
    let size = tree.size();
    let mut s = scale.clamp(0.25, 4.0);
    if let Some(mw) = max_width
        && mw > 0
        && size.width() * s > mw as f32
    {
        s = (mw as f32 / size.width().max(1.)).max(0.25);
    }
    let w = (size.width() * s).ceil().clamp(1., 4096.) as u32;
    let h = (size.height() * s).ceil().clamp(1., 4096.) as u32;
    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| "Failed to allocate SVG pixmap.".to_owned())?;
    let transform = Transform::from_scale(w as f32 / size.width().max(1.), h as f32 / size.height().max(1.));
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // Convert premultiplied RGBA -> straight BGRA (matching GPUI's `RenderImage` / DirectX format).
    let src = pixmap.data();
    let mut bgra = Vec::with_capacity(src.len());
    for px in src.chunks_exact(4) {
        let a = px[3];
        if a == 0 {
            bgra.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            bgra.extend_from_slice(&[px[2], px[1], px[0], 255]);
        } else {
            let r = ((px[0] as u16 * 255) / a as u16).min(255) as u8;
            let g = ((px[1] as u16 * 255) / a as u16).min(255) as u8;
            let b = ((px[2] as u16 * 255) / a as u16).min(255) as u8;
            bgra.extend_from_slice(&[b, g, r, a]);
        }
    }
    Ok(RasterImage { width: w, height: h, bgra })
}

/// Decodes arbitrary raster image bytes (PNG, JPEG, GIF, WebP, BMP, ICO, TIFF) or SVG into BGRA.
pub fn decode_image_bgra(bytes: &[u8], max_width: Option<u32>) -> Result<RasterImage, String> {
    let head = &bytes[..bytes.len().min(512)];
    if head.windows(4).any(|w| w.eq_ignore_ascii_case(b"<svg"))
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        return render_svg_bgra(text, 1.5, max_width);
    }
    let reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Image format error: {e}"))?;
    let mut img = reader.decode().map_err(|e| format!("Image decode error: {e}"))?;
    if let Some(mw) = max_width
        && img.width() > mw
    {
        let nh = ((img.height() as u64 * mw as u64) / img.width().max(1) as u64).max(1) as u32;
        img = img.resize(mw, nh, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut bgra = rgba.into_raw();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Ok(RasterImage { width: w, height: h, bgra })
}
