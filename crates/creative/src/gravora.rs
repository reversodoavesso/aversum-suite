//! Compilers, validators and batch build pipeline bridging **Aversum Creative**
//! documents to **Gravora Engine** (`auriga-scene` v1 and `auriga-game`).

use std::fmt::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    audio_math::{db_to_linear, equal_power_pan},
    bridge::{AudioDoc, CodexDoc, FloorplanDoc, MotionDoc, SceneDoc, SurfaceDoc},
    sheet,
    geom2d::wall_to_aabb,
    persistence::DocumentStore,
    project::{AssetKind, AssetStatus, StudioProject},
};

/// Result summary emitted by [`build_project`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildReport {
    pub compiled: Vec<String>,
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
}

/// Compile a [`SceneDoc`] to Gravora Engine's `auriga-scene` v1 JSON format.
pub fn compile_scene(doc: &SceneDoc, project: Option<&StudioProject>) -> Value {
    let mut arquetipos = serde_json::Map::new();
    let instances: Vec<Value> = doc
        .nodes
        .iter()
        .map(|n| {
            let arq_key = n.asset_id.as_deref().filter(|s| !s.is_empty()).unwrap_or(&n.id);
            arquetipos.entry(arq_key.to_owned()).or_insert_with(|| json!({
                "asset_type": "ASSETLESS",
            }));
            json!({
                "id": n.id,
                "nome": n.name,
                "posicao": n.position,
                "rotacao": n.rotation_deg,
                "rotacao_graus": n.rotation_deg,
                "arquetipo": arq_key,
                "escala": n.scale,
                "asset_id": n.asset_id,
            })
        })
        .collect();
    json!({
        "formato": "auriga-scene",
        "versao": 1,
        "nome": doc.name,
        "origem": "sintetica",
        "projeto": project.map(|p| p.manifest.id.as_str()).unwrap_or("standalone"),
        "config": {
            "nome": doc.name,
            "timecycle_padrao": doc.timecycle,
            "timecycle": doc.timecycle,
            "resolucao": [1280, 720],
            "camera": {
                "posicao": doc.camera.position,
                "alvo": doc.camera.target,
                "fov": doc.camera.fov_deg.clamp(10.0, 170.0),
            },
        },
        "arquetipos": arquetipos,
        "instancias": instances,
        "materiais": {},
        "cameras": [],
    })
}

/// Validate dialogue entries and return the error messages, in document order.
///
/// Covers empty and duplicate IDs, empty lines and broken `next_id` links, then per entry broken
/// choice targets and conditions or effects that do not parse. These are the error-level findings
/// of [`crate::dialogue::validate_graph`], which also reports warnings and hints with codes.
pub fn validate_dialogues(doc: &CodexDoc) -> Vec<String> {
    crate::dialogue::error_messages(doc)
}

