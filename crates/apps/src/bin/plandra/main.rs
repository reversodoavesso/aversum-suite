//! Plandra CAD: parametric 2D floorplans, interiors, roads and blockout.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::collections::BTreeSet;

use apps::creative::{
    Header, property_row, recovery::{Draft, DraftApp},
    workspace_shell_full, DocApp, DocFiles, DocSession, Format,
};
use creative::{
    Actor, AppId, FloorplanDoc, FloorplanRoom, FloorplanWall, History, StudioProject,
    Vec2, compile_floorplan,
};
use creative::plan_edit::{self, OpeningKind, OpeningSize, PlanHit};
use creative::Rect2;
use apps::canvas2d::{self, Canvas2D, Key, ObjectDrag, PointerButton, PointerKind, Stroke};
use suite::prelude::*;

mod ops;
mod preview3d;
mod svg;

const GRID_PRESETS: [f32; 3] = [0.25, 0.5, 1.0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Select,
    Wall,
    Room,
    Door,
    Window,
    Dimension,
    Fixture,
}

impl Tool {
    const ALL: [Self; 7] = [
        Self::Select,
        Self::Wall,
        Self::Room,
        Self::Door,
        Self::Window,
        Self::Dimension,
        Self::Fixture,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }
}

fn dist_to_seg(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    let d = b.sub(a);
    let l2 = d.dot(d);
    if l2 <= 1.0e-12 {
        return a.distance(p);
    }
    let t = (p.sub(a).dot(d) / l2).clamp(0.0, 1.0);
    a.add(d.scale(t)).distance(p)
}

fn nearest_wall_id(doc: &FloorplanDoc, p: Vec2, reach_m: f32) -> Option<String> {
    let mut best: Option<(f32, &str)> = None;
    for wall in &doc.walls {
        let a = Vec2::from_point(wall.a);
        let b = Vec2::from_point(wall.b);
        let d = dist_to_seg(a, b, p);
        let max_d = plan_edit::wall_thickness(wall) * 0.5 + reach_m;
        if d <= max_d && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, wall.id.as_str()));
        }
    }
    best.map(|(_, id)| id.to_owned())
}

fn clamp_wall_len(v: f32) -> f32 {
    v.max(plan_edit::MIN_LENGTH_M + 0.05)
}

fn clamp_wall_thick(v: f32) -> f32 {
    v.max(plan_edit::MIN_WALL_THICKNESS_M)
}

fn clamp_wall_height(v: f32) -> f32 {
    v.max(plan_edit::MIN_WALL_HEIGHT_M)
}

acts! {
    OpenProject { path: String },
    GetDoc,
    RenderPreview {
        #[serde(default)]
        max_size: Option<u32>,
        #[serde(default)]
        region: Option<apps::mcp_image::CropRegion>,
        #[serde(default)]
        grid: Option<bool>,
    },
    AddRoom { label: String, x: f32, y: f32, width_m: f32, depth_m: f32 },
    UpdateRoom {
        id: String,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
        #[serde(default)]
        width_m: Option<f32>,
        #[serde(default)]
        depth_m: Option<f32>,
    },
    RemoveRoom { id: String },
    RoomToWalls {
        id: String,
        #[serde(default)]
        thickness_m: Option<f32>,
        #[serde(default)]
        height_m: Option<f32>,
    },
    AddWall { x1: f32, y1: f32, x2: f32, y2: f32, thickness_m: f32, height_m: f32 },
    UpdateWall {
        id: String,
        #[serde(default)]
        a: Option<[f32; 2]>,
        #[serde(default)]
        b: Option<[f32; 2]>,
        #[serde(default)]
        thickness_m: Option<f32>,
        #[serde(default)]
        height_m: Option<f32>,
        #[serde(default)]
        length_m: Option<f32>,
    },
    RemoveWall { id: String },
    AddOpening {
        wall_id: String,
        kind: String,
        offset_m: f32,
        #[serde(default)]
        width_m: Option<f32>,
        #[serde(default)]
        height_m: Option<f32>,
        #[serde(default)]
        sill_m: Option<f32>,
        #[serde(default)]
        hinge_at_end: Option<bool>,
        #[serde(default)]
        swing_right: Option<bool>,
    },
    RemoveOpening { id: String },
    AddFixture {
        kind: String,
        #[serde(default)]
        label: Option<String>,
        x: f32,
        y: f32,
        #[serde(default)]
        width_m: Option<f32>,
        #[serde(default)]
        depth_m: Option<f32>,
        #[serde(default)]
        rotation_deg: Option<f32>,
    },
    RemoveFixture { id: String },
    AddDimension {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        #[serde(default)]
        offset_m: Option<f32>,
    },
    AddRoad {
        points: Vec<[f32; 2]>,
        #[serde(default)]
        width_m: Option<f32>,
    },
    SelectRoom { index: usize },
    ToggleLayer { layer: String },
    SetGrid { snap_grid_m: f32 },
    Batch {
        ops: Vec<serde_json::Value>,
        #[serde(default)]
        preview: Option<bool>,
    },
    ExportSvg,
    ExportDxf,
    ExportBlockout,
    Undo,
    Redo,
}

struct PlandraApp {
    canvas: Canvas2D,
    drag: Option<ObjectDrag<FloorplanDoc>>,
    recovery: Draft,
    project: Option<StudioProject>,
    files: DocFiles<FloorplanDoc>,
    selected_room: Option<usize>,
    selected: Option<PlanHit>,
    hidden_layers: BTreeSet<String>,
    tool: Tool,
    view_3d: bool,
    preview3d: preview3d::Preview3D,
    draw_start: Option<Vec2>,
    draw_end: Option<Vec2>,
    fixture_kind_idx: usize,
}

