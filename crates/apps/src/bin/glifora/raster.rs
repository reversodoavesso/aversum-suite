//! Rasterise only Glifora's own sanitised SVG output.
use super::*;
use resvg::{tiny_skia, usvg};

pub fn encode(doc: &VectorDoc) -> anyhow::Result<Vec<u8>> {
    let mut options = usvg::Options::default();
    if !doc.texts.is_empty() { options.fontdb_mut().load_system_fonts(); }
    let svg = usvg::Tree::from_str(&doc.to_svg(), &options)?;
    let size = svg.size().to_int_size();
    anyhow::ensure!(u64::from(size.width()) * u64::from(size.height()) <= 64_000_000, "{}", t!("Erro"));
    let mut pixels = tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or_else(|| anyhow::anyhow!("{}", t!("Erro")))?;
    resvg::render(&svg, tiny_skia::Transform::identity(), &mut pixels.as_mut());
    anyhow::ensure!(pixels.pixels().iter().any(|pixel| pixel.alpha() != 0), "{}", t!("Arquivo vazio."));
    Ok(pixels.encode_png()?)
}

#[test]
fn imported_svg_produces_real_pixels() {
    let doc = vector_edit::import_svg(r#"<svg width="8" height="8"><path d="M0 0H4V4H0Z" fill="red"/></svg>"#).unwrap();
    let png = image::load_from_memory(&encode(&doc).unwrap()).unwrap().to_rgba8();
    assert_eq!(png.dimensions(), (8, 8));
    assert_eq!(png.get_pixel(1, 1).0, [255, 0, 0, 255]);
    assert_eq!(png.get_pixel(7, 7)[3], 0);
}
