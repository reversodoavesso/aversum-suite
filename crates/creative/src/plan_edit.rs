//! Headless editing engine of **Plandra CAD**: 2D floorplans in metres, world Y up.
//!
//! The document is [`FloorplanDoc`], plain serializable data that lives in [`crate::bridge`] and is
//! re-exported here. This module holds everything the editor does with it and keeps no state of its
//! own: a call takes the document, checks its input, and either changes the document and says what
//! changed, or returns a [`PlanError`] and leaves the document exactly as it was.
//!
//! # API tour
//!
//! * **Data**: [`FloorplanDoc`] with its lists of [`FloorplanWall`], [`FloorplanRoom`],
//!   [`FloorplanOpening`], [`FloorplanDimension`], [`FloorplanRoad`] and [`FloorplanFixture`].
//!   [`PlanHit`] names one item of the document (it is what a selection holds).
//! * **Editing** (`&mut FloorplanDoc`): [`add_wall`], [`add_wall_chain`], [`move_wall`],
//!   [`move_wall_endpoint`], [`set_wall_length`], [`split_wall`], [`delete_wall`]; [`add_room`],
//!   [`set_room_rect`], [`room_to_walls`]; [`add_opening`], [`move_opening`], [`resize_opening`];
//!   [`add_dimension`], [`add_road`], [`add_fixture`]; [`move_item`] and [`delete_item`] work on
//!   any [`PlanHit`].
//! * **Queries**: [`hit_test`], [`items_in_rect`], [`wall_outline`], [`opening_span`],
//!   [`door_swing`], [`fixture_outline`], [`dimension_geometry`], [`wall_label`], [`snap_points`],
//!   [`snap_segments`], [`bounds`], [`metrics`], [`detect_rooms`], [`validate`].
//! * **Exchange**: [`crate::geom2d::export_floorplan_dxf`], [`import_dxf`], and the 3D blockout of
//!   [`crate::gravora::compile_floorplan`], built from [`wall_obb`] and [`wall_pieces`].
//!
//! A typical sequence from the editor, which keeps a `creative::history::History<FloorplanDoc>`
//! and pushes a clone of the document after each successful edit:
//!
//! ```
//! use std::collections::BTreeSet;
//! use creative::geom2d::Vec2;
//! use creative::plan_edit::{self as plan, FloorplanDoc, OpeningKind, PlanHit, WallEnd};
//!
//! let mut doc = FloorplanDoc::default();
//! // Wall tool: the clicked points, already snapped by the view, become a closed chain.
//! let corners = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 3.0), Vec2::new(0.0, 3.0)];
//! let walls = plan::add_wall_chain(&mut doc, &corners, true, 0.15, 2.7).unwrap();
//! // Door tool: a click near a wall puts a standard door centred under the cursor.
//! let offset = plan::opening_offset_at(&doc.walls[0], 0.9, Vec2::new(2.0, 0.1));
//! plan::add_opening(&mut doc, &walls[0], OpeningKind::Door, offset, plan::standard_opening(OpeningKind::Door)).unwrap();
//! // Select tool: what is under the cursor, then drag it. Joined walls follow.
//! let hidden = BTreeSet::new();
//! let hit = plan::hit_test(&doc, Vec2::new(4.0, 3.0), 0.1, &hidden);
//! assert_eq!(hit, Some(PlanHit::WallEndpoint { wall_id: walls[1].clone(), end: WallEnd::B }));
//! plan::move_wall_endpoint(&mut doc, &walls[1], WallEnd::B, Vec2::new(5.0, 3.0), true).unwrap();
//! // Painting: outlines, labels and the rooms the walls enclose.
//! let _outline = plan::wall_outline(&doc.walls[0]);
//! assert_eq!(plan::wall_label(&doc.walls[0]).text, "4.00 m");
//! assert_eq!(plan::detect_rooms(&doc).len(), 1);
//! // Export.
//! let _dxf = creative::geom2d::export_floorplan_dxf(&doc);
//! let _blockout = creative::gravora::compile_floorplan(&doc);
//! ```
//!
//! # Conventions
//!
//! * Plan space is metres with X to the right and Y up. Angles are degrees, counter-clockwise.
//! * A wall is its centre-line `a -> b` plus a thickness; "left" and "right" are the sides seen
//!   walking from `a` to `b`. An opening takes `offset_m ..= offset_m + width_m` along its wall,
//!   measured from `a`. A fixture is a rectangle centred on its `origin`.
//! * Wall endpoints closer than [`JOIN_EPSILON_M`] are one joint: they move together.
//! * Rooms come in two kinds. A [`FloorplanRoom`] is a labelled rectangle the user draws; it has no
//!   walls until [`room_to_walls`] makes them. A [`DetectedRoom`] is computed by [`detect_rooms`]
//!   from whatever the walls enclose and is never stored.
//! * In the blockout, plan `(x, y)` becomes world `(x, height, y)`, Y up.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

pub use crate::bridge::{
    FloorplanDimension, FloorplanDoc, FloorplanFixture, FloorplanOpening, FloorplanRoad, FloorplanRoom, FloorplanWall,
    OpeningKind, PLAN_LAYER_DIMENSIONS, PLAN_LAYER_FIXTURES, PLAN_LAYER_OPENINGS, PLAN_LAYER_ROADS, PLAN_LAYER_ROOMS,
    PLAN_LAYER_WALLS, PLAN_LAYERS, Point2,
};
use crate::geom2d::{Polygon2, Rect2, Segment2, Vec2};

// ---------------------------------------------------------------------------
// Tolerances and defaults
// ---------------------------------------------------------------------------

/// Wall endpoints closer than this are one joint; also the snapping distance of [`detect_rooms`] (metres).
pub const JOIN_EPSILON_M: f32 = 0.01;
/// Shortest wall, dimension, road segment, opening or room side the editor accepts (metres).
pub const MIN_LENGTH_M: f32 = 0.02;
/// Thinnest wall the editor stores; a thinner positive value is raised to it (metres).
pub const MIN_WALL_THICKNESS_M: f32 = 0.05;
/// Lowest wall the editor stores; a lower positive value is raised to it (metres).
pub const MIN_WALL_HEIGHT_M: f32 = 0.1;
/// Wall thickness a new document draws with (metres).
pub const DEFAULT_WALL_THICKNESS_M: f32 = 0.15;
/// Wall height a new document draws with (metres).
pub const DEFAULT_WALL_HEIGHT_M: f32 = 2.7;
/// Road width used when none is known, such as a DXF polyline without a width (metres).
pub const DEFAULT_ROAD_WIDTH_M: f32 = 6.0;
/// Distance between a wall's face and its automatic length label (metres).
pub const WALL_LABEL_GAP_M: f32 = 0.15;
/// Largest absolute coordinate or size the editor accepts (metres).
pub const MAX_COORD_M: f32 = 1.0e6;
/// Thickness of a road slab in the 3D blockout (metres).
pub const ROAD_SLAB_HEIGHT_M: f32 = 0.05;
/// Blockout height of a fixture whose kind is not in [`FIXTURE_CATALOGUE`] (metres).
pub const DEFAULT_FIXTURE_HEIGHT_M: f32 = 0.9;

/// Slack when fitting openings into a wall, so rounding never rejects an exact fit.
const FIT_EPS: f32 = 1.0e-4;
/// Slack of [`validate`]: twice [`FIT_EPS`], so that it never reports what an editing operation accepted.
const CHECK_EPS: f32 = 2.0 * FIT_EPS;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why an edit was refused. The document is unchanged whenever one is returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// No item with this id is in the list the operation works on.
    NotFound(String),
    /// The named argument is NaN or infinite.
    NotFinite(&'static str),
    /// The named argument must be greater than zero.
    NonPositive(&'static str),
    /// The named argument must not be negative.
    Negative(&'static str),
    /// The named argument is beyond [`MAX_COORD_M`].
    OutOfRange(&'static str),
    /// The wall, dimension, road segment, opening or room side would be shorter than [`MIN_LENGTH_M`].
    TooShort,
    /// A wall chain or a road needs at least two distinct points.
    TooFewPoints,
    /// No free stretch of the wall is wide enough for the opening.
    OpeningDoesNotFit,
    /// The wall with this id would become too short for the openings it carries.
    WallTooShortForOpenings(String),
    /// The split point is inside the opening with this id.
    SplitInsideOpening(String),
    /// The point index is outside the road's point list.
    IndexOutOfRange(usize),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "no item with id `{id}`"),
            Self::NotFinite(what) => write!(f, "`{what}` is not a finite number"),
            Self::NonPositive(what) => write!(f, "`{what}` must be greater than zero"),
            Self::Negative(what) => write!(f, "`{what}` must not be negative"),
            Self::OutOfRange(what) => write!(f, "`{what}` is out of range"),
            Self::TooShort => f.write_str("too short"),
            Self::TooFewPoints => f.write_str("at least two distinct points are needed"),
            Self::OpeningDoesNotFit => f.write_str("the opening does not fit in the wall"),
            Self::WallTooShortForOpenings(id) => write!(f, "wall `{id}` would be too short for its openings"),
            Self::SplitInsideOpening(id) => write!(f, "the split point is inside opening `{id}`"),
            Self::IndexOutOfRange(i) => write!(f, "point index {i} is out of range"),
        }
    }
}

impl std::error::Error for PlanError {}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn v(p: Point2) -> Vec2 {
    Vec2::from_point(p)
}

fn is_finite2(p: Vec2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

fn in_range(p: Vec2) -> bool {
    is_finite2(p) && p.x.abs() <= MAX_COORD_M && p.y.abs() <= MAX_COORD_M
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// Clamp that never panics: NaN and an empty range both give `lo`.
fn clampf(x: f32, lo: f32, hi: f32) -> f32 {
    if !(lo <= hi) {
        return lo;
    }
    x.max(lo).min(hi)
}

fn unit_or_x(d: Vec2) -> Vec2 {
    let l = d.len();
    if l.is_finite() && l > 1.0e-6 { d.scale(1.0 / l) } else { Vec2::new(1.0, 0.0) }
}

fn rotate(p: Vec2, deg: f32) -> Vec2 {
    let (s, c) = if deg.is_finite() { deg.to_radians().sin_cos() } else { (0.0, 1.0) };
    Vec2::new(p.x * c - p.y * s, p.x * s + p.y * c)
}

fn closest_on_segment(a: Vec2, b: Vec2, p: Vec2) -> Vec2 {
    let d = b.sub(a);
    let l2 = d.dot(d);
    if !(l2 > 1.0e-12) {
        return a;
    }
    let t = clampf(p.sub(a).dot(d) / l2, 0.0, 1.0);
    a.add(d.scale(t))
}

fn dist_to_segment(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    closest_on_segment(a, b, p).distance(p)
}

fn check_point(p: Vec2, what: &'static str) -> Result<Vec2, PlanError> {
    if !is_finite2(p) {
        return Err(PlanError::NotFinite(what));
    }
    if !in_range(p) {
        return Err(PlanError::OutOfRange(what));
    }
    Ok(p)
}

fn check_delta(delta: Vec2) -> Result<Vec2, PlanError> {
    check_point(delta, "delta")
}

fn check_positive(x: f32, what: &'static str) -> Result<f32, PlanError> {
    if !x.is_finite() {
        return Err(PlanError::NotFinite(what));
    }
    if x <= 0.0 {
        return Err(PlanError::NonPositive(what));
    }
    if x > MAX_COORD_M {
        return Err(PlanError::OutOfRange(what));
    }
    Ok(x)
}

fn check_side(x: f32, what: &'static str) -> Result<f32, PlanError> {
    let x = check_positive(x, what)?;
    if x < MIN_LENGTH_M {
        return Err(PlanError::TooShort);
    }
    Ok(x)
}

fn not_found(id: &str) -> PlanError {
    PlanError::NotFound(id.to_owned())
}

/// Angle of `dir` in degrees, turned by 180 when needed so that text along it is never upside down: `(-90, 90]`.
fn readable_angle_deg(dir: Vec2) -> f32 {
    let mut deg = dir.y.atan2(dir.x).to_degrees();
    if !deg.is_finite() {
        return 0.0;
    }
    if deg > 90.0 {
        deg -= 180.0;
    } else if deg <= -90.0 {
        deg += 180.0;
    }
    deg
}

/// The direction that is "up" for text written at `angle_deg`.
fn text_up(angle_deg: f32) -> Vec2 {
    let (s, c) = angle_deg.to_radians().sin_cos();
    Vec2::new(-s, c)
}

// ---------------------------------------------------------------------------
// Ids and lookup
// ---------------------------------------------------------------------------

fn all_ids(doc: &FloorplanDoc) -> impl Iterator<Item = &str> {
    doc.walls
        .iter()
        .map(|w| w.id.as_str())
        .chain(doc.rooms.iter().map(|r| r.id.as_str()))
        .chain(doc.openings.iter().map(|o| o.id.as_str()))
        .chain(doc.dimensions.iter().map(|d| d.id.as_str()))
        .chain(doc.roads.iter().map(|r| r.id.as_str()))
        .chain(doc.fixtures.iter().map(|f| f.id.as_str()))
}

/// An id `<prefix>-<n>` that no wall, room, opening, dimension, road or fixture of `doc` has: `n` is one more than the largest in use.
pub fn next_id(doc: &FloorplanDoc, prefix: &str) -> String {
    let mut largest: u64 = 0;
    let mut too_big = false;
    for id in all_ids(doc) {
        let Some(digits) = id.strip_prefix(prefix).and_then(|rest| rest.strip_prefix('-')) else { continue };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        match digits.parse::<u64>() {
            Ok(n) => largest = largest.max(n),
            Err(_) => too_big = true,
        }
    }
    if !too_big && let Some(n) = largest.checked_add(1) {
        return format!("{prefix}-{n}");
    }
    // A number beyond u64 is in use: take the first free one instead.
    let live: BTreeSet<&str> = all_ids(doc).collect();
    let mut n: u64 = 1;
    loop {
        let candidate = format!("{prefix}-{n}");
        if !live.contains(candidate.as_str()) {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

/// The wall with this id.
pub fn find_wall<'a>(doc: &'a FloorplanDoc, id: &str) -> Option<&'a FloorplanWall> {
    doc.walls.iter().find(|w| w.id == id)
}

/// The room rectangle with this id.
pub fn find_room<'a>(doc: &'a FloorplanDoc, id: &str) -> Option<&'a FloorplanRoom> {
    doc.rooms.iter().find(|r| r.id == id)
}

/// The opening with this id.
pub fn find_opening<'a>(doc: &'a FloorplanDoc, id: &str) -> Option<&'a FloorplanOpening> {
    doc.openings.iter().find(|o| o.id == id)
}

/// The dimension with this id.
pub fn find_dimension<'a>(doc: &'a FloorplanDoc, id: &str) -> Option<&'a FloorplanDimension> {
    doc.dimensions.iter().find(|d| d.id == id)
}

/// The road with this id.
pub fn find_road<'a>(doc: &'a FloorplanDoc, id: &str) -> Option<&'a FloorplanRoad> {
    doc.roads.iter().find(|r| r.id == id)
}

/// The fixture with this id.
pub fn find_fixture<'a>(doc: &'a FloorplanDoc, id: &str) -> Option<&'a FloorplanFixture> {
    doc.fixtures.iter().find(|f| f.id == id)
}

fn wall_index(doc: &FloorplanDoc, id: &str) -> Result<usize, PlanError> {
    doc.walls.iter().position(|w| w.id == id).ok_or_else(|| not_found(id))
}

fn room_index(doc: &FloorplanDoc, id: &str) -> Result<usize, PlanError> {
    doc.rooms.iter().position(|r| r.id == id).ok_or_else(|| not_found(id))
}

fn opening_index(doc: &FloorplanDoc, id: &str) -> Result<usize, PlanError> {
    doc.openings.iter().position(|o| o.id == id).ok_or_else(|| not_found(id))
}

fn dimension_index(doc: &FloorplanDoc, id: &str) -> Result<usize, PlanError> {
    doc.dimensions.iter().position(|d| d.id == id).ok_or_else(|| not_found(id))
}

fn road_index(doc: &FloorplanDoc, id: &str) -> Result<usize, PlanError> {
    doc.roads.iter().position(|r| r.id == id).ok_or_else(|| not_found(id))
}

fn fixture_index(doc: &FloorplanDoc, id: &str) -> Result<usize, PlanError> {
    doc.fixtures.iter().position(|f| f.id == id).ok_or_else(|| not_found(id))
}

/// Add the standard layers an older document lacks to `doc.layers`; returns how many were added.
pub fn ensure_layers(doc: &mut FloorplanDoc) -> usize {
    let mut added = 0;
    for layer in PLAN_LAYERS {
        if !doc.layers.iter().any(|l| l == layer) {
            doc.layers.push(layer.to_owned());
            added += 1;
        }
    }
    added
}

// ---------------------------------------------------------------------------
// Walls: geometry
// ---------------------------------------------------------------------------

/// One end of a wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallEnd {
    /// The wall's `a`.
    A,
    /// The wall's `b`.
    B,
}

/// The wall's centre-line.
pub fn wall_segment(wall: &FloorplanWall) -> Segment2 {
    Segment2::new(v(wall.a), v(wall.b))
}

/// Length of the wall's centre-line in metres; zero when an endpoint is not finite.
pub fn wall_length(wall: &FloorplanWall) -> f32 {
    let l = v(wall.a).distance(v(wall.b));
    if l.is_finite() { l } else { 0.0 }
}

/// Unit vector from `a` to `b`; `+X` for a wall without length.
pub fn wall_direction(wall: &FloorplanWall) -> Vec2 {
    unit_or_x(v(wall.b).sub(v(wall.a)))
}