impl PlandraApp {
    fn edit_doc<R>(
        &mut self,
        label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut FloorplanDoc) -> Result<R, plan_edit::PlanError>,
    ) -> Option<R> {
        let mut next = self.files.committed().clone();
        let res = f(&mut next).ok()?;
        self.files.history_mut().push(label, Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
        Some(res)
    }

    fn set_selected(&mut self, hit: Option<PlanHit>) {
        self.selected_room = match &hit {
            Some(PlanHit::Room(id)) => self.files.committed().rooms.iter().position(|r| r.id == *id),
            _ => None,
        };
        self.selected = hit;
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.selected.clone() else { return };
        let deleted = self.edit_doc("delete-item", window, cx, |doc| match &hit {
            PlanHit::Wall(id) | PlanHit::WallEndpoint { wall_id: id, .. } => plan_edit::delete_wall(doc, id).map(|_| ()),
            PlanHit::Room(id) => plan_edit::delete_room(doc, id).map(|_| ()),
            PlanHit::Opening(id) => plan_edit::delete_opening(doc, id).map(|_| ()),
            PlanHit::Dimension(id) => plan_edit::delete_dimension(doc, id).map(|_| ()),
            PlanHit::Fixture(id) => plan_edit::delete_fixture(doc, id).map(|_| ()),
            PlanHit::Road(id) => plan_edit::delete_road(doc, id).map(|_| ()),
        });
        if deleted.is_some() {
            self.set_selected(None);
        }
    }

    fn inspector_controls(&self, doc: &FloorplanDoc, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut items: Vec<gpui::AnyElement> = Vec::new();
        let selected_hit = self.selected.clone().or_else(|| {
            self.selected_room.and_then(|i| doc.rooms.get(i).map(|r| PlanHit::Room(r.id.clone())))
        });

        let Some(hit) = selected_hit else {
            return items;
        };

        items.push(section_label(t!("Seleção"), cx).into_any_element());

        match hit {
            PlanHit::Wall(id) | PlanHit::WallEndpoint { wall_id: id, .. } => {
                if let Some(wall) = plan_edit::find_wall(doc, &id) {
                    let len = plan_edit::wall_length(wall);
                    let thick = plan_edit::wall_thickness(wall);
                    let height = plan_edit::wall_height(wall);
                    let id_len_dec = id.clone();
                    let id_len_inc = id.clone();
                    let id_th_dec = id.clone();
                    let id_th_inc = id.clone();
                    let id_h_dec = id.clone();
                    let id_h_inc = id.clone();
                    items.push(property_row("pl-sel-wall", t!("Parede"), id.clone(), cx).into_any_element());
                    items.push(
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(div().flex_1().child(format!("{:.2} m", len)))
                            .child(Button::new("pl-wall-len-dec", "-0.5").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let target = clamp_wall_len(len - 0.5);
                                this.edit_doc("set-wall-length", window, cx, |doc| plan_edit::set_wall_length(doc, &id_len_dec, target));
                            })))
                            .child(Button::new("pl-wall-len-inc", "+0.5").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let target = clamp_wall_len(len + 0.5);
                                this.edit_doc("set-wall-length", window, cx, |doc| plan_edit::set_wall_length(doc, &id_len_inc, target));
                            })))
                            .into_any_element(),
                    );
                    items.push(
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(div().flex_1().child(format!("{} {:.2} m", t!("Espessura"), thick)))
                            .child(Button::new("pl-wall-th-dec", "-").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let next_th = clamp_wall_thick(thick - 0.05);
                                this.edit_doc("set-wall-size", window, cx, |doc| plan_edit::set_wall_size(doc, &id_th_dec, next_th, height));
                            })))
                            .child(Button::new("pl-wall-th-inc", "+").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let next_th = clamp_wall_thick(thick + 0.05);
                                this.edit_doc("set-wall-size", window, cx, |doc| plan_edit::set_wall_size(doc, &id_th_inc, next_th, height));
                            })))
                            .into_any_element(),
                    );
                    items.push(
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(div().flex_1().child(format!("{} {:.2} m", t!("Altura"), height)))
                            .child(Button::new("pl-wall-h-dec", "-").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let next_h = clamp_wall_height(height - 0.2);
                                this.edit_doc("set-wall-size", window, cx, |doc| plan_edit::set_wall_size(doc, &id_h_dec, thick, next_h));
                            })))
                            .child(Button::new("pl-wall-h-inc", "+").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let next_h = clamp_wall_height(height + 0.2);
                                this.edit_doc("set-wall-size", window, cx, |doc| plan_edit::set_wall_size(doc, &id_h_inc, thick, next_h));
                            })))
                            .into_any_element(),
                    );
                    items.push(
                        Button::new("pl-del-sel", t!("Excluir"))
                            .compact()
                            .kind(ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx)))
                            .into_any_element(),
                    );
                }
            }
            PlanHit::Room(id) => {
                if let Some(room) = plan_edit::find_room(doc, &id) {
                    let w = room.width_m;
                    let d = room.depth_m;
                    let id_w_dec = id.clone();
                    let id_w_inc = id.clone();
                    let id_d_dec = id.clone();
                    let id_d_inc = id.clone();
                    let id_walls = id.clone();
                    items.push(property_row("pl-sel-room", t!("Ambiente"), room.label.clone(), cx).into_any_element());
                    items.push(
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(div().flex_1().child(format!("{} {:.2} m", t!("Largura"), w)))
                            .child(Button::new("pl-room-w-dec", "-").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let nw = clamp_wall_len(w - 0.5);
                                this.edit_doc("resize-room", window, cx, |doc| plan_edit::resize_room(doc, &id_w_dec, nw, d));
                            })))
                            .child(Button::new("pl-room-w-inc", "+").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let nw = clamp_wall_len(w + 0.5);
                                this.edit_doc("resize-room", window, cx, |doc| plan_edit::resize_room(doc, &id_w_inc, nw, d));
                            })))
                            .into_any_element(),
                    );
                    items.push(
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(div().flex_1().child(format!("{} {:.2} m", t!("Profundidade"), d)))
                            .child(Button::new("pl-room-d-dec", "-").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let nd = clamp_wall_len(d - 0.5);
                                this.edit_doc("resize-room", window, cx, |doc| plan_edit::resize_room(doc, &id_d_dec, w, nd));
                            })))
                            .child(Button::new("pl-room-d-inc", "+").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let nd = clamp_wall_len(d + 0.5);
                                this.edit_doc("resize-room", window, cx, |doc| plan_edit::resize_room(doc, &id_d_inc, w, nd));
                            })))
                            .into_any_element(),
                    );
                    items.push(
                        Button::new("pl-room-to-walls", t!("Converter em paredes"))
                            .compact()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_doc("room-to-walls", window, cx, |doc| {
                                    plan_edit::room_to_walls(
                                        doc,
                                        &id_walls,
                                        plan_edit::DEFAULT_WALL_THICKNESS_M,
                                        plan_edit::DEFAULT_WALL_HEIGHT_M,
                                    )
                                });
                            }))
                            .into_any_element(),
                    );
                    items.push(
                        Button::new("pl-del-sel", t!("Excluir"))
                            .compact()
                            .kind(ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx)))
                            .into_any_element(),
                    );
                }
            }
            PlanHit::Opening(id) => {
                if let Some(op) = plan_edit::find_opening(doc, &id) {
                    let kind_label = match op.kind {
                        OpeningKind::Door => t!("Porta"),
                        OpeningKind::Window => t!("Janela"),
                    };
                    let size = OpeningSize { width_m: op.width_m, height_m: op.height_m, sill_m: op.sill_m };
                    let hinge = op.hinge_at_end;
                    let right = op.swing_right;
                    let id_w_dec = id.clone();
                    let id_w_inc = id.clone();
                    let id_h_dec = id.clone();
                    let id_h_inc = id.clone();
                    let id_s_dec = id.clone();
                    let id_s_inc = id.clone();
                    let id_hinge = id.clone();
                    let id_side = id.clone();
                    items.push(property_row("pl-sel-op", kind_label, id.clone(), cx).into_any_element());
                    items.push(
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(div().flex_1().child(format!("{} {:.2} m", t!("Largura"), size.width_m)))
                            .child(Button::new("pl-op-w-dec", "-").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let ns = OpeningSize { width_m: (size.width_m - 0.1).max(0.4), ..size };
                                this.edit_doc("resize-opening", window, cx, |doc| plan_edit::resize_opening(doc, &id_w_dec, ns));
                            })))
                            .child(Button::new("pl-op-w-inc", "+").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let ns = OpeningSize { width_m: size.width_m + 0.1, ..size };
                                this.edit_doc("resize-opening", window, cx, |doc| plan_edit::resize_opening(doc, &id_w_inc, ns));
                            })))
                            .into_any_element(),
                    );
                    items.push(
                        h_flex()
                            .gap(space::XS)
                            .items_center()
                            .child(div().flex_1().child(format!("{} {:.2} m", t!("Altura"), size.height_m)))
                            .child(Button::new("pl-op-h-dec", "-").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let ns = OpeningSize { height_m: (size.height_m - 0.1).max(0.3), ..size };
                                this.edit_doc("resize-opening", window, cx, |doc| plan_edit::resize_opening(doc, &id_h_dec, ns));
                            })))
                            .child(Button::new("pl-op-h-inc", "+").compact().on_click(cx.listener(move |this, _, window, cx| {
                                let ns = OpeningSize { height_m: size.height_m + 0.1, ..size };
                                this.edit_doc("resize-opening", window, cx, |doc| plan_edit::resize_opening(doc, &id_h_inc, ns));
                            })))
                            .into_any_element(),
                    );
                    if op.kind == OpeningKind::Window {
                        items.push(
                            h_flex()
                                .gap(space::XS)
                                .items_center()
                                .child(div().flex_1().child(format!("{} {:.2} m", t!("Peitoril"), size.sill_m)))
                                .child(Button::new("pl-op-s-dec", "-").compact().on_click(cx.listener(move |this, _, window, cx| {
                                    let ns = OpeningSize { sill_m: (size.sill_m - 0.1).max(0.0), ..size };
                                    this.edit_doc("resize-opening", window, cx, |doc| plan_edit::resize_opening(doc, &id_s_dec, ns));
                                })))
                                .child(Button::new("pl-op-s-inc", "+").compact().on_click(cx.listener(move |this, _, window, cx| {
                                    let ns = OpeningSize { sill_m: size.sill_m + 0.1, ..size };
                                    this.edit_doc("resize-opening", window, cx, |doc| plan_edit::resize_opening(doc, &id_s_inc, ns));
                                })))
                                .into_any_element(),
                        );
                    }
                    if op.kind == OpeningKind::Door {
                        items.push(
                            h_flex()
                                .gap(space::XS)
                                .child(Button::new("pl-op-hinge", t!("Dobradiça")).compact().on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_doc("set-opening-swing", window, cx, |doc| plan_edit::set_opening_swing(doc, &id_hinge, !hinge, right));
                                })))
                                .child(Button::new("pl-op-swing", t!("Sentido")).compact().on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_doc("set-opening-swing", window, cx, |doc| plan_edit::set_opening_swing(doc, &id_side, hinge, !right));
                                })))
                                .into_any_element(),
                        );
                    }
                    items.push(
                        Button::new("pl-del-sel", t!("Excluir"))
                            .compact()
                            .kind(ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx)))
                            .into_any_element(),
                    );
                }
            }
            PlanHit::Dimension(id) => {
                if let Some(dim) = plan_edit::find_dimension(doc, &id) {
                    let g = plan_edit::dimension_geometry(dim);
                    items.push(property_row("pl-sel-dim", t!("Cota"), g.label.text, cx).into_any_element());
                    items.push(
                        Button::new("pl-del-sel", t!("Excluir"))
                            .compact()
                            .kind(ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx)))
                            .into_any_element(),
                    );
                }
            }
            PlanHit::Fixture(id) => {
                if let Some(fx) = plan_edit::find_fixture(doc, &id) {
                    let id_rot = id.clone();
                    let next_deg = (fx.rotation_deg + 90.0) % 360.0;
                    items.push(property_row("pl-sel-fix", t!("Bloco"), fx.label.clone(), cx).into_any_element());
                    items.push(
                        Button::new("pl-fix-rot", "90°")
                            .compact()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_doc("rotate-fixture", window, cx, |doc| plan_edit::rotate_fixture(doc, &id_rot, next_deg));
                            }))
                            .into_any_element(),
                    );
                    items.push(
                        Button::new("pl-del-sel", t!("Excluir"))
                            .compact()
                            .kind(ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx)))
                            .into_any_element(),
                    );
                }
            }
            PlanHit::Road(id) => {
                if let Some(road) = plan_edit::find_road(doc, &id) {
                    items.push(property_row("pl-sel-road", t!("Via"), format!("{:.2} m", plan_edit::road_length(road)), cx).into_any_element());
                    items.push(
                        Button::new("pl-del-sel", t!("Excluir"))
                            .compact()
                            .kind(ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| this.delete_selected(window, cx)))
                            .into_any_element(),
                    );
                }
            }
        }

        items
    }
}

