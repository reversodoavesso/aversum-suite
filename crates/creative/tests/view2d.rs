//! Tests of `creative::view2d`: camera, grid, rulers, snapping, hit-testing, handles, drag and selection.

use creative::geom2d::{Polygon2, Rect2, Segment2, Vec2};
use creative::view2d::*;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Small deterministic xorshift generator for the property loops.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn flag(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect2 {
    Rect2 { min: v(x0, y0), max: v(x1, y1) }
}

fn seg(x0: f32, y0: f32, x1: f32, y1: f32) -> Segment2 {
    Segment2::new(v(x0, y0), v(x1, y1))
}

fn close(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

fn vclose(a: Vec2, b: Vec2, eps: f32) -> bool {
    close(a.x, b.x, eps) && close(a.y, b.y, eps)
}

fn rclose(a: Rect2, b: Rect2, eps: f32) -> bool {
    vclose(a.min, b.min, eps) && vclose(a.max, b.max, eps)
}

fn cam(zoom: f32, origin: Vec2, y_up: bool) -> Camera2D {
    Camera2D { zoom, origin, y_up, min_zoom: 1e-4, max_zoom: 1e6, unit_zoom: 1.0 }
}

fn geo<'a>(points: &'a [Vec2], segments: &'a [Segment2]) -> SnapGeometry<'a> {
    SnapGeometry { points, segments }
}

/// Everything off, 10 px radius: at zoom 10 the radius is exactly 1 world unit.
fn off10() -> SnapSettings {
    SnapSettings { tolerance_px: 10.0, ..SnapSettings::off() }
}

// ---------------------------------------------------------------------------
// Camera
// ---------------------------------------------------------------------------

#[test]
fn camera_maps_exact_values_in_both_y_modes() {
    let up = cam(2.0, v(10.0, 20.0), true);
    assert_eq!(up.world_to_view(v(11.0, 19.0)), v(2.0, 2.0));
    assert_eq!(up.view_to_world(v(2.0, 2.0)), v(11.0, 19.0));
    assert_eq!(up.world_to_view(v(10.0, 20.0)), v(0.0, 0.0));
    assert_eq!(up.view_delta_to_world(v(4.0, 6.0)), v(2.0, -3.0));
    assert_eq!(up.world_delta_to_view(v(2.0, -3.0)), v(4.0, 6.0));

    let down = cam(2.0, v(10.0, 20.0), false);
    assert_eq!(down.world_to_view(v(11.0, 21.0)), v(2.0, 2.0));
    assert_eq!(down.view_to_world(v(2.0, 2.0)), v(11.0, 21.0));
    assert_eq!(down.view_delta_to_world(v(4.0, 6.0)), v(2.0, 3.0));
    assert_eq!(down.world_delta_to_view(v(2.0, 3.0)), v(4.0, 6.0));

    assert_eq!(up.world_len_to_view(3.0), 6.0);
    assert_eq!(up.view_len_to_world(6.0), 3.0);

    // A world rect becomes a normalised view rect: with Y up, the world top edge is the view's min.y.
    let r = rect(10.0, 16.0, 12.0, 20.0);
    assert_eq!(up.world_rect_to_view(r), rect(0.0, 0.0, 4.0, 8.0));
    assert_eq!(down.world_rect_to_view(r), rect(0.0, -8.0, 4.0, 0.0));
    assert_eq!(up.view_rect_to_world(rect(0.0, 0.0, 4.0, 8.0)), r);
    assert_eq!(down.view_rect_to_world(rect(0.0, -8.0, 4.0, 0.0)), r);
}

#[test]
fn camera_round_trips_world_and_view_in_both_y_modes() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for i in 0..4000 {
        let zoom = 10f32.powf(rng.range(-1.3, 2.7));
        let c = cam(zoom, v(rng.range(-1000.0, 1000.0), rng.range(-1000.0, 1000.0)), i % 2 == 0);

        let w = v(rng.range(-1000.0, 1000.0), rng.range(-1000.0, 1000.0));
        let back = c.view_to_world(c.world_to_view(w));
        assert!(vclose(back, w, 2e-3), "world round trip {w:?} -> {back:?} at zoom {zoom}");

        let p = v(rng.range(-2000.0, 2000.0), rng.range(-2000.0, 2000.0));
        let back = c.world_to_view(c.view_to_world(p));
        // The world point is stored in f32, so the pixel error grows with zoom times world magnitude.
        let eps = 1e-2 + zoom * 2000.0 * 2.5e-7;
        assert!(vclose(back, p, eps), "view round trip {p:?} -> {back:?} at zoom {zoom}");

        // Deltas are the difference of two mapped points, and lengths are the delta's magnitude.
        let d = v(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0));
        let wd = c.view_delta_to_world(d);
        assert!(vclose(c.world_delta_to_view(wd), d, 1e-3));
        assert!(close(wd.len(), c.view_len_to_world(d.len()), 1e-4 * (1.0 + wd.len())));
        assert_eq!(wd.y > 0.0, if c.y_up { d.y < 0.0 } else { d.y > 0.0 });
    }
}

#[test]
fn camera_pan_makes_the_content_follow_the_pointer() {
    let mut rng = Rng(42);
    for i in 0..500 {
        let mut c = cam(rng.range(0.5, 40.0), v(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0)), i % 2 == 0);
        let p = v(rng.range(0.0, 800.0), rng.range(0.0, 600.0));
        let delta = v(rng.range(-200.0, 200.0), rng.range(-200.0, 200.0));
        let w = c.view_to_world(p);
        let zoom = c.zoom;
        c.pan_by_view(delta);
        assert_eq!(c.zoom, zoom);
        assert!(vclose(c.world_to_view(w), p.add(delta), 0.02), "pan moved the content elsewhere");
    }
    let mut c = cam(2.0, v(10.0, 20.0), true);
    c.pan_by_view(v(4.0, 6.0));
    assert_eq!(c.origin, v(8.0, 23.0));
    c.pan_by_view(v(f32::NAN, 1.0));
    assert_eq!(c.origin, v(8.0, 23.0));
}

#[test]
fn zoom_about_keeps_the_point_under_the_pointer_fixed() {
    let mut rng = Rng(7);
    for i in 0..2000 {
        let mut c = Camera2D {
            zoom: rng.range(1.0, 16.0),
            origin: v(rng.range(-100.0, 100.0), rng.range(-100.0, 100.0)),
            y_up: i % 2 == 0,
            min_zoom: 0.5,
            max_zoom: 64.0,
            unit_zoom: 1.0,
        };
        let p = v(rng.range(0.0, 1200.0), rng.range(0.0, 800.0));
        let w = c.view_to_world(p);
        let before = c.zoom;
        // Factors up to 30x in either direction, so the limits are hit often.
        let factor = 10f32.powf(rng.range(-1.5, 1.5));
        let changed = c.zoom_about(p, factor);
        assert!(c.zoom >= 0.5 && c.zoom <= 64.0);
        assert_eq!(c.zoom, (before * factor).clamp(0.5, 64.0));
        assert_eq!(changed, c.zoom != before);
        assert!(vclose(c.world_to_view(w), p, 0.05), "fixed point drifted: {:?} vs {p:?}", c.world_to_view(w));
    }
}

#[test]
fn zoom_about_holds_the_fixed_point_at_the_zoom_limits() {
    for y_up in [false, true] {
        let mut c = Camera2D { zoom: 2.0, origin: v(3.0, -4.0), y_up, min_zoom: 0.5, max_zoom: 8.0, unit_zoom: 1.0 };
        let p = v(321.0, 123.0);
        let w = c.view_to_world(p);

        assert!(c.zoom_about(p, 100.0));
        assert_eq!(c.zoom, 8.0);
        assert!(vclose(c.world_to_view(w), p, 0.01));

        // Already at the limit: nothing changes, not even by a rounding error.
        let at_max = c;
        for _ in 0..50 {
            assert!(!c.zoom_about(p, 1.5));
        }
        assert_eq!(c, at_max);

        assert!(c.zoom_about(p, 1e-6));
        assert_eq!(c.zoom, 0.5);
        assert!(vclose(c.world_to_view(w), p, 0.01));
        let at_min = c;
        assert!(!c.zoom_about(p, 0.5));
        assert_eq!(c, at_min);

        // Invalid factors and points are ignored.
        for bad in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            assert!(!c.zoom_about(p, bad));
        }
        assert!(!c.zoom_about(v(f32::NAN, 0.0), 2.0));
        assert!(!c.set_zoom_about(p, f32::NAN));
        assert_eq!(c, at_min);

        assert!(c.set_zoom_about(p, 4.0));
        assert_eq!(c.zoom, 4.0);
        assert!(vclose(c.world_to_view(w), p, 0.01));
    }
}

#[test]
fn many_zoom_steps_do_not_drift() {
    // 1.1^100 is about 13 781, well inside the limits of `cam` (1e-4 ..= 1e6): no step clamps,
    // so 100 steps in and 100 steps out must come back to where they started.
    for y_up in [true, false] {
        let mut c = cam(1.0, v(12.5, -7.25), y_up);
        let p = v(400.0, 300.0);
        let w = c.view_to_world(p);
        for _ in 0..100 {
            assert!(c.zoom_about(p, 1.1));
        }
        assert!(close(c.zoom, 13_780.6, 1.0) && c.zoom < c.max_zoom);
        for _ in 0..100 {
            assert!(c.zoom_about(p, 1.0 / 1.1));
        }
        assert!(close(c.zoom, 1.0, 1e-3));
        assert!(vclose(c.world_to_view(w), p, 0.05));
        assert!(vclose(c.origin, v(12.5, -7.25), 0.05));
    }

    // Running into a limit is not drift either: the steps that clamp stop changing the zoom, the
    // point under the pointer stays put, and the way back starts from the limit.
    let mut c = cam(1.0, v(12.5, -7.25), true);
    let p = v(400.0, 300.0);
    let w = c.view_to_world(p);
    let changed = (0..200).filter(|_| c.zoom_about(p, 1.1)).count();
    assert_eq!(c.zoom, 1e6);
    // 1.1^144 < 1e6 < 1.1^145: the 145th step is the one that clamps, the rest change nothing.
    assert_eq!(changed, 145);
    for _ in 0..145 {
        c.zoom_about(p, 1.0 / 1.1);
    }
    assert!(close(c.zoom, 1e6 / 1.1f32.powi(145), 1e-3));
    assert!(vclose(c.world_to_view(w), p, 0.05));
}

#[test]
fn step_zoom_walks_a_ladder_of_round_percentages() {
    assert_eq!(zoom_ladder_step(1.0, true), 1.25);
    assert_eq!(zoom_ladder_step(1.0, false), 0.8);
    assert_eq!(zoom_ladder_step(0.1, true), 0.125);
    assert_eq!(zoom_ladder_step(1.1, true), 1.25);
    assert_eq!(zoom_ladder_step(1.1, false), 1.0);
    assert_eq!(zoom_ladder_step(8.0, true), 10.0);
    assert_eq!(zoom_ladder_step(10.0, false), 8.0);
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(zoom_ladder_step(bad, true), 1.0);
    }

    // 50 px per metre is 100%.
    let mut c = Camera2D::new(50.0, true).with_zoom_limits(0.05, 50_000.0);
    assert_eq!(c.zoom_percent(), 100.0);
    let p = v(200.0, 150.0);
    let w = c.view_to_world(p);
    for expected in [125.0, 150.0, 200.0, 250.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0, 1250.0] {
        assert!(c.step_zoom(p, true));
        assert!(close(c.zoom_percent(), expected, expected * 1e-5), "got {} wanted {expected}", c.zoom_percent());
        assert!(vclose(c.world_to_view(w), p, 0.02));
    }
    let mut c = Camera2D::new(50.0, true).with_zoom_limits(0.05, 50_000.0);
    for expected in [80.0, 60.0, 50.0, 40.0, 30.0, 25.0, 20.0, 15.0, 12.5, 10.0, 8.0] {
        assert!(c.step_zoom(p, false));
        assert!(close(c.zoom_percent(), expected, expected * 1e-5), "got {} wanted {expected}", c.zoom_percent());
    }

    // Going up and coming back lands on the same rungs.
    let mut c = Camera2D::new(1.0, false).with_zoom_limits(1e-6, 1e9);
    let mut seen = Vec::new();
    for _ in 0..30 {
        seen.push(c.zoom);
        c.step_zoom(p, true);
    }
    for expected in seen.iter().rev() {
        c.step_zoom(p, false);
        assert!(close(c.zoom, *expected, expected * 1e-5));
    }
    assert!(close(c.zoom, 1.0, 1e-5));

    // An off-ladder zoom joins the ladder; the limits stop it.
    let mut c = Camera2D { zoom: 1.1, max_zoom: 1.2, ..Camera2D::default() };
    assert!(c.step_zoom(p, true));
    assert_eq!(c.zoom, 1.2);
    assert!(!c.step_zoom(p, true));
    assert!(c.step_zoom(p, false));
    assert_eq!(c.zoom, 1.0);
}

#[test]
fn camera_constructors_and_repair() {
    let c = Camera2D::new(50.0, true);
    assert_eq!((c.zoom, c.unit_zoom, c.y_up, c.origin), (50.0, 50.0, true, Vec2::ZERO));
    assert_eq!((c.min_zoom, c.max_zoom), (0.5, 12_800.0));
    assert_eq!(Camera2D::new(f32::NAN, false).unit_zoom, 1.0);

    let c = Camera2D::new(1.0, false).with_zoom_limits(2.0, 4.0);
    assert_eq!(c.zoom, 2.0);
    assert_eq!(c.clamp_zoom(100.0), 4.0);
    assert_eq!(c.clamp_zoom(f32::NAN), 2.0);

    // Swapped or broken limits are repaired on the fly and by `sanitized`.
    let broken = Camera2D { zoom: f32::NAN, origin: v(f32::INFINITY, 1.0), y_up: true, min_zoom: 8.0, max_zoom: 0.5, unit_zoom: 0.0 };
    assert_eq!(broken.zoom_limits(), (0.5, 8.0));
    let p = broken.world_to_view(v(1.0, 1.0));
    assert!(!p.x.is_nan() && p.y.is_finite());
    let fixed = broken.sanitized();
    assert_eq!((fixed.min_zoom, fixed.max_zoom, fixed.unit_zoom, fixed.origin), (0.5, 8.0, 1.0, Vec2::ZERO));
    assert_eq!(fixed.zoom, 1.0);
    assert!(fixed.y_up);
    assert_eq!(fixed.zoom_percent(), 100.0);
}

#[test]
fn fit_contains_the_rect_with_the_margin() {
    for y_up in [false, true] {
        let mut c = cam(3.0, v(99.0, -99.0), y_up);
        let world = rect(2.0, -3.0, 12.0, 5.0);
        let view = v(800.0, 600.0);
        assert!(c.fit(world, view, 24.0));
        // 752 x 552 px are available for 10 x 8 units: the height decides.
        assert!(close(c.zoom, 69.0, 1e-3));
        let on_screen = c.world_rect_to_view(world);
        assert!(rclose(on_screen, rect(55.0, 24.0, 745.0, 576.0), 0.01), "{on_screen:?}");
        assert!(vclose(c.world_to_view(v(7.0, 1.0)), v(400.0, 300.0), 0.01));
        let visible = c.visible_world(view);
        assert!(rect_contains_rect(visible, world));
    }

    let mut rng = Rng(2024);
    for i in 0..1000 {
        let mut c = cam(1.0, Vec2::ZERO, i % 2 == 0);
        let a = v(rng.range(-500.0, 500.0), rng.range(-500.0, 500.0));
        let world = Rect2::from_points(a, a.add(v(rng.range(0.5, 400.0), rng.range(0.5, 400.0))));
        let view = v(rng.range(200.0, 2000.0), rng.range(200.0, 1500.0));
        let margin = rng.range(0.0, 40.0);
        assert!(c.fit(world, view, margin));
        let r = c.world_rect_to_view(world);
        let eps = 0.05;
        assert!(r.min.x >= margin - eps && r.min.y >= margin - eps, "{r:?} margin {margin}");
        assert!(r.max.x <= view.x - margin + eps && r.max.y <= view.y - margin + eps, "{r:?} margin {margin}");
        // Tight on at least one axis and centred on both.
        let slack_x = (r.min.x - margin).abs().max((view.x - margin - r.max.x).abs());
        let slack_y = (r.min.y - margin).abs().max((view.y - margin - r.max.y).abs());
        assert!(slack_x < eps || slack_y < eps);
        assert!(close(r.min.x + r.max.x, view.x, 2.0 * eps) && close(r.min.y + r.max.y, view.y, 2.0 * eps));
    }
}

