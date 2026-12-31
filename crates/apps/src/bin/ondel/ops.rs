//! Structured audio session inspection, visual waveform/mixer preview, full track updates and
//! loudness/mix analysis for Ondel Audio.

use apps::mcp_image::{CropRegion, PreviewOptions, draw_pill};
use creative::{AudioDoc, peak_db, rms_db};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::recording;

pub fn doc_summary(doc: &AudioDoc, selected: Option<usize>) -> Value {
    let tracks: Vec<Value> = doc
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let src = doc.sources.get(&t.id);
            let duration_ms = src.map(|s| s.frames.saturating_mul(1000) / u64::from(doc.sample_rate_hz.max(1)));
            json!({
                "index": i,
                "id": t.id,
                "name": t.name,
                "gain_db": t.gain_db,
                "pan": t.pan,
                "muted": t.muted,
                "solo": t.solo,
                "eq_low_db": t.eq_low_db,
                "eq_high_db": t.eq_high_db,
                "trim_start_ms": t.trim_start_ms,
                "trim_end_ms": t.trim_end_ms,
                "asset_id": t.asset_id,
                "has_audio": src.is_some(),
                "duration_ms": duration_ms,
                "selected": selected == Some(i),
            })
        })
        .collect();
    json!({
        "name": doc.name,
        "sample_rate_hz": doc.sample_rate_hz,
        "target_lufs": doc.target_lufs,
        "selected": selected,
        "tracks": tracks,
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewArgs {
    pub max_size: Option<u32>,
    pub region: Option<CropRegion>,
}

/// Renders a visual mixer & waveform lane image so agents can inspect audio levels and peaks.
pub fn render_preview_value(
    doc: &AudioDoc,
    selected: Option<usize>,
    args: &PreviewArgs,
) -> Result<Value, String> {
    let w = 680u32;
    let lane_h = 74u32;
    let header_h = 34u32;
    let count = doc.tracks.len().max(1) as u32;
    let h = (header_h + count * lane_h + 12).clamp(120, 1200);
    let mut img = RgbaImage::from_pixel(w, h, Rgba([20, 22, 28, 255]));

    draw_pill(
        &mut img,
        12,
        10,
        &format!("ONDEL {}HZ LUFS:{:.1} TRK:{}", doc.sample_rate_hz, doc.target_lufs, doc.tracks.len()),
        Rgba([30, 41, 59, 255]),
        Rgba([226, 232, 240, 255]),
    );

    if doc.tracks.is_empty() {
        draw_pill(&mut img, 20, 56, "EMPTY SESSION", Rgba([51, 65, 85, 255]), Rgba([203, 213, 225, 255]));
    } else {
        for (i, tr) in doc.tracks.iter().enumerate() {
            let y0 = header_h + i as u32 * lane_h;
            let y1 = (y0 + lane_h - 6).min(h - 1);
            let is_sel = selected == Some(i);
            let lane_bg = if is_sel { Rgba([30, 42, 58, 255]) } else { Rgba([26, 30, 38, 255]) };
            for y in y0..y1 {
                for x in 10..(w - 10) {
                    img.put_pixel(x, y, lane_bg);
                }
            }
            let wave_x0 = 175u32;
            let wave_x1 = w - 18;
            let mid_y = (y0 + y1) as f32 * 0.5;
            let max_amp = (lane_h as f32 * 0.36).max(8.0);
            let wave_col = if tr.muted {
                Rgba([100, 116, 139, 255])
            } else if tr.solo {
                Rgba([250, 204, 21, 255])
            } else {
                Rgba([34, 211, 238, 255])
            };
            if let Some(src) = doc.sources.get(&tr.id)
                && !src.peaks.is_empty()
            {
                let span = (wave_x1 - wave_x0).max(1);
                for x in wave_x0..wave_x1 {
                    let idx = ((x - wave_x0) as usize * src.peaks.len()) / span as usize;
                    let amp = src.peaks[idx.min(src.peaks.len() - 1)].clamp(0.0, 1.0) * max_amp;
                    let top = (mid_y - amp).round().max(y0 as f32 + 2.0) as u32;
                    let bot = (mid_y + amp).round().min(y1 as f32 - 2.0) as u32;
                    for y in top..=bot {
                        img.put_pixel(x, y, wave_col);
                    }
                }
            } else {
                let y_line = mid_y.round() as u32;
                for x in wave_x0..wave_x1 {
                    img.put_pixel(x, y_line, Rgba([71, 85, 105, 255]));
                }
            }
            let flags = format!(
                "{}{}",
                if tr.muted { "M " } else { "" },
                if tr.solo { "S" } else { "" }
            );
            draw_pill(&mut img, 16, y0 as i32 + 8, &format!("{i}:{}", tr.name), Rgba([15, 23, 42, 230]), Rgba([248, 250, 252, 255]));
            draw_pill(
                &mut img,
                16,
                y0 as i32 + 26,
                &format!("{:+.1}DB P:{:+.1} {flags}", tr.gain_db, tr.pan),
                Rgba([30, 41, 59, 230]),
                Rgba([148, 163, 184, 255]),
            );
        }
    }

    let mut meta = Map::new();
    meta.insert("tracks".into(), json!(doc.tracks.len()));
    meta.insert("sample_rate_hz".into(), json!(doc.sample_rate_hz));
    apps::mcp_image::encode_rgba_preview(
        img,
        &PreviewOptions {
            max_size: args.max_size.unwrap_or(768).clamp(64, 1920),
            region: args.region,
            ..PreviewOptions::default()
        },
        meta,
    )
    .map_err(|e| format!("{e:#}"))
}

pub fn resolve_track(doc: &AudioDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.tracks
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| format!("track `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.tracks.len() {
            Ok(idx)
        } else {
            Err(format!("track index {idx} out of range"))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn analyze_mix(doc: &AudioDoc) -> Result<Value, String> {
    let mix = recording::mix_doc(doc).map_err(|e| format!("{e:#}"))?;
    let frames = (mix.len() / 2) as u64;
    let duration_ms = frames.saturating_mul(1000) / u64::from(doc.sample_rate_hz.max(1));
    let pk = peak_db(&mix);
    let rms = rms_db(&mix);
    let approx_lufs = rms - 0.691;
    let per_track: Vec<Value> = doc
        .tracks
        .iter()
        .map(|t| {
            let tr_rms = recording::track_rms_db(doc, &t.id).ok();
            json!({ "id": t.id, "name": t.name, "muted": t.muted, "solo": t.solo, "rms_db": tr_rms })
        })
        .collect();
    Ok(json!({
        "sample_rate_hz": doc.sample_rate_hz,
        "frames": frames,
        "duration_ms": duration_ms,
        "peak_db": pk,
        "rms_db": rms,
        "approx_lufs": approx_lufs,
        "target_lufs": doc.target_lufs,
        "headroom_db": -pk,
        "tracks": per_track,
    }))
}

#[cfg(test)]
#[path = "../creative_tests/preview.rs"]
mod preview_tests;

#[test]
fn preview_history_and_project_round_trip() {
    let empty = AudioDoc::default();
    let mut populated = empty.clone();
    populated.tracks.push(creative::AudioTrack {
        id: "track-1".into(), name: "Voice".into(), ..Default::default()
    });
    preview_tests::check_document(empty, populated, creative::AssetKind::Audio, |doc, region| {
        render_preview_value(doc, None, &PreviewArgs { max_size: Some(128), region })
    });
}
