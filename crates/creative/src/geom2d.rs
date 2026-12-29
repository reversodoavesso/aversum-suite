//! Pure-Rust 2D geometry, CAD wall extrusion and SVG path builder shared by
//! `Plandra CAD`, `Glifora Vector` and the `Gravora Engine` blockout compiler.

use std::f32::consts::TAU;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::bridge::{FloorplanDoc, FloorplanWall, Point2};

/// 2D Euclidean vector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub const fn from_point(p: Point2) -> Self {
        Self { x: p.x, y: p.y }
    }

    pub const fn to_point(self) -> Point2 {
        Point2 { x: self.x, y: self.y }
    }

    pub fn add(self, other: Self) -> Self {
        Self { x: self.x + other.x, y: self.y + other.y }
    }

    pub fn sub(self, other: Self) -> Self {
        Self { x: self.x - other.x, y: self.y - other.y }
    }

    pub fn scale(self, s: f32) -> Self {
        Self { x: self.x * s, y: self.y * s }
    }

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y
    }

    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn normalized(self) -> Self {
        let l = self.len();
        if l <= 1e-6 { Self::ZERO } else { self.scale(1.0 / l) }
    }

    pub fn perp(self) -> Self {
        Self { x: -self.y, y: self.x }
    }

    pub fn distance(self, other: Self) -> f32 {
        self.sub(other).len()
    }

    /// Snap coordinates to the nearest multiple of `grid`.
    pub fn snap(self, grid: f32) -> Self {
        if grid <= 1e-6 {
            return self;
        }
        Self {
            x: (self.x / grid).round() * grid,
            y: (self.y / grid).round() * grid,
        }
    }
}

/// Axis-aligned 2D rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect2 {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect2 {
    pub fn from_points(a: Vec2, b: Vec2) -> Self {
        Self {
            min: Vec2::new(a.x.min(b.x), a.y.min(b.y)),
            max: Vec2::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    pub fn width(self) -> f32 {
        (self.max.x - self.min.x).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.max.y - self.min.y).max(0.0)
    }

    pub fn area(self) -> f32 {
        self.width() * self.height()
    }

    pub fn contains(self, p: Vec2) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            min: Vec2::new(self.min.x.min(other.min.x), self.min.y.min(other.min.y)),
            max: Vec2::new(self.max.x.max(other.max.x), self.max.y.max(other.max.y)),
        }
    }
}

/// 2D line segment.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment2 {
    pub a: Vec2,
    pub b: Vec2,
}

impl Segment2 {
    pub const fn new(a: Vec2, b: Vec2) -> Self {
        Self { a, b }
    }

    pub fn length(self) -> f32 {
        self.a.distance(self.b)
    }

    pub fn midpoint(self) -> Vec2 {
        Vec2::new((self.a.x + self.b.x) * 0.5, (self.a.y + self.b.y) * 0.5)
    }

    /// Return the intersection point between two finite segments, if any.
    pub fn intersect(self, other: Self) -> Option<Vec2> {
        let r = self.b.sub(self.a);
        let s = other.b.sub(other.a);
        let denom = r.x * s.y - r.y * s.x;
        if denom.abs() < 1e-6 {
            return None;
        }
        let qp = other.a.sub(self.a);
        let t = (qp.x * s.y - qp.y * s.x) / denom;
        let u = (qp.x * r.y - qp.y * r.x) / denom;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            Some(self.a.add(r.scale(t)))
        } else {
            None
        }
    }
}

/// Closed 2D polygon defined by ordered vertices.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Polygon2 {
    pub points: Vec<Vec2>,
}

impl Polygon2 {
    pub fn new(points: Vec<Vec2>) -> Self {
        Self { points }
    }

    pub fn signed_area(&self) -> f32 {
        if self.points.len() < 3 {
            return 0.0;
        }
        let mut sum = 0.0;
        for i in 0..self.points.len() {
            let p = self.points[i];
            let q = self.points[(i + 1) % self.points.len()];
            sum += p.x * q.y - q.x * p.y;
        }
        sum * 0.5
    }

    pub fn area(&self) -> f32 {
        self.signed_area().abs()
    }

    pub fn perimeter(&self) -> f32 {
        if self.points.len() < 2 {
            return 0.0;
        }
        (0..self.points.len())
            .map(|i| self.points[i].distance(self.points[(i + 1) % self.points.len()]))
            .sum()
    }

    pub fn centroid(&self) -> Vec2 {
        if self.points.is_empty() {
            return Vec2::ZERO;
        }
        let sum = self.points.iter().copied().fold(Vec2::ZERO, Vec2::add);
        sum.scale(1.0 / self.points.len() as f32)
    }

