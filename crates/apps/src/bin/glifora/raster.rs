//! Rasterisation and raster-image loading for Glifora Vector.
//!
//! Renders only Glifora's own sanitised SVG output (no external URLs or scripts).
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use creative::VectorDoc;
use creative::vector_edit;
use image::{ImageFormat, RgbaImage};
use resvg::{tiny_skia, usvg};

const MAX_PIXELS: u64 = 64_000_000;
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 8192;

/// Renders `doc` to an RGBA image, optionally including reference layers and fitting within `max_size`.
pub fn render_rgba(
    doc: &VectorDoc,
    include_reference: bool,
    max_size: Option<u32>,
    background: &str,
) -> Result<RgbaImage> {
    let svg_str = doc.to_svg_with_options(include_reference);
    let mut options = usvg::Options::default();
    if !doc.texts.is_empty() {
        options.fontdb_mut().load_system_fonts();
    }
    let tree = usvg::Tree::from_str(&svg_str, &options)?;
    let base = tree.size();
    let bw = base.width().max(1.0);
    let bh = base.height().max(1.0);

    let scale = match max_size {
        Some(limit) if limit > 0 => {
            let cap = limit.clamp(16, 4096) as f32;
            (cap / bw).min(cap / bh).min(4.0)
        }
        _ => 1.0,
    };
    let out_w = ((bw * scale).round() as u32).max(1);
    let out_h = ((bh * scale).round() as u32).max(1);
    ensure!(u64::from(out_w) * u64::from(out_h) <= MAX_PIXELS, "{}", t!("Erro"));

    let mut pixels = tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| anyhow::anyhow!("{}", t!("Erro")))?;
    let sx = out_w as f32 / bw;
    let sy = out_h as f32 / bh;
    resvg::render(&tree, tiny_skia::Transform::from_scale(sx, sy), &mut pixels.as_mut());

    // tiny_skia stores premultiplied RGBA; un-premultiply cleanly into straight RGBA.
    let mut rgba = Vec::with_capacity((out_w as usize) * (out_h as usize) * 4);
    for px in pixels.pixels() {
        let a = px.alpha();
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(&[px.red(), px.green(), px.blue(), 255]);
        } else {
            let af = a as f32 / 255.0;
            let r = (px.red() as f32 / af).round().clamp(0.0, 255.0) as u8;
            let g = (px.green() as f32 / af).round().clamp(0.0, 255.0) as u8;
            let b = (px.blue() as f32 / af).round().clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    let img = RgbaImage::from_raw(out_w, out_h, rgba)
        .ok_or_else(|| anyhow::anyhow!("{}", t!("Erro")))?;

    let bg = background.trim().to_ascii_lowercase();
    let composited = match bg.as_str() {
        "transparent" | "none" => img,
        "checker" | "checkerboard" => apps::mcp_image::over_checkerboard(img),
        "dark" => apps::mcp_image::over_solid(img, [24, 24, 27]),
        "" | "white" => apps::mcp_image::over_solid(img, [255, 255, 255]),
        other => {
            if let Some(c) = vector_edit::parse_color(other) {
                apps::mcp_image::over_solid(img, [c.r, c.g, c.b])
            } else {
                apps::mcp_image::over_solid(img, [255, 255, 255])
            }
        }
    };
    Ok(composited)
}

/// Encodes clean SVG output (without reference tracing layers) as transparent PNG bytes.
pub fn encode(doc: &VectorDoc) -> Result<Vec<u8>> {
    let mut options = usvg::Options::default();
    if !doc.texts.is_empty() {
        options.fontdb_mut().load_system_fonts();
    }
    let svg = usvg::Tree::from_str(&doc.to_svg(), &options)?;
    let size = svg.size().to_int_size();
    ensure!(u64::from(size.width()) * u64::from(size.height()) <= MAX_PIXELS, "{}", t!("Erro"));
    let mut pixels = tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or_else(|| anyhow::anyhow!("{}", t!("Erro")))?;
    resvg::render(&svg, tiny_skia::Transform::identity(), &mut pixels.as_mut());
    ensure!(pixels.pixels().iter().any(|pixel| pixel.alpha() != 0), "{}", t!("Arquivo vazio."));
    Ok(pixels.encode_png()?)
}