#[test]
fn fit_handles_degenerate_rects_and_views() {
    let view = v(800.0, 600.0);

    // Zero height: fitted on the width. Zero width: on the height.
    let mut c = cam(3.0, Vec2::ZERO, true);
    assert!(c.fit(rect(0.0, 5.0, 10.0, 5.0), view, 50.0));
    assert!(close(c.zoom, 70.0, 1e-4));
    assert!(vclose(c.world_to_view(v(5.0, 5.0)), v(400.0, 300.0), 0.01));
    assert!(c.fit(rect(4.0, 0.0, 4.0, 10.0), view, 50.0));
    assert!(close(c.zoom, 50.0, 1e-4));

    // A single point keeps the zoom and is centred.
    let mut c = cam(3.0, Vec2::ZERO, false);
    assert!(c.fit(rect(7.0, 9.0, 7.0, 9.0), view, 20.0));
    assert_eq!(c.zoom, 3.0);
    assert!(vclose(c.world_to_view(v(7.0, 9.0)), v(400.0, 300.0), 0.01));

    // A denormalised rect is the same rect.
    let mut a = cam(1.0, Vec2::ZERO, false);
    let mut b = a;
    a.fit(rect(0.0, 0.0, 10.0, 8.0), view, 10.0);
    b.fit(rect(10.0, 8.0, 0.0, 0.0), view, 10.0);
    assert_eq!(a, b);

    // Unusable input leaves the camera alone.
    let start = cam(3.0, v(1.0, 2.0), true);
    for bad_view in [v(0.0, 600.0), v(800.0, 0.0), v(-5.0, 600.0), v(f32::NAN, 600.0), v(800.0, f32::INFINITY)] {
        let mut c = start;
        assert!(!c.fit(rect(0.0, 0.0, 10.0, 8.0), bad_view, 10.0));
        assert_eq!(c, start);
    }
    let mut c = start;
    assert!(!c.fit(rect(f32::NAN, 0.0, 10.0, 8.0), view, 10.0));
    assert!(!c.fit(rect(0.0, 0.0, f32::INFINITY, 8.0), view, 10.0));
    assert_eq!(c, start);

    // A margin larger than the view is limited to a quarter of the smaller side (150 px here).
    let mut c = cam(1.0, Vec2::ZERO, false);
    assert!(c.fit(rect(0.0, 0.0, 10.0, 8.0), view, 5000.0));
    assert!(close(c.zoom, 37.5, 1e-4));
    let mut d = cam(1.0, Vec2::ZERO, false);
    assert!(d.fit(rect(0.0, 0.0, 10.0, 8.0), view, f32::NAN));
    assert!(close(d.zoom, 75.0, 1e-4));

    // The zoom limits win: a tiny rect stays centred at the maximum zoom, a huge one at the minimum.
    let mut c = Camera2D { min_zoom: 0.5, max_zoom: 8.0, ..Camera2D::default() };
    assert!(c.fit(rect(1.0, 1.0, 1.001, 1.001), view, 0.0));
    assert_eq!(c.zoom, 8.0);
    assert!(vclose(c.world_to_view(v(1.0005, 1.0005)), v(400.0, 300.0), 0.01));
    assert!(c.fit(rect(-1e5, -1e5, 1e5, 1e5), view, 0.0));
    assert_eq!(c.zoom, 0.5);
    assert!(vclose(c.world_to_view(Vec2::ZERO), v(400.0, 300.0), 0.01));
}

#[test]
fn visible_world_and_center_on() {
    let view = v(800.0, 600.0);
    let up = cam(2.0, v(10.0, 20.0), true);
    assert_eq!(up.visible_world(view), rect(10.0, -280.0, 410.0, 20.0));
    let down = cam(2.0, v(10.0, 20.0), false);
    assert_eq!(down.visible_world(view), rect(10.0, 20.0, 410.0, 320.0));

    let mut rng = Rng(99);
    for i in 0..500 {
        let mut c = cam(rng.range(0.2, 50.0), v(rng.range(-80.0, 80.0), rng.range(-80.0, 80.0)), i % 2 == 0);
        let view = v(rng.range(100.0, 1600.0), rng.range(100.0, 1200.0));
        let vis = c.visible_world(view);
        // The four view corners are the four corners of the visible world rect.
        for corner in [v(0.0, 0.0), v(view.x, 0.0), v(0.0, view.y), view] {
            let w = c.view_to_world(corner);
            assert!(close(w.x, vis.min.x, 1e-3) || close(w.x, vis.max.x, 1e-3));
            assert!(close(w.y, vis.min.y, 1e-3) || close(w.y, vis.max.y, 1e-3));
        }
        assert!(close(vis.width(), view.x / c.zoom, 1e-2) && close(vis.height(), view.y / c.zoom, 1e-2));

        let target = v(rng.range(-80.0, 80.0), rng.range(-80.0, 80.0));
        let zoom = c.zoom;
        c.center_on(target, view);
        assert_eq!(c.zoom, zoom);
        assert!(vclose(c.world_to_view(target), view.scale(0.5), 0.02));
    }
}

