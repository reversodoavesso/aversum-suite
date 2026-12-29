//! The shared 2D canvas at work: every primitive of its painter once, and a rectangle to select, move and resize.
//!
//! It is a suite app with nothing for agents: it is `closed`, so no door is opened and it needs no line in
//! `commands.txt`. `scripts/try-app.ps1` drives it by the ids `canvas`, `canvas-readout`, `canvas-zoom-*`,
//! `demo-event` (the last press, release or key), `demo-paint` (what the drawing of the frame before cost) and the
//! buttons `demo-grid`, `demo-rulers`, `demo-flip` and `demo-stress`.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{cell::Cell, time::Instant};

use apps::canvas2d::{self, Align, Canvas2D, HANDLE_PX, HandleState, Key, KeyEvent, Label, Painter, PointerButton, PointerEvent, PointerKind, Stroke};
use creative::geom2d::{Rect2, Vec2};
use creative::vector_edit::{FillRule, PathData};
use creative::view2d::{self, CursorHint, DragEnd, DragPhase, DragTracker, GuideKind, Handle, MarqueeMode, ResizeOpts, SnapGeometry, SnapGuide, SnapKind, SnapResult, SnapSettings};
use gpui::{InteractiveElement, Role, StatefulInteractiveElement};
use suite::prelude::*;

acts! {
    Stress,
    Rulers,
    Grid,
    Flip,
}

/// The grid of the drawing, in metres.
const GRID: f32 = 0.25;

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Nothing,
    Move { from: Rect2 },
    Resize { handle: Handle, from: Rect2 },
    Marquee { to: Vec2 },
}

struct Demo {
    canvas: Canvas2D,
    /// The one thing that can be edited, in metres.
    rect: Rect2,
    there: bool,
    selected: bool,
    hot: Option<Handle>,
    drag: DragTracker,
    pressed_at: Vec2,
    doing: Doing,
    snap: Option<SnapResult>,
    /// Points the rectangle lines up with.
    marks: Vec<Vec2>,
    stress: bool,
    walls: Vec<(Vec2, Vec2)>,
    last: String,
    began: Cell<Option<Instant>>,
    took: Cell<f32>,
}

impl EventEmitter<Note> for Demo {}

impl Demo {
    fn bounds(&self) -> Rect2 {
        Rect2::from_points(v(-0.5, if self.stress { -7.5 } else { 0.25 }), v(18.5, 9.75))
    }

    fn reach(&self) -> f32 {
        self.canvas.camera().view_len_to_world(HANDLE_PX / 2.0 + 3.0)
    }

    fn snapped(&self, world: Vec2) -> SnapResult {
        let settings = SnapSettings { grid: Some(GRID), midpoints: false, on_segments: false, intersections: false, ..SnapSettings::default() };
        view2d::snap(world, None, &SnapGeometry { points: &self.marks, segments: &[] }, self.canvas.camera().zoom, &settings)
    }

    fn abandon(&mut self) {
        if let Doing::Move { from } | Doing::Resize { from, .. } = self.doing {
            self.rect = from;
        }
        self.drag.cancel();
        (self.doing, self.snap) = (Doing::Nothing, None);
    }

