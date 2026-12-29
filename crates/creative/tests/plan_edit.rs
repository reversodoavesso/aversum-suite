//! Tests of `creative::plan_edit`, the engine of Plandra CAD, with the DXF export of `geom2d`
//! and the blockout of `gravora` that it feeds.

use std::collections::BTreeSet;

use creative::geom2d::{Polygon2, Rect2, Segment2, Vec2, export_floorplan_dxf, wall_to_aabb};
use creative::gravora::compile_floorplan;
use creative::plan_edit::{
    self as plan, DetectedRoom, DxfError, DxfImportOptions, FloorplanDimension, FloorplanDoc, FloorplanFixture, FloorplanOpening,
    FloorplanRoad, FloorplanRoom, FloorplanWall, OpeningKind, OpeningSize, OrientedBox, PlanError, PlanHit, PlanIssue, Point2, WallEnd,
    WallPieceKind,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const EPS: f32 = 1.0e-4;

fn p(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn pt(x: f32, y: f32) -> Point2 {
    Point2 { x, y }
}

#[track_caller]
fn assert_close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() <= EPS, "expected {expected}, got {actual}");
}

#[track_caller]
fn assert_near(actual: f32, expected: f32, tolerance: f32) {
    assert!((actual - expected).abs() <= tolerance, "expected {expected} within {tolerance}, got {actual}");
}

#[track_caller]
fn assert_vec(actual: Vec2, expected: Vec2) {
    assert!(actual.distance(expected) <= EPS, "expected {expected:?}, got {actual:?}");
}

#[track_caller]
fn assert_points(actual: &[Vec2], expected: &[Vec2]) {
    assert_eq!(actual.len(), expected.len(), "expected {expected:?}, got {actual:?}");
    for (a, e) in actual.iter().zip(expected) {
        assert!(a.distance(*e) <= EPS, "expected {expected:?}, got {actual:?}");
    }
}

/// The wall's two ends as plain tuples, for exact comparisons.
fn ends(doc: &FloorplanDoc, id: &str) -> ((f32, f32), (f32, f32)) {
    let wall = plan::find_wall(doc, id).unwrap_or_else(|| panic!("no wall `{id}`"));
    ((wall.a.x, wall.a.y), (wall.b.x, wall.b.y))
}

fn offset_of(doc: &FloorplanDoc, id: &str) -> f32 {
    plan::find_opening(doc, id).unwrap_or_else(|| panic!("no opening `{id}`")).offset_m
}

/// A 4 x 3 rectangle of walls drawn counter-clockwise from the origin: `wall-1` bottom, `wall-2` right, `wall-3` top, `wall-4` left.
fn rectangle() -> FloorplanDoc {
    let mut doc = FloorplanDoc::default();
    let ids = plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 3.0), p(0.0, 3.0)], true, 0.2, 2.7).unwrap();
    assert_eq!(ids, ["wall-1", "wall-2", "wall-3", "wall-4"]);
    doc
}

/// One wall from the origin along +X, `length` long, 0.2 thick and 2.7 high.
fn single_wall(length: f32) -> FloorplanDoc {
    let mut doc = FloorplanDoc::default();
    plan::add_wall(&mut doc, p(0.0, 0.0), p(length, 0.0), 0.2, 2.7).unwrap();
    doc
}

fn door() -> OpeningSize {
    plan::standard_opening(OpeningKind::Door)
}

fn window() -> OpeningSize {
    plan::standard_opening(OpeningKind::Window)
}

fn raw_wall(id: &str, a: (f32, f32), b: (f32, f32)) -> FloorplanWall {
    FloorplanWall { id: id.into(), a: pt(a.0, a.1), b: pt(b.0, b.1), thickness_m: 0.2, height_m: 2.7 }
}

fn doc_of_walls(walls: &[((f32, f32), (f32, f32))]) -> FloorplanDoc {
    let mut doc = FloorplanDoc::default();
    for (i, (a, b)) in walls.iter().enumerate() {
        doc.walls.push(raw_wall(&format!("wall-{}", i + 1), *a, *b));
    }
    doc
}

fn no_hidden() -> BTreeSet<String> {
    BTreeSet::new()
}

fn hidden(layers: &[&str]) -> BTreeSet<String> {
    layers.iter().map(|l| (*l).to_owned()).collect()
}

/// Small deterministic generator for the invariant loops.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform in `0 .. 1`.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, probability: f32) -> bool {
        self.unit() < probability
    }
}

// ---------------------------------------------------------------------------
// Document model
// ---------------------------------------------------------------------------

#[test]
fn old_documents_still_load_and_new_ones_round_trip() {
    // A file written before openings, dimensions, roads and fixtures existed.
    let old = r#"{
        "title": "Casa",
        "snap_grid_m": 0.25,
        "walls": [{ "id": "w1", "a": { "x": 0.0, "y": 0.0 }, "b": { "x": 4.0, "y": 0.0 }, "thickness_m": 0.15, "height_m": 2.7 }],
        "rooms": [{ "id": "r1", "label": "Sala", "origin": { "x": 0.0, "y": 0.0 }, "width_m": 4.0, "depth_m": 3.0 }]
    }"#;
    let doc: FloorplanDoc = serde_json::from_str(old).unwrap();
    assert_eq!(doc.title, "Casa");
    assert_eq!(doc.walls.len(), 1);
    assert_eq!(doc.rooms[0].area_m2(), 12.0);
    assert_eq!(doc.rooms[0].perimeter_m(), 14.0);
    assert_eq!(doc.total_area_m2(), 12.0);
    assert!(doc.layers.is_empty() && doc.openings.is_empty() && doc.dimensions.is_empty() && doc.roads.is_empty() && doc.fixtures.is_empty());

    // The standard layers are added once.
    let mut doc = doc;
    assert_eq!(plan::ensure_layers(&mut doc), 6);
    assert_eq!(doc.layers, ["walls", "rooms", "roads", "openings", "fixtures", "dimensions"]);
    assert_eq!(plan::ensure_layers(&mut doc), 0);
    assert_eq!(FloorplanDoc::default().layers, doc.layers);

    // An opening written with only its required fields gets the defaults of a door.
    let opening: FloorplanOpening = serde_json::from_str(r#"{ "id": "o1", "wall_id": "w1", "offset_m": 1.0, "width_m": 0.9 }"#).unwrap();
    assert_eq!(
        opening,
        FloorplanOpening { id: "o1".into(), wall_id: "w1".into(), kind: OpeningKind::Door, offset_m: 1.0, width_m: 0.9, height_m: 2.1, sill_m: 0.0, hinge_at_end: false, swing_right: false }
    );
    let glazed: FloorplanOpening = serde_json::from_str(r#"{ "id": "o2", "wall_id": "w1", "kind": "window", "offset_m": 2.0, "width_m": 1.2, "height_m": 1.2, "sill_m": 0.9 }"#).unwrap();
    assert_eq!(glazed.kind, OpeningKind::Window);

    // A document with one of everything survives JSON unchanged.
    let mut full = rectangle();
    plan::add_room(&mut full, "Sala", p(0.0, 0.0), 4.0, 3.0).unwrap();
    plan::add_opening(&mut full, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    plan::add_opening(&mut full, "wall-3", OpeningKind::Window, 1.0, window()).unwrap();
    plan::add_dimension(&mut full, p(0.0, 0.0), p(4.0, 0.0), -0.6).unwrap();
    plan::add_road(&mut full, &[p(-5.0, -4.0), p(9.0, -4.0)], 6.0).unwrap();
    plan::add_fixture(&mut full, "bed_double", p(1.0, 1.5), 90.0).unwrap();
    let json = serde_json::to_string(&full).unwrap();
    assert_eq!(serde_json::from_str::<FloorplanDoc>(&json).unwrap(), full);
    assert!(json.contains(r#""kind":"window""#));
}

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

#[test]
fn ids_count_up_and_never_repeat_a_live_one() {
    let mut doc = FloorplanDoc::default();
    assert_eq!(plan::next_id(&doc, "wall"), "wall-1");
    let a = plan::add_wall(&mut doc, p(0.0, 0.0), p(1.0, 0.0), 0.2, 2.7).unwrap();
    let b = plan::add_wall(&mut doc, p(1.0, 0.0), p(2.0, 0.0), 0.2, 2.7).unwrap();
    let c = plan::add_wall(&mut doc, p(2.0, 0.0), p(3.0, 0.0), 0.2, 2.7).unwrap();
    assert_eq!([a.as_str(), b.as_str(), c.as_str()], ["wall-1", "wall-2", "wall-3"]);

    // A hole in the numbering is not filled: the next id is past the largest one alive.
    plan::delete_wall(&mut doc, "wall-2").unwrap();
    assert_eq!(plan::add_wall(&mut doc, p(5.0, 0.0), p(6.0, 0.0), 0.2, 2.7).unwrap(), "wall-4");

    // Ids are unique across the lists, and odd ids do not confuse the counter.
    doc.rooms.push(FloorplanRoom { id: "wall-9".into(), label: String::new(), origin: pt(0.0, 0.0), width_m: 1.0, depth_m: 1.0 });
    doc.walls.push(raw_wall("wall-x", (0.0, 5.0), (1.0, 5.0)));
    doc.walls.push(raw_wall("wall-", (0.0, 6.0), (1.0, 6.0)));
    doc.walls.push(raw_wall("wallpaper-40", (0.0, 7.0), (1.0, 7.0)));
    doc.walls.push(raw_wall("wall--3", (0.0, 8.0), (1.0, 8.0)));
    assert_eq!(plan::next_id(&doc, "wall"), "wall-10");
    assert_eq!(plan::next_id(&doc, "room"), "room-1");

    // Numbers too large to count past fall back to the first free one.
    doc.walls.push(raw_wall("wall-18446744073709551615", (0.0, 9.0), (1.0, 9.0)));
    assert_eq!(plan::next_id(&doc, "wall"), "wall-2");
    doc.walls.push(raw_wall("wall-2", (0.0, 10.0), (1.0, 10.0)));
    doc.walls.push(raw_wall("wall-99999999999999999999999999", (0.0, 11.0), (1.0, 11.0)));
    assert_eq!(plan::next_id(&doc, "wall"), "wall-5");

    // Whatever happens, a new id is never one that is in use.
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    let mut doc = FloorplanDoc::default();
    for step in 0..400 {
        if !doc.walls.is_empty() && rng.chance(0.4) {
            let victim = doc.walls[rng.below(doc.walls.len())].id.clone();
            plan::delete_wall(&mut doc, &victim).unwrap();
        } else {
            let y = step as f32;
            let id = match rng.below(3) {
                0 => plan::add_wall(&mut doc, p(0.0, y), p(1.0, y), 0.2, 2.7).unwrap(),
                1 => plan::add_room(&mut doc, "r", p(0.0, y), 1.0, 1.0).unwrap(),
                _ => plan::add_dimension(&mut doc, p(0.0, y), p(1.0, y), 0.3).unwrap(),
            };
            let live = doc.walls.iter().map(|w| &w.id).chain(doc.rooms.iter().map(|r| &r.id)).chain(doc.dimensions.iter().map(|d| &d.id));
            assert_eq!(live.filter(|other| **other == id).count(), 1, "id `{id}` is in use twice");
        }
    }
}

// ---------------------------------------------------------------------------
// Walls
// ---------------------------------------------------------------------------

#[test]
fn add_wall_stores_what_it_is_given_and_refuses_bad_input() {
    let mut doc = FloorplanDoc::default();
    let id = plan::add_wall(&mut doc, p(1.0, 2.0), p(4.0, 6.0), 0.15, 2.7).unwrap();
    assert_eq!(doc.walls, [FloorplanWall { id: id.clone(), a: pt(1.0, 2.0), b: pt(4.0, 6.0), thickness_m: 0.15, height_m: 2.7 }]);
    assert_close(plan::wall_length(&doc.walls[0]), 5.0);
    assert_vec(plan::wall_direction(&doc.walls[0]), p(0.6, 0.8));
    assert_eq!(plan::wall_segment(&doc.walls[0]), Segment2::new(p(1.0, 2.0), p(4.0, 6.0)));
    assert_eq!(plan::wall_end(&doc.walls[0], WallEnd::A), p(1.0, 2.0));
    assert_eq!(plan::wall_end(&doc.walls[0], WallEnd::B), p(4.0, 6.0));

    // A thinner or lower wall than the editor draws is raised to the minimum.
    let thin = plan::add_wall(&mut doc, p(0.0, 0.0), p(1.0, 0.0), 0.01, 0.05).unwrap();
    let thin = plan::find_wall(&doc, &thin).unwrap();
    assert_eq!((thin.thickness_m, thin.height_m), (plan::MIN_WALL_THICKNESS_M, plan::MIN_WALL_HEIGHT_M));

    let before = doc.clone();
    let cases: [(Vec2, Vec2, f32, f32, PlanError); 9] = [
        (p(f32::NAN, 0.0), p(1.0, 0.0), 0.2, 2.7, PlanError::NotFinite("a")),
        (p(0.0, 0.0), p(1.0, f32::INFINITY), 0.2, 2.7, PlanError::NotFinite("b")),
        (p(2.0e6, 0.0), p(1.0, 0.0), 0.2, 2.7, PlanError::OutOfRange("a")),
        (p(0.0, 0.0), p(0.0, 0.0), 0.2, 2.7, PlanError::TooShort),
        (p(0.0, 0.0), p(0.01, 0.0), 0.2, 2.7, PlanError::TooShort),
        (p(0.0, 0.0), p(1.0, 0.0), 0.0, 2.7, PlanError::NonPositive("thickness_m")),
        (p(0.0, 0.0), p(1.0, 0.0), 0.2, -1.0, PlanError::NonPositive("height_m")),
        (p(0.0, 0.0), p(1.0, 0.0), f32::NAN, 2.7, PlanError::NotFinite("thickness_m")),
        (p(0.0, 0.0), p(1.0, 0.0), 0.2, 3.0e6, PlanError::OutOfRange("height_m")),
    ];
    for (a, b, thickness, height, error) in cases {
        assert_eq!(plan::add_wall(&mut doc, a, b, thickness, height), Err(error));
        assert_eq!(doc, before);
    }

    plan::set_wall_size(&mut doc, &id, 0.3, 3.2).unwrap();
    assert_eq!((doc.walls[0].thickness_m, doc.walls[0].height_m), (0.3, 3.2));
    assert_eq!(plan::set_wall_size(&mut doc, "nope", 0.3, 3.2), Err(PlanError::NotFound("nope".into())));
    assert_eq!(plan::set_wall_size(&mut doc, &id, -0.3, 3.2), Err(PlanError::NonPositive("thickness_m")));
}

#[test]
fn wall_chain_draws_one_wall_per_side() {
    // Open chain.
    let mut doc = FloorplanDoc::default();
    let ids = plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 3.0)], false, 0.2, 2.7).unwrap();
    assert_eq!(ids, ["wall-1", "wall-2"]);
    assert_eq!(ends(&doc, "wall-1"), ((0.0, 0.0), (4.0, 0.0)));
    assert_eq!(ends(&doc, "wall-2"), ((4.0, 0.0), (4.0, 3.0)));

    // Closed chain: the last wall returns to the first point.
    let doc = rectangle();
    assert_eq!(ends(&doc, "wall-1"), ((0.0, 0.0), (4.0, 0.0)));
    assert_eq!(ends(&doc, "wall-2"), ((4.0, 0.0), (4.0, 3.0)));
    assert_eq!(ends(&doc, "wall-3"), ((4.0, 3.0), (0.0, 3.0)));
    assert_eq!(ends(&doc, "wall-4"), ((0.0, 3.0), (0.0, 0.0)));
    assert!(doc.walls.iter().all(|w| w.thickness_m == 0.2 && w.height_m == 2.7));

    // A double click repeats a point, and a closed chain may repeat its first point at the end.
    let mut doc = FloorplanDoc::default();
    let ids = plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 0.0), p(4.0, 3.0), p(0.0, 0.0), p(0.0, 0.005)], true, 0.2, 2.7).unwrap();
    assert_eq!(ids.len(), 3);
    assert_eq!(ends(&doc, "wall-3"), ((4.0, 3.0), (0.0, 0.0)));

    // Two points cannot close: one wall.
    let mut doc = FloorplanDoc::default();
    assert_eq!(plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(4.0, 0.0)], true, 0.2, 2.7).unwrap().len(), 1);

    let before = doc.clone();
    assert_eq!(plan::add_wall_chain(&mut doc, &[], false, 0.2, 2.7), Err(PlanError::TooFewPoints));
    assert_eq!(plan::add_wall_chain(&mut doc, &[p(1.0, 1.0), p(1.0, 1.0)], false, 0.2, 2.7), Err(PlanError::TooFewPoints));
    assert_eq!(plan::add_wall_chain(&mut doc, &[p(1.0, 1.0), p(f32::NAN, 1.0)], false, 0.2, 2.7), Err(PlanError::NotFinite("points")));
    assert_eq!(plan::add_wall_chain(&mut doc, &[p(1.0, 1.0), p(2.0, 1.0)], false, 0.2, 0.0), Err(PlanError::NonPositive("height_m")));
    assert_eq!(doc, before);
}

#[test]
fn deleting_a_wall_deletes_its_openings() {
    let mut doc = rectangle();
    let d1 = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.5, door()).unwrap();
    let w1 = plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 2.0, window()).unwrap();
    let d2 = plan::add_opening(&mut doc, "wall-2", OpeningKind::Door, 1.0, door()).unwrap();
    assert_eq!(plan::delete_wall(&mut doc, "wall-1").unwrap(), [d1, w1]);
    assert_eq!(doc.walls.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["wall-2", "wall-3", "wall-4"]);
    assert_eq!(doc.openings.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), [d2.as_str()]);
    assert_eq!(plan::delete_wall(&mut doc, "wall-1"), Err(PlanError::NotFound("wall-1".into())));
    assert!(plan::validate(&doc).is_empty());
}

#[test]
fn moving_a_wall_stretches_the_walls_joined_to_it() {
    // Alone: only the wall moves and the corners open.
    let mut doc = rectangle();
    assert_eq!(plan::move_wall(&mut doc, "wall-1", p(0.0, -1.0), false).unwrap(), ["wall-1"]);
    assert_eq!(ends(&doc, "wall-1"), ((0.0, -1.0), (4.0, -1.0)));
    assert_eq!(ends(&doc, "wall-2"), ((4.0, 0.0), (4.0, 3.0)));
    assert_eq!(ends(&doc, "wall-4"), ((0.0, 3.0), (0.0, 0.0)));

    // Joined: the side walls follow with the end that touches it.
    let mut doc = rectangle();
    let on_right = plan::add_opening(&mut doc, "wall-2", OpeningKind::Door, 1.0, door()).unwrap();
    let on_left = plan::add_opening(&mut doc, "wall-4", OpeningKind::Door, 1.0, door()).unwrap();
    let right_before = plan::opening_span(plan::find_wall(&doc, "wall-2").unwrap(), plan::find_opening(&doc, &on_right).unwrap());
    let left_before = plan::opening_span(plan::find_wall(&doc, "wall-4").unwrap(), plan::find_opening(&doc, &on_left).unwrap());
    assert_eq!(plan::move_wall(&mut doc, "wall-1", p(0.0, -1.0), true).unwrap(), ["wall-1", "wall-2", "wall-4"]);
    assert_eq!(ends(&doc, "wall-1"), ((0.0, -1.0), (4.0, -1.0)));
    assert_eq!(ends(&doc, "wall-2"), ((4.0, -1.0), (4.0, 3.0)));
    assert_eq!(ends(&doc, "wall-3"), ((4.0, 3.0), (0.0, 3.0)));
    assert_eq!(ends(&doc, "wall-4"), ((0.0, 3.0), (0.0, -1.0)));
    // The openings stay where they are in the plan: the one whose wall grew at `a` gets a larger offset.
    assert_close(offset_of(&doc, &on_right), 2.0);
    assert_close(offset_of(&doc, &on_left), 1.0);
    let right_after = plan::opening_span(plan::find_wall(&doc, "wall-2").unwrap(), plan::find_opening(&doc, &on_right).unwrap());
    let left_after = plan::opening_span(plan::find_wall(&doc, "wall-4").unwrap(), plan::find_opening(&doc, &on_left).unwrap());
    assert_vec(right_after.0, right_before.0);
    assert_vec(right_after.1, right_before.1);
    assert_vec(left_after.0, left_before.0);
    assert_vec(left_after.1, left_before.1);
    assert_eq!(plan::detect_rooms(&doc).len(), 1);
    assert_close(plan::detect_rooms(&doc)[0].area_m2, 16.0);

    // A partition that ends on the wall (a T-junction) follows too.
    let mut doc = rectangle();
    let partition = plan::add_wall(&mut doc, p(2.0, 0.0), p(2.0, 3.0), 0.1, 2.7).unwrap();
    plan::move_wall(&mut doc, "wall-1", p(0.0, -0.5), true).unwrap();
    assert_eq!(ends(&doc, &partition), ((2.0, -0.5), (2.0, 3.0)));

    // Nothing moves when a joined wall would vanish, or when the input is bad.
    let mut doc = rectangle();
    let before = doc.clone();
    assert_eq!(plan::move_wall(&mut doc, "wall-1", p(0.0, 3.0), true), Err(PlanError::TooShort));
    assert_eq!(plan::move_wall(&mut doc, "wall-1", p(f32::NAN, 0.0), true), Err(PlanError::NotFinite("delta")));
    assert_eq!(plan::move_wall(&mut doc, "wall-1", p(3.0e6, 0.0), true), Err(PlanError::OutOfRange("delta")));
    assert_eq!(plan::move_wall(&mut doc, "wall-7", p(1.0, 0.0), true), Err(PlanError::NotFound("wall-7".into())));
    assert_eq!(doc, before);
    // A move by nothing changes nothing and says so.
    assert_eq!(plan::move_wall(&mut doc, "wall-1", p(0.0, 0.0), true).unwrap(), Vec::<String>::new());
}

#[test]
fn dragging_an_endpoint_takes_the_joined_endpoints_along() {
    // The corner (4, 3) is the end of wall-2 and the start of wall-3.
    let mut doc = rectangle();
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-2", WallEnd::B, p(5.0, 3.5), true).unwrap(), ["wall-2", "wall-3"]);
    assert_eq!(ends(&doc, "wall-1"), ((0.0, 0.0), (4.0, 0.0)));
    assert_eq!(ends(&doc, "wall-2"), ((4.0, 0.0), (5.0, 3.5)));
    assert_eq!(ends(&doc, "wall-3"), ((5.0, 3.5), (0.0, 3.0)));
    assert_eq!(ends(&doc, "wall-4"), ((0.0, 3.0), (0.0, 0.0)));

    // Without following, the corner opens.
    let mut doc = rectangle();
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-2", WallEnd::B, p(5.0, 3.5), false).unwrap(), ["wall-2"]);
    assert_eq!(ends(&doc, "wall-3"), ((4.0, 3.0), (0.0, 3.0)));

    // Dragging end A works the same, and three walls on one joint all follow.
    let mut doc = rectangle();
    let spur = plan::add_wall(&mut doc, p(0.0, 0.0), p(-2.0, -2.0), 0.2, 2.7).unwrap();
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-1", WallEnd::A, p(-1.0, 0.5), true).unwrap(), ["wall-1", "wall-4", spur.as_str()]);
    assert_eq!(ends(&doc, "wall-1"), ((-1.0, 0.5), (4.0, 0.0)));
    assert_eq!(ends(&doc, "wall-4"), ((0.0, 3.0), (-1.0, 0.5)));
    assert_eq!(ends(&doc, &spur), ((-1.0, 0.5), (-2.0, -2.0)));

    // Endpoints within the join epsilon are one joint; a centimetre and a half away is not.
    let mut doc = doc_of_walls(&[((0.0, 0.0), (4.0, 0.0)), ((4.006, 0.006), (4.0, 3.0)), ((4.015, 0.0), (8.0, 0.0))]);
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-1", WallEnd::B, p(4.5, -1.0), true).unwrap(), ["wall-1", "wall-2"]);
    assert_eq!(ends(&doc, "wall-2"), ((4.5, -1.0), (4.0, 3.0)));
    assert_eq!(ends(&doc, "wall-3"), ((4.015, 0.0), (8.0, 0.0)));

    // Refused edits leave the document alone.
    let mut doc = rectangle();
    let before = doc.clone();
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-2", WallEnd::B, p(4.0, 0.0), true), Err(PlanError::TooShort));
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-2", WallEnd::B, p(0.0, 3.0), true), Err(PlanError::TooShort));
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-2", WallEnd::B, p(f32::NAN, 0.0), true), Err(PlanError::NotFinite("to")));
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-9", WallEnd::B, p(1.0, 1.0), true), Err(PlanError::NotFound("wall-9".into())));
    assert_eq!(doc, before);

    // A random drag of any corner keeps the four walls closed.
    let mut rng = XorShift(0xD1B5_4A32_D192_ED03);
    let mut doc = rectangle();
    for _ in 0..300 {
        let wall = format!("wall-{}", 1 + rng.below(4));
        let end = if rng.chance(0.5) { WallEnd::A } else { WallEnd::B };
        let to = p(rng.range(-20.0, 20.0), rng.range(-20.0, 20.0));
        let before = doc.clone();
        match plan::move_wall_endpoint(&mut doc, &wall, end, to, true) {
            Ok(changed) => {
                assert_eq!(changed.len(), 2, "a corner belongs to two walls");
                assert_eq!(changed[0], wall);
            }
            Err(error) => {
                assert_eq!(error, PlanError::TooShort);
                assert_eq!(doc, before);
            }
        }
        for i in 0..4 {
            assert_eq!(doc.walls[i].b, doc.walls[(i + 1) % 4].a, "the chain is still closed");
            assert!(plan::wall_length(&doc.walls[i]) >= plan::MIN_LENGTH_M);
        }
    }
}

