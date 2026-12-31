//! Software frame compositor, keyframe evaluator, animated GIF and PNG exporters for Kadrel Motion.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::Result;
use creative::{MotionClip, MotionDoc, MotionKeyframe, StudioProject};
use image::codecs::gif::{GifEncoder, Repeat};
use image::codecs::png::PngEncoder;
use image::{Delay, Frame, ImageEncoder, Rgba, RgbaImage};

/// Maximum animated GIF frame count to keep memory usage bounded.
pub const MAX_GIF_FRAMES: usize = 120;
/// Default preview/PNG render resolution.
pub const PREVIEW_WIDTH: u32 = 640;
pub const PREVIEW_HEIGHT: u32 = 360;
/// Default GIF export resolution.
pub const GIF_WIDTH: u32 = 480;
pub const GIF_HEIGHT: u32 = 270;

/// Linearly interpolates `(x, y, scale, opacity)` across `clip.keyframes` (sorted by `time_ms`).
///
/// Defaults to `(0.0, 0.0, 1.0, clip.opacity)` when the clip has no keyframes.
/// `time_ms` is evaluated in the same coordinate space as `MotionKeyframe::time_ms`.
pub fn eval_clip_transform(clip: &MotionClip, time_ms: u64) -> (f32, f32, f32, f32) {
    if clip.keyframes.is_empty() {
        return (0.0, 0.0, 1.0, clip.opacity.clamp(0.0, 1.0));
    }

    let mut kfs: Vec<&MotionKeyframe> = clip.keyframes.iter().collect();
    kfs.sort_by_key(|k| k.time_ms);

    let first = kfs[0];
    if time_ms <= first.time_ms {
        return (first.x, first.y, first.scale.max(0.01), first.opacity.clamp(0.0, 1.0));
    }

    let last = kfs[kfs.len() - 1];
    if time_ms >= last.time_ms {
        return (last.x, last.y, last.scale.max(0.01), last.opacity.clamp(0.0, 1.0));
    }

    for pair in kfs.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if time_ms >= a.time_ms && time_ms <= b.time_ms {
            let span = (b.time_ms - a.time_ms) as f32;
            let t = if span > 0.0 {
                (time_ms - a.time_ms) as f32 / span
            } else {
                0.0
            };
            let lerp = |u: f32, v: f32| u + (v - u) * t;
            return (
                lerp(a.x, b.x),
                lerp(a.y, b.y),
                lerp(a.scale, b.scale).max(0.01),
                lerp(a.opacity, b.opacity).clamp(0.0, 1.0),
            );
        }
    }

    (last.x, last.y, last.scale.max(0.01), last.opacity.clamp(0.0, 1.0))
}

/// Renders a single composited RGBA frame of `doc` at `time_ms`.
pub fn render_frame(
    doc: &MotionDoc,
    project_root: Option<&Path>,
    time_ms: u64,
    width: u32,
    height: u32,
) -> Result<RgbaImage> {
    let w = width.max(1);
    let h = height.max(1);
    let mut canvas = RgbaImage::from_fn(w, h, |x, y| {
        let vig_x = (x as f32 / w as f32 - 0.5).abs();
        let vig_y = (y as f32 / h as f32 - 0.5).abs();
        let vig = ((vig_x * vig_x + vig_y * vig_y) * 18.0).min(12.0) as u8;
        let base_r = 18u8.saturating_sub(vig / 2);
        let base_g = 21u8.saturating_sub(vig / 2);
        let base_b = 28u8.saturating_sub(vig / 3);
        Rgba([base_r, base_g, base_b, 255])
    });

    // Subtle studio safe-area grid lines.
    draw_subtle_grid(&mut canvas);

    let project = project_root.and_then(|root| StudioProject::open(root).ok());

    for clip in &doc.clips {
        let end_ms = clip.start_ms.saturating_add(clip.duration_ms);
        if time_ms < clip.start_ms || time_ms >= end_ms {
            continue;
        }
        // Audio-only tracks do not occlude visual layers.
        if clip.track.eq_ignore_ascii_case("audio") {
            continue;
        }

        let local_ms = time_ms.saturating_sub(clip.start_ms);
        let (tx, ty, scale, opacity) = eval_clip_transform(clip, local_ms);
        if opacity <= 0.001 {
            continue;
        }

        let base_w = ((w as f32 * 0.72) * scale).round().max(1.0) as u32;
        let base_h = ((h as f32 * 0.72) * scale).round().max(1.0) as u32;
        let sx = w as f32 / PREVIEW_WIDTH as f32;
        let sy = h as f32 / PREVIEW_HEIGHT as f32;
        let cx = w as f32 * 0.5 + tx * sx;
        let cy = h as f32 * 0.5 + ty * sy;
        let dst_x = (cx - base_w as f32 * 0.5).round() as i32;
        let dst_y = (cy - base_h as f32 * 0.5).round() as i32;

        if let Some(video_path) = resolve_video_path(project.as_ref(), clip.asset_id.as_deref()) {
            let secs = (clip.trim_in_ms.saturating_add(local_ms)) as f64 / 1000.0;
            if let Some(decoded) = decode_video_frame(&video_path, secs, base_w, base_h) {
                composite_rgba(&mut canvas, &decoded, dst_x, dst_y, opacity);
                continue;
            }
        }

        draw_clip_card(&mut canvas, clip, dst_x, dst_y, base_w, base_h, opacity);
    }

    if let Some(cue) = doc
        .captions
        .iter()
        .find(|c| time_ms >= c.start_ms && time_ms <= c.end_ms)
    {
        draw_caption_bar(&mut canvas, &cue.text);
    }

    Ok(canvas)
}

