//! Structured inspection, visual SVG->PNG preview rendering, full `plan_edit` mutations and
//! atomic batching for Plandra CAD.

use std::collections::BTreeSet;

use apps::mcp_image::{CropRegion, PreviewOptions};
use creative::plan_edit::{self, OpeningKind, OpeningSize, PlanHit};
use creative::{FloorplanDoc, Point2, Vec2};
use image::{Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::svg;

pub fn doc_summary(doc: &FloorplanDoc, hidden: &BTreeSet<String>, selected: Option<&PlanHit>) -> Value {
    let bounds = plan_edit::bounds(doc).map(|b| {
        json!({
            "min_x": b.min.x, "min_y": b.min.y,
            "max_x": b.max.x, "max_y": b.max.y,
            "width_m": b.width(), "depth_m": b.height(),
        })
    });
    let rooms: Vec<Value> = doc
        .rooms
        .iter()
        .enumerate()
        .map(|(i, r)| {
            json!({
                "index": i,
                "id": r.id,
                "label": r.label,
                "x": r.origin.x,
                "y": r.origin.y,
                "width_m": r.width_m,
                "depth_m": r.depth_m,
                "area_m2": r.area_m2(),
                "perimeter_m": r.perimeter_m(),
            })
        })
        .collect();
    let walls: Vec<Value> = doc
        .walls
        .iter()
        .enumerate()
        .map(|(i, w)| {
            json!({
                "index": i,
                "id": w.id,
                "a": [w.a.x, w.a.y],
                "b": [w.b.x, w.b.y],
                "length_m": plan_edit::wall_length(w),
                "thickness_m": w.thickness_m,
                "height_m": w.height_m,
            })
        })
        .collect();
    json!({
        "title": doc.title,
        "snap_grid_m": doc.snap_grid_m,
        "total_area_m2": doc.total_area_m2(),
        "bounds": bounds,
        "layers": doc.layers,
        "hidden_layers": hidden.iter().collect::<Vec<_>>(),
        "selected": selected.map(|s| format!("{s:?}")),
        "rooms": rooms,
        "walls": walls,
        "openings": doc.openings,
        "fixtures": doc.fixtures,
        "dimensions": doc.dimensions,
        "roads": doc.roads,
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewArgs {
    pub max_size: Option<u32>,
    pub region: Option<CropRegion>,
    pub grid: Option<bool>,
}

pub fn render_preview_value(doc: &FloorplanDoc, args: &PreviewArgs) -> Result<Value, String> {
    let max_size = args.max_size.unwrap_or(768).clamp(64, 2048);
    let img = if let Ok(svg_bytes) = svg::encode(doc) {
        let mut options = usvg::Options::default();
        options.fontdb_mut().load_system_fonts();
        let tree = usvg::Tree::from_data(&svg_bytes, &options).map_err(|e| e.to_string())?;
        let sz = tree.size();
        let scale = ((max_size as f32 * 1.5) / sz.width().max(sz.height()).max(1.0)).clamp(0.25, 2.0);
        let w = ((sz.width() * scale).round() as u32).clamp(16, 2048);
        let h = ((sz.height() * scale).round() as u32).clamp(16, 2048);
        let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("failed to allocate pixmap")?;
        pixmap.fill(tiny_skia::Color::WHITE);
        resvg::render(&tree, tiny_skia::Transform::from_scale(w as f32 / sz.width().max(1.0), h as f32 / sz.height().max(1.0)), &mut pixmap.as_mut());
        let png = pixmap.encode_png().map_err(|e| e.to_string())?;
        image::load_from_memory(&png).map_err(|e| e.to_string())?.into_rgba8()
    } else {
        RgbaImage::from_pixel(512, 320, Rgba([255, 255, 255, 255]))
    };

    let mut meta = Map::new();
    meta.insert("rooms".into(), json!(doc.rooms.len()));
    meta.insert("walls".into(), json!(doc.walls.len()));
    meta.insert("openings".into(), json!(doc.openings.len()));
    meta.insert("fixtures".into(), json!(doc.fixtures.len()));

    apps::mcp_image::encode_rgba_preview(
        img,
        &PreviewOptions {
            max_size,
            region: args.region,
            grid: args.grid.unwrap_or(false),
            ..PreviewOptions::default()
        },
        meta,
    )
    .map_err(|e| format!("{e:#}"))
}

pub fn parse_opening_kind(raw: &str) -> Result<OpeningKind, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "door" => Ok(OpeningKind::Door),
        "window" => Ok(OpeningKind::Window),
        other => Err(format!("invalid opening kind `{other}` (use door or window)")),
    }
}

pub fn apply_step(doc: &mut FloorplanDoc, step: &Value) -> Result<(), String> {
    let op = step["op"]
        .as_str()
        .or_else(|| step["do"].as_str())
        .ok_or("batch step missing `op`")?;
    let args = if step.get("with").is_some() { &step["with"] } else { step };
    match op {
        "add-room" => {
            let label = args["label"].as_str().unwrap_or("Sala").to_owned();
            let x = args["x"].as_f64().unwrap_or(0.0) as f32;
            let y = args["y"].as_f64().unwrap_or(0.0) as f32;
            let w = args["width_m"].as_f64().ok_or("missing width_m")? as f32;
            let d = args["depth_m"].as_f64().ok_or("missing depth_m")? as f32;
            plan_edit::add_room(doc, &label, Vec2::new(x, y), w, d).map_err(|e| e.to_string())?;
        }
        "update-room" => {
            let id = args["id"].as_str().ok_or("missing id")?;
            if let Some(label) = args["label"].as_str() {
                plan_edit::rename_room(doc, id, label).map_err(|e| e.to_string())?;
            }
            if args.get("width_m").is_some() || args.get("depth_m").is_some() {
                let cur = plan_edit::find_room(doc, id).ok_or("room not found")?;
                let nw = args["width_m"].as_f64().map(|v| v as f32).unwrap_or(cur.width_m);
                let nd = args["depth_m"].as_f64().map(|v| v as f32).unwrap_or(cur.depth_m);
                plan_edit::resize_room(doc, id, nw, nd).map_err(|e| e.to_string())?;
            }
            if args.get("x").is_some() || args.get("y").is_some() {
                let cur = plan_edit::find_room(doc, id).ok_or("room not found")?;
                let nx = args["x"].as_f64().map(|v| v as f32).unwrap_or(cur.origin.x);
                let ny = args["y"].as_f64().map(|v| v as f32).unwrap_or(cur.origin.y);
                let delta = Vec2::new(nx - cur.origin.x, ny - cur.origin.y);
                plan_edit::move_room(doc, id, delta).map_err(|e| e.to_string())?;
            }
        }
        "remove-room" => {
            let id = args["id"].as_str().ok_or("missing id")?;
            plan_edit::delete_room(doc, id).map_err(|e| e.to_string())?;
        }
        "room-to-walls" => {
            let id = args["id"].as_str().ok_or("missing id")?;
            let th = args["thickness_m"].as_f64().map(|v| v as f32).unwrap_or(plan_edit::DEFAULT_WALL_THICKNESS_M);
            let h = args["height_m"].as_f64().map(|v| v as f32).unwrap_or(plan_edit::DEFAULT_WALL_HEIGHT_M);
            plan_edit::room_to_walls(doc, id, th, h).map_err(|e| e.to_string())?;
        }
        "add-wall" => {
            let x1 = args["x1"].as_f64().ok_or("missing x1")? as f32;
            let y1 = args["y1"].as_f64().ok_or("missing y1")? as f32;
            let x2 = args["x2"].as_f64().ok_or("missing x2")? as f32;
            let y2 = args["y2"].as_f64().ok_or("missing y2")? as f32;
            let th = args["thickness_m"].as_f64().map(|v| v as f32).unwrap_or(plan_edit::DEFAULT_WALL_THICKNESS_M);
            let h = args["height_m"].as_f64().map(|v| v as f32).unwrap_or(plan_edit::DEFAULT_WALL_HEIGHT_M);
            plan_edit::add_wall(doc, Vec2::new(x1, y1), Vec2::new(x2, y2), th, h).map_err(|e| e.to_string())?;
        }
        "update-wall" => {
            let id = args["id"].as_str().ok_or("missing id")?;
            if args.get("thickness_m").is_some() || args.get("height_m").is_some() {
                let cur = plan_edit::find_wall(doc, id).ok_or("wall not found")?;
                let th = args["thickness_m"].as_f64().map(|v| v as f32).unwrap_or(cur.thickness_m);
                let h = args["height_m"].as_f64().map(|v| v as f32).unwrap_or(cur.height_m);
                plan_edit::set_wall_size(doc, id, th, h).map_err(|e| e.to_string())?;
            }
            if let Some(len) = args["length_m"].as_f64() {
                plan_edit::set_wall_length(doc, id, len as f32).map_err(|e| e.to_string())?;
            }
            if let Some(a) = args["a"].as_array()
                && a.len() == 2
                && let (Some(x), Some(y)) = (a[0].as_f64(), a[1].as_f64())
            {
                plan_edit::move_wall_endpoint(doc, id, plan_edit::WallEnd::A, Vec2::new(x as f32, y as f32), false)
                    .map_err(|e| e.to_string())?;
            }
            if let Some(b) = args["b"].as_array()
                && b.len() == 2
                && let (Some(x), Some(y)) = (b[0].as_f64(), b[1].as_f64())
            {
                plan_edit::move_wall_endpoint(doc, id, plan_edit::WallEnd::B, Vec2::new(x as f32, y as f32), false)
                    .map_err(|e| e.to_string())?;
            }
        }
        "remove-wall" => {
            let id = args["id"].as_str().ok_or("missing id")?;
            plan_edit::delete_wall(doc, id).map_err(|e| e.to_string())?;
        }
        "add-opening" => {
            let wall_id = args["wall_id"].as_str().ok_or("missing wall_id")?;
            let kind = parse_opening_kind(args["kind"].as_str().unwrap_or("door"))?;
            let offset_m = args["offset_m"].as_f64().ok_or("missing offset_m")? as f32;
            let default_size = match kind {
                OpeningKind::Door => OpeningSize { width_m: 0.9, height_m: 2.1, sill_m: 0.0 },
                OpeningKind::Window => OpeningSize { width_m: 1.2, height_m: 1.2, sill_m: 0.9 },
            };
            let size = OpeningSize {
                width_m: args["width_m"].as_f64().map(|v| v as f32).unwrap_or(default_size.width_m),
                height_m: args["height_m"].as_f64().map(|v| v as f32).unwrap_or(default_size.height_m),
                sill_m: args["sill_m"].as_f64().map(|v| v as f32).unwrap_or(default_size.sill_m),
            };
            let id = plan_edit::add_opening(doc, wall_id, kind, offset_m, size).map_err(|e| e.to_string())?;
            if args.get("hinge_at_end").is_some() || args.get("swing_right").is_some() {
                plan_edit::set_opening_swing(
                    doc,
                    &id,
                    args["hinge_at_end"].as_bool().unwrap_or(false),
                    args["swing_right"].as_bool().unwrap_or(false),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        "remove-opening" => {
            let id = args["id"].as_str().ok_or("missing id")?;
            plan_edit::delete_opening(doc, id).map_err(|e| e.to_string())?;
        }
        "add-fixture" => {
            let kind = args["kind"].as_str().ok_or("missing kind")?;
            let x = args["x"].as_f64().ok_or("missing x")? as f32;
            let y = args["y"].as_f64().ok_or("missing y")? as f32;
            let rot = args["rotation_deg"].as_f64().unwrap_or(0.0) as f32;
            if let (Some(w), Some(d)) = (args["width_m"].as_f64(), args["depth_m"].as_f64()) {
                plan_edit::add_custom_fixture(
                    doc,
                    kind,
                    args["label"].as_str().unwrap_or(kind),
                    Vec2::new(x, y),
                    w as f32,
                    d as f32,
                    rot,
                )
                .map_err(|e| e.to_string())?;
            } else {
                let id = plan_edit::add_fixture(doc, kind, Vec2::new(x, y), rot).map_err(|e| e.to_string())?;
                if let Some(label) = args["label"].as_str()
                    && let Some(fx) = doc.fixtures.iter_mut().find(|f| f.id == id)
                {
                    fx.label = label.to_owned();
                }
            }
        }
        "remove-fixture" => {
            let id = args["id"].as_str().ok_or("missing id")?;
            plan_edit::delete_fixture(doc, id).map_err(|e| e.to_string())?;
        }
        "add-dimension" => {
            let x1 = args["x1"].as_f64().ok_or("missing x1")? as f32;
            let y1 = args["y1"].as_f64().ok_or("missing y1")? as f32;
            let x2 = args["x2"].as_f64().ok_or("missing x2")? as f32;
            let y2 = args["y2"].as_f64().ok_or("missing y2")? as f32;
            let offset_m = args["offset_m"].as_f64().unwrap_or(0.6) as f32;
            plan_edit::add_dimension(doc, Vec2::new(x1, y1), Vec2::new(x2, y2), offset_m)
                .map_err(|e| e.to_string())?;
        }
        "add-road" => {
            let arr = args["points"].as_array().ok_or("missing points")?;
            let mut pts = Vec::with_capacity(arr.len());
            for p in arr {
                let pair = p.as_array().ok_or("road point must be [x, y]")?;
                if pair.len() != 2 {
                    return Err("road point must be [x, y]".into());
                }
                let x = pair[0].as_f64().ok_or("invalid x")? as f32;
                let y = pair[1].as_f64().ok_or("invalid y")? as f32;
                pts.push(Vec2::from_point(Point2 { x, y }));
            }
            let width_m = args["width_m"].as_f64().unwrap_or(4.0) as f32;
            plan_edit::add_road(doc, &pts, width_m).map_err(|e| e.to_string())?;
        }
        "set-grid" => {
            let g = args["snap_grid_m"].as_f64().ok_or("missing snap_grid_m")? as f32;
            doc.snap_grid_m = g.clamp(0.05, 5.0);
        }
        other => return Err(format!("unsupported batch op `{other}`")),
    }
    Ok(())
}

pub fn run_atomic_batch(doc: &FloorplanDoc, ops: &[Value]) -> Result<FloorplanDoc, String> {
    if ops.is_empty() {
        return Err("batch `ops` must not be empty".into());
    }
    if ops.len() > 256 {
        return Err("batch exceeds maximum of 256 ops".into());
    }
    let mut next = doc.clone();
    for (idx, step) in ops.iter().enumerate() {
        apply_step(&mut next, step).map_err(|e| format!("batch step #{idx} failed: {e}"))?;
    }
    Ok(next)
}

#[cfg(test)]
#[path = "../creative_tests/preview.rs"]
mod preview_tests;

#[test]
fn preview_history_and_project_round_trip() {
    let empty = FloorplanDoc::default();
    let populated = preview_tests::check_batch(&empty, serde_json::json!({"op":"add-room","label":"Hall","x":0.0,"y":0.0,"width_m":6.0,"depth_m":4.0}), |steps| {
        run_atomic_batch(&empty, steps)
    });
    preview_tests::check_document(empty, populated, creative::AssetKind::Floorplan, |doc, region| {
        render_preview_value(doc, &PreviewArgs { max_size: Some(128), region, ..Default::default() })
    });
}