#[test]
fn openings_follow_a_wall_that_changes_length() {
    // The wall gets shorter at `b`: the opening is pushed inwards.
    let mut doc = single_wall(4.0);
    let o = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 3.0, door()).unwrap();
    plan::move_wall_endpoint(&mut doc, "wall-1", WallEnd::B, p(3.5, 0.0), true).unwrap();
    assert_close(offset_of(&doc, &o), 2.6);

    // The wall gets shorter at `a`: the opening keeps its place in the plan.
    let mut doc = single_wall(4.0);
    let o = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 3.0, door()).unwrap();
    plan::move_wall_endpoint(&mut doc, "wall-1", WallEnd::A, p(1.0, 0.0), true).unwrap();
    assert_close(offset_of(&doc, &o), 2.0);
    let (start, end) = plan::opening_span(&doc.walls[0], &doc.openings[0]);
    assert_vec(start, p(3.0, 0.0));
    assert_vec(end, p(3.9, 0.0));

    // Two openings are packed against each other, in their order.
    let mut doc = single_wall(4.0);
    let first = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.5, door()).unwrap();
    let second = plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 2.0, window()).unwrap();
    plan::move_wall_endpoint(&mut doc, "wall-1", WallEnd::B, p(2.5, 0.0), true).unwrap();
    assert_close(offset_of(&doc, &first), 0.4);
    assert_close(offset_of(&doc, &second), 1.3);
    assert!(plan::validate(&doc).is_empty());

    // Too short for what it carries: refused, nothing changes.
    let before = doc.clone();
    assert_eq!(plan::move_wall_endpoint(&mut doc, "wall-1", WallEnd::B, p(2.0, 0.0), true), Err(PlanError::WallTooShortForOpenings("wall-1".into())));
    assert_eq!(plan::set_wall_length(&mut doc, "wall-1", 1.0), Err(PlanError::WallTooShortForOpenings("wall-1".into())));
    assert_eq!(doc, before);

    // Turning the wall without changing its length leaves the offsets alone.
    let mut doc = single_wall(4.0);
    let o = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 3.0, door()).unwrap();
    plan::move_wall_endpoint(&mut doc, "wall-1", WallEnd::B, p(0.0, 4.0), true).unwrap();
    assert_close(offset_of(&doc, &o), 3.0);
    let (start, end) = plan::opening_span(&doc.walls[0], &doc.openings[0]);
    assert_vec(start, p(0.0, 3.0));
    assert_vec(end, p(0.0, 3.9));
}

#[test]
fn set_wall_length_keeps_a_and_the_direction() {
    let mut doc = rectangle();
    assert_eq!(plan::set_wall_length(&mut doc, "wall-1", 5.0).unwrap(), ["wall-1", "wall-2"]);
    assert_eq!(ends(&doc, "wall-1"), ((0.0, 0.0), (5.0, 0.0)));
    assert_eq!(ends(&doc, "wall-2"), ((5.0, 0.0), (4.0, 3.0)));

    // A diagonal wall of length 5 becomes one of length 10 on the same line.
    let mut doc = FloorplanDoc::default();
    let id = plan::add_wall(&mut doc, p(1.0, 1.0), p(4.0, 5.0), 0.2, 2.7).unwrap();
    plan::set_wall_length(&mut doc, &id, 10.0).unwrap();
    assert_eq!(doc.walls[0].a, pt(1.0, 1.0));
    assert_vec(plan::wall_end(&doc.walls[0], WallEnd::B), p(7.0, 9.0));
    assert_close(plan::wall_length(&doc.walls[0]), 10.0);
    plan::set_wall_length(&mut doc, &id, 2.5).unwrap();
    assert_vec(plan::wall_end(&doc.walls[0], WallEnd::B), p(2.5, 3.0));

    let before = doc.clone();
    assert_eq!(plan::set_wall_length(&mut doc, &id, 0.0), Err(PlanError::NonPositive("length_m")));
    assert_eq!(plan::set_wall_length(&mut doc, &id, 0.001), Err(PlanError::TooShort));
    assert_eq!(plan::set_wall_length(&mut doc, &id, f32::NAN), Err(PlanError::NotFinite("length_m")));
    assert_eq!(plan::set_wall_length(&mut doc, "wall-5", 2.0), Err(PlanError::NotFound("wall-5".into())));
    assert_eq!(doc, before);
}

#[test]
fn splitting_a_wall_hands_the_openings_beyond_the_cut_to_the_new_half() {
    let mut doc = single_wall(4.0);
    plan::add_wall(&mut doc, p(4.0, 0.0), p(4.0, 3.0), 0.2, 2.7).unwrap();
    let near = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.5, door()).unwrap();
    let far = plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 2.5, OpeningSize { width_m: 1.0, height_m: 1.2, sill_m: 0.9 }).unwrap();
    let span_near = plan::opening_span(&doc.walls[0], &doc.openings[0]);
    let span_far = plan::opening_span(&doc.walls[0], &doc.openings[1]);

    // The split point is the point of the centre-line nearest to the click.
    let split = plan::split_wall(&mut doc, "wall-1", p(2.0, 0.7)).unwrap();
    assert_eq!(split.new_wall_id, "wall-3");
    assert_eq!(split.point, p(2.0, 0.0));
    assert_eq!(split.moved_openings, [far.clone()]);
    // The new half sits right after the old one and has its size.
    assert_eq!(doc.walls.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["wall-1", "wall-3", "wall-2"]);
    assert_eq!(ends(&doc, "wall-1"), ((0.0, 0.0), (2.0, 0.0)));
    assert_eq!(ends(&doc, "wall-3"), ((2.0, 0.0), (4.0, 0.0)));
    assert_eq!((doc.walls[1].thickness_m, doc.walls[1].height_m), (0.2, 2.7));

    let near_opening = plan::find_opening(&doc, &near).unwrap();
    let far_opening = plan::find_opening(&doc, &far).unwrap();
    assert_eq!((near_opening.wall_id.as_str(), near_opening.offset_m), ("wall-1", 0.5));
    assert_eq!(far_opening.wall_id, "wall-3");
    assert_close(far_opening.offset_m, 0.5);
    // Neither opening moved in the plan.
    let after_near = plan::opening_span(plan::find_wall(&doc, "wall-1").unwrap(), near_opening);
    let after_far = plan::opening_span(plan::find_wall(&doc, "wall-3").unwrap(), far_opening);
    assert_vec(after_near.0, span_near.0);
    assert_vec(after_near.1, span_near.1);
    assert_vec(after_far.0, span_far.0);
    assert_vec(after_far.1, span_far.1);
    assert!(plan::validate(&doc).is_empty());

    // Refused: inside an opening, at an end, beyond an end, bad input.
    let before = doc.clone();
    assert_eq!(plan::split_wall(&mut doc, "wall-1", p(1.0, 0.0)), Err(PlanError::SplitInsideOpening(near.clone())));
    assert_eq!(plan::split_wall(&mut doc, "wall-1", p(0.005, 0.0)), Err(PlanError::TooShort));
    assert_eq!(plan::split_wall(&mut doc, "wall-1", p(-5.0, 3.0)), Err(PlanError::TooShort));
    assert_eq!(plan::split_wall(&mut doc, "wall-1", p(9.0, 0.0)), Err(PlanError::TooShort));
    assert_eq!(plan::split_wall(&mut doc, "wall-1", p(f32::NAN, 0.0)), Err(PlanError::NotFinite("at")));
    assert_eq!(plan::split_wall(&mut doc, "wall-8", p(1.0, 0.0)), Err(PlanError::NotFound("wall-8".into())));
    assert_eq!(doc, before);

    // A cut exactly at the edge of an opening is fine: the opening stays whole on its side.
    let split = plan::split_wall(&mut doc, "wall-1", p(1.4, 0.0)).unwrap();
    assert_eq!(split.moved_openings, Vec::<String>::new());
    assert_close(offset_of(&doc, &near), 0.5);
    let split = plan::split_wall(&mut doc, "wall-1", p(0.5, 0.0)).unwrap();
    assert_eq!(split.moved_openings, [near.clone()]);
    assert_close(offset_of(&doc, &near), 0.0);
    assert!(plan::validate(&doc).is_empty());

    // A diagonal wall splits on its own line.
    let mut doc = FloorplanDoc::default();
    let id = plan::add_wall(&mut doc, p(0.0, 0.0), p(6.0, 8.0), 0.2, 2.7).unwrap();
    let split = plan::split_wall(&mut doc, &id, p(3.0, 4.0)).unwrap();
    assert_vec(split.point, p(3.0, 4.0));
    assert_close(plan::wall_length(&doc.walls[0]), 5.0);
    assert_close(plan::wall_length(&doc.walls[1]), 5.0);
}

#[test]
fn a_room_rectangle_becomes_four_walls() {
    let mut doc = FloorplanDoc::default();
    let room = plan::add_room(&mut doc, "Sala", p(1.0, 1.0), 4.0, 3.0).unwrap();
    let ids = plan::room_to_walls(&mut doc, &room, 0.15, 2.7).unwrap();
    assert_eq!(ids, ["wall-1", "wall-2", "wall-3", "wall-4"]);
    // Counter-clockwise from the origin: bottom, right, top, left.
    assert_eq!(ends(&doc, "wall-1"), ((1.0, 1.0), (5.0, 1.0)));
    assert_eq!(ends(&doc, "wall-2"), ((5.0, 1.0), (5.0, 4.0)));
    assert_eq!(ends(&doc, "wall-3"), ((5.0, 4.0), (1.0, 4.0)));
    assert_eq!(ends(&doc, "wall-4"), ((1.0, 4.0), (1.0, 1.0)));
    assert!(doc.walls.iter().all(|w| w.thickness_m == 0.15 && w.height_m == 2.7));
    assert_eq!(doc.rooms.len(), 1, "the room stays: it carries the label");

    // A neighbour that shares the whole right side reuses that wall.
    let neighbour = plan::add_room(&mut doc, "Cozinha", p(5.0, 1.0), 2.0, 3.0).unwrap();
    let ids = plan::room_to_walls(&mut doc, &neighbour, 0.15, 2.7).unwrap();
    assert_eq!(ids, ["wall-5", "wall-6", "wall-7"]);
    assert_eq!(ends(&doc, "wall-5"), ((5.0, 1.0), (7.0, 1.0)));
    assert_eq!(ends(&doc, "wall-6"), ((7.0, 1.0), (7.0, 4.0)));
    assert_eq!(ends(&doc, "wall-7"), ((7.0, 4.0), (5.0, 4.0)));
    // Doing it again builds nothing.
    assert_eq!(plan::room_to_walls(&mut doc, &neighbour, 0.15, 2.7).unwrap(), Vec::<String>::new());
    assert!(plan::validate(&doc).is_empty());

    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 2);
    assert_close(rooms[0].area_m2, 12.0);
    assert_close(rooms[1].area_m2, 6.0);

    assert_eq!(plan::room_to_walls(&mut doc, "room-9", 0.15, 2.7), Err(PlanError::NotFound("room-9".into())));
    assert_eq!(plan::room_to_walls(&mut doc, &room, 0.0, 2.7), Err(PlanError::NonPositive("thickness_m")));
}

// ---------------------------------------------------------------------------
// Rooms
// ---------------------------------------------------------------------------

#[test]
fn rooms_are_added_moved_resized_renamed_and_deleted() {
    let mut doc = FloorplanDoc::default();
    let id = plan::add_room(&mut doc, "Sala", p(1.0, 2.0), 4.0, 3.0).unwrap();
    assert_eq!(doc.rooms, [FloorplanRoom { id: "room-1".into(), label: "Sala".into(), origin: pt(1.0, 2.0), width_m: 4.0, depth_m: 3.0 }]);
    assert_eq!(plan::room_rect(&doc.rooms[0]), Rect2 { min: p(1.0, 2.0), max: p(5.0, 5.0) });

    // A drag gives two opposite corners in any order.
    let dragged = plan::add_room_between(&mut doc, "Quarto", p(9.0, 4.0), p(6.0, 1.5)).unwrap();
    let room = plan::find_room(&doc, &dragged).unwrap();
    assert_eq!((room.origin, room.width_m, room.depth_m), (pt(6.0, 1.5), 3.0, 2.5));

    plan::move_room(&mut doc, &id, p(-1.0, 0.5)).unwrap();
    assert_eq!(doc.rooms[0].origin, pt(0.0, 2.5));
    plan::resize_room(&mut doc, &id, 5.0, 2.0).unwrap();
    assert_eq!((doc.rooms[0].origin, doc.rooms[0].width_m, doc.rooms[0].depth_m), (pt(0.0, 2.5), 5.0, 2.0));
    // A resize handle of the view gives a rectangle, possibly turned inside out.
    plan::set_room_rect(&mut doc, &id, Rect2 { min: p(3.0, 4.0), max: p(-1.0, 1.0) }).unwrap();
    assert_eq!((doc.rooms[0].origin, doc.rooms[0].width_m, doc.rooms[0].depth_m), (pt(-1.0, 1.0), 4.0, 3.0));
    plan::rename_room(&mut doc, &id, "Sala de estar").unwrap();
    assert_eq!(doc.rooms[0].label, "Sala de estar");

    // Areas and perimeters, per room and in total.
    let metrics = plan::metrics(&doc);
    assert_eq!(metrics.rooms.len(), 2);
    assert_eq!((metrics.rooms[0].id.as_str(), metrics.rooms[0].label.as_str(), metrics.rooms[0].area_m2, metrics.rooms[0].perimeter_m), ("room-1", "Sala de estar", 12.0, 14.0));
    assert_eq!((metrics.rooms[1].area_m2, metrics.rooms[1].perimeter_m), (7.5, 11.0));
    assert_eq!((metrics.total_area_m2, metrics.total_perimeter_m), (19.5, 25.0));
    assert_eq!(doc.total_area_m2(), 19.5);
    let label = plan::room_label(&doc.rooms[0]);
    assert_eq!((label.position, label.angle_deg, label.text.as_str()), (p(1.0, 2.5), 0.0, "Sala de estar 12.00 m²"));

    let before = doc.clone();
    assert_eq!(plan::add_room(&mut doc, "x", p(0.0, 0.0), 0.0, 3.0), Err(PlanError::NonPositive("width_m")));
    assert_eq!(plan::add_room(&mut doc, "x", p(0.0, 0.0), 3.0, -2.0), Err(PlanError::NonPositive("depth_m")));
    assert_eq!(plan::add_room(&mut doc, "x", p(0.0, 0.0), 0.01, 3.0), Err(PlanError::TooShort));
    assert_eq!(plan::add_room(&mut doc, "x", p(f32::NAN, 0.0), 1.0, 3.0), Err(PlanError::NotFinite("origin")));
    assert_eq!(plan::add_room_between(&mut doc, "x", p(1.0, 1.0), p(1.0, 5.0)), Err(PlanError::NonPositive("width_m")));
    assert_eq!(plan::move_room(&mut doc, &id, p(f32::INFINITY, 0.0)), Err(PlanError::NotFinite("delta")));
    assert_eq!(plan::move_room(&mut doc, "room-9", p(1.0, 0.0)), Err(PlanError::NotFound("room-9".into())));
    assert_eq!(plan::resize_room(&mut doc, &id, f32::NAN, 1.0), Err(PlanError::NotFinite("width_m")));
    assert_eq!(plan::set_room_rect(&mut doc, &id, Rect2 { min: p(0.0, 0.0), max: p(0.0, 2.0) }), Err(PlanError::NonPositive("rect")));
    assert_eq!(plan::rename_room(&mut doc, "room-9", "x"), Err(PlanError::NotFound("room-9".into())));
    assert_eq!(doc, before);

    let removed = plan::delete_room(&mut doc, &id).unwrap();
    assert_eq!(removed.label, "Sala de estar");
    assert_eq!(doc.rooms.len(), 1);
    assert_eq!(plan::delete_room(&mut doc, &id), Err(PlanError::NotFound(id)));
}

// ---------------------------------------------------------------------------
// Openings
// ---------------------------------------------------------------------------

#[test]
fn openings_land_inside_the_wall_and_clear_of_each_other() {
    let mut doc = single_wall(4.0);
    assert_close(plan::opening_offset_at(&doc.walls[0], 0.9, p(2.0, 0.1)), 1.55);

    // Asked for before the start of the wall: clamped to the start.
    let first = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, -3.0, door()).unwrap();
    assert_eq!(
        doc.openings[0],
        FloorplanOpening { id: "opening-1".into(), wall_id: "wall-1".into(), kind: OpeningKind::Door, offset_m: 0.0, width_m: 0.9, height_m: 2.1, sill_m: 0.0, hinge_at_end: false, swing_right: false }
    );
    // Asked for beyond the end: clamped so that it ends with the wall.
    let last = plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 9.0, window()).unwrap();
    assert_close(offset_of(&doc, &last), 2.8);
    assert_eq!((doc.openings[1].kind, doc.openings[1].width_m, doc.openings[1].height_m, doc.openings[1].sill_m), (OpeningKind::Window, 1.2, 1.2, 0.9));

    // Asked for on top of the first one: it lands right beside it.
    let third = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.5, door()).unwrap();
    assert_close(offset_of(&doc, &third), 0.9);
    // What is left is the metre between 1.8 and 2.8.
    let fourth = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, door()).unwrap();
    assert_close(offset_of(&doc, &fourth), 1.8);
    // Now only ten centimetres are free: a door does not fit, a slit does.
    let before = doc.clone();
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 2.0, door()), Err(PlanError::OpeningDoesNotFit));
    assert_eq!(doc, before);
    let slit = plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 0.0, OpeningSize { width_m: 0.1, height_m: 0.5, sill_m: 1.5 }).unwrap();
    assert_close(offset_of(&doc, &slit), 2.7);
    assert!(plan::validate(&doc).is_empty());
    assert_eq!((plan::metrics(&doc).door_count, plan::metrics(&doc).window_count), (3, 2));
    let _ = first;

    // Bad input, with the document left alone.
    let before = doc.clone();
    let size = |width_m: f32, height_m: f32, sill_m: f32| OpeningSize { width_m, height_m, sill_m };
    assert_eq!(plan::add_opening(&mut doc, "wall-9", OpeningKind::Door, 0.0, door()), Err(PlanError::NotFound("wall-9".into())));
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, f32::NAN, door()), Err(PlanError::NotFinite("offset_m")));
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, size(0.0, 2.1, 0.0)), Err(PlanError::NonPositive("width_m")));
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, size(0.01, 2.1, 0.0)), Err(PlanError::TooShort));
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, size(0.9, 0.0, 0.0)), Err(PlanError::NonPositive("height_m")));
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, size(0.9, 2.1, -0.1)), Err(PlanError::Negative("sill_m")));
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, size(0.9, 2.1, f32::NAN)), Err(PlanError::NotFinite("sill_m")));
    assert_eq!(plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, size(4.5, 2.1, 0.0)), Err(PlanError::OpeningDoesNotFit));
    assert_eq!(doc, before);

    // An opening exactly as wide as its wall fits.
    let mut doc = single_wall(0.9);
    let whole = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.3, door()).unwrap();
    assert_close(offset_of(&doc, &whole), 0.0);
}

#[test]
fn moving_and_resizing_an_opening_keeps_it_in_the_wall_and_off_its_neighbours() {
    let mut doc = single_wall(6.0);
    let a = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    let b = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 3.0, door()).unwrap();

    // Free to slide.
    assert_close(plan::move_opening(&mut doc, &a, 1.7).unwrap(), 1.7);
    assert_close(offset_of(&doc, &a), 1.7);
    // Clamped at both ends of the wall.
    assert_close(plan::move_opening(&mut doc, &a, -5.0).unwrap(), 0.0);
    assert_close(plan::move_opening(&mut doc, &b, 100.0).unwrap(), 5.1);
    assert_close(plan::move_opening(&mut doc, &b, 3.0).unwrap(), 3.0);
    // Pushed against the neighbour: it stops beside it...
    assert_close(plan::move_opening(&mut doc, &a, 2.5).unwrap(), 2.1);
    // ...and jumps past it once the far side is nearer.
    assert_close(plan::move_opening(&mut doc, &a, 3.2).unwrap(), 3.9);
    assert_close(offset_of(&doc, &b), 3.0);
    assert!(plan::validate(&doc).is_empty());

    // A resize keeps the centre where there is room.
    plan::move_opening(&mut doc, &a, 1.0).unwrap();
    let wide = OpeningSize { width_m: 1.5, height_m: 2.0, sill_m: 0.1 };
    assert_close(plan::resize_opening(&mut doc, &a, wide).unwrap(), 0.7);
    let opening = plan::find_opening(&doc, &a).unwrap();
    assert_close(opening.offset_m, 0.7);
    assert_eq!((opening.width_m, opening.height_m, opening.sill_m), (1.5, 2.0, 0.1));
    // Against the end of the wall the centre gives way.
    plan::resize_opening(&mut doc, &a, door()).unwrap();
    plan::move_opening(&mut doc, &a, 0.0).unwrap();
    assert_close(plan::resize_opening(&mut doc, &a, wide).unwrap(), 0.0);
    // Against a neighbour too: 0 .. 1.5 and 3.0 .. 3.9 leave 1.5 between them.
    assert_close(plan::resize_opening(&mut doc, &b, OpeningSize { width_m: 2.4, height_m: 2.1, sill_m: 0.0 }).unwrap(), 2.25);
    assert_close(plan::resize_opening(&mut doc, &b, OpeningSize { width_m: 4.4, height_m: 2.1, sill_m: 0.0 }).unwrap(), 1.5);
    let before = doc.clone();
    assert_eq!(plan::resize_opening(&mut doc, &b, OpeningSize { width_m: 4.6, height_m: 2.1, sill_m: 0.0 }), Err(PlanError::OpeningDoesNotFit));
    assert_eq!(plan::resize_opening(&mut doc, &b, OpeningSize { width_m: -1.0, height_m: 2.1, sill_m: 0.0 }), Err(PlanError::NonPositive("width_m")));
    assert_eq!(plan::resize_opening(&mut doc, "opening-9", door()), Err(PlanError::NotFound("opening-9".into())));
    assert_eq!(plan::move_opening(&mut doc, "opening-9", 1.0), Err(PlanError::NotFound("opening-9".into())));
    assert_eq!(plan::move_opening(&mut doc, &a, f32::INFINITY), Err(PlanError::NotFinite("offset_m")));
    assert_eq!(doc, before);

    // To another wall.
    let other = plan::add_wall(&mut doc, p(0.0, 5.0), p(2.0, 5.0), 0.2, 2.7).unwrap();
    plan::resize_opening(&mut doc, &b, door()).unwrap();
    assert_close(plan::move_opening_to_wall(&mut doc, &b, &other, 1.5).unwrap(), 1.1);
    assert_eq!(plan::find_opening(&doc, &b).unwrap().wall_id, other);
    let before = doc.clone();
    assert_eq!(plan::move_opening_to_wall(&mut doc, &a, &other, 0.0), Err(PlanError::OpeningDoesNotFit));
    assert_eq!(plan::move_opening_to_wall(&mut doc, &a, "wall-9", 0.0), Err(PlanError::NotFound("wall-9".into())));
    assert_eq!(doc, before);

    let removed = plan::delete_opening(&mut doc, &a).unwrap();
    assert_eq!(removed.id, a);
    assert_eq!(doc.openings.len(), 1);
    assert_eq!(plan::delete_opening(&mut doc, &a), Err(PlanError::NotFound(a)));
}

/// Whether `[offset, offset + width]` is inside the wall and off every other opening, with no slack at all.
fn strictly_free(doc: &FloorplanDoc, skip: Option<&str>, length: f32, offset: f32, width: f32) -> bool {
    offset >= 0.0
        && offset + width <= length
        && doc.openings.iter().filter(|o| Some(o.id.as_str()) != skip).all(|o| offset + width <= o.offset_m || offset >= o.offset_m + o.width_m)
}

