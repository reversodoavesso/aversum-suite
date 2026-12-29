//! Interactive isometric / orbit 3D blockout preview for Plandra CAD.
//!
//! Renders `creative::compile_floorplan(doc)` directly via GPUI `canvas()` and
//! `PathBuilder` / `window.paint_path`:
//! - room floor slabs and detected room polygons,
//! - road slabs (`boxes[]`),
//! - extruded wall `pieces[]` (solid, below_sill, above_lintel — real door/window cutouts),
//! - fixture boxes (`obb`).
//!
//! Left-drag orbits yaw/pitch; scroll wheel zooms in and out.

use creative::{FloorplanDoc, compile_floorplan};
use gpui::{
    App, Bounds, Context, DispatchPhase, Entity, Hitbox, HitboxBehavior, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, PathBuilder, Pixels, Point, Role, ScrollDelta, ScrollEvent,
    StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px,
};
use kit::Palette;
use serde_json::Value;

/// Orbit camera state for the 3D blockout viewport.
#[derive(Clone, Debug)]
pub struct Preview3D {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub target: [f32; 3],
    drag: Option<([f32; 2], f32, f32)>,
}

impl Default for Preview3D {
    fn default() -> Self {
        Self {
            yaw: 0.65,
            pitch: 0.56,
            zoom: 42.0,
            target: [3.0, 1.0, 2.0],
            drag: None,
        }
    }
}

impl Preview3D {
    /// Centre the orbit target on the floorplan's 2D bounds and choose a readable zoom.
    pub fn fit_to_doc(&mut self, doc: &FloorplanDoc) {
        if let Some(b) = creative::plan_edit::bounds(doc) {
            let cx = (b.min.x + b.max.x) * 0.5;
            let cz = (b.min.y + b.max.y) * 0.5;
            let span = b.width().max(b.height()).max(4.0);
            self.target = [cx, 1.0, cz];
            self.zoom = (460.0 / span).clamp(8.0, 120.0);
        } else {
            self.target = [3.0, 1.0, 2.0];
            self.zoom = 42.0;
        }
    }

    pub fn element<V: 'static>(
        &self,
        state: fn(&mut V) -> &mut Preview3D,
        doc_of: fn(&V) -> FloorplanDoc,
        cx: &mut Context<V>,
    ) -> impl IntoElement {
        let entity: Entity<V> = cx.entity();
        let prepaint = {
            move |bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App| -> Hitbox {
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            }
        };

        let paint = {
            let entity = entity.clone();
            move |bounds: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, cx: &mut App| {
                let palette = Palette::get(cx);
                let (cam, doc) = entity.update(cx, |this, _| (state(this).clone(), doc_of(this)));
                let blockout = compile_floorplan(&doc);
                paint_scene(window, bounds, &cam, &blockout, &palette);

                // Drag to orbit.
                window.on_mouse_event({
                    let entity = entity.clone();
                    let hitbox = hitbox.clone();
                    move |e: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                            return;
                        }
                        if e.button != MouseButton::Left {
                            return;
                        }
                        let pos = [f32::from(e.position.x), f32::from(e.position.y)];
                        entity.update(cx, |this, cx| {
                            let p = state(this);
                            p.drag = Some((pos, p.yaw, p.pitch));
                            cx.notify();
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
                        let pos = [f32::from(e.position.x), f32::from(e.position.y)];
                        entity.update(cx, |this, cx| {
                            let p = state(this);
                            if let Some((start, yaw0, pitch0)) = p.drag {
                                if e.pressed_button != Some(MouseButton::Left) {
                                    p.drag = None;
                                } else {
                                    let dx = pos[0] - start[0];
                                    let dy = pos[1] - start[1];
                                    p.yaw = yaw0 + dx * 0.008;
                                    p.pitch = (pitch0 + dy * 0.008).clamp(0.15, 1.45);
                                }
                                cx.notify();
                            }
                        });
                    }
                });

                window.on_mouse_event({
                    let entity = entity.clone();
                    move |e: &MouseUpEvent, phase, _window, cx| {
                        if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                            return;
                        }
                        entity.update(cx, |this, cx| {
                            let p = state(this);
                            if p.drag.take().is_some() {
                                cx.notify();
                            }
                        });
                    }
                });

                window.on_mouse_event({
                    let entity = entity.clone();
                    let hitbox = hitbox.clone();
                    move |e: &ScrollEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble || !hitbox.should_handle_scroll(window) {
                            return;
                        }
                        let dy = match e.delta {
                            ScrollDelta::Lines(lines) => lines.y,
                            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 24.0,
                        };
                        if dy.abs() < f32::EPSILON {
                            return;
                        }
                        let factor = 1.1_f32.powf(dy.clamp(-12.0, 12.0));
                        entity.update(cx, |this, cx| {
                            let p = state(this);
                            p.zoom = (p.zoom * factor).clamp(5.0, 220.0);
                            cx.notify();
                        });
                        cx.stop_propagation();
                    }
                });
            }
        };

        div()
            .id("preview3d")
            .accessibility_id("preview3d")
            .role(Role::Canvas)
            .size_full()
            .overflow_hidden()
            .child(canvas(prepaint, paint).size_full())
    }
}