#[test]
fn camera_and_settings_survive_serde_and_old_files() {
    let c = Camera2D { zoom: 37.5, origin: v(-3.25, 8.5), y_up: true, min_zoom: 0.5, max_zoom: 6400.0, unit_zoom: 50.0 };
    let json = serde_json::to_string(&c).unwrap();
    assert_eq!(serde_json::from_str::<Camera2D>(&json).unwrap(), c);

    // A file that only knows some of the fields still loads.
    let partial: Camera2D = serde_json::from_str(r#"{"zoom": 2.0, "y_up": true}"#).unwrap();
    assert_eq!(partial, Camera2D { zoom: 2.0, y_up: true, ..Camera2D::default() });
    assert_eq!(serde_json::from_str::<Camera2D>("{}").unwrap(), Camera2D::default());

    let s = SnapSettings { grid: Some(0.25), angle_step_deg: Some(15.0), midpoints: false, ..SnapSettings::default() };
    let json = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<SnapSettings>(&json).unwrap(), s);
    let partial: SnapSettings = serde_json::from_str(r#"{"grid": 0.5}"#).unwrap();
    assert_eq!(partial, SnapSettings { grid: Some(0.5), ..SnapSettings::default() });

    for h in Handle::ALL {
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(serde_json::from_str::<Handle>(&json).unwrap(), h);
    }
}

// ---------------------------------------------------------------------------
// Grid
// ---------------------------------------------------------------------------

#[test]
fn adaptive_grid_picks_the_first_rung_that_is_wide_enough() {
    // 0.5 m grid, lines at least 10 px apart, 5 minors per major.
    let g = adaptive_grid(0.5, 100.0, 10.0, 5);
    assert_eq!(g, GridLevels { minor: 0.5, major: 2.5, minor_strength: 1.0 });

    // Exactly at the limit the base grid is still used, fully faded out.
    let g = adaptive_grid(0.5, 20.0, 10.0, 5);
    assert_eq!(g, GridLevels { minor: 0.5, major: 2.5, minor_strength: 0.0 });

    let g = adaptive_grid(0.5, 10.0, 10.0, 5);
    assert_eq!((g.minor, g.major), (2.5, 12.5));
    assert!(close(g.minor_strength, 0.375, 1e-6));

    let g = adaptive_grid(0.5, 3.99, 10.0, 5);
    assert_eq!((g.minor, g.major), (12.5, 62.5));
    assert!(g.minor_strength > 0.99);

    // Zooming in never makes the grid finer than the base step.
    let g = adaptive_grid(0.5, 1e5, 10.0, 5);
    assert_eq!(g, GridLevels { minor: 0.5, major: 2.5, minor_strength: 1.0 });

    // Invalid input is repaired instead of producing NaN or a zero step.
    assert_eq!(adaptive_grid(0.0, 100.0, 10.0, 5).minor, 1.0);
    assert_eq!(adaptive_grid(f32::NAN, 100.0, 10.0, 5).minor, 1.0);
    assert_eq!(adaptive_grid(0.5, f32::NAN, 0.25, 5).minor, 0.5);
    assert_eq!(adaptive_grid(0.5, -3.0, 0.25, 5).minor, 0.5);
    let g = adaptive_grid(1.0, 1.0, 1.0, 0);
    assert_eq!((g.minor, g.major), (1.0, 2.0));
    let g = adaptive_grid(1.0, 1e-30, 10.0, 10);
    assert!(g.minor.is_finite() && g.major.is_finite() && g.minor > 0.0);
}

#[test]
fn adaptive_grid_invariants_hold_over_a_zoom_sweep() {
    for (base, sub, min_px) in [(0.5f32, 5u32, 10.0f32), (1.0, 10, 8.0), (0.25, 2, 12.0), (10.0, 4, 6.0)] {
        let mut previous: Option<(f32, GridLevels)> = None;
        // Sweep from far out to far in, 2% per step.
        let mut zoom = 1e-3f32;
        while zoom < 1e4 {
            let g = adaptive_grid(base, zoom, min_px, sub);
            assert!(g.minor * zoom >= min_px * 0.999_99, "minor lines closer than min_px at zoom {zoom}");
            assert!(close(g.major, g.minor * sub as f32, g.major * 1e-6));
            assert!((0.0..=1.0).contains(&g.minor_strength));

            // The step is base * sub^k for a whole k >= 0, and no coarser than needed.
            let k = (g.minor / base).ln() / (sub as f32).ln();
            assert!(k > -1e-3 && (k - k.round()).abs() < 1e-3, "minor {} is not on the ladder", g.minor);
            if g.minor > base * 1.001 {
                assert!(g.minor / sub as f32 * zoom < min_px * 1.000_01, "a finer rung would have fitted at zoom {zoom}");
            }

            // No pop: when the level changes, the lines that vanish were at strength ~0 and the
            // lines that become minor were major (drawn at full strength) and now have strength ~1.
            if let Some((prev_zoom, prev)) = previous {
                if prev.minor != g.minor {
                    assert!(zoom > prev_zoom && g.minor < prev.minor);
                    assert!(close(prev.minor, g.major, g.major * 1e-6));
                    assert!(prev.minor_strength > 0.9, "old level was at {}", prev.minor_strength);
                    assert!(g.minor_strength < 0.1, "new level starts at {}", g.minor_strength);
                } else {
                    assert!(g.minor_strength >= prev.minor_strength);
                }
            }
            previous = Some((zoom, g));
            zoom *= 1.02;
        }
    }
}

#[test]
fn grid_lines_are_exact_multiples_of_the_step() {
    assert_eq!(grid_lines(0.0, 1.0, 0.25, 100), vec![0.0, 0.25, 0.5, 0.75, 1.0]);
    assert_eq!(grid_lines(-1.0, 1.0, 0.5, 100), vec![-1.0, -0.5, 0.0, 0.5, 1.0]);
    assert_eq!(grid_lines(-0.74, -0.26, 0.25, 10), vec![-0.5]);
    assert_eq!(grid_lines(0.1, 0.2, 0.25, 10), Vec::<f32>::new());
    assert_eq!(grid_lines(-7.5, -6.0, 0.5, 10), vec![-7.5, -7.0, -6.5, -6.0]);
    // A swapped range is the same range.
    assert_eq!(grid_lines(1.0, 0.0, 0.25, 100), grid_lines(0.0, 1.0, 0.25, 100));
    // Zero is never negative zero.
    let lines = grid_lines(-0.3, 0.3, 0.5, 10);
    assert_eq!(lines, vec![0.0]);
    assert!(lines[0].is_sign_positive());

    // Far from the origin: around one million with a quarter step.
    let lines = grid_lines(999_999.0, 1_000_001.0, 0.25, 100);
    let expected: Vec<f32> = (0..9).map(|i| (999_999.0f64 + 0.25 * i as f64) as f32).collect();
    assert_eq!(lines, expected);
    let lines = grid_lines(-1_000_001.0, -999_999.0, 0.25, 100);
    let expected: Vec<f32> = (0..9).map(|i| (-1_000_001.0f64 + 0.25 * i as f64) as f32).collect();
    assert_eq!(lines, expected);

    // A step that is not exact in binary: every line is index * step rounded once, both ends
    // included even though 12345 / 0.1f32 is just below a whole number.
    let step = 0.1f32;
    let lines = grid_lines(12_345.0, 12_350.0, step, 1000);
    let expected: Vec<f32> = (123_450..=123_500).map(|i| (i as f64 * step as f64) as f32).collect();
    assert_eq!(lines, expected);
    assert_eq!((lines[0], lines[50]), (12_345.0, 12_350.0));

    // Summing the step instead would have drifted by now; the indexed result has not.
    let mut acc = 12_345.0f32;
    for _ in 0..50 {
        acc += step;
    }
    assert_ne!(acc, 12_350.0, "the naive accumulation is expected to drift");

    for (min, max, step, cap) in [(0.0, 1.0, 0.0, 10), (0.0, 1.0, -1.0, 10), (0.0, 1.0, f32::NAN, 10), (f32::NAN, 1.0, 0.5, 10), (0.0, f32::INFINITY, 0.5, 10), (0.0, 1.0, 0.5, 0)] {
        assert!(grid_lines(min, max, step, cap).is_empty());
    }
    // Indices beyond what a double can count exactly give nothing rather than garbage.
    assert!(grid_lines(-1e30, 1e30, 1e-10, 10).is_empty());
}

#[test]
fn grid_lines_respect_the_count_cap() {
    // 1001 multiples, at most 100 wanted: every 11th one, still spanning the range.
    let lines = grid_lines(0.0, 1000.0, 1.0, 100);
    let expected: Vec<f32> = (0..=90).map(|i| (i * 11) as f32).collect();
    assert_eq!(lines, expected);

    assert_eq!(grid_lines(0.0, 1000.0, 1.0, 1), vec![0.0]);
    assert_eq!(grid_lines(0.0, 10.0, 1.0, 11).len(), 11);
    assert_eq!(grid_lines(0.0, 10.0, 1.0, 10), vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
    // Thinned lines stay on multiples of the stride, also for negative ranges.
    assert_eq!(grid_lines(-10.0, 10.0, 1.0, 5), vec![-10.0, -5.0, 0.0, 5.0, 10.0]);
    assert_eq!(grid_lines(-9.0, 9.0, 1.0, 5), vec![-8.0, -4.0, 0.0, 4.0, 8.0]);

    let mut rng = Rng(555);
    for _ in 0..3000 {
        let step = [0.1f32, 0.25, 0.5, 1.0, 2.5, 3.0, 10.0][rng.below(7) as usize];
        let centre = rng.range(-1.0, 1.0) * 10f32.powf(rng.range(0.0, 5.0));
        let half = 10f32.powf(rng.range(-1.0, 4.0));
        let (min, max) = (centre - half, centre + half);
        let cap = 1 + rng.below(300) as usize;
        let lines = grid_lines(min, max, step, cap);
        assert!(lines.len() <= cap, "{} lines for a cap of {cap}", lines.len());
        for pair in lines.windows(2) {
            assert!(pair[0] < pair[1], "not strictly ascending: {pair:?}");
        }
        for l in &lines {
            assert!(*l >= min && *l <= max, "{l} outside [{min}, {max}]");
            let index = (*l as f64 / step as f64).round();
            assert_eq!(*l, (index * step as f64) as f32, "{l} is not a multiple of {step}");
        }
        // Whenever something fits and the cap allows it, the range is well covered.
        let exact = ((max as f64 / step as f64).floor() - (min as f64 / step as f64).ceil()) as i64 + 1;
        if exact >= 1 && (exact as usize) <= cap {
            assert!(lines.len() as i64 >= exact, "{} lines, {exact} multiples in [{min}, {max}] step {step}", lines.len());
        }
        if exact as usize > cap && cap >= 4 {
            assert!(lines.len() * 2 + 2 >= cap, "only {} lines for a cap of {cap}", lines.len());
        }
    }
}

#[test]
fn is_major_classifies_grid_lines() {
    assert!(is_major(0.0, 2.5));
    assert!(is_major(2.5, 2.5));
    assert!(is_major(-5.0, 2.5));
    assert!(!is_major(0.5, 2.5));
    assert!(!is_major(-2.0, 2.5));
    assert!(is_major(1_000_000.0, 1.0));
    assert!(!is_major(1_000_000.25, 1.0));
    assert!(!is_major(1.0, 0.0));
    assert!(!is_major(1.0, f32::NAN));
    assert!(!is_major(f32::NAN, 1.0));

    let g = adaptive_grid(0.5, 100.0, 10.0, 5);
    let majors: Vec<f32> = grid_lines(0.0, 10.0, g.minor, 100).into_iter().filter(|x| is_major(*x, g.major)).collect();
    assert_eq!(majors, vec![0.0, 2.5, 5.0, 7.5, 10.0]);

    // With a step that is not exact in binary, exactly one line in ten is major.
    let lines = grid_lines(-50.0, 50.0, 0.1, 5000);
    assert_eq!(lines.len(), 1001);
    assert_eq!(lines.iter().filter(|x| is_major(**x, 1.0)).count(), 101);
    // The same far from the origin, where the lines carry visible rounding.
    let lines = grid_lines(4990.0, 5010.0, 0.1, 5000);
    assert_eq!(lines.len(), 201);
    let majors: Vec<f32> = lines.iter().copied().filter(|x| is_major(*x, 1.0)).collect();
    assert_eq!(majors, (4990..=5010).map(|i| i as f32).collect::<Vec<f32>>());

    // Around one million with a quarter step: one line in four is major, on both sides of zero.
    for (min, max) in [(999_990.0f32, 1_000_010.0f32), (-1_000_010.0, -999_990.0)] {
        let lines = grid_lines(min, max, 0.25, 1000);
        assert_eq!(lines.len(), 81);
        let majors: Vec<f32> = lines.iter().copied().filter(|x| is_major(*x, 1.0)).collect();
        assert_eq!(majors, (0..=20).map(|i| min + i as f32).collect::<Vec<f32>>());
        // And the level above it: one line in twenty with a major step of 5.
        assert_eq!(lines.iter().filter(|x| is_major(**x, 5.0)).count(), 5);
    }
    // The allowance for rounding is capped, so it never reaches a line a quarter step away
    // (at four million a single-precision value has a resolution of exactly 0.25).
    for offset in [0.25f32, 0.5, 0.75] {
        assert!(!is_major(4_000_000.0 + offset, 1.0), "offset {offset}");
        assert!(!is_major(-4_000_000.0 - offset, 1.0), "offset {offset}");
    }
    assert!(is_major(4_000_000.0, 1.0) && is_major(-4_000_000.0, 1.0));
}

#[test]
fn adaptive_levels_mark_exactly_every_nth_visible_line_as_major() {
    // The way a canvas paints its grid: levels for the zoom, lines for what is visible, majors by
    // `is_major`. Steps that are not exact in binary and views far from the origin must still give
    // exactly one major line per `subdivisions` lines.
    let mut rng = Rng(271_828);
    for _ in 0..3000 {
        let base = [0.05f32, 0.1, 0.2, 0.25, 0.5, 1.0, 10.0][rng.below(7) as usize];
        let sub = [2u32, 4, 5, 10][rng.below(4) as usize];
        let zoom = 10f32.powf(rng.range(-2.0, 3.0));
        let g = adaptive_grid(base, zoom, 8.0, sub);
        let centre = rng.range(-1.0, 1.0) * 10f32.powf(rng.range(0.0, 4.5));
        let half = 500.0 / zoom;
        let lines = grid_lines(centre - half, centre + half, g.minor, 4096);
        // 1000 px of view with lines at least 8 px apart: never thinned, and (unless the base step
        // itself is wider than that) never sparse.
        assert!(lines.len() <= 126, "{} lines at zoom {zoom}", lines.len());
        if g.minor * zoom * 2.0 < 1000.0 {
            assert!(!lines.is_empty());
        }
        for l in &lines {
            let index = (*l as f64 / g.minor as f64).round() as i64;
            let expected = index.rem_euclid(sub as i64) == 0;
            assert_eq!(is_major(*l, g.major), expected, "line {l} (index {index}) with minor {} major {}", g.minor, g.major);
        }
    }
}

// ---------------------------------------------------------------------------
// Rulers and formatting
// ---------------------------------------------------------------------------

#[test]
fn nice_step_follows_the_1_2_5_ladder() {
    for (raw, expected) in [
        (0.07, 0.1),
        (0.1, 0.1),
        (0.11, 0.2),
        (0.2, 0.2),
        (0.3, 0.5),
        (0.5, 0.5),
        (0.7, 1.0),
        (1.0, 1.0),
        (3.0, 5.0),
        (5.0, 5.0),
        (7.0, 10.0),
        (12.0, 20.0),
        (1234.0, 2000.0),
        (0.0004, 0.0005),
        (64.0, 100.0),
    ] {
        assert_eq!(nice_step(raw), expected, "nice_step({raw})");
    }
    for bad in [0.0, -3.0, f32::NAN, f32::INFINITY] {
        assert_eq!(nice_step(bad), 1.0);
    }
    assert!(nice_step(f32::MAX).is_finite());

    let mut rng = Rng(31337);
    for _ in 0..3000 {
        let raw = 10f32.powf(rng.range(-6.0, 9.0));
        let step = nice_step(raw);
        assert!(step >= raw * 0.999_99 && step <= raw * 2.500_1, "nice_step({raw}) = {step}");
        let mantissa = step as f64 / 10f64.powf((step as f64).log10().floor());
        assert!([1.0, 2.0, 5.0, 10.0].iter().any(|m| (mantissa - m).abs() < 1e-4), "{step} is not a 1-2-5 value");
    }
}

#[test]
fn format_length_uses_the_decimals_of_the_step() {
    assert_eq!(format_length(1.5, "m", 0.5), "1.5 m");
    assert_eq!(format_length(2.0, "m", 0.5), "2.0 m");
    assert_eq!(format_length(3.0, "px", 1.0), "3 px");
    assert_eq!(format_length(12.0, "", 10.0), "12");
    assert_eq!(format_length(1.0, "", 0.25), "1.00");
    assert_eq!(format_length(0.3, "", 0.1), "0.3");
    assert_eq!(format_length(0.125, "", 0.005), "0.125");
    assert_eq!(format_length(1_000_000.25, "m", 0.25), "1000000.25 m");
    assert_eq!(format_length(-2.5, "m", 0.5), "-2.5 m");
    assert_eq!(format_length(-0.26, "", 0.25), "-0.26");
    // Never a negative zero.
    assert_eq!(format_length(-0.0, "", 0.1), "0.0");
    assert_eq!(format_length(-0.04, "", 0.1), "0.0");
    assert_eq!(format_length(-0.4, "px", 1.0), "0 px");
    // Whitespace-only units count as no unit; odd steps fall back to two significant digits.
    assert_eq!(format_length(2.0, "  ", 1.0), "2");
    assert_eq!(format_length(0.3333, "", 1.0 / 3.0), "0.33");
    assert_eq!(format_length(1.5, "m", 0.0), "1.50 m");
    assert_eq!(format_length(1.5, "m", f32::NAN), "1.50 m");
    assert_eq!(format_length(f32::NAN, "m", 0.5), "--");
    assert_eq!(format_length(f32::INFINITY, "m", 0.5), "--");
}

fn labels(ticks: &[RulerTick]) -> Vec<&str> {
    ticks.iter().filter_map(|t| t.label.as_deref()).collect()
}

#[test]
fn ruler_ticks_use_1_2_5_steps_and_exact_labels() {
    // 1 px per unit, labels at least 64 px apart: majors every 100, minors every 20.
    let c = cam(1.0, Vec2::ZERO, false);
    let ticks = ruler_ticks(500.0, &c, Axis::X, 64.0, "");
    assert_eq!(ticks.len(), 26);
    assert_eq!(labels(&ticks), ["0", "100", "200", "300", "400", "500"]);
    for (i, t) in ticks.iter().enumerate() {
        assert_eq!(t.world, (i * 20) as f32);
        assert_eq!(t.view, t.world);
        assert_eq!(t.level, if i % 5 == 0 { TickLevel::Major } else { TickLevel::Minor });
        assert_eq!(t.label.is_some(), t.level == TickLevel::Major);
    }

    // CAD: 100 px per metre, view starting at -1 m: majors every metre, minors every 0.2 m.
    let c = cam(100.0, v(-1.0, 0.0), false);
    let ticks = ruler_ticks(400.0, &c, Axis::X, 64.0, "m");
    assert_eq!(ticks.len(), 21);
    assert_eq!(labels(&ticks), ["-1 m", "0 m", "1 m", "2 m", "3 m"]);
    for (i, t) in ticks.iter().enumerate() {
        assert_eq!(t.world, ((i as i64 - 5) as f64 * 0.2) as f32);
        assert!(close(t.view, i as f32 * 20.0, 1e-3));
    }

    // Major 0.5 (mantissa 5): one decimal, minors every 0.1, and zero is "0.0", not "-0.0".
    let c = cam(200.0, v(-0.6, 0.0), false);
    let ticks = ruler_ticks(400.0, &c, Axis::X, 64.0, "");
    assert_eq!(ticks.len(), 21);
    assert_eq!(labels(&ticks), ["-0.5", "0.0", "0.5", "1.0"]);
    assert_eq!(ticks[1].world, -0.5);
    assert_eq!(ticks[2].world, -0.4);

    // Major 0.2 (mantissa 2): four minors of 0.05 per major.
    let c = cam(400.0, Vec2::ZERO, false);
    let ticks = ruler_ticks(400.0, &c, Axis::X, 64.0, "");
    assert_eq!(ticks.len(), 21);
    assert_eq!(labels(&ticks), ["0.0", "0.2", "0.4", "0.6", "0.8", "1.0"]);
    assert_eq!(ticks.iter().filter(|t| t.level == TickLevel::Major).count(), 6);
    assert_eq!(ticks[1].world, 0.05);
    assert_eq!(ticks[4].level, TickLevel::Major);

    // Zoomed far in: the labels get the decimals of the step (0.002 here).
    let c = cam(40_000.0, v(1.0, 0.0), false);
    let ticks = ruler_ticks(300.0, &c, Axis::X, 64.0, "m");
    assert_eq!(labels(&ticks), ["1.000 m", "1.002 m", "1.004 m", "1.006 m"]);
}

#[test]
fn ruler_ticks_stay_exact_far_from_the_origin() {
    // One million units out, 100 px per unit: majors every unit, minors every 0.2.
    for (origin, first) in [(1_000_000.0f32, 1_000_000i64), (-1_000_000.0, -1_000_000)] {
        let c = cam(100.0, v(origin, 0.0), false);
        let ticks = ruler_ticks(400.0, &c, Axis::X, 64.0, "");
        assert_eq!(ticks.len(), 21);
        let expected: Vec<String> = (0..5).map(|i| (first + i).to_string()).collect();
        assert_eq!(labels(&ticks), expected);
        for (i, t) in ticks.iter().enumerate() {
            assert!(close(t.view, i as f32 * 20.0, 1e-2), "tick {i} at {}", t.view);
            assert_eq!(t.world, (first as f64 + i as f64 * 0.2) as f32);
        }
    }

    // Zoomed in so far that single precision cannot tell the ticks apart any more (its resolution
    // out here is 0.0625): positions and labels are still computed from the tick index.
    let c = cam(4000.0, v(1_000_000.0, 0.0), false);
    let ticks = ruler_ticks(400.0, &c, Axis::X, 64.0, "m");
    assert_eq!(labels(&ticks), ["1000000.00 m", "1000000.02 m", "1000000.04 m", "1000000.06 m", "1000000.08 m", "1000000.10 m"]);
    assert_eq!(ticks.len(), 21);
    for (i, t) in ticks.iter().enumerate() {
        assert!(close(t.view, i as f32 * 20.0, 1e-2), "tick {i} at {}", t.view);
        assert_eq!(t.level, if i % 4 == 0 { TickLevel::Major } else { TickLevel::Minor });
    }
}

#[test]
fn ruler_ticks_respect_y_up_on_the_vertical_axis() {
    // Y up: the top of the view shows y = 3, the bottom y = -1.
    let c = cam(100.0, v(0.0, 3.0), true);
    let ticks = ruler_ticks(400.0, &c, Axis::Y, 64.0, "");
    assert_eq!(ticks.len(), 21);
    assert_eq!(labels(&ticks), ["3", "2", "1", "0", "-1"]);
    assert_eq!((ticks[0].world, ticks[0].view), (3.0, 0.0));
    assert_eq!(ticks[20].world, -1.0);
    assert!(close(ticks[20].view, 400.0, 1e-3));

    // Y down: the same camera reads 3 at the top and 7 at the bottom.
    let c = cam(100.0, v(0.0, 3.0), false);
    let ticks = ruler_ticks(400.0, &c, Axis::Y, 64.0, "");
    assert_eq!(labels(&ticks), ["3", "4", "5", "6", "7"]);

    // The horizontal axis ignores y_up.
    let up = cam(100.0, v(-1.0, 3.0), true);
    let down = cam(100.0, v(-1.0, 3.0), false);
    assert_eq!(ruler_ticks(400.0, &up, Axis::X, 64.0, "m"), ruler_ticks(400.0, &down, Axis::X, 64.0, "m"));
}

#[test]
fn ruler_ticks_invariants_hold_for_random_cameras() {
    let mut rng = Rng(8080);
    for i in 0..1500 {
        let zoom = 10f32.powf(rng.range(-2.0, 3.5));
        let span = 1000.0 / zoom;
        let c = cam(zoom, v(rng.range(-3.0, 3.0) * span, rng.range(-3.0, 3.0) * span), i % 2 == 0);
        let axis = if rng.flag() { Axis::X } else { Axis::Y };
        let extent = rng.range(50.0, 1500.0);
        let target = rng.range(30.0, 140.0);
        let ticks = ruler_ticks(extent, &c, axis, target, "");
        assert!(!ticks.is_empty());

        let mut last_major: Option<f32> = None;
        for pair in ticks.windows(2) {
            assert!(pair[0].view < pair[1].view, "ticks are not sorted by view position");
        }
        for t in &ticks {
            assert!(t.view >= -0.01 && t.view <= extent + 0.01, "tick at {} outside 0..{extent}", t.view);
            // The view position is where the camera puts that world coordinate.
            let on_screen = match axis {
                Axis::X => c.world_to_view(v(t.world, 0.0)).x,
                Axis::Y => c.world_to_view(v(0.0, t.world)).y,
            };
            assert!(close(on_screen, t.view, 0.01 + extent * 1e-3), "{on_screen} vs {}", t.view);
            match (&t.label, t.level) {
                (Some(text), TickLevel::Major) => {
                    let value: f64 = text.parse().expect("a label without unit is a number");
                    assert!((value - t.world as f64).abs() <= 1e-5 * (1.0 + value.abs()), "label {text} for {}", t.world);
                    assert!(!(text.starts_with('-') && value == 0.0), "negative zero label {text}");
                    if let Some(prev) = last_major {
                        assert!(t.view - prev >= target * 0.999, "labels {} px apart, wanted {target}", t.view - prev);
                        // Never needlessly sparse: a 1-2-5 step is at most 2.5x the request.
                        assert!(t.view - prev <= target * 2.51);
                    }
                    last_major = Some(t.view);
                }
                (None, TickLevel::Minor) => {}
                other => panic!("label and level disagree: {other:?}"),
            }
        }
    }
}

#[test]
fn ruler_ticks_handle_bad_input_and_cap_their_count() {
    let c = cam(1.0, Vec2::ZERO, false);
    for bad in [0.0, -10.0, f32::NAN, f32::INFINITY] {
        assert!(ruler_ticks(bad, &c, Axis::X, 64.0, "").is_empty());
    }
    // A label spacing below the minimum is raised to it; NaN falls back to a sane default.
    assert_eq!(ruler_ticks(500.0, &c, Axis::X, 0.0, ""), ruler_ticks(500.0, &c, Axis::X, RULER_MIN_LABEL_PX, ""));
    assert_eq!(ruler_ticks(500.0, &c, Axis::X, f32::NAN, ""), ruler_ticks(500.0, &c, Axis::X, 64.0, ""));

    // 100 000 px at 2 px per minor tick would be 50 001 ticks: only majors remain, cut at the cap.
    let ticks = ruler_ticks(100_000.0, &c, Axis::X, 10.0, "");
    assert_eq!(ticks.len(), RULER_MAX_TICKS);
    assert!(ticks.iter().all(|t| t.level == TickLevel::Major && t.label.is_some()));
    assert_eq!((ticks[0].world, ticks[1].world), (0.0, 10.0));
    assert_eq!(ticks[RULER_MAX_TICKS - 1].world, ((RULER_MAX_TICKS - 1) * 10) as f32);

    // A camera with a broken zoom still yields ticks instead of panicking.
    let broken = Camera2D { zoom: f32::NAN, ..Camera2D::default() };
    assert_eq!(ruler_ticks(500.0, &broken, Axis::X, 64.0, ""), ruler_ticks(500.0, &c, Axis::X, 64.0, ""));
}

// ---------------------------------------------------------------------------
// Angles
// ---------------------------------------------------------------------------

#[test]
fn angle_helpers_work() {
    let o = Vec2::ZERO;
    assert_eq!(angle_deg(o, v(1.0, 0.0)), 0.0);
    assert_eq!(angle_deg(o, v(0.0, 1.0)), 90.0);
    assert_eq!(angle_deg(o, v(-1.0, 0.0)), 180.0);
    assert_eq!(angle_deg(o, v(0.0, -1.0)), 270.0);
    assert!(close(angle_deg(v(2.0, 2.0), v(5.0, 5.0)), 45.0, 1e-4));
    assert!(close(angle_deg(v(2.0, 2.0), v(5.0, -1.0)), 315.0, 1e-4));
    let almost = angle_deg(o, v(1.0, -1e-12));
    assert!((0.0..360.0).contains(&almost));
    assert_eq!(angle_deg(v(3.0, 3.0), v(3.0, 3.0)), 0.0);
    assert_eq!(angle_deg(o, v(f32::NAN, 1.0)), 0.0);

    // Projection onto the nearest ray, exact on the axes and diagonals.
    assert_eq!(snap_angle(v(10.0, 1.0), 90.0), v(10.0, 0.0));
    assert_eq!(snap_angle(v(1.0, 10.0), 90.0), v(0.0, 10.0));
    assert_eq!(snap_angle(v(-10.0, -1.0), 90.0), v(-10.0, 0.0));
    assert_eq!(snap_angle(v(3.0, -7.0), 90.0), v(0.0, -7.0));
    assert_eq!(snap_angle(v(5.0, 4.0), 45.0), v(4.5, 4.5));
    assert_eq!(snap_angle(v(-5.0, 4.0), 45.0), v(-4.5, 4.5));
    assert_eq!(snap_angle(v(5.0, 0.5), 45.0), v(5.0, 0.0));
    let flat = snap_angle(v(3.0, -0.2), 90.0);
    assert!(flat.y == 0.0 && flat.y.is_sign_positive());

    // 30 degree steps: (10, 5) is at 26.57 degrees, so it lands on the 30 degree ray.
    let p = snap_angle(v(10.0, 5.0), 30.0);
    assert!(close(angle_deg(o, p), 30.0, 1e-3));
    let cos30 = 30f32.to_radians().cos();
    let sin30 = 30f32.to_radians().sin();
    let along = 10.0 * cos30 + 5.0 * sin30;
    assert!(vclose(p, v(along * cos30, along * sin30), 1e-4));

    // Invalid steps and vectors come back unchanged.
    for bad in [0.0, -45.0, f32::NAN, f32::INFINITY] {
        assert_eq!(snap_angle(v(3.0, 4.0), bad), v(3.0, 4.0));
    }
    assert_eq!(snap_angle(Vec2::ZERO, 45.0), Vec2::ZERO);
    assert!(snap_angle(v(f32::NAN, 1.0), 45.0).x.is_nan());
}

// ---------------------------------------------------------------------------
// Snapping
// ---------------------------------------------------------------------------

#[test]
fn snap_free_and_grid() {
    let empty = geo(&[], &[]);
    let r = snap(v(1.26, -0.74), None, &empty, 10.0, &SnapSettings::off());
    assert_eq!(r, SnapResult { point: v(1.26, -0.74), kind: SnapKind::Free, guides: vec![], angle_deg: None });

    // The grid is unconditional: the nearest node, however far the cursor is from it.
    let grid = SnapSettings { grid: Some(0.5), ..SnapSettings::off() };
    let r = snap(v(1.26, -0.74), None, &empty, 10.0, &grid);
    assert_eq!((r.point, r.kind), (v(1.5, -0.5), SnapKind::Grid));
    assert!(r.guides.is_empty());
    let r = snap(v(1.249, 1000.26), None, &empty, 1e-3, &grid);
    assert_eq!((r.point, r.kind), (v(1.0, 1000.5), SnapKind::Grid));
    let r = snap(v(-0.1, 0.1), None, &empty, 10.0, &grid);
    assert_eq!(r.point, v(0.0, 0.0));
    assert!(r.point.x.is_sign_positive());

    // An unusable grid step is no grid.
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let s = SnapSettings { grid: Some(bad), ..SnapSettings::off() };
        assert_eq!(snap(v(1.26, -0.74), None, &empty, 10.0, &s).kind, SnapKind::Free);
    }

    // A non-finite cursor comes back as it is.
    let r = snap(v(f32::NAN, 2.0), None, &empty, 10.0, &SnapSettings::default());
    assert!(r.point.x.is_nan() && r.point.y == 2.0);
    assert_eq!(r.kind, SnapKind::Free);
}

#[test]
fn snap_each_object_kind() {
    let points = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0)];
    let segments = [seg(0.0, 0.0, 10.0, 0.0), seg(20.0, 20.0, 30.0, 30.0), seg(5.0, -5.0, 5.0, 5.0), seg(0.0, 2.0, 4.0, 4.0)];
    let g = geo(&points, &segments);

    // Point: exactly the point.
    let s = SnapSettings { points: true, ..off10() };
    let r = snap(v(9.5, 0.4), None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(10.0, 0.0), SnapKind::Point(1)));
    assert!(r.guides.is_empty() && r.angle_deg.is_none());
    // The nearest one wins, not the first one.
    let r = snap(v(10.2, 9.6), None, &g, 1.0, &s);
    assert_eq!(r.kind, SnapKind::Point(2));

    // Intersection: indices ascending, the crossing computed exactly.
    let s = SnapSettings { intersections: true, ..off10() };
    let r = snap(v(5.3, 0.2), None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Intersection(0, 2)));
    assert_eq!(snap(v(7.0, 0.2), None, &g, 10.0, &s).kind, SnapKind::Free);

    // Midpoint: exactly `Segment2::midpoint`.
    let s = SnapSettings { midpoints: true, ..off10() };
    let r = snap(v(2.1, 3.3), None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (segments[3].midpoint(), SnapKind::Midpoint(3)));
    assert_eq!(r.point, v(2.0, 3.0));
    let r = snap(v(25.5, 24.6), None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(25.0, 25.0), SnapKind::Midpoint(1)));

    // On segment: the foot of the cursor, clamped to the ends.
    let s = SnapSettings { on_segments: true, ..off10() };
    let r = snap(v(3.0, 0.5), None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(3.0, 0.0), SnapKind::OnSegment(0)));
    let r = snap(v(10.6, 0.3), None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(10.0, 0.0), SnapKind::OnSegment(0)));
    let r = snap(v(26.0, 25.0), None, &g, 10.0, &s);
    assert_eq!(r.kind, SnapKind::OnSegment(1));
    assert!(vclose(r.point, v(25.5, 25.5), 1e-5));
    assert_eq!(snap(v(3.0, 1.2), None, &g, 10.0, &s).kind, SnapKind::Free);
}