#[test]
fn opening_placement_is_always_legal_and_the_nearest_possible() {
    let mut rng = XorShift(0x2545_F491_4F6C_DD1D);
    for _ in 0..40 {
        let length = rng.range(1.0, 12.0);
        let mut doc = single_wall(length);
        for _ in 0..60 {
            let width = rng.range(0.3, 2.5);
            let wanted = rng.range(-2.0, length + 2.0);
            let before = doc.clone();
            // What a perfect placement could do, found by trying every half centimetre.
            let (skip, placed): (Option<String>, Result<f32, PlanError>) = match rng.below(4) {
                0 | 1 => {
                    let size = OpeningSize { width_m: width, height_m: 2.0, sill_m: 0.0 };
                    let result = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, wanted, size);
                    (None, result.map(|id| offset_of(&doc, &id)))
                }
                2 if !doc.openings.is_empty() => {
                    let id = doc.openings[rng.below(doc.openings.len())].id.clone();
                    let result = plan::move_opening(&mut doc, &id, wanted);
                    (Some(id), result)
                }
                _ if !doc.openings.is_empty() => {
                    let id = doc.openings[rng.below(doc.openings.len())].id.clone();
                    plan::delete_opening(&mut doc, &id).unwrap();
                    continue;
                }
                _ => continue,
            };
            let width = match &skip {
                Some(id) => plan::find_opening(&doc, id).unwrap().width_m,
                None => width,
            };
            match placed {
                Ok(offset) => {
                    let step = 0.005;
                    let mut x = 0.0_f32;
                    while x <= length {
                        if strictly_free(&before, skip.as_deref(), length, x, width) {
                            assert!((offset - wanted).abs() <= (x - wanted).abs() + step + 1.0e-3, "{offset} is not the nearest free place to {wanted}: {x} is free");
                        }
                        x += step;
                    }
                }
                Err(error) => {
                    assert_eq!(error, PlanError::OpeningDoesNotFit);
                    assert_eq!(doc, before);
                    let mut x = 0.0_f32;
                    while x <= length {
                        assert!(!strictly_free(&before, skip.as_deref(), length, x - 2.0e-4, width + 4.0e-4), "refused although {x} is free");
                        x += 0.005;
                    }
                }
            }
            // Whatever happened: inside the wall, no two overlap.
            for (i, o) in doc.openings.iter().enumerate() {
                assert!(o.offset_m >= 0.0 && o.offset_m + o.width_m <= length + 2.0e-4, "{o:?} leaves a wall of {length}");
                for other in &doc.openings[..i] {
                    let overlap = (o.offset_m + o.width_m).min(other.offset_m + other.width_m) - o.offset_m.max(other.offset_m);
                    assert!(overlap <= 2.0e-4, "{o:?} overlaps {other:?}");
                }
            }
            assert!(plan::validate(&doc).is_empty());
        }
    }
}

#[test]
fn opening_span_outline_and_door_swing_have_exact_geometry() {
    let mut doc = single_wall(4.0);
    let id = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    let wall = doc.walls[0].clone();

    let (start, end) = plan::opening_span(&wall, &doc.openings[0]);
    assert_vec(start, p(1.0, 0.0));
    assert_vec(end, p(1.9, 0.0));
    assert_points(&plan::opening_outline(&wall, &doc.openings[0]), &[p(1.0, -0.1), p(1.9, -0.1), p(1.9, 0.1), p(1.0, 0.1)]);

    // Hinge on the edge nearer `a`, leaf opening to the left of a -> b.
    let h = std::f32::consts::FRAC_1_SQRT_2 * 0.9;
    let swing = plan::door_swing(&wall, &doc.openings[0], 2).unwrap();
    assert_vec(swing.hinge, p(1.0, 0.0));
    assert_vec(swing.closed_end, p(1.9, 0.0));
    assert_vec(swing.open_end, p(1.0, 0.9));
    assert_close(swing.radius_m, 0.9);
    assert_close(swing.start_angle_deg, 0.0);
    assert_eq!(swing.sweep_deg, 90.0);
    assert_points(&swing.arc, &[p(1.9, 0.0), p(1.0 + h, h), p(1.0, 0.9)]);

    // Hinge on the edge nearer `b`.
    plan::set_opening_swing(&mut doc, &id, true, false).unwrap();
    let swing = plan::door_swing(&wall, &doc.openings[0], 2).unwrap();
    assert_vec(swing.hinge, p(1.9, 0.0));
    assert_vec(swing.closed_end, p(1.0, 0.0));
    assert_vec(swing.open_end, p(1.9, 0.9));
    assert_close(swing.start_angle_deg.abs(), 180.0);
    assert_eq!(swing.sweep_deg, -90.0);
    assert_points(&swing.arc, &[p(1.0, 0.0), p(1.9 - h, h), p(1.9, 0.9)]);

    // Leaf opening to the right.
    plan::set_opening_swing(&mut doc, &id, false, true).unwrap();
    let swing = plan::door_swing(&wall, &doc.openings[0], 2).unwrap();
    assert_vec(swing.hinge, p(1.0, 0.0));
    assert_vec(swing.open_end, p(1.0, -0.9));
    assert_eq!(swing.sweep_deg, -90.0);
    assert_points(&swing.arc, &[p(1.9, 0.0), p(1.0 + h, -h), p(1.0, -0.9)]);

    // Both.
    plan::set_opening_swing(&mut doc, &id, true, true).unwrap();
    let swing = plan::door_swing(&wall, &doc.openings[0], 2).unwrap();
    assert_vec(swing.hinge, p(1.9, 0.0));
    assert_vec(swing.open_end, p(1.9, -0.9));
    assert_eq!(swing.sweep_deg, 90.0);
    assert_points(&swing.arc, &[p(1.0, 0.0), p(1.9 - h, -h), p(1.9, -0.9)]);
    assert_eq!(plan::set_opening_swing(&mut doc, "opening-9", true, true), Err(PlanError::NotFound("opening-9".into())));

    // The arc always has segments + 1 points on the circle around the hinge; the count is kept within 1 ..= 256.
    for (asked, points) in [(0, 2), (1, 2), (12, 13), (100_000, 257)] {
        let swing = plan::door_swing(&wall, &doc.openings[0], asked).unwrap();
        assert_eq!(swing.arc.len(), points);
        assert_eq!((swing.arc[0], swing.arc[points - 1]), (swing.closed_end, swing.open_end));
        for q in &swing.arc {
            assert_close(q.distance(swing.hinge), 0.9);
        }
    }

    // On a wall that runs up the page the left is -X.
    let mut doc = FloorplanDoc::default();
    plan::add_wall(&mut doc, p(0.0, 0.0), p(0.0, 4.0), 0.2, 2.7).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    let swing = plan::door_swing(&doc.walls[0], &doc.openings[0], 4).unwrap();
    assert_vec(swing.hinge, p(0.0, 1.0));
    assert_vec(swing.closed_end, p(0.0, 1.9));
    assert_vec(swing.open_end, p(-0.9, 1.0));
    assert_close(swing.start_angle_deg, 90.0);
    assert_eq!(swing.sweep_deg, 90.0);
    assert_points(&plan::opening_outline(&doc.walls[0], &doc.openings[0]), &[p(0.1, 1.0), p(0.1, 1.9), p(-0.1, 1.9), p(-0.1, 1.0)]);

    // A window has no swing, and a damaged opening is clipped to its wall instead of drawn outside it.
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 2.5, window()).unwrap();
    assert_eq!(plan::door_swing(&doc.walls[0], &doc.openings[1], 8), None);
    let stray = FloorplanOpening { id: "x".into(), wall_id: "wall-1".into(), kind: OpeningKind::Door, offset_m: 3.5, width_m: 0.9, height_m: 2.1, sill_m: 0.0, hinge_at_end: false, swing_right: false };
    let (start, end) = plan::opening_span(&doc.walls[0], &stray);
    assert_vec(start, p(0.0, 3.5));
    assert_vec(end, p(0.0, 4.0));
    let lost = FloorplanOpening { offset_m: f32::NAN, ..stray.clone() };
    let (start, end) = plan::opening_span(&doc.walls[0], &lost);
    assert!(start.x.is_finite() && start.y.is_finite() && end.x.is_finite() && end.y.is_finite());
    assert_eq!(plan::door_swing(&doc.walls[0], &FloorplanOpening { offset_m: 7.0, ..stray }, 8), None);
}

// ---------------------------------------------------------------------------
// Dimensions, roads, fixtures
// ---------------------------------------------------------------------------

#[test]
fn dimensions_have_exact_lines_and_labels() {
    let mut doc = FloorplanDoc::default();
    let id = plan::add_dimension(&mut doc, p(0.0, 0.0), p(4.0, 0.0), 0.5).unwrap();
    assert_eq!(doc.dimensions, [FloorplanDimension { id: "dim-1".into(), a: pt(0.0, 0.0), b: pt(4.0, 0.0), offset_m: 0.5 }]);

    // A positive offset is to the left of a -> b: above a dimension that runs to the right.
    let g = plan::dimension_geometry(&doc.dimensions[0]);
    assert_eq!(g.line, Segment2::new(p(0.0, 0.5), p(4.0, 0.5)));
    assert_eq!(g.extension_a, Segment2::new(p(0.0, 0.0), p(0.0, 0.5)));
    assert_eq!(g.extension_b, Segment2::new(p(4.0, 0.0), p(4.0, 0.5)));
    assert_vec(g.label.position, p(2.0, 0.65));
    assert_eq!((g.label.angle_deg, g.label.text.as_str()), (0.0, "4.00 m"));

    plan::set_dimension_offset(&mut doc, &id, -0.5).unwrap();
    let g = plan::dimension_geometry(&doc.dimensions[0]);
    assert_eq!(g.line, Segment2::new(p(0.0, -0.5), p(4.0, -0.5)));
    assert_vec(g.label.position, p(2.0, -0.35));

    // Measured the other way round, the same offset is on the other side, and the text still reads left to right.
    plan::set_dimension_points(&mut doc, &id, p(4.0, 0.0), p(0.0, 0.0)).unwrap();
    let g = plan::dimension_geometry(&doc.dimensions[0]);
    assert_points(&[g.line.a, g.line.b], &[p(4.0, 0.5), p(0.0, 0.5)]);
    assert_close(g.label.angle_deg, 0.0);
    assert_vec(g.label.position, p(2.0, 0.65));

    // Vertical: the line is to the left, the text reads upwards.
    plan::set_dimension_points(&mut doc, &id, p(0.0, 0.0), p(0.0, 3.0)).unwrap();
    plan::set_dimension_offset(&mut doc, &id, 0.5).unwrap();
    let g = plan::dimension_geometry(&doc.dimensions[0]);
    assert_points(&[g.line.a, g.line.b], &[p(-0.5, 0.0), p(-0.5, 3.0)]);
    assert_close(g.label.angle_deg, 90.0);
    assert_vec(g.label.position, p(-0.65, 1.5));
    assert_eq!(g.label.text, "3.00 m");

    // Diagonal 3-4-5.
    plan::set_dimension_points(&mut doc, &id, p(1.0, 1.0), p(4.0, 5.0)).unwrap();
    plan::set_dimension_offset(&mut doc, &id, 1.0).unwrap();
    let g = plan::dimension_geometry(&doc.dimensions[0]);
    assert_points(&[g.line.a, g.line.b], &[p(0.2, 1.6), p(3.2, 5.6)]);
    assert_close(g.label.angle_deg, 53.130_1);
    assert_eq!(g.label.text, "5.00 m");

    plan::move_dimension(&mut doc, &id, p(1.0, -1.0)).unwrap();
    assert_eq!((doc.dimensions[0].a, doc.dimensions[0].b, doc.dimensions[0].offset_m), (pt(2.0, 0.0), pt(5.0, 4.0), 1.0));

    let before = doc.clone();
    assert_eq!(plan::add_dimension(&mut doc, p(0.0, 0.0), p(0.0, 0.0), 0.5), Err(PlanError::TooShort));
    assert_eq!(plan::add_dimension(&mut doc, p(0.0, 0.0), p(1.0, 0.0), f32::NAN), Err(PlanError::NotFinite("offset_m")));
    assert_eq!(plan::add_dimension(&mut doc, p(0.0, f32::NAN), p(1.0, 0.0), 0.5), Err(PlanError::NotFinite("a")));
    assert_eq!(plan::set_dimension_points(&mut doc, &id, p(1.0, 1.0), p(1.0, 1.01)), Err(PlanError::TooShort));
    assert_eq!(plan::set_dimension_offset(&mut doc, &id, 5.0e6), Err(PlanError::OutOfRange("offset_m")));
    assert_eq!(plan::move_dimension(&mut doc, "dim-9", p(1.0, 0.0)), Err(PlanError::NotFound("dim-9".into())));
    assert_eq!(plan::move_dimension(&mut doc, &id, p(f32::NAN, 0.0)), Err(PlanError::NotFinite("delta")));
    assert_eq!(doc, before);

    assert_eq!(plan::delete_dimension(&mut doc, &id).unwrap().id, id);
    assert!(doc.dimensions.is_empty());
    assert_eq!(plan::delete_dimension(&mut doc, &id), Err(PlanError::NotFound(id)));
}

#[test]
fn roads_are_polylines_with_a_width() {
    let mut doc = FloorplanDoc::default();
    // The repeated point of a double click is dropped.
    let id = plan::add_road(&mut doc, &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 0.0), p(10.0, 5.0)], 6.0).unwrap();
    assert_eq!(doc.roads, [FloorplanRoad { id: "road-1".into(), points: vec![pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 5.0)], width_m: 6.0 }]);
    assert_eq!(plan::road_segments(&doc.roads[0]), [Segment2::new(p(0.0, 0.0), p(10.0, 0.0)), Segment2::new(p(10.0, 0.0), p(10.0, 5.0))]);
    assert_eq!(plan::road_length(&doc.roads[0]), 15.0);
    assert_eq!(plan::metrics(&doc).road_length_m, 15.0);

    plan::move_road(&mut doc, &id, p(1.0, 2.0)).unwrap();
    assert_eq!(doc.roads[0].points, [pt(1.0, 2.0), pt(11.0, 2.0), pt(11.0, 7.0)]);
    plan::move_road_point(&mut doc, &id, 1, p(11.0, 0.0)).unwrap();
    assert_eq!(doc.roads[0].points, [pt(1.0, 2.0), pt(11.0, 0.0), pt(11.0, 7.0)]);
    plan::move_road_point(&mut doc, &id, 2, p(14.0, 4.0)).unwrap();
    assert_eq!(doc.roads[0].points[2], pt(14.0, 4.0));
    assert_close(plan::road_length(&doc.roads[0]), 104.0_f32.sqrt() + 5.0);
    plan::set_road_width(&mut doc, &id, 7.5).unwrap();
    assert_eq!(doc.roads[0].width_m, 7.5);

    let before = doc.clone();
    assert_eq!(plan::add_road(&mut doc, &[p(0.0, 0.0)], 6.0), Err(PlanError::TooFewPoints));
    assert_eq!(plan::add_road(&mut doc, &[p(0.0, 0.0), p(0.0, 0.001)], 6.0), Err(PlanError::TooFewPoints));
    assert_eq!(plan::add_road(&mut doc, &[p(0.0, 0.0), p(5.0, 0.0)], 0.0), Err(PlanError::NonPositive("width_m")));
    assert_eq!(plan::add_road(&mut doc, &[p(0.0, 0.0), p(f32::INFINITY, 0.0)], 6.0), Err(PlanError::NotFinite("points")));
    assert_eq!(plan::move_road_point(&mut doc, &id, 3, p(0.0, 0.0)), Err(PlanError::IndexOutOfRange(3)));
    assert_eq!(plan::move_road_point(&mut doc, &id, 1, p(1.0, 2.01)), Err(PlanError::TooShort));
    assert_eq!(plan::move_road_point(&mut doc, &id, 1, p(14.0, 4.0)), Err(PlanError::TooShort));
    assert_eq!(plan::move_road_point(&mut doc, &id, 1, p(f32::NAN, 4.0)), Err(PlanError::NotFinite("to")));
    assert_eq!(plan::move_road(&mut doc, &id, p(2.0e6, 0.0)), Err(PlanError::OutOfRange("delta")));
    assert_eq!(plan::set_road_width(&mut doc, &id, f32::NAN), Err(PlanError::NotFinite("width_m")));
    assert_eq!(plan::set_road_width(&mut doc, "road-9", 3.0), Err(PlanError::NotFound("road-9".into())));
    assert_eq!(doc, before);

    assert_eq!(plan::delete_road(&mut doc, &id).unwrap().width_m, 7.5);
    assert!(doc.roads.is_empty());
    assert_eq!(plan::delete_road(&mut doc, &id), Err(PlanError::NotFound(id)));
}

#[test]
fn fixtures_come_from_a_catalogue_of_standard_sizes() {
    // The catalogue: unique keys, real sizes, found by key.
    let kinds: BTreeSet<&str> = plan::FIXTURE_CATALOGUE.iter().map(|s| s.kind).collect();
    assert_eq!(kinds.len(), plan::FIXTURE_CATALOGUE.len());
    for spec in plan::FIXTURE_CATALOGUE {
        assert!(!spec.kind.is_empty() && !spec.label.is_empty());
        assert!(spec.width_m >= 0.3 && spec.width_m <= 5.0 && spec.depth_m >= 0.3 && spec.depth_m <= 5.0 && spec.height_m >= 0.3 && spec.height_m <= 2.5, "{spec:?}");
        assert_eq!(plan::fixture_spec(spec.kind), Some(&spec));
    }
    let bed = plan::fixture_spec("bed_double").unwrap();
    assert_eq!((bed.label, bed.width_m, bed.depth_m, bed.height_m), ("Double bed", 1.4, 1.9, 0.5));
    assert_eq!(plan::fixture_spec("spaceship"), None);

    let mut doc = FloorplanDoc::default();
    let id = plan::add_fixture(&mut doc, "bed_double", p(2.0, 1.5), 0.0).unwrap();
    assert_eq!(
        doc.fixtures,
        [FloorplanFixture { id: "fixture-1".into(), kind: "bed_double".into(), label: "Double bed".into(), origin: pt(2.0, 1.5), width_m: 1.4, depth_m: 1.9, rotation_deg: 0.0 }]
    );
    // Centred on its origin, counter-clockwise from the local bottom left corner.
    assert_points(&plan::fixture_outline(&doc.fixtures[0]), &[p(1.3, 0.55), p(2.7, 0.55), p(2.7, 2.45), p(1.3, 2.45)]);
    plan::rotate_fixture(&mut doc, &id, 90.0).unwrap();
    assert_points(&plan::fixture_outline(&doc.fixtures[0]), &[p(2.95, 0.8), p(2.95, 2.2), p(1.05, 2.2), p(1.05, 0.8)]);
    plan::rotate_fixture(&mut doc, &id, 30.0).unwrap();
    let (s, c) = 30.0_f32.to_radians().sin_cos();
    assert_vec(plan::fixture_outline(&doc.fixtures[0])[1], p(2.0 + 0.7 * c + 0.95 * s, 1.5 + 0.7 * s - 0.95 * c));

    // The rotation is stored within one turn.
    for (given, stored) in [(-90.0, 270.0), (450.0, 90.0), (360.0, 0.0), (-0.0, 0.0), (-1.0e-12, 0.0), (725.5, 5.5)] {
        plan::rotate_fixture(&mut doc, &id, given).unwrap();
        assert_eq!(doc.fixtures[0].rotation_deg, stored);
        assert!(doc.fixtures[0].rotation_deg.is_sign_positive());
    }

    plan::move_fixture(&mut doc, &id, p(-1.0, 0.25)).unwrap();
    assert_eq!(doc.fixtures[0].origin, pt(1.0, 1.75));
    plan::resize_fixture(&mut doc, &id, 2.0, 1.0).unwrap();
    assert_eq!((doc.fixtures[0].width_m, doc.fixtures[0].depth_m, doc.fixtures[0].origin), (2.0, 1.0, pt(1.0, 1.75)));
    plan::rename_fixture(&mut doc, &id, "Cama").unwrap();
    assert_eq!(doc.fixtures[0].label, "Cama");

    // A block of any kind and size.
    let custom = plan::add_custom_fixture(&mut doc, "piano", "Piano", p(5.0, 5.0), 1.5, 0.6, -45.0).unwrap();
    assert_eq!(
        plan::find_fixture(&doc, &custom),
        Some(&FloorplanFixture { id: "fixture-2".into(), kind: "piano".into(), label: "Piano".into(), origin: pt(5.0, 5.0), width_m: 1.5, depth_m: 0.6, rotation_deg: 315.0 })
    );

    let before = doc.clone();
    assert_eq!(plan::add_fixture(&mut doc, "spaceship", p(0.0, 0.0), 0.0), Err(PlanError::NotFound("spaceship".into())));
    assert_eq!(plan::add_fixture(&mut doc, "chair", p(f32::NAN, 0.0), 0.0), Err(PlanError::NotFinite("origin")));
    assert_eq!(plan::add_fixture(&mut doc, "chair", p(0.0, 0.0), f32::INFINITY), Err(PlanError::NotFinite("rotation_deg")));
    assert_eq!(plan::add_custom_fixture(&mut doc, "x", "x", p(0.0, 0.0), 0.0, 1.0, 0.0), Err(PlanError::NonPositive("width_m")));
    assert_eq!(plan::add_custom_fixture(&mut doc, "x", "x", p(0.0, 0.0), 1.0, -1.0, 0.0), Err(PlanError::NonPositive("depth_m")));
    assert_eq!(plan::resize_fixture(&mut doc, &id, 0.001, 1.0), Err(PlanError::TooShort));
    assert_eq!(plan::rotate_fixture(&mut doc, &id, f32::NAN), Err(PlanError::NotFinite("rotation_deg")));
    assert_eq!(plan::move_fixture(&mut doc, "fixture-9", p(1.0, 1.0)), Err(PlanError::NotFound("fixture-9".into())));
    assert_eq!(plan::rename_fixture(&mut doc, "fixture-9", "x"), Err(PlanError::NotFound("fixture-9".into())));
    assert_eq!(doc, before);

    assert_eq!(plan::delete_fixture(&mut doc, &id).unwrap().label, "Cama");
    assert_eq!(doc.fixtures.len(), 1);
    assert_eq!(plan::delete_fixture(&mut doc, &id), Err(PlanError::NotFound(id)));
}

// ---------------------------------------------------------------------------
// Hit testing and selection
// ---------------------------------------------------------------------------

/// Everything stacked on the point (3, 2): a room, a road, a wall with a door, a dimension along the wall and a fixture.
fn stacked() -> FloorplanDoc {
    let mut doc = FloorplanDoc::default();
    plan::add_room(&mut doc, "Sala", p(0.0, 0.0), 6.0, 4.0).unwrap();
    plan::add_road(&mut doc, &[p(-2.0, 2.0), p(8.0, 2.0)], 2.0).unwrap();
    plan::add_wall(&mut doc, p(0.0, 2.0), p(6.0, 2.0), 0.2, 2.7).unwrap();
    plan::add_dimension(&mut doc, p(0.0, 2.0), p(6.0, 2.0), 0.0).unwrap();
    plan::add_custom_fixture(&mut doc, "table", "Table", p(3.0, 2.0), 1.0, 1.0, 0.0).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 2.55, door()).unwrap();
    doc
}

#[test]
fn hit_test_follows_its_priority_order() {
    let doc = stacked();
    let at = p(3.0, 2.0);
    let layers = ["openings", "fixtures", "dimensions", "walls", "roads", "rooms"];
    let expected = [
        Some(PlanHit::Opening("opening-1".into())),
        Some(PlanHit::Fixture("fixture-1".into())),
        Some(PlanHit::Dimension("dim-1".into())),
        Some(PlanHit::Wall("wall-1".into())),
        Some(PlanHit::Road("road-1".into())),
        Some(PlanHit::Room("room-1".into())),
        None,
    ];
    // Hiding one more layer each time uncovers the next item in the order.
    for (n, want) in expected.iter().enumerate() {
        assert_eq!(&plan::hit_test(&doc, at, 0.05, &hidden(&layers[..n])), want, "with {:?} hidden", &layers[..n]);
    }

    // A wall endpoint beats everything that is under it.
    let near_end = p(0.03, 2.02);
    assert_eq!(plan::hit_test(&doc, near_end, 0.1, &no_hidden()), Some(PlanHit::WallEndpoint { wall_id: "wall-1".into(), end: WallEnd::A }));
    assert_eq!(plan::hit_test(&doc, p(6.0, 1.95), 0.1, &no_hidden()), Some(PlanHit::WallEndpoint { wall_id: "wall-1".into(), end: WallEnd::B }));
    // Hiding the walls hides their endpoints with them.
    assert_eq!(plan::hit_test(&doc, near_end, 0.1, &hidden(&["walls"])), Some(PlanHit::Dimension("dim-1".into())));
    // Out of the tolerance it is no longer the endpoint: the dimension line is nearer than anything else there.
    assert_eq!(plan::hit_test(&doc, p(0.3, 2.0), 0.1, &no_hidden()), Some(PlanHit::Dimension("dim-1".into())));

    // The tolerance widens thin things: 0.25 off the centre-line is past the wall's face (0.1) plus 0.1, not past 0.1 plus 0.2.
    assert_eq!(plan::hit_test(&doc, p(1.0, 2.25), 0.1, &no_hidden()), Some(PlanHit::Road("road-1".into())));
    assert_eq!(plan::hit_test(&doc, p(1.0, 2.25), 0.2, &no_hidden()), Some(PlanHit::Wall("wall-1".into())));
    // The opening is hit anywhere on its footprint across the wall, not beside it.
    assert_eq!(plan::hit_test(&doc, p(2.6, 2.09), 0.0, &hidden(&["fixtures", "dimensions"])), Some(PlanHit::Opening("opening-1".into())));
    assert_eq!(plan::hit_test(&doc, p(2.5, 2.09), 0.0, &hidden(&["fixtures", "dimensions"])), Some(PlanHit::Wall("wall-1".into())));
    // Outside everything.
    assert_eq!(plan::hit_test(&doc, p(3.0, 3.5), 0.05, &no_hidden()), Some(PlanHit::Room("room-1".into())));
    assert_eq!(plan::hit_test(&doc, p(7.0, 2.5), 0.05, &no_hidden()), Some(PlanHit::Road("road-1".into())));
    assert_eq!(plan::hit_test(&doc, p(3.0, 9.0), 0.05, &no_hidden()), None);
    assert_eq!(plan::hit_test(&doc, p(6.04, 4.04), 0.05, &no_hidden()), Some(PlanHit::Room("room-1".into())));
    assert_eq!(plan::hit_test(&doc, p(6.06, 4.0), 0.05, &no_hidden()), None);

    // Bad input finds nothing; a bad tolerance counts as none.
    assert_eq!(plan::hit_test(&doc, p(f32::NAN, 2.0), 0.05, &no_hidden()), None);
    assert_eq!(plan::hit_test(&doc, at, f32::NAN, &no_hidden()), Some(PlanHit::Opening("opening-1".into())));
    assert_eq!(plan::hit_test(&doc, at, -1.0, &no_hidden()), Some(PlanHit::Opening("opening-1".into())));
    assert_eq!(plan::hit_test(&FloorplanDoc::default(), at, 1.0, &no_hidden()), None);

    // What a hit says about itself.
    let hit = PlanHit::WallEndpoint { wall_id: "wall-1".into(), end: WallEnd::B };
    assert_eq!((hit.id(), hit.layer()), ("wall-1", "walls"));
    let kinds = [
        (PlanHit::Opening("o".into()), "openings"),
        (PlanHit::Fixture("o".into()), "fixtures"),
        (PlanHit::Dimension("o".into()), "dimensions"),
        (PlanHit::Wall("o".into()), "walls"),
        (PlanHit::Road("o".into()), "roads"),
        (PlanHit::Room("o".into()), "rooms"),
    ];
    for (hit, layer) in kinds {
        assert_eq!((hit.id(), hit.layer()), ("o", layer));
        assert!(plan::PLAN_LAYERS.contains(&layer));
    }
}