struct Quad {
    depth: f32,
    pts: [Point<Pixels>; 4],
    fill: Hsla,
    stroke: Hsla,
}

#[derive(Clone, Copy)]
struct Obb {
    center: [f32; 3],
    half_extents: [f32; 3],
    yaw_deg: f32,
}

fn parse_vec3(v: Option<&Value>) -> Option<[f32; 3]> {
    let arr = v?.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    let x = arr[0].as_f64()? as f32;
    let y = arr[1].as_f64()? as f32;
    let z = arr[2].as_f64()? as f32;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn parse_obb(v: &Value) -> Option<Obb> {
    let center = parse_vec3(v.get("center"))?;
    let half_extents = parse_vec3(v.get("half_extents"))?;
    let yaw_deg = v.get("yaw_deg").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    if !yaw_deg.is_finite() {
        return None;
    }
    Some(Obb { center, half_extents, yaw_deg })
}

fn shade_color(base: Hsla, factor: f32) -> Hsla {
    Hsla {
        l: (base.l * factor).clamp(0.04, 0.96),
        ..base
    }
}

fn project(p: [f32; 3], cam: &Preview3D, origin: [f32; 2], sy: f32, cy: f32, sp: f32, cp: f32) -> (Point<Pixels>, f32) {
    let dx = p[0] - cam.target[0];
    let dy = p[1] - cam.target[1];
    let dz = p[2] - cam.target[2];

    let x1 = dx * cy - dz * sy;
    let z1 = dx * sy + dz * cy;
    let y2 = dy * cp - z1 * sp;
    let z2 = dy * sp + z1 * cp;

    (point(px(origin[0] + x1 * cam.zoom), px(origin[1] - y2 * cam.zoom)), z2)
}

fn push_obb(
    out: &mut Vec<Quad>,
    obb: Obb,
    base_color: Hsla,
    stroke_color: Hsla,
    cam: &Preview3D,
    origin: [f32; 2],
    sy: f32,
    cy: f32,
    sp: f32,
    cp: f32,
) {
    let (ys, yc) = obb.yaw_deg.to_radians().sin_cos();
    let ax = [yc, 0.0, ys];
    let ay = [0.0, 1.0, 0.0];
    let az = [-ys, 0.0, yc];
    let [hx, hy, hz] = obb.half_extents;

    let corner = |sx: f32, sy_sign: f32, sz: f32| -> [f32; 3] {
        [
            obb.center[0] + ax[0] * hx * sx + ay[0] * hy * sy_sign + az[0] * hz * sz,
            obb.center[1] + ax[1] * hx * sx + ay[1] * hy * sy_sign + az[1] * hz * sz,
            obb.center[2] + ax[2] * hx * sx + ay[2] * hy * sy_sign + az[2] * hz * sz,
        ]
    };

    // 8 corners
    let c = [
        corner(-1.0, -1.0, -1.0), // 0
        corner(1.0, -1.0, -1.0),  // 1
        corner(1.0, -1.0, 1.0),   // 2
        corner(-1.0, -1.0, 1.0),  // 3
        corner(-1.0, 1.0, -1.0),  // 4
        corner(1.0, 1.0, -1.0),   // 5
        corner(1.0, 1.0, 1.0),    // 6
        corner(-1.0, 1.0, 1.0),   // 7
    ];

    let sun = [0.42_f32, 0.82, 0.39];
    let faces: [([usize; 4], [f32; 3]); 6] = [
        ([4, 5, 6, 7], ay),                              // +Y top
        ([0, 3, 2, 1], [-ay[0], -ay[1], -ay[2]]),        // -Y bottom
        ([1, 2, 6, 5], ax),                              // +X
        ([3, 0, 4, 7], [-ax[0], -ax[1], -ax[2]]),        // -X
        ([2, 3, 7, 6], az),                              // +Z
        ([0, 1, 5, 4], [-az[0], -az[1], -az[2]]),        // -Z
    ];

    for (idx, normal) in faces {
        let dot = (normal[0] * sun[0] + normal[1] * sun[1] + normal[2] * sun[2]).max(0.0);
        let shade = 0.62 + 0.38 * dot;
        let p0 = project(c[idx[0]], cam, origin, sy, cy, sp, cp);
        let p1 = project(c[idx[1]], cam, origin, sy, cy, sp, cp);
        let p2 = project(c[idx[2]], cam, origin, sy, cy, sp, cp);
        let p3 = project(c[idx[3]], cam, origin, sy, cy, sp, cp);
        let depth = (p0.1 + p1.1 + p2.1 + p3.1) * 0.25;
        out.push(Quad {
            depth,
            pts: [p0.0, p1.0, p2.0, p3.0],
            fill: shade_color(base_color, shade),
            stroke: stroke_color,
        });
    }
}

fn paint_scene(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    cam: &Preview3D,
    blockout: &Value,
    palette: &Palette,
) {
    window.paint_quad(fill(bounds, palette.pane));
    let origin = [
        f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5,
        f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.52,
    ];
    let (sy, cy) = cam.yaw.sin_cos();
    let (sp, cp) = cam.pitch.sin_cos();

    // Ground grid (y = 0)
    let grid_color = palette.text.opacity(0.10);
    let mut grid = PathBuilder::stroke(px(1.0));
    let half = 12_i32;
    let cx0 = cam.target[0].round() as i32;
    let cz0 = cam.target[2].round() as i32;
    for i in -half..=half {
        let x = (cx0 + i) as f32;
        let z = (cz0 + i) as f32;
        let (a, _) = project([x, 0.0, (cz0 - half) as f32], cam, origin, sy, cy, sp, cp);
        let (b, _) = project([x, 0.0, (cz0 + half) as f32], cam, origin, sy, cy, sp, cp);
        grid.move_to(a);
        grid.line_to(b);
        let (c, _) = project([(cx0 - half) as f32, 0.0, z], cam, origin, sy, cy, sp, cp);
        let (d, _) = project([(cx0 + half) as f32, 0.0, z], cam, origin, sy, cy, sp, cp);
        grid.move_to(c);
        grid.line_to(d);
    }
    if let Ok(path) = grid.build() {
        window.paint_path(path, grid_color);
    }

    let mut quads: Vec<Quad> = Vec::new();
    let slab_stroke = palette.border.opacity(0.65);

    // 1. Roads (`boxes[]`)
    if let Some(roads) = blockout.get("roads").and_then(Value::as_array) {
        let road_color = palette.text_muted.opacity(0.35);
        for road in roads {
            if let Some(boxes) = road.get("boxes").and_then(Value::as_array) {
                for b in boxes {
                    if let Some(obb) = parse_obb(b) {
                        push_obb(&mut quads, obb, road_color, slab_stroke, cam, origin, sy, cy, sp, cp);
                    }
                }
            }
        }
    }

    // 2. Room floor slabs (`rooms[]`)
    if let Some(rooms) = blockout.get("rooms").and_then(Value::as_array) {
        let room_color = palette.selected.opacity(0.85);
        for room in rooms {
            let Some(orig) = parse_vec3(room.get("origin")) else { continue };
            let Some(sz) = parse_vec3(room.get("size")) else { continue };
            let obb = Obb {
                center: [orig[0] + sz[0] * 0.5, 0.02, orig[2] + sz[2] * 0.5],
                half_extents: [sz[0] * 0.5, 0.02, sz[2] * 0.5],
                yaw_deg: 0.0,
            };
            push_obb(&mut quads, obb, room_color, palette.accent.opacity(0.45), cam, origin, sy, cy, sp, cp);
        }
    }

    // 3. Wall `pieces[]` (real door/window cutouts!)
    let wall_solid = palette.text.opacity(0.88);
    let wall_cut = palette.text.opacity(0.76);
    let wall_stroke = palette.pane.opacity(0.72);
    if let Some(walls) = blockout.get("walls").and_then(Value::as_array) {
        for wall in walls {
            if let Some(pieces) = wall.get("pieces").and_then(Value::as_array) {
                for piece in pieces {
                    let Some(obb) = parse_obb(piece) else { continue };
                    let kind = piece.get("kind").and_then(Value::as_str).unwrap_or("solid");
                    let color = if kind == "solid" { wall_solid } else { wall_cut };
                    push_obb(&mut quads, obb, color, wall_stroke, cam, origin, sy, cy, sp, cp);
                }
            }
        }
    }

    // 4. Fixture boxes (`fixtures[].obb`)
    let fixture_color = palette.accent.opacity(0.85);
    let fixture_stroke = palette.pane.opacity(0.65);
    if let Some(fixtures) = blockout.get("fixtures").and_then(Value::as_array) {
        for fixture in fixtures {
            if let Some(obb) = fixture.get("obb").and_then(parse_obb) {
                push_obb(&mut quads, obb, fixture_color, fixture_stroke, cam, origin, sy, cy, sp, cp);
            }
        }
    }

    // Painter's algorithm: furthest (smallest depth) first.
    quads.sort_by(|a, b| a.depth.total_cmp(&b.depth));

    for q in quads {
        let mut fill_path = PathBuilder::fill();
        fill_path.move_to(q.pts[0]);
        fill_path.line_to(q.pts[1]);
        fill_path.line_to(q.pts[2]);
        fill_path.line_to(q.pts[3]);
        fill_path.close();
        if let Ok(path) = fill_path.build() {
            window.paint_path(path, q.fill);
        }

        let mut stroke_path = PathBuilder::stroke(px(1.0));
        stroke_path.move_to(q.pts[0]);
        stroke_path.line_to(q.pts[1]);
        stroke_path.line_to(q.pts[2]);
        stroke_path.line_to(q.pts[3]);
        stroke_path.close();
        if let Ok(path) = stroke_path.build() {
            window.paint_path(path, q.stroke);
        }
    }
}
