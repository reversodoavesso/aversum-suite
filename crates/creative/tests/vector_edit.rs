//! Tests of `creative::vector_edit`, the engine of Glifora Vector, with the SVG export of
//! `bridge::VectorDoc` that it reads back.

use creative::geom2d::{Rect2, Vec2};
use creative::vector_edit::{
    self as vector, Affine2, AlignMode, Curve, DistributeMode, FillRule, HandleSide, NodeKind, NodePart, NodePath, PathCommand, PathData, PathError,
    PathErrorKind, PathNode, PathSeg, Polyline, Rgba, Subpath, SvgError, SvgErrorKind, TextAnchor, VectorDoc, VectorElement, VectorItem, VectorPath, VectorText,
    ZMove, arc_to_cubics, import_svg, is_painted, parse_color, parse_path, parse_path_lenient, parse_transform,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const EPS: f32 = 1.0e-4;

fn p(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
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
fn assert_vec_near(actual: Vec2, expected: Vec2, tolerance: f32) {
    assert!(actual.distance(expected) <= tolerance, "expected {expected:?} within {tolerance}, got {actual:?}");
}

#[track_caller]
fn assert_rect(actual: Rect2, min: Vec2, max: Vec2, tolerance: f32) {
    assert!(actual.min.distance(min) <= tolerance && actual.max.distance(max) <= tolerance, "expected {min:?}..{max:?}, got {actual:?}");
}

/// Deterministic pseudo-random numbers (xorshift64*).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }

    /// Uniform in `lo..hi`.
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32;
        lo + (hi - lo) * unit
    }

    fn point(&mut self, lo: f32, hi: f32) -> Vec2 {
        Vec2::new(self.range(lo, hi), self.range(lo, hi))
    }

    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

fn parse(d: &str) -> PathData {
    match parse_path(d) {
        Ok(path) => path,
        Err(e) => panic!("`{d}` did not parse: {e}"),
    }
}

/// The only subpath of a path.
#[track_caller]
fn only(path: &PathData) -> &Subpath {
    assert_eq!(path.subpaths.len(), 1, "expected one subpath in {path:?}");
    &path.subpaths[0]
}

fn sub(start: Vec2, segments: Vec<PathSeg>, closed: bool) -> Subpath {
    Subpath { start, segments, closed }
}

fn line(x: f32, y: f32) -> PathSeg {
    PathSeg::LineTo(p(x, y))
}

fn quad(cx: f32, cy: f32, x: f32, y: f32) -> PathSeg {
    PathSeg::QuadTo(p(cx, cy), p(x, y))
}

fn cubic(c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> PathSeg {
    PathSeg::CubicTo(p(c1x, c1y), p(c2x, c2y), p(x, y))
}

/// Points sampled along every curve of a path, `per_curve + 1` on each.
fn sample_path(path: &PathData, per_curve: usize) -> Vec<Vec2> {
    let mut out = Vec::new();
    for s in &path.subpaths {
        for c in s.curves() {
            for i in 0..=per_curve {
                out.push(c.point_at(i as f32 / per_curve as f32));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Path parser: every command against hand-computed absolute results
// ---------------------------------------------------------------------------

#[test]
fn parse_move_and_line_absolute_and_relative() {
    assert_eq!(parse("M10 20 L30 40").subpaths, vec![sub(p(10.0, 20.0), vec![line(30.0, 40.0)], false)]);
    // The first `m` is absolute; `l` adds to the current point.
    assert_eq!(parse("m10 20 l5 5 l-20 1").subpaths, vec![sub(p(10.0, 20.0), vec![line(15.0, 25.0), line(-5.0, 26.0)], false)]);
    // A later `m` is relative to the current point.
    assert_eq!(
        parse("M1 1 L2 2 m10 10 l1 0").subpaths,
        vec![sub(p(1.0, 1.0), vec![line(2.0, 2.0)], false), sub(p(12.0, 12.0), vec![line(13.0, 12.0)], false)]
    );
}

#[test]
fn parse_horizontal_and_vertical() {
    let path = parse("M0 0 H10 V10 h-5 v-5 H1 2 3 v1 1");
    assert_eq!(
        only(&path).segments,
        vec![line(10.0, 0.0), line(10.0, 10.0), line(5.0, 10.0), line(5.0, 5.0), line(1.0, 5.0), line(2.0, 5.0), line(3.0, 5.0), line(3.0, 6.0), line(3.0, 7.0)]
    );
}

#[test]
fn parse_cubic_absolute_relative_and_smooth() {
    let path = parse("M0 0 C1 2 3 4 5 6 c1 2 3 4 5 6");
    assert_eq!(only(&path).segments, vec![cubic(1.0, 2.0, 3.0, 4.0, 5.0, 6.0), cubic(6.0, 8.0, 8.0, 10.0, 10.0, 12.0)]);

    // S reflects the previous second control point about the current point.
    let expected = vec![cubic(0.0, 10.0, 10.0, 10.0, 10.0, 0.0), cubic(10.0, -10.0, 20.0, -10.0, 20.0, 0.0)];
    assert_eq!(only(&parse("M0 0 C0 10 10 10 10 0 S20 -10 20 0")).segments, expected);
    assert_eq!(only(&parse("M0 0 C0 10 10 10 10 0 s10 -10 10 0")).segments, expected);
    // A chain of S keeps reflecting: the control of the second S mirrors (20,-10) about (20,0).
    let chain = parse("M0 0 C0 10 10 10 10 0 S20 -10 20 0 S30 10 30 0");
    assert_eq!(only(&chain).segments[2], cubic(20.0, 10.0, 30.0, 10.0, 30.0, 0.0));

    // Without a cubic before it, the first control point is the current point.
    assert_eq!(only(&parse("M5 5 S10 10 20 5")).segments, vec![cubic(5.0, 5.0, 10.0, 10.0, 20.0, 5.0)]);
    assert_eq!(only(&parse("M0 0 Q5 5 10 0 S20 10 30 0")).segments[1], cubic(10.0, 0.0, 20.0, 10.0, 30.0, 0.0));
    assert_eq!(only(&parse("M0 0 C0 10 10 10 10 0 L12 0 S20 10 30 0")).segments[2], cubic(12.0, 0.0, 20.0, 10.0, 30.0, 0.0));
}

#[test]
fn parse_quadratic_absolute_relative_and_smooth() {
    assert_eq!(only(&parse("M0 0 Q5 10 10 0 q5 10 10 0")).segments, vec![quad(5.0, 10.0, 10.0, 0.0), quad(15.0, 10.0, 20.0, 0.0)]);

    // T reflects the previous control point about the current point, and chains.
    let path = parse("M0 0 Q5 10 10 0 T20 0 T30 0 t10 0");
    assert_eq!(
        only(&path).segments,
        vec![quad(5.0, 10.0, 10.0, 0.0), quad(15.0, -10.0, 20.0, 0.0), quad(25.0, 10.0, 30.0, 0.0), quad(35.0, -10.0, 40.0, 0.0)]
    );

    // Without a quadratic before it, the control point is the current point.
    assert_eq!(only(&parse("M3 4 T10 0")).segments, vec![quad(3.0, 4.0, 10.0, 0.0)]);
    assert_eq!(only(&parse("M0 0 C0 10 10 10 10 0 T20 0")).segments[1], quad(10.0, 0.0, 20.0, 0.0));
    assert_eq!(only(&parse("M0 0 Q5 10 10 0 L12 0 T20 0")).segments[2], quad(12.0, 0.0, 20.0, 0.0));
}

#[test]
fn parse_close_path_rules() {
    // After Z the current point is the start of the closed subpath, and a drawing command begins a new subpath there.
    let path = parse("M1 2 L10 2 L10 10 Z L5 5 z");
    assert_eq!(
        path.subpaths,
        vec![sub(p(1.0, 2.0), vec![line(10.0, 2.0), line(10.0, 10.0)], true), sub(p(1.0, 2.0), vec![line(5.0, 5.0)], true)]
    );
    // A relative move after Z starts from the closed subpath's start.
    let path = parse("M10 10 l10 0 z m5 5 l1 1");
    assert_eq!(path.subpaths[1], sub(p(15.0, 15.0), vec![line(16.0, 16.0)], false));
    // A closed subpath without segments is kept (it draws a dot with round caps); a move alone is dropped.
    assert_eq!(parse("M5 5 Z").subpaths, vec![sub(p(5.0, 5.0), vec![], true)]);
    assert_eq!(parse("M5 5 Z Z").subpaths.len(), 1);
    assert_eq!(parse("M1 1 M2 2 L3 3 M9 9").subpaths, vec![sub(p(2.0, 2.0), vec![line(3.0, 3.0)], false)]);
    assert!(parse("M1 1").is_empty());
    assert!(parse("").is_empty() && parse(" \t\r\n").is_empty());
}

#[test]
fn parse_implicit_repetition() {
    // Pairs after a move-to are line-to commands of the same kind (absolute or relative).
    assert_eq!(only(&parse("M0 0 10 0 10 10")).segments, vec![line(10.0, 0.0), line(10.0, 10.0)]);
    assert_eq!(parse("m1 1 2 2 3 3").subpaths, vec![sub(p(1.0, 1.0), vec![line(3.0, 3.0), line(6.0, 6.0)], false)]);
    assert_eq!(only(&parse("M0 0L1 1 2 2,3 3")).segments, vec![line(1.0, 1.0), line(2.0, 2.0), line(3.0, 3.0)]);
    assert_eq!(
        only(&parse("M0 0C1 1 2 2 3 3 4 4 5 5 6 6")).segments,
        vec![cubic(1.0, 1.0, 2.0, 2.0, 3.0, 3.0), cubic(4.0, 4.0, 5.0, 5.0, 6.0, 6.0)]
    );
    assert_eq!(only(&parse("M0 0q1 1 2 0 1 1 2 0")).segments, vec![quad(1.0, 1.0, 2.0, 0.0), quad(3.0, 1.0, 4.0, 0.0)]);
    // Repeated smooth commands keep reflecting.
    assert_eq!(
        only(&parse("M0 0 Q5 10 10 0 T20 0 30 0")).segments,
        vec![quad(5.0, 10.0, 10.0, 0.0), quad(15.0, -10.0, 20.0, 0.0), quad(25.0, 10.0, 30.0, 0.0)]
    );
}

#[test]
fn parse_number_forms() {
    assert_eq!(parse("M.5-.5L1e-3 10-5 2").subpaths, vec![sub(p(0.5, -0.5), vec![line(0.001, 10.0), line(-5.0, 2.0)], false)]);
    assert_eq!(parse("M0.5.5L.25.75").subpaths, vec![sub(p(0.5, 0.5), vec![line(0.25, 0.75)], false)]);
    assert_eq!(parse("M1e2,1E+1L-1.5e1-2.E0").subpaths, vec![sub(p(100.0, 10.0), vec![line(-15.0, -2.0)], false)]);
    assert_eq!(parse("M-1-2-3-4").subpaths, vec![sub(p(-1.0, -2.0), vec![line(-3.0, -4.0)], false)]);
    assert_eq!(parse("M+1+2L3.,4.").subpaths, vec![sub(p(1.0, 2.0), vec![line(3.0, 4.0)], false)]);
    assert_eq!(parse("\n M 1 , 2 \t L 3\r\n4 ").subpaths, vec![sub(p(1.0, 2.0), vec![line(3.0, 4.0)], false)]);
    // Negative zero is stored as zero.
    let path = parse("M-0 -0L1 -0");
    assert!(only(&path).start.x.is_sign_positive() && only(&path).start.y.is_sign_positive());
}

#[test]
fn parse_errors_carry_the_byte_position() {
    let err = |d: &str| parse_path(d).unwrap_err();
    assert_eq!(err("L10 10"), PathError { position: 0, kind: PathErrorKind::ExpectedMoveTo });
    assert_eq!(err("  10 10"), PathError { position: 2, kind: PathErrorKind::ExpectedMoveTo });
    assert_eq!(err("M10"), PathError { position: 3, kind: PathErrorKind::ExpectedNumber });
    assert_eq!(err("M10 10 X5"), PathError { position: 7, kind: PathErrorKind::UnknownCommand('X') });
    assert_eq!(err("M0 0 Z 5 5"), PathError { position: 7, kind: PathErrorKind::ExpectedCommand });
    assert_eq!(err("M0 0 L1,"), PathError { position: 8, kind: PathErrorKind::ExpectedNumber });
    assert_eq!(err("M0 0 L1 2 3"), PathError { position: 11, kind: PathErrorKind::ExpectedNumber });
    assert_eq!(err("M0 0A1 1 0 2 1 5 5"), PathError { position: 11, kind: PathErrorKind::ExpectedFlag });
    assert_eq!(err("M1e99 0"), PathError { position: 1, kind: PathErrorKind::NumberOutOfRange });
    assert_eq!(err("M3e38 0l3e38 0"), PathError { position: 8, kind: PathErrorKind::NumberOutOfRange });
    assert_eq!(err("M0 0 L1e 5"), PathError { position: 7, kind: PathErrorKind::ExpectedNumber });
    assert_eq!(err("M0 0 L1 5e"), PathError { position: 9, kind: PathErrorKind::UnknownCommand('e') });
    assert_eq!(err("M0 0 L- 5"), PathError { position: 6, kind: PathErrorKind::ExpectedNumber });
    assert_eq!(err("M0 0 \u{e9}"), PathError { position: 5, kind: PathErrorKind::ExpectedCommand });
    assert!(err("M10").to_string().contains("byte 3"));

    // The lenient parser keeps what came before the error, as renderers do.
    let (path, error) = parse_path_lenient("M0 0L10 0L");
    assert_eq!(path.subpaths, vec![sub(p(0.0, 0.0), vec![line(10.0, 0.0)], false)]);
    assert_eq!(error, Some(PathError { position: 10, kind: PathErrorKind::ExpectedNumber }));
    assert_eq!(parse_path_lenient("M0 0L5 5"), (parse("M0 0L5 5"), None));
}

#[test]
fn parser_never_panics_on_garbage() {
    let alphabet: Vec<char> = "MmLlHhVvCcSsQqTtAaZz0123456789.,-+eE \n\tx#\u{e9}".chars().collect();
    let mut rng = Rng::new(0x5eed);
    for _ in 0..3000 {
        let len = rng.below(40);
        let text: String = (0..len).map(|_| alphabet[rng.below(alphabet.len())]).collect();
        let (path, error) = parse_path_lenient(&text);
        if let Some(e) = error {
            assert!(e.position <= text.len(), "position {} beyond `{text}`", e.position);
        }
        for s in &path.subpaths {
            assert!(s.start.x.is_finite() && s.start.y.is_finite());
            for seg in &s.segments {
                assert!(seg.end().x.is_finite() && seg.end().y.is_finite());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Elliptical arcs
// ---------------------------------------------------------------------------

#[test]
fn arc_quarter_circle_is_one_cubic() {
    const K: f32 = 5.522_847_5;
    // Sweep flag 1 turns clockwise on screen (Y down): centre (0,0).
    let path = parse("M10 0A10 10 0 0 1 0 10");
    let segs = &only(&path).segments;
    assert_eq!(segs.len(), 1);
    let PathSeg::CubicTo(c1, c2, end) = segs[0] else { panic!("expected a cubic, got {:?}", segs[0]) };
    assert_vec(c1, p(10.0, K));
    assert_vec(c2, p(K, 10.0));
    assert_eq!(end, p(0.0, 10.0));
    // Sweep flag 0 takes the other small arc: centre (10,10).
    let path = parse("M10 0A10 10 0 0 0 0 10");
    let PathSeg::CubicTo(c1, c2, end) = only(&path).segments[0] else { panic!("expected a cubic") };
    assert_vec(c1, p(10.0 - K, 0.0));
    assert_vec(c2, p(0.0, 10.0 - K));
    assert_eq!(end, p(0.0, 10.0));
}

#[test]
fn arc_flags_choose_the_right_arc() {
    // (large, sweep) -> centre, number of cubics, point half-way along the arc.
    let cases = [
        ("0 1", p(0.0, 0.0), 1, p(7.071_068, 7.071_068)),
        ("0 0", p(10.0, 10.0), 1, p(2.928_932, 2.928_932)),
        ("1 1", p(10.0, 10.0), 3, p(17.071_068, 17.071_068)),
        ("1 0", p(0.0, 0.0), 3, p(-7.071_068, -7.071_068)),
    ];
    for (flags, centre, count, middle) in cases {
        let path = parse(&format!("M10 0A10 10 0 {flags} 0 10"));
        let s = only(&path);
        assert_eq!(s.segments.len(), count, "flags {flags}");
        assert_eq!(s.end(), p(0.0, 10.0));
        for q in sample_path(&path, 16) {
            assert_near(q.distance(centre), 10.0, 3.0e-3);
        }
        let curves = s.curves();
        assert_vec_near(curves[count / 2].point_at(0.5), middle, 3.0e-3);
    }
}

#[test]
fn arc_flags_without_separators() {
    let reference = parse("M0 0 a 1 1 0 0 1 10 10");
    assert_eq!(parse("M0 0a1 1 0 0110 10"), reference);
    assert_eq!(parse("M0 0a1,1,0,0,1,10,10"), reference);
    assert_eq!(parse("M0 0a1 1 0 01 10 10"), reference);
    assert_eq!(parse("M0 0a1 1 0 0,110,10"), reference);
    // Two arcs in a row, the second one implicit, flags glued to the numbers.
    let twice = parse("M0 0a5 5 0 1010 0 5 5 0 1010 0");
    assert_eq!(twice, parse("M0 0 a 5 5 0 1 0 10 0 a 5 5 0 1 0 10 0"));
    assert_eq!(only(&twice).end(), p(20.0, 0.0));
}

#[test]
fn arc_radii_out_of_range_are_scaled_up() {
    // Radius 1 cannot span 10 px: it grows to 5, centre (5,0), a half turn through (5,-5).
    let path = parse("M0 0A1 1 0 0 1 10 0");
    let s = only(&path);
    assert_eq!(s.segments.len(), 2);
    assert_eq!(s.end(), p(10.0, 0.0));
    for q in sample_path(&path, 16) {
        assert_near(q.distance(p(5.0, 0.0)), 5.0, 2.0e-3);
    }
    assert_vec_near(s.segments[0].end(), p(5.0, -5.0), 1.0e-3);
    // The ratio of the radii is kept: 2:1 becomes 10:5 around (10,0).
    let path = parse("M0 0A2 1 0 0 0 20 0");
    for q in sample_path(&path, 16) {
        let (dx, dy) = ((q.x - 10.0) / 10.0, q.y / 5.0);
        assert_near(dx * dx + dy * dy, 1.0, 2.0e-3);
    }
    assert_vec_near(only(&path).segments[0].end(), p(10.0, 5.0), 1.0e-3);
}

#[test]
fn arc_degenerate_cases() {
    // A zero radius is a straight line.
    assert_eq!(only(&parse("M0 0A0 5 0 0 1 10 10")).segments, vec![line(10.0, 10.0)]);
    assert_eq!(only(&parse("M0 0A5 0 30 1 1 10 10")).segments, vec![line(10.0, 10.0)]);
    // Coincident end points omit the arc.
    assert!(parse("M5 5A3 3 0 1 1 5 5").is_empty());
    assert_eq!(only(&parse("M5 5A3 3 0 1 1 5 5L6 6")).segments, vec![line(6.0, 6.0)]);
    // Negative radii count as positive.
    assert_eq!(parse("M10 0A-10 -10 0 0 1 0 10"), parse("M10 0A10 10 0 0 1 0 10"));
    // The helper follows the same rules and never returns numbers that are not finite.
    assert_eq!(arc_to_cubics(p(0.0, 0.0), 0.0, 5.0, 0.0, false, true, p(4.0, 4.0)), vec![line(4.0, 4.0)]);
    assert!(arc_to_cubics(p(1.0, 1.0), 5.0, 5.0, 0.0, false, true, p(1.0, 1.0)).is_empty());
    assert!(arc_to_cubics(p(f32::NAN, 1.0), 5.0, 5.0, 0.0, false, true, p(1.0, 1.0)).is_empty());
    assert_eq!(arc_to_cubics(p(0.0, 0.0), f32::NAN, 5.0, 0.0, false, true, p(4.0, 4.0)), vec![line(4.0, 4.0)]);
    assert_eq!(arc_to_cubics(p(10.0, 0.0), 10.0, 10.0, 0.0, false, true, p(0.0, 10.0)), only(&parse("M10 0A10 10 0 0 1 0 10")).segments);
}

#[test]
fn arc_points_lie_on_the_ellipse() {
    // Build arcs from a known centre, radii, rotation and two angles, then check the cubics against the ellipse equation.
    let mut rng = Rng::new(0xa5c);
    for case in 0..300 {
        let centre = rng.point(-50.0, 50.0);
        let (rx, ry) = (rng.range(5.0, 60.0), rng.range(5.0, 60.0));
        let rotation_deg = rng.range(-180.0, 180.0);
        let theta1 = rng.range(-3.1, 3.1);
        let mut delta = rng.range(0.3, 5.9);
        if (delta - std::f32::consts::PI).abs() < 0.2 {
            delta += 0.4; // Keep clear of the half turn, where the large-arc flag is ambiguous.
        }
        let sweep = rng.chance(2);
        let delta = if sweep { delta } else { -delta };
        let (sin_r, cos_r) = rotation_deg.to_radians().sin_cos();
        let on_ellipse = |theta: f32| {
            let (u, v) = (rx * theta.cos(), ry * theta.sin());
            p(centre.x + cos_r * u - sin_r * v, centre.y + sin_r * u + cos_r * v)
        };
        let from = on_ellipse(theta1);
        let to = on_ellipse(theta1 + delta);
        let large = delta.abs() > std::f32::consts::PI;
        let segs = arc_to_cubics(from, rx, ry, rotation_deg, large, sweep, to);
        let path = PathData { subpaths: vec![Subpath { start: from, segments: segs.clone(), closed: false }] };

        // One cubic per quarter turn, ending exactly on the end point.
        let expected_count = (delta.abs() / std::f32::consts::FRAC_PI_2 - 1.0e-3).ceil() as usize;
        assert!(segs.len() == expected_count || segs.len() == expected_count + 1, "case {case}: {} cubics for {delta} rad", segs.len());
        assert_eq!(only(&path).end(), to, "case {case}");

        // Every sampled point satisfies the ellipse equation.
        let scale = rx.max(ry);
        for q in sample_path(&path, 12) {
            let d = q.sub(centre);
            let (u, v) = (cos_r * d.x + sin_r * d.y, -sin_r * d.x + cos_r * d.y);
            let value = (u / rx) * (u / rx) + (v / ry) * (v / ry);
            assert!((value - 1.0).abs() < 4.0e-3, "case {case}: point {q:?} gives {value}");
        }
        // The arc passes through its middle angle (so the right one of the four arcs was taken) ...
        let middle = on_ellipse(theta1 + delta * 0.5);
        let nearest = only(&path).curves().iter().map(|c| c.nearest(middle).2).fold(f32::INFINITY, f32::min);
        assert!(nearest < 2.0e-3 * scale + 1.0e-2, "case {case}: middle of the arc is {nearest} away");
        // ... and not through the opposite point of the ellipse.
        let opposite = on_ellipse(theta1 + delta * 0.5 + std::f32::consts::PI);
        let far = only(&path).curves().iter().map(|c| c.nearest(opposite).2).fold(f32::INFINITY, f32::min);
        assert!(far > 0.05 * rx.min(ry), "case {case}: the arc also passes the opposite side ({far})");
    }
}

// ---------------------------------------------------------------------------
// Printing
// ---------------------------------------------------------------------------

#[test]
fn print_is_compact_and_stable() {
    let path = parse("m 10,20 h 30 v 40 q 5 5 10 0 c 1 1 2 2 3 3 z m 1 1 l 2.50 -0.125");
    assert_eq!(path.to_svg_d(), "M10 20L40 20L40 60Q45 65 50 60C51 61 52 62 53 63ZM11 21L13.5 20.875");
    assert_eq!(PathData::new().to_svg_d(), "");
    // A move alone is not printed; a closed dot is.
    let mut dots = PathData::new();
    dots.move_to(p(1.0, 1.0)).move_to(p(2.0, 2.0)).close();
    assert_eq!(dots.to_svg_d(), "M2 2Z");
    // Rounded printing trims zeros and never writes a negative zero.
    let path = parse("M1.23456 2 L-0.001 0.5 L100.999 -7.25");
    assert_eq!(path.to_svg_d_rounded(2), "M1.23 2L0 0.5L101 -7.25");
    assert_eq!(path.to_svg_d_rounded(0), "M1 2L0 0L101 -7");
    // Numbers that are not finite (only possible in hand-built data) print as 0, so the result always parses.
    let broken = PathData { subpaths: vec![sub(p(f32::NAN, 1.0), vec![line(f32::INFINITY, -0.0)], false)] };
    assert_eq!(broken.to_svg_d(), "M0 1L0 0");
}

#[test]
fn commands_round_trip() {
    let path = parse("M0 0L10 0Q15 5 10 10C5 15 0 15 0 10ZM20 20L30 30");
    let commands = path.commands();
    assert_eq!(commands.len(), 7);
    assert_eq!(commands[0], PathCommand::MoveTo(p(0.0, 0.0)));
    assert_eq!(commands[2], PathCommand::QuadTo(p(15.0, 5.0), p(10.0, 10.0)));
    assert_eq!(commands[4], PathCommand::Close);
    assert_eq!(commands[5], PathCommand::MoveTo(p(20.0, 20.0)));
    assert_eq!(commands[6], PathCommand::LineTo(p(30.0, 30.0)));
    assert_eq!(PathData::from_commands(&commands), path);
    // A segment after Close starts a new subpath at the same start, as in SVG.
    let again = PathData::from_commands(&[PathCommand::MoveTo(p(1.0, 1.0)), PathCommand::LineTo(p(2.0, 2.0)), PathCommand::Close, PathCommand::LineTo(p(3.0, 3.0))]);
    assert_eq!(again, parse("M1 1L2 2ZL3 3"));
    // A line with nothing before it only sets the start point.
    let mut pen = PathData::new();
    pen.line_to(p(4.0, 4.0)).line_to(p(5.0, 5.0));
    assert_eq!(pen, parse("M4 4L5 5"));
}

/// Random path data text using every command, relative forms, implicit repetition and compact numbers.
fn random_d(rng: &mut Rng) -> String {
    let mut d = String::new();
    let num = |rng: &mut Rng| -> String {
        match rng.below(6) {
            0 => format!("{}", rng.below(200) as i32 - 100),
            1 => format!("{:.3}", rng.range(-100.0, 100.0)),
            2 => format!("{:e}", rng.range(-50.0, 50.0)),
            3 => format!("{}", rng.range(-1.0, 1.0)).replace("0.", "."),
            _ => format!("{}", rng.range(-300.0, 300.0)),
        }
    };
    let sep = |rng: &mut Rng| if rng.chance(3) { "," } else { " " };
    let subpaths = 1 + rng.below(3);
    for _ in 0..subpaths {
        d.push(if rng.chance(2) { 'M' } else { 'm' });
        d.push_str(&format!("{}{}{}", num(rng), sep(rng), num(rng)));
        for _ in 0..rng.below(8) {
            let cmd = b"LlHhVvCcSsQqTtAaZz"[rng.below(18)] as char;
            d.push(cmd);
            let count = match cmd.to_ascii_uppercase() {
                'Z' => 0,
                'H' | 'V' => 1,
                'L' | 'T' => 2,
                'S' | 'Q' => 4,
                'C' => 6,
                _ => 7,
            };
            let repeats = if count == 0 { 0 } else { 1 + rng.below(2) };
            for r in 0..repeats {
                for i in 0..count {
                    if i > 0 || r > 0 {
                        d.push_str(sep(rng));
                    }
                    if cmd.eq_ignore_ascii_case(&'a') && (i == 3 || i == 4) {
                        d.push(if rng.chance(2) { '1' } else { '0' });
                    } else if cmd.eq_ignore_ascii_case(&'a') && i < 2 {
                        d.push_str(&format!("{:.2}", rng.range(0.0, 80.0)));
                    } else {
                        d.push_str(&num(rng));
                    }
                }
            }
        }
    }
    d
}

#[test]
fn print_parse_is_a_fixed_point_over_random_paths() {
    let mut rng = Rng::new(0x9e37_79b9);
    let mut segments = 0;
    for case in 0..2000 {
        let d = random_d(&mut rng);
        let first = match parse_path(&d) {
            Ok(path) => path,
            Err(e) => panic!("case {case}: `{d}`: {e}"),
        };
        segments += first.subpaths.iter().map(|s| s.segments.len()).sum::<usize>();
        let printed = first.to_svg_d();
        let second = parse(&printed);
        assert_eq!(second, first, "case {case}: `{d}` printed as `{printed}`");
        assert_eq!(second.to_svg_d(), printed, "case {case}");
        // The printed form is absolute and uses only M, L, Q, C and Z.
        assert!(printed.chars().all(|c| "MLQCZ0123456789.- ".contains(c)), "case {case}: `{printed}`");
    }
    assert!(segments > 5000, "the generator produced only {segments} segments");
}

#[test]
fn print_parse_is_lossless_for_random_data() {
    let mut rng = Rng::new(77);
    for case in 0..500 {
        let mut path = PathData::new();
        for _ in 0..1 + rng.below(3) {
            path.move_to(rng.point(-1000.0, 1000.0));
            for _ in 0..1 + rng.below(6) {
                match rng.below(3) {
                    0 => path.line_to(rng.point(-1.0e-3, 1.0e-3)),
                    1 => path.quad_to(rng.point(-1.0e6, 1.0e6), rng.point(-5.0, 5.0)),
                    _ => path.cubic_to(rng.point(-100.0, 100.0), rng.point(-100.0, 100.0), rng.point(-100.0, 100.0)),
                };
            }
            if rng.chance(2) {
                path.close();
            }
        }
        assert_eq!(parse(&path.to_svg_d()), path, "case {case}");
    }
}

// ---------------------------------------------------------------------------
// Curves
// ---------------------------------------------------------------------------

#[test]
fn curve_evaluation_and_split() {
    let c = Curve::Cubic(p(0.0, 0.0), p(0.0, 100.0), p(100.0, 100.0), p(100.0, 0.0));
    assert_vec(c.point_at(0.0), p(0.0, 0.0));
    assert_vec(c.point_at(1.0), p(100.0, 0.0));
    assert_vec(c.point_at(0.5), p(50.0, 75.0));
    assert_vec(c.point_at(-3.0), p(0.0, 0.0));
    assert_vec(c.point_at(f32::NAN), p(0.0, 0.0));
    assert_vec(c.derivative_at(0.0), p(0.0, 300.0));
    assert_vec(c.derivative_at(0.5), p(150.0, 0.0));
    let q = Curve::Quad(p(0.0, 0.0), p(50.0, 100.0), p(100.0, 0.0));
    assert_vec(q.point_at(0.5), p(50.0, 50.0));
    assert_vec(q.derivative_at(1.0), p(100.0, -200.0));
    // A quadratic raised to a cubic traces the same points.
    let [a, c1, c2, b] = q.to_cubic();
    let raised = Curve::Cubic(a, c1, c2, b);
    // Both halves of a split trace the original curve.
    let mut rng = Rng::new(3);
    for curve in [c, q, raised, Curve::Line(p(1.0, 2.0), p(-7.0, 9.0))] {
        for _ in 0..50 {
            let t = rng.range(0.05, 0.95);
            let (left, right) = curve.split(t);
            assert_vec(left.end(), curve.point_at(t));
            assert_vec(right.start(), curve.point_at(t));
            for i in 0..=8 {
                let u = i as f32 / 8.0;
                assert_vec_near(left.point_at(u), curve.point_at(u * t), 2.0e-4);
                assert_vec_near(right.point_at(u), curve.point_at(t + u * (1.0 - t)), 2.0e-4);
            }
        }
        for i in 0..=8 {
            let u = i as f32 / 8.0;
            assert_vec(curve.reversed().point_at(u), curve.point_at(1.0 - u));
        }
    }
    for i in 0..=8 {
        let u = i as f32 / 8.0;
        assert_vec(raised.point_at(u), q.point_at(u));
    }
}

// ---------------------------------------------------------------------------
// Geometry: flatten, bbox, length, nearest, hit tests
// ---------------------------------------------------------------------------

/// Distance from a point to a polyline.
fn distance_to_polyline(line: &Polyline, q: Vec2) -> f32 {
    let n = line.points.len();
    let mut best = f32::INFINITY;
    let edges = if line.closed { n } else { n.saturating_sub(1) };
    for i in 0..edges {
        best = best.min(Curve::Line(line.points[i], line.points[(i + 1) % n]).nearest(q).2);
    }
    if n == 1 {
        best = line.points[0].distance(q);
    }
    best
}

/// A random closed or open path of lines, quadratics and cubics inside `-100..100`.
fn random_path(rng: &mut Rng, subpaths: usize, closed: Option<bool>) -> PathData {
    let mut path = PathData::new();
    for _ in 0..subpaths {
        path.move_to(rng.point(-100.0, 100.0));
        for _ in 0..2 + rng.below(4) {
            match rng.below(3) {
                0 => path.line_to(rng.point(-100.0, 100.0)),
                1 => path.quad_to(rng.point(-100.0, 100.0), rng.point(-100.0, 100.0)),
                _ => path.cubic_to(rng.point(-100.0, 100.0), rng.point(-100.0, 100.0), rng.point(-100.0, 100.0)),
            };
        }
        if closed.unwrap_or_else(|| rng.chance(2)) {
            path.close();
        }
    }
    path
}

const CIRCLE_100: &str = "M100 0A100 100 0 0 1 0 100A100 100 0 0 1 -100 0A100 100 0 0 1 0 -100A100 100 0 0 1 100 0Z";

#[test]
fn flatten_stays_within_tolerance() {
    // Straight segments flatten to their own points; a closed outline does not repeat its start.
    let square = parse("M0 0H10V10H0Z");
    assert_eq!(square.flatten(0.1), vec![Polyline { points: vec![p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)], closed: true }]);
    let explicit = parse("M0 0H10V10H0V0Z");
    assert_eq!(explicit.flatten(0.1), square.flatten(0.1));
    let open = parse("M0 0L5 5M1 1L2 2L3 0");
    assert_eq!(
        open.flatten(0.1),
        vec![Polyline { points: vec![p(0.0, 0.0), p(5.0, 5.0)], closed: false }, Polyline { points: vec![p(1.0, 1.0), p(2.0, 2.0), p(3.0, 0.0)], closed: false }]
    );
    assert_eq!(parse("M5 5Z").flatten(0.1), vec![Polyline { points: vec![p(5.0, 5.0)], closed: true }]);
    assert!(PathData::new().flatten(0.1).is_empty());

    let mut rng = Rng::new(11);
    for case in 0..60 {
        let path = random_path(&mut rng, 1, None);
        let mut previous = 0;
        for tolerance in [5.0, 0.5, 0.05] {
            let lines = path.flatten(tolerance);
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].closed, path.subpaths[0].closed);
            assert_eq!(lines[0].points[0], path.subpaths[0].start);
            // Every point of the curve is within the tolerance of the polyline.
            for q in sample_path(&path, 40) {
                let d = distance_to_polyline(&lines[0], q);
                assert!(d <= tolerance + 1.0e-3, "case {case}: {d} > {tolerance}");
            }
            // And every vertex of the polyline is on the curve.
            for v in &lines[0].points {
                assert!(path.nearest(*v).unwrap().distance < 2.0e-3, "case {case}");
            }
            assert!(lines[0].points.len() >= previous, "case {case}: a finer tolerance gave fewer points");
            previous = lines[0].points.len();
        }
    }
    // A coarse tolerance needs far fewer points than a fine one, and a bad tolerance still works.
    let circle = parse(CIRCLE_100);
    let coarse = circle.flatten(5.0)[0].points.len();
    let fine = circle.flatten(0.01)[0].points.len();
    assert!(coarse <= 16 && fine >= 64 && fine <= 1024, "coarse {coarse}, fine {fine}");
    assert_eq!(circle.flatten(f32::NAN), circle.flatten(vector::DEFAULT_FLATTEN_TOLERANCE));
    assert_eq!(circle.flatten(-1.0), circle.flatten(vector::DEFAULT_FLATTEN_TOLERANCE));
}

#[test]
fn bbox_is_exact_for_known_curves() {
    // The hull of this cubic reaches y = 100, the curve only y = 75.
    assert_rect(parse("M0 0C0 100 100 100 100 0").bbox().unwrap(), p(0.0, 0.0), p(100.0, 75.0), 1.0e-4);
    // Quadratic arch: the control point is at y = 100, the apex at y = 50.
    assert_rect(parse("M0 0Q50 100 100 0").bbox().unwrap(), p(0.0, 0.0), p(100.0, 50.0), 1.0e-4);
    // x(t) of this cubic overshoots to 35.579 at t = 0.267 before coming back to 20; y is monotonic.
    assert_rect(parse("M0 0C100 0 -50 50 20 60").bbox().unwrap(), p(0.0, 0.0), p(35.579, 60.0), 2.0e-3);
    // A loop: extrema on both axes lie between the end points.
    assert_rect(parse("M0 0C150 100 -50 100 100 0").bbox().unwrap(), p(0.0, 0.0), p(100.0, 75.0), 1.0e-4);
    // Lines, a closed dot, several subpaths.
    assert_rect(parse("M3 4L-1 9").bbox().unwrap(), p(-1.0, 4.0), p(3.0, 9.0), 0.0);
    assert_rect(parse("M5 6Z").bbox().unwrap(), p(5.0, 6.0), p(5.0, 6.0), 0.0);
    assert_rect(parse("M0 0L1 1M10 10L12 15").bbox().unwrap(), p(0.0, 0.0), p(12.0, 15.0), 0.0);
    // A circle drawn with four arcs.
    assert_rect(parse(CIRCLE_100).bbox().unwrap(), p(-100.0, -100.0), p(100.0, 100.0), 1.0e-3);
    // Nothing drawn, nothing to bound.
    assert_eq!(PathData::new().bbox(), None);
    assert_eq!(parse("M5 5").bbox(), None);
}

#[test]
fn bbox_is_tight_over_random_curves() {
    let mut rng = Rng::new(1234);
    for case in 0..300 {
        let path = { let n = 1 + rng.below(2); random_path(&mut rng, n, None) };
        let bbox = path.bbox().unwrap();
        let samples = sample_path(&path, 400);
        let (mut min, mut max) = (samples[0], samples[0]);
        for q in &samples {
            assert!(q.x >= bbox.min.x - 1.0e-3 && q.x <= bbox.max.x + 1.0e-3 && q.y >= bbox.min.y - 1.0e-3 && q.y <= bbox.max.y + 1.0e-3, "case {case}: {q:?} outside {bbox:?}");
            min = p(min.x.min(q.x), min.y.min(q.y));
            max = p(max.x.max(q.x), max.y.max(q.y));
        }
        // The box touches the curve on all four sides (dense sampling comes within a hair of each extremum).
        assert_rect(bbox, min, max, 0.02);
        // It never exceeds the box of the control points.
        for s in &path.subpaths {
            for c in s.curves() {
                let (exact, hull) = (c.bbox(), c.hull_bbox());
                assert!(exact.min.x >= hull.min.x && exact.min.y >= hull.min.y && exact.max.x <= hull.max.x && exact.max.y <= hull.max.y);
            }
        }
    }
}

#[test]
fn length_of_known_curves() {
    assert_near(parse("M0 0L3 4").length(), 5.0, 1.0e-5);
    // The closing line counts.
    assert_near(parse("M0 0H10V10H0Z").length(), 40.0, 1.0e-4);
    assert_near(parse("M0 0H10V10H0").length(), 30.0, 1.0e-4);
    // y = x^2 / 2 for x in 0..2: sqrt(5) + asinh(2) / 2.
    let parabola = parse("M0 0Q1 0 2 2");
    assert_near(parabola.length(), 2.957_885_7, 2.0e-5);
    // The same curve raised to a cubic has the same length.
    let [a, c1, c2, b] = Curve::Quad(p(0.0, 0.0), p(1.0, 0.0), p(2.0, 2.0)).to_cubic();
    assert_near(Curve::Cubic(a, c1, c2, b).length(), 2.957_885_7, 2.0e-5);
    // Four cubic arcs are a circle to within 0.03 %.
    assert_near(parse(CIRCLE_100).length(), std::f32::consts::TAU * 100.0, 0.2);
    assert_eq!(PathData::new().length(), 0.0);
    // Length is the limit of the flattened polyline.
    let mut rng = Rng::new(5);
    for _ in 0..40 {
        let path = random_path(&mut rng, 1, Some(false));
        let fine: f32 = path.flatten(1.0e-3)[0].points.windows(2).map(|w| w[0].distance(w[1])).sum();
        assert_near(path.length(), fine, 2.0e-3 * fine.max(1.0));
    }
}

#[test]
fn point_at_and_point_at_length() {
    let square = parse("M0 0H10V10H0Z");
    assert_vec(square.point_at(0, 1, 0.5).unwrap(), p(10.0, 5.0));
    // Segment 3 is the closing line.
    assert_vec(square.point_at(0, 3, 0.25).unwrap(), p(0.0, 7.5));
    assert_eq!(square.point_at(0, 4, 0.5), None);
    assert_eq!(square.point_at(1, 0, 0.5), None);
    assert_vec(square.point_at_length(0.0).unwrap(), p(0.0, 0.0));
    assert_vec(square.point_at_length(15.0).unwrap(), p(10.0, 5.0));
    assert_vec(square.point_at_length(35.0).unwrap(), p(0.0, 5.0));
    assert_vec(square.point_at_length(1000.0).unwrap(), p(0.0, 0.0));
    assert_vec(square.point_at_length(-5.0).unwrap(), p(0.0, 0.0));
    assert_vec(square.point_at_length(f32::NAN).unwrap(), p(0.0, 0.0));
    assert_eq!(PathData::new().point_at_length(1.0), None);
    // On a curve the point splits the length as asked.
    let arch = parse("M0 0C0 100 100 100 100 0");
    let total = arch.length();
    for fraction in [0.1, 0.25, 0.5, 0.8] {
        let q = arch.point_at_length(total * fraction).unwrap();
        let hit = arch.nearest(q).unwrap();
        assert!(hit.distance < 1.0e-3);
        let travelled = arch.subpaths[0].curve(0).unwrap().split(hit.t).0.length();
        assert_near(travelled, total * fraction, 2.0e-2);
    }
    assert_vec_near(arch.point_at_length(total * 0.5).unwrap(), p(50.0, 75.0), 1.0e-2);
}

#[test]
fn nearest_point_on_path() {
    let path = parse("M0 0L10 0L10 10");
    let hit = path.nearest(p(4.0, 3.0)).unwrap();
    assert_eq!((hit.subpath, hit.segment), (0, 0));
    assert_near(hit.t, 0.4, 1.0e-5);
    assert_vec(hit.point, p(4.0, 0.0));
    assert_near(hit.distance, 3.0, 1.0e-5);
    let hit = path.nearest(p(20.0, 20.0)).unwrap();
    assert_eq!((hit.segment, hit.t), (1, 1.0));
    assert_near(hit.distance, 200.0f32.sqrt(), 1.0e-4);
    // The closing line of a closed subpath is the last segment.
    let triangle = parse("M0 0L10 0L10 10Z");
    let hit = triangle.nearest(p(4.0, 6.0)).unwrap();
    assert_eq!(hit.segment, 2);
    assert_vec(hit.point, p(5.0, 5.0));
    // A circle: the nearest point is the radial projection.
    let circle = parse(CIRCLE_100);
    let hit = circle.nearest(p(200.0, 200.0)).unwrap();
    assert_vec_near(hit.point, p(70.710_68, 70.710_68), 0.05);
    assert_near(hit.distance, 182.842_71, 0.05);
    assert_eq!(hit.segment, 0);
    let hit = circle.nearest(p(-3.0, -60.0)).unwrap();
    assert_near(hit.distance, 100.0 - (9.0f32 + 3600.0).sqrt(), 0.05);
    assert_eq!(hit.segment, 2);
    // Several subpaths.
    let two = parse("M0 0L10 0M0 50Q5 60 10 50");
    assert_eq!(two.nearest(p(5.0, 56.0)).unwrap().subpath, 1);
    assert_vec_near(two.nearest(p(5.0, 56.0)).unwrap().point, p(5.0, 55.0), 1.0e-3);
    // Nothing to be near to.
    assert_eq!(PathData::new().nearest(p(0.0, 0.0)), None);
    assert_eq!(path.nearest(p(f32::NAN, 0.0)), None);
    assert!(path.nearest_within(p(4.0, 3.0), 2.9).is_none() && path.nearest_within(p(4.0, 3.0), 3.1).is_some());

    // Against brute force over random paths, and the hit addresses the point it reports.
    let mut rng = Rng::new(99);
    for case in 0..200 {
        let path = { let n = 1 + rng.below(2); random_path(&mut rng, n, None) };
        let q = rng.point(-150.0, 150.0);
        let hit = path.nearest(q).unwrap();
        let brute = sample_path(&path, 2000).iter().map(|s| s.distance(q)).fold(f32::INFINITY, f32::min);
        assert!(hit.distance <= brute + 1.0e-3, "case {case}: {} is farther than a sampled point at {brute}", hit.distance);
        assert!(hit.distance >= brute - 0.05, "case {case}: {} is closer than any sampled point ({brute})", hit.distance);
        assert_vec_near(path.point_at(hit.subpath, hit.segment, hit.t).unwrap(), hit.point, 1.0e-4);
        assert_near(hit.point.distance(q), hit.distance, 1.0e-4);
    }
}

#[test]
fn fill_hit_test_on_a_path_with_a_hole() {
    // Outer square and inner square drawn in the same direction.
    let same = parse("M0 0H100V100H0Z M25 25H75V75H25Z");
    // Inner square drawn the other way round.
    let opposite = parse("M0 0H100V100H0Z M25 25V75H75V25Z");
    let ring = p(10.0, 50.0);
    let hole = p(50.0, 50.0);
    let outside = p(150.0, 50.0);
    assert_eq!(same.winding(ring).abs(), 1);
    assert_eq!(same.winding(hole).abs(), 2);
    assert_eq!(opposite.winding(hole), 0);
    for path in [&same, &opposite] {
        for rule in [FillRule::NonZero, FillRule::EvenOdd] {
            assert!(path.hit_fill(ring, rule));
            assert!(!path.hit_fill(outside, rule));
            assert!(!path.hit_fill(p(-1.0, 50.0), rule) && !path.hit_fill(p(50.0, 101.0), rule) && !path.hit_fill(p(50.0, -1.0), rule));
        }
    }
    // The two rules differ exactly where the winding number is even and not zero.
    assert!(same.hit_fill(hole, FillRule::NonZero));
    assert!(!same.hit_fill(hole, FillRule::EvenOdd));
    assert!(!opposite.hit_fill(hole, FillRule::NonZero));
    assert!(!opposite.hit_fill(hole, FillRule::EvenOdd));

    // The same with curves: a ring made of two circles of radius 100 and 40.
    let inner = "M40 0A40 40 0 0 1 0 40A40 40 0 0 1 -40 0A40 40 0 0 1 0 -40A40 40 0 0 1 40 0Z";
    let inner_reversed = "M40 0A40 40 0 0 0 0 -40A40 40 0 0 0 -40 0A40 40 0 0 0 0 40A40 40 0 0 0 40 0Z";
    let donut_same = parse(&format!("{CIRCLE_100}{inner}"));
    let donut_opposite = parse(&format!("{CIRCLE_100}{inner_reversed}"));
    for angle_step in 0..24 {
        let (s, c) = (angle_step as f32 * 0.2618).sin_cos();
        let in_hole = p(c * 39.5, s * 39.5);
        let in_ring = p(c * 70.0, s * 70.0);
        let just_in = p(c * 99.5, s * 99.5);
        let just_out = p(c * 100.5, s * 100.5);
        for path in [&donut_same, &donut_opposite] {
            for rule in [FillRule::NonZero, FillRule::EvenOdd] {
                assert!(path.hit_fill(in_ring, rule) && path.hit_fill(just_in, rule), "step {angle_step}");
                assert!(!path.hit_fill(just_out, rule), "step {angle_step}");
            }
        }
        assert!(donut_same.hit_fill(in_hole, FillRule::NonZero) && !donut_same.hit_fill(in_hole, FillRule::EvenOdd), "step {angle_step}");
        assert!(!donut_opposite.hit_fill(in_hole, FillRule::NonZero) && !donut_opposite.hit_fill(in_hole, FillRule::EvenOdd), "step {angle_step}");
        assert!(donut_same.hit_fill(p(c * 40.5, s * 40.5), FillRule::EvenOdd), "step {angle_step}");
    }

    // An open subpath is filled as if it were closed.
    let open = parse("M0 0L10 0L10 10");
    assert!(open.hit_fill(p(8.0, 2.0), FillRule::NonZero) && !open.hit_fill(p(2.0, 8.0), FillRule::NonZero));
    // A figure of eight: both lobes are filled under both rules, with opposite winding.
    let eight = parse("M0 0L10 10L10 0L0 10Z");
    assert_eq!(eight.winding(p(2.0, 5.0)), -eight.winding(p(8.0, 5.0)));
    assert!(eight.hit_fill(p(2.0, 5.0), FillRule::EvenOdd) && eight.hit_fill(p(8.0, 5.0), FillRule::NonZero));
    assert!(!eight.hit_fill(p(5.0, 2.0), FillRule::NonZero));
    // Nothing is inside an empty path or at a point that is not a number.
    assert!(!PathData::new().hit_fill(p(0.0, 0.0), FillRule::NonZero));
    assert!(!same.hit_fill(p(f32::NAN, 5.0), FillRule::NonZero));
}

#[test]
fn fill_hit_test_agrees_with_a_fine_polygon() {
    use creative::geom2d::Polygon2;
    let mut rng = Rng::new(4242);
    let mut inside = 0;
    for case in 0..80 {
        let path = random_path(&mut rng, 1, Some(true));
        let polygon = Polygon2::new(path.flatten(0.002)[0].points.clone());
        for _ in 0..60 {
            let q = rng.point(-110.0, 110.0);
            if path.nearest(q).unwrap().distance < 0.05 {
                continue; // Too close to the outline to compare with an approximation.
            }
            let expected = polygon.contains_point(q);
            assert_eq!(path.hit_fill(q, FillRule::EvenOdd), expected, "case {case}: {q:?} in {}", path.to_svg_d());
            if expected {
                assert!(path.hit_fill(q, FillRule::NonZero), "case {case}");
                inside += 1;
            }
        }
    }
    assert!(inside > 300, "only {inside} points fell inside");
}

#[test]
fn stroke_hit_test() {
    let path = parse("M0 0L100 0");
    assert!(path.hit_stroke(p(50.0, 2.9), 3.0));
    assert!(!path.hit_stroke(p(50.0, 3.1), 3.0));
    // Round caps: just past the end, within the half width.
    assert!(path.hit_stroke(p(102.0, 0.0), 3.0) && !path.hit_stroke(p(102.5, 2.5), 3.0));
    assert!(path.hit_stroke(p(40.0, 0.0), 0.0));
    assert!(!path.hit_stroke(p(50.0, 1.0), f32::NAN) && !path.hit_stroke(p(50.0, 1.0), -1.0));
    let circle = parse(CIRCLE_100);
    assert!(circle.hit_stroke(p(0.0, 98.0), 2.5) && circle.hit_stroke(p(72.0, 72.0), 2.5));
    assert!(!circle.hit_stroke(p(0.0, 0.0), 2.5) && !circle.hit_stroke(p(0.0, 95.0), 2.5));
    assert!(!PathData::new().hit_stroke(p(0.0, 0.0), 5.0));
}

// ---------------------------------------------------------------------------
// Affine transforms
// ---------------------------------------------------------------------------

fn assert_affine(actual: Affine2, expected: Affine2, tolerance: f32) {
    let (a, e) = ([actual.a, actual.b, actual.c, actual.d, actual.e, actual.f], [expected.a, expected.b, expected.c, expected.d, expected.e, expected.f]);
    for i in 0..6 {
        assert!((a[i] - e[i]).abs() <= tolerance, "expected {expected:?}, got {actual:?}");
    }
}

fn random_affine(rng: &mut Rng) -> Affine2 {
    Affine2::scale(rng.range(0.3, 3.0), rng.range(0.3, 3.0) * if rng.chance(4) { -1.0 } else { 1.0 })
        .then(&Affine2::rotate(rng.range(-3.0, 3.0)))
        .then(&Affine2::skew_x(rng.range(-0.5, 0.5)))
        .then(&Affine2::translate(rng.range(-50.0, 50.0), rng.range(-50.0, 50.0)))
}

#[test]
fn affine_basics() {
    assert_eq!(Affine2::default(), Affine2::IDENTITY);
    assert!(Affine2::identity().is_identity());
    assert_eq!(Affine2::IDENTITY.apply(p(3.0, -4.0)), p(3.0, -4.0));
    assert_eq!(Affine2::translate(5.0, -2.0).apply(p(1.0, 1.0)), p(6.0, -1.0));
    assert_eq!(Affine2::scale(2.0, 3.0).apply(p(1.0, 1.0)), p(2.0, 3.0));
    // matrix(a b c d e f): x' = a x + c y + e, y' = b x + d y + f.
    assert_eq!(Affine2::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0).apply(p(10.0, 100.0)), p(315.0, 426.0));
    assert_eq!(Affine2::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0).apply_vector(p(10.0, 100.0)), p(310.0, 420.0));
    // A positive angle turns +X towards +Y.
    assert_vec(Affine2::rotate(std::f32::consts::FRAC_PI_2).apply(p(1.0, 0.0)), p(0.0, 1.0));
    assert_vec(Affine2::rotate(std::f32::consts::FRAC_PI_6).apply(p(2.0, 0.0)), p(3.0f32.sqrt(), 1.0));
    // Quarter turns in degrees are exact.
    assert_eq!(Affine2::rotate_deg(90.0).apply(p(3.0, 1.0)), p(-1.0, 3.0));
    assert_eq!(Affine2::rotate_deg(180.0).apply(p(3.0, 1.0)), p(-3.0, -1.0));
    assert_eq!(Affine2::rotate_deg(-90.0).apply(p(3.0, 1.0)), p(1.0, -3.0));
    assert_eq!(Affine2::rotate_deg(720.0), Affine2::IDENTITY);
    assert_affine(Affine2::rotate_deg(30.0), Affine2::rotate(std::f32::consts::FRAC_PI_6), 1.0e-6);
    // About a point: the point stays.
    assert_vec(Affine2::rotate_about(1.0, p(7.0, -3.0)).apply(p(7.0, -3.0)), p(7.0, -3.0));
    assert_vec(Affine2::rotate_about(std::f32::consts::PI, p(10.0, 10.0)).apply(p(12.0, 11.0)), p(8.0, 9.0));
    assert_eq!(Affine2::rotate_deg_about(90.0, p(10.0, 10.0)).apply(p(12.0, 10.0)), p(10.0, 12.0));
    assert_eq!(Affine2::scale_about(2.0, 3.0, p(10.0, 10.0)).apply(p(10.0, 10.0)), p(10.0, 10.0));
    assert_eq!(Affine2::scale_about(2.0, 3.0, p(10.0, 10.0)).apply(p(11.0, 12.0)), p(12.0, 16.0));
    // Skews.
    assert_vec(Affine2::skew_x(std::f32::consts::FRAC_PI_4).apply(p(0.0, 2.0)), p(2.0, 2.0));
    assert_vec(Affine2::skew_y(std::f32::consts::FRAC_PI_4).apply(p(2.0, 0.0)), p(2.0, 2.0));
    // Order: `then` applies the receiver first, `multiply` applies the argument first.
    let scale_then_move = Affine2::scale(2.0, 2.0).then(&Affine2::translate(10.0, 0.0));
    assert_eq!(scale_then_move.apply(p(1.0, 1.0)), p(12.0, 2.0));
    let move_then_scale = Affine2::scale(2.0, 2.0).multiply(&Affine2::translate(10.0, 0.0));
    assert_eq!(move_then_scale.apply(p(1.0, 1.0)), p(22.0, 2.0));
    // Determinant and mean scale.
    assert_eq!(Affine2::scale(2.0, -8.0).determinant(), -16.0);
    assert_eq!(Affine2::scale(2.0, -8.0).mean_scale(), 4.0);
    assert_near(Affine2::rotate(0.7).determinant(), 1.0, 1.0e-6);
    // Rectangles.
    let r = Rect2::from_points(p(0.0, 0.0), p(2.0, 1.0));
    assert_eq!(Affine2::rotate_deg(90.0).apply_rect(r), Rect2::from_points(p(-1.0, 0.0), p(0.0, 2.0)));
}

#[test]
fn affine_composition_and_inverse() {
    let mut rng = Rng::new(31337);
    for case in 0..500 {
        let (m, n) = (random_affine(&mut rng), random_affine(&mut rng));
        let q = rng.point(-100.0, 100.0);
        // Composition agrees with applying one after the other.
        assert_vec_near(m.then(&n).apply(q), n.apply(m.apply(q)), 2.0e-2);
        assert_vec_near(m.multiply(&n).apply(q), m.apply(n.apply(q)), 2.0e-2);
        // The inverse undoes the transform, on both sides.
        let inverse = m.invert().unwrap_or_else(|| panic!("case {case}: {m:?} has no inverse"));
        assert_vec_near(inverse.apply(m.apply(q)), q, 2.0e-2);
        assert_vec_near(m.apply(inverse.apply(q)), q, 2.0e-2);
        assert_affine(m.then(&inverse), Affine2::IDENTITY, 2.0e-3);
        assert_affine(inverse.then(&m), Affine2::IDENTITY, 2.0e-3);
        assert_near(inverse.determinant() * m.determinant(), 1.0, 1.0e-3);
    }
    assert_eq!(Affine2::translate(3.0, 4.0).invert(), Some(Affine2::translate(-3.0, -4.0)));
    assert_eq!(Affine2::scale(2.0, 4.0).invert(), Some(Affine2::scale(0.5, 0.25)));
    // No inverse: flattened plane or numbers that are not finite.
    assert_eq!(Affine2::scale(0.0, 1.0).invert(), None);
    assert_eq!(Affine2::new(1.0, 2.0, 2.0, 4.0, 0.0, 0.0).invert(), None);
    assert_eq!(Affine2::translate(f32::NAN, 0.0).invert(), None);
    assert!(!Affine2::scale(f32::INFINITY, 1.0).is_finite());
}

#[test]
fn affine_rect_to_rect() {
    let from = Rect2::from_points(p(10.0, 20.0), p(30.0, 60.0));
    let to = Rect2::from_points(p(-5.0, 0.0), p(5.0, 10.0));
    let m = Affine2::rect_to_rect(from, to);
    assert_vec(m.apply(from.min), to.min);
    assert_vec(m.apply(from.max), to.max);
    assert_vec(m.apply(p(20.0, 40.0)), p(0.0, 5.0));
    // Flipped on X: the left edge lands on the right edge of the target.
    let m = Affine2::rect_to_rect_flipped(from, to, true, false);
    assert_vec(m.apply(from.min), p(5.0, 0.0));
    assert_vec(m.apply(from.max), p(-5.0, 10.0));
    let m = Affine2::rect_to_rect_flipped(from, to, true, true);
    assert_vec(m.apply(from.min), to.max);
    assert_vec(m.apply(from.max), to.min);
    // A source without width keeps its scale on that axis and moves to the target's minimum.
    let flat = Rect2::from_points(p(10.0, 20.0), p(10.0, 60.0));
    let m = Affine2::rect_to_rect(flat, to);
    assert_eq!((m.a, m.d), (1.0, 0.25));
    assert_vec(m.apply(p(10.0, 20.0)), p(-5.0, 0.0));
    assert!(m.is_finite());
}

#[test]
fn path_transforms_and_their_inverses() {
    let mut square = parse("M0 0H10V20H0Z");
    assert!(square.translate(p(5.0, -5.0)));
    assert_eq!(square, parse("M5 -5H15V15H5Z"));
    assert!(square.scale_about(2.0, 0.5, p(5.0, -5.0)));
    assert_eq!(square, parse("M5 -5H25V5H5Z"));
    // A quarter turn about the corner (5,-5): clockwise on screen.
    assert!(square.transform(&Affine2::rotate_deg_about(90.0, p(5.0, -5.0))));
    assert_eq!(square, parse("M5 -5V15H-5V-5Z"));
    assert!(square.rotate_about(std::f32::consts::PI, p(0.0, 0.0)));
    assert_rect(square.bbox().unwrap(), p(-5.0, -15.0), p(5.0, 5.0), 1.0e-4);
    // The structure is kept: kinds of segments, closed flags.
    let path = parse("M0 0L10 0Q15 5 10 10C5 15 0 15 0 10ZM20 20L30 30");
    let moved = path.transformed(&Affine2::translate(1.0, 2.0)).unwrap();
    assert_eq!(moved.to_svg_d(), "M1 2L11 2Q16 7 11 12C6 17 1 17 1 12ZM21 22L31 32");

    let mut rng = Rng::new(808);
    for case in 0..200 {
        let path = { let n = 1 + rng.below(2); random_path(&mut rng, n, None) };
        let m = random_affine(&mut rng);
        let there = path.transformed(&m).unwrap();
        // Transforming the path is transforming its points: curves are affine invariant.
        let (before, after) = (sample_path(&path, 5), sample_path(&there, 5));
        assert_eq!(before.len(), after.len());
        for (b, a) in before.iter().zip(&after) {
            assert_vec_near(*a, m.apply(*b), 5.0e-3);
        }
        // And back again.
        let back = there.transformed(&m.invert().unwrap()).unwrap();
        for (b, a) in before.iter().zip(sample_path(&back, 5)) {
            assert_vec_near(a, *b, 2.0e-2);
        }
        assert_near(there.length(), sample_length(&there), 0.05 * there.length().max(1.0));
        let _ = case;
    }

    // A transform that would leave numbers that are not finite changes nothing.
    let mut path = parse("M0 0L10 10");
    let before = path.clone();
    assert!(!path.transform(&Affine2::scale(f32::NAN, 1.0)));
    assert!(!path.transform(&Affine2::scale(f32::MAX, f32::MAX)));
    assert!(!path.translate(p(f32::INFINITY, 0.0)));
    assert_eq!(path, before);
}

/// Length measured on a fine flattening.
fn sample_length(path: &PathData) -> f32 {
    path.flatten(1.0e-3).iter().map(|l| {
        let open: f32 = l.points.windows(2).map(|w| w[0].distance(w[1])).sum();
        open + if l.closed && l.points.len() > 1 { l.points[l.points.len() - 1].distance(l.points[0]) } else { 0.0 }
    }).sum()
}

#[test]
fn fit_to_rect_matches_the_target() {
    let mut circle = parse(CIRCLE_100);
    let target = Rect2::from_points(p(10.0, 20.0), p(110.0, 40.0));
    let m = circle.fit_to_rect(target).unwrap();
    assert_rect(circle.bbox().unwrap(), target.min, target.max, 1.0e-3);
    assert_near(m.a, 0.5, 1.0e-5);
    assert_near(m.d, 0.1, 1.0e-5);
    // It is still an ellipse around the centre of the target.
    for q in sample_path(&circle, 8) {
        let (dx, dy) = ((q.x - 60.0) / 50.0, (q.y - 30.0) / 10.0);
        assert_near(dx * dx + dy * dy, 1.0, 2.0e-3);
    }

    let mut rng = Rng::new(2718);
    for case in 0..200 {
        let mut path = { let n = 1 + rng.below(2); random_path(&mut rng, n, None) };
        let (a, b) = (rng.point(-500.0, 500.0), rng.point(-500.0, 500.0));
        if (a.x - b.x).abs() < 1.0 || (a.y - b.y).abs() < 1.0 {
            continue;
        }
        let target = Rect2::from_points(a, b);
        // The corners may be given in any order.
        assert!(path.fit_to_rect(Rect2 { min: b, max: a }).is_some(), "case {case}");
        assert_rect(path.bbox().unwrap(), target.min, target.max, 2.0e-2);
    }

    // A horizontal line has no height to stretch: it keeps its shape and moves to the top of the target.
    let mut flat = parse("M0 5L10 5");
    flat.fit_to_rect(Rect2::from_points(p(100.0, 100.0), p(200.0, 150.0))).unwrap();
    assert_eq!(flat, parse("M100 100L200 100"));
    // Nothing to fit, or a target that is not finite.
    assert_eq!(PathData::new().fit_to_rect(target), None);
    let mut path = parse("M0 0L10 10");
    assert_eq!(path.fit_to_rect(Rect2 { min: p(0.0, 0.0), max: p(f32::NAN, 1.0) }), None);
    assert_eq!(path, parse("M0 0L10 10"));
}

// ---------------------------------------------------------------------------
// Node editing
// ---------------------------------------------------------------------------

fn nodes_of(d: &str) -> NodePath {
    parse(d).node_path(0).unwrap()
}

fn node(anchor: Vec2, handle_in: Option<Vec2>, handle_out: Option<Vec2>, kind: NodeKind) -> PathNode {
    PathNode { anchor, handle_in, handle_out, kind }
}

fn path_of(nodes: &NodePath) -> PathData {
    PathData { subpaths: vec![nodes.to_subpath()] }
}

/// Largest distance from points sampled on `a` to the outline of `b`.
fn deviation(a: &PathData, b: &PathData) -> f32 {
    sample_path(a, 24).iter().map(|q| b.nearest(*q).map_or(f32::INFINITY, |h| h.distance)).fold(0.0, f32::max)
}

#[track_caller]
fn assert_same_outline(a: &PathData, b: &PathData, tolerance: f32) {
    let (ab, ba) = (deviation(a, b), deviation(b, a));
    assert!(ab <= tolerance && ba <= tolerance, "outlines differ by {ab} / {ba}:\n  {}\n  {}", a.to_svg_d(), b.to_svg_d());
}

/// The handles of a node are on one line through the anchor, on opposite sides.
#[track_caller]
fn assert_collinear(n: &PathNode) {
    let (i, o) = (n.handle_in.unwrap().sub(n.anchor), n.handle_out.unwrap().sub(n.anchor));
    let cross = i.x * o.y - i.y * o.x;
    assert!(cross.abs() <= 1.0e-3 * i.len() * o.len() && i.dot(o) < 0.0, "handles of {n:?} are not opposite on one line");
}

#[test]
fn subpath_to_nodes_and_back() {
    let path = parse("M0 0L10 0C15 0 20 5 20 10Q20 20 10 20Z");
    let nodes = path.node_path(0).unwrap();
    assert!(nodes.closed);
    assert_eq!(nodes.nodes.len(), 4);
    assert_eq!(nodes.segment_count(), 4);
    assert_eq!(nodes.nodes[0], PathNode::corner(p(0.0, 0.0)));
    assert_eq!(nodes.nodes[1], node(p(10.0, 0.0), None, Some(p(15.0, 0.0)), NodeKind::Corner));
    // The quadratic is raised to a cubic: its handles sit two thirds of the way to the control point.
    assert_eq!(nodes.nodes[2].anchor, p(20.0, 10.0));
    assert_eq!(nodes.nodes[2].handle_in, Some(p(20.0, 5.0)));
    assert_vec(nodes.nodes[2].handle_out.unwrap(), p(20.0, 16.666_666));
    assert_eq!(nodes.nodes[2].kind, NodeKind::Smooth);
    assert_eq!(nodes.nodes[3].anchor, p(10.0, 20.0));
    assert_vec(nodes.nodes[3].handle_in.unwrap(), p(16.666_666, 20.0));
    assert_eq!((nodes.nodes[3].handle_out, nodes.nodes[3].kind), (None, NodeKind::Corner));
    // Segments are numbered as in the path: 3 is the closing line.
    assert_eq!(nodes.segment(3), Some(Curve::Line(p(10.0, 20.0), p(0.0, 0.0))));
    assert_eq!(nodes.segment(0), Some(Curve::Line(p(0.0, 0.0), p(10.0, 0.0))));
    assert_eq!(nodes.segment(1), Some(Curve::Cubic(p(10.0, 0.0), p(15.0, 0.0), p(20.0, 5.0), p(20.0, 10.0))));
    assert_eq!(nodes.segment(4), None);
    assert_eq!((nodes.previous(0), nodes.next(3), nodes.next(1), nodes.next(9)), (Some(3), Some(0), Some(2), None));
    let back = path_of(&nodes);
    assert_eq!(back.subpaths[0].segments.len(), 3);
    assert!(back.subpaths[0].closed);
    assert_same_outline(&path, &back, 1.0e-3);

    // Lines and cubics come back exactly.
    let exact = parse("M0 0L10 0C15 0 20 5 20 10L5 30Z M1 1C2 2 3 3 4 1");
    for i in 0..2 {
        assert_eq!(exact.node_path(i).unwrap().to_subpath(), exact.subpaths[i]);
    }
    assert_eq!(exact.node_path(2), None);
    // A closed subpath whose last segment returns to the start gets no duplicate node there.
    let drop = parse("M0 0C10 0 10 10 0 10C-10 10 -10 0 0 0Z");
    let nodes = drop.node_path(0).unwrap();
    assert_eq!(nodes.nodes, vec![
        node(p(0.0, 0.0), Some(p(-10.0, 0.0)), Some(p(10.0, 0.0)), NodeKind::Symmetric),
        node(p(0.0, 10.0), Some(p(10.0, 10.0)), Some(p(-10.0, 10.0)), NodeKind::Symmetric),
    ]);
    assert_eq!(nodes.to_subpath(), drop.subpaths[0]);
    // An explicit closing line is left to the closed flag.
    let nodes = nodes_of("M0 0H10V10H0V0Z");
    assert_eq!(nodes.nodes.len(), 4);
    assert_eq!(path_of(&nodes), parse("M0 0H10V10H0Z"));
    // A loop of one node.
    let nodes = nodes_of("M0 0C10 0 10 10 0 0Z");
    assert_eq!(nodes.nodes, vec![node(p(0.0, 0.0), Some(p(10.0, 10.0)), Some(p(10.0, 0.0)), NodeKind::Corner)]);
    assert_eq!(nodes.segment_count(), 1);
    assert_eq!(path_of(&nodes), parse("M0 0C10 0 10 10 0 0Z"));
    // An open path: one segment fewer than nodes, no neighbours beyond the ends.
    let nodes = nodes_of("M0 0L10 0L10 10");
    assert_eq!((nodes.nodes.len(), nodes.segment_count(), nodes.closed), (3, 2, false));
    assert_eq!((nodes.previous(0), nodes.next(2)), (None, None));
    assert_eq!(NodePath::default().to_subpath(), Subpath::default());

    // Over random paths the outline survives the trip, and a second trip changes nothing.
    let mut rng = Rng::new(515);
    for _ in 0..200 {
        let path = random_path(&mut rng, 1, None);
        let once = path_of(&path.node_path(0).unwrap());
        assert_same_outline(&path, &once, 1.0e-3);
        assert_eq!(path_of(&once.node_path(0).unwrap()), once);
    }
}

#[test]
fn insert_node_keeps_the_curve() {
    // On a line: a corner without handles.
    let mut nodes = nodes_of("M0 0L10 0L10 10");
    assert_eq!(nodes.insert_node(1, 0.25), Some(2));
    assert_eq!(nodes.nodes[2], PathNode::corner(p(10.0, 2.5)));
    assert_eq!(path_of(&nodes), parse("M0 0L10 0L10 2.5L10 10"));
    // On a cubic: de Casteljau at t = 0.5.
    let mut nodes = nodes_of("M0 0C0 100 100 100 100 0");
    assert_eq!(nodes.insert_node(0, 0.5), Some(1));
    assert_eq!(nodes.nodes, vec![
        node(p(0.0, 0.0), None, Some(p(0.0, 50.0)), NodeKind::Corner),
        node(p(50.0, 75.0), Some(p(25.0, 75.0)), Some(p(75.0, 75.0)), NodeKind::Smooth),
        node(p(100.0, 0.0), Some(p(100.0, 50.0)), None, NodeKind::Corner),
    ]);
    // On the closing side of a closed path.
    let mut nodes = nodes_of("M0 0L10 0L10 10Z");
    assert_eq!(nodes.insert_node(2, 0.5), Some(3));
    assert_eq!(path_of(&nodes), parse("M0 0L10 0L10 10L5 5Z"));
    // A symmetric neighbour has its handle shortened, so it becomes smooth.
    let mut nodes = nodes_of("M0 0C10 0 10 10 0 10C-10 10 -10 0 0 0Z");
    assert_eq!(nodes.insert_node(0, 0.5), Some(1));
    assert_eq!((nodes.nodes[0].kind, nodes.nodes[2].kind), (NodeKind::Smooth, NodeKind::Smooth));
    assert_collinear(&nodes.nodes[0]);
    assert_collinear(&nodes.nodes[1]);
    // Bad input changes nothing.
    let before = nodes.clone();
    for (segment, t) in [(0, 0.0), (0, 1.0), (0, -0.5), (0, 1.5), (0, f32::NAN), (3, 0.5), (99, 0.5)] {
        assert_eq!(nodes.insert_node(segment, t), None, "segment {segment}, t {t}");
    }
    assert_eq!(nodes, before);
    assert_eq!(NodePath::default().insert_node(0, 0.5), None);

    let mut rng = Rng::new(606);
    for case in 0..300 {
        let before = random_path(&mut rng, 1, None);
        let mut nodes = before.node_path(0).unwrap();
        let count = nodes.nodes.len();
        let segment = rng.below(nodes.segment_count());
        let t = rng.range(0.02, 0.98);
        let expected = nodes.segment(segment).unwrap().point_at(t);
        let index = nodes.insert_node(segment, t).unwrap();
        assert_eq!(index, segment + 1, "case {case}");
        assert_eq!(nodes.nodes.len(), count + 1, "case {case}");
        assert_vec_near(nodes.nodes[index].anchor, expected, 1.0e-3);
        let after = path_of(&nodes);
        assert_same_outline(&before, &after, 1.0e-3);
        assert_near(after.length(), before.length(), 1.0e-3 * before.length().max(1.0));
        if nodes.nodes[index].handle_in.is_some() && nodes.nodes[index].handle_out.is_some() {
            assert_eq!(nodes.nodes[index].kind, NodeKind::Smooth);
            assert_collinear(&nodes.nodes[index]);
        }
    }
}

#[test]
fn insert_node_at_a_path_hit() {
    // The segment and parameter of a hit address the same place in the node view, quadratics and closing lines included.
    let mut rng = Rng::new(7070);
    for case in 0..200 {
        let mut path = random_path(&mut rng, 2, None);
        let before = path.clone();
        let hit = path.nearest(rng.point(-120.0, 120.0)).unwrap();
        if hit.t <= 0.01 || hit.t >= 0.99 {
            continue;
        }
        let nodes_before = path.node_path(hit.subpath).unwrap().nodes.len();
        let index = path.edit_nodes(hit.subpath, |nodes| nodes.insert_node(hit.segment, hit.t)).unwrap().unwrap();
        let nodes = path.node_path(hit.subpath).unwrap();
        assert_eq!(nodes.nodes.len(), nodes_before + 1, "case {case}");
        assert_vec_near(nodes.nodes[index].anchor, hit.point, 1.0e-3);
        assert_same_outline(&before, &path, 1.0e-3);
        assert_eq!(path.subpaths[1 - hit.subpath].segments.len(), before.subpaths[1 - hit.subpath].segments.len());
    }
}

#[test]
fn move_node_and_handles() {
    let mut nodes = nodes_of("M0 0C0 10 10 20 20 20C30 20 40 10 40 0");
    assert_eq!(nodes.nodes[1], node(p(20.0, 20.0), Some(p(10.0, 20.0)), Some(p(30.0, 20.0)), NodeKind::Symmetric));
    // Moving a node carries its handles along.
    assert!(nodes.move_node(1, p(25.0, 30.0)));
    assert_eq!(nodes.nodes[1], node(p(25.0, 30.0), Some(p(15.0, 30.0)), Some(p(35.0, 30.0)), NodeKind::Symmetric));
    assert_eq!(nodes.nodes[0].handle_out, Some(p(0.0, 10.0)));
    // Symmetric: the opposite handle mirrors the dragged one.
    assert!(nodes.move_handle(1, HandleSide::Out, p(28.0, 34.0)));
    assert_eq!(nodes.nodes[1].handle_out, Some(p(28.0, 34.0)));
    assert_eq!(nodes.nodes[1].handle_in, Some(p(22.0, 26.0)));
    assert!(nodes.move_handle(1, HandleSide::In, p(25.0, 20.0)));
    assert_eq!(nodes.nodes[1].handle_out, Some(p(25.0, 40.0)));
    // Smooth: the opposite handle turns to stay on the line and keeps its length.
    assert!(nodes.set_kind(1, NodeKind::Smooth));
    assert!(nodes.move_handle(1, HandleSide::Out, p(28.0, 34.0)));
    assert_eq!(nodes.nodes[1].handle_out, Some(p(28.0, 34.0)));
    assert_vec(nodes.nodes[1].handle_in.unwrap(), p(25.0 - 6.0, 30.0 - 8.0));
    assert_collinear(&nodes.nodes[1]);
    // Corner: the opposite handle is left alone.
    assert!(nodes.set_kind(1, NodeKind::Corner));
    let opposite = nodes.nodes[1].handle_in;
    assert!(nodes.move_handle(1, HandleSide::Out, p(40.0, 30.0)));
    assert_eq!((nodes.nodes[1].handle_in, nodes.nodes[1].handle_out), (opposite, Some(p(40.0, 30.0))));
    // Dragging a handle out of a straight side creates it.
    assert_eq!(nodes.nodes[2].handle_out, None);
    assert!(nodes.move_handle(2, HandleSide::Out, p(45.0, -5.0)));
    assert_eq!(nodes.nodes[2].handle_out, Some(p(45.0, -5.0)));
    // Dropping a handle on its anchor retracts it; on a symmetric node both go.
    assert!(nodes.move_handle(1, HandleSide::Out, p(25.0, 30.0)));
    assert_eq!((nodes.nodes[1].handle_out, nodes.nodes[1].handle_in), (None, opposite));
    assert!(nodes.retract_handle(1, HandleSide::In));
    assert_eq!(nodes.nodes[1].handle_in, None);
    let mut mirror = nodes_of("M0 0C0 10 10 20 20 20C30 20 40 10 40 0");
    assert!(mirror.move_handle(1, HandleSide::In, p(20.0, 20.0)));
    assert_eq!((mirror.nodes[1].handle_in, mirror.nodes[1].handle_out), (None, None));
    // Bad input changes nothing.
    let before = nodes.clone();
    assert!(!nodes.move_node(9, p(0.0, 0.0)) && !nodes.move_node(0, p(f32::NAN, 0.0)));
    assert!(!nodes.move_handle(9, HandleSide::In, p(0.0, 0.0)) && !nodes.move_handle(0, HandleSide::In, p(0.0, f32::INFINITY)));
    assert!(!nodes.retract_handle(9, HandleSide::In) && !nodes.set_kind(9, NodeKind::Smooth) && !nodes.delete_node(9));
    assert_eq!(nodes, before);

    // The rules hold wherever the handle is dragged.
    let mut rng = Rng::new(4);
    for _ in 0..300 {
        let anchor = rng.point(-50.0, 50.0);
        let (h_in, h_out) = (rng.point(-50.0, 50.0), rng.point(-50.0, 50.0));
        let to = rng.point(-80.0, 80.0);
        let side = if rng.chance(2) { HandleSide::In } else { HandleSide::Out };
        let read = |n: &PathNode| if side == HandleSide::In { (n.handle_in.unwrap(), n.handle_out.unwrap()) } else { (n.handle_out.unwrap(), n.handle_in.unwrap()) };
        let (_, old_opposite) = read(&node(anchor, Some(h_in), Some(h_out), NodeKind::Corner));

        let mut smooth = NodePath { nodes: vec![node(anchor, Some(h_in), Some(h_out), NodeKind::Smooth)], closed: false };
        assert!(smooth.move_handle(0, side, to));
        let (dragged, opposite) = read(&smooth.nodes[0]);
        assert_eq!(dragged, to);
        assert_collinear(&smooth.nodes[0]);
        assert_near(opposite.distance(anchor), old_opposite.distance(anchor), 1.0e-3);

        let mut symmetric = NodePath { nodes: vec![node(anchor, Some(h_in), Some(h_out), NodeKind::Symmetric)], closed: false };
        assert!(symmetric.move_handle(0, side, to));
        let (dragged, opposite) = read(&symmetric.nodes[0]);
        assert_eq!(dragged, to);
        assert_vec_near(opposite, anchor.add(anchor.sub(to)), 1.0e-4);
        assert_eq!(symmetric.nodes[0].inferred_kind(), NodeKind::Symmetric);
    }
}

#[test]
fn set_node_kind_adjusts_the_handles() {
    // Both handles: put on the line from the incoming to the outgoing handle, lengths kept.
    let corner = node(p(10.0, 10.0), Some(p(10.0, 5.0)), Some(p(14.0, 10.0)), NodeKind::Corner);
    let mut nodes = NodePath { nodes: vec![PathNode::corner(p(0.0, 0.0)), corner, PathNode::corner(p(20.0, 0.0))], closed: false };
    assert!(nodes.set_kind(1, NodeKind::Smooth));
    let n = nodes.nodes[1];
    assert_eq!(n.kind, NodeKind::Smooth);
    let dir = p(4.0, 5.0).normalized();
    assert_vec(n.handle_in.unwrap(), p(10.0, 10.0).sub(dir.scale(5.0)));
    assert_vec(n.handle_out.unwrap(), p(10.0, 10.0).add(dir.scale(4.0)));
    assert_eq!(n.inferred_kind(), NodeKind::Smooth);
    // Symmetric: the same line, both handles get the mean length.
    assert!(nodes.set_kind(1, NodeKind::Symmetric));
    let n = nodes.nodes[1];
    assert_vec(n.handle_in.unwrap(), p(10.0, 10.0).sub(dir.scale(4.5)));
    assert_vec(n.handle_out.unwrap(), p(10.0, 10.0).add(dir.scale(4.5)));
    assert_eq!(n.inferred_kind(), NodeKind::Symmetric);
    // Corner keeps the handles where they are.
    assert!(nodes.set_kind(1, NodeKind::Corner));
    assert_eq!((nodes.nodes[1].handle_in, nodes.nodes[1].handle_out, nodes.nodes[1].kind), (n.handle_in, n.handle_out, NodeKind::Corner));

    // No handles: both are created a third of the way to each neighbour, along previous -> next.
    let mut nodes = nodes_of("M0 0L10 10L20 0");
    assert!(nodes.set_kind(1, NodeKind::Smooth));
    let third = 200.0f32.sqrt() / 3.0;
    assert_vec(nodes.nodes[1].handle_in.unwrap(), p(10.0 - third, 10.0));
    assert_vec(nodes.nodes[1].handle_out.unwrap(), p(10.0 + third, 10.0));
    // The end of an open path gets only its inner handle.
    assert!(nodes.set_kind(0, NodeKind::Smooth) && nodes.set_kind(2, NodeKind::Symmetric));
    assert_eq!(nodes.nodes[0].handle_in, None);
    assert_vec(nodes.nodes[0].handle_out.unwrap(), p(10.0 / 3.0, 10.0 / 3.0));
    assert_eq!(nodes.nodes[2].handle_out, None);
    assert_vec(nodes.nodes[2].handle_in.unwrap(), p(20.0 - 10.0 / 3.0, 10.0 / 3.0));

    // One handle next to a straight side: smooth turns it to continue that side, symmetric mirrors it.
    let mut nodes = nodes_of("M0 0L10 0C15 5 20 5 20 10");
    assert_eq!(nodes.nodes[1].handle_out, Some(p(15.0, 5.0)));
    assert!(nodes.set_kind(1, NodeKind::Smooth));
    assert_eq!(nodes.nodes[1].handle_in, None);
    assert_vec(nodes.nodes[1].handle_out.unwrap(), p(10.0 + 50.0f32.sqrt(), 0.0));
    assert!(nodes.set_kind(1, NodeKind::Symmetric));
    assert_vec(nodes.nodes[1].handle_in.unwrap(), p(10.0 - 50.0f32.sqrt(), 0.0));

    // In a closed path the neighbours wrap around.
    let mut nodes = nodes_of("M0 0L10 0L10 10L0 10Z");
    assert!(nodes.set_kind(0, NodeKind::Smooth));
    let dir = p(10.0, -10.0).normalized();
    assert_vec(nodes.nodes[0].handle_in.unwrap(), p(0.0, 0.0).sub(dir.scale(10.0 / 3.0)));
    assert_vec(nodes.nodes[0].handle_out.unwrap(), dir.scale(10.0 / 3.0));
}

#[test]
fn delete_close_open_and_reverse() {
    // Deleting a node joins its neighbours, which keep their own handles.
    let mut nodes = nodes_of("M0 0L10 0L10 10L0 10Z");
    assert!(nodes.delete_node(1));
    assert_eq!(path_of(&nodes), parse("M0 0L10 10L0 10Z"));
    let mut nodes = nodes_of("M0 0C0 10 10 20 20 20C30 20 40 10 40 0");
    assert!(nodes.delete_node(1));
    assert_eq!(path_of(&nodes), parse("M0 0C0 10 40 10 40 0"));

    // Closing joins the ends with a straight side; opening drops it again.
    let mut nodes = nodes_of("M0 0L10 0L10 10");
    assert!(nodes.close());
    assert!(!nodes.close());
    assert_eq!(path_of(&nodes), parse("M0 0L10 0L10 10Z"));
    assert_eq!(nodes.segment_count(), 3);
    assert!(nodes.open());
    assert!(!nodes.open());
    assert_eq!(path_of(&nodes), parse("M0 0L10 0L10 10"));
    // Closing a path that already ends on its start merges the two end nodes.
    let mut nodes = nodes_of("M0 0C10 0 10 10 0 10C-10 10 -10 0 0 0");
    assert_eq!(nodes.nodes.len(), 3);
    assert!(nodes.close());
    assert_eq!(nodes.nodes.len(), 2);
    assert_eq!(nodes.nodes[0], node(p(0.0, 0.0), Some(p(-10.0, 0.0)), Some(p(10.0, 0.0)), NodeKind::Symmetric));
    assert_eq!(path_of(&nodes), parse("M0 0C10 0 10 10 0 10C-10 10 -10 0 0 0Z"));
    assert!(!NodePath::default().close());

    // Opening at a node keeps every side: the node becomes both ends.
    let closed = parse("M0 0L10 0C15 0 20 5 20 10L0 10Z");
    let mut nodes = closed.node_path(0).unwrap();
    assert!(nodes.open_at(2));
    assert!(!nodes.closed);
    assert_eq!(nodes.nodes.len(), 5);
    assert_eq!((nodes.nodes[0].anchor, nodes.nodes[4].anchor), (p(20.0, 10.0), p(20.0, 10.0)));
    assert_eq!(path_of(&nodes), parse("M20 10L0 10L0 0L10 0C15 0 20 5 20 10"));
    assert_same_outline(&closed, &path_of(&nodes), 1.0e-3);
    assert!(!nodes.open_at(0));
    assert!(!nodes_of("M0 0L10 0L10 10Z").open_at(3));

    // Reversing an open path: same points, travelled backwards.
    let path = parse("M0 0L10 0C15 0 20 5 20 10Q20 20 10 20");
    let mut nodes = path.node_path(0).unwrap();
    nodes.reverse();
    assert_eq!(nodes.nodes[0].anchor, p(10.0, 20.0));
    assert_eq!(path_of(&nodes).subpaths[0].segments[2], line(0.0, 0.0));
    let (forward, backward) = (sample_path(&path_of(&path.node_path(0).unwrap()), 8), sample_path(&path_of(&nodes), 8));
    for (a, b) in forward.iter().zip(backward.iter().rev()) {
        assert_vec_near(*a, *b, 1.0e-3);
    }
    nodes.reverse();
    assert_eq!(nodes, path.node_path(0).unwrap());
    // Reversing a closed path keeps its first node and flips the winding.
    let mut ring = parse("M0 0H10V10H0Z");
    let winding = ring.winding(p(5.0, 5.0));
    assert!(ring.reverse_subpath(0));
    assert_eq!(ring, parse("M0 0V10H10V0Z"));
    assert_eq!(ring.winding(p(5.0, 5.0)), -winding);
    assert!(!ring.reverse_subpath(1));
    // So reversing the inner outline of a ring turns it into a hole under the non-zero rule.
    let mut donut = parse("M0 0H100V100H0Z M25 25H75V75H25Z");
    assert!(donut.hit_fill(p(50.0, 50.0), FillRule::NonZero));
    assert!(donut.reverse_subpath(1));
    assert!(!donut.hit_fill(p(50.0, 50.0), FillRule::NonZero) && donut.hit_fill(p(10.0, 50.0), FillRule::NonZero));
}

#[test]
fn edit_nodes_on_a_path() {
    let mut path = parse("M0 0L10 0L10 10Z M50 50L60 60");
    // The closure's result comes back; the subpath is rewritten.
    assert_eq!(path.edit_nodes(0, |nodes| nodes.move_node(1, p(20.0, 0.0))), Some(true));
    assert_eq!(path, parse("M0 0L20 0L10 10Z M50 50L60 60"));
    assert_eq!(path.edit_nodes(5, |nodes| nodes.nodes.len()), None);
    // An open outline left with one node draws nothing and is removed.
    assert_eq!(path.edit_nodes(1, |nodes| nodes.delete_node(0)), Some(true));
    assert_eq!(path, parse("M0 0L20 0L10 10Z"));
    // A closed outline may shrink to one node; without nodes it is removed.
    path.edit_nodes(0, |nodes| {
        nodes.delete_node(2);
        nodes.delete_node(1);
    });
    assert_eq!(path.to_svg_d(), "M0 0Z");
    path.edit_nodes(0, |nodes| nodes.nodes.clear());
    assert!(path.subpaths.is_empty());
    assert!(!path.set_node_path(0, &NodePath::default()));
}

#[test]
fn node_hit_test() {
    let nodes = nodes_of("M0 0C0 10 10 20 20 20C30 20 40 10 40 0");
    assert_eq!(nodes.hit(p(20.5, 19.5), 2.0), Some((1, NodePart::Anchor)));
    assert_eq!(nodes.hit(p(10.5, 20.0), 2.0), Some((1, NodePart::HandleIn)));
    assert_eq!(nodes.hit(p(29.0, 21.0), 2.0), Some((1, NodePart::HandleOut)));
    assert_eq!(nodes.hit(p(0.0, 9.0), 2.0), Some((0, NodePart::HandleOut)));
    assert_eq!(nodes.hit(p(40.0, 0.0), 0.0), Some((2, NodePart::Anchor)));
    assert_eq!(nodes.hit(p(20.0, 10.0), 2.0), None);
    assert_eq!(nodes.hit(p(f32::NAN, 0.0), 2.0), None);
    assert_eq!(nodes.hit(p(0.0, 0.0), f32::NAN), None);
    // A handle lying on its anchor's neighbour: the anchor wins the tie.
    let tie = NodePath { nodes: vec![node(p(0.0, 0.0), None, Some(p(5.0, 0.0)), NodeKind::Corner), PathNode::corner(p(5.0, 0.0))], closed: false };
    assert_eq!(tie.hit(p(5.0, 0.0), 1.0), Some((1, NodePart::Anchor)));
}

// ---------------------------------------------------------------------------
// Shape constructors
// ---------------------------------------------------------------------------

fn rect2(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect2 {
    Rect2::from_points(p(x0, y0), p(x1, y1))
}

#[test]
fn shape_rectangle() {
    let sharp = PathData::rect(rect2(10.0, 20.0, 40.0, 60.0), 0.0, 0.0);
    assert_eq!(sharp, parse("M10 20L40 20L40 60L10 60Z"));
    // Corners in any order, and a radius on one axis only, give the same square-cornered outline.
    assert_eq!(PathData::rect(Rect2 { min: p(40.0, 60.0), max: p(10.0, 20.0) }, 0.0, 0.0), sharp);
    assert_eq!(PathData::rect(rect2(10.0, 20.0, 40.0, 60.0), 5.0, 0.0), sharp);
    assert_eq!(PathData::rect(rect2(10.0, 20.0, 40.0, 60.0), -3.0, f32::NAN), sharp);
    assert_near(sharp.length(), 140.0, 1.0e-4);
    assert!(sharp.hit_fill(p(25.0, 40.0), FillRule::NonZero) && !sharp.hit_fill(p(41.0, 40.0), FillRule::NonZero));

    // Rounded: four lines and four quarter ellipses, starting after the top-left corner, clockwise on screen.
    let round = PathData::rect(rect2(0.0, 0.0, 100.0, 60.0), 10.0, 10.0);
    let s = only(&round);
    assert!(s.closed && !s.has_closing_line());
    assert_eq!(s.start, p(10.0, 0.0));
    assert_eq!(s.segments.len(), 8);
    assert_eq!(s.segments[0], line(90.0, 0.0));
    let PathSeg::CubicTo(c1, c2, end) = s.segments[1] else { panic!("expected a corner cubic") };
    assert_vec(c1, p(95.522_85, 0.0));
    assert_vec(c2, p(100.0, 4.477_152));
    assert_eq!(end, p(100.0, 10.0));
    assert_eq!(s.segments[2], line(100.0, 50.0));
    assert_eq!(s.segments[4], line(10.0, 60.0));
    assert_eq!(s.segments[6], line(0.0, 10.0));
    assert_eq!(s.end(), s.start);
    assert_rect(round.bbox().unwrap(), p(0.0, 0.0), p(100.0, 60.0), 1.0e-4);
    // Each corner is a quarter circle around its centre.
    for (corner, index) in [(p(90.0, 10.0), 1), (p(90.0, 50.0), 3), (p(10.0, 50.0), 5), (p(10.0, 10.0), 7)] {
        let curve = s.curve(index).unwrap();
        for i in 0..=8 {
            assert_near(curve.point_at(i as f32 / 8.0).distance(corner), 10.0, 3.0e-3);
        }
    }
    assert_near(round.length(), 2.0 * (100.0 + 60.0) - 80.0 + std::f32::consts::TAU * 10.0, 0.02);
    // The cut corner is outside, the middle inside.
    assert!(!round.hit_fill(p(1.0, 1.0), FillRule::NonZero) && round.hit_fill(p(4.0, 4.0), FillRule::NonZero) && round.hit_fill(p(50.0, 30.0), FillRule::NonZero));
    // Elliptical corners.
    let oval = PathData::rect(rect2(0.0, 0.0, 100.0, 60.0), 20.0, 5.0);
    assert_eq!(only(&oval).start, p(20.0, 0.0));
    assert_eq!(only(&oval).segments[1].end(), p(100.0, 5.0));
    // Radii are clamped to half the sides: no straight parts are left and the outline is the inscribed ellipse.
    let pill = PathData::rect(rect2(0.0, 0.0, 100.0, 60.0), 1000.0, 1000.0);
    assert_eq!(only(&pill).segments.len(), 4);
    assert_same_outline(&pill, &PathData::ellipse(p(50.0, 30.0), 50.0, 30.0), 1.0e-3);
    // Input that is not finite gives an empty path.
    assert!(PathData::rect(Rect2 { min: p(f32::NAN, 0.0), max: p(1.0, 1.0) }, 0.0, 0.0).is_empty());
}

#[test]
fn shape_ellipse_and_circle() {
    let ellipse = PathData::ellipse(p(50.0, 40.0), 30.0, 10.0);
    let s = only(&ellipse);
    assert!(s.closed && !s.has_closing_line());
    assert_eq!(s.start, p(80.0, 40.0));
    assert_eq!(s.segments.len(), 4);
    // Clockwise on screen: right, bottom, left, top.
    let ends: Vec<Vec2> = s.segments.iter().map(PathSeg::end).collect();
    assert_eq!(ends, vec![p(50.0, 50.0), p(20.0, 40.0), p(50.0, 30.0), p(80.0, 40.0)]);
    assert_eq!(s.segments[0], cubic(80.0, 40.0 + 5.522_847_5, 50.0 + 16.568_542, 50.0, 50.0, 50.0));
    for q in sample_path(&ellipse, 32) {
        let (dx, dy) = ((q.x - 50.0) / 30.0, (q.y - 40.0) / 10.0);
        assert_near(dx * dx + dy * dy, 1.0, 1.0e-3);
    }
    assert_rect(ellipse.bbox().unwrap(), p(20.0, 30.0), p(80.0, 50.0), 1.0e-4);
    assert!(ellipse.hit_fill(p(50.0, 40.0), FillRule::EvenOdd) && !ellipse.hit_fill(p(78.0, 48.0), FillRule::EvenOdd));
    let circle = PathData::ellipse(p(0.0, 0.0), 100.0, 100.0);
    assert_near(circle.length(), std::f32::consts::TAU * 100.0, 0.2);
    assert_same_outline(&circle, &parse(CIRCLE_100), 0.05);
    // Every node of a circle is symmetric.
    assert!(circle.node_path(0).unwrap().nodes.iter().all(|n| n.kind == NodeKind::Symmetric));
    // Negative radii count as positive; numbers that are not finite give nothing.
    assert_eq!(PathData::ellipse(p(50.0, 40.0), -30.0, -10.0), ellipse);
    assert!(PathData::ellipse(p(0.0, 0.0), f32::INFINITY, 1.0).is_empty());
}

#[test]
fn shape_lines_and_polygons() {
    assert_eq!(PathData::line(p(1.0, 2.0), p(3.0, 4.0)), parse("M1 2L3 4"));
    let points = [p(0.0, 0.0), p(10.0, 0.0), p(5.0, 8.0)];
    assert_eq!(PathData::polyline(&points), parse("M0 0L10 0L5 8"));
    assert_eq!(PathData::polygon(&points), parse("M0 0L10 0L5 8Z"));
    assert!(PathData::polyline(&points[..1]).is_empty() && PathData::polygon(&[]).is_empty());
    assert!(PathData::polygon(&[p(0.0, 0.0), p(f32::NAN, 1.0), p(2.0, 2.0)]).is_empty());
    assert!(PathData::line(p(0.0, 0.0), p(f32::INFINITY, 0.0)).is_empty());
}

#[test]
fn shape_regular_polygon_and_star() {
    // A square standing on its corner: the first corner points up (Y down), then clockwise on screen.
    let diamond = PathData::regular_polygon(p(10.0, 10.0), 5.0, 4, 0.0);
    let s = only(&diamond);
    assert!(s.closed);
    assert_vec(s.start, p(10.0, 5.0));
    let ends: Vec<Vec2> = s.segments.iter().map(PathSeg::end).collect();
    assert_eq!(ends.len(), 3);
    assert_vec(ends[0], p(15.0, 10.0));
    assert_vec(ends[1], p(10.0, 15.0));
    assert_vec(ends[2], p(5.0, 10.0));
    // Turned by an eighth of a turn it is axis-aligned.
    let square = PathData::regular_polygon(p(0.0, 0.0), 2.0f32.sqrt(), 4, std::f32::consts::FRAC_PI_4);
    assert_rect(square.bbox().unwrap(), p(-1.0, -1.0), p(1.0, 1.0), 1.0e-5);
    for sides in [3usize, 5, 6, 7, 12, 100] {
        let polygon = PathData::regular_polygon(p(-3.0, 4.0), 20.0, sides, 0.3);
        let corners = &polygon.flatten(0.1)[0].points;
        assert_eq!(corners.len(), sides);
        let side = 2.0 * 20.0 * (std::f32::consts::PI / sides as f32).sin();
        for i in 0..sides {
            assert_near(corners[i].distance(p(-3.0, 4.0)), 20.0, 1.0e-4);
            assert_near(corners[i].distance(corners[(i + 1) % sides]), side, 1.0e-3);
        }
        assert_near(polygon.length(), side * sides as f32, 1.0e-2);
    }
    // Fewer than three sides is a triangle; a silly count is capped.
    assert_eq!(PathData::regular_polygon(p(0.0, 0.0), 5.0, 0, 0.0), PathData::regular_polygon(p(0.0, 0.0), 5.0, 3, 0.0));
    assert_eq!(only(&PathData::regular_polygon(p(0.0, 0.0), 5.0, usize::MAX, 0.0)).segments.len(), 1023);
    assert!(PathData::regular_polygon(p(0.0, 0.0), f32::NAN, 5, 0.0).is_empty());

    // Star: tips and notches alternate, the first tip points up.
    let star = PathData::star(p(0.0, 0.0), 10.0, 4.0, 5, 0.0);
    let corners = &star.flatten(0.1)[0].points;
    assert_eq!(corners.len(), 10);
    assert_vec(corners[0], p(0.0, -10.0));
    for (i, corner) in corners.iter().enumerate() {
        assert_near(corner.len(), if i % 2 == 0 { 10.0 } else { 4.0 }, 1.0e-4);
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        assert_vec_near(*corner, p(angle.cos(), angle.sin()).scale(corner.len()), 1.0e-4);
    }
    // The centre is inside, the gap between two tips is not.
    assert!(star.hit_fill(p(0.0, 0.0), FillRule::NonZero));
    let gap = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI / 5.0;
    assert!(!star.hit_fill(p(gap.cos() * 6.0, gap.sin() * 6.0), FillRule::NonZero));
    assert!(star.hit_fill(p(0.0, -8.0), FillRule::NonZero));
    assert_eq!(only(&PathData::star(p(0.0, 0.0), 10.0, 4.0, 0, 0.0)).segments.len(), 3);
    assert!(PathData::star(p(0.0, 0.0), 10.0, f32::NAN, 5, 0.0).is_empty());
}

// ---------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------

#[test]
fn colour_parsing() {
    assert_eq!(parse_color("none"), Some(Rgba::TRANSPARENT));
    assert_eq!(parse_color(" Transparent "), Some(Rgba { r: 0, g: 0, b: 0, a: 0 }));
    // Hex forms.
    assert_eq!(parse_color("#f80"), Some(Rgba::rgb(0xff, 0x88, 0x00)));
    assert_eq!(parse_color("#F80c"), Some(Rgba::new(0xff, 0x88, 0x00, 0xcc)));
    assert_eq!(parse_color("#22d3ee"), Some(Rgba::rgb(0x22, 0xd3, 0xee)));
    assert_eq!(parse_color("#22D3EE80"), Some(Rgba::new(0x22, 0xd3, 0xee, 0x80)));
    for bad in ["#", "#12", "#12345", "#1234567", "#123456789", "#ggg", "#12 345", "22d3ee"] {
        assert_eq!(parse_color(bad), None, "{bad}");
    }
    // Functional forms: commas or spaces, numbers or percentages, optional alpha.
    assert_eq!(parse_color("rgb(255, 0, 128)"), Some(Rgba::rgb(255, 0, 128)));
    assert_eq!(parse_color("RGB(255 0 128)"), Some(Rgba::rgb(255, 0, 128)));
    assert_eq!(parse_color("rgb(100%, 0%, 50%)"), Some(Rgba::rgb(255, 0, 128)));
    assert_eq!(parse_color("rgba(10,20,30,0.5)"), Some(Rgba::new(10, 20, 30, 128)));
    assert_eq!(parse_color("rgba(10 20 30 / 50%)"), Some(Rgba::new(10, 20, 30, 128)));
    assert_eq!(parse_color("rgb(10 20 30 / 0)"), Some(Rgba::new(10, 20, 30, 0)));
    assert_eq!(parse_color("rgba(10, 20, 30)"), Some(Rgba::rgb(10, 20, 30)));
    // Out of range values are clamped, fractions rounded.
    assert_eq!(parse_color("rgb(300, -5, 127.5)"), Some(Rgba::rgb(255, 0, 128)));
    assert_eq!(parse_color("rgba(0,0,0,7)"), Some(Rgba::BLACK));
    for bad in ["rgb()", "rgb(1,2)", "rgb(1,2,3,4,5)", "rgb(1,2,x)", "rgb(1,2,3", "rgb 1 2 3", "rgb(1,2,3) x", "rgb(nan,0,0)", "rgb(inf,0,0)"] {
        assert_eq!(parse_color(bad), None, "{bad}");
    }
    // Names, in any case.
    assert_eq!(parse_color("black"), Some(Rgba::BLACK));
    assert_eq!(parse_color("White"), Some(Rgba::WHITE));
    assert_eq!(parse_color("RED"), Some(Rgba::rgb(255, 0, 0)));
    let basic = [
        ("silver", 0xc0c0c0), ("gray", 0x808080), ("grey", 0x808080), ("maroon", 0x800000), ("purple", 0x800080), ("fuchsia", 0xff00ff),
        ("green", 0x008000), ("lime", 0x00ff00), ("olive", 0x808000), ("yellow", 0xffff00), ("navy", 0x000080), ("blue", 0x0000ff),
        ("teal", 0x008080), ("aqua", 0x00ffff), ("orange", 0xffa500), ("cyan", 0x00ffff), ("magenta", 0xff00ff), ("pink", 0xffc0cb),
        ("brown", 0xa52a2a), ("gold", 0xffd700), ("rebeccapurple", 0x663399), ("cornflowerblue", 0x6495ed), ("tomato", 0xff6347),
    ];
    for (name, rgb) in basic {
        assert_eq!(parse_color(name), Some(Rgba::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)), "{name}");
    }
    for bad in ["", "   ", "currentColor", "url(#grad)", "blu", "redd", "caf\u{e9}", "#\u{e9}\u{e9}"] {
        assert_eq!(parse_color(bad), None, "{bad:?}");
    }
}

#[test]
fn colour_helpers() {
    assert_eq!(Rgba::rgb(0x22, 0xd3, 0xee).to_hex(), "#22d3ee");
    assert_eq!(Rgba::new(0x22, 0xd3, 0xee, 0x80).to_hex(), "#22d3ee80");
    assert_eq!(Rgba::TRANSPARENT.to_hex(), "#00000000");
    assert_eq!(Rgba::WHITE.to_f32(), [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(Rgba::new(255, 0, 51, 0).to_f32(), [1.0, 0.0, 0.2, 0.0]);
    assert!(Rgba::TRANSPARENT.is_transparent() && !Rgba::BLACK.is_transparent());
    assert_eq!(Rgba::rgb(1, 2, 3).with_opacity(0.5), Rgba::new(1, 2, 3, 128));
    assert_eq!(Rgba::new(1, 2, 3, 100).with_opacity(2.0), Rgba::new(1, 2, 3, 100));
    assert_eq!(Rgba::new(1, 2, 3, 100).with_opacity(-1.0), Rgba::new(1, 2, 3, 0));
    assert_eq!(Rgba::new(1, 2, 3, 100).with_opacity(f32::NAN), Rgba::new(1, 2, 3, 100));
    // Every colour survives the trip through its hex form.
    let mut rng = Rng::new(21);
    for _ in 0..500 {
        let c = Rgba::new(rng.below(256) as u8, rng.below(256) as u8, rng.below(256) as u8, if rng.chance(2) { 255 } else { rng.below(256) as u8 });
        assert_eq!(parse_color(&c.to_hex()), Some(c));
    }
    // What counts as paint for hit-testing and rendering.
    for paint in ["#000", "red", "rgba(0,0,0,0.1)", "currentColor", "some-unknown-name"] {
        assert!(is_painted(paint), "{paint}");
    }
    for paint in ["", "  ", "none", "NONE", "transparent", "#0000", "rgba(9,9,9,0)", "url(#gradient)"] {
        assert!(!is_painted(paint), "{paint}");
    }
}

// ---------------------------------------------------------------------------
// Document operations
// ---------------------------------------------------------------------------

fn rect_item(doc: &mut VectorDoc, x0: f32, y0: f32, x1: f32, y1: f32) -> VectorItem {
    vector::add_path(doc, &PathData::rect(rect2(x0, y0, x1, y1), 0.0, 0.0), "rect")
}

#[track_caller]
fn bbox_of(doc: &VectorDoc, item: VectorItem) -> Rect2 {
    vector::item_bbox(doc, item).unwrap()
}

fn path_ids(doc: &VectorDoc) -> Vec<&str> {
    doc.paths.iter().map(|p| p.id.as_str()).collect()
}

/// Three rectangles: A (0,0)-(10,10), B (20,5)-(50,25), C (60,40)-(70,100).
fn three_rects() -> (VectorDoc, [VectorItem; 3]) {
    let mut doc = VectorDoc::default();
    let a = rect_item(&mut doc, 0.0, 0.0, 10.0, 10.0);
    let b = rect_item(&mut doc, 20.0, 5.0, 50.0, 25.0);
    let c = rect_item(&mut doc, 60.0, 40.0, 70.0, 100.0);
    (doc, [a, b, c])
}

#[test]
fn adding_elements_and_unique_ids() {
    let mut doc = VectorDoc::default();
    let outline = PathData::rect(rect2(0.0, 0.0, 10.0, 10.0), 0.0, 0.0);
    assert_eq!(vector::add_path(&mut doc, &outline, "rect"), VectorItem::Path(0));
    assert_eq!(doc.paths[0], VectorPath { id: "rect-1".into(), d: "M0 0L10 0L10 10L0 10Z".into(), ..VectorPath::default() });
    assert_eq!((doc.paths[0].fill.as_str(), doc.paths[0].stroke.as_str(), doc.paths[0].opacity, doc.paths[0].visible, doc.paths[0].locked), ("#000000", "none", 1.0, true, false));
    assert_eq!(vector::add_path(&mut doc, &outline, "rect"), VectorItem::Path(1));
    assert_eq!(vector::add_path(&mut doc, &outline, "  "), VectorItem::Path(2));
    assert_eq!(path_ids(&doc), ["rect-1", "rect-2", "path-1"]);
    assert_eq!(vector::add_text(&mut doc, "Ol\u{e1}", p(5.0, 20.0), 12.0), VectorItem::Text(0));
    assert_eq!(doc.texts[0], VectorText { id: "text-1".into(), text: "Ol\u{e1}".into(), x: 5.0, y: 20.0, font_size: 12.0, ..VectorText::default() });
    // A bad position or size falls back to the defaults.
    vector::add_text(&mut doc, "x", p(f32::NAN, 0.0), -3.0);
    assert_eq!((doc.texts[1].id.as_str(), doc.texts[1].x, doc.texts[1].y, doc.texts[1].font_size), ("text-2", 0.0, 0.0, 16.0));

    // Ids are unique across paths and texts, and the smallest free number is taken.
    assert_eq!(vector::unique_id(&doc, "rect"), "rect-3");
    assert_eq!(vector::unique_id(&doc, "star"), "star-1");
    assert_eq!(vector::unique_id(&doc, ""), "item-1");
    doc.paths[0].id = "text-3".into();
    assert_eq!(vector::unique_id(&doc, "text"), "text-4");
    assert_eq!(vector::unique_id(&doc, "rect"), "rect-1");

    assert_eq!(vector::all_items(&doc), vec![VectorItem::Path(0), VectorItem::Path(1), VectorItem::Path(2), VectorItem::Text(0), VectorItem::Text(1)]);
    assert_eq!(vector::item_id(&doc, VectorItem::Path(1)), Some("rect-2"));
    assert_eq!(vector::item_id(&doc, VectorItem::Text(5)), None);
    assert_eq!(vector::find_item(&doc, "path-1"), Some(VectorItem::Path(2)));
    assert_eq!(vector::find_item(&doc, "text-2"), Some(VectorItem::Text(1)));
    assert_eq!(vector::find_item(&doc, "nope"), None);
    // Reading and replacing an outline.
    assert_eq!(vector::item_path(&doc, VectorItem::Path(1)), Some(outline.clone()));
    assert_eq!(vector::item_path(&doc, VectorItem::Text(0)), None);
    assert!(vector::set_item_path(&mut doc, VectorItem::Path(1), &PathData::line(p(0.0, 0.0), p(3.0, 4.0))));
    assert_eq!(doc.paths[1].d, "M0 0L3 4");
    assert!(!vector::set_item_path(&mut doc, VectorItem::Path(9), &outline) && !vector::set_item_path(&mut doc, VectorItem::Text(0), &outline));
}

#[test]
fn z_order() {
    let mut doc = VectorDoc::default();
    for name in ["a", "b", "c", "d"] {
        doc.paths.push(VectorPath { id: name.into(), ..VectorPath::default() });
    }
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(0), ZMove::Forward), Some(VectorItem::Path(1)));
    assert_eq!(path_ids(&doc), ["b", "a", "c", "d"]);
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(1), ZMove::ToFront), Some(VectorItem::Path(3)));
    assert_eq!(path_ids(&doc), ["b", "c", "d", "a"]);
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(2), ZMove::ToBack), Some(VectorItem::Path(0)));
    assert_eq!(path_ids(&doc), ["d", "b", "c", "a"]);
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(3), ZMove::Backward), Some(VectorItem::Path(2)));
    assert_eq!(path_ids(&doc), ["d", "b", "a", "c"]);
    // At the ends nothing moves, and the item is still reported where it is.
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(3), ZMove::Forward), Some(VectorItem::Path(3)));
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(3), ZMove::ToFront), Some(VectorItem::Path(3)));
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(0), ZMove::Backward), Some(VectorItem::Path(0)));
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(0), ZMove::ToBack), Some(VectorItem::Path(0)));
    assert_eq!(path_ids(&doc), ["d", "b", "a", "c"]);
    assert_eq!(vector::reorder(&mut doc, VectorItem::Path(4), ZMove::Forward), None);
    assert_eq!(vector::reorder(&mut doc, VectorItem::Text(0), ZMove::ToFront), None);
    // Texts are ordered among themselves.
    for name in ["t1", "t2", "t3"] {
        doc.texts.push(VectorText { id: name.into(), ..VectorText::default() });
    }
    assert_eq!(vector::reorder(&mut doc, VectorItem::Text(2), ZMove::ToBack), Some(VectorItem::Text(0)));
    assert_eq!(doc.texts.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t3", "t1", "t2"]);
    assert_eq!(path_ids(&doc), ["d", "b", "a", "c"]);
}