#[test]
fn hit_test_picks_the_nearest_or_the_smallest_among_equals() {
    // Of two endpoints within the tolerance, the nearer; of joined ones, the first wall's.
    let doc = doc_of_walls(&[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0)), ((4.08, 0.05), (9.0, 0.05))]);
    assert_eq!(plan::hit_test(&doc, p(4.0, 0.0), 0.1, &no_hidden()), Some(PlanHit::WallEndpoint { wall_id: "wall-1".into(), end: WallEnd::B }));
    assert_eq!(plan::hit_test(&doc, p(4.06, 0.04), 0.1, &no_hidden()), Some(PlanHit::WallEndpoint { wall_id: "wall-3".into(), end: WallEnd::A }));
    // Of two walls within reach, the one whose centre-line is nearer.
    assert_eq!(plan::hit_test(&doc, p(6.0, 0.02), 0.1, &no_hidden()), Some(PlanHit::Wall("wall-3".into())));
    assert_eq!(plan::hit_test(&doc, p(3.0, 0.02), 0.1, &no_hidden()), Some(PlanHit::Wall("wall-1".into())));

    // Rooms: the smallest under the cursor; of equal ones, the one drawn last (on top).
    let mut doc = FloorplanDoc::default();
    let big = plan::add_room(&mut doc, "big", p(0.0, 0.0), 6.0, 4.0).unwrap();
    let small = plan::add_room(&mut doc, "small", p(1.0, 1.0), 2.0, 2.0).unwrap();
    let twin = plan::add_room(&mut doc, "twin", p(1.0, 1.0), 2.0, 2.0).unwrap();
    assert_eq!(plan::hit_test(&doc, p(2.0, 2.0), 0.0, &no_hidden()), Some(PlanHit::Room(twin.clone())));
    assert_eq!(plan::hit_test(&doc, p(5.0, 2.0), 0.0, &no_hidden()), Some(PlanHit::Room(big)));
    plan::delete_room(&mut doc, &twin).unwrap();
    assert_eq!(plan::hit_test(&doc, p(2.0, 2.0), 0.0, &no_hidden()), Some(PlanHit::Room(small)));

    // Fixtures the same way, and a turned fixture is tested in its own frame.
    let mut doc = FloorplanDoc::default();
    let table = plan::add_custom_fixture(&mut doc, "table", "", p(0.0, 0.0), 4.0, 0.5, 45.0).unwrap();
    let vase = plan::add_custom_fixture(&mut doc, "vase", "", p(1.0, 1.0), 0.3, 0.3, 0.0).unwrap();
    assert_eq!(plan::hit_test(&doc, p(1.0, 1.0), 0.0, &no_hidden()), Some(PlanHit::Fixture(vase)));
    assert_eq!(plan::hit_test(&doc, p(-1.2, -1.2), 0.0, &no_hidden()), Some(PlanHit::Fixture(table.clone())));
    assert_eq!(plan::hit_test(&doc, p(1.2, -1.2), 0.0, &no_hidden()), None);
    assert_eq!(plan::hit_test(&doc, p(0.3, -0.3), 0.0, &no_hidden()), None);
    assert_eq!(plan::hit_test(&doc, p(0.3, -0.3), 0.2, &no_hidden()), Some(PlanHit::Fixture(table)));
}

#[test]
fn marquee_selects_what_is_wholly_inside() {
    let doc = stacked();
    let all = [
        PlanHit::Wall("wall-1".into()),
        PlanHit::Opening("opening-1".into()),
        PlanHit::Fixture("fixture-1".into()),
        PlanHit::Dimension("dim-1".into()),
        PlanHit::Road("road-1".into()),
        PlanHit::Room("room-1".into()),
    ];
    assert_eq!(plan::items_in_rect(&doc, Rect2 { min: p(-10.0, -10.0), max: p(10.0, 10.0) }, &no_hidden()), all);
    // The corners may come in any order, and hidden layers are skipped.
    assert_eq!(plan::items_in_rect(&doc, Rect2 { min: p(10.0, 10.0), max: p(-10.0, -10.0) }, &hidden(&["roads", "walls"])), [all[1].clone(), all[2].clone(), all[3].clone(), all[5].clone()]);
    // The road sticks out of the room's rectangle.
    assert_eq!(plan::items_in_rect(&doc, Rect2 { min: p(0.0, 0.0), max: p(6.0, 4.0) }, &no_hidden()), [all[0].clone(), all[1].clone(), all[2].clone(), all[3].clone(), all[5].clone()]);
    // Only the door and the table fit in the middle.
    assert_eq!(plan::items_in_rect(&doc, Rect2 { min: p(2.4, 1.4), max: p(3.6, 2.6) }, &no_hidden()), [all[1].clone(), all[2].clone()]);
    assert_eq!(plan::items_in_rect(&doc, Rect2 { min: p(2.6, 1.4), max: p(3.6, 2.6) }, &no_hidden()), []);
    assert_eq!(plan::items_in_rect(&doc, Rect2 { min: p(f32::NAN, 0.0), max: p(6.0, 4.0) }, &no_hidden()), []);
}

#[test]
fn any_hit_can_be_moved_and_deleted() {
    let mut doc = stacked();
    plan::add_wall(&mut doc, p(6.0, 2.0), p(6.0, 4.0), 0.2, 2.7).unwrap();

    // An opening slides by the part of the drag that runs along its wall.
    plan::move_item(&mut doc, &PlanHit::Opening("opening-1".into()), p(0.5, 3.0)).unwrap();
    assert_close(offset_of(&doc, "opening-1"), 3.05);
    plan::move_item(&mut doc, &PlanHit::Opening("opening-1".into()), p(-50.0, 0.0)).unwrap();
    assert_close(offset_of(&doc, "opening-1"), 0.0);

    plan::move_item(&mut doc, &PlanHit::Fixture("fixture-1".into()), p(1.0, -1.0)).unwrap();
    assert_eq!(doc.fixtures[0].origin, pt(4.0, 1.0));
    plan::move_item(&mut doc, &PlanHit::Dimension("dim-1".into()), p(0.0, 1.0)).unwrap();
    assert_eq!((doc.dimensions[0].a, doc.dimensions[0].b), (pt(0.0, 3.0), pt(6.0, 3.0)));
    plan::move_item(&mut doc, &PlanHit::Road("road-1".into()), p(0.0, -5.0)).unwrap();
    assert_eq!(doc.roads[0].points, [pt(-2.0, -3.0), pt(8.0, -3.0)]);
    plan::move_item(&mut doc, &PlanHit::Room("room-1".into()), p(2.0, 2.0)).unwrap();
    assert_eq!(doc.rooms[0].origin, pt(2.0, 2.0));

    // A wall and a wall endpoint take the joined walls along.
    plan::move_item(&mut doc, &PlanHit::WallEndpoint { wall_id: "wall-1".into(), end: WallEnd::B }, p(1.0, 0.0)).unwrap();
    assert_eq!(ends(&doc, "wall-1"), ((0.0, 2.0), (7.0, 2.0)));
    assert_eq!(ends(&doc, "wall-2"), ((7.0, 2.0), (6.0, 4.0)));
    plan::move_item(&mut doc, &PlanHit::Wall("wall-1".into()), p(0.0, -1.0)).unwrap();
    assert_eq!(ends(&doc, "wall-1"), ((0.0, 1.0), (7.0, 1.0)));
    assert_eq!(ends(&doc, "wall-2"), ((7.0, 1.0), (6.0, 4.0)));

    let before = doc.clone();
    assert_eq!(plan::move_item(&mut doc, &PlanHit::Wall("wall-9".into()), p(1.0, 0.0)), Err(PlanError::NotFound("wall-9".into())));
    assert_eq!(plan::move_item(&mut doc, &PlanHit::Opening("opening-9".into()), p(1.0, 0.0)), Err(PlanError::NotFound("opening-9".into())));
    assert_eq!(plan::move_item(&mut doc, &PlanHit::Room("room-1".into()), p(f32::NAN, 0.0)), Err(PlanError::NotFinite("delta")));
    assert_eq!(plan::delete_item(&mut doc, &PlanHit::Fixture("fixture-9".into())), Err(PlanError::NotFound("fixture-9".into())));
    assert_eq!(doc, before);

    plan::delete_item(&mut doc, &PlanHit::Fixture("fixture-1".into())).unwrap();
    plan::delete_item(&mut doc, &PlanHit::Dimension("dim-1".into())).unwrap();
    plan::delete_item(&mut doc, &PlanHit::Road("road-1".into())).unwrap();
    plan::delete_item(&mut doc, &PlanHit::Room("room-1".into())).unwrap();
    plan::delete_item(&mut doc, &PlanHit::Wall("wall-2".into())).unwrap();
    assert_eq!((doc.fixtures.len(), doc.dimensions.len(), doc.roads.len(), doc.rooms.len(), doc.walls.len(), doc.openings.len()), (0, 0, 0, 0, 1, 1));
    // Deleting by an endpoint deletes the wall, and the wall takes its door.
    plan::delete_item(&mut doc, &PlanHit::WallEndpoint { wall_id: "wall-1".into(), end: WallEnd::A }).unwrap();
    assert_eq!(doc, FloorplanDoc::default());
}

// ---------------------------------------------------------------------------
// Outlines, labels, snapping, bounds
// ---------------------------------------------------------------------------

#[test]
fn wall_outline_is_the_footprint_counter_clockwise() {
    let wall = raw_wall("w", (0.0, 0.0), (4.0, 0.0));
    assert_points(&plan::wall_outline(&wall), &[p(0.0, -0.1), p(4.0, -0.1), p(4.0, 0.1), p(0.0, 0.1)]);

    // A 3-4-5 diagonal, half a metre thick.
    let wall = FloorplanWall { thickness_m: 0.5, ..raw_wall("w", (0.0, 0.0), (3.0, 4.0)) };
    let outline = plan::wall_outline(&wall);
    assert_points(&outline, &[p(0.2, -0.15), p(3.2, 3.85), p(2.8, 4.15), p(-0.2, 0.15)]);
    assert_close(Polygon2::new(outline.to_vec()).signed_area(), 2.5);

    // The thickness actually drawn is never below the minimum, whatever the file says.
    let hairline = FloorplanWall { thickness_m: 0.0, ..raw_wall("w", (0.0, 0.0), (4.0, 0.0)) };
    assert_eq!(plan::wall_thickness(&hairline), plan::MIN_WALL_THICKNESS_M);
    assert_points(&plan::wall_outline(&hairline), &[p(0.0, -0.025), p(4.0, -0.025), p(4.0, 0.025), p(0.0, 0.025)]);
    let broken = FloorplanWall { thickness_m: f32::NAN, height_m: f32::NEG_INFINITY, ..raw_wall("w", (1.0, 1.0), (1.0, 1.0)) };
    assert_eq!((plan::wall_thickness(&broken), plan::wall_height(&broken), plan::wall_length(&broken)), (0.05, 0.1, 0.0));
    assert_eq!(plan::wall_direction(&broken), p(1.0, 0.0));
    assert!(plan::wall_outline(&broken).iter().all(|c| c.x.is_finite() && c.y.is_finite()));

    // Along the wall.
    let wall = raw_wall("w", (1.0, 1.0), (4.0, 5.0));
    assert_close(plan::project_on_wall(&wall, p(2.5, 3.0)), 2.5);
    assert_close(plan::project_on_wall(&wall, p(-9.0, -9.0)), 0.0);
    assert_close(plan::project_on_wall(&wall, p(40.0, 50.0)), 5.0);
    assert_vec(plan::point_on_wall(&wall, 2.5), p(2.5, 3.0));
    assert_vec(plan::point_on_wall(&wall, -1.0), p(1.0, 1.0));
    assert_vec(plan::point_on_wall(&wall, 99.0), p(4.0, 5.0));
    assert_vec(plan::point_on_wall(&wall, f32::NAN), p(1.0, 1.0));
}

#[test]
fn wall_labels_read_left_to_right_beside_the_wall() {
    // Horizontal, drawn either way: above the wall, 0.15 off its face.
    for (a, b) in [((0.0, 0.0), (3.5, 0.0)), ((3.5, 0.0), (0.0, 0.0))] {
        let label = plan::wall_label(&raw_wall("w", a, b));
        assert_vec(label.position, p(1.75, 0.25));
        assert_close(label.angle_deg, 0.0);
        assert_eq!(label.text, "3.50 m");
    }
    // Vertical, drawn either way: to the left, reading upwards.
    for (a, b) in [((0.0, 0.0), (0.0, 3.0)), ((0.0, 3.0), (0.0, 0.0))] {
        let label = plan::wall_label(&raw_wall("w", a, b));
        assert_vec(label.position, p(-0.25, 1.5));
        assert_close(label.angle_deg, 90.0);
        assert_eq!(label.text, "3.00 m");
    }
    // Rising and falling diagonals keep the text upright.
    for (a, b) in [((0.0, 0.0), (3.0, 4.0)), ((3.0, 4.0), (0.0, 0.0))] {
        let label = plan::wall_label(&raw_wall("w", a, b));
        assert_vec(label.position, p(1.3, 2.15));
        assert_close(label.angle_deg, 53.130_1);
        assert_eq!(label.text, "5.00 m");
    }
    for (a, b) in [((0.0, 4.0), (3.0, 0.0)), ((3.0, 0.0), (0.0, 4.0))] {
        let label = plan::wall_label(&raw_wall("w", a, b));
        assert_vec(label.position, p(1.7, 2.15));
        assert_close(label.angle_deg, -53.130_1);
    }
    // Any direction gives an angle in (-90, 90].
    let mut rng = XorShift(0xA076_1D64_78BD_642F);
    for _ in 0..500 {
        let wall = raw_wall("w", (rng.range(-9.0, 9.0), rng.range(-9.0, 9.0)), (rng.range(-9.0, 9.0), rng.range(-9.0, 9.0)));
        let label = plan::wall_label(&wall);
        assert!(label.angle_deg > -90.0 && label.angle_deg <= 90.0, "{}", label.angle_deg);
        // The label is beside the wall: 0.25 from the centre-line, level with its middle.
        let mid = plan::wall_segment(&wall).midpoint();
        assert_near(label.position.distance(mid), 0.25, 1.0e-3);
        assert_near(label.position.sub(mid).dot(plan::wall_direction(&wall)), 0.0, 1.0e-3);
    }

    assert_eq!(plan::format_length(3.5), "3.50 m");
    assert_eq!(plan::format_length(0.004), "0.00 m");
    assert_eq!(plan::format_length(-2.0), "2.00 m");
    assert_eq!(plan::format_length(12.345), "12.35 m");
    assert_eq!(plan::format_length(f32::NAN), "? m");
    assert_eq!(plan::format_area(12.0), "12.00 m²");
    assert_eq!(plan::format_area(f32::INFINITY), "? m²");
    assert_eq!(plan::room_label(&FloorplanRoom { id: "r".into(), label: "  ".into(), origin: pt(0.0, 0.0), width_m: 2.0, depth_m: 2.5 }).text, "5.00 m²");
}

#[test]
fn snap_geometry_lists_every_point_once_and_every_line() {
    let mut doc = rectangle();
    // Per wall: both ends and the middle; shared corners appear once.
    assert_eq!(plan::snap_points(&doc), [p(0.0, 0.0), p(4.0, 0.0), p(2.0, 0.0), p(4.0, 3.0), p(4.0, 1.5), p(0.0, 3.0), p(2.0, 3.0), p(0.0, 1.5)]);
    assert_eq!(
        plan::snap_segments(&doc),
        [Segment2::new(p(0.0, 0.0), p(4.0, 0.0)), Segment2::new(p(4.0, 0.0), p(4.0, 3.0)), Segment2::new(p(4.0, 3.0), p(0.0, 3.0)), Segment2::new(p(0.0, 3.0), p(0.0, 0.0))]
    );

    plan::add_room(&mut doc, "Sala", p(0.0, 0.0), 4.0, 3.0).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    plan::add_road(&mut doc, &[p(-5.0, -4.0), p(9.0, -4.0), p(9.0, 6.0)], 6.0).unwrap();
    plan::add_custom_fixture(&mut doc, "table", "", p(2.0, 1.5), 1.0, 0.5, 0.0).unwrap();
    plan::add_dimension(&mut doc, p(0.0, 0.0), p(0.0, 3.0), 0.5).unwrap();
    let points = plan::snap_points(&doc);
    // The room's corners and the dimension's points are the walls' corners: nothing new. New are the door's two edges,
    // the road's three points and the table's four corners.
    assert_eq!(points.len(), 8 + 2 + 3 + 4);
    assert_points(&points[8..], &[p(1.0, 0.0), p(1.9, 0.0), p(-5.0, -4.0), p(9.0, -4.0), p(9.0, 6.0), p(1.5, 1.25), p(2.5, 1.25), p(2.5, 1.75), p(1.5, 1.75)]);
    for (i, a) in points.iter().enumerate() {
        assert!(points[..i].iter().all(|b| a.distance(*b) > 1.0e-3), "{a:?} is listed twice");
    }
    // Walls, room sides, road pieces, fixture sides.
    let segments = plan::snap_segments(&doc);
    assert_eq!(segments.len(), 4 + 4 + 2 + 4);
    assert_eq!(segments[8], Segment2::new(p(-5.0, -4.0), p(9.0, -4.0)));
    assert_eq!(segments[13], Segment2::new(p(1.5, 1.75), p(1.5, 1.25)));

    // Damaged items give no snap geometry instead of NaN.
    doc.walls.push(raw_wall("bad", (f32::NAN, 0.0), (1.0, 1.0)));
    doc.walls.push(raw_wall("dot", (7.0, 7.0), (7.0, 7.0)));
    let points = plan::snap_points(&doc);
    assert!(points.iter().all(|q| q.x.is_finite() && q.y.is_finite()));
    assert_eq!(plan::snap_segments(&doc).len(), 14);
    assert_eq!(plan::snap_points(&FloorplanDoc::default()), []);
    assert_eq!(plan::snap_segments(&FloorplanDoc::default()), []);
}

#[test]
fn bounds_hold_everything_drawn() {
    assert_eq!(plan::bounds(&FloorplanDoc::default()), None);

    // Walls count with their thickness.
    let mut doc = rectangle();
    let b = plan::bounds(&doc).unwrap();
    assert_vec(b.min, p(-0.1, -0.1));
    assert_vec(b.max, p(4.1, 3.1));

    // A door that opens outwards.
    let d = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    plan::set_opening_swing(&mut doc, &d, false, true).unwrap();
    let b = plan::bounds(&doc).unwrap();
    assert_vec(b.min, p(-0.1, -0.9));
    assert_vec(b.max, p(4.1, 3.1));

    // A road with half its width around each point.
    plan::add_road(&mut doc, &[p(-5.0, -4.0), p(9.0, -4.0)], 6.0).unwrap();
    let b = plan::bounds(&doc).unwrap();
    assert_vec(b.min, p(-8.0, -7.0));
    assert_vec(b.max, p(12.0, 3.1));

    // A dimension with its offset line, a turned fixture, a room.
    plan::add_dimension(&mut doc, p(0.0, 3.0), p(4.0, 3.0), 5.0).unwrap();
    plan::add_custom_fixture(&mut doc, "sofa", "", p(20.0, 0.0), 2.0, 1.0, 90.0).unwrap();
    plan::add_room(&mut doc, "Quintal", p(-12.0, 0.0), 2.0, 11.0).unwrap();
    let b = plan::bounds(&doc).unwrap();
    assert_vec(b.min, p(-12.0, -7.0));
    assert_vec(b.max, p(20.5, 11.0));

    // Every hit-testable thing is inside the bounds, and broken coordinates are ignored.
    doc.walls.push(raw_wall("bad", (f32::NAN, f32::INFINITY), (1.0, 1.0)));
    let b = plan::bounds(&doc).unwrap();
    assert_vec(b.min, p(-12.0, -7.0));
    for q in plan::snap_points(&doc) {
        assert!(b.contains(q), "{q:?} is outside {b:?}");
    }
}

// ---------------------------------------------------------------------------
// Room detection
// ---------------------------------------------------------------------------

/// Check that `polygon` is the ring `expected`, in the same direction, starting at any of its points.
#[track_caller]
fn assert_ring(polygon: &Polygon2, expected: &[Vec2]) {
    let n = expected.len();
    assert_eq!(polygon.points.len(), n, "expected {expected:?}, got {:?}", polygon.points);
    let matches = |shift: usize| (0..n).all(|k| polygon.points[(k + shift) % n].distance(expected[k]) <= 1.0e-3);
    assert!((0..n).any(matches), "expected the ring {expected:?}, got {:?}", polygon.points);
}

/// The detected room whose centroid is at `centroid`.
#[track_caller]
fn room_at(rooms: &[DetectedRoom], centroid: Vec2) -> &DetectedRoom {
    let found: Vec<&DetectedRoom> = rooms.iter().filter(|r| r.centroid.distance(centroid) <= 2.0e-3).collect();
    assert_eq!(found.len(), 1, "expected one room centred on {centroid:?}, got centroids {:?}", rooms.iter().map(|r| r.centroid).collect::<Vec<_>>());
    found[0]
}

/// What every detected room must satisfy, whatever the plan.
#[track_caller]
fn assert_rooms_are_sound(rooms: &[DetectedRoom]) {
    for room in rooms {
        assert!(room.polygon.points.len() >= 3);
        assert!(room.polygon.signed_area() > 0.0, "the boundary is counter-clockwise");
        let holes: f32 = room.holes.iter().map(|h| h.area()).sum();
        assert!(room.holes.iter().all(|h| h.signed_area() < 0.0), "islands are clockwise");
        assert_near(room.area_m2, room.polygon.area() - holes, 1.0e-3 * room.polygon.area().max(1.0));
        let outline: f32 = room.polygon.perimeter() + room.holes.iter().map(|h| h.perimeter()).sum::<f32>();
        assert_near(room.perimeter_m, outline, 1.0e-3 * outline.max(1.0));
        assert!(room.area_m2 > 0.0 && room.centroid.x.is_finite() && room.centroid.y.is_finite());
    }
    for pair in rooms.windows(2) {
        assert!(pair[0].centroid.x <= pair[1].centroid.x, "rooms are sorted by the X of their centre");
    }
}

#[test]
fn detect_one_rectangle() {
    let rooms = plan::detect_rooms(&rectangle());
    assert_eq!(rooms.len(), 1);
    assert_ring(&rooms[0].polygon, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 3.0), p(0.0, 3.0)]);
    assert_close(rooms[0].area_m2, 12.0);
    assert_close(rooms[0].perimeter_m, 14.0);
    assert_vec(rooms[0].centroid, p(2.0, 1.5));
    assert!(rooms[0].holes.is_empty());
    assert!(rooms[0].contains(p(1.0, 1.0)) && !rooms[0].contains(p(5.0, 1.0)));
    assert_rooms_are_sound(&rooms);

    // The direction and the order the walls were drawn in do not matter.
    let scrambled = doc_of_walls(&[((0.0, 3.0), (4.0, 3.0)), ((0.0, 0.0), (0.0, 3.0)), ((4.0, 3.0), (4.0, 0.0)), ((4.0, 0.0), (0.0, 0.0))]);
    let rooms = plan::detect_rooms(&scrambled);
    assert_eq!(rooms.len(), 1);
    assert_ring(&rooms[0].polygon, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 3.0), p(0.0, 3.0)]);
    assert_close(rooms[0].area_m2, 12.0);

    // A triangle, far from the origin.
    let triangle = doc_of_walls(&[((100.0, 200.0), (104.0, 200.0)), ((104.0, 200.0), (100.0, 203.0)), ((100.0, 203.0), (100.0, 200.0))]);
    let rooms = plan::detect_rooms(&triangle);
    assert_eq!(rooms.len(), 1);
    assert_close(rooms[0].area_m2, 6.0);
    assert_close(rooms[0].perimeter_m, 12.0);
    assert_vec(rooms[0].centroid, p(100.0 + 4.0 / 3.0, 201.0));

    // Nothing closed: nothing found.
    assert_eq!(plan::detect_rooms(&FloorplanDoc::default()), []);
    assert_eq!(plan::detect_rooms(&single_wall(4.0)), []);
    assert_eq!(plan::detect_rooms(&doc_of_walls(&[((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (0.0, 0.0))])), []);
    let u_shape = doc_of_walls(&[((0.0, 3.0), (0.0, 0.0)), ((0.0, 0.0), (4.0, 0.0)), ((4.0, 0.0), (4.0, 3.0))]);
    assert_eq!(plan::detect_rooms(&u_shape), []);
    // Three walls through one point enclose nothing either.
    let star = doc_of_walls(&[((0.0, 0.0), (2.0, 0.0)), ((0.0, 0.0), (0.0, 2.0)), ((0.0, 0.0), (-2.0, -2.0))]);
    assert_eq!(plan::detect_rooms(&star), []);
}