#[test]
fn snap_alignment_locks_x_or_y_to_a_candidate() {
    let points = [v(4.0, 7.0), v(9.0, 2.0)];
    let s = SnapSettings { alignment: true, ..off10() };

    // Only x is close to a candidate: x locks, y stays with the cursor.
    let one = [points[0]];
    let r = snap(v(4.3, 2.3), None, &geo(&one, &[]), 10.0, &s);
    assert_eq!((r.point, r.kind), (v(4.0, 2.3), SnapKind::Alignment));
    assert_eq!(r.guides, vec![SnapGuide { from: v(4.0, 7.0), to: v(4.0, 2.3), kind: GuideKind::Vertical }]);

    // The free axis still lands on the grid when there is one.
    let with_grid = SnapSettings { grid: Some(0.5), ..s };
    let r = snap(v(4.3, 2.3), None, &geo(&one, &[]), 10.0, &with_grid);
    assert_eq!((r.point, r.kind), (v(4.0, 2.5), SnapKind::Alignment));

    // Only y is close.
    let r = snap(v(1.0, 6.5), None, &geo(&one, &[]), 10.0, &s);
    assert_eq!((r.point, r.kind), (v(1.0, 7.0), SnapKind::Alignment));
    assert_eq!(r.guides, vec![SnapGuide { from: v(4.0, 7.0), to: v(1.0, 7.0), kind: GuideKind::Horizontal }]);

    // x from one point and y from another: both guides.
    let r = snap(v(4.3, 2.2), None, &geo(&points, &[]), 10.0, &s);
    assert_eq!((r.point, r.kind), (v(4.0, 2.0), SnapKind::Alignment));
    assert_eq!(
        r.guides,
        vec![
            SnapGuide { from: v(4.0, 7.0), to: v(4.0, 2.0), kind: GuideKind::Vertical },
            SnapGuide { from: v(9.0, 2.0), to: v(4.0, 2.0), kind: GuideKind::Horizontal },
        ]
    );

    // The candidate whose coordinate is nearest wins the axis.
    let two = [v(4.4, 50.0), v(4.25, -50.0)];
    let r = snap(v(4.3, 0.0), None, &geo(&two, &[]), 10.0, &s);
    assert_eq!(r.point, v(4.25, 0.0));
    assert_eq!(r.guides[0].from, v(4.25, -50.0));

    // The anchor is a candidate too: a nearly horizontal line becomes horizontal.
    let r = snap(v(7.0, 5.4), Some(v(0.0, 5.0)), &geo(&[], &[]), 10.0, &s);
    assert_eq!((r.point, r.kind), (v(7.0, 5.0), SnapKind::Alignment));
    assert_eq!(r.guides, vec![SnapGuide { from: v(0.0, 5.0), to: v(7.0, 5.0), kind: GuideKind::Horizontal }]);

    // Too far on both axes: nothing.
    assert_eq!(snap(v(6.0, 4.5), None, &geo(&points, &[]), 10.0, &s).kind, SnapKind::Free);
}

#[test]
fn snap_priority_is_point_intersection_midpoint_segment_alignment_grid_free() {
    // The cursor has a candidate of every kind within one world unit.
    let points = [v(5.2, 0.1)];
    let segments = [seg(0.0, 0.0, 10.0, 0.0), seg(5.0, -5.0, 5.0, 5.0)];
    let g = geo(&points, &segments);
    let cursor = v(5.3, 0.2);
    let mut s = SnapSettings { grid: Some(1.0), tolerance_px: 10.0, ..SnapSettings::default() };

    let r = snap(cursor, None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.2, 0.1), SnapKind::Point(0)));

    s.points = false;
    let r = snap(cursor, None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Intersection(0, 1)));

    s.intersections = false;
    let r = snap(cursor, None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Midpoint(0)));

    s.midpoints = false;
    let r = snap(cursor, None, &g, 10.0, &s);
    assert_eq!(r.kind, SnapKind::OnSegment(0));
    assert!(vclose(r.point, v(5.3, 0.0), 1e-6));

    s.on_segments = false;
    let r = snap(cursor, None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.2, 0.1), SnapKind::Alignment));
    assert_eq!(r.guides.len(), 2);

    s.alignment = false;
    let r = snap(cursor, None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Grid));

    s.grid = None;
    let r = snap(cursor, None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (cursor, SnapKind::Free));

    // A higher rule wins even when a lower one has a nearer candidate: the point is 0.9 away,
    // the segment 0.05.
    let far_point = [v(3.0, 0.9)];
    let r = snap(v(3.0, 0.05), None, &geo(&far_point, &segments), 10.0, &SnapSettings { tolerance_px: 10.0, ..SnapSettings::default() });
    assert_eq!((r.point, r.kind), (v(3.0, 0.9), SnapKind::Point(0)));
}

#[test]
fn snap_tolerance_is_in_pixels_so_it_scales_with_zoom() {
    let points = [v(10.0, 0.0)];
    let g = geo(&points, &[]);
    let s = SnapSettings { points: true, tolerance_px: 8.0, ..SnapSettings::off() };
    assert_eq!(s.tolerance_world(10.0), 0.8);
    assert_eq!(s.tolerance_world(16.0), 0.5);
    assert_eq!(s.tolerance_world(f32::NAN), 8.0);
    assert_eq!(SnapSettings { tolerance_px: f32::NAN, ..s }.tolerance_world(10.0), 0.0);
    assert_eq!(SnapSettings { tolerance_px: -5.0, ..s }.tolerance_world(10.0), 0.0);

    // The cursor is 0.5 world units from the point: 5 px at zoom 10, 8 px at zoom 16, 10 px at zoom 20.
    let cursor = v(10.5, 0.0);
    assert_eq!(snap(cursor, None, &g, 10.0, &s).kind, SnapKind::Point(0));
    assert_eq!(snap(cursor, None, &g, 16.0, &s).kind, SnapKind::Point(0));
    assert_eq!(snap(cursor, None, &g, 20.0, &s).kind, SnapKind::Free);
    assert_eq!(snap(cursor, None, &g, 1000.0, &s).kind, SnapKind::Free);

    // Segments follow the same rule.
    let segments = [seg(0.0, 0.0, 10.0, 0.0)];
    let s = SnapSettings { on_segments: true, tolerance_px: 8.0, ..SnapSettings::off() };
    assert_eq!(snap(v(4.0, 0.5), None, &geo(&[], &segments), 10.0, &s).kind, SnapKind::OnSegment(0));
    assert_eq!(snap(v(4.0, 0.5), None, &geo(&[], &segments), 20.0, &s).kind, SnapKind::Free);

    let mut rng = Rng(1234);
    for _ in 0..2000 {
        let zoom = 10f32.powf(rng.range(-1.0, 3.0));
        let tol_px = rng.range(1.0, 20.0);
        let cursor = v(10.0 + rng.range(-3.0, 3.0), rng.range(-3.0, 3.0));
        let px = cursor.distance(points[0]) * zoom;
        if (px - tol_px).abs() < tol_px * 1e-3 {
            continue;
        }
        let s = SnapSettings { points: true, tolerance_px: tol_px, ..SnapSettings::off() };
        let r = snap(cursor, None, &g, zoom, &s);
        if px < tol_px {
            assert_eq!((r.point, r.kind), (points[0], SnapKind::Point(0)), "{px} px away, radius {tol_px}");
        } else {
            assert_eq!((r.point, r.kind), (cursor, SnapKind::Free), "{px} px away, radius {tol_px}");
        }
    }
}

#[test]
fn snap_points_agree_with_a_brute_force_search() {
    let mut rng = Rng(77);
    for _ in 0..600 {
        let points: Vec<Vec2> = (0..25).map(|_| v(rng.range(0.0, 20.0), rng.range(0.0, 20.0))).collect();
        let segments: Vec<Segment2> = (0..8).map(|_| seg(rng.range(0.0, 20.0), rng.range(0.0, 20.0), rng.range(0.0, 20.0), rng.range(0.0, 20.0))).collect();
        let cursor = v(rng.range(0.0, 20.0), rng.range(0.0, 20.0));
        let zoom = rng.range(4.0, 40.0);
        let settings = SnapSettings { tolerance_px: 12.0, ..SnapSettings::default() };
        let tol = settings.tolerance_world(zoom);
        let r = snap(cursor, None, &geo(&points, &segments), zoom, &settings);

        let nearest_point = points.iter().map(|p| p.distance(cursor)).fold(f32::INFINITY, f32::min);
        let nearest_mid = segments.iter().map(|s| s.midpoint().distance(cursor)).fold(f32::INFINITY, f32::min);
        let nearest_seg = segments.iter().map(|s| dist_point_segment(cursor, s.a, s.b)).fold(f32::INFINITY, f32::min);
        let edge = |d: f32| (d - tol).abs() < 1e-4;
        if edge(nearest_point) || edge(nearest_mid) || edge(nearest_seg) {
            continue;
        }
        match r.kind {
            SnapKind::Point(i) => {
                assert_eq!(r.point, points[i]);
                assert!(close(points[i].distance(cursor), nearest_point, 1e-5) && nearest_point <= tol);
            }
            SnapKind::Intersection(i, j) => {
                assert!(i < j && nearest_point > tol);
                assert!(r.point.distance(cursor) <= tol + 1e-4);
                assert!(dist_point_segment(r.point, segments[i].a, segments[i].b) < 1e-3);
                assert!(dist_point_segment(r.point, segments[j].a, segments[j].b) < 1e-3);
            }
            SnapKind::Midpoint(i) => {
                assert_eq!(r.point, segments[i].midpoint());
                assert!(nearest_point > tol && close(r.point.distance(cursor), nearest_mid, 1e-5));
            }
            SnapKind::OnSegment(i) => {
                assert!(nearest_point > tol && nearest_mid > tol);
                assert!(close(r.point.distance(cursor), nearest_seg, 1e-4) && nearest_seg <= tol);
                assert!(dist_point_segment(r.point, segments[i].a, segments[i].b) < 1e-4);
            }
            SnapKind::Alignment => {
                assert!(nearest_point > tol && nearest_mid > tol && nearest_seg > tol);
                assert!(!r.guides.is_empty());
                for guide in &r.guides {
                    assert_eq!(guide.to, r.point);
                    match guide.kind {
                        GuideKind::Vertical => assert!(guide.from.x == r.point.x && (cursor.x - r.point.x).abs() <= tol + 1e-5),
                        GuideKind::Horizontal => assert!(guide.from.y == r.point.y && (cursor.y - r.point.y).abs() <= tol + 1e-5),
                        GuideKind::Ray => panic!("no ray without an angle constraint"),
                    }
                }
            }
            SnapKind::Free => {
                assert_eq!(r.point, cursor);
                assert!(nearest_point > tol && nearest_mid > tol && nearest_seg > tol);
                assert!(points.iter().all(|p| (p.x - cursor.x).abs() > tol - 1e-4 && (p.y - cursor.y).abs() > tol - 1e-4));
            }
            SnapKind::Grid | SnapKind::Angle => panic!("no grid and no angle constraint were set"),
        }
    }
}

#[test]
fn snap_ignores_broken_geometry() {
    let points = [v(f32::NAN, 0.0), v(f32::INFINITY, f32::INFINITY), v(1.0, 1.0)];
    let segments = [seg(1.0, 1.0, 1.0, 1.0), seg(f32::NAN, 0.0, 5.0, 5.0), seg(0.0, 3.0, 4.0, 3.0)];
    let g = geo(&points, &segments);
    let s = SnapSettings { tolerance_px: 10.0, ..SnapSettings::default() };
    let r = snap(v(1.1, 0.9), None, &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(1.0, 1.0), SnapKind::Point(2)));

    // The zero-length segment at (1, 1) is neither a midpoint nor an on-segment candidate.
    let no_points = SnapSettings { points: false, alignment: false, ..s };
    assert_eq!(snap(v(1.1, 0.9), None, &g, 10.0, &no_points).kind, SnapKind::Free);
    let r = snap(v(3.0, 3.2), None, &g, 10.0, &no_points);
    assert_eq!((r.point, r.kind), (v(3.0, 3.0), SnapKind::OnSegment(2)));

    // A broken zoom behaves like zoom 1, a broken anchor like no anchor.
    let r = snap(v(1.5, 1.5), Some(v(f32::NAN, 0.0)), &g, f32::NAN, &SnapSettings { angle_step_deg: Some(45.0), ..s });
    assert_eq!((r.point, r.kind), (v(1.0, 1.0), SnapKind::Point(2)));
    assert!(r.angle_deg.is_none());
}

#[test]
fn snap_angle_constraint_projects_onto_the_nearest_ray() {
    let empty = geo(&[], &[]);
    let anchor = v(2.0, 1.0);
    let s = SnapSettings { angle_step_deg: Some(45.0), ..off10() };
    let ray = |to: Vec2| vec![SnapGuide { from: anchor, to, kind: GuideKind::Ray }];

    for (cursor, expected, deg) in [
        (v(12.0, 2.0), v(12.0, 1.0), 0.0),
        (v(12.0, 10.0), v(11.5, 10.5), 45.0),
        (v(3.0, 11.0), v(2.0, 11.0), 90.0),
        (v(-7.0, 9.0), v(-6.5, 9.5), 135.0),
        (v(-8.0, 2.0), v(-8.0, 1.0), 180.0),
        (v(-7.0, -7.0), v(-6.5, -7.5), 225.0),
        (v(3.0, -9.0), v(2.0, -9.0), 270.0),
        (v(12.0, -8.0), v(11.5, -8.5), 315.0),
    ] {
        let r = snap(cursor, Some(anchor), &empty, 10.0, &s);
        assert_eq!(r.point, expected, "cursor {cursor:?}");
        assert_eq!(r.kind, SnapKind::Angle);
        assert_eq!(r.angle_deg, Some(deg));
        assert_eq!(r.guides, ray(expected));
    }

    // Without an anchor, or with the cursor on the anchor, there is no ray: the other rules apply.
    assert_eq!(snap(v(12.0, 2.0), None, &empty, 10.0, &s).kind, SnapKind::Free);
    let r = snap(anchor, Some(anchor), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (anchor, SnapKind::Free, None));
    // An unusable step is no constraint.
    for bad in [0.0, -15.0, f32::NAN] {
        let s = SnapSettings { angle_step_deg: Some(bad), ..off10() };
        assert_eq!(snap(v(12.0, 2.0), Some(anchor), &empty, 10.0, &s).kind, SnapKind::Free);
    }

    let mut rng = Rng(4242);
    for _ in 0..3000 {
        let step = [15.0f32, 30.0, 45.0, 90.0][rng.below(4) as usize];
        let anchor = v(rng.range(-10.0, 10.0), rng.range(-10.0, 10.0));
        let cursor = v(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0));
        if cursor.distance(anchor) < 1.0 {
            continue;
        }
        let s = SnapSettings { angle_step_deg: Some(step), ..off10() };
        let r = snap(cursor, Some(anchor), &empty, 10.0, &s);
        assert_eq!(r.kind, SnapKind::Angle);
        let u = r.point.sub(anchor);
        let w = cursor.sub(anchor);
        // On a multiple of the step ...
        let deg = angle_deg(anchor, r.point);
        let multiple = deg / step;
        assert!((multiple - multiple.round()).abs() * step < 0.01, "{deg} is not a multiple of {step}");
        assert!(close(r.angle_deg.unwrap(), (multiple.round() * step) % 360.0, 1e-3));
        // ... the nearest one ...
        let turned = (u.dot(w) / (u.len() * w.len())).clamp(-1.0, 1.0).acos().to_degrees();
        assert!(turned <= step / 2.0 + 0.01, "turned {turned} degrees with a step of {step}");
        // ... and the orthogonal projection of the cursor onto it.
        assert!(cursor.sub(r.point).dot(u).abs() <= 1e-3 * (1.0 + u.len() * w.len()));
        assert!(close(u.len(), w.len() * turned.to_radians().cos(), 1e-3));
        // It is the same as the helper.
        assert!(vclose(r.point, anchor.add(snap_angle(w, step)), 1e-4));
    }
}