    pub fn bbox(&self) -> Option<Rect2> {
        let first = *self.points.first()?;
        let mut r = Rect2 { min: first, max: first };
        for p in &self.points[1..] {
            r = r.union(Rect2 { min: *p, max: *p });
        }
        Some(r)
    }

    /// Ray-casting point-in-polygon test.
    pub fn contains_point(&self, p: Vec2) -> bool {
        if self.points.len() < 3 {
            return false;
        }
        let mut inside = false;
        let mut j = self.points.len() - 1;
        for i in 0..self.points.len() {
            let a = self.points[i];
            let b = self.points[j];
            let intersects = ((a.y > p.y) != (b.y > p.y))
                && (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y + 1e-12) + a.x);
            if intersects {
                inside = !inside;
            }
            j = i;
        }
        inside
    }
}

/// Extrude a 2D [`FloorplanWall`] into a world-space 3D AABB `(min, max)`
/// using Y-up coordinates (`x = plan.x`, `y = height`, `z = plan.y`).
///
/// The box holds the wall's whole footprint, so for a diagonal wall it is larger than the wall:
/// `crate::plan_edit::wall_obb` gives the exact oriented box. A wall with a coordinate that is
/// not a number gives an empty box at the origin.
pub fn wall_to_aabb(wall: &FloorplanWall) -> ([f32; 3], [f32; 3]) {
    let a = Vec2::from_point(wall.a);
    let b = Vec2::from_point(wall.b);
    if !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) {
        return ([0.0; 3], [0.0; 3]);
    }
    let dir = b.sub(a).normalized();
    let half_t = if wall.thickness_m.is_finite() { wall.thickness_m.max(0.05) * 0.5 } else { 0.025 };
    let offset = dir.perp().scale(half_t);
    let corners = [a.add(offset), a.sub(offset), b.add(offset), b.sub(offset)];
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_z = f32::INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for c in corners {
        min_x = min_x.min(c.x);
        max_x = max_x.max(c.x);
        min_z = min_z.min(c.y);
        max_z = max_z.max(c.y);
    }
    let height = if wall.height_m.is_finite() { wall.height_m.max(0.1) } else { 0.1 };
    ([min_x, 0.0, min_z], [max_x, height, max_z])
}

/// Fluent SVG path `d` attribute builder for `Glifora Vector`.
#[derive(Clone, Debug, Default)]
pub struct PathBuilder {
    buf: String,
}

impl PathBuilder {
    pub fn new() -> Self {
        Self { buf: String::new() }
    }

    pub fn move_to(mut self, x: f32, y: f32) -> Self {
        self.push_cmd(&format!("M{x:.2} {y:.2}"));
        self
    }

    pub fn line_to(mut self, x: f32, y: f32) -> Self {
        self.push_cmd(&format!("L{x:.2} {y:.2}"));
        self
    }

    pub fn quad_to(mut self, cx: f32, cy: f32, x: f32, y: f32) -> Self {
        self.push_cmd(&format!("Q{cx:.2} {cy:.2} {x:.2} {y:.2}"));
        self
    }

    pub fn cubic_to(mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> Self {
        self.push_cmd(&format!("C{c1x:.2} {c1y:.2} {c2x:.2} {c2y:.2} {x:.2} {y:.2}"));
        self
    }

    pub fn close(mut self) -> Self {
        self.push_cmd("Z");
        self
    }

    pub fn build(self) -> String {
        self.buf
    }

    fn push_cmd(&mut self, part: &str) {
        if !self.buf.is_empty() {
            self.buf.push(' ');
        }
        self.buf.push_str(part);
    }
}

/// Build an SVG path for an axis-aligned rectangle (optionally rounded).
pub fn rect_path(x: f32, y: f32, w: f32, h: f32, rx: f32) -> String {
    let r = rx.max(0.0).min(w.max(0.0) * 0.5).min(h.max(0.0) * 0.5);
    if r <= 0.01 {
        return PathBuilder::new()
            .move_to(x, y)
            .line_to(x + w, y)
            .line_to(x + w, y + h)
            .line_to(x, y + h)
            .close()
            .build();
    }
    PathBuilder::new()
        .move_to(x + r, y)
        .line_to(x + w - r, y)
        .quad_to(x + w, y, x + w, y + r)
        .line_to(x + w, y + h - r)
        .quad_to(x + w, y + h, x + w - r, y + h)
        .line_to(x + r, y + h)
        .quad_to(x, y + h, x, y + h - r)
        .line_to(x, y + r)
        .quad_to(x, y, x + r, y)
        .close()
        .build()
}

/// Build an SVG path approximating a circle with 4 cubic Bézier segments.
pub fn circle_path(cx: f32, cy: f32, r: f32) -> String {
    let r = r.max(0.0);
    let k = r * 0.552_284_8;
    PathBuilder::new()
        .move_to(cx, cy - r)
        .cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy)
        .cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r)
        .cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy)
        .cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r)
        .close()
        .build()
}