/// Encodes `doc` as PNG bytes with configurable background and optional reference layers (for `save-file`).
pub fn encode_png_with_options(
    doc: &VectorDoc,
    include_reference: bool,
    background: &str,
) -> Result<Vec<u8>> {
    let img = render_rgba(doc, include_reference, None, background)?;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(std::io::Cursor::new(&mut out)).write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(out)
}

use image::ImageEncoder as _;

/// Loads a raster image from disk or base64, validates its format & dimensions, and returns
/// `(mime, base64_arc, width, height)`.
pub fn load_image_source(
    path: Option<&str>,
    data_b64: Option<&str>,
) -> Result<(String, Arc<str>, u32, u32)> {
    let raw = match (path.filter(|p| !p.trim().is_empty()), data_b64.filter(|d| !d.trim().is_empty())) {
        (Some(p), _) => {
            let meta = std::fs::metadata(p).with_context(|| format!("cannot read {p}"))?;
            ensure!(meta.len() <= MAX_IMAGE_BYTES as u64, "image file exceeds 32 MiB limit");
            std::fs::read(p).with_context(|| format!("cannot read {p}"))?
        }
        (None, Some(b64)) => {
            let trimmed = b64.trim();
            let payload = trimmed
                .strip_prefix("data:")
                .and_then(|rest| rest.split_once(',').map(|(_, data)| data))
                .unwrap_or(trimmed);
            let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
            let bytes = STANDARD.decode(&clean).context("invalid base64 image data")?;
            ensure!(bytes.len() <= MAX_IMAGE_BYTES, "image exceeds 32 MiB limit");
            bytes
        }
        (None, None) => bail!("provide either `path` or `data_b64`"),
    };

    let reader = image::ImageReader::new(std::io::Cursor::new(&raw))
        .with_guessed_format()
        .context("unrecognized image format")?;
    let fmt = reader.format().ok_or_else(|| anyhow::anyhow!("unsupported image format"))?;
    let (w, h) = reader.into_dimensions().context("invalid image dimensions")?;
    ensure!(w > 0 && h > 0 && w <= MAX_IMAGE_DIM && h <= MAX_IMAGE_DIM, "image dimensions out of range");

    // Re-encode non-PNG/JPEG/WebP formats (e.g., BMP/GIF/TIFF) as PNG so SVG `<image>` stays universal.
    let (mime, final_bytes) = match fmt {
        ImageFormat::Png => ("image/png".to_owned(), raw),
        ImageFormat::Jpeg => ("image/jpeg".to_owned(), raw),
        ImageFormat::WebP => ("image/webp".to_owned(), raw),
        _ => {
            let decoded = image::load_from_memory(&raw)?.into_rgba8();
            let mut png = Vec::new();
            image::codecs::png::PngEncoder::new(std::io::Cursor::new(&mut png)).write_image(
                decoded.as_raw(),
                decoded.width(),
                decoded.height(),
                image::ExtendedColorType::Rgba8,
            )?;
            ("image/png".to_owned(), png)
        }
    };

    Ok((mime, STANDARD.encode(&final_bytes).into(), w, h))
}

/// Saves `doc` to `path` in `.vector.json`, `.svg`, or `.png` format.
pub fn save_document_file(
    doc: &VectorDoc,
    path: &Path,
    format: Option<&str>,
    include_reference: bool,
    background: &str,
) -> Result<String> {
    let ext = format
        .map(|f| f.trim().to_ascii_lowercase())
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".svg") {
                "svg".into()
            } else if lower.ends_with(".png") {
                "png".into()
            } else {
                "json".into()
            }
        });
    let bytes = match ext.as_str() {
        "svg" => doc.to_svg_with_options(include_reference).into_bytes(),
        "png" => encode_png_with_options(doc, include_reference, background)?,
        "json" | "vector.json" => serde_json::to_vec_pretty(doc)?,
        other => bail!("unsupported format `{other}` (use svg, png, or json)"),
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(ext)
}

#[test]
fn imported_svg_produces_real_pixels() {
    let doc = vector_edit::import_svg(r#"<svg width="8" height="8"><path d="M0 0H4V4H0Z" fill="red"/></svg>"#).unwrap();
    let png = image::load_from_memory(&encode(&doc).unwrap()).unwrap().to_rgba8();
    assert_eq!(png.dimensions(), (8, 8));
    assert_eq!(png.get_pixel(1, 1).0, [255, 0, 0, 255]);
    assert_eq!(png.get_pixel(7, 7)[3], 0);
}