/// Thickness the wall is drawn and built with: the stored one, never below [`MIN_WALL_THICKNESS_M`].
pub fn wall_thickness(wall: &FloorplanWall) -> f32 {
    if wall.thickness_m.is_finite() { wall.thickness_m.max(MIN_WALL_THICKNESS_M) } else { MIN_WALL_THICKNESS_M }
}

/// Height the wall is built with: the stored one, never below [`MIN_WALL_HEIGHT_M`].
pub fn wall_height(wall: &FloorplanWall) -> f32 {
    if wall.height_m.is_finite() { wall.height_m.max(MIN_WALL_HEIGHT_M) } else { MIN_WALL_HEIGHT_M }
}

/// Position of one end of the wall.
pub fn wall_end(wall: &FloorplanWall, end: WallEnd) -> Vec2 {
    match end {
        WallEnd::A => v(wall.a),
        WallEnd::B => v(wall.b),
    }
}

/// The wall's footprint, counter-clockwise: right of `a`, right of `b`, left of `b`, left of `a`.
pub fn wall_outline(wall: &FloorplanWall) -> [Vec2; 4] {
    let a = v(wall.a);
    let b = v(wall.b);
    let n = wall_direction(wall).perp().scale(wall_thickness(wall) * 0.5);
    [a.sub(n), b.sub(n), b.add(n), a.add(n)]
}

/// Distance from `a` to the point of the centre-line nearest to `p`, within `0 ..= length`.
pub fn project_on_wall(wall: &FloorplanWall, p: Vec2) -> f32 {
    let along = p.sub(v(wall.a)).dot(wall_direction(wall));
    clampf(along, 0.0, wall_length(wall))
}

/// The point of the centre-line at `distance_m` from `a`, kept within the wall.
pub fn point_on_wall(wall: &FloorplanWall, distance_m: f32) -> Vec2 {
    v(wall.a).add(wall_direction(wall).scale(clampf(distance_m, 0.0, wall_length(wall))))
}

// ---------------------------------------------------------------------------
// Walls: editing
// ---------------------------------------------------------------------------

fn check_wall_size(thickness_m: f32, height_m: f32) -> Result<(f32, f32), PlanError> {
    let thickness = check_positive(thickness_m, "thickness_m")?.max(MIN_WALL_THICKNESS_M);
    let height = check_positive(height_m, "height_m")?.max(MIN_WALL_HEIGHT_M);
    Ok((thickness, height))
}

/// Add a wall from `a` to `b` and return its id.
pub fn add_wall(doc: &mut FloorplanDoc, a: Vec2, b: Vec2, thickness_m: f32, height_m: f32) -> Result<String, PlanError> {
    check_point(a, "a")?;
    check_point(b, "b")?;
    let (thickness_m, height_m) = check_wall_size(thickness_m, height_m)?;
    if a.distance(b) < MIN_LENGTH_M {
        return Err(PlanError::TooShort);
    }
    let id = next_id(doc, "wall");
    doc.walls.push(FloorplanWall { id: id.clone(), a: a.to_point(), b: b.to_point(), thickness_m, height_m });
    Ok(id)
}

/// Add one wall per pair of consecutive points, plus a closing wall when `closed`; returns the ids in order.
///
/// Points that repeat the one before them are skipped, so a double click at the end is harmless.
pub fn add_wall_chain(doc: &mut FloorplanDoc, points: &[Vec2], closed: bool, thickness_m: f32, height_m: f32) -> Result<Vec<String>, PlanError> {
    for p in points {
        check_point(*p, "points")?;
    }
    let (thickness_m, height_m) = check_wall_size(thickness_m, height_m)?;
    let mut pts: Vec<Vec2> = Vec::with_capacity(points.len());
    for p in points {
        if pts.last().is_none_or(|last| last.distance(*p) >= MIN_LENGTH_M) {
            pts.push(*p);
        }
    }
    if closed && pts.len() >= 2 && pts[0].distance(pts[pts.len() - 1]) < MIN_LENGTH_M {
        pts.pop();
    }
    if pts.len() < 2 {
        return Err(PlanError::TooFewPoints);
    }
    let count = if closed && pts.len() >= 3 { pts.len() } else { pts.len() - 1 };
    let mut ids = Vec::with_capacity(count);
    for i in 0..count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let id = next_id(doc, "wall");
        doc.walls.push(FloorplanWall { id: id.clone(), a: a.to_point(), b: b.to_point(), thickness_m, height_m });
        ids.push(id);
    }
    Ok(ids)
}

/// Delete a wall together with its openings; returns the ids of the openings that went with it.
pub fn delete_wall(doc: &mut FloorplanDoc, id: &str) -> Result<Vec<String>, PlanError> {
    let index = wall_index(doc, id)?;
    doc.walls.remove(index);
    let mut removed = Vec::new();
    if doc.walls.iter().any(|w| w.id == id) {
        // A damaged document with two walls of one id: the openings stay with the other wall.
        return Ok(removed);
    }
    doc.openings.retain(|o| {
        if o.wall_id == id {
            removed.push(o.id.clone());
            false
        } else {
            true
        }
    });
    Ok(removed)
}

/// Set the thickness and the height of a wall.
pub fn set_wall_size(doc: &mut FloorplanDoc, id: &str, thickness_m: f32, height_m: f32) -> Result<(), PlanError> {
    let (thickness_m, height_m) = check_wall_size(thickness_m, height_m)?;
    let index = wall_index(doc, id)?;
    doc.walls[index].thickness_m = thickness_m;
    doc.walls[index].height_m = height_m;
    Ok(())
}

struct WallChange {
    index: usize,
    a: Vec2,
    b: Vec2,
    moved_a: bool,
    moved_b: bool,
}

/// New offsets for the openings of a wall whose length changed, in their old order, or `None` when they no longer fit.
fn refit_openings(mut items: Vec<(usize, f32, f32)>, new_len: f32) -> Option<Vec<(usize, f32)>> {
    items.sort_by(|x, y| x.1.total_cmp(&y.1));
    let mut cursor = 0.0_f32;
    for item in items.iter_mut() {
        item.1 = item.1.max(cursor);
        cursor = item.1 + item.2;
    }
    let mut limit = new_len;
    for item in items.iter_mut().rev() {
        item.1 = item.1.min(limit - item.2);
        limit = item.1;
    }
    if items.first().is_some_and(|item| item.1 < -FIT_EPS) {
        return None;
    }
    Some(items.into_iter().map(|(index, offset, _)| (index, offset.max(0.0))).collect())
}

/// Check every change, then apply them all or none. Returns the ids of the walls that moved.
fn apply_wall_changes(doc: &mut FloorplanDoc, changes: Vec<WallChange>) -> Result<Vec<String>, PlanError> {
    let mut offsets: Vec<(usize, f32)> = Vec::new();
    for change in &changes {
        check_point(change.a, "a")?;
        check_point(change.b, "b")?;
        let wall = &doc.walls[change.index];
        let new_len = change.a.distance(change.b);
        if !(new_len >= MIN_LENGTH_M) {
            return Err(PlanError::TooShort);
        }
        // An opening keeps its distance to the end of the wall that stayed where it was.
        let shift = if change.moved_a && !change.moved_b { new_len - wall_length(wall) } else { 0.0 };
        let items: Vec<(usize, f32, f32)> = doc
            .openings
            .iter()
            .enumerate()
            .filter(|(_, o)| o.wall_id == wall.id)
            .map(|(i, o)| (i, o.offset_m + shift, o.width_m))
            .collect();
        if items.is_empty() {
            continue;
        }
        match refit_openings(items, new_len) {
            Some(fit) => offsets.extend(fit),
            // A wall that moved as a whole keeps its length but for rounding: its openings stay as they are.
            None if change.moved_a && change.moved_b => {}
            None => return Err(PlanError::WallTooShortForOpenings(wall.id.clone())),
        }
    }
    let mut changed = Vec::new();
    for change in changes {
        let wall = &mut doc.walls[change.index];
        let (a, b) = (change.a.to_point(), change.b.to_point());
        if wall.a != a || wall.b != b {
            wall.a = a;
            wall.b = b;
            changed.push(wall.id.clone());
        }
    }
    for (index, offset) in offsets {
        doc.openings[index].offset_m = offset;
    }
    Ok(changed)
}

/// Move a wall by `delta`; returns the ids of the walls whose geometry changed, the moved one first.
///
/// With `follow_joined`, every endpoint of another wall that lies on this wall's centre-line (a
/// corner or a T-junction, within [`JOIN_EPSILON_M`]) moves by the same `delta`, so those walls
/// stretch and the plan stays closed. Openings on a stretched wall keep their distance to the end
/// that did not move. Nothing changes when a wall would become shorter than [`MIN_LENGTH_M`] or
/// than its openings.
pub fn move_wall(doc: &mut FloorplanDoc, id: &str, delta: Vec2, follow_joined: bool) -> Result<Vec<String>, PlanError> {
    check_delta(delta)?;
    let index = wall_index(doc, id)?;
    let a = v(doc.walls[index].a);
    let b = v(doc.walls[index].b);
    let mut changes = vec![WallChange { index, a: a.add(delta), b: b.add(delta), moved_a: true, moved_b: true }];
    if follow_joined {
        for (i, other) in doc.walls.iter().enumerate() {
            if i == index {
                continue;
            }
            let (oa, ob) = (v(other.a), v(other.b));
            let moved_a = dist_to_segment(a, b, oa) <= JOIN_EPSILON_M;
            let moved_b = dist_to_segment(a, b, ob) <= JOIN_EPSILON_M;
            if moved_a || moved_b {
                changes.push(WallChange {
                    index: i,
                    a: if moved_a { oa.add(delta) } else { oa },
                    b: if moved_b { ob.add(delta) } else { ob },
                    moved_a,
                    moved_b,
                });
            }
        }
    }
    apply_wall_changes(doc, changes)
}

/// Move one end of a wall to `to`; returns the ids of the walls whose geometry changed, the dragged one first.
///
/// With `follow_joined`, the endpoints of other walls that share this joint (within
/// [`JOIN_EPSILON_M`] of the old position) land on `to` as well. Openings keep their distance to
/// the end of their wall that did not move and are pushed inwards when the wall gets shorter.
/// Nothing changes when a wall would become shorter than [`MIN_LENGTH_M`] or than its openings.
pub fn move_wall_endpoint(doc: &mut FloorplanDoc, id: &str, end: WallEnd, to: Vec2, follow_joined: bool) -> Result<Vec<String>, PlanError> {
    check_point(to, "to")?;
    let index = wall_index(doc, id)?;
    let a = v(doc.walls[index].a);
    let b = v(doc.walls[index].b);
    let old = match end {
        WallEnd::A => a,
        WallEnd::B => b,
    };
    let mut changes = vec![match end {
        WallEnd::A => WallChange { index, a: to, b, moved_a: true, moved_b: false },
        WallEnd::B => WallChange { index, a, b: to, moved_a: false, moved_b: true },
    }];
    if follow_joined {
        for (i, other) in doc.walls.iter().enumerate() {
            if i == index {
                continue;
            }
            let (oa, ob) = (v(other.a), v(other.b));
            let moved_a = oa.distance(old) <= JOIN_EPSILON_M;
            let moved_b = ob.distance(old) <= JOIN_EPSILON_M;
            // A wall with both ends on the joint has no length (a damaged document): it is left alone.
            if moved_a != moved_b {
                changes.push(WallChange { index: i, a: if moved_a { to } else { oa }, b: if moved_b { to } else { ob }, moved_a, moved_b });
            }
        }
    }
    apply_wall_changes(doc, changes)
}

/// Give a wall the length `length_m`, keeping `a` and the direction: `b` moves, and the walls joined at `b` follow it.
pub fn set_wall_length(doc: &mut FloorplanDoc, id: &str, length_m: f32) -> Result<Vec<String>, PlanError> {
    let length_m = check_positive(length_m, "length_m")?;
    if length_m < MIN_LENGTH_M {
        return Err(PlanError::TooShort);
    }
    let index = wall_index(doc, id)?;
    let wall = &doc.walls[index];
    if wall_length(wall) <= 1.0e-6 {
        return Err(PlanError::TooShort);
    }
    let to = v(wall.a).add(wall_direction(wall).scale(length_m));
    move_wall_endpoint(doc, id, WallEnd::B, to, true)
}

/// What [`split_wall`] did.
#[derive(Clone, Debug, PartialEq)]
pub struct WallSplit {
    /// Id of the new wall, which runs from the split point to the old `b`.
    pub new_wall_id: String,
    /// The split point: the old wall's new `b` and the new wall's `a`.
    pub point: Vec2,
    /// Ids of the openings that now belong to the new wall.
    pub moved_openings: Vec<String>,
}

/// Split a wall at the point of its centre-line nearest to `at`.
///
/// The wall keeps its id and now ends at the split point; a new wall with the same thickness and
/// height continues to the old `b` and sits right after it in the list. Every opening stays where
/// it is in the plan: those beyond the split point move to the new wall. A split closer than
/// [`MIN_LENGTH_M`] to an end, or inside an opening, is refused.
pub fn split_wall(doc: &mut FloorplanDoc, id: &str, at: Vec2) -> Result<WallSplit, PlanError> {
    check_point(at, "at")?;
    let index = wall_index(doc, id)?;
    let wall = doc.walls[index].clone();
    let length = wall_length(&wall);
    let cut = project_on_wall(&wall, at);
    if cut < MIN_LENGTH_M || length - cut < MIN_LENGTH_M {
        return Err(PlanError::TooShort);
    }
    for o in doc.openings.iter().filter(|o| o.wall_id == id) {
        if o.offset_m < cut - FIT_EPS && o.offset_m + o.width_m > cut + FIT_EPS {
            return Err(PlanError::SplitInsideOpening(o.id.clone()));
        }
    }
    let point = v(wall.a).add(wall_direction(&wall).scale(cut));
    if !(point.distance(v(wall.a)) >= MIN_LENGTH_M && point.distance(v(wall.b)) >= MIN_LENGTH_M) {
        return Err(PlanError::TooShort);
    }
    let new_wall_id = next_id(doc, "wall");
    doc.walls[index].b = point.to_point();
    doc.walls.insert(
        index + 1,
        FloorplanWall { id: new_wall_id.clone(), a: point.to_point(), b: wall.b, thickness_m: wall.thickness_m, height_m: wall.height_m },
    );
    let mut moved_openings = Vec::new();
    for o in doc.openings.iter_mut().filter(|o| o.wall_id == id) {
        if o.offset_m + o.width_m * 0.5 > cut {
            o.wall_id = new_wall_id.clone();
            o.offset_m = (o.offset_m - cut).max(0.0);
            moved_openings.push(o.id.clone());
        } else {
            o.offset_m = o.offset_m.min((cut - o.width_m).max(0.0));
        }
    }
    Ok(WallSplit { new_wall_id, point, moved_openings })
}

fn has_wall_between(doc: &FloorplanDoc, p: Vec2, q: Vec2) -> bool {
    doc.walls.iter().any(|w| {
        let (a, b) = (v(w.a), v(w.b));
        (a.distance(p) <= JOIN_EPSILON_M && b.distance(q) <= JOIN_EPSILON_M) || (a.distance(q) <= JOIN_EPSILON_M && b.distance(p) <= JOIN_EPSILON_M)
    })
}

/// Build the four walls of a room rectangle and return the ids of the new ones.
///
/// The walls go counter-clockwise from the room's origin: bottom, right, top, left. A side that
/// already has a wall between the same two corners is not built again, so two rooms that share a
/// whole side share one wall. The room itself stays: it carries the label.
pub fn room_to_walls(doc: &mut FloorplanDoc, room_id: &str, thickness_m: f32, height_m: f32) -> Result<Vec<String>, PlanError> {
    let (thickness_m, height_m) = check_wall_size(thickness_m, height_m)?;
    let index = room_index(doc, room_id)?;
    let rect = room_rect(&doc.rooms[index]);
    check_point(rect.min, "room")?;
    check_point(rect.max, "room")?;
    if rect.width() < MIN_LENGTH_M || rect.height() < MIN_LENGTH_M {
        return Err(PlanError::TooShort);
    }
    let corners = [rect.min, Vec2::new(rect.max.x, rect.min.y), rect.max, Vec2::new(rect.min.x, rect.max.y)];
    let mut ids = Vec::new();
    for i in 0..4 {
        let (p, q) = (corners[i], corners[(i + 1) % 4]);
        if has_wall_between(doc, p, q) {
            continue;
        }
        let id = next_id(doc, "wall");
        doc.walls.push(FloorplanWall { id: id.clone(), a: p.to_point(), b: q.to_point(), thickness_m, height_m });
        ids.push(id);
    }
    Ok(ids)
}

// ---------------------------------------------------------------------------
// Rooms
// ---------------------------------------------------------------------------

/// The room's rectangle.
pub fn room_rect(room: &FloorplanRoom) -> Rect2 {
    let origin = v(room.origin);
    Rect2 { min: origin, max: Vec2::new(origin.x + room.width_m.max(0.0), origin.y + room.depth_m.max(0.0)) }
}

/// Add a room rectangle whose corner with the smallest X and Y is `origin`; returns its id.
pub fn add_room(doc: &mut FloorplanDoc, label: &str, origin: Vec2, width_m: f32, depth_m: f32) -> Result<String, PlanError> {
    check_point(origin, "origin")?;
    let width_m = check_side(width_m, "width_m")?;
    let depth_m = check_side(depth_m, "depth_m")?;
    check_point(Vec2::new(origin.x + width_m, origin.y + depth_m), "origin")?;
    let id = next_id(doc, "room");
    doc.rooms.push(FloorplanRoom { id: id.clone(), label: label.to_owned(), origin: origin.to_point(), width_m, depth_m });
    Ok(id)
}

