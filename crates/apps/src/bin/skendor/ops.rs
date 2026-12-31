//! Structured scene inspection, 3D software preview rendering, node/camera editing and atomic
//! batching for Skendor Studio.

use apps::mcp_image::{CropRegion, PreviewOptions, draw_pill};
use creative::{SceneCamera, SceneDoc, SceneNode, StudioProject};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub fn doc_summary(
    doc: &SceneDoc,
    selected_node: Option<usize>,
    project: Option<&StudioProject>,
) -> Value {
    let nodes: Vec<Value> = doc
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            json!({
                "index": i,
                "id": n.id,
                "name": n.name,
                "position": n.position,
                "rotation_deg": n.rotation_deg,
                "scale": n.scale,
                "asset_id": n.asset_id,
                "selected": selected_node == Some(i),
            })
        })
        .collect();
    json!({
        "name": doc.name,
        "timecycle": doc.timecycle,
        "camera": doc.camera,
        "selected_node": selected_node,
        "nodes": nodes,
        "project": project.map(|p| json!({
            "name": p.manifest.name,
            "assets": p.manifest.assets.len(),
            "dirty": p.dirty_count(),
        })),
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewArgs {
    pub max_size: Option<u32>,
    pub region: Option<CropRegion>,
    pub grid: Option<bool>,
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = dot3(v, v).sqrt().max(1e-6);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn draw_line(img: &mut RgbaImage, x0: f32, y0: f32, x1: f32, y1: f32, color: Rgba<u8>) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    let (w, h) = (img.width() as i32, img.height() as i32);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = (x0 + dx * t).round() as i32;
        let py = (y0 + dy * t).round() as i32;
        if px >= 0 && py >= 0 && px < w && py < h {
            let dst = img.get_pixel_mut(px as u32, py as u32);
            let a = color.0[3] as u32;
            let inv = 255 - a;
            for c in 0..3 {
                dst.0[c] = ((u32::from(color.0[c]) * a + u32::from(dst.0[c]) * inv) / 255) as u8;
            }
            dst.0[3] = 255;
        }
    }
}

/// Software-renders the 3D scene from `doc.camera` into an MCP PNG preview.
pub fn render_preview_value(
    doc: &SceneDoc,
    selected_node: Option<usize>,
    args: &PreviewArgs,
) -> Result<Value, String> {
    let w = 720u32;
    let h = 450u32;
    let (sky_top, sky_bot) = match doc.timecycle.as_str() {
        "sunset" => ([48u8, 28, 56], [194u8, 92, 58]),
        "night" => ([10u8, 14, 26], [22u8, 30, 52]),
        "fog" => ([68u8, 76, 86], [128u8, 136, 144]),
        _ => ([30u8, 58, 96], [82u8, 118, 158]),
    };
    let mut img = RgbaImage::from_fn(w, h, |_, y| {
        let t = y as f32 / h as f32;
        let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgba([lerp(sky_top[0], sky_bot[0]), lerp(sky_top[1], sky_bot[1]), lerp(sky_top[2], sky_bot[2]), 255])
    });

    let cam = &doc.camera;
    let fwd = norm3(sub3(cam.target, cam.position));
    let world_up = if fwd[1].abs() > 0.98 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] };
    let right = norm3(cross3(fwd, world_up));
    let up = cross3(right, fwd);
    let f = 1.0 / (cam.fov_deg.clamp(15.0, 120.0).to_radians() * 0.5).tan();
    let aspect = w as f32 / h as f32;

    let project = |p: [f32; 3]| -> Option<[f32; 2]> {
        let d = sub3(p, cam.position);
        let z = dot3(d, fwd);
        if z <= 0.1 {
            return None;
        }
        let x = dot3(d, right) * (f / aspect) / z;
        let y = dot3(d, up) * f / z;
        Some([(x * 0.5 + 0.5) * w as f32, (0.5 - y * 0.5) * h as f32])
    };

    // Ground grid (-10..=10 m on XZ plane).
    let grid_col = Rgba([226, 232, 240, 70]);
    for i in -10..=10 {
        let c = i as f32;
        if let (Some(a), Some(b)) = (project([c, 0.0, -10.0]), project([c, 0.0, 10.0])) {
            draw_line(&mut img, a[0], a[1], b[0], b[1], grid_col);
        }
        if let (Some(a), Some(b)) = (project([-10.0, 0.0, c]), project([10.0, 0.0, c])) {
            draw_line(&mut img, a[0], a[1], b[0], b[1], grid_col);
        }
    }

    // World origin XYZ axes.
    if let Some(o) = project([0.0, 0.0, 0.0]) {
        if let Some(x) = project([2.0, 0.0, 0.0]) {
            draw_line(&mut img, o[0], o[1], x[0], x[1], Rgba([239, 68, 68, 255]));
        }
        if let Some(y) = project([0.0, 2.0, 0.0]) {
            draw_line(&mut img, o[0], o[1], y[0], y[1], Rgba([34, 197, 94, 255]));
        }
        if let Some(z) = project([0.0, 0.0, 2.0]) {
            draw_line(&mut img, o[0], o[1], z[0], z[1], Rgba([59, 130, 246, 255]));
        }
    }

    // Draw each scene node as a scaled 3D wireframe cube + label pill.
    const EDGES: [(usize, usize); 12] = [
        (0, 1), (1, 2), (2, 3), (3, 0),
        (4, 5), (5, 6), (6, 7), (7, 4),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ];
    for (idx, node) in doc.nodes.iter().enumerate() {
        let is_sel = selected_node == Some(idx);
        let hx = (node.scale[0].abs() * 0.5).max(0.15);
        let hy = (node.scale[1].abs() * 0.5).max(0.15);
        let hz = (node.scale[2].abs() * 0.5).max(0.15);
        let [px, py, pz] = node.position;
        let yaw = node.rotation_deg[1].to_radians();
        let (sy, cy) = yaw.sin_cos();
        let corners_local = [
            [-hx, -hy, -hz], [hx, -hy, -hz], [hx, -hy, hz], [-hx, -hy, hz],
            [-hx, hy, -hz], [hx, hy, -hz], [hx, hy, hz], [-hx, hy, hz],
        ];
        let corners: Vec<Option<[f32; 2]>> = corners_local
            .iter()
            .map(|c| {
                let rx = c[0] * cy + c[2] * sy;
                let rz = -c[0] * sy + c[2] * cy;
                project([px + rx, py + c[1], pz + rz])
            })
            .collect();
        let col = if is_sel { Rgba([56, 189, 248, 255]) } else { Rgba([248, 250, 252, 220]) };
        for (a, b) in EDGES {
            if let (Some(pa), Some(pb)) = (corners[a], corners[b]) {
                draw_line(&mut img, pa[0], pa[1], pb[0], pb[1], col);
            }
        }
        if let Some(center) = project([px, py + hy + 0.15, pz]) {
            let bg = if is_sel { Rgba([2, 132, 199, 235]) } else { Rgba([15, 23, 42, 200]) };
            draw_pill(
                &mut img,
                center[0].round() as i32 - 20,
                center[1].round() as i32 - 12,
                &format!("{idx}:{}", node.name),
                bg,
                Rgba([255, 255, 255, 255]),
            );
        }
    }

    let mut meta = Map::new();
    meta.insert("timecycle".into(), json!(doc.timecycle));
    meta.insert("nodes".into(), json!(doc.nodes.len()));
    meta.insert("camera".into(), json!(doc.camera));

    apps::mcp_image::encode_rgba_preview(
        img,
        &PreviewOptions {
            max_size: args.max_size.unwrap_or(768).clamp(64, 1920),
            region: args.region,
            grid: args.grid.unwrap_or(false),
            doc_size: Some((w as f32, h as f32)),
            ..PreviewOptions::default()
        },
        meta,
    )
    .map_err(|e| format!("{e:#}"))
}

