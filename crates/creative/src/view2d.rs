//! Pure-math core of the shared interactive 2D canvas: pan/zoom camera, adaptive
//! grid, rulers, snapping, hit-testing, resize handles, drag tracking and selection.
//!
//! Used by `Plandra CAD` (world Y up, metres), `Glifora Vector` (world Y down, px)
//! and any later canvas (image editor, timeline). Nothing here knows about a GUI
//! toolkit: the canvas widget owns the on-screen bounds and feeds pointer and wheel
//! events in VIEW coordinates.
//!
//! # Coordinate spaces
//!
//! * **VIEW**: pixels local to the canvas, origin at its top-left, x right, y down.
//! * **WORLD**: document units. [`Camera2D::y_up`] says whether world Y grows upwards.
//!
//! # API tour
//!
//! ```
//! use creative::geom2d::{Rect2, Segment2, Vec2};
//! use creative::view2d::*;
//!
//! // One camera per canvas. 50 px per metre reads as 100%, world Y points up.
//! let mut cam = Camera2D::new(50.0, true);
//! let view_size = Vec2::new(800.0, 600.0);
//! cam.fit(Rect2::from_points(Vec2::new(0.0, 0.0), Vec2::new(10.0, 8.0)), view_size, 24.0);
//!
//! // Wheel and keyboard: every zoom keeps the world point under the pointer fixed.
//! let pointer = Vec2::new(420.0, 310.0);
//! cam.zoom_about(pointer, 1.1); // Ctrl+wheel
//! cam.step_zoom(pointer, true); // Ctrl+plus, next round percentage
//! cam.pan_by_view(Vec2::new(12.0, -4.0)); // middle-button drag, content follows the pointer
//!
//! // Painting: grid lines and ruler ticks for what is visible.
//! let visible = cam.visible_world(view_size);
//! let grid = adaptive_grid(0.5, cam.zoom, 8.0, 5);
//! for x in grid_lines(visible.min.x, visible.max.x, grid.minor, 512) {
//!     let _alpha = if is_major(x, grid.major) { 1.0 } else { grid.minor_strength };
//!     let _view_x = cam.world_to_view(Vec2::new(x, 0.0)).x;
//! }
//! let _ticks = ruler_ticks(view_size.x, &cam, Axis::X, 64.0, "m");
//!
//! // Pointer handling: VIEW -> WORLD, then snap against the document's geometry.
//! let walls = [Segment2::new(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0))];
//! let points = segment_endpoints(&walls);
//! let settings = SnapSettings { grid: Some(0.5), ..SnapSettings::default() };
//! let cursor = cam.view_to_world(pointer);
//! let hit = snap(cursor, None, &SnapGeometry { points: &points, segments: &walls }, cam.zoom, &settings);
//! let _draw_at = cam.world_to_view(hit.point);
//!
//! // Click versus drag, and what is selected.
//! let mut drag = DragTracker::new(4.0);
//! drag.press(pointer);
//! if drag.update(Vec2::new(430.0, 318.0)) == DragPhase::Started {
//!     let _moved_by = drag.total_world_delta(&cam);
//! }
//! let mut selection: Selection<u32> = Selection::new();
//! selection.set_single(7);
//! selection.toggle(9); // Shift+click
//! assert_eq!(selection.primary(), Some(&9));
//!
//! // Resize handles of the selection box (see `Handle` for the naming rule).
//! let bounds = Rect2::from_points(Vec2::new(1.0, 1.0), Vec2::new(4.0, 3.0));
//! if let Some(handle) = hit_handle(bounds, cursor, cam.view_len_to_world(6.0)) {
//!     let _cursor_icon = handle_cursor(cam.map_handle(handle));
//!     let _resized = resize_rect(bounds, handle, hit.point, ResizeOpts::default());
//! }
//! ```
//!
//! # Conventions
//!
//! * Functions never panic. Non-finite or out-of-range input yields the documented
//!   neutral result (an empty `Vec`, `None`, `false`, or the input unchanged).
//! * Lengths named `*_px` are VIEW pixels; everything else is in WORLD units.
//! * Angles are degrees measured with `atan2(y, x)` in WORLD coordinates: counter-clockwise
//!   on screen when `y_up` is true, clockwise when it is false.

// `!(x > 0.0)` is written on purpose: unlike `x <= 0.0` it also rejects NaN.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::geom2d::{Rect2, Segment2, Vec2};

// ---------------------------------------------------------------------------
// Private numeric helpers
// ---------------------------------------------------------------------------

/// Double-precision point used for intermediate maths so results are rounded to `f32` once.
#[derive(Clone, Copy, Debug)]
struct D2 {
    x: f64,
    y: f64,
}

impl D2 {
    fn of(v: Vec2) -> Self {
        Self { x: v.x as f64, y: v.y as f64 }
    }

    fn vec(self) -> Vec2 {
        // Adding 0.0 turns a negative zero into a positive one.
        Vec2::new(self.x as f32 + 0.0, self.y as f32 + 0.0)
    }

    fn add(self, o: Self) -> Self {
        Self { x: self.x + o.x, y: self.y + o.y }
    }

    fn sub(self, o: Self) -> Self {
        Self { x: self.x - o.x, y: self.y - o.y }
    }

    fn scale(self, s: f64) -> Self {
        Self { x: self.x * s, y: self.y * s }
    }

    fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y
    }

    fn cross(self, o: Self) -> f64 {
        self.x * o.y - self.y * o.x
    }

    fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
}

fn finite(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

fn norm_rect(r: Rect2) -> Rect2 {
    Rect2::from_points(r.min, r.max)
}

fn rect_finite(r: Rect2) -> bool {
    finite(r.min) && finite(r.max)
}

/// `m * 10^e`, dividing for negative exponents so decimal values are correctly rounded.
fn scale10(m: f64, e: i32) -> f64 {
    if e >= 0 { m * 10f64.powi(e) } else { m / 10f64.powi(-e) }
}

/// Decompose the smallest 1-2-5 value that is `>= raw` into `(mantissa, exponent)`.
fn nice_parts(raw: f64) -> Option<(i64, i32)> {
    if !(raw.is_finite() && raw > 0.0) {
        return None;
    }
    let mut e = raw.log10().floor() as i32;
    let f = raw / scale10(1.0, e);
    // The relative slack absorbs `f32` rounding, so 0.1 stays 0.1 instead of jumping to 0.2.
    const SLACK: f64 = 1.0 + 1e-6;
    let m = if f <= SLACK {
        1
    } else if f <= 2.0 * SLACK {
        2
    } else if f <= 5.0 * SLACK {
        5
    } else {
        e += 1;
        1
    };
    Some((m, e))
}

fn format_fixed(value: f64, decimals: usize) -> String {
    let s = format!("{value:.decimals$}");
    match s.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        _ => s,
    }
}

fn with_unit(number: String, unit: &str) -> String {
    let unit = unit.trim();
    if unit.is_empty() { number } else { format!("{number} {unit}") }
}

fn decimals_for_step(step: f64) -> usize {
    if !(step.is_finite() && step > 0.0) {
        return 2;
    }
    for d in 0..=9usize {
        let x = step * 10f64.powi(d as i32);
        if x > 1.0e6 {
            break;
        }
        let r = x.round();
        if r >= 1.0 && (x - r).abs() <= x * 1.5e-7 {
            return d;
        }
    }
    (1 - step.log10().floor() as i64).clamp(0, 9) as usize
}

// ---------------------------------------------------------------------------
// Camera
// ---------------------------------------------------------------------------

/// Pan/zoom camera that maps WORLD coordinates to VIEW pixels and back.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera2D {
    /// View pixels per world unit.
    pub zoom: f32,
    /// World point shown at the view's top-left corner.
    pub origin: Vec2,
    /// `true` when world Y grows upwards on screen (CAD), `false` when it grows downwards.
    pub y_up: bool,
    /// Smallest zoom the zoom operations will set.
    pub min_zoom: f32,
    /// Largest zoom the zoom operations will set.
    pub max_zoom: f32,
    /// The zoom that reads as 100%.
    pub unit_zoom: f32,
}

impl Default for Camera2D {
    fn default() -> Self {
        Self { zoom: 1.0, origin: Vec2::ZERO, y_up: false, min_zoom: 0.01, max_zoom: 256.0, unit_zoom: 1.0 }
    }
}

/// Mantissas of the zoom ladder inside one decade: ..., 100%, 125%, 150%, 200%, 250%, 300%, 400%, 500%, 600%, 800%, 1000%, ...
const ZOOM_LADDER: [f64; 10] = [1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0];

/// Next zoom ratio (1.0 = 100%) on the ladder of round percentages, above (`zoom_in`) or below `ratio`.
///
/// The ladder repeats `100, 125, 150, 200, 250, 300, 400, 500, 600, 800` in every decade.
/// A ratio within 0.01% of a rung counts as being on it. Invalid ratios return `1.0`.
pub fn zoom_ladder_step(ratio: f32, zoom_in: bool) -> f32 {
    if !(ratio.is_finite() && ratio > 0.0) {
        return 1.0;
    }
    let r = ratio as f64;
    let decade = r.log10().floor() as i32;
    let mut best: Option<f64> = None;
    for d in decade - 1..=decade + 1 {
        for m in ZOOM_LADDER {
            let v = scale10(m, d);
            if zoom_in {
                if v > r * (1.0 + 1e-4) && best.is_none_or(|b| v < b) {
                    best = Some(v);
                }
            } else if v < r * (1.0 - 1e-4) && best.is_none_or(|b| v > b) {
                best = Some(v);
            }
        }
    }
    best.unwrap_or(r) as f32
}

impl Camera2D {
    /// Camera at 100% (`zoom == unit_zoom`), origin at the world origin, limits 1% to 25600%.
    pub fn new(unit_zoom: f32, y_up: bool) -> Self {
        let unit = if unit_zoom.is_finite() && unit_zoom > 0.0 { unit_zoom } else { 1.0 };
        Self { zoom: unit, origin: Vec2::ZERO, y_up, min_zoom: unit * 0.01, max_zoom: unit * 256.0, unit_zoom: unit }
    }