/// Add a room rectangle spanning two opposite corners, in any order, as a drag gives them; returns its id.
pub fn add_room_between(doc: &mut FloorplanDoc, label: &str, corner: Vec2, opposite: Vec2) -> Result<String, PlanError> {
    check_point(corner, "corner")?;
    check_point(opposite, "opposite")?;
    let rect = Rect2::from_points(corner, opposite);
    add_room(doc, label, rect.min, rect.width(), rect.height())
}

/// Move a room rectangle by `delta`.
pub fn move_room(doc: &mut FloorplanDoc, id: &str, delta: Vec2) -> Result<(), PlanError> {
    check_delta(delta)?;
    let index = room_index(doc, id)?;
    let origin = check_point(v(doc.rooms[index].origin).add(delta), "delta")?;
    doc.rooms[index].origin = origin.to_point();
    Ok(())
}

/// Give a room a new width and depth, keeping its origin.
pub fn resize_room(doc: &mut FloorplanDoc, id: &str, width_m: f32, depth_m: f32) -> Result<(), PlanError> {
    let width_m = check_side(width_m, "width_m")?;
    let depth_m = check_side(depth_m, "depth_m")?;
    let index = room_index(doc, id)?;
    doc.rooms[index].width_m = width_m;
    doc.rooms[index].depth_m = depth_m;
    Ok(())
}

/// Give a room a new rectangle, as a resize handle of the view produces; `min` and `max` may be swapped.
pub fn set_room_rect(doc: &mut FloorplanDoc, id: &str, rect: Rect2) -> Result<(), PlanError> {
    check_point(rect.min, "rect")?;
    check_point(rect.max, "rect")?;
    let rect = Rect2::from_points(rect.min, rect.max);
    let width_m = check_side(rect.width(), "rect")?;
    let depth_m = check_side(rect.height(), "rect")?;
    let index = room_index(doc, id)?;
    let room = &mut doc.rooms[index];
    room.origin = rect.min.to_point();
    room.width_m = width_m;
    room.depth_m = depth_m;
    Ok(())
}

/// Change a room's label.
pub fn rename_room(doc: &mut FloorplanDoc, id: &str, label: &str) -> Result<(), PlanError> {
    let index = room_index(doc, id)?;
    doc.rooms[index].label = label.to_owned();
    Ok(())
}

/// Delete a room rectangle and return it. Walls made from it stay.
pub fn delete_room(doc: &mut FloorplanDoc, id: &str) -> Result<FloorplanRoom, PlanError> {
    let index = room_index(doc, id)?;
    Ok(doc.rooms.remove(index))
}

// ---------------------------------------------------------------------------
// Openings
// ---------------------------------------------------------------------------

/// Width, clear height and sill height of an opening, in metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpeningSize {
    /// Width along the wall.
    pub width_m: f32,
    /// Clear height, from the sill to the lintel.
    pub height_m: f32,
    /// Height of the sill above the floor (zero for a door).
    pub sill_m: f32,
}

/// The usual size of a door (0.90 x 2.10 on the floor) or a window (1.20 x 1.20 with a 0.90 sill).
pub fn standard_opening(kind: OpeningKind) -> OpeningSize {
    match kind {
        OpeningKind::Door => OpeningSize { width_m: 0.9, height_m: 2.1, sill_m: 0.0 },
        OpeningKind::Window => OpeningSize { width_m: 1.2, height_m: 1.2, sill_m: 0.9 },
    }
}

fn check_opening_size(size: OpeningSize) -> Result<OpeningSize, PlanError> {
    let width_m = check_side(size.width_m, "width_m")?;
    let height_m = check_positive(size.height_m, "height_m")?;
    if !size.sill_m.is_finite() {
        return Err(PlanError::NotFinite("sill_m"));
    }
    if size.sill_m < 0.0 {
        return Err(PlanError::Negative("sill_m"));
    }
    if size.sill_m > MAX_COORD_M {
        return Err(PlanError::OutOfRange("sill_m"));
    }
    Ok(OpeningSize { width_m, height_m, sill_m: size.sill_m })
}

/// The free position nearest to `desired` for an opening `width` wide on a wall `len` long, beside the `occupied` stretches.
fn place_opening(len: f32, width: f32, desired: f32, occupied: &[(f32, f32)]) -> Option<f32> {
    if !(len.is_finite() && width.is_finite() && desired.is_finite()) || width <= 0.0 || width > len + FIT_EPS {
        return None;
    }
    let mut taken: Vec<(f32, f32)> = occupied
        .iter()
        .filter(|(s, e)| s.is_finite() && e.is_finite())
        .map(|&(s, e)| (s.max(0.0), e.min(len)))
        .filter(|(s, e)| e > s)
        .collect();
    taken.sort_by(|x, y| x.0.total_cmp(&y.0));
    let consider = |from: f32, to: f32, best: &mut Option<f32>| {
        if to - from >= width - FIT_EPS {
            let candidate = clampf(desired, from, (to - width).max(from));
            if best.is_none_or(|b| (candidate - desired).abs() < (b - desired).abs()) {
                *best = Some(candidate);
            }
        }
    };
    let mut best: Option<f32> = None;
    let mut cursor = 0.0_f32;
    for &(s, e) in &taken {
        if s > cursor {
            consider(cursor, s, &mut best);
        }
        cursor = cursor.max(e);
    }
    if len > cursor {
        consider(cursor, len, &mut best);
    }
    best
}

fn placement_on(doc: &FloorplanDoc, wall_id: &str, skip_opening: Option<&str>, width: f32, desired: f32) -> Result<f32, PlanError> {
    let wall = find_wall(doc, wall_id).ok_or_else(|| not_found(wall_id))?;
    let occupied: Vec<(f32, f32)> = doc
        .openings
        .iter()
        .filter(|o| o.wall_id == wall_id && Some(o.id.as_str()) != skip_opening)
        .map(|o| (o.offset_m, o.offset_m + o.width_m))
        .collect();
    place_opening(wall_length(wall), width, desired, &occupied).ok_or(PlanError::OpeningDoesNotFit)
}

/// The `offset_m` that centres an opening `width_m` wide under the point `p` (before clamping into the wall).
pub fn opening_offset_at(wall: &FloorplanWall, width_m: f32, p: Vec2) -> f32 {
    let along = p.sub(v(wall.a)).dot(wall_direction(wall));
    if along.is_finite() && width_m.is_finite() { along - width_m * 0.5 } else { 0.0 }
}

/// Add a door or a window to a wall and return its id.
///
/// `offset_m` is where the opening should start, measured from the wall's `a`. It lands on the
/// nearest position that is inside the wall and clear of the other openings; read the result back
/// with [`find_opening`]. [`PlanError::OpeningDoesNotFit`] when no free stretch is wide enough.
pub fn add_opening(doc: &mut FloorplanDoc, wall_id: &str, kind: OpeningKind, offset_m: f32, size: OpeningSize) -> Result<String, PlanError> {
    if !offset_m.is_finite() {
        return Err(PlanError::NotFinite("offset_m"));
    }
    let size = check_opening_size(size)?;
    let offset_m = placement_on(doc, wall_id, None, size.width_m, offset_m)?;
    let id = next_id(doc, "opening");
    doc.openings.push(FloorplanOpening {
        id: id.clone(),
        wall_id: wall_id.to_owned(),
        kind,
        offset_m,
        width_m: size.width_m,
        height_m: size.height_m,
        sill_m: size.sill_m,
        hinge_at_end: false,
        swing_right: false,
    });
    Ok(id)
}

/// Slide an opening along its wall towards `offset_m`; returns the offset it got.
///
/// The opening lands on the free position nearest to the wanted one: inside the wall and never
/// over another opening (it jumps past a neighbour only when that side is nearer).
pub fn move_opening(doc: &mut FloorplanDoc, id: &str, offset_m: f32) -> Result<f32, PlanError> {
    if !offset_m.is_finite() {
        return Err(PlanError::NotFinite("offset_m"));
    }
    let index = opening_index(doc, id)?;
    let wall_id = doc.openings[index].wall_id.clone();
    let offset = placement_on(doc, &wall_id, Some(id), doc.openings[index].width_m, offset_m)?;
    doc.openings[index].offset_m = offset;
    Ok(offset)
}

/// Move an opening to another wall (or the same one), near `offset_m`; returns the offset it got.
pub fn move_opening_to_wall(doc: &mut FloorplanDoc, id: &str, wall_id: &str, offset_m: f32) -> Result<f32, PlanError> {
    if !offset_m.is_finite() {
        return Err(PlanError::NotFinite("offset_m"));
    }
    let index = opening_index(doc, id)?;
    let offset = placement_on(doc, wall_id, Some(id), doc.openings[index].width_m, offset_m)?;
    doc.openings[index].wall_id = wall_id.to_owned();
    doc.openings[index].offset_m = offset;
    Ok(offset)
}

/// Give an opening a new size, keeping its centre where the wall and the neighbours allow; returns the offset it got.
pub fn resize_opening(doc: &mut FloorplanDoc, id: &str, size: OpeningSize) -> Result<f32, PlanError> {
    let size = check_opening_size(size)?;
    let index = opening_index(doc, id)?;
    let opening = &doc.openings[index];
    let centre = opening.offset_m + opening.width_m * 0.5;
    let wanted = if centre.is_finite() { centre - size.width_m * 0.5 } else { 0.0 };
    let wall_id = opening.wall_id.clone();
    let offset = placement_on(doc, &wall_id, Some(id), size.width_m, wanted)?;
    let opening = &mut doc.openings[index];
    opening.offset_m = offset;
    opening.width_m = size.width_m;
    opening.height_m = size.height_m;
    opening.sill_m = size.sill_m;
    Ok(offset)
}

/// Choose the hinge edge and the side a door opens to (see [`FloorplanOpening`]).
pub fn set_opening_swing(doc: &mut FloorplanDoc, id: &str, hinge_at_end: bool, swing_right: bool) -> Result<(), PlanError> {
    let index = opening_index(doc, id)?;
    doc.openings[index].hinge_at_end = hinge_at_end;
    doc.openings[index].swing_right = swing_right;
    Ok(())
}

/// Delete an opening and return it.
pub fn delete_opening(doc: &mut FloorplanDoc, id: &str) -> Result<FloorplanOpening, PlanError> {
    let index = opening_index(doc, id)?;
    Ok(doc.openings.remove(index))
}

fn opening_range(wall: &FloorplanWall, opening: &FloorplanOpening) -> (f32, f32) {
    let length = wall_length(wall);
    let start = clampf(opening.offset_m, 0.0, length);
    let end = clampf(opening.offset_m + opening.width_m, start, length);
    (start, end)
}

/// The two points of the wall's centre-line where the opening starts and ends, nearer `a` first, kept within the wall.
pub fn opening_span(wall: &FloorplanWall, opening: &FloorplanOpening) -> (Vec2, Vec2) {
    let (start, end) = opening_range(wall, opening);
    let a = v(wall.a);
    let dir = wall_direction(wall);
    (a.add(dir.scale(start)), a.add(dir.scale(end)))
}

/// The opening's footprint across the wall's thickness, counter-clockwise like [`wall_outline`].
pub fn opening_outline(wall: &FloorplanWall, opening: &FloorplanOpening) -> [Vec2; 4] {
    let (start, end) = opening_span(wall, opening);
    let n = wall_direction(wall).perp().scale(wall_thickness(wall) * 0.5);
    [start.sub(n), end.sub(n), end.add(n), start.add(n)]
}

/// Plan symbol of a door: the open leaf and the quarter circle its free edge travels.
#[derive(Clone, Debug, PartialEq)]
pub struct DoorSwing {
    /// Hinge, on the wall's centre-line.
    pub hinge: Vec2,
    /// Free edge of the leaf when the door is shut: the other end of the opening.
    pub closed_end: Vec2,
    /// Free edge of the leaf when the door is open at a right angle.
    pub open_end: Vec2,
    /// Leaf length, which is the opening's width.
    pub radius_m: f32,
    /// Direction from the hinge to `closed_end`, in degrees.
    pub start_angle_deg: f32,
    /// `90` when the leaf turns counter-clockwise from shut to open, `-90` when clockwise.
    pub sweep_deg: f32,
    /// The arc from `closed_end` to `open_end`, as `segments + 1` points.
    pub arc: Vec<Vec2>,
}

/// The swing of a door, with its arc cut into `segments` pieces (1 to 256); `None` for a window or an opening without width.
pub fn door_swing(wall: &FloorplanWall, opening: &FloorplanOpening, segments: usize) -> Option<DoorSwing> {
    if opening.kind != OpeningKind::Door {
        return None;
    }
    let (start, end) = opening_span(wall, opening);
    let (hinge, closed_end) = if opening.hinge_at_end { (end, start) } else { (start, end) };
    let radius_m = hinge.distance(closed_end);
    if !(radius_m > 1.0e-6) || !is_finite2(hinge) {
        return None;
    }
    let along = closed_end.sub(hinge).scale(1.0 / radius_m);
    let left = wall_direction(wall).perp();
    let side = if opening.swing_right { left.scale(-1.0) } else { left };
    let open_end = hinge.add(side.scale(radius_m));
    let sweep_deg = if cross(along, side) >= 0.0 { 90.0 } else { -90.0 };
    let start_angle_deg = along.y.atan2(along.x).to_degrees();
    let segments = segments.clamp(1, 256);
    let mut arc = Vec::with_capacity(segments + 1);
    for k in 0..=segments {
        let angle = (start_angle_deg + sweep_deg * (k as f32 / segments as f32)).to_radians();
        arc.push(hinge.add(Vec2::new(angle.cos(), angle.sin()).scale(radius_m)));
    }
    arc[0] = closed_end;
    arc[segments] = open_end;
    Some(DoorSwing { hinge, closed_end, open_end, radius_m, start_angle_deg, sweep_deg, arc })
}

// ---------------------------------------------------------------------------
// Dimensions
// ---------------------------------------------------------------------------

/// Add a dimension measuring `a .. b`, its line drawn `offset_m` to the left of `a -> b`; returns its id.
pub fn add_dimension(doc: &mut FloorplanDoc, a: Vec2, b: Vec2, offset_m: f32) -> Result<String, PlanError> {
    check_point(a, "a")?;
    check_point(b, "b")?;
    check_dimension_offset(offset_m)?;
    if a.distance(b) < MIN_LENGTH_M {
        return Err(PlanError::TooShort);
    }
    let id = next_id(doc, "dim");
    doc.dimensions.push(FloorplanDimension { id: id.clone(), a: a.to_point(), b: b.to_point(), offset_m });
    Ok(id)
}

fn check_dimension_offset(offset_m: f32) -> Result<(), PlanError> {
    if !offset_m.is_finite() {
        return Err(PlanError::NotFinite("offset_m"));
    }
    if offset_m.abs() > MAX_COORD_M {
        return Err(PlanError::OutOfRange("offset_m"));
    }
    Ok(())
}

/// Move a dimension by `delta`.
pub fn move_dimension(doc: &mut FloorplanDoc, id: &str, delta: Vec2) -> Result<(), PlanError> {
    check_delta(delta)?;
    let index = dimension_index(doc, id)?;
    let a = check_point(v(doc.dimensions[index].a).add(delta), "delta")?;
    let b = check_point(v(doc.dimensions[index].b).add(delta), "delta")?;
    // Far from the origin the two points can round onto each other.
    if !(a.distance(b) >= MIN_LENGTH_M) {
        return Err(PlanError::TooShort);
    }
    doc.dimensions[index].a = a.to_point();
    doc.dimensions[index].b = b.to_point();
    Ok(())
}

/// Measure between two other points with the same dimension.
pub fn set_dimension_points(doc: &mut FloorplanDoc, id: &str, a: Vec2, b: Vec2) -> Result<(), PlanError> {
    check_point(a, "a")?;
    check_point(b, "b")?;
    if a.distance(b) < MIN_LENGTH_M {
        return Err(PlanError::TooShort);
    }
    let index = dimension_index(doc, id)?;
    doc.dimensions[index].a = a.to_point();
    doc.dimensions[index].b = b.to_point();
    Ok(())
}

/// Set how far a dimension's line is drawn from the points it measures.
pub fn set_dimension_offset(doc: &mut FloorplanDoc, id: &str, offset_m: f32) -> Result<(), PlanError> {
    check_dimension_offset(offset_m)?;
    let index = dimension_index(doc, id)?;
    doc.dimensions[index].offset_m = offset_m;
    Ok(())
}

/// Delete a dimension and return it.
pub fn delete_dimension(doc: &mut FloorplanDoc, id: &str) -> Result<FloorplanDimension, PlanError> {
    let index = dimension_index(doc, id)?;
    Ok(doc.dimensions.remove(index))
}

/// Text placed in the plan: where its centre goes, how it is turned, what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanLabel {
    /// Centre of the text.
    pub position: Vec2,
    /// Baseline angle in degrees, in `(-90, 90]` so the text is never upside down.
    pub angle_deg: f32,
    /// What the label says, such as `3.50 m`.
    pub text: String,
}

/// What to draw for a dimension.
#[derive(Clone, Debug, PartialEq)]
pub struct DimensionGeometry {
    /// The dimension line, parallel to `a -> b` at the dimension's offset.
    pub line: Segment2,
    /// From `a` to the dimension line.
    pub extension_a: Segment2,
    /// From `b` to the dimension line.
    pub extension_b: Segment2,
    /// The measured length, centred just above the dimension line.
    pub label: PlanLabel,
}