#[test]
fn snap_angle_constraint_composes_with_the_other_snaps() {
    let anchor = Vec2::ZERO;
    let ortho = SnapSettings { angle_step_deg: Some(90.0), ..off10() };
    let ray_to = |to: Vec2| SnapGuide { from: anchor, to, kind: GuideKind::Ray };

    // Point: the candidate is 0.3 off the ray, the result is its foot on the ray.
    let points = [v(5.0, 0.3)];
    let s = SnapSettings { points: true, ..ortho };
    let r = snap(v(5.2, 0.6), Some(anchor), &geo(&points, &[]), 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(5.0, 0.0), SnapKind::Point(0), Some(0.0)));
    assert_eq!(r.guides, vec![ray_to(v(5.0, 0.0))]);
    // A point on the ray is returned exactly.
    let on_ray = [v(5.0, 0.0)];
    let r = snap(v(5.2, 0.6), Some(anchor), &geo(&on_ray, &[]), 10.0, &s);
    assert_eq!((r.point, r.kind), (on_ray[0], SnapKind::Point(0)));
    // A point behind the anchor is not a candidate.
    let behind = [v(-0.2, 0.0)];
    let r = snap(v(0.3, 0.05), Some(anchor), &geo(&behind, &[]), 10.0, &s);
    assert_eq!(r.kind, SnapKind::Angle);
    assert!(vclose(r.point, v(0.3, 0.0), 1e-6));

    // Intersection: two segments cross at (5, 0.2), just above the ray.
    let cross = [seg(4.0, -0.8, 6.0, 1.2), seg(4.0, 1.2, 6.0, -0.8)];
    let s = SnapSettings { intersections: true, ..ortho };
    let r = snap(v(5.1, 0.3), Some(anchor), &geo(&[], &cross), 10.0, &s);
    assert_eq!(r.kind, SnapKind::Intersection(0, 1));
    assert!(vclose(r.point, v(5.0, 0.0), 1e-5) && r.point.y == 0.0);

    // Midpoint: (5, 0) is the midpoint of this segment and lies on the ray.
    let slanted = [seg(4.0, 1.0, 6.0, -1.0)];
    let s = SnapSettings { midpoints: true, ..ortho };
    let r = snap(v(5.2, 0.1), Some(anchor), &geo(&[], &slanted), 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Midpoint(0)));

    // On segment: where the ray crosses the segment, not the point of the segment nearest to the cursor.
    let wall = [seg(4.0, -3.0, 6.0, 3.0)];
    let s = SnapSettings { on_segments: true, ..ortho };
    let r = snap(v(5.3, 0.4), Some(anchor), &geo(&[], &wall), 10.0, &s);
    assert_eq!(r.kind, SnapKind::OnSegment(0));
    assert!(vclose(r.point, v(5.0, 0.0), 1e-6) && r.point.y == 0.0);
    // Too far along the ray from the crossing: only the angle applies.
    let r = snap(v(7.0, 0.4), Some(anchor), &geo(&[], &wall), 10.0, &s);
    assert_eq!((r.point, r.kind), (v(7.0, 0.0), SnapKind::Angle));
    // A segment parallel to the ray never crosses it.
    let parallel = [seg(0.0, 0.5, 10.0, 0.5)];
    assert_eq!(snap(v(5.3, 0.4), Some(anchor), &geo(&[], &parallel), 10.0, &s).kind, SnapKind::Angle);

    // Alignment: the ray stops under a point that is far away from it.
    let above = [v(5.0, 8.0)];
    let s = SnapSettings { alignment: true, ..ortho };
    let r = snap(v(5.3, 0.2), Some(anchor), &geo(&above, &[]), 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Alignment));
    assert_eq!(r.guides, vec![ray_to(v(5.0, 0.0)), SnapGuide { from: v(5.0, 8.0), to: v(5.0, 0.0), kind: GuideKind::Vertical }]);
    // On a vertical ray the horizontal line through the point is the one that crosses.
    let beside = [v(8.0, 5.0)];
    let r = snap(v(0.2, 5.3), Some(anchor), &geo(&beside, &[]), 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(0.0, 5.0), SnapKind::Alignment, Some(90.0)));
    assert_eq!(r.guides[1], SnapGuide { from: v(8.0, 5.0), to: v(0.0, 5.0), kind: GuideKind::Horizontal });

    // Priority is the same on the ray: point before midpoint before on-segment before grid.
    let everything = SnapSettings { grid: Some(1.0), angle_step_deg: Some(90.0), tolerance_px: 10.0, ..SnapSettings::default() };
    let r = snap(v(5.2, 0.6), Some(anchor), &geo(&points, &wall), 10.0, &everything);
    assert_eq!(r.kind, SnapKind::Point(0));
    // The wall's midpoint is (5, 0): on the ray and 0.2 from the projected cursor, so it beats the crossing.
    let r = snap(v(5.2, 0.6), Some(anchor), &geo(&[], &wall), 10.0, &everything);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Midpoint(0)));
    let no_midpoints = SnapSettings { midpoints: false, ..everything };
    let r = snap(v(5.2, 0.6), Some(anchor), &geo(&[], &wall), 10.0, &no_midpoints);
    assert_eq!(r.kind, SnapKind::OnSegment(0));
    assert!(vclose(r.point, v(5.0, 0.0), 1e-6) && r.point.y == 0.0);
    let r = snap(v(7.2, 0.6), Some(anchor), &geo(&[], &wall), 10.0, &everything);
    assert_eq!((r.point, r.kind), (v(7.0, 0.0), SnapKind::Grid));
}

#[test]
fn snap_priority_is_the_same_on_a_constrained_ray() {
    // The ray runs along +x from the origin; the cursor projects onto it at (5.3, 0) and has a
    // candidate of every kind within one world unit of that projection.
    let anchor = Vec2::ZERO;
    let points = [v(5.2, 0.1)];
    let segments = [seg(0.0, 0.0, 10.0, 0.0), seg(5.0, -5.0, 5.0, 5.0)];
    let g = geo(&points, &segments);
    let cursor = v(5.3, 0.2);
    let mut s = SnapSettings { grid: Some(1.0), angle_step_deg: Some(90.0), tolerance_px: 10.0, ..SnapSettings::default() };
    let ray_to = |to: Vec2| SnapGuide { from: anchor, to, kind: GuideKind::Ray };

    // Point: its foot on the ray.
    let r = snap(cursor, Some(anchor), &g, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(5.2, 0.0), SnapKind::Point(0), Some(0.0)));
    assert_eq!(r.guides, vec![ray_to(v(5.2, 0.0))]);

    s.points = false;
    let r = snap(cursor, Some(anchor), &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Intersection(0, 1)));

    s.intersections = false;
    let r = snap(cursor, Some(anchor), &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Midpoint(0)));

    // The segment that lies along the ray never crosses it; the vertical one does.
    s.midpoints = false;
    let r = snap(cursor, Some(anchor), &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::OnSegment(1)));

    // Alignment: the ray meets the vertical line through the point.
    s.on_segments = false;
    let r = snap(cursor, Some(anchor), &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.2, 0.0), SnapKind::Alignment));
    assert_eq!(r.guides, vec![ray_to(v(5.2, 0.0)), SnapGuide { from: v(5.2, 0.1), to: v(5.2, 0.0), kind: GuideKind::Vertical }]);

    s.alignment = false;
    let r = snap(cursor, Some(anchor), &g, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(5.0, 0.0), SnapKind::Grid));

    s.grid = None;
    let r = snap(cursor, Some(anchor), &g, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(5.3, 0.0), SnapKind::Angle, Some(0.0)));
    assert_eq!(r.guides, vec![ray_to(v(5.3, 0.0))]);

    // Whatever wins, the result stays on the ray.
    let mut rng = Rng(5150);
    for _ in 0..2000 {
        let step = [15.0f32, 45.0, 90.0][rng.below(3) as usize];
        let anchor = v(rng.range(0.0, 20.0), rng.range(0.0, 20.0));
        let cursor = v(rng.range(0.0, 20.0), rng.range(0.0, 20.0));
        if cursor.distance(anchor) < 1.0 {
            continue;
        }
        let points: Vec<Vec2> = (0..12).map(|_| v(rng.range(0.0, 20.0), rng.range(0.0, 20.0))).collect();
        let segments: Vec<Segment2> = (0..8).map(|_| seg(rng.range(0.0, 20.0), rng.range(0.0, 20.0), rng.range(0.0, 20.0), rng.range(0.0, 20.0))).collect();
        let settings = SnapSettings {
            grid: if rng.flag() { Some(0.5) } else { None },
            angle_step_deg: Some(step),
            tolerance_px: 12.0,
            ..SnapSettings::default()
        };
        let zoom = rng.range(4.0, 40.0);
        let tol = settings.tolerance_world(zoom);
        let r = snap(cursor, Some(anchor), &geo(&points, &segments), zoom, &settings);

        let projected = anchor.add(snap_angle(cursor.sub(anchor), step));
        let u = r.point.sub(anchor);
        if u.len() > 0.05 {
            let multiple = angle_deg(anchor, r.point) / step;
            assert!((multiple - multiple.round()).abs() * step < 0.1, "{:?} left the ray from {anchor:?} ({:?})", r.point, r.kind);
            assert!(close(r.angle_deg.unwrap(), angle_deg(anchor, projected), 0.01) || close((r.angle_deg.unwrap() - angle_deg(anchor, projected)).abs(), 360.0, 0.01));
        }
        assert_eq!(r.guides[0], SnapGuide { from: anchor, to: r.point, kind: GuideKind::Ray });
        match r.kind {
            // Object snaps stay within the radius of the projected cursor.
            SnapKind::Point(i) => {
                assert!(points[i].distance(projected) <= tol + 1e-4);
                assert!(r.point.distance(points[i]) <= tol + 1e-4);
            }
            SnapKind::Midpoint(i) => assert!(segments[i].midpoint().distance(projected) <= tol + 1e-4),
            SnapKind::Intersection(i, j) => {
                assert!(i < j);
                let x = segment_intersection(segments[i], segments[j]).expect("the two segments cross");
                assert!(x.distance(projected) <= tol + 1e-4);
            }
            SnapKind::OnSegment(i) => {
                assert!(r.point.distance(projected) <= tol + 1e-4);
                assert!(dist_point_segment(r.point, segments[i].a, segments[i].b) < 1e-3);
            }
            SnapKind::Alignment => {
                assert!(r.point.distance(projected) <= tol + 1e-4);
                let guide = r.guides[1];
                assert_eq!(guide.to, r.point);
                match guide.kind {
                    GuideKind::Vertical => assert!(close(guide.from.x, r.point.x, 1e-4)),
                    GuideKind::Horizontal => assert!(close(guide.from.y, r.point.y, 1e-4)),
                    GuideKind::Ray => panic!("the second guide is the alignment line"),
                }
            }
            SnapKind::Grid => assert!(settings.grid.is_some()),
            SnapKind::Angle => {
                assert!(settings.grid.is_none());
                assert!(vclose(r.point, projected, 1e-4));
            }
            SnapKind::Free => panic!("a constrained cursor is never free"),
        }
    }
}

#[test]
fn snap_angle_constraint_snaps_along_the_ray_to_the_grid() {
    let empty = geo(&[], &[]);
    let s = SnapSettings { grid: Some(1.0), angle_step_deg: Some(45.0), ..off10() };

    // From a grid node, axis and diagonal rays land on grid nodes.
    let r = snap(v(4.4, 0.3), Some(Vec2::ZERO), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(4.0, 0.0), SnapKind::Grid, Some(0.0)));
    let r = snap(v(3.2, 2.9), Some(Vec2::ZERO), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(3.0, 3.0), SnapKind::Grid, Some(45.0)));
    // The cursor projects onto the 135 degree ray from (1, 0) at (-2.55, 3.55): the node (-3, 4) is
    // 0.64 further along the ray, the node (-2, 3) is 0.78 back, so the nearer one wins.
    let r = snap(v(-2.8, 3.3), Some(v(1.0, 0.0)), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(-3.0, 4.0), SnapKind::Grid, Some(135.0)));
    // One unit back the projection is (-2.05, 3.05), next to the node (-2, 3).
    let r = snap(v(-1.8, 3.3), Some(v(1.0, 0.0)), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(-2.0, 3.0), SnapKind::Grid, Some(135.0)));
    let r = snap(v(0.2, -6.6), Some(Vec2::ZERO), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind, r.angle_deg), (v(0.0, -7.0), SnapKind::Grid, Some(270.0)));
    assert_eq!(r.guides, vec![SnapGuide { from: Vec2::ZERO, to: v(0.0, -7.0), kind: GuideKind::Ray }]);

    // From an off-grid anchor the point stays on the ray and one coordinate is on the grid.
    let r = snap(v(4.4, 0.9), Some(v(0.3, 0.7)), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(4.0, 0.7), SnapKind::Grid));
    // The grid line behind the anchor is skipped for the next one ahead.
    let r = snap(v(0.4, 0.01), Some(v(0.3, 0.0)), &empty, 10.0, &s);
    assert_eq!((r.point, r.kind), (v(1.0, 0.0), SnapKind::Grid));

    let mut rng = Rng(909);
    for _ in 0..2000 {
        let grid = [0.25f32, 0.5, 1.0][rng.below(3) as usize];
        let step = [15.0f32, 45.0, 90.0][rng.below(3) as usize];
        let anchor = v(rng.range(-5.0, 5.0), rng.range(-5.0, 5.0));
        let cursor = v(rng.range(-20.0, 20.0), rng.range(-20.0, 20.0));
        if cursor.distance(anchor) < 0.5 {
            continue;
        }
        let s = SnapSettings { grid: Some(grid), angle_step_deg: Some(step), ..off10() };
        let r = snap(cursor, Some(anchor), &empty, 10.0, &s);
        assert_eq!(r.kind, SnapKind::Grid);
        // Still on the constrained ray ...
        let u = r.point.sub(anchor);
        if u.len() > 0.05 {
            let multiple = angle_deg(anchor, r.point) / step;
            assert!((multiple - multiple.round()).abs() * step < 0.05, "left the ray: {:?} from {anchor:?}", r.point);
        }
        // ... with at least one coordinate on a grid line ...
        let off = |c: f32| (c / grid - (c / grid).round()).abs();
        assert!(off(r.point.x) < 1e-4 || off(r.point.y) < 1e-4, "{:?} is on no grid line of {grid}", r.point);
        // ... and no further from the projected cursor than one grid cell along the ray allows.
        let projected = anchor.add(snap_angle(cursor.sub(anchor), step));
        assert!(r.point.distance(projected) <= grid * 1.5 + 1e-3);
    }
}

#[test]
fn segment_helpers_for_snapping() {
    let segments = [seg(0.0, 0.0, 1.0, 2.0), seg(3.0, 4.0, 5.0, 6.0)];
    assert_eq!(segment_endpoints(&segments), vec![v(0.0, 0.0), v(1.0, 2.0), v(3.0, 4.0), v(5.0, 6.0)]);
    assert!(segment_endpoints(&[]).is_empty());

    assert_eq!(segment_intersection(seg(0.0, 0.0, 10.0, 10.0), seg(0.0, 10.0, 10.0, 0.0)), Some(v(5.0, 5.0)));
    assert_eq!(segment_intersection(seg(0.0, 0.0, 10.0, 0.0), seg(4.0, -1.0, 4.0, 3.0)), Some(v(4.0, 0.0)));
    // Touching at an end counts; missing does not; parallel and degenerate segments never cross.
    assert_eq!(segment_intersection(seg(0.0, 0.0, 10.0, 0.0), seg(10.0, 0.0, 10.0, 5.0)), Some(v(10.0, 0.0)));
    assert_eq!(segment_intersection(seg(0.0, 0.0, 10.0, 0.0), seg(4.0, 1.0, 4.0, 3.0)), None);
    assert_eq!(segment_intersection(seg(0.0, 0.0, 10.0, 0.0), seg(0.0, 1.0, 10.0, 1.0)), None);
    assert_eq!(segment_intersection(seg(0.0, 0.0, 10.0, 0.0), seg(2.0, 0.0, 8.0, 0.0)), None);
    assert_eq!(segment_intersection(seg(0.0, 0.0, 0.0, 0.0), seg(-1.0, 0.0, 1.0, 0.0)), None);
    assert_eq!(segment_intersection(seg(f32::NAN, 0.0, 1.0, 1.0), seg(-1.0, 0.0, 1.0, 0.0)), None);

    // Tiny segments still cross (the classic absolute epsilon gives up on these).
    let (a, b) = (seg(0.0, 0.0, 1e-4, 1e-4), seg(0.0, 1e-4, 1e-4, 0.0));
    assert_eq!(a.intersect(b), None);
    let x = segment_intersection(a, b).expect("tiny segments cross");
    assert!(vclose(x, v(5e-5, 5e-5), 1e-9));
}

