//! Interactive perspective 3D software-projected viewport for Skendor Studio.

use std::collections::HashMap;
use std::path::PathBuf;

use creative::{FloorplanDoc, SceneCamera, SceneDoc, SceneNode, StudioProject, compile_floorplan};
use gpui::{
    App, Bounds, ContentMask, DispatchPhase, Entity, FillOptions, Hitbox, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, PathBuilder, PathStyle, Pixels, Point, Role, ScrollDelta, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, TextRun, Window, canvas, div, fill, point, px, size,
};

/// 3D transform gizmo mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GizmoMode {
    #[default]
    Move,
    Rotate,
    Scale,
}

/// Camera view presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraPreset {
    Perspective,
    Top,
    Front,
    Reset,
}

/// Cached oriented wall box extracted from a `.plan.json` floorplan asset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanBox {
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    pub yaw_deg: f32,
}

/// Cache key identifying when `.plan.json` blockouts should be reloaded asynchronously.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanCacheKey {
    pub root: PathBuf,
    pub asset_count: usize,
    pub updated_unix: u64,
    pub asset_ids: Vec<String>,
}

impl PlanCacheKey {
    pub fn from_project(project: &StudioProject) -> Self {
        let mut asset_ids: Vec<String> = project
            .manifest
            .assets
            .iter()
            .filter(|a| a.source_rel.to_ascii_lowercase().ends_with(".plan.json"))
            .map(|a| format!("{}:{}", a.id, a.source_sha256.as_deref().unwrap_or("")))
            .collect();
        asset_ids.sort();
        Self {
            root: project.root.clone(),
            asset_count: project.manifest.assets.len(),
            updated_unix: project.manifest.updated_unix,
            asset_ids,
        }
    }
}

/// Active viewport interaction drag.
#[derive(Clone, Debug)]
enum DragKind {
    Orbit {
        start_pos: [f32; 2],
        start_yaw: f32,
        start_pitch: f32,
        distance: f32,
        target: [f32; 3],
        changed: bool,
    },
    Pan {
        start_pos: [f32; 2],
        start_cam_pos: [f32; 3],
        start_target: [f32; 3],
        right: [f32; 3],
        up: [f32; 3],
        world_per_px: f32,
        changed: bool,
    },
    Gizmo {
        node_index: usize,
        axis: usize,
        mode: GizmoMode,
        start_pos: [f32; 2],
        screen_axis: [f32; 2],
        world_per_px: f32,
        initial_node: SceneNode,
        preview_node: SceneNode,
        changed: bool,
    },
}

/// Persistent viewport state stored on `SkendorApp`.
#[derive(Clone, Debug)]
pub struct ViewportState {
    pub gizmo: GizmoMode,
    pub camera: SceneCamera,
    pub plan_cache: HashMap<String, Vec<PlanBox>>,
    pub plan_cache_key: Option<PlanCacheKey>,
    pub plan_cache_loading: bool,
    pub last_size: [f32; 2],
    drag: Option<DragKind>,
    drag_moved: bool,
}

impl Default for ViewportState {
    fn default() -> Self {
        Self {
            gizmo: GizmoMode::Move,
            camera: SceneCamera::default(),
            plan_cache: HashMap::new(),
            plan_cache_key: None,
            plan_cache_loading: false,
            last_size: [800.0, 500.0],
            drag: None,
            drag_moved: false,
        }
    }
}

/// Result returned from viewport pointer release so `SkendorApp` can commit undo steps cleanly.
pub enum ViewportEvent {
    None,
    SelectNode(Option<usize>),
    CommitCamera(SceneCamera),
    CommitNode { index: usize, node: SceneNode },
}

impl ViewportState {
    pub fn sync_camera(&mut self, cam: &SceneCamera) {
        if self.drag.is_none() {
            self.camera = cam.clone();
        }
    }

    pub fn apply_preset(&mut self, preset: CameraPreset) -> SceneCamera {
        let cam = camera_preset(preset);
        self.camera = cam.clone();
        cam
    }

    pub fn preview_node(&self, index: usize) -> Option<&SceneNode> {
        if let Some(DragKind::Gizmo { node_index, preview_node, .. }) = &self.drag {
            if *node_index == index {
                return Some(preview_node);
            }
        }
        None
    }

    pub fn needs_plan_cache_refresh(&self, project: Option<&StudioProject>) -> bool {
        if self.plan_cache_loading {
            return false;
        }
        match project {
            None => self.plan_cache_key.is_some() || !self.plan_cache.is_empty(),
            Some(proj) => self.plan_cache_key.as_ref() != Some(&PlanCacheKey::from_project(proj)),
        }
    }