/// The lines and the label of a dimension.
pub fn dimension_geometry(dimension: &FloorplanDimension) -> DimensionGeometry {
    let a = v(dimension.a);
    let b = v(dimension.b);
    let dir = unit_or_x(b.sub(a));
    let offset = if dimension.offset_m.is_finite() { dimension.offset_m } else { 0.0 };
    let shift = dir.perp().scale(offset);
    let line = Segment2::new(a.add(shift), b.add(shift));
    let angle_deg = readable_angle_deg(dir);
    let length = a.distance(b);
    DimensionGeometry {
        line,
        extension_a: Segment2::new(a, line.a),
        extension_b: Segment2::new(b, line.b),
        label: PlanLabel { position: line.midpoint().add(text_up(angle_deg).scale(WALL_LABEL_GAP_M)), angle_deg, text: format_length(length) },
    }
}

// ---------------------------------------------------------------------------
// Roads
// ---------------------------------------------------------------------------

fn clean_polyline(points: &[Vec2]) -> Result<Vec<Vec2>, PlanError> {
    let mut pts: Vec<Vec2> = Vec::with_capacity(points.len());
    for p in points {
        check_point(*p, "points")?;
        if pts.last().is_none_or(|last| last.distance(*p) >= MIN_LENGTH_M) {
            pts.push(*p);
        }
    }
    if pts.len() < 2 {
        return Err(PlanError::TooFewPoints);
    }
    Ok(pts)
}

/// Add a road along `points` (points repeating the one before are skipped) and return its id.
pub fn add_road(doc: &mut FloorplanDoc, points: &[Vec2], width_m: f32) -> Result<String, PlanError> {
    let pts = clean_polyline(points)?;
    let width_m = check_positive(width_m, "width_m")?;
    let id = next_id(doc, "road");
    doc.roads.push(FloorplanRoad { id: id.clone(), points: pts.into_iter().map(Vec2::to_point).collect(), width_m });
    Ok(id)
}

/// Move a whole road by `delta`.
pub fn move_road(doc: &mut FloorplanDoc, id: &str, delta: Vec2) -> Result<(), PlanError> {
    check_delta(delta)?;
    let index = road_index(doc, id)?;
    let mut moved = Vec::with_capacity(doc.roads[index].points.len());
    for p in &doc.roads[index].points {
        moved.push(check_point(v(*p).add(delta), "delta")?.to_point());
    }
    doc.roads[index].points = moved;
    Ok(())
}

/// Move one point of a road to `to`; refused when it would land on a neighbouring point.
pub fn move_road_point(doc: &mut FloorplanDoc, id: &str, point_index: usize, to: Vec2) -> Result<(), PlanError> {
    check_point(to, "to")?;
    let index = road_index(doc, id)?;
    let points = &doc.roads[index].points;
    if point_index >= points.len() {
        return Err(PlanError::IndexOutOfRange(point_index));
    }
    let before = point_index.checked_sub(1).map(|i| v(points[i]));
    let after = points.get(point_index + 1).map(|p| v(*p));
    if before.is_some_and(|p| p.distance(to) < MIN_LENGTH_M) || after.is_some_and(|p| p.distance(to) < MIN_LENGTH_M) {
        return Err(PlanError::TooShort);
    }
    doc.roads[index].points[point_index] = to.to_point();
    Ok(())
}

/// Set a road's width.
pub fn set_road_width(doc: &mut FloorplanDoc, id: &str, width_m: f32) -> Result<(), PlanError> {
    let width_m = check_positive(width_m, "width_m")?;
    let index = road_index(doc, id)?;
    doc.roads[index].width_m = width_m;
    Ok(())
}

/// Delete a road and return it.
pub fn delete_road(doc: &mut FloorplanDoc, id: &str) -> Result<FloorplanRoad, PlanError> {
    let index = road_index(doc, id)?;
    Ok(doc.roads.remove(index))
}

/// The straight pieces of a road's centre-line.
pub fn road_segments(road: &FloorplanRoad) -> Vec<Segment2> {
    road.points.windows(2).map(|w| Segment2::new(v(w[0]), v(w[1]))).collect()
}

/// Length of a road's centre-line in metres.
pub fn road_length(road: &FloorplanRoad) -> f32 {
    road_segments(road).iter().map(|s| s.length()).filter(|l| l.is_finite()).sum()
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// One entry of the fixture catalogue: a standard piece of furniture or equipment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FixtureSpec {
    /// Key stored in [`FloorplanFixture::kind`].
    pub kind: &'static str,
    /// Default label, in English; the editor may show its own text for the kind.
    pub label: &'static str,
    /// Size along the block's local X, in metres.
    pub width_m: f32,
    /// Size along the block's local Y, in metres.
    pub depth_m: f32,
    /// Height used by the 3D blockout, in metres.
    pub height_m: f32,
}

const fn spec(kind: &'static str, label: &'static str, width_m: f32, depth_m: f32, height_m: f32) -> FixtureSpec {
    FixtureSpec { kind, label, width_m, depth_m, height_m }
}

/// Standard furniture and fixtures with their usual sizes.
pub const FIXTURE_CATALOGUE: [FixtureSpec; 24] = [
    spec("bed_single", "Single bed", 0.9, 1.9, 0.5),
    spec("bed_double", "Double bed", 1.4, 1.9, 0.5),
    spec("bed_queen", "Queen bed", 1.6, 2.0, 0.5),
    spec("bed_king", "King bed", 1.93, 2.03, 0.5),
    spec("wardrobe", "Wardrobe", 1.8, 0.6, 2.2),
    spec("nightstand", "Nightstand", 0.45, 0.4, 0.55),
    spec("sofa_2", "Two-seat sofa", 1.6, 0.9, 0.85),
    spec("sofa_3", "Three-seat sofa", 2.1, 0.9, 0.85),
    spec("armchair", "Armchair", 0.85, 0.85, 0.85),
    spec("tv_stand", "TV stand", 1.6, 0.45, 0.5),
    spec("dining_table_4", "Dining table for four", 1.2, 0.8, 0.75),
    spec("dining_table_6", "Dining table for six", 1.6, 0.9, 0.75),
    spec("chair", "Chair", 0.45, 0.45, 0.9),
    spec("desk", "Desk", 1.2, 0.6, 0.75),
    spec("kitchen_counter", "Kitchen counter", 1.8, 0.6, 0.9),
    spec("kitchen_sink", "Kitchen sink", 1.2, 0.55, 0.9),
    spec("stove", "Stove", 0.6, 0.6, 0.9),
    spec("fridge", "Refrigerator", 0.7, 0.7, 1.8),
    spec("washing_machine", "Washing machine", 0.6, 0.6, 0.85),
    spec("toilet", "Toilet", 0.4, 0.65, 0.75),
    spec("washbasin", "Washbasin", 0.6, 0.45, 0.85),
    spec("shower", "Shower", 0.9, 0.9, 2.0),
    spec("bathtub", "Bathtub", 1.7, 0.75, 0.55),
    spec("car", "Car", 1.8, 4.5, 1.5),
];

/// The catalogue entry for a kind.
pub fn fixture_spec(kind: &str) -> Option<&'static FixtureSpec> {
    FIXTURE_CATALOGUE.iter().find(|s| s.kind == kind)
}

fn check_rotation(rotation_deg: f32) -> Result<f32, PlanError> {
    if !rotation_deg.is_finite() {
        return Err(PlanError::NotFinite("rotation_deg"));
    }
    let turned = rotation_deg.rem_euclid(360.0);
    // A tiny negative angle rounds up to a whole turn, and `-0.0` stays negative: both are zero.
    Ok(if turned >= 360.0 || turned == 0.0 { 0.0 } else { turned })
}

/// Add a catalogue fixture centred on `origin`, with the catalogue's size and label; returns its id.
pub fn add_fixture(doc: &mut FloorplanDoc, kind: &str, origin: Vec2, rotation_deg: f32) -> Result<String, PlanError> {
    let spec = fixture_spec(kind).ok_or_else(|| not_found(kind))?;
    add_custom_fixture(doc, spec.kind, spec.label, origin, spec.width_m, spec.depth_m, rotation_deg)
}

/// Add a block of any kind and size centred on `origin`; returns its id. The rotation is stored within `0 .. 360`.
pub fn add_custom_fixture(doc: &mut FloorplanDoc, kind: &str, label: &str, origin: Vec2, width_m: f32, depth_m: f32, rotation_deg: f32) -> Result<String, PlanError> {
    check_point(origin, "origin")?;
    let width_m = check_side(width_m, "width_m")?;
    let depth_m = check_side(depth_m, "depth_m")?;
    let rotation_deg = check_rotation(rotation_deg)?;
    let id = next_id(doc, "fixture");
    doc.fixtures.push(FloorplanFixture { id: id.clone(), kind: kind.to_owned(), label: label.to_owned(), origin: origin.to_point(), width_m, depth_m, rotation_deg });
    Ok(id)
}

/// Move a fixture by `delta`.
pub fn move_fixture(doc: &mut FloorplanDoc, id: &str, delta: Vec2) -> Result<(), PlanError> {
    check_delta(delta)?;
    let index = fixture_index(doc, id)?;
    let origin = check_point(v(doc.fixtures[index].origin).add(delta), "delta")?;
    doc.fixtures[index].origin = origin.to_point();
    Ok(())
}

/// Turn a fixture to `rotation_deg` (stored within `0 .. 360`) around its centre.
pub fn rotate_fixture(doc: &mut FloorplanDoc, id: &str, rotation_deg: f32) -> Result<(), PlanError> {
    let rotation_deg = check_rotation(rotation_deg)?;
    let index = fixture_index(doc, id)?;
    doc.fixtures[index].rotation_deg = rotation_deg;
    Ok(())
}

/// Give a fixture a new width and depth, keeping its centre.
pub fn resize_fixture(doc: &mut FloorplanDoc, id: &str, width_m: f32, depth_m: f32) -> Result<(), PlanError> {
    let width_m = check_side(width_m, "width_m")?;
    let depth_m = check_side(depth_m, "depth_m")?;
    let index = fixture_index(doc, id)?;
    doc.fixtures[index].width_m = width_m;
    doc.fixtures[index].depth_m = depth_m;
    Ok(())
}

/// Change a fixture's label.
pub fn rename_fixture(doc: &mut FloorplanDoc, id: &str, label: &str) -> Result<(), PlanError> {
    let index = fixture_index(doc, id)?;
    doc.fixtures[index].label = label.to_owned();
    Ok(())
}

/// Delete a fixture and return it.
pub fn delete_fixture(doc: &mut FloorplanDoc, id: &str) -> Result<FloorplanFixture, PlanError> {
    let index = fixture_index(doc, id)?;
    Ok(doc.fixtures.remove(index))
}

/// The fixture's four corners, counter-clockwise, starting at its local `(-width/2, -depth/2)`.
pub fn fixture_outline(fixture: &FloorplanFixture) -> [Vec2; 4] {
    let origin = v(fixture.origin);
    let hw = fixture.width_m.max(0.0) * 0.5;
    let hd = fixture.depth_m.max(0.0) * 0.5;
    [Vec2::new(-hw, -hd), Vec2::new(hw, -hd), Vec2::new(hw, hd), Vec2::new(-hw, hd)].map(|c| origin.add(rotate(c, fixture.rotation_deg)))
}

// ---------------------------------------------------------------------------
// Hit testing and selection
// ---------------------------------------------------------------------------

/// One item of the document, as found under the cursor or held in a selection.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanHit {
    /// One end of a wall, to drag with [`move_wall_endpoint`].
    WallEndpoint { wall_id: String, end: WallEnd },
    /// The opening with this id.
    Opening(String),
    /// The fixture with this id.
    Fixture(String),
    /// The dimension with this id.
    Dimension(String),
    /// The wall with this id.
    Wall(String),
    /// The road with this id.
    Road(String),
    /// The room rectangle with this id.
    Room(String),
}

impl PlanHit {
    /// Id of the item; for a wall endpoint, the wall's.
    pub fn id(&self) -> &str {
        match self {
            Self::WallEndpoint { wall_id, .. } => wall_id,
            Self::Opening(id) | Self::Fixture(id) | Self::Dimension(id) | Self::Wall(id) | Self::Road(id) | Self::Room(id) => id,
        }
    }

    /// Name of the layer the item is on.
    pub fn layer(&self) -> &'static str {
        match self {
            Self::WallEndpoint { .. } | Self::Wall(_) => PLAN_LAYER_WALLS,
            Self::Opening(_) => PLAN_LAYER_OPENINGS,
            Self::Fixture(_) => PLAN_LAYER_FIXTURES,
            Self::Dimension(_) => PLAN_LAYER_DIMENSIONS,
            Self::Road(_) => PLAN_LAYER_ROADS,
            Self::Room(_) => PLAN_LAYER_ROOMS,
        }
    }
}

fn fixture_local(fixture: &FloorplanFixture, p: Vec2) -> Vec2 {
    rotate(p.sub(v(fixture.origin)), -fixture.rotation_deg)
}

/// The item under `p`, or `None`.
///
/// `tolerance_world` is the pick radius in metres (the view converts its pixels). Items on a layer
/// named in `hidden_layers` are skipped. When several items are under the cursor the first of
/// these wins:
///
/// 1. a wall endpoint within the tolerance (the nearest; of joined ends, the first wall's);
/// 2. an opening, anywhere on its footprint across the wall (the nearest);
/// 3. a fixture, anywhere on its rectangle (the smallest; of equals, the last one);
/// 4. a dimension, on its dimension line (the nearest);
/// 5. a wall, anywhere on its thickness (the nearest centre-line);
/// 6. a road, anywhere on its width (the nearest centre-line);
/// 7. a room rectangle (the smallest; of equals, the last one).
///
/// The resize handles of a selected room belong to the view, which asks them first.
pub fn hit_test(doc: &FloorplanDoc, p: Vec2, tolerance_world: f32, hidden_layers: &BTreeSet<String>) -> Option<PlanHit> {
    if !is_finite2(p) {
        return None;
    }
    let tol = if tolerance_world.is_finite() { tolerance_world.max(0.0) } else { 0.0 };
    let shown = |layer: &str| !hidden_layers.contains(layer);

    if shown(PLAN_LAYER_WALLS) {
        let mut best: Option<(f32, usize, WallEnd)> = None;
        for (i, wall) in doc.walls.iter().enumerate() {
            for end in [WallEnd::A, WallEnd::B] {
                let d = wall_end(wall, end).distance(p);
                if d <= tol && best.is_none_or(|(bd, _, _)| d < bd) {
                    best = Some((d, i, end));
                }
            }
        }
        if let Some((_, i, end)) = best {
            return Some(PlanHit::WallEndpoint { wall_id: doc.walls[i].id.clone(), end });
        }
    }

    if shown(PLAN_LAYER_OPENINGS) {
        let mut best: Option<(f32, usize)> = None;
        for (i, opening) in doc.openings.iter().enumerate() {
            let Some(wall) = find_wall(doc, &opening.wall_id) else { continue };
            let (start, end) = opening_span(wall, opening);
            let d = dist_to_segment(start, end, p);
            let rel = p.sub(start);
            let dir = wall_direction(wall);
            let along = rel.dot(dir);
            let across = cross(dir, rel).abs();
            let inside = along >= -tol && along <= start.distance(end) + tol && across <= wall_thickness(wall) * 0.5 + tol;
            if inside && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        if let Some((_, i)) = best {
            return Some(PlanHit::Opening(doc.openings[i].id.clone()));
        }
    }

    if shown(PLAN_LAYER_FIXTURES) {
        let mut best: Option<(f32, usize)> = None;
        for (i, fixture) in doc.fixtures.iter().enumerate() {
            let local = fixture_local(fixture, p);
            let inside = local.x.abs() <= fixture.width_m * 0.5 + tol && local.y.abs() <= fixture.depth_m * 0.5 + tol;
            let area = fixture.width_m * fixture.depth_m;
            if inside && best.is_none_or(|(ba, _)| area <= ba) {
                best = Some((area, i));
            }
        }
        if let Some((_, i)) = best {
            return Some(PlanHit::Fixture(doc.fixtures[i].id.clone()));
        }
    }

    if shown(PLAN_LAYER_DIMENSIONS) {
        let mut best: Option<(f32, usize)> = None;
        for (i, dimension) in doc.dimensions.iter().enumerate() {
            let line = dimension_geometry(dimension).line;
            let d = dist_to_segment(line.a, line.b, p);
            if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        if let Some((_, i)) = best {
            return Some(PlanHit::Dimension(doc.dimensions[i].id.clone()));
        }
    }

    if shown(PLAN_LAYER_WALLS) {
        let mut best: Option<(f32, usize)> = None;
        for (i, wall) in doc.walls.iter().enumerate() {
            let d = dist_to_segment(v(wall.a), v(wall.b), p);
            if d <= wall_thickness(wall) * 0.5 + tol && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        if let Some((_, i)) = best {
            return Some(PlanHit::Wall(doc.walls[i].id.clone()));
        }
    }

    if shown(PLAN_LAYER_ROADS) {
        let mut best: Option<(f32, usize)> = None;
        for (i, road) in doc.roads.iter().enumerate() {
            let reach = road.width_m.max(0.0) * 0.5 + tol;
            for segment in road_segments(road) {
                let d = dist_to_segment(segment.a, segment.b, p);
                if d <= reach && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, i));
                }
            }
        }
        if let Some((_, i)) = best {
            return Some(PlanHit::Road(doc.roads[i].id.clone()));
        }
    }

    if shown(PLAN_LAYER_ROOMS) {
        let mut best: Option<(f32, usize)> = None;
        for (i, room) in doc.rooms.iter().enumerate() {
            let rect = room_rect(room);
            let inside = p.x >= rect.min.x - tol && p.x <= rect.max.x + tol && p.y >= rect.min.y - tol && p.y <= rect.max.y + tol;
            let area = rect.area();
            if inside && best.is_none_or(|(ba, _)| area <= ba) {
                best = Some((area, i));
            }
        }
        if let Some((_, i)) = best {
            return Some(PlanHit::Room(doc.rooms[i].id.clone()));
        }
    }
    None
}