    /// Same camera with other zoom limits (in view px per world unit); the zoom is clamped into them.
    pub fn with_zoom_limits(mut self, min_zoom: f32, max_zoom: f32) -> Self {
        self.min_zoom = min_zoom;
        self.max_zoom = max_zoom;
        self.zoom = self.clamp_zoom(self.safe_zoom());
        self
    }

    /// Copy with every non-finite or non-positive field replaced by a usable value (for data loaded from disk).
    pub fn sanitized(self) -> Self {
        let (lo, hi) = self.zoom_limits();
        let mut out = self;
        out.min_zoom = lo;
        out.max_zoom = hi;
        out.unit_zoom = self.safe_unit();
        out.zoom = self.clamp_zoom(self.safe_zoom());
        if !finite(out.origin) {
            out.origin = Vec2::ZERO;
        }
        out
    }

    /// The zoom limits as `(min, max)`, repaired when they are non-finite, non-positive or swapped.
    pub fn zoom_limits(&self) -> (f32, f32) {
        let lo = if self.min_zoom.is_finite() && self.min_zoom > 0.0 { self.min_zoom } else { 1e-6 };
        let hi = if self.max_zoom.is_finite() && self.max_zoom > 0.0 { self.max_zoom } else { 1e6 };
        if lo <= hi { (lo, hi) } else { (hi, lo) }
    }

    /// `zoom` clamped into the camera's zoom limits; a non-finite or non-positive value gives the lower limit.
    pub fn clamp_zoom(&self, zoom: f32) -> f32 {
        let (lo, hi) = self.zoom_limits();
        if zoom.is_finite() && zoom > 0.0 { zoom.clamp(lo, hi) } else { lo }
    }

    fn safe_zoom(&self) -> f32 {
        if self.zoom.is_finite() && self.zoom > 0.0 { self.zoom } else { 1.0 }
    }

    fn safe_unit(&self) -> f32 {
        if self.unit_zoom.is_finite() && self.unit_zoom > 0.0 { self.unit_zoom } else { 1.0 }
    }

    fn y_sign(&self) -> f32 {
        if self.y_up { -1.0 } else { 1.0 }
    }

    /// Map a WORLD point to VIEW pixels.
    pub fn world_to_view(&self, world: Vec2) -> Vec2 {
        let z = self.safe_zoom();
        Vec2::new((world.x - self.origin.x) * z, self.y_sign() * (world.y - self.origin.y) * z)
    }

    /// Map a VIEW pixel position to the WORLD point under it.
    pub fn view_to_world(&self, view: Vec2) -> Vec2 {
        let z = self.safe_zoom();
        Vec2::new(self.origin.x + view.x / z, self.origin.y + self.y_sign() * view.y / z)
    }

    /// Convert a VIEW vector (a pointer movement) to a WORLD vector: scaled and Y-flipped, never translated.
    pub fn view_delta_to_world(&self, delta_px: Vec2) -> Vec2 {
        let z = self.safe_zoom();
        Vec2::new(delta_px.x / z, self.y_sign() * delta_px.y / z)
    }

    /// Convert a WORLD vector to a VIEW vector: scaled and Y-flipped, never translated.
    pub fn world_delta_to_view(&self, delta: Vec2) -> Vec2 {
        let z = self.safe_zoom();
        Vec2::new(delta.x * z, self.y_sign() * delta.y * z)
    }

    /// Length of a WORLD distance in VIEW pixels.
    pub fn world_len_to_view(&self, len: f32) -> f32 {
        len * self.safe_zoom()
    }

    /// Length of a VIEW pixel distance in WORLD units (use it to turn pixel tolerances into world tolerances).
    pub fn view_len_to_world(&self, len_px: f32) -> f32 {
        len_px / self.safe_zoom()
    }

    /// Map a WORLD rectangle to a normalised VIEW rectangle (`min` is its top-left on screen).
    pub fn world_rect_to_view(&self, rect: Rect2) -> Rect2 {
        Rect2::from_points(self.world_to_view(rect.min), self.world_to_view(rect.max))
    }

    /// Map a VIEW rectangle to a normalised WORLD rectangle.
    pub fn view_rect_to_world(&self, rect: Rect2) -> Rect2 {
        Rect2::from_points(self.view_to_world(rect.min), self.view_to_world(rect.max))
    }

    /// Translate a handle between WORLD-rect naming and on-screen naming (mirrors top/bottom when `y_up`; its own inverse).
    pub fn map_handle(&self, handle: Handle) -> Handle {
        if self.y_up { handle.flip_y() } else { handle }
    }

    /// Pan so the content moves by `delta_px` on screen (the world point under the pointer stays under it).
    pub fn pan_by_view(&mut self, delta_px: Vec2) {
        if !finite(delta_px) {
            return;
        }
        let d = self.view_delta_to_world(delta_px);
        self.origin = self.origin.sub(d);
    }

    /// Multiply the zoom by `factor`, keeping the world point under `view_pt` fixed even when the zoom clamps.
    ///
    /// Returns `true` when the zoom changed. A non-finite or non-positive factor is ignored.
    pub fn zoom_about(&mut self, view_pt: Vec2, factor: f32) -> bool {
        if !(factor.is_finite() && factor > 0.0) {
            return false;
        }
        self.set_zoom_about(view_pt, self.safe_zoom() * factor)
    }

    /// Set the zoom (clamped to the limits), keeping the world point under `view_pt` fixed.
    ///
    /// Returns `true` when the zoom changed; the camera is left untouched otherwise.
    pub fn set_zoom_about(&mut self, view_pt: Vec2, zoom: f32) -> bool {
        if !(zoom.is_finite() && zoom > 0.0) || !finite(view_pt) {
            return false;
        }
        let old = self.safe_zoom();
        let new = self.clamp_zoom(zoom);
        if new == old {
            self.zoom = new;
            return false;
        }
        // origin' = origin + view_pt * (1/old - 1/new): no round trip through the world point, so no drift.
        let k = 1.0 / old as f64 - 1.0 / new as f64;
        let s = self.y_sign() as f64;
        self.origin = Vec2::new(
            (self.origin.x as f64 + view_pt.x as f64 * k) as f32,
            (self.origin.y as f64 + s * view_pt.y as f64 * k) as f32,
        );
        self.zoom = new;
        true
    }

    /// Step to the next round percentage of [`zoom_ladder_step`] about `view_pt`; returns `true` when the zoom changed.
    pub fn step_zoom(&mut self, view_pt: Vec2, zoom_in: bool) -> bool {
        let unit = self.safe_unit();
        let target = zoom_ladder_step(self.safe_zoom() / unit, zoom_in) * unit;
        self.set_zoom_about(view_pt, target)
    }

    /// Current zoom as a percentage of `unit_zoom` (100.0 at `zoom == unit_zoom`).
    pub fn zoom_percent(&self) -> f32 {
        self.safe_zoom() / self.safe_unit() * 100.0
    }

    /// Zoom and centre so `world_rect` fills the view, leaving `margin_px` free on every side.
    ///
    /// * The margin is limited to a quarter of the smaller view side, so half the view always stays usable.
    /// * A rect with zero width or height is fitted on its other side; a single point keeps the current zoom.
    /// * The zoom is clamped to the limits, so a huge rect may not fit and a tiny one may stay small.
    ///
    /// Returns `false`, leaving the camera untouched, when the view size is not positive or an input is non-finite.
    pub fn fit(&mut self, world_rect: Rect2, view_size: Vec2, margin_px: f32) -> bool {
        if !finite(view_size) || view_size.x <= 0.0 || view_size.y <= 0.0 || !rect_finite(world_rect) {
            return false;
        }
        let r = norm_rect(world_rect);
        let margin = if margin_px.is_finite() { margin_px.max(0.0) } else { 0.0 };
        let margin = margin.min(view_size.x.min(view_size.y) * 0.25);
        let (avail_w, avail_h) = (view_size.x - 2.0 * margin, view_size.y - 2.0 * margin);
        let (w, h) = (r.width(), r.height());
        let mut zoom = f32::INFINITY;
        if w > 0.0 {
            zoom = zoom.min(avail_w / w);
        }
        if h > 0.0 {
            zoom = zoom.min(avail_h / h);
        }
        self.zoom = if zoom.is_finite() && zoom > 0.0 { self.clamp_zoom(zoom) } else { self.clamp_zoom(self.safe_zoom()) };
        let center = Vec2::new((r.min.x + r.max.x) * 0.5, (r.min.y + r.max.y) * 0.5);
        self.center_on(center, view_size);
        true
    }

    /// Pan so `world_pt` sits at the centre of a view of `view_size` pixels (the zoom is unchanged).
    pub fn center_on(&mut self, world_pt: Vec2, view_size: Vec2) {
        if !finite(world_pt) || !finite(view_size) {
            return;
        }
        let z = self.safe_zoom();
        self.origin = Vec2::new(world_pt.x - view_size.x * 0.5 / z, world_pt.y - self.y_sign() * view_size.y * 0.5 / z);
    }

    /// The normalised WORLD rectangle visible in a view of `view_size` pixels.
    pub fn visible_world(&self, view_size: Vec2) -> Rect2 {
        Rect2::from_points(self.view_to_world(Vec2::ZERO), self.view_to_world(view_size))
    }
}

// ---------------------------------------------------------------------------
// Grid
// ---------------------------------------------------------------------------

/// Grid spacing chosen by [`adaptive_grid`] for the current zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLevels {
    /// Spacing of the minor lines, in world units.
    pub minor: f32,
    /// Spacing of the major lines, in world units (`minor * subdivisions`).
    pub major: f32,
    /// Opacity factor for the minor lines, 0..=1 (0 right where they would vanish, 1 when they are far apart).
    pub minor_strength: f32,
}

