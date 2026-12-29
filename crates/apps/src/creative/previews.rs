//! Worker-only, content-addressed previews. Never pass an external SVG URL to a loader.
use std::{io::Read, path::{Path,PathBuf}, sync::atomic::{AtomicBool,Ordering}};
use anyhow::{Context, Result, ensure};
use creative::library::resolve;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};

pub fn thumbnail(root: &Path, rel: &str, stop: &AtomicBool) -> Result<Option<PathBuf>> {
    let src = resolve(root, rel)?;
    let lower = rel.to_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or_default();
    if !matches!(ext, "png"|"jpeg"|"jpg"|"bmp"|"webp"|"gif"|"ico"|"svg"|"cube"|"wav"|"flac"|"ogg"|"mp3"|"mp4"|"mkv"|"webm"|"mov")
        && ![".plan.json",".vec.json",".vector.json",".surface.json",".mat.json",".audio.json",".snd.json"].iter().any(|s| lower.ends_with(s)) {
        return Ok(None);
    }
    ensure!(!stop.load(Ordering::Relaxed),"cancelled");
    let hash = creative::sha2_file(&src)?;
    let dst = resolve(root, &format!(".aversum/thumbnails/v3-{hash}.png"))?;
    if dst.is_file() { return Ok(Some(dst)); }
    let dir = dst.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let bounded = || -> Result<Vec<u8>> {
        ensure!(src.metadata()?.len() <= 64*1024*1024, "preview size");
        Ok(std::fs::read(&src)?)
    };
    let mut image = match ext {
        "cube" => cube_preview(std::str::from_utf8(&bounded()?)?)?,
        "svg" => {
            let doc = creative::vector_edit::import_svg(std::str::from_utf8(&bounded()?)?)?;
            svg(doc.to_svg().as_bytes())?
        }
        "json" if lower.ends_with(".plan.json") => svg(&super::plan_svg::encode(&serde_json::from_slice(&bounded()?)?)?)?,
        "json" if lower.ends_with(".vec.json") || lower.ends_with(".vector.json") => {
            let doc: creative::VectorDoc = serde_json::from_slice(&bounded()?)?;
            svg(doc.to_svg().as_bytes())?
        }
        "json" if lower.ends_with(".audio.json") || lower.ends_with(".snd.json") => {
            let doc: creative::AudioDoc = serde_json::from_slice(&bounded()?)?;
            let Some(rec) = doc.sources.values().next() else { return Ok(None) };
            wave(&rec.peaks)
        }
        "json" => {
            use base64::{Engine,engine::general_purpose::STANDARD};
            let d: creative::SurfaceDoc = serde_json::from_slice(&bounded()?)?;
            let mut img = if let Some(data) = d.raster {
                raster(std::io::Cursor::new(STANDARD.decode(data.as_bytes())?))?
            } else {
                // A neutral ramp shows the actual response of the grade.
                RgbaImage::from_fn(192,64,|x,_| Rgba([(x*255/191) as u8,(x*255/191) as u8,(x*255/191) as u8,255]))
            };
            for pixel in img.pixels_mut() {
                let [r,g,b,a] = pixel.0;
                let c = creative::apply_grade(creative::Rgb::new(r as f32/255., g as f32/255., b as f32/255.), &d.grade);
                pixel.0 = [(c.r*255.) as u8,(c.g*255.) as u8,(c.b*255.) as u8,a];
            }
            img
        }
        "wav"|"flac"|"ogg"|"mp3" => {
            let mut reader = rf_convert::audio::AudioReader::open(&src)?;
            let mut peaks = Vec::new();
            while let Some(data) = reader.next_block()? {
                ensure!(!stop.load(Ordering::Relaxed),"cancelled");
                peaks.extend(data.chunks(256).map(|chunk| chunk.iter().fold(0f32, |v,s| v.max(s.abs()))));
                if peaks.len() >= 128_000 { break; }
            }
            if peaks.is_empty() { return Ok(None); }
            wave(&creative::waveform_peaks(&peaks,192))
        }
        "mp4"|"mkv"|"webm"|"mov" => {
            let video = rf_player::open(&src)?;
            let frame = video.frame_at(0.)?;
            let (w,h) = rf_convert::video::fit_long_side(frame.width, frame.height, 192);
            let mut bytes = rf_player::to_bgra(&frame,w,h);
            for px in bytes.chunks_exact_mut(4) { px.swap(0,2); }
            RgbaImage::from_raw(w,h,bytes).context("invalid frame")?
        }
        _ => raster(std::io::BufReader::new(std::fs::File::open(&src)?))?,
    };
    ensure!(!stop.load(Ordering::Relaxed),"cancelled");
    for (x,y,pixel) in image.enumerate_pixels_mut() {
        let bg = if (x/8+y/8)%2==0 { 210u32 } else { 157 };
        let a = u32::from(pixel[3]);
        for c in &mut pixel.0[..3] { *c = ((u32::from(*c)*a + bg*(255-a))/255) as u8; }
        pixel[3]=255;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    DynamicImage::ImageRgba8(image).write_to(&mut tmp,ImageFormat::Png)?;
    tmp.persist(&dst)?;
    Ok(Some(dst))
}

fn raster(read: impl std::io::BufRead + std::io::Seek) -> Result<RgbaImage> {
    let mut reader = image::ImageReader::new(read).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128*1024*1024);
    reader.limits(limits);
    Ok(reader.decode()?.thumbnail(192,144).into_rgba8())
}

