//! Structured codex inspection, visual dialogue-graph / table preview, full table & branching
//! dialogue mutations and atomic batching for Tablen Codex.

use std::collections::BTreeMap;

use apps::mcp_image::{CropRegion, PreviewOptions, draw_pill};
use creative::bridge::DialogueChoice;
use creative::{CodexDoc, dialogue, sheet};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub fn doc_summary(doc: &CodexDoc, active_tab: usize) -> Value {
    let tables: Vec<Value> = doc
        .tables
        .iter()
        .enumerate()
        .map(|(i, tb)| {
            json!({
                "index": i,
                "name": tb.name,
                "columns": tb.columns,
                "row_count": tb.rows.len(),
                "rows": tb.rows,
            })
        })
        .collect();
    let dialogues: Vec<Value> = doc
        .dialogues
        .iter()
        .enumerate()
        .map(|(i, d)| {
            json!({
                "index": i,
                "id": d.id,
                "speaker": d.speaker,
                "line": d.line,
                "next_id": d.next_id,
                "choices": d.choices,
                "condition": d.condition,
                "effects": d.effects,
                "tags": d.tags,
                "notes": d.notes,
            })
        })
        .collect();
    json!({
        "title": doc.title,
        "active_tab": active_tab,
        "tables": tables,
        "dialogues": dialogues,
    })
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewArgs {
    pub max_size: Option<u32>,
    pub region: Option<CropRegion>,
}

fn draw_line(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, col: Rgba<u8>) {
    let dx = (x1 - x0) as f32;
    let dy = (y1 - y0) as f32;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    let (w, h) = (img.width() as i32, img.height() as i32);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let px = (x0 as f32 + dx * t).round() as i32;
        let py = (y0 as f32 + dy * t).round() as i32;
        if px >= 0 && py >= 0 && px < w && py < h {
            img.put_pixel(px as u32, py as u32, col);
        }
    }
}

/// Renders a visual diagram of the dialogue graph (or table grid summary when no dialogues exist).
pub fn render_preview_value(doc: &CodexDoc, args: &PreviewArgs) -> Result<Value, String> {
    let w = 720u32;
    let h = 440u32;
    let mut img = RgbaImage::from_pixel(w, h, Rgba([20, 22, 28, 255]));

    draw_pill(
        &mut img,
        12,
        10,
        &format!("TABLEN TBL:{} DLG:{}", doc.tables.len(), doc.dialogues.len()),
        Rgba([30, 41, 59, 255]),
        Rgba([226, 232, 240, 255]),
    );

    if !doc.dialogues.is_empty() {
        let graph = dialogue::DialogueGraph::build(doc);
        let nodes = graph.layout();
        let rects: Vec<_> = nodes.iter().map(super::graph::node_rect).collect();
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for n in &rects {
            min_x = min_x.min(n.min.x);
            min_y = min_y.min(n.min.y);
            max_x = max_x.max(n.max.x);
            max_y = max_y.max(n.max.y);
        }
        let span_x = (max_x - min_x).max(1.0);
        let span_y = (max_y - min_y).max(1.0);
        let sx = (w as f32 - 64.0) / span_x;
        let sy = (h as f32 - 72.0) / span_y;
        let scale = sx.min(sy).min(1.0);
        let map_pt = |x: f32, y: f32| -> (i32, i32) {
            (
                (32.0 + (x - min_x) * scale).round() as i32,
                (44.0 + (y - min_y) * scale).round() as i32,
            )
        };
        for edge in graph.edges() {
            if let (Some(a), Some(b)) = (rects.get(edge.from), rects.get(edge.to)) {
                let (ax, ay) = map_pt(a.max.x, (a.min.y + a.max.y) * 0.5);
                let (bx, by) = map_pt(b.min.x, (b.min.y + b.max.y) * 0.5);
                let col = if matches!(edge.kind, dialogue::EdgeKind::Choice(_)) { Rgba([56, 189, 248, 255]) } else { Rgba([148, 163, 184, 255]) };
                draw_line(&mut img, ax, ay, bx, by, col);
            }
        }
        for (node, rect) in nodes.iter().zip(&rects) {
            let (x0, y0) = map_pt(rect.min.x, rect.min.y);
            let nw = (super::graph::NODE_W * scale).round().max(1.0) as i32;
            let nh = (super::graph::NODE_H * scale).round().max(1.0) as i32;
            for py in y0.max(0)..(y0 + nh).min(h as i32) {
                for px in x0.max(0)..(x0 + nw).min(w as i32) {
                    let border = px == x0 || py == y0 || px == x0 + nw - 1 || py == y0 + nh - 1;
                    img.put_pixel(
                        px as u32,
                        py as u32,
                        if border { Rgba([99, 102, 241, 255]) } else { Rgba([30, 41, 59, 255]) },
                    );
                }
            }
            if nh >= 22 && nw >= 48 && let Some(entry) = doc.dialogues.get(node.entry_index) {
                draw_pill(
                    &mut img,
                    x0 + 4,
                    y0 + 4,
                    &format!("{}:{}", entry.id, entry.speaker),
                    Rgba([15, 23, 42, 230]),
                    Rgba([248, 250, 252, 255]),
                );
            }
        }
    } else if let Some(tb) = doc.tables.first() {
        let mut y = 44i32;
        draw_pill(&mut img, 16, y, &tb.name, Rgba([37, 99, 235, 255]), Rgba([255, 255, 255, 255]));
        y += 22;
        let col_w = ((w as i32 - 32) / tb.columns.len().max(1) as i32).clamp(64, 180);
        for (ci, col) in tb.columns.iter().enumerate() {
            draw_pill(&mut img, 16 + ci as i32 * col_w, y, col, Rgba([51, 65, 85, 255]), Rgba([248, 250, 252, 255]));
        }
        y += 18;
        for row in tb.rows.iter().take(16) {
            for (ci, col) in tb.columns.iter().enumerate() {
                let txt = row.get(col).map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                }).unwrap_or_default();
                draw_pill(&mut img, 16 + ci as i32 * col_w, y, &txt, Rgba([30, 41, 59, 255]), Rgba([203, 213, 225, 255]));
            }
            y += 16;
            if y > h as i32 - 20 {
                break;
            }
        }
    }

    let mut meta = Map::new();
    meta.insert("tables".into(), json!(doc.tables.len()));
    meta.insert("dialogues".into(), json!(doc.dialogues.len()));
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

