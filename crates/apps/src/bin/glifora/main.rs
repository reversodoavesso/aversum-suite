//! Glifora Vector: vector illustration, UI/HUD, icons and typography.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use apps::canvas2d::{self, Align, Canvas2D, HandleState, Key, Label, PointerButton, PointerKind, Stroke};
use apps::creative::{
    Header, accent_color, property_row,
    recovery::{Draft, DraftApp},
    workspace_shell_full, DocApp, DocFiles, DocSession, Format,
};
use creative::vector_edit::{
    self, Affine2, AlignMode, HandleSide, NodeKind, NodePart, NodePath, PathData, TextAnchor,
    VectorItem, ZMove,
};
use creative::{
    Accent, Actor, AppId, History, Rect2, StudioProject, ThemeMode, Vec2, VectorDoc, VectorPath,
    circle_path, rect_path, regular_polygon_path,
};
use gpui::{InteractiveElement, Subscription};
use kit::{InputEvent, InputState, Segmented, Slider, Switch, text_field, text_input};
use suite::prelude::*;

mod raster;

fn board(doc: &VectorDoc) -> Rect2 {
    Rect2::from_points(Vec2::ZERO, Vec2::new(doc.width, doc.height))
}

fn paint(css: &str, opacity: f32) -> Option<gpui::Hsla> {
    let c = vector_edit::parse_color(css)?;
    let alpha = (c.a as f32 * opacity.clamp(0., 1.)).round() as u8;
    Some(gpui::rgba(u32::from_be_bytes([c.r, c.g, c.b, alpha])).into())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ToolMode {
    #[default]
    Select,
    Node,
    Pen,
    Text,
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

acts! {
    OpenProject { path: String },
    AddRect { x: f32, y: f32, w: f32, h: f32, rx: f32 },
    AddCircle { cx_pos: f32, cy_pos: f32, r: f32 },
    AddPolygon { cx_pos: f32, cy_pos: f32, r: f32, sides: usize },
    AddPath { d: String, fill: String, stroke: String },
    SelectPath { index: usize },
    RemovePath { index: usize },
    SetArtboard { width: f32, height: f32 },
    ExportSvg,
    Undo,
    Redo,
}

struct GliforaApp {
    canvas: Canvas2D,
    tool: ToolMode,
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
    text_input: Entity<InputState>,
    syncing_text: bool,
    _text_sub: Subscription,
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
            VectorItem::Text(_) => None,
        });
    }

    fn sync_text_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = match self.primary_selection() {
            Some(VectorItem::Text(i)) => self.files.committed().texts.get(i).map(|t| t.text.clone()).unwrap_or_default(),
            _ => String::new(),
        };
        self.syncing_text = true;
        self.text_input.update(cx, |s, cx| s.set_value(value, window, cx));
        self.syncing_text = false;
    }

    fn clear_interactions(&mut self) {
        self.move_drag = None;
        self.resize_drag = None;
        self.node_drag = None;
        self.pen_points.clear();
        self.pen_hover = None;
    }

    fn push_shape(&mut self, d: String, stroke: &str) {
        let mut next = self.files.committed().clone();
        let id = vector_edit::unique_id(&next, "path");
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

    fn duplicate_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let mut next = self.files.committed().clone();
        let mut created = Vec::new();
        let items = self.selection.clone();
        // Duplicate in reverse order so earlier indices remain valid.
        let mut sorted = items;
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
            self.sync_text_input(window, cx);
            self.checkpoint(window, cx);
            cx.notify();
        }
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
        self.sync_text_input(window, cx);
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
        self.canvas.fit(board(self.files.committed()));
    }
}