#[test]
fn duplicate_delete_and_rename() {
    let (mut doc, [a, b, c]) = three_rects();
    doc.paths[1].fill = "#ff0000".into();
    doc.paths[1].name = "Card".into();
    doc.paths[1].locked = true;
    // The copy sits just above the original, moved, unlocked, with a new id from the same prefix.
    let copy = vector::duplicate(&mut doc, b, p(5.0, -5.0)).unwrap();
    assert_eq!(copy, VectorItem::Path(2));
    assert_eq!(path_ids(&doc), ["rect-1", "rect-2", "rect-4", "rect-3"]);
    assert_eq!(doc.paths[2], VectorPath { id: "rect-4".into(), d: "M25 0L55 0L55 20L25 20Z".into(), fill: "#ff0000".into(), name: "Card".into(), ..VectorPath::default() });
    assert_eq!(doc.paths[1].d, "M20 5L50 5L50 25L20 25Z");
    assert!(doc.paths[1].locked);
    // Without a counter the whole id is the prefix; an offset that is not finite does not move.
    doc.paths[0].id = "logo".into();
    assert_eq!(vector::duplicate(&mut doc, a, p(f32::NAN, 0.0)), Some(VectorItem::Path(1)));
    assert_eq!((doc.paths[1].id.as_str(), doc.paths[1].d.as_str()), ("logo-1", doc.paths[0].d.as_str()));
    let text = vector::add_text(&mut doc, "hi", p(1.0, 2.0), 10.0);
    assert_eq!(vector::duplicate(&mut doc, text, p(10.0, 10.0)), Some(VectorItem::Text(1)));
    assert_eq!((doc.texts[1].id.as_str(), doc.texts[1].x, doc.texts[1].y, doc.texts[1].text.as_str()), ("text-2", 11.0, 12.0, "hi"));
    assert_eq!(vector::duplicate(&mut doc, VectorItem::Path(99), p(0.0, 0.0)), None);
    let _ = c;

    // Rename.
    assert!(vector::rename(&mut doc, VectorItem::Path(0), "Fundo"));
    assert!(vector::rename(&mut doc, VectorItem::Text(0), "T\u{ed}tulo"));
    assert_eq!((doc.paths[0].name.as_str(), doc.texts[0].name.as_str()), ("Fundo", "T\u{ed}tulo"));
    assert!(!vector::rename(&mut doc, VectorItem::Path(99), "x") && !vector::rename(&mut doc, VectorItem::Text(99), "x"));

    // Delete one: the element comes back.
    assert_eq!(path_ids(&doc), ["logo", "logo-1", "rect-2", "rect-4", "rect-3"]);
    let removed = vector::delete(&mut doc, VectorItem::Path(1)).unwrap();
    assert!(matches!(removed, VectorElement::Path(ref path) if path.id == "logo-1"));
    assert!(matches!(vector::delete(&mut doc, VectorItem::Text(1)), Some(VectorElement::Text(ref t)) if t.id == "text-2"));
    assert_eq!(vector::delete(&mut doc, VectorItem::Path(99)), None);
    // Delete a selection: any order, repeats and stale indices are fine.
    assert_eq!(path_ids(&doc), ["logo", "rect-2", "rect-4", "rect-3"]);
    let selection = [VectorItem::Path(0), VectorItem::Path(3), VectorItem::Path(0), VectorItem::Path(42), VectorItem::Text(0), VectorItem::Path(2)];
    assert_eq!(vector::delete_many(&mut doc, &selection), 4);
    assert_eq!(path_ids(&doc), ["rect-2"]);
    assert!(doc.texts.is_empty());
    assert_eq!(vector::delete_many(&mut doc, &[]), 0);
}