    pub fn clear_plan_cache(&mut self) {
        self.plan_cache.clear();
        self.plan_cache_key = None;
        self.plan_cache_loading = false;
    }

    /// Loads `.plan.json` wall blockouts for every floorplan asset in the project.
    /// Always call on a background thread (never during `render`).
    pub fn load_plan_blockouts(project: &StudioProject) -> (PlanCacheKey, HashMap<String, Vec<PlanBox>>) {
        let key = PlanCacheKey::from_project(project);
        let mut cache = HashMap::new();
        for asset in &project.manifest.assets {
            if !asset.source_rel.to_ascii_lowercase().ends_with(".plan.json") {
                continue;
            }
            let Ok(path) = creative::library::resolve(&project.root, &asset.source_rel) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Ok(doc) = serde_json::from_slice::<FloorplanDoc>(&bytes) else {
                continue;
            };
            let compiled = compile_floorplan(&doc);
            let mut boxes = Vec::new();
            if let Some(walls) = compiled.get("walls").and_then(|v| v.as_array()) {
                for wall in walls {
                    let Some(obb) = wall.get("obb") else { continue };
                    let Some(center) = read_vec3(obb.get("center")) else { continue };
                    let Some(half_extents) = read_vec3(obb.get("half_extents")) else { continue };
                    let yaw_deg = obb.get("yaw_deg").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    if center.iter().chain(&half_extents).all(|v| v.is_finite()) && yaw_deg.is_finite() {
                        boxes.push(PlanBox { center, half_extents, yaw_deg });
                    }
                }
            }
            if !boxes.is_empty() {
                cache.insert(asset.id.clone(), boxes);
            }
        }
        (key, cache)
    }

    fn pointer_down(
        &mut self,
        button: MouseButton,
        shift: bool,
        local_pos: [f32; 2],
        doc: &SceneDoc,
        selected: Option<usize>,
    ) {
        self.drag_moved = false;
        let view = CameraBasis::from_camera(&self.camera, self.last_size[0], self.last_size[1]);

        if button == MouseButton::Right || (button == MouseButton::Left && shift) {
            let dist = v_len(v_sub(self.camera.position, self.camera.target)).max(0.5);
            let world_per_px = view.world_per_pixel(dist);
            self.drag = Some(DragKind::Pan {
                start_pos: local_pos,
                start_cam_pos: self.camera.position,
                start_target: self.camera.target,
                right: view.right,
                up: view.up,
                world_per_px,
                changed: false,
            });
            return;
        }

        if button != MouseButton::Left {
            return;
        }

        // First check if clicking one of the selected node's 3D gizmo axis handles.
        if let Some(idx) = selected {
            if let Some(node) = doc.nodes.get(idx) {
                if let Some((axis, screen_axis, world_per_px)) =
                    hit_test_gizmo(&view, node.position, local_pos)
                {
                    self.drag = Some(DragKind::Gizmo {
                        node_index: idx,
                        axis,
                        mode: self.gizmo,
                        start_pos: local_pos,
                        screen_axis,
                        world_per_px,
                        initial_node: node.clone(),
                        preview_node: node.clone(),
                        changed: false,
                    });
                    return;
                }
            }
        }

        // Otherwise begin orbit drag; if released without significant movement, click-select node.
        let offset = v_sub(self.camera.position, self.camera.target);
        let distance = v_len(offset).max(0.5);
        let yaw = offset[0].atan2(offset[2]);
        let pitch = (offset[1] / distance).clamp(-1.0, 1.0).asin();
        self.drag = Some(DragKind::Orbit {
            start_pos: local_pos,
            start_yaw: yaw,
            start_pitch: pitch,
            distance,
            target: self.camera.target,
            changed: false,
        });
    }

