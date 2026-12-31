//! Structured inspection, frame preview rendering, clip/keyframe/caption editing and atomic
//! batching for Kadrel Motion.

use std::path::Path;

use apps::mcp_image::{CropRegion, PreviewOptions};
use creative::{CaptionCue, MotionClip, MotionDoc, MotionKeyframe};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::render;

pub fn doc_summary(doc: &MotionDoc, playhead_ms: u64, selected_clip: Option<usize>) -> Value {
    let clips: Vec<Value> = doc
        .clips
        .iter()
        .enumerate()
        .map(|(i, c)| {
            json!({
                "index": i,
                "id": c.id,
                "track": c.track,
                "start_ms": c.start_ms,
                "duration_ms": c.duration_ms,
                "end_ms": c.start_ms.saturating_add(c.duration_ms),
                "label": c.label,
                "asset_id": c.asset_id,
                "opacity": c.opacity,
                "trim_in_ms": c.trim_in_ms,
                "keyframes": c.keyframes,
                "selected": selected_clip == Some(i),
            })
        })
        .collect();
    let captions: Vec<Value> = doc
        .captions
        .iter()
        .enumerate()
        .map(|(i, c)| json!({ "index": i, "start_ms": c.start_ms, "end_ms": c.end_ms, "text": c.text }))
        .collect();
    json!({
        "name": doc.name,
        "fps": doc.fps,
        "duration_ms": doc.duration_ms(),
        "playhead_ms": playhead_ms,
        "selected_clip": selected_clip,
        "clips": clips,
        "captions": captions,
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewArgs {
    pub time_ms: Option<u64>,
    pub max_size: Option<u32>,
    pub region: Option<CropRegion>,
    pub grid: Option<bool>,
}

pub fn render_preview_value(
    doc: &MotionDoc,
    project_root: Option<&Path>,
    playhead_ms: u64,
    args: &PreviewArgs,
) -> Result<Value, String> {
    let at_ms = args.time_ms.unwrap_or(playhead_ms);
    let max_size = args.max_size.unwrap_or(768).clamp(64, 1920);
    let img = render::render_frame(
        doc,
        project_root,
        at_ms,
        render::PREVIEW_WIDTH,
        render::PREVIEW_HEIGHT,
    )
    .map_err(|e| format!("{e:#}"))?;
    let mut meta = Map::new();
    meta.insert("time_ms".into(), json!(at_ms));
    meta.insert("fps".into(), json!(doc.fps));
    meta.insert("duration_ms".into(), json!(doc.duration_ms()));
    apps::mcp_image::encode_rgba_preview(
        img,
        &PreviewOptions {
            max_size,
            region: args.region,
            grid: args.grid.unwrap_or(false),
            doc_size: Some((render::PREVIEW_WIDTH as f32, render::PREVIEW_HEIGHT as f32)),
            ..PreviewOptions::default()
        },
        meta,
    )
    .map_err(|e| format!("{e:#}"))
}

pub fn resolve_clip(doc: &MotionDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.clips
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| format!("clip `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.clips.len() {
            Ok(idx)
        } else {
            Err(format!("clip index {idx} out of range"))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn split_clip_at(doc: &mut MotionDoc, index: usize, at_ms: u64) -> Result<usize, String> {
    let clip = doc.clips.get(index).cloned().ok_or("clip not found")?;
    let end_ms = clip.start_ms.saturating_add(clip.duration_ms);
    if at_ms <= clip.start_ms || at_ms >= end_ms {
        return Err(format!("split time {at_ms} ms must lie strictly inside {}..{end_ms} ms", clip.start_ms));
    }
    let local_ms = at_ms - clip.start_ms;
    let rem_ms = clip.duration_ms - local_ms;
    let mid = (!clip.keyframes.is_empty()).then(|| render::eval_clip_transform(&clip, local_ms));
    let mut left_kfs: Vec<MotionKeyframe> = clip.keyframes.iter().filter(|k| k.time_ms <= local_ms).cloned().collect();
    let mut right_kfs: Vec<MotionKeyframe> = clip
        .keyframes
        .iter()
        .filter(|k| k.time_ms > local_ms)
        .map(|k| MotionKeyframe { time_ms: k.time_ms - local_ms, ..k.clone() })
        .collect();
    if let Some((x, y, scale, opacity)) = mid {
        if !left_kfs.iter().any(|k| k.time_ms == local_ms) {
            left_kfs.push(MotionKeyframe { time_ms: local_ms, x, y, scale, opacity });
        }
        if !right_kfs.iter().any(|k| k.time_ms == 0) {
            right_kfs.insert(0, MotionKeyframe { time_ms: 0, x, y, scale, opacity });
        }
    }
    let new_id = (doc.clips.len() + 1..)
        .map(|n| format!("clip-{n}"))
        .find(|cand| doc.clips.iter().all(|c| c.id != *cand))
        .unwrap_or_else(|| format!("clip-{}", doc.clips.len() + 1));
    let right_clip = MotionClip {
        id: new_id,
        track: clip.track.clone(),
        start_ms: at_ms,
        duration_ms: rem_ms,
        asset_id: clip.asset_id.clone(),
        label: format!("{} (2)", clip.label),
        opacity: clip.opacity,
        trim_in_ms: clip.trim_in_ms.saturating_add(local_ms),
        keyframes: right_kfs,
    };
    doc.clips[index].duration_ms = local_ms;
    doc.clips[index].keyframes = left_kfs;
    doc.clips.insert(index + 1, right_clip);
    Ok(index + 1)
}

pub fn apply_set_keyframe(
    doc: &mut MotionDoc,
    index: usize,
    time_ms: u64,
    x: Option<f32>,
    y: Option<f32>,
    scale: Option<f32>,
    opacity: Option<f32>,
) -> Result<(), String> {
    let clip = doc.clips.get_mut(index).ok_or("clip not found")?;
    let t = time_ms.min(clip.duration_ms);
    let (cur_x, cur_y, cur_s, cur_o) = render::eval_clip_transform(clip, t);
    let kf = MotionKeyframe {
        time_ms: t,
        x: x.unwrap_or(cur_x),
        y: y.unwrap_or(cur_y),
        scale: scale.unwrap_or(cur_s).clamp(0.05, 8.0),
        opacity: opacity.unwrap_or(cur_o).clamp(0.0, 1.0),
    };
    if let Some(existing) = clip.keyframes.iter_mut().find(|k| k.time_ms == t) {
        *existing = kf;
    } else {
        clip.keyframes.push(kf);
        clip.keyframes.sort_by_key(|k| k.time_ms);
    }
    Ok(())
}

pub fn run_atomic_batch(
    doc: &MotionDoc,
    playhead_ms: u64,
    mut selected: Option<usize>,
    ops: &[Value],
) -> Result<(MotionDoc, Option<usize>), String> {
    if ops.is_empty() {
        return Err("batch `ops` must not be empty".into());
    }
    if ops.len() > 256 {
        return Err("batch exceeds maximum of 256 ops".into());
    }
    let mut next = doc.clone();
    for (idx, step) in ops.iter().enumerate() {
        let op = step["op"]
            .as_str()
            .or_else(|| step["do"].as_str())
            .ok_or_else(|| format!("batch step #{idx} missing `op`"))?;
        let args = if step.get("with").is_some() { &step["with"] } else { step };
        // Keep early validation errors inside this step so every failure names its index.
        let res: Result<(), String> = (|| match op {
            "add-clip" => {
                let id = (next.clips.len() + 1..)
                    .map(|n| format!("clip-{n}"))
                    .find(|cand| next.clips.iter().all(|c| c.id != *cand))
                    .unwrap_or_else(|| format!("clip-{}", next.clips.len() + 1));
                next.clips.push(MotionClip {
                    id,
                    track: args["track"].as_str().unwrap_or("video").to_owned(),
                    start_ms: args["start_ms"].as_u64().unwrap_or(0),
                    duration_ms: args["duration_ms"].as_u64().unwrap_or(2000).max(1),
                    asset_id: args["asset_id"].as_str().map(str::to_owned),
                    label: args["label"].as_str().unwrap_or("Clip").to_owned(),
                    opacity: (args["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0),
                    trim_in_ms: args["trim_in_ms"].as_u64().unwrap_or(0),
                    keyframes: Vec::new(),
                });
                selected = Some(next.clips.len() - 1);
                Ok(())
            }
            "update-clip" => {
                let ci = resolve_clip(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                let c = &mut next.clips[ci];
                if let Some(v) = args["track"].as_str() { c.track = v.to_owned(); }
                if let Some(v) = args["start_ms"].as_u64() { c.start_ms = v; }
                if let Some(v) = args["duration_ms"].as_u64() { c.duration_ms = v.max(1); }
                if let Some(v) = args["label"].as_str() { c.label = v.to_owned(); }
                if let Some(v) = args["opacity"].as_f64() { c.opacity = (v as f32).clamp(0.0, 1.0); }
                if let Some(v) = args["trim_in_ms"].as_u64() { c.trim_in_ms = v; }
                selected = Some(ci);
                Ok(())
            }
            "remove-clip" => {
                let ci = resolve_clip(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                next.clips.remove(ci);
                selected = selected.filter(|&s| s != ci).map(|s| if s > ci { s - 1 } else { s });
                Ok(())
            }
            "split-clip" => {
                let ci = resolve_clip(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                let at = args["at_ms"].as_u64().unwrap_or(playhead_ms);
                selected = Some(split_clip_at(&mut next, ci, at)?);
                Ok(())
            }
            "set-keyframe" => {
                let ci = resolve_clip(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                let t = args["time_ms"].as_u64().ok_or("missing time_ms")?;
                apply_set_keyframe(
                    &mut next,
                    ci,
                    t,
                    args["x"].as_f64().map(|v| v as f32),
                    args["y"].as_f64().map(|v| v as f32),
                    args["scale"].as_f64().map(|v| v as f32),
                    args["opacity"].as_f64().map(|v| v as f32),
                )?;
                selected = Some(ci);
                Ok(())
            }
            "remove-keyframe" => {
                let ci = resolve_clip(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                let t = args["time_ms"].as_u64().ok_or("missing time_ms")?;
                next.clips[ci].keyframes.retain(|k| k.time_ms != t);
                Ok(())
            }
            "add-caption" => {
                let s = args["start_ms"].as_u64().ok_or("missing start_ms")?;
                let e = args["end_ms"].as_u64().ok_or("missing end_ms")?;
                let text = args["text"].as_str().ok_or("missing text")?.to_owned();
                if e <= s {
                    return Err("end_ms must exceed start_ms".into());
                }
                next.captions.push(CaptionCue { start_ms: s, end_ms: e, text });
                Ok(())
            }
            "update-caption" => {
                let ci = args["index"].as_u64().ok_or("missing index")? as usize;
                let cap = next.captions.get_mut(ci).ok_or("caption index out of range")?;
                let s = args["start_ms"].as_u64().unwrap_or(cap.start_ms);
                let e = args["end_ms"].as_u64().unwrap_or(cap.end_ms);
                if e <= s {
                    return Err("end_ms must exceed start_ms".into());
                }
                cap.start_ms = s;
                cap.end_ms = e;
                if let Some(txt) = args["text"].as_str() {
                    cap.text = txt.to_owned();
                }
                Ok(())
            }
            "remove-caption" => {
                let ci = args["index"].as_u64().ok_or("missing index")? as usize;
                if ci >= next.captions.len() {
                    return Err("caption index out of range".into());
                }
                next.captions.remove(ci);
                Ok(())
            }
            "set-fps" => {
                let fps = args["fps"].as_f64().ok_or("missing fps")? as f32;
                next.fps = fps.clamp(1.0, 240.0);
                Ok(())
            }
            other => Err(format!("unsupported batch op `{other}`")),
        })();
        res.map_err(|e| format!("batch step #{idx} failed: {e}"))?;
    }
    Ok((next, selected))
}

#[cfg(test)]
#[path = "../creative_tests/preview.rs"]
mod preview_tests;

#[test]
fn batch_preserves_selection_by_identity_and_reports_invalid_step() {
    let empty = MotionDoc::default();
    let add = json!({"op":"add-clip"});
    let (pair, selected) = run_atomic_batch(&empty, 0, None, &[add.clone(), add.clone()]).unwrap();
    assert_eq!(selected, Some(1));
    let remove = json!({"op":"remove-clip", "index":0});
    let (one, selected) = run_atomic_batch(&pair, 0, selected, &[remove.clone()]).unwrap();
    assert_eq!(selected, Some(0));
    assert_eq!(one.clips[0], pair.clips[1]);
    let (_, selected) = run_atomic_batch(&one, 0, selected, &[remove]).unwrap();
    assert_eq!(selected, None);
    let err = run_atomic_batch(&empty, 0, None, &[add, json!({"op":"set-fps"})]).unwrap_err();
    assert!(err.contains("step #1"), "{err}");
}

#[test]
fn preview_history_and_project_round_trip() {
    let empty = MotionDoc::default();
    let populated = preview_tests::check_batch(&empty, serde_json::json!({"op":"add-clip","track":"camera","start_ms":0,"duration_ms":2000,"label":"Intro"}), |steps| {
        run_atomic_batch(&empty, 0, None, steps).map(|(doc, _)| doc)
    });
    preview_tests::check_document(empty, populated, creative::AssetKind::Motion, |doc, region| {
        render_preview_value(doc, None, 0, &PreviewArgs { max_size: Some(128), region, ..Default::default() })
    });
}
