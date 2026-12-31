//! Structured inspection, visual preview generation, in-place layer mutations and atomic batch
//! execution for Glifora Vector.

use apps::mcp_image::{CropRegion, PreviewLabel, PreviewOptions};
use creative::vector_edit::{
    self, Affine2, AlignMode, FillRule, GradientKind, GradientStop, GradientUnits, PathData,
    TextAnchor, VectorDoc, VectorGradient, VectorItem, VectorPath, VectorText, ZMove,
};
use creative::{Rect2, Vec2, circle_path, rect_path, regular_polygon_path};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::raster;

fn bbox_json(rect: Option<Rect2>) -> Value {
    match rect {
        Some(r) => json!({
            "x": r.min.x,
            "y": r.min.y,
            "width": r.width(),
            "height": r.height(),
            "max_x": r.max.x,
            "max_y": r.max.y,
        }),
        None => Value::Null,
    }
}

/// Returns a complete, structured snapshot of `doc` and the active selection (without dumping raw image base64).
pub fn doc_summary(doc: &VectorDoc, selection: &[VectorItem]) -> Value {
    let images: Vec<Value> = doc
        .images
        .iter()
        .enumerate()
        .map(|(i, im)| {
            json!({
                "index": i,
                "id": im.id,
                "name": im.name,
                "x": im.x,
                "y": im.y,
                "width": im.width,
                "height": im.height,
                "opacity": im.opacity,
                "visible": im.visible,
                "locked": im.locked,
                "reference": im.reference,
                "mime": im.mime,
                "selected": selection.contains(&VectorItem::Image(i)),
            })
        })
        .collect();
    let paths: Vec<Value> = doc
        .paths
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let bbox = vector_edit::item_bbox(doc, VectorItem::Path(i));
            json!({
                "index": i,
                "id": p.id,
                "name": p.name,
                "d": p.d,
                "fill": p.fill,
                "stroke": p.stroke,
                "stroke_width": p.stroke_width,
                "opacity": p.opacity,
                "fill_rule": p.fill_rule,
                "visible": p.visible,
                "locked": p.locked,
                "bbox": bbox_json(bbox),
                "selected": selection.contains(&VectorItem::Path(i)),
            })
        })
        .collect();
    let texts: Vec<Value> = doc
        .texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let bbox = vector_edit::item_bbox(doc, VectorItem::Text(i));
            json!({
                "index": i,
                "id": t.id,
                "name": t.name,
                "text": t.text,
                "x": t.x,
                "y": t.y,
                "font_size": t.font_size,
                "fill": t.fill,
                "font_family": t.font_family,
                "anchor": t.anchor,
                "opacity": t.opacity,
                "visible": t.visible,
                "locked": t.locked,
                "bbox": bbox_json(bbox),
                "selected": selection.contains(&VectorItem::Text(i)),
            })
        })
        .collect();
    let sel: Vec<Value> = selection
        .iter()
        .map(|item| match *item {
            VectorItem::Image(i) => json!({ "kind": "image", "index": i, "id": doc.images.get(i).map(|x| x.id.as_str()) }),
            VectorItem::Path(i) => json!({ "kind": "path", "index": i, "id": doc.paths.get(i).map(|x| x.id.as_str()) }),
            VectorItem::Text(i) => json!({ "kind": "text", "index": i, "id": doc.texts.get(i).map(|x| x.id.as_str()) }),
        })
        .collect();
    json!({
        "name": doc.name,
        "artboard": { "width": doc.width, "height": doc.height },
        "counts": {
            "images": doc.images.len(),
            "paths": doc.paths.len(),
            "texts": doc.texts.len(),
            "gradients": doc.gradients.len(),
        },
        "selection": sel,
        "gradients": doc.gradients,
        "images": images,
        "paths": paths,
        "texts": texts,
    })
}

/// Parameters for `render-preview` (all optional).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewArgs {
    pub max_size: Option<u32>,
    pub include_reference: Option<bool>,
    pub background: Option<String>,
    pub grid: Option<bool>,
    pub grid_step: Option<f32>,
    pub labels: Option<bool>,
    pub region: Option<CropRegion>,
}