/// Choose the grid spacing for `zoom` so that minor lines are never closer than `min_px` on screen.
///
/// The ladder is `base_step * subdivisions^k` for `k = 0, 1, 2, ...`: the grid is never finer than
/// `base_step` (the document's own grid) and each level is a multiple of the previous one, so major
/// lines stay where they were when the level changes. `minor` is the first rung whose on-screen
/// spacing is `>= min_px`; `major` is the next rung.
///
/// `minor_strength` rises linearly from 0 at a spacing of `min_px` to 1 at `min_px * subdivisions`
/// (the spacing at which this level becomes the minor one). Draw minor lines with
/// `alpha = major_alpha * minor_strength` and major lines with `major_alpha`: nothing pops while zooming.
///
/// Invalid input is repaired: `base_step` and `zoom` fall back to 1, `min_px` to 1, `subdivisions` to at least 2.
pub fn adaptive_grid(base_step: f32, zoom: f32, min_px: f32, subdivisions: u32) -> GridLevels {
    let base = if base_step.is_finite() && base_step > 0.0 { base_step as f64 } else { 1.0 };
    let z = if zoom.is_finite() && zoom > 0.0 { zoom as f64 } else { 1.0 };
    let min_px = if min_px.is_finite() && min_px > 0.0 { min_px as f64 } else { 1.0 };
    let sub = subdivisions.max(2) as f64;
    let mut k = 0;
    while base * sub.powi(k) * z < min_px && k < 256 {
        k += 1;
    }
    let minor = (base * sub.powi(k)).min(f32::MAX as f64);
    let major = (minor * sub).min(f32::MAX as f64);
    let strength = ((minor * z - min_px) / (min_px * (sub - 1.0))).clamp(0.0, 1.0);
    GridLevels { minor: minor as f32, major: major as f32, minor_strength: strength as f32 }
}

/// Positions of the grid lines inside `[min, max]`: exact multiples of `step`, ascending.
///
/// Every value is `index * step` computed once in double precision from the integer index, so there
/// is no accumulated drift far from the origin or for negative ranges. Both ends are inclusive.
/// When more than `max_lines` multiples fall inside the range, only every `n`-th one is returned
/// (multiples of `step * n`, with `n = ceil(count / max_lines)`), so the result still spans the range
/// and never has more than `max_lines` entries. Invalid input (non-finite values, `step <= 0`,
/// `max_lines == 0`) gives an empty vector; a swapped range is accepted.
pub fn grid_lines(min: f32, max: f32, step: f32, max_lines: usize) -> Vec<f32> {
    if !(min.is_finite() && max.is_finite() && step.is_finite() && step > 0.0) || max_lines == 0 {
        return Vec::new();
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    let s = step as f64;
    let mut i0 = (lo as f64 / s).ceil();
    let mut i1 = (hi as f64 / s).floor();
    const INDEX_LIMIT: f64 = 9.0e15;
    if !(i0.abs() < INDEX_LIMIT && i1.abs() < INDEX_LIMIT) {
        return Vec::new();
    }
    // A multiple just outside in exact arithmetic can still round to the boundary itself.
    if ((i0 - 1.0) * s) as f32 >= lo {
        i0 -= 1.0;
    }
    if ((i1 + 1.0) * s) as f32 <= hi {
        i1 += 1.0;
    }
    if i1 < i0 {
        return Vec::new();
    }
    let (i0, i1) = (i0 as i64, i1 as i64);
    let count = (i1 - i0 + 1) as u64;
    let stride = count.div_ceil(max_lines as u64).max(1) as i64;
    let mut i = i0.div_euclid(stride) * stride;
    if i < i0 {
        i += stride;
    }
    // The reservation is bounded so an absurd `max_lines` cannot exhaust memory up front.
    let mut out = Vec::with_capacity(count.min(max_lines as u64).min(4096) as usize);
    while i <= i1 && out.len() < max_lines {
        let v = (i as f64 * s) as f32 + 0.0;
        // Steps below the float resolution at this magnitude would repeat a value.
        if out.last() != Some(&v) {
            out.push(v);
        }
        i += stride;
    }
    out
}

/// Whether a grid line at `position` lies on a multiple of `major_step` (within float tolerance).
///
/// `position / major_step` may miss a whole number by `1e-4` plus `2e-7` of its magnitude: that covers
/// the three single-precision roundings involved (the minor step, the major step and the position
/// itself, `2^-24` each). The allowance never exceeds an eighth of a major step, so a line a quarter
/// of a major step off (step 0.25 around one million) is still told apart from a major one.
pub fn is_major(position: f32, major_step: f32) -> bool {
    if !(position.is_finite() && major_step.is_finite() && major_step > 0.0) {
        return false;
    }
    let r = position as f64 / major_step as f64;
    let tol = (1e-4 + r.abs() * 2e-7).min(0.125);
    (r - r.round()).abs() <= tol
}

// ---------------------------------------------------------------------------
// Rulers and number formatting
// ---------------------------------------------------------------------------

/// A canvas axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Axis {
    /// The horizontal axis (the ruler along the top).
    X,
    /// The vertical axis (the ruler along the left).
    Y,
}

/// Weight of a ruler tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TickLevel {
    /// A long, labelled tick.
    Major,
    /// A short tick between two major ones.
    Minor,
}

/// One tick of a ruler.
#[derive(Clone, Debug, PartialEq)]
pub struct RulerTick {
    /// World coordinate of the tick along the ruler's axis.
    pub world: f32,
    /// Position of the tick along the ruler, in view pixels from the view's top-left.
    pub view: f32,
    /// Whether the tick is a major or a minor one.
    pub level: TickLevel,
    /// Text for major ticks, `None` for minor ones.
    pub label: Option<String>,
}

/// Smallest spacing, in pixels, [`ruler_ticks`] accepts between two labelled ticks.
pub const RULER_MIN_LABEL_PX: f32 = 10.0;

/// Most ticks [`ruler_ticks`] returns.
pub const RULER_MAX_TICKS: usize = 4096;

/// Smallest value of the form `1, 2 or 5 x 10^k` that is `>= raw`; `1.0` when `raw` is not a positive finite number.
pub fn nice_step(raw: f32) -> f32 {
    match nice_parts(raw as f64) {
        Some((m, e)) => scale10(m as f64, e).min(f32::MAX as f64) as f32,
        None => 1.0,
    }
}

/// Format a length with the number of decimals `step` needs (`0.25` gives two), followed by ` unit` when `unit` is not empty.
///
/// The result is never a negative zero; a non-finite value gives `"--"`. A step that is not a
/// short decimal (such as 1/3) or is invalid falls back to enough decimals for two significant digits of it.
pub fn format_length(value: f32, unit: &str, step: f32) -> String {
    if !value.is_finite() {
        return "--".to_owned();
    }
    with_unit(format_fixed(value as f64, decimals_for_step(step as f64)), unit)
}

