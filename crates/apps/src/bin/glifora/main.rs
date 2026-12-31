//! Glifora Vector: studio-grade vector illustration, UI/HUD, icons, gradients, reference tracing and typography.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::path::PathBuf;
use std::sync::Arc;

use apps::canvas2d::{self, Align, Canvas2D, HandleState, Key, Label, PointerButton, PointerKind, Stroke};
use apps::creative::{
    DocApp, DocFiles, DocSession, Format, Header, accent_color, property_row,
    recovery::{Draft, DraftApp},
    workspace_shell_full,
};
use creative::vector_edit::{
    self, Affine2, AlignMode, DistributeMode, FillRule, GradientKind, GradientStop, GradientUnits,
    HandleSide, NodeKind, NodePart, NodePath, PathData, TextAnchor, VectorGradient, VectorImage,
    VectorItem, ZMove,
};
use creative::{
    Accent, Actor, AppId, History, Rect2, StudioProject, ThemeMode, Vec2, VectorDoc, VectorPath,
    VectorText, circle_path, rect_path, regular_polygon_path,
};
use gpui::{AppContext as _, InteractiveElement, PathPromptOptions, RenderImage, Subscription};
use kit::{InputEvent, InputState, Segmented, Slider, Switch, text_field, text_input};
use serde_json::{Value, json};
use suite::prelude::*;

mod ops;
mod raster;

fn board(doc: &VectorDoc) -> Rect2 {
    Rect2::from_points(Vec2::ZERO, Vec2::new(doc.width, doc.height))
}

fn paint(css: &str, opacity: f32) -> Option<gpui::Hsla> {
    let c = vector_edit::parse_color(css)?;
    let alpha = (c.a as f32 * opacity.clamp(0., 1.)).round() as u8;
    Some(gpui::rgba(u32::from_be_bytes([c.r, c.g, c.b, alpha])).into())
}