impl Part for GliforaApp {
    type Act = Act;
    const INFO: Info = Info::app("glifora", "Glifora Vector", IconName::PenTool, Group::Apps, 1140., 740.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::change("add-rect", "Adds a rounded rectangle").with(r#"{"x":24.0,"y":24.0,"w":96.0,"h":64.0,"rx":8.0}"#),
            Command::change("add-circle", "Adds a circle").with(r#"{"cx_pos":128.0,"cy_pos":128.0,"r":48.0}"#),
            Command::change("add-polygon", "Adds a regular polygon").with(r#"{"cx_pos":128.0,"cy_pos":128.0,"r":52.0,"sides":6}"#),
            Command::change("add-path", "Adds a vector path to the artboard").with(r##"{"d":"M0 0h32v32H0z","fill":"#22d3ee","stroke":"none"}"##),
            Command::read("select-path", "Selects a vector layer by index").with(r#"{"index":0}"#),
            Command::destructive("remove-path", "Removes a vector layer by index", m!("A camada vetorial será removida.")).with(r#"{"index":0}"#),
            Command::change("set-artboard", "Resizes the artboard").with(r#"{"width":512.0,"height":512.0}"#),
            Command::read("export-svg", "Exports the artboard as standalone SVG"),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let doc = VectorDoc::default();
        let mut canvas = Canvas2D::new(1., false).with_grid(1., 4).with_unit("px");
        canvas.fit(board(&doc));
        let text_input = text_field("", window, cx);
        let text_sub = cx.subscribe_in(&text_input, window, |this: &mut Self, state, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Change) && !this.syncing_text {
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
        Self {
            canvas,
            tool: ToolMode::Select,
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
            active_fill: Accent::Primary.tokens(ThemeMode::Dark).solid.to_owned(),
            active_stroke: "none".into(),
            text_input,
            syncing_text: false,
            _text_sub: text_sub,
        }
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

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !self.recovery.ready() && !matches!(&act, Act::OpenProject { .. }) {
            return Err(Refusal::Failed(t!("Abrindo").into()));
        }
        match act {
            Act::OpenProject { path } => return self.restore(Some(path.into()), cx),
            Act::AddRect { x, y, w, h, rx } => self.push_shape(rect_path(x, y, w, h, rx), "none"),
            Act::AddCircle { cx_pos, cy_pos, r } => self.push_shape(circle_path(cx_pos, cy_pos, r), "none"),
            Act::AddPolygon { cx_pos, cy_pos, r, sides } => self.push_shape(regular_polygon_path(cx_pos, cy_pos, r, sides), "none"),
            Act::AddPath { d, fill, stroke } => {
                if d.trim().is_empty() || vector_edit::parse_path(&d).is_err() {
                    return Err(Refusal::Wrong("invalid SVG path data".into()));
                }
                let mut next = self.files.committed().clone();
                let id = vector_edit::unique_id(&next, "path");
                next.paths.push(VectorPath { id, d, fill, stroke, stroke_width: 1.5, ..VectorPath::default() });
                let idx = next.paths.len() - 1;
                self.set_single_selection(Some(VectorItem::Path(idx)));
                self.files.history_mut().push("add-path", Actor::Human, next);
            }
            Act::SelectPath { index } => {
                if index < self.files.committed().paths.len() {
                    self.set_single_selection(Some(VectorItem::Path(index)));
                    self.sync_text_input(window, cx);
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
                self.sync_text_input(window, cx);
            }
            Act::SetArtboard { width, height } => {
                if width < 16.0 || height < 16.0 {
                    return Err(Refusal::Wrong("artboard dimensions must be >= 16".into()));
                }
                let mut next = self.files.committed().clone();
                next.width = width;
                next.height = height;
                self.canvas.fit(board(&next));
                self.files.history_mut().push("set-artboard", Actor::Human, next);
            }
            Act::ExportSvg => {
                return Ok(serde_json::json!({ "svg": self.files.committed().to_svg() }));
            }
            Act::Undo => {
                let _ = self.files.undo();
                self.set_single_selection(None);
                self.clear_interactions();
                self.sync_text_input(window, cx);
            }
            Act::Redo => {
                let _ = self.files.redo();
                self.set_single_selection(None);
                self.clear_interactions();
                self.sync_text_input(window, cx);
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
        let project_label = self.project.as_ref().map(|p| p.manifest.name.as_str()).unwrap_or(t!("Sem projeto"));
        let dirty = self.project.as_ref().map_or(0, StudioProject::dirty_count);
        let header = Header::new(AppId::Glifora)
            .files(&self.files)
            .project(Some(project_label.to_owned()))
            .pending(dirty)
            .render(cx);
        let header = self.version_header(header, cx);
        let doc = self.files.committed();
        let total_layers = doc.paths.len() + doc.texts.len();

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(section_label(t!("Camadas"), cx))
            .children(doc.paths.iter().enumerate().map(|(i, path)| {
                let mut sub = path.fill.clone();
                if !path.visible {
                    sub.push_str(" · oculto");
                }
                if path.locked {
                    sub.push_str(" · travado");
                }
                ListRow::new(("p", i), path.id.clone())
                    .subtitle(sub)
                    .selected(self.selection.contains(&VectorItem::Path(i)))
                    .on_click(press(cx, Act::SelectPath { index: i }))
            }))
            .children(doc.texts.iter().enumerate().map(|(i, text)| {
                let mut sub = text.text.clone();
                if !text.visible {
                    sub.push_str(" · oculto");
                }
                if text.locked {
                    sub.push_str(" · travado");
                }
                ListRow::new(("t", i), text.id.clone())
                    .icon(IconName::Type)
                    .subtitle(sub)
                    .selected(self.selection.contains(&VectorItem::Text(i)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_single_selection(Some(VectorItem::Text(i)));
                        this.sync_text_input(window, cx);
                        cx.notify();
                    }))
            }))
            .into_any_element();

        let view = self.canvas
            .element("canvas", |this: &mut Self| &mut this.canvas, cx)
            .content(|this, p| {
                let doc = this.displayed_doc();
                p.rect(board(doc), Some(gpui::white()), None);
                for layer in &doc.paths {
                    if !layer.visible {
                        continue;
                    }
                    let Ok(path) = vector_edit::parse_path(&layer.d) else { continue };
                    let stroke = paint(&layer.stroke, layer.opacity)
                        .filter(|_| layer.stroke_width > 0.)
                        .map(|color| Stroke::new(color, layer.stroke_width * p.zoom()));
                    p.path(&path, paint(&layer.fill, layer.opacity), layer.fill_rule, stroke);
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
            .on_pointer(|this, event, window, cx| {
                match this.tool {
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
                            this.sync_text_input(window, cx);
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
                            // Allow clicking another path while in Node mode.
                            let hit_tol = this.canvas.camera().view_len_to_world(4.0);
                            if let Some(item @ VectorItem::Path(_)) =
                                vector_edit::hit_test(this.files.committed(), event.world, hit_tol)
                            {
                                this.set_single_selection(Some(item));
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
                            this.sync_text_input(window, cx);
                            this.checkpoint(window, cx);
                            cx.notify();
                        }
                    }
                }
            })
            .on_key(|this, key, window, cx| match key.key {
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
                _ => false,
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

        let mode_strip = match self.tool {
            ToolMode::Node => Some(
                h_flex()
                    .gap(space::XS)
                    .child(Button::new("node-corner", t!("Canto")).disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.set_selected_node_kind(NodeKind::Corner, window, cx))))
                    .child(Button::new("node-smooth", t!("Suave")).disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.set_selected_node_kind(NodeKind::Smooth, window, cx))))
                    .child(Button::new("node-sym", t!("Simétrico")).disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.set_selected_node_kind(NodeKind::Symmetric, window, cx))))
                    .child(Button::new("node-del", t!("Remover nó")).icon(IconName::Trash).disabled(self.selected_node.is_none()).on_click(cx.listener(|this, _, window, cx| this.delete_selected_node(window, cx))))
                    .into_any_element(),
            ),
            ToolMode::Pen if !self.pen_points.is_empty() => Some(
                h_flex()
                    .gap(space::XS)
                    .child(Button::new("pen-finish", t!("Concluir")).kind(ButtonKind::Primary).icon(IconName::Check).disabled(self.pen_points.len() < 2).on_click(cx.listener(|this, _, window, cx| this.commit_pen_path(false, window, cx))))
                    .child(Button::new("pen-cancel", t!("Cancelar")).icon(IconName::X).on_click(cx.listener(|this, _, _, cx| {
                        this.pen_points.clear();
                        this.pen_hover = None;
                        cx.notify();
                    })))
                    .into_any_element(),
            ),
            _ => None,
        };

        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::MD)
            .child(
                h_flex()
                    .gap(space::XS)
                    .flex_wrap()
                    .child(tool_bar)
                    .child(Button::new("add-rect", t!("Retângulo")).icon(IconName::Square).on_click(press(cx, Act::AddRect { x: 40., y: 40., w: 120., h: 80., rx: 12. })))
                    .child(Button::new("add-circle", t!("Círculo")).icon(IconName::Circle).on_click(press(cx, Act::AddCircle { cx_pos: 128., cy_pos: 128., r: 56. })))
                    .child(Button::new("add-poly", t!("Polígono")).on_click(press(cx, Act::AddPolygon { cx_pos: 128., cy_pos: 128., r: 60., sides: 6 })))
                    .child(Button::new("undo", t!("Desfazer")).disabled(!self.files.can_undo()).on_click(press(cx, Act::Undo)))
                    .child(Button::new("redo", t!("Refazer")).disabled(!self.files.can_redo()).on_click(press(cx, Act::Redo)))
                    .child(Button::new("exp", t!("Exportar SVG")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.doc_export(1, window, cx)))),
            )
            .when_some(mode_strip, |d, strip| d.child(strip))
            .child(section_label(t!("Prévia SVG"), cx))
            .child(div().flex_1().min_h_0().child(view))
            .child(
                h_flex()
                    .justify_between()
                    .child(canvas2d::readout(&self.canvas))
                    .child(canvas2d::zoom_bar(&self.canvas, |this: &mut Self| &mut this.canvas, |this| Some(board(this.files.committed())), cx)),
            )
            .into_any_element();

        let fill_palette = h_flex().gap(space::XS).children(Accent::ALL.into_iter().map(|acc| {
            let hex = acc.tokens(ThemeMode::Dark).solid.to_owned();
            let chosen = self.active_fill == hex;
            div()
                .id(("fill", acc as usize))
                .size(px(22.))
                .rounded(px(6.))
                .bg(accent_color(&hex))
                .when(chosen, |d| d.border_2().border_color(kit::Palette::get(cx).text))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.active_fill = hex.clone();
                        if !this.selection.is_empty() {
                            let mut next = this.files.committed().clone();
                            let mut changed = false;
                            for item in &this.selection {
                                match *item {
                                    VectorItem::Path(i) => {
                                        if let Some(p) = next.paths.get_mut(i)
                                            && !p.locked
                                            && p.fill != hex
                                        {
                                            p.fill = hex.clone();
                                            changed = true;
                                        }
                                    }
                                    VectorItem::Text(i) => {
                                        if let Some(t) = next.texts.get_mut(i)
                                            && !t.locked
                                            && t.fill != hex
                                        {
                                            t.fill = hex.clone();
                                            changed = true;
                                        }
                                    }
                                }
                            }
                            if changed {
                                this.files.history_mut().push("set-fill", Actor::Human, next);
                                this.checkpoint(window, cx);
                            }
                        }
                        cx.notify();
                    }),
                )
        }));

        let stroke_palette = h_flex()
            .gap(space::XS)
            .child(
                div()
                    .id(("stroke-none", 0usize))
                    .size(px(22.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(kit::Palette::get(cx).border)
                    .when(self.active_stroke == "none", |d| d.border_2().border_color(kit::Palette::get(cx).text))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.active_stroke = "none".into();
                            if let Some(VectorItem::Path(i)) = this.primary_selection() {
                                let mut next = this.files.committed().clone();
                                if let Some(p) = next.paths.get_mut(i)
                                    && !p.locked
                                    && p.stroke != "none"
                                {
                                    p.stroke = "none".into();
                                    this.files.history_mut().push("set-stroke", Actor::Human, next);
                                    this.checkpoint(window, cx);
                                }
                            }
                            cx.notify();
                        }),
                    ),
            )
            .children(Accent::ALL.into_iter().map(|acc| {
                let hex = acc.tokens(ThemeMode::Dark).solid.to_owned();
                let chosen = self.active_stroke == hex;
                div()
                    .id(("stroke", acc as usize))
                    .size(px(22.))
                    .rounded(px(6.))
                    .bg(accent_color(&hex))
                    .when(chosen, |d| d.border_2().border_color(kit::Palette::get(cx).text))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.active_stroke = hex.clone();
                            if let Some(VectorItem::Path(i)) = this.primary_selection() {
                                let mut next = this.files.committed().clone();
                                if let Some(p) = next.paths.get_mut(i)
                                    && !p.locked
                                    && p.stroke != hex
                                {
                                    p.stroke = hex.clone();
                                    if p.stroke_width <= 0.0 {
                                        p.stroke_width = 1.5;
                                    }
                                    this.files.history_mut().push("set-stroke", Actor::Human, next);
                                    this.checkpoint(window, cx);
                                }
                            }
                            cx.notify();
                        }),
                    )
            }));

