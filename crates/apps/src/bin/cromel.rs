//! Cromel Surface: photo, painting, PBR materials and color grading.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use apps::creative::{
    Header, accent_color, denorm01, norm01, recovery::{Draft, DraftApp}, property_row,
    workspace_shell_full, DocApp, DocFiles, DocSession, Format,
};
use creative::{
    Accent, Actor, AppId, BrushStroke, ColorGrade, History, Point2, Rgb, StudioProject,
    SurfaceDoc, SurfaceLayer, ThemeMode, apply_grade, compile_surface, contrast_ratio,
    export_cube_lut,
};
use kit::tokens::typography;
use suite::prelude::*;

acts! {
    OpenProject { path: String },
    GetDoc,
    RenderPreview {
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        max_size: Option<u32>,
        #[serde(default)]
        region: Option<apps::mcp_image::CropRegion>,
        #[serde(default)]
        grid: Option<bool>,
    },
    SetCanvasSize { width: u32, height: u32 },
    AddLayer {
        #[serde(default)]
        name: Option<String>,
    },
    UpdateLayer {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        opacity: Option<f32>,
    },
    RemoveLayer {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
    },
    PaintStroke {
        #[serde(default)]
        layer_index: Option<usize>,
        color: String,
        radius: f32,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        eraser: Option<bool>,
        points: Vec<Point2>,
    },
    DrawShape {
        #[serde(default)]
        layer_index: Option<usize>,
        shape: String,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: String,
        #[serde(default)]
        stroke_width: Option<f32>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        filled: Option<bool>,
    },
    ImportImage { path: String },
    SaveFile {
        path: String,
        #[serde(default)]
        format: Option<String>,
    },
    Batch {
        ops: Vec<serde_json::Value>,
        #[serde(default)]
        preview: Option<bool>,
    },
    SetChannel { channel: String, asset_rel: String },
    SetGrade { exposure: f32, contrast: f32, saturation: f32, temperature: f32 },
    ResetGrade,
    ExportLut { size: usize },
    Export,
    Undo,
    Redo,
}

#[path = "cromel/ops.rs"]
mod ops;
#[path = "cromel/paint.rs"]
mod paint;
#[path = "cromel/raster.rs"]
mod raster;
use gpui::{
    AppContext as _, Bounds, CursorStyle, DispatchPhase, InteractiveElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, StyledImage as _, canvas,
    point,
};
use std::{cell::Cell, rc::Rc};

struct CromelApp {
    preview: Option<std::sync::Arc<gpui::RenderImage>>,
    sphere: Option<std::sync::Arc<gpui::RenderImage>>,
    preview_stamp: Option<u64>,
    recovery: Draft,
    project: Option<StudioProject>,
    files: DocFiles<SurfaceDoc>,
    picker: Option<(String, apps::creative::browser::AssetPicker)>,
    active_layer: Option<usize>,
    eraser: bool,
    brush_radius: f32,
    brush_opacity: f32,
    brush_color: String,
    in_flight: Option<BrushStroke>,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<Note> for CromelApp {}

impl CromelApp {
    fn canvas_point(&self, pos: gpui::Point<Pixels>) -> Option<Point2> {
        let bounds = self.canvas_bounds.get();
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        if bw <= 0.0 || bh <= 0.0 {
            return None;
        }
        let (dw, dh) = paint::canvas_dims(self.files.committed());
        let x = ((f32::from(pos.x - bounds.origin.x) / bw) * dw as f32).clamp(0.0, dw as f32);
        let y = ((f32::from(pos.y - bounds.origin.y) / bh) * dh as f32).clamp(0.0, dh as f32);
        Some(Point2 { x, y })
    }

    fn stroke_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(pt) = self.canvas_point(event.position) {
            self.in_flight = Some(BrushStroke {
                color: self.brush_color.clone(),
                radius: self.brush_radius,
                opacity: self.brush_opacity,
                eraser: self.eraser,
                points: vec![pt],
            });
            cx.notify();
        }
    }

    fn stroke_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.in_flight.is_none() {
            return;
        }
        let Some(pt) = self.canvas_point(event.position) else { return };
        if let Some(stroke) = &mut self.in_flight {
            let far = stroke
                .points
                .last()
                .map_or(true, |last| (pt.x - last.x).hypot(pt.y - last.y) >= 1.0);
            if far {
                stroke.points.push(pt);
                cx.notify();
            }
        }
    }

    fn stroke_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stroke) = self.in_flight.take() else { return };
        if stroke.points.is_empty() {
            return;
        }
        let mut next = self.files.committed().clone();
        if next.layers.is_empty() {
            next.layers.push(SurfaceLayer {
                id: "layer-1".into(),
                name: "Camada 1".into(),
                visible: true,
                opacity: 1.0,
                strokes: Vec::new(),
            });
            self.active_layer = Some(0);
        }
        let idx = self.active_layer.unwrap_or(0).min(next.layers.len() - 1);
        self.active_layer = Some(idx);
        next.layers[idx].strokes.push(stroke);
        self.files.history_mut().push("paint-stroke", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn next_layer_name(layers: &[SurfaceLayer]) -> (String, String) {
        let n = layers.len() + 1;
        let id = (n..).map(|i| format!("layer-{i}")).find(|cand| layers.iter().all(|l| &l.id != cand)).unwrap();
        (id, format!("Camada {n}"))
    }
}