/// Every item that lies wholly inside `rect` (a marquee selection), skipping hidden layers.
///
/// The order is walls, openings, fixtures, dimensions, roads, rooms, each in document order. Wall
/// endpoints are never reported on their own.
pub fn items_in_rect(doc: &FloorplanDoc, rect: Rect2, hidden_layers: &BTreeSet<String>) -> Vec<PlanHit> {
    let rect = Rect2::from_points(rect.min, rect.max);
    let shown = |layer: &str| !hidden_layers.contains(layer);
    let inside = |points: &[Vec2]| !points.is_empty() && points.iter().all(|p| rect.contains(*p));
    let mut hits = Vec::new();
    if shown(PLAN_LAYER_WALLS) {
        hits.extend(doc.walls.iter().filter(|w| inside(&[v(w.a), v(w.b)])).map(|w| PlanHit::Wall(w.id.clone())));
    }
    if shown(PLAN_LAYER_OPENINGS) {
        for opening in &doc.openings {
            if let Some(wall) = find_wall(doc, &opening.wall_id) {
                let (start, end) = opening_span(wall, opening);
                if inside(&[start, end]) {
                    hits.push(PlanHit::Opening(opening.id.clone()));
                }
            }
        }
    }
    if shown(PLAN_LAYER_FIXTURES) {
        hits.extend(doc.fixtures.iter().filter(|f| inside(&fixture_outline(f))).map(|f| PlanHit::Fixture(f.id.clone())));
    }
    if shown(PLAN_LAYER_DIMENSIONS) {
        hits.extend(doc.dimensions.iter().filter(|d| inside(&[v(d.a), v(d.b)])).map(|d| PlanHit::Dimension(d.id.clone())));
    }
    if shown(PLAN_LAYER_ROADS) {
        for road in &doc.roads {
            let points: Vec<Vec2> = road.points.iter().map(|p| v(*p)).collect();
            if inside(&points) {
                hits.push(PlanHit::Road(road.id.clone()));
            }
        }
    }
    if shown(PLAN_LAYER_ROOMS) {
        for room in &doc.rooms {
            let r = room_rect(room);
            if inside(&[r.min, r.max]) {
                hits.push(PlanHit::Room(room.id.clone()));
            }
        }
    }
    hits
}

/// Move whatever `hit` names by `delta`.
///
/// A wall or a wall endpoint takes the walls joined to it along; an opening slides along its wall
/// by the part of `delta` that runs along the wall; everything else is translated.
pub fn move_item(doc: &mut FloorplanDoc, hit: &PlanHit, delta: Vec2) -> Result<(), PlanError> {
    check_delta(delta)?;
    match hit {
        PlanHit::WallEndpoint { wall_id, end } => {
            let wall = find_wall(doc, wall_id).ok_or_else(|| not_found(wall_id))?;
            let to = wall_end(wall, *end).add(delta);
            move_wall_endpoint(doc, wall_id, *end, to, true).map(|_| ())
        }
        PlanHit::Wall(id) => move_wall(doc, id, delta, true).map(|_| ()),
        PlanHit::Opening(id) => {
            let opening = find_opening(doc, id).ok_or_else(|| not_found(id))?;
            let wall = find_wall(doc, &opening.wall_id).ok_or_else(|| not_found(&opening.wall_id))?;
            let offset = opening.offset_m + delta.dot(wall_direction(wall));
            move_opening(doc, id, offset).map(|_| ())
        }
        PlanHit::Fixture(id) => move_fixture(doc, id, delta),
        PlanHit::Dimension(id) => move_dimension(doc, id, delta),
        PlanHit::Road(id) => move_road(doc, id, delta),
        PlanHit::Room(id) => move_room(doc, id, delta),
    }
}

/// Delete whatever `hit` names; a wall endpoint deletes its wall, and a wall takes its openings with it.
pub fn delete_item(doc: &mut FloorplanDoc, hit: &PlanHit) -> Result<(), PlanError> {
    match hit {
        PlanHit::WallEndpoint { wall_id, .. } => delete_wall(doc, wall_id).map(|_| ()),
        PlanHit::Wall(id) => delete_wall(doc, id).map(|_| ()),
        PlanHit::Opening(id) => delete_opening(doc, id).map(|_| ()),
        PlanHit::Fixture(id) => delete_fixture(doc, id).map(|_| ()),
        PlanHit::Dimension(id) => delete_dimension(doc, id).map(|_| ()),
        PlanHit::Road(id) => delete_road(doc, id).map(|_| ()),
        PlanHit::Room(id) => delete_room(doc, id).map(|_| ()),
    }
}

// ---------------------------------------------------------------------------
// Snapping, bounds, labels and totals
// ---------------------------------------------------------------------------

/// Points worth snapping to: wall ends and midpoints, room corners, opening edges, road points, fixture corners and dimension points.
///
/// Points closer than a millimetre are reported once. While an item is dragged, build the list
/// from a copy of the document without that item, or the item snaps to where it already is.
pub fn snap_points(doc: &FloorplanDoc) -> Vec<Vec2> {
    let mut seen: HashSet<(i64, i64)> = HashSet::new();
    let mut points = Vec::new();
    let mut push = |p: Vec2| {
        if in_range(p) && seen.insert(((p.x as f64 * 1000.0).round() as i64, (p.y as f64 * 1000.0).round() as i64)) {
            points.push(p);
        }
    };
    for wall in &doc.walls {
        push(v(wall.a));
        push(v(wall.b));
        push(wall_segment(wall).midpoint());
    }
    for room in &doc.rooms {
        let r = room_rect(room);
        push(r.min);
        push(Vec2::new(r.max.x, r.min.y));
        push(r.max);
        push(Vec2::new(r.min.x, r.max.y));
    }
    for opening in &doc.openings {
        if let Some(wall) = find_wall(doc, &opening.wall_id) {
            let (start, end) = opening_span(wall, opening);
            push(start);
            push(end);
        }
    }
    for road in &doc.roads {
        for p in &road.points {
            push(v(*p));
        }
    }
    for fixture in &doc.fixtures {
        for corner in fixture_outline(fixture) {
            push(corner);
        }
    }
    for dimension in &doc.dimensions {
        push(v(dimension.a));
        push(v(dimension.b));
    }
    points
}

/// Lines worth snapping onto: wall centre-lines, room sides, road centre-lines and fixture sides.
pub fn snap_segments(doc: &FloorplanDoc) -> Vec<Segment2> {
    let mut segments = Vec::new();
    let mut push = |a: Vec2, b: Vec2| {
        if in_range(a) && in_range(b) && a.distance(b) > 1.0e-6 {
            segments.push(Segment2::new(a, b));
        }
    };
    for wall in &doc.walls {
        push(v(wall.a), v(wall.b));
    }
    for room in &doc.rooms {
        let r = room_rect(room);
        let corners = [r.min, Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)];
        for i in 0..4 {
            push(corners[i], corners[(i + 1) % 4]);
        }
    }
    for road in &doc.roads {
        for segment in road_segments(road) {
            push(segment.a, segment.b);
        }
    }
    for fixture in &doc.fixtures {
        let corners = fixture_outline(fixture);
        for i in 0..4 {
            push(corners[i], corners[(i + 1) % 4]);
        }
    }
    segments
}

/// The rectangle that holds everything drawn, for zoom-to-fit; `None` for an empty document.
pub fn bounds(doc: &FloorplanDoc) -> Option<Rect2> {
    let mut rect: Option<Rect2> = None;
    let mut push = |p: Vec2| {
        if in_range(p) {
            let point = Rect2 { min: p, max: p };
            rect = Some(rect.map_or(point, |r| r.union(point)));
        }
    };
    for wall in &doc.walls {
        for corner in wall_outline(wall) {
            push(corner);
        }
    }
    for room in &doc.rooms {
        let r = room_rect(room);
        push(r.min);
        push(r.max);
    }
    for opening in &doc.openings {
        if let Some(wall) = find_wall(doc, &opening.wall_id)
            && let Some(swing) = door_swing(wall, opening, 1)
        {
            push(swing.open_end);
        }
    }
    for road in &doc.roads {
        let half = if road.width_m.is_finite() { road.width_m.max(0.0) * 0.5 } else { 0.0 };
        for p in &road.points {
            let p = v(*p);
            push(Vec2::new(p.x - half, p.y - half));
            push(Vec2::new(p.x + half, p.y + half));
        }
    }
    for fixture in &doc.fixtures {
        for corner in fixture_outline(fixture) {
            push(corner);
        }
    }
    for dimension in &doc.dimensions {
        let geometry = dimension_geometry(dimension);
        push(v(dimension.a));
        push(v(dimension.b));
        push(geometry.line.a);
        push(geometry.line.b);
    }
    rect
}

/// A length as the plan shows it: two decimals and the unit, such as `3.50 m`.
pub fn format_length(metres: f32) -> String {
    if metres.is_finite() { format!("{:.2} m", metres.abs()) } else { "? m".to_owned() }
}

/// An area as the plan shows it: two decimals and the unit, such as `12.00 m²`.
pub fn format_area(square_metres: f32) -> String {
    if square_metres.is_finite() { format!("{:.2} m²", square_metres.abs()) } else { "? m²".to_owned() }
}

/// The automatic length label of a wall: its length, centred beside the wall and turned along it.
///
/// The label sits [`WALL_LABEL_GAP_M`] off the face that is above the text: over a horizontal
/// wall, to the left of a vertical one.
pub fn wall_label(wall: &FloorplanWall) -> PlanLabel {
    let angle_deg = readable_angle_deg(wall_direction(wall));
    let up = text_up(angle_deg);
    let position = wall_segment(wall).midpoint().add(up.scale(wall_thickness(wall) * 0.5 + WALL_LABEL_GAP_M));
    PlanLabel { position, angle_deg, text: format_length(wall_length(wall)) }
}

/// The label of a room rectangle, at its centre: its name and its area, such as `Kitchen 12.00 m²`.
pub fn room_label(room: &FloorplanRoom) -> PlanLabel {
    let r = room_rect(room);
    let area = format_area(room.area_m2());
    let text = if room.label.trim().is_empty() { area } else { format!("{} {area}", room.label.trim()) };
    PlanLabel { position: Vec2::new((r.min.x + r.max.x) * 0.5, (r.min.y + r.max.y) * 0.5), angle_deg: 0.0, text }
}

/// Area and perimeter of one room rectangle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomMetrics {
    /// Id of the room.
    pub id: String,
    /// Name of the room.
    pub label: String,
    /// Floor area in square metres.
    pub area_m2: f32,
    /// Length of the rectangle's outline in metres.
    pub perimeter_m: f32,
}

/// The numbers the status bar and the room list show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanMetrics {
    /// One entry per room rectangle, in document order.
    pub rooms: Vec<RoomMetrics>,
    /// Sum of the room areas.
    pub total_area_m2: f32,
    /// Sum of the room perimeters.
    pub total_perimeter_m: f32,
    /// Sum of the wall lengths.
    pub wall_length_m: f32,
    /// Sum of the road lengths.
    pub road_length_m: f32,
    /// Number of doors.
    pub door_count: usize,
    /// Number of windows.
    pub window_count: usize,
}

/// Per-room and total area and perimeter, plus the wall, road and opening totals.
pub fn metrics(doc: &FloorplanDoc) -> PlanMetrics {
    let rooms: Vec<RoomMetrics> = doc
        .rooms
        .iter()
        .map(|r| RoomMetrics { id: r.id.clone(), label: r.label.clone(), area_m2: r.area_m2(), perimeter_m: r.perimeter_m() })
        .collect();
    PlanMetrics {
        total_area_m2: rooms.iter().map(|r| r.area_m2).sum(),
        total_perimeter_m: rooms.iter().map(|r| r.perimeter_m).sum(),
        wall_length_m: doc.walls.iter().map(wall_length).sum(),
        road_length_m: doc.roads.iter().map(road_length).sum(),
        door_count: doc.openings.iter().filter(|o| o.kind == OpeningKind::Door).count(),
        window_count: doc.openings.iter().filter(|o| o.kind == OpeningKind::Window).count(),
        rooms,
    }
}

// ---------------------------------------------------------------------------
// Room detection
// ---------------------------------------------------------------------------

/// A closed region enclosed by wall centre-lines, found by [`detect_rooms`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DetectedRoom {
    /// Outer boundary, counter-clockwise, without the points that lie on a straight side.
    pub polygon: Polygon2,
    /// Area inside the boundary minus the islands, in square metres.
    pub area_m2: f32,
    /// Length of the boundary plus the outlines of the islands, in metres.
    pub perimeter_m: f32,
    /// Centre of area (it can fall outside a strongly concave room).
    pub centroid: Vec2,
    /// Outlines of the wall loops that stand free inside the room, clockwise.
    #[serde(default)]
    pub holes: Vec<Polygon2>,
}

impl DetectedRoom {
    /// Whether `p` is inside the room and not inside one of its islands.
    pub fn contains(&self, p: Vec2) -> bool {
        self.polygon.contains_point(p) && !self.holes.iter().any(|h| h.contains_point(p))
    }
}

type P = (f64, f64);

fn dist64(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn dist_to_segment64(a: P, b: P, p: P) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1);
    let l2 = d.0 * d.0 + d.1 * d.1;
    if !(l2 > 0.0) {
        return dist64(a, p);
    }
    let t = (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0);
    dist64((a.0 + d.0 * t, a.1 + d.1 * t), p)
}

/// Where two segments cross, when they are not parallel and the point is on both (within `eps`).
fn crossing64(a1: P, b1: P, a2: P, b2: P, eps: f64) -> Option<P> {
    let d1 = (b1.0 - a1.0, b1.1 - a1.1);
    let d2 = (b2.0 - a2.0, b2.1 - a2.1);
    let l1 = d1.0.hypot(d1.1);
    let l2 = d2.0.hypot(d2.1);
    if !(l1 > 0.0 && l2 > 0.0) {
        return None;
    }
    let denom = d1.0 * d2.1 - d1.1 * d2.0;
    if denom.abs() <= 1.0e-12 * l1 * l2 {
        return None;
    }
    let w = (a2.0 - a1.0, a2.1 - a1.1);
    let t = (w.0 * d2.1 - w.1 * d2.0) / denom;
    let u = (w.0 * d1.1 - w.1 * d1.0) / denom;
    let (slack_t, slack_u) = (eps / l1, eps / l2);
    if t < -slack_t || t > 1.0 + slack_t || u < -slack_u || u > 1.0 + slack_u {
        return None;
    }
    Some((a1.0 + d1.0 * t, a1.1 + d1.1 * t))
}

/// Points merged within `eps`, found through a grid of `eps`-sized cells.
struct VertexSet {
    eps: f64,
    points: Vec<P>,
    grid: HashMap<(i64, i64), Vec<usize>>,
}

impl VertexSet {
    fn new(eps: f64) -> Self {
        Self { eps, points: Vec::new(), grid: HashMap::new() }
    }

    fn insert(&mut self, p: P) -> usize {
        let cx = (p.0 / self.eps).floor() as i64;
        let cy = (p.1 / self.eps).floor() as i64;
        let mut best: Option<(f64, usize)> = None;
        for dx in -1_i64..=1 {
            for dy in -1_i64..=1 {
                let Some(cell) = self.grid.get(&(cx.saturating_add(dx), cy.saturating_add(dy))) else { continue };
                for &i in cell {
                    let d = dist64(self.points[i], p);
                    if d <= self.eps && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, i));
                    }
                }
            }
        }
        if let Some((_, i)) = best {
            return i;
        }
        let i = self.points.len();
        self.points.push(p);
        self.grid.entry((cx, cy)).or_default().push(i);
        i
    }
}

/// Signed area (positive when counter-clockwise), perimeter and centre of area of a vertex loop.
fn loop_metrics(points: &[P]) -> (f64, f64, P) {
    let Some(&origin) = points.first() else { return (0.0, 0.0, (0.0, 0.0)) };
    let n = points.len();
    let (mut twice_area, mut mx, mut my, mut perimeter) = (0.0, 0.0, 0.0, 0.0);
    for k in 0..n {
        let p = (points[k].0 - origin.0, points[k].1 - origin.1);
        let q = (points[(k + 1) % n].0 - origin.0, points[(k + 1) % n].1 - origin.1);
        let c = p.0 * q.1 - q.0 * p.1;
        twice_area += c;
        mx += (p.0 + q.0) * c;
        my += (p.1 + q.1) * c;
        perimeter += dist64(p, q);
    }
    let centroid = if twice_area.abs() > 1.0e-12 { (origin.0 + mx / (3.0 * twice_area), origin.1 + my / (3.0 * twice_area)) } else { origin };
    (twice_area * 0.5, perimeter, centroid)
}