/// Ticks of a ruler that is `view_extent_px` long, for the part of the world the camera shows along `axis`.
///
/// * Major ticks are `nice_step(target_label_px / zoom)` world units apart (a 1-2-5 value), so labels are
///   at least `target_label_px` pixels apart (values below [`RULER_MIN_LABEL_PX`] are raised to it).
/// * Minor ticks divide a major step by 5 (major mantissa 1 or 5) or by 4 (mantissa 2), so they are 1-2-5 values too.
/// * Labels carry exactly the decimals the major step needs, are never `-0`, and end in ` unit` unless `unit` is empty.
/// * `world` values are exact multiples of the minor step. Ticks are sorted by `view`, ascending: on the
///   vertical axis of a `y_up` camera the world values therefore descend.
/// * Above [`RULER_MAX_TICKS`] ticks the minor ones are dropped, then the list is cut at that length.
///
/// A non-positive or non-finite extent gives an empty vector.
pub fn ruler_ticks(view_extent_px: f32, camera: &Camera2D, axis: Axis, target_label_px: f32, unit: &str) -> Vec<RulerTick> {
    if !(view_extent_px.is_finite() && view_extent_px > 0.0) {
        return Vec::new();
    }
    let zoom = camera.safe_zoom() as f64;
    let target = if target_label_px.is_finite() { target_label_px.max(RULER_MIN_LABEL_PX) as f64 } else { 64.0 };
    let Some((m, e)) = nice_parts(target / zoom) else {
        return Vec::new();
    };
    // minor = minor_m * 10^(e - 1); one major step holds `subs` minor steps.
    let (minor_m, subs): (i64, i64) = match m {
        1 => (2, 5),
        2 => (5, 4),
        _ => (10, 5),
    };
    let minor = scale10(minor_m as f64, e - 1);
    let (origin, sign) = match axis {
        Axis::X => (camera.origin.x as f64, 1.0),
        Axis::Y => (camera.origin.y as f64, camera.y_sign() as f64),
    };
    if !origin.is_finite() {
        return Vec::new();
    }
    let end = origin + sign * view_extent_px as f64 / zoom;
    let (lo, hi) = if origin <= end { (origin, end) } else { (end, origin) };
    let i0 = (lo / minor - 1e-6).ceil();
    let i1 = (hi / minor + 1e-6).floor();
    const INDEX_LIMIT: f64 = 9.0e14;
    if !(i0.abs() < INDEX_LIMIT && i1.abs() < INDEX_LIMIT) || i1 < i0 {
        return Vec::new();
    }
    let (mut first, mut last, mut stride) = (i0 as i64, i1 as i64, 1i64);
    if (last - first + 1) as u64 > RULER_MAX_TICKS as u64 {
        stride = subs;
        first = first.div_euclid(subs) * subs + if first.rem_euclid(subs) == 0 { 0 } else { subs };
        last = last.div_euclid(subs) * subs;
        if last < first {
            return Vec::new();
        }
    }
    let count = (((last - first) / stride + 1) as u64).min(RULER_MAX_TICKS as u64) as i64;
    let decimals = (-e).clamp(0, 12) as usize;
    let mut out = Vec::with_capacity(count as usize);
    for j in 0..count {
        // Walk in view order: ascending world when the axis points the same way as the view.
        let i = if sign > 0.0 { first + j * stride } else { last - j * stride };
        let world = scale10((i * minor_m) as f64, e - 1);
        let major = i.rem_euclid(subs) == 0;
        out.push(RulerTick {
            world: world as f32 + 0.0,
            view: (sign * (world - origin) * zoom) as f32 + 0.0,
            level: if major { TickLevel::Major } else { TickLevel::Minor },
            label: major.then(|| with_unit(format_fixed(world, decimals), unit)),
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Angles
// ---------------------------------------------------------------------------

/// Unit direction of the multiple of `step_deg` nearest to the direction of `v`, with its angle in degrees `[0, 360)`.
fn snapped_dir(v: D2, step_deg: f64) -> (D2, f64) {
    let k = (v.y.atan2(v.x).to_degrees() / step_deg).round();
    let mut deg = (k * step_deg).rem_euclid(360.0) + 0.0;
    if !(deg < 360.0) {
        deg = 0.0;
    }
    let (mut s, mut c) = deg.to_radians().sin_cos();
    // Axis-aligned and diagonal directions are made exact so constrained points do not wobble.
    if c.abs() < 1e-12 {
        c = 0.0;
        s = s.signum();
    } else if s.abs() < 1e-12 {
        s = 0.0;
        c = c.signum();
    } else if (c.abs() - s.abs()).abs() < 1e-12 {
        c = c.signum() * std::f64::consts::FRAC_1_SQRT_2;
        s = s.signum() * std::f64::consts::FRAC_1_SQRT_2;
    }
    (D2 { x: c, y: s }, deg)
}

fn valid_angle_step(step_deg: Option<f32>) -> Option<f64> {
    step_deg.filter(|s| s.is_finite() && *s > 0.0).map(|s| s as f64)
}

/// Project `vector` onto the nearest direction that is a multiple of `step_deg` (the ortho/polar constraint).
///
/// The result is the orthogonal projection, not a rotation: its length is `|vector| * cos(angle moved)`.
/// Directions on the axes and diagonals are exact (a horizontal result has `y == 0.0`).
/// A non-finite vector or a non-positive, non-finite step returns the vector unchanged.
pub fn snap_angle(vector: Vec2, step_deg: f32) -> Vec2 {
    let Some(step) = valid_angle_step(Some(step_deg)) else {
        return vector;
    };
    if !finite(vector) || (vector.x == 0.0 && vector.y == 0.0) {
        return vector;
    }
    let v = D2::of(vector);
    let (dir, _) = snapped_dir(v, step);
    dir.scale(v.dot(dir).max(0.0)).vec()
}

/// Direction of the vector from `a` to `b` in degrees, in `[0, 360)`; `0.0` when the points coincide or are non-finite.
pub fn angle_deg(a: Vec2, b: Vec2) -> f32 {
    let d = D2::of(b).sub(D2::of(a));
    if !(d.x.is_finite() && d.y.is_finite()) || (d.x == 0.0 && d.y == 0.0) {
        return 0.0;
    }
    let deg = d.y.atan2(d.x).to_degrees().rem_euclid(360.0) as f32;
    if deg >= 360.0 { 0.0 } else { deg + 0.0 }
}

// ---------------------------------------------------------------------------
// Snapping
// ---------------------------------------------------------------------------

/// What the cursor may snap to. All object snaps use `tolerance_px`; see [`snap`] for the rules.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapSettings {
    /// Grid step in world units; `None` (or a non-positive step) turns grid snapping off.
    pub grid: Option<f32>,
    /// Snap to the points of [`SnapGeometry::points`].
    pub points: bool,
    /// Snap to the midpoints of the segments.
    pub midpoints: bool,
    /// Snap to the nearest point on a segment.
    pub on_segments: bool,
    /// Snap to where two segments cross.
    pub intersections: bool,
    /// Smart guides: lock x or y to a candidate point (and to the anchor).
    pub alignment: bool,
    /// Polar/ortho constraint around the anchor, in degrees (for example 45 while Shift is held).
    pub angle_step_deg: Option<f32>,
    /// Snap radius in view pixels.
    pub tolerance_px: f32,
}

impl Default for SnapSettings {
    fn default() -> Self {
        Self {
            grid: None,
            points: true,
            midpoints: true,
            on_segments: true,
            intersections: true,
            alignment: true,
            angle_step_deg: None,
            tolerance_px: 8.0,
        }
    }
}

impl SnapSettings {
    /// Settings with every snap turned off: [`snap`] returns the cursor itself.
    pub fn off() -> Self {
        Self {
            grid: None,
            points: false,
            midpoints: false,
            on_segments: false,
            intersections: false,
            alignment: false,
            angle_step_deg: None,
            tolerance_px: 8.0,
        }
    }

    /// The snap radius in world units at `zoom` (view px per world unit); 0 for an invalid tolerance, zoom 1 for an invalid zoom.
    pub fn tolerance_world(&self, zoom: f32) -> f32 {
        let px = if self.tolerance_px.is_finite() { self.tolerance_px.max(0.0) } else { 0.0 };
        let z = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
        px / z
    }
}

/// The document geometry the cursor can snap to, in world coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapGeometry<'a> {
    /// Snap points: vertices, segment endpoints (see [`segment_endpoints`]), centres.
    pub points: &'a [Vec2],
    /// Segments used for midpoint, on-segment and intersection snaps.
    pub segments: &'a [Segment2],
}

/// What the cursor snapped to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnapKind {
    /// Nothing: the point is the cursor itself.
    Free,
    /// The grid.
    Grid,
    /// `points[i]`.
    Point(usize),
    /// The midpoint of `segments[i]`.
    Midpoint(usize),
    /// The crossing of `segments[i]` and `segments[j]`, with `i < j`.
    Intersection(usize, usize),
    /// A point on `segments[i]`.
    OnSegment(usize),
    /// A smart guide: x and/or y equal to a candidate point's.
    Alignment,
    /// Only the angle constraint: the cursor projected onto the constrained ray.
    Angle,
}

/// Which line a [`SnapGuide`] stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GuideKind {
    /// A vertical alignment line (`from.x == to.x`).
    Vertical,
    /// A horizontal alignment line (`from.y == to.y`).
    Horizontal,
    /// The constrained-angle ray from the anchor.
    Ray,
}

/// A world-space line the GUI draws to explain a snap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapGuide {
    /// Where the guide starts: the point aligned to, or the anchor of a ray.
    pub from: Vec2,
    /// Where the guide ends: the snapped point.
    pub to: Vec2,
    /// Which line this is.
    pub kind: GuideKind,
}

/// Result of [`snap`].
#[derive(Clone, Debug, PartialEq)]
pub struct SnapResult {
    /// The snapped world point to use instead of the cursor.
    pub point: Vec2,
    /// What it snapped to.
    pub kind: SnapKind,
    /// Lines to draw, in world coordinates.
    pub guides: Vec<SnapGuide>,
    /// Direction of the constrained ray in degrees `[0, 360)`, when the angle constraint was applied.
    pub angle_deg: Option<f32>,
}

impl SnapResult {
    fn plain(point: Vec2, kind: SnapKind) -> Self {
        Self { point, kind, guides: Vec::new(), angle_deg: None }
    }
}

/// Both endpoints of every segment (`a` of segment `i` at index `2 * i`, `b` at `2 * i + 1`), ready for [`SnapGeometry::points`].
pub fn segment_endpoints(segments: &[Segment2]) -> Vec<Vec2> {
    segments.iter().flat_map(|s| [s.a, s.b]).collect()
}

/// Crossing point of two finite segments; `None` when they are parallel, degenerate or do not meet.
///
/// Unlike [`Segment2::intersect`] the parallel test is relative to the segment lengths, so it also works for tiny segments.
pub fn segment_intersection(s1: Segment2, s2: Segment2) -> Option<Vec2> {
    segment_intersection_d(s1, s2).map(D2::vec)
}

fn segment_intersection_d(s1: Segment2, s2: Segment2) -> Option<D2> {
    let (a, c) = (D2::of(s1.a), D2::of(s2.a));
    let r = D2::of(s1.b).sub(a);
    let s = D2::of(s2.b).sub(c);
    let denom = r.cross(s);
    let scale = r.len() * s.len();
    if !(scale.is_finite() && scale > 0.0) || denom.abs() <= scale * 1e-9 {
        return None;
    }
    let ca = c.sub(a);
    let t = ca.cross(s) / denom;
    let u = ca.cross(r) / denom;
    const END_SLACK: f64 = 1e-9;
    if (-END_SLACK..=1.0 + END_SLACK).contains(&t) && (-END_SLACK..=1.0 + END_SLACK).contains(&u) {
        Some(a.add(r.scale(t.clamp(0.0, 1.0))))
    } else {
        None
    }
}

fn closest_on_segment_d(p: D2, s: Segment2) -> (D2, f64) {
    let a = D2::of(s.a);
    let b = D2::of(s.b);
    let ab = b.sub(a);
    let len2 = ab.dot(ab);
    if !(len2.is_finite() && len2 > 0.0) {
        return (a, 0.0);
    }
    let t = p.sub(a).dot(ab) / len2;
    if !(t > 0.0) {
        (a, 0.0)
    } else if t >= 1.0 {
        (b, 1.0)
    } else {
        (a.add(ab.scale(t)), t)
    }
}

fn segment_usable(s: Segment2) -> bool {
    finite(s.a) && finite(s.b) && (s.a.x != s.b.x || s.a.y != s.b.y)
}

fn round_to_grid(v: f64, grid: f64) -> f64 {
    (v / grid).round() * grid
}

/// Nearest finite point within `tol` of `from`; the lowest index wins a tie.
fn nearest_point(points: &[Vec2], from: D2, tol: f64) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for (i, p) in points.iter().enumerate() {
        let d = D2::of(*p).sub(from).len();
        if d <= tol && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best
}

/// Indices of the usable segments that pass within `tol` of `from`.
fn near_segments(segments: &[Segment2], from: D2, tol: f64) -> Vec<usize> {
    segments
        .iter()
        .enumerate()
        .filter(|(_, s)| segment_usable(**s) && closest_on_segment_d(from, **s).0.sub(from).len() <= tol)
        .map(|(i, _)| i)
        .collect()
}

/// Nearest crossing of two of the `near` segments within `tol` of `from`.
fn nearest_intersection(segments: &[Segment2], near: &[usize], from: D2, tol: f64) -> Option<(usize, usize, D2)> {
    let mut best: Option<(usize, usize, D2, f64)> = None;
    for (n, &i) in near.iter().enumerate() {
        for &j in &near[n + 1..] {
            if let Some(x) = segment_intersection_d(segments[i], segments[j]) {
                let d = x.sub(from).len();
                if d <= tol && best.is_none_or(|b| d < b.3) {
                    best = Some((i, j, x, d));
                }
            }
        }
    }
    best.map(|(i, j, x, _)| (i, j, x))
}