fn decode_material(bytes: &[u8]) -> anyhow::Result<SurfaceDoc> {
    let val: serde_json::Value = serde_json::from_slice(bytes)?;
    anyhow::ensure!(val["schema"] == "gravora.material.v1", "{}", t!("Formato inválido."));
    let name = val["name"].as_str().unwrap_or_default().to_owned();
    let channels = serde_json::from_value(val["channels"].clone())?;
    let grade: ColorGrade = serde_json::from_value(val["grade"].clone())?;
    let doc = SurfaceDoc { raster: None, name, channels, grade, ..Default::default() };
    validate_surface(&doc)?;
    Ok(doc)
}

fn validate_surface(doc: &SurfaceDoc) -> anyhow::Result<()> {
    let g = &doc.grade;
    anyhow::ensure!(
        g.exposure.is_finite() && g.contrast.is_finite() && g.saturation.is_finite() && g.temperature.is_finite(),
        "{}", t!("Formato inválido.")
    );
    Ok(())
}

impl DocApp for CromelApp {
    type Doc = SurfaceDoc;
    const APP: AppId = AppId::Cromel;

    const FORMATS: &'static [Format<Self::Doc>] = &[
        Format::json(m!("Documento"), "surface.json"),
        Format::export(m!("Exportar LUT"), "cube", |doc| Ok(export_cube_lut(&doc.name, 17, &doc.grade).into_bytes())),
        Format::new(m!("Material"), "material.json", |doc| Ok(serde_json::to_vec_pretty(&compile_surface(doc))?), decode_material),
        Format::new("PNG", "png", |d| raster::encode(d, image::ImageFormat::Png), raster::decode),
        Format::new("JPEG", "jpg", |d| raster::encode(d, image::ImageFormat::Jpeg), raster::decode),
        Format::import("JPEG", "jpeg", raster::decode),
        Format::new("WebP", "webp", |d| raster::encode(d, image::ImageFormat::WebP), raster::decode),
        Format::new("BMP", "bmp", |d| raster::encode(d, image::ImageFormat::Bmp), raster::decode),
        Format::import("PSD", "psd", raster::decode_psd),
    ];

    fn validate(doc: &Self::Doc) -> anyhow::Result<()> { validate_surface(doc) }
    fn dependencies(doc: &Self::Doc) -> Vec<String> {
        let c = &doc.channels;
        let mut out: Vec<String> = [&c.albedo, &c.normal, &c.roughness, &c.metallic, &c.ao]
            .into_iter().flatten().filter(|s| !s.is_empty()).cloned().collect();
        out.sort();
        out.dedup();
        out
    }
    fn doc_open_history(&mut self, cx: &mut Context<Self>) { self.open_history_view(cx); }
    fn doc_recover_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.recover_latest_draft(window, cx); }
    fn doc_flush_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.checkpoint_now(window, cx); }
    fn reference(doc: &mut Self::Doc, id: &str, path: &std::path::Path) -> anyhow::Result<()> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let bytes = std::fs::read(path)?;
        if name.contains("_normal") || name.contains("_nrm") {
            doc.channels.normal = Some(id.to_owned());
        } else if name.contains("_roughness") || name.contains("_rgh") {
            doc.channels.roughness = Some(id.to_owned());
        } else if name.contains("_metallic") || name.contains("_met") {
            doc.channels.metallic = Some(id.to_owned());
        } else if name.contains("_ao") {
            doc.channels.ao = Some(id.to_owned());
        } else {
            doc.channels.albedo = Some(id.to_owned());
        }
        if doc.raster.is_none() && let Ok(imported) = raster::decode(&bytes) {
            doc.raster = imported.raster;
        }
        Ok(())
    }

    fn doc_files(&mut self) -> &mut DocFiles<Self::Doc> { &mut self.files }
    fn blank(&mut self) -> Self::Doc { Self::Doc::default() }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_view();
        self.checkpoint(window, cx);
    }
}

impl DraftApp for CromelApp {
    fn draft(&mut self) -> (&mut Draft, &mut History<Self::Doc>) {
        (&mut self.recovery, self.files.history_mut())
    }

    fn restored(&mut self, project: Option<StudioProject>, doc: Option<Self::Doc>) {
        self.project = project;
        self.files.replace(doc.unwrap_or_default(), None);
    }
}