/// Renders sequence frames at `doc.fps.clamp(1.0, 15.0)` (capped at 120 frames) and encodes an animated GIF.
pub fn encode_gif(doc: &MotionDoc, project_root: Option<&Path>) -> Result<Vec<u8>> {
    anyhow::ensure!(
        !doc.clips.is_empty() || !doc.captions.is_empty(),
        "{}",
        t!("Arquivo vazio.")
    );

    let max_caption_ms = doc.captions.iter().map(|c| c.end_ms).max().unwrap_or(0);
    let total_ms = doc.duration_ms().max(max_caption_ms).max(100);
    let fps = doc.fps.clamp(1.0, 15.0);
    let raw_frames = ((total_ms as f32 / 1000.0) * fps).ceil() as usize;
    let frame_count = raw_frames.clamp(1, MAX_GIF_FRAMES);
    let delay_ms = ((1000.0 / fps).round() as u32).max(20);

    let mut out = Vec::new();
    {
        let mut encoder = GifEncoder::new_with_speed(&mut out, 10);
        encoder.set_repeat(Repeat::Infinite)?;
        for i in 0..frame_count {
            let t_ms = if frame_count > 1 {
                total_ms.saturating_mul(i as u64) / (frame_count as u64 - 1)
            } else {
                0
            };
            // Clamp slightly inside end so the final clip remains visible on the last frame.
            let sample_ms = t_ms.min(total_ms.saturating_sub(1));
            let img = render_frame(doc, project_root, sample_ms, GIF_WIDTH, GIF_HEIGHT)?;
            let frame = Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(delay_ms, 1));
            encoder.encode_frame(frame)?;
        }
    }

    Ok(out)
}