fn svg(data: &[u8]) -> Result<RgbaImage> {
    let mut options = usvg::Options::default();
    if data.windows(5).any(|w| w == b"<text") { options.fontdb_mut().load_system_fonts(); }
    let tree = usvg::Tree::from_data(data,&options)?;
    let size = tree.size();
    let scale = (192./size.width()).min(144./size.height());
    let mut pixmap = tiny_skia::Pixmap::new(192,144).context("preview")?;
    resvg::render(&tree,tiny_skia::Transform::from_scale(scale,scale),&mut pixmap.as_mut());
    Ok(image::load_from_memory(&pixmap.encode_png()?)?.into_rgba8())
}

fn wave(peaks: &[f32]) -> RgbaImage {
    RgbaImage::from_fn(peaks.len() as u32,80, |x,y| {
        if (y as f32-40.).abs() <= peaks[x as usize]*39. { Rgba([105,197,211,255]) }
        else { Rgba([30,32,36,255]) }
    })
}

fn cube_preview(text: &str) -> Result<RgbaImage> {
    let mut size: Option<usize> = None;
    let mut entries = Vec::<[f32; 3]>::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') { continue; }
        if let Some(rest) = trimmed.strip_prefix("LUT_3D_SIZE") {
            size = rest.trim().parse::<usize>().ok();
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(r), Some(g), Some(b), None) = (parts.next(), parts.next(), parts.next(), parts.next())
            && let (Ok(r), Ok(g), Ok(b)) = (r.parse::<f32>(), g.parse::<f32>(), b.parse::<f32>())
            && r.is_finite() && g.is_finite() && b.is_finite()
        {
            entries.push([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]);
        }
    }
    let n = size.filter(|&n| n >= 2 && entries.len() >= n * n * n).context("invalid cube LUT")?;
    Ok(RgbaImage::from_fn(192, 64, |x, y| {
        let u = (x as f32 / 191.0) * (n - 1) as f32;
        let v = (y as f32 / 63.0) * (n - 1) as f32;
        let ri = (u.round() as usize).min(n - 1);
        let gi = (v.round() as usize).min(n - 1);
        let bi = ((u * 0.5 + v * 0.5).round() as usize).min(n - 1);
        let [r, g, b] = entries[bi * n * n + gi * n + ri];
        Rgba([(r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8, 255])
    }))
}