/// Renders the artboard into an MCP multimodal PNG preview payload.
pub fn render_preview_value(doc: &VectorDoc, args: &PreviewArgs) -> Result<Value, String> {
    let include_ref = args.include_reference.unwrap_or(true);
    let bg = args.background.as_deref().unwrap_or("white");
    let max_size = args.max_size.unwrap_or(768).clamp(64, 2048);

    // When a close-up crop is requested, render at higher source scale so the cropped area stays crisp.
    let render_cap = if let Some(r) = args.region
        && r.width > 0.0
        && r.height > 0.0
    {
        let ratio = (doc.width / r.width).max(doc.height / r.height).clamp(1.0, 4.0);
        ((max_size as f32 * ratio).round() as u32).clamp(max_size, 3072)
    } else {
        max_size
    };

    let rgba = raster::render_rgba(doc, include_ref, Some(render_cap), bg)
        .map_err(|e| format!("render preview failed: {e}"))?;

    let mut labels = Vec::new();
    if args.labels.unwrap_or(false) {
        for (i, p) in doc.paths.iter().enumerate() {
            if !p.visible {
                continue;
            }
            if let Some(b) = vector_edit::item_bbox(doc, VectorItem::Path(i)) {
                let tag = if p.name.is_empty() { format!("p{i}:{}", p.id) } else { format!("p{i}:{}", p.name) };
                labels.push(PreviewLabel {
                    x: b.min.x,
                    y: b.min.y,
                    w: b.width().max(1.0),
                    h: b.height().max(1.0),
                    text: tag,
                    color: [37, 99, 235],
                });
            }
        }
        for (i, t) in doc.texts.iter().enumerate() {
            if !t.visible {
                continue;
            }
            if let Some(b) = vector_edit::item_bbox(doc, VectorItem::Text(i)) {
                labels.push(PreviewLabel {
                    x: b.min.x,
                    y: b.min.y,
                    w: b.width().max(1.0),
                    h: b.height().max(1.0),
                    text: format!("t{i}:{}", t.id),
                    color: [16, 185, 129],
                });
            }
        }
    }

    let mut meta = Map::new();
    meta.insert("artboard".into(), json!({ "width": doc.width, "height": doc.height }));
    meta.insert("layers".into(), json!(doc.paths.len() + doc.texts.len() + doc.images.len()));
    meta.insert("include_reference".into(), json!(include_ref));

    apps::mcp_image::encode_rgba_preview(
        rgba,
        &PreviewOptions {
            max_size,
            region: args.region,
            grid: args.grid.unwrap_or(false),
            grid_step: args.grid_step,
            doc_size: Some((doc.width, doc.height)),
            labels,
        },
        meta,
    )
    .map_err(|e| format!("encode preview failed: {e}"))
}

pub fn resolve_path_index(doc: &VectorDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.paths
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| format!("path `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.paths.len() {
            Ok(idx)
        } else {
            Err(format!("path index {idx} out of range (0..{})", doc.paths.len()))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn resolve_text_index(doc: &VectorDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.texts
            .iter()
            .position(|t| t.id == id)
            .ok_or_else(|| format!("text `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.texts.len() {
            Ok(idx)
        } else {
            Err(format!("text index {idx} out of range (0..{})", doc.texts.len()))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn resolve_image_index(doc: &VectorDoc, index: Option<usize>, id: Option<&str>) -> Result<usize, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        doc.images
            .iter()
            .position(|im| im.id == id)
            .ok_or_else(|| format!("image `{id}` not found"))
    } else if let Some(idx) = index {
        if idx < doc.images.len() {
            Ok(idx)
        } else {
            Err(format!("image index {idx} out of range (0..{})", doc.images.len()))
        }
    } else {
        Err("specify `index` or `id`".into())
    }
}

pub fn resolve_item(
    doc: &VectorDoc,
    kind: Option<&str>,
    index: Option<usize>,
    id: Option<&str>,
) -> Result<VectorItem, String> {
    if let Some(id) = id.filter(|s| !s.trim().is_empty()) {
        return vector_edit::find_item(doc, id).ok_or_else(|| format!("layer `{id}` not found"));
    }
    let idx = index.ok_or_else(|| "specify `index` or `id`".to_string())?;
    match kind.unwrap_or("path").to_ascii_lowercase().as_str() {
        "path" => (idx < doc.paths.len())
            .then_some(VectorItem::Path(idx))
            .ok_or_else(|| format!("path index {idx} out of range")),
        "text" => (idx < doc.texts.len())
            .then_some(VectorItem::Text(idx))
            .ok_or_else(|| format!("text index {idx} out of range")),
        "image" => (idx < doc.images.len())
            .then_some(VectorItem::Image(idx))
            .ok_or_else(|| format!("image index {idx} out of range")),
        other => Err(format!("unknown layer kind `{other}` (use path, text, or image)")),
    }
}

pub fn parse_fill_rule(raw: &str) -> Result<FillRule, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "nonzero" | "non-zero" | "non_zero" => Ok(FillRule::NonZero),
        "evenodd" | "even-odd" | "even_odd" => Ok(FillRule::EvenOdd),
        other => Err(format!("invalid fill_rule `{other}` (use nonzero or evenodd)")),
    }
}

pub fn parse_text_anchor(raw: &str) -> Result<TextAnchor, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "start" | "left" => Ok(TextAnchor::Start),
        "middle" | "center" => Ok(TextAnchor::Middle),
        "end" | "right" => Ok(TextAnchor::End),
        other => Err(format!("invalid anchor `{other}` (use start, middle, or end)")),
    }
}