#[test]
fn detect_two_rooms_sharing_a_wall() {
    let doc = doc_of_walls(&[
        ((0.0, 0.0), (4.0, 0.0)),
        ((4.0, 0.0), (6.0, 0.0)),
        ((6.0, 0.0), (6.0, 3.0)),
        ((6.0, 3.0), (4.0, 3.0)),
        ((4.0, 3.0), (0.0, 3.0)),
        ((0.0, 3.0), (0.0, 0.0)),
        ((4.0, 0.0), (4.0, 3.0)),
    ]);
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 2);
    assert_rooms_are_sound(&rooms);
    assert_ring(&rooms[0].polygon, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 3.0), p(0.0, 3.0)]);
    assert_close(rooms[0].area_m2, 12.0);
    assert_close(rooms[0].perimeter_m, 14.0);
    assert_vec(rooms[0].centroid, p(2.0, 1.5));
    assert_ring(&rooms[1].polygon, &[p(4.0, 0.0), p(6.0, 0.0), p(6.0, 3.0), p(4.0, 3.0)]);
    assert_close(rooms[1].area_m2, 6.0);
    assert_close(rooms[1].perimeter_m, 10.0);
    assert_vec(rooms[1].centroid, p(5.0, 1.5));

    // Removing the shared wall merges them into one room without the leftover corner points.
    let mut merged = doc.clone();
    plan::delete_wall(&mut merged, "wall-7").unwrap();
    let rooms = plan::detect_rooms(&merged);
    assert_eq!(rooms.len(), 1);
    assert_ring(&rooms[0].polygon, &[p(0.0, 0.0), p(6.0, 0.0), p(6.0, 3.0), p(0.0, 3.0)]);
    assert_close(rooms[0].area_m2, 18.0);
}

#[test]
fn detect_rooms_split_by_t_junctions() {
    // Four long outer walls; a partition that ends on two of them, and a second one from the first to the right wall.
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(6.0, 0.0), p(6.0, 4.0), p(0.0, 4.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall(&mut doc, p(3.0, 0.0), p(3.0, 4.0), 0.1, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 2);
    assert_ring(&rooms[0].polygon, &[p(0.0, 0.0), p(3.0, 0.0), p(3.0, 4.0), p(0.0, 4.0)]);
    assert_ring(&rooms[1].polygon, &[p(3.0, 0.0), p(6.0, 0.0), p(6.0, 4.0), p(3.0, 4.0)]);
    assert_close(rooms[0].area_m2, 12.0);
    assert_close(rooms[1].area_m2, 12.0);

    plan::add_wall(&mut doc, p(6.0, 2.0), p(3.0, 2.0), 0.1, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 3);
    assert_rooms_are_sound(&rooms);
    // The left room's right side passes the junction at (3, 2) in a straight line: it is still four corners.
    let left = room_at(&rooms, p(1.5, 2.0));
    assert_ring(&left.polygon, &[p(0.0, 0.0), p(3.0, 0.0), p(3.0, 4.0), p(0.0, 4.0)]);
    assert_close(left.area_m2, 12.0);
    assert_close(left.perimeter_m, 14.0);
    let lower = room_at(&rooms, p(4.5, 1.0));
    assert_ring(&lower.polygon, &[p(3.0, 0.0), p(6.0, 0.0), p(6.0, 2.0), p(3.0, 2.0)]);
    assert_close(lower.area_m2, 6.0);
    let upper = room_at(&rooms, p(4.5, 3.0));
    assert_ring(&upper.polygon, &[p(3.0, 2.0), p(6.0, 2.0), p(6.0, 4.0), p(3.0, 4.0)]);
    assert_close(upper.area_m2, 6.0);
    assert_close(upper.perimeter_m, 10.0);
}

#[test]
fn detect_an_l_shaped_room() {
    let mut doc = FloorplanDoc::default();
    let corners = [p(0.0, 0.0), p(6.0, 0.0), p(6.0, 2.0), p(2.0, 2.0), p(2.0, 5.0), p(0.0, 5.0)];
    plan::add_wall_chain(&mut doc, &corners, true, 0.2, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 1);
    assert_rooms_are_sound(&rooms);
    assert_ring(&rooms[0].polygon, &corners);
    assert_close(rooms[0].area_m2, 18.0);
    assert_close(rooms[0].perimeter_m, 22.0);
    // 12 m² centred on (3, 1) and 6 m² centred on (1, 3.5).
    assert_vec(rooms[0].centroid, p(42.0 / 18.0, 33.0 / 18.0));
    assert!(rooms[0].contains(p(1.0, 4.0)) && rooms[0].contains(p(5.0, 1.0)) && !rooms[0].contains(p(4.0, 4.0)));

    // Drawn clockwise, the result is the same counter-clockwise ring.
    let mut doc = FloorplanDoc::default();
    let clockwise: Vec<Vec2> = corners.iter().rev().copied().collect();
    plan::add_wall_chain(&mut doc, &clockwise, true, 0.2, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 1);
    assert_ring(&rooms[0].polygon, &corners);
    assert_close(rooms[0].area_m2, 18.0);
}

#[test]
fn detect_ignores_dangling_walls() {
    let mut doc = rectangle();
    // Free-standing inside, attached at one end inside, attached at one end outside, a chain of two leading nowhere.
    plan::add_wall(&mut doc, p(1.0, 1.0), p(2.0, 2.0), 0.1, 2.7).unwrap();
    plan::add_wall(&mut doc, p(0.0, 1.5), p(1.5, 1.5), 0.1, 2.7).unwrap();
    plan::add_wall(&mut doc, p(4.0, 3.0), p(6.0, 5.0), 0.1, 2.7).unwrap();
    plan::add_wall_chain(&mut doc, &[p(3.0, 0.0), p(3.0, 1.0), p(3.5, 1.0)], false, 0.1, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 1);
    assert_rooms_are_sound(&rooms);
    assert_ring(&rooms[0].polygon, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 3.0), p(0.0, 3.0)]);
    assert_close(rooms[0].area_m2, 12.0);
    assert_close(rooms[0].perimeter_m, 14.0);
    assert_vec(rooms[0].centroid, p(2.0, 1.5));
    assert!(rooms[0].holes.is_empty());

    // Walls that cannot be read are ignored as well.
    doc.walls.push(raw_wall("bad", (f32::NAN, 0.0), (2.0, 3.0)));
    doc.walls.push(raw_wall("dot", (2.0, 1.0), (2.0, 1.0)));
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 1);
    assert_close(rooms[0].area_m2, 12.0);
}

#[test]
fn detect_rooms_between_crossing_walls() {
    // A square cut by a cross whose arms stick out on every side.
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0), p(0.0, 4.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall(&mut doc, p(-1.0, 2.0), p(5.0, 2.0), 0.1, 2.7).unwrap();
    plan::add_wall(&mut doc, p(2.0, 5.0), p(2.0, -1.0), 0.1, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 4);
    assert_rooms_are_sound(&rooms);
    for (centre, ring) in [
        (p(1.0, 1.0), [p(0.0, 0.0), p(2.0, 0.0), p(2.0, 2.0), p(0.0, 2.0)]),
        (p(3.0, 1.0), [p(2.0, 0.0), p(4.0, 0.0), p(4.0, 2.0), p(2.0, 2.0)]),
        (p(1.0, 3.0), [p(0.0, 2.0), p(2.0, 2.0), p(2.0, 4.0), p(0.0, 4.0)]),
        (p(3.0, 3.0), [p(2.0, 2.0), p(4.0, 2.0), p(4.0, 4.0), p(2.0, 4.0)]),
    ] {
        let room = room_at(&rooms, centre);
        assert_ring(&room.polygon, &ring);
        assert_close(room.area_m2, 4.0);
        assert_close(room.perimeter_m, 8.0);
    }

    // A square with both diagonals: four triangles.
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0), p(0.0, 4.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall(&mut doc, p(0.0, 0.0), p(4.0, 4.0), 0.1, 2.7).unwrap();
    plan::add_wall(&mut doc, p(0.0, 4.0), p(4.0, 0.0), 0.1, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 4);
    assert_rooms_are_sound(&rooms);
    for (centre, ring) in [
        (p(2.0 / 3.0, 2.0), [p(0.0, 0.0), p(2.0, 2.0), p(0.0, 4.0)]),
        (p(2.0, 2.0 / 3.0), [p(0.0, 0.0), p(4.0, 0.0), p(2.0, 2.0)]),
        (p(2.0, 10.0 / 3.0), [p(2.0, 2.0), p(4.0, 4.0), p(0.0, 4.0)]),
        (p(10.0 / 3.0, 2.0), [p(4.0, 0.0), p(4.0, 4.0), p(2.0, 2.0)]),
    ] {
        let room = room_at(&rooms, centre);
        assert_ring(&room.polygon, &ring);
        assert_close(room.area_m2, 4.0);
        assert_near(room.perimeter_m, 4.0 + 2.0 * 8.0_f32.sqrt(), 1.0e-3);
    }

    // Four walls that only cross each other, like a noughts-and-crosses board: the one cell in the middle.
    let board = doc_of_walls(&[((1.0, 0.0), (1.0, 3.0)), ((2.0, 0.0), (2.0, 3.0)), ((0.0, 1.0), (3.0, 1.0)), ((0.0, 2.0), (3.0, 2.0))]);
    let rooms = plan::detect_rooms(&board);
    assert_eq!(rooms.len(), 1);
    assert_ring(&rooms[0].polygon, &[p(1.0, 1.0), p(2.0, 1.0), p(2.0, 2.0), p(1.0, 2.0)]);
    assert_close(rooms[0].area_m2, 1.0);
    assert_vec(rooms[0].centroid, p(1.5, 1.5));
}

#[test]
fn detect_snaps_nearly_coincident_endpoints() {
    // Corners that miss each other by a few millimetres still close the room.
    let sloppy = doc_of_walls(&[
        ((0.0, 0.0), (4.0, 0.0)),
        ((4.004, 0.003), (4.0, 3.0)),
        ((3.996, 3.004), (0.003, 2.997)),
        ((-0.004, 3.002), (0.002, -0.005)),
    ]);
    let rooms = plan::detect_rooms(&sloppy);
    assert_eq!(rooms.len(), 1);
    assert_rooms_are_sound(&rooms);
    assert_eq!(rooms[0].polygon.points.len(), 4);
    assert_near(rooms[0].area_m2, 12.0, 0.05);
    assert_near(rooms[0].perimeter_m, 14.0, 0.05);
    assert!(rooms[0].centroid.distance(p(2.0, 1.5)) < 0.01);

    // A gap of three centimetres is a gap.
    let open = doc_of_walls(&[((0.0, 0.0), (4.0, 0.0)), ((4.03, 0.0), (4.0, 3.0)), ((4.0, 3.0), (0.0, 3.0)), ((0.0, 3.0), (0.0, 0.0))]);
    assert_eq!(plan::detect_rooms(&open), []);

    // A partition that stops five millimetres short of the walls, or overshoots them by as much, still divides the room.
    for (from, to) in [((2.0, 0.005), (2.0, 2.996)), ((2.0, -0.005), (2.0, 3.004)), ((2.003, 0.0), (1.998, 3.0))] {
        let mut doc = rectangle();
        doc.walls.push(raw_wall("partition", from, to));
        let rooms = plan::detect_rooms(&doc);
        assert_eq!(rooms.len(), 2, "partition {from:?} .. {to:?}");
        assert_rooms_are_sound(&rooms);
        // The partition's ends are put on the walls it meets: those stay straight, and nothing of the 12 m² is lost.
        assert_eq!((rooms[0].polygon.points.len(), rooms[1].polygon.points.len()), (4, 4));
        assert_near(rooms[0].area_m2, 6.0, 2.0e-3);
        assert_near(rooms[1].area_m2, 6.0, 2.0e-3);
        assert_near(rooms[0].area_m2 + rooms[1].area_m2, 12.0, 1.0e-4);
        assert_near(rooms[0].perimeter_m, 10.0, 2.0e-3);
        assert!(rooms[0].centroid.distance(p(1.0, 1.5)) < 2.0e-3 && rooms[1].centroid.distance(p(3.0, 1.5)) < 2.0e-3);
    }

    // A partition that stops three centimetres short does not.
    let mut doc = rectangle();
    doc.walls.push(raw_wall("partition", (2.0, 0.03), (2.0, 3.0)));
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 1);
    assert_close(rooms[0].area_m2, 12.0);

    // Walls drawn twice, or over a part of another one, change nothing.
    let mut doc = rectangle();
    doc.walls.push(raw_wall("again", (4.0, 0.0), (0.0, 0.0)));
    doc.walls.push(raw_wall("part", (1.0, 0.0), (3.0, 0.0)));
    doc.walls.push(raw_wall("nearly", (0.0, 3.004), (4.0, 2.996)));
    doc.walls.push(raw_wall("longer", (0.0, -2.0), (0.0, 5.0)));
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 1);
    assert_near(rooms[0].area_m2, 12.0, 0.02);
}