/// Nearest midpoint of the `near` segments within `tol` of `from`.
fn nearest_midpoint(segments: &[Segment2], near: &[usize], from: D2, tol: f64) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for &i in near {
        let d = D2::of(segments[i].midpoint()).sub(from).len();
        if d <= tol && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// Snap the cursor to the document. `zoom` is view px per world unit ([`Camera2D::zoom`]).
///
/// The radius of every object snap is `settings.tolerance_px / zoom` world units, so it is the same
/// number of pixels at any zoom. A candidate is eligible when its distance to the cursor is `<=` that radius.
///
/// # Without an angle constraint
///
/// The first rule that has an eligible candidate wins; inside a rule the candidate nearest to the
/// cursor wins and a tie goes to the lowest index.
///
/// 1. **Point**: a point of `geometry.points` → `Point(i)`, exactly `points[i]`.
/// 2. **Intersection**: the crossing of two segments → `Intersection(i, j)` with `i < j`.
/// 3. **Midpoint**: the midpoint of a segment → `Midpoint(i)`, exactly `segments[i].midpoint()`.
/// 4. **On segment**: the closest point of a segment → `OnSegment(i)`.
/// 5. **Alignment**: each axis locks independently to the candidate (a point of `geometry.points`, or
///    the anchor) whose x (or y) differs least from the cursor's, when that difference is within the
///    radius. One or both axes may lock; an axis that does not lock is rounded to the grid when a grid
///    is set, else left at the cursor. The result is `Alignment` with one guide per locked axis, running
///    from the candidate to the snapped point.
/// 6. **Grid**: with `settings.grid` set, the cursor is rounded to the nearest grid node. This is
///    unconditional (no radius): with a grid on, every point that no object snap claims lands on it.
/// 7. **Free**: the cursor itself.
///
/// Segment endpoints are not snap points by themselves: put them in `geometry.points`
/// (see [`segment_endpoints`]). Zero-length segments and non-finite points are ignored.
///
/// # With an angle constraint
///
/// When `anchor` is `Some`, `settings.angle_step_deg` is a positive number and the cursor is not on
/// the anchor, the cursor is first projected onto the ray that leaves the anchor at the nearest
/// multiple of the step ([`snap_angle`]). Call that projection `c`. Every result then lies on the ray
/// and the same priority order applies, with distances measured from `c`:
///
/// 1. **Point**, 2. **Intersection**, 3. **Midpoint**: the candidate must be within the radius of `c`
///    and not behind the anchor; the result is its foot on the ray (the candidate itself when it lies on the ray).
/// 4. **On segment**: where the ray crosses a segment, within the radius of `c` (measured along the
///    ray). A segment parallel to the ray, or lying on it, has no crossing and is skipped.
/// 5. **Alignment**: where the ray crosses the vertical or horizontal line through a point of
///    `geometry.points`, within the radius of `c` (one guide).
/// 6. **Grid**: the crossing of the ray with a grid line that is nearest to `c` (unconditional). From a
///    grid node, rays along the axes and diagonals therefore land on grid nodes.
/// 7. **Angle**: `c` itself.
///
/// The result always carries a `Ray` guide from the anchor to the point and `angle_deg`.
///
/// A non-finite cursor is returned unchanged as `Free`.
pub fn snap(cursor_world: Vec2, anchor: Option<Vec2>, geometry: &SnapGeometry<'_>, zoom: f32, settings: &SnapSettings) -> SnapResult {
    if !finite(cursor_world) {
        return SnapResult::plain(cursor_world, SnapKind::Free);
    }
    let tol = settings.tolerance_world(zoom) as f64;
    let grid = settings.grid.filter(|g| g.is_finite() && *g > 0.0).map(|g| g as f64);
    let anchor = anchor.filter(|a| finite(*a));
    let cursor = D2::of(cursor_world);
    if let (Some(a), Some(step)) = (anchor, valid_angle_step(settings.angle_step_deg)) {
        let origin = D2::of(a);
        let v = cursor.sub(origin);
        if v.x != 0.0 || v.y != 0.0 {
            return snap_on_ray(origin, v, step, geometry, tol, grid, settings);
        }
    }
    snap_free(cursor, anchor, geometry, tol, grid, settings)
}

fn snap_free(cursor: D2, anchor: Option<Vec2>, geometry: &SnapGeometry<'_>, tol: f64, grid: Option<f64>, settings: &SnapSettings) -> SnapResult {
    if settings.points
        && let Some((i, _)) = nearest_point(geometry.points, cursor, tol)
    {
        return SnapResult::plain(geometry.points[i], SnapKind::Point(i));
    }
    if settings.intersections || settings.midpoints || settings.on_segments {
        let near = near_segments(geometry.segments, cursor, tol);
        if settings.intersections
            && let Some((i, j, x)) = nearest_intersection(geometry.segments, &near, cursor, tol)
        {
            return SnapResult::plain(x.vec(), SnapKind::Intersection(i, j));
        }
        if settings.midpoints
            && let Some(i) = nearest_midpoint(geometry.segments, &near, cursor, tol)
        {
            return SnapResult::plain(geometry.segments[i].midpoint(), SnapKind::Midpoint(i));
        }
        if settings.on_segments {
            let mut best: Option<(usize, D2, f64)> = None;
            for &i in &near {
                let p = closest_on_segment_d(cursor, geometry.segments[i]).0;
                let d = p.sub(cursor).len();
                if best.is_none_or(|b| d < b.2) {
                    best = Some((i, p, d));
                }
            }
            if let Some((i, p, _)) = best {
                return SnapResult::plain(p.vec(), SnapKind::OnSegment(i));
            }
        }
    }
    if settings.alignment {
        // Per axis: (difference along the axis, full distance, candidate).
        let mut lock_x: Option<(f64, f64, Vec2)> = None;
        let mut lock_y: Option<(f64, f64, Vec2)> = None;
        for &p in geometry.points.iter().chain(anchor.iter()) {
            if !finite(p) {
                continue;
            }
            let q = D2::of(p);
            let (dx, dy, dist) = ((q.x - cursor.x).abs(), (q.y - cursor.y).abs(), q.sub(cursor).len());
            if dx <= tol && lock_x.is_none_or(|b| dx < b.0 || (dx == b.0 && dist < b.1)) {
                lock_x = Some((dx, dist, p));
            }
            if dy <= tol && lock_y.is_none_or(|b| dy < b.0 || (dy == b.0 && dist < b.1)) {
                lock_y = Some((dy, dist, p));
            }
        }
        if lock_x.is_some() || lock_y.is_some() {
            let on_grid = |v: f64| grid.map_or(v, |g| round_to_grid(v, g));
            let point = D2 {
                x: lock_x.map_or_else(|| on_grid(cursor.x), |b| b.2.x as f64),
                y: lock_y.map_or_else(|| on_grid(cursor.y), |b| b.2.y as f64),
            }
            .vec();
            let mut guides = Vec::new();
            if let Some((_, _, p)) = lock_x {
                guides.push(SnapGuide { from: p, to: point, kind: GuideKind::Vertical });
            }
            if let Some((_, _, p)) = lock_y {
                guides.push(SnapGuide { from: p, to: point, kind: GuideKind::Horizontal });
            }
            return SnapResult { point, kind: SnapKind::Alignment, guides, angle_deg: None };
        }
    }
    if let Some(g) = grid {
        let point = D2 { x: round_to_grid(cursor.x, g), y: round_to_grid(cursor.y, g) }.vec();
        return SnapResult::plain(point, SnapKind::Grid);
    }
    SnapResult::plain(cursor.vec(), SnapKind::Free)
}

/// A ray `origin + dir * t`, `t >= 0`, with `dir` a unit vector.
#[derive(Clone, Copy)]
struct Ray {
    origin: D2,
    dir: D2,
}

impl Ray {
    fn at(self, t: f64) -> D2 {
        self.origin.add(self.dir.scale(t))
    }

    /// Foot of `p` on the ray; `None` when it falls behind the origin. Returns `p` itself when it lies on the ray.
    fn foot(self, p: D2) -> Option<D2> {
        let t = p.sub(self.origin).dot(self.dir);
        if !(t >= 0.0) {
            return None;
        }
        let f = self.at(t);
        let scale = 1.0 + p.x.abs().max(p.y.abs());
        Some(if f.sub(p).len() <= scale * 4.0 * f32::EPSILON as f64 { p } else { f })
    }

    /// Crossing with the vertical line `x = line_x` as `(point, t)`.
    fn cross_vertical(self, line_x: f64) -> Option<(D2, f64)> {
        if self.dir.x.abs() < 1e-9 {
            return None;
        }
        let dx = line_x - self.origin.x;
        let t = dx / self.dir.x;
        (t >= 0.0).then(|| (D2 { x: line_x, y: self.origin.y + dx * (self.dir.y / self.dir.x) }, t))
    }

    /// Crossing with the horizontal line `y = line_y` as `(point, t)`.
    fn cross_horizontal(self, line_y: f64) -> Option<(D2, f64)> {
        if self.dir.y.abs() < 1e-9 {
            return None;
        }
        let dy = line_y - self.origin.y;
        let t = dy / self.dir.y;
        (t >= 0.0).then(|| (D2 { x: self.origin.x + dy * (self.dir.x / self.dir.y), y: line_y }, t))
    }

    /// Crossing with a finite segment as `(point, t)`; `None` when parallel or missed.
    fn cross_segment(self, s: Segment2) -> Option<(D2, f64)> {
        let a = D2::of(s.a);
        let e = D2::of(s.b).sub(a);
        let denom = self.dir.cross(e);
        if denom.abs() <= e.len() * 1e-9 {
            return None;
        }
        let ao = a.sub(self.origin);
        let t = ao.cross(e) / denom;
        let u = ao.cross(self.dir) / denom;
        (t >= 0.0 && (-1e-9..=1.0 + 1e-9).contains(&u)).then(|| (self.at(t), t))
    }
}

fn snap_on_ray(origin: D2, v: D2, step: f64, geometry: &SnapGeometry<'_>, tol: f64, grid: Option<f64>, settings: &SnapSettings) -> SnapResult {
    let (dir, deg) = snapped_dir(v, step);
    let ray = Ray { origin, dir };
    let tc = v.dot(dir).max(0.0);
    let c = ray.at(tc);
    let anchor = origin.vec();
    let done = |point: D2, kind: SnapKind, extra: Option<SnapGuide>| {
        let point = point.vec();
        let mut guides = vec![SnapGuide { from: anchor, to: point, kind: GuideKind::Ray }];
        guides.extend(extra.map(|g| SnapGuide { to: point, ..g }));
        SnapResult { point, kind, guides, angle_deg: Some(deg as f32) }
    };

    if settings.points {
        let mut best: Option<(usize, D2, f64)> = None;
        for (i, p) in geometry.points.iter().enumerate() {
            let p = D2::of(*p);
            let d = p.sub(c).len();
            if d <= tol
                && best.is_none_or(|b| d < b.2)
                && let Some(f) = ray.foot(p)
            {
                best = Some((i, f, d));
            }
        }
        if let Some((i, f, _)) = best {
            return done(f, SnapKind::Point(i), None);
        }
    }
    if settings.intersections || settings.midpoints || settings.on_segments {
        let near = near_segments(geometry.segments, c, tol);
        if settings.intersections {
            let mut best: Option<(usize, usize, D2, f64)> = None;
            for (n, &i) in near.iter().enumerate() {
                for &j in &near[n + 1..] {
                    if let Some(x) = segment_intersection_d(geometry.segments[i], geometry.segments[j]) {
                        let d = x.sub(c).len();
                        if d <= tol
                            && best.is_none_or(|b| d < b.3)
                            && let Some(f) = ray.foot(x)
                        {
                            best = Some((i, j, f, d));
                        }
                    }
                }
            }
            if let Some((i, j, f, _)) = best {
                return done(f, SnapKind::Intersection(i, j), None);
            }
        }
        if settings.midpoints {
            let mut best: Option<(usize, D2, f64)> = None;
            for &i in &near {
                let m = D2::of(geometry.segments[i].midpoint());
                let d = m.sub(c).len();
                if d <= tol
                    && best.is_none_or(|b| d < b.2)
                    && let Some(f) = ray.foot(m)
                {
                    best = Some((i, f, d));
                }
            }
            if let Some((i, f, _)) = best {
                return done(f, SnapKind::Midpoint(i), None);
            }
        }
        if settings.on_segments {
            let mut best: Option<(usize, D2, f64)> = None;
            for &i in &near {
                if let Some((x, t)) = ray.cross_segment(geometry.segments[i]) {
                    let d = (t - tc).abs();
                    if d <= tol && best.is_none_or(|b| d < b.2) {
                        best = Some((i, x, d));
                    }
                }
            }
            if let Some((i, x, _)) = best {
                return done(x, SnapKind::OnSegment(i), None);
            }
        }
    }
    if settings.alignment {
        let mut best: Option<(D2, f64, SnapGuide)> = None;
        for &p in geometry.points {
            if !finite(p) {
                continue;
            }
            let crossings = [
                (ray.cross_vertical(p.x as f64), GuideKind::Vertical),
                (ray.cross_horizontal(p.y as f64), GuideKind::Horizontal),
            ];
            for (crossing, kind) in crossings {
                if let Some((x, t)) = crossing {
                    let d = (t - tc).abs();
                    if d <= tol && best.is_none_or(|b| d < b.1) {
                        best = Some((x, d, SnapGuide { from: p, to: p, kind }));
                    }
                }
            }
        }
        if let Some((x, _, guide)) = best {
            return done(x, SnapKind::Alignment, Some(guide));
        }
    }
    if let Some(g) = grid {
        let mut best: Option<(D2, f64)> = None;
        let mut consider = |crossing: Option<(D2, f64)>| {
            if let Some((x, t)) = crossing {
                let d = (t - tc).abs();
                if best.is_none_or(|b| d < b.1) {
                    best = Some((x, d));
                }
            }
        };
        // The neighbours cover the case where the nearest line is behind the anchor.
        for k in [0.0, -1.0, 1.0] {
            consider(ray.cross_vertical(((c.x / g).round() + k) * g));
            consider(ray.cross_horizontal(((c.y / g).round() + k) * g));
        }
        if let Some((x, _)) = best {
            return done(x, SnapKind::Grid, None);
        }
    }
    done(c, SnapKind::Angle, None)
}

// ---------------------------------------------------------------------------
// Hit-testing
// ---------------------------------------------------------------------------

/// Closest point to `p` on the segment `a`-`b`, with its parameter `t` in `0..=1` (`a` at 0, `b` at 1).
///
/// A zero-length or non-finite segment returns `(a, 0.0)`.
pub fn closest_point_on_segment(p: Vec2, a: Vec2, b: Vec2) -> (Vec2, f32) {
    let ab = b.sub(a);
    let len2 = ab.dot(ab);
    if !(len2.is_finite() && len2 > 0.0) {
        return (a, 0.0);
    }
    let t = p.sub(a).dot(ab) / len2;
    if !(t > 0.0) {
        (a, 0.0)
    } else if t >= 1.0 {
        (b, 1.0)
    } else {
        (a.add(ab.scale(t)), t)
    }
}

/// Distance from `p` to the segment `a`-`b`.
pub fn dist_point_segment(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    closest_point_on_segment(p, a, b).0.distance(p)
}

/// Whether `p` is within `tol` of the segment `a`-`b`.
pub fn hit_segment(p: Vec2, a: Vec2, b: Vec2, tol: f32) -> bool {
    dist_point_segment(p, a, b) <= tol
}

/// Index of the polyline segment nearest to `p` within `tol` (segment `i` joins `points[i]` and `points[i + 1]`).
///
/// With `closed`, segment `len - 1` joins the last point back to the first. A single point is hit
/// as segment 0. The lowest index wins a tie; `None` when nothing is within `tol`.
pub fn hit_polyline(p: Vec2, points: &[Vec2], closed: bool, tol: f32) -> Option<usize> {
    let n = points.len();
    if n == 0 {
        return None;
    }
    if n == 1 {
        return (points[0].distance(p) <= tol).then_some(0);
    }
    let segments = if closed && n > 2 { n } else { n - 1 };
    let mut best: Option<(usize, f32)> = None;
    for i in 0..segments {
        let d = dist_point_segment(p, points[i], points[(i + 1) % n]);
        if d <= tol && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// Even-odd test: whether `p` is inside the closed polygon (fewer than 3 vertices is never hit).
///
/// A point exactly on an edge may fall on either side; pair it with [`hit_polyline`] to pick outlines.
pub fn point_in_polygon(p: Vec2, polygon: &[Vec2]) -> bool {
    let n = polygon.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[j]);
        // The condition guarantees a.y != b.y, so the division is safe.
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Whether two rectangles overlap; rectangles that only touch count as overlapping (`false` for a non-finite rectangle).
pub fn rect_intersects_rect(a: Rect2, b: Rect2) -> bool {
    if !rect_finite(a) || !rect_finite(b) {
        return false;
    }
    let (a, b) = (norm_rect(a), norm_rect(b));
    a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.y <= b.max.y && a.max.y >= b.min.y
}

/// Whether `inner` lies completely inside `outer`, shared edges allowed (`false` for a non-finite rectangle).
pub fn rect_contains_rect(outer: Rect2, inner: Rect2) -> bool {
    if !rect_finite(outer) || !rect_finite(inner) {
        return false;
    }
    let (o, i) = (norm_rect(outer), norm_rect(inner));
    i.min.x >= o.min.x && i.max.x <= o.max.x && i.min.y >= o.min.y && i.max.y <= o.max.y
}

/// Whether the segment `a`-`b` touches or crosses `rect` (a segment inside it counts).
pub fn segment_intersects_rect(a: Vec2, b: Vec2, rect: Rect2) -> bool {
    if !finite(a) || !finite(b) || !rect_finite(rect) {
        return false;
    }
    let r = norm_rect(rect);
    let d = b.sub(a);
    // Liang-Barsky clipping of the parameter range against the four sides.
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-d.x, a.x - r.min.x), (d.x, r.max.x - a.x), (-d.y, a.y - r.min.y), (d.y, r.max.y - a.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                t0 = t0.max(t);
            } else {
                if t < t0 {
                    return false;
                }
                t1 = t1.min(t);
            }
        }
    }
    true
}