/// Compile a [`CodexDoc`] with evaluated formulas and dialogue validation diagnostics.
pub fn compile_codex(doc: &CodexDoc) -> Value {
    let evaluated = sheet::evaluate(doc);
    let tables: Vec<Value> = doc.tables.iter().enumerate()
        .map(|(ti, t)| {
            let evaluated_rows: Vec<Value> = t.rows.iter().enumerate()
                .map(|(ri, r)| {
                    let nums: std::collections::BTreeMap<_, _> = t.columns.iter().enumerate()
                        .filter_map(|(ci, key)| {
                            // Keep the numeric representation of flags and numeric strings in the engine format.
                            let value = match evaluated.value(ti, ri, ci) {
                                sheet::CellValue::Bool(b) => Some(if *b { 1. } else { 0. }),
                                sheet::CellValue::Text(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
                                value => value.as_number(),
                            };
                            value.map(|v| (key, v))
                        })
                        .collect();
                    json!({ "raw": r, "computed": nums })
                })
                .collect();
            json!({ "name": t.name, "columns": t.columns, "rows": evaluated_rows })
        })
        .collect();
    json!({
        "schema": "gravora.codex.v1",
        "title": doc.title,
        "tables": tables,
        // Dialogue part: see `crate::dialogue`. `dialogues` keeps `id`, `speaker`, `line` and
        // `next_id` and adds choices, conditions, effects and tags; `validation_issues` stays the
        // list of error messages and `dialogue_issues` carries every finding with severity and code.
        "dialogues": crate::dialogue::compile_dialogues(doc),
        "validation_issues": validate_dialogues(doc),
        "dialogue_issues": crate::dialogue::validate_graph(doc),
        "dialogue_variables": crate::dialogue::compile_variables(doc),
    })
}

/// Compile a [`FloorplanDoc`] into the 3D blockout of Gravora Engine, schema `gravora.blockout.v1`.
///
/// Plan `(x, y)` becomes world `(x, height, y)`, Y up, in metres. Every box but the walls'
/// `aabb_min`/`aabb_max` is oriented: `center`, `half_extents` (along the box's length, height and
/// thickness) and `yaw_deg` (see `crate::plan_edit::OrientedBox`).
///
/// * `walls[]`: `id`, `aabb_min`, `aabb_max`, `thickness_m`, `height_m` as before, plus
///   `length_m`, the whole wall as `obb`, and `pieces[]`: the boxes left once the openings are cut
///   out, each with its `kind` (`solid`, `below_sill`, `above_lintel`) and `opening_id`.
/// * `rooms[]`: the labelled rectangles (`id`, `label`, `origin`, `size`, `area_m2`), with
///   `total_area_m2` beside them.
/// * `openings[]`: the stored fields and the hole in the wall as `obb`.
/// * `roads[]`: `id`, `width_m`, `length_m`, the centre-line `points[]` and one slab per piece in `boxes[]`.
/// * `fixtures[]`: `id`, `kind`, `label`, `height_m` and `obb`.
/// * `detected_rooms[]`: the regions the walls enclose (`polygon[]`, `holes[]`, `area_m2`,
///   `perimeter_m`, `centroid`), with `detected_area_m2` beside them.
///
/// Items with a coordinate or a size that is not a number are left out.
pub fn compile_floorplan(doc: &FloorplanDoc) -> Value {
    use crate::plan_edit as plan;
    let world = |p: crate::geom2d::Vec2| [p.x, 0.0, p.y];
    let ring = |polygon: &crate::geom2d::Polygon2| polygon.points.iter().map(|p| world(*p)).collect::<Vec<_>>();
    let walls: Vec<Value> = doc
        .walls
        .iter()
        .filter(|w| plan::wall_is_buildable(w))
        .map(|w| {
            let (min, max) = wall_to_aabb(w);
            json!({
                "id": w.id,
                "aabb_min": min,
                "aabb_max": max,
                "thickness_m": w.thickness_m,
                "height_m": w.height_m,
                "length_m": plan::wall_length(w),
                "obb": plan::wall_obb(w),
                "pieces": plan::wall_pieces(doc, w),
            })
        })
        .collect();
    let rooms: Vec<Value> = doc
        .rooms
        .iter()
        .map(|r| {
            json!({
                "id": r.id,
                "label": r.label,
                "origin": [r.origin.x, 0.0, r.origin.y],
                "size": [r.width_m, 3.0, r.depth_m],
                "area_m2": r.area_m2(),
            })
        })
        .collect();
    let openings: Vec<Value> = doc
        .openings
        .iter()
        .filter(|o| o.offset_m.is_finite() && o.width_m.is_finite() && o.height_m.is_finite() && o.sill_m.is_finite())
        .filter_map(|o| {
            let wall = plan::find_wall(doc, &o.wall_id).filter(|w| plan::wall_is_buildable(w))?;
            Some(json!({
                "id": o.id,
                "wall_id": o.wall_id,
                "kind": o.kind,
                "offset_m": o.offset_m,
                "width_m": o.width_m,
                "height_m": o.height_m,
                "sill_m": o.sill_m,
                "hinge_at_end": o.hinge_at_end,
                "swing_right": o.swing_right,
                "obb": plan::opening_box(wall, o),
            }))
        })
        .collect();
    let roads: Vec<Value> = doc
        .roads
        .iter()
        .filter(|r| r.width_m.is_finite() && r.points.iter().all(|p| p.x.is_finite() && p.y.is_finite()))
        .map(|r| {
            json!({
                "id": r.id,
                "width_m": r.width_m,
                "length_m": plan::road_length(r),
                "points": r.points.iter().map(|p| [p.x, 0.0, p.y]).collect::<Vec<_>>(),
                "boxes": plan::road_boxes(r),
            })
        })
        .collect();
    let fixtures: Vec<Value> = doc
        .fixtures
        .iter()
        .filter(|f| f.origin.x.is_finite() && f.origin.y.is_finite() && f.width_m.is_finite() && f.depth_m.is_finite())
        .map(|f| {
            json!({
                "id": f.id,
                "kind": f.kind,
                "label": f.label,
                "height_m": plan::fixture_height(f),
                "obb": plan::fixture_box(f),
            })
        })
        .collect();
    let detected = plan::detect_rooms(doc);
    let detected_area_m2: f32 = detected.iter().map(|r| r.area_m2).sum();
    let detected_rooms: Vec<Value> = detected
        .iter()
        .map(|r| {
            json!({
                "polygon": ring(&r.polygon),
                "holes": r.holes.iter().map(&ring).collect::<Vec<_>>(),
                "area_m2": r.area_m2,
                "perimeter_m": r.perimeter_m,
                "centroid": world(r.centroid),
            })
        })
        .collect();
    json!({
        "schema": "gravora.blockout.v1",
        "title": doc.title,
        "snap_grid_m": doc.snap_grid_m,
        "total_area_m2": doc.total_area_m2(),
        "walls": walls,
        "rooms": rooms,
        "openings": openings,
        "roads": roads,
        "fixtures": fixtures,
        "detected_rooms": detected_rooms,
        "detected_area_m2": detected_area_m2,
    })
}

/// Compile a [`SurfaceDoc`] into Gravora Engine material bindings.
pub fn compile_surface(doc: &SurfaceDoc) -> Value {
    json!({
        "schema": "gravora.material.v1",
        "name": doc.name,
        "channels": doc.channels,
        "grade": doc.grade,
    })
}

/// Compile an [`AudioDoc`] with linear amplitudes and equal-power pan gains.
pub fn compile_audio_bank(doc: &AudioDoc) -> Value {
    let tracks: Vec<Value> = doc
        .tracks
        .iter()
        .map(|t| {
            let (left, right) = equal_power_pan(t.pan);
            json!({
                "id": t.id,
                "name": t.name,
                "gain_linear": if t.muted { 0.0 } else { db_to_linear(t.gain_db) },
                "pan_gains": [left, right],
                "muted": t.muted,
                "asset_id": t.asset_id,
            })
        })
        .collect();
    json!({
        "schema": "gravora.audio_bank.v1",
        "name": doc.name,
        "sample_rate_hz": doc.sample_rate_hz,
        "target_lufs": doc.target_lufs,
        "tracks": tracks,
    })
}

/// Compile a [`MotionDoc`] into Gravora Engine cutscene shots.
pub fn compile_cutscene(doc: &MotionDoc) -> Value {
    json!({
        "schema": "gravora.cutscene.v1",
        "name": doc.name,
        "fps": doc.fps,
        "duration_ms": doc.duration_ms(),
        "shots": doc.clips,
        "captions": doc.captions,
    })
}

/// Export [`MotionDoc`] captions as standard SubRip (`.srt`) text.
pub fn export_srt(doc: &MotionDoc) -> String {
    let mut out = String::new();
    for (idx, cue) in doc.captions.iter().enumerate() {
        let _ = writeln!(out, "{}", idx + 1);
        let _ = writeln!(out, "{} --> {}", fmt_srt_time(cue.start_ms), fmt_srt_time(cue.end_ms));
        let _ = writeln!(out, "{}", cue.text);
        let _ = writeln!(out);
    }
    out
}

fn fmt_srt_time(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1_000;
    let rem = ms % 1_000;
    format!("{h:02}:{m:02}:{s:02},{rem:03}")
}

/// Compile all dirty/uncompiled JSON assets tracked in `project` into `build/`.
pub fn build_project(project: &mut StudioProject) -> BuildReport {
    let mut report = BuildReport::default();
    if let Err(e) = crate::library::validate(&project.manifest) {
        report.errors.push(e.to_string());
        return report;
    }
    project.refresh_status();
    project.refresh_links();
    let hashes: Vec<_> = project.manifest.assets.iter().map(|a| {
        crate::library::resolve(&project.root, &a.source_rel)
            .and_then(|p| Ok(crate::sha2_file(&p)?)).ok()
    }).collect();
    let graph = crate::library::Index::new(&project.manifest.assets);
    for i in 0..project.manifest.assets.len() {
        let assets = &project.manifest.assets;
        let a = &assets[i];
        let (id, kind, src_rel) = (a.id.clone(), a.kind, a.source_rel.clone());
        if a.status == AssetStatus::PendingApproval { report.skipped.push(id); continue; }
        let order = match graph.closure(assets, &id) {
            Ok(order) => order,
            Err(e) => { report.errors.push(format!("{id}: {e}")); continue; }
        };
        if let Some(&j) = order.iter().find(|&&j| hashes[j].is_none() || assets[j].status == AssetStatus::PendingApproval) {
            report.errors.push(format!("{id}: unavailable {}", assets[j].id));
            continue;
        }
        let inputs: Vec<_> = order.iter().map(|&j| (&assets[j].id, &hashes[j], &assets[j].details.import_settings, (j != i && a.kind == AssetKind::Material).then_some(&assets[j].source_rel))).collect();
        let key = crate::sha2_bytes(&serde_json::to_vec(&(1, &project.manifest.id, inputs)).unwrap());
        if a.status == AssetStatus::Clean && a.details.build_key.as_ref() == Some(&key) {
            report.skipped.push(id);
            continue;
        }
        let src_path = project.root.join(&src_rel);
        let compiled_val = match kind {
            AssetKind::Scene if src_rel.ends_with(".scene.json") || src_rel.ends_with(".prefab.json") => DocumentStore::load_json::<SceneDoc>(&src_path).map(|d| compile_scene(&d, Some(project))),
            AssetKind::Material => DocumentStore::load_json::<SurfaceDoc>(&src_path).map(|mut d| {
                let c = &mut d.channels;
                for name in [&mut c.albedo,&mut c.normal,&mut c.metallic,&mut c.roughness,&mut c.ao].into_iter().flatten() {
                    if let Some(source) = assets.iter().find(|item| item.id == *name || item.details.previous_paths.contains(name)) {
                        name.clone_from(&source.source_rel);
                    }
                }
                compile_surface(&d)
            }),
            AssetKind::Floorplan => DocumentStore::load_json::<FloorplanDoc>(&src_path).map(|d| compile_floorplan(&d)),
            AssetKind::Codex => DocumentStore::load_json::<CodexDoc>(&src_path).map(|d| compile_codex(&d)),
            AssetKind::Audio if src_rel.ends_with(".snd.json") || src_rel.ends_with(".audio.json") => DocumentStore::load_json::<AudioDoc>(&src_path).map(|d| compile_audio_bank(&d)),
            AssetKind::Motion if src_rel.ends_with(".cut.json") || src_rel.ends_with(".motion.json") => DocumentStore::load_json::<MotionDoc>(&src_path).map(|d| compile_cutscene(&d)),
            _ => {
                report.skipped.push(id);
                continue;
            }
        };
        let Some(val) = compiled_val else {
            report.errors.push(format!("failed to parse `{src_rel}`"));
            continue;
        };
        let out_rel = format!("{}/{id}.compiled.json", project.manifest.paths.build);
        let out_path = match crate::library::resolve(&project.root, &out_rel) {
            Ok(path) => path,
            Err(e) => { report.errors.push(format!("{id}: {e}")); continue; }
        };
        if out_path.exists() && a.compiled_rel.as_ref() != Some(&out_rel) {
            report.errors.push(format!("{id}: untracked output {out_rel}"));
            continue;
        }
        if out_path.exists() && (a.compiled_sha256.is_none() || crate::sha2_file(&out_path).ok() != a.compiled_sha256) {
            report.errors.push(format!("{id}: output changed outside build"));
            continue;
        }
        if crate::sha2_file(&src_path).ok() != hashes[i] {
            report.errors.push(format!("{id}: source changed during build"));
            continue;
        }
        if let Err(e) = DocumentStore::save_json(&out_path, &val) {
            report.errors.push(format!("{id}: {e}"));
            continue;
        }
        if let Err(e) = project.mark_compiled(&id, &out_rel) {
            report.errors.push(format!("{id}: {e}"));
            continue;
        }
        project.manifest.assets[i].details.build_key = Some(key);
        report.compiled.push(id);
    }
    if let Err(e) = project.save() { report.errors.push(format!("{e:#}")); }
    let asset_errors: Vec<_> = report.errors.iter().map(|msg| {
        match msg.split_once(": ") {
            Some((id, rest)) if !id.contains(' ') => json!({"asset_id": id, "message": rest}),
            _ => json!({"asset_id": Value::Null, "message": msg}),
        }
    }).collect();
    let outputs: Vec<_> = project.manifest.assets.iter()
        .filter(|a| a.status == AssetStatus::Clean && (report.compiled.contains(&a.id) || report.skipped.contains(&a.id)))
        .map(|a| {
            let mut deps: Vec<&str> = a.details.dependencies.iter().chain(&a.details.detected).map(String::as_str).collect();
            deps.sort_unstable();
            deps.dedup();
            json!({
                "id": a.id,
                "path": a.compiled_rel,
                "sha256": a.compiled_sha256,
                "key": a.details.build_key,
                "dependencies": deps,
            })
        }).collect();
    let summary = json!({
        "schema": "aversum.build.v1",
        "project_id": project.manifest.id,
        "built_unix": crate::project::now_unix(),
        "outputs": outputs,
        "asset_errors": asset_errors,
        "report": report,
    });
    if let Err(e) = crate::library::resolve(&project.root, ".aversum/index/build.json")
        .and_then(|path| DocumentStore::save_json(&path, &summary)) { report.errors.push(e.to_string()); }
    report
}