#[test]
fn detect_islands_inside_a_room() {
    // A free-standing block of walls in the middle of a hall.
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall_chain(&mut doc, &[p(4.0, 4.0), p(6.0, 4.0), p(6.0, 6.0), p(4.0, 6.0)], true, 0.2, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 2);
    assert_rooms_are_sound(&rooms);
    let hall = rooms.iter().find(|r| r.area_m2 > 50.0).unwrap();
    let core = rooms.iter().find(|r| r.area_m2 < 50.0).unwrap();
    assert_ring(&hall.polygon, &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)]);
    assert_close(hall.area_m2, 96.0);
    assert_close(hall.perimeter_m, 48.0);
    assert_vec(hall.centroid, p(5.0, 5.0));
    assert_eq!(hall.holes.len(), 1);
    assert_ring(&hall.holes[0], &[p(4.0, 4.0), p(4.0, 6.0), p(6.0, 6.0), p(6.0, 4.0)]);
    assert!(hall.contains(p(1.0, 1.0)) && !hall.contains(p(5.0, 5.0)) && !hall.contains(p(11.0, 5.0)));
    assert_ring(&core.polygon, &[p(4.0, 4.0), p(6.0, 4.0), p(6.0, 6.0), p(4.0, 6.0)]);
    assert_close(core.area_m2, 4.0);
    assert!(core.holes.is_empty() && core.contains(p(5.0, 5.0)));

    // An island off centre pulls the hall's centre of area away from it.
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall_chain(&mut doc, &[p(6.0, 1.0), p(9.0, 1.0), p(9.0, 3.0), p(6.0, 3.0)], true, 0.2, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    let hall = rooms.iter().find(|r| r.area_m2 > 50.0).unwrap();
    assert_close(hall.area_m2, 94.0);
    assert_vec(hall.centroid, p((500.0 - 6.0 * 7.5) / 94.0, (500.0 - 6.0 * 2.0) / 94.0));

    // An island inside an island's room belongs to the innermost room around it.
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(12.0, 0.0), p(12.0, 12.0), p(0.0, 12.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall_chain(&mut doc, &[p(2.0, 2.0), p(10.0, 2.0), p(10.0, 10.0), p(2.0, 10.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall_chain(&mut doc, &[p(5.0, 5.0), p(7.0, 5.0), p(7.0, 7.0), p(5.0, 7.0)], true, 0.2, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 3);
    assert_rooms_are_sound(&rooms);
    let mut areas: Vec<f32> = rooms.iter().map(|r| r.area_m2).collect();
    areas.sort_by(f32::total_cmp);
    assert_close(areas[0], 4.0);
    assert_close(areas[1], 60.0);
    assert_close(areas[2], 80.0);
    assert!(rooms.iter().filter(|r| r.contains(p(1.0, 1.0))).count() == 1 && rooms.iter().filter(|r| r.contains(p(3.0, 3.0))).count() == 1 && rooms.iter().filter(|r| r.contains(p(6.0, 6.0))).count() == 1);

    // Tie the block to the hall's wall and it is no island any more: the hall's boundary runs around it.
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall_chain(&mut doc, &[p(4.0, 4.0), p(6.0, 4.0), p(6.0, 6.0), p(4.0, 6.0)], true, 0.2, 2.7).unwrap();
    plan::add_wall(&mut doc, p(6.0, 5.0), p(10.0, 5.0), 0.2, 2.7).unwrap();
    let rooms = plan::detect_rooms(&doc);
    assert_eq!(rooms.len(), 2);
    assert_rooms_are_sound(&rooms);
    let hall = rooms.iter().find(|r| r.area_m2 > 50.0).unwrap();
    assert_close(hall.area_m2, 96.0);
    assert_close(hall.perimeter_m, 40.0 + 8.0 + 2.0 * 4.0);
    assert_vec(hall.centroid, p(5.0, 5.0));
    assert!(hall.holes.is_empty());
    assert_eq!(hall.polygon.points.len(), 12);
    assert_close(rooms.iter().find(|r| r.area_m2 < 50.0).unwrap().area_m2, 4.0);
}

/// A random plan on a grid of square cells, and the cells grouped into the rooms the plan must have.
struct GridPlan {
    doc: FloorplanDoc,
    /// For every cell, row by row, the number of its room.
    room_of_cell: Vec<usize>,
    /// Cells per room.
    room_sizes: Vec<usize>,
}

fn grid_plan(rng: &mut XorShift, cols: usize, rows: usize, cell: f32, jitter: f32) -> GridPlan {
    // Which unit edges of the grid carry a wall: the outline always, the rest at random.
    let h: Vec<Vec<bool>> = (0..=rows).map(|r| (0..cols).map(|_| r == 0 || r == rows || rng.chance(0.55)).collect()).collect();
    let v: Vec<Vec<bool>> = (0..rows).map(|_| (0..=cols).map(|c| c == 0 || c == cols || rng.chance(0.55)).collect()).collect();

    // Runs of edges on one line become walls of random length, so that walls meet at corners, T-junctions and crossings.
    let mut walls: Vec<((f32, f32), (f32, f32))> = Vec::new();
    let mut emit = |rng: &mut XorShift, a: (f32, f32), b: (f32, f32)| {
        let mut j = |x: f32| x + rng.range(-jitter, jitter);
        let (a, b) = ((j(a.0), j(a.1)), (j(b.0), j(b.1)));
        walls.push(if rng.chance(0.5) { (a, b) } else { (b, a) });
    };
    for (r, line) in h.iter().enumerate() {
        let mut start: Option<usize> = None;
        for c in 0..=cols {
            let present = c < cols && line[c];
            if let Some(s) = start
                && (!present || rng.chance(0.4))
            {
                emit(rng, (s as f32 * cell, r as f32 * cell), (c as f32 * cell, r as f32 * cell));
                start = None;
            }
            if present && start.is_none() {
                start = Some(c);
            }
        }
    }
    for c in 0..=cols {
        let mut start: Option<usize> = None;
        for r in 0..=rows {
            let present = r < rows && v[r][c];
            if let Some(s) = start
                && (!present || rng.chance(0.4))
            {
                emit(rng, (c as f32 * cell, s as f32 * cell), (c as f32 * cell, r as f32 * cell));
                start = None;
            }
            if present && start.is_none() {
                start = Some(r);
            }
        }
    }
    for i in (1..walls.len()).rev() {
        walls.swap(i, rng.below(i + 1));
    }

    // Two cells are in one room when the edge between them carries no wall.
    let mut parent: Vec<usize> = (0..cols * rows).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for r in 0..rows {
        for c in 0..cols {
            if c + 1 < cols && !v[r][c + 1] {
                let (x, y) = (root(&mut parent, r * cols + c), root(&mut parent, r * cols + c + 1));
                parent[x] = y;
            }
            if r + 1 < rows && !h[r + 1][c] {
                let (x, y) = (root(&mut parent, r * cols + c), root(&mut parent, (r + 1) * cols + c));
                parent[x] = y;
            }
        }
    }
    let mut numbers: Vec<Option<usize>> = vec![None; cols * rows];
    let mut room_sizes: Vec<usize> = Vec::new();
    let mut room_of_cell = Vec::with_capacity(cols * rows);
    for i in 0..cols * rows {
        let top = root(&mut parent, i);
        let number = *numbers[top].get_or_insert_with(|| {
            room_sizes.push(0);
            room_sizes.len() - 1
        });
        room_sizes[number] += 1;
        room_of_cell.push(number);
    }
    GridPlan { doc: doc_of_walls(&walls), room_of_cell, room_sizes }
}

/// Detect the rooms of a random grid plan and check them against the cells: every cell is in exactly one room, cells of
/// one group share it, and each room is as large as its cells.
fn check_grid_plan(rng: &mut XorShift, jitter: f32, area_tolerance_per_cell: f32) {
    let cols = 2 + rng.below(5);
    let rows = 2 + rng.below(4);
    let cell = [1.0, 1.5, 2.5][rng.below(3)];
    let grid = grid_plan(rng, cols, rows, cell, jitter);
    let rooms = plan::detect_rooms(&grid.doc);
    let describe = || format!("{cols} x {rows} cells of {cell}: {:?}", grid.doc.walls.iter().map(|w| ((w.a.x, w.a.y), (w.b.x, w.b.y))).collect::<Vec<_>>());
    assert_eq!(rooms.len(), grid.room_sizes.len(), "{}", describe());
    assert_rooms_are_sound(&rooms);

    let mut detected_for: Vec<Option<usize>> = vec![None; grid.room_sizes.len()];
    for r in 0..rows {
        for c in 0..cols {
            let centre = p((c as f32 + 0.5) * cell, (r as f32 + 0.5) * cell);
            let holders: Vec<usize> = (0..rooms.len()).filter(|&k| rooms[k].contains(centre)).collect();
            assert_eq!(holders.len(), 1, "cell ({c}, {r}) is in {} rooms; {}", holders.len(), describe());
            let expected = grid.room_of_cell[r * cols + c];
            match detected_for[expected] {
                None => detected_for[expected] = Some(holders[0]),
                Some(k) => assert_eq!(k, holders[0], "cells of one room were split; {}", describe()),
            }
        }
    }
    let mut used = BTreeSet::new();
    for (number, detected) in detected_for.iter().enumerate() {
        let k = detected.unwrap();
        assert!(used.insert(k), "two rooms were merged; {}", describe());
        let cells = grid.room_sizes[number] as f32;
        assert_near(rooms[k].area_m2, cells * cell * cell, area_tolerance_per_cell * cells);
    }
    let total: f32 = rooms.iter().map(|r| r.area_m2).sum();
    assert_near(total, (cols * rows) as f32 * cell * cell, area_tolerance_per_cell * (cols * rows) as f32);
}

#[test]
fn detect_rooms_of_random_grid_plans() {
    let mut rng = XorShift(0x853C_49E6_748F_EA9B);
    for _ in 0..300 {
        check_grid_plan(&mut rng, 0.0, 1.0e-3);
    }
}

#[test]
fn detect_rooms_of_random_grid_plans_drawn_two_millimetres_off() {
    let mut rng = XorShift(0xDA94_2042_E4DD_58B5);
    for _ in 0..300 {
        check_grid_plan(&mut rng, 0.002, 0.05);
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

#[test]
fn validate_lists_every_problem_in_document_order() {
    assert_eq!(plan::validate(&FloorplanDoc::default()), []);
    assert_eq!(plan::validate(&stacked()), []);

    let mut doc = FloorplanDoc::default();
    let wall = |id: &str, a: (f32, f32), b: (f32, f32), thickness_m: f32, height_m: f32| FloorplanWall { id: id.into(), a: pt(a.0, a.1), b: pt(b.0, b.1), thickness_m, height_m };
    doc.walls = vec![
        wall("wall-1", (0.0, 0.0), (4.0, 0.0), 0.2, 2.7),
        wall("wall-1", (0.0, 5.0), (4.0, 5.0), 0.2, 2.7),
        wall("", (0.0, 6.0), (4.0, 6.0), 0.2, 2.7),
        wall("nan", (f32::NAN, 0.0), (4.0, 9.0), 0.2, 2.7),
        wall("flat", (0.0, 7.0), (4.0, 7.0), 0.0, -1.0),
        wall("dot", (1.0, 1.0), (1.0, 1.01), 0.2, 2.7),
        wall("twin", (4.0, 0.004), (0.0, 0.0), 0.2, 2.7),
    ];
    let room = |id: &str, origin: (f32, f32), width_m: f32, depth_m: f32| FloorplanRoom { id: id.into(), label: String::new(), origin: pt(origin.0, origin.1), width_m, depth_m };
    doc.rooms = vec![room("r1", (0.0, 0.0), 4.0, 3.0), room("r2", (0.0, 0.0), 0.0, 3.0), room("r3", (f32::NAN, 0.0), 4.0, f32::NAN)];
    let opening = |id: &str, wall_id: &str, offset_m: f32, width_m: f32, height_m: f32, sill_m: f32| FloorplanOpening {
        id: id.into(),
        wall_id: wall_id.into(),
        kind: OpeningKind::Door,
        offset_m,
        width_m,
        height_m,
        sill_m,
        hinge_at_end: false,
        swing_right: false,
    };
    doc.openings = vec![
        opening("o1", "wall-1", 0.5, 0.9, 2.1, 0.0),
        opening("o2", "ghost", 0.5, 0.9, 2.1, 0.0),
        opening("o3", "wall-1", 3.5, 0.9, 2.1, 0.0),
        opening("o4", "wall-1", 1.0, 0.9, 2.1, 0.0),
        opening("o5", "wall-1", 2.2, 0.8, 1.2, 2.0),
        opening("o6", "wall-1", 2.0, -1.0, 0.0, -0.5),
        opening("o7", "wall-1", f32::NAN, 0.3, 2.1, 0.0),
        opening("o8", "wall-1", -0.5, 0.4, 2.1, 0.0),
        opening("o9", "ghost", 0.0, 0.0, 2.1, 0.0),
    ];
    doc.dimensions = vec![
        FloorplanDimension { id: "d1".into(), a: pt(0.0, 0.0), b: pt(4.0, 0.0), offset_m: 0.5 },
        FloorplanDimension { id: "d2".into(), a: pt(1.0, 1.0), b: pt(1.0, 1.0), offset_m: 0.5 },
        FloorplanDimension { id: "d3".into(), a: pt(0.0, 0.0), b: pt(4.0, 0.0), offset_m: f32::NAN },
        FloorplanDimension { id: "d1".into(), a: pt(0.0, 1.0), b: pt(4.0, 1.0), offset_m: 0.5 },
    ];
    doc.roads = vec![
        FloorplanRoad { id: "road1".into(), points: vec![pt(0.0, -5.0), pt(9.0, -5.0)], width_m: 6.0 },
        FloorplanRoad { id: "road2".into(), points: vec![pt(0.0, -5.0)], width_m: 0.0 },
        FloorplanRoad { id: "road3".into(), points: vec![pt(0.0, -5.0), pt(f32::INFINITY, -5.0)], width_m: 6.0 },
    ];
    let fixture = |id: &str, width_m: f32, depth_m: f32, rotation_deg: f32| FloorplanFixture { id: id.into(), kind: "chair".into(), label: String::new(), origin: pt(1.0, 1.0), width_m, depth_m, rotation_deg };
    doc.fixtures = vec![fixture("f1", 0.45, 0.45, 0.0), fixture("f2", 0.0, f32::NAN, 0.0), fixture("f3", 0.45, 0.45, f32::NAN)];

    let id = |s: &str| s.to_owned();
    let expected = vec![
        PlanIssue::DuplicateId { id: id("wall-1") },
        PlanIssue::DuplicateId { id: id("") },
        PlanIssue::NotFinite { id: id("nan") },
        PlanIssue::BadSize { id: id("flat"), field: "thickness_m" },
        PlanIssue::BadSize { id: id("flat"), field: "height_m" },
        PlanIssue::ZeroLengthWall { wall_id: id("dot") },
        PlanIssue::DuplicateWall { wall_id: id("twin"), duplicate_of: id("wall-1") },
        PlanIssue::BadSize { id: id("r2"), field: "width_m" },
        PlanIssue::NotFinite { id: id("r3") },
        PlanIssue::BadSize { id: id("r3"), field: "depth_m" },
        PlanIssue::OpeningMissingWall { opening_id: id("o2"), wall_id: id("ghost") },
        PlanIssue::OpeningOutsideWall { opening_id: id("o3"), wall_id: id("wall-1") },
        PlanIssue::OpeningsOverlap { opening_id: id("o4"), other_id: id("o1"), wall_id: id("wall-1") },
        PlanIssue::OpeningTallerThanWall { opening_id: id("o5"), wall_id: id("wall-1") },
        PlanIssue::BadSize { id: id("o6"), field: "width_m" },
        PlanIssue::BadSize { id: id("o6"), field: "height_m" },
        PlanIssue::BadSize { id: id("o6"), field: "sill_m" },
        PlanIssue::NotFinite { id: id("o7") },
        PlanIssue::OpeningOutsideWall { opening_id: id("o8"), wall_id: id("wall-1") },
        PlanIssue::BadSize { id: id("o9"), field: "width_m" },
        PlanIssue::OpeningMissingWall { opening_id: id("o9"), wall_id: id("ghost") },
        PlanIssue::DuplicateId { id: id("d1") },
        PlanIssue::ZeroLengthDimension { dimension_id: id("d2") },
        PlanIssue::NotFinite { id: id("d3") },
        PlanIssue::RoadTooFewPoints { road_id: id("road2") },
        PlanIssue::BadSize { id: id("road2"), field: "width_m" },
        PlanIssue::NotFinite { id: id("road3") },
        PlanIssue::BadSize { id: id("f2"), field: "width_m" },
        PlanIssue::BadSize { id: id("f2"), field: "depth_m" },
        PlanIssue::NotFinite { id: id("f3") },
    ];
    let issues = plan::validate(&doc);
    assert_eq!(issues, expected);

    // Each issue names its item, reads as a sentence, and only the two harmless kinds are warnings.
    let ids: Vec<&str> = issues.iter().map(|i| i.item_id()).collect();
    assert_eq!(&ids[..7], ["wall-1", "", "nan", "flat", "flat", "dot", "twin"]);
    assert_eq!(&ids[10..14], ["o2", "o3", "o4", "o5"]);
    assert_eq!(issues[6].to_string(), "wall `twin` repeats wall `wall-1`");
    assert_eq!(issues[12].to_string(), "openings `o4` and `o1` overlap on wall `wall-1`");
    assert!(issues.iter().all(|i| !i.to_string().is_empty()));
    let warnings: Vec<usize> = (0..issues.len()).filter(|&k| issues[k].is_warning()).collect();
    assert_eq!(warnings, [6, 13]);

    // Openings that touch, or that fill their wall exactly, are fine.
    let mut doc = single_wall(1.8);
    doc.openings = vec![opening("o1", "wall-1", 0.0, 0.9, 2.7, 0.0), opening("o2", "wall-1", 0.9, 0.9, 1.7, 1.0)];
    assert_eq!(plan::validate(&doc), []);

    // Errors read as sentences too.
    for error in [
        PlanError::NotFound("x".into()),
        PlanError::NotFinite("a"),
        PlanError::NonPositive("width_m"),
        PlanError::Negative("sill_m"),
        PlanError::OutOfRange("a"),
        PlanError::TooShort,
        PlanError::TooFewPoints,
        PlanError::OpeningDoesNotFit,
        PlanError::WallTooShortForOpenings("x".into()),
        PlanError::SplitInsideOpening("x".into()),
        PlanError::IndexOutOfRange(3),
    ] {
        assert!(!error.to_string().is_empty());
    }
    assert_eq!(PlanError::NonPositive("width_m").to_string(), "`width_m` must be greater than zero");
}

/// A coordinate as a careless caller might pass it: mostly on or near the half-metre grid, now and then nonsense.
fn wild(rng: &mut XorShift) -> f32 {
    match rng.below(50) {
        0 => f32::NAN,
        1 => f32::INFINITY,
        2 => -3.0e6,
        3 => 0.0,
        _ => {
            let x = rng.range(-12.0, 12.0);
            if rng.chance(0.6) { (x * 2.0).round() / 2.0 } else { x }
        }
    }
}

fn wild_point(rng: &mut XorShift) -> Vec2 {
    p(wild(rng), wild(rng))
}

fn wild_size(rng: &mut XorShift) -> f32 {
    match rng.below(30) {
        0 => f32::NAN,
        1 => 0.0,
        2 => -1.0,
        3 => 1.0e-3,
        _ => rng.range(0.05, 3.0),
    }
}

/// The id of a random item of a list, or now and then one that does not exist.
fn some_id<T>(rng: &mut XorShift, items: &[T], id: impl Fn(&T) -> &String) -> String {
    if items.is_empty() || rng.chance(0.05) { "ghost".to_owned() } else { id(&items[rng.below(items.len())]).clone() }
}

fn all_ids(doc: &FloorplanDoc) -> Vec<&String> {
    doc.walls
        .iter()
        .map(|w| &w.id)
        .chain(doc.rooms.iter().map(|r| &r.id))
        .chain(doc.openings.iter().map(|o| &o.id))
        .chain(doc.dimensions.iter().map(|d| &d.id))
        .chain(doc.roads.iter().map(|r| &r.id))
        .chain(doc.fixtures.iter().map(|f| &f.id))
        .collect()
}

/// One random editing operation; `Err` means the engine refused it.
fn random_edit(rng: &mut XorShift, doc: &mut FloorplanDoc) -> Result<(), PlanError> {
    let wall = some_id(rng, &doc.walls, |w| &w.id);
    let opening = some_id(rng, &doc.openings, |o| &o.id);
    let room = some_id(rng, &doc.rooms, |r| &r.id);
    let dimension = some_id(rng, &doc.dimensions, |d| &d.id);
    let road = some_id(rng, &doc.roads, |r| &r.id);
    let fixture = some_id(rng, &doc.fixtures, |f| &f.id);
    let end = if rng.chance(0.5) { WallEnd::A } else { WallEnd::B };
    let kind = if rng.chance(0.5) { OpeningKind::Door } else { OpeningKind::Window };
    let size = OpeningSize { width_m: wild_size(rng), height_m: wild_size(rng), sill_m: if rng.chance(0.5) { 0.0 } else { wild_size(rng) } };
    match rng.below(46) {
        0..=4 => plan::add_wall(doc, wild_point(rng), wild_point(rng), wild_size(rng), wild_size(rng)).map(drop),
        5 | 6 => {
            let points: Vec<Vec2> = (0..2 + rng.below(4)).map(|_| wild_point(rng)).collect();
            plan::add_wall_chain(doc, &points, rng.chance(0.5), wild_size(rng), wild_size(rng)).map(drop)
        }
        7..=9 => plan::move_wall(doc, &wall, wild_point(rng), rng.chance(0.7)).map(drop),
        10..=12 => {
            // Half of the time onto the end of another wall, to make joints.
            let to = match plan::find_wall(doc, &some_id(rng, &doc.walls, |w| &w.id)) {
                Some(other) if rng.chance(0.5) => plan::wall_end(other, WallEnd::A),
                _ => wild_point(rng),
            };
            plan::move_wall_endpoint(doc, &wall, end, to, rng.chance(0.7)).map(drop)
        }
        13 => plan::set_wall_length(doc, &wall, wild_size(rng) * 3.0).map(drop),
        14 | 15 => plan::split_wall(doc, &wall, wild_point(rng)).map(drop),
        16 => plan::delete_wall(doc, &wall).map(drop),
        17 => plan::set_wall_size(doc, &wall, wild_size(rng), wild_size(rng) * 2.0),
        18..=22 => plan::add_opening(doc, &wall, kind, wild(rng), size).map(drop),
        23 | 24 => plan::move_opening(doc, &opening, wild(rng)).map(drop),
        25 => plan::resize_opening(doc, &opening, size).map(drop),
        26 => plan::move_opening_to_wall(doc, &opening, &wall, wild(rng)).map(drop),
        27 => plan::delete_opening(doc, &opening).map(drop),
        28 => plan::set_opening_swing(doc, &opening, rng.chance(0.5), rng.chance(0.5)),
        29 => plan::add_room(doc, "Room", wild_point(rng), wild_size(rng) * 2.0, wild_size(rng) * 2.0).map(drop),
        30 => plan::add_room_between(doc, "Room", wild_point(rng), wild_point(rng)).map(drop),
        31 => match rng.below(4) {
            0 => plan::move_room(doc, &room, wild_point(rng)),
            1 => plan::resize_room(doc, &room, wild_size(rng), wild_size(rng)),
            2 => plan::set_room_rect(doc, &room, Rect2 { min: wild_point(rng), max: wild_point(rng) }),
            _ => plan::rename_room(doc, &room, "Renamed"),
        },
        32 => plan::room_to_walls(doc, &room, wild_size(rng), wild_size(rng)).map(drop),
        33 => plan::delete_room(doc, &room).map(drop),
        34 => plan::add_dimension(doc, wild_point(rng), wild_point(rng), wild(rng)).map(drop),
        35 => match rng.below(4) {
            0 => plan::move_dimension(doc, &dimension, wild_point(rng)),
            1 => plan::set_dimension_points(doc, &dimension, wild_point(rng), wild_point(rng)),
            2 => plan::set_dimension_offset(doc, &dimension, wild(rng)),
            _ => plan::delete_dimension(doc, &dimension).map(drop),
        },
        36 => {
            let points: Vec<Vec2> = (0..1 + rng.below(4)).map(|_| wild_point(rng)).collect();
            plan::add_road(doc, &points, wild_size(rng) * 3.0).map(drop)
        }
        37 => match rng.below(4) {
            0 => plan::move_road(doc, &road, wild_point(rng)),
            1 => plan::move_road_point(doc, &road, rng.below(5), wild_point(rng)),
            2 => plan::set_road_width(doc, &road, wild_size(rng)),
            _ => plan::delete_road(doc, &road).map(drop),
        },
        38 => {
            let kind = if rng.chance(0.1) { "spaceship" } else { plan::FIXTURE_CATALOGUE[rng.below(plan::FIXTURE_CATALOGUE.len())].kind };
            plan::add_fixture(doc, kind, wild_point(rng), wild(rng) * 30.0).map(drop)
        }
        39 => plan::add_custom_fixture(doc, "block", "Block", wild_point(rng), wild_size(rng), wild_size(rng), wild(rng) * 30.0).map(drop),
        40 => match rng.below(5) {
            0 => plan::move_fixture(doc, &fixture, wild_point(rng)),
            1 => plan::rotate_fixture(doc, &fixture, wild(rng) * 30.0),
            2 => plan::resize_fixture(doc, &fixture, wild_size(rng), wild_size(rng)),
            3 => plan::rename_fixture(doc, &fixture, "Renamed"),
            _ => plan::delete_fixture(doc, &fixture).map(drop),
        },
        41..=44 => match plan::hit_test(doc, wild_point(rng), 0.3, &BTreeSet::new()) {
            Some(hit) => plan::move_item(doc, &hit, wild_point(rng)),
            None => Ok(()),
        },
        _ => match plan::hit_test(doc, wild_point(rng), 0.3, &BTreeSet::new()) {
            Some(hit) => plan::delete_item(doc, &hit),
            None => Ok(()),
        },
    }
}

#[test]
fn no_sequence_of_edits_damages_a_document() {
    let mut rng = XorShift(0x6A09_E667_F3BC_C908);
    let (mut accepted, mut refused) = (0, 0);
    for _ in 0..12 {
        let mut doc = FloorplanDoc::default();
        for step in 0..700 {
            let before = doc.clone();
            match random_edit(&mut rng, &mut doc) {
                Ok(()) => accepted += 1,
                Err(error) => {
                    refused += 1;
                    assert_eq!(doc, before, "refused with `{error}` but changed the document");
                }
            }
            // Only the two harmless kinds of issue can appear.
            let damage: Vec<PlanIssue> = plan::validate(&doc).into_iter().filter(|i| !i.is_warning()).collect();
            assert!(damage.is_empty(), "step {step}: {damage:?}\nbefore: {before:?}\nafter: {doc:?}");
            // Ids stay unique across the whole document.
            let ids = all_ids(&doc);
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());

            if step % 25 == 0 {
                // Everything that reads the document copes with it.
                let json = serde_json::to_string(&doc).unwrap();
                assert_eq!(serde_json::from_str::<FloorplanDoc>(&json).unwrap(), doc);
                assert_rooms_are_sound(&plan::detect_rooms(&doc));
                let blockout = serde_json::to_string(&compile_floorplan(&doc)).unwrap();
                assert!(!blockout.replace("\"opening_id\":null", "").contains("null"), "a number that is not finite reached the blockout");
                let imported = plan::import_dxf_with(&export_floorplan_dxf(&doc), &DxfImportOptions::default()).unwrap();
                assert_eq!(imported.doc.walls.len(), doc.walls.len());
                assert_eq!(imported.doc.roads.len(), doc.roads.len());
                if let Some(b) = plan::bounds(&doc) {
                    assert!(b.min.x.is_finite() && b.min.y.is_finite() && b.max.x.is_finite() && b.max.y.is_finite());
                }
            }
            // Keep the plan small enough to stay interesting.
            while doc.walls.len() > 40 {
                let victim = doc.walls[rng.below(doc.walls.len())].id.clone();
                plan::delete_wall(&mut doc, &victim).unwrap();
            }
        }
    }
    // The loop is only worth something if both outcomes are common.
    assert!(accepted > 2000 && refused > 1000, "{accepted} accepted, {refused} refused");
}

// ---------------------------------------------------------------------------
// DXF
// ---------------------------------------------------------------------------

/// Read DXF text the strict way: every line is a group code followed by a line with its value.
fn dxf_groups(text: &str) -> Vec<(i32, String)> {
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len() % 2, 0, "a DXF file is pairs of lines");
    lines
        .chunks(2)
        .map(|pair| {
            let code = pair[0].parse::<i32>().unwrap_or_else(|_| panic!("`{}` is not a group code", pair[0]));
            (code, pair[1].to_owned())
        })
        .collect()
}

/// The entities of the `ENTITIES` section, each as its groups starting with `(0, kind)`.
fn dxf_entities(text: &str) -> Vec<Vec<(i32, String)>> {
    let groups = dxf_groups(text);
    let start = groups.windows(2).position(|w| w[0] == (0, "SECTION".to_owned()) && w[1] == (2, "ENTITIES".to_owned())).expect("an ENTITIES section") + 2;
    let mut entities: Vec<Vec<(i32, String)>> = Vec::new();
    for group in &groups[start..] {
        if *group == (0, "ENDSEC".to_owned()) {
            break;
        }
        if group.0 == 0 {
            entities.push(Vec::new());
        }
        entities.last_mut().expect("the section starts with an entity").push(group.clone());
    }
    entities
}

fn kind_of(entity: &[(i32, String)]) -> &str {
    &entity[0].1
}

fn value_of(entity: &[(i32, String)], code: i32) -> &str {
    entity.iter().find(|g| g.0 == code).map(|g| g.1.as_str()).unwrap_or_else(|| panic!("{} has no group {code}", kind_of(entity)))
}

fn number_of(entity: &[(i32, String)], code: i32) -> f32 {
    value_of(entity, code).parse().unwrap()
}

/// A small house with one of everything.
fn house() -> FloorplanDoc {
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(6.0, 0.0), p(6.0, 4.0), p(0.0, 4.0)], true, plan::DEFAULT_WALL_THICKNESS_M, plan::DEFAULT_WALL_HEIGHT_M).unwrap();
    plan::add_wall(&mut doc, p(3.5, 0.0), p(3.5, 4.0), plan::DEFAULT_WALL_THICKNESS_M, plan::DEFAULT_WALL_HEIGHT_M).unwrap();
    plan::add_room(&mut doc, "Sala", p(0.0, 0.0), 3.5, 4.0).unwrap();
    plan::add_room(&mut doc, "Área de serviço", p(3.5, 0.0), 2.5, 4.0).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    plan::add_opening(&mut doc, "wall-3", OpeningKind::Window, 1.0, window()).unwrap();
    plan::add_road(&mut doc, &[p(-4.0, -5.0), p(10.0, -5.0), p(10.0, 2.0)], 6.0).unwrap();
    plan::add_fixture(&mut doc, "bed_double", p(1.5, 2.5), 90.0).unwrap();
    plan::add_custom_fixture(&mut doc, "crate", "", p(5.0, 1.0), 0.5, 0.5, 0.0).unwrap();
    plan::add_dimension(&mut doc, p(0.0, 0.0), p(6.0, 0.0), -0.75).unwrap();
    doc
}

#[test]
fn dxf_export_is_plain_r12_with_one_layer_per_kind() {
    let doc = house();
    let dxf = export_floorplan_dxf(&doc);

    // ASCII R12, in pairs of lines, from the header to EOF.
    assert!(dxf.is_ascii());
    assert!(dxf.starts_with("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n"));
    assert!(dxf.ends_with("0\nENDSEC\n0\nEOF\n"));
    assert!(!dxf.contains('\r'));
    let groups = dxf_groups(&dxf);
    assert_eq!(groups.iter().filter(|g| **g == (0, "SECTION".to_owned())).count(), 3);
    assert_eq!(groups.iter().filter(|g| **g == (0, "ENDSEC".to_owned())).count(), 3);

    // The layer table declares the layers the entities use.
    let layers: Vec<&str> = groups.windows(2).filter(|w| w[0] == (0, "LAYER".to_owned())).map(|w| w[1].1.as_str()).collect();
    assert_eq!(layers, ["WALLS", "ROOMS", "OPENINGS", "ROADS", "FIXTURES", "DIMENSIONS", "LABELS"]);
    assert_eq!(layers, [plan::DXF_LAYER_WALLS, plan::DXF_LAYER_ROOMS, plan::DXF_LAYER_OPENINGS, plan::DXF_LAYER_ROADS, plan::DXF_LAYER_FIXTURES, plan::DXF_LAYER_DIMENSIONS, plan::DXF_LAYER_LABELS]);

    // Only entities R12 knows: no LWPOLYLINE, and every POLYLINE is followed by its vertices and a SEQEND.
    let entities = dxf_entities(&dxf);
    let mut open_polyline: Option<(usize, String)> = None;
    for entity in &entities {
        let kind = kind_of(entity);
        assert!(["LINE", "POLYLINE", "VERTEX", "SEQEND", "ARC", "TEXT"].contains(&kind), "{kind} is not an R12 entity this export uses");
        assert!(layers.contains(&value_of(entity, 8)), "{kind} is on an undeclared layer");
        match kind {
            "POLYLINE" => {
                assert!(open_polyline.is_none());
                assert_eq!(value_of(entity, 66), "1");
                open_polyline = Some((0, value_of(entity, 8).to_owned()));
            }
            "VERTEX" => {
                let (count, layer) = open_polyline.as_mut().expect("a VERTEX belongs to a POLYLINE");
                assert_eq!(value_of(entity, 8), layer);
                *count += 1;
            }
            "SEQEND" => assert!(open_polyline.take().expect("a SEQEND closes a POLYLINE").0 >= 2),
            _ => assert!(open_polyline.is_none(), "{kind} inside a POLYLINE"),
        }
        for group in entity.iter().filter(|g| [10, 20, 30, 11, 21, 31, 40, 41, 50, 51].contains(&g.0)) {
            assert!(group.1.parse::<f32>().is_ok_and(f32::is_finite) && group.1.contains('.'), "group {} holds `{}`", group.0, group.1);
        }
    }
    assert!(open_polyline.is_none());

    let on = |kind: &str, layer: &str| entities.iter().filter(|e| kind_of(e) == kind && value_of(e, 8) == layer).collect::<Vec<_>>();
    // Walls: one LINE each, on the centre-line.
    let walls = on("LINE", "WALLS");
    assert_eq!(walls.len(), 5);
    assert_eq!(walls[1].as_slice(), [(0, "LINE"), (8, "WALLS"), (10, "6.0"), (20, "0.0"), (30, "0.0"), (11, "6.0"), (21, "4.0"), (31, "0.0")].map(|(c, v)| (c, v.to_owned())));
    assert!(dxf.contains("0\nLINE\n8\nWALLS\n10\n0.0\n20\n0.0\n30\n0.0\n11\n6.0\n21\n0.0\n31\n0.0\n"));
    // Rooms and fixtures: closed polylines of four vertices.
    let rooms = on("POLYLINE", "ROOMS");
    assert_eq!(rooms.len(), 2);
    assert!(rooms.iter().all(|e| value_of(e, 70) == "1"));
    assert_eq!(on("VERTEX", "ROOMS").len(), 8);
    assert!(dxf.contains("0\nVERTEX\n8\nROOMS\n10\n3.5\n20\n4.0\n30\n0.0\n"));
    assert_eq!((on("POLYLINE", "FIXTURES").len(), on("VERTEX", "FIXTURES").len()), (2, 8));
    // Roads: an open polyline as wide as the road.
    let roads = on("POLYLINE", "ROADS");
    assert_eq!(roads.len(), 1);
    assert_eq!((value_of(roads[0], 70), value_of(roads[0], 40), value_of(roads[0], 41)), ("0", "6.0", "6.0"));
    assert_eq!(on("VERTEX", "ROADS").len(), 3);
    // Openings: a footprint each; the door also has its leaf and its swing.
    assert_eq!((on("POLYLINE", "OPENINGS").len(), on("VERTEX", "OPENINGS").len(), on("LINE", "OPENINGS").len()), (2, 8, 1));
    let leaf = on("LINE", "OPENINGS")[0];
    assert_eq!((number_of(leaf, 10), number_of(leaf, 20), number_of(leaf, 11), number_of(leaf, 21)), (1.0, 0.0, 1.0, 0.9));
    let arcs = on("ARC", "OPENINGS");
    assert_eq!(arcs.len(), 1);
    assert_eq!((number_of(arcs[0], 10), number_of(arcs[0], 20), number_of(arcs[0], 40), number_of(arcs[0], 50), number_of(arcs[0], 51)), (1.0, 0.0, 0.9, 0.0, 90.0));
    // Dimensions: the line, two extension lines and the measure.
    let dimension_lines = on("LINE", "DIMENSIONS");
    assert_eq!(dimension_lines.len(), 3);
    assert_eq!((number_of(dimension_lines[0], 10), number_of(dimension_lines[0], 20), number_of(dimension_lines[0], 11), number_of(dimension_lines[0], 21)), (0.0, -0.75, 6.0, -0.75));
    let measures = on("TEXT", "DIMENSIONS");
    assert_eq!(measures.len(), 1);
    assert_eq!(value_of(measures[0], 1), "6.00 m");
    // Labels: five wall lengths, two rooms, the one fixture that has a name. Text is ASCII with \U+ escapes.
    let labels: Vec<&str> = on("TEXT", "LABELS").iter().map(|e| value_of(e, 1)).collect();
    assert_eq!(labels, ["6.00 m", "4.00 m", "6.00 m", "4.00 m", "4.00 m", "Sala 14.00 m2", "\\U+00C1rea de servi\\U+00E7o 10.00 m2", "Double bed"]);
    let vertical = on("TEXT", "LABELS")[1];
    assert_eq!((number_of(vertical, 50), number_of(vertical, 40), value_of(vertical, 72)), (90.0, 0.2, "1"));
    assert_eq!((number_of(vertical, 10), number_of(vertical, 20)), (number_of(vertical, 11), number_of(vertical, 21)));
    assert_close(number_of(vertical, 10), 6.0 - 0.075 - 0.15);
    assert_close(number_of(vertical, 20), 2.0);

    // A door hinged the other way swings clockwise; DXF arcs always run counter-clockwise.
    let mut doc = single_wall(4.0);
    let d = plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    plan::set_opening_swing(&mut doc, &d, true, false).unwrap();
    let dxf = export_floorplan_dxf(&doc);
    let arc = dxf_entities(&dxf).into_iter().find(|e| kind_of(e) == "ARC").unwrap();
    assert_eq!((number_of(&arc, 10), number_of(&arc, 40), number_of(&arc, 50), number_of(&arc, 51)), (1.9, 0.9, 90.0, 180.0));

    // An empty document and a damaged one still give a well-formed file.
    let empty = export_floorplan_dxf(&FloorplanDoc::default());
    assert!(dxf_entities(&empty).is_empty());
    assert_eq!(plan::import_dxf(&empty).unwrap().walls, []);
    let mut damaged = house();
    damaged.walls[0].a = pt(f32::NAN, 0.0);
    damaged.roads[0].points[1] = pt(f32::INFINITY, 0.0);
    damaged.fixtures[0].origin = pt(f32::NAN, f32::NAN);
    damaged.rooms[0].label = "line\nbreak".into();
    let dxf = export_floorplan_dxf(&damaged);
    assert!(dxf.is_ascii() && !dxf.contains("NaN") && !dxf.contains("inf"));
    assert_eq!(dxf_entities(&dxf).iter().filter(|e| kind_of(e) == "LINE" && value_of(e, 8) == "WALLS").count(), 4);
    assert!(dxf.contains("\n1\nline break 14.00 m2\n"));
}

#[test]
fn dxf_export_and_import_round_trip() {
    let doc = house();
    let dxf = export_floorplan_dxf(&doc);
    let import = plan::import_dxf_with(&dxf, &DxfImportOptions::default()).unwrap();

    // Walls come back exactly, with the default size (which is what the house was drawn with) and ids in order.
    assert_eq!(import.doc.walls, doc.walls);
    // Room rectangles come back; their names do not travel.
    assert_eq!(import.doc.rooms.len(), 2);
    for (back, room) in import.doc.rooms.iter().zip(&doc.rooms) {
        assert_eq!((back.origin, back.width_m, back.depth_m, back.id.as_str()), (room.origin, room.width_m, room.depth_m, room.id.as_str()));
    }
    assert_eq!(import.doc.rooms.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Room 1", "Room 2"]);
    // Roads come back with their width.
    assert_eq!(import.doc.roads, doc.roads);
    // The symbols of openings, fixtures and dimensions, and all the texts, are not turned into walls.
    assert!(import.doc.openings.is_empty() && import.doc.fixtures.is_empty() && import.doc.dimensions.is_empty());
    assert_eq!(import.unit_scale, 1.0);
    assert_eq!(import.entities_read, 5 + 2 + 1);
    // 2 opening footprints + door leaf + arc, 2 fixtures, 3 dimension lines + its text, 8 labels.
    assert_eq!(import.entities_skipped, 4 + 2 + 4 + 8);
    assert_eq!(plan::import_dxf(&dxf).unwrap(), import.doc);
    assert_eq!(plan::validate(&import.doc), []);
    let rooms = plan::detect_rooms(&import.doc);
    assert_eq!(rooms.len(), 2);
    assert_close(rooms[0].area_m2, 14.0);
    assert_close(rooms[1].area_m2, 10.0);

    // What was imported exports to a drawing that imports to the same document.
    let again = plan::import_dxf(&export_floorplan_dxf(&import.doc)).unwrap();
    assert_eq!(again, import.doc);

    // Any coordinate an f32 can hold survives the text form bit for bit.
    let mut rng = XorShift(0xB5AD_4ECE_DA1C_E2A9);
    let mut doc = FloorplanDoc::default();
    for i in 0..300 {
        let scale = [1.0, 0.1, 37.0, 1000.0][i % 4];
        let a = p(rng.range(-9.0, 9.0) * scale, rng.range(-9.0, 9.0) / 3.0 * scale);
        let b = p(a.x + rng.range(0.5, 9.0) * scale, a.y - rng.range(0.5, 9.0) * scale);
        if a.distance(b) < 0.05 {
            continue;
        }
        plan::add_wall(&mut doc, a, b, plan::DEFAULT_WALL_THICKNESS_M, plan::DEFAULT_WALL_HEIGHT_M).unwrap();
    }
    for _ in 0..40 {
        let points: Vec<Vec2> = (0..2 + rng.below(4)).map(|_| p(rng.range(-500.0, 500.0), rng.range(-500.0, 500.0))).collect();
        plan::add_road(&mut doc, &points, rng.range(2.0, 12.0)).unwrap();
    }
    assert!(doc.walls.len() > 250);
    let back = plan::import_dxf(&export_floorplan_dxf(&doc)).unwrap();
    assert_eq!(back.walls, doc.walls);
    assert_eq!(back.roads, doc.roads);

    // Other wall sizes can be asked for; nonsense falls back to the defaults.
    let tall = plan::import_dxf_with(&dxf, &DxfImportOptions { unit_scale: None, wall_thickness_m: 0.3, wall_height_m: 3.5 }).unwrap();
    assert!(tall.doc.walls.iter().all(|w| w.thickness_m == 0.3 && w.height_m == 3.5));
    let odd = plan::import_dxf_with(&dxf, &DxfImportOptions { unit_scale: Some(f32::NAN), wall_thickness_m: 0.0, wall_height_m: f32::NAN }).unwrap();
    assert_eq!(odd.doc.walls, doc_walls_of(&import.doc));
    assert_eq!(odd.unit_scale, 1.0);
    // An explicit scale wins: the same drawing read as centimetres.
    let small = plan::import_dxf_with(&dxf, &DxfImportOptions { unit_scale: Some(0.01), ..DxfImportOptions::default() }).unwrap();
    assert_eq!(small.unit_scale, 0.01);
    assert_vec(plan::wall_end(&small.doc.walls[0], WallEnd::B), p(0.06, 0.0));
    assert_close(small.doc.roads[0].width_m, 0.06);
}

fn doc_walls_of(doc: &FloorplanDoc) -> Vec<FloorplanWall> {
    doc.walls.clone()
}

/// A drawing as another program might write it: CR LF, padded codes and values, comments, sections and entities
/// this reader does not know, a block definition, a polyline without SEQEND, millimetres.
fn handwritten_dxf() -> String {
    let lines = [
        "999", "written by hand for the test",
        "  0", "SECTION", "  2", "HEADER",
        "  9", "$ACADVER", "  1", "AC1015",
        "  9", "$INSUNITS", " 70", "     4",
        "  9", "$EXTMIN", " 10", "0.0", " 20", "0.0",
        "  0", "ENDSEC",
        "  0", "SECTION", "  2", "CLASSES", "  0", "CLASS", "  1", "ACDBDICTIONARYWDFLT", "  0", "ENDSEC",
        "  0", "SECTION", "  2", "TABLES", "  0", "TABLE", "  2", "LAYER", "  0", "LAYER", "  2", "A-WALL", " 70", "0", "  0", "ENDTAB", "  0", "ENDSEC",
        // A block definition: its LINE must not become a wall.
        "  0", "SECTION", "  2", "BLOCKS",
        "  0", "BLOCK", "  8", "0", "  2", "CHAIR",
        "  0", "LINE", "  8", "0", " 10", "0", " 20", "0", " 11", "500", " 21", "0",
        "  0", "ENDBLK",
        "  0", "ENDSEC",
        "  0", "SECTION", "  2", "ENTITIES",
        // A LINE with a handle, a lower-case layer and padded numbers.
        "  0", "LINE", "  5", "2A", "  8", "paredes", " 10", "   0.0", " 20", "0", " 30", "0", " 11", "  4000.0  ", " 21", "0.0", " 31", "0",
        "999", "a comment between two entities",
        "  0", "CIRCLE", "  8", "0", " 10", "1000", " 20", "1000", " 40", "500",
        // An open LWPOLYLINE of four vertices, one with a bulge.
        "  0", "LWPOLYLINE", "  8", "A-WALL", " 90", "4", " 70", "0",
        " 10", "4000", " 20", "0",
        " 10", "4000", " 20", "3000", " 42", "0.5",
        " 10", "0", " 20", "3e3",
        " 10", "0", " 20", "0",
        // A closed old-style POLYLINE whose SEQEND is missing.
        "  0", "POLYLINE", "  8", "A-WALL", " 66", "1", " 70", "1",
        "  0", "VERTEX", "  8", "A-WALL", " 10", "1000", " 20", "1000", " 30", "0",
        "  0", "VERTEX", "  8", "A-WALL", " 10", "2.0E3", " 20", "1000",
        "  0", "VERTEX", " 10", "+1000.", " 20", "2000",
        "  0", "INSERT", "  8", "0", "  2", "CHAIR", " 10", "1500", " 20", "1500",
        // Paper space is not part of the model.
        "  0", "LINE", " 67", "1", "  8", "0", " 10", "0", " 20", "0", " 11", "9000", " 21", "9000",
        "  0", "TEXT", "  8", "0", " 10", "0", " 20", "0", " 40", "200", "  1", "",
        // Nothing to draw: a line without length and a polyline of one point.
        "  0", "LINE", "  8", "0", " 10", "7000", " 20", "7000", " 11", "7000", " 21", "7000",
        "  0", "LWPOLYLINE", "  8", "0", " 90", "1", " 70", "1", " 10", "100", " 20", "100",
        // A polyface mesh is a surface, not an outline.
        "  0", "POLYLINE", "  8", "0", " 66", "1", " 70", "64",
        "  0", "VERTEX", "  8", "0", " 10", "0", " 20", "0", " 70", "192",
        "  0", "VERTEX", "  8", "0", " 10", "9000", " 20", "0", " 70", "192",
        "  0", "SEQEND",
        "  0", "ENDSEC",
        "  0", "SECTION", "  2", "OBJECTS", "  0", "DICTIONARY", "  5", "C", "  0", "ENDSEC",
        "  0", "EOF",
        // Whatever follows the end of the file is not read.
        "  0", "LINE", "  8", "0", " 10", "0", " 20", "0", " 11", "1", " 21", "1",
    ];
    lines.join("\r\n") + "\r\n"
}

#[test]
fn dxf_import_reads_a_tolerant_dialect() {
    let text = handwritten_dxf();
    let import = plan::import_dxf_with(&text, &DxfImportOptions::default()).unwrap();
    // $INSUNITS 4 is millimetres.
    assert_eq!(import.unit_scale, 0.001);
    let got: Vec<((f32, f32), (f32, f32))> = import.doc.walls.iter().map(|w| ((w.a.x, w.a.y), (w.b.x, w.b.y))).collect();
    assert_eq!(
        got,
        [
            // The LINE.
            ((0.0, 0.0), (4.0, 0.0)),
            // The open LWPOLYLINE: three sides, the bulge read as a straight side.
            ((4.0, 0.0), (4.0, 3.0)),
            ((4.0, 3.0), (0.0, 3.0)),
            ((0.0, 3.0), (0.0, 0.0)),
            // The closed POLYLINE: two sides and the one that closes it.
            ((1.0, 1.0), (2.0, 1.0)),
            ((2.0, 1.0), (1.0, 2.0)),
            ((1.0, 2.0), (1.0, 1.0)),
        ]
    );
    assert_eq!(import.doc.walls.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["wall-1", "wall-2", "wall-3", "wall-4", "wall-5", "wall-6", "wall-7"]);
    assert!(import.doc.walls.iter().all(|w| w.thickness_m == plan::DEFAULT_WALL_THICKNESS_M && w.height_m == plan::DEFAULT_WALL_HEIGHT_M));
    assert!(import.doc.rooms.is_empty() && import.doc.roads.is_empty());
    assert_eq!(import.entities_read, 3);
    // CIRCLE, INSERT, the paper-space LINE, TEXT, the LINE without length, the one-point polyline, the mesh.
    assert_eq!(import.entities_skipped, 7);
    assert_eq!(plan::validate(&import.doc), []);
    // A room with a triangular island and the triangle itself.
    let rooms = plan::detect_rooms(&import.doc);
    assert_eq!(rooms.len(), 2);
    let mut areas: Vec<f32> = rooms.iter().map(|r| r.area_m2).collect();
    areas.sort_by(f32::total_cmp);
    assert_close(areas[0], 0.5);
    assert_close(areas[1], 11.5);

    // The same drawing with LF or bare CR line ends, with a byte order mark, with blank lines between groups, without EOF.
    let lf = text.replace("\r\n", "\n");
    let cr = text.replace("\r\n", "\r");
    let bom = format!("\u{feff}{text}");
    let spaced = text.replace("  0\r\nLINE", "\r\n   \r\n  0\r\nLINE");
    let cut = &lf[..lf.find("  0\nEOF").unwrap()];
    for variant in [lf.as_str(), cr.as_str(), bom.as_str(), spaced.as_str(), cut] {
        assert_eq!(plan::import_dxf(variant).unwrap(), import.doc);
    }
    // Lower case is not how DXF is written, but it reads.
    assert_eq!(plan::import_dxf(&lf.to_lowercase().replace("2.0e3", "2.0E3")).unwrap(), import.doc);

    // The scale can be given instead of read: taken as metres, the same numbers are a very large house.
    let metres = plan::import_dxf_with(&text, &DxfImportOptions { unit_scale: Some(1.0), ..DxfImportOptions::default() }).unwrap();
    assert_eq!(metres.unit_scale, 1.0);
    assert_eq!(ends(&metres.doc, "wall-1"), ((0.0, 0.0), (4000.0, 0.0)));
    // Without $INSUNITS the drawing is in metres; inches and feet are known too.
    let unitless = plan::import_dxf_with(&lf.replace("  9\n$INSUNITS\n 70\n     4\n", ""), &DxfImportOptions::default()).unwrap();
    assert_eq!(unitless.unit_scale, 1.0);
    let inches = plan::import_dxf_with(&lf.replace("     4\n", "1\n"), &DxfImportOptions::default()).unwrap();
    assert_eq!(inches.unit_scale, 0.0254);
    assert_close(plan::wall_length(&inches.doc.walls[0]), 101.6);
}

#[test]
fn dxf_import_understands_the_layers_of_the_export() {
    let entity = |lines: &[&str]| lines.join("\n") + "\n";
    let text = String::from("0\nSECTION\n2\nENTITIES\n")
        // A closed rectangle along the axes on ROOMS is a room, whatever corner it starts at.
        + &entity(&["0", "LWPOLYLINE", "8", "Rooms", "70", "1", "10", "5", "20", "4", "10", "1", "20", "4", "10", "1", "20", "2", "10", "5", "20", "2"])
        // A triangle on ROOMS is not: it gives walls.
        + &entity(&["0", "LWPOLYLINE", "8", "ROOMS", "70", "1", "10", "0", "20", "0", "10", "2", "20", "0", "10", "0", "20", "2"])
        // So does a rectangle that is not closed, and a single line.
        + &entity(&["0", "LWPOLYLINE", "8", "ROOMS", "70", "0", "10", "10", "20", "0", "10", "12", "20", "0", "10", "12", "20", "2", "10", "10", "20", "2"])
        + &entity(&["0", "LINE", "8", "ROOMS", "10", "20", "20", "0", "11", "21", "21", "0"])
        // ROADS: a wide LWPOLYLINE, a closed one (its first point is repeated at the end), a plain LINE with the default width.
        + &entity(&["0", "LWPOLYLINE", "8", "roads", "70", "0", "43", "7.5", "10", "0", "20", "-5", "10", "9", "20", "-5"])
        + &entity(&["0", "LWPOLYLINE", "8", "ROADS", "70", "1", "43", "3", "10", "0", "20", "-20", "10", "9", "20", "-20", "10", "9", "20", "-29"])
        + &entity(&["0", "LINE", "8", "ROADS", "10", "0", "20", "-40", "11", "9", "21", "-40"])
        // The symbol and text layers are not geometry to import.
        + &entity(&["0", "LINE", "8", "OPENINGS", "10", "0", "20", "0", "11", "1", "21", "1"])
        + &entity(&["0", "LINE", "8", "Fixtures", "10", "0", "20", "0", "11", "1", "21", "1"])
        + &entity(&["0", "LINE", "8", "DIMENSIONS", "10", "0", "20", "0", "11", "1", "21", "1"])
        + &entity(&["0", "LINE", "8", "LABELS", "10", "0", "20", "0", "11", "1", "21", "1"])
        // An entity without a layer is on layer 0: a wall. Coordinates beyond the editor's range are left out.
        + &entity(&["0", "LINE", "10", "30", "20", "0", "11", "31", "21", "0"])
        + &entity(&["0", "LINE", "8", "0", "10", "0", "20", "0", "11", "1e30", "21", "0"])
        + "0\nENDSEC\n0\nEOF\n";
    let import = plan::import_dxf_with(&text, &DxfImportOptions::default()).unwrap();
    assert_eq!(import.doc.rooms, [FloorplanRoom { id: "room-1".into(), label: "Room 1".into(), origin: pt(1.0, 2.0), width_m: 4.0, depth_m: 2.0 }]);
    let got: Vec<((f32, f32), (f32, f32))> = import.doc.walls.iter().map(|w| ((w.a.x, w.a.y), (w.b.x, w.b.y))).collect();
    assert_eq!(
        got,
        [
            ((0.0, 0.0), (2.0, 0.0)),
            ((2.0, 0.0), (0.0, 2.0)),
            ((0.0, 2.0), (0.0, 0.0)),
            ((10.0, 0.0), (12.0, 0.0)),
            ((12.0, 0.0), (12.0, 2.0)),
            ((12.0, 2.0), (10.0, 2.0)),
            ((20.0, 0.0), (21.0, 0.0)),
            ((30.0, 0.0), (31.0, 0.0)),
        ]
    );
    assert_eq!(
        import.doc.roads,
        [
            FloorplanRoad { id: "road-1".into(), points: vec![pt(0.0, -5.0), pt(9.0, -5.0)], width_m: 7.5 },
            FloorplanRoad { id: "road-2".into(), points: vec![pt(0.0, -20.0), pt(9.0, -20.0), pt(9.0, -29.0), pt(0.0, -20.0)], width_m: 3.0 },
            FloorplanRoad { id: "road-3".into(), points: vec![pt(0.0, -40.0), pt(9.0, -40.0)], width_m: plan::DEFAULT_ROAD_WIDTH_M },
        ]
    );
    assert_eq!((import.entities_read, import.entities_skipped), (8, 5));
    assert_eq!(plan::validate(&import.doc), []);
}

#[test]
fn dxf_import_reports_what_it_cannot_read() {
    assert_eq!(plan::import_dxf(""), Err(DxfError::Empty));
    assert_eq!(plan::import_dxf("  \n\r\n \n"), Err(DxfError::Empty));
    assert_eq!(plan::import_dxf("999\nonly a comment\n"), Err(DxfError::Empty));
    // Not DXF at all, and the binary flavour of DXF.
    assert_eq!(plan::import_dxf("hello\nworld\n"), Err(DxfError::BadGroupCode { line: 1 }));
    assert_eq!(plan::import_dxf("AutoCAD Binary DXF\r\n\u{1a}\0\0\0"), Err(DxfError::BadGroupCode { line: 1 }));
    assert_eq!(plan::import_dxf("0\nSECTION\n2\nENTITIES\nfoo\nbar\n"), Err(DxfError::BadGroupCode { line: 5 }));
    assert_eq!(plan::import_dxf("0\nSECTION\n2\nENTITIES\n1.5\nbar\n"), Err(DxfError::BadGroupCode { line: 5 }));
    // Cut off after a group code.
    assert_eq!(plan::import_dxf("0\nSECTION\n2\nENTITIES\n0"), Err(DxfError::MissingValue { line: 5 }));
    // A drawing without entities section.
    assert_eq!(plan::import_dxf("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n0\nENDSEC\n0\nEOF\n"), Err(DxfError::NoEntitiesSection));
    assert_eq!(plan::import_dxf("0\nEOF\n"), Err(DxfError::NoEntitiesSection));
    // Coordinates that are not numbers, with the line they are on.
    let bad = |value: &str| format!("0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n{value}\n20\n0\n11\n1\n21\n1\n0\nENDSEC\n0\nEOF\n");
    assert_eq!(plan::import_dxf(&bad("abc")), Err(DxfError::BadNumber { line: 10 }));
    assert_eq!(plan::import_dxf(&bad("")), Err(DxfError::BadNumber { line: 10 }));
    assert_eq!(plan::import_dxf(&bad("NaN")), Err(DxfError::BadNumber { line: 10 }));
    assert_eq!(plan::import_dxf(&bad("inf")), Err(DxfError::BadNumber { line: 10 }));
    assert_eq!(plan::import_dxf(&bad("1,5")), Err(DxfError::BadNumber { line: 10 }));
    assert_eq!(plan::import_dxf(&bad("3")).unwrap().walls.len(), 1);
    let bad_vertex = "0\nSECTION\n2\nENTITIES\n0\nPOLYLINE\n8\n0\n70\n1\n0\nVERTEX\n10\n0\n20\nx\n0\nSEQEND\n0\nENDSEC\n0\nEOF\n";
    assert_eq!(plan::import_dxf(bad_vertex), Err(DxfError::BadNumber { line: 16 }));
    // An entity that lacks a coordinate is left out, not an error; an empty section is an empty plan.
    let partial = plan::import_dxf_with("0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n5\n0\nENDSEC\n0\nEOF\n", &DxfImportOptions::default()).unwrap();
    assert_eq!((partial.doc.walls.len(), partial.entities_read, partial.entities_skipped), (0, 0, 1));
    let none = plan::import_dxf("0\nSECTION\n2\nENTITIES\n0\nENDSEC\n0\nEOF\n").unwrap();
    assert_eq!((none.walls.len(), none.rooms.len(), none.roads.len()), (0, 0, 0));
    for error in [DxfError::Empty, DxfError::BadGroupCode { line: 3 }, DxfError::MissingValue { line: 3 }, DxfError::BadNumber { line: 3 }, DxfError::NoEntitiesSection] {
        assert!(!error.to_string().is_empty());
    }
    assert_eq!(DxfError::BadNumber { line: 10 }.to_string(), "line 10: not a number");

    // Random bytes never panic the reader.
    let mut rng = XorShift(0x1F83_D9AB_FB41_BD6B);
    let alphabet = ["0", "8", "10", "20", "11", "21", "70", "66", "999", "SECTION", "ENTITIES", "ENDSEC", "LINE", "POLYLINE", "VERTEX", "SEQEND", "LWPOLYLINE", "EOF", "1.5", "-3", "1e400", "x", "", " ", "2"];
    for _ in 0..2000 {
        let text: String = (0..rng.below(60)).map(|_| alphabet[rng.below(alphabet.len())]).collect::<Vec<_>>().join(if rng.chance(0.5) { "\n" } else { "\r\n" });
        if let Ok(doc) = plan::import_dxf(&text) {
            assert_eq!(plan::validate(&doc).into_iter().filter(|i| !i.is_warning()).count(), 0);
        }
    }
}

// ---------------------------------------------------------------------------
// 3D blockout
// ---------------------------------------------------------------------------

#[track_caller]
fn assert_box(actual: &OrientedBox, center: [f32; 3], half_extents: [f32; 3], yaw_deg: f32) {
    for k in 0..3 {
        assert!((actual.center[k] - center[k]).abs() <= EPS && (actual.half_extents[k] - half_extents[k]).abs() <= EPS, "expected centre {center:?} half {half_extents:?}, got {actual:?}");
    }
    assert!((actual.yaw_deg - yaw_deg).abs() <= 1.0e-3, "expected yaw {yaw_deg}, got {actual:?}");
}

/// A JSON array of numbers as `f32`s.
#[track_caller]
fn floats(value: &serde_json::Value) -> Vec<f32> {
    value.as_array().unwrap_or_else(|| panic!("{value} is not an array")).iter().map(|x| x.as_f64().unwrap() as f32).collect()
}

#[track_caller]
fn assert_json_box(value: &serde_json::Value, center: [f32; 3], half_extents: [f32; 3], yaw_deg: f32) {
    let read = OrientedBox {
        center: floats(&value["center"]).try_into().unwrap(),
        half_extents: floats(&value["half_extents"]).try_into().unwrap(),
        yaw_deg: value["yaw_deg"].as_f64().unwrap() as f32,
    };
    assert_box(&read, center, half_extents, yaw_deg);
}

/// A 6 x 4 house: `wall-1` (the bottom one, 0.2 thick, 2.7 high) has a door at 1.0 and a window at 3.0.
fn house_with_door_and_window() -> FloorplanDoc {
    let mut doc = FloorplanDoc::default();
    plan::add_wall_chain(&mut doc, &[p(0.0, 0.0), p(6.0, 0.0), p(6.0, 4.0), p(0.0, 4.0)], true, 0.2, 2.7).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 1.0, door()).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 3.0, window()).unwrap();
    doc
}

#[test]
fn a_wall_is_cut_into_boxes_around_a_door_and_a_window() {
    let doc = house_with_door_and_window();
    let wall = &doc.walls[0];
    let pieces = plan::wall_pieces(&doc, wall);
    let kinds: Vec<(WallPieceKind, Option<&str>)> = pieces.iter().map(|piece| (piece.kind, piece.opening_id.as_deref())).collect();
    assert_eq!(
        kinds,
        [
            (WallPieceKind::Solid, None),
            (WallPieceKind::AboveLintel, Some("opening-1")),
            (WallPieceKind::Solid, None),
            (WallPieceKind::BelowSill, Some("opening-2")),
            (WallPieceKind::AboveLintel, Some("opening-2")),
            (WallPieceKind::Solid, None),
        ]
    );
    // Left of the door: 0 .. 1 along the wall, full height.
    assert_box(&pieces[0].obb, [0.5, 1.35, 0.0], [0.5, 1.35, 0.1], 0.0);
    // Over the door: 1 .. 1.9, from the lintel at 2.1 to the top at 2.7.
    assert_box(&pieces[1].obb, [1.45, 2.4, 0.0], [0.45, 0.3, 0.1], 0.0);
    // Between the door and the window: 1.9 .. 3.
    assert_box(&pieces[2].obb, [2.45, 1.35, 0.0], [0.55, 1.35, 0.1], 0.0);
    // Under the window: 3 .. 4.2, from the floor to the sill at 0.9.
    assert_box(&pieces[3].obb, [3.6, 0.45, 0.0], [0.6, 0.45, 0.1], 0.0);
    // Over the window: from 0.9 + 1.2 = 2.1 to the top.
    assert_box(&pieces[4].obb, [3.6, 2.4, 0.0], [0.6, 0.3, 0.1], 0.0);
    // Right of the window: 4.2 .. 6.
    assert_box(&pieces[5].obb, [5.1, 1.35, 0.0], [0.9, 1.35, 0.1], 0.0);

    // The holes, where the engine hangs the door and the window.
    let door_box = plan::opening_box(wall, &doc.openings[0]);
    let window_box = plan::opening_box(wall, &doc.openings[1]);
    assert_box(&door_box, [1.45, 1.05, 0.0], [0.45, 1.05, 0.1], 0.0);
    assert_box(&window_box, [3.6, 1.5, 0.0], [0.6, 0.6, 0.1], 0.0);
    // Pieces and holes together are the wall: 6 x 2.7 x 0.2.
    let whole = plan::wall_obb(wall);
    assert_box(&whole, [3.0, 1.35, 0.0], [3.0, 1.35, 0.1], 0.0);
    assert_close(whole.volume(), 3.24);
    let built: f32 = pieces.iter().map(|piece| piece.obb.volume()).sum();
    assert_close(built, 3.24 - 0.9 * 2.1 * 0.2 - 1.2 * 1.2 * 0.2);
    assert_close(built + door_box.volume() + window_box.volume(), whole.volume());

    // A wall without openings is one piece: itself.
    let plain = plan::wall_pieces(&doc, &doc.walls[1]);
    assert_eq!(plain.len(), 1);
    assert_eq!((plain[0].kind, plain[0].opening_id.clone(), plain[0].obb), (WallPieceKind::Solid, None, plan::wall_obb(&doc.walls[1])));
    assert_box(&plain[0].obb, [6.0, 1.35, 2.0], [2.0, 1.35, 0.1], 90.0);

    // Openings at the very ends of the wall leave no sliver beside them, and a door as high as the wall no lintel.
    let mut doc = single_wall(3.0);
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 0.0, OpeningSize { width_m: 1.0, height_m: 2.7, sill_m: 0.0 }).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, 2.0, OpeningSize { width_m: 1.0, height_m: 1.0, sill_m: 1.0 }).unwrap();
    let pieces = plan::wall_pieces(&doc, &doc.walls[0]);
    let kinds: Vec<(WallPieceKind, Option<&str>)> = pieces.iter().map(|piece| (piece.kind, piece.opening_id.as_deref())).collect();
    assert_eq!(kinds, [(WallPieceKind::Solid, None), (WallPieceKind::BelowSill, Some("opening-2")), (WallPieceKind::AboveLintel, Some("opening-2"))]);
    assert_box(&pieces[0].obb, [1.5, 1.35, 0.0], [0.5, 1.35, 0.1], 0.0);
    assert_box(&pieces[1].obb, [2.5, 0.5, 0.0], [0.5, 0.5, 0.1], 0.0);
    assert_box(&pieces[2].obb, [2.5, 2.35, 0.0], [0.5, 0.35, 0.1], 0.0);

    // An opening taller than its wall is clipped to it: nothing is built above the top.
    plan::set_wall_size(&mut doc, "wall-1", 0.2, 1.5).unwrap();
    assert_eq!(plan::validate(&doc), [
        PlanIssue::OpeningTallerThanWall { opening_id: "opening-1".into(), wall_id: "wall-1".into() },
        PlanIssue::OpeningTallerThanWall { opening_id: "opening-2".into(), wall_id: "wall-1".into() },
    ]);
    let pieces = plan::wall_pieces(&doc, &doc.walls[0]);
    assert_eq!(pieces.len(), 2);
    assert_box(&pieces[0].obb, [1.5, 0.75, 0.0], [0.5, 0.75, 0.1], 0.0);
    assert_box(&pieces[1].obb, [2.5, 0.5, 0.0], [0.5, 0.5, 0.1], 0.0);
    assert_box(&plan::opening_box(&doc.walls[0], &doc.openings[1]), [2.5, 1.25, 0.0], [0.5, 0.25, 0.1], 0.0);

    // Damaged openings (overlapping, outside the wall, not numbers) never make boxes outside the wall.
    let mut doc = single_wall(3.0);
    let raw = |id: &str, offset_m: f32, width_m: f32| FloorplanOpening { id: id.into(), wall_id: "wall-1".into(), kind: OpeningKind::Door, offset_m, width_m, height_m: 2.0, sill_m: 0.0, hinge_at_end: false, swing_right: false };
    doc.openings = vec![raw("a", -1.0, 1.5), raw("b", 0.2, 1.0), raw("c", 2.5, 4.0), raw("d", f32::NAN, 1.0), raw("e", 1.5, f32::INFINITY)];
    let pieces = plan::wall_pieces(&doc, &doc.walls[0]);
    let spans: Vec<(WallPieceKind, Option<&str>, f32, f32)> = pieces.iter().map(|piece| (piece.kind, piece.opening_id.as_deref(), piece.obb.center[0] - piece.obb.half_extents[0], piece.obb.center[0] + piece.obb.half_extents[0])).collect();
    assert_eq!(spans.len(), 4, "the two openings that are not numbers cut nothing");
    for (got, want) in spans.iter().zip([
        (WallPieceKind::AboveLintel, Some("a"), 0.0, 0.5),
        (WallPieceKind::AboveLintel, Some("b"), 0.5, 1.2),
        (WallPieceKind::Solid, None, 1.2, 2.5),
        (WallPieceKind::AboveLintel, Some("c"), 2.5, 3.0),
    ]) {
        assert_eq!((got.0, got.1), (want.0, want.1));
        assert_close(got.2, want.2);
        assert_close(got.3, want.3);
    }
}