impl EventEmitter<Note> for PlandraApp {}

impl DocApp for PlandraApp {
    type Doc = FloorplanDoc;
    const APP: AppId = AppId::Plandra;

    const FORMATS: &'static [Format<Self::Doc>] = &[
        Format::json(m!("Documento"), "plan.json"),
        Format::export(m!("Exportar blockout"), "blockout.json", |doc| Ok(serde_json::to_vec_pretty(&compile_floorplan(doc))?)),
        Format::new(m!("Documento"), "dxf", |doc| Ok(creative::geom2d::export_floorplan_dxf(doc).into_bytes()),
            |data| Ok(plan_edit::import_dxf(std::str::from_utf8(data)?)?)),
        Format::export(m!("Imagem"), "svg", svg::encode),
    ];

    fn validate(doc: &Self::Doc) -> anyhow::Result<()> {
        anyhow::ensure!(doc.snap_grid_m.is_finite() && doc.snap_grid_m > 0.0, "{}", t!("Formato inválido."));
        for r in &doc.rooms {
            anyhow::ensure!(
                r.origin.x.is_finite() && r.origin.y.is_finite() && r.width_m.is_finite() && r.depth_m.is_finite()
                    && r.width_m > 0.0 && r.depth_m > 0.0,
                "{}", t!("Formato inválido.")
            );
        }
        for w in &doc.walls {
            anyhow::ensure!(
                w.a.x.is_finite() && w.a.y.is_finite() && w.b.x.is_finite() && w.b.y.is_finite()
                    && w.thickness_m.is_finite() && w.height_m.is_finite(),
                "{}", t!("Formato inválido.")
            );
        }
        Ok(())
    }
    fn doc_open_history(&mut self, cx: &mut Context<Self>) { self.open_history_view(cx); }
    fn doc_recover_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.recover_latest_draft(window, cx); }
    fn doc_flush_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.checkpoint_now(window, cx); }

    fn doc_files(&mut self) -> &mut DocFiles<Self::Doc> { &mut self.files }
    fn blank(&mut self) -> Self::Doc { Self::Doc::default() }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_view();
        self.checkpoint(window, cx);
    }
}

