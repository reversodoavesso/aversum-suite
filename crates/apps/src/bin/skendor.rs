//! Skendor Studio: 3D scene, world orchestration and Gravora Engine bridge.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use apps::creative::{
    DocApp, DocFiles, Format, Header, active_project_dir, property_row, set_active_project_dir,
    recovery::{Draft, DraftApp},
    status_badge, workspace_shell_full,
};
use creative::{
    Actor, AppId, AssetKind, BuildReport, draft::DraftFile, HandoffStore, History, SceneDoc,
    SceneNode, StudioProject, build_project, compile_scene,
};
use kit::{Tabs, empty_state};
use suite::prelude::*;
use gpui::{AnyElement, AppContext as _};

const MAIN_SCENE: &str = "raw/scenes/main.scene.json";

use std::{ffi::OsString, path::{Path, PathBuf}};
#[path = "skendor/ops.rs"]
mod ops;
#[path = "skendor/project_io.rs"]
mod project_io;
#[path = "skendor/session.rs"]
mod session;
#[path = "skendor/viewport.rs"]
mod viewport;

const TIMECYCLES: [&str; 4] = ["day", "sunset", "night", "fog"];

acts! {
    InitProject { path: String, name: String },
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
    BuildProject,
    ScanAssets,
    AddNode { name: String },
    UpdateNode {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        position: Option<[f32; 3]>,
        #[serde(default)]
        rotation_deg: Option<[f32; 3]>,
        #[serde(default)]
        scale: Option<[f32; 3]>,
        #[serde(default)]
        asset_id: Option<String>,
    },
    RemoveNode {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        id: Option<String>,
    },
    SelectNode { index: usize },
    SetCamera {
        #[serde(default)]
        preset: Option<String>,
        #[serde(default)]
        position: Option<[f32; 3]>,
        #[serde(default)]
        target: Option<[f32; 3]>,
        #[serde(default)]
        fov_deg: Option<f32>,
    },
    SetTimecycle { preset: String },
    Batch {
        ops: Vec<serde_json::Value>,
        #[serde(default)]
        preview: Option<bool>,
    },
    Handoff { to: String, action: String, payload_json: String },
    ExportScene,
    Undo,
    Redo,
}

struct SkendorApp {
    project: Option<StudioProject>,
    files: DocFiles<SceneDoc>,
    recovery: Draft,
    busy: bool,
    problem: Option<String>,
    selected_node: Option<usize>,
    left_tab: usize,
    last_build: Option<BuildReport>,
    picker: Option<(usize, apps::creative::browser::AssetPicker)>,
    viewport: viewport::ViewportState,
}

impl EventEmitter<Note> for SkendorApp {}

