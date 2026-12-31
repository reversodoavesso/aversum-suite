//! Shared visual preview encoder for the Aversum MCP server and Creative Suite apps.
//!
//! Turns an in-memory `RgbaImage` (or PNG byte slice) into a structured JSON payload carrying
//! dimensions, optional close-up crop metadata, optional coordinate grid / layer-label inspection
//! overlays, and an `_mcp_image` envelope that `agent.exe` unwraps into a native MCP
//! `{"type": "image", "data": "<base64>", "mimeType": "image/png"}` content block.
//!
//! No preview image is ever written to disk.

use std::io::Cursor;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{ImageEncoder, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Reserved JSON key recognized by `agent.rs` and promoted to an MCP `image` content block.
pub const MCP_IMAGE_KEY: &str = "_mcp_image";
/// Reserved JSON key recognized by `agent.rs` for responses carrying multiple MCP `image` blocks.
pub const MCP_IMAGES_KEY: &str = "_mcp_images";

pub const DEFAULT_MAX_SIZE: u32 = 768;
pub const MIN_MAX_SIZE: u32 = 64;
pub const MAX_MAX_SIZE: u32 = 2048;

/// Prepare the response from the candidate document before committing any editor state.
pub fn batch_reply(
    applied: usize,
    changed: bool,
    preview: Option<bool>,
    render: impl FnOnce() -> Result<Value, String>,
) -> Result<Value, String> {
    let mut reply = if preview.unwrap_or(false) {
        render().map_err(|e| format!("batch not applied: preview failed: {e}"))?
    } else {
        json!({})
    };
    let fields = reply.as_object_mut().ok_or("batch not applied: invalid preview response")?;
    fields.insert("applied".into(), json!(applied));
    fields.insert("changed".into(), json!(changed));
    Ok(reply)
}

/// Optional close-up crop region in document coordinates (when `doc_size` is provided) or source pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CropRegion {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Optional read-only inspection callout drawn over a preview image (never mutates the document).
#[derive(Clone, Debug)]
pub struct PreviewLabel {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
    pub color: [u8; 3],
}

/// Rendering and inspection options for a visual preview.
#[derive(Clone, Debug)]
pub struct PreviewOptions {
    /// Maximum output dimension along the longest side (`64..=2048`).
    pub max_size: u32,
    /// Optional close-up region cropped from full-resolution source before downscaling.
    pub region: Option<CropRegion>,
    /// Draws a subtle coordinate grid and axis ticks onto the preview image.
    pub grid: bool,
    /// Optional explicit grid spacing in document/source units.
    pub grid_step: Option<f32>,
    /// Logical document dimensions `(width, height)` corresponding to the full source image.
    /// When `None`, source pixel dimensions are used.
    pub doc_size: Option<(f32, f32)>,
    /// Optional layer/object bounding box callouts drawn onto the preview image.
    pub labels: Vec<PreviewLabel>,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            max_size: DEFAULT_MAX_SIZE,
            region: None,
            grid: false,
            grid_step: None,
            doc_size: None,
            labels: Vec::new(),
        }
    }
}