// ---------------------------------------------------------------------------
// Hit-testing
// ---------------------------------------------------------------------------

#[test]
fn closest_point_and_distance_to_a_segment() {
    let (a, b) = (v(0.0, 0.0), v(10.0, 0.0));
    assert_eq!(closest_point_on_segment(v(3.0, 4.0), a, b), (v(3.0, 0.0), 0.3));
    assert_eq!(closest_point_on_segment(v(-2.0, 1.0), a, b), (a, 0.0));
    assert_eq!(closest_point_on_segment(v(12.0, 1.0), a, b), (b, 1.0));
    assert_eq!(closest_point_on_segment(v(3.0, 4.0), a, a), (a, 0.0));
    assert_eq!(closest_point_on_segment(v(3.0, 4.0), a, v(f32::NAN, 0.0)).1, 0.0);

    assert_eq!(dist_point_segment(v(3.0, 4.0), a, b), 4.0);
    assert_eq!(dist_point_segment(v(13.0, 4.0), a, b), 5.0);
    assert_eq!(dist_point_segment(v(-3.0, -4.0), a, b), 5.0);
    assert_eq!(dist_point_segment(v(3.0, 4.0), a, a), 5.0);

    assert!(hit_segment(v(3.0, 2.0), a, b, 2.0));
    assert!(!hit_segment(v(3.0, 2.0), a, b, 1.99));
    assert!(!hit_segment(v(3.0, 2.0), a, b, f32::NAN));
    assert!(!hit_segment(v(f32::NAN, 2.0), a, b, 5.0));

    // The closest point is on the segment and no sampled point of the segment is nearer.
    let mut rng = Rng(3);
    for _ in 0..1000 {
        let a = v(rng.range(-10.0, 10.0), rng.range(-10.0, 10.0));
        let b = v(rng.range(-10.0, 10.0), rng.range(-10.0, 10.0));
        let p = v(rng.range(-15.0, 15.0), rng.range(-15.0, 15.0));
        let (q, t) = closest_point_on_segment(p, a, b);
        assert!((0.0..=1.0).contains(&t));
        assert!(vclose(q, a.add(b.sub(a).scale(t)), 1e-4));
        let d = dist_point_segment(p, a, b);
        assert!(close(d, q.distance(p), 1e-6));
        for i in 0..=50 {
            let sample = a.add(b.sub(a).scale(i as f32 / 50.0));
            assert!(d <= sample.distance(p) + 1e-4);
        }
    }
}

#[test]
fn hit_polyline_reports_the_nearest_segment() {
    let pts = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0)];
    assert_eq!(hit_polyline(v(4.0, 0.5), &pts, false, 1.0), Some(0));
    assert_eq!(hit_polyline(v(10.5, 5.0), &pts, false, 1.0), Some(1));
    assert_eq!(hit_polyline(v(5.0, 5.0), &pts, false, 1.0), None);
    // Closed: the segment from the last point back to the first exists too.
    assert_eq!(hit_polyline(v(5.0, 5.0), &pts, true, 1.0), Some(2));
    // Nearest wins; a tie at a shared vertex goes to the lower index.
    assert_eq!(hit_polyline(v(9.8, 0.9), &pts, false, 1.0), Some(1));
    assert_eq!(hit_polyline(v(10.0, 0.0), &pts, false, 1.0), Some(0));
    assert_eq!(hit_polyline(v(4.0, 1.5), &pts, false, 1.0), None);

    assert_eq!(hit_polyline(v(0.0, 0.0), &[], false, 1.0), None);
    assert_eq!(hit_polyline(v(0.5, 0.5), &pts[..1], false, 1.0), Some(0));
    assert_eq!(hit_polyline(v(2.0, 2.0), &pts[..1], true, 1.0), None);
    // Two points have one segment, closed or not.
    assert_eq!(hit_polyline(v(5.0, 0.2), &pts[..2], true, 1.0), Some(0));
    assert_eq!(hit_polyline(v(5.0, 0.2), &pts, false, f32::NAN), None);
}

#[test]
fn point_in_polygon_uses_the_even_odd_rule() {
    let square = [v(0.0, 0.0), v(4.0, 0.0), v(4.0, 3.0), v(0.0, 3.0)];
    assert!(point_in_polygon(v(2.0, 1.5), &square));
    assert!(!point_in_polygon(v(5.0, 1.5), &square));
    assert!(!point_in_polygon(v(2.0, -0.1), &square));
    assert!(!point_in_polygon(v(2.0, 3.1), &square));
    // Winding does not matter.
    let reversed: Vec<Vec2> = square.iter().rev().copied().collect();
    assert!(point_in_polygon(v(2.0, 1.5), &reversed));

    // An L shape: the notch is outside.
    let l = [v(0.0, 0.0), v(6.0, 0.0), v(6.0, 2.0), v(2.0, 2.0), v(2.0, 6.0), v(0.0, 6.0)];
    assert!(point_in_polygon(v(1.0, 5.0), &l));
    assert!(point_in_polygon(v(5.0, 1.0), &l));
    assert!(!point_in_polygon(v(4.0, 4.0), &l));

    assert!(!point_in_polygon(v(0.5, 0.1), &square[..2]));
    assert!(!point_in_polygon(v(0.5, 0.1), &[]));
    assert!(!point_in_polygon(v(f32::NAN, 1.0), &square));

    // Same answer as the existing polygon type away from the edges.
    let mut rng = Rng(11);
    for _ in 0..300 {
        let n = 3 + rng.below(6) as usize;
        let poly: Vec<Vec2> = (0..n).map(|_| v(rng.range(-10.0, 10.0), rng.range(-10.0, 10.0))).collect();
        let reference = Polygon2::new(poly.clone());
        for _ in 0..40 {
            let p = v(rng.range(-12.0, 12.0), rng.range(-12.0, 12.0));
            if hit_polyline(p, &poly, true, 1e-3).is_some() {
                continue;
            }
            assert_eq!(point_in_polygon(p, &poly), reference.contains_point(p), "{p:?} in {poly:?}");
        }
    }
}

#[test]
fn rect_tests_and_marquee() {
    let a = rect(0.0, 0.0, 10.0, 10.0);
    assert!(rect_intersects_rect(a, rect(5.0, 5.0, 15.0, 15.0)));
    assert!(rect_intersects_rect(a, rect(2.0, 2.0, 3.0, 3.0)));
    assert!(rect_intersects_rect(a, rect(10.0, 0.0, 20.0, 10.0)), "touching edges count");
    assert!(rect_intersects_rect(a, rect(10.0, 10.0, 20.0, 20.0)), "touching corners count");
    assert!(!rect_intersects_rect(a, rect(10.1, 0.0, 20.0, 10.0)));
    assert!(!rect_intersects_rect(a, rect(0.0, -5.0, 10.0, -0.1)));
    // Denormalised input is normalised first.
    assert!(rect_intersects_rect(rect(10.0, 10.0, 0.0, 0.0), rect(15.0, 15.0, 5.0, 5.0)));

    assert!(rect_contains_rect(a, rect(2.0, 2.0, 3.0, 3.0)));
    assert!(rect_contains_rect(a, a));
    assert!(rect_contains_rect(a, rect(0.0, 0.0, 10.0, 5.0)));
    assert!(!rect_contains_rect(a, rect(5.0, 5.0, 15.0, 15.0)));
    assert!(!rect_contains_rect(rect(2.0, 2.0, 3.0, 3.0), a));
    assert!(rect_contains_rect(rect(10.0, 10.0, 0.0, 0.0), rect(3.0, 3.0, 2.0, 2.0)));
    // A rect with a non-finite corner neither overlaps nor contains anything, nor is it contained.
    for broken in [rect(f32::NAN, 0.0, 10.0, 10.0), rect(0.0, 0.0, f32::INFINITY, 10.0), rect(0.0, f32::NEG_INFINITY, 10.0, 10.0)] {
        assert!(!rect_intersects_rect(a, broken) && !rect_intersects_rect(broken, a));
        assert!(!rect_contains_rect(a, broken) && !rect_contains_rect(broken, a));
    }

    assert_eq!(marquee(v(5.0, 1.0), v(2.0, 7.0)), rect(2.0, 1.0, 5.0, 7.0));
    assert_eq!(marquee(v(2.0, 7.0), v(5.0, 1.0)), rect(2.0, 1.0, 5.0, 7.0));
    assert_eq!(marquee(v(3.0, 3.0), v(3.0, 3.0)), rect(3.0, 3.0, 3.0, 3.0));
    assert_eq!(marquee_mode(v(10.0, 10.0), v(50.0, 5.0)), MarqueeMode::Window);
    assert_eq!(marquee_mode(v(50.0, 10.0), v(10.0, 30.0)), MarqueeMode::Crossing);

    assert_eq!(bounding_rect(&[v(3.0, 1.0), v(-2.0, 4.0), v(0.0, -5.0)]), Some(rect(-2.0, -5.0, 3.0, 4.0)));
    assert_eq!(bounding_rect(&[v(3.0, 1.0)]), Some(rect(3.0, 1.0, 3.0, 1.0)));
    assert_eq!(bounding_rect(&[]), None);
    assert_eq!(bounding_rect(&[v(3.0, 1.0), v(f32::NAN, 0.0)]), None);
}

#[test]
fn segment_and_polyline_against_a_rect() {
    let r = rect(0.0, 0.0, 10.0, 10.0);
    assert!(segment_intersects_rect(v(2.0, 2.0), v(8.0, 8.0), r), "inside");
    assert!(segment_intersects_rect(v(-5.0, 5.0), v(15.0, 5.0), r), "straight through");
    assert!(segment_intersects_rect(v(5.0, 5.0), v(50.0, 50.0), r), "one end inside");
    assert!(segment_intersects_rect(v(-2.0, 8.0), v(2.0, 12.0), r), "touches the corner (0, 10)");
    assert!(segment_intersects_rect(v(-5.0, 10.0), v(15.0, 10.0), r), "runs along an edge");
    assert!(segment_intersects_rect(v(-3.0, 4.0), v(4.0, -3.0), r), "cuts a corner off");
    assert!(!segment_intersects_rect(v(-2.0, 9.0), v(1.0, 12.0), r), "passes the corner outside");
    assert!(!segment_intersects_rect(v(-5.0, 11.0), v(15.0, 11.0), r), "parallel, outside");
    assert!(!segment_intersects_rect(v(-5.0, 5.0), v(-1.0, 5.0), r), "stops short");
    assert!(!segment_intersects_rect(v(-3.0, 2.0), v(2.0, -3.0), r), "diagonal past the corner");
    assert!(segment_intersects_rect(v(4.0, 4.0), v(4.0, 4.0), r), "a point inside");
    assert!(!segment_intersects_rect(v(14.0, 4.0), v(14.0, 4.0), r), "a point outside");
    assert!(!segment_intersects_rect(v(f32::NAN, 4.0), v(4.0, 4.0), r));
    assert!(segment_intersects_rect(v(2.0, 2.0), v(8.0, 8.0), rect(10.0, 10.0, 0.0, 0.0)), "denormalised rect");

    // Compare with dense sampling of the segment.
    let mut rng = Rng(21);
    for _ in 0..2000 {
        let a = v(rng.range(-20.0, 30.0), rng.range(-20.0, 30.0));
        let b = v(rng.range(-20.0, 30.0), rng.range(-20.0, 30.0));
        let hit = segment_intersects_rect(a, b, r);
        let mut nearest = f32::INFINITY;
        for i in 0..=400 {
            let p = a.add(b.sub(a).scale(i as f32 / 400.0));
            // Distance from the sample to the rect (0 inside).
            let dx = (r.min.x - p.x).max(p.x - r.max.x).max(0.0);
            let dy = (r.min.y - p.y).max(p.y - r.max.y).max(0.0);
            nearest = nearest.min((dx * dx + dy * dy).sqrt());
        }
        let sample_gap = a.distance(b) / 400.0;
        if nearest == 0.0 {
            assert!(hit, "a sample of {a:?}-{b:?} is inside the rect");
        }
        if hit {
            assert!(nearest <= sample_gap, "{a:?}-{b:?} reported as hit but stays {nearest} away");
        }
    }

    // Polylines: outline only.
    let around = [v(-5.0, -5.0), v(15.0, -5.0), v(15.0, 15.0), v(-5.0, 15.0)];
    assert!(!polyline_intersects_rect(&around, true, r), "an outline around the rect does not touch it");
    let zigzag = [v(-5.0, 5.0), v(-1.0, 5.0), v(3.0, 2.0)];
    assert!(polyline_intersects_rect(&zigzag, false, r));
    assert!(!polyline_intersects_rect(&zigzag[..2], false, r));
    // Only the closing segment crosses.
    let open_u = [v(-5.0, 5.0), v(-5.0, 20.0), v(15.0, 20.0), v(15.0, 5.0)];
    assert!(!polyline_intersects_rect(&open_u, false, r));
    assert!(polyline_intersects_rect(&open_u, true, r));
    assert!(polyline_intersects_rect(&[v(5.0, 5.0)], false, r));
    assert!(!polyline_intersects_rect(&[v(50.0, 5.0)], false, r));
    assert!(!polyline_intersects_rect(&[], true, r));
}

// ---------------------------------------------------------------------------
// Handles
// ---------------------------------------------------------------------------

#[test]
fn handle_positions_hits_and_cursors() {
    let r = rect(0.0, 0.0, 4.0, 2.0);
    let expected = [
        (Handle::TopLeft, v(0.0, 0.0)),
        (Handle::Top, v(2.0, 0.0)),
        (Handle::TopRight, v(4.0, 0.0)),
        (Handle::Right, v(4.0, 1.0)),
        (Handle::BottomRight, v(4.0, 2.0)),
        (Handle::Bottom, v(2.0, 2.0)),
        (Handle::BottomLeft, v(0.0, 2.0)),
        (Handle::Left, v(0.0, 1.0)),
    ];
    assert_eq!(handle_positions(r), expected);
    assert_eq!(handle_positions(rect(4.0, 2.0, 0.0, 0.0)), expected, "denormalised rect");
    assert_eq!(Handle::ALL.len(), 8);

    for (h, p) in expected {
        assert_eq!(h.position(r), p);
        assert_eq!(hit_handle(r, p, 0.25), Some(h));
        // The hit area is a square of half-side `tol`: its corner is inside, a little further is not.
        assert_eq!(hit_handle(r, p.add(v(0.2, -0.2)), 0.25), Some(h));
        assert_eq!(hit_handle(r, p.add(v(0.3, 0.0)), 0.25), None);
        assert_eq!(hit_handle(r, p, 0.0), Some(h));
        assert_eq!(h.is_corner(), matches!(h, Handle::TopLeft | Handle::TopRight | Handle::BottomRight | Handle::BottomLeft));
    }
    assert_eq!(hit_handle(r, v(2.0, 1.0), 0.25), None);
    assert_eq!(hit_handle(r, v(f32::NAN, 1.0), 0.25), None);
    assert_eq!(hit_handle(r, v(0.0, 0.0), f32::NAN), None);
    assert_eq!(hit_handle(r, v(0.0, 0.0), -1.0), None);

    // Overlapping hit areas: the nearest handle wins.
    assert_eq!(hit_handle(r, v(3.9, 1.2), 1.5), Some(Handle::Right));
    assert_eq!(hit_handle(r, v(3.9, 1.8), 1.5), Some(Handle::BottomRight));
    // A rect smaller than the handles: all eight coincide, the bottom-right corner is offered.
    assert_eq!(hit_handle(rect(5.0, 5.0, 5.0, 5.0), v(5.0, 5.0), 3.0), Some(Handle::BottomRight));
    // A flat rect: left and right ends are corners first.
    assert_eq!(hit_handle(rect(0.0, 5.0, 10.0, 5.0), v(0.1, 5.0), 1.0), Some(Handle::TopLeft));

    assert_eq!(handle_cursor(Handle::Left), CursorHint::ResizeEw);
    assert_eq!(handle_cursor(Handle::Right), CursorHint::ResizeEw);
    assert_eq!(handle_cursor(Handle::Top), CursorHint::ResizeNs);
    assert_eq!(handle_cursor(Handle::Bottom), CursorHint::ResizeNs);
    assert_eq!(handle_cursor(Handle::TopLeft), CursorHint::ResizeNwse);
    assert_eq!(handle_cursor(Handle::BottomRight), CursorHint::ResizeNwse);
    assert_eq!(handle_cursor(Handle::TopRight), CursorHint::ResizeNesw);
    assert_eq!(handle_cursor(Handle::BottomLeft), CursorHint::ResizeNesw);
}

#[test]
fn handle_mirrors_and_y_up_mapping() {
    assert_eq!(Handle::TopLeft.opposite(), Handle::BottomRight);
    assert_eq!(Handle::Top.opposite(), Handle::Bottom);
    assert_eq!(Handle::Right.opposite(), Handle::Left);
    assert_eq!(Handle::TopRight.opposite(), Handle::BottomLeft);
    assert_eq!(Handle::TopLeft.flip_x(), Handle::TopRight);
    assert_eq!(Handle::TopLeft.flip_y(), Handle::BottomLeft);
    assert_eq!(Handle::Top.flip_x(), Handle::Top);
    assert_eq!(Handle::Top.flip_y(), Handle::Bottom);
    assert_eq!(Handle::Left.flip_y(), Handle::Left);
    assert_eq!(Handle::Left.flip_x(), Handle::Right);

    let r = rect(1.0, 2.0, 5.0, 9.0);
    let centre = v(3.0, 5.5);
    for h in Handle::ALL {
        assert_eq!(h.opposite().opposite(), h);
        assert_eq!(h.flip_x().flip_x(), h);
        assert_eq!(h.flip_y().flip_y(), h);
        assert_eq!(h.flip_x().flip_y(), h.opposite());
        // The opposite handle is the point reflection through the centre.
        let p = h.position(r);
        assert_eq!(h.opposite().position(r), v(2.0 * centre.x - p.x, 2.0 * centre.y - p.y));
        let (sx, sy) = h.sides();
        assert_eq!(h.flip_x().sides(), (-sx, sy));
        assert_eq!(h.flip_y().sides(), (sx, -sy));
    }

    // In a Y-up world the world handle on `min.y` is drawn at the bottom of the screen.
    let up = Camera2D::new(10.0, true);
    let down = Camera2D::new(10.0, false);
    let view_rect = up.world_rect_to_view(r);
    for h in Handle::ALL {
        assert_eq!(down.map_handle(h), h);
        assert_eq!(up.map_handle(up.map_handle(h)), h);
        // The world handle and its on-screen name are the same physical point.
        let on_screen = up.world_to_view(h.position(r));
        assert!(vclose(on_screen, up.map_handle(h).position(view_rect), 1e-3));
    }
    assert_eq!(handle_cursor(up.map_handle(Handle::TopLeft)), CursorHint::ResizeNesw);
    assert_eq!(handle_cursor(down.map_handle(Handle::TopLeft)), CursorHint::ResizeNwse);
}