    fn pointer_move(&mut self, local_pos: [f32; 2]) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        match drag {
            DragKind::Orbit { start_pos, start_yaw, start_pitch, distance, target, changed } => {
                let dx = local_pos[0] - start_pos[0];
                let dy = local_pos[1] - start_pos[1];
                if dx.hypot(dy) > 3.0 {
                    self.drag_moved = true;
                    *changed = true;
                }
                let yaw = *start_yaw - dx * 0.008;
                let pitch = (*start_pitch + dy * 0.008).clamp(-1.52, 1.52);
                let cp = pitch.cos();
                self.camera.position = [
                    target[0] + *distance * cp * yaw.sin(),
                    target[1] + *distance * pitch.sin(),
                    target[2] + *distance * cp * yaw.cos(),
                ];
                true
            }
            DragKind::Pan { start_pos, start_cam_pos, start_target, right, up, world_per_px, changed } => {
                let dx = local_pos[0] - start_pos[0];
                let dy = local_pos[1] - start_pos[1];
                if dx.hypot(dy) > 2.0 {
                    self.drag_moved = true;
                    *changed = true;
                }
                let pan = v_add(v_scale(*right, -dx * *world_per_px), v_scale(*up, dy * *world_per_px));
                self.camera.position = v_add(*start_cam_pos, pan);
                self.camera.target = v_add(*start_target, pan);
                true
            }
            DragKind::Gizmo { axis, mode, start_pos, screen_axis, world_per_px, initial_node, preview_node, changed, .. } => {
                let delta = [local_pos[0] - start_pos[0], local_pos[1] - start_pos[1]];
                let proj = delta[0] * screen_axis[0] + delta[1] * screen_axis[1];
                if proj.abs() > 1.0 {
                    self.drag_moved = true;
                    *changed = true;
                }
                let mut next = initial_node.clone();
                match mode {
                    GizmoMode::Move => {
                        next.position[*axis] = round2(initial_node.position[*axis] + proj * *world_per_px);
                    }
                    GizmoMode::Rotate => {
                        next.rotation_deg[*axis] = round1(initial_node.rotation_deg[*axis] + proj * 0.6);
                    }
                    GizmoMode::Scale => {
                        next.scale[*axis] = round2((initial_node.scale[*axis] + proj * *world_per_px * 0.45).max(0.05));
                    }
                }
                *preview_node = next;
                true
            }
        }
    }

    fn pointer_up(&mut self, local_pos: [f32; 2], doc: &SceneDoc) -> ViewportEvent {
        let Some(drag) = self.drag.take() else {
            return ViewportEvent::None;
        };
        let moved = self.drag_moved;
        self.drag_moved = false;
        match drag {
            DragKind::Orbit { changed, .. } | DragKind::Pan { changed, .. } => {
                if moved && changed {
                    ViewportEvent::CommitCamera(self.camera.clone())
                } else {
                    let view = CameraBasis::from_camera(&self.camera, self.last_size[0], self.last_size[1]);
                    ViewportEvent::SelectNode(hit_test_nodes(&view, doc, &self.plan_cache, local_pos))
                }
            }
            DragKind::Gizmo { node_index, preview_node, changed, .. } => {
                if changed {
                    ViewportEvent::CommitNode { index: node_index, node: preview_node }
                } else {
                    ViewportEvent::None
                }
            }
        }
    }

    fn scroll(&mut self, delta_y: f32) -> bool {
        if delta_y.abs() < 0.001 {
            return false;
        }
        let offset = v_sub(self.camera.position, self.camera.target);
        let dist = v_len(offset).max(0.5);
        let factor = (1.0 - delta_y * 0.09).clamp(0.65, 1.45);
        let next_dist = (dist * factor).clamp(1.0, 200.0);
        let dir = v_normalize(offset);
        self.camera.position = v_add(self.camera.target, v_scale(dir, next_dist));
        true
    }
}

/// Helper returning the camera for a given preset.
pub fn camera_preset(preset: CameraPreset) -> SceneCamera {
    match preset {
        CameraPreset::Perspective | CameraPreset::Reset => SceneCamera::default(),
        CameraPreset::Top => SceneCamera {
            position: [0.0, 18.0, 0.01],
            target: [0.0, 0.0, 0.0],
            fov_deg: 50.0,
        },
        CameraPreset::Front => SceneCamera {
            position: [0.0, 2.5, 14.0],
            target: [0.0, 1.0, 0.0],
            fov_deg: 50.0,
        },
    }
}