impl DraftApp for PlandraApp {
    fn draft(&mut self) -> (&mut Draft, &mut History<Self::Doc>) {
        (&mut self.recovery, self.files.history_mut())
    }

    fn restored(&mut self, project: Option<StudioProject>, doc: Option<Self::Doc>) {
        self.project = project;
        self.files.replace(doc.unwrap_or_default(), None);
        self.refresh_view();
    }

    fn refresh_view(&mut self) {
        self.selected_room = None;
        self.selected = None;
        self.drag = None;
        self.draw_start = None;
        self.draw_end = None;
        self.hidden_layers.clear();
        let committed = self.files.committed().clone();
        self.canvas.fit(plan_edit::bounds(&committed)
            .unwrap_or_else(|| Rect2::from_points(Vec2::new(-1., -1.), Vec2::new(10., 6.))));
        self.preview3d.fit_to_doc(&committed);
    }
}

impl Part for PlandraApp {
    type Act = Act;
    const INFO: Info = Info::app("plandra", "Plandra CAD", IconName::Ruler, Group::Apps, 1160., 740.)
        .commands(&[
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("get-doc", "Returns structured floorplan state: rooms, walls, openings, fixtures, dimensions and roads").private(),
            Command::read("render-preview", "Renders the 2D floorplan as an in-memory PNG preview image").with(r#"{"max_size":768,"grid":false}"#).private(),
            Command::change("add-room", "Adds a snapped rectangular room").with(r#"{"label":"Hall","x":0.0,"y":0.0,"width_m":6.0,"depth_m":4.0}"#),
            Command::change("update-room", "Renames, moves or resizes a room by id").with(r#"{"id":"room-1","label":"Living","width_m":7.0,"depth_m":5.0}"#),
            Command::change("remove-room", "Removes a room by id (undoable)").with(r#"{"id":"room-1"}"#),
            Command::change("room-to-walls", "Generates four perimeter walls from a room rectangle").with(r#"{"id":"room-1","thickness_m":0.2,"height_m":3.0}"#),
            Command::change("add-wall", "Adds a parametric wall segment").with(r#"{"x1":0.0,"y1":0.0,"x2":6.0,"y2":0.0,"thickness_m":0.2,"height_m":3.0}"#),
            Command::change("update-wall", "Moves endpoints or updates thickness/height/length of a wall by id").with(r#"{"id":"wall-1","thickness_m":0.25,"height_m":3.2}"#),
            Command::change("remove-wall", "Removes a wall by id (undoable)").with(r#"{"id":"wall-1"}"#),
            Command::change("add-opening", "Cuts a door or window into a wall").with(r#"{"wall_id":"wall-1","kind":"door","offset_m":1.2,"width_m":0.9}"#),
            Command::change("remove-opening", "Removes a door or window by id (undoable)").with(r#"{"id":"opening-1"}"#),
            Command::change("add-fixture", "Places a furniture or fixture block").with(r#"{"kind":"bed_double","x":2.0,"y":2.0,"rotation_deg":0.0}"#),
            Command::change("remove-fixture", "Removes a fixture by id (undoable)").with(r#"{"id":"fixture-1"}"#),
            Command::change("add-dimension", "Adds a manual dimension line between two points").with(r#"{"x1":0.0,"y1":0.0,"x2":6.0,"y2":0.0,"offset_m":0.6}"#),
            Command::change("add-road", "Adds a road polyline with width in meters").with(r#"{"points":[[0.0,-3.0],[10.0,-3.0]],"width_m":4.0}"#),
            Command::read("select-room", "Selects a room by index").with(r#"{"index":0}"#),
            Command::change("toggle-layer", "Toggles visibility of a CAD layer").with(r#"{"layer":"walls"}"#),
            Command::change("set-grid", "Sets snap grid size in meters").with(r#"{"snap_grid_m":0.5}"#),
            Command::change("batch", "Atomically applies multiple floorplan ops in one undo step").with(r#"{"ops":[{"op":"add-room","label":"Hall","x":0.0,"y":0.0,"width_m":6.0,"depth_m":4.0}],"preview":true}"#).private(),
            Command::read("export-svg", "Exports the floorplan as standalone SVG").private(),
            Command::read("export-dxf", "Exports the floorplan as CAD DXF").private(),
            Command::read("export-blockout", "Exports 3D extruded wall AABBs for Gravora Engine").private(),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        let mut canvas = Canvas2D::new(50., true).with_unit("m");
        canvas.fit(Rect2::from_points(Vec2::new(-1., -1.), Vec2::new(10., 6.)));
        Self {
            canvas,
            drag: None,
            recovery: Draft::default(),
            project: None,
            files: DocFiles::of(DocSession::with_depth(FloorplanDoc::default(), 63)),
            selected_room: None,
            selected: None,
            hidden_layers: BTreeSet::new(),
            tool: Tool::Select,
            view_3d: false,
            preview3d: preview3d::Preview3D::default(),
            draw_start: None,
            draw_end: None,
            fixture_kind_idx: 0,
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
        let Act::RenderPreview { max_size, region, grid } = act else { return None };
        if !self.recovery.ready() { return None; }
        let doc = self.files.committed().clone();
        let args = ops::PreviewArgs { max_size, region, grid };
        Some(Box::new(move || ops::render_preview_value(&doc, &args).map_err(Refusal::Failed)))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if !self.recovery.ready() && !matches!(&act, Act::OpenProject { .. }) { return Err(Refusal::Failed(t!("Abrindo").into())); }
        match act {
            Act::OpenProject { path } => return self.restore(Some(path.into()), cx),
            Act::GetDoc => return Ok(ops::doc_summary(self.files.committed(), &self.hidden_layers, self.selected.as_ref())),
            Act::RenderPreview { .. } => return Err(Refusal::Failed("preview requires a background request".into())),
            Act::AddRoom { label, x, y, width_m, depth_m } => {
                if width_m <= 0.0 || depth_m <= 0.0 {
                    return Err(Refusal::Wrong("room dimensions must be positive".into()));
                }
                let mut next = self.files.committed().clone();
                let snapped = Vec2::new(x, y).snap(next.snap_grid_m).to_point();
                let id = format!("room-{}", next.rooms.len() + 1);
                next.rooms.push(FloorplanRoom { id: id.clone(), label, origin: snapped, width_m, depth_m });
                self.selected_room = Some(next.rooms.len() - 1);
                self.selected = Some(PlanHit::Room(id));
                self.files.history_mut().push("add-room", Actor::Human, next);
            }
            Act::UpdateRoom { id, label, x, y, width_m, depth_m } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({ "op": "update-room", "id": id, "label": label, "x": x, "y": y, "width_m": width_m, "depth_m": depth_m });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("update-room", Actor::Human, next);
            }
            Act::RemoveRoom { id } => {
                let mut next = self.files.committed().clone();
                plan_edit::delete_room(&mut next, &id).map_err(|e| Refusal::Failed(e.to_string()))?;
                self.set_selected(None);
                self.files.history_mut().push("remove-room", Actor::Human, next);
            }
            Act::RoomToWalls { id, thickness_m, height_m } => {
                let mut next = self.files.committed().clone();
                let th = thickness_m.unwrap_or(plan_edit::DEFAULT_WALL_THICKNESS_M);
                let h = height_m.unwrap_or(plan_edit::DEFAULT_WALL_HEIGHT_M);
                plan_edit::room_to_walls(&mut next, &id, th, h).map_err(|e| Refusal::Failed(e.to_string()))?;
                self.files.history_mut().push("room-to-walls", Actor::Human, next);
            }
            Act::AddWall { x1, y1, x2, y2, thickness_m, height_m } => {
                let mut next = self.files.committed().clone();
                let a = Vec2::new(x1, y1).snap(next.snap_grid_m).to_point();
                let b = Vec2::new(x2, y2).snap(next.snap_grid_m).to_point();
                let id = format!("wall-{}", next.walls.len() + 1);
                next.walls.push(FloorplanWall { id: id.clone(), a, b, thickness_m: thickness_m.max(0.05), height_m: height_m.max(0.5) });
                self.selected = Some(PlanHit::Wall(id));
                self.selected_room = None;
                self.files.history_mut().push("add-wall", Actor::Human, next);
            }
            Act::UpdateWall { id, a, b, thickness_m, height_m, length_m } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({ "op": "update-wall", "id": id, "a": a, "b": b, "thickness_m": thickness_m, "height_m": height_m, "length_m": length_m });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("update-wall", Actor::Human, next);
            }
            Act::RemoveWall { id } => {
                let mut next = self.files.committed().clone();
                plan_edit::delete_wall(&mut next, &id).map_err(|e| Refusal::Failed(e.to_string()))?;
                self.set_selected(None);
                self.files.history_mut().push("remove-wall", Actor::Human, next);
            }
            Act::AddOpening { wall_id, kind, offset_m, width_m, height_m, sill_m, hinge_at_end, swing_right } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({
                    "op": "add-opening", "wall_id": wall_id, "kind": kind, "offset_m": offset_m,
                    "width_m": width_m, "height_m": height_m, "sill_m": sill_m,
                    "hinge_at_end": hinge_at_end, "swing_right": swing_right
                });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("add-opening", Actor::Human, next);
            }
            Act::RemoveOpening { id } => {
                let mut next = self.files.committed().clone();
                plan_edit::delete_opening(&mut next, &id).map_err(|e| Refusal::Failed(e.to_string()))?;
                self.set_selected(None);
                self.files.history_mut().push("remove-opening", Actor::Human, next);
            }
            Act::AddFixture { kind, label, x, y, width_m, depth_m, rotation_deg } => {
                let mut next = self.files.committed().clone();
                let step = serde_json::json!({
                    "op": "add-fixture", "kind": kind, "label": label, "x": x, "y": y,
                    "width_m": width_m, "depth_m": depth_m, "rotation_deg": rotation_deg
                });
                ops::apply_step(&mut next, &step).map_err(Refusal::Wrong)?;
                self.files.history_mut().push("add-fixture", Actor::Human, next);
            }
            Act::RemoveFixture { id } => {
                let mut next = self.files.committed().clone();
                plan_edit::delete_fixture(&mut next, &id).map_err(|e| Refusal::Failed(e.to_string()))?;
                self.set_selected(None);
                self.files.history_mut().push("remove-fixture", Actor::Human, next);
            }
            Act::AddDimension { x1, y1, x2, y2, offset_m } => {
                let mut next = self.files.committed().clone();
                plan_edit::add_dimension(&mut next, Vec2::new(x1, y1), Vec2::new(x2, y2), offset_m.unwrap_or(0.6))
                    .map_err(|e| Refusal::Wrong(e.to_string()))?;
                self.files.history_mut().push("add-dimension", Actor::Human, next);
            }
            Act::AddRoad { points, width_m } => {
                let mut next = self.files.committed().clone();
                let pts: Vec<Vec2> = points.into_iter().map(|[x, y]| Vec2::new(x, y)).collect();
                plan_edit::add_road(&mut next, &pts, width_m.unwrap_or(4.0))
                    .map_err(|e| Refusal::Wrong(e.to_string()))?;
                self.files.history_mut().push("add-road", Actor::Human, next);
            }
            Act::Batch { ops: steps, preview } => {
                let next = ops::run_atomic_batch(self.files.committed(), &steps).map_err(|e| Refusal::Wrong(format!("batch not applied: {e}")))?;
                let changed = next != *self.files.committed();
                let reply = apps::mcp_image::batch_reply(steps.len(), changed, preview, || {
                    ops::render_preview_value(&next, &ops::PreviewArgs::default())
                }).map_err(Refusal::Failed)?;
                if changed {
                    if let Some(b) = plan_edit::bounds(&next) {
                        self.canvas.fit(b);
                    }
                    self.preview3d.fit_to_doc(&next);
                    self.files.history_mut().push("batch", Actor::Human, next);
                    self.checkpoint(window, cx);
                }
                return Ok(reply);
            }
            Act::ExportSvg => {
                let bytes = svg::encode(self.files.committed()).map_err(|e| Refusal::Failed(format!("{e:#}")))?;
                return Ok(serde_json::json!({ "svg": String::from_utf8_lossy(&bytes) }));
            }
            Act::ExportDxf => {
                return Ok(serde_json::json!({ "dxf": creative::geom2d::export_floorplan_dxf(self.files.committed()) }));
            }
            Act::SelectRoom { index } => {
                if let Some(room) = self.files.committed().rooms.get(index) {
                    let id = room.id.clone();
                    self.selected_room = Some(index);
                    self.selected = Some(PlanHit::Room(id));
                }
            }
            Act::ToggleLayer { layer } => {
                if !self.hidden_layers.remove(&layer) {
                    self.hidden_layers.insert(layer);
                }
            }
            Act::SetGrid { snap_grid_m } => {
                let mut next = self.files.committed().clone();
                next.snap_grid_m = snap_grid_m.clamp(0.05, 5.0);
                self.files.history_mut().push("set-grid", Actor::Human, next);
            }
            Act::ExportBlockout => {
                return Ok(compile_floorplan(self.files.committed()));
            }
            Act::Undo => { let _ = self.files.undo(); self.set_selected(None); }
            Act::Redo => { let _ = self.files.redo(); self.set_selected(None); }
        }
        self.checkpoint(window, cx);
        done()
    }
}

impl Render for PlandraApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = self.recovery.opening(cx) { return state; }
        let project_label = self.project.as_ref().map(|p| p.manifest.name.as_str()).unwrap_or(t!("Sem projeto"));
        let dirty = self.project.as_ref().map_or(0, StudioProject::dirty_count);
        let header = Header::new(AppId::Plandra).files(&self.files).project(Some(project_label.to_owned())).pending(dirty).render(cx);
        let header = self.version_header(header, cx);
        let doc = self.files.committed();

        let layers = doc.layers.iter().enumerate().map(|(i, layer)| {
            let visible = !self.hidden_layers.contains(layer);
            let name = layer.clone();
            Switch::new(("lyr", i), layer.clone(), visible).on_change(kit::adapt(cx.listener(move |this, _: &bool, window, cx| {
                this.send(Act::ToggleLayer { layer: name.clone() }, window, cx);
            })))
        });

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(section_label(t!("Camadas"), cx))
            .children(layers)
            .child(section_label(t!("Ambientes"), cx))
            .children(doc.rooms.iter().enumerate().map(|(i, r)| {
                ListRow::new(("rm", i), format!("{} ({:.1} m²)", r.label, r.area_m2()))
                    .selected(self.selected_room == Some(i))
                    .on_click(press(cx, Act::SelectRoom { index: i }))
            }))
            .into_any_element();

        self.canvas.options.grid_step = doc.snap_grid_m;
        let view_2d = self.canvas.element("canvas", |this: &mut Self| &mut this.canvas, cx)
            .content(|this, p| {
                let doc = ObjectDrag::displayed(this.drag.as_ref(), this.files.history());
                let palette = p.palette();
                let selected = this.selected.as_ref();

                // Rooms
                if !this.hidden_layers.contains("rooms") {
                    for (i, room) in doc.rooms.iter().enumerate() {
                        let rect = plan_edit::room_rect(room);
                        let is_sel = this.selected_room == Some(i) || matches!(selected, Some(PlanHit::Room(id)) if id == &room.id);
                        let edge = if is_sel { palette.accent } else { palette.text_muted };
                        p.rect(rect, Some(if is_sel { palette.selected } else { palette.card }), Some(Stroke::new(edge, if is_sel { 2.0 } else { 1.5 })));
                        if rect.width() * p.zoom() > 80. && rect.height() * p.zoom() > 35. {
                            let label = format!("{} · {:.1} m²", room.label, room.area_m2());
                            p.text(Vec2::new(rect.min.x + rect.width() * 0.5, rect.min.y + rect.height() * 0.5), &label, &canvas2d::Label::new(12., palette.text).centered());
                        }
                    }
                }

                // Roads
                if !this.hidden_layers.contains("roads") {
                    for road in &doc.roads {
                        let pts: Vec<Vec2> = road.points.iter().map(|pt| Vec2::from_point(*pt)).collect();
                        if pts.len() >= 2 {
                            let is_sel = matches!(selected, Some(PlanHit::Road(id)) if id == &road.id);
                            let px_w = p.camera().world_len_to_view(road.width_m.max(0.5)).max(4.0);
                            let col = if is_sel { palette.accent.opacity(0.45) } else { palette.text_muted.opacity(0.32) };
                            p.polyline(&pts, false, Stroke::new(col, px_w));
                            p.polyline(&pts, false, Stroke::new(palette.text_muted.opacity(0.55), 1.0).dashed(6.0, 4.0));
                        }
                    }
                }

                // Fixtures
                if !this.hidden_layers.contains("fixtures") {
                    for fixture in &doc.fixtures {
                        let is_sel = matches!(selected, Some(PlanHit::Fixture(id)) if id == &fixture.id);
                        let outline = plan_edit::fixture_outline(fixture);
                        let edge = if is_sel { palette.accent } else { palette.text_muted };
                        let fill_c = if is_sel { palette.selected } else { palette.accent.opacity(0.18) };
                        p.polygon(&outline, Some(fill_c), Some(Stroke::new(edge, if is_sel { 2.0 } else { 1.0 })));
                        if fixture.width_m * p.zoom() > 38. {
                            p.text(Vec2::from_point(fixture.origin), &fixture.label, &canvas2d::Label::new(10., palette.text).centered());
                        }
                    }
                }

                // Walls
                if !this.hidden_layers.contains("walls") {
                    for wall in &doc.walls {
                        let is_sel = matches!(selected, Some(PlanHit::Wall(id)) if id == &wall.id)
                            || matches!(selected, Some(PlanHit::WallEndpoint { wall_id, .. }) if wall_id == &wall.id);
                        let stroke = if is_sel { Some(Stroke::new(palette.accent, 2.0)) } else { None };
                        p.polygon(&plan_edit::wall_outline(wall), Some(palette.text), stroke);
                    }
                }

                // Openings (cutouts + door swings / window glazing)
                if !this.hidden_layers.contains("openings") {
                    for opening in &doc.openings {
                        let Some(wall) = plan_edit::find_wall(doc, &opening.wall_id) else { continue };
                        let is_sel = matches!(selected, Some(PlanHit::Opening(id)) if id == &opening.id);
                        let frame_color = if is_sel { palette.accent } else { palette.text };
                        let outline = plan_edit::opening_outline(wall, opening);
                        // Cutout fill matches canvas background so it visually punches through the wall.
                        p.polygon(&outline, Some(palette.pane), Some(Stroke::new(frame_color, if is_sel { 2.0 } else { 1.0 })));
                        match opening.kind {
                            OpeningKind::Door => {
                                if let Some(swing) = plan_edit::door_swing(wall, opening, 24) {
                                    p.line(swing.hinge, swing.open_end, Stroke::new(frame_color, 1.5));
                                    p.polyline(&swing.arc, false, Stroke::new(frame_color.opacity(0.75), 1.0));
                                }
                            }
                            OpeningKind::Window => {
                                let (a, b) = plan_edit::opening_span(wall, opening);
                                p.line(a, b, Stroke::new(if is_sel { palette.accent } else { palette.primary }, 1.5));
                            }
                        }
                    }
                }

                // Manual dimensions
                if !this.hidden_layers.contains("dimensions") {
                    for dim in &doc.dimensions {
                        let g = plan_edit::dimension_geometry(dim);
                        let is_sel = matches!(selected, Some(PlanHit::Dimension(id)) if id == &dim.id);
                        let col = if is_sel { palette.accent } else { palette.text_muted };
                        let stroke = Stroke::new(col, if is_sel { 1.5 } else { 1.0 });
                        p.line(g.extension_a.a, g.extension_a.b, Stroke::new(col.opacity(0.65), 1.0));
                        p.line(g.extension_b.a, g.extension_b.b, Stroke::new(col.opacity(0.65), 1.0));
                        p.line(g.line.a, g.line.b, stroke);
                        p.text(g.label.position, &g.label.text, &canvas2d::Label::new(11., col).centered().pill(palette.card));
                    }
                }
            })
            .overlay(|this, p| {
                if let (Some(a), Some(b)) = (this.draw_start, this.draw_end) {
                    let accent = p.palette().accent;
                    let card = p.palette().card;
                    match this.tool {
                        Tool::Wall => {
                            p.line(a, b, Stroke::new(accent, 2.5));
                            let len = a.distance(b);
                            let mid = Vec2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                            p.text(mid, &format!("{len:.2} m"), &canvas2d::Label::new(11., accent).centered().pill(card));
                        }
                        Tool::Room => {
                            let rect = Rect2::from_points(a, b);
                            p.rect(rect, Some(accent.opacity(0.14)), Some(Stroke::new(accent, 1.5).dashed(6.0, 4.0)));
                            let mid = Vec2::new((rect.min.x + rect.max.x) * 0.5, (rect.min.y + rect.max.y) * 0.5);
                            p.text(mid, &format!("{:.1} × {:.1} m", rect.width(), rect.height()), &canvas2d::Label::new(11., accent).centered().pill(card));
                        }
                        Tool::Dimension => {
                            p.line(a, b, Stroke::new(accent, 1.5).dashed(5.0, 3.0));
                            let len = a.distance(b);
                            let mid = Vec2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
                            p.text(mid, &format!("{len:.2} m"), &canvas2d::Label::new(11., accent).centered().pill(card));
                        }
                        _ => {}
                    }
                }
            })
            .on_pointer(|this, event, window, cx| {
                let grid = this.files.committed().snap_grid_m;
                let snapped = event.world.snap(grid);
                match this.tool {
                    Tool::Select => {
                        if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                            let tol = this.canvas.camera().view_len_to_world(8.0);
                            let hit = plan_edit::hit_test(this.files.committed(), event.world, tol, &this.hidden_layers);
                            let room_idx = match &hit {
                                Some(PlanHit::Room(id)) => this.files.committed().rooms.iter().position(|r| r.id == *id),
                                _ => None,
                            };
                            this.set_selected(hit);
                            this.drag = room_idx.map(|i| ObjectDrag::begin(this.files.history(), event.world, i));
                            cx.notify();
                        } else if this.drag.is_some() {
                            let threshold = this.canvas.camera().view_len_to_world(3.);
                            ObjectDrag::update(&mut this.drag, this.files.history_mut(), event.kind, event.world, threshold,
                                "move-room", |doc, index, delta| {
                                    let Some(room) = doc.rooms.get(index) else { return false };
                                    let id = room.id.clone();
                                    plan_edit::move_room(doc, &id, delta.snap(doc.snap_grid_m)).is_ok()
                                });
                            if event.kind == PointerKind::Up { this.checkpoint(window, cx); }
                            cx.notify();
                        }
                    }
                    Tool::Wall | Tool::Room | Tool::Dimension => {
                        if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                            this.draw_start = Some(snapped);
                            this.draw_end = Some(snapped);
                            cx.notify();
                        } else if event.kind == PointerKind::Move && this.draw_start.is_some() {
                            this.draw_end = Some(snapped);
                            cx.notify();
                        } else if event.kind == PointerKind::Cancel {
                            this.draw_start = None;
                            this.draw_end = None;
                            cx.notify();
                        } else if event.kind == PointerKind::Up && event.button == PointerButton::Left {
                            if let Some(a) = this.draw_start.take() {
                                let b = snapped;
                                this.draw_end = None;
                                match this.tool {
                                    Tool::Wall => {
                                        if let Some(id) = this.edit_doc("add-wall", window, cx, |doc| {
                                            plan_edit::add_wall(doc, a, b, plan_edit::DEFAULT_WALL_THICKNESS_M, plan_edit::DEFAULT_WALL_HEIGHT_M)
                                        }) {
                                            this.set_selected(Some(PlanHit::Wall(id)));
                                        }
                                    }
                                    Tool::Room => {
                                        let label = format!("Sala {}", this.files.committed().rooms.len() + 1);
                                        if let Some(id) = this.edit_doc("add-room", window, cx, |doc| {
                                            plan_edit::add_room_between(doc, &label, a, b)
                                        }) {
                                            this.set_selected(Some(PlanHit::Room(id)));
                                        }
                                    }
                                    Tool::Dimension => {
                                        if let Some(id) = this.edit_doc("add-dimension", window, cx, |doc| {
                                            plan_edit::add_dimension(doc, a, b, 0.4)
                                        }) {
                                            this.set_selected(Some(PlanHit::Dimension(id)));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            cx.notify();
                        }
                    }
                    Tool::Door | Tool::Window => {
                        if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                            let kind = if this.tool == Tool::Door { OpeningKind::Door } else { OpeningKind::Window };
                            let size = plan_edit::standard_opening(kind);
                            let reach = this.canvas.camera().view_len_to_world(18.0).max(0.35);
                            if let Some(wall_id) = nearest_wall_id(this.files.committed(), event.world, reach) {
                                let offset = plan_edit::find_wall(this.files.committed(), &wall_id)
                                    .map(|w| plan_edit::opening_offset_at(w, size.width_m, event.world))
                                    .unwrap_or(0.0);
                                if let Some(id) = this.edit_doc("add-opening", window, cx, |doc| {
                                    plan_edit::add_opening(doc, &wall_id, kind, offset, size)
                                }) {
                                    this.set_selected(Some(PlanHit::Opening(id)));
                                }
                            }
                        }
                    }
                    Tool::Fixture => {
                        if event.kind == PointerKind::Down && event.button == PointerButton::Left {
                            let spec = &plan_edit::FIXTURE_CATALOGUE[this.fixture_kind_idx % plan_edit::FIXTURE_CATALOGUE.len()];
                            if let Some(id) = this.edit_doc("add-fixture", window, cx, |doc| {
                                plan_edit::add_fixture(doc, spec.kind, snapped, 0.0)
                            }) {
                                this.set_selected(Some(PlanHit::Fixture(id)));
                            }
                        }
                    }
                }
            })
            .on_key(|this, key, window, cx| match key.key {
                Key::Delete | Key::Backspace => {
                    if this.selected.is_some() {
                        this.delete_selected(window, cx);
                        return true;
                    }
                    false
                }
                Key::Escape => {
                    if this.draw_start.is_some() {
                        this.draw_start = None;
                        this.draw_end = None;
                        return true;
                    }
                    if this.selected.is_some() {
                        this.set_selected(None);
                        return true;
                    }
                    false
                }
                _ => false,
            });

        let tools_seg = Segmented::new(
            "pl-tools",
            [t!("Selecionar"), t!("Parede"), t!("Ambiente"), t!("Porta"), t!("Janela"), t!("Cota"), t!("Bloco")],
            self.tool.index(),
        )
        .on_select(kit::adapt(cx.listener(|this, idx: &usize, _, cx| {
            this.tool = Tool::from_index(*idx);
            this.draw_start = None;
            this.draw_end = None;
            cx.notify();
        })));

        let view_toggle = Button::new("pl-view-3d", if self.view_3d { "2D" } else { "3D" })
            .kind(if self.view_3d { ButtonKind::Primary } else { ButtonKind::Secondary })
            .on_click(cx.listener(|this, _, _, cx| {
                this.view_3d = !this.view_3d;
                if this.view_3d {
                    let committed = this.files.committed().clone();
                    this.preview3d.fit_to_doc(&committed);
                }
                cx.notify();
            }));

        let viewport: gpui::AnyElement = if self.view_3d {
            self.preview3d
                .element(|this: &mut Self| &mut this.preview3d, |this: &Self| this.files.committed().clone(), cx)
                .into_any_element()
        } else {
            view_2d.into_any_element()
        };

        let next_x = (doc.rooms.len() as f32) * 5.0;
        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::MD)
            .child(
                h_flex()
                    .gap(space::XS)
                    .flex_wrap()
                    .child(tools_seg)
                    .child(view_toggle)
                    .child(Button::new("add-room", t!("Novo ambiente")).icon(IconName::Plus).on_click(press(cx, Act::AddRoom { label: format!("Sala {}", doc.rooms.len() + 1), x: next_x, y: 0.0, width_m: 4.0, depth_m: 4.0 })))
                    .child(Button::new("add-wall", t!("Nova parede")).on_click(press(cx, Act::AddWall { x1: 0.0, y1: 0.0, x2: 6.0, y2: 0.0, thickness_m: 0.2, height_m: 3.0 })))
                    .child(Button::new("undo", t!("Desfazer")).disabled(!self.files.can_undo()).on_click(press(cx, Act::Undo)))
                    .child(Button::new("redo", t!("Refazer")).disabled(!self.files.can_redo()).on_click(press(cx, Act::Redo)))
                    .child(Button::new("exp", t!("Exportar blockout")).kind(ButtonKind::Primary).on_click(cx.listener(|this, _, window, cx| this.doc_export(1, window, cx)))),
            )
            .child(div().flex_1().min_h_0().child(viewport))
            .child(h_flex().justify_between()
                .child(canvas2d::readout(&self.canvas))
                .child(canvas2d::zoom_bar(&self.canvas, |this: &mut Self| &mut this.canvas, |this| plan_edit::bounds(this.files.committed()), cx)))
            .into_any_element();

        let grid_idx = GRID_PRESETS.iter().position(|g| (*g - doc.snap_grid_m).abs() < 0.05).unwrap_or(1);
        let grid_seg = Segmented::new("pl-grid", ["0.25 m", "0.50 m", "1.00 m"], grid_idx)
            .on_select(kit::adapt(cx.listener(|this, idx: &usize, window, cx| {
                this.send(Act::SetGrid { snap_grid_m: GRID_PRESETS[*idx] }, window, cx);
            })));

        let detected = plan_edit::detect_rooms(doc);
        let detected_area: f32 = detected.iter().map(|r| r.area_m2).sum();
        let inspector_items = self.inspector_controls(doc, cx);

        let fixture_picker: Option<gpui::AnyElement> = (self.tool == Tool::Fixture).then(|| {
            let count = plan_edit::FIXTURE_CATALOGUE.len();
            let spec = &plan_edit::FIXTURE_CATALOGUE[self.fixture_kind_idx % count];
            v_flex()
                .gap(space::XS)
                .child(section_label(t!("Bloco"), cx))
                .child(
                    h_flex()
                        .gap(space::XS)
                        .items_center()
                        .child(Button::new("pl-fix-prev", "<").compact().on_click(cx.listener(move |this, _, _, cx| {
                            this.fixture_kind_idx = (this.fixture_kind_idx + count - 1) % count;
                            cx.notify();
                        })))
                        .child(div().flex_1().child(spec.label))
                        .child(Button::new("pl-fix-next", ">").compact().on_click(cx.listener(move |this, _, _, cx| {
                            this.fixture_kind_idx = (this.fixture_kind_idx + 1) % count;
                            cx.notify();
                        }))),
                )
                .into_any_element()
        });

        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Medidas"), cx))
            .child(grid_seg)
            .child(property_row("pl-area", t!("Área total"), format!("{:.1} m²", doc.total_area_m2()), cx))
            .child(property_row("pl-walls", t!("Paredes"), format!("{}", doc.walls.len()), cx))
            .children(fixture_picker)
            .children(inspector_items)
            .child(section_label(t!("Detectados"), cx))
            .child(property_row("pl-det-count", t!("Ambientes"), format!("{} · {:.1} m²", detected.len(), detected_area), cx))
            .children(detected.iter().enumerate().map(|(i, dr)| {
                property_row(
                    ("pl-det", i),
                    format!("#{}", i + 1),
                    format!("{:.1} m² · {:.1} m", dr.area_m2, dr.perimeter_m),
                    cx,
                )
            }))
            .into_any_element();

        let status = format!("Grid {:.2} m · {:.1} m² · {} {}", doc.snap_grid_m, doc.total_area_m2(), doc.walls.len(), t!("Paredes"));
        let content = workspace_shell_full(AppId::Plandra, header, left, canvas, right, status, cx);
        self.document_window(content, Act::Undo, Act::Redo, window, cx)
    }
}

fn main() {
    suite::run::<PlandraApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_file_round_trip() {
        let doc = <PlandraApp as DocApp>::Doc::default();
        let format = &PlandraApp::FORMATS[0];
        let bytes = format.encode.unwrap()(&doc).unwrap();
        assert_eq!(format.decode.unwrap()(&bytes).unwrap(), doc);
        assert!(format.decode.unwrap()(b"{").is_err());
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<PlandraApp>().check)().unwrap();
    }
}