#[test]
fn boxes_of_items_and_selections() {
    let (mut doc, [a, b, c]) = three_rects();
    assert_eq!(bbox_of(&doc, b), rect2(20.0, 5.0, 50.0, 25.0));
    assert_eq!(vector::selection_bbox(&doc, &[a, c]), Some(rect2(0.0, 0.0, 70.0, 100.0)));
    assert_eq!(vector::selection_bbox(&doc, &[b]), Some(rect2(20.0, 5.0, 50.0, 25.0)));
    assert_eq!(vector::selection_bbox(&doc, &[]), None);
    assert_eq!(vector::selection_bbox(&doc, &[VectorItem::Path(9)]), None);
    // The box of a path is the exact box of its outline, curves included.
    let arch = vector::add_path(&mut doc, &parse("M0 0C0 100 100 100 100 0"), "arch");
    assert_rect(bbox_of(&doc, arch), p(0.0, 0.0), p(100.0, 75.0), 1.0e-4);
    // An outline that draws nothing has no box and does not disturb a selection.
    doc.paths.push(VectorPath { id: "empty".into(), d: String::new(), ..VectorPath::default() });
    assert_eq!(vector::item_bbox(&doc, VectorItem::Path(4)), None);
    assert_eq!(vector::selection_bbox(&doc, &[a, VectorItem::Path(4)]), Some(rect2(0.0, 0.0, 10.0, 10.0)));
    // Text: an estimate from the font size and the number of characters (0.6 em each, 0.8 em up, 0.2 em down).
    let mut text = VectorText { text: "abc".into(), x: 100.0, y: 50.0, font_size: 10.0, ..VectorText::default() };
    assert_eq!(vector::text_bbox(&text), rect2(100.0, 42.0, 118.0, 52.0));
    text.anchor = TextAnchor::Middle;
    assert_eq!(vector::text_bbox(&text), rect2(91.0, 42.0, 109.0, 52.0));
    text.anchor = TextAnchor::End;
    assert_eq!(vector::text_bbox(&text), rect2(82.0, 42.0, 100.0, 52.0));
    text.text = "\u{e1}\u{e9}".into();
    assert_eq!(vector::text_bbox(&text).width(), 12.0);
    doc.texts.push(text);
    assert_eq!(vector::item_bbox(&doc, VectorItem::Text(0)), Some(rect2(88.0, 42.0, 100.0, 52.0)));
    assert_eq!(vector::artboard_rect(&doc), rect2(0.0, 0.0, 256.0, 256.0));
}