fn point_in_loop(points: &[P], p: P) -> bool {
    let n = points.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (points[i], points[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Drop the points that lie on the straight line between their neighbours.
fn drop_collinear(points: &[P]) -> Vec<P> {
    let n = points.len();
    if n <= 3 {
        return points.to_vec();
    }
    let mut kept = Vec::with_capacity(n);
    for i in 0..n {
        let a = points[(i + n - 1) % n];
        let b = points[i];
        let c = points[(i + 1) % n];
        let ab = (b.0 - a.0, b.1 - a.1);
        let bc = (c.0 - b.0, c.1 - b.1);
        let straight = ab.0 * bc.0 + ab.1 * bc.1 > 0.0 && dist_to_segment64(a, c, b) <= 1.0e-6;
        if !straight {
            kept.push(b);
        }
    }
    if kept.len() < 3 { points.to_vec() } else { kept }
}

fn to_polygon(points: &[P]) -> Polygon2 {
    Polygon2::new(points.iter().map(|p| Vec2::new(p.0 as f32, p.1 as f32)).collect())
}

struct Face {
    points: Vec<P>,
    component: usize,
    area: f64,
    perimeter: f64,
    centroid: P,
}

/// Find the closed regions enclosed by the walls' centre-lines.
///
/// Walls are cut where they cross and where one ends on another (T-junctions); points closer
/// than [`JOIN_EPSILON_M`] are one point, so nearly closed corners count as closed, and a wall
/// that stops within that distance of another one, short of it or past it, ends on it. Walls that
/// lead nowhere (dangling ends, free-standing walls) are ignored, and the outside is not a room.
/// A loop of walls standing free inside a room is an island: its footprint is left out of the
/// room's area and listed in [`DetectedRoom::holes`], and its own inside is a room of its own.
///
/// Areas are measured on centre-lines, so they include half of each wall's thickness. The rooms
/// are sorted by the X, then the Y, of their centre.
pub fn detect_rooms(doc: &FloorplanDoc) -> Vec<DetectedRoom> {
    let segments: Vec<(P, P)> = doc
        .walls
        .iter()
        .filter_map(|w| {
            let (a, b) = (v(w.a), v(w.b));
            (in_range(a) && in_range(b)).then(|| ((a.x as f64, a.y as f64), (b.x as f64, b.y as f64)))
        })
        .collect();
    detect_faces(&segments, JOIN_EPSILON_M as f64)
}

fn detect_faces(segments: &[(P, P)], eps: f64) -> Vec<DetectedRoom> {
    if segments.len() < 3 {
        return Vec::new();
    }
    // 1. Vertices: the endpoints, then the crossings, merged within `eps`.
    let mut vertices = VertexSet::new(eps);
    let mut on_segment: Vec<Vec<usize>> = segments.iter().map(|&(a, b)| vec![vertices.insert(a), vertices.insert(b)]).collect();
    for i in 0..segments.len() {
        let (a1, b1) = segments[i];
        for j in (i + 1)..segments.len() {
            let (a2, b2) = segments[j];
            if a1.0.min(b1.0) > a2.0.max(b2.0) + eps || a2.0.min(b2.0) > a1.0.max(b1.0) + eps || a1.1.min(b1.1) > a2.1.max(b2.1) + eps || a2.1.min(b2.1) > a1.1.max(b1.1) + eps {
                continue;
            }
            if let Some(p) = crossing64(a1, b1, a2, b2, eps) {
                let id = vertices.insert(p);
                on_segment[i].push(id);
                on_segment[j].push(id);
            }
        }
    }
    let mut points = vertices.points;

    // A vertex within `eps` of the inside of exactly one segment is the end of a wall that stops
    // at (or just short of, or just past) another wall: it is put on that wall, which stays straight.
    for id in 0..points.len() {
        let p = points[id];
        let mut host: Option<usize> = None;
        let mut several = false;
        for (si, &(a, b)) in segments.iter().enumerate() {
            if on_segment[si][0] == id || on_segment[si][1] == id || a == b {
                continue;
            }
            if p.0 < a.0.min(b.0) - eps || p.0 > a.0.max(b.0) + eps || p.1 < a.1.min(b.1) - eps || p.1 > a.1.max(b.1) + eps {
                continue;
            }
            if dist_to_segment64(a, b, p) <= eps {
                if host.is_some() {
                    several = true;
                    break;
                }
                host = Some(si);
            }
        }
        if let Some(si) = host
            && !several
        {
            let (a, b) = segments[si];
            let d = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / (d.0 * d.0 + d.1 * d.1)).clamp(0.0, 1.0);
            points[id] = (a.0 + d.0 * t, a.1 + d.1 * t);
        }
    }

    // 2. Edges: each segment becomes a chain through every vertex that lies on it.
    let mut edge_set: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (si, &(a, b)) in segments.iter().enumerate() {
        let d = (b.0 - a.0, b.1 - a.1);
        let l2 = d.0 * d.0 + d.1 * d.1;
        if !(l2 > 0.0) {
            continue;
        }
        let param = |p: P| ((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2;
        let (min_x, max_x) = (a.0.min(b.0) - eps, a.0.max(b.0) + eps);
        let (min_y, max_y) = (a.1.min(b.1) - eps, a.1.max(b.1) + eps);
        let mut chain: Vec<(f64, usize)> = on_segment[si].iter().map(|&id| (param(points[id]), id)).collect();
        for (id, &p) in points.iter().enumerate() {
            if p.0 < min_x || p.0 > max_x || p.1 < min_y || p.1 > max_y {
                continue;
            }
            if dist_to_segment64(a, b, p) <= eps {
                chain.push((param(p), id));
            }
        }
        chain.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        chain.dedup_by_key(|x| x.1);
        for pair in chain.windows(2) {
            let (s, t) = (pair[0].1, pair[1].1);
            if s != t {
                edge_set.insert((s.min(t), s.max(t)));
            }
        }
    }
    let all_edges: Vec<(usize, usize)> = edge_set.into_iter().collect();

    // 3. Prune: an edge that ends at a vertex with no other edge cannot bound a room.
    let mut alive = vec![true; all_edges.len()];
    let mut degree = vec![0_usize; points.len()];
    let mut incident: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for (e, &(s, t)) in all_edges.iter().enumerate() {
        degree[s] += 1;
        degree[t] += 1;
        incident[s].push(e);
        incident[t].push(e);
    }
    let mut stack: Vec<usize> = (0..points.len()).filter(|&i| degree[i] == 1).collect();
    while let Some(vertex) = stack.pop() {
        if degree[vertex] != 1 {
            continue;
        }
        let Some(&e) = incident[vertex].iter().find(|&&e| alive[e]) else { continue };
        alive[e] = false;
        degree[vertex] = 0;
        let other = if all_edges[e].0 == vertex { all_edges[e].1 } else { all_edges[e].0 };
        degree[other] -= 1;
        if degree[other] == 1 {
            stack.push(other);
        }
    }
    let edges: Vec<(usize, usize)> = all_edges.iter().zip(&alive).filter(|(_, alive)| **alive).map(|(e, _)| *e).collect();
    if edges.len() < 3 {
        return Vec::new();
    }

    // 4. Connected components, to tell an island from the room around it.
    let mut parent: Vec<usize> = (0..points.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for &(s, t) in &edges {
        let (rs, rt) = (root(&mut parent, s), root(&mut parent, t));
        if rs != rt {
            parent[rs] = rt;
        }
    }

    // 5. Half-edges sorted by angle around each vertex. Half-edge 2k runs along edge k, 2k+1 back.
    let half_count = edges.len() * 2;
    let origin = |h: usize| if h % 2 == 0 { edges[h / 2].0 } else { edges[h / 2].1 };
    let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for h in 0..half_count {
        outgoing[origin(h)].push(h);
    }
    let angle = |h: usize| {
        let (from, to) = (points[origin(h)], points[origin(h ^ 1)]);
        (to.1 - from.1).atan2(to.0 - from.0)
    };
    let mut slot = vec![0_usize; half_count];
    for list in outgoing.iter_mut() {
        list.sort_by(|&x, &y| angle(x).total_cmp(&angle(y)).then(x.cmp(&y)));
        for (k, &h) in list.iter().enumerate() {
            slot[h] = k;
        }
    }
    // The face to the left of a half-edge continues with the edge next clockwise from its twin.
    let next = |h: usize| {
        let twin = h ^ 1;
        let around = &outgoing[origin(twin)];
        around[(slot[twin] + around.len() - 1) % around.len()]
    };

    // 6. Walk every face once.
    let mut faces: Vec<Face> = Vec::new();
    let mut seen = vec![false; half_count];
    for start in 0..half_count {
        if seen[start] {
            continue;
        }
        let mut ids = Vec::new();
        let mut h = start;
        loop {
            seen[h] = true;
            ids.push(origin(h));
            h = next(h);
            if h == start || ids.len() > half_count {
                break;
            }
        }
        if ids.len() < 3 {
            continue;
        }
        let loop_points: Vec<P> = ids.iter().map(|&i| points[i]).collect();
        let (area, perimeter, centroid) = loop_metrics(&loop_points);
        faces.push(Face { points: loop_points, component: root(&mut parent, ids[0]), area, perimeter, centroid });
    }

    // 7. Counter-clockwise faces are rooms; the clockwise one of each component is its outside.
    let min_area = 4.0 * eps * eps;
    let mut rooms: Vec<(usize, f64, f64, P, Vec<Polygon2>)> = Vec::new();
    for (i, face) in faces.iter().enumerate() {
        if face.area > min_area {
            rooms.push((i, face.area, face.perimeter, (face.area * face.centroid.0, face.area * face.centroid.1), Vec::new()));
        }
    }
    for outside in faces.iter().filter(|f| f.area < -min_area) {
        // The smallest room of another component that holds this component has it as an island.
        let probe = outside.points[0];
        let mut holder: Option<usize> = None;
        for (k, room) in rooms.iter().enumerate() {
            let face = &faces[room.0];
            if face.component == outside.component || !point_in_loop(&face.points, probe) {
                continue;
            }
            if holder.is_none_or(|h| face.area < faces[rooms[h].0].area) {
                holder = Some(k);
            }
        }
        if let Some(k) = holder {
            let footprint = -outside.area;
            let room = &mut rooms[k];
            room.1 -= footprint;
            room.2 += outside.perimeter;
            room.3 = (room.3.0 - footprint * outside.centroid.0, room.3.1 - footprint * outside.centroid.1);
            room.4.push(to_polygon(&drop_collinear(&outside.points)));
        }
    }

    let mut detected: Vec<DetectedRoom> = rooms
        .into_iter()
        .filter(|room| room.1 > min_area)
        .map(|(i, area, perimeter, moment, holes)| DetectedRoom {
            polygon: to_polygon(&drop_collinear(&faces[i].points)),
            area_m2: area as f32,
            perimeter_m: perimeter as f32,
            centroid: Vec2::new((moment.0 / area) as f32, (moment.1 / area) as f32),
            holes,
        })
        .collect();
    detected.sort_by(|x, y| x.centroid.x.total_cmp(&y.centroid.x).then(x.centroid.y.total_cmp(&y.centroid.y)));
    detected
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// One problem found by [`validate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanIssue {
    /// Two items of the same list share this id, or an item has an empty id.
    DuplicateId { id: String },
    /// The item has a coordinate or an angle that is NaN or infinite.
    NotFinite { id: String },
    /// The named size of the item is zero, negative, NaN or infinite (a sill may be zero).
    BadSize { id: String, field: &'static str },
    /// The wall is shorter than [`MIN_LENGTH_M`].
    ZeroLengthWall { wall_id: String },
    /// The wall runs between the same two points as an earlier wall.
    DuplicateWall { wall_id: String, duplicate_of: String },
    /// The opening names a wall that does not exist.
    OpeningMissingWall { opening_id: String, wall_id: String },
    /// The opening starts before or ends after its wall.
    OpeningOutsideWall { opening_id: String, wall_id: String },
    /// The opening overlaps an earlier opening of the same wall.
    OpeningsOverlap { opening_id: String, other_id: String, wall_id: String },
    /// The opening's lintel is above the top of its wall.
    OpeningTallerThanWall { opening_id: String, wall_id: String },
    /// The dimension measures less than [`MIN_LENGTH_M`].
    ZeroLengthDimension { dimension_id: String },
    /// The road has fewer than two points.
    RoadTooFewPoints { road_id: String },
}

impl PlanIssue {
    /// Id of the item the issue is about.
    pub fn item_id(&self) -> &str {
        match self {
            Self::DuplicateId { id } | Self::NotFinite { id } | Self::BadSize { id, .. } => id,
            Self::ZeroLengthWall { wall_id } | Self::DuplicateWall { wall_id, .. } => wall_id,
            Self::OpeningMissingWall { opening_id, .. }
            | Self::OpeningOutsideWall { opening_id, .. }
            | Self::OpeningsOverlap { opening_id, .. }
            | Self::OpeningTallerThanWall { opening_id, .. } => opening_id,
            Self::ZeroLengthDimension { dimension_id } => dimension_id,
            Self::RoadTooFewPoints { road_id } => road_id,
        }
    }

    /// Whether the document still draws and builds as the user sees it (a doubled wall, an opening taller than its wall); every other issue is damage.
    pub fn is_warning(&self) -> bool {
        matches!(self, Self::DuplicateWall { .. } | Self::OpeningTallerThanWall { .. })
    }
}

impl std::fmt::Display for PlanIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateId { id } => write!(f, "id `{id}` is empty or used twice"),
            Self::NotFinite { id } => write!(f, "`{id}` has a coordinate that is not a number"),
            Self::BadSize { id, field } => write!(f, "`{id}` has an invalid `{field}`"),
            Self::ZeroLengthWall { wall_id } => write!(f, "wall `{wall_id}` has no length"),
            Self::DuplicateWall { wall_id, duplicate_of } => write!(f, "wall `{wall_id}` repeats wall `{duplicate_of}`"),
            Self::OpeningMissingWall { opening_id, wall_id } => write!(f, "opening `{opening_id}` is on missing wall `{wall_id}`"),
            Self::OpeningOutsideWall { opening_id, wall_id } => write!(f, "opening `{opening_id}` reaches outside wall `{wall_id}`"),
            Self::OpeningsOverlap { opening_id, other_id, wall_id } => write!(f, "openings `{opening_id}` and `{other_id}` overlap on wall `{wall_id}`"),
            Self::OpeningTallerThanWall { opening_id, wall_id } => write!(f, "opening `{opening_id}` is taller than wall `{wall_id}`"),
            Self::ZeroLengthDimension { dimension_id } => write!(f, "dimension `{dimension_id}` has no length"),
            Self::RoadTooFewPoints { road_id } => write!(f, "road `{road_id}` has fewer than two points"),
        }
    }
}

fn check_ids<'a>(ids: impl Iterator<Item = &'a str>, issues: &mut Vec<PlanIssue>) {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut reported: BTreeSet<&str> = BTreeSet::new();
    for id in ids {
        if (id.is_empty() || !seen.insert(id)) && reported.insert(id) {
            issues.push(PlanIssue::DuplicateId { id: id.to_owned() });
        }
    }
}

fn bad_size(x: f32) -> bool {
    !(x.is_finite() && x > 0.0)
}

/// Check a document, such as one just loaded or imported, and list what is wrong with it.
///
/// The list is in document order: walls, rooms, openings, dimensions, roads, fixtures. Starting
/// from a document without issues, the editing operations of this module can only lead to the two
/// that are warnings ([`PlanIssue::is_warning`]): a wall drawn over another one and an opening
/// taller than its wall. Both still build; the blockout clips the opening to the wall.
pub fn validate(doc: &FloorplanDoc) -> Vec<PlanIssue> {
    let mut issues = Vec::new();

    check_ids(doc.walls.iter().map(|w| w.id.as_str()), &mut issues);
    for (i, wall) in doc.walls.iter().enumerate() {
        let (a, b) = (v(wall.a), v(wall.b));
        if !(is_finite2(a) && is_finite2(b)) {
            issues.push(PlanIssue::NotFinite { id: wall.id.clone() });
            continue;
        }
        if bad_size(wall.thickness_m) {
            issues.push(PlanIssue::BadSize { id: wall.id.clone(), field: "thickness_m" });
        }
        if bad_size(wall.height_m) {
            issues.push(PlanIssue::BadSize { id: wall.id.clone(), field: "height_m" });
        }
        if a.distance(b) < MIN_LENGTH_M {
            issues.push(PlanIssue::ZeroLengthWall { wall_id: wall.id.clone() });
            continue;
        }
        let twin = doc.walls[..i].iter().find(|other| {
            let (oa, ob) = (v(other.a), v(other.b));
            (oa.distance(a) <= JOIN_EPSILON_M && ob.distance(b) <= JOIN_EPSILON_M) || (oa.distance(b) <= JOIN_EPSILON_M && ob.distance(a) <= JOIN_EPSILON_M)
        });
        if let Some(other) = twin {
            issues.push(PlanIssue::DuplicateWall { wall_id: wall.id.clone(), duplicate_of: other.id.clone() });
        }
    }

    check_ids(doc.rooms.iter().map(|r| r.id.as_str()), &mut issues);
    for room in &doc.rooms {
        if !is_finite2(v(room.origin)) {
            issues.push(PlanIssue::NotFinite { id: room.id.clone() });
        }
        if bad_size(room.width_m) {
            issues.push(PlanIssue::BadSize { id: room.id.clone(), field: "width_m" });
        }
        if bad_size(room.depth_m) {
            issues.push(PlanIssue::BadSize { id: room.id.clone(), field: "depth_m" });
        }
    }

    check_ids(doc.openings.iter().map(|o| o.id.as_str()), &mut issues);
    for (i, opening) in doc.openings.iter().enumerate() {
        let mut sound = true;
        if bad_size(opening.width_m) {
            issues.push(PlanIssue::BadSize { id: opening.id.clone(), field: "width_m" });
            sound = false;
        }
        if bad_size(opening.height_m) {
            issues.push(PlanIssue::BadSize { id: opening.id.clone(), field: "height_m" });
            sound = false;
        }
        if !(opening.sill_m.is_finite() && opening.sill_m >= 0.0) {
            issues.push(PlanIssue::BadSize { id: opening.id.clone(), field: "sill_m" });
            sound = false;
        }
        if !opening.offset_m.is_finite() {
            issues.push(PlanIssue::NotFinite { id: opening.id.clone() });
            sound = false;
        }
        let Some(wall) = find_wall(doc, &opening.wall_id) else {
            issues.push(PlanIssue::OpeningMissingWall { opening_id: opening.id.clone(), wall_id: opening.wall_id.clone() });
            continue;
        };
        if !sound {
            continue;
        }
        let (start, end) = (opening.offset_m, opening.offset_m + opening.width_m);
        if start < -CHECK_EPS || end > wall_length(wall) + CHECK_EPS {
            issues.push(PlanIssue::OpeningOutsideWall { opening_id: opening.id.clone(), wall_id: wall.id.clone() });
        }
        if opening.sill_m + opening.height_m > wall_height(wall) + CHECK_EPS {
            issues.push(PlanIssue::OpeningTallerThanWall { opening_id: opening.id.clone(), wall_id: wall.id.clone() });
        }
        // An earlier opening without a usable place of its own was reported already and overlaps nothing.
        for other in doc.openings[..i].iter().filter(|o| o.wall_id == opening.wall_id && o.offset_m.is_finite() && !bad_size(o.width_m)) {
            let overlap = end.min(other.offset_m + other.width_m) - start.max(other.offset_m);
            if overlap > CHECK_EPS {
                issues.push(PlanIssue::OpeningsOverlap { opening_id: opening.id.clone(), other_id: other.id.clone(), wall_id: wall.id.clone() });
            }
        }
    }

    check_ids(doc.dimensions.iter().map(|d| d.id.as_str()), &mut issues);
    for dimension in &doc.dimensions {
        let (a, b) = (v(dimension.a), v(dimension.b));
        if !(is_finite2(a) && is_finite2(b) && dimension.offset_m.is_finite()) {
            issues.push(PlanIssue::NotFinite { id: dimension.id.clone() });
        } else if a.distance(b) < MIN_LENGTH_M {
            issues.push(PlanIssue::ZeroLengthDimension { dimension_id: dimension.id.clone() });
        }
    }

    check_ids(doc.roads.iter().map(|r| r.id.as_str()), &mut issues);
    for road in &doc.roads {
        if road.points.iter().any(|p| !is_finite2(v(*p))) {
            issues.push(PlanIssue::NotFinite { id: road.id.clone() });
        }
        if road.points.len() < 2 {
            issues.push(PlanIssue::RoadTooFewPoints { road_id: road.id.clone() });
        }
        if bad_size(road.width_m) {
            issues.push(PlanIssue::BadSize { id: road.id.clone(), field: "width_m" });
        }
    }

    check_ids(doc.fixtures.iter().map(|f| f.id.as_str()), &mut issues);
    for fixture in &doc.fixtures {
        if !(is_finite2(v(fixture.origin)) && fixture.rotation_deg.is_finite()) {
            issues.push(PlanIssue::NotFinite { id: fixture.id.clone() });
        }
        if bad_size(fixture.width_m) {
            issues.push(PlanIssue::BadSize { id: fixture.id.clone(), field: "width_m" });
        }
        if bad_size(fixture.depth_m) {
            issues.push(PlanIssue::BadSize { id: fixture.id.clone(), field: "depth_m" });
        }
    }
    issues
}

// ---------------------------------------------------------------------------
// DXF
// ---------------------------------------------------------------------------

/// DXF layer of the wall centre-lines.
pub const DXF_LAYER_WALLS: &str = "WALLS";
/// DXF layer of the room rectangles.
pub const DXF_LAYER_ROOMS: &str = "ROOMS";
/// DXF layer of the door and window symbols.
pub const DXF_LAYER_OPENINGS: &str = "OPENINGS";
/// DXF layer of the roads, drawn as polylines as wide as the road.
pub const DXF_LAYER_ROADS: &str = "ROADS";
/// DXF layer of the fixture outlines.
pub const DXF_LAYER_FIXTURES: &str = "FIXTURES";
/// DXF layer of the manual dimensions: their lines and their text.
pub const DXF_LAYER_DIMENSIONS: &str = "DIMENSIONS";
/// DXF layer of the texts: wall lengths, room names with areas, fixture names.
pub const DXF_LAYER_LABELS: &str = "LABELS";

/// The DXF layers with their AutoCAD colour index.
const DXF_LAYERS: [(&str, u8); 7] = [
    (DXF_LAYER_WALLS, 7),
    (DXF_LAYER_ROOMS, 3),
    (DXF_LAYER_OPENINGS, 1),
    (DXF_LAYER_ROADS, 8),
    (DXF_LAYER_FIXTURES, 5),
    (DXF_LAYER_DIMENSIONS, 2),
    (DXF_LAYER_LABELS, 4),
];

/// Text height of the labels written to DXF (metres).
const DXF_TEXT_HEIGHT_M: f32 = 0.2;

/// A number as DXF text: the shortest decimal that reads back as the same `f32`, always with a decimal point.
fn dxf_num(x: f32) -> String {
    if !x.is_finite() || x == 0.0 {
        return "0.0".to_owned();
    }
    let mut s = format!("{x}");
    if !s.contains('.') {
        s.push_str(".0");
    }
    s
}

/// DXF R12 text is ASCII: other characters become `\U+XXXX`, control characters become spaces.
fn dxf_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_control() {
            out.push(' ');
        } else if c.is_ascii() {
            out.push(c);
        } else if (c as u32) <= 0xFFFF {
            let _ = write!(out, "\\U+{:04X}", c as u32);
        } else {
            out.push('?');
        }
    }
    out.trim().to_owned()
}