        let primary = self.primary_selection();
        let (opacity, visible, locked) = match primary {
            Some(VectorItem::Path(i)) => doc.paths.get(i).map(|p| (p.opacity, p.visible, p.locked)).unwrap_or((1.0, true, false)),
            Some(VectorItem::Text(i)) => doc.texts.get(i).map(|t| (t.opacity, t.visible, t.locked)).unwrap_or((1.0, true, false)),
            None => (1.0, true, false),
        };
        let stroke_width = match primary {
            Some(VectorItem::Path(i)) => doc.paths.get(i).map(|p| p.stroke_width),
            _ => None,
        };
        let font_size = match primary {
            Some(VectorItem::Text(i)) => doc.texts.get(i).map(|t| t.font_size),
            _ => None,
        };

        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Prancheta"), cx))
            .child(property_row("gl-sz", t!("Tamanho"), format!("{} × {}", doc.width, doc.height), cx))
            .child(property_row("gl-cnt", t!("Camadas"), format!("{total_layers}"), cx))
            .child(section_label(t!("Preenchimento"), cx))
            .child(fill_palette)
            .when_some(primary, |d, item| {
                let d = d
                    .child(section_label(t!("Contorno"), cx))
                    .child(stroke_palette)
                    .when_some(stroke_width, |d, sw| {
                        d.child(
                            h_flex()
                                .gap(space::XS)
                                .justify_between()
                                .child(Button::new("sw-dec", "-").on_click(cx.listener(|this, _, window, cx| {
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
                                .child(Button::new("sw-inc", "+").on_click(cx.listener(|this, _, window, cx| {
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
                    })
                    .when_some(font_size, |d, fs| {
                        d.child(section_label(t!("Texto"), cx))
                            .child(text_input(&self.text_input, cx))
                            .child(
                                h_flex()
                                    .gap(space::XS)
                                    .justify_between()
                                    .child(Button::new("fs-dec", "-").on_click(cx.listener(|this, _, window, cx| {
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
                                    .child(Button::new("fs-inc", "+").on_click(cx.listener(|this, _, window, cx| {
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
                    })
                    .child(section_label(t!("Opacidade"), cx))
                    .child(
                        Slider::new("op-slider", t!("Opacidade"), opacity).on_change(kit::adapt(cx.listener(
                            |this, val: &f32, window, cx| {
                                if let Some(item) = this.primary_selection() {
                                    let mut next = this.files.committed().clone();
                                    let v = val.clamp(0.0, 1.0);
                                    let changed = match item {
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
                                        VectorItem::Path(i) => {
                                            if let Some(p) = next.paths.get_mut(i) {
                                                p.visible = *on;
                                            }
                                        }
                                        VectorItem::Text(i) => {
                                            if let Some(t) = next.texts.get_mut(i) {
                                                t.visible = *on;
                                            }
                                        }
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
                                        VectorItem::Path(i) => {
                                            if let Some(p) = next.paths.get_mut(i) {
                                                p.locked = *on;
                                            }
                                        }
                                        VectorItem::Text(i) => {
                                            if let Some(t) = next.texts.get_mut(i) {
                                                t.locked = *on;
                                            }
                                        }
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
                            .gap(space::XS)
                            .child(Button::new("z-back", "≪").on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::ToBack, window, cx))))
                            .child(Button::new("z-down", "↓").on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::Backward, window, cx))))
                            .child(Button::new("z-up", "↑").on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::Forward, window, cx))))
                            .child(Button::new("z-front", "≫").on_click(cx.listener(|this, _, window, cx| this.reorder_selected(ZMove::ToFront, window, cx)))),
                    )
                    .child(section_label(t!("Alinhar"), cx))
                    .child(
                        h_flex()
                            .gap(space::XS)
                            .child(Button::new("al-l", "L").on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Left, window, cx))))
                            .child(Button::new("al-c", "C").on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Center, window, cx))))
                            .child(Button::new("al-r", "R").on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Right, window, cx))))
                            .child(Button::new("al-t", "T").on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Top, window, cx))))
                            .child(Button::new("al-m", "M").on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Middle, window, cx))))
                            .child(Button::new("al-b", "B").on_click(cx.listener(|this, _, window, cx| this.align_selected(AlignMode::Bottom, window, cx)))),
                    )
                    .child(Button::new("dup-item", t!("Duplicar")).icon(IconName::Copy).on_click(cx.listener(|this, _, window, cx| this.duplicate_selected(window, cx))));
                match item {
                    VectorItem::Path(idx) => d.child(Button::new("rm-path", t!("Remover camada")).kind(ButtonKind::Danger).on_click(press(cx, Act::RemovePath { index: idx }))),
                    VectorItem::Text(idx) => d.child(Button::new("rm-path", t!("Remover camada")).kind(ButtonKind::Danger).on_click(cx.listener(move |this, _, window, cx| {
                        let mut next = this.files.committed().clone();
                        if idx < next.texts.len() {
                            next.texts.remove(idx);
                            this.set_single_selection(None);
                            this.files.history_mut().push("remove-text", Actor::Human, next);
                            this.sync_text_input(window, cx);
                            this.checkpoint(window, cx);
                            cx.notify();
                        }
                    }))),
                }
            })
            .into_any_element();

        let status = format!("{} × {} · {} {}", doc.width, doc.height, total_layers, t!("Camadas"));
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