pub fn resolve_node(doc: &SceneDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.nodes
            .iter()
            .position(|n| n.id == id)
            .ok_or_else(|| format!("node `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.nodes.len() {
            Ok(idx)
        } else {
            Err(format!("node index {idx} out of range"))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn camera_from_preset(preset: &str) -> Result<SceneCamera, String> {
    match preset.trim().to_ascii_lowercase().as_str() {
        "perspective" | "reset" => Ok(SceneCamera::default()),
        "top" => Ok(SceneCamera { position: [0.0, 14.0, 0.01], target: [0.0, 0.0, 0.0], fov_deg: 45.0 }),
        "front" => Ok(SceneCamera { position: [0.0, 2.0, 12.0], target: [0.0, 1.5, 0.0], fov_deg: 45.0 }),
        "side" => Ok(SceneCamera { position: [12.0, 2.0, 0.0], target: [0.0, 1.5, 0.0], fov_deg: 45.0 }),
        other => Err(format!("unknown camera preset `{other}` (use perspective, top, front, side, or reset)")),
    }
}

pub fn run_atomic_batch(
    doc: &SceneDoc,
    mut selected: Option<usize>,
    ops: &[Value],
) -> Result<(SceneDoc, Option<usize>), String> {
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
            "add-node" => {
                let name = args["name"].as_str().unwrap_or("Node").trim().to_owned();
                if name.is_empty() {
                    return Err("node name is empty".into());
                }
                let mut n = next.nodes.len() + 1;
                while next.nodes.iter().any(|node| node.id == format!("node-{n}")) {
                    n += 1;
                }
                let pos: [f32; 3] = serde_json::from_value(args["position"].clone()).unwrap_or([0.0; 3]);
                let rot: [f32; 3] = serde_json::from_value(args["rotation_deg"].clone()).unwrap_or([0.0; 3]);
                let scl: [f32; 3] = serde_json::from_value(args["scale"].clone()).unwrap_or([1.0; 3]);
                next.nodes.push(SceneNode {
                    id: format!("node-{n}"),
                    name,
                    position: pos,
                    rotation_deg: rot,
                    scale: scl,
                    asset_id: args["asset_id"].as_str().map(str::to_owned),
                });
                selected = Some(next.nodes.len() - 1);
                Ok(())
            }
            "update-node" => {
                let ni = resolve_node(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                let node = &mut next.nodes[ni];
                if let Some(name) = args["name"].as_str()
                    && !name.trim().is_empty()
                {
                    node.name = name.trim().to_owned();
                }
                if let Ok(p) = serde_json::from_value::<[f32; 3]>(args["position"].clone()) {
                    node.position = p;
                }
                if let Ok(r) = serde_json::from_value::<[f32; 3]>(args["rotation_deg"].clone()) {
                    node.rotation_deg = r;
                }
                if let Ok(s) = serde_json::from_value::<[f32; 3]>(args["scale"].clone()) {
                    node.scale = s;
                }
                if let Some(a) = args.get("asset_id") {
                    node.asset_id = a.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                }
                selected = Some(ni);
                Ok(())
            }
            "remove-node" => {
                let ni = resolve_node(&next, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
                next.nodes.remove(ni);
                selected = selected.filter(|&s| s != ni).map(|s| if s > ni { s - 1 } else { s });
                Ok(())
            }
            "set-timecycle" => {
                let preset = args["preset"].as_str().ok_or("missing preset")?;
                next.timecycle = preset.to_owned();
                Ok(())
            }
            "set-camera" => {
                if let Some(preset) = args["preset"].as_str() {
                    next.camera = camera_from_preset(preset)?;
                }
                if let Ok(pos) = serde_json::from_value::<[f32; 3]>(args["position"].clone()) {
                    next.camera.position = pos;
                }
                if let Ok(tgt) = serde_json::from_value::<[f32; 3]>(args["target"].clone()) {
                    next.camera.target = tgt;
                }
                if let Some(fov) = args["fov_deg"].as_f64() {
                    next.camera.fov_deg = (fov as f32).clamp(15.0, 120.0);
                }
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
    let empty = SceneDoc::default();
    let add = json!({"op":"add-node","name":"Pillar"});
    let (pair, selected) = run_atomic_batch(&empty, None, &[add.clone(), add.clone()]).unwrap();
    assert_eq!(selected, Some(1));
    let remove = json!({"op":"remove-node", "index":0});
    let (one, selected) = run_atomic_batch(&pair, selected, &[remove.clone()]).unwrap();
    assert_eq!(selected, Some(0));
    assert_eq!(one.nodes[0], pair.nodes[1]);
    let (_, selected) = run_atomic_batch(&one, selected, &[remove]).unwrap();
    assert_eq!(selected, None);
    let err = run_atomic_batch(&empty, None, &[add, json!({"op":"set-timecycle"})]).unwrap_err();
    assert!(err.contains("step #1"), "{err}");
}

#[test]
fn preview_history_and_project_round_trip() {
    let empty = SceneDoc::default();
    let populated = preview_tests::check_batch(&empty, serde_json::json!({"op":"add-node","name":"Pillar","position":[0.0,1.0,0.0]}), |steps| {
        run_atomic_batch(&empty, None, steps).map(|(doc, _)| doc)
    });
    preview_tests::check_document(empty, populated, creative::AssetKind::Scene, |doc, region| {
        render_preview_value(doc, None, &PreviewArgs { max_size: Some(128), region, ..Default::default() })
    });
}