#[test]
fn moving_and_transforming_items() {
    let (mut doc, [a, b, c]) = three_rects();
    let text = vector::add_text(&mut doc, "abc", p(100.0, 50.0), 10.0);
    doc.paths[2].locked = true;
    // Locked items stay; repeats and stale indices count once or not at all.
    assert_eq!(vector::move_items(&mut doc, &[a, b, c, text, a, VectorItem::Path(77)], p(5.0, -2.0)), 3);
    assert_eq!(doc.paths[0].d, "M5 -2L15 -2L15 8L5 8Z");
    assert_eq!(bbox_of(&doc, b), rect2(25.0, 3.0, 55.0, 23.0));
    assert_eq!(bbox_of(&doc, c), rect2(60.0, 40.0, 70.0, 100.0));
    assert_eq!((doc.texts[0].x, doc.texts[0].y, doc.texts[0].font_size), (105.0, 48.0, 10.0));
    // Nothing moves by nothing, or by something that is not a number.
    let before = doc.clone();
    assert_eq!(vector::move_items(&mut doc, &[a, b], p(0.0, 0.0)), 0);
    assert_eq!(vector::move_items(&mut doc, &[a, b], p(f32::NAN, 1.0)), 0);
    assert_eq!(vector::transform_items(&mut doc, &[a, b], &Affine2::scale(f32::INFINITY, 1.0)), 0);
    assert_eq!(doc, before);
    // A general transform is baked into outlines; a text keeps its anchor point and scales its size.
    let m = Affine2::scale_about(2.0, 2.0, p(5.0, -2.0));
    assert_eq!(vector::transform_items(&mut doc, &[a, text], &m), 2);
    assert_eq!(bbox_of(&doc, a), rect2(5.0, -2.0, 25.0, 18.0));
    assert_eq!((doc.texts[0].x, doc.texts[0].y, doc.texts[0].font_size), (205.0, 98.0, 20.0));
    assert_eq!(doc.paths[0].stroke_width, 1.0);
    // A quarter turn about the origin.
    assert_eq!(vector::transform_items(&mut doc, &[b], &Affine2::rotate_deg(90.0)), 1);
    assert_eq!(bbox_of(&doc, b), rect2(-23.0, 25.0, -3.0, 55.0));
    // Path data that stops being valid half-way keeps what a renderer would draw.
    doc.paths[0].d = "M0 0L10 0L oops".into();
    assert_eq!(vector::move_items(&mut doc, &[a], p(1.0, 1.0)), 1);
    assert_eq!(doc.paths[0].d, "M1 1L11 1");
}