#[test]
fn resize_rect_moves_each_of_the_8_handles() {
    let r = rect(10.0, 10.0, 30.0, 20.0);
    let free = ResizeOpts::default();
    let cases = [
        (Handle::TopLeft, v(13.0, 12.0), rect(13.0, 12.0, 30.0, 20.0)),
        (Handle::Top, v(999.0, 12.0), rect(10.0, 12.0, 30.0, 20.0)),
        (Handle::TopRight, v(33.0, 12.0), rect(10.0, 12.0, 33.0, 20.0)),
        (Handle::Right, v(33.0, -999.0), rect(10.0, 10.0, 33.0, 20.0)),
        (Handle::BottomRight, v(33.0, 22.0), rect(10.0, 10.0, 33.0, 22.0)),
        (Handle::Bottom, v(-999.0, 22.0), rect(10.0, 10.0, 30.0, 22.0)),
        (Handle::BottomLeft, v(13.0, 22.0), rect(13.0, 10.0, 30.0, 22.0)),
        (Handle::Left, v(13.0, 999.0), rect(13.0, 10.0, 30.0, 20.0)),
    ];
    for (h, to, expected) in cases {
        let out = resize_rect_detailed(r, h, to, free);
        assert_eq!(out, ResizeOutcome { rect: expected, flipped_x: false, flipped_y: false }, "{h:?}");
        assert_eq!(resize_rect(r, h, to, free), expected);
        // Dropping a handle where it already is changes nothing.
        assert_eq!(resize_rect(r, h, h.position(r), free), r, "{h:?} dropped in place");
        // A denormalised input rect is the same rect.
        assert_eq!(resize_rect(rect(30.0, 20.0, 10.0, 10.0), h, to, free), expected);
    }
    // Unusable targets leave the (normalised) rect alone.
    assert_eq!(resize_rect(r, Handle::Right, v(f32::NAN, 0.0), free), r);
    assert_eq!(resize_rect(rect(30.0, 20.0, 10.0, 10.0), Handle::Right, v(0.0, f32::INFINITY), free), r);
}

#[test]
fn resize_rect_flips_cleanly_past_the_opposite_side() {
    let r = rect(10.0, 10.0, 30.0, 20.0);
    let free = ResizeOpts::default();
    let cases = [
        (Handle::TopLeft, v(35.0, 26.0), rect(30.0, 20.0, 35.0, 26.0), true, true),
        (Handle::Top, v(0.0, 25.0), rect(10.0, 20.0, 30.0, 25.0), false, true),
        (Handle::TopRight, v(4.0, 27.0), rect(4.0, 20.0, 10.0, 27.0), true, true),
        (Handle::Right, v(2.0, 0.0), rect(2.0, 10.0, 10.0, 20.0), true, false),
        (Handle::BottomRight, v(5.0, 4.0), rect(5.0, 4.0, 10.0, 10.0), true, true),
        (Handle::Bottom, v(0.0, 3.0), rect(10.0, 3.0, 30.0, 10.0), false, true),
        (Handle::BottomLeft, v(36.0, 1.0), rect(30.0, 1.0, 36.0, 10.0), true, true),
        (Handle::Left, v(40.0, 0.0), rect(30.0, 10.0, 40.0, 20.0), true, false),
        // Past the opposite side on one axis only.
        (Handle::BottomRight, v(5.0, 25.0), rect(5.0, 10.0, 10.0, 25.0), true, false),
        (Handle::TopLeft, v(12.0, 26.0), rect(12.0, 20.0, 30.0, 26.0), false, true),
    ];
    for (h, to, expected, fx, fy) in cases {
        let out = resize_rect_detailed(r, h, to, free);
        assert_eq!(out, ResizeOutcome { rect: expected, flipped_x: fx, flipped_y: fy }, "{h:?} to {to:?}");
    }
    // Exactly onto the fixed side: an empty but normalised rect, not flipped.
    let out = resize_rect_detailed(r, Handle::BottomRight, v(10.0, 10.0), free);
    assert_eq!(out, ResizeOutcome { rect: rect(10.0, 10.0, 10.0, 10.0), flipped_x: false, flipped_y: false });
}

#[test]
fn resize_rect_keeps_the_aspect_ratio() {
    let r = rect(10.0, 10.0, 30.0, 20.0);
    let aspect = ResizeOpts { keep_aspect: true, ..ResizeOpts::default() };
    // A corner follows the axis that was dragged further relative to the original size.
    assert_eq!(resize_rect(r, Handle::BottomRight, v(50.0, 15.0), aspect), rect(10.0, 10.0, 50.0, 30.0));
    assert_eq!(resize_rect(r, Handle::BottomRight, v(12.0, 40.0), aspect), rect(10.0, 10.0, 70.0, 40.0));
    assert_eq!(resize_rect(r, Handle::TopLeft, v(-10.0, 18.0), aspect), rect(-10.0, 0.0, 30.0, 20.0));
    // Flipping keeps the ratio too.
    let out = resize_rect_detailed(r, Handle::BottomRight, v(0.0, 15.0), aspect);
    assert_eq!(out, ResizeOutcome { rect: rect(0.0, 10.0, 10.0, 15.0), flipped_x: true, flipped_y: false });
    // An edge handle scales the other axis about the centre.
    assert_eq!(resize_rect(r, Handle::Right, v(50.0, 999.0), aspect), rect(10.0, 5.0, 50.0, 25.0));
    assert_eq!(resize_rect(r, Handle::Top, v(999.0, 15.0), aspect), rect(15.0, 15.0, 25.0, 20.0));
    // No ratio to keep on a flat rect: it resizes freely.
    assert_eq!(resize_rect(rect(10.0, 10.0, 30.0, 10.0), Handle::BottomRight, v(40.0, 15.0), aspect), rect(10.0, 10.0, 40.0, 15.0));

    let mut rng = Rng(606);
    for _ in 0..3000 {
        let a = v(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0));
        let r = Rect2::from_points(a, a.add(v(rng.range(1.0, 40.0), rng.range(1.0, 40.0))));
        let h = Handle::ALL[rng.below(8) as usize];
        let to = v(rng.range(-120.0, 120.0), rng.range(-120.0, 120.0));
        let opts = ResizeOpts { keep_aspect: true, from_center: rng.flag(), min_size: if rng.flag() { rng.range(0.0, 5.0) } else { 0.0 } };
        let out = resize_rect(r, h, to, opts);
        assert!(out.min.x <= out.max.x && out.min.y <= out.max.y);
        if out.width() > 1e-2 && out.height() > 1e-2 {
            let (before, after) = (r.width() / r.height(), out.width() / out.height());
            assert!((before - after).abs() <= before * 2e-3, "{h:?}: ratio {before} became {after}");
        }
        assert!(out.width() >= opts.min_size - 1e-3 && out.height() >= opts.min_size - 1e-3);
    }
}

#[test]
fn resize_rect_from_the_centre() {
    let r = rect(10.0, 10.0, 30.0, 20.0);
    let centred = ResizeOpts { from_center: true, ..ResizeOpts::default() };
    assert_eq!(resize_rect(r, Handle::BottomRight, v(35.0, 22.0), centred), rect(5.0, 8.0, 35.0, 22.0));
    assert_eq!(resize_rect(r, Handle::TopLeft, v(5.0, 8.0), centred), rect(5.0, 8.0, 35.0, 22.0));
    assert_eq!(resize_rect(r, Handle::Right, v(35.0, 999.0), centred), rect(5.0, 10.0, 35.0, 20.0));
    assert_eq!(resize_rect(r, Handle::Top, v(999.0, 12.0), centred), rect(10.0, 12.0, 30.0, 18.0));
    // Crossing the centre mirrors the rect.
    let out = resize_rect_detailed(r, Handle::Right, v(8.0, 0.0), centred);
    assert_eq!(out, ResizeOutcome { rect: rect(8.0, 10.0, 32.0, 20.0), flipped_x: true, flipped_y: false });
    // Together with the aspect ratio.
    let both = ResizeOpts { from_center: true, keep_aspect: true, min_size: 0.0 };
    assert_eq!(resize_rect(r, Handle::BottomRight, v(40.0, 16.0), both), rect(0.0, 5.0, 40.0, 25.0));
    assert_eq!(resize_rect(r, Handle::Right, v(40.0, 999.0), both), rect(0.0, 5.0, 40.0, 25.0));

    let mut rng = Rng(707);
    for _ in 0..2000 {
        let a = v(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0));
        let r = Rect2::from_points(a, a.add(v(rng.range(1.0, 40.0), rng.range(1.0, 40.0))));
        let h = Handle::ALL[rng.below(8) as usize];
        let to = v(rng.range(-120.0, 120.0), rng.range(-120.0, 120.0));
        let opts = ResizeOpts { keep_aspect: rng.flag(), from_center: true, min_size: 0.0 };
        let out = resize_rect(r, h, to, opts);
        // The centre never moves.
        assert!(close(out.min.x + out.max.x, r.min.x + r.max.x, 1e-3) && close(out.min.y + out.max.y, r.min.y + r.max.y, 1e-3), "{h:?}");
        if !opts.keep_aspect {
            // The dragged side goes through the pointer.
            let (sx, sy) = h.sides();
            if sx != 0 {
                assert!(close(out.min.x, to.x, 1e-3) || close(out.max.x, to.x, 1e-3));
            }
            if sy != 0 {
                assert!(close(out.min.y, to.y, 1e-3) || close(out.max.y, to.y, 1e-3));
            }
        }
    }
}

#[test]
fn resize_rect_enforces_a_minimum_size() {
    let r = rect(10.0, 10.0, 30.0, 20.0);
    let min2 = ResizeOpts { min_size: 2.0, ..ResizeOpts::default() };
    assert_eq!(resize_rect(r, Handle::BottomRight, v(10.5, 10.2), min2), rect(10.0, 10.0, 12.0, 12.0));
    assert_eq!(resize_rect(r, Handle::BottomRight, v(10.0, 10.0), min2), rect(10.0, 10.0, 12.0, 12.0));
    assert_eq!(resize_rect(r, Handle::Left, v(29.5, 0.0), min2), rect(28.0, 10.0, 30.0, 20.0));
    assert_eq!(resize_rect(r, Handle::Top, v(0.0, 19.9), min2), rect(10.0, 18.0, 30.0, 20.0));
    // Just past the fixed side the minimum grows on the far side.
    let out = resize_rect_detailed(r, Handle::BottomRight, v(9.5, 9.5), min2);
    assert_eq!(out, ResizeOutcome { rect: rect(8.0, 8.0, 10.0, 10.0), flipped_x: true, flipped_y: true });
    // Larger drags are not affected; an edge handle leaves the other axis alone.
    assert_eq!(resize_rect(r, Handle::BottomRight, v(40.0, 40.0), min2), rect(10.0, 10.0, 40.0, 40.0));
    assert_eq!(resize_rect(rect(0.0, 0.0, 10.0, 1.0), Handle::Right, v(20.0, 0.0), min2), rect(0.0, 0.0, 20.0, 1.0));

    // With the aspect ratio, both sides reach the minimum (2:1 rect, so 8 x 4).
    let both = ResizeOpts { keep_aspect: true, min_size: 4.0, from_center: false };
    assert_eq!(resize_rect(r, Handle::BottomRight, v(10.0, 10.0), both), rect(10.0, 10.0, 18.0, 14.0));
    // From the centre the minimum is the full size, not the half.
    let centred = ResizeOpts { from_center: true, min_size: 4.0, keep_aspect: false };
    assert_eq!(resize_rect(r, Handle::BottomRight, v(20.5, 15.0), centred), rect(18.0, 13.0, 22.0, 17.0));
    // Nonsense minimums are no minimum.
    for bad in [-3.0, f32::NAN, f32::NEG_INFINITY] {
        let opts = ResizeOpts { min_size: bad, ..ResizeOpts::default() };
        assert_eq!(resize_rect(r, Handle::BottomRight, v(11.0, 11.0), opts), rect(10.0, 10.0, 11.0, 11.0));
    }
}

