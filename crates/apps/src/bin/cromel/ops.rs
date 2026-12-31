//! Structured inspection, visual preview rendering, layer/painting mutations and atomic batching
//! for Cromel Surface.

use std::path::Path;

use apps::mcp_image::{CropRegion, PreviewOptions};
use creative::{BrushStroke, ColorGrade, Point2, SurfaceDoc, SurfaceLayer};
use image::{ImageFormat, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{paint, raster};

pub fn doc_summary(doc: &SurfaceDoc, active_layer: Option<usize>) -> Value {
    let (w, h) = paint::canvas_dims(doc);
    let layers: Vec<Value> = doc
        .layers
        .iter()
        .enumerate()
        .map(|(i, l)| {
            json!({
                "index": i,
                "id": l.id,
                "name": l.name,
                "visible": l.visible,
                "opacity": l.opacity,
                "stroke_count": l.strokes.len(),
                "active": active_layer == Some(i),
            })
        })
        .collect();
    json!({
        "name": doc.name,
        "canvas_size": { "width": w, "height": h },
        "has_raster": doc.raster.is_some(),
        "channels": doc.channels,
        "grade": doc.grade,
        "active_layer": active_layer,
        "layers": layers,
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewArgs {
    pub mode: Option<String>,
    pub max_size: Option<u32>,
    pub region: Option<CropRegion>,
    pub grid: Option<bool>,
}

pub fn render_preview_value(doc: &SurfaceDoc, args: &PreviewArgs) -> Result<Value, String> {
    let mode = args.mode.as_deref().unwrap_or("canvas").trim().to_ascii_lowercase();
    let max_size = args.max_size.unwrap_or(768).clamp(64, 2048);
    let (rgba, doc_size) = if mode == "sphere" {
        let sz = max_size.clamp(64, 512);
        let img = apps::mcp_image::over_solid(paint::render_pbr_sphere(doc, sz), [24, 24, 27]);
        (img, Some((sz as f32, sz as f32)))
    } else {
        let (cw, ch) = paint::canvas_dims(doc);
        let img = if paint::has_content(doc) {
            let full = paint::composite(doc, false).map_err(|e| format!("{e:#}"))?;
            apps::mcp_image::over_checkerboard(full)
        } else {
            apps::mcp_image::over_checkerboard(RgbaImage::from_pixel(cw, ch, Rgba([0, 0, 0, 0])))
        };
        (img, Some((cw as f32, ch as f32)))
    };

    let mut meta = Map::new();
    meta.insert("mode".into(), json!(mode));
    meta.insert("layer_count".into(), json!(doc.layers.len()));
    apps::mcp_image::encode_rgba_preview(
        rgba,
        &PreviewOptions {
            max_size,
            region: args.region,
            grid: args.grid.unwrap_or(false),
            doc_size,
            ..PreviewOptions::default()
        },
        meta,
    )
    .map_err(|e| format!("{e:#}"))
}

pub fn next_layer_id(layers: &[SurfaceLayer]) -> (String, String) {
    let n = layers.len() + 1;
    let id = (n..)
        .map(|i| format!("layer-{i}"))
        .find(|cand| layers.iter().all(|l| l.id != *cand))
        .unwrap_or_else(|| format!("layer-{n}"));
    (id, format!("Camada {n}"))
}

pub fn resolve_layer(doc: &SurfaceDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.layers
            .iter()
            .position(|l| l.id == id)
            .ok_or_else(|| format!("layer `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.layers.len() {
            Ok(idx)
        } else {
            Err(format!("layer index {idx} out of range"))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn ensure_layer(doc: &mut SurfaceDoc, index: Option<usize>) -> usize {
    if doc.layers.is_empty() {
        let (id, name) = next_layer_id(&doc.layers);
        doc.layers.push(SurfaceLayer { id, name, visible: true, opacity: 1.0, strokes: Vec::new() });
        return 0;
    }
    index.unwrap_or(doc.layers.len() - 1).min(doc.layers.len() - 1)
}

/// Generates crisp brush strokes representing a rectangle, ellipse or line onto a paint layer.
pub fn build_shape_strokes(
    shape: &str,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: &str,
    stroke_width: f32,
    opacity: f32,
    filled: bool,
) -> Result<Vec<BrushStroke>, String> {
    if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
        return Err("shape coordinates must be finite".into());
    }
    let radius = (stroke_width.max(1.0) * 0.5).max(0.5);
    let opacity = opacity.clamp(0.0, 1.0);
    let mut strokes = Vec::new();
    match shape.trim().to_ascii_lowercase().as_str() {
        "line" => {
            strokes.push(BrushStroke {
                color: color.to_owned(),
                radius,
                opacity,
                eraser: false,
                points: vec![Point2 { x, y }, Point2 { x: x + width, y: y + height }],
            });
        }
        "rect" => {
            if width <= 0.0 || height <= 0.0 {
                return Err("rect width and height must be > 0".into());
            }
            if filled {
                let r = (width.min(height) * 0.12).clamp(1.0, 12.0);
                let step = (r * 0.9).max(1.0);
                let mut cy = y + r;
                while cy <= y + height - r + 0.5 {
                    let yy = cy.min(y + height - r).max(y + r);
                    strokes.push(BrushStroke {
                        color: color.to_owned(),
                        radius: r,
                        opacity,
                        eraser: false,
                        points: vec![
                            Point2 { x: x + r, y: yy },
                            Point2 { x: (x + width - r).max(x + r), y: yy },
                        ],
                    });
                    cy += step;
                }
            } else {
                strokes.push(BrushStroke {
                    color: color.to_owned(),
                    radius,
                    opacity,
                    eraser: false,
                    points: vec![
                        Point2 { x, y },
                        Point2 { x: x + width, y },
                        Point2 { x: x + width, y: y + height },
                        Point2 { x, y: y + height },
                        Point2 { x, y },
                    ],
                });
            }
        }
        "ellipse" | "circle" => {
            if width <= 0.0 || height <= 0.0 {
                return Err("ellipse width and height must be > 0".into());
            }
            let cx = x + width * 0.5;
            let cy = y + height * 0.5;
            let rx = width * 0.5;
            let ry = height * 0.5;
            if filled && (rx - ry).abs() < 0.5 {
                strokes.push(BrushStroke {
                    color: color.to_owned(),
                    radius: rx,
                    opacity,
                    eraser: false,
                    points: vec![Point2 { x: cx, y: cy }],
                });
            } else if filled {
                let r = (rx.min(ry) * 0.25).clamp(1.0, 10.0);
                let step = (r * 0.85).max(1.0);
                let mut dy = -ry + r;
                while dy <= ry - r + 0.5 {
                    let frac = (dy / ry).clamp(-1.0, 1.0);
                    let span = rx * (1.0 - frac * frac).max(0.0).sqrt();
                    if span > 0.2 {
                        let hw = (span - r).max(0.0);
                        strokes.push(BrushStroke {
                            color: color.to_owned(),
                            radius: r,
                            opacity,
                            eraser: false,
                            points: vec![
                                Point2 { x: cx - hw, y: cy + dy },
                                Point2 { x: cx + hw, y: cy + dy },
                            ],
                        });
                    }
                    dy += step;
                }
            } else {
                let segs = 48usize;
                let mut pts = Vec::with_capacity(segs + 1);
                for i in 0..=segs {
                    let a = std::f32::consts::TAU * i as f32 / segs as f32;
                    pts.push(Point2 { x: cx + a.cos() * rx, y: cy + a.sin() * ry });
                }
                strokes.push(BrushStroke {
                    color: color.to_owned(),
                    radius,
                    opacity,
                    eraser: false,
                    points: pts,
                });
            }
        }
        other => return Err(format!("unsupported shape `{other}` (use rect, ellipse, or line)")),
    }
    Ok(strokes)
}

pub fn save_surface_file(doc: &SurfaceDoc, path: &Path, format: Option<&str>) -> Result<String, String> {
    let ext = format
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            path.extension()
                .and_then(|e| e.to_str())
                .unwrap_or("png")
                .to_ascii_lowercase()
        });
    let bytes = match ext.as_str() {
        "png" => raster::encode(doc, ImageFormat::Png).map_err(|e| format!("{e:#}"))?,
        "jpg" | "jpeg" => raster::encode(doc, ImageFormat::Jpeg).map_err(|e| format!("{e:#}"))?,
        "webp" => raster::encode(doc, ImageFormat::WebP).map_err(|e| format!("{e:#}"))?,
        "bmp" => raster::encode(doc, ImageFormat::Bmp).map_err(|e| format!("{e:#}"))?,
        "json" => serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())?,
        other => return Err(format!("unsupported format `{other}` (use png, jpg, webp, bmp, or json)")),
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    Ok(ext)
}

pub fn run_atomic_batch(
    doc: &SurfaceDoc,
    active_layer: Option<usize>,
    ops: &[Value],
) -> Result<(SurfaceDoc, Option<usize>), String> {
    if ops.is_empty() {
        return Err("batch `ops` must not be empty".into());
    }
    if ops.len() > 256 {
        return Err("batch exceeds maximum of 256 ops".into());
    }
    let mut next = doc.clone();
    let mut active = active_layer;
    for (idx, step) in ops.iter().enumerate() {
        let op = step["op"]
            .as_str()
            .or_else(|| step["do"].as_str())
            .ok_or_else(|| format!("batch step #{idx} missing `op`"))?;
        let args = if step.get("with").is_some() { &step["with"] } else { step };
        // Keep early validation errors inside this step so every failure names its index.
        let res: Result<(), String> = (|| match op {
            "set-canvas-size" => {
                let w = args["width"].as_u64().ok_or("missing width")? as u32;
                let h = args["height"].as_u64().ok_or("missing height")? as u32;
                next.canvas_size = [w.clamp(16, 4096), h.clamp(16, 4096)];
                Ok(())
            }
            "set-grade" => {
                if let Some(v) = args["exposure"].as_f64() { next.grade.exposure = (v as f32).clamp(-2.0, 2.0); }
                if let Some(v) = args["contrast"].as_f64() { next.grade.contrast = (v as f32).clamp(0.5, 2.0); }
                if let Some(v) = args["saturation"].as_f64() { next.grade.saturation = (v as f32).clamp(0.0, 2.0); }
                if let Some(v) = args["temperature"].as_f64() { next.grade.temperature = (v as f32).clamp(-1.0, 1.0); }
                Ok(())
            }
            "reset-grade" => {
                next.grade = ColorGrade::default();
                Ok(())
            }
            "add-layer" => {
                let (id, default_name) = next_layer_id(&next.layers);
                let name = args["name"].as_str().map(str::to_owned).unwrap_or(default_name);
                next.layers.push(SurfaceLayer { id, name, visible: true, opacity: 1.0, strokes: Vec::new() });
                active = Some(next.layers.len() - 1);
                Ok(())
            }
            "update-layer" => {
                let li = resolve_layer(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                let l = &mut next.layers[li];
                if let Some(n) = args["name"].as_str() { l.name = n.to_owned(); }
                if let Some(v) = args["visible"].as_bool() { l.visible = v; }
                if let Some(o) = args["opacity"].as_f64() { l.opacity = (o as f32).clamp(0.0, 1.0); }
                active = Some(li);
                Ok(())
            }
            "remove-layer" => {
                let li = resolve_layer(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                next.layers.remove(li);
                active = (!next.layers.is_empty()).then(|| li.min(next.layers.len() - 1));
                Ok(())
            }
            "paint-stroke" => {
                let li = ensure_layer(&mut next, args["layer_index"].as_u64().map(|v| v as usize).or(active));
                let pts: Vec<Point2> = serde_json::from_value(args["points"].clone()).map_err(|e| format!("invalid points: {e}"))?;
                if pts.is_empty() {
                    return Err("stroke points empty".into());
                }
                next.layers[li].strokes.push(BrushStroke {
                    color: args["color"].as_str().unwrap_or("#ffffff").to_owned(),
                    radius: (args["radius"].as_f64().unwrap_or(8.0) as f32).clamp(0.5, 512.0),
                    opacity: (args["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0),
                    eraser: args["eraser"].as_bool().unwrap_or(false),
                    points: pts,
                });
                active = Some(li);
                Ok(())
            }
            "draw-shape" => {
                let li = ensure_layer(&mut next, args["layer_index"].as_u64().map(|v| v as usize).or(active));
                let strokes = build_shape_strokes(
                    args["shape"].as_str().ok_or("missing shape")?,
                    args["x"].as_f64().unwrap_or(0.0) as f32,
                    args["y"].as_f64().unwrap_or(0.0) as f32,
                    args["width"].as_f64().ok_or("missing width")? as f32,
                    args["height"].as_f64().ok_or("missing height")? as f32,
                    args["color"].as_str().unwrap_or("#ffffff"),
                    args["stroke_width"].as_f64().unwrap_or(4.0) as f32,
                    args["opacity"].as_f64().unwrap_or(1.0) as f32,
                    args["filled"].as_bool().unwrap_or(true),
                )?;
                next.layers[li].strokes.extend(strokes);
                active = Some(li);
                Ok(())
            }
            other => Err(format!("unsupported batch op `{other}`")),
        })();
        res.map_err(|e| format!("batch step #{idx} failed: {e}"))?;
    }
    Ok((next, active))
}

#[cfg(test)]
#[path = "../creative_tests/preview.rs"]
mod preview_tests;

#[test]
fn preview_history_and_project_round_trip() {
    let empty = SurfaceDoc::default();
    let err = run_atomic_batch(&empty, None, &[json!({"op":"add-layer"}), json!({"op":"set-canvas-size"})]).unwrap_err();
    assert!(err.contains("step #1"), "{err}");
    let populated = preview_tests::check_batch(&empty, serde_json::json!({"op":"add-layer","name":"Base"}), |steps| {
        run_atomic_batch(&empty, None, steps).map(|(doc, _)| doc)
    });
    preview_tests::check_document(empty, populated, creative::AssetKind::Material, |doc, region| {
        render_preview_value(doc, &PreviewArgs { max_size: Some(128), region, ..Default::default() })
    });
}