pub fn resolve_dialogue(doc: &CodexDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.dialogues
            .iter()
            .position(|d| d.id == id)
            .ok_or_else(|| format!("dialogue `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.dialogues.len() {
            Ok(idx)
        } else {
            Err(format!("dialogue index {idx} out of range"))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn apply_step(doc: &mut CodexDoc, step: &Value) -> Result<(), String> {
    let op = step["op"]
        .as_str()
        .or_else(|| step["do"].as_str())
        .ok_or("batch step missing `op`")?;
    let args = if step.get("with").is_some() { &step["with"] } else { step };
    match op {
        "add-table" => {
            let name = args["name"].as_str().ok_or("missing name")?.to_owned();
            let cols: Vec<String> = serde_json::from_value(args["columns"].clone()).map_err(|e| e.to_string())?;
            doc.add_table(name, cols);
        }
        "add-column" => {
            let ti = args["table_index"].as_u64().ok_or("missing table_index")? as usize;
            let name = args["name"].as_str().ok_or("missing name")?.trim().to_owned();
            let tb = doc.tables.get_mut(ti).ok_or("table not found")?;
            if name.is_empty() || tb.columns.iter().any(|c| c == &name) {
                return Err("invalid or duplicate column name".into());
            }
            tb.columns.push(name);
        }
        "add-row" => {
            let ti = args["table_index"].as_u64().ok_or("missing table_index")? as usize;
            let values: BTreeMap<String, Value> = serde_json::from_value(args["values"].clone()).map_err(|e| e.to_string())?;
            let tb = doc.tables.get_mut(ti).ok_or("table not found")?;
            tb.rows.push(values);
        }
        "remove-row" => {
            let ti = args["table_index"].as_u64().ok_or("missing table_index")? as usize;
            let ri = args["row_index"].as_u64().ok_or("missing row_index")? as usize;
            let tb = doc.tables.get_mut(ti).ok_or("table not found")?;
            if ri >= tb.rows.len() {
                return Err("row index out of range".into());
            }
            tb.rows.remove(ri);
        }
        "remove-table" => {
            let ti = args["table_index"].as_u64().ok_or("missing table_index")? as usize;
            if ti >= doc.tables.len() {
                return Err("table index out of range".into());
            }
            doc.tables.remove(ti);
        }
        "sort-table" => {
            let ti = args["table_index"].as_u64().ok_or("missing table_index")? as usize;
            let ci = args["column_index"].as_u64().ok_or("missing column_index")? as usize;
            let desc = args["descending"].as_bool().unwrap_or(false);
            let dir = if desc { sheet::SortDirection::Descending } else { sheet::SortDirection::Ascending };
            sheet::sort_rows(doc, ti, ci, dir).map_err(|e| e.to_string())?;
        }
        "set-cell" => {
            let ti = args["table"].as_u64().ok_or("missing table")? as usize;
            let r = args["row"].as_u64().ok_or("missing row")? as usize;
            let c = args["column"].as_u64().ok_or("missing column")? as usize;
            let text = args["text"].as_str().ok_or("missing text")?;
            let tb = doc.tables.get_mut(ti).ok_or("table not found")?;
            sheet::set_cell_input(tb, r, c, text).map_err(|e| e.to_string())?;
        }
        "add-dialogue" => {
            let id = args["id"].as_str().ok_or("missing id")?.to_owned();
            let speaker = args["speaker"].as_str().unwrap_or("").to_owned();
            let line = args["line"].as_str().ok_or("missing line")?.to_owned();
            let next_id = args["next_id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            doc.add_dialogue(id, speaker, line, next_id);
        }
        "update-dialogue" => {
            let di = resolve_dialogue(doc, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
            let entry = &mut doc.dialogues[di];
            if let Some(s) = args["speaker"].as_str() { entry.speaker = s.to_owned(); }
            if let Some(l) = args["line"].as_str() { entry.line = l.to_owned(); }
            if let Some(v) = args.get("next_id") {
                entry.next_id = v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
            }
            if let Some(v) = args.get("choices") && !v.is_null() {
                let choices: Vec<DialogueChoice> = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                entry.choices = choices;
            }
            if let Some(v) = args.get("condition") {
                entry.condition = v.as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned);
            }
            if let Some(v) = args.get("effects") && !v.is_null() {
                entry.effects = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
            }
            if let Some(v) = args.get("tags") && !v.is_null() {
                entry.tags = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
            }
            if let Some(n) = args["notes"].as_str() { entry.notes = n.to_owned(); }
        }
        "remove-dialogue" => {
            let di = resolve_dialogue(doc, args["index"].as_u64().map(|v| v as usize), args["id"].as_str())?;
            doc.dialogues.remove(di);
        }
        other => return Err(format!("unsupported batch op `{other}`")),
    }
    Ok(())
}

pub fn run_atomic_batch(doc: &CodexDoc, ops: &[Value]) -> Result<CodexDoc, String> {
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
fn batch_sort_uses_numeric_values_and_rejects_unknown_columns() {
    let doc = run_atomic_batch(&CodexDoc::default(), &[
        json!({"op":"add-table", "name":"Items", "columns":["price"]}),
        json!({"op":"add-row", "table_index":0, "values":{"price":12}}),
        json!({"op":"add-row", "table_index":0, "values":{"price":2}}),
        json!({"op":"sort-table", "table_index":0, "column_index":0}),
    ]).unwrap();
    assert_eq!(doc.tables[0].rows[0]["price"], 2);
    assert!(run_atomic_batch(&doc, &[json!({"op":"sort-table", "table_index":0, "column_index":1})]).is_err());
    let sorted = run_atomic_batch(&doc, &[json!({
        "op":"sort-table", "table_index":0, "column_index":0, "descending":true
    })]).unwrap();
    assert_eq!(sorted.tables[0].rows[0]["price"], 12);
}

#[test]
fn preview_history_and_project_round_trip() {
    let empty = CodexDoc::default();
    let populated = preview_tests::check_batch(&empty, serde_json::json!({"op":"add-dialogue","id":"d01","speaker":"Hero","line":"Hi."}), |steps| {
        run_atomic_batch(&empty, steps)
    });
    preview_tests::check_document(empty, populated, creative::AssetKind::Codex, |doc, region| {
        render_preview_value(doc, &PreviewArgs { max_size: Some(128), region })
    });
}