    fn pointer(&mut self, e: &PointerEvent) {
        if e.kind != PointerKind::Move {
            self.last = format!("{:?} {:?} x{}", e.kind, e.button, e.clicks);
        }
        match (e.kind, e.button) {
            (PointerKind::Down, PointerButton::Left) => {
                self.drag.press(e.view);
                self.pressed_at = e.world;
                let handle = if self.there && self.selected { view2d::hit_handle(self.rect, e.world, self.reach()) } else { None };
                self.doing = match handle {
                    Some(handle) => Doing::Resize { handle, from: self.rect },
                    None if self.there && self.rect.contains(e.world) => {
                        self.selected = true;
                        Doing::Move { from: self.rect }
                    }
                    None => Doing::Marquee { to: e.world },
                };
            }
            (PointerKind::Down, PointerButton::Right) => self.selected = false,
            (PointerKind::Move, PointerButton::Left) => {
                if matches!(self.drag.update(e.view), DragPhase::Started | DragPhase::Dragging) {
                    match self.doing {
                        Doing::Move { from } => {
                            // The corner follows the pointer and lands on the grid, or lines up with a mark.
                            let snap = self.snapped(from.min.add(e.world.sub(self.pressed_at)));
                            let by = snap.point.sub(from.min);
                            self.rect = Rect2 { min: from.min.add(by), max: from.max.add(by) };
                            self.snap = Some(snap);
                        }
                        Doing::Resize { handle, from } => {
                            let snap = self.snapped(e.world);
                            self.rect = view2d::resize_rect(from, handle, snap.point, ResizeOpts { keep_aspect: e.mods.shift, from_center: e.mods.alt, min_size: GRID });
                            self.snap = Some(snap);
                        }
                        Doing::Marquee { .. } => self.doing = Doing::Marquee { to: e.world },
                        Doing::Nothing => {}
                    }
                }
            }
            (PointerKind::Up, PointerButton::Left) => {
                let end = self.drag.release(e.view);
                if let Doing::Marquee { to } = self.doing {
                    let band = view2d::marquee(self.pressed_at, to);
                    self.selected = self.there
                        && end == DragEnd::Drop
                        && match view2d::marquee_mode(self.drag.start_view(), e.view) {
                            MarqueeMode::Window => view2d::rect_contains_rect(band, self.rect),
                            MarqueeMode::Crossing => view2d::rect_intersects_rect(band, self.rect),
                        };
                }
                (self.doing, self.snap) = (Doing::Nothing, None);
            }
            (PointerKind::Cancel, _) => self.abandon(),
            _ => {}
        }
        // What is under the pointer, and the cursor that says what a press would do.
        let handle = match self.doing {
            Doing::Resize { handle, .. } => Some(handle),
            Doing::Nothing if self.there && self.selected => view2d::hit_handle(self.rect, e.world, self.reach()),
            _ => None,
        };
        self.hot = handle;
        let hint = match (self.doing, handle) {
            (_, Some(handle)) => view2d::handle_cursor(self.canvas.camera().map_handle(handle)),
            (Doing::Marquee { .. }, _) => CursorHint::Crosshair,
            (Doing::Move { .. }, _) => CursorHint::Move,
            _ if self.there && self.rect.contains(e.world) => CursorHint::Move,
            _ => CursorHint::Default,
        };
        self.canvas.set_cursor(hint);
    }

    fn key(&mut self, e: &KeyEvent) -> bool {
        let step = match e.key {
            Key::Escape => {
                if self.doing == Doing::Nothing {
                    self.selected = false;
                } else {
                    self.abandon();
                }
                Vec2::ZERO
            }
            Key::Delete | Key::Backspace if self.selected => {
                (self.there, self.selected) = (false, false);
                Vec2::ZERO
            }
            Key::Enter => {
                (self.there, self.selected) = (true, true);
                Vec2::ZERO
            }
            Key::Left if self.selected => v(-GRID, 0.0),
            Key::Right if self.selected => v(GRID, 0.0),
            Key::Up if self.selected => v(0.0, GRID),
            Key::Down if self.selected => v(0.0, -GRID),
            _ => return false,
        };
        self.rect = Rect2 { min: self.rect.min.add(step), max: self.rect.max.add(step) };
        self.last = format!("Key {:?}", e.key);
        true
    }