pub fn parse_z_move(raw: &str) -> Result<ZMove, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "front" | "to-front" | "top" => Ok(ZMove::ToFront),
        "back" | "to-back" | "bottom" => Ok(ZMove::ToBack),
        "forward" | "up" => Ok(ZMove::Forward),
        "backward" | "down" => Ok(ZMove::Backward),
        other => Err(format!("invalid reorder direction `{other}` (use front, back, forward, or backward)")),
    }
}

pub fn parse_align_mode(raw: &str) -> Result<AlignMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "left" => Ok(AlignMode::Left),
        "center" | "center-x" => Ok(AlignMode::Center),
        "right" => Ok(AlignMode::Right),
        "top" => Ok(AlignMode::Top),
        "middle" | "center-y" => Ok(AlignMode::Middle),
        "bottom" => Ok(AlignMode::Bottom),
        other => Err(format!("invalid align mode `{other}` (use left, center, right, top, middle, or bottom)")),
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdatePathArgs {
    pub index: Option<usize>,
    pub id: Option<String>,
    pub d: Option<String>,
    pub fill: Option<String>,
    pub stroke: Option<String>,
    pub stroke_width: Option<f32>,
    pub opacity: Option<f32>,
    pub fill_rule: Option<String>,
    pub name: Option<String>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

pub fn apply_update_path(doc: &mut VectorDoc, args: &UpdatePathArgs) -> Result<VectorItem, String> {
    let idx = resolve_path_index(doc, args.index, args.id.as_deref())?;
    if let Some(d) = &args.d {
        if d.trim().is_empty() || vector_edit::parse_path(d).is_err() {
            return Err("invalid SVG path data".into());
        }
    }
    let fill_rule = match &args.fill_rule {
        Some(raw) => Some(parse_fill_rule(raw)?),
        None => None,
    };
    if let Some(sw) = args.stroke_width
        && (!sw.is_finite() || sw < 0.0)
    {
        return Err("stroke_width must be a finite number >= 0".into());
    }
    if let Some(op) = args.opacity
        && !op.is_finite()
    {
        return Err("opacity must be finite".into());
    }
    let p = &mut doc.paths[idx];
    if let Some(d) = &args.d {
        p.d = d.clone();
    }
    if let Some(fill) = &args.fill {
        p.fill = fill.clone();
    }
    if let Some(stroke) = &args.stroke {
        p.stroke = stroke.clone();
    }
    if let Some(sw) = args.stroke_width {
        p.stroke_width = sw;
    }
    if let Some(op) = args.opacity {
        p.opacity = op.clamp(0.0, 1.0);
    }
    if let Some(fr) = fill_rule {
        p.fill_rule = fr;
    }
    if let Some(name) = &args.name {
        p.name = name.clone();
    }
    if let Some(v) = args.visible {
        p.visible = v;
    }
    if let Some(l) = args.locked {
        p.locked = l;
    }
    Ok(VectorItem::Path(idx))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateTextArgs {
    pub index: Option<usize>,
    pub id: Option<String>,
    pub text: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub font_size: Option<f32>,
    pub fill: Option<String>,
    pub font_family: Option<String>,
    pub anchor: Option<String>,
    pub opacity: Option<f32>,
    pub name: Option<String>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

pub fn apply_update_text(doc: &mut VectorDoc, args: &UpdateTextArgs) -> Result<VectorItem, String> {
    let idx = resolve_text_index(doc, args.index, args.id.as_deref())?;
    let anchor = match &args.anchor {
        Some(raw) => Some(parse_text_anchor(raw)?),
        None => None,
    };
    if let Some(fs) = args.font_size
        && (!fs.is_finite() || fs <= 0.0)
    {
        return Err("font_size must be > 0".into());
    }
    let t = &mut doc.texts[idx];
    if let Some(text) = &args.text {
        t.text = text.clone();
    }
    if let Some(x) = args.x
        && x.is_finite()
    {
        t.x = x;
    }
    if let Some(y) = args.y
        && y.is_finite()
    {
        t.y = y;
    }
    if let Some(fs) = args.font_size {
        t.font_size = fs;
    }
    if let Some(fill) = &args.fill {
        t.fill = fill.clone();
    }
    if let Some(ff) = &args.font_family {
        t.font_family = ff.clone();
    }
    if let Some(a) = anchor {
        t.anchor = a;
    }
    if let Some(op) = args.opacity
        && op.is_finite()
    {
        t.opacity = op.clamp(0.0, 1.0);
    }
    if let Some(name) = &args.name {
        t.name = name.clone();
    }
    if let Some(v) = args.visible {
        t.visible = v;
    }
    if let Some(l) = args.locked {
        t.locked = l;
    }
    Ok(VectorItem::Text(idx))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateImageArgs {
    pub index: Option<usize>,
    pub id: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub opacity: Option<f32>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub reference: Option<bool>,
    pub name: Option<String>,
}

pub fn apply_update_image(doc: &mut VectorDoc, args: &UpdateImageArgs) -> Result<VectorItem, String> {
    let idx = resolve_image_index(doc, args.index, args.id.as_deref())?;
    let im = &mut doc.images[idx];
    if let Some(x) = args.x
        && x.is_finite()
    {
        im.x = x;
    }
    if let Some(y) = args.y
        && y.is_finite()
    {
        im.y = y;
    }
    if let Some(w) = args.width {
        if !w.is_finite() || w <= 0.0 {
            return Err("width must be > 0".into());
        }
        im.width = w;
    }
    if let Some(h) = args.height {
        if !h.is_finite() || h <= 0.0 {
            return Err("height must be > 0".into());
        }
        im.height = h;
    }
    if let Some(op) = args.opacity
        && op.is_finite()
    {
        im.opacity = op.clamp(0.0, 1.0);
    }
    if let Some(v) = args.visible {
        im.visible = v;
    }
    if let Some(l) = args.locked {
        im.locked = l;
    }
    if let Some(r) = args.reference {
        im.reference = r;
    }
    if let Some(name) = &args.name {
        im.name = name.clone();
    }
    Ok(VectorItem::Image(idx))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddGradientArgs {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub units: Option<String>,
    #[serde(default)]
    pub x1: Option<f32>,
    #[serde(default)]
    pub y1: Option<f32>,
    #[serde(default)]
    pub x2: Option<f32>,
    #[serde(default)]
    pub y2: Option<f32>,
    #[serde(default)]
    pub cx: Option<f32>,
    #[serde(default)]
    pub cy: Option<f32>,
    #[serde(default)]
    pub r: Option<f32>,
    #[serde(default)]
    pub fx: Option<f32>,
    #[serde(default)]
    pub fy: Option<f32>,
    pub stops: Vec<GradientStop>,
}

pub fn apply_add_gradient(doc: &mut VectorDoc, args: &AddGradientArgs) -> Result<String, String> {
    let id = args.id.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
        return Err("gradient id must be non-empty ASCII letters, digits, `-`, `_` or `.`".into());
    }
    if args.stops.is_empty() {
        return Err("gradient requires at least one stop".into());
    }
    let units = match args.units.as_deref().map(str::trim) {
        Some("userSpaceOnUse") | Some("user") => GradientUnits::UserSpaceOnUse,
        _ => GradientUnits::ObjectBoundingBox,
    };
    let kind = match args.kind.trim().to_ascii_lowercase().as_str() {
        "linear" => GradientKind::Linear {
            x1: args.x1.unwrap_or(0.0),
            y1: args.y1.unwrap_or(0.0),
            x2: args.x2.unwrap_or(1.0),
            y2: args.y2.unwrap_or(0.0),
        },
        "radial" => GradientKind::Radial {
            cx: args.cx.unwrap_or(0.5),
            cy: args.cy.unwrap_or(0.5),
            r: args.r.unwrap_or(0.5).max(0.001),
            fx: args.fx,
            fy: args.fy,
        },
        other => return Err(format!("invalid gradient kind `{other}` (use linear or radial)")),
    };
    let stops = args
        .stops
        .iter()
        .map(|s| GradientStop {
            offset: if s.offset.is_finite() { s.offset.clamp(0.0, 1.0) } else { 0.0 },
            color: s.color.clone(),
            opacity: if s.opacity.is_finite() { s.opacity.clamp(0.0, 1.0) } else { 1.0 },
        })
        .collect();
    vector_edit::upsert_gradient(doc, VectorGradient { id: id.to_owned(), kind, units, stops });
    Ok(format!("url(#{id})"))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransformLayerArgs {
    pub kind: Option<String>,
    pub index: Option<usize>,
    pub id: Option<String>,
    pub dx: Option<f32>,
    pub dy: Option<f32>,
    pub scale_x: Option<f32>,
    pub scale_y: Option<f32>,
    pub rotate_deg: Option<f32>,
    pub flip_h: Option<bool>,
    pub flip_v: Option<bool>,
    pub fit_rect: Option<CropRegion>,
}

pub fn apply_transform_layer(doc: &mut VectorDoc, args: &TransformLayerArgs) -> Result<VectorItem, String> {
    let item = resolve_item(doc, args.kind.as_deref(), args.index, args.id.as_deref())?;
    let bbox = vector_edit::item_bbox(doc, item).ok_or_else(|| "layer has no bounds".to_string())?;
    let center = Vec2::new((bbox.min.x + bbox.max.x) * 0.5, (bbox.min.y + bbox.max.y) * 0.5);

    let mut m = Affine2::IDENTITY;
    if let Some(r) = args.fit_rect {
        if r.width <= 0.0 || r.height <= 0.0 {
            return Err("fit_rect width and height must be > 0".into());
        }
        let target = Rect2::from_points(Vec2::new(r.x, r.y), Vec2::new(r.x + r.width, r.y + r.height));
        m = Affine2::rect_to_rect(bbox, target);
    } else {
        let sx = args.scale_x.unwrap_or(1.0) * if args.flip_h.unwrap_or(false) { -1.0 } else { 1.0 };
        let sy = args.scale_y.unwrap_or(1.0) * if args.flip_v.unwrap_or(false) { -1.0 } else { 1.0 };
        if (sx - 1.0).abs() > 1e-6 || (sy - 1.0).abs() > 1e-6 {
            m = Affine2::scale_about(sx, sy, center).multiply(&m);
        }
        if let Some(deg) = args.rotate_deg
            && deg.abs() > 1e-6
        {
            m = Affine2::rotate_deg_about(deg, center).multiply(&m);
        }
        let dx = args.dx.unwrap_or(0.0);
        let dy = args.dy.unwrap_or(0.0);
        if dx.abs() > 1e-6 || dy.abs() > 1e-6 {
            m = Affine2::translate(dx, dy).multiply(&m);
        }
    }
    if !m.is_finite() {
        return Err("non-finite transform".into());
    }
    // Temporarily unlock only if needed? Respect lock for consistency:
    if vector_edit::transform_items(doc, &[item], &m) == 0 && !m.is_identity() {
        return Err("layer could not be transformed (is it locked?)".into());
    }
    Ok(item)
}

/// Applies one step inside an atomic `batch` operation on a candidate `VectorDoc`.
pub fn apply_batch_step(
    doc: &mut VectorDoc,
    active_fill: &str,
    step: &Value,
    last_item: &mut Option<VectorItem>,
) -> Result<(), String> {
    let op = step["op"]
        .as_str()
        .or_else(|| step["do"].as_str())
        .ok_or_else(|| "batch step missing `op`".to_string())?;
    let args = if step.get("with").is_some() { &step["with"] } else { step };
    match op {
        "set-artboard" => {
            let w = args["width"].as_f64().ok_or("missing width")? as f32;
            let h = args["height"].as_f64().ok_or("missing height")? as f32;
            if !w.is_finite() || !h.is_finite() || w < 16.0 || h < 16.0 {
                return Err("artboard dimensions must be >= 16".into());
            }
            doc.width = w;
            doc.height = h;
        }
        "clear" => {
            doc.paths.clear();
            doc.texts.clear();
            doc.gradients.clear();
            if args["include_images"].as_bool().unwrap_or(false) {
                doc.images.clear();
            }
            *last_item = None;
        }
        "add-rect" => {
            let x = args["x"].as_f64().unwrap_or(0.0) as f32;
            let y = args["y"].as_f64().unwrap_or(0.0) as f32;
            let w = args["w"].as_f64().or_else(|| args["width"].as_f64()).ok_or("missing w")? as f32;
            let h = args["h"].as_f64().or_else(|| args["height"].as_f64()).ok_or("missing h")? as f32;
            let rx = args["rx"].as_f64().unwrap_or(0.0) as f32;
            let id = args["id"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| vector_edit::unique_id(doc, "rect"));
            let fill = args["fill"].as_str().unwrap_or(active_fill).to_owned();
            let stroke = args["stroke"].as_str().unwrap_or("none").to_owned();
            let stroke_width = args["stroke_width"].as_f64().unwrap_or(1.5) as f32;
            let opacity = args["opacity"].as_f64().unwrap_or(1.0) as f32;
            let name = args["name"].as_str().unwrap_or("").to_owned();
            doc.paths.push(VectorPath {
                id,
                d: rect_path(x, y, w, h, rx),
                fill,
                stroke,
                stroke_width: stroke_width.max(0.0),
                name,
                opacity: opacity.clamp(0.0, 1.0),
                ..VectorPath::default()
            });
            *last_item = Some(VectorItem::Path(doc.paths.len() - 1));
        }
        "add-circle" => {
            let cx = args["cx_pos"].as_f64().or_else(|| args["cx"].as_f64()).ok_or("missing cx_pos")? as f32;
            let cy = args["cy_pos"].as_f64().or_else(|| args["cy"].as_f64()).ok_or("missing cy_pos")? as f32;
            let r = args["r"].as_f64().ok_or("missing r")? as f32;
            let id = args["id"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| vector_edit::unique_id(doc, "circle"));
            doc.paths.push(VectorPath {
                id,
                d: circle_path(cx, cy, r),
                fill: args["fill"].as_str().unwrap_or(active_fill).to_owned(),
                stroke: args["stroke"].as_str().unwrap_or("none").to_owned(),
                stroke_width: (args["stroke_width"].as_f64().unwrap_or(1.5) as f32).max(0.0),
                name: args["name"].as_str().unwrap_or("").to_owned(),
                opacity: (args["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0),
                ..VectorPath::default()
            });
            *last_item = Some(VectorItem::Path(doc.paths.len() - 1));
        }
        "add-polygon" => {
            let cx = args["cx_pos"].as_f64().or_else(|| args["cx"].as_f64()).ok_or("missing cx_pos")? as f32;
            let cy = args["cy_pos"].as_f64().or_else(|| args["cy"].as_f64()).ok_or("missing cy_pos")? as f32;
            let r = args["r"].as_f64().ok_or("missing r")? as f32;
            let sides = args["sides"].as_u64().unwrap_or(6) as usize;
            let id = vector_edit::unique_id(doc, "polygon");
            doc.paths.push(VectorPath {
                id,
                d: regular_polygon_path(cx, cy, r, sides),
                fill: args["fill"].as_str().unwrap_or(active_fill).to_owned(),
                stroke: args["stroke"].as_str().unwrap_or("none").to_owned(),
                stroke_width: (args["stroke_width"].as_f64().unwrap_or(1.5) as f32).max(0.0),
                name: args["name"].as_str().unwrap_or("").to_owned(),
                opacity: (args["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0),
                ..VectorPath::default()
            });
            *last_item = Some(VectorItem::Path(doc.paths.len() - 1));
        }
        "add-star" => {
            let cx = args["cx_pos"].as_f64().or_else(|| args["cx"].as_f64()).ok_or("missing cx_pos")? as f32;
            let cy = args["cy_pos"].as_f64().or_else(|| args["cy"].as_f64()).ok_or("missing cy_pos")? as f32;
            let outer_r = args["outer_r"].as_f64().ok_or("missing outer_r")? as f32;
            let inner_r = args["inner_r"].as_f64().unwrap_or((outer_r * 0.45) as f64) as f32;
            let points = args["points"].as_u64().unwrap_or(5) as usize;
            let outline = PathData::star(Vec2::new(cx, cy), outer_r, inner_r, points, 0.0);
            let id = vector_edit::unique_id(doc, "star");
            doc.paths.push(VectorPath {
                id,
                d: outline.to_svg_d(),
                fill: args["fill"].as_str().unwrap_or(active_fill).to_owned(),
                stroke: args["stroke"].as_str().unwrap_or("none").to_owned(),
                stroke_width: (args["stroke_width"].as_f64().unwrap_or(1.5) as f32).max(0.0),
                name: args["name"].as_str().unwrap_or("").to_owned(),
                opacity: (args["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0),
                ..VectorPath::default()
            });
            *last_item = Some(VectorItem::Path(doc.paths.len() - 1));
        }
        "add-path" => {
            let d = args["d"].as_str().ok_or("missing `d`")?.to_owned();
            if d.trim().is_empty() || vector_edit::parse_path(&d).is_err() {
                return Err("invalid SVG path data".into());
            }
            let fill = args["fill"].as_str().unwrap_or(active_fill).to_owned();
            let stroke = args["stroke"].as_str().unwrap_or("none").to_owned();
            let stroke_width = (args["stroke_width"].as_f64().unwrap_or(1.5) as f32).max(0.0);
            let opacity = (args["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0);
            let fill_rule = match args["fill_rule"].as_str() {
                Some(r) => parse_fill_rule(r)?,
                None => FillRule::NonZero,
            };
            let name = args["name"].as_str().unwrap_or("").to_owned();
            let id = args["id"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && vector_edit::find_item(doc, s).is_none())
                .map(str::to_owned)
                .unwrap_or_else(|| vector_edit::unique_id(doc, "path"));
            doc.paths.push(VectorPath {
                id,
                d,
                fill,
                stroke,
                stroke_width,
                name,
                opacity,
                visible: args["visible"].as_bool().unwrap_or(true),
                locked: args["locked"].as_bool().unwrap_or(false),
                fill_rule,
            });
            *last_item = Some(VectorItem::Path(doc.paths.len() - 1));
        }
        "update-path" => {
            let parsed: UpdatePathArgs = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            *last_item = Some(apply_update_path(doc, &parsed)?);
        }
        "add-text" => {
            let text = args["text"].as_str().ok_or("missing `text`")?.to_owned();
            let x = args["x"].as_f64().unwrap_or(16.0) as f32;
            let y = args["y"].as_f64().unwrap_or(32.0) as f32;
            let font_size = (args["font_size"].as_f64().unwrap_or(24.0) as f32).max(1.0);
            let fill = args["fill"].as_str().unwrap_or(active_fill).to_owned();
            let font_family = args["font_family"].as_str().unwrap_or("").to_owned();
            let anchor = match args["anchor"].as_str() {
                Some(a) => parse_text_anchor(a)?,
                None => TextAnchor::Start,
            };
            let id = vector_edit::unique_id(doc, "text");
            doc.texts.push(VectorText {
                id,
                text,
                x,
                y,
                font_size,
                fill,
                font_family,
                anchor,
                name: args["name"].as_str().unwrap_or("").to_owned(),
                opacity: (args["opacity"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0),
                visible: args["visible"].as_bool().unwrap_or(true),
                locked: args["locked"].as_bool().unwrap_or(false),
            });
            *last_item = Some(VectorItem::Text(doc.texts.len() - 1));
        }
        "update-text" => {
            let parsed: UpdateTextArgs = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            *last_item = Some(apply_update_text(doc, &parsed)?);
        }
        "update-image" => {
            let parsed: UpdateImageArgs = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            *last_item = Some(apply_update_image(doc, &parsed)?);
        }
        "add-gradient" => {
            let parsed: AddGradientArgs = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            apply_add_gradient(doc, &parsed)?;
        }
        "remove-gradient" => {
            let id = args["id"].as_str().ok_or("missing `id`")?;
            if !vector_edit::remove_gradient(doc, id) {
                return Err(format!("gradient `{id}` not found"));
            }
        }
        "remove-path" => {
            let idx = resolve_path_index(
                doc,
                args["index"].as_u64().map(|v| v as usize),
                args["id"].as_str(),
            )?;
            doc.paths.remove(idx);
            *last_item = None;
        }
        "remove-layer" => {
            let item = resolve_item(
                doc,
                args["kind"].as_str(),
                args["index"].as_u64().map(|v| v as usize),
                args["id"].as_str(),
            )?;
            vector_edit::delete(doc, item).ok_or_else(|| "layer not found".to_string())?;
            *last_item = None;
        }
        "reorder-layer" => {
            let item = resolve_item(
                doc,
                args["kind"].as_str(),
                args["index"].as_u64().map(|v| v as usize),
                args["id"].as_str(),
            )?;
            let to = args["to"].as_str().ok_or("missing `to`")?;
            let mv = parse_z_move(to)?;
            *last_item = vector_edit::reorder(doc, item, mv);
        }
        "transform-layer" => {
            let parsed: TransformLayerArgs = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            *last_item = Some(apply_transform_layer(doc, &parsed)?);
        }
        "duplicate-layer" => {
            let item = resolve_item(
                doc,
                args["kind"].as_str(),
                args["index"].as_u64().map(|v| v as usize),
                args["id"].as_str(),
            )?;
            let dx = args["dx"].as_f64().unwrap_or(0.0) as f32;
            let dy = args["dy"].as_f64().unwrap_or(0.0) as f32;
            *last_item = vector_edit::duplicate(doc, item, Vec2::new(dx, dy));
        }
        "align-layers" => {
            let mode = parse_align_mode(args["mode"].as_str().ok_or("missing `mode`")?)?;
            let items: Vec<VectorItem> = match args["ids"].as_array() {
                Some(arr) => arr
                    .iter()
                    .filter_map(|v| v.as_str().and_then(|id| vector_edit::find_item(doc, id)))
                    .collect(),
                None => vector_edit::all_items(doc),
            };
            if items.len() >= 2 {
                vector_edit::align(doc, &items, mode);
            } else if items.len() == 1 {
                let rect = vector_edit::artboard_rect(doc);
                vector_edit::align_to_rect(doc, &items, mode, rect);
            }
        }
        other => return Err(format!("unsupported batch op `{other}`")),
    }
    Ok(())
}

/// Validates and executes all `ops` atomically against a clone of `doc`.
/// If any step fails, returns `Err` naming the failing step index and leaves `doc` untouched.
pub fn run_atomic_batch(
    doc: &VectorDoc,
    active_fill: &str,
    ops: &[Value],
) -> Result<(VectorDoc, Option<VectorItem>), String> {
    if ops.is_empty() {
        return Err("batch `ops` must not be empty".into());
    }
    if ops.len() > 256 {
        return Err("batch exceeds maximum of 256 ops".into());
    }
    let mut candidate = doc.clone();
    let mut last_item = None;
    for (idx, step) in ops.iter().enumerate() {
        apply_batch_step(&mut candidate, active_fill, step, &mut last_item)
            .map_err(|e| format!("batch step #{idx} failed: {e}"))?;
    }
    Ok((candidate, last_item))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_batch_rolls_back_on_error_and_renders_preview_with_gradients() {
        let doc = VectorDoc::default();
        let bad_ops = vec![
            json!({ "op": "set-artboard", "width": 128.0, "height": 128.0 }),
            json!({ "op": "add-path", "d": "NOT A PATH", "fill": "#ff0000" }),
        ];
        let err = run_atomic_batch(&doc, "#22d3ee", &bad_ops).unwrap_err();
        assert!(err.contains("step #1"), "{err}");

        let good_ops = vec![
            json!({ "op": "set-artboard", "width": 128.0, "height": 128.0 }),
            json!({
                "op": "add-gradient",
                "id": "sky",
                "kind": "linear",
                "x1": 0.0, "y1": 0.0, "x2": 1.0, "y2": 1.0,
                "stops": [
                    { "offset": 0.0, "color": "#0ea5e9" },
                    { "offset": 1.0, "color": "#6366f1" }
                ]
            }),
            json!({
                "op": "add-rect",
                "x": 16.0, "y": 16.0, "w": 96.0, "h": 96.0, "rx": 16.0,
                "fill": "url(#sky)",
                "name": "Badge"
            }),
            json!({
                "op": "update-path",
                "index": 0,
                "stroke": "#ffffff",
                "stroke_width": 4.0,
                "fill_rule": "evenodd"
            }),
        ];
        let (next, last) = run_atomic_batch(&doc, "#22d3ee", &good_ops).unwrap();
        assert_eq!(last, Some(VectorItem::Path(0)));
        assert_eq!(next.paths[0].fill, "url(#sky)");
        assert_eq!(next.paths[0].stroke_width, 4.0);
        assert_eq!(next.paths[0].fill_rule, FillRule::EvenOdd);

        let summary = doc_summary(&next, &[VectorItem::Path(0)]);
        assert_eq!(summary["counts"]["gradients"], 1);
        assert_eq!(summary["paths"][0]["name"], "Badge");

        let preview = render_preview_value(
            &next,
            &PreviewArgs {
                max_size: Some(128),
                grid: Some(true),
                labels: Some(true),
                region: Some(CropRegion { x: 16.0, y: 16.0, width: 96.0, height: 96.0 }),
                ..PreviewArgs::default()
            },
        )
        .unwrap();
        assert_eq!(preview["_mcp_image"]["mimeType"], "image/png");
    }
}

#[cfg(test)]
#[path = "../creative_tests/preview.rs"]
mod preview_tests;

#[test]
fn preview_history_and_project_round_trip() {
    let empty = VectorDoc::default();
    let populated = preview_tests::check_batch(&empty, serde_json::json!({"op":"add-rect","x":16.0,"y":16.0,"w":64.0,"h":64.0}), |steps| {
        run_atomic_batch(&empty, "#22d3ee", steps).map(|(doc, _)| doc)
    });
    preview_tests::check_document(empty, populated, creative::AssetKind::Vector, |doc, region| {
        render_preview_value(doc, &PreviewArgs { max_size: Some(128), region, ..Default::default() })
    });
}