#[test]
fn a_diagonal_wall_has_an_oriented_box_not_just_an_aabb() {
    let wall = FloorplanWall { id: "w".into(), a: pt(1.0, 1.0), b: pt(4.0, 5.0), thickness_m: 0.2, height_m: 3.0 };
    let obb = plan::wall_obb(&wall);
    // Plan (x, y) is world (x, height, y): the centre is over the middle of the wall, half its height up.
    assert_box(&obb, [2.5, 1.5, 3.0], [2.5, 1.5, 0.1], 53.130_1);
    assert_close(obb.volume(), 5.0 * 3.0 * 0.2);
    // Seen from above, the box is the wall's outline.
    assert_points(&obb.footprint(), &plan::wall_outline(&wall));

    // The axis-aligned box holds the wall but is thirteen times larger in plan.
    let (min, max) = wall_to_aabb(&wall);
    for corner in plan::wall_outline(&wall) {
        assert!(corner.x >= min[0] - EPS && corner.x <= max[0] + EPS && corner.y >= min[2] - EPS && corner.y <= max[2] + EPS);
    }
    assert_eq!((min[1], max[1]), (0.0, 3.0));
    assert_close(min[0], 1.0 - 0.08);
    assert_close(max[0], 4.0 + 0.08);
    assert_close(min[2], 1.0 - 0.06);
    assert_close(max[2], 5.0 + 0.06);
    let aabb_area = (max[0] - min[0]) * (max[2] - min[2]);
    assert_close(aabb_area, 3.16 * 4.12);
    assert_close(Polygon2::new(obb.footprint().to_vec()).area(), 1.0);

    // Yaw follows a -> b all the way round.
    for (b, yaw) in [((5.0, 0.0), 0.0), ((0.0, 5.0), 90.0), ((-5.0, 0.0), 180.0), ((0.0, -5.0), -90.0), ((-3.0, -4.0), -126.869_9)] {
        let wall = raw_wall("w", (0.0, 0.0), b);
        assert_box(&plan::wall_obb(&wall), [b.0 * 0.5, 1.35, b.1 * 0.5], [2.5, 1.35, 0.1], yaw);
    }

    // The pieces of a diagonal wall lie along it.
    let mut doc = FloorplanDoc::default();
    plan::add_wall(&mut doc, p(1.0, 1.0), p(4.0, 5.0), 0.2, 3.0).unwrap();
    plan::add_opening(&mut doc, "wall-1", OpeningKind::Door, 2.0, OpeningSize { width_m: 1.0, height_m: 2.0, sill_m: 0.0 }).unwrap();
    let pieces = plan::wall_pieces(&doc, &doc.walls[0]);
    assert_eq!(pieces.len(), 3);
    assert_box(&pieces[0].obb, [1.0 + 0.6, 1.5, 1.0 + 0.8], [1.0, 1.5, 0.1], 53.130_1);
    assert_box(&pieces[1].obb, [1.0 + 2.5 * 0.6, 2.5, 1.0 + 2.5 * 0.8], [0.5, 0.5, 0.1], 53.130_1);
    assert_box(&pieces[2].obb, [1.0 + 4.0 * 0.6, 1.5, 1.0 + 4.0 * 0.8], [1.0, 1.5, 0.1], 53.130_1);

    // Walls that cannot be built.
    let broken = raw_wall("w", (f32::NAN, 0.0), (1.0, 1.0));
    assert!(!plan::wall_is_buildable(&broken) && plan::wall_is_buildable(&wall));
    assert_eq!(wall_to_aabb(&broken), ([0.0; 3], [0.0; 3]));
    assert_eq!(plan::wall_pieces(&doc, &raw_wall("dot", (1.0, 1.0), (1.0, 1.0))), []);
}