    /// The drawing: one of everything the painter can do, each with its name under it.
    fn draw(&self, p: &mut Painter<'_>) {
        self.began.set(Some(Instant::now()));
        let c = p.palette();
        let ink = Stroke::new(c.text, 1.5);
        let thin = Stroke::new(c.text_muted, 1.0);
        let wash = c.accent.opacity(0.22);
        let name = Label::new(11.0, c.text_muted);
        let column = |i: usize| 0.5 + 2.0 * i as f32;

        // First row: lines and plain shapes.
        let (low, high, under) = (7.6, 8.9, 7.1);
        let x = column(0);
        p.line(v(x, low), v(x + 1.5, high), ink);
        p.text(v(x, under), t!("linha"), &name);

        let x = column(1);
        p.line(v(x, low), v(x + 1.5, high), ink.dashed(8.0, 5.0));
        p.text(v(x, under), t!("tracejada"), &name);

        let x = column(2);
        p.polyline(&[v(x, low), v(x + 0.4, high), v(x + 0.75, low + 0.3), v(x + 1.1, high), v(x + 1.5, low)], false, Stroke::new(c.text, 3.0));
        p.text(v(x, under), t!("polilinha"), &name);

        let x = column(3);
        let around = |cx: f32, cy: f32, r: f32, n: usize| -> Vec<Vec2> { (0..n).map(|i| (90.0 + 360.0 * i as f32 / n as f32).to_radians()).map(|a| v(cx + r * a.cos(), cy + r * a.sin())).collect() };
        p.polyline(&around(x + 0.75, 8.2, 0.7, 5), true, Stroke::new(c.text, 3.0));
        p.text(v(x, under), t!("fechada"), &name);

        let x = column(4);
        p.polygon(&around(x + 0.75, 8.25, 0.7, 6), Some(wash), Some(ink));
        p.text(v(x, under), t!("polígono"), &name);

        let x = column(5);
        p.rect(Rect2::from_points(v(x, low), v(x + 1.5, high)), Some(wash), Some(ink));
        p.text(v(x, under), t!("retângulo"), &name);

        let x = column(6);
        p.circle(v(x + 0.75, 8.25), 0.65, Some(wash), Some(ink));
        p.text(v(x, under), t!("círculo"), &name);

        let x = column(7);
        p.ellipse(v(x + 0.75, 8.25), 0.75, 0.42, None, Some(ink));
        p.ellipse(v(x + 0.75, 8.25), 0.45, 0.22, Some(wash), None);
        p.text(v(x, under), t!("elipse"), &name);

        let x = column(8);
        p.arc(v(x + 0.75, 7.9), 0.75, 0.0, 180.0, ink);
        p.arc(v(x + 0.75, 7.9), 0.45, 30.0, 120.0, Stroke::new(c.text, 3.0));
        p.arc(v(x + 0.75, 7.9), 0.2, 180.0, -180.0, ink.dashed(4.0, 3.0));
        p.text(v(x, under), t!("arco"), &name);

        // Second row: paths with true curves, and text.
        let (low, high, under) = (4.6, 5.9, 4.1);
        let ring = |x: f32| {
            let mut path = PathData::ellipse(v(x + 0.75, 5.25), 0.7, 0.62);
            path.subpaths.extend(PathData::ellipse(v(x + 0.75, 5.25), 0.36, 0.3).subpaths);
            path
        };
        let x = column(0);
        p.path(&ring(x), Some(c.accent.opacity(0.45)), FillRule::EvenOdd, Some(ink));
        p.text(v(x, under), t!("par-ímpar"), &name);

        let x = column(1);
        p.path(&ring(x), Some(c.accent.opacity(0.45)), FillRule::NonZero, Some(ink));
        p.text(v(x, under), t!("não-zero"), &name);

        let wave = |x: f32| {
            let mut path = PathData::new();
            path.move_to(v(x, low)).cubic_to(v(x + 0.1, high + 0.9), v(x + 0.9, low - 0.9), v(x + 1.0, high)).quad_to(v(x + 1.6, high), v(x + 1.5, low));
            path
        };
        let x = column(2);
        p.path(&wave(x), None, FillRule::NonZero, Some(Stroke::new(c.text, 3.0)));
        p.text(v(x, under), t!("curvas"), &name);

        let x = column(3);
        p.path(&wave(x), None, FillRule::NonZero, Some(ink.dashed(7.0, 4.0)));
        p.text(v(x, under), t!("curvas tracejadas"), &name);

        let x = column(4);
        p.line(v(x + 0.75, low), v(x + 0.75, high), thin);
        let big = Label::new(13.0, c.text);
        p.text(v(x + 0.75, 5.6), t!("início"), &big);
        p.text(v(x + 0.75, 5.2), t!("centro"), &big.align(Align::Center));
        p.text(v(x + 0.75, 4.8), t!("fim"), &big.align(Align::End));
        p.text(v(x, under), t!("alinhamento"), &name);

        let x = column(5);
        p.line(v(x, 5.6), v(x + 1.5, 5.6), thin);
        p.text(v(x + 0.1, 5.6), t!("na base"), &big);
        p.line(v(x, 4.9), v(x + 1.5, 4.9), thin);
        p.text(v(x + 0.1, 4.9), t!("no meio"), &big.middle());
        p.text(v(x, under), t!("apoio"), &name);

        let x = column(6);
        p.line(v(x, low), v(x + 1.5, high), ink);
        p.text(v(x + 0.75, 5.25), "3.20 m", &Label::new(12.0, c.text).centered().pill(c.card));
        p.text(v(x, under), t!("etiqueta"), &name);

        let x = column(7);
        p.text_world(v(x, 4.8), "Aa", 0.9, &Label::new(0.0, c.text));
        p.text(v(x, under), t!("texto em metros"), &name);

        let x = column(8);
        p.text(v(x, under), t!("em pixels: no canto"), &name);
        p.in_view(|p| {
            // Fixed to the screen: it stays in its corner whatever the zoom.
            p.rect(Rect2::from_points(v(10.0, 10.0), v(150.0, 44.0)), Some(c.card), Some(thin));
            p.line(v(18.0, 34.0), v(142.0, 34.0), ink.dashed(6.0, 3.0));
            p.text(v(18.0, 26.0), t!("fixo na tela"), &Label::new(12.0, c.text));
        });

        // Third row: the marks of an editor.
        let (low, high, under) = (1.7, 2.9, 1.2);
        let x = column(0);
        for (i, state) in [HandleState::Normal, HandleState::Hot, HandleState::Selected].into_iter().enumerate() {
            p.square_handle(v(x + 0.2 + 0.55 * i as f32, 2.7), state);
            p.round_handle(v(x + 0.2 + 0.55 * i as f32, 2.0), state);
        }
        p.text(v(x, under), t!("alças"), &name);

        let x = column(1);
        p.cross(v(x + 0.15, 2.7), 14.0, ink);
        for (i, kind) in [SnapKind::Grid, SnapKind::Point(0), SnapKind::Midpoint(0), SnapKind::Intersection(0, 1), SnapKind::OnSegment(0)].into_iter().enumerate() {
            p.snap_marker(v(x + 0.15 + 0.33 * i as f32, 2.0), kind);
        }
        p.text(v(x, under), t!("marcas"), &name);

        let x = column(2);
        let found = v(x + 1.25, 2.8);
        p.cross(v(x + 1.25, low), 8.0, thin);
        p.cross(v(x, 2.8), 8.0, thin);
        p.snap_guides(&SnapResult {
            point: found,
            kind: SnapKind::Alignment,
            guides: vec![SnapGuide { from: v(x + 1.25, low), to: found, kind: GuideKind::Vertical }, SnapGuide { from: v(x, 2.8), to: found, kind: GuideKind::Horizontal }],
            angle_deg: None,
        });
        p.text(v(x, under), t!("guias"), &name);

        let x = column(3);
        p.marquee(v(x, low), v(x + 1.5, high), MarqueeMode::Window);
        p.text(v(x, under), t!("janela"), &name);

        let x = column(4);
        p.marquee(v(x + 1.5, low), v(x, high), MarqueeMode::Crossing);
        p.text(v(x, under), t!("cruzamento"), &name);

        let x = column(5);
        p.line(v(x, 1.9), v(x + 1.5, 1.9), Stroke::new(c.text, 3.0));
        p.dimension(v(x, 1.9), v(x + 1.5, 1.9), -26.0, "1.50 m", c.text_muted);
        p.text(v(x, under), t!("cota"), &name);

        for mark in &self.marks {
            p.cross(*mark, 9.0, thin);
        }
        if self.there {
            p.rect(self.rect, Some(c.selected), Some(ink));
        }
        p.text(v(column(7), 3.3), t!("selecione, mova, redimensione"), &name);

        if self.stress {
            p.segments(&self.walls, Stroke::new(c.text, 1.5));
            p.text(v(0.5, -7.3), t!("5000 segmentos"), &name);
        }
    }