/// Renders sequence frames at `doc.fps` (capped at 300 frames) and encodes an H.264 MP4 via `system::film`.
pub fn encode_mp4(doc: &MotionDoc, project_root: Option<&Path>) -> Result<Vec<u8>> {
    anyhow::ensure!(
        !doc.clips.is_empty() || !doc.captions.is_empty(),
        "{}",
        t!("Arquivo vazio.")
    );
    let max_caption_ms = doc.captions.iter().map(|c| c.end_ms).max().unwrap_or(0);
    let total_ms = doc.duration_ms().max(max_caption_ms).max(100);
    let fps = f64::from(doc.fps.clamp(1.0, 30.0));
    let frame_count = (((total_ms as f64 / 1000.0) * fps).ceil() as usize).clamp(1, 300);
    let w = PREVIEW_WIDTH & !1;
    let h = PREVIEW_HEIGHT & !1;

    let tmp = std::env::temp_dir().join(format!(
        "kadrel-export-{}-{}.mp4",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let result = (|| -> Result<Vec<u8>> {
        let film = system::film::Film::new(&tmp, w, h, fps, false)?;
        for i in 0..frame_count {
            let t_ms = if frame_count > 1 {
                total_ms.saturating_mul(i as u64) / (frame_count as u64 - 1)
            } else {
                0
            };
            let sample_ms = t_ms.min(total_ms.saturating_sub(1));
            let img = render_frame(doc, project_root, sample_ms, w, h)?;
            let mut bgra = img.into_raw();
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            film.picture(&bgra, w, i as f64 / fps)?;
        }
        film.finish()?;
        let bytes = std::fs::read(&tmp)?;
        Ok(bytes)
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Renders a single frame at `time_ms` and encodes it as PNG bytes.
pub fn encode_frame_png(
    doc: &MotionDoc,
    project_root: Option<&Path>,
    time_ms: u64,
) -> Result<Vec<u8>> {
    let img = render_frame(doc, project_root, time_ms, PREVIEW_WIDTH, PREVIEW_HEIGHT)?;
    let mut out = Vec::new();
    PngEncoder::new(Cursor::new(&mut out)).write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(out)
}

fn resolve_video_path(project: Option<&StudioProject>, asset_id: Option<&str>) -> Option<PathBuf> {
    let (project, id) = (project?, asset_id?);
    let rec = project.manifest.assets.iter().find(|a| a.id == id)?;
    let path = creative::library::resolve(&project.root, &rec.source_rel).ok()?;
    let ext = path.extension().and_then(|e| e.to_str())?.to_ascii_lowercase();
    if matches!(ext.as_str(), "mp4" | "mkv" | "webm" | "mov") && path.is_file() {
        Some(path)
    } else {
        None
    }
}

fn decode_video_frame(path: &Path, secs: f64, width: u32, height: u32) -> Option<RgbaImage> {
    let video = rf_player::open(path).ok()?;
    let clamped_secs = secs.clamp(0.0, video.duration().max(0.0));
    let frame = video.frame_at(clamped_secs).ok()?;
    let mut pixels = rf_player::to_bgra(&frame, width.max(1), height.max(1));
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    RgbaImage::from_raw(width.max(1), height.max(1), pixels)
}

fn blend_pixel(dst: &mut Rgba<u8>, src: Rgba<u8>, opacity: f32) {
    let a = ((src.0[3] as f32 / 255.0) * opacity).clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    for i in 0..3 {
        let v = src.0[i] as f32 * a + dst.0[i] as f32 * inv;
        dst.0[i] = v.round().clamp(0.0, 255.0) as u8;
    }
    dst.0[3] = 255;
}

fn composite_rgba(canvas: &mut RgbaImage, src: &RgbaImage, dst_x: i32, dst_y: i32, opacity: f32) {
    let (cw, ch) = (canvas.width() as i32, canvas.height() as i32);
    let (sw, sh) = (src.width() as i32, src.height() as i32);

    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + sw).min(cw);
    let y1 = (dst_y + sh).min(ch);

    for y in y0..y1 {
        for x in x0..x1 {
            let p = *src.get_pixel((x - dst_x) as u32, (y - dst_y) as u32);
            blend_pixel(canvas.get_pixel_mut(x as u32, y as u32), p, opacity);
        }
    }
}

fn draw_subtle_grid(canvas: &mut RgbaImage) {
    let (w, h) = canvas.dimensions();
    let grid = Rgba([255, 255, 255, 10]);
    for gx in (w / 4..w).step_by((w / 4).max(1) as usize) {
        for y in 0..h {
            blend_pixel(canvas.get_pixel_mut(gx, y), grid, 1.0);
        }
    }
    for gy in (h / 3..h).step_by((h / 3).max(1) as usize) {
        for x in 0..w {
            blend_pixel(canvas.get_pixel_mut(x, gy), grid, 1.0);
        }
    }
}

fn track_accent(track: &str, id: &str) -> [u8; 3] {
    let lower = track.to_ascii_lowercase();
    if lower == "camera" {
        return [64, 132, 232];
    }
    if lower == "video" {
        return [120, 92, 230];
    }
    if lower == "vfx" {
        return [230, 118, 66];
    }
    let mut hash: u32 = 2166136261;
    for b in track.bytes().chain(id.bytes()) {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    [
        70 + (hash & 0x7F) as u8,
        80 + ((hash >> 8) & 0x6F) as u8,
        120 + ((hash >> 16) & 0x6F) as u8,
    ]
}

fn draw_clip_card(
    canvas: &mut RgbaImage,
    clip: &MotionClip,
    dst_x: i32,
    dst_y: i32,
    card_w: u32,
    card_h: u32,
    opacity: f32,
) {
    let (cw, ch) = (canvas.width() as i32, canvas.height() as i32);
    let sw = card_w as i32;
    let sh = card_h as i32;
    if sw <= 0 || sh <= 0 {
        return;
    }

    let [ar, ag, ab] = track_accent(&clip.track, &clip.id);
    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + sw).min(cw);
    let y1 = (dst_y + sh).min(ch);

    for y in y0..y1 {
        let ly = y - dst_y;
        let grad = ly as f32 / sh.max(1) as f32;
        let r = ((ar as f32 * (0.48 - 0.18 * grad)) + 16.0).clamp(0.0, 255.0) as u8;
        let g = ((ag as f32 * (0.48 - 0.18 * grad)) + 18.0).clamp(0.0, 255.0) as u8;
        let b = ((ab as f32 * (0.48 - 0.18 * grad)) + 24.0).clamp(0.0, 255.0) as u8;
        let border_y = ly < 2 || ly >= sh - 2;
        let accent_bar = ly >= 2 && ly < 7;

        for x in x0..x1 {
            let lx = x - dst_x;
            let border_x = lx < 2 || lx >= sw - 2;
            let color = if border_x || border_y {
                Rgba([
                    ar.saturating_add(45),
                    ag.saturating_add(45),
                    ab.saturating_add(45),
                    245,
                ])
            } else if accent_bar {
                Rgba([ar, ag, ab, 235])
            } else {
                Rgba([r, g, b, 230])
            };
            blend_pixel(canvas.get_pixel_mut(x as u32, y as u32), color, opacity);
        }
    }

    let title = if clip.label.is_empty() {
        clip.track.as_str()
    } else {
        clip.label.as_str()
    };
    let text_scale = if card_w >= 260 { 2 } else { 1 };
    draw_text_centered(
        canvas,
        title,
        dst_x + sw / 2,
        dst_y + sh / 2 - (7 * text_scale as i32) / 2,
        text_scale,
        Rgba([244, 246, 250, 255]),
        opacity,
    );
}

fn draw_caption_bar(canvas: &mut RgbaImage, text: &str) {
    let (w, h) = canvas.dimensions();
    let bar_h = (h / 7).max(28);
    let pad_x = (w / 14).max(16);
    let bar_y = h.saturating_sub(bar_h + (h / 20).max(8));
    let x0 = pad_x;
    let x1 = w.saturating_sub(pad_x);

    let fill = Rgba([8, 10, 14, 200]);
    let border = Rgba([220, 226, 238, 110]);
    for y in bar_y..(bar_y + bar_h).min(h) {
        let is_edge = y == bar_y || y + 1 == (bar_y + bar_h).min(h);
        for x in x0..x1 {
            let color = if is_edge { border } else { fill };
            blend_pixel(canvas.get_pixel_mut(x, y), color, 1.0);
        }
    }

    let text_scale = if w >= 480 { 2 } else { 1 };
    let ty = bar_y as i32 + (bar_h as i32 - 7 * text_scale as i32) / 2;
    draw_text_centered(
        canvas,
        text,
        (w / 2) as i32,
        ty,
        text_scale,
        Rgba([250, 250, 252, 255]),
        1.0,
    );
}

fn draw_text_centered(
    canvas: &mut RgbaImage,
    text: &str,
    center_x: i32,
    top_y: i32,
    scale: u32,
    color: Rgba<u8>,
    opacity: f32,
) {
    let line = text.lines().next().unwrap_or(text);
    let chars: Vec<char> = line.chars().take(36).collect();
    if chars.is_empty() {
        return;
    }
    let advance = (6 * scale) as i32;
    let total_w = chars.len() as i32 * advance - scale as i32;
    let mut x = center_x - total_w / 2;
    let (cw, ch) = (canvas.width() as i32, canvas.height() as i32);

    for ch_val in chars {
        let glyph = glyph_5x7(ch_val);
        for (row_idx, bits) in glyph.iter().enumerate() {
            for col_idx in 0..5 {
                if (bits >> (4 - col_idx)) & 1 == 1 {
                    for sy in 0..scale as i32 {
                        for sx in 0..scale as i32 {
                            let px = x + col_idx * scale as i32 + sx;
                            let py = top_y + row_idx as i32 * scale as i32 + sy;
                            if px >= 0 && py >= 0 && px < cw && py < ch {
                                blend_pixel(canvas.get_pixel_mut(px as u32, py as u32), color, opacity);
                            }
                        }
                    }
                }
            }
        }
        x += advance;
    }
}

/// Compact 5x7 uppercase bitmap font for legible software-rendered labels and captions.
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
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00100, 0b00100, 0b01000],
        ':' => [0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000],
        '-' | '–' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00010, 0b00100, 0b00100, 0b00000, 0b00100],
        ' ' => [0; 7],
        _ => [0b00000, 0b01110, 0b01010, 0b01010, 0b01010, 0b01110, 0b00000],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use creative::CaptionCue;
    use image::AnimationDecoder;
    use image::codecs::gif::GifDecoder;

    #[test]
    fn gif_export_produces_animated_frames_with_keyframes() {
        let mut doc = MotionDoc {
            name: "AnimTest".into(),
            fps: 10.0,
            ..Default::default()
        };
        doc.clips.push(MotionClip {
            id: "clip-1".into(),
            track: "camera".into(),
            start_ms: 0,
            duration_ms: 600,
            asset_id: None,
            label: "Intro".into(),
            opacity: 1.0,
            trim_in_ms: 0,
            keyframes: vec![
                MotionKeyframe {
                    time_ms: 0,
                    x: -120.0,
                    y: 0.0,
                    scale: 0.5,
                    opacity: 0.4,
                },
                MotionKeyframe {
                    time_ms: 600,
                    x: 120.0,
                    y: 0.0,
                    scale: 1.0,
                    opacity: 1.0,
                },
            ],
        });
        doc.captions.push(CaptionCue {
            start_ms: 0,
            end_ms: 600,
            text: "TEST".into(),
        });

        let bytes = encode_gif(&doc, None).expect("gif encoding should succeed");
        let decoder = GifDecoder::new(Cursor::new(&bytes)).expect("valid gif header");
        let frames = decoder.into_frames().collect_frames().expect("decode gif frames");

        assert!(frames.len() >= 2, "expected >= 2 animated frames, got {}", frames.len());
        let first = frames[0].buffer();
        let last = frames[frames.len() - 1].buffer();
        let changed = first
            .pixels()
            .zip(last.pixels())
            .any(|(a, b)| a.0 != b.0);
        assert!(changed, "expected pixel change across animated keyframes");

        // Verify empty sequence is rejected.
        assert!(encode_gif(&MotionDoc::default(), None).is_err());

        // Verify PNG frame export succeeds and has PNG magic bytes.
        let png = encode_frame_png(&doc, None, 300).expect("png encoding should succeed");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    #[cfg(windows)]
    fn mp4_export_writes_valid_iso_bmff_header() {
        let mut doc = MotionDoc {
            name: "Mp4Test".into(),
            fps: 10.0,
            ..Default::default()
        };
        doc.clips.push(MotionClip {
            id: "clip-1".into(),
            track: "camera".into(),
            start_ms: 0,
            duration_ms: 400,
            asset_id: None,
            label: "Intro".into(),
            opacity: 1.0,
            trim_in_ms: 0,
            keyframes: Vec::new(),
        });
        let bytes = encode_mp4(&doc, None).expect("mp4 encoding should succeed");
        assert!(bytes.len() > 1024, "expected non-trivial mp4 size, got {}", bytes.len());
        assert_eq!(&bytes[4..8], b"ftyp", "expected ISO BMFF ftyp box header");
        assert!(encode_mp4(&MotionDoc::default(), None).is_err());
    }
}