impl Part for CromelApp {
    type Act = Act;
    const INFO: Info = Info::app("cromel", "Cromel Surface", IconName::Palette, Group::Apps, 1180., 760.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("get-doc", "Returns canvas dimensions, paint layers, PBR channels and color grade").private(),
            Command::read("render-preview", "Renders the composited canvas or PBR sphere as an in-memory PNG image").with(r#"{"mode":"canvas","max_size":768,"grid":false}"#).private(),
            Command::change("set-canvas-size", "Sets canvas dimensions in pixels (16..=4096)").with(r#"{"width":512,"height":512}"#),
            Command::change("add-layer", "Adds a new paint layer").with(r#"{"name":"Highlights"}"#),
            Command::change("update-layer", "Updates a paint layer's name, visibility or opacity").with(r#"{"index":0,"visible":true,"opacity":0.8}"#),
            Command::change("remove-layer", "Removes a paint layer by index or id (undoable)").with(r#"{"index":0}"#),
            Command::change("paint-stroke", "Paints a brush or eraser stroke onto a layer").with(r##"{"color":"#22d3ee","radius":10.0,"opacity":1.0,"points":[{"x":32.0,"y":32.0},{"x":128.0,"y":64.0}]}"##),
            Command::change("draw-shape", "Draws a filled or outlined rect, ellipse or line onto a paint layer").with(r##"{"shape":"rect","x":24.0,"y":24.0,"width":120.0,"height":80.0,"color":"#22d3ee","filled":true}"##),
            Command::reaches("import-image", "Loads a raster image file (PNG/JPEG/WebP/BMP) as the base canvas", m!("Carrega uma imagem do disco.")).with(r#"{"path":"C:/images/texture.png"}"#),
            Command::reaches("save-file", "Saves the composited canvas or document to disk", m!("Salva o arquivo no disco.")).with(r#"{"path":"C:/exports/surface.png","format":"png"}"#).private(),
            Command::change("batch", "Atomically applies multiple paint/layer/grade ops in one undo step").with(r##"{"ops":[{"op":"add-layer","name":"Base"},{"op":"draw-shape","shape":"rect","x":0.0,"y":0.0,"width":256.0,"height":256.0,"color":"#1e293b","filled":true}],"preview":true}"##).private(),
            Command::change("set-channel", "Binds a PBR texture channel").with(r#"{"channel":"albedo","asset_rel":"raw/surfaces/brick.png"}"#),
            Command::change("set-grade", "Updates color grading parameters").with(r#"{"exposure":0.0,"contrast":1.1,"saturation":1.0,"temperature":0.0}"#),
            Command::change("reset-grade", "Resets color grading to neutral defaults"),
            Command::read("export-lut", "Exports a 3D .cube LUT string").with(r#"{"size":17}"#).private(),
            Command::read("export", "Exports current material JSON for Gravora Engine").private(),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            preview: None,
            sphere: None,
            preview_stamp: None,
            recovery: Draft::default(),
            project: None,
            files: DocFiles::of(DocSession::with_depth(SurfaceDoc::default(), 63)),
            picker: None,
            active_layer: None,
            eraser: false,
            brush_radius: 12.0,
            brush_opacity: 1.0,
            brush_color: Accent::Primary.tokens(ThemeMode::Dark).solid.to_owned(),
            in_flight: None,
            canvas_bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }

    fn begin(&mut self, args: Vec<std::ffi::OsString>, _: &mut Window, cx: &mut Context<Self>) {
        self.start_draft(args, cx);
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.leave_draft(window, cx)
    }

    fn title(&self, _: &gpui::App) -> SharedString { self.files.title(Self::INFO.title()) }

    fn background_read(&self, act: Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        let Act::RenderPreview { mode, max_size, region, grid } = act else { return None };
        if !self.recovery.ready() { return None; }
        let doc = self.files.committed().clone();
        let args = ops::PreviewArgs { mode, max_size, region, grid };
        Some(Box::new(move || ops::render_preview_value(&doc, &args).map_err(Refusal::Failed)))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !self.recovery.ready() && !matches!(&act, Act::OpenProject { .. }) { return Err(Refusal::Failed(t!("Abrindo").into())); }
        match act {
            Act::OpenProject { path } => return self.restore(Some(path.into()), cx),
            Act::GetDoc => return Ok(ops::doc_summary(self.files.committed(), self.active_layer)),
            Act::RenderPreview { .. } => return Err(Refusal::Failed("preview requires a background request".into())),
            Act::SetCanvasSize { width, height } => {
                let mut next = self.files.committed().clone();
                next.canvas_size = [width.clamp(16, 4096), height.clamp(16, 4096)];
                self.files.history_mut().push("set-canvas-size", Actor::Human, next);
            }
            Act::AddLayer { name } => {
                let mut next = self.files.committed().clone();
                let (id, def_name) = ops::next_layer_id(&next.layers);
                next.layers.push(SurfaceLayer {
                    id: id.clone(),
                    name: name.unwrap_or(def_name),
                    visible: true,
                    opacity: 1.0,
                    strokes: Vec::new(),
                });
                let idx = next.layers.len() - 1;
                self.active_layer = Some(idx);
                self.files.history_mut().push("add-layer", Actor::Human, next);
                self.checkpoint(window, cx);
                return Ok(serde_json::json!({ "index": idx, "id": id }));
            }
            Act::UpdateLayer { index, id, name, visible, opacity } => {
                let mut next = self.files.committed().clone();
                let li = ops::resolve_layer(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                let l = &mut next.layers[li];
                if let Some(n) = name { l.name = n; }
                if let Some(v) = visible { l.visible = v; }
                if let Some(o) = opacity { l.opacity = o.clamp(0.0, 1.0); }
                self.active_layer = Some(li);
                self.files.history_mut().push("update-layer", Actor::Human, next);
            }
            Act::RemoveLayer { index, id } => {
                let mut next = self.files.committed().clone();
                let li = ops::resolve_layer(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                next.layers.remove(li);
                self.active_layer = (!next.layers.is_empty()).then(|| li.min(next.layers.len() - 1));
                self.files.history_mut().push("remove-layer", Actor::Human, next);
            }
            Act::PaintStroke { layer_index, color, radius, opacity, eraser, points } => {
                if points.is_empty() {
                    return Err(Refusal::Wrong("points must not be empty".into()));
                }
                let mut next = self.files.committed().clone();
                let li = ops::ensure_layer(&mut next, layer_index.or(self.active_layer));
                next.layers[li].strokes.push(BrushStroke {
                    color,
                    radius: radius.clamp(0.5, 512.0),
                    opacity: opacity.unwrap_or(1.0).clamp(0.0, 1.0),
                    eraser: eraser.unwrap_or(false),
                    points,
                });
                self.active_layer = Some(li);
                self.files.history_mut().push("paint-stroke", Actor::Human, next);
            }
            Act::DrawShape { layer_index, shape, x, y, width, height, color, stroke_width, opacity, filled } => {
                let strokes = ops::build_shape_strokes(
                    &shape,
                    x,
                    y,
                    width,
                    height,
                    &color,
                    stroke_width.unwrap_or(4.0),
                    opacity.unwrap_or(1.0),
                    filled.unwrap_or(true),
                )
                .map_err(Refusal::Wrong)?;
                let mut next = self.files.committed().clone();
                let li = ops::ensure_layer(&mut next, layer_index.or(self.active_layer));
                next.layers[li].strokes.extend(strokes);
                self.active_layer = Some(li);
                self.files.history_mut().push("draw-shape", Actor::Human, next);
            }
            Act::ImportImage { path } => {
                let bytes = std::fs::read(&path).map_err(|e| Refusal::Failed(e.to_string()))?;
                let img = raster::read(&bytes).map_err(|e| Refusal::Failed(format!("{e:#}")))?;
                let decoded = raster::decode(&bytes).map_err(|e| Refusal::Failed(format!("{e:#}")))?;
                let mut next = self.files.committed().clone();
                next.raster = decoded.raster;
                next.canvas_size = [img.width().clamp(16, 4096), img.height().clamp(16, 4096)];
                self.files.history_mut().push("import-image", Actor::Human, next);
            }
            Act::SaveFile { path, format } => {
                let fmt = ops::save_surface_file(
                    self.files.committed(),
                    std::path::Path::new(&path),
                    format.as_deref(),
                )
                .map_err(Refusal::Failed)?;
                return Ok(serde_json::json!({ "saved": path, "format": fmt }));
            }
            Act::Batch { ops: steps, preview } => {
                let (next, active) = ops::run_atomic_batch(self.files.committed(), self.active_layer, &steps)
                    .map_err(|e| Refusal::Wrong(format!("batch not applied: {e}")))?;
                let changed = next != *self.files.committed();
                let reply = apps::mcp_image::batch_reply(steps.len(), changed, preview, || {
                    ops::render_preview_value(&next, &ops::PreviewArgs::default())
                }).map_err(Refusal::Failed)?;
                if changed {
                    self.active_layer = active;
                    self.files.history_mut().push("batch", Actor::Human, next);
                    self.checkpoint(window, cx);
                }
                return Ok(reply);
            }
            Act::SetChannel { channel, asset_rel } => {
                let mut next = self.files.committed().clone();
                let val = if asset_rel.trim().is_empty() { None } else { Some(asset_rel) };
                match channel.to_ascii_lowercase().as_str() {
                    "albedo" => next.channels.albedo = val,
                    "normal" => next.channels.normal = val,
                    "roughness" => next.channels.roughness = val,
                    "metallic" => next.channels.metallic = val,
                    "ao" => next.channels.ao = val,
                    _ => return Err(Refusal::Wrong("unknown PBR channel".into())),
                }
                self.files.history_mut().push("set-channel", Actor::Human, next);
            }
            Act::SetGrade { exposure, contrast, saturation, temperature } => {
                let mut next = self.files.committed().clone();
                next.grade.exposure = exposure.clamp(-2.0, 2.0);
                next.grade.contrast = contrast.clamp(0.5, 2.0);
                next.grade.saturation = saturation.clamp(0.0, 2.0);
                next.grade.temperature = temperature.clamp(-1.0, 1.0);
                self.files.history_mut().push("set-grade", Actor::Human, next);
            }
            Act::ResetGrade => {
                let mut next = self.files.committed().clone();
                next.grade = ColorGrade::default();
                self.files.history_mut().push("reset-grade", Actor::Human, next);
            }
            Act::ExportLut { size } => {
                let lut = export_cube_lut(&self.files.committed().name, size, &self.files.committed().grade);
                return Ok(serde_json::json!({ "cube": lut }));
            }
            Act::Export => {
                return Ok(compile_surface(self.files.committed()));
            }
            Act::Undo => { let _ = self.files.undo(); }
            Act::Redo => { let _ = self.files.redo(); }
        }
        self.checkpoint(window, cx);
        done()
    }
}

impl Render for CromelApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = self.recovery.opening(cx) { return state; }
        let header = Header::new(AppId::Cromel)
            .files(&self.files)
            .project(self.project.as_ref().map(|p| p.manifest.name.clone()))
            .pending(self.project.as_ref().map_or(0, StudioProject::dirty_count))
            .history(self.files.can_undo(), self.files.can_redo())
            .on_undo(press(cx, Act::Undo))
            .on_redo(press(cx, Act::Redo))
            .render(cx);
        let header = self.version_header(header, cx);
        let doc = self.files.committed().clone();
        let stamp = self.files.stamp();
        if self.preview_stamp != Some(stamp) {
            self.preview_stamp = Some(stamp);
            let source = doc.clone();
            let has_img = paint::has_content(&source);
            let task = cx.background_spawn(async move {
                let comp = if has_img {
                    Some(paint::composite(&source, true).map(apps::picture::to_screen))
                } else {
                    None
                };
                let sphere = apps::picture::to_screen(paint::render_pbr_sphere(&source, 160));
                (comp, sphere)
            });
            cx.spawn(async move |this, cx| {
                let (comp, sphere) = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.files.stamp() != stamp { return; }
                    match comp {
                        Some(Ok(img)) => this.preview = Some(img),
                        Some(Err(e)) => {
                            this.preview = None;
                            cx.emit(Note::Refused(Refusal::Failed(format!("{e:#}"))));
                        }
                        None => this.preview = None,
                    }
                    this.sphere = Some(sphere);
                    cx.notify();
                });
            }).detach();
        }
        let g = doc.grade.clone();
        let ch = &doc.channels;
        let active_idx = self.active_layer.filter(|&i| i < doc.layers.len()).or_else(|| (!doc.layers.is_empty()).then_some(0));
        self.active_layer = active_idx;

        let layer_rows = doc.layers.iter().enumerate().rev().map(|(i, layer)| {
            let is_active = active_idx == Some(i);
            let vis = layer.visible;
            let name = layer.name.clone();
            let count = layer.strokes.len();
            let subtitle = format!("{} · {}%", if count == 1 { "1 traço".to_owned() } else { format!("{count} traços") }, (layer.opacity * 100.0).round() as i32);
            h_flex()
                .w_full()
                .items_center()
                .gap(space::XXS)
                .child(
                    IconButton::new(("lyr-vis", i), if vis { IconName::Eye } else { IconName::EyeOff }, if vis { t!("Ocultar camada") } else { t!("Mostrar camada") })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let mut next = this.files.committed().clone();
                            if let Some(l) = next.layers.get_mut(i) {
                                l.visible = !l.visible;
                                this.files.history_mut().push("toggle-layer", Actor::Human, next);
                                this.checkpoint(window, cx);
                                cx.notify();
                            }
                        })),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        ListRow::new(("lyr", i), name)
                            .subtitle(subtitle)
                            .selected(is_active)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_layer = Some(i);
                                cx.notify();
                            })),
                    ),
                )
        }).collect::<Vec<_>>();

        let active_opacity_ctrl = active_idx.and_then(|i| doc.layers.get(i).map(|l| (i, l.opacity))).map(|(i, op)| {
            v_flex()
                .gap(space::XXS)
                .child(property_row("lyr-op-row", t!("Opacidade da camada"), format!("{}%", (op * 100.0).round() as i32), cx))
                .child(Slider::new("sl-lyr-op", t!("Opacidade da camada"), norm01(op, 0.0, 1.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                    let mut next = this.files.committed().clone();
                    if let Some(l) = next.layers.get_mut(i) {
                        l.opacity = denorm01(*v, 0.0, 1.0).clamp(0.0, 1.0);
                        this.files.history_mut().push("layer-opacity", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                }))))
        });

        let layer_count = doc.layers.len();
        let can_up = active_idx.is_some_and(|i| i + 1 < layer_count);
        let can_down = active_idx.is_some_and(|i| i > 0);
        let channel_row = |id: &'static str, label: &'static str, key: &'static str, value: Option<String>, cx: &mut Context<Self>| {
            ListRow::new(id, label)
                .subtitle(value.unwrap_or_else(|| t!("Vazio").to_owned()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(project) = &this.project {
                        this.picker = Some((key.to_owned(), apps::creative::browser::AssetPicker::open(project, Some(creative::AssetKind::Texture), window, cx)));
                        cx.notify();
                    }
                }))
        };
        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(section_label(t!("Camadas"), cx))
            .child(
                h_flex()
                    .gap(space::XXS)
                    .child(IconButton::new("lyr-add", IconName::Plus, t!("Nova camada")).on_click(cx.listener(|this, _, window, cx| {
                        let mut next = this.files.committed().clone();
                        let (id, name) = Self::next_layer_name(&next.layers);
                        next.layers.push(SurfaceLayer { id, name, visible: true, opacity: 1.0, strokes: Vec::new() });
                        this.active_layer = Some(next.layers.len() - 1);
                        this.files.history_mut().push("add-layer", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    })))
                    .child(IconButton::new("lyr-del", IconName::Trash, t!("Remover camada")).disabled(active_idx.is_none()).on_click(cx.listener(|this, _, window, cx| {
                        let Some(i) = this.active_layer else { return };
                        let mut next = this.files.committed().clone();
                        if i < next.layers.len() {
                            next.layers.remove(i);
                            this.active_layer = if next.layers.is_empty() { None } else { Some(i.min(next.layers.len() - 1)) };
                            this.files.history_mut().push("remove-layer", Actor::Human, next);
                            this.checkpoint(window, cx);
                            cx.notify();
                        }
                    })))
                    .child(IconButton::new("lyr-up", IconName::ArrowUp, t!("Mover para cima")).disabled(!can_up).on_click(cx.listener(|this, _, window, cx| {
                        let Some(i) = this.active_layer else { return };
                        let mut next = this.files.committed().clone();
                        if i + 1 < next.layers.len() {
                            next.layers.swap(i, i + 1);
                            this.active_layer = Some(i + 1);
                            this.files.history_mut().push("move-layer-up", Actor::Human, next);
                            this.checkpoint(window, cx);
                            cx.notify();
                        }
                    })))
                    .child(IconButton::new("lyr-down", IconName::ArrowDown, t!("Mover para baixo")).disabled(!can_down).on_click(cx.listener(|this, _, window, cx| {
                        let Some(i) = this.active_layer else { return };
                        let mut next = this.files.committed().clone();
                        if i > 0 && i < next.layers.len() {
                            next.layers.swap(i, i - 1);
                            this.active_layer = Some(i - 1);
                            this.files.history_mut().push("move-layer-down", Actor::Human, next);
                            this.checkpoint(window, cx);
                            cx.notify();
                        }
                    }))),
            )
            .children(layer_rows)
            .children(active_opacity_ctrl)
            .child(div().h(space::XS))
            .child(section_label(t!("Canais PBR"), cx))
            .child(channel_row("alb", "Albedo", "albedo", ch.albedo.clone(), cx))
            .child(channel_row("nrm", "Normal", "normal", ch.normal.clone(), cx))
            .child(channel_row("rgh", "Roughness", "roughness", ch.roughness.clone(), cx))
            .child(channel_row("met", "Metallic", "metallic", ch.metallic.clone(), cx))
            .child(channel_row("ao", "AO", "ao", ch.ao.clone(), cx))
            .into_any_element();

        // Brush color swatches (RDA accents + white/black).
        let mut brush_palette: Vec<(String, String)> = Accent::ALL
            .into_iter()
            .map(|acc| (acc.slug().to_owned(), acc.tokens(ThemeMode::Dark).solid.to_owned()))
            .collect();
        brush_palette.push(("white".into(), "#ffffff".into()));
        brush_palette.push(("black".into(), "#000000".into()));
        let brush_swatches = brush_palette.into_iter().enumerate().map(|(i, (_slug, hex))| {
            let selected = !self.eraser && self.brush_color.eq_ignore_ascii_case(&hex);
            let click_hex = hex.clone();
            div()
                .id(("brush-col", i))
                .size(px(20.))
                .rounded(px(5.))
                .bg(accent_color(&hex))
                .border_1()
                .border_color(if selected { gpui::white() } else { gpui::black().opacity(0.35) })
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    this.brush_color = click_hex.clone();
                    this.eraser = false;
                    cx.notify();
                }))
        });

        // Live graded RDA accent preview swatches.
        let bg_dark = Rgb::from_hex("#0a0a0a").unwrap_or_default();
        let swatches = Accent::ALL.into_iter().map(|acc| {
            let base = Rgb::from_hex(acc.tokens(ThemeMode::Dark).solid).unwrap_or_default();
            let graded = apply_grade(base, &g);
            let ratio = contrast_ratio(graded, bg_dark);
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(space::XXS)
                .child(div().h(px(48.)).w_full().rounded(px(8.)).bg(accent_color(&graded.to_hex())))
                .child(typography::CAPTION.apply(div()).child(acc.slug()))
                .child(typography::CAPTION.apply(div()).child(format!("{:.1}:1", ratio)))
        });

        let (dw, dh) = paint::canvas_dims(&doc);
        let live_stroke = self.in_flight.clone();
        let held = live_stroke.is_some();
        let bounds_cell = self.canvas_bounds.clone();
        let entity = cx.entity();
        let overlay = canvas(
            move |b, _, _| bounds_cell.set(b),
            move |b, (), window, _| {
                if let Some(stroke) = &live_stroke && !stroke.points.is_empty() {
                    let bw = f32::from(b.size.width).max(1.0);
                    let bh = f32::from(b.size.height).max(1.0);
                    let sx = bw / dw.max(1) as f32;
                    let sy = bh / dh.max(1) as f32;
                    let at = |p: &Point2| point(b.origin.x + px(p.x * sx), b.origin.y + px(p.y * sy));
                    let width = (stroke.radius * 2.0 * sx.min(sy)).max(1.0);
                    let col = if stroke.eraser {
                        gpui::white().opacity((stroke.opacity * 0.65).clamp(0.1, 0.9))
                    } else {
                        accent_color(&stroke.color).opacity(stroke.opacity.clamp(0.05, 1.0))
                    };
                    let mut path = PathBuilder::stroke(px(width));
                    path.move_to(at(&stroke.points[0]));
                    if stroke.points.len() == 1 {
                        let p = &stroke.points[0];
                        path.line_to(point(b.origin.x + px((p.x + 0.5) * sx), b.origin.y + px(p.y * sy)));
                    } else {
                        for p in &stroke.points[1..] {
                            path.line_to(at(p));
                        }
                    }
                    if let Ok(built) = path.build() {
                        window.paint_path(built, col);
                    }
                }
                if held {
                    let moves = entity.clone();
                    let ends = entity.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            moves.update(cx, |this, cx| this.stroke_move(e, cx));
                        }
                    });
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                            ends.update(cx, |this, cx| this.stroke_up(window, cx));
                        }
                    });
                }
            },
        )
        .absolute()
        .size_full();

        let paint_surface = div()
            .id("paint-canvas")
            .relative()
            .w_full()
            .h(px(320.))
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(gpui::white().opacity(0.12))
            .bg(gpui::rgb(0x18181b))
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::stroke_down))
            .children(self.preview.clone().map(|img| gpui::img(img).absolute().size_full().object_fit(gpui::ObjectFit::Fill)))
            .child(overlay);

        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(space::XS)
                    .child(
                        Button::new("tool-brush", t!("Pincel"))
                            .icon(IconName::Pencil)
                            .kind(if !self.eraser { ButtonKind::Primary } else { ButtonKind::Secondary })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.eraser = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tool-eraser", t!("Borracha"))
                            .icon(IconName::Eraser)
                            .kind(if self.eraser { ButtonKind::Primary } else { ButtonKind::Secondary })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.eraser = true;
                                cx.notify();
                            })),
                    )
                    .child(div().w(px(108.)).child(Slider::new("sl-brush-size", t!("Tamanho"), norm01(self.brush_radius, 2.0, 64.0)).on_change(kit::adapt(cx.listener(|this, v: &f32, _, cx| {
                        this.brush_radius = denorm01(*v, 2.0, 64.0).clamp(2.0, 64.0);
                        cx.notify();
                    })))))
                    .child(typography::CAPTION.apply(div()).child(format!("{}px", self.brush_radius.round() as i32)))
                    .child(div().w(px(96.)).child(Slider::new("sl-brush-op", t!("Opacidade"), norm01(self.brush_opacity, 0.05, 1.0)).on_change(kit::adapt(cx.listener(|this, v: &f32, _, cx| {
                        this.brush_opacity = denorm01(*v, 0.05, 1.0).clamp(0.05, 1.0);
                        cx.notify();
                    })))))
                    .child(typography::CAPTION.apply(div()).child(format!("{}%", (self.brush_opacity * 100.0).round() as i32)))
                    .child(div().flex_1())
                    .child(Button::new("reset", t!("Resetar cor")).on_click(press(cx, Act::ResetGrade)))
                    .child(Button::new("lut", t!("Exportar LUT")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.doc_export(1, window, cx)))),
            )
            .child(h_flex().items_center().gap(space::XS).children(brush_swatches))
            .child(paint_surface)
            .child(section_label(t!("Prévia de cor"), cx))
            .child(h_flex().w_full().gap(space::SM).children(swatches))
            .into_any_element();

        let (g1, g2, g3, g4) = (g.clone(), g.clone(), g.clone(), g.clone());
        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Esfera PBR"), cx))
            .child(
                div()
                    .w_full()
                    .h(px(160.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .bg(gpui::rgb(0x111114))
                    .children(self.sphere.clone().map(|img| gpui::img(img).size(px(144.)).object_fit(gpui::ObjectFit::Contain))),
            )
            .child(section_label(t!("Cor"), cx))
            .child(property_row("cr-exp", t!("Exposição"), format!("{:+.2} EV", g.exposure), cx))
            .child(Slider::new("sl-exp", t!("Exposição"), norm01(g.exposure, -2.0, 2.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                this.send(Act::SetGrade { exposure: denorm01(*v, -2.0, 2.0), contrast: g1.contrast, saturation: g1.saturation, temperature: g1.temperature }, window, cx);
            }))))
            .child(property_row("cr-ctr", t!("Contraste"), format!("{:.2}", g.contrast), cx))
            .child(Slider::new("sl-ctr", t!("Contraste"), norm01(g.contrast, 0.5, 2.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                this.send(Act::SetGrade { exposure: g2.exposure, contrast: denorm01(*v, 0.5, 2.0), saturation: g2.saturation, temperature: g2.temperature }, window, cx);
            }))))
            .child(property_row("cr-sat", t!("Saturação"), format!("{:.2}", g.saturation), cx))
            .child(Slider::new("sl-sat", t!("Saturação"), norm01(g.saturation, 0.0, 2.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                this.send(Act::SetGrade { exposure: g3.exposure, contrast: g3.contrast, saturation: denorm01(*v, 0.0, 2.0), temperature: g3.temperature }, window, cx);
            }))))
            .child(property_row("cr-tmp", t!("Temperatura"), format!("{:+.2}", g.temperature), cx))
            .child(Slider::new("sl-tmp", t!("Temperatura"), norm01(g.temperature, -1.0, 1.0)).on_change(kit::adapt(cx.listener(move |this, v: &f32, window, cx| {
                this.send(Act::SetGrade { exposure: g4.exposure, contrast: g4.contrast, saturation: g4.saturation, temperature: denorm01(*v, -1.0, 1.0) }, window, cx);
            }))))
            .into_any_element();

        let status = format!("EV {:+.2} · C {:.2} · S {:.2} · T {:+.2}", g.exposure, g.contrast, g.saturation, g.temperature);
        let picker_dialog = self.picker.as_ref().map(|(channel, picker)| {
            let channel = channel.clone();
            apps::creative::browser::picker_dialog(
                picker,
                move |this: &mut Self, _, rel, window, cx| {
                    this.picker = None;
                    this.send(Act::SetChannel { channel: channel.clone(), asset_rel: rel }, window, cx);
                },
                |this: &mut Self, _, cx| {
                    this.picker = None;
                    cx.notify();
                },
                cx,
            )
        });
        let content = div().relative().size_full()
            .child(workspace_shell_full(AppId::Cromel, header, left, canvas, right, status, cx))
            .children(picker_dialog)
            .into_any_element();
        self.document_window(content, Act::Undo, Act::Redo, window, cx)
    }
}

fn main() {
    suite::run::<CromelApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_file_round_trip() {
        let doc = <CromelApp as DocApp>::Doc::default();
        let format = &CromelApp::FORMATS[0];
        let bytes = format.encode.unwrap()(&doc).unwrap();
        assert_eq!(format.decode.unwrap()(&bytes).unwrap(), doc);
        assert!(format.decode.unwrap()(b"{").is_err());
    }

    #[test]
    fn material_json_round_trip() {
        let mut doc = SurfaceDoc::default();
        doc.name = "Brick".into();
        doc.channels.albedo = Some("raw/textures/brick.png".into());
        doc.grade.contrast = 1.25;
        let bytes = serde_json::to_vec(&compile_surface(&doc)).unwrap();
        let decoded = decode_material(&bytes).unwrap();
        assert_eq!(decoded.name, "Brick");
        assert_eq!(decoded.channels.albedo.as_deref(), Some("raw/textures/brick.png"));
        assert!((decoded.grade.contrast - 1.25).abs() < 1e-6);
        assert!(decode_material(br#"{"schema":"other"}"#).is_err());
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<CromelApp>().check)().unwrap();
    }
}