/// Encodes an RGBA image with optional close-up crop, downscaling, coordinate grid and label overlays
/// into a JSON response understood by `agent.rs`.
pub fn encode_rgba_preview(
    img: RgbaImage,
    opts: &PreviewOptions,
    mut extra: Map<String, Value>,
) -> Result<Value> {
    let src_w = img.width();
    let src_h = img.height();
    ensure!(src_w > 0 && src_h > 0, "empty image");

    let (doc_w, doc_h) = opts
        .doc_size
        .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
        .unwrap_or((src_w as f32, src_h as f32));

    // Crop from full-resolution source BEFORE downscaling so close-ups stay sharp.
    let (mut work, view_x, view_y, view_w, view_h, cropped_px) = if let Some(r) = opts.region {
        ensure!(
            r.x.is_finite()
                && r.y.is_finite()
                && r.width.is_finite()
                && r.height.is_finite()
                && r.width > 0.0
                && r.height > 0.0,
            "invalid crop region"
        );
        // Clamping alone would turn a disjoint request into a strip of edge pixels.
        ensure!(
            r.x < doc_w && r.y < doc_h && r.x + r.width > 0.0 && r.y + r.height > 0.0,
            "crop region outside document"
        );
        let sx = src_w as f32 / doc_w;
        let sy = src_h as f32 / doc_h;
        let x0 = ((r.x * sx).floor() as i64).clamp(0, src_w as i64 - 1) as u32;
        let y0 = ((r.y * sy).floor() as i64).clamp(0, src_h as i64 - 1) as u32;
        let x1 = (((r.x + r.width) * sx).ceil() as i64).clamp(x0 as i64 + 1, src_w as i64) as u32;
        let y1 = (((r.y + r.height) * sy).ceil() as i64).clamp(y0 as i64 + 1, src_h as i64) as u32;
        let cw = (x1 - x0).max(1);
        let ch = (y1 - y0).max(1);
        let sub = image::imageops::crop_imm(&img, x0, y0, cw, ch).to_image();
        let vx = x0 as f32 / sx;
        let vy = y0 as f32 / sy;
        let vw = cw as f32 / sx;
        let vh = ch as f32 / sy;
        (sub, vx, vy, vw, vh, Some((x0, y0, cw, ch)))
    } else {
        (img, 0.0, 0.0, doc_w, doc_h, None)
    };

    let max_size = opts.max_size.clamp(MIN_MAX_SIZE, MAX_MAX_SIZE);
    let (ww, wh) = work.dimensions();
    if ww > max_size || wh > max_size {
        let scale = (max_size as f32 / ww as f32).min(max_size as f32 / wh as f32);
        let nw = ((ww as f32 * scale).round() as u32).max(1);
        let nh = ((wh as f32 * scale).round() as u32).max(1);
        work = image::imageops::resize(&work, nw, nh, FilterType::Triangle);
    }

    if opts.grid {
        draw_coordinate_grid(&mut work, view_x, view_y, view_w, view_h, opts.grid_step);
    }
    if !opts.labels.is_empty() {
        draw_labels(&mut work, view_x, view_y, view_w, view_h, &opts.labels);
    }

    let (out_w, out_h) = work.dimensions();
    let mut png = Vec::new();
    PngEncoder::new(Cursor::new(&mut png))
        .write_image(work.as_raw(), out_w, out_h, image::ExtendedColorType::Rgba8)
        .context("encode PNG preview")?;

    extra.insert("width".into(), json!(out_w));
    extra.insert("height".into(), json!(out_h));
    extra.insert("source_width".into(), json!(src_w));
    extra.insert("source_height".into(), json!(src_h));
    if let Some((cx, cy, cw, ch)) = cropped_px {
        extra.insert(
            "crop".into(),
            json!({
                "x": view_x,
                "y": view_y,
                "width": view_w,
                "height": view_h,
                "pixel_rect": [cx, cy, cw, ch],
            }),
        );
    }
    extra.insert(
        MCP_IMAGE_KEY.into(),
        json!({
            "mimeType": "image/png",
            "data": STANDARD.encode(&png),
        }),
    );
    Ok(Value::Object(extra))
}

/// Encodes already-rendered PNG bytes into the MCP preview envelope, decoding only when cropping,
/// resizing, or drawing overlays is needed.
pub fn encode_png_bytes_preview(
    png_bytes: &[u8],
    opts: &PreviewOptions,
    mut extra: Map<String, Value>,
) -> Result<Value> {
    let needs_processing = opts.region.is_some() || opts.grid || !opts.labels.is_empty();
    let max_size = opts.max_size.clamp(MIN_MAX_SIZE, MAX_MAX_SIZE);
    if !needs_processing
        && let Ok(reader) = image::ImageReader::new(Cursor::new(png_bytes)).with_guessed_format()
        && let Ok((w, h)) = reader.into_dimensions()
        && w > 0
        && h > 0
        && w <= max_size
        && h <= max_size
    {
        extra.insert("width".into(), json!(w));
        extra.insert("height".into(), json!(h));
        extra.insert("source_width".into(), json!(w));
        extra.insert("source_height".into(), json!(h));
        extra.insert(
            MCP_IMAGE_KEY.into(),
            json!({
                "mimeType": "image/png",
                "data": STANDARD.encode(png_bytes),
            }),
        );
        return Ok(Value::Object(extra));
    }
    let decoded = image::load_from_memory(png_bytes)
        .context("decode PNG preview")?
        .into_rgba8();
    encode_rgba_preview(decoded, opts, extra)
}