/// Build an SVG path for a regular polygon centered at `(cx, cy)`.
pub fn regular_polygon_path(cx: f32, cy: f32, r: f32, sides: usize) -> String {
    let sides = sides.max(3);
    let mut b = PathBuilder::new();
    for i in 0..sides {
        let angle = (i as f32 / sides as f32) * TAU - std::f32::consts::FRAC_PI_2;
        let x = cx + angle.cos() * r;
        let y = cy + angle.sin() * r;
        if i == 0 {
            b = b.move_to(x, y);
        } else {
            b = b.line_to(x, y);
        }
    }
    b.close().build()
}

/// Shift every coordinate pair in an absolute SVG path (`M`, `L`, `H`, `V`, `Q`, `C`, `Z`).
pub fn translate_svg_path(d: &str, dx: f32, dy: f32) -> String {
    let mut out = String::with_capacity(d.len() + 16);
    let mut tokens = d
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .peekable();
    let mut cmd = ' ';
    let mut push = |s: &str| {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(s);
    };
    while let Some(tok) = tokens.next() {
        if tok.len() == 1 && tok.as_bytes()[0].is_ascii_alphabetic() {
            cmd = tok.as_bytes()[0] as char;
            push(tok);
            continue;
        }
        match cmd {
            'M' | 'L' => {
                if let (Ok(x), Some(yt)) = (tok.parse::<f32>(), tokens.next())
                    && let Ok(y) = yt.parse::<f32>()
                {
                    push(&format!("{:.2} {:.2}", x + dx, y + dy));
                }
            }
            'H' => {
                if let Ok(x) = tok.parse::<f32>() {
                    push(&format!("{:.2}", x + dx));
                }
            }
            'V' => {
                if let Ok(y) = tok.parse::<f32>() {
                    push(&format!("{:.2}", y + dy));
                }
            }
            'Q' => {
                let cx = tok.parse::<f32>().ok();
                let cy = tokens.next().and_then(|s| s.parse::<f32>().ok());
                let x = tokens.next().and_then(|s| s.parse::<f32>().ok());
                let y = tokens.next().and_then(|s| s.parse::<f32>().ok());
                if let (Some(cx), Some(cy), Some(x), Some(y)) = (cx, cy, x, y) {
                    push(&format!("{:.2} {:.2} {:.2} {:.2}", cx + dx, cy + dy, x + dx, y + dy));
                }
            }
            'C' => {
                let c1x = tok.parse::<f32>().ok();
                let c1y = tokens.next().and_then(|s| s.parse::<f32>().ok());
                let c2x = tokens.next().and_then(|s| s.parse::<f32>().ok());
                let c2y = tokens.next().and_then(|s| s.parse::<f32>().ok());
                let x = tokens.next().and_then(|s| s.parse::<f32>().ok());
                let y = tokens.next().and_then(|s| s.parse::<f32>().ok());
                if let (Some(c1x), Some(c1y), Some(c2x), Some(c2y), Some(x), Some(y)) =
                    (c1x, c1y, c2x, c2y, x, y)
                {
                    push(&format!(
                        "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                        c1x + dx,
                        c1y + dy,
                        c2x + dx,
                        c2y + dy,
                        x + dx,
                        y + dy
                    ));
                }
            }
            _ => push(tok),
        }
    }
    out
}

/// Export a [`FloorplanDoc`] as an ASCII R12 DXF drawing, in metres.
///
/// Each kind of item has its own layer: `WALLS` (centre-lines as LINE), `ROOMS` (closed
/// POLYLINE), `OPENINGS` (footprint, door leaf and swing ARC), `ROADS` (POLYLINE as wide as the
/// road), `FIXTURES` (closed POLYLINE), `DIMENSIONS` (lines and their TEXT) and `LABELS` (TEXT:
/// wall lengths, room names with areas, fixture names). Only R12 entities are written, with
/// numbers that read back as the same `f32`; `crate::plan_edit::import_dxf` reads the walls,
/// rooms and roads back.
pub fn export_floorplan_dxf(doc: &FloorplanDoc) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n0\nENDSEC");
    crate::plan_edit::write_dxf_tables(&mut out);
    crate::plan_edit::write_dxf_entities(&mut out, doc);
    let _ = writeln!(out, "0\nEOF");
    out
}