    /// What lies over the drawing while it is edited.
    fn draw_over(&self, p: &mut Painter<'_>) {
        // The drawing and its lines are on screen by now: this is what they cost.
        if let Some(began) = self.began.take() {
            self.took.set(began.elapsed().as_secs_f32() * 1000.0);
        }
        let c = p.palette();
        if self.there && self.selected {
            let r = self.rect;
            p.rect(r, None, Some(Stroke::new(c.accent, 1.0)));
            // Outside of it on screen, whichever way y grows.
            let beside = if p.camera().y_up { 24.0 } else { -24.0 };
            p.dimension(r.min, v(r.max.x, r.min.y), beside, &view2d::format_length(r.width(), "m", GRID), c.text_muted);
            p.dimension(v(r.max.x, r.min.y), r.max, beside, &view2d::format_length(r.height(), "m", GRID), c.text_muted);
            for (handle, at) in view2d::handle_positions(r) {
                p.square_handle(at, if self.hot == Some(handle) { HandleState::Hot } else { HandleState::Normal });
            }
        }
        if let Some(snap) = &self.snap {
            p.snap_guides(snap);
        }
        if let Doing::Marquee { to } = self.doing
            && self.drag.is_dragging()
        {
            p.marquee(self.pressed_at, to, view2d::marquee_mode(self.drag.start_view(), self.drag.current_view()));
        }
    }
}