/// Renders the interactive 3D viewport element.
pub fn viewport_element<T: 'static>(
    entity: Entity<T>,
    get_state: impl Fn(&T) -> (&ViewportState, &SceneDoc, Option<usize>) + Copy + 'static,
    get_state_mut: impl Fn(&mut T) -> (&mut ViewportState, &SceneDoc, Option<usize>) + Copy + 'static,
    on_event: impl Fn(&mut T, ViewportEvent, &mut Window, &mut gpui::Context<T>) + Copy + 'static,
    on_notify: impl Fn(&mut gpui::Context<T>) + Copy + 'static,
) -> impl IntoElement {
    let prepaint = {
        let entity = entity.clone();
        move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            entity.update(cx, |this, _| {
                let (vp, _, _) = get_state_mut(this);
                vp.last_size = [w, h];
            });
            window.insert_hitbox(bounds, HitboxBehavior::Normal)
        }
    };

    let paint = {
        let entity = entity.clone();
        move |bounds: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, cx: &mut App| {
            let origin = [f32::from(bounds.origin.x), f32::from(bounds.origin.y)];
            let size_px = [f32::from(bounds.size.width).max(1.0), f32::from(bounds.size.height).max(1.0)];

            let (cam, gizmo, selected, timecycle, plan_cache, nodes, camera_pos) = {
                let snapshot = entity.read(cx);
                let (vp, doc, selected) = get_state(snapshot);
                let cam = vp.camera.clone();
                let gizmo = vp.gizmo;
                let timecycle = doc.timecycle.clone();
                let plan_cache = vp.plan_cache.clone();
                let nodes: Vec<SceneNode> = doc
                    .nodes
                    .iter()
                    .enumerate()
                    .map(|(i, n)| vp.preview_node(i).cloned().unwrap_or_else(|| n.clone()))
                    .collect();
                let camera_pos = cam.position;
                (cam, gizmo, selected, timecycle, plan_cache, nodes, camera_pos)
            };
            let font = window.text_style().to_run(0).font;

            let bg = sky_color(&timecycle);
            window.paint_quad(fill(bounds, bg));

            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                let view = CameraBasis::from_camera(&cam, size_px[0], size_px[1]);

                // 1. XZ ground grid (-10..=10)
                let grid_color = rgba(180, 195, 220, if timecycle == "night" { 0.16 } else { 0.22 });
                let grid_major = rgba(210, 225, 245, if timecycle == "night" { 0.30 } else { 0.36 });
                for i in -10..=10 {
                    let v = i as f32;
                    let color = if i == 0 { grid_major } else { grid_color };
                    let width = if i == 0 { 1.25 } else { 1.0 };
                    paint_world_line(window, &view, origin, [-10.0, 0.0, v], [10.0, 0.0, v], color, width);
                    paint_world_line(window, &view, origin, [v, 0.0, -10.0], [v, 0.0, 10.0], color, width);
                }

                // 2. RGB world axes (+X red, +Y green, +Z blue)
                paint_world_line(window, &view, origin, [0.0, 0.0, 0.0], [3.5, 0.0, 0.0], rgba(235, 75, 75, 0.95), 2.0);
                paint_world_line(window, &view, origin, [0.0, 0.0, 0.0], [0.0, 3.5, 0.0], rgba(75, 210, 110, 0.95), 2.0);
                paint_world_line(window, &view, origin, [0.0, 0.0, 0.0], [0.0, 0.0, 3.5], rgba(75, 145, 245, 0.95), 2.0);

                // 3. Collect all box faces (node unit boxes or .plan.json wall blockouts)
                let mut faces: Vec<DrawFace> = Vec::new();
                let mut wire_edges: Vec<([f32; 3], [f32; 3], Hsla, f32)> = Vec::new();

                for (idx, node) in nodes.iter().enumerate() {
                    let is_sel = selected == Some(idx);
                    let base_rgb = if is_sel {
                        (56u8, 189u8, 248u8)
                    } else if node.asset_id.is_some() {
                        (180u8, 198u8, 224u8)
                    } else {
                        (142u8, 158u8, 184u8)
                    };
                    let wire_color = if is_sel {
                        rgba(125, 232, 255, 0.98)
                    } else {
                        rgba(220, 232, 248, 0.55)
                    };

                    if let Some(asset_id) = &node.asset_id {
                        if let Some(wall_boxes) = plan_cache.get(asset_id) {
                            for wb in wall_boxes {
                                let corners = plan_box_corners(wb, node);
                                push_box_geometry(
                                    &corners,
                                    &view,
                                    base_rgb,
                                    wire_color,
                                    if is_sel { 1.5 } else { 1.0 },
                                    &mut faces,
                                    &mut wire_edges,
                                );
                            }
                            continue;
                        }
                    }

                    let corners = unit_box_corners(node);
                    push_box_geometry(
                        &corners,
                        &view,
                        base_rgb,
                        wire_color,
                        if is_sel { 1.75 } else { 1.0 },
                        &mut faces,
                        &mut wire_edges,
                    );
                }

                // Painter's algorithm sort (far -> near)
                faces.sort_by(|a, b| b.depth.partial_cmp(&a.depth).unwrap_or(std::cmp::Ordering::Equal));
                let light = v_normalize([0.45, 0.80, 0.40]);

                for face in &faces {
                    let shade = 0.42 + 0.58 * v_dot(face.normal, light).max(0.0);
                    let r = (face.rgb.0 as f32 * shade).clamp(0.0, 255.0) as u8;
                    let g = (face.rgb.1 as f32 * shade).clamp(0.0, 255.0) as u8;
                    let b = (face.rgb.2 as f32 * shade).clamp(0.0, 255.0) as u8;
                    paint_polygon(window, origin, &face.pts, rgba(r, g, b, 0.90));
                }
                for (a, b, color, width) in &wire_edges {
                    paint_world_line(window, &view, origin, *a, *b, *color, *width);
                }

                // Node labels
                for (idx, node) in nodes.iter().enumerate() {
                    if let Some((sx, sy, _)) = view.project([node.position[0], node.position[1] + node.scale[1] * 0.65, node.position[2]]) {
                        let color = if selected == Some(idx) {
                            rgba(186, 240, 255, 1.0)
                        } else {
                            rgba(225, 232, 242, 0.85)
                        };
                        paint_text(window, cx, &font, [origin[0] + sx + 6.0, origin[1] + sy - 10.0], &node.name, color, 11.0);
                    }
                }

                // 4. Interactive 3D Transform Gizmo on selected node
                if let Some(idx) = selected {
                    if let Some(node) = nodes.get(idx) {
                        let dist = v_len(v_sub(camera_pos, node.position)).max(0.5);
                        let arm = gizmo_arm_length(dist);
                        let axes: [([f32; 3], Hsla, &str); 3] = [
                            ([1.0, 0.0, 0.0], rgba(244, 67, 54, 1.0), "X"),
                            ([0.0, 1.0, 0.0], rgba(76, 175, 80, 1.0), "Y"),
                            ([0.0, 0.0, 1.0], rgba(33, 150, 243, 1.0), "Z"),
                        ];
                        if let Some((ox, oy, _)) = view.project(node.position) {
                            for (dir, color, label) in axes {
                                let tip = v_add(node.position, v_scale(dir, arm));
                                if let Some((tx, ty, _)) = view.project(tip) {
                                    paint_screen_line(
                                        window,
                                        [origin[0] + ox, origin[1] + oy],
                                        [origin[0] + tx, origin[1] + ty],
                                        color,
                                        3.0,
                                    );
                                    let handle_sz = match gizmo {
                                        GizmoMode::Scale => 9.0,
                                        GizmoMode::Rotate => 8.0,
                                        GizmoMode::Move => 8.0,
                                    };
                                    let hbounds = Bounds {
                                        origin: point(px(origin[0] + tx - handle_sz * 0.5), px(origin[1] + ty - handle_sz * 0.5)),
                                        size: size(px(handle_sz), px(handle_sz)),
                                    };
                                    window.paint_quad(fill(hbounds, color));
                                    paint_text(window, cx, &font, [origin[0] + tx + 7.0, origin[1] + ty - 7.0], label, color, 11.0);
                                }
                            }
                        }
                    }
                }

                // Subtle camera readout HUD in bottom-left corner
                let hud = format!(
                    "cam ({:.1}, {:.1}, {:.1}) · fov {:.0}°",
                    camera_pos[0], camera_pos[1], camera_pos[2], cam.fov_deg
                );
                paint_text(window, cx, &font, [origin[0] + 10.0, origin[1] + size_px[1] - 20.0], &hud, rgba(210, 222, 240, 0.72), 11.0);
            });

            // Mouse handlers
            let to_local = move |pos: Point<Pixels>| [f32::from(pos.x) - origin[0], f32::from(pos.y) - origin[1]];

            window.on_mouse_event({
                let (entity, hitbox) = (entity.clone(), hitbox.clone());
                move |e: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                        return;
                    }
                    if !matches!(e.button, MouseButton::Left | MouseButton::Right) {
                        return;
                    }
                    let local = to_local(e.position);
                    entity.update(cx, |this, cx| {
                        let (vp, doc, selected) = get_state_mut(this);
                        let doc_clone = doc.clone();
                        vp.pointer_down(e.button, e.modifiers.shift, local, &doc_clone, selected);
                        on_notify(cx);
                    });
                    cx.stop_propagation();
                }
            });

            window.on_mouse_event({
                let entity = entity.clone();
                move |e: &MouseMoveEvent, phase, _window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let local = to_local(e.position);
                    entity.update(cx, |this, cx| {
                        let (vp, _, _) = get_state_mut(this);
                        if vp.pointer_move(local) {
                            on_notify(cx);
                        }
                    });
                }
            });

            window.on_mouse_event({
                let entity = entity.clone();
                move |e: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let local = to_local(e.position);
                    entity.update(cx, |this, cx| {
                        let (vp, doc, _) = get_state_mut(this);
                        if vp.drag.is_none() {
                            return;
                        }
                        let doc_clone = doc.clone();
                        let evt = vp.pointer_up(local, &doc_clone);
                        on_event(this, evt, window, cx);
                        on_notify(cx);
                    });
                }
            });

            window.on_mouse_event({
                let (entity, hitbox) = (entity.clone(), hitbox.clone());
                move |e: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    let dy = match e.delta {
                        ScrollDelta::Lines(lines) => lines.y,
                        ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 40.0,
                    };
                    entity.update(cx, |this, cx| {
                        let (vp, _, _) = get_state_mut(this);
                        if vp.scroll(dy) {
                            on_notify(cx);
                        }
                    });
                    cx.stop_propagation();
                }
            });
        }
    };

    div()
        .id("sk-viewport")
        .accessibility_id("sk-viewport")
        .role(Role::Canvas)
        .size_full()
        .overflow_hidden()
        .child(canvas(prepaint, paint).size_full())
}