impl Part for SkendorApp {
    type Act = Act;
    const INFO: Info = Info::app("skendor", "Skendor Studio", IconName::Layers, Group::Apps, 1280., 800.)
        .commands(&[
            Command::reaches("init-project", "Creates a new studio.json project folder", m!("Cria uma nova pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo","name":"Demo"}"#),
            Command::reaches("open-project", "Opens a studio.json project folder", m!("Abre uma pasta de projeto studio.json.")).with(r#"{"path":"C:/games/demo"}"#),
            Command::read("get-doc", "Returns scene nodes, transforms, camera, timecycle and project asset summary").private(),
            Command::read("render-preview", "Renders the 3D scene from the active camera as an in-memory PNG preview image").with(r#"{"max_size":768,"grid":false}"#).private(),
            Command::change("build-project", "Compiles all dirty assets for Gravora Engine"),
            Command::change("scan-assets", "Discovers unregistered files inside raw/"),
            Command::change("add-node", "Adds a scene node").with(r#"{"name":"Light_01"}"#),
            Command::change("update-node", "Updates a scene node's name, position, rotation_deg, scale or asset_id").with(r#"{"index":0,"position":[2.0,0.5,-1.0],"rotation_deg":[0.0,45.0,0.0],"scale":[1.0,2.0,1.0]}"#),
            Command::change("remove-node", "Removes a scene node by index or id (undoable)").with(r#"{"index":0}"#),
            Command::read("select-node", "Selects a scene node by index").with(r#"{"index":0}"#),
            Command::change("set-camera", "Sets the 3D viewport camera by preset (perspective/top/front/side/reset) or coordinates").with(r#"{"preset":"perspective","fov_deg":45.0}"#),
            Command::change("set-timecycle", "Selects the active timecycle preset").with(r#"{"preset":"sunset"}"#),
            Command::change("batch", "Atomically applies multiple scene/node/camera ops in one undo step").with(r#"{"ops":[{"op":"add-node","name":"Pillar","position":[0.0,1.0,0.0]}],"preview":true}"#).private(),
            Command::change("handoff", "Creates a cross-app handoff ticket").with(r#"{"to":"cromel","action":"edit","payload_json":"{}"}"#),
            Command::read("export-scene", "Exports current scene as auriga-scene v1 JSON").private(),
            Command::change("undo", "Undoes the last edit"),
            Command::change("redo", "Redoes the last undone edit"),
        ])
        .built();

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            project: None, files: DocFiles::new(SceneDoc::default()), recovery: Draft::default(),
            busy: false, problem: None, selected_node: None, left_tab: 0, last_build: None, picker: None,
            viewport: viewport::ViewportState::default(),
        }
    }

    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_project(None, None, Some(args), window, cx);
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy { cx.emit(Note::Refused(Refusal::Failed(t!("Aguarde a operação de arquivo terminar.").into()))); return false; }
        self.leave_draft(window, cx)
    }

    fn title(&self, _: &gpui::App) -> SharedString { self.files.title(Self::INFO.title()) }

    fn background_read(&self, act: Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        let Act::RenderPreview { max_size, region, grid } = act else { return None };
        if self.busy || self.files.blocked() || !self.recovery.ready() { return None; }
        let doc = self.files.committed().clone();
        let selected = self.selected_node;
        let args = ops::PreviewArgs { max_size, region, grid };
        Some(Box::new(move || ops::render_preview_value(&doc, selected, &args).map_err(Refusal::Failed)))
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if self.busy || self.files.blocked() { return failed(t!("Aguarde a operação de arquivo terminar.")); }
        let switching = matches!(&act, Act::OpenProject { .. } | Act::InitProject { .. });
        if switching {
            let attach = self.project.is_none() && matches!(&act, Act::InitProject { .. });
            if self.recovery.pending() || (self.files.dirty() && !attach) { return failed(t!("O documento não foi salvo")); }
        } else if !self.recovery.ready() { return failed(t!("Abrindo")); }
        match act {
            Act::InitProject { path, name } => {
                self.open_project(Some(path.into()), Some(name), None, window, cx);
                return done();
            }
            Act::OpenProject { path } => {
                self.open_project(Some(path.into()), None, None, window, cx);
                return done();
            }
            Act::GetDoc => {
                return Ok(ops::doc_summary(self.files.committed(), self.selected_node, self.project.as_ref()));
            }
            Act::RenderPreview { .. } => return Err(Refusal::Failed("preview requires a background request".into())),
            Act::BuildProject | Act::ScanAssets => {
                let Some(project) = &self.project else { return failed(t!("Nenhum projeto aberto.")); };
                let build = matches!(act, Act::BuildProject);
                let root = project.root.clone();
                let path = self.files.path().map(Path::to_owned);
                let info = self.files.info().cloned();
                let revision = self.files.revision().map(str::to_owned);
                let scene = self.files.committed().clone();
                let write = build && (self.files.dirty() || revision.is_none());
                self.run(move || {
                    let mut project = StudioProject::open(&root)?;
                    let saved = if write {
                        let path = path.ok_or_else(|| anyhow::anyhow!("{}", t!("O documento não foi salvo")))?;
                        Some(session::save_scene(&mut project, &path, &scene, revision, info)?)
                    } else { None };
                    project.index_raw()?;
                    project.save()?;
                    let report = build.then(|| build_project(&mut project));
                    Ok((project, report, saved))
                }, |this, (project, report, saved), _, _| {
                    if let Some((hash,info)) = saved {
                        this.files.set_info(Some(info));
                        this.files.set_revision(Some(hash));
                        this.files.mark_saved();
                    }
                    this.last_build = report;
                    this.project = Some(project);
                }, window, cx);
                return done();
            }
            Act::AddNode { name } => {
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return Err(Refusal::Wrong("node name is empty".into()));
                }
                let mut next = self.files.committed().clone();
                let mut n = next.nodes.len() + 1;
                while next.nodes.iter().any(|node| node.id == format!("node-{n}")) { n += 1; }
                let id = format!("node-{n}");
                next.nodes.push(SceneNode { id, name, position: [0.0; 3], rotation_deg: [0.0; 3], scale: [1.0; 3], asset_id: None });
                self.selected_node = Some(next.nodes.len() - 1);
                self.files.history_mut().push("add-node", Actor::Human, next);
            }
            Act::SelectNode { index } => {
                if index < self.files.committed().nodes.len() {
                    self.selected_node = Some(index);
                }
            }
            Act::UpdateNode { index, id, name, position, rotation_deg, scale, asset_id } => {
                let mut next = self.files.committed().clone();
                let ni = ops::resolve_node(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                let node = &mut next.nodes[ni];
                if let Some(n) = name.filter(|s| !s.trim().is_empty()) { node.name = n.trim().to_owned(); }
                if let Some(p) = position { node.position = p; }
                if let Some(r) = rotation_deg { node.rotation_deg = r; }
                if let Some(s) = scale { node.scale = s; }
                if let Some(a) = asset_id { node.asset_id = (!a.trim().is_empty()).then_some(a); }
                self.selected_node = Some(ni);
                self.files.history_mut().push("update-node", Actor::Human, next);
            }
            Act::RemoveNode { index, id } => {
                let mut next = self.files.committed().clone();
                let ni = ops::resolve_node(&next, index, id.as_deref()).map_err(Refusal::Wrong)?;
                next.nodes.remove(ni);
                self.selected_node = (!next.nodes.is_empty()).then(|| ni.min(next.nodes.len() - 1));
                self.files.history_mut().push("remove-node", Actor::Human, next);
            }
            Act::SetCamera { preset, position, target, fov_deg } => {
                let mut next = self.files.committed().clone();
                if let Some(p) = preset.as_deref() {
                    next.camera = ops::camera_from_preset(p).map_err(Refusal::Wrong)?;
                }
                if let Some(pos) = position { next.camera.position = pos; }
                if let Some(tgt) = target { next.camera.target = tgt; }
                if let Some(fov) = fov_deg { next.camera.fov_deg = fov.clamp(15.0, 120.0); }
                self.viewport.sync_camera(&next.camera);
                self.files.history_mut().push("set-camera", Actor::Human, next);
            }
            Act::Batch { ops: steps, preview } => {
                let (next, sel) = ops::run_atomic_batch(self.files.committed(), self.selected_node, &steps)
                    .map_err(|e| Refusal::Wrong(format!("batch not applied: {e}")))?;
                let changed = next != *self.files.committed();
                let reply = apps::mcp_image::batch_reply(steps.len(), changed, preview, || {
                    ops::render_preview_value(&next, sel, &ops::PreviewArgs::default())
                }).map_err(Refusal::Failed)?;
                if changed {
                    self.selected_node = sel;
                    self.viewport.sync_camera(&next.camera);
                    self.files.history_mut().push("batch", Actor::Human, next);
                    self.checkpoint(window, cx);
                }
                return Ok(reply);
            }
            Act::SetTimecycle { preset } => {
                let mut next = self.files.committed().clone();
                next.timecycle = preset;
                self.files.history_mut().push("set-timecycle", Actor::Human, next);
            }
            Act::Handoff { to, action, payload_json } => {
                let Some(project) = &self.project else {
                    return Err(Refusal::Failed(t!("Nenhum projeto aberto.").into()));
                };
                let target = AppId::by_id(&to).ok_or_else(|| Refusal::Wrong("unknown target app".into()))?;
                let root = project.root.clone();
                self.run(move || HandoffStore::open(&root).dispatch(AppId::Skendor, target, None, action, payload_json),
                    |_, _, _, _| {}, window, cx);
                return done();
            }
            Act::ExportScene => {
                return Ok(compile_scene(self.files.committed(), self.project.as_ref()));
            }
            Act::Undo => {
                let _ = self.files.undo();
                self.viewport.sync_camera(&self.files.committed().camera);
            }
            Act::Redo => {
                let _ = self.files.redo();
                self.viewport.sync_camera(&self.files.committed().camera);
            }
        }
        self.checkpoint(window, cx);
        done()
    }
}

impl Render for SkendorApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.busy { return kit::Spinner::new(t!("Aguarde a operação de arquivo terminar.")).into_any_element(); }
        if !self.recovery.ready() {
            if let Some(problem) = self.problem.clone() {
                return empty_state(IconName::TriangleAlert, t!("Erro"), problem, cx)
                    .child(self.project_controls(cx))
                    .child(Button::new("sk-retry", t!("Abrir de novo")).on_click(cx.listener(|this, _, window, cx| {
                        this.open_project(None, None, None, window, cx);
                    }))).into_any_element();
            }
            return kit::Spinner::new(t!("Abrindo")).into_any_element();
        }
        let header = Header::new(AppId::Skendor)
            .files(&self.files)
            .unsaved(self.files.dirty())
            .project(self.project.as_ref().map(|p| p.manifest.name.clone()))
            .pending(self.project.as_ref().map_or(0, StudioProject::dirty_count))
            .history(self.files.can_undo(), self.files.can_redo())
            .on_undo(press(cx, Act::Undo))
            .on_redo(press(cx, Act::Redo))
            .render(cx);
        let header = self.version_header(header, cx);
        self.viewport.sync_camera(&self.files.committed().camera);
        self.ensure_plan_cache(window, cx);
        let doc = self.files.committed();

        let tabs = Tabs::new("sk-left-tabs", self.left_tab)
            .tab(t!("Cena"))
            .tab(t!("Ativos"))
            .on_select(kit::adapt(cx.listener(|this, idx: &usize, _, cx| {
                this.left_tab = *idx;
                cx.notify();
            })));

        let left = v_flex()
            .p(space::SM)
            .gap(space::XS)
            .child(self.project_controls(cx))
            .child(tabs)
            .when(self.left_tab == 0, |d| {
                d.children(doc.nodes.iter().enumerate().map(|(i, n)| {
                    ListRow::new(("node", i), n.name.clone())
                        .subtitle(n.id.clone())
                        .selected(self.selected_node == Some(i))
                        .on_click(press(cx, Act::SelectNode { index: i }))
                }))
            })
            .when(self.left_tab == 1, |d| {
                let assets = self.project.as_ref().map(|p| p.manifest.assets.as_slice()).unwrap_or(&[]);
                d.children(assets.iter().enumerate().map(|(i, a)| {
                    h_flex()
                        .gap(space::XS)
                        .justify_between()
                        .child(div().flex_1().min_w_0().child(ListRow::new(("asset", i), a.name.clone())))
                        .child(status_badge(a.status))
                }))
            })
            .into_any_element();

        let build_info = self.last_build.as_ref()
            .map(|r| {
                let compiled = tf!("{} compilados", r.compiled.len());
                if r.errors.is_empty() { compiled } else { format!("{compiled} · {} {}", r.errors.len(), t!("Erros")) }
            })
            .unwrap_or_else(|| t!("Pronto para compilar").to_owned());
        let build_errors = self.last_build.as_ref().map(|r| r.errors.clone()).unwrap_or_default();
        let gizmo_idx = match self.viewport.gizmo {
            viewport::GizmoMode::Move => 0,
            viewport::GizmoMode::Rotate => 1,
            viewport::GizmoMode::Scale => 2,
        };
        let gizmo_seg = Segmented::new("sk-gizmo", [t!("Mover"), t!("Girar"), t!("Escala")], gizmo_idx)
            .on_select(kit::adapt(cx.listener(|this, idx: &usize, _, cx| {
                this.viewport.gizmo = match idx {
                    1 => viewport::GizmoMode::Rotate,
                    2 => viewport::GizmoMode::Scale,
                    _ => viewport::GizmoMode::Move,
                };
                cx.notify();
            })));
        let viewport_view = viewport::viewport_element(
            cx.entity(),
            |this: &SkendorApp| (&this.viewport, this.files.committed(), this.selected_node),
            |this: &mut SkendorApp| (&mut this.viewport, this.files.committed(), this.selected_node),
            |this: &mut SkendorApp, evt, window, cx| this.apply_viewport_event(evt, window, cx),
            |cx| cx.notify(),
        );
        let canvas = v_flex()
            .size_full()
            .p(space::MD)
            .gap(space::SM)
            .child(
                h_flex()
                    .gap(space::XS)
                    .child(Button::new("add-node", t!("Adicionar nó")).icon(IconName::Plus).on_click(press(cx, Act::AddNode { name: format!("Node_{}", doc.nodes.len() + 1) })))
                    .child(Button::new("scan", t!("Buscar ativos")).icon(IconName::RefreshCw).on_click(press(cx, Act::ScanAssets)))
                    .child(Button::new("build", t!("Compilar projeto")).kind(ButtonKind::Primary).icon(IconName::Play).on_click(press(cx, Act::BuildProject))),
            )
            .child(
                h_flex()
                    .gap(space::XS)
                    .items_center()
                    .child(gizmo_seg)
                    .child(div().flex_1())
                    .child(Button::new("sk-cam-persp", t!("Perspectiva")).compact().on_click(cx.listener(|this, _, window, cx| {
                        this.apply_camera_preset(viewport::CameraPreset::Perspective, window, cx);
                    })))
                    .child(Button::new("sk-cam-top", t!("Topo")).compact().on_click(cx.listener(|this, _, window, cx| {
                        this.apply_camera_preset(viewport::CameraPreset::Top, window, cx);
                    })))
                    .child(Button::new("sk-cam-front", t!("Frente")).compact().on_click(cx.listener(|this, _, window, cx| {
                        this.apply_camera_preset(viewport::CameraPreset::Front, window, cx);
                    })))
                    .child(Button::new("sk-cam-reset", t!("Resetar")).compact().on_click(cx.listener(|this, _, window, cx| {
                        this.apply_camera_preset(viewport::CameraPreset::Reset, window, cx);
                    }))),
            )
            .when(!build_errors.is_empty(), |d| {
                d.child(v_flex().gap(space::XXS).children(build_errors.into_iter().take(5).enumerate().map(|(i, err)| {
                    ListRow::new(("build-err", i), err)
                })))
            })
            .child(div().flex_1().min_h_0().rounded(px(6.0)).overflow_hidden().child(viewport_view))
            .into_any_element();

        let tc_idx = TIMECYCLES.iter().position(|t| *t == doc.timecycle).unwrap_or(0);
        let labels = [t!("Dia"), t!("Pôr do sol"), t!("Noite"), t!("Neblina")];
        let tc_seg = Segmented::new("sk-tc", labels, tc_idx)
            .on_select(kit::adapt(cx.listener(|this, idx: &usize, window, cx| {
                this.send(Act::SetTimecycle { preset: TIMECYCLES[*idx].to_owned() }, window, cx);
            })));

        let selected = self.selected_node.and_then(|i| doc.nodes.get(i));
        let fov = self.viewport.camera.fov_deg;
        let right = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Ambiente"), cx))
            .child(tc_seg)
            .child(section_label(t!("Câmera"), cx))
            .child(
                h_flex()
                    .gap(space::XS)
                    .items_center()
                    .justify_between()
                    .child(div().flex_1().child(property_row("sk-cam-fov", "FOV", format!("{fov:.0}°"), cx)))
                    .child(Button::new("sk-fov-dec", "-").compact().on_click(cx.listener(|this, _, window, cx| {
                        this.step_camera_fov(-5.0, window, cx);
                    })))
                    .child(Button::new("sk-fov-inc", "+").compact().on_click(cx.listener(|this, _, window, cx| {
                        this.step_camera_fov(5.0, window, cx);
                    }))),
            )
            .child(section_label(t!("Inspetor"), cx))
            .child(property_row("sk-cnt", t!("Nós"), format!("{}", doc.nodes.len()), cx))
            .when_some(selected, |d, n| {
                let node_idx = self.selected_node.unwrap_or(0);
                let axes = ["X", "Y", "Z"];
                d.child(property_row("sk-sel-name", t!("Selecionado"), n.name.clone(), cx))
                    .child(property_row("sk-sel-pos", t!("Posição"), format!("{:.1}, {:.1}, {:.1}", n.position[0], n.position[1], n.position[2]), cx))
                    .children((0..3).map(|axis| {
                        axis_stepper_row("sk-pos", axes[axis], format!("{:.2}", n.position[axis]), node_idx, TransformField::Pos(axis), 0.5, cx)
                    }))
                    .child(property_row("sk-sel-rot", t!("Rotação"), format!("{:.1}, {:.1}, {:.1}", n.rotation_deg[0], n.rotation_deg[1], n.rotation_deg[2]), cx))
                    .children((0..3).map(|axis| {
                        axis_stepper_row("sk-rot", axes[axis], format!("{:.1}°", n.rotation_deg[axis]), node_idx, TransformField::Rot(axis), 15.0, cx)
                    }))
                    .child(property_row("sk-sel-scl", t!("Escala"), format!("{:.1}, {:.1}, {:.1}", n.scale[0], n.scale[1], n.scale[2]), cx))
                    .children((0..3).map(|axis| {
                        axis_stepper_row("sk-scl", axes[axis], format!("{:.2}", n.scale[axis]), node_idx, TransformField::Scale(axis), 0.1, cx)
                    }))
                    .child(property_row("sk-sel-asset", "Asset", n.asset_id.clone().unwrap_or_else(|| "—".into()), cx))
                    .child(Button::new("sk-pick-asset", t!("Selecionar")).compact()
                        .disabled(self.project.is_none())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(project) = &this.project {
                                this.picker = Some((node_idx, apps::creative::browser::AssetPicker::open(project, None, window, cx)));
                                cx.notify();
                            }
                        })))
                    .child(
                        h_flex()
                            .gap(space::XS)
                            .child(Button::new("sk-dup-node", t!("Duplicar")).icon(IconName::Copy).compact()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.duplicate_selected_node(node_idx, window, cx);
                                })))
                            .child(Button::new("sk-del-node", t!("Remover")).icon(IconName::Trash).compact()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_selected_node(node_idx, window, cx);
                                }))),
                    )
            })
            .into_any_element();

        let status = format!("{} · {} · {}", doc.name, labels[tc_idx], build_info);
        let picker_dialog = self.picker.as_ref().map(|(node_idx, picker)| {
            let node_idx = *node_idx;
            apps::creative::browser::picker_dialog(
                picker,
                move |this: &mut Self, id, _, window, cx| {
                    this.picker = None;
                    let mut next = this.files.committed().clone();
                    if let Some(node) = next.nodes.get_mut(node_idx) {
                        node.asset_id = Some(id);
                        this.files.history_mut().push("bind-asset", Actor::Human, next);
                        this.checkpoint(window, cx);
                    }
                    cx.notify();
                },
                |this: &mut Self, _, cx| {
                    this.picker = None;
                    cx.notify();
                },
                cx,
            )
        });
        let content = div().relative().size_full()
            .child(workspace_shell_full(AppId::Skendor, header, left, canvas, right, status, cx))
            .children(picker_dialog)
            .into_any_element();
        self.document_window(content, Act::Undo, Act::Redo, window, cx)
    }
}