fn dxf_line(out: &mut String, layer: &str, a: Vec2, b: Vec2) {
    if !(is_finite2(a) && is_finite2(b)) {
        return;
    }
    let _ = writeln!(out, "0\nLINE\n8\n{layer}\n10\n{}\n20\n{}\n30\n0.0\n11\n{}\n21\n{}\n31\n0.0", dxf_num(a.x), dxf_num(a.y), dxf_num(b.x), dxf_num(b.y));
}

fn dxf_polyline(out: &mut String, layer: &str, points: &[Vec2], closed: bool, width: f32) {
    if points.len() < 2 || points.iter().any(|p| !is_finite2(*p)) {
        return;
    }
    let _ = writeln!(out, "0\nPOLYLINE\n8\n{layer}\n66\n1\n10\n0.0\n20\n0.0\n30\n0.0\n70\n{}", u8::from(closed));
    if width.is_finite() && width > 0.0 {
        let _ = writeln!(out, "40\n{0}\n41\n{0}", dxf_num(width));
    }
    for p in points {
        let _ = writeln!(out, "0\nVERTEX\n8\n{layer}\n10\n{}\n20\n{}\n30\n0.0", dxf_num(p.x), dxf_num(p.y));
    }
    let _ = writeln!(out, "0\nSEQEND\n8\n{layer}");
}

fn dxf_arc(out: &mut String, layer: &str, centre: Vec2, radius: f32, start_deg: f32, end_deg: f32) {
    if !(is_finite2(centre) && radius.is_finite() && radius > 0.0 && start_deg.is_finite() && end_deg.is_finite()) {
        return;
    }
    let _ = writeln!(
        out,
        "0\nARC\n8\n{layer}\n10\n{}\n20\n{}\n30\n0.0\n40\n{}\n50\n{}\n51\n{}",
        dxf_num(centre.x),
        dxf_num(centre.y),
        dxf_num(radius),
        dxf_num(start_deg.rem_euclid(360.0)),
        dxf_num(end_deg.rem_euclid(360.0))
    );
}

fn dxf_label(out: &mut String, layer: &str, label: &PlanLabel) {
    let text = dxf_text(&label.text);
    if text.is_empty() || !is_finite2(label.position) {
        return;
    }
    let (x, y) = (dxf_num(label.position.x), dxf_num(label.position.y));
    // Group 72 = 1 centres the text on the alignment point (11, 21).
    let _ = writeln!(
        out,
        "0\nTEXT\n8\n{layer}\n10\n{x}\n20\n{y}\n30\n0.0\n40\n{}\n1\n{text}\n50\n{}\n72\n1\n11\n{x}\n21\n{y}\n31\n0.0",
        dxf_num(DXF_TEXT_HEIGHT_M),
        dxf_num(label.angle_deg.rem_euclid(360.0))
    );
}

/// Write the `TABLES` section of the R12 export: the continuous line type and one layer per kind of item.
pub(crate) fn write_dxf_tables(out: &mut String) {
    let _ = writeln!(out, "0\nSECTION\n2\nTABLES");
    let _ = writeln!(out, "0\nTABLE\n2\nLTYPE\n70\n1\n0\nLTYPE\n2\nCONTINUOUS\n70\n0\n3\nSolid line\n72\n65\n73\n0\n40\n0.0\n0\nENDTAB");
    let _ = writeln!(out, "0\nTABLE\n2\nLAYER\n70\n{}", DXF_LAYERS.len());
    for (name, colour) in DXF_LAYERS {
        let _ = writeln!(out, "0\nLAYER\n2\n{name}\n70\n0\n62\n{colour}\n6\nCONTINUOUS");
    }
    let _ = writeln!(out, "0\nENDTAB\n0\nENDSEC");
}

/// Write the `ENTITIES` section of the R12 export, using only LINE, POLYLINE/VERTEX/SEQEND, ARC and TEXT.
pub(crate) fn write_dxf_entities(out: &mut String, doc: &FloorplanDoc) {
    let _ = writeln!(out, "0\nSECTION\n2\nENTITIES");
    for wall in &doc.walls {
        dxf_line(out, DXF_LAYER_WALLS, v(wall.a), v(wall.b));
    }
    for room in &doc.rooms {
        let r = room_rect(room);
        dxf_polyline(out, DXF_LAYER_ROOMS, &[r.min, Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)], true, 0.0);
    }
    for opening in &doc.openings {
        let Some(wall) = find_wall(doc, &opening.wall_id) else { continue };
        dxf_polyline(out, DXF_LAYER_OPENINGS, &opening_outline(wall, opening), true, 0.0);
        if let Some(swing) = door_swing(wall, opening, 1) {
            dxf_line(out, DXF_LAYER_OPENINGS, swing.hinge, swing.open_end);
            // A DXF arc runs counter-clockwise from its start angle to its end angle.
            let (from, to) = if swing.sweep_deg > 0.0 {
                (swing.start_angle_deg, swing.start_angle_deg + swing.sweep_deg)
            } else {
                (swing.start_angle_deg + swing.sweep_deg, swing.start_angle_deg)
            };
            dxf_arc(out, DXF_LAYER_OPENINGS, swing.hinge, swing.radius_m, from, to);
        }
    }
    for road in &doc.roads {
        let points: Vec<Vec2> = road.points.iter().map(|p| v(*p)).collect();
        dxf_polyline(out, DXF_LAYER_ROADS, &points, false, road.width_m);
    }
    for fixture in &doc.fixtures {
        dxf_polyline(out, DXF_LAYER_FIXTURES, &fixture_outline(fixture), true, 0.0);
    }
    for dimension in &doc.dimensions {
        let geometry = dimension_geometry(dimension);
        dxf_line(out, DXF_LAYER_DIMENSIONS, geometry.line.a, geometry.line.b);
        if geometry.extension_a.length() > 1.0e-6 {
            dxf_line(out, DXF_LAYER_DIMENSIONS, geometry.extension_a.a, geometry.extension_a.b);
            dxf_line(out, DXF_LAYER_DIMENSIONS, geometry.extension_b.a, geometry.extension_b.b);
        }
        dxf_label(out, DXF_LAYER_DIMENSIONS, &geometry.label);
    }
    for wall in &doc.walls {
        if wall_length(wall) >= MIN_LENGTH_M {
            dxf_label(out, DXF_LAYER_LABELS, &wall_label(wall));
        }
    }
    for room in &doc.rooms {
        let mut label = room_label(room);
        label.text = label.text.replace("m²", "m2");
        dxf_label(out, DXF_LAYER_LABELS, &label);
    }
    for fixture in &doc.fixtures {
        dxf_label(out, DXF_LAYER_LABELS, &PlanLabel { position: v(fixture.origin), angle_deg: 0.0, text: fixture.label.clone() });
    }
    let _ = writeln!(out, "0\nENDSEC");
}

/// Why a DXF text could not be read. Line numbers start at 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DxfError {
    /// The text holds no group at all.
    Empty,
    /// A line that should hold a group code is not a whole number (a binary DXF fails here).
    BadGroupCode { line: usize },
    /// The text ends after a group code, without its value.
    MissingValue { line: usize },
    /// A coordinate, width or flag of an entity that is read is not a number.
    BadNumber { line: usize },
    /// The drawing has no `ENTITIES` section.
    NoEntitiesSection,
}

impl std::fmt::Display for DxfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("the DXF text is empty"),
            Self::BadGroupCode { line } => write!(f, "line {line}: not a DXF group code"),
            Self::MissingValue { line } => write!(f, "line {line}: the group code has no value"),
            Self::BadNumber { line } => write!(f, "line {line}: not a number"),
            Self::NoEntitiesSection => f.write_str("the DXF has no ENTITIES section"),
        }
    }
}

impl std::error::Error for DxfError {}

/// Choices for [`import_dxf_with`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DxfImportOptions {
    /// Metres per drawing unit. `None` reads the header's `$INSUNITS` (millimetres, centimetres, metres, inches, feet) and falls back to metres.
    pub unit_scale: Option<f32>,
    /// Thickness given to every imported wall, in metres.
    pub wall_thickness_m: f32,
    /// Height given to every imported wall, in metres.
    pub wall_height_m: f32,
}

impl Default for DxfImportOptions {
    fn default() -> Self {
        Self { unit_scale: None, wall_thickness_m: DEFAULT_WALL_THICKNESS_M, wall_height_m: DEFAULT_WALL_HEIGHT_M }
    }
}

/// What [`import_dxf_with`] read.
#[derive(Clone, Debug, PartialEq)]
pub struct DxfImport {
    /// The imported document; its ids count from `wall-1`, `room-1` and `road-1`.
    pub doc: FloorplanDoc,
    /// Metres per drawing unit that was applied.
    pub unit_scale: f32,
    /// LINE, LWPOLYLINE and POLYLINE entities that became walls, rooms or roads.
    pub entities_read: usize,
    /// Entities that were left out: other kinds, meshes, paper space, the export's own symbol and text layers, degenerate geometry.
    pub entities_skipped: usize,
}

struct DxfPair<'a> {
    code: i32,
    value: &'a str,
    line: usize,
}

fn dxf_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c.is_control())
}

fn dxf_pairs(text: &str) -> Result<Vec<DxfPair<'_>>, DxfError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Lines end with LF or CR LF; a file with bare CR endings has no LF at all.
    let lines: Vec<&str> = if text.contains('\n') { text.split('\n').collect() } else { text.split('\r').collect() };
    let mut pairs = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let code_text = dxf_trim(lines[i]);
        if code_text.is_empty() {
            i += 1;
            continue;
        }
        let code: i32 = code_text.parse().map_err(|_| DxfError::BadGroupCode { line: i + 1 })?;
        let Some(value) = lines.get(i + 1) else { return Err(DxfError::MissingValue { line: i + 1 }) };
        if code != 999 {
            pairs.push(DxfPair { code, value: dxf_trim(value), line: i + 2 });
        }
        i += 2;
    }
    if pairs.is_empty() {
        return Err(DxfError::Empty);
    }
    Ok(pairs)
}

fn dxf_group<'a, 'b>(body: &'b [DxfPair<'a>], code: i32) -> Option<&'b DxfPair<'a>> {
    body.iter().find(|g| g.code == code)
}

fn dxf_f64(group: &DxfPair<'_>) -> Result<f64, DxfError> {
    match group.value.parse::<f64>() {
        Ok(x) if x.is_finite() => Ok(x),
        _ => Err(DxfError::BadNumber { line: group.line }),
    }
}