/// Whether any segment of the polyline touches or crosses `rect` (outline only: a polygon that merely surrounds the rect does not count).
pub fn polyline_intersects_rect(points: &[Vec2], closed: bool, rect: Rect2) -> bool {
    let n = points.len();
    match n {
        0 => false,
        1 => finite(points[0]) && rect_finite(rect) && norm_rect(rect).contains(points[0]),
        _ => {
            let segments = if closed && n > 2 { n } else { n - 1 };
            (0..segments).any(|i| segment_intersects_rect(points[i], points[(i + 1) % n], rect))
        }
    }
}

/// Bounding rectangle of a set of points; `None` when it is empty or holds a non-finite point.
pub fn bounding_rect(points: &[Vec2]) -> Option<Rect2> {
    let first = *points.first()?;
    if !points.iter().all(|p| finite(*p)) {
        return None;
    }
    Some(points[1..].iter().fold(Rect2 { min: first, max: first }, |r, p| r.union(Rect2 { min: *p, max: *p })))
}

/// The normalised rectangle spanned by the two corners of a rubber-band drag.
pub fn marquee(a: Vec2, b: Vec2) -> Rect2 {
    Rect2::from_points(a, b)
}

/// How a rubber-band selection picks objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarqueeMode {
    /// Only objects completely inside the rectangle ([`rect_contains_rect`]).
    Window,
    /// Every object the rectangle touches ([`polyline_intersects_rect`], [`rect_intersects_rect`]).
    Crossing,
}

/// CAD convention for a rubber band dragged in VIEW coordinates: left to right selects by `Window`, right to left by `Crossing`.
pub fn marquee_mode(start_view: Vec2, end_view: Vec2) -> MarqueeMode {
    if end_view.x < start_view.x { MarqueeMode::Crossing } else { MarqueeMode::Window }
}

