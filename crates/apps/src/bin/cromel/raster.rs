use super::*;
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageEncoder, ImageFormat, RgbaImage};
use std::io::Cursor;

pub(super) fn read(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

pub fn decode(bytes: &[u8]) -> Result<SurfaceDoc> {
    read(bytes)?;
    Ok(SurfaceDoc { raster: Some(STANDARD.encode(bytes).into()), ..Default::default() })
}

/// Decodes a flattened Adobe Photoshop (`.psd`) RGB/RGBA 8-bit composite into a `SurfaceDoc`.
pub fn decode_psd(bytes: &[u8]) -> Result<SurfaceDoc> {
    let psd = creative::psd::decode_psd_composite(bytes)?;
    let mut png_bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png_bytes).write_image(
        &psd.rgba,
        psd.width,
        psd.height,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(SurfaceDoc {
        canvas_size: [psd.width, psd.height],
        raster: Some(STANDARD.encode(&png_bytes).into()),
        ..Default::default()
    })
}

pub fn render(doc: &SurfaceDoc, preview: bool) -> Result<RgbaImage> {
    super::paint::composite(doc, preview)
}

pub fn encode(doc: &SurfaceDoc, format: ImageFormat) -> Result<Vec<u8>> {
    let mut output = Cursor::new(Vec::new());
    let mut img = DynamicImage::ImageRgba8(render(doc, false)?);
    if format == ImageFormat::Jpeg { img = DynamicImage::ImageRgb8(img.into_rgb8()); }
    img.write_to(&mut output, format)?;
    Ok(output.into_inner())
}

#[test]
fn pixels_survive_native_and_export() -> Result<()> {
    let mut png = Cursor::new(Vec::new());
    RgbaImage::from_pixel(8, 4, image::Rgba([180,72,36,110])).write_to(&mut png, ImageFormat::Png)?;
    let doc = decode(png.get_ref())?;
    let doc: SurfaceDoc = serde_json::from_slice(&serde_json::to_vec(&doc)?)?;
    for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Bmp] {
        let encoded = encode(&doc, format)?;
        assert_eq!(image::guess_format(&encoded)?, format);
        let img = read(&encoded)?.into_rgba8();
        assert_eq!(img.dimensions(), (8,4));
        assert!(img[(0,0)][0].abs_diff(180) < 5);
        if format != ImageFormat::Jpeg { assert_eq!(img[(0,0)][3],110); }
    }
    assert!(encode(&SurfaceDoc::default(), ImageFormat::Png).is_err());
    Ok(())
}