#[test]
fn align_a_selection() {
    let run = |mode: AlignMode| {
        let (mut doc, items) = three_rects();
        let moved = vector::align(&mut doc, &items, mode);
        (moved, items.map(|item| bbox_of(&doc, item)))
    };
    // The reference is the box around the selection: (0,0)-(70,100).
    let (moved, boxes) = run(AlignMode::Left);
    assert_eq!(moved, 2);
    assert_eq!(boxes, [rect2(0.0, 0.0, 10.0, 10.0), rect2(0.0, 5.0, 30.0, 25.0), rect2(0.0, 40.0, 10.0, 100.0)]);
    let (moved, boxes) = run(AlignMode::Right);
    assert_eq!(moved, 2);
    assert_eq!(boxes, [rect2(60.0, 0.0, 70.0, 10.0), rect2(40.0, 5.0, 70.0, 25.0), rect2(60.0, 40.0, 70.0, 100.0)]);
    let (moved, boxes) = run(AlignMode::Center);
    assert_eq!(moved, 2);
    assert_eq!(boxes, [rect2(30.0, 0.0, 40.0, 10.0), rect2(20.0, 5.0, 50.0, 25.0), rect2(30.0, 40.0, 40.0, 100.0)]);
    let (moved, boxes) = run(AlignMode::Top);
    assert_eq!(moved, 2);
    assert_eq!(boxes, [rect2(0.0, 0.0, 10.0, 10.0), rect2(20.0, 0.0, 50.0, 20.0), rect2(60.0, 0.0, 70.0, 60.0)]);
    let (moved, boxes) = run(AlignMode::Middle);
    assert_eq!(moved, 3);
    assert_eq!(boxes, [rect2(0.0, 45.0, 10.0, 55.0), rect2(20.0, 40.0, 50.0, 60.0), rect2(60.0, 20.0, 70.0, 80.0)]);
    let (moved, boxes) = run(AlignMode::Bottom);
    assert_eq!(moved, 2);
    assert_eq!(boxes, [rect2(0.0, 90.0, 10.0, 100.0), rect2(20.0, 80.0, 50.0, 100.0), rect2(60.0, 40.0, 70.0, 100.0)]);

    // Aligning twice changes nothing more.
    let (mut doc, items) = three_rects();
    assert_eq!(vector::align(&mut doc, &items, AlignMode::Left), 2);
    assert_eq!(vector::align(&mut doc, &items, AlignMode::Left), 0);
    // A locked item stays but still counts for the reference box.
    let (mut doc, [a, _, c]) = three_rects();
    doc.paths[2].locked = true;
    assert_eq!(vector::align(&mut doc, &[a, c], AlignMode::Right), 1);
    assert_eq!(bbox_of(&doc, a), rect2(60.0, 0.0, 70.0, 10.0));
    assert_eq!(bbox_of(&doc, c), rect2(60.0, 40.0, 70.0, 100.0));
    // To the artboard (256 x 256 by default), texts included.
    let (mut doc, [a, b, _]) = three_rects();
    let text = vector::add_text(&mut doc, "abcd", p(0.0, 0.0), 10.0);
    let board = vector::artboard_rect(&doc);
    assert_eq!(vector::align_to_rect(&mut doc, &[a, b, text], AlignMode::Center, board), 3);
    assert_eq!(bbox_of(&doc, a), rect2(123.0, 0.0, 133.0, 10.0));
    assert_eq!(bbox_of(&doc, b), rect2(113.0, 5.0, 143.0, 25.0));
    assert_eq!(bbox_of(&doc, text), rect2(116.0, -8.0, 140.0, 2.0));
    assert_eq!(vector::align_to_rect(&mut doc, &[a], AlignMode::Bottom, board), 1);
    assert_eq!(bbox_of(&doc, a), rect2(123.0, 246.0, 133.0, 256.0));
    // Nothing to align.
    assert_eq!(vector::align(&mut doc, &[], AlignMode::Left), 0);
    assert_eq!(vector::align(&mut doc, &[VectorItem::Path(50)], AlignMode::Left), 0);
    assert_eq!(vector::align_to_rect(&mut doc, &[a], AlignMode::Left, Rect2 { min: p(f32::NAN, 0.0), max: p(1.0, 1.0) }), 0);
}