// ---------------------------------------------------------------------------
// Resize handles
// ---------------------------------------------------------------------------

/// One of the 8 resize handles of a rectangle.
///
/// Handles are named in the rectangle's own coordinates with Y growing downwards, the screen
/// convention: `Top*` lies on `rect.min.y`, `Bottom*` on `rect.max.y`, `*Left` on `rect.min.x`,
/// `*Right` on `rect.max.x`. For a WORLD rectangle of a `y_up` camera the `Top*` handles are
/// therefore drawn at the bottom of the screen: pass a handle through [`Camera2D::map_handle`]
/// before asking for its cursor with [`handle_cursor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Handle {
    /// Corner at `(min.x, min.y)`.
    TopLeft,
    /// Middle of the `min.y` edge.
    Top,
    /// Corner at `(max.x, min.y)`.
    TopRight,
    /// Middle of the `max.x` edge.
    Right,
    /// Corner at `(max.x, max.y)`.
    BottomRight,
    /// Middle of the `max.y` edge.
    Bottom,
    /// Corner at `(min.x, max.y)`.
    BottomLeft,
    /// Middle of the `min.x` edge.
    Left,
}

/// Order in which [`hit_handle`] resolves handles that are equally near: corners first, bottom-right before all.
const HANDLE_HIT_ORDER: [Handle; 8] = [
    Handle::BottomRight,
    Handle::TopLeft,
    Handle::TopRight,
    Handle::BottomLeft,
    Handle::Right,
    Handle::Bottom,
    Handle::Left,
    Handle::Top,
];

impl Handle {
    /// All 8 handles, clockwise on screen from the top-left corner.
    pub const ALL: [Handle; 8] = [
        Handle::TopLeft,
        Handle::Top,
        Handle::TopRight,
        Handle::Right,
        Handle::BottomRight,
        Handle::Bottom,
        Handle::BottomLeft,
        Handle::Left,
    ];

    /// Which sides the handle moves as `(x, y)`: -1 for the `min` side, +1 for the `max` side, 0 for neither.
    pub fn sides(self) -> (i8, i8) {
        match self {
            Handle::TopLeft => (-1, -1),
            Handle::Top => (0, -1),
            Handle::TopRight => (1, -1),
            Handle::Right => (1, 0),
            Handle::BottomRight => (1, 1),
            Handle::Bottom => (0, 1),
            Handle::BottomLeft => (-1, 1),
            Handle::Left => (-1, 0),
        }
    }

    fn from_sides(x: i8, y: i8) -> Option<Handle> {
        Handle::ALL.into_iter().find(|h| h.sides() == (x, y))
    }

    /// Whether this is one of the four corner handles.
    pub fn is_corner(self) -> bool {
        let (x, y) = self.sides();
        x != 0 && y != 0
    }

    /// The handle on the other side of the rectangle (the one that stays fixed while this one is dragged).
    pub fn opposite(self) -> Handle {
        let (x, y) = self.sides();
        Handle::from_sides(-x, -y).unwrap_or(self)
    }

    /// The handle mirrored left/right.
    pub fn flip_x(self) -> Handle {
        let (x, y) = self.sides();
        Handle::from_sides(-x, y).unwrap_or(self)
    }

    /// The handle mirrored top/bottom.
    pub fn flip_y(self) -> Handle {
        let (x, y) = self.sides();
        Handle::from_sides(x, -y).unwrap_or(self)
    }

    /// Where the handle sits on `rect`.
    pub fn position(self, rect: Rect2) -> Vec2 {
        let r = norm_rect(rect);
        let pick = |side: i8, min: f32, max: f32| match side {
            -1 => min,
            1 => max,
            _ => (min + max) * 0.5,
        };
        let (x, y) = self.sides();
        Vec2::new(pick(x, r.min.x, r.max.x), pick(y, r.min.y, r.max.y))
    }
}

/// Positions of the 8 handles of `rect`, in the order of [`Handle::ALL`].
pub fn handle_positions(rect: Rect2) -> [(Handle, Vec2); 8] {
    Handle::ALL.map(|h| (h, h.position(rect)))
}

/// The handle of `rect` under `p`: `p` must be inside the square of half-side `tol` centred on the handle.
///
/// The nearest handle wins. When several are equally near (a rectangle smaller than the handles),
/// corners beat edges and the bottom-right corner beats the others, so a tiny object can still be enlarged.
pub fn hit_handle(rect: Rect2, p: Vec2, tol: f32) -> Option<Handle> {
    if !finite(p) || !rect_finite(rect) || !(tol >= 0.0) {
        return None;
    }
    let mut best: Option<(Handle, f32)> = None;
    for h in HANDLE_HIT_ORDER {
        let q = h.position(rect);
        let (dx, dy) = ((q.x - p.x).abs(), (q.y - p.y).abs());
        if dx <= tol && dy <= tol {
            let d = q.distance(p);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((h, d));
            }
        }
    }
    best.map(|(h, _)| h)
}

/// Modifiers of [`resize_rect`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResizeOpts {
    /// Keep the width/height ratio of the original rectangle (Shift).
    pub keep_aspect: bool,
    /// Resize symmetrically about the centre instead of keeping the opposite side fixed (Alt).
    pub from_center: bool,
    /// Smallest width and height the result may have on the axes being resized.
    pub min_size: f32,
}

/// Result of [`resize_rect_detailed`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResizeOutcome {
    /// The new, normalised rectangle.
    pub rect: Rect2,
    /// The handle was dragged past the fixed side horizontally: mirror the content left/right.
    pub flipped_x: bool,
    /// The handle was dragged past the fixed side vertically: mirror the content top/bottom.
    pub flipped_y: bool,
}

/// One axis of a handle drag: the fixed coordinate, the direction of growth and the dragged size.
#[derive(Clone, Copy)]
struct AxisDrag {
    anchor: f64,
    sign: f64,
    size: f64,
    flipped: bool,
    from_center: bool,
}

impl AxisDrag {
    fn new(side: i8, min: f64, max: f64, to: f64, from_center: bool) -> Option<Self> {
        if side == 0 {
            return None;
        }
        let natural = side as f64;
        let anchor = if from_center { (min + max) * 0.5 } else if side > 0 { min } else { max };
        let d = to - anchor;
        let sign = if d > 0.0 { 1.0 } else if d < 0.0 { -1.0 } else { natural };
        let size = if from_center { 2.0 * d.abs() } else { d.abs() };
        Some(Self { anchor, sign, size, flipped: sign != natural, from_center })
    }

    fn range(self, size: f64) -> (f64, f64) {
        if self.from_center {
            (self.anchor - size * 0.5, self.anchor + size * 0.5)
        } else if self.sign > 0.0 {
            (self.anchor, self.anchor + size)
        } else {
            (self.anchor - size, self.anchor)
        }
    }
}

/// Drag `handle` of `rect` to `to` and return the new rectangle.
///
/// * The side or corner opposite the handle stays fixed; with `from_center` the centre stays fixed
///   and the rectangle grows on both sides.
/// * An edge handle changes one axis only; the other axis of `to` is ignored.
/// * Dragging past the fixed side flips the rectangle; the result is always normalised (`min <= max`).
/// * `keep_aspect` keeps the original width/height ratio. A corner follows the axis that was dragged
///   further (relative to the original size); an edge handle scales the other axis about the centre.
///   It is ignored when the original width or height is zero.
/// * `min_size` is the smallest width/height on the resized axes; with `keep_aspect` both sides stay
///   at least that large. The rectangle then stops shrinking and grows from the fixed side in the drag direction.
///
/// A non-finite `to` or rectangle returns the rectangle, normalised, unchanged.
pub fn resize_rect(rect: Rect2, handle: Handle, to: Vec2, opts: ResizeOpts) -> Rect2 {
    resize_rect_detailed(rect, handle, to, opts).rect
}

/// [`resize_rect`] that also reports whether the drag flipped the rectangle, so the content can be mirrored.
pub fn resize_rect_detailed(rect: Rect2, handle: Handle, to: Vec2, opts: ResizeOpts) -> ResizeOutcome {
    let r = norm_rect(rect);
    if !finite(to) || !rect_finite(r) {
        return ResizeOutcome { rect: r, flipped_x: false, flipped_y: false };
    }
    let (x0, x1, y0, y1) = (r.min.x as f64, r.max.x as f64, r.min.y as f64, r.max.y as f64);
    let (w0, h0) = (x1 - x0, y1 - y0);
    let (hx, hy) = handle.sides();
    let min_size = if opts.min_size.is_finite() { opts.min_size.max(0.0) as f64 } else { 0.0 };
    let drag_x = AxisDrag::new(hx, x0, x1, to.x as f64, opts.from_center);
    let drag_y = AxisDrag::new(hy, y0, y1, to.y as f64, opts.from_center);

    let (xr, yr) = if opts.keep_aspect && w0 > 0.0 && h0 > 0.0 {
        let mut scale = (min_size / w0).max(min_size / h0);
        if let Some(d) = drag_x {
            scale = scale.max(d.size / w0);
        }
        if let Some(d) = drag_y {
            scale = scale.max(d.size / h0);
        }
        let (w, h) = (w0 * scale, h0 * scale);
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        (
            drag_x.map_or((cx - w * 0.5, cx + w * 0.5), |d| d.range(w)),
            drag_y.map_or((cy - h * 0.5, cy + h * 0.5), |d| d.range(h)),
        )
    } else {
        (
            drag_x.map_or((x0, x1), |d| d.range(d.size.max(min_size))),
            drag_y.map_or((y0, y1), |d| d.range(d.size.max(min_size))),
        )
    };
    ResizeOutcome {
        rect: Rect2::from_points(D2 { x: xr.0, y: yr.0 }.vec(), D2 { x: xr.1, y: yr.1 }.vec()),
        flipped_x: drag_x.is_some_and(|d| d.flipped),
        flipped_y: drag_y.is_some_and(|d| d.flipped),
    }
}