fn dxf_flags(body: &[DxfPair<'_>], code: i32) -> Result<i64, DxfError> {
    let Some(group) = dxf_group(body, code) else { return Ok(0) };
    if let Ok(n) = group.value.parse::<i64>() {
        return Ok(n);
    }
    dxf_f64(group).map(|x| x as i64)
}

/// A LINE or a polyline as read, still in drawing units.
struct DxfShape {
    layer: String,
    points: Vec<P>,
    closed: bool,
    width: f64,
    /// A mesh or a malformed entity: counted as skipped.
    skip: bool,
}

fn dxf_layer(body: &[DxfPair<'_>]) -> String {
    dxf_group(body, 8).map_or_else(|| "0".to_owned(), |g| g.value.to_ascii_uppercase())
}

/// Metres per drawing unit for a value of the header's `$INSUNITS`: inches, feet, millimetres, centimetres, metres.
fn insunits_scale(code: i64) -> Option<f64> {
    match code {
        1 => Some(0.0254),
        2 => Some(0.3048),
        4 => Some(0.001),
        5 => Some(0.01),
        6 => Some(1.0),
        _ => None,
    }
}

/// The decimal number an `f32` was written as: `0.001_f32` is `0.001`, not the nearest binary fraction widened.
fn decimal_f64(x: f32) -> f64 {
    format!("{x}").parse().unwrap_or(x as f64)
}

/// Read a DXF drawing into a floorplan: the LINE, LWPOLYLINE and POLYLINE entities of its `ENTITIES` section become walls.
///
/// Shorthand for [`import_dxf_with`] with the default options, keeping only the document.
pub fn import_dxf(text: &str) -> Result<FloorplanDoc, DxfError> {
    import_dxf_with(text, &DxfImportOptions::default()).map(|import| import.doc)
}

/// Read a DXF drawing into a floorplan and report what was read.
///
/// * Every LINE becomes a wall, every LWPOLYLINE and POLYLINE one wall per side, plus the closing
///   side when its closed flag is set. Bulges (arc sides) are read as straight sides.
/// * The reader is tolerant: LF, CR LF or CR line ends, blanks around group codes and values,
///   blank lines between groups, `999` comments, a byte order mark, sections and entities it does
///   not know, a missing `SEQEND` or `EOF`. Blocks are not expanded and paper space is left out.
/// * So that a drawing written by [`crate::geom2d::export_floorplan_dxf`] comes back as it was,
///   the layers of that export are understood (names compared without case): closed rectangles
///   along the axes on `ROOMS` become rooms named `Room 1`, `Room 2`, ...; polylines and lines on
///   `ROADS` become roads with the polyline's width; `OPENINGS`, `FIXTURES`, `DIMENSIONS` and
///   `LABELS` are left out. Everything else, on any layer, gives walls.
pub fn import_dxf_with(text: &str, options: &DxfImportOptions) -> Result<DxfImport, DxfError> {
    let pairs = dxf_pairs(text)?;
    let mut shapes: Vec<DxfShape> = Vec::new();
    let mut open_polyline: Option<DxfShape> = None;
    let mut skipped = 0_usize;
    let mut in_entities = false;
    let mut saw_entities = false;
    let mut header_scale: Option<f64> = None;

    let mut i = 0;
    while i < pairs.len() {
        if pairs[i].code != 0 {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        while end < pairs.len() && pairs[end].code != 0 {
            end += 1;
        }
        let kind = pairs[i].value.to_ascii_uppercase();
        let body = &pairs[i + 1..end];
        i = end;

        if kind != "VERTEX" && kind != "SEQEND" && let Some(shape) = open_polyline.take() {
            shapes.push(shape);
        }
        match kind.as_str() {
            "SECTION" => {
                let name = dxf_group(body, 2).map(|g| g.value.to_ascii_uppercase()).unwrap_or_default();
                in_entities = name == "ENTITIES";
                saw_entities |= in_entities;
                if name == "HEADER"
                    && let Some(at) = body.iter().position(|g| g.code == 9 && g.value.eq_ignore_ascii_case("$INSUNITS"))
                    && let Some(value) = body.get(at + 1)
                    && let Ok(code) = value.value.parse::<i64>()
                {
                    header_scale = insunits_scale(code);
                }
            }
            "ENDSEC" => in_entities = false,
            "EOF" => break,
            _ if !in_entities => {}
            "VERTEX" => {
                let Some(shape) = open_polyline.as_mut() else { continue };
                // Flag 16 marks a control point of a spline frame, which is not on the curve.
                if shape.skip || dxf_flags(body, 70)? & 16 != 0 {
                    continue;
                }
                if let (Some(x), Some(y)) = (dxf_group(body, 10), dxf_group(body, 20)) {
                    shape.points.push((dxf_f64(x)?, dxf_f64(y)?));
                }
            }
            "SEQEND" => {
                if let Some(shape) = open_polyline.take() {
                    shapes.push(shape);
                }
            }
            _ if dxf_flags(body, 67)? == 1 => skipped += 1,
            "LINE" => match (dxf_group(body, 10), dxf_group(body, 20), dxf_group(body, 11), dxf_group(body, 21)) {
                (Some(x1), Some(y1), Some(x2), Some(y2)) => shapes.push(DxfShape {
                    layer: dxf_layer(body),
                    points: vec![(dxf_f64(x1)?, dxf_f64(y1)?), (dxf_f64(x2)?, dxf_f64(y2)?)],
                    closed: false,
                    width: 0.0,
                    skip: false,
                }),
                _ => skipped += 1,
            },
            "LWPOLYLINE" => {
                let mut points: Vec<P> = Vec::new();
                for group in body {
                    match group.code {
                        10 => points.push((dxf_f64(group)?, 0.0)),
                        20 => {
                            if let Some(last) = points.last_mut() {
                                last.1 = dxf_f64(group)?;
                            }
                        }
                        _ => {}
                    }
                }
                let width = dxf_group(body, 43).map(dxf_f64).transpose()?.unwrap_or(0.0);
                shapes.push(DxfShape { layer: dxf_layer(body), points, closed: dxf_flags(body, 70)? & 1 != 0, width, skip: false });
            }
            "POLYLINE" => {
                let flags = dxf_flags(body, 70)?;
                let width = dxf_group(body, 40).map(dxf_f64).transpose()?.unwrap_or(0.0);
                // Flags 16 and 64 are polygon and polyface meshes: surfaces, not outlines.
                open_polyline = Some(DxfShape { layer: dxf_layer(body), points: Vec::new(), closed: flags & 1 != 0, width, skip: flags & (16 | 64) != 0 });
            }
            _ => skipped += 1,
        }
    }
    if let Some(shape) = open_polyline.take() {
        shapes.push(shape);
    }
    if !saw_entities {
        return Err(DxfError::NoEntitiesSection);
    }

    // The scale is applied in f64, so that 3000 mm is exactly 3 m.
    let scale = options.unit_scale.filter(|s| s.is_finite() && *s > 0.0).map(decimal_f64).or(header_scale).unwrap_or(1.0);
    let unit_scale = scale as f32;
    let thickness_m = if options.wall_thickness_m.is_finite() && options.wall_thickness_m > 0.0 { options.wall_thickness_m.max(MIN_WALL_THICKNESS_M) } else { DEFAULT_WALL_THICKNESS_M };
    let height_m = if options.wall_height_m.is_finite() && options.wall_height_m > 0.0 { options.wall_height_m.max(MIN_WALL_HEIGHT_M) } else { DEFAULT_WALL_HEIGHT_M };

    let mut doc = FloorplanDoc::default();
    let mut read = 0_usize;
    for shape in shapes {
        if shape.skip {
            skipped += 1;
            continue;
        }
        let scaled: Vec<Vec2> = shape.points.iter().map(|p| Vec2::new((p.0 * scale) as f32, (p.1 * scale) as f32)).collect();
        if scaled.iter().any(|p| !in_range(*p)) {
            skipped += 1;
            continue;
        }
        // Drop points that repeat the one before; a closed outline may also repeat its first point at the end.
        let mut points: Vec<Vec2> = Vec::with_capacity(scaled.len());
        for p in scaled {
            if points.last().is_none_or(|last| last.distance(p) >= MIN_LENGTH_M) {
                points.push(p);
            }
        }
        if shape.closed && points.len() >= 2 && points[0].distance(points[points.len() - 1]) < MIN_LENGTH_M {
            points.pop();
        }
        if points.len() < 2 {
            skipped += 1;
            continue;
        }
        let closed = shape.closed && points.len() >= 3;
        let done = match shape.layer.as_str() {
            DXF_LAYER_ROOMS if dxf_room(&mut doc, &points, closed) => true,
            DXF_LAYER_ROADS => {
                let mut points = points;
                if closed {
                    points.push(points[0]);
                }
                let width = (shape.width * scale) as f32;
                let width_m = if width.is_finite() && width > 0.0 { width } else { DEFAULT_ROAD_WIDTH_M };
                let id = format!("road-{}", doc.roads.len() + 1);
                doc.roads.push(FloorplanRoad { id, points: points.into_iter().map(Vec2::to_point).collect(), width_m });
                true
            }
            DXF_LAYER_OPENINGS | DXF_LAYER_FIXTURES | DXF_LAYER_DIMENSIONS | DXF_LAYER_LABELS => false,
            _ => {
                let sides = if closed { points.len() } else { points.len() - 1 };
                for k in 0..sides {
                    let id = format!("wall-{}", doc.walls.len() + 1);
                    doc.walls.push(FloorplanWall { id, a: points[k].to_point(), b: points[(k + 1) % points.len()].to_point(), thickness_m, height_m });
                }
                true
            }
        };
        if done {
            read += 1;
        } else {
            skipped += 1;
        }
    }
    Ok(DxfImport { doc, unit_scale, entities_read: read, entities_skipped: skipped })
}

/// Turn a closed four-point outline with sides along the axes into a room; `false` for anything else, which then gives walls.
fn dxf_room(doc: &mut FloorplanDoc, points: &[Vec2], closed: bool) -> bool {
    if !closed || points.len() != 4 {
        return false;
    }
    let rect = points.iter().skip(1).fold(Rect2 { min: points[0], max: points[0] }, |r, p| r.union(Rect2 { min: *p, max: *p }));
    let corners = [rect.min, Vec2::new(rect.max.x, rect.min.y), rect.max, Vec2::new(rect.min.x, rect.max.y)];
    let is_rect = corners.iter().all(|c| points.iter().any(|p| p.distance(*c) <= 1.0e-3));
    if !is_rect || rect.width() < MIN_LENGTH_M || rect.height() < MIN_LENGTH_M {
        return false;
    }
    let n = doc.rooms.len() + 1;
    doc.rooms.push(FloorplanRoom { id: format!("room-{n}"), label: format!("Room {n}"), origin: rect.min.to_point(), width_m: rect.width(), depth_m: rect.height() });
    true
}

// ---------------------------------------------------------------------------
// 3D blockout
// ---------------------------------------------------------------------------

/// A box standing on the ground plane and turned around the vertical axis, in world space (Y up).
///
/// Plan `(x, y)` is world `(x, height, y)`. The box's local X axis is `(cos yaw, 0, sin yaw)`,
/// its local Y axis is up and its local Z axis is `(-sin yaw, 0, cos yaw)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrientedBox {
    /// Centre of the box.
    pub center: [f32; 3],
    /// Half of the box's size along its local X (length), Y (height) and Z (thickness).
    pub half_extents: [f32; 3],
    /// Plan angle of the local X axis in degrees: from world +X towards world +Z.
    pub yaw_deg: f32,
}

impl OrientedBox {
    /// Volume in cubic metres.
    pub fn volume(&self) -> f32 {
        8.0 * self.half_extents[0] * self.half_extents[1] * self.half_extents[2]
    }

    /// The four corners of the box seen from above, in plan space, counter-clockwise.
    pub fn footprint(&self) -> [Vec2; 4] {
        let centre = Vec2::new(self.center[0], self.center[2]);
        let (hx, hz) = (self.half_extents[0], self.half_extents[2]);
        [Vec2::new(-hx, -hz), Vec2::new(hx, -hz), Vec2::new(hx, hz), Vec2::new(-hx, hz)].map(|c| centre.add(rotate(c, self.yaw_deg)))
    }
}

fn yaw_of(dir: Vec2) -> f32 {
    let yaw = dir.y.atan2(dir.x).to_degrees();
    if yaw.is_finite() { yaw } else { 0.0 }
}

/// The box of one stretch of a wall: `from ..= to` along it and `bottom ..= top` in height.
fn wall_box(wall: &FloorplanWall, from: f32, to: f32, bottom: f32, top: f32) -> OrientedBox {
    let dir = wall_direction(wall);
    let mid = v(wall.a).add(dir.scale((from + to) * 0.5));
    OrientedBox {
        center: [mid.x, (bottom + top) * 0.5, mid.y],
        half_extents: [(to - from) * 0.5, (top - bottom) * 0.5, wall_thickness(wall) * 0.5],
        yaw_deg: yaw_of(dir),
    }
}

/// The whole wall as one oriented box: unlike the axis-aligned box of a diagonal wall, this is the wall.
pub fn wall_obb(wall: &FloorplanWall) -> OrientedBox {
    wall_box(wall, 0.0, wall_length(wall), 0.0, wall_height(wall))
}

/// What part of a wall a [`WallPiece`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallPieceKind {
    /// Full-height wall beside or between openings.
    Solid,
    /// The wall under a window, from the floor to the sill.
    BelowSill,
    /// The wall over a door or a window, from the lintel to the top.
    AboveLintel,
}

/// One box of a wall cut around its openings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallPiece {
    /// Which part of the wall this is.
    pub kind: WallPieceKind,
    /// The opening this piece is under or over; `None` for a solid piece.
    pub opening_id: Option<String>,
    /// The piece's box; in JSON its fields sit beside `kind` and `opening_id`.
    #[serde(flatten)]
    pub obb: OrientedBox,
}

/// Openings of `wall` as `(from, to, bottom, top, id)`, sorted along the wall, clipped to it and to each other.
fn wall_voids<'a>(doc: &'a FloorplanDoc, wall: &FloorplanWall) -> Vec<(f32, f32, f32, f32, &'a str)> {
    let length = wall_length(wall);
    let height = wall_height(wall);
    let mut voids: Vec<(f32, f32, f32, f32, &str)> = doc
        .openings
        .iter()
        .filter(|o| o.wall_id == wall.id && o.offset_m.is_finite() && o.width_m.is_finite() && o.sill_m.is_finite() && o.height_m.is_finite())
        .map(|o| {
            let (from, to) = opening_range(wall, o);
            let bottom = clampf(o.sill_m, 0.0, height);
            let top = clampf(o.sill_m + o.height_m, bottom, height);
            (from, to, bottom, top, o.id.as_str())
        })
        .collect();
    voids.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut cursor = 0.0_f32;
    voids.retain_mut(|void| {
        void.0 = void.0.max(cursor);
        if void.1 - void.0 <= FIT_EPS || length <= FIT_EPS {
            return false;
        }
        cursor = void.1;
        true
    });
    voids
}

/// Cut a wall into boxes around its openings.
///
/// Along the wall from `a`: a solid piece for each stretch without an opening, and for each
/// opening the piece below its sill (when the sill is above the floor) followed by the piece above
/// its lintel (when the lintel is below the top). The pieces and the openings together fill the
/// wall exactly. A wall without openings is one solid piece equal to [`wall_obb`].
pub fn wall_pieces(doc: &FloorplanDoc, wall: &FloorplanWall) -> Vec<WallPiece> {
    let length = wall_length(wall);
    let height = wall_height(wall);
    let mut pieces = Vec::new();
    if length <= FIT_EPS {
        return pieces;
    }
    let solid = |from: f32, to: f32| WallPiece { kind: WallPieceKind::Solid, opening_id: None, obb: wall_box(wall, from, to, 0.0, height) };
    let mut cursor = 0.0_f32;
    for (from, to, bottom, top, id) in wall_voids(doc, wall) {
        if from - cursor > FIT_EPS {
            pieces.push(solid(cursor, from));
        }
        if bottom > FIT_EPS {
            pieces.push(WallPiece { kind: WallPieceKind::BelowSill, opening_id: Some(id.to_owned()), obb: wall_box(wall, from, to, 0.0, bottom) });
        }
        if height - top > FIT_EPS {
            pieces.push(WallPiece { kind: WallPieceKind::AboveLintel, opening_id: Some(id.to_owned()), obb: wall_box(wall, from, to, top, height) });
        }
        cursor = to;
    }
    if length - cursor > FIT_EPS {
        pieces.push(solid(cursor, length));
    }
    pieces
}

/// The hole an opening leaves in its wall, as a box: where the engine puts the door or the window.
pub fn opening_box(wall: &FloorplanWall, opening: &FloorplanOpening) -> OrientedBox {
    let (from, to) = opening_range(wall, opening);
    let height = wall_height(wall);
    let bottom = clampf(opening.sill_m, 0.0, height);
    let top = clampf(opening.sill_m + opening.height_m, bottom, height);
    wall_box(wall, from, to, bottom, top)
}

/// One flat box per straight piece of a road, [`ROAD_SLAB_HEIGHT_M`] thick, lying on the ground.
pub fn road_boxes(road: &FloorplanRoad) -> Vec<OrientedBox> {
    let half_width = if road.width_m.is_finite() { road.width_m.max(0.0) * 0.5 } else { 0.0 };
    road_segments(road)
        .into_iter()
        .filter(|s| is_finite2(s.a) && is_finite2(s.b) && s.length() > 1.0e-6)
        .map(|s| {
            let mid = s.midpoint();
            OrientedBox {
                center: [mid.x, ROAD_SLAB_HEIGHT_M * 0.5, mid.y],
                half_extents: [s.length() * 0.5, ROAD_SLAB_HEIGHT_M * 0.5, half_width],
                yaw_deg: yaw_of(s.b.sub(s.a)),
            }
        })
        .collect()
}

/// Height a fixture is built with: the catalogue's for its kind, else [`DEFAULT_FIXTURE_HEIGHT_M`].
pub fn fixture_height(fixture: &FloorplanFixture) -> f32 {
    fixture_spec(&fixture.kind).map_or(DEFAULT_FIXTURE_HEIGHT_M, |s| s.height_m)
}

/// A fixture as a box standing on the floor.
pub fn fixture_box(fixture: &FloorplanFixture) -> OrientedBox {
    let height = fixture_height(fixture);
    OrientedBox {
        center: [fixture.origin.x, height * 0.5, fixture.origin.y],
        half_extents: [fixture.width_m.max(0.0) * 0.5, height * 0.5, fixture.depth_m.max(0.0) * 0.5],
        yaw_deg: if fixture.rotation_deg.is_finite() { fixture.rotation_deg } else { 0.0 },
    }
}

/// Whether every coordinate of the wall is a number, so that it can be built.
pub fn wall_is_buildable(wall: &FloorplanWall) -> bool {
    in_range(v(wall.a)) && in_range(v(wall.b))
}