/// A text of the foot that programs can read by its id.
fn told(id: &'static str, text: String) -> impl IntoElement {
    let text = SharedString::from(text);
    div().id(id).accessibility_id(id).role(Role::Label).aria_value(text.clone()).flex_shrink_0().child(text)
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self
            .canvas
            .element("canvas", |this: &mut Self| &mut this.canvas, cx)
            .content(|this, p| this.draw(p))
            .overlay(|this, p| this.draw_over(p))
            .on_pointer(|this, e, _, _| this.pointer(e))
            .on_key(|this, e, _, _| this.key(e));
        v_flex().size_full().child(div().flex_1().min_h_0().child(view)).child(
            kit::status_bar(cx)
                .h(px(40.))
                .child(canvas2d::readout(&self.canvas))
                .child(told("demo-event", self.last.clone()))
                .child(told("demo-paint", format!("{:.2} ms", self.took.get())))
                .child(div().flex_1())
                .child(Button::new("demo-grid", t!("Grade")).compact().on_click(press(cx, Act::Grid)))
                .child(Button::new("demo-rulers", t!("Réguas")).compact().on_click(press(cx, Act::Rulers)))
                .child(Button::new("demo-flip", t!("Inverter Y")).compact().on_click(press(cx, Act::Flip)))
                .child(Button::new("demo-stress", t!("5000 segmentos")).compact().on_click(press(cx, Act::Stress)))
                .child(canvas2d::zoom_bar(&self.canvas, |this: &mut Self| &mut this.canvas, |this| Some(this.bounds()), cx)),
        )
    }
}

impl Part for Demo {
    type Act = Act;
    const INFO: Info = Info::app("canvas2d-demo", m!("Canvas 2D"), IconName::Ruler, Group::Apps, 1180., 760.).moves(&["stress", "rulers", "grid", "flip"]).built().closed();

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        // 5000 short walls in a field below the rest, each turned its own way.
        let walls = (0..5000u32)
            .map(|i| {
                let at = v(0.2 + (i % 100) as f32 * 0.18, -0.9 - (i / 100) as f32 * 0.125);
                let turn = (i.wrapping_mul(2_654_435_761) >> 16) as f32 * 0.001;
                (at, at.add(v(0.15 * turn.cos(), 0.1 * turn.sin())))
            })
            .collect();
        let mut this = Self {
            canvas: Canvas2D::new(50.0, true).with_grid(GRID, 4).with_unit("m"),
            rect: Rect2::from_points(v(14.5, 1.75), v(17.0, 3.0)),
            there: true,
            selected: false,
            hot: None,
            drag: DragTracker::default(),
            pressed_at: Vec2::ZERO,
            doing: Doing::Nothing,
            snap: None,
            marks: vec![v(13.0, 2.5), v(17.25, 5.5)],
            stress: false,
            walls,
            last: String::new(),
            began: Cell::new(None),
            took: Cell::new(0.0),
        };
        this.canvas.fit(this.bounds());
        this
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Stress => {
                self.stress = !self.stress;
                self.canvas.fit(self.bounds());
            }
            Act::Rulers => self.canvas.options.show_rulers ^= true,
            Act::Grid => {
                let options = &mut self.canvas.options;
                (options.show_grid, options.show_axes) = (!options.show_grid, !options.show_grid);
            }
            // The same drawing with y growing downwards, as a picture editor has it.
            Act::Flip => {
                let mut camera = *self.canvas.camera();
                camera.y_up = !camera.y_up;
                self.canvas.set_camera(camera);
                self.canvas.fit(self.bounds());
            }
        }
        done()
    }
}

fn main() {
    suite::run::<Demo>();
}