#[test]
fn distribute_a_selection() {
    // Widths 10, 20 and 10; the middle one starts off-centre.
    let make = || {
        let mut doc = VectorDoc::default();
        let a = rect_item(&mut doc, 0.0, 0.0, 10.0, 10.0);
        let b = rect_item(&mut doc, 15.0, 30.0, 35.0, 70.0);
        let c = rect_item(&mut doc, 90.0, 80.0, 100.0, 100.0);
        (doc, [a, b, c])
    };
    let run = |mode: DistributeMode| {
        let (mut doc, items) = make();
        // Given out of order on purpose: the engine sorts by position.
        let moved = vector::distribute(&mut doc, &[items[2], items[0], items[1]], mode);
        (moved, items.map(|item| bbox_of(&doc, item)))
    };
    let (a, c) = (rect2(0.0, 0.0, 10.0, 10.0), rect2(90.0, 80.0, 100.0, 100.0));
    // Left edges at 0, 45, 90.
    assert_eq!(run(DistributeMode::Left), (1, [a, rect2(45.0, 30.0, 65.0, 70.0), c]));
    // Centres at 5, 50, 95.
    assert_eq!(run(DistributeMode::Center), (1, [a, rect2(40.0, 30.0, 60.0, 70.0), c]));
    // Right edges at 10, 55, 100.
    assert_eq!(run(DistributeMode::Right), (1, [a, rect2(35.0, 30.0, 55.0, 70.0), c]));
    // Top edges at 0, 40, 80.
    assert_eq!(run(DistributeMode::Top), (1, [a, rect2(15.0, 40.0, 35.0, 80.0), c]));
    // Middles at 5, 47.5, 90.
    assert_eq!(run(DistributeMode::Middle), (1, [a, rect2(15.0, 27.5, 35.0, 67.5), c]));
    // Bottom edges at 10, 55, 100.
    assert_eq!(run(DistributeMode::Bottom), (1, [a, rect2(15.0, 15.0, 35.0, 55.0), c]));
    // Equal gaps: 100 px of span minus 40 px of widths leaves two gaps of 30.
    assert_eq!(run(DistributeMode::GapsHorizontal), (1, [a, rect2(40.0, 30.0, 60.0, 70.0), c]));
    // Vertically: 100 - (10 + 40 + 20) leaves two gaps of 15.
    assert_eq!(run(DistributeMode::GapsVertical), (1, [a, rect2(15.0, 25.0, 35.0, 65.0), c]));

    // Five items of random sizes: after distributing, the steps (or gaps) are equal and the ends have not moved.
    let mut rng = Rng::new(909);
    for case in 0..100 {
        let mut doc = VectorDoc::default();
        let items: Vec<VectorItem> = (0..5)
            .map(|_| {
                let corner = rng.point(0.0, 400.0);
                rect_item(&mut doc, corner.x, corner.y, corner.x + rng.range(5.0, 40.0), corner.y + rng.range(5.0, 40.0))
            })
            .collect();
        let before = vector::selection_bbox(&doc, &items).unwrap();
        for mode in [DistributeMode::Left, DistributeMode::Center, DistributeMode::Right, DistributeMode::GapsHorizontal] {
            let mut doc = doc.clone();
            vector::distribute(&mut doc, &items, mode);
            let mut boxes: Vec<Rect2> = items.iter().map(|item| bbox_of(&doc, *item)).collect();
            let key = |b: &Rect2| match mode {
                DistributeMode::Left | DistributeMode::GapsHorizontal => b.min.x,
                DistributeMode::Center => (b.min.x + b.max.x) * 0.5,
                _ => b.max.x,
            };
            boxes.sort_by(|x, y| key(x).total_cmp(&key(y)));
            let steps: Vec<f32> = boxes
                .windows(2)
                .map(|w| if mode == DistributeMode::GapsHorizontal { w[1].min.x - w[0].max.x } else { key(&w[1]) - key(&w[0]) })
                .collect();
            for step in &steps {
                assert_near(*step, steps[0], 2.0e-2);
            }
            // Vertical positions are untouched and the overall box is kept by the edge modes that pin it.
            let after = vector::selection_bbox(&doc, &items).unwrap();
            assert_eq!((after.min.y, after.max.y), (before.min.y, before.max.y), "case {case}");
            if mode == DistributeMode::Left {
                assert_near(after.min.x, before.min.x, 1.0e-3);
            }
            if mode == DistributeMode::Right {
                assert_near(after.max.x, before.max.x, 1.0e-3);
            }
        }
    }

    // Fewer than three movable items: nothing to distribute.
    let (mut doc, [a, b, c]) = make();
    let before = doc.clone();
    assert_eq!(vector::distribute(&mut doc, &[a, b], DistributeMode::Left), 0);
    assert_eq!(vector::distribute(&mut doc, &[a, b, b, a], DistributeMode::Left), 0);
    doc.paths[2].locked = true;
    assert_eq!(vector::distribute(&mut doc, &[a, b, c], DistributeMode::Left), 0);
    doc.paths[2].locked = false;
    assert_eq!(doc, before);
    // Already even: nothing moves.
    let mut doc = VectorDoc::default();
    let even: Vec<VectorItem> = (0..4).map(|i| rect_item(&mut doc, i as f32 * 20.0, 0.0, i as f32 * 20.0 + 5.0, 5.0)).collect();
    assert_eq!(vector::distribute(&mut doc, &even, DistributeMode::Center), 0);
}

#[test]
fn hit_test_picks_the_top_most_painted_element() {
    let mut doc = VectorDoc::default();
    let back = rect_item(&mut doc, 0.0, 0.0, 100.0, 100.0);
    let front = rect_item(&mut doc, 50.0, 50.0, 150.0, 150.0);
    assert_eq!(vector::hit_test(&doc, p(25.0, 25.0), 0.0), Some(back));
    assert_eq!(vector::hit_test(&doc, p(75.0, 75.0), 0.0), Some(front));
    assert_eq!(vector::hit_test(&doc, p(125.0, 125.0), 0.0), Some(front));
    assert_eq!(vector::hit_test(&doc, p(125.0, 25.0), 0.0), None);
    assert_eq!(vector::hit_test_all(&doc, p(75.0, 75.0), 0.0), vec![front, back]);
    assert_eq!(vector::hit_test_all(&doc, p(125.0, 25.0), 0.0), vec![]);
    // The tolerance reaches a little outside the fill.
    assert_eq!(vector::hit_test(&doc, p(152.0, 100.0), 0.0), None);
    assert_eq!(vector::hit_test(&doc, p(152.0, 100.0), 3.0), Some(front));
    assert_eq!(vector::hit_test(&doc, p(152.0, 100.0), f32::NAN), None);
    assert_eq!(vector::hit_test(&doc, p(f32::NAN, 100.0), 3.0), None);

    // Hidden and locked elements let the click through.
    doc.paths[1].visible = false;
    assert_eq!(vector::hit_test(&doc, p(75.0, 75.0), 0.0), Some(back));
    doc.paths[1].visible = true;
    doc.paths[1].locked = true;
    assert_eq!(vector::hit_test(&doc, p(75.0, 75.0), 0.0), Some(back));
    assert_eq!(vector::hit_test(&doc, p(125.0, 125.0), 0.0), None);
    doc.paths[1].locked = false;

    // No fill: only the stroke is hit, half its width on each side of the outline.
    doc.paths[1].fill = "none".into();
    doc.paths[1].stroke = "#ff0000".into();
    doc.paths[1].stroke_width = 6.0;
    assert_eq!(vector::hit_test(&doc, p(75.0, 75.0), 0.0), Some(back));
    assert_eq!(vector::hit_test(&doc, p(52.5, 75.0), 0.0), Some(front));
    assert_eq!(vector::hit_test(&doc, p(47.5, 75.0), 0.0), Some(front));
    assert_eq!(vector::hit_test(&doc, p(46.0, 75.0), 0.0), Some(back));
    assert_eq!(vector::hit_test(&doc, p(46.0, 75.0), 1.5), Some(front));
    assert_eq!(vector::hit_test(&doc, p(125.0, 125.0), 0.0), None);
    assert_eq!(vector::hit_test(&doc, p(152.9, 125.0), 0.0), Some(front));
    // A stroke of no width, or paint that is transparent, cannot be picked.
    doc.paths[1].stroke_width = 0.0;
    assert_eq!(vector::hit_test(&doc, p(50.0, 75.0), 0.0), Some(back));
    doc.paths[1].stroke_width = 6.0;
    doc.paths[1].stroke = "rgba(255,0,0,0)".into();
    assert_eq!(vector::hit_test(&doc, p(50.0, 75.0), 0.0), Some(back));
    assert_eq!(vector::hit_test(&doc, p(150.0, 125.0), 5.0), None);
    let _ = (back, front);
}