#[test]
fn resize_rect_is_always_normalised_and_anchored() {
    let mut rng = Rng(808);
    for _ in 0..5000 {
        let a = v(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0));
        let r = Rect2::from_points(a, a.add(v(rng.range(0.0, 40.0), rng.range(0.0, 40.0))));
        let h = Handle::ALL[rng.below(8) as usize];
        let to = v(rng.range(-120.0, 120.0), rng.range(-120.0, 120.0));
        let opts = ResizeOpts { keep_aspect: rng.flag(), from_center: rng.flag(), min_size: if rng.flag() { rng.range(0.0, 10.0) } else { 0.0 } };
        let out = resize_rect_detailed(r, h, to, opts);
        let o = out.rect;
        assert!(o.min.x.is_finite() && o.min.y.is_finite() && o.max.x.is_finite() && o.max.y.is_finite());
        assert!(o.min.x <= o.max.x && o.min.y <= o.max.y, "{h:?} {opts:?} gave {o:?}");

        let (sx, sy) = h.sides();
        if !opts.keep_aspect && !opts.from_center {
            // The side opposite the handle stays where it was; untouched axes are untouched.
            let fixed = h.opposite().position(r);
            if sx != 0 {
                assert!(o.min.x == fixed.x || o.max.x == fixed.x, "{h:?}: fixed x {} not in {o:?}", fixed.x);
                assert_eq!(out.flipped_x, (to.x - fixed.x) * (sx as f32) < 0.0);
                assert!(close(o.width(), (to.x - fixed.x).abs().max(opts.min_size), 1e-3));
            } else {
                assert_eq!((o.min.x, o.max.x), (r.min.x, r.max.x));
                assert!(!out.flipped_x);
            }
            if sy != 0 {
                assert!(o.min.y == fixed.y || o.max.y == fixed.y, "{h:?}: fixed y {} not in {o:?}", fixed.y);
                assert_eq!(out.flipped_y, (to.y - fixed.y) * (sy as f32) < 0.0);
                assert!(close(o.height(), (to.y - fixed.y).abs().max(opts.min_size), 1e-3));
            } else {
                assert_eq!((o.min.y, o.max.y), (r.min.y, r.max.y));
                assert!(!out.flipped_y);
            }
        }
        if !opts.keep_aspect {
            if sx != 0 {
                assert!(o.width() >= opts.min_size - 1e-3);
            }
            if sy != 0 {
                assert!(o.height() >= opts.min_size - 1e-3);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Drag tracking
// ---------------------------------------------------------------------------

#[test]
fn drag_tracker_separates_clicks_from_drags() {
    let mut t = DragTracker::new(4.0);
    assert_eq!(t.threshold_px(), 4.0);
    assert!(!t.is_pressed() && !t.is_dragging());
    assert_eq!(t.update(v(5.0, 5.0)), DragPhase::Idle);
    assert_eq!(t.release(v(5.0, 5.0)), DragEnd::Idle);

    // A drag: nothing happens inside the threshold, then the first step covers the whole distance.
    t.press(v(100.0, 100.0));
    assert!(t.is_pressed() && !t.is_dragging());
    assert_eq!(t.update(v(102.0, 101.0)), DragPhase::Pending);
    assert!(!t.is_dragging());
    assert_eq!(t.step_view_delta(), Vec2::ZERO);
    assert_eq!(t.total_view_delta(), v(2.0, 1.0));

    assert_eq!(t.update(v(103.0, 104.0)), DragPhase::Started);
    assert!(t.is_dragging());
    assert_eq!(t.step_view_delta(), v(3.0, 4.0));
    assert_eq!(t.total_view_delta(), v(3.0, 4.0));

    assert_eq!(t.update(v(110.0, 104.0)), DragPhase::Dragging);
    assert_eq!(t.step_view_delta(), v(7.0, 0.0));
    assert_eq!(t.total_view_delta(), v(10.0, 4.0));
    // Coming back inside the threshold does not end the drag.
    assert_eq!(t.update(v(100.5, 100.0)), DragPhase::Dragging);
    assert_eq!(t.update(v(110.0, 104.0)), DragPhase::Dragging);

    assert_eq!(t.release(v(112.0, 104.0)), DragEnd::Drop);
    assert!(!t.is_pressed() && !t.is_dragging());
    // The finished gesture stays readable for the commit.
    assert_eq!(t.step_view_delta(), v(2.0, 0.0));
    assert_eq!(t.total_view_delta(), v(12.0, 4.0));
    assert_eq!((t.start_view(), t.current_view()), (v(100.0, 100.0), v(112.0, 104.0)));
    assert_eq!(t.update(v(200.0, 200.0)), DragPhase::Idle);
    assert_eq!(t.release(v(200.0, 200.0)), DragEnd::Idle);

    // A click: press, wiggle inside the threshold, release.
    t.press(v(50.0, 50.0));
    assert_eq!(t.total_view_delta(), Vec2::ZERO);
    assert_eq!(t.step_view_delta(), Vec2::ZERO);
    assert_eq!(t.update(v(52.0, 52.0)), DragPhase::Pending);
    assert_eq!(t.release(v(51.0, 50.0)), DragEnd::Click);

    // The threshold itself is still a click; just beyond it is a drag.
    t.press(v(0.0, 0.0));
    assert_eq!(t.update(v(4.0, 0.0)), DragPhase::Pending);
    assert_eq!(t.update(v(4.01, 0.0)), DragPhase::Started);
    t.cancel();

    // A release far from the press, without any move event in between, is a drop.
    t.press(v(0.0, 0.0));
    assert_eq!(t.release(v(30.0, 40.0)), DragEnd::Drop);
    assert_eq!(t.step_view_delta(), v(30.0, 40.0));
    assert_eq!(t.total_view_delta(), v(30.0, 40.0));
}

#[test]
fn drag_tracker_world_deltas_cancel_and_bad_input() {
    let mut t = DragTracker::default();
    assert_eq!(t.threshold_px(), DragTracker::DEFAULT_THRESHOLD_PX);
    t.press(v(100.0, 100.0));
    t.update(v(110.0, 104.0));
    t.update(v(116.0, 102.0));

    let up = cam(2.0, v(10.0, 20.0), true);
    assert_eq!(t.total_world_delta(&up), v(8.0, -1.0));
    assert_eq!(t.step_world_delta(&up), v(3.0, 1.0));
    assert_eq!(t.start_world(&up), v(60.0, -30.0));
    assert_eq!(t.current_world(&up), v(68.0, -31.0));
    let down = cam(2.0, v(10.0, 20.0), false);
    assert_eq!(t.total_world_delta(&down), v(8.0, 1.0));
    assert_eq!(t.step_world_delta(&down), v(3.0, -1.0));
    assert_eq!(t.start_world(&down), v(60.0, 70.0));
    // Moving something by the world delta keeps it under the pointer.
    assert_eq!(t.start_world(&up).add(t.total_world_delta(&up)), t.current_world(&up));

    // Non-finite points are ignored.
    assert_eq!(t.update(v(f32::NAN, 0.0)), DragPhase::Dragging);
    assert_eq!(t.current_view(), v(116.0, 102.0));
    assert_eq!(t.step_view_delta(), Vec2::ZERO);

    t.cancel();
    assert!(!t.is_pressed() && !t.is_dragging());
    assert_eq!((t.total_view_delta(), t.step_view_delta()), (Vec2::ZERO, Vec2::ZERO));
    assert_eq!(t.threshold_px(), DragTracker::DEFAULT_THRESHOLD_PX);
    assert_eq!(t.release(v(1.0, 1.0)), DragEnd::Idle);

    t.press(v(f32::INFINITY, 0.0));
    assert!(!t.is_pressed());

    // A zero threshold starts on the first real movement, not on a move event without movement.
    let mut t = DragTracker::new(0.0);
    t.press(v(5.0, 5.0));
    assert_eq!(t.update(v(5.0, 5.0)), DragPhase::Pending);
    assert_eq!(t.update(v(5.0, 5.5)), DragPhase::Started);
    assert_eq!(DragTracker::new(-3.0).threshold_px(), 0.0);
    assert_eq!(DragTracker::new(f32::NAN).threshold_px(), DragTracker::DEFAULT_THRESHOLD_PX);

    // Pressing again restarts the gesture.
    let mut t = DragTracker::new(4.0);
    t.press(v(0.0, 0.0));
    t.update(v(50.0, 0.0));
    t.press(v(7.0, 7.0));
    assert!(t.is_pressed() && !t.is_dragging());
    assert_eq!((t.start_view(), t.total_view_delta(), t.step_view_delta()), (v(7.0, 7.0), Vec2::ZERO, Vec2::ZERO));
}

#[test]
fn drag_tracker_steps_add_up_to_the_total() {
    let mut rng = Rng(5150);
    for _ in 0..300 {
        let mut t = DragTracker::new(rng.range(0.0, 8.0));
        let start = v(rng.range(0.0, 500.0).round(), rng.range(0.0, 500.0).round());
        t.press(start);
        let mut sum = Vec2::ZERO;
        let mut started = false;
        let mut p = start;
        for _ in 0..40 {
            p = p.add(v(rng.range(-6.0, 6.0).round(), rng.range(-6.0, 6.0).round()));
            match t.update(p) {
                DragPhase::Pending => assert!(!started && p.distance(start) <= t.threshold_px()),
                DragPhase::Started => {
                    assert!(!started && p.distance(start) > t.threshold_px());
                    started = true;
                }
                DragPhase::Dragging => assert!(started),
                DragPhase::Idle => panic!("pressed tracker reported idle"),
            }
            sum = sum.add(t.step_view_delta());
            assert_eq!(t.is_dragging(), started);
            if started {
                // Whole pixel positions keep the sums exact.
                assert_eq!(sum, t.total_view_delta());
            } else {
                assert_eq!(sum, Vec2::ZERO);
            }
        }
        assert_eq!(t.release(p), if started { DragEnd::Drop } else { DragEnd::Click });
    }
}

// ---------------------------------------------------------------------------
// Selection
// ---------------------------------------------------------------------------

#[test]
fn selection_basic_operations() {
    let mut s: Selection<u32> = Selection::new();
    assert!(s.is_empty());
    assert_eq!((s.len(), s.primary()), (0, None));
    assert!(!s.clear());

    assert!(s.set_single(7));
    assert!(!s.set_single(7), "selecting the only selected item again changes nothing");
    assert_eq!((s.len(), s.primary()), (1, Some(&7)));
    assert!(s.contains(&7) && !s.contains(&8));

    // Shift+click adds and removes; the last one added is the primary.
    assert!(s.toggle(3));
    assert!(s.toggle(9));
    assert_eq!(s.as_slice(), [7, 3, 9]);
    assert_eq!(s.primary(), Some(&9));
    assert!(!s.toggle(9));
    assert_eq!(s.as_slice(), [7, 3]);
    assert_eq!(s.primary(), Some(&3));
    assert!(!s.toggle(7));
    assert_eq!(s.as_slice(), [3]);

    // Extending keeps what is there, in place, and reports only the new ones.
    assert_eq!(s.extend([5, 3, 1, 5, 8]), 3);
    assert_eq!(s.as_slice(), [3, 5, 1, 8]);
    assert_eq!(s.iter().copied().collect::<Vec<_>>(), vec![3, 5, 1, 8]);
    assert_eq!(s.iter_sorted().copied().collect::<Vec<_>>(), vec![1, 3, 5, 8]);
    assert_eq!((&s).into_iter().count(), 4);
    assert_eq!(s.extend([3, 5]), 0);
    assert_eq!(s.primary(), Some(&8));

    assert!(!s.insert(5));
    assert!(s.insert(2));
    assert!(s.remove(&1));
    assert!(!s.remove(&1));
    assert_eq!(s.as_slice(), [3, 5, 8, 2]);

    // Promote an already selected item.
    assert!(s.set_primary(&5));
    assert_eq!(s.as_slice(), [3, 8, 2, 5]);
    assert_eq!(s.primary(), Some(&5));
    assert!(!s.set_primary(&99));
    assert!(s.set_primary(&5));
    assert_eq!(s.as_slice(), [3, 8, 2, 5]);

    // Drop what was deleted from the document.
    assert_eq!(s.retain(|id| *id != 8 && *id != 5), 2);
    assert_eq!(s.as_slice(), [3, 2]);
    assert!(!s.contains(&8) && !s.contains(&5) && s.contains(&2));
    assert_eq!(s.primary(), Some(&2));
    assert_eq!(s.retain(|_| true), 0);

    // A plain click replaces everything.
    assert!(s.set_single(3));
    assert_eq!(s.as_slice(), [3]);
    assert!(!s.contains(&2));

    // A marquee replaces the selection, dropping repeats.
    assert!(s.set_many([4, 6, 4, 1]));
    assert_eq!(s.as_slice(), [4, 6, 1]);
    assert!(!s.set_many([4, 6, 1]));
    assert!(s.set_many([1, 6, 4]), "another order is another selection");
    assert!(s.clear());
    assert!(s.is_empty() && s.primary().is_none() && !s.contains(&4));

    let collected: Selection<&str> = ["b", "a", "b", "c"].into_iter().collect();
    assert_eq!(collected.as_slice(), ["b", "a", "c"]);
    assert_eq!(collected, Selection::from_iter(["b", "a", "c"]));
    assert_ne!(collected, Selection::from_iter(["a", "b", "c"]));
    assert_eq!(Selection::<String>::default().len(), 0);
}

#[test]
fn selection_matches_a_simple_model() {
    let mut rng = Rng(1701);
    let mut s: Selection<u8> = Selection::new();
    let mut model: Vec<u8> = Vec::new();
    for _ in 0..20_000 {
        let id = rng.below(24) as u8;
        match rng.below(8) {
            0 => {
                let changed = s.set_single(id);
                assert_eq!(changed, model != [id]);
                model = vec![id];
            }
            1 | 2 => {
                let now_selected = s.toggle(id);
                assert_eq!(now_selected, !model.contains(&id));
                if now_selected {
                    model.push(id);
                } else {
                    model.retain(|x| *x != id);
                }
            }
            3 => {
                let items: Vec<u8> = (0..rng.below(5)).map(|_| rng.below(24) as u8).collect();
                let mut added = 0;
                for it in &items {
                    if !model.contains(it) {
                        model.push(*it);
                        added += 1;
                    }
                }
                assert_eq!(s.extend(items), added);
            }
            4 => {
                assert_eq!(s.remove(&id), model.contains(&id));
                model.retain(|x| *x != id);
            }
            5 => {
                let before = model.len();
                model.retain(|x| x % 3 != id % 3);
                assert_eq!(s.retain(|x| x % 3 != id % 3), before - model.len());
            }
            6 => {
                let found = s.set_primary(&id);
                assert_eq!(found, model.contains(&id));
                if found {
                    model.retain(|x| *x != id);
                    model.push(id);
                }
            }
            _ => {
                if rng.below(10) == 0 {
                    assert_eq!(s.clear(), !model.is_empty());
                    model.clear();
                }
            }
        }
        assert_eq!(s.as_slice(), model.as_slice());
        assert_eq!(s.len(), model.len());
        assert_eq!(s.is_empty(), model.is_empty());
        assert_eq!(s.primary(), model.last());
        assert_eq!(s.contains(&id), model.contains(&id));
        let mut sorted = model.clone();
        sorted.sort_unstable();
        assert!(sorted.windows(2).all(|w| w[0] != w[1]), "duplicate in the selection");
        assert!(s.iter_sorted().copied().eq(sorted.iter().copied()));
    }
}

// ---------------------------------------------------------------------------
// Robustness
// ---------------------------------------------------------------------------

/// Values that tend to break float code: zeros, extremes, tiny, huge and non-finite numbers.
const NASTY: [f32; 18] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    -2.5,
    1e-30,
    -1e-30,
    1e6,
    -1e6,
    1e30,
    -1e30,
    f32::MAX,
    f32::MIN,
    f32::MIN_POSITIVE,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
];

#[test]
fn nothing_panics_on_extreme_input() {
    let mut rng = Rng(0xBAD_F00D);
    // Mostly nasty values, sometimes an ordinary one so that the deeper code paths are reached too.
    let mut f = move || if rng.below(4) == 0 { rng.range(-50.0, 50.0) } else { NASTY[rng.below(NASTY.len() as u64) as usize] };
    let mut pick = Rng(77_777);
    for _ in 0..4000 {
        let p = |f: &mut dyn FnMut() -> f32| v(f(), f());
        let mut c = Camera2D { zoom: f(), origin: p(&mut f), y_up: pick.flag(), min_zoom: f(), max_zoom: f(), unit_zoom: f() };
        let (a, b, view) = (p(&mut f), p(&mut f), p(&mut f));
        let r = Rect2 { min: p(&mut f), max: p(&mut f) };

        // Camera: every method returns, and a sanitised camera is usable.
        let _ = (c.world_to_view(a), c.view_to_world(a), c.view_delta_to_world(a), c.world_delta_to_view(a));
        let _ = (c.world_len_to_view(f()), c.view_len_to_world(f()), c.world_rect_to_view(r), c.view_rect_to_world(r));
        let _ = (c.zoom_percent(), c.visible_world(view), c.clamp_zoom(f()));
        c.pan_by_view(a);
        c.zoom_about(a, f());
        c.set_zoom_about(b, f());
        c.step_zoom(a, pick.flag());
        c.fit(r, view, f());
        c.center_on(b, view);
        let s = c.sanitized();
        assert!(s.zoom.is_finite() && s.zoom > 0.0 && s.unit_zoom.is_finite() && s.unit_zoom > 0.0);
        assert!(s.min_zoom > 0.0 && s.min_zoom <= s.max_zoom && s.max_zoom.is_finite());
        assert!(s.zoom >= s.min_zoom && s.zoom <= s.max_zoom);
        assert!(s.origin.x.is_finite() && s.origin.y.is_finite());
        assert!(zoom_ladder_step(f(), pick.flag()) > 0.0);

        // Grid and rulers: bounded, finite, ordered output.
        let g = adaptive_grid(f(), f(), f(), pick.below(12) as u32);
        assert!(g.minor > 0.0 && g.major >= g.minor && !g.minor.is_nan() && (0.0..=1.0).contains(&g.minor_strength));
        let cap = pick.below(40) as usize;
        let lines = grid_lines(f(), f(), f(), cap);
        assert!(lines.len() <= cap && lines.iter().all(|l| l.is_finite()));
        assert!(lines.windows(2).all(|w| w[0] < w[1]));
        let _ = is_major(f(), f());
        let axis = if pick.flag() { Axis::X } else { Axis::Y };
        let ticks = ruler_ticks(f(), &c, axis, f(), "m");
        assert!(ticks.len() <= RULER_MAX_TICKS);
        assert!(ticks.iter().all(|t| t.label.is_some() == (t.level == TickLevel::Major)));
        assert!(nice_step(f()) > 0.0);
        assert!(!format_length(f(), "m", f()).is_empty());

        // Angles and snapping.
        let _ = snap_angle(a, f());
        let deg = angle_deg(a, b);
        assert!((0.0..360.0).contains(&deg));
        let points = [p(&mut f), p(&mut f), p(&mut f)];
        let segments = [Segment2::new(p(&mut f), p(&mut f)), Segment2::new(p(&mut f), p(&mut f)), Segment2::new(a, b)];
        let settings = SnapSettings {
            grid: pick.flag().then(|| f()),
            points: pick.flag(),
            midpoints: pick.flag(),
            on_segments: pick.flag(),
            intersections: pick.flag(),
            alignment: pick.flag(),
            angle_step_deg: pick.flag().then(|| f()),
            tolerance_px: f(),
        };
        let cursor = p(&mut f);
        let anchor = pick.flag().then(|| p(&mut f));
        let hit = snap(cursor, anchor, &geo(&points, &segments), f(), &settings);
        let finite = |q: Vec2| q.x.is_finite() && q.y.is_finite();
        if finite(cursor) {
            // Finite input never turns into NaN (it may overflow to infinity at the very extremes).
            assert!(!hit.point.x.is_nan() && !hit.point.y.is_nan(), "{cursor:?} {anchor:?} {settings:?} gave {hit:?}");
            assert!(hit.guides.iter().all(|guide| guide.to == hit.point));
        } else {
            assert_eq!(hit.kind, SnapKind::Free);
        }
        match hit.kind {
            SnapKind::Point(i) => assert!(i < points.len() && finite(points[i])),
            SnapKind::Midpoint(i) | SnapKind::OnSegment(i) => assert!(i < segments.len()),
            SnapKind::Intersection(i, j) => assert!(i < j && j < segments.len()),
            _ => {}
        }
        let _ = segment_intersection(segments[0], segments[1]);

        // Hit-testing.
        let tol = f();
        let (q, t) = closest_point_on_segment(cursor, a, b);
        assert!((0.0..=1.0).contains(&t));
        let _ = (q, dist_point_segment(cursor, a, b), hit_segment(cursor, a, b, tol));
        let closed = pick.flag();
        if let Some(i) = hit_polyline(cursor, &points, closed, tol) {
            assert!(i < points.len());
        }
        let _ = (point_in_polygon(cursor, &points), rect_intersects_rect(r, marquee(a, b)), rect_contains_rect(r, marquee(a, b)));
        let _ = (segment_intersects_rect(a, b, r), polyline_intersects_rect(&points, closed, r), bounding_rect(&points), marquee_mode(a, b));

        // Handles.
        let _ = (handle_positions(r), hit_handle(r, cursor, tol));
        let handle = Handle::ALL[pick.below(8) as usize];
        let opts = ResizeOpts { keep_aspect: pick.flag(), from_center: pick.flag(), min_size: f() };
        let out = resize_rect_detailed(r, handle, cursor, opts);
        if finite(r.min) && finite(r.max) {
            let o = out.rect;
            assert!(!o.min.x.is_nan() && !o.min.y.is_nan() && !o.max.x.is_nan() && !o.max.y.is_nan());
            assert!(o.min.x <= o.max.x && o.min.y <= o.max.y, "{handle:?} {opts:?} on {r:?} to {cursor:?} gave {o:?}");
        }

        // Drag tracking.
        let mut drag = DragTracker::new(f());
        assert!(drag.threshold_px() >= 0.0);
        drag.press(a);
        drag.update(b);
        drag.update(cursor);
        let _ = (drag.total_world_delta(&c), drag.step_world_delta(&c), drag.start_world(&c), drag.current_world(&c));
        drag.release(view);
        assert!(!drag.is_pressed() && !drag.is_dragging());
        // Only finite points are ever stored (their difference may still overflow at the extremes).
        assert!(finite(drag.start_view()) && finite(drag.current_view()));
    }
}