pub fn snippet(src: &Path) -> Result<String> {
    let lower = src.to_string_lossy().to_ascii_lowercase();
    let ext = src.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if matches!(ext.as_str(),"mp4"|"mkv"|"webm"|"mov") {
        let video = rf_player::open(src)?;
        let frame = video.frame_at(0.)?;
        return Ok(format!("{} × {} · {:.2} s",frame.width,frame.height,video.duration()));
    }
    if matches!(ext.as_str(),"png"|"jpg"|"jpeg"|"webp"|"bmp"|"gif"|"ico") {
        let (w, h) = image::image_dimensions(src)?;
        return Ok(format!("{w} × {h} px"));
    }
    if matches!(ext.as_str(),"wav"|"flac"|"ogg"|"mp3") {
        let reader = rf_convert::audio::AudioReader::open(src)?;
        return Ok(format!("{} Hz · {} ch", reader.sample_rate, reader.channels));
    }
    if lower.ends_with(".codex.json") {
        let doc: creative::CodexDoc = serde_json::from_slice(&std::fs::read(src)?)?;
        let first = doc.tables.first().map(|t| t.name.as_str())
            .or_else(|| doc.dialogues.first().map(|d| d.speaker.as_str()))
            .unwrap_or("");
        return Ok(format!("{} × {} · {}", doc.tables.len(), doc.dialogues.len(), first));
    }
    if ext == "xlsx" {
        use calamine::Reader;
        let book: calamine::Xlsx<_> = calamine::Xlsx::new(std::io::BufReader::new(std::fs::File::open(src)?))?;
        let names = book.sheet_names();
        return Ok(names.into_iter().take(4).collect::<Vec<_>>().join(", "));
    }
    if !matches!(ext.as_str(),"txt"|"json"|"tsv"|"csv"|"vtt"|"srt"|"md"|"lua"|"js"|"rs"|"cube") { return Ok(String::new()); }
    let mut data = Vec::new();
    std::fs::File::open(src)?.take(2048).read_to_end(&mut data)?;
    Ok(String::from_utf8_lossy(&data).lines().take(4).map(|s| s.chars().take(36).collect::<String>()).collect::<Vec<_>>().join("\n"))
}

#[test]
fn svg_and_cache_are_content_addressed() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("mark.svg");
    let stop = AtomicBool::new(false);
    let mut paths = Vec::new();
    for color in ["#ff0000","#00ff00"] {
        std::fs::write(&path,format!(r#"<svg width="16" height="16"><rect width="8" height="8" fill="{color}"/></svg>"#))?;
        let p = thumbnail(root.path(),"mark.svg",&stop)?.unwrap();
        assert_eq!(image::open(&p)?.into_rgba8()[(0,0)][paths.len()],255);
        assert_eq!(thumbnail(root.path(),"mark.svg",&stop)?,Some(p.clone()));
        paths.push(p);
    }
    assert_ne!(paths[0],paths[1]);
    stop.store(true,Ordering::Relaxed);
    assert!(thumbnail(root.path(),"mark.svg",&stop).is_err());
    Ok(())
}

#[test]
fn cube_lut_thumbnail_and_codex_snippet_work() -> Result<()> {
    let root = tempfile::tempdir()?;
    let stop = AtomicBool::new(false);
    let lut = creative::export_cube_lut("warm", 4, &creative::ColorGrade::default());
    std::fs::write(root.path().join("warm.cube"), lut)?;
    let thumb = thumbnail(root.path(), "warm.cube", &stop)?.unwrap();
    let img = image::open(&thumb)?.into_rgba8();
    assert_eq!(img.dimensions(), (192, 64));

    let mut codex = creative::CodexDoc::new("Items");
    codex.add_table("weapons", vec!["name".into()]);
    codex.add_dialogue("d1", "Hero", "Ready", None);
    let codex_path = root.path().join("items.codex.json");
    std::fs::write(&codex_path, serde_json::to_vec(&codex)?)?;
    assert_eq!(snippet(&codex_path)?, "1 × 1 · weapons");
    Ok(())
}