#[test]
fn hit_test_respects_the_fill_rule_and_texts() {
    let mut doc = VectorDoc::default();
    let floor = rect_item(&mut doc, 0.0, 0.0, 200.0, 200.0);
    // A frame with a hole drawn in the same direction as its outside.
    let frame = vector::add_path(&mut doc, &parse("M20 20H180V180H20Z M60 60H140V140H60Z"), "frame");
    assert_eq!(vector::hit_test(&doc, p(40.0, 100.0), 0.0), Some(frame));
    // Non-zero fills the hole, even-odd leaves it open and the click falls through.
    assert_eq!(vector::hit_test(&doc, p(100.0, 100.0), 0.0), Some(frame));
    doc.paths[1].fill_rule = vector::FillRule::EvenOdd;
    assert_eq!(vector::hit_test(&doc, p(100.0, 100.0), 0.0), Some(floor));
    assert_eq!(vector::hit_test(&doc, p(40.0, 100.0), 0.0), Some(frame));
    // Near the inner edge the tolerance still catches the frame.
    assert_eq!(vector::hit_test(&doc, p(62.0, 100.0), 3.0), Some(frame));

    // Texts are on top of every path; their box is an estimate.
    let label = vector::add_text(&mut doc, "abc", p(100.0, 50.0), 10.0);
    assert_eq!(vector::hit_test(&doc, p(109.0, 47.0), 0.0), Some(label));
    assert_eq!(vector::hit_test_all(&doc, p(109.0, 47.0), 0.0), vec![label, frame, floor]);
    assert_eq!(vector::hit_test(&doc, p(119.0, 47.0), 0.0), Some(frame));
    assert_eq!(vector::hit_test(&doc, p(119.0, 47.0), 2.0), Some(label));
    doc.texts[0].locked = true;
    assert_eq!(vector::hit_test(&doc, p(109.0, 47.0), 0.0), Some(frame));
    doc.texts[0].locked = false;
    doc.texts[0].fill = "none".into();
    assert_eq!(vector::hit_test(&doc, p(109.0, 47.0), 0.0), Some(frame));

    // Curves: a circle is hit inside its radius only.
    let mut doc = VectorDoc::default();
    let circle = vector::add_path(&mut doc, &PathData::ellipse(p(50.0, 50.0), 40.0, 40.0), "ellipse");
    assert_eq!(vector::hit_test(&doc, p(50.0 + 28.0, 50.0 + 28.0), 0.0), Some(circle));
    assert_eq!(vector::hit_test(&doc, p(50.0 + 29.0, 50.0 + 29.0), 0.0), None);
    assert_eq!(vector::hit_test(&doc, p(50.0 + 29.0, 50.0 + 29.0), 2.0), Some(circle));
}

#[test]
fn marquee_selection() {
    let (mut doc, [a, b, c]) = three_rects();
    let text = vector::add_text(&mut doc, "abc", p(100.0, 50.0), 10.0);
    // Fully inside the marquee.
    assert_eq!(vector::items_in_rect(&doc, rect2(-1.0, -1.0, 55.0, 30.0), true), vec![a, b]);
    // Merely touching it; the corners may come in any order.
    assert_eq!(vector::items_in_rect(&doc, Rect2 { min: p(65.0, 45.0), max: p(45.0, 20.0) }, false), vec![b, c]);
    assert_eq!(vector::items_in_rect(&doc, rect2(-1000.0, -1000.0, 1000.0, 1000.0), true), vec![a, b, c, text]);
    assert_eq!(vector::items_in_rect(&doc, rect2(200.0, 200.0, 300.0, 300.0), false), vec![]);
    // Hidden and locked elements are never caught.
    doc.paths[0].visible = false;
    doc.paths[1].locked = true;
    assert_eq!(vector::items_in_rect(&doc, rect2(-1000.0, -1000.0, 1000.0, 1000.0), false), vec![c, text]);
    assert_eq!(vector::items_in_rect(&doc, Rect2 { min: p(f32::NAN, 0.0), max: p(1.0, 1.0) }, false), vec![]);
}

// ---------------------------------------------------------------------------
// SVG import
// ---------------------------------------------------------------------------

#[track_caller]
fn import(svg: &str) -> VectorDoc {
    match import_svg(svg) {
        Ok(doc) => doc,
        Err(e) => panic!("import failed: {e}\n{svg}"),
    }
}

fn rect_d(x0: f32, y0: f32, x1: f32, y1: f32) -> String {
    PathData::rect(rect2(x0, y0, x1, y1), 0.0, 0.0).to_svg_d()
}

fn path_ds(doc: &VectorDoc) -> Vec<&str> {
    doc.paths.iter().map(|p| p.d.as_str()).collect()
}

#[test]
fn transform_attribute() {
    assert_eq!(parse_transform(""), Some(Affine2::IDENTITY));
    assert_eq!(parse_transform("translate(10)"), Some(Affine2::translate(10.0, 0.0)));
    assert_eq!(parse_transform("translate(10,-20)"), Some(Affine2::translate(10.0, -20.0)));
    assert_eq!(parse_transform("scale(2)"), Some(Affine2::scale(2.0, 2.0)));
    assert_eq!(parse_transform("scale(2 3)"), Some(Affine2::scale(2.0, 3.0)));
    assert_eq!(parse_transform("rotate(90)"), Some(Affine2::rotate_deg(90.0)));
    assert_eq!(parse_transform("rotate(90)").unwrap().apply(p(1.0, 0.0)), p(0.0, 1.0));
    assert_eq!(parse_transform("rotate(90, 10, 10)").unwrap().apply(p(12.0, 10.0)), p(10.0, 12.0));
    assert_eq!(parse_transform("rotate(-90 10 10)").unwrap().apply(p(12.0, 10.0)), p(10.0, 8.0));
    assert_eq!(parse_transform("matrix(1,2,3,4,5,6)"), Some(Affine2::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0)));
    assert_eq!(parse_transform("matrix(1 2 3 4 5 6)"), Some(Affine2::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0)));
    assert_vec(parse_transform("skewX(45)").unwrap().apply(p(0.0, 2.0)), p(2.0, 2.0));
    assert_vec(parse_transform("skewY(45)").unwrap().apply(p(2.0, 0.0)), p(2.0, 2.0));
    assert_vec(parse_transform("rotate(30)").unwrap().apply(p(2.0, 0.0)), p(3.0f32.sqrt(), 1.0));
    // In a list the right-most transform acts on the point first.
    assert_eq!(parse_transform("translate(10 20) scale(2)").unwrap().apply(p(1.0, 1.0)), p(12.0, 22.0));
    assert_eq!(parse_transform("scale(2) translate(10 20)").unwrap().apply(p(1.0, 1.0)), p(22.0, 42.0));
    assert_eq!(parse_transform("  translate(1,1) , rotate(90)\n scale(2,1) ").unwrap().apply(p(1.0, 3.0)), p(-2.0, 3.0));
    for bad in ["rotate(1 2)", "foo(1)", "translate(", "translate 10", "scale(1 2 3)", "translate(1e99)", "matrix(1 2 3)", "translate(1) junk", "scale()"] {
        assert_eq!(parse_transform(bad), None, "{bad}");
    }
}

#[test]
fn import_basic_shapes() {
    let svg = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [ <!ENTITY ns "a>b"> ]>
<!-- a comment with <tags>, an & and -- dashes -->
<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
  <title>Shapes &amp; more</title>
  <rect id="r" x="10" y="20" width="30" height="40"/>
  <rect x="0" y="0" width="100" height="60" rx="10"/>
  <rect width="100" height="60" rx="20" ry="5"></rect>
  <circle cx="50" cy="50" r="40" fill="red"/>
  <ellipse cx="50" cy="40" rx="30" ry="10"></ellipse>
  <line x1="1" y1="2" x2="3" y2="4" stroke="blue" stroke-width="2"/>
  <polyline points="0,0 10,0 5,8" fill="none" stroke="#000"/>
  <polygon points="0 0, 10 0, 5 8 99"/>
  <path d="m10 10 h5 v5 z"/>
  <path id='single' d='M0 0 Q 5 5 10 0'/>
</svg>
"##;
    let doc = import(svg);
    assert_eq!((doc.name.as_str(), doc.width, doc.height), ("Shapes & more", 200.0, 100.0));
    assert!(doc.texts.is_empty());
    assert_eq!(path_ids(&doc), ["r", "rect-1", "rect-2", "circle-1", "ellipse-1", "line-1", "polyline-1", "polygon-1", "path-1", "single"]);
    assert_eq!(doc.paths[0], VectorPath { id: "r".into(), d: "M10 20L40 20L40 60L10 60Z".into(), ..VectorPath::default() });
    // One corner radius applies to both axes; two give elliptical corners.
    assert_eq!(doc.paths[1].d, PathData::rect(rect2(0.0, 0.0, 100.0, 60.0), 10.0, 10.0).to_svg_d());
    assert_eq!(doc.paths[2].d, PathData::rect(rect2(0.0, 0.0, 100.0, 60.0), 20.0, 5.0).to_svg_d());
    assert_eq!(doc.paths[3].d, PathData::ellipse(p(50.0, 50.0), 40.0, 40.0).to_svg_d());
    assert_eq!(doc.paths[3].fill, "red");
    assert_eq!(doc.paths[4].d, PathData::ellipse(p(50.0, 40.0), 30.0, 10.0).to_svg_d());
    assert_eq!((doc.paths[5].d.as_str(), doc.paths[5].stroke.as_str(), doc.paths[5].stroke_width), ("M1 2L3 4", "blue", 2.0));
    assert_eq!((doc.paths[6].d.as_str(), doc.paths[6].fill.as_str(), doc.paths[6].stroke.as_str()), ("M0 0L10 0L5 8", "none", "#000"));
    // An odd number at the end of a point list is dropped.
    assert_eq!(doc.paths[7].d, "M0 0L10 0L5 8Z");
    assert_eq!(doc.paths[8].d, "M10 10L15 10L15 15Z");
    assert_eq!(doc.paths[9].d, "M0 0Q5 5 10 0");
    // The defaults of SVG: black fill, no stroke, everything visible and opaque.
    for path in &doc.paths[..3] {
        assert_eq!((path.fill.as_str(), path.stroke.as_str(), path.stroke_width, path.opacity, path.visible, path.locked), ("#000000", "none", 1.0, 1.0, true, false));
    }
}