#[test]
fn wall_pieces_and_openings_always_fill_the_wall() {
    let mut rng = XorShift(0x510E_527F_ADE6_82D1);
    for _ in 0..200 {
        let mut doc = FloorplanDoc::default();
        let a = p(rng.range(-20.0, 20.0), rng.range(-20.0, 20.0));
        let b = p(a.x + rng.range(-9.0, 9.0), a.y + rng.range(-9.0, 9.0));
        if a.distance(b) < 1.0 {
            continue;
        }
        let (thickness, height) = (rng.range(0.1, 0.4), rng.range(2.0, 3.5));
        plan::add_wall(&mut doc, a, b, thickness, height).unwrap();
        for _ in 0..rng.below(6) {
            let size = OpeningSize { width_m: rng.range(0.3, 1.8), height_m: rng.range(0.4, 3.0), sill_m: if rng.chance(0.5) { 0.0 } else { rng.range(0.1, 2.0) } };
            let _ = plan::add_opening(&mut doc, "wall-1", OpeningKind::Window, rng.range(0.0, 10.0), size);
        }
        let wall = &doc.walls[0];
        let length = plan::wall_length(wall);
        let dir = plan::wall_direction(wall);
        let whole = plan::wall_obb(wall);
        let pieces = plan::wall_pieces(&doc, wall);

        // Each piece as (from, to, bottom, top) in the wall's own frame.
        let mut cells: Vec<(f32, f32, f32, f32)> = Vec::new();
        for piece in &pieces {
            let o = &piece.obb;
            assert_near(o.yaw_deg, whole.yaw_deg, 1.0e-3);
            assert_near(o.half_extents[2], thickness * 0.5, 1.0e-5);
            let centre = p(o.center[0], o.center[2]);
            let along = centre.sub(a).dot(dir);
            assert_near(centre.sub(a).dot(dir.perp()), 0.0, 1.0e-3);
            cells.push((along - o.half_extents[0], along + o.half_extents[0], o.center[1] - o.half_extents[1], o.center[1] + o.half_extents[1]));
            assert_eq!(piece.opening_id.is_none(), piece.kind == WallPieceKind::Solid);
        }
        for opening in &doc.openings {
            let o = plan::opening_box(wall, opening);
            let along = p(o.center[0], o.center[2]).sub(a).dot(dir);
            cells.push((along - o.half_extents[0], along + o.half_extents[0], o.center[1] - o.half_extents[1], o.center[1] + o.half_extents[1]));
        }
        // Inside the wall, not overlapping, and adding up to the whole face.
        let mut area = 0.0;
        for (i, c) in cells.iter().enumerate() {
            assert!(c.0 >= -1.0e-3 && c.1 <= length + 1.0e-3 && c.2 >= -1.0e-3 && c.3 <= height + 1.0e-3, "{c:?} leaves a wall {length} x {height}");
            assert!(c.1 > c.0 && c.3 > c.2);
            area += (c.1 - c.0) * (c.3 - c.2);
            for d in &cells[..i] {
                let overlap = (c.1.min(d.1) - c.0.max(d.0)).max(0.0) * (c.3.min(d.3) - c.2.max(d.2)).max(0.0);
                assert!(overlap <= 2.0e-3, "{c:?} overlaps {d:?}");
            }
        }
        assert_near(area, length * height, 5.0e-3);
    }
}

#[test]
fn roads_and_fixtures_become_boxes() {
    let mut doc = FloorplanDoc::default();
    plan::add_road(&mut doc, &[p(0.0, 0.0), p(10.0, 0.0), p(10.0, 6.0)], 4.0).unwrap();
    let boxes = plan::road_boxes(&doc.roads[0]);
    assert_eq!(boxes.len(), 2);
    assert_box(&boxes[0], [5.0, 0.025, 0.0], [5.0, 0.025, 2.0], 0.0);
    assert_box(&boxes[1], [10.0, 0.025, 3.0], [3.0, 0.025, 2.0], 90.0);
    assert_eq!(plan::ROAD_SLAB_HEIGHT_M, 0.05);

    plan::add_fixture(&mut doc, "wardrobe", p(2.0, 3.0), 30.0).unwrap();
    plan::add_custom_fixture(&mut doc, "piano", "Piano", p(-1.0, 4.0), 1.5, 0.6, 0.0).unwrap();
    // The catalogue knows how high a wardrobe is; anything else gets the default.
    assert_eq!((plan::fixture_height(&doc.fixtures[0]), plan::fixture_height(&doc.fixtures[1])), (2.2, plan::DEFAULT_FIXTURE_HEIGHT_M));
    let wardrobe = plan::fixture_box(&doc.fixtures[0]);
    assert_box(&wardrobe, [2.0, 1.1, 3.0], [0.9, 1.1, 0.3], 30.0);
    assert_points(&wardrobe.footprint(), &plan::fixture_outline(&doc.fixtures[0]));
    assert_box(&plan::fixture_box(&doc.fixtures[1]), [-1.0, 0.45, 4.0], [0.75, 0.45, 0.3], 0.0);
}

#[test]
fn compile_floorplan_keeps_the_old_fields_and_adds_the_new_geometry() {
    let mut doc = house_with_door_and_window();
    doc.title = "Casa".into();
    plan::add_room(&mut doc, "Sala", p(0.0, 0.0), 6.0, 4.0).unwrap();
    plan::add_road(&mut doc, &[p(-4.0, -5.0), p(10.0, -5.0)], 6.0).unwrap();
    plan::add_fixture(&mut doc, "bed_double", p(1.5, 2.5), 90.0).unwrap();
    let out = compile_floorplan(&doc);

    // What schema v1 always had.
    assert_eq!(out["schema"], "gravora.blockout.v1");
    assert_eq!(out["title"], "Casa");
    assert_eq!(out["snap_grid_m"], 0.5);
    assert_eq!(out["total_area_m2"], 24.0);
    let walls = out["walls"].as_array().unwrap();
    assert_eq!(walls.len(), 4);
    assert_eq!(walls[0]["id"], "wall-1");
    assert_points_3(&floats(&walls[0]["aabb_min"]), [0.0, 0.0, -0.1]);
    assert_points_3(&floats(&walls[0]["aabb_max"]), [6.0, 2.7, 0.1]);
    assert_close(walls[0]["thickness_m"].as_f64().unwrap() as f32, 0.2);
    assert_close(walls[0]["height_m"].as_f64().unwrap() as f32, 2.7);
    assert_points_3(&floats(&walls[1]["aabb_min"]), [5.9, 0.0, 0.0]);
    assert_points_3(&floats(&walls[1]["aabb_max"]), [6.1, 2.7, 4.0]);
    let rooms = out["rooms"].as_array().unwrap();
    assert_eq!(rooms.len(), 1);
    assert_eq!((&rooms[0]["id"], &rooms[0]["label"], &rooms[0]["area_m2"]), (&serde_json::json!("room-1"), &serde_json::json!("Sala"), &serde_json::json!(24.0)));
    assert_eq!(rooms[0]["origin"], serde_json::json!([0.0, 0.0, 0.0]));
    assert_eq!(rooms[0]["size"], serde_json::json!([6.0, 3.0, 4.0]));

    // New: the wall as an oriented box, and cut around its openings.
    assert_eq!(walls[0]["length_m"], 6.0);
    assert_json_box(&walls[0]["obb"], [3.0, 1.35, 0.0], [3.0, 1.35, 0.1], 0.0);
    assert_json_box(&walls[1]["obb"], [6.0, 1.35, 2.0], [2.0, 1.35, 0.1], 90.0);
    assert_json_box(&walls[2]["obb"], [3.0, 1.35, 4.0], [3.0, 1.35, 0.1], 180.0);
    assert_json_box(&walls[3]["obb"], [0.0, 1.35, 2.0], [2.0, 1.35, 0.1], -90.0);
    let pieces = walls[0]["pieces"].as_array().unwrap();
    let tags: Vec<(&str, Option<&str>)> = pieces.iter().map(|piece| (piece["kind"].as_str().unwrap(), piece["opening_id"].as_str())).collect();
    assert_eq!(
        tags,
        [("solid", None), ("above_lintel", Some("opening-1")), ("solid", None), ("below_sill", Some("opening-2")), ("above_lintel", Some("opening-2")), ("solid", None)]
    );
    assert_json_box(&pieces[1], [1.45, 2.4, 0.0], [0.45, 0.3, 0.1], 0.0);
    assert_json_box(&pieces[3], [3.6, 0.45, 0.0], [0.6, 0.45, 0.1], 0.0);
    assert_json_box(&pieces[5], [5.1, 1.35, 0.0], [0.9, 1.35, 0.1], 0.0);
    let plain = walls[1]["pieces"].as_array().unwrap();
    assert_eq!(plain.len(), 1);
    assert_json_box(&plain[0], [6.0, 1.35, 2.0], [2.0, 1.35, 0.1], 90.0);

    // New: openings, roads, fixtures.
    let openings = out["openings"].as_array().unwrap();
    assert_eq!(openings.len(), 2);
    assert_eq!((&openings[0]["id"], &openings[0]["wall_id"], &openings[0]["kind"]), (&serde_json::json!("opening-1"), &serde_json::json!("wall-1"), &serde_json::json!("door")));
    assert_eq!((&openings[0]["offset_m"], &openings[0]["hinge_at_end"], &openings[0]["swing_right"]), (&serde_json::json!(1.0), &serde_json::json!(false), &serde_json::json!(false)));
    assert_json_box(&openings[0]["obb"], [1.45, 1.05, 0.0], [0.45, 1.05, 0.1], 0.0);
    assert_eq!(openings[1]["kind"], "window");
    assert_close(openings[1]["sill_m"].as_f64().unwrap() as f32, 0.9);
    assert_json_box(&openings[1]["obb"], [3.6, 1.5, 0.0], [0.6, 0.6, 0.1], 0.0);
    let roads = out["roads"].as_array().unwrap();
    assert_eq!(roads.len(), 1);
    assert_eq!((&roads[0]["id"], &roads[0]["width_m"], &roads[0]["length_m"]), (&serde_json::json!("road-1"), &serde_json::json!(6.0), &serde_json::json!(14.0)));
    assert_eq!(roads[0]["points"], serde_json::json!([[-4.0, 0.0, -5.0], [10.0, 0.0, -5.0]]));
    assert_eq!(roads[0]["boxes"].as_array().unwrap().len(), 1);
    assert_json_box(&roads[0]["boxes"][0], [3.0, 0.025, -5.0], [7.0, 0.025, 3.0], 0.0);
    let fixtures = out["fixtures"].as_array().unwrap();
    assert_eq!(fixtures.len(), 1);
    assert_eq!((&fixtures[0]["id"], &fixtures[0]["kind"], &fixtures[0]["label"], &fixtures[0]["height_m"]), (&serde_json::json!("fixture-1"), &serde_json::json!("bed_double"), &serde_json::json!("Double bed"), &serde_json::json!(0.5)));
    assert_json_box(&fixtures[0]["obb"], [1.5, 0.25, 2.5], [0.7, 0.25, 0.95], 90.0);

    // New: the rooms the walls enclose.
    let detected = out["detected_rooms"].as_array().unwrap();
    assert_eq!(detected.len(), 1);
    assert_eq!((&detected[0]["area_m2"], &detected[0]["perimeter_m"]), (&serde_json::json!(24.0), &serde_json::json!(20.0)));
    assert_eq!(detected[0]["centroid"], serde_json::json!([3.0, 0.0, 2.0]));
    assert_eq!(detected[0]["holes"], serde_json::json!([]));
    let ring: Vec<Vec2> = detected[0]["polygon"].as_array().unwrap().iter().map(|q| {
        let q = floats(q);
        assert_eq!(q[1], 0.0);
        p(q[0], q[2])
    }).collect();
    assert_ring(&Polygon2::new(ring), &[p(0.0, 0.0), p(6.0, 0.0), p(6.0, 4.0), p(0.0, 4.0)]);
    assert_eq!(out["detected_area_m2"], 24.0);

    // An island shows up as a hole of the room around it.
    plan::add_wall_chain(&mut doc, &[p(2.0, 1.0), p(3.0, 1.0), p(3.0, 2.0), p(2.0, 2.0)], true, 0.2, 2.7).unwrap();
    let out = compile_floorplan(&doc);
    let detected = out["detected_rooms"].as_array().unwrap();
    assert_eq!(detected.len(), 2);
    let hall = detected.iter().find(|r| r["area_m2"] == 23.0).unwrap();
    assert_eq!(hall["holes"].as_array().unwrap().len(), 1);
    assert_eq!(hall["holes"][0].as_array().unwrap().len(), 4);
    assert_eq!(out["detected_area_m2"], 24.0);

    // An empty plan, and one with numbers that are not numbers: no nulls, the bad items are left out.
    let empty = compile_floorplan(&FloorplanDoc::default());
    for list in ["walls", "rooms", "openings", "roads", "fixtures", "detected_rooms"] {
        assert_eq!(empty[list], serde_json::json!([]), "{list}");
    }
    assert_eq!((&empty["total_area_m2"], &empty["detected_area_m2"]), (&serde_json::json!(0.0), &serde_json::json!(0.0)));
    doc.walls[0].a = pt(f32::NAN, 0.0);
    doc.roads[0].points[0] = pt(f32::INFINITY, 0.0);
    doc.fixtures[0].width_m = f32::NAN;
    doc.openings[1].offset_m = f32::NAN;
    let out = compile_floorplan(&doc);
    // wall-1 is gone, and with it both of its openings; the road and the bed too.
    assert_eq!(out["walls"].as_array().unwrap().len(), 7);
    assert_eq!(out["walls"][0]["id"], "wall-2");
    for list in ["openings", "roads", "fixtures"] {
        assert_eq!(out[list], serde_json::json!([]), "{list}");
    }
    assert!(!serde_json::to_string(&out).unwrap().replace("\"opening_id\":null", "").contains("null"));
}

#[track_caller]
fn assert_points_3(actual: &[f32], expected: [f32; 3]) {
    assert_eq!(actual.len(), 3);
    for k in 0..3 {
        assert!((actual[k] - expected[k]).abs() <= EPS, "expected {expected:?}, got {actual:?}");
    }
}