#[derive(Clone, Copy)]
enum TransformField {
    Pos(usize),
    Rot(usize),
    Scale(usize),
}

fn axis_stepper_row(
    prefix: &'static str,
    axis: &'static str,
    value: String,
    node_idx: usize,
    field: TransformField,
    step: f32,
    cx: &mut Context<SkendorApp>,
) -> AnyElement {
    h_flex()
        .gap(space::XS)
        .items_center()
        .justify_between()
        .child(div().w(px(16.0)).child(axis))
        .child(div().flex_1().child(value))
        .child(Button::new(SharedString::from(format!("{prefix}-{axis}-dec")), "-").compact()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.step_node_transform(node_idx, field, -step, window, cx);
            })))
        .child(Button::new(SharedString::from(format!("{prefix}-{axis}-inc")), "+").compact()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.step_node_transform(node_idx, field, step, window, cx);
            })))
        .into_any_element()
}

impl SkendorApp {
    fn ensure_plan_cache(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.viewport.needs_plan_cache_refresh(self.project.as_ref()) {
            return;
        }
        let Some(project) = self.project.clone() else {
            self.viewport.clear_plan_cache();
            return;
        };
        self.viewport.plan_cache_loading = true;
        let task = cx.background_spawn(async move { viewport::ViewportState::load_plan_blockouts(&project) });
        cx.spawn_in(window, async move |this, cx| {
            let (key, cache) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.viewport.plan_cache_key = Some(key);
                this.viewport.plan_cache = cache;
                this.viewport.plan_cache_loading = false;
                cx.notify();
            });
        }).detach();
    }

    fn apply_viewport_event(&mut self, event: viewport::ViewportEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            viewport::ViewportEvent::None => {}
            viewport::ViewportEvent::SelectNode(idx) => {
                self.selected_node = idx;
            }
            viewport::ViewportEvent::CommitCamera(cam) => {
                let mut next = self.files.committed().clone();
                if next.camera != cam {
                    next.camera = cam;
                    self.files.history_mut().push("camera", Actor::Human, next);
                    self.checkpoint(window, cx);
                }
            }
            viewport::ViewportEvent::CommitNode { index, node } => {
                let mut next = self.files.committed().clone();
                if let Some(target) = next.nodes.get_mut(index) {
                    if *target != node {
                        *target = node;
                        self.files.history_mut().push("transform-node", Actor::Human, next);
                        self.checkpoint(window, cx);
                    }
                }
            }
        }
    }

    fn apply_camera_preset(&mut self, preset: viewport::CameraPreset, window: &mut Window, cx: &mut Context<Self>) {
        let cam = self.viewport.apply_preset(preset);
        let mut next = self.files.committed().clone();
        if next.camera != cam {
            next.camera = cam;
            self.files.history_mut().push("camera", Actor::Human, next);
            self.checkpoint(window, cx);
        }
        cx.notify();
    }

    fn step_camera_fov(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.files.committed().clone();
        next.camera.fov_deg = (self.viewport.camera.fov_deg + delta).clamp(20.0, 110.0).round();
        self.viewport.camera = next.camera.clone();
        self.files.history_mut().push("camera", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn step_node_transform(&mut self, node_idx: usize, field: TransformField, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.files.committed().clone();
        let Some(node) = next.nodes.get_mut(node_idx) else { return };
        match field {
            TransformField::Pos(a) => node.position[a] = ((node.position[a] + delta) * 100.0).round() / 100.0,
            TransformField::Rot(a) => node.rotation_deg[a] = ((node.rotation_deg[a] + delta) * 10.0).round() / 10.0,
            TransformField::Scale(a) => node.scale[a] = (((node.scale[a] + delta).max(0.05)) * 100.0).round() / 100.0,
        }
        self.files.history_mut().push("transform-node", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn duplicate_selected_node(&mut self, node_idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.files.committed().clone();
        let Some(orig) = next.nodes.get(node_idx).cloned() else { return };
        let mut n = next.nodes.len() + 1;
        while next.nodes.iter().any(|node| node.id == format!("node-{n}")) { n += 1; }
        let mut copy = orig;
        copy.id = format!("node-{n}");
        copy.name = format!("{} Copy", copy.name);
        copy.position[0] += 1.0;
        copy.position[2] += 1.0;
        next.nodes.push(copy);
        self.selected_node = Some(next.nodes.len() - 1);
        self.files.history_mut().push("duplicate-node", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }

    fn remove_selected_node(&mut self, node_idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.files.committed().clone();
        if node_idx >= next.nodes.len() { return }
        next.nodes.remove(node_idx);
        self.selected_node = if next.nodes.is_empty() {
            None
        } else {
            Some(node_idx.min(next.nodes.len() - 1))
        };
        self.files.history_mut().push("remove-node", Actor::Human, next);
        self.checkpoint(window, cx);
        cx.notify();
    }
}

fn main() {
    suite::run::<SkendorApp>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<SkendorApp>().check)().unwrap();
    }
}