/// Composites an image over a light checkerboard (helpful when inspecting transparent assets).
pub fn over_checkerboard(mut img: RgbaImage) -> RgbaImage {
    for (x, y, px) in img.enumerate_pixels_mut() {
        let a = px.0[3] as u32;
        if a == 255 {
            continue;
        }
        let bg = if ((x / 8) + (y / 8)) % 2 == 0 { 236u32 } else { 208u32 };
        for c in &mut px.0[..3] {
            *c = ((u32::from(*c) * a + bg * (255 - a)) / 255) as u8;
        }
        px.0[3] = 255;
    }
    img
}

/// Composites an image over a solid RGB background color.
pub fn over_solid(mut img: RgbaImage, rgb: [u8; 3]) -> RgbaImage {
    for px in img.pixels_mut() {
        let a = px.0[3] as u32;
        if a == 255 {
            continue;
        }
        for i in 0..3 {
            px.0[i] = ((u32::from(px.0[i]) * a + u32::from(rgb[i]) * (255 - a)) / 255) as u8;
        }
        px.0[3] = 255;
    }
    img
}

fn nice_step(span: f32) -> f32 {
    if !span.is_finite() || span <= 0.0 {
        return 16.0;
    }
    let raw = span / 8.0;
    let mag = 10.0f32.powf(raw.log10().floor());
    let norm = raw / mag;
    let nice = if norm <= 1.5 {
        1.0
    } else if norm <= 3.0 {
        2.0
    } else if norm <= 7.0 {
        5.0
    } else {
        10.0
    };
    (nice * mag).max(1.0e-3)
}

fn blend_px(img: &mut RgbaImage, x: i32, y: i32, color: Rgba<u8>) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let a = color.0[3] as u32;
    if a == 0 {
        return;
    }
    let dst = img.get_pixel_mut(x as u32, y as u32);
    let inv = 255 - a;
    for i in 0..3 {
        dst.0[i] = ((u32::from(color.0[i]) * a + u32::from(dst.0[i]) * inv) / 255) as u8;
    }
    dst.0[3] = 255;
}

fn draw_coordinate_grid(
    img: &mut RgbaImage,
    vx: f32,
    vy: f32,
    vw: f32,
    vh: f32,
    explicit_step: Option<f32>,
) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    if w < 16 || h < 16 || vw <= 0.0 || vh <= 0.0 {
        return;
    }
    let step = explicit_step
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or_else(|| nice_step(vw.max(vh)));
    let line_col = Rgba([37, 99, 235, 72]);
    let pill_bg = Rgba([15, 23, 42, 196]);
    let pill_fg = Rgba([248, 250, 252, 255]);

    let first_x = (vx / step).ceil() * step;
    let mut gx = first_x;
    let mut count = 0;
    while gx < vx + vw && count < 64 {
        let px = (((gx - vx) / vw) * w as f32).round() as i32;
        if px > 0 && px < w {
            for y in 0..h {
                blend_px(img, px, y, line_col);
            }
            let txt = format_tick(gx);
            draw_pill(img, px + 2, 2, &txt, pill_bg, pill_fg);
        }
        gx += step;
        count += 1;
    }

    let first_y = (vy / step).ceil() * step;
    let mut gy = first_y;
    let mut count = 0;
    while gy < vy + vh && count < 64 {
        let py = (((gy - vy) / vh) * h as f32).round() as i32;
        if py > 12 && py < h {
            for x in 0..w {
                blend_px(img, x, py, line_col);
            }
            let txt = format_tick(gy);
            draw_pill(img, 2, py + 2, &txt, pill_bg, pill_fg);
        }
        gy += step;
        count += 1;
    }
}

fn format_tick(v: f32) -> String {
    if (v - v.round()).abs() < 0.01 {
        format!("{}", v.round() as i32)
    } else {
        format!("{v:.1}")
    }
}