// ---------------------------------------------------------------------------
// Projection, geometry & hit-testing helpers
// ---------------------------------------------------------------------------

struct CameraBasis {
    pos: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    forward: [f32; 3],
    focal: f32,
    half_w: f32,
    half_h: f32,
    height: f32,
    fov_deg: f32,
}

impl CameraBasis {
    fn from_camera(cam: &SceneCamera, width: f32, height: f32) -> Self {
        let forward = v_normalize(v_sub(cam.target, cam.position));
        let world_up = if v_dot(forward, [0.0, 1.0, 0.0]).abs() > 0.99 {
            [0.0, 0.0, -1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let right = v_normalize(v_cross(forward, world_up));
        let up = v_cross(right, forward);
        let fov_deg = cam.fov_deg.clamp(15.0, 120.0);
        let half_h = height * 0.5;
        let half_w = width * 0.5;
        let focal = half_h / (fov_deg.to_radians() * 0.5).tan().max(0.01);
        Self { pos: cam.position, right, up, forward, focal, half_w, half_h, height, fov_deg }
    }

    fn project(&self, p: [f32; 3]) -> Option<(f32, f32, f32)> {
        let d = v_sub(p, self.pos);
        let vz = v_dot(d, self.forward);
        if vz <= 0.05 || !vz.is_finite() {
            return None;
        }
        let vx = v_dot(d, self.right);
        let vy = v_dot(d, self.up);
        let sx = self.half_w + (vx / vz) * self.focal;
        let sy = self.half_h - (vy / vz) * self.focal;
        if sx.is_finite() && sy.is_finite() {
            Some((sx, sy, vz))
        } else {
            None
        }
    }

    fn world_per_pixel(&self, dist: f32) -> f32 {
        dist * (self.fov_deg.to_radians() * 0.5).tan() * 2.0 / self.height.max(1.0)
    }
}

struct DrawFace {
    pts: [[f32; 2]; 4],
    normal: [f32; 3],
    depth: f32,
    rgb: (u8, u8, u8),
}

const BOX_FACES: [[usize; 4]; 6] = [
    [0, 1, 2, 3], // -Y bottom
    [4, 7, 6, 5], // +Y top
    [0, 4, 5, 1], // -Z back
    [3, 2, 6, 7], // +Z front
    [0, 3, 7, 4], // -X left
    [1, 5, 6, 2], // +X right
];

const BOX_EDGES: [[usize; 2]; 12] = [
    [0, 1], [1, 2], [2, 3], [3, 0],
    [4, 5], [5, 6], [6, 7], [7, 4],
    [0, 4], [1, 5], [2, 6], [3, 7],
];

fn unit_box_corners(node: &SceneNode) -> [[f32; 3]; 8] {
    let local: [[f32; 3]; 8] = [
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, -0.5, 0.5],
        [-0.5, -0.5, 0.5],
        [-0.5, 0.5, -0.5],
        [0.5, 0.5, -0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    local.map(|p| transform_point(p, node))
}

fn plan_box_corners(wb: &PlanBox, node: &SceneNode) -> [[f32; 3]; 8] {
    let (hx, hy, hz) = (wb.half_extents[0], wb.half_extents[1], wb.half_extents[2]);
    let yaw = wb.yaw_deg.to_radians();
    let (sy, cy) = yaw.sin_cos();
    let local: [[f32; 3]; 8] = [
        [-hx, -hy, -hz],
        [hx, -hy, -hz],
        [hx, -hy, hz],
        [-hx, -hy, hz],
        [-hx, hy, -hz],
        [hx, hy, -hz],
        [hx, hy, hz],
        [-hx, hy, hz],
    ];
    local.map(|p| {
        let plan_p = [
            wb.center[0] + p[0] * cy - p[2] * sy,
            wb.center[1] + p[1],
            wb.center[2] + p[0] * sy + p[2] * cy,
        ];
        transform_point(plan_p, node)
    })
}

fn transform_point(p: [f32; 3], node: &SceneNode) -> [f32; 3] {
    let scaled = [p[0] * node.scale[0], p[1] * node.scale[1], p[2] * node.scale[2]];
    let rotated = rotate_xyz(scaled, node.rotation_deg);
    v_add(rotated, node.position)
}

fn rotate_xyz(p: [f32; 3], deg: [f32; 3]) -> [f32; 3] {
    let (sx, cx) = deg[0].to_radians().sin_cos();
    let (sy, cy) = deg[1].to_radians().sin_cos();
    let (sz, cz) = deg[2].to_radians().sin_cos();
    // Rx
    let y1 = p[1] * cx - p[2] * sx;
    let z1 = p[1] * sx + p[2] * cx;
    let x1 = p[0];
    // Ry
    let x2 = x1 * cy + z1 * sy;
    let z2 = -x1 * sy + z1 * cy;
    let y2 = y1;
    // Rz
    [x2 * cz - y2 * sz, x2 * sz + y2 * cz, z2]
}

fn push_box_geometry(
    corners: &[[f32; 3]; 8],
    view: &CameraBasis,
    rgb: (u8, u8, u8),
    wire_color: Hsla,
    wire_width: f32,
    faces: &mut Vec<DrawFace>,
    wire_edges: &mut Vec<([f32; 3], [f32; 3], Hsla, f32)>,
) {
    let projected: [Option<(f32, f32, f32)>; 8] = corners.map(|c| view.project(c));
    for [a, b, c, d] in BOX_FACES {
        let (Some(pa), Some(pb), Some(pc), Some(pd)) = (projected[a], projected[b], projected[c], projected[d]) else {
            continue;
        };
        let e1 = v_sub(corners[b], corners[a]);
        let e2 = v_sub(corners[c], corners[a]);
        let normal = v_normalize(v_cross(e1, e2));
        let center = v_scale(v_add(v_add(corners[a], corners[b]), v_add(corners[c], corners[d])), 0.25);
        let to_cam = v_sub(view.pos, center);
        if v_dot(normal, to_cam) <= 0.0 {
            continue;
        }
        let depth = (pa.2 + pb.2 + pc.2 + pd.2) * 0.25;
        faces.push(DrawFace {
            pts: [[pa.0, pa.1], [pb.0, pb.1], [pc.0, pc.1], [pd.0, pd.1]],
            normal,
            depth,
            rgb,
        });
    }
    for [a, b] in BOX_EDGES {
        wire_edges.push((corners[a], corners[b], wire_color, wire_width));
    }
}

fn gizmo_arm_length(dist: f32) -> f32 {
    (dist * 0.14).clamp(0.8, 12.0)
}

fn hit_test_gizmo(view: &CameraBasis, origin: [f32; 3], mouse: [f32; 2]) -> Option<(usize, [f32; 2], f32)> {
    let dist = v_len(v_sub(view.pos, origin)).max(0.5);
    let arm = gizmo_arm_length(dist);
    let (ox, oy, _) = view.project(origin)?;
    let dirs = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut best: Option<(usize, [f32; 2], f32, f32)> = None;
    for (axis, dir) in dirs.iter().enumerate() {
        let tip = v_add(origin, v_scale(*dir, arm));
        let Some((tx, ty, _)) = view.project(tip) else { continue };
        let d = point_to_segment_dist(mouse, [ox, oy], [tx, ty]);
        if d <= 14.0 {
            let sx = tx - ox;
            let sy = ty - oy;
            let len = sx.hypot(sy).max(1.0);
            if best.is_none_or(|b| d < b.3) {
                best = Some((axis, [sx / len, sy / len], view.world_per_pixel(dist), d));
            }
        }
    }
    best.map(|(axis, screen_axis, wpp, _)| (axis, screen_axis, wpp))
}

fn hit_test_nodes(
    view: &CameraBasis,
    doc: &SceneDoc,
    plan_cache: &HashMap<String, Vec<PlanBox>>,
    mouse: [f32; 2],
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (idx, node) in doc.nodes.iter().enumerate() {
        let mut hit_depth: Option<f32> = None;
        if let Some(asset_id) = &node.asset_id {
            if let Some(boxes) = plan_cache.get(asset_id) {
                for wb in boxes {
                    let corners = plan_box_corners(wb, node);
                    if let Some(d) = box_hit_depth(view, &corners, mouse) {
                        hit_depth = Some(hit_depth.map_or(d, |cur| cur.min(d)));
                    }
                }
            }
        }
        if hit_depth.is_none() {
            let corners = unit_box_corners(node);
            hit_depth = box_hit_depth(view, &corners, mouse);
        }
        if hit_depth.is_none() {
            if let Some((sx, sy, z)) = view.project(node.position) {
                if (mouse[0] - sx).hypot(mouse[1] - sy) <= 18.0 {
                    hit_depth = Some(z);
                }
            }
        }
        if let Some(d) = hit_depth {
            if best.is_none_or(|b| d < b.1) {
                best = Some((idx, d));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

fn box_hit_depth(view: &CameraBasis, corners: &[[f32; 3]; 8], mouse: [f32; 2]) -> Option<f32> {
    let projected: [Option<(f32, f32, f32)>; 8] = corners.map(|c| view.project(c));
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut sum_z = 0.0;
    let mut count = 0usize;
    for p in projected.into_iter().flatten() {
        min_x = min_x.min(p.0);
        min_y = min_y.min(p.1);
        max_x = max_x.max(p.0);
        max_y = max_y.max(p.1);
        sum_z += p.2;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let pad = 4.0;
    if mouse[0] >= min_x - pad && mouse[0] <= max_x + pad && mouse[1] >= min_y - pad && mouse[1] <= max_y + pad {
        Some(sum_z / count as f32)
    } else {
        None
    }
}

fn point_to_segment_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    if len2 < 1e-4 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len2).clamp(0.0, 1.0);
    let q = [a[0] + ab[0] * t, a[1] + ab[1] * t];
    (p[0] - q[0]).hypot(p[1] - q[1])
}

// ---------------------------------------------------------------------------
// GPUI painting helpers
// ---------------------------------------------------------------------------

fn paint_world_line(
    window: &mut Window,
    view: &CameraBasis,
    origin: [f32; 2],
    a: [f32; 3],
    b: [f32; 3],
    color: Hsla,
    width: f32,
) {
    let (Some((ax, ay, _)), Some((bx, by, _))) = (view.project(a), view.project(b)) else {
        return;
    };
    paint_screen_line(window, [origin[0] + ax, origin[1] + ay], [origin[0] + bx, origin[1] + by], color, width);
}

fn paint_screen_line(window: &mut Window, a: [f32; 2], b: [f32; 2], color: Hsla, width: f32) {
    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(point(px(a[0]), px(a[1])));
    builder.line_to(point(px(b[0]), px(b[1])));
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_polygon(window: &mut Window, origin: [f32; 2], pts: &[[f32; 2]; 4], color: Hsla) {
    let mut builder = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule: gpui::FillRule::NonZero }));
    builder.move_to(point(px(origin[0] + pts[0][0]), px(origin[1] + pts[0][1])));
    for p in &pts[1..] {
        builder.line_to(point(px(origin[0] + p[0]), px(origin[1] + p[1])));
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_text(
    window: &mut Window,
    cx: &mut App,
    font: &gpui::Font,
    pos: [f32; 2],
    text: &str,
    color: Hsla,
    font_px: f32,
) {
    if text.is_empty() {
        return;
    }
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(SharedString::from(text.to_owned()), px(font_px), &[run], None);
    let height = f32::from(line.ascent) + f32::from(line.descent);
    let _ = line.paint(point(px(pos[0]), px(pos[1])), px(height.max(1.0)), gpui::TextAlign::Left, None, window, cx);
}

fn sky_color(timecycle: &str) -> Hsla {
    match timecycle {
        "sunset" => rgba(44, 34, 48, 1.0),
        "night" => rgba(15, 20, 32, 1.0),
        "fog" => rgba(46, 54, 62, 1.0),
        _ => rgba(26, 33, 46, 1.0),
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    let mut c: Hsla = gpui::rgb(((r as u32) << 16) | ((g as u32) << 8) | (b as u32)).into();
    c.a = a;
    c
}

fn read_vec3(v: Option<&serde_json::Value>) -> Option<[f32; 3]> {
    let arr = v?.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    Some([arr[0].as_f64()? as f32, arr[1].as_f64()? as f32, arr[2].as_f64()? as f32])
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn v_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn v_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn v_scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn v_dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn v_cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn v_len(a: [f32; 3]) -> f32 {
    v_dot(a, a).sqrt()
}

fn v_normalize(a: [f32; 3]) -> [f32; 3] {
    let l = v_len(a);
    if l > 1e-6 { v_scale(a, 1.0 / l) } else { [0.0, 0.0, 1.0] }
}