#[test]
fn import_document_size() {
    // The view box sets the size and its origin is moved to 0,0.
    let doc = import(r#"<svg viewBox="-50 -50 100 80" width="1000" height="800"><circle r="10"/><path d="M-50-50h100"/></svg>"#);
    assert_eq!((doc.width, doc.height), (100.0, 80.0));
    assert_eq!(doc.paths[0].d, PathData::ellipse(p(50.0, 50.0), 10.0, 10.0).to_svg_d());
    assert_eq!(doc.paths[1].d, "M0 0L100 0");
    assert_eq!(import(r#"<svg viewBox="0,0,32,16"/>"#).width, 32.0);
    // Without a view box: width and height, with units.
    let doc = import(r#"<svg width="10cm" height="2in"/>"#);
    assert_near(doc.width, 377.952_76, 1.0e-3);
    assert_eq!(doc.height, 192.0);
    let doc = import(r#"<svg width="300px"/>"#);
    assert_eq!((doc.width, doc.height), (300.0, 256.0));
    // Neither, a percentage, or a view box without area: the default artboard.
    for svg in ["<svg/>", r#"<svg width="100%" height="100%"></svg>"#, r#"<svg viewBox="0 0 0 10"/>"#, r#"<svg viewBox="1 2 3"/>"#] {
        let doc = import(svg);
        assert_eq!((doc.width, doc.height, doc.name.as_str(), doc.paths.len()), (256.0, 256.0, "", 0), "{svg}");
    }
    // Percentages of shapes refer to the artboard.
    let doc = import(r#"<svg viewBox="0 0 200 100"><rect width="100%" height="50%"/><line x2="50%" y2="100%"/></svg>"#);
    assert_eq!(path_ds(&doc), [rect_d(0.0, 0.0, 200.0, 50.0).as_str(), "M0 0L100 100"]);
}

#[test]
fn import_bakes_transforms() {
    let svg = r#"<svg viewBox="0 0 100 100">
  <g transform="translate(10 20)">
    <rect width="10" height="10"/>
    <g transform="scale(2)">
      <rect x="1" y="1" width="2" height="2" stroke="black" stroke-width="3"/>
      <g transform="translate(5,5)"><path d="M0 0L1 1"/></g>
    </g>
    <rect width="10" height="5" transform="rotate(90)"/>
  </g>
  <rect width="10" height="10" transform="rotate(180 5 5) translate(1,2)"/>
  <rect width="1" height="1" transform="matrix(2 0 0 3 10 20)"/>
  <rect width="1" height="1" transform="bogus(1)"/>
  <circle r="10" transform="scale(2 0.5)"/>
</svg>"#;
    let doc = import(svg);
    assert_eq!(doc.paths.len(), 8);
    assert_eq!(doc.paths[0].d, rect_d(10.0, 20.0, 20.0, 30.0));
    // translate(10 20) then scale(2) inside it: (1,1) lands on (12,22); the stroke grows with the scale.
    assert_eq!(doc.paths[1].d, rect_d(12.0, 22.0, 16.0, 26.0));
    assert_eq!(doc.paths[1].stroke_width, 6.0);
    // Three levels deep: 2 * (p + 5) + (10, 20).
    assert_eq!(doc.paths[2].d, "M20 30L22 32");
    // A quarter turn (clockwise on screen) about the group origin.
    assert_eq!(doc.paths[3].d, "M10 20L10 30L5 30L5 20Z");
    // A list: the translate acts first, then the half turn about (5,5).
    assert_eq!(doc.paths[4].d, "M9 8L-1 8L-1 -2L9 -2Z");
    assert_eq!(doc.paths[5].d, rect_d(10.0, 20.0, 12.0, 23.0));
    // A transform that is not valid is ignored.
    assert_eq!(doc.paths[6].d, rect_d(0.0, 0.0, 1.0, 1.0));
    // A circle under a non-uniform scale is an ellipse; its stroke width scales by the mean.
    assert_eq!(doc.paths[7].d, PathData::ellipse(p(0.0, 0.0), 20.0, 5.0).to_svg_d());
    assert_eq!(doc.paths[7].stroke_width, 1.0);
    // Arcs, relative commands and curves are transformed as geometry, not as numbers.
    let doc = import(r#"<svg viewBox="0 0 100 100"><path transform="translate(50 50) rotate(90)" d="M10 0a10 10 0 0 1 -10 10q-5 0 -5 -5"/></svg>"#);
    let expected = parse("M10 0a10 10 0 0 1 -10 10q-5 0 -5 -5").transformed(&Affine2::translate(50.0, 50.0).multiply(&Affine2::rotate_deg(90.0))).unwrap();
    assert_eq!(doc.paths[0].d, expected.to_svg_d());
    assert_eq!(only(&parse(&doc.paths[0].d)).start, p(50.0, 60.0));
    assert_vec(only(&parse(&doc.paths[0].d)).segments[0].end(), p(40.0, 50.0));
}

#[test]
fn import_style_and_inheritance() {
    let svg = r##"<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="2" color="#336699">
  <g fill="red" opacity="0.5" style="stroke: blue; stroke-width: 3px">
    <path d="M0 0L1 1"/>
    <path d="M0 0L1 1" fill="#00ff00" opacity="0.5" style="fill:#0000ff"/>
    <g display="none"><path d="M0 0L1 1"/></g>
    <path d="M0 0L1 1" visibility="hidden"/>
    <path d="M0 0L1 1" fill-opacity="0.5" stroke="none" fill-rule="evenodd"/>
    <g style="opacity:.5;fill-rule:evenodd"><path d="M0 0L1 1" fill="inherit" fill-rule="nonzero"/></g>
  </g>
  <path d="M0 0L1 1"/>
  <path d="M0 0L1 1" fill="url(#g)" stroke="url(#g) green"/>
  <path d="M0 0L1 1" style="fill : rgb(1,2,3) !important ; opacity:50%;; bogus; stroke-opacity: 0.5"/>
  <g visibility="hidden"><path d="M0 0L1 1" visibility="visible"/><path d="M0 0L1 1"/></g>
  <path d="M0 0L1 1" color="rgb(9,9,9)" fill="currentColor" stroke-width="-1"/>
  <path d="M0 0L1 1" stroke-width="2pt" opacity="7"/>
</svg>"##;
    let doc = import(svg);
    let style = |i: usize| {
        let path = &doc.paths[i];
        (path.fill.as_str(), path.stroke.as_str(), path.stroke_width, path.opacity, path.visible, path.fill_rule)
    };
    assert_eq!(doc.paths.len(), 13);
    // Inherited from the group; the inline style beats the presentation attribute.
    assert_eq!(style(0), ("red", "blue", 3.0, 0.5, true, FillRule::NonZero));
    // Opacity multiplies down the tree.
    assert_eq!(style(1), ("#0000ff", "blue", 3.0, 0.25, true, FillRule::NonZero));
    // display="none" on a group hides what is inside; visibility is inherited.
    assert_eq!(style(2), ("red", "blue", 3.0, 0.5, false, FillRule::NonZero));
    assert_eq!(style(3), ("red", "blue", 3.0, 0.5, false, FillRule::NonZero));
    // fill-opacity is folded into the colour.
    assert_eq!(style(4), ("#ff000080", "none", 3.0, 0.5, true, FillRule::EvenOdd));
    assert_eq!(style(5), ("red", "blue", 3.0, 0.25, true, FillRule::NonZero));
    // From the root: no fill, the stroke takes the `color`.
    assert_eq!(style(6), ("none", "#336699", 2.0, 1.0, true, FillRule::NonZero));
    // A gradient cannot be kept: its fallback colour, or a neutral grey.
    assert_eq!(style(7), ("#808080", "green", 2.0, 1.0, true, FillRule::NonZero));
    assert_eq!(style(8), ("rgb(1,2,3)", "#33669980", 2.0, 0.5, true, FillRule::NonZero));
    // visibility can be switched back on by a child.
    assert_eq!((doc.paths[9].visible, doc.paths[10].visible), (true, false));
    // currentColor is inherited as a keyword and uses the element's own color; a negative stroke width is ignored.
    assert_eq!(style(11), ("rgb(9,9,9)", "rgb(9,9,9)", 2.0, 1.0, true, FillRule::NonZero));
    assert_near(doc.paths[12].stroke_width, 2.0 * 96.0 / 72.0, 1.0e-5);
    assert_eq!(doc.paths[12].opacity, 1.0);
}

#[test]
fn import_text() {
    let svg = r##"<svg viewBox="0 0 100 100" font-family="Inter" font-size="10">
  <text x="10" y="20">Hello &lt;World&gt; &amp; &quot;you&quot; &apos;&#233;&#x1F600;&apos; &unknown; &</text>
  <text x="5 6 7" y="8" text-anchor="middle" fill="#ff0000" font-size="20px" transform="translate(1 2) scale(2)">
     a <tspan font-weight="bold">b</tspan>
     c<![CDATA[ <d> & ]]>
  </text>
  <text x="1" y="2" xml:space="preserve">  keep  </text>
  <text x="1" y="2">   </text>
  <text/>
  <text id="t" x="1" y="2" opacity=".5" display="none" data-locked="true" data-name="Label" text-anchor="end" style="font-family: 'Fira Code', monospace">z<title>tip</title><desc>d</desc></text>
  <g font-size="200%" fill="blue"><text>big</text></g>
</svg>"##;
    let doc = import(svg);
    assert!(doc.paths.is_empty());
    assert_eq!(doc.texts.len(), 5);
    assert_eq!(doc.texts[0], VectorText {
        id: "text-1".into(),
        text: "Hello <World> & \"you\" '\u{e9}\u{1F600}' &unknown; &".into(),
        x: 10.0,
        y: 20.0,
        font_size: 10.0,
        font_family: "Inter".into(),
        ..VectorText::default()
    });
    // Tspans and CDATA join into one line, white space collapses, the transform moves the anchor and scales the size.
    assert_eq!(doc.texts[1], VectorText {
        id: "text-2".into(),
        text: "a b c <d> &".into(),
        x: 11.0,
        y: 18.0,
        font_size: 40.0,
        fill: "#ff0000".into(),
        font_family: "Inter".into(),
        anchor: TextAnchor::Middle,
        ..VectorText::default()
    });
    assert_eq!((doc.texts[2].id.as_str(), doc.texts[2].text.as_str()), ("text-3", "  keep  "));
    assert_eq!(doc.texts[3], VectorText {
        id: "t".into(),
        text: "z".into(),
        x: 1.0,
        y: 2.0,
        font_size: 10.0,
        font_family: "'Fira Code', monospace".into(),
        anchor: TextAnchor::End,
        name: "Label".into(),
        opacity: 0.5,
        visible: false,
        locked: true,
        ..VectorText::default()
    });
    assert_eq!((doc.texts[4].text.as_str(), doc.texts[4].font_size, doc.texts[4].fill.as_str(), doc.texts[4].x, doc.texts[4].y), ("big", 20.0, "blue", 0.0, 0.0));
}

#[test]
fn import_skips_what_it_does_not_know() {
    let svg = r##"<svg viewBox="0 0 10 10" xmlns:xlink="http://www.w3.org/1999/xlink">
  <defs><rect id="hidden" width="5" height="5"/><linearGradient id="g"><stop offset="0"/></linearGradient></defs>
  <style>rect { fill: red } /* a &lt; b */</style>
  <style><![CDATA[ a > b { } <rect/> ]]></style>
  <metadata><rdf:RDF xmlns:rdf="x"><cc:Work/></rdf:RDF></metadata>
  <use xlink:href="#hidden"/>
  <clipPath id="c"><circle r="3"/></clipPath>
  <foo:bar><rect width="1" height="1"/></foo:bar>
  <image href="x.png" width="4" height="4"/>
  <svg:rect xmlns:svg="http://www.w3.org/2000/svg" width="2" height="2"/>
  <a xlink:href="x"><rect width="3" height="3" id="hidden"/></a>
  <switch><svg x="1" y="2"><rect width="4" height="4"/></svg></switch>
  <rect width="0" height="5"/>
  <rect width="5" height="-5"/>
  <circle r="0"/>
  <ellipse rx="5"/>
  <polygon points="1 1"/>
  <path/>
  <path d=""/>
  <path d="M0 0L5 5 nonsense"><title>tooltip</title><animate attributeName="d"/></path>
  <rect width="6" height="6" inkscape:label="Layer 1"/>
  stray text
</svg>
<!-- trailing comment -->
"##;
    let doc = import(svg);
    assert_eq!(path_ds(&doc), [rect_d(0.0, 0.0, 2.0, 2.0).as_str(), rect_d(0.0, 0.0, 3.0, 3.0).as_str(), rect_d(1.0, 2.0, 5.0, 6.0).as_str(), "M0 0L5 5", rect_d(0.0, 0.0, 6.0, 6.0).as_str()]);
    assert_eq!(path_ids(&doc), ["rect-1", "hidden", "rect-2", "path-1", "rect-3"]);
    assert_eq!(doc.paths[4].name, "Layer 1");
    assert!(doc.texts.is_empty());
    assert_eq!(doc.name, "");
    // An id used twice is given to the first element only.
    let doc = import(r#"<svg><rect id="a" width="1" height="1"/><rect id="a" width="2" height="2"/><text id="a">x</text><rect id=" " width="3" height="3"/></svg>"#);
    assert_eq!(path_ids(&doc), ["a", "rect-1", "rect-2"]);
    assert_eq!(doc.texts[0].id, "text-1");
    // A byte order mark and a namespace prefix on the root are fine.
    assert_eq!(import("\u{feff}<svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\"><svg:path d=\"M0 0L1 1\"/></svg:svg>").paths.len(), 1);
}

#[test]
fn import_errors_carry_the_byte_position() {
    let err = |svg: &str| import_svg(svg).unwrap_err();
    assert_eq!(err(""), SvgError { position: 0, kind: SvgErrorKind::NoSvgRoot });
    assert_eq!(err("just text"), SvgError { position: 9, kind: SvgErrorKind::NoSvgRoot });
    assert_eq!(err("<!-- only a comment -->"), SvgError { position: 23, kind: SvgErrorKind::NoSvgRoot });
    assert_eq!(err("<html></html>"), SvgError { position: 0, kind: SvgErrorKind::NoSvgRoot });
    assert_eq!(err("<?xml version='1.0'?>\n<html/>"), SvgError { position: 22, kind: SvgErrorKind::NoSvgRoot });
    assert_eq!(err("<svg><g></svg>"), SvgError { position: 8, kind: SvgErrorKind::MismatchedTag });
    assert_eq!(err("<svg></g>"), SvgError { position: 5, kind: SvgErrorKind::MismatchedTag });
    assert_eq!(err("</svg>"), SvgError { position: 0, kind: SvgErrorKind::MismatchedTag });
    assert_eq!(err("<svg><g>"), SvgError { position: 8, kind: SvgErrorKind::UnexpectedEnd });
    assert_eq!(err("<svg><!-- unterminated"), SvgError { position: 5, kind: SvgErrorKind::UnexpectedEnd });
    assert_eq!(err("<svg><![CDATA[ unterminated"), SvgError { position: 5, kind: SvgErrorKind::UnexpectedEnd });
    assert_eq!(err("<svg><rect x=\"1"), SvgError { position: 11, kind: SvgErrorKind::UnexpectedEnd });
    assert_eq!(err("<svg><rect "), SvgError { position: 5, kind: SvgErrorKind::UnexpectedEnd });
    assert_eq!(err("<svg><rect x=1/></svg>"), SvgError { position: 13, kind: SvgErrorKind::MalformedTag });
    assert_eq!(err("<svg><rect x y=\"1\"/></svg>"), SvgError { position: 11, kind: SvgErrorKind::MalformedTag });
    assert_eq!(err("<svg><></svg>"), SvgError { position: 5, kind: SvgErrorKind::MalformedTag });
    assert_eq!(err("<svg><rect / ></svg>"), SvgError { position: 11, kind: SvgErrorKind::MalformedTag });
    assert!(err("<svg><g>").to_string().contains("byte 8"));
    // An error in the path data of one element is not an error of the document.
    assert_eq!(import(r#"<svg><path d="M0 0L1 1 L"/><path d="garbage"/></svg>"#).paths.len(), 1);
}

/// A document that uses every field `to_svg` writes.
fn sample_doc() -> VectorDoc {
    let ring = parse("M20 20H180V180H20Z M60 60H140V140H60Z");
    VectorDoc {
        name: "Cart\u{e3}o <1> & \"2\"".into(),
        width: 320.0,
        height: 200.5,
        paths: vec![
            VectorPath { id: "bg".into(), d: rect_d(0.0, 0.0, 320.0, 200.5), fill: "#22d3ee".into(), stroke: "none".into(), stroke_width: 0.0, ..VectorPath::default() },
            VectorPath {
                id: "ring".into(),
                d: ring.to_svg_d(),
                fill: "rgba(255,0,0,0.5)".into(),
                stroke: "#000".into(),
                stroke_width: 2.5,
                name: "Anel <x> & \"y\" 'z'".into(),
                opacity: 0.25,
                visible: false,
                locked: true,
                fill_rule: FillRule::EvenOdd,
            },
            VectorPath { id: "wave".into(), d: "M0.1 0.2C1.5 -2.25 3.125 4.0625 5 0Q7.5 -3.3333333 10 0".into(), fill: "none".into(), stroke: "red".into(), stroke_width: 1.0, opacity: 0.3, ..VectorPath::default() },
        ],
        texts: vec![
            VectorText {
                id: "title".into(),
                text: " Ol\u{e1} <mundo> & \"cia\"  dois  espa\u{e7}os ".into(),
                x: 10.5,
                y: 20.25,
                font_size: 18.0,
                fill: "#ff0000".into(),
                font_family: "Inter, 'Segoe UI'".into(),
                anchor: TextAnchor::Middle,
                name: "T\u{ed}tulo".into(),
                opacity: 0.5,
                visible: false,
                locked: true,
            },
            VectorText { id: "note".into(), text: "fim".into(), x: -3.0, y: 0.0, anchor: TextAnchor::End, ..VectorText::default() },
        ],
        ..VectorDoc::default()
    }
}

#[test]
fn to_svg_is_a_clean_standalone_document() {
    let svg = sample_doc().to_svg();
    assert!(svg.starts_with(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 200.5">"#), "{svg}");
    assert!(svg.ends_with("</svg>"));
    assert!(svg.contains("<title>Cart\u{e3}o &lt;1&gt; &amp; &quot;2&quot;</title>"));
    // Hidden elements stay in the file, switched off; opacity is written only when it is not 1.
    assert!(svg.contains(r##"<path id="bg" d="M0 0L320 0L320 200.5L0 200.5Z" fill="#22d3ee" stroke="none" stroke-width="0"/>"##), "{svg}");
    assert!(svg.contains(r##"fill="rgba(255,0,0,0.5)" stroke="#000" stroke-width="2.5" fill-rule="evenodd" opacity="0.25" display="none" data-locked="true" data-name="Anel &lt;x&gt; &amp; &quot;y&quot; 'z'"/>"##), "{svg}");
    assert_eq!(svg.matches("opacity=").count(), 3);
    assert_eq!(svg.matches("display=\"none\"").count(), 2);
    // Text is escaped and keeps its spaces.
    assert!(svg.contains(r#" xml:space="preserve"> Olá &lt;mundo&gt; &amp; &quot;cia&quot;  dois  espaços </text>"#), "{svg}");
    assert!(svg.contains(r#"font-family="Inter, 'Segoe UI'" text-anchor="middle""#));
    // Nothing that could run or reach outside the file.
    for forbidden in ["<script", "href", "url(", "<!ENTITY", "javascript:"] {
        assert!(!svg.contains(forbidden), "{forbidden}");
    }
    // A paint that points outside the file is written as none; numbers that are not finite as 0.
    let mut doc = VectorDoc::default();
    doc.paths.push(VectorPath { id: "p".into(), d: "M0 0L1 1".into(), fill: "url(http://example.com/x.svg#g)".into(), stroke: "  ".into(), stroke_width: f32::NAN, opacity: f32::NAN, ..VectorPath::default() });
    doc.width = f32::INFINITY;
    assert_eq!(doc.to_svg(), r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 0 256"><title>Novo Vetor</title><path id="p" d="M0 0L1 1" fill="none" stroke="none" stroke-width="0"/></svg>"#);
}

#[test]
fn export_import_round_trip() {
    // Everything `to_svg` writes is read back as it was.
    let doc = sample_doc();
    assert_eq!(import(&doc.to_svg()), doc);
    let empty = VectorDoc { name: String::new(), ..VectorDoc::default() };
    assert_eq!(import(&empty.to_svg()), empty);

    let mut rng = Rng::new(0x5a5a);
    for case in 0..100 {
        let mut doc = VectorDoc { name: format!("doc {case}"), width: rng.range(1.0, 2000.0), height: rng.range(1.0, 2000.0), ..VectorDoc::default() };
        for i in 0..rng.below(6) {
            let outline = { let n = 1 + rng.below(3); random_path(&mut rng, n, None) };
            doc.paths.push(VectorPath {
                id: format!("p{i}"),
                d: outline.to_svg_d(),
                fill: ["none", "#abcdef", "rgb(1, 2, 3)", "tomato"][rng.below(4)].into(),
                stroke: ["none", "#123", "black"][rng.below(3)].into(),
                stroke_width: rng.range(0.0, 20.0),
                name: if rng.chance(2) { format!("camada <{i}> & \"x\"") } else { String::new() },
                opacity: if rng.chance(2) { 1.0 } else { rng.range(0.0, 1.0) },
                visible: !rng.chance(4),
                locked: rng.chance(4),
                fill_rule: if rng.chance(2) { FillRule::EvenOdd } else { FillRule::NonZero },
            });
        }
        for i in 0..rng.below(3) {
            doc.texts.push(VectorText {
                id: format!("t{i}"),
                text: format!("texto {i} <&> \"'\u{e7}\u{e3}o"),
                x: rng.range(-100.0, 100.0),
                y: rng.range(-100.0, 100.0),
                font_size: rng.range(1.0, 99.0),
                fill: "#101010".into(),
                font_family: if rng.chance(2) { "Archivo".into() } else { String::new() },
                anchor: [TextAnchor::Start, TextAnchor::Middle, TextAnchor::End][rng.below(3)],
                name: String::new(),
                opacity: if rng.chance(2) { 1.0 } else { rng.range(0.0, 1.0) },
                visible: !rng.chance(4),
                locked: rng.chance(4),
            });
        }
        let svg = doc.to_svg();
        assert_eq!(import(&svg), doc, "case {case}:\n{svg}");
    }
}

const COMPLEX_SVG: &str = r##"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="10 10 300 200" fill="none" stroke="currentColor" stroke-width="2">
  <title>  Complex   drawing </title>
  <defs><linearGradient id="g"><stop offset="0" stop-color="red"/></linearGradient></defs>
  <g id="layer" transform="translate(20 30) rotate(30) scale(1.5 .75)" opacity="0.5" fill="#ffcc00">
    <rect x="5" y="5" width="40" height="20" rx="4" ry="6" data-name="Card"/>
    <circle cx="10" cy="10" r="8" style="fill:rgb(10 20 30 / 50%);stroke:none" fill-opacity=".5"/>
    <g transform="matrix(0.5 0.1 -0.2 0.8 3 4)" display="none">
      <path d="M0 0c10 0 10 10 0 10s-10-10 0-10zm20 0a5 8 30 1 0 10 5t5 5 5-5" fill-rule="evenodd" opacity=".5"/>
      <polyline points="0,0 10,5 20,-5 30,0" stroke-width="0.5"/>
    </g>
    <text x="3" y="40" font-size="12" font-family="Archivo" text-anchor="middle" fill="blue">Caf&#233; <tspan>&amp; ch&#xe1;</tspan></text>
  </g>
  <ellipse cx="150" cy="100" rx="60" ry="30" fill="url(#g)" data-locked="true"/>
  <line x1="10" y1="10" x2="310" y2="210"/>
  <polygon points="100,10 40,198 190,78 10,78 160,198" fill="lime" fill-rule="evenodd" visibility="hidden"/>
  <text x="20" y="30" xml:space="preserve" stroke="none" fill="#333">  two  spaces  </text>
</svg>"##;

#[test]
fn import_export_import_round_trip() {
    let first = import(COMPLEX_SVG);
    assert_eq!((first.name.as_str(), first.width, first.height), ("Complex drawing", 300.0, 200.0));
    assert_eq!(path_ids(&first), ["rect-1", "circle-1", "path-1", "polyline-1", "ellipse-1", "line-1", "polygon-1"]);
    assert_eq!(first.texts.len(), 2);
    assert_eq!((first.paths[0].name.as_str(), first.paths[0].fill.as_str(), first.paths[0].stroke.as_str(), first.paths[0].opacity), ("Card", "#ffcc00", "#000000", 0.5));
    assert_eq!(first.paths[1].fill, "#0a141e40");
    assert_eq!((first.paths[2].visible, first.paths[2].opacity, first.paths[2].fill_rule), (false, 0.25, FillRule::EvenOdd));
    assert_eq!((first.paths[4].fill.as_str(), first.paths[4].locked), ("url(#g)", true));
    assert_eq!(first.gradients.len(), 1);
    assert_eq!(first.gradients[0].id, "g");
    assert_eq!(first.paths[5].d, "M0 0L300 200");
    assert!(!first.paths[6].visible);
    assert_eq!((first.texts[0].text.as_str(), first.texts[0].anchor, first.texts[0].fill.as_str(), first.texts[0].opacity), ("Caf\u{e9} & ch\u{e1}", TextAnchor::Middle, "blue", 0.5));
    assert_eq!((first.texts[1].text.as_str(), first.texts[1].x, first.texts[1].y), ("  two  spaces  ", 10.0, 20.0));
    // The group transform is baked in: the rectangle's first point is (9,5) scaled, turned by 30 degrees and moved,
    // then shifted by the view box origin.
    let m = Affine2::translate(-10.0, -10.0)
        .multiply(&Affine2::translate(20.0, 30.0))
        .multiply(&Affine2::rotate_deg(30.0))
        .multiply(&Affine2::scale(1.5, 0.75));
    assert_vec_near(only(&parse(&first.paths[0].d)).start, m.apply(p(9.0, 5.0)), 1.0e-4);
    assert_near(first.paths[0].stroke_width, 2.0 * (1.5f32 * 0.75).sqrt(), 1.0e-5);
    assert_near(first.texts[0].font_size, 12.0 * (1.5f32 * 0.75).sqrt(), 1.0e-5);
    assert_vec_near(p(first.texts[0].x, first.texts[0].y), m.apply(p(3.0, 40.0)), 1.0e-4);
    // Every outline parses again and holds only finite numbers.
    for path in &first.paths {
        let outline = parse(&path.d);
        assert!(!outline.is_empty());
        assert_eq!(outline.to_svg_d(), path.d);
    }

    // Exporting and importing again changes nothing, however often.
    let exported = first.to_svg();
    let second = import(&exported);
    assert_eq!(second, first);
    assert_eq!(second.to_svg(), exported);
}

#[test]
fn import_never_panics_on_damaged_files() {
    // Cut the file at every byte.
    for end in 0..COMPLEX_SVG.len() {
        if COMPLEX_SVG.is_char_boundary(end) {
            let _ = import_svg(&COMPLEX_SVG[..end]);
        }
    }
    // Damage single characters.
    let mut rng = Rng::new(0xdead);
    let noise: Vec<char> = "<>/=\"'&;!-[]? \n#x0\u{e9}".chars().collect();
    let chars: Vec<char> = COMPLEX_SVG.chars().collect();
    let mut parsed = 0;
    for _ in 0..2000 {
        let mut damaged = chars.clone();
        for _ in 0..1 + rng.below(3) {
            let at = rng.below(damaged.len());
            match rng.below(3) {
                0 => damaged[at] = noise[rng.below(noise.len())],
                1 => {
                    damaged.remove(at);
                }
                _ => damaged.insert(at, noise[rng.below(noise.len())]),
            }
        }
        let text: String = damaged.into_iter().collect();
        match import_svg(&text) {
            Ok(doc) => {
                parsed += 1;
                for path in &doc.paths {
                    assert!(parse_path(&path.d).is_ok(), "imported path data does not parse: {}", path.d);
                }
            }
            Err(e) => assert!(e.position <= text.len()),
        }
    }
    assert!(parsed > 100, "only {parsed} damaged files still parsed");
}

// ---------------------------------------------------------------------------
// Saved files
// ---------------------------------------------------------------------------

#[test]
fn documents_survive_serde_and_old_files() {
    // A file written before layer names, opacity, visibility, locks, fill rules and texts existed.
    let old = r##"{"name":"Logo","width":64.0,"height":32.0,"paths":[{"id":"a","d":"M0 0L1 1","fill":"#fff","stroke":"none","stroke_width":2.0}]}"##;
    let doc: VectorDoc = serde_json::from_str(old).unwrap();
    assert_eq!((doc.name.as_str(), doc.width, doc.height), ("Logo", 64.0, 32.0));
    assert_eq!(doc.paths, [VectorPath { id: "a".into(), d: "M0 0L1 1".into(), fill: "#fff".into(), stroke: "none".into(), stroke_width: 2.0, ..VectorPath::default() }]);
    assert_eq!((doc.paths[0].name.as_str(), doc.paths[0].opacity, doc.paths[0].visible, doc.paths[0].locked, doc.paths[0].fill_rule), ("", 1.0, true, false, FillRule::NonZero));
    assert!(doc.texts.is_empty());
    let bare: VectorDoc = serde_json::from_str(r#"{"name":"x","width":1.0,"height":2.0}"#).unwrap();
    assert!(bare.paths.is_empty() && bare.texts.is_empty());
    // A text needs only its id, characters and position.
    let text: VectorText = serde_json::from_str(r#"{"id":"t","text":"oi","x":1.0,"y":2.0}"#).unwrap();
    assert_eq!(text, VectorText { id: "t".into(), text: "oi".into(), x: 1.0, y: 2.0, ..VectorText::default() });
    assert_eq!((text.font_size, text.fill.as_str(), text.anchor, text.opacity, text.visible), (16.0, "#000000", TextAnchor::Start, 1.0, true));

    // The whole document, and the engine's own data, round trip through JSON.
    let doc = sample_doc();
    let json = serde_json::to_string(&doc).unwrap();
    assert_eq!(serde_json::from_str::<VectorDoc>(&json).unwrap(), doc);
    assert!(json.contains(r#""fill_rule":"evenodd""#) && json.contains(r#""anchor":"middle""#), "{json}");
    let outline = parse("M0 0C1 2 3 4 5 6Q7 8 9 10L11 12ZM20 20L30 30");
    let json = serde_json::to_string(&outline).unwrap();
    assert_eq!(serde_json::from_str::<PathData>(&json).unwrap(), outline);
    let nodes = outline.node_path(0).unwrap();
    let json = serde_json::to_string(&nodes).unwrap();
    assert_eq!(serde_json::from_str::<NodePath>(&json).unwrap(), nodes);
    let matrix = Affine2::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
    assert_eq!(serde_json::from_str::<Affine2>(&serde_json::to_string(&matrix).unwrap()).unwrap(), matrix);
    let selection = vec![VectorItem::Path(3), VectorItem::Text(0)];
    assert_eq!(serde_json::from_str::<Vec<VectorItem>>(&serde_json::to_string(&selection).unwrap()).unwrap(), selection);
    let colour = Rgba::new(1, 2, 3, 4);
    assert_eq!(serde_json::from_str::<Rgba>(&serde_json::to_string(&colour).unwrap()).unwrap(), colour);
}

#[test]
fn gradients_and_images_round_trip_and_stay_safe() {
    use creative::vector_edit::{GradientKind, GradientStop, GradientUnits, VectorGradient, VectorImage};

    let mut doc = VectorDoc { name: "Gradients".into(), width: 128.0, height: 128.0, ..VectorDoc::default() };
    vector::upsert_gradient(
        &mut doc,
        VectorGradient {
            id: "hero".into(),
            kind: GradientKind::Linear { x1: 0.0, y1: 0.0, x2: 1.0, y2: 1.0 },
            units: GradientUnits::ObjectBoundingBox,
            stops: vec![
                GradientStop { offset: 0.0, color: "#22d3ee".into(), opacity: 1.0 },
                GradientStop { offset: 1.0, color: "#6366f1".into(), opacity: 0.8 },
            ],
        },
    );
    vector::upsert_gradient(
        &mut doc,
        VectorGradient {
            id: "glow".into(),
            kind: GradientKind::Radial { cx: 0.5, cy: 0.5, r: 0.5, fx: Some(0.35), fy: Some(0.35) },
            units: GradientUnits::ObjectBoundingBox,
            stops: vec![
                GradientStop { offset: 0.0, color: "#ffffff".into(), opacity: 0.9 },
                GradientStop { offset: 1.0, color: "#000000".into(), opacity: 0.0 },
            ],
        },
    );
    let img = vector::add_image(
        &mut doc,
        VectorImage {
            id: "ref-1".into(),
            name: "Trace".into(),
            x: 8.0,
            y: 12.0,
            width: 64.0,
            height: 64.0,
            opacity: 0.5,
            visible: true,
            locked: false,
            reference: true,
            mime: "image/png".into(),
            data_b64: "iVBORw0KGgo=".into(),
        },
    );
    let item = vector::add_path(&mut doc, &PathData::rect(rect2(10.0, 10.0, 90.0, 90.0), 8.0, 8.0), "card");
    doc.paths[0].fill = "url(#hero)".into();
    doc.paths[0].stroke = "url(#glow)".into();
    doc.paths[0].stroke_width = 2.0;

    assert_eq!(vector::hit_test(&doc, p(50.0, 50.0), 1.0), Some(item));
    assert_eq!(vector::move_items(&mut doc, &[img], p(4.0, -2.0)), 1);
    assert_eq!((doc.images[0].x, doc.images[0].y), (12.0, 10.0));

    let clean = doc.to_svg();
    assert!(clean.contains("<linearGradient id=\"hero\""));
    assert!(clean.contains("<radialGradient id=\"glow\""));
    assert!(clean.contains("fill=\"url(#hero)\""));
    assert!(!clean.contains("data-reference"));

    let with_ref = doc.to_svg_with_options(true);
    assert!(with_ref.contains("data-reference=\"true\""));
    let back = import(&with_ref);
    assert_eq!(back, doc);

    doc.paths.push(VectorPath {
        id: "bad".into(),
        d: "M0 0L10 10".into(),
        fill: "url(https://evil.example/x.svg#hero)".into(),
        stroke: "url(#missing)".into(),
        ..VectorPath::default()
    });
    let safe = doc.to_svg();
    assert!(!safe.contains("evil.example"));
    assert!(!safe.contains("#missing"));
}