fn draw_labels(
    img: &mut RgbaImage,
    vx: f32,
    vy: f32,
    vw: f32,
    vh: f32,
    labels: &[PreviewLabel],
) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    if w < 8 || h < 8 || vw <= 0.0 || vh <= 0.0 {
        return;
    }
    for label in labels {
        let x0 = (((label.x - vx) / vw) * w as f32).round() as i32;
        let y0 = (((label.y - vy) / vh) * h as f32).round() as i32;
        let x1 = ((((label.x + label.w) - vx) / vw) * w as f32).round() as i32;
        let y1 = ((((label.y + label.h) - vy) / vh) * h as f32).round() as i32;
        if x1 < 0 || y1 < 0 || x0 >= w || y0 >= h {
            continue;
        }
        let border = Rgba([label.color[0], label.color[1], label.color[2], 210]);
        for x in x0.max(0)..=x1.min(w - 1) {
            blend_px(img, x, y0, border);
            blend_px(img, x, y1, border);
        }
        for y in y0.max(0)..=y1.min(h - 1) {
            blend_px(img, x0, y, border);
            blend_px(img, x1, y, border);
        }
        if !label.text.is_empty() {
            let bg = Rgba([label.color[0], label.color[1], label.color[2], 225]);
            let fg = Rgba([255, 255, 255, 255]);
            let tx = x0.clamp(1, (w - 16).max(1));
            let ty = (y0 - 11).clamp(1, (h - 11).max(1));
            draw_pill(img, tx, ty, &label.text, bg, fg);
        }
    }
}

pub fn draw_pill(
    img: &mut RgbaImage,
    x: i32,
    y: i32,
    text: &str,
    bg: Rgba<u8>,
    fg: Rgba<u8>,
) {
    let chars: Vec<char> = text.chars().take(24).collect();
    if chars.is_empty() {
        return;
    }
    let tw = chars.len() as i32 * 6 + 3;
    let th = 11;
    for py in y..(y + th) {
        for px in x..(x + tw) {
            blend_px(img, px, py, bg);
        }
    }
    let mut cx = x + 2;
    for ch in chars {
        let bits = glyph_5x7(ch);
        for (row, line) in bits.iter().enumerate() {
            for col in 0..5 {
                if (line >> (4 - col)) & 1 == 1 {
                    blend_px(img, cx + col as i32, y + 2 + row as i32, fg);
                }
            }
        }
        cx += 6;
    }
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '#' => [0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0b00000],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ' ' => [0; 7],
        _ => [0b00000, 0b01110, 0b01010, 0b01010, 0b01010, 0b01110, 0b00000],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_reply_skips_optional_work_and_propagates_preview_failures() {
        let reply = batch_reply(2, false, None, || panic!("unexpected render")).unwrap();
        assert_eq!(reply, json!({"applied": 2, "changed": false}));
        let err = batch_reply(2, true, Some(true), || Err("invalid crop".into())).unwrap_err();
        assert_eq!(err, "batch not applied: preview failed: invalid crop");
        let reply = batch_reply(1, true, Some(true), || Ok(json!({"width": 10}))).unwrap();
        assert_eq!(reply, json!({"applied": 1, "changed": true, "width": 10}));
    }

    #[test]
    fn crop_requires_overlap_in_document_units() {
        let preview = |x, y| encode_rgba_preview(RgbaImage::new(20, 10), &PreviewOptions {
            doc_size: Some((10.0, 5.0)),
            region: Some(CropRegion { x, y, width: 2.0, height: 2.0 }),
            ..Default::default()
        }, Map::new());
        for (x, y) in [(-2.0, 0.0), (10.0, 0.0), (0.0, -2.0), (0.0, 5.0)] {
            assert!(preview(x, y).is_err());
        }
        let clipped = preview(-1.0, 4.0).unwrap();
        assert_eq!(clipped["width"], 2);
        assert_eq!(clipped["height"], 2);
    }

    #[test]
    fn encodes_crop_resize_grid_and_labels_to_valid_png() {
        let img = RgbaImage::from_fn(200, 100, |x, y| {
            Rgba([(x % 255) as u8, (y % 255) as u8, 180, 255])
        });
        let opts = PreviewOptions {
            max_size: 120,
            region: Some(CropRegion { x: 20.0, y: 10.0, width: 100.0, height: 80.0 }),
            grid: true,
            grid_step: Some(25.0),
            doc_size: Some((200.0, 100.0)),
            labels: vec![PreviewLabel {
                x: 30.0,
                y: 20.0,
                w: 40.0,
                h: 30.0,
                text: "#0".into(),
                color: [239, 68, 68],
            }],
        };
        let out = encode_rgba_preview(img, &opts, Map::new()).unwrap();
        assert_eq!(out["width"], 100);
        assert_eq!(out["height"], 80);
        assert_eq!(out["source_width"], 200);
        assert_eq!(out["source_height"], 100);
        assert_eq!(out[MCP_IMAGE_KEY]["mimeType"], "image/png");
        let bytes = STANDARD.decode(out[MCP_IMAGE_KEY]["data"].as_str().unwrap()).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (100, 80));
    }
}