/// Mouse cursor the GUI should show; map it to the toolkit's own cursor type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CursorHint {
    /// The normal arrow.
    Default,
    /// A pointing hand over something clickable.
    Pointer,
    /// A crosshair for drawing tools.
    Crosshair,
    /// The four-way arrow for moving a selection.
    Move,
    /// An open hand: the canvas can be panned.
    Grab,
    /// A closed hand: the canvas is being panned.
    Grabbing,
    /// Horizontal resize (left and right handles).
    ResizeEw,
    /// Vertical resize (top and bottom handles).
    ResizeNs,
    /// Diagonal resize from top-left to bottom-right.
    ResizeNwse,
    /// Diagonal resize from top-right to bottom-left.
    ResizeNesw,
}

/// Resize cursor for a handle as it appears on screen (see [`Handle`] for `y_up` worlds).
pub fn handle_cursor(handle: Handle) -> CursorHint {
    match handle {
        Handle::Left | Handle::Right => CursorHint::ResizeEw,
        Handle::Top | Handle::Bottom => CursorHint::ResizeNs,
        Handle::TopLeft | Handle::BottomRight => CursorHint::ResizeNwse,
        Handle::TopRight | Handle::BottomLeft => CursorHint::ResizeNesw,
    }
}

// ---------------------------------------------------------------------------
// Drag tracking
// ---------------------------------------------------------------------------

/// What a pointer move means, as reported by [`DragTracker::update`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DragPhase {
    /// No button is held.
    Idle,
    /// The button is held but the pointer has not left the threshold: still a potential click.
    Pending,
    /// This move crossed the threshold: the drag starts now.
    Started,
    /// The drag continues.
    Dragging,
}

/// How a press ended, as reported by [`DragTracker::release`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DragEnd {
    /// Nothing was pressed.
    Idle,
    /// The pointer never left the threshold: treat it as a click.
    Click,
    /// A drag ended: commit it.
    Drop,
}

/// Tells a click from a drag: a press becomes a drag only after the pointer moved more than a pixel threshold.
///
/// Feed it VIEW points: [`press`](Self::press) on button down, [`update`](Self::update) on every
/// move, [`release`](Self::release) on button up. The positions and deltas of the last gesture stay
/// readable after `release`, until the next `press` or [`cancel`](Self::cancel).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragTracker {
    threshold_px: f32,
    pressed: bool,
    dragging: bool,
    start: Vec2,
    current: Vec2,
    step: Vec2,
}

impl Default for DragTracker {
    fn default() -> Self {
        Self::new(Self::DEFAULT_THRESHOLD_PX)
    }
}

impl DragTracker {
    /// The threshold used by `DragTracker::default()`, in view pixels.
    pub const DEFAULT_THRESHOLD_PX: f32 = 4.0;

    /// Idle tracker; a press turns into a drag once the pointer is more than `threshold_px` away from it.
    pub fn new(threshold_px: f32) -> Self {
        let threshold_px = if threshold_px.is_finite() { threshold_px.max(0.0) } else { Self::DEFAULT_THRESHOLD_PX };
        Self { threshold_px, pressed: false, dragging: false, start: Vec2::ZERO, current: Vec2::ZERO, step: Vec2::ZERO }
    }

    /// The drag threshold in view pixels.
    pub fn threshold_px(&self) -> f32 {
        self.threshold_px
    }

    /// Button down at `view_pt`: start a potential drag (a non-finite point is ignored).
    pub fn press(&mut self, view_pt: Vec2) {
        if !finite(view_pt) {
            return;
        }
        self.pressed = true;
        self.dragging = false;
        self.start = view_pt;
        self.current = view_pt;
        self.step = Vec2::ZERO;
    }

    /// Pointer moved to `view_pt`. The move that crosses the threshold reports `Started`, later ones `Dragging`.
    pub fn update(&mut self, view_pt: Vec2) -> DragPhase {
        if !self.pressed {
            return DragPhase::Idle;
        }
        if !finite(view_pt) {
            self.step = Vec2::ZERO;
            return if self.dragging { DragPhase::Dragging } else { DragPhase::Pending };
        }
        if self.dragging {
            self.step = view_pt.sub(self.current);
            self.current = view_pt;
            return DragPhase::Dragging;
        }
        self.current = view_pt;
        if view_pt.distance(self.start) > self.threshold_px {
            self.dragging = true;
            // The first step covers everything since the press, so no movement is lost.
            self.step = view_pt.sub(self.start);
            DragPhase::Started
        } else {
            self.step = Vec2::ZERO;
            DragPhase::Pending
        }
    }

    /// Button up at `view_pt`: applies the final move, then ends the gesture as a click or a drop.
    pub fn release(&mut self, view_pt: Vec2) -> DragEnd {
        if !self.pressed {
            return DragEnd::Idle;
        }
        self.update(view_pt);
        let end = if self.dragging { DragEnd::Drop } else { DragEnd::Click };
        self.pressed = false;
        self.dragging = false;
        end
    }

    /// Abort the gesture (Escape, focus loss): back to idle with all deltas zero.
    pub fn cancel(&mut self) {
        *self = Self::new(self.threshold_px);
    }

    /// Whether the button is held.
    pub fn is_pressed(&self) -> bool {
        self.pressed
    }

    /// Whether the press has turned into a drag.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Where the button went down, in view pixels.
    pub fn start_view(&self) -> Vec2 {
        self.start
    }

    /// The latest pointer position, in view pixels.
    pub fn current_view(&self) -> Vec2 {
        self.current
    }

    /// Pointer movement since the press, in view pixels.
    pub fn total_view_delta(&self) -> Vec2 {
        self.current.sub(self.start)
    }

    /// Pointer movement of the latest move, in view pixels: zero until the drag starts, and the whole distance since the press on the move that starts it.
    pub fn step_view_delta(&self) -> Vec2 {
        self.step
    }

    /// Where the button went down, in world coordinates of `camera` as it is now.
    pub fn start_world(&self, camera: &Camera2D) -> Vec2 {
        camera.view_to_world(self.start)
    }

    /// The latest pointer position, in world coordinates.
    pub fn current_world(&self, camera: &Camera2D) -> Vec2 {
        camera.view_to_world(self.current)
    }

    /// Pointer movement since the press as a world vector.
    pub fn total_world_delta(&self, camera: &Camera2D) -> Vec2 {
        camera.view_delta_to_world(self.total_view_delta())
    }

    /// Pointer movement of the latest move as a world vector.
    pub fn step_world_delta(&self, camera: &Camera2D) -> Vec2 {
        camera.view_delta_to_world(self.step)
    }
}

// ---------------------------------------------------------------------------
// Selection
// ---------------------------------------------------------------------------

/// A set of selected ids that remembers the order in which they were selected.
///
/// The **primary** item is the one selected last: the object whose properties a panel shows and that
/// alignment commands take as reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection<T: Ord + Clone> {
    order: Vec<T>,
    members: BTreeSet<T>,
}

impl<T: Ord + Clone> Default for Selection<T> {
    fn default() -> Self {
        Self { order: Vec::new(), members: BTreeSet::new() }
    }
}

impl<T: Ord + Clone> Selection<T> {
    /// An empty selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Select only `item` (a plain click); returns `true` when the selection changed.
    pub fn set_single(&mut self, item: T) -> bool {
        if self.order.len() == 1 && self.order[0] == item {
            return false;
        }
        self.clear();
        self.insert(item);
        true
    }

    /// Replace the selection with `items` in the given order, dropping repeats (a marquee); returns `true` when it changed.
    pub fn set_many(&mut self, items: impl IntoIterator<Item = T>) -> bool {
        let mut next = Self::new();
        next.extend(items);
        let changed = next != *self;
        *self = next;
        changed
    }

    /// Add `item` as the new primary; returns `false`, changing nothing, when it was already selected.
    pub fn insert(&mut self, item: T) -> bool {
        if !self.members.insert(item.clone()) {
            return false;
        }
        self.order.push(item);
        true
    }

    /// Deselect `item`; returns `true` when it was selected.
    pub fn remove(&mut self, item: &T) -> bool {
        if !self.members.remove(item) {
            return false;
        }
        self.order.retain(|x| x != item);
        true
    }

    /// Select `item` if it was not selected, deselect it otherwise (Shift/Ctrl+click); returns whether it is selected now.
    pub fn toggle(&mut self, item: T) -> bool {
        if self.remove(&item) {
            false
        } else {
            self.insert(item);
            true
        }
    }

    /// Add every item that is not selected yet, in the given order (Shift+marquee); returns how many were added.
    pub fn extend(&mut self, items: impl IntoIterator<Item = T>) -> usize {
        items.into_iter().map(|item| self.insert(item)).filter(|added| *added).count()
    }

    /// Deselect everything; returns `true` when something was selected.
    pub fn clear(&mut self) -> bool {
        let had = !self.order.is_empty();
        self.order.clear();
        self.members.clear();
        had
    }

    /// Whether `item` is selected.
    pub fn contains(&self, item: &T) -> bool {
        self.members.contains(item)
    }

    /// The selected items in the order they were selected (the primary comes last).
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.order.iter()
    }

    /// The selected items in ascending `Ord` order (stable for document operations).
    pub fn iter_sorted(&self) -> impl Iterator<Item = &T> {
        self.members.iter()
    }

    /// The selected items as a slice, in selection order.
    pub fn as_slice(&self) -> &[T] {
        &self.order
    }

    /// Number of selected items.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// The item selected last, if any.
    pub fn primary(&self) -> Option<&T> {
        self.order.last()
    }

    /// Make an already selected `item` the primary one; returns `false` when it is not selected.
    pub fn set_primary(&mut self, item: &T) -> bool {
        let Some(i) = self.order.iter().position(|x| x == item) else {
            return false;
        };
        let it = self.order.remove(i);
        self.order.push(it);
        true
    }

    /// Keep only the items for which `keep` returns `true` (after deleting objects); returns how many were dropped.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) -> usize {
        let before = self.order.len();
        self.order.retain(|x| keep(x));
        if self.order.len() != before {
            self.members = self.order.iter().cloned().collect();
        }
        before - self.order.len()
    }
}

impl<'a, T: Ord + Clone> IntoIterator for &'a Selection<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.order.iter()
    }
}

impl<T: Ord + Clone> FromIterator<T> for Selection<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut s = Self::new();
        s.extend(iter);
        s
    }
}