fn needs_raster_canvas(doc: &VectorDoc) -> bool {
    doc.images.iter().any(|im| im.visible)
        || doc.paths.iter().any(|p| {
            p.visible
                && (vector_edit::local_gradient_ref(&p.fill).is_some()
                    || vector_edit::local_gradient_ref(&p.stroke).is_some())
        })
        || doc.texts.iter().any(|t| t.visible && vector_edit::local_gradient_ref(&t.fill).is_some())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ToolMode {
    #[default]
    Select,
    Node,
    Pen,
    Text,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Backdrop {
    #[default]
    White,
    Checker,
    Dark,
}

impl Backdrop {
    fn as_str(self) -> &'static str {
        match self {
            Self::White => "white",
            Self::Checker => "checker",
            Self::Dark => "dark",
        }
    }

    fn fill(self) -> gpui::Hsla {
        match self {
            Self::White => gpui::white(),
            Self::Checker => gpui::rgb(0xe5e7eb).into(),
            Self::Dark => gpui::rgb(0x18181b).into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResizeHandle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}

impl ResizeHandle {
    const ALL: [Self; 8] = [
        Self::Nw,
        Self::N,
        Self::Ne,
        Self::E,
        Self::Se,
        Self::S,
        Self::Sw,
        Self::W,
    ];

    fn point(self, r: Rect2) -> Vec2 {
        let mx = (r.min.x + r.max.x) * 0.5;
        let my = (r.min.y + r.max.y) * 0.5;
        match self {
            Self::Nw => Vec2::new(r.min.x, r.min.y),
            Self::N => Vec2::new(mx, r.min.y),
            Self::Ne => Vec2::new(r.max.x, r.min.y),
            Self::E => Vec2::new(r.max.x, my),
            Self::Se => Vec2::new(r.max.x, r.max.y),
            Self::S => Vec2::new(mx, r.max.y),
            Self::Sw => Vec2::new(r.min.x, r.max.y),
            Self::W => Vec2::new(r.min.x, my),
        }
    }

    fn transform(self, from: Rect2, world: Vec2) -> Option<Affine2> {
        let (mut x0, mut y0, mut x1, mut y1) = (from.min.x, from.min.y, from.max.x, from.max.y);
        match self {
            Self::Nw => {
                x0 = world.x;
                y0 = world.y;
            }
            Self::N => y0 = world.y,
            Self::Ne => {
                x1 = world.x;
                y0 = world.y;
            }
            Self::E => x1 = world.x,
            Self::Se => {
                x1 = world.x;
                y1 = world.y;
            }
            Self::S => y1 = world.y,
            Self::Sw => {
                x0 = world.x;
                y1 = world.y;
            }
            Self::W => x0 = world.x,
        }
        let flip_x = x0 > x1;
        let flip_y = y0 > y1;
        let to = Rect2::from_points(Vec2::new(x0, y0), Vec2::new(x1, y1));
        if to.width() < 0.5 && from.width() >= 0.5 {
            return None;
        }
        if to.height() < 0.5 && from.height() >= 0.5 {
            return None;
        }
        let m = Affine2::rect_to_rect_flipped(from, to, flip_x, flip_y);
        m.is_finite().then_some(m)
    }
}

struct MoveDrag {
    start: Vec2,
    stamp: u64,
    items: Vec<VectorItem>,
    preview: Option<VectorDoc>,
}

struct ResizeDrag {
    handle: ResizeHandle,
    start_bbox: Rect2,
    stamp: u64,
    items: Vec<VectorItem>,
    preview: Option<VectorDoc>,
}

struct NodeDrag {
    path_idx: usize,
    subpath: usize,
    node: usize,
    part: NodePart,
    stamp: u64,
    preview: Option<VectorDoc>,
}

fn default_stroke_width() -> f32 {
    1.5
}

fn default_opacity() -> f32 {
    1.0
}

fn default_font_size() -> f32 {
    24.0
}

fn default_fill() -> String {
    "#22d3ee".into()
}

fn default_stroke() -> String {
    "none".into()
}

acts! {
    OpenProject { path: String },
    GetDoc,
    RenderPreview {
        #[serde(default)]
        max_size: Option<u32>,
        #[serde(default)]
        include_reference: Option<bool>,
        #[serde(default)]
        background: Option<String>,
        #[serde(default)]
        grid: Option<bool>,
        #[serde(default)]
        grid_step: Option<f32>,
        #[serde(default)]
        labels: Option<bool>,
        #[serde(default)]
        region: Option<apps::mcp_image::CropRegion>,
    },
    AddRect { x: f32, y: f32, w: f32, h: f32, rx: f32 },
    AddCircle { cx_pos: f32, cy_pos: f32, r: f32 },
    AddPolygon { cx_pos: f32, cy_pos: f32, r: f32, sides: usize },
    AddStar { cx_pos: f32, cy_pos: f32, outer_r: f32, inner_r: f32, points: usize },
    AddPath {
        d: String,
        #[serde(default = "default_fill")]
        fill: String,
        #[serde(default = "default_stroke")]
        stroke: String,
        #[serde(default = "default_stroke_width")]
        stroke_width: f32,
        #[serde(default = "default_opacity")]
        opacity: f32,
        #[serde(default)]
        fill_rule: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        id: Option<String>,
    },
    UpdatePath {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        d: Option<String>,
        #[serde(default)]
        fill: Option<String>,
        #[serde(default)]
        stroke: Option<String>,
        #[serde(default)]
        stroke_width: Option<f32>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        fill_rule: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
    },
    AddText {
        text: String,
        x: f32,
        y: f32,
        #[serde(default = "default_font_size")]
        font_size: f32,
        #[serde(default = "default_fill")]
        fill: String,
        #[serde(default)]
        font_family: Option<String>,
        #[serde(default)]
        anchor: Option<String>,
        #[serde(default)]
        name: Option<String>,
    },
    UpdateText {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        font_size: Option<f32>,
        #[serde(default)]
        fill: Option<String>,
        #[serde(default)]
        font_family: Option<String>,
        #[serde(default)]
        anchor: Option<String>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
    },
    AddGradient {
        id: String,
        kind: String,
        #[serde(default)]
        units: Option<String>,
        #[serde(default)]
        x1: Option<f32>,
        #[serde(default)]
        y1: Option<f32>,
        #[serde(default)]
        x2: Option<f32>,
        #[serde(default)]
        y2: Option<f32>,
        #[serde(default)]
        cx: Option<f32>,
        #[serde(default)]
        cy: Option<f32>,
        #[serde(default)]
        r: Option<f32>,
        #[serde(default)]
        fx: Option<f32>,
        #[serde(default)]
        fy: Option<f32>,
        stops: Vec<GradientStop>,
    },
    RemoveGradient { id: String },
    PlaceImage {
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        data_b64: Option<String>,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        reference: Option<bool>,
        #[serde(default)]
        name: Option<String>,
    },
    UpdateImage {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        width: Option<f32>,
        #[serde(default)]
        height: Option<f32>,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        visible: Option<bool>,
        #[serde(default)]
        locked: Option<bool>,
        #[serde(default)]
        reference: Option<bool>,
        #[serde(default)]
        name: Option<String>,
    },
    SelectPath { index: usize },
    RemovePath { index: usize },
    RemoveLayer {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
    },
    ReorderLayer {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        to: String,
    },
    TransformLayer {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        dx: Option<f32>,
        #[serde(default)]
        dy: Option<f32>,
        #[serde(default)]
        scale_x: Option<f32>,
        #[serde(default)]
        scale_y: Option<f32>,
        #[serde(default)]
        rotate_deg: Option<f32>,
        #[serde(default)]
        flip_h: Option<bool>,
        #[serde(default)]
        flip_v: Option<bool>,
        #[serde(default)]
        fit_rect: Option<apps::mcp_image::CropRegion>,
    },
    DuplicateLayer {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        dx: Option<f32>,
        #[serde(default)]
        dy: Option<f32>,
    },
    AlignLayers {
        mode: String,
        #[serde(default)]
        ids: Option<Vec<String>>,
    },
    SetArtboard { width: f32, height: f32 },
    ImportSvg { svg: String },
    Clear {
        #[serde(default)]
        include_images: Option<bool>,
    },
    Batch {
        ops: Vec<Value>,
        #[serde(default)]
        preview: Option<bool>,
        #[serde(default)]
        preview_opts: Option<ops::PreviewArgs>,
    },
    ExportSvg {
        #[serde(default)]
        include_reference: Option<bool>,
    },
    SaveFile {
        path: String,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        include_reference: Option<bool>,
        #[serde(default)]
        background: Option<String>,
    },
    Undo,
    Redo,
}

const NEUTRAL_SWATCHES: [&str; 6] = ["#000000", "#374151", "#6b7280", "#d1d5db", "#ffffff", "none"];

struct GliforaApp {
    canvas: Canvas2D,
    tool: ToolMode,
    backdrop: Backdrop,
    move_drag: Option<MoveDrag>,
    resize_drag: Option<ResizeDrag>,
    node_drag: Option<NodeDrag>,
    selected_node: Option<(usize, usize)>,
    pen_points: Vec<Vec2>,
    pen_hover: Option<Vec2>,
    recovery: Draft,
    project: Option<StudioProject>,
    files: DocFiles<VectorDoc>,
    selected: Option<usize>,
    selection: Vec<VectorItem>,
    active_fill: String,
    active_stroke: String,
    raster_cache: Option<Arc<RenderImage>>,
    raster_key: Option<(u64, Backdrop)>,
    text_input: Entity<InputState>,
    name_input: Entity<InputState>,
    fill_input: Entity<InputState>,
    stroke_input: Entity<InputState>,
    syncing_inputs: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Note> for GliforaApp {}

impl GliforaApp {
    fn displayed_doc(&self) -> &VectorDoc {
        let stamp = self.files.history().stamp();
        if let Some(d) = self.resize_drag.as_ref().filter(|d| d.stamp == stamp)
            && let Some(doc) = d.preview.as_ref()
        {
            return doc;
        }
        if let Some(d) = self.move_drag.as_ref().filter(|d| d.stamp == stamp)
            && let Some(doc) = d.preview.as_ref()
        {
            return doc;
        }
        if let Some(d) = self.node_drag.as_ref().filter(|d| d.stamp == stamp)
            && let Some(doc) = d.preview.as_ref()
        {
            return doc;
        }
        self.files.committed()
    }

    fn is_dragging(&self) -> bool {
        self.move_drag.is_some() || self.resize_drag.is_some() || self.node_drag.is_some()
    }

    fn primary_selection(&self) -> Option<VectorItem> {
        self.selection.last().copied().or(self.selected.map(VectorItem::Path))
    }

    fn set_single_selection(&mut self, item: Option<VectorItem>) {
        self.selection = item.into_iter().collect();
        self.selected = match item {
            Some(VectorItem::Path(i)) => Some(i),
            _ => None,
        };
        self.selected_node = None;
    }

    fn sync_selected_from_list(&mut self) {
        self.selected = self.selection.iter().rev().find_map(|item| match *item {
            VectorItem::Path(i) => Some(i),
            VectorItem::Text(_) | VectorItem::Image(_) => None,
        });
    }

    fn sync_inspector_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.files.committed();
        let (text_val, name_val, fill_val, stroke_val) = match self.primary_selection() {
            Some(VectorItem::Path(i)) => doc.paths.get(i).map_or_else(
                || (String::new(), String::new(), self.active_fill.clone(), self.active_stroke.clone()),
                |p| (String::new(), p.name.clone(), p.fill.clone(), p.stroke.clone()),
            ),
            Some(VectorItem::Text(i)) => doc.texts.get(i).map_or_else(
                || (String::new(), String::new(), self.active_fill.clone(), self.active_stroke.clone()),
                |t| (t.text.clone(), t.name.clone(), t.fill.clone(), "none".into()),
            ),
            Some(VectorItem::Image(i)) => doc.images.get(i).map_or_else(
                || (String::new(), String::new(), self.active_fill.clone(), self.active_stroke.clone()),
                |im| (String::new(), im.name.clone(), self.active_fill.clone(), self.active_stroke.clone()),
            ),
            None => (String::new(), String::new(), self.active_fill.clone(), self.active_stroke.clone()),
        };
        self.syncing_inputs = true;
        self.text_input.update(cx, |s, cx| s.set_value(text_val, window, cx));
        self.name_input.update(cx, |s, cx| s.set_value(name_val, window, cx));
        self.fill_input.update(cx, |s, cx| s.set_value(fill_val, window, cx));
        self.stroke_input.update(cx, |s, cx| s.set_value(stroke_val, window, cx));
        self.syncing_inputs = false;
    }

    fn clear_interactions(&mut self) {
        self.move_drag = None;
        self.resize_drag = None;
        self.node_drag = None;
        self.pen_points.clear();
        self.pen_hover = None;
    }

    fn ensure_raster_cache(&mut self, cx: &mut Context<Self>) {
        let doc = self.files.committed();
        if !needs_raster_canvas(doc) {
            self.raster_cache = None;
            self.raster_key = None;
            return;
        }
        let key = (self.files.history().stamp(), self.backdrop);
        if self.raster_key == Some(key) {
            return;
        }
        self.raster_key = Some(key);
        let source = doc.clone();
        let bg = self.backdrop.as_str().to_owned();
        let task = cx.background_spawn(async move {
            raster::render_rgba(&source, true, Some(1024), &bg).map(apps::picture::to_screen)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.raster_key != Some(key) {
                    return;
                }
                match res {
                    Ok(img) => this.raster_cache = Some(img),
                    Err(_) => this.raster_cache = None,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn push_shape(&mut self, d: String, prefix: &str, stroke: &str) {
        let mut next = self.files.committed().clone();
        let id = vector_edit::unique_id(&next, prefix);
        next.paths.push(VectorPath {
            id,
            d,
            fill: self.active_fill.clone(),
            stroke: stroke.to_owned(),
            stroke_width: 1.5,
            ..VectorPath::default()
        });
        let idx = next.paths.len() - 1;
        self.set_single_selection(Some(VectorItem::Path(idx)));
        self.files.history_mut().push("add-shape", Actor::Human, next);
    }

    fn apply_fill_value(&mut self, fill: String, window: &mut Window, cx: &mut Context<Self>) {
        self.active_fill = fill.clone();
        if !self.selection.is_empty() {
            let mut next = self.files.committed().clone();
            let mut changed = false;
            for item in &self.selection {
                match *item {
                    VectorItem::Path(i) => {
                        if let Some(p) = next.paths.get_mut(i)
                            && !p.locked
                            && p.fill != fill
                        {
                            p.fill = fill.clone();
                            changed = true;
                        }
                    }
                    VectorItem::Text(i) => {
                        if let Some(t) = next.texts.get_mut(i)
                            && !t.locked
                            && t.fill != fill
                        {
                            t.fill = fill.clone();
                            changed = true;
                        }
                    }
                    VectorItem::Image(_) => {}
                }
            }
            if changed {
                self.files.history_mut().push("set-fill", Actor::Human, next);
                self.checkpoint(window, cx);
            }
        }
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    fn apply_stroke_value(&mut self, stroke: String, window: &mut Window, cx: &mut Context<Self>) {
        self.active_stroke = stroke.clone();
        if let Some(VectorItem::Path(i)) = self.primary_selection() {
            let mut next = self.files.committed().clone();
            if let Some(p) = next.paths.get_mut(i)
                && !p.locked
                && p.stroke != stroke
            {
                p.stroke = stroke.clone();
                if stroke != "none" && p.stroke_width <= 0.0 {
                    p.stroke_width = 1.5;
                }
                self.files.history_mut().push("set-stroke", Actor::Human, next);
                self.checkpoint(window, cx);
            }
        }
        self.sync_inspector_inputs(window, cx);
        cx.notify();
    }

    fn commit_pen_path(&mut self, closed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.pen_points.len() < 2 {
            self.pen_points.clear();
            cx.notify();
            return;
        }
        let mut data = PathData::new();
        data.move_to(self.pen_points[0]);
        for &pt in &self.pen_points[1..] {
            data.line_to(pt);
        }
        if closed {
            data.close();
        }
        let mut next = self.files.committed().clone();
        let item = vector_edit::add_path(&mut next, &data, "pen");
        if let VectorItem::Path(idx) = item
            && let Some(p) = next.paths.get_mut(idx)
        {
            p.fill = if closed { self.active_fill.clone() } else { "none".into() };
            p.stroke = if self.active_stroke == "none" { "#111827".into() } else { self.active_stroke.clone() };
            p.stroke_width = 2.0;
        }
        self.set_single_selection(Some(item));
        self.pen_points.clear();
        self.pen_hover = None;
        self.files.history_mut().push("pen-path", Actor::Human, next);
        self.sync_inspector_inputs(window, cx);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn set_selected_node_kind(&mut self, kind: NodeKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(VectorItem::Path(path_idx)) = self.primary_selection() else { return };
        let Some((sub_idx, node_idx)) = self.selected_node else { return };
        let mut next = self.files.committed().clone();
        let Some(mut outline) = vector_edit::item_path(&next, VectorItem::Path(path_idx)) else { return };
        let changed = outline.edit_nodes(sub_idx, |nodes| nodes.set_kind(node_idx, kind)).unwrap_or(false);
        if changed && vector_edit::set_item_path(&mut next, VectorItem::Path(path_idx), &outline) {
            self.files.history_mut().push("node-kind", Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn delete_selected_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(VectorItem::Path(path_idx)) = self.primary_selection() else { return };
        let Some((sub_idx, node_idx)) = self.selected_node else { return };
        let mut next = self.files.committed().clone();
        let Some(mut outline) = vector_edit::item_path(&next, VectorItem::Path(path_idx)) else { return };
        let changed = outline.edit_nodes(sub_idx, |nodes| nodes.delete_node(node_idx)).unwrap_or(false);
        if changed && vector_edit::set_item_path(&mut next, VectorItem::Path(path_idx), &outline) {
            self.selected_node = None;
            self.files.history_mut().push("delete-node", Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn delete_selected_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let mut next = self.files.committed().clone();
        if vector_edit::delete_many(&mut next, &self.selection) > 0 {
            self.set_single_selection(None);
            self.files.history_mut().push("remove-layer", Actor::Human, next);
            self.sync_inspector_inputs(window, cx);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn nudge_selected(&mut self, delta: Vec2, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let mut next = self.files.committed().clone();
        if vector_edit::move_items(&mut next, &self.selection, delta) > 0 {
            self.files.history_mut().push("nudge", Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn quick_transform_selected(
        &mut self,
        rotate_deg: Option<f32>,
        flip_h: bool,
        flip_v: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selection.is_empty() {
            return;
        }
        let mut next = self.files.committed().clone();
        let Some(bbox) = vector_edit::selection_bbox(&next, &self.selection) else { return };
        let center = Vec2::new((bbox.min.x + bbox.max.x) * 0.5, (bbox.min.y + bbox.max.y) * 0.5);
        let mut m = Affine2::IDENTITY;
        if flip_h || flip_v {
            m = Affine2::scale_about(if flip_h { -1.0 } else { 1.0 }, if flip_v { -1.0 } else { 1.0 }, center).multiply(&m);
        }
        if let Some(deg) = rotate_deg {
            m = Affine2::rotate_deg_about(deg, center).multiply(&m);
        }
        if vector_edit::transform_items(&mut next, &self.selection, &m) > 0 {
            self.files.history_mut().push("transform", Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn reorder_selected(&mut self, movement: ZMove, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.primary_selection() else { return };
        let mut next = self.files.committed().clone();
        let Some(new_item) = vector_edit::reorder(&mut next, item, movement) else { return };
        if new_item != item {
            self.set_single_selection(Some(new_item));
            self.files.history_mut().push("reorder", Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn align_selected(&mut self, mode: AlignMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let mut next = self.files.committed().clone();
        let moved = if self.selection.len() >= 2 {
            vector_edit::align(&mut next, &self.selection, mode)
        } else {
            let rect = vector_edit::artboard_rect(&next);
            vector_edit::align_to_rect(&mut next, &self.selection, mode, rect)
        };
        if moved > 0 {
            self.files.history_mut().push("align", Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn distribute_selected(&mut self, mode: DistributeMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.len() < 3 {
            return;
        }
        let mut next = self.files.committed().clone();
        if vector_edit::distribute(&mut next, &self.selection, mode) > 0 {
            self.files.history_mut().push("distribute", Actor::Human, next);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn duplicate_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let mut next = self.files.committed().clone();
        let mut created = Vec::new();
        let mut sorted = self.selection.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        for item in sorted {
            if let Some(copy) = vector_edit::duplicate(&mut next, item, Vec2::new(12., 12.)) {
                created.push(copy);
            }
        }
        if !created.is_empty() {
            self.selection = created;
            self.sync_selected_from_list();
            self.files.history_mut().push("duplicate", Actor::Human, next);
            self.sync_inspector_inputs(window, cx);
            self.checkpoint(window, cx);
            cx.notify();
        }
    }

    fn pick_reference_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("Importar referência").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let path_str = path.to_string_lossy().into_owned();
            let loaded = cx
                .background_spawn(async move {
                    raster::load_image_source(Some(&path_str), None).map(|res| (path, res))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match loaded {
                Ok((path, (mime, data_b64, iw, ih))) => {
                    let mut next = this.files.committed().clone();
                    let scale = (next.width / iw as f32).min(next.height / ih as f32).min(1.0);
                    let w = (iw as f32 * scale).max(16.0);
                    let h = (ih as f32 * scale).max(16.0);
                    let x = (next.width - w) * 0.5;
                    let y = (next.height - h) * 0.5;
                    let name = path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    let item = vector_edit::add_image(
                        &mut next,
                        VectorImage {
                            id: String::new(),
                            name,
                            x,
                            y,
                            width: w,
                            height: h,
                            opacity: 0.45,
                            visible: true,
                            locked: false,
                            reference: true,
                            mime,
                            data_b64,
                        },
                    );
                    this.set_single_selection(Some(item));
                    this.files.history_mut().push("place-image", Actor::Human, next);
                    this.sync_inspector_inputs(window, cx);
                    this.checkpoint(window, cx);
                    cx.notify();
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(format!("{e:#}")))),
            });
        })
        .detach();
    }

    fn create_quick_gradient(&mut self, radial: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.files.committed().clone();
        let id = vector_edit::unique_id(&next, if radial { "rad" } else { "grad" });
        let start_col = if vector_edit::parse_color(&self.active_fill).is_some() {
            self.active_fill.clone()
        } else {
            "#22d3ee".into()
        };
        let end_col = "#6366f1".to_owned();
        let kind = if radial {
            GradientKind::Radial { cx: 0.5, cy: 0.5, r: 0.5, fx: Some(0.35), fy: Some(0.35) }
        } else {
            GradientKind::Linear { x1: 0.0, y1: 0.0, x2: 1.0, y2: 1.0 }
        };
        vector_edit::upsert_gradient(
            &mut next,
            VectorGradient {
                id: id.clone(),
                kind,
                units: GradientUnits::ObjectBoundingBox,
                stops: vec![
                    GradientStop { offset: 0.0, color: start_col, opacity: 1.0 },
                    GradientStop { offset: 1.0, color: end_col, opacity: 1.0 },
                ],
            },
        );
        let fill_ref = format!("url(#{id})");
        for item in &self.selection {
            match *item {
                VectorItem::Path(i) => {
                    if let Some(p) = next.paths.get_mut(i)
                        && !p.locked
                    {
                        p.fill = fill_ref.clone();
                    }
                }
                VectorItem::Text(i) => {
                    if let Some(t) = next.texts.get_mut(i)
                        && !t.locked
                    {
                        t.fill = fill_ref.clone();
                    }
                }
                VectorItem::Image(_) => {}
            }
        }
        self.active_fill = fill_ref;
        self.files.history_mut().push("add-gradient", Actor::Human, next);
        self.sync_inspector_inputs(window, cx);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn hit_resize_handle(&self, world: Vec2) -> Option<(ResizeHandle, Rect2)> {
        if self.selection.is_empty() {
            return None;
        }
        let doc = self.files.committed();
        let bbox = vector_edit::selection_bbox(doc, &self.selection)?;
        let tol = self.canvas.camera().view_len_to_world(7.0);
        for handle in ResizeHandle::ALL {
            if handle.point(bbox).distance(world) <= tol {
                return Some((handle, bbox));
            }
        }
        None
    }
}

impl DocApp for GliforaApp {
    type Doc = VectorDoc;
    const APP: AppId = AppId::Glifora;

    const FORMATS: &'static [Format<Self::Doc>] = &[
        Format::json(m!("Documento"), "vector.json"),
        Format::new(m!("Imagem"), "svg", |doc| Ok(doc.to_svg().into_bytes()), |data| {
            Ok(vector_edit::import_svg(std::str::from_utf8(data)?)?)
        }),
        Format::export(m!("Imagem"), "png", raster::encode),
    ];

    fn validate(doc: &Self::Doc) -> anyhow::Result<()> {
        anyhow::ensure!(
            doc.width.is_finite() && doc.height.is_finite() && doc.width > 0.0 && doc.height > 0.0,
            "{}",
            t!("Formato inválido.")
        );
        for p in &doc.paths {
            anyhow::ensure!(
                p.stroke_width.is_finite()
                    && p.stroke_width >= 0.0
                    && p.opacity.is_finite()
                    && (0.0..=1.0).contains(&p.opacity),
                "{}",
                t!("Formato inválido.")
            );
        }
        Ok(())
    }

    fn doc_open_history(&mut self, cx: &mut Context<Self>) {
        self.open_history_view(cx);
    }

    fn doc_recover_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recover_latest_draft(window, cx);
    }

    fn doc_flush_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.checkpoint_now(window, cx);
    }

    fn doc_files(&mut self) -> &mut DocFiles<Self::Doc> {
        &mut self.files
    }

    fn blank(&mut self) -> Self::Doc {
        Self::Doc::default()
    }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_view();
        self.sync_inspector_inputs(window, cx);
        self.checkpoint(window, cx);
    }
}

impl DraftApp for GliforaApp {
    fn draft(&mut self) -> (&mut Draft, &mut History<Self::Doc>) {
        (&mut self.recovery, self.files.history_mut())
    }

    fn restored(&mut self, project: Option<StudioProject>, doc: Option<Self::Doc>) {
        self.project = project;
        self.files.replace(doc.unwrap_or_default(), None);
        self.refresh_view();
    }

    fn refresh_view(&mut self) {
        self.set_single_selection(None);
        self.clear_interactions();
        self.raster_key = None;
        self.raster_cache = None;
        self.canvas.fit(board(self.files.committed()));
    }
}

impl Part for GliforaApp {
    type Act = Act;
    const INFO: Info = Info::app("glifora", "Glifora Vector", IconName::PenTool, Group::Apps, 1240., 780.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("get-doc", "Returns structured document state: artboard, layers, bboxes, gradients and selection").private(),
            Command::read("render-preview", "Renders the artboard as an in-memory PNG preview image (supports close-up region, grid and labels)").with(r#"{"max_size":768,"include_reference":true,"background":"white","grid":false,"labels":false}"#).private(),
            Command::change("add-rect", "Adds a rounded rectangle").with(r#"{"x":24.0,"y":24.0,"w":96.0,"h":64.0,"rx":8.0}"#),
            Command::change("add-circle", "Adds a circle").with(r#"{"cx_pos":128.0,"cy_pos":128.0,"r":48.0}"#),
            Command::change("add-polygon", "Adds a regular polygon").with(r#"{"cx_pos":128.0,"cy_pos":128.0,"r":52.0,"sides":6}"#),
            Command::change("add-star", "Adds a star shape").with(r#"{"cx_pos":128.0,"cy_pos":128.0,"outer_r":56.0,"inner_r":24.0,"points":5}"#),
            Command::change("add-path", "Adds a vector path to the artboard (supports optional stroke_width, opacity, fill_rule, name)").with(r##"{"d":"M0 0h32v32H0z","fill":"#22d3ee","stroke":"none","stroke_width":1.5,"opacity":1.0,"fill_rule":"nonzero","name":"Icon"}"##),
            Command::change("update-path", "Updates any fields of an existing path layer in-place by index or id").with(r##"{"index":0,"fill":"#6366f1","stroke":"#ffffff","stroke_width":2.0,"opacity":1.0,"fill_rule":"evenodd","name":"Updated"}"##),
            Command::change("add-text", "Adds a text layer to the artboard").with(r##"{"text":"Aversum","x":128.0,"y":128.0,"font_size":24.0,"fill":"#111827","anchor":"middle"}"##),
            Command::change("update-text", "Updates an existing text layer in-place by index or id").with(r##"{"index":0,"text":"Updated","font_size":28.0,"fill":"#22d3ee"}"##),
            Command::change("add-gradient", "Creates or updates a reusable linear or radial gradient referenced as url(#id)").with(r##"{"id":"grad-1","kind":"linear","x1":0.0,"y1":0.0,"x2":1.0,"y2":1.0,"stops":[{"offset":0.0,"color":"#22d3ee","opacity":1.0},{"offset":1.0,"color":"#6366f1","opacity":1.0}]}"##),
            Command::change("remove-gradient", "Removes a gradient definition by id").with(r#"{"id":"grad-1"}"#),
            Command::reaches("place-image", "Places a raster PNG/JPEG/WebP image or tracing reference layer onto the artboard", m!("Carrega uma imagem para a prancheta.")).with(r#"{"path":"C:/images/ref.png","x":0.0,"y":0.0,"opacity":0.5,"reference":true,"name":"Ref"}"#),
            Command::change("update-image", "Updates position, size, opacity, visibility, lock or reference mode of an image layer").with(r#"{"index":0,"opacity":0.4,"reference":true,"visible":true}"#),
            Command::read("select-path", "Selects a vector layer by index").with(r#"{"index":0}"#),
            Command::change("remove-path", "Removes a vector layer by index (undoable)").with(r#"{"index":0}"#),
            Command::change("remove-layer", "Removes a path, text or image layer by id or kind+index (undoable)").with(r#"{"kind":"path","index":0}"#),
            Command::change("reorder-layer", "Changes z-order of a layer (front, back, forward, backward)").with(r#"{"kind":"path","index":0,"to":"front"}"#),
            Command::change("transform-layer", "Translates, scales, rotates, flips or fits a layer to a rectangle").with(r#"{"kind":"path","index":0,"dx":10.0,"dy":-5.0,"rotate_deg":15.0}"#),
            Command::change("duplicate-layer", "Duplicates a layer with an optional offset").with(r#"{"kind":"path","index":0,"dx":12.0,"dy":12.0}"#),
            Command::change("align-layers", "Aligns layers to each other or to the artboard (left, center, right, top, middle, bottom)").with(r#"{"mode":"center"}"#),
            Command::change("set-artboard", "Resizes the artboard").with(r#"{"width":512.0,"height":512.0}"#),
            Command::change("import-svg", "Replaces the artboard by importing standalone SVG XML").with(r##"{"svg":"<svg viewBox=\"0 0 64 64\"><rect width=\"64\" height=\"64\" fill=\"#22d3ee\"/></svg>"}"##),
            Command::change("clear", "Clears paths, texts and gradients from the artboard (undoable; set include_images:true to also clear images)").with(r#"{"include_images":false}"#),
            Command::change("batch", "Atomically validates and applies multiple edit ops in one undo step, with optional inline preview").with(r##"{"ops":[{"op":"add-rect","x":16.0,"y":16.0,"w":64.0,"h":64.0,"rx":8.0,"fill":"#22d3ee"}],"preview":true}"##).private(),
            Command::read("export-svg", "Exports the artboard as standalone SVG").with(r#"{"include_reference":false}"#).private(),
            Command::reaches("save-file", "Saves the artboard to disk as .svg, .png or .vector.json", m!("Salva o documento em arquivo no disco.")).with(r#"{"path":"C:/exports/icon.svg","format":"svg","include_reference":false}"#).private(),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let doc = VectorDoc::default();
        let mut canvas = Canvas2D::new(1., false).with_grid(1., 4).with_unit("px");
        canvas.fit(board(&doc));
        let text_input = text_field("", window, cx);
        let name_input = text_field(t!("Nome"), window, cx);
        let fill_input = text_field("#22d3ee", window, cx);
        let stroke_input = text_field("none", window, cx);

        let text_sub = cx.subscribe_in(&text_input, window, |this: &mut Self, state, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Change) && !this.syncing_inputs {
                let value = state.read(cx).value().to_string();
                if let Some(VectorItem::Text(idx)) = this.primary_selection() {
                    let mut next = this.files.committed().clone();
                    if let Some(t) = next.texts.get_mut(idx)
                        && !t.locked
                        && t.text != value
                    {
                        t.text = value;
                        this.files.history_mut().push("edit-text", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                }
            }
        });
        let name_sub = cx.subscribe_in(&name_input, window, |this: &mut Self, state, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Change) && !this.syncing_inputs {
                let value = state.read(cx).value().to_string();
                if let Some(item) = this.primary_selection() {
                    let mut next = this.files.committed().clone();
                    if vector_edit::rename(&mut next, item, &value) && next != *this.files.committed() {
                        this.files.history_mut().push("rename-layer", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                }
            }
        });
        let fill_sub = cx.subscribe_in(&fill_input, window, |this: &mut Self, state, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Change) && !this.syncing_inputs {
                let value = state.read(cx).value().trim().to_owned();
                let valid = value.eq_ignore_ascii_case("none")
                    || vector_edit::parse_color(&value).is_some()
                    || vector_edit::local_gradient_ref(&value).is_some_and(|id| {
                        this.files.committed().gradients.iter().any(|g| g.id == id)
                    });
                if valid && value != this.active_fill {
                    this.apply_fill_value(value, window, cx);
                }
            }
        });
        let stroke_sub = cx.subscribe_in(&stroke_input, window, |this: &mut Self, state, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Change) && !this.syncing_inputs {
                let value = state.read(cx).value().trim().to_owned();
                let valid = value.eq_ignore_ascii_case("none")
                    || vector_edit::parse_color(&value).is_some()
                    || vector_edit::local_gradient_ref(&value).is_some_and(|id| {
                        this.files.committed().gradients.iter().any(|g| g.id == id)
                    });
                if valid && value != this.active_stroke {
                    this.apply_stroke_value(value, window, cx);
                }
            }
        });

        let active_fill = Accent::Primary.tokens(ThemeMode::Dark).solid.to_owned();
        let mut app = Self {
            canvas,
            tool: ToolMode::Select,
            backdrop: Backdrop::White,
            move_drag: None,
            resize_drag: None,
            node_drag: None,
            selected_node: None,
            pen_points: Vec::new(),
            pen_hover: None,
            recovery: Draft::default(),
            project: None,
            files: DocFiles::of(DocSession::with_depth(doc, 63)),
            selected: None,
            selection: Vec::new(),
            active_fill,
            active_stroke: "none".into(),
            raster_cache: None,
            raster_key: None,
            text_input,
            name_input,
            fill_input,
            stroke_input,
            syncing_inputs: false,
            _subs: vec![text_sub, name_sub, fill_sub, stroke_sub],
        };
        app.sync_inspector_inputs(window, cx);
        app
    }

    fn begin(&mut self, args: Vec<std::ffi::OsString>, _: &mut Window, cx: &mut Context<Self>) {
        self.start_draft(args, cx);
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.leave_draft(window, cx)
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        self.files.title(Self::INFO.title())
    }

    fn background_read(&self, act: Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        let Act::RenderPreview { max_size, include_reference, background, grid, grid_step, labels, region } = act else { return None };
        if !self.recovery.ready() { return None; }
        let doc = self.files.committed().clone();
        let args = ops::PreviewArgs { max_size, include_reference, background, grid, grid_step, labels, region };
        Some(Box::new(move || ops::render_preview_value(&doc, &args).map_err(Refusal::Failed)))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !self.recovery.ready() && !matches!(&act, Act::OpenProject { .. }) {
            return Err(Refusal::Failed(t!("Abrindo").into()));
        }
        match act {
            Act::OpenProject { path } => return self.restore(Some(path.into()), cx),
            Act::GetDoc => {
                return Ok(ops::doc_summary(self.files.committed(), &self.selection));
            }
            Act::RenderPreview { .. } => return Err(Refusal::Failed("preview requires a background request".into())),
            Act::AddRect { x, y, w, h, rx } => self.push_shape(rect_path(x, y, w, h, rx), "rect", "none"),
            Act::AddCircle { cx_pos, cy_pos, r } => self.push_shape(circle_path(cx_pos, cy_pos, r), "circle", "none"),
            Act::AddPolygon { cx_pos, cy_pos, r, sides } => {
                self.push_shape(regular_polygon_path(cx_pos, cy_pos, r, sides), "polygon", "none")
            }
            Act::AddStar { cx_pos, cy_pos, outer_r, inner_r, points } => {
                let outline = PathData::star(Vec2::new(cx_pos, cy_pos), outer_r, inner_r, points, 0.0);
                self.push_shape(outline.to_svg_d(), "star", "none");
            }
            Act::AddPath { d, fill, stroke, stroke_width, opacity, fill_rule, name, id } => {
                if d.trim().is_empty() || vector_edit::parse_path(&d).is_err() {
                    return Err(Refusal::Wrong("invalid SVG path data".into()));
                }
                let fill_rule = match fill_rule.as_deref() {
                    Some(raw) => ops::parse_fill_rule(raw).map_err(Refusal::Wrong)?,
                    None => FillRule::NonZero,
                };
                let mut next = self.files.committed().clone();
                let id = id
                    .filter(|s| !s.trim().is_empty() && vector_edit::find_item(&next, s).is_none())
                    .unwrap_or_else(|| vector_edit::unique_id(&next, "path"));
                next.paths.push(VectorPath {
                    id: id.clone(),
                    d,
                    fill,
                    stroke,
                    stroke_width: stroke_width.max(0.0),
                    name: name.unwrap_or_default(),
                    opacity: opacity.clamp(0.0, 1.0),
                    fill_rule,
                    ..VectorPath::default()
                });
                let idx = next.paths.len() - 1;
                self.set_single_selection(Some(VectorItem::Path(idx)));
                self.files.history_mut().push("add-path", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
                self.checkpoint(window, cx);
                return Ok(json!({ "index": idx, "id": id }));
            }
            Act::UpdatePath { index, id, d, fill, stroke, stroke_width, opacity, fill_rule, name, visible, locked } => {
                let mut next = self.files.committed().clone();
                let item = ops::apply_update_path(
                    &mut next,
                    &ops::UpdatePathArgs { index, id, d, fill, stroke, stroke_width, opacity, fill_rule, name, visible, locked },
                )
                .map_err(Refusal::Wrong)?;
                self.set_single_selection(Some(item));
                self.files.history_mut().push("update-path", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
            }
            Act::AddText { text, x, y, font_size, fill, font_family, anchor, name } => {
                let anchor = match anchor.as_deref() {
                    Some(a) => ops::parse_text_anchor(a).map_err(Refusal::Wrong)?,
                    None => TextAnchor::Start,
                };
                let mut next = self.files.committed().clone();
                let id = vector_edit::unique_id(&next, "text");
                next.texts.push(VectorText {
                    id: id.clone(),
                    text,
                    x,
                    y,
                    font_size: font_size.max(1.0),
                    fill,
                    font_family: font_family.unwrap_or_default(),
                    anchor,
                    name: name.unwrap_or_default(),
                    ..VectorText::default()
                });
                let idx = next.texts.len() - 1;
                self.set_single_selection(Some(VectorItem::Text(idx)));
                self.files.history_mut().push("add-text", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
                self.checkpoint(window, cx);
                return Ok(json!({ "index": idx, "id": id }));
            }
            Act::UpdateText { index, id, text, x, y, font_size, fill, font_family, anchor, opacity, name, visible, locked } => {
                let mut next = self.files.committed().clone();
                let item = ops::apply_update_text(
                    &mut next,
                    &ops::UpdateTextArgs { index, id, text, x, y, font_size, fill, font_family, anchor, opacity, name, visible, locked },
                )
                .map_err(Refusal::Wrong)?;
                self.set_single_selection(Some(item));
                self.files.history_mut().push("update-text", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
            }
            Act::AddGradient { id, kind, units, x1, y1, x2, y2, cx: gcx, cy: gcy, r, fx, fy, stops } => {
                let mut next = self.files.committed().clone();
                let url = ops::apply_add_gradient(
                    &mut next,
                    &ops::AddGradientArgs { id, kind, units, x1, y1, x2, y2, cx: gcx, cy: gcy, r, fx, fy, stops },
                )
                .map_err(Refusal::Wrong)?;
                self.files.history_mut().push("add-gradient", Actor::Human, next);
                self.checkpoint(window, cx);
                return Ok(json!({ "paint": url }));
            }
            Act::RemoveGradient { id } => {
                let mut next = self.files.committed().clone();
                if !vector_edit::remove_gradient(&mut next, &id) {
                    return Err(Refusal::Failed(format!("gradient `{id}` not found")));
                }
                self.files.history_mut().push("remove-gradient", Actor::Human, next);
            }
            Act::PlaceImage { path, data_b64, x, y, width, height, opacity, reference, name } => {
                let (mime, b64, iw, ih) = raster::load_image_source(path.as_deref(), data_b64.as_deref())
                    .map_err(|e| Refusal::Failed(format!("{e:#}")))?;
                let mut next = self.files.committed().clone();
                let (w, h) = match (width, height) {
                    (Some(w), Some(h)) if w > 0.0 && h > 0.0 => (w, h),
                    (Some(w), None) if w > 0.0 => (w, w * ih as f32 / iw.max(1) as f32),
                    (None, Some(h)) if h > 0.0 => (h * iw as f32 / ih.max(1) as f32, h),
                    _ => {
                        let scale = (next.width / iw as f32).min(next.height / ih as f32).min(1.0);
                        ((iw as f32 * scale).max(1.0), (ih as f32 * scale).max(1.0))
                    }
                };
                let px = x.unwrap_or((next.width - w) * 0.5);
                let py = y.unwrap_or((next.height - h) * 0.5);
                let default_name = path
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_stem())
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let item = vector_edit::add_image(
                    &mut next,
                    VectorImage {
                        id: String::new(),
                        name: name.unwrap_or(default_name),
                        x: px,
                        y: py,
                        width: w,
                        height: h,
                        opacity: opacity.unwrap_or(1.0).clamp(0.0, 1.0),
                        visible: true,
                        locked: false,
                        reference: reference.unwrap_or(true),
                        mime,
                        data_b64: b64,
                    },
                );
                let VectorItem::Image(idx) = item else { unreachable!() };
                let id = next.images[idx].id.clone();
                self.set_single_selection(Some(item));
                self.files.history_mut().push("place-image", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
                self.checkpoint(window, cx);
                return Ok(json!({ "index": idx, "id": id, "natural_width": iw, "natural_height": ih, "width": w, "height": h }));
            }
            Act::UpdateImage { index, id, x, y, width, height, opacity, visible, locked, reference, name } => {
                let mut next = self.files.committed().clone();
                let item = ops::apply_update_image(
                    &mut next,
                    &ops::UpdateImageArgs { index, id, x, y, width, height, opacity, visible, locked, reference, name },
                )
                .map_err(Refusal::Wrong)?;
                self.set_single_selection(Some(item));
                self.files.history_mut().push("update-image", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
            }
            Act::SelectPath { index } => {
                if index < self.files.committed().paths.len() {
                    self.set_single_selection(Some(VectorItem::Path(index)));
                    self.sync_inspector_inputs(window, cx);
                }
            }
            Act::RemovePath { index } => {
                let mut next = self.files.committed().clone();
                if index >= next.paths.len() {
                    return Err(Refusal::Failed("layer not found".into()));
                }
                next.paths.remove(index);
                self.set_single_selection(None);
                self.files.history_mut().push("remove-path", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
            }
            Act::RemoveLayer { kind, index, id } => {
                let mut next = self.files.committed().clone();
                let item = ops::resolve_item(&next, kind.as_deref(), index, id.as_deref()).map_err(Refusal::Wrong)?;
                vector_edit::delete(&mut next, item).ok_or_else(|| Refusal::Failed("layer not found".into()))?;
                self.set_single_selection(None);
                self.files.history_mut().push("remove-layer", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
            }
            Act::ReorderLayer { kind, index, id, to } => {
                let mut next = self.files.committed().clone();
                let item = ops::resolve_item(&next, kind.as_deref(), index, id.as_deref()).map_err(Refusal::Wrong)?;
                let mv = ops::parse_z_move(&to).map_err(Refusal::Wrong)?;
                let moved = vector_edit::reorder(&mut next, item, mv);
                self.set_single_selection(moved);
                self.files.history_mut().push("reorder-layer", Actor::Human, next);
            }
            Act::TransformLayer { kind, index, id, dx, dy, scale_x, scale_y, rotate_deg, flip_h, flip_v, fit_rect } => {
                let mut next = self.files.committed().clone();
                let item = ops::apply_transform_layer(
                    &mut next,
                    &ops::TransformLayerArgs { kind, index, id, dx, dy, scale_x, scale_y, rotate_deg, flip_h, flip_v, fit_rect },
                )
                .map_err(Refusal::Wrong)?;
                self.set_single_selection(Some(item));
                self.files.history_mut().push("transform-layer", Actor::Human, next);
            }
            Act::DuplicateLayer { kind, index, id, dx, dy } => {
                let mut next = self.files.committed().clone();
                let item = ops::resolve_item(&next, kind.as_deref(), index, id.as_deref()).map_err(Refusal::Wrong)?;
                let copy = vector_edit::duplicate(&mut next, item, Vec2::new(dx.unwrap_or(12.0), dy.unwrap_or(12.0)))
                    .ok_or_else(|| Refusal::Failed("duplicate failed".into()))?;
                self.set_single_selection(Some(copy));
                self.files.history_mut().push("duplicate-layer", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
            }
            Act::AlignLayers { mode, ids } => {
                let mode = ops::parse_align_mode(&mode).map_err(Refusal::Wrong)?;
                let mut next = self.files.committed().clone();
                let items: Vec<VectorItem> = match ids {
                    Some(list) => list.iter().filter_map(|id| vector_edit::find_item(&next, id)).collect(),
                    None if !self.selection.is_empty() => self.selection.clone(),
                    None => vector_edit::all_items(&next),
                };
                if items.len() >= 2 {
                    vector_edit::align(&mut next, &items, mode);
                } else if items.len() == 1 {
                    let rect = vector_edit::artboard_rect(&next);
                    vector_edit::align_to_rect(&mut next, &items, mode, rect);
                }
                self.files.history_mut().push("align-layers", Actor::Human, next);
            }
            Act::SetArtboard { width, height } => {
                if !width.is_finite() || !height.is_finite() || width < 16.0 || height < 16.0 {
                    return Err(Refusal::Wrong("artboard dimensions must be >= 16".into()));
                }
                let mut next = self.files.committed().clone();
                next.width = width;
                next.height = height;
                self.canvas.fit(board(&next));
                self.files.history_mut().push("set-artboard", Actor::Human, next);
            }
            Act::ImportSvg { svg } => {
                let imported = vector_edit::import_svg(&svg).map_err(|e| Refusal::Wrong(e.to_string()))?;
                self.set_single_selection(None);
                self.clear_interactions();
                self.canvas.fit(board(&imported));
                self.files.history_mut().push("import-svg", Actor::Human, imported);
                self.sync_inspector_inputs(window, cx);
            }
            Act::Clear { include_images } => {
                let mut next = self.files.committed().clone();
                next.paths.clear();
                next.texts.clear();
                next.gradients.clear();
                if include_images.unwrap_or(false) {
                    next.images.clear();
                }
                self.set_single_selection(None);
                self.clear_interactions();
                self.files.history_mut().push("clear", Actor::Human, next);
                self.sync_inspector_inputs(window, cx);
            }
            Act::Batch { ops: steps, preview, preview_opts } => {
                let (next, last_item) = ops::run_atomic_batch(self.files.committed(), &self.active_fill, &steps)
                    .map_err(|e| Refusal::Wrong(format!("batch not applied: {e}")))?;
                let changed = next != *self.files.committed();
                let resized = next.width != self.files.committed().width || next.height != self.files.committed().height;
                let counts = json!({
                    "images": next.images.len(),
                    "paths": next.paths.len(),
                    "texts": next.texts.len(),
                    "gradients": next.gradients.len(),
                });
                let mut reply = apps::mcp_image::batch_reply(steps.len(), changed, preview, || {
                    ops::render_preview_value(&next, &preview_opts.unwrap_or_default())
                }).map_err(Refusal::Failed)?;
                reply["counts"] = counts;
                if changed {
                    if resized {
                        self.canvas.fit(board(&next));
                    }
                    self.set_single_selection(last_item);
                    self.files.history_mut().push("batch", Actor::Human, next);
                    self.sync_inspector_inputs(window, cx);
                    self.checkpoint(window, cx);
                }
                return Ok(reply);
            }
            Act::ExportSvg { include_reference } => {
                let svg = self.files.committed().to_svg_with_options(include_reference.unwrap_or(false));
                return Ok(json!({ "svg": svg }));
            }
            Act::SaveFile { path, format, include_reference, background } => {
                let target = PathBuf::from(&path);
                let fmt = raster::save_document_file(
                    self.files.committed(),
                    &target,
                    format.as_deref(),
                    include_reference.unwrap_or(false),
                    background.as_deref().unwrap_or("transparent"),
                )
                .map_err(|e| Refusal::Failed(format!("{e:#}")))?;
                return Ok(json!({ "saved": path, "format": fmt }));
            }
            Act::Undo => {
                let _ = self.files.undo();
                self.set_single_selection(None);
                self.clear_interactions();
                self.sync_inspector_inputs(window, cx);
            }
            Act::Redo => {
                let _ = self.files.redo();
                self.set_single_selection(None);
                self.clear_interactions();
                self.sync_inspector_inputs(window, cx);
            }
        }
        self.checkpoint(window, cx);
        done()
    }
}

impl Render for GliforaApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = self.recovery.opening(cx) {
            return state;
        }
        self.ensure_raster_cache(cx);
        let project_label = self.project.as_ref().map(|p| p.manifest.name.as_str()).unwrap_or(t!("Sem projeto"));
        let dirty = self.project.as_ref().map_or(0, StudioProject::dirty_count);
        let header = Header::new(AppId::Glifora)
            .files(&self.files)
            .project(Some(project_label.to_owned()))
            .pending(dirty)
            .history(self.files.can_undo(), self.files.can_redo())
            .on_undo(press(cx, Act::Undo))
            .on_redo(press(cx, Act::Redo))
            .render(cx);
        let header = self.version_header(header, cx);
        let doc = self.files.committed().clone();
        let total_layers = doc.images.len() + doc.paths.len() + doc.texts.len();

        // Unified layers list: top-most painted first (Texts -> Paths -> Images/Reference).
        let text_rows = doc.texts.iter().enumerate().rev().map(|(i, text)| {
            let label = if text.name.is_empty() { text.id.clone() } else { text.name.clone() };
            let vis = text.visible;
            let locked = text.locked;
            h_flex()
                .w_full()
                .items_center()
                .gap(space::XXS)
                .child(IconButton::new(("tv", i), if vis { IconName::Eye } else { IconName::EyeOff }, t!("Visível")).on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.files.committed().clone();
                    if let Some(t) = next.texts.get_mut(i) {
                        t.visible = !t.visible;
                        this.files.history_mut().push("toggle-visible", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                })))
                .child(IconButton::new(("tl", i), if locked { IconName::Lock } else { IconName::LockOpen }, t!("Travado")).on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.files.committed().clone();
                    if let Some(t) = next.texts.get_mut(i) {
                        t.locked = !t.locked;
                        this.files.history_mut().push("toggle-lock", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                })))
                .child(div().flex_1().min_w_0().child(
                    ListRow::new(("t", i), label)
                        .icon(IconName::Type)
                        .subtitle(text.text.clone())
                        .selected(self.selection.contains(&VectorItem::Text(i)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_single_selection(Some(VectorItem::Text(i)));
                            this.sync_inspector_inputs(window, cx);
                            cx.notify();
                        })),
                ))
        });

        let path_rows = doc.paths.iter().enumerate().rev().map(|(i, path)| {
            let label = if path.name.is_empty() { path.id.clone() } else { path.name.clone() };
            let vis = path.visible;
            let locked = path.locked;
            let swatch = paint(&path.fill, 1.0);
            h_flex()
                .w_full()
                .items_center()
                .gap(space::XXS)
                .child(IconButton::new(("pv", i), if vis { IconName::Eye } else { IconName::EyeOff }, t!("Visível")).on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.files.committed().clone();
                    if let Some(p) = next.paths.get_mut(i) {
                        p.visible = !p.visible;
                        this.files.history_mut().push("toggle-visible", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                })))
                .child(IconButton::new(("pl", i), if locked { IconName::Lock } else { IconName::LockOpen }, t!("Travado")).on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.files.committed().clone();
                    if let Some(p) = next.paths.get_mut(i) {
                        p.locked = !p.locked;
                        this.files.history_mut().push("toggle-lock", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                })))
                .child(
                    div()
                        .size(px(12.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(kit::Palette::get(cx).border)
                        .when_some(swatch, |d, c| d.bg(c)),
                )
                .child(div().flex_1().min_w_0().child(
                    ListRow::new(("p", i), label)
                        .subtitle(path.fill.clone())
                        .selected(self.selection.contains(&VectorItem::Path(i)))
                        .on_click(press(cx, Act::SelectPath { index: i })),
                ))
        });

        let image_rows = doc.images.iter().enumerate().rev().map(|(i, im)| {
            let label = if im.name.is_empty() { im.id.clone() } else { im.name.clone() };
            let sub = if im.reference {
                format!("{} · {}%", t!("Referência"), (im.opacity * 100.0).round() as i32)
            } else {
                format!("{}×{}", im.width.round() as i32, im.height.round() as i32)
            };
            let vis = im.visible;
            let locked = im.locked;
            h_flex()
                .w_full()
                .items_center()
                .gap(space::XXS)
                .child(IconButton::new(("iv", i), if vis { IconName::Eye } else { IconName::EyeOff }, t!("Visível")).on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.files.committed().clone();
                    if let Some(im) = next.images.get_mut(i) {
                        im.visible = !im.visible;
                        this.files.history_mut().push("toggle-visible", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                })))
                .child(IconButton::new(("il", i), if locked { IconName::Lock } else { IconName::LockOpen }, t!("Travado")).on_click(cx.listener(move |this, _, window, cx| {
                    let mut next = this.files.committed().clone();
                    if let Some(im) = next.images.get_mut(i) {
                        im.locked = !im.locked;
                        this.files.history_mut().push("toggle-lock", Actor::Human, next);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                })))
                .child(div().flex_1().min_w_0().child(
                    ListRow::new(("im", i), label)
                        .icon(IconName::Image)
                        .subtitle(sub)
                        .selected(self.selection.contains(&VectorItem::Image(i)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_single_selection(Some(VectorItem::Image(i)));
                            this.sync_inspector_inputs(window, cx);
                            cx.notify();
                        })),
                ))
        });

        let gradient_rows = doc.gradients.iter().enumerate().map(|(i, grad)| {
            let gid = grad.id.clone();
            let gid_del = grad.id.clone();
            let kind_tag = match grad.kind {
                GradientKind::Linear { .. } => "Linear",
                GradientKind::Radial { .. } => "Radial",
            };
            let first_col = grad.stops.first().and_then(|s| paint(&s.color, 1.0));
            h_flex()
                .w_full()
                .items_center()
                .gap(space::XXS)
                .child(
                    div()
                        .size(px(12.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(kit::Palette::get(cx).border)
                        .when_some(first_col, |d, c| d.bg(c)),
                )
                .child(div().flex_1().min_w_0().child(
                    ListRow::new(("gr", i), grad.id.clone())
                        .subtitle(format!("{kind_tag} · {}", grad.stops.len()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_fill_value(format!("url(#{gid})"), window, cx);
                        })),
                ))
                .child(IconButton::new(("gr-del", i), IconName::Trash, t!("Remover")).on_click(press(cx, Act::RemoveGradient { id: gid_del })))
        });

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(section_label(t!("Camadas"), cx))
                    .child(IconButton::new("add-ref-img", IconName::Image, t!("Importar referência")).on_click(cx.listener(|this, _, window, cx| {
                        this.pick_reference_image(window, cx);
                    }))),
            )
            .children(text_rows)
            .children(path_rows)
            .children(image_rows)
            .child(div().h(space::SM))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(section_label(t!("Gradientes"), cx))
                    .child(
                        h_flex()
                            .gap(space::XXS)
                            .child(Button::new("grad-lin", "+Lin").compact().on_click(cx.listener(|this, _, window, cx| {
                                this.create_quick_gradient(false, window, cx);
                            })))
                            .child(Button::new("grad-rad", "+Rad").compact().on_click(cx.listener(|this, _, window, cx| {
                                this.create_quick_gradient(true, window, cx);
                            }))),
                    ),
            )
            .children(gradient_rows)
            .into_any_element();

        let view = self
            .canvas
            .element("canvas", |this: &mut Self| &mut this.canvas, cx)
            .content(|this, p| {
                let doc = this.displayed_doc();
                let b = board(doc);
                p.rect(b, Some(this.backdrop.fill()), Some(Stroke::new(gpui::rgba(0x94a3b855).into(), 1.0)));

                if !this.is_dragging()
                    && needs_raster_canvas(doc)
                    && let Some(img) = this.raster_cache.as_ref()
                {
                    p.image(b, img);
                    return;
                }

                // Direct vector rendering (always used for solid-only docs and live 60fps drag previews).
                if let Some(img) = this.raster_cache.as_ref()
                    && doc.images.iter().any(|im| im.visible)
                {
                    p.image(b, img);
                }
                for layer in &doc.paths {
                    if !layer.visible {
                        continue;
                    }
                    let Ok(path) = vector_edit::parse_path(&layer.d) else { continue };
                    let fill_col = paint(&layer.fill, layer.opacity).or_else(|| {
                        vector_edit::local_gradient_ref(&layer.fill).and_then(|id| {
                            doc.gradients
                                .iter()
                                .find(|g| g.id == id)
                                .and_then(|g| g.stops.first())
                                .and_then(|s| paint(&s.color, layer.opacity * s.opacity))
                        })
                    });
                    let stroke = paint(&layer.stroke, layer.opacity)
                        .filter(|_| layer.stroke_width > 0.)
                        .map(|color| Stroke::new(color, layer.stroke_width * p.zoom()));
                    p.path(&path, fill_col, layer.fill_rule, stroke);
                }
                for text in &doc.texts {
                    if !text.visible {
                        continue;
                    }
                    let Some(color) = paint(&text.fill, text.opacity) else { continue };
                    let align = match text.anchor {
                        TextAnchor::Start => Align::Start,
                        TextAnchor::Middle => Align::Center,
                        TextAnchor::End => Align::End,
                    };
                    let label = Label::new(text.font_size, color).align(align);
                    p.text_world(Vec2::new(text.x, text.y), &text.text, text.font_size, &label);
                }
            })
            .overlay(|this, p| {
                let doc = this.displayed_doc();
                let accent: gpui::Hsla = gpui::rgb(0x1d4ed8).into();
                let muted_line: gpui::Hsla = gpui::rgb(0x64748b).into();
                match this.tool {
                    ToolMode::Select | ToolMode::Text => {
                        if let Some(bounds) = vector_edit::selection_bbox(doc, &this.selection) {
                            p.rect(bounds, None, Some(Stroke::new(accent, 1.5)));
                            if this.tool == ToolMode::Select {
                                for handle in ResizeHandle::ALL {
                                    let hot = this.resize_drag.as_ref().is_some_and(|d| d.handle == handle);
                                    p.square_handle(
                                        handle.point(bounds),
                                        if hot { HandleState::Hot } else { HandleState::Normal },
                                    );
                                }
                            }
                        }
                    }
                    ToolMode::Node => {
                        if let Some(VectorItem::Path(path_idx)) = this.primary_selection()
                            && let Some(layer) = doc.paths.get(path_idx)
                        {
                            let (outline, _) = vector_edit::parse_path_lenient(&layer.d);
                            if let Some(bounds) = outline.bbox() {
                                p.rect(bounds, None, Some(Stroke::new(accent, 1.0).dashed(4.0, 4.0)));
                            }
                            for (si, sub) in outline.subpaths.iter().enumerate() {
                                let np = NodePath::from_subpath(sub);
                                for (ni, node) in np.nodes.iter().enumerate() {
                                    if let Some(h_in) = node.handle_in {
                                        p.line(node.anchor, h_in, Stroke::new(muted_line, 1.0));
                                        p.round_handle(h_in, HandleState::Normal);
                                    }
                                    if let Some(h_out) = node.handle_out {
                                        p.line(node.anchor, h_out, Stroke::new(muted_line, 1.0));
                                        p.round_handle(h_out, HandleState::Normal);
                                    }
                                    let state = if this.selected_node == Some((si, ni)) {
                                        HandleState::Selected
                                    } else {
                                        HandleState::Normal
                                    };
                                    p.square_handle(node.anchor, state);
                                }
                            }
                        }
                    }
                    ToolMode::Pen => {
                        if !this.pen_points.is_empty() {
                            p.polyline(&this.pen_points, false, Stroke::new(accent, 1.5));
                            if let (Some(&last), Some(hover)) = (this.pen_points.last(), this.pen_hover) {
                                p.line(last, hover, Stroke::new(accent, 1.0).dashed(4.0, 4.0));
                            }
                            for (i, &pt) in this.pen_points.iter().enumerate() {
                                p.round_handle(pt, if i == 0 { HandleState::Selected } else { HandleState::Normal });
                            }
                        }
                    }
                }
            })
            .on_pointer(|this, event, window, cx| match this.tool {
                ToolMode::Select => {
                    if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                        if !event.mods.shift
                            && let Some((handle, bbox)) = this.hit_resize_handle(event.world)
                        {
                            this.resize_drag = Some(ResizeDrag {
                                handle,
                                start_bbox: bbox,
                                stamp: this.files.history().stamp(),
                                items: this.selection.clone(),
                                preview: None,
                            });
                            cx.notify();
                            return;
                        }
                        let tol = this.canvas.camera().view_len_to_world(4.0);
                        let hit = vector_edit::hit_test(this.files.committed(), event.world, tol);
                        if event.mods.shift {
                            if let Some(item) = hit {
                                if let Some(pos) = this.selection.iter().position(|x| *x == item) {
                                    this.selection.remove(pos);
                                } else {
                                    this.selection.push(item);
                                }
                                this.sync_selected_from_list();
                            }
                        } else if let Some(item) = hit {
                            if !this.selection.contains(&item) {
                                this.set_single_selection(Some(item));
                            }
                        } else {
                            this.set_single_selection(None);
                        }
                        this.sync_inspector_inputs(window, cx);
                        if !this.selection.is_empty() && hit.is_some() {
                            this.move_drag = Some(MoveDrag {
                                start: event.world,
                                stamp: this.files.history().stamp(),
                                items: this.selection.clone(),
                                preview: None,
                            });
                        }
                        cx.notify();
                    } else if this.resize_drag.is_some() {
                        let stamp = this.files.history().stamp();
                        let mut finished = false;
                        let mut committed_next = None;
                        if let Some(d) = this.resize_drag.as_mut() {
                            if event.kind == PointerKind::Cancel || d.stamp != stamp {
                                finished = true;
                            } else {
                                d.preview = None;
                                if let Some(m) = d.handle.transform(d.start_bbox, event.world) {
                                    let mut next = this.files.committed().clone();
                                    if vector_edit::transform_items(&mut next, &d.items, &m) > 0 {
                                        d.preview = Some(next);
                                    }
                                }
                                if event.kind == PointerKind::Up {
                                    committed_next = d.preview.take();
                                    finished = true;
                                }
                            }
                        }
                        if finished {
                            this.resize_drag = None;
                        }
                        if let Some(next) = committed_next {
                            this.files.history_mut().push("resize-items", Actor::Human, next);
                            this.checkpoint(window, cx);
                        }
                        cx.notify();
                    } else if this.move_drag.is_some() {
                        let stamp = this.files.history().stamp();
                        let threshold = this.canvas.camera().view_len_to_world(3.0);
                        let mut finished = false;
                        let mut committed_next = None;
                        if let Some(d) = this.move_drag.as_mut() {
                            if event.kind == PointerKind::Cancel || d.stamp != stamp {
                                finished = true;
                            } else {
                                let delta = event.world.sub(d.start);
                                d.preview = None;
                                if delta.x.hypot(delta.y) >= threshold {
                                    let mut next = this.files.committed().clone();
                                    if vector_edit::move_items(&mut next, &d.items, delta) > 0 {
                                        d.preview = Some(next);
                                    }
                                }
                                if event.kind == PointerKind::Up {
                                    committed_next = d.preview.take();
                                    finished = true;
                                }
                            }
                        }
                        if finished {
                            this.move_drag = None;
                        }
                        if let Some(next) = committed_next {
                            this.files.history_mut().push("move-items", Actor::Human, next);
                            this.checkpoint(window, cx);
                        }
                        cx.notify();
                    }
                }
                ToolMode::Node => {
                    if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                        let tol = this.canvas.camera().view_len_to_world(8.0);
                        if let Some(VectorItem::Path(path_idx)) = this.primary_selection()
                            && let Some(layer) = this.files.committed().paths.get(path_idx)
                            && !layer.locked
                        {
                            let (outline, _) = vector_edit::parse_path_lenient(&layer.d);
                            let mut hit_node = None;
                            for (si, sub) in outline.subpaths.iter().enumerate() {
                                let np = NodePath::from_subpath(sub);
                                if let Some((ni, part)) = np.hit(event.world, tol) {
                                    hit_node = Some((si, ni, part));
                                    break;
                                }
                            }
                            if let Some((si, ni, part)) = hit_node {
                                this.selected_node = Some((si, ni));
                                this.node_drag = Some(NodeDrag {
                                    path_idx,
                                    subpath: si,
                                    node: ni,
                                    part,
                                    stamp: this.files.history().stamp(),
                                    preview: None,
                                });
                                cx.notify();
                                return;
                            }
                        }
                        let hit_tol = this.canvas.camera().view_len_to_world(4.0);
                        if let Some(item @ VectorItem::Path(_)) =
                            vector_edit::hit_test(this.files.committed(), event.world, hit_tol)
                        {
                            this.set_single_selection(Some(item));
                            this.sync_inspector_inputs(window, cx);
                        } else {
                            this.selected_node = None;
                        }
                        cx.notify();
                    } else if this.node_drag.is_some() {
                        let stamp = this.files.history().stamp();
                        let mut finished = false;
                        let mut committed_next = None;
                        if let Some(d) = this.node_drag.as_mut() {
                            if event.kind == PointerKind::Cancel || d.stamp != stamp {
                                finished = true;
                            } else {
                                let mut next = this.files.committed().clone();
                                if let Some(mut outline) = vector_edit::item_path(&next, VectorItem::Path(d.path_idx)) {
                                    let changed = outline
                                        .edit_nodes(d.subpath, |nodes| match d.part {
                                            NodePart::Anchor => nodes.move_node(d.node, event.world),
                                            NodePart::HandleIn => nodes.move_handle(d.node, HandleSide::In, event.world),
                                            NodePart::HandleOut => nodes.move_handle(d.node, HandleSide::Out, event.world),
                                        })
                                        .unwrap_or(false);
                                    if changed && vector_edit::set_item_path(&mut next, VectorItem::Path(d.path_idx), &outline) {
                                        d.preview = Some(next);
                                    }
                                }
                                if event.kind == PointerKind::Up {
                                    committed_next = d.preview.take();
                                    finished = true;
                                }
                            }
                        }
                        if finished {
                            this.node_drag = None;
                        }
                        if let Some(next) = committed_next {
                            this.files.history_mut().push("edit-node", Actor::Human, next);
                            this.checkpoint(window, cx);
                        }
                        cx.notify();
                    }
                }
                ToolMode::Pen => {
                    if event.kind == PointerKind::Move {
                        this.pen_hover = Some(event.world);
                        cx.notify();
                    } else if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                        if event.clicks >= 2 && this.pen_points.len() >= 2 {
                            this.commit_pen_path(false, window, cx);
                            return;
                        }
                        let tol = this.canvas.camera().view_len_to_world(8.0);
                        if this.pen_points.len() >= 3 && this.pen_points[0].distance(event.world) <= tol {
                            this.commit_pen_path(true, window, cx);
                            return;
                        }
                        this.pen_points.push(event.world);
                        this.pen_hover = Some(event.world);
                        cx.notify();
                    }
                }
                ToolMode::Text => {
                    if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                        let mut next = this.files.committed().clone();
                        let item = vector_edit::add_text(&mut next, "Texto", event.world, 24.0);
                        if let VectorItem::Text(idx) = item
                            && let Some(t) = next.texts.get_mut(idx)
                        {
                            t.fill = this.active_fill.clone();
                        }
                        this.set_single_selection(Some(item));
                        this.tool = ToolMode::Select;
                        this.files.history_mut().push("add-text", Actor::Human, next);
                        this.sync_inspector_inputs(window, cx);
                        this.checkpoint(window, cx);
                        cx.notify();
                    }
                }
            })
            .on_key(|this, key, window, cx| {
                let step = if key.mods.shift { 10.0 } else { 1.0 };
                match key.key {
                    Key::Enter if this.tool == ToolMode::Pen && this.pen_points.len() >= 2 => {
                        this.commit_pen_path(false, window, cx);
                        true
                    }
                    Key::Escape if this.tool == ToolMode::Pen && !this.pen_points.is_empty() => {
                        this.pen_points.clear();
                        this.pen_hover = None;
                        cx.notify();
                        true
                    }
                    Key::Delete | Key::Backspace if this.tool == ToolMode::Node && this.selected_node.is_some() => {
                        this.delete_selected_node(window, cx);
                        true
                    }
                    Key::Delete | Key::Backspace if !this.selection.is_empty() => {
                        this.delete_selected_items(window, cx);
                        true
                    }
                    Key::Left if !this.selection.is_empty() => {
                        this.nudge_selected(Vec2::new(-step, 0.0), window, cx);
                        true
                    }
                    Key::Right if !this.selection.is_empty() => {
                        this.nudge_selected(Vec2::new(step, 0.0), window, cx);
                        true
                    }
                    Key::Up if !this.selection.is_empty() => {
                        this.nudge_selected(Vec2::new(0.0, -step), window, cx);
                        true
                    }
                    Key::Down if !this.selection.is_empty() => {
                        this.nudge_selected(Vec2::new(0.0, step), window, cx);
                        true
                    }
                    Key::Char('d') if key.mods.ctrl && !this.selection.is_empty() => {
                        this.duplicate_selected(window, cx);
                        true
                    }
                    Key::Char('v') if !key.mods.ctrl && !key.mods.alt => {
                        this.tool = ToolMode::Select;
                        this.clear_interactions();
                        cx.notify();
                        true
                    }
                    Key::Char('a') if !key.mods.ctrl && !key.mods.alt => {
                        this.tool = ToolMode::Node;
                        this.clear_interactions();
                        cx.notify();
                        true
                    }
                    Key::Char('p') if !key.mods.ctrl && !key.mods.alt => {
                        this.tool = ToolMode::Pen;
                        this.clear_interactions();
                        cx.notify();
                        true
                    }
                    Key::Char('t') if !key.mods.ctrl && !key.mods.alt => {
                        this.tool = ToolMode::Text;
                        this.clear_interactions();
                        cx.notify();
                        true
                    }
                    Key::Char('[') if !this.selection.is_empty() => {
                        this.reorder_selected(ZMove::Backward, window, cx);
                        true
                    }
                    Key::Char(']') if !this.selection.is_empty() => {
                        this.reorder_selected(ZMove::Forward, window, cx);
                        true
                    }
                    _ => false,
                }
            });

        let tool_bar = Segmented::new(
            "tool-mode",
            [t!("Selecionar"), t!("Nós"), t!("Caneta"), t!("Texto")],
            self.tool as usize,
        )
        .on_select(kit::adapt(cx.listener(|this, idx: &usize, _, cx| {
            this.tool = match *idx {
                1 => ToolMode::Node,
                2 => ToolMode::Pen,
                3 => ToolMode::Text,
                _ => ToolMode::Select,
            };
            this.clear_interactions();
            cx.notify();
        })));

        let backdrop_bar = Segmented::new(
            "backdrop-mode",
            [t!("Branco"), t!("Xadrez"), t!("Escuro")],
            self.backdrop as usize,
        )
        .on_select(kit::adapt(cx.listener(|this, idx: &usize, _, cx| {
            this.backdrop = match *idx {
                1 => Backdrop::Checker,
                2 => Backdrop::Dark,
                _ => Backdrop::White,
            };
            this.raster_key = None;
            cx.notify();
        })));

        let mode_strip = match self.tool {
            ToolMode::Node => Some(
                h_flex()
                    .gap(space::XS)
                    .child(Button::new("node-corner", t!("Canto")).compact().disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.set_selected_node_kind(NodeKind::Corner, window, cx))))
                    .child(Button::new("node-smooth", t!("Suave")).compact().disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.set_selected_node_kind(NodeKind::Smooth, window, cx))))
                    .child(Button::new("node-sym", t!("Simétrico")).compact().disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.set_selected_node_kind(NodeKind::Symmetric, window, cx))))
                    .child(Button::new("node-del", t!("Remover nó")).compact().icon(IconName::Trash).disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.delete_selected_node(window, cx))))
                    .into_any_element(),
            ),
            ToolMode::Pen if !self.pen_points.is_empty() => Some(
                h_flex()
                    .gap(space::XS)
                    .child(Button::new("pen-finish", t!("Concluir")).compact().kind(ButtonKind::Primary).icon(IconName::Check).disabled(self.pen_points.len() < 2).on_click(cx.listener(|this, _, window, cx| this.commit_pen_path(false, window, cx))))
                    .child(Button::new("pen-cancel", t!("Cancelar")).compact().icon(IconName::X).on_click(cx.listener(|this, _, _, cx| {
                        this.pen_points.clear();
                        this.pen_hover = None;
                        cx.notify();
                    })))
                    .into_any_element(),
            ),
            _ => None,
        };

        let cx_mid = doc.width * 0.5;
        let cy_mid = doc.height * 0.5;
        let shape_r = (doc.width.min(doc.height) * 0.22).max(16.0);

        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .child(
                h_flex()
                    .gap(space::XS)
                    .flex_wrap()
                    .items_center()
                    .child(tool_bar)
                    .child(Button::new("add-rect", t!("Retângulo")).compact().icon(IconName::Square).on_click(press(cx, Act::AddRect { x: cx_mid - shape_r, y: cy_mid - shape_r * 0.7, w: shape_r * 2.0, h: shape_r * 1.4, rx: 12. })))
                    .child(Button::new("add-circle", t!("Círculo")).compact().icon(IconName::Circle).on_click(press(cx, Act::AddCircle { cx_pos: cx_mid, cy_pos: cy_mid, r: shape_r })))
                    .child(Button::new("add-poly", t!("Polígono")).compact().on_click(press(cx, Act::AddPolygon { cx_pos: cx_mid, cy_pos: cy_mid, r: shape_r, sides: 6 })))
                    .child(Button::new("add-star", t!("Estrela")).compact().icon(IconName::Star).on_click(press(cx, Act::AddStar { cx_pos: cx_mid, cy_pos: cy_mid, outer_r: shape_r, inner_r: shape_r * 0.45, points: 5 })))
                    .child(Button::new("imp-ref", t!("Referência")).compact().icon(IconName::Image).on_click(cx.listener(|this, _, window, cx| this.pick_reference_image(window, cx))))
                    .child(backdrop_bar)
                    .child(Button::new("exp-svg", t!("Exportar SVG")).compact().kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.doc_export(1, window, cx))))
                    .child(Button::new("exp-png", "PNG").compact().on_click(cx.listener(|this, _, window, cx| this.doc_export(2, window, cx)))),
            )
            .when_some(mode_strip, |d, strip| d.child(strip))
            .child(div().flex_1().min_h_0().child(view))
            .child(
                h_flex()
                    .justify_between()
                    .child(canvas2d::readout(&self.canvas))
                    .child(canvas2d::zoom_bar(&self.canvas, |this: &mut Self| &mut this.canvas, |this| Some(board(this.files.committed())), cx)),
            )
            .into_any_element();

        let fill_swatches = h_flex()
            .gap(space::XXS)
            .flex_wrap()
            .children(NEUTRAL_SWATCHES.into_iter().enumerate().map(|(i, hex)| {
                let chosen = self.active_fill.eq_ignore_ascii_case(hex);
                let hex_str = hex.to_owned();
                div()
                    .id(("fill-n", i))
                    .size(px(20.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(kit::Palette::get(cx).border)
                    .when(hex != "none", |d| d.bg(accent_color(hex)))
                    .when(chosen, |d| d.border_2().border_color(kit::Palette::get(cx).text))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        this.apply_fill_value(hex_str.clone(), window, cx);
                    }))
            }))
            .children(Accent::ALL.into_iter().map(|acc| {
                let hex = acc.tokens(ThemeMode::Dark).solid.to_owned();
                let chosen = self.active_fill.eq_ignore_ascii_case(&hex);
                div()
                    .id(("fill", acc as usize))
                    .size(px(20.))
                    .rounded(px(5.))
                    .bg(accent_color(&hex))
                    .when(chosen, |d| d.border_2().border_color(kit::Palette::get(cx).text))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        this.apply_fill_value(hex.clone(), window, cx);
                    }))
            }));

        let stroke_swatches = h_flex()
            .gap(space::XXS)
            .flex_wrap()
            .children(NEUTRAL_SWATCHES.into_iter().enumerate().map(|(i, hex)| {
                let chosen = self.active_stroke.eq_ignore_ascii_case(hex);
                let hex_str = hex.to_owned();
                div()
                    .id(("stroke-n", i))
                    .size(px(20.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(kit::Palette::get(cx).border)
                    .when(hex != "none", |d| d.bg(accent_color(hex)))
                    .when(chosen, |d| d.border_2().border_color(kit::Palette::get(cx).text))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        this.apply_stroke_value(hex_str.clone(), window, cx);
                    }))
            }))
            .children(Accent::ALL.into_iter().map(|acc| {
                let hex = acc.tokens(ThemeMode::Dark).solid.to_owned();
                let chosen = self.active_stroke.eq_ignore_ascii_case(&hex);
                div()
                    .id(("stroke", acc as usize))
                    .size(px(20.))
                    .rounded(px(5.))
                    .bg(accent_color(&hex))
                    .when(chosen, |d| d.border_2().border_color(kit::Palette::get(cx).text))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| {
                        this.apply_stroke_value(hex.clone(), window, cx);
                    }))
            }));

        let primary = self.primary_selection();
        let (opacity, visible, locked) = match primary {
            Some(VectorItem::Image(i)) => doc.images.get(i).map(|im| (im.opacity, im.visible, im.locked)).unwrap_or((1.0, true, false)),
            Some(VectorItem::Path(i)) => doc.paths.get(i).map(|p| (p.opacity, p.visible, p.locked)).unwrap_or((1.0, true, false)),
            Some(VectorItem::Text(i)) => doc.texts.get(i).map(|t| (t.opacity, t.visible, t.locked)).unwrap_or((1.0, true, false)),
            None => (1.0, true, false),
        };
        let sel_bbox = vector_edit::selection_bbox(&doc, &self.selection);
        let path_info = match primary {
            Some(VectorItem::Path(i)) => doc.paths.get(i).map(|p| (p.stroke_width, p.fill_rule)),
            _ => None,
        };
        let text_info = match primary {
            Some(VectorItem::Text(i)) => doc.texts.get(i).map(|t| (t.font_size, t.anchor)),
            _ => None,
        };
        let image_info = match primary {
            Some(VectorItem::Image(i)) => doc.images.get(i).map(|im| (i, im.reference)),
            _ => None,
        };

        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Prancheta"), cx))
            .child(property_row("gl-sz", t!("Tamanho"), format!("{} × {}", doc.width, doc.height), cx))
            .child(
                h_flex()
                    .gap(space::XXS)
                    .flex_wrap()
                    .child(Button::new("ab-256", "256").compact().on_click(press(cx, Act::SetArtboard { width: 256.0, height: 256.0 })))
                    .child(Button::new("ab-512", "512").compact().on_click(press(cx, Act::SetArtboard { width: 512.0, height: 512.0 })))
                    .child(Button::new("ab-1024", "1024").compact().on_click(press(cx, Act::SetArtboard { width: 1024.0, height: 1024.0 })))
                    .child(Button::new("ab-hd", "1920×1080").compact().on_click(press(cx, Act::SetArtboard { width: 1920.0, height: 1080.0 }))),
            )
            .child(property_row("gl-cnt", t!("Camadas"), format!("{total_layers}"), cx))
            .child(section_label(t!("Preenchimento"), cx))
            .child(text_input(&self.fill_input, cx))
            .child(fill_swatches)
            .when_some(primary, |d, _item| {
                d.child(section_label(t!("Nome"), cx))
                    .child(text_input(&self.name_input, cx))
                    .when_some(sel_bbox, |d, b| {
                        d.child(property_row(
                            "gl-box",
                            t!("Posição"),
                            format!("{:.0},{:.0} · {:.0}×{:.0}", b.min.x, b.min.y, b.width(), b.height()),
                            cx,
                        ))
                        .child(
                            h_flex()
                                .gap(space::XXS)
                                .flex_wrap()
                                .child(Button::new("tr-fh", "Flip H").compact().on_click(cx.listener(|this, _, window, cx| this.quick_transform_selected(None, true, false, window, cx))))
                                .child(Button::new("tr-fv", "Flip V").compact().on_click(cx.listener(|this, _, window, cx| this.quick_transform_selected(None, false, true, window, cx))))
                                .child(Button::new("tr-rl", "-15°").compact().on_click(cx.listener(|this, _, window, cx| this.quick_transform_selected(Some(-15.0), false, false, window, cx))))
                                .child(Button::new("tr-rr", "+15°").compact().on_click(cx.listener(|this, _, window, cx| this.quick_transform_selected(Some(15.0), false, false, window, cx))))
                                .child(Button::new("tr-r90", "+90°").compact().on_click(cx.listener(|this, _, window, cx| this.quick_transform_selected(Some(90.0), false, false, window, cx)))),
                        )
                    })
                    .when_some(path_info, |d, (sw, fr)| {
                        d.child(section_label(t!("Contorno"), cx))
                            .child(text_input(&self.stroke_input, cx))
                            .child(stroke_swatches)
                            .child(
                                h_flex()
                                    .gap(space::XS)
                                    .justify_between()
                                    .items_center()
                                    .child(Button::new("sw-dec", "-").compact().on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(VectorItem::Path(i)) = this.primary_selection() {
                                            let mut next = this.files.committed().clone();
                                            if let Some(p) = next.paths.get_mut(i)
                                                && !p.locked
                                            {
                                                p.stroke_width = (p.stroke_width - 0.5).max(0.0);
                                                this.files.history_mut().push("stroke-width", Actor::Human, next);
                                                this.checkpoint(window, cx);
                                                cx.notify();
                                            }
                                        }
                                    })))
                                    .child(format!("{sw:.1} px"))
                                    .child(Button::new("sw-inc", "+").compact().on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(VectorItem::Path(i)) = this.primary_selection() {
                                            let mut next = this.files.committed().clone();
                                            if let Some(p) = next.paths.get_mut(i)
                                                && !p.locked
                                            {
                                                p.stroke_width = (p.stroke_width + 0.5).min(64.0);
                                                this.files.history_mut().push("stroke-width", Actor::Human, next);
                                                this.checkpoint(window, cx);
                                                cx.notify();
                                            }
                                        }
                                    }))),
                            )
                            .child(
                                Segmented::new("fill-rule", ["NonZero", "EvenOdd"], usize::from(fr == FillRule::EvenOdd))
                                    .on_select(kit::adapt(cx.listener(|this, idx: &usize, window, cx| {
                                        if let Some(VectorItem::Path(i)) = this.primary_selection() {
                                            let mut next = this.files.committed().clone();
                                            if let Some(p) = next.paths.get_mut(i)
                                                && !p.locked
                                            {
                                                p.fill_rule = if *idx == 1 { FillRule::EvenOdd } else { FillRule::NonZero };
                                                this.files.history_mut().push("fill-rule", Actor::Human, next);
                                                this.checkpoint(window, cx);
                                                cx.notify();
                                            }
                                        }
                                    }))),
                            )
                    })
                    .when_some(text_info, |d, (fs, anchor)| {
                        d.child(section_label(t!("Texto"), cx))
                            .child(text_input(&self.text_input, cx))
                            .child(
                                h_flex()
                                    .gap(space::XS)
                                    .justify_between()
                                    .items_center()
                                    .child(Button::new("fs-dec", "-").compact().on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(VectorItem::Text(i)) = this.primary_selection() {
                                            let mut next = this.files.committed().clone();
                                            if let Some(t) = next.texts.get_mut(i)
                                                && !t.locked
                                            {
                                                t.font_size = (t.font_size - 2.0).max(4.0);
                                                this.files.history_mut().push("font-size", Actor::Human, next);
                                                this.checkpoint(window, cx);
                                                cx.notify();
                                            }
                                        }
                                    })))
                                    .child(format!("{fs:.0} px"))
                                    .child(Button::new("fs-inc", "+").compact().on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(VectorItem::Text(i)) = this.primary_selection() {
                                            let mut next = this.files.committed().clone();
                                            if let Some(t) = next.texts.get_mut(i)
                                                && !t.locked
                                            {
                                                t.font_size = (t.font_size + 2.0).min(256.0);
                                                this.files.history_mut().push("font-size", Actor::Human, next);
                                                this.checkpoint(window, cx);
                                                cx.notify();
                                            }
                                        }
                                    }))),
                            )
                            .child(
                                Segmented::new(
                                    "txt-anchor",
                                    ["L", "C", "R"],
                                    match anchor {
                                        TextAnchor::Start => 0,
                                        TextAnchor::Middle => 1,
                                        TextAnchor::End => 2,
                                    },
                                )
                                .on_select(kit::adapt(cx.listener(|this, idx: &usize, window, cx| {
                                    if let Some(VectorItem::Text(i)) = this.primary_selection() {
                                        let mut next = this.files.committed().clone();
                                        if let Some(t) = next.texts.get_mut(i)
                                            && !t.locked
                                        {
                                            t.anchor = match *idx {
                                                1 => TextAnchor::Middle,
                                                2 => TextAnchor::End,
                                                _ => TextAnchor::Start,
                                            };
                                            this.files.history_mut().push("text-anchor", Actor::Human, next);
                                            this.checkpoint(window, cx);
                                            cx.notify();
                                        }
                                    }
                                }))),
                            )
                    })
                    .when_some(image_info, |d, (idx, is_ref)| {
                        d.child(
                            Switch::new("ref-sw", t!("Referência"), is_ref).on_change(kit::adapt(cx.listener(
                                move |this, on: &bool, window, cx| {
                                    let mut next = this.files.committed().clone();
                                    if let Some(im) = next.images.get_mut(idx) {
                                        im.reference = *on;
                                        this.files.history_mut().push("toggle-reference", Actor::Human, next);
                                        this.checkpoint(window, cx);
                                        cx.notify();
                                    }
                                },
                            ))),
                        )
                        .child(Button::new("fit-img", t!("Ajustar à prancheta")).compact().on_click(cx.listener(move |this, _, window, cx| {
                            let mut next = this.files.committed().clone();
                            let (aw, ah) = (next.width, next.height);
                            if let Some(im) = next.images.get_mut(idx) {
                                im.x = 0.0;
                                im.y = 0.0;
                                im.width = aw;
                                im.height = ah;
                                this.files.history_mut().push("fit-image", Actor::Human, next);
                                this.checkpoint(window, cx);
                                cx.notify();
                            }
                        })))
                    })
                    .child(property_row("op-row", t!("Opacidade"), format!("{}%", (opacity * 100.0).round() as i32), cx))
                    .child(
                        Slider::new("op-slider", t!("Opacidade"), opacity).on_change(kit::adapt(cx.listener(
                            |this, val: &f32, window, cx| {
                                if let Some(item) = this.primary_selection() {
                                    let mut next = this.files.committed().clone();
                                    let v = val.clamp(0.0, 1.0);
                                    let changed = match item {
                                        VectorItem::Image(i) => next.images.get_mut(i).is_some_and(|im| {
                                            if !im.locked && (im.opacity - v).abs() > 0.005 {
                                                im.opacity = v;
                                                true
                                            } else {
                                                false
                                            }
                                        }),
                                        VectorItem::Path(i) => next.paths.get_mut(i).is_some_and(|p| {
                                            if !p.locked && (p.opacity - v).abs() > 0.005 {
                                                p.opacity = v;
                                                true
                                            } else {
                                                false
                                            }
                                        }),
                                        VectorItem::Text(i) => next.texts.get_mut(i).is_some_and(|t| {
                                            if !t.locked && (t.opacity - v).abs() > 0.005 {
                                                t.opacity = v;
                                                true
                                            } else {
                                                false
                                            }
                                        }),
                                    };
                                    if changed {
                                        this.files.history_mut().push("set-opacity", Actor::Human, next);
                                        this.checkpoint(window, cx);
                                        cx.notify();
                                    }
                                }
                            },
                        ))),
                    )
                    .child(
                        Switch::new("vis-sw", t!("Visível"), visible).on_change(kit::adapt(cx.listener(
                            |this, on: &bool, window, cx| {
                                if let Some(item) = this.primary_selection() {
                                    let mut next = this.files.committed().clone();
                                    match item {
                                        VectorItem::Image(i) => if let Some(im) = next.images.get_mut(i) { im.visible = *on; },
                                        VectorItem::Path(i) => if let Some(p) = next.paths.get_mut(i) { p.visible = *on; },
                                        VectorItem::Text(i) => if let Some(t) = next.texts.get_mut(i) { t.visible = *on; },
                                    }
                                    this.files.history_mut().push("toggle-visible", Actor::Human, next);
                                    this.checkpoint(window, cx);
                                    cx.notify();
                                }
                            },
                        ))),
                    )
                    .child(
                        Switch::new("lock-sw", t!("Travado"), locked).on_change(kit::adapt(cx.listener(
                            |this, on: &bool, window, cx| {
                                if let Some(item) = this.primary_selection() {
                                    let mut next = this.files.committed().clone();
                                    match item {
                                        VectorItem::Image(i) => if let Some(im) = next.images.get_mut(i) { im.locked = *on; },
                                        VectorItem::Path(i) => if let Some(p) = next.paths.get_mut(i) { p.locked = *on; },
                                        VectorItem::Text(i) => if let Some(t) = next.texts.get_mut(i) { t.locked = *on; },
                                    }
                                    this.files.history_mut().push("toggle-lock", Actor::Human, next);
                                    this.checkpoint(window, cx);
                                    cx.notify();
                                }
                            },
                        ))),
                    )
                    .child(section_label(t!("Ordem"), cx))
                    .child(
                        h_flex()
                            .gap(space::XXS)
                            .child(Button::new("z-back", "≪").compact().on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::ToBack, window, cx))))
                            .child(Button::new("z-down", "↓").compact().on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::Backward, window, cx))))
                            .child(Button::new("z-up", "↑").compact().on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::Forward, window, cx))))
                            .child(Button::new("z-front", "≫").compact().on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::ToFront, window, cx)))),
                    )
                    .child(section_label(t!("Alinhar"), cx))
                    .child(
                        h_flex()
                            .gap(space::XXS)
                            .flex_wrap()
                            .child(Button::new("al-l", "L").compact().on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Left, window, cx))))
                            .child(Button::new("al-c", "C").compact().on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Center, window, cx))))
                            .child(Button::new("al-r", "R").compact().on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Right, window, cx))))
                            .child(Button::new("al-t", "T").compact().on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Top, window, cx))))
                            .child(Button::new("al-m", "M").compact().on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Middle, window, cx))))
                            .child(Button::new("al-b", "B").compact().on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Bottom, window, cx))))
                            .child(Button::new("dist-h", "↔").compact().disabled(self.selection.len() < 3).on_click(cx.listener(|this, _, window, cx| this.distribute_selected(DistributeMode::GapsHorizontal, window, cx))))
                            .child(Button::new("dist-v", "↕").compact().disabled(self.selection.len() < 3).on_click(cx.listener(|this, _, window, cx| this.distribute_selected(DistributeMode::GapsVertical, window, cx)))),
                    )
                    .child(
                        h_flex()
                            .gap(space::XS)
                            .child(Button::new("dup-item", t!("Duplicar")).compact().icon(IconName::Copy).on_click(cx.listener(|this, _, window, cx| this.duplicate_selected(window, cx))))
                            .child(Button::new("rm-item", t!("Remover camada")).compact().kind(ButtonKind::Danger).on_click(cx.listener(|this, _, window, cx| this.delete_selected_items(window, cx)))),
                    )
            })
            .into_any_element();

        let status = format!(
            "{} × {} · {} {} · {} {}",
            doc.width,
            doc.height,
            total_layers,
            t!("Camadas"),
            doc.gradients.len(),
            t!("Gradientes")
        );
        let content = workspace_shell_full(AppId::Glifora, header, left, canvas, right, status, cx);
        self.document_window(content, Act::Undo, Act::Redo, window, cx)
    }
}

fn main() {
    suite::run::<GliforaApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_file_round_trip() {
        let doc = <GliforaApp as DocApp>::Doc::default();
        let format = &GliforaApp::FORMATS[0];
        let bytes = format.encode.unwrap()(&doc).unwrap();
        assert_eq!(format.decode.unwrap()(&bytes).unwrap(), doc);
        assert!(format.decode.unwrap()(b"{").is_err());
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<GliforaApp>().check)().unwrap();
    }
}
