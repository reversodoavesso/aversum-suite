//! Headless vector engine of **Glifora Vector**: paths in document px, Y down.
//!
//! The document is [`VectorDoc`], plain serializable data that lives in [`crate::bridge`] and is
//! re-exported here: a list of [`VectorPath`] (SVG path data in `d`, painted in order, index 0 at
//! the back) and a list of [`VectorText`] painted on top. This module holds everything the editor
//! does with it and keeps no state of its own: a call takes its input, checks it, and either does
//! its work and says what changed, or returns `None`/`false`/an error and changes nothing.
//!
//! # API tour
//!
//! * **Path data**: [`parse_path`] turns any SVG `d` string into a [`PathData`] (absolute
//!   [`Subpath`]s of [`PathSeg`] lines, quadratics and cubics; arcs become cubics) or a
//!   [`PathError`] with a byte position; [`parse_path_lenient`] keeps what came before an error.
//!   [`PathData::to_svg_d`] prints it back without loss. [`PathData::commands`] is the flat
//!   `MoveTo/LineTo/QuadTo/CubicTo/Close` list a renderer walks, and `move_to`/`line_to`/
//!   `quad_to`/`cubic_to`/`close` build a path step by step (pen tool).
//! * **Geometry**: [`PathData::flatten`] (polylines for the renderer), [`PathData::bbox`] (exact,
//!   from the Bezier extrema), [`PathData::length`], [`PathData::point_at`],
//!   [`PathData::point_at_length`], [`PathData::nearest`] (a [`PathHit`]), [`PathData::winding`],
//!   [`PathData::hit_fill`] and [`PathData::hit_stroke`]. One resolved segment is a [`Curve`].
//! * **Transforms**: [`Affine2`] and [`PathData::transform`], with [`PathData::translate`],
//!   [`PathData::scale_about`], [`PathData::rotate_about`] and [`PathData::fit_to_rect`] (what
//!   dragging a resize handle calls; [`Affine2::rect_to_rect_flipped`] when the handle crosses over).
//! * **Node editing**: [`NodePath`] is one subpath seen as anchors with handles ([`PathNode`],
//!   [`NodeKind`]): [`NodePath::hit`], [`NodePath::move_node`], [`NodePath::move_handle`],
//!   [`NodePath::insert_node`], [`NodePath::delete_node`], [`NodePath::set_kind`],
//!   [`NodePath::close`], [`NodePath::open`], [`NodePath::open_at`], [`NodePath::reverse`].
//!   [`PathData::edit_nodes`] converts a subpath, runs your closure on it and writes it back.
//! * **Shapes**: [`PathData::rect`], [`PathData::ellipse`], [`PathData::line`],
//!   [`PathData::polyline`], [`PathData::polygon`], [`PathData::regular_polygon`],
//!   [`PathData::star`], and [`arc_to_cubics`] for an arc tool.
//! * **Colour**: [`parse_color`] gives the [`Rgba`] of a `fill`/`stroke` string, [`is_painted`]
//!   says whether it paints anything, [`Rgba::to_hex`] writes one back.
//! * **Document** (`&mut VectorDoc`, items named by [`VectorItem`]): [`add_path`], [`add_text`],
//!   [`unique_id`], [`find_item`], [`item_path`], [`set_item_path`], [`reorder`], [`duplicate`],
//!   [`delete`], [`delete_many`], [`rename`], [`move_items`], [`transform_items`], [`align`],
//!   [`align_to_rect`], [`distribute`], [`item_bbox`], [`selection_bbox`], [`hit_test`],
//!   [`hit_test_all`], [`items_in_rect`]. Style, visibility and lock are plain fields of the
//!   elements: set them directly.
//! * **Exchange**: [`VectorDoc::to_svg`] writes a standalone SVG and [`import_svg`] reads the
//!   common subset of SVG back, baking transforms into the path data ([`parse_transform`]).
//!
//! A typical sequence from the editor, which keeps a `creative::history::History<VectorDoc>` and
//! pushes a clone of the document after each successful edit:
//!
//! ```
//! use creative::geom2d::{Rect2, Vec2};
//! use creative::vector_edit::{self as vector, AlignMode, HandleSide, PathData, VectorDoc, VectorItem, ZMove};
//!
//! let mut doc = VectorDoc::default();
//! // Shape tools: build the outline, then add it to the document (it gets a unique id).
//! let card = PathData::rect(Rect2::from_points(Vec2::new(20.0, 20.0), Vec2::new(120.0, 80.0)), 8.0, 8.0);
//! let card = vector::add_path(&mut doc, &card, "rect");
//! let dot = vector::add_path(&mut doc, &PathData::ellipse(Vec2::new(200.0, 50.0), 10.0, 10.0), "ellipse");
//! doc.paths[0].fill = "#22d3ee".into();
//! // Select tool: what is under the cursor, then drag it.
//! assert_eq!(vector::hit_test(&doc, Vec2::new(60.0, 50.0), 2.0), Some(card));
//! vector::move_items(&mut doc, &[card], Vec2::new(5.0, 0.0));
//! // Resize handle: fit the outline to the rectangle being dragged.
//! let mut outline = vector::item_path(&doc, card).unwrap();
//! outline.fit_to_rect(Rect2::from_points(Vec2::new(25.0, 20.0), Vec2::new(225.0, 140.0)));
//! vector::set_item_path(&mut doc, card, &outline);
//! // Node tool: find the segment under the cursor, add a node there and pull it and its handle.
//! let hit = outline.nearest(Vec2::new(125.0, 19.0)).unwrap();
//! outline.edit_nodes(hit.subpath, |nodes| {
//!     let node = nodes.insert_node(hit.segment, hit.t).unwrap();
//!     nodes.move_node(node, Vec2::new(125.0, 10.0));
//!     nodes.move_handle(node, HandleSide::Out, Vec2::new(150.0, 10.0));
//! });
//! vector::set_item_path(&mut doc, card, &outline);
//! // Painting: polylines within a quarter of a pixel, colours as RGBA.
//! let _polylines = outline.flatten(0.25);
//! let _fill = vector::parse_color(&doc.paths[0].fill).unwrap();
//! // Arrange.
//! vector::align(&mut doc, &[card, dot], AlignMode::Middle);
//! assert_eq!(vector::reorder(&mut doc, card, ZMove::ToFront), Some(VectorItem::Path(1)));
//! // Exchange.
//! let svg = doc.to_svg();
//! assert_eq!(vector::import_svg(&svg).unwrap(), doc);
//! ```
//!
//! # Conventions
//!
//! * Document space is px with X to the right and Y **down**, as in SVG. Angles of [`Affine2`]
//!   are radians (`rotate_deg` takes degrees); a positive angle turns the X axis towards the Y
//!   axis, which is clockwise on screen.
//! * A [`Subpath`] is a start point and its segments. `closed` adds the straight closing line
//!   back to the start when the last segment does not already end there. Segment `i` runs from
//!   point `i` to point `i + 1`; the closing line, when there is one, is the last index. The same
//!   numbering is used by [`PathHit::segment`], [`Subpath::curve`] and [`NodePath::insert_node`].
//! * A [`VectorItem`] is an index into `doc.paths` or `doc.texts`. Texts always paint above
//!   paths. Functions that shift indices return the new item; keep ids ([`find_item`]) if a
//!   selection must outlive them.
//! * Locked elements cannot be picked on the canvas ([`hit_test`], [`items_in_rect`]) and are
//!   not moved by [`move_items`], [`transform_items`], [`align`] or [`distribute`]; they can
//!   still be reordered, renamed, duplicated and deleted from the layer list.
//! * Text has no font metrics here: its box is an estimate ([`text_bbox`]).
//! * Nothing here panics on bad input: parsers return `Result`/`Option`, indices out of range and
//!   numbers that are not finite make an operation return `None`/`false`/`0` and change nothing.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

pub use crate::bridge::{
    FillRule, GradientKind, GradientStop, GradientUnits, TextAnchor, VectorDoc, VectorGradient,
    VectorImage, VectorPath, VectorText, local_gradient_ref,
};
use crate::geom2d::{Rect2, Vec2};

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Tolerance used when a caller passes one that is not a positive finite number.
pub const DEFAULT_FLATTEN_TOLERANCE: f32 = 0.25;

/// Deepest subdivision of one curve while flattening (4096 pieces).
const MAX_FLATTEN_DEPTH: u32 = 12;

fn lerp(a: Vec2, b: Vec2, t: f32) -> Vec2 {
    Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn finite(p: Vec2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

fn clamp01(t: f32) -> f32 {
    if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 }
}

fn point_rect(p: Vec2) -> Rect2 {
    Rect2 { min: p, max: p }
}

fn grow_rect(r: &mut Rect2, p: Vec2) {
    r.min.x = r.min.x.min(p.x);
    r.min.y = r.min.y.min(p.y);
    r.max.x = r.max.x.max(p.x);
    r.max.y = r.max.y.max(p.y);
}

fn sane_tolerance(tolerance: f32) -> f32 {
    if tolerance.is_finite() && tolerance > 0.0 { tolerance.max(1.0e-4) } else { DEFAULT_FLATTEN_TOLERANCE }
}

// ---------------------------------------------------------------------------
// Path data model
// ---------------------------------------------------------------------------

/// One drawing step of a [`Subpath`]; it starts where the previous step ended.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PathSeg {
    /// Straight line to the point.
    LineTo(Vec2),
    /// Quadratic Bezier: control point, end point.
    QuadTo(Vec2, Vec2),
    /// Cubic Bezier: first control point, second control point, end point.
    CubicTo(Vec2, Vec2, Vec2),
}

impl PathSeg {
    /// Point where the step ends.
    pub fn end(&self) -> Vec2 {
        match *self {
            PathSeg::LineTo(p) | PathSeg::QuadTo(_, p) | PathSeg::CubicTo(_, _, p) => p,
        }
    }
}

/// One continuous outline of a [`PathData`]: a start point, its segments and whether it is closed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Subpath {
    /// Point of the move-to that begins the outline.
    pub start: Vec2,
    /// Drawing steps in order.
    #[serde(default)]
    pub segments: Vec<PathSeg>,
    /// A closed outline ends with a straight line back to `start` (SVG `Z`).
    #[serde(default)]
    pub closed: bool,
}

impl Subpath {
    /// Open outline holding only its start point.
    pub fn new(start: Vec2) -> Self {
        Self { start, segments: Vec::new(), closed: false }
    }

    /// Point where the last segment ends (`start` when there is none).
    pub fn end(&self) -> Vec2 {
        self.segments.last().map_or(self.start, PathSeg::end)
    }

    /// True when closing adds a line of its own, because the last segment does not end on `start`.
    pub fn has_closing_line(&self) -> bool {
        self.closed && self.end() != self.start
    }

    /// Number of resolved segments, counting the closing line when there is one.
    pub fn curve_count(&self) -> usize {
        self.segments.len() + usize::from(self.has_closing_line())
    }

    /// Resolved segment `index` with its own start point; the closing line is the last index.
    pub fn curve(&self, index: usize) -> Option<Curve> {
        if index < self.segments.len() {
            let from = if index == 0 { self.start } else { self.segments[index - 1].end() };
            Some(match self.segments[index] {
                PathSeg::LineTo(p) => Curve::Line(from, p),
                PathSeg::QuadTo(c, p) => Curve::Quad(from, c, p),
                PathSeg::CubicTo(c1, c2, p) => Curve::Cubic(from, c1, c2, p),
            })
        } else if index == self.segments.len() && self.has_closing_line() {
            Some(Curve::Line(self.end(), self.start))
        } else {
            None
        }
    }

    /// Every resolved segment in order, the closing line last.
    pub fn curves(&self) -> Vec<Curve> {
        (0..self.curve_count()).filter_map(|i| self.curve(i)).collect()
    }
}

/// One step of the flat command list a renderer walks (see [`PathData::commands`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PathCommand {
    /// Begin a new outline at the point.
    MoveTo(Vec2),
    /// Straight line to the point.
    LineTo(Vec2),
    /// Quadratic Bezier: control point, end point.
    QuadTo(Vec2, Vec2),
    /// Cubic Bezier: first control point, second control point, end point.
    CubicTo(Vec2, Vec2, Vec2),
    /// Close the current outline with a line back to its start.
    Close,
}

/// Parsed path: absolute subpaths of lines, quadratics and cubics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PathData {
    /// The outlines in drawing order.
    #[serde(default)]
    pub subpaths: Vec<Subpath>,
}

impl PathData {
    /// Empty path.
    pub fn new() -> Self {
        Self::default()
    }

    /// True when the path draws nothing: no subpath has a segment or is closed.
    pub fn is_empty(&self) -> bool {
        self.subpaths.iter().all(|s| s.segments.is_empty() && !s.closed)
    }

    /// Begin a new subpath at `p` (pen tool: first click).
    pub fn move_to(&mut self, p: Vec2) -> &mut Self {
        self.subpaths.push(Subpath::new(p));
        self
    }

    /// Append a straight line to `p`; without a subpath it only begins one at `p`.
    pub fn line_to(&mut self, p: Vec2) -> &mut Self {
        if let Some(s) = self.open_subpath(p) {
            s.segments.push(PathSeg::LineTo(p));
        }
        self
    }

    /// Append a quadratic Bezier with control `c` ending at `p`.
    pub fn quad_to(&mut self, c: Vec2, p: Vec2) -> &mut Self {
        if let Some(s) = self.open_subpath(p) {
            s.segments.push(PathSeg::QuadTo(c, p));
        }
        self
    }

    /// Append a cubic Bezier with controls `c1`, `c2` ending at `p`.
    pub fn cubic_to(&mut self, c1: Vec2, c2: Vec2, p: Vec2) -> &mut Self {
        if let Some(s) = self.open_subpath(p) {
            s.segments.push(PathSeg::CubicTo(c1, c2, p));
        }
        self
    }

    /// Close the current subpath; a segment added afterwards starts a new subpath at the same start point.
    pub fn close(&mut self) -> &mut Self {
        if let Some(s) = self.subpaths.last_mut() {
            s.closed = true;
        }
        self
    }

    /// Subpath a new segment goes to. `None` means there was none: one was begun at `p` and the segment is dropped.
    fn open_subpath(&mut self, p: Vec2) -> Option<&mut Subpath> {
        match self.subpaths.last() {
            None => {
                self.subpaths.push(Subpath::new(p));
                None
            }
            Some(last) if last.closed => {
                let start = last.start;
                self.subpaths.push(Subpath::new(start));
                self.subpaths.last_mut()
            }
            Some(_) => self.subpaths.last_mut(),
        }
    }

    /// Flat command list: `MoveTo`, the segments, then `Close` for a closed subpath.
    pub fn commands(&self) -> Vec<PathCommand> {
        let mut out = Vec::new();
        for s in &self.subpaths {
            out.push(PathCommand::MoveTo(s.start));
            for seg in &s.segments {
                out.push(match *seg {
                    PathSeg::LineTo(p) => PathCommand::LineTo(p),
                    PathSeg::QuadTo(c, p) => PathCommand::QuadTo(c, p),
                    PathSeg::CubicTo(c1, c2, p) => PathCommand::CubicTo(c1, c2, p),
                });
            }
            if s.closed {
                out.push(PathCommand::Close);
            }
        }
        out
    }

    /// Build a path from a flat command list (the inverse of [`PathData::commands`]).
    pub fn from_commands(commands: &[PathCommand]) -> Self {
        let mut path = Self::new();
        for c in commands {
            match *c {
                PathCommand::MoveTo(p) => path.move_to(p),
                PathCommand::LineTo(p) => path.line_to(p),
                PathCommand::QuadTo(c, p) => path.quad_to(c, p),
                PathCommand::CubicTo(c1, c2, p) => path.cubic_to(c1, c2, p),
                PathCommand::Close => path.close(),
            };
        }
        path
    }

    /// The same path without the subpaths that draw nothing (a move-to alone).
    pub fn normalized(&self) -> Self {
        Self { subpaths: self.subpaths.iter().filter(|s| !s.segments.is_empty() || s.closed).cloned().collect() }
    }

    /// Print as SVG path data, absolute and without loss: `parse_path(&p.to_svg_d())` gives `p.normalized()` back.
    ///
    /// The format is stable: one letter per segment (`M`, `L`, `Q`, `C`, `Z`), numbers separated
    /// by one space and written with the fewest digits that read back as the same `f32`.
    pub fn to_svg_d(&self) -> String {
        self.print(None)
    }

    /// Print as SVG path data with at most `decimals` digits after the point (capped at 9): smaller, but lossy.
    pub fn to_svg_d_rounded(&self, decimals: usize) -> String {
        self.print(Some(decimals.min(9)))
    }

    fn print(&self, decimals: Option<usize>) -> String {
        let mut out = String::new();
        let num = |out: &mut String, v: f32| write_number(out, v, decimals);
        let pt = |out: &mut String, p: Vec2| {
            num(out, p.x);
            out.push(' ');
            num(out, p.y);
        };
        for s in &self.subpaths {
            if s.segments.is_empty() && !s.closed {
                continue;
            }
            out.push('M');
            pt(&mut out, s.start);
            for seg in &s.segments {
                match *seg {
                    PathSeg::LineTo(p) => {
                        out.push('L');
                        pt(&mut out, p);
                    }
                    PathSeg::QuadTo(c, p) => {
                        out.push('Q');
                        pt(&mut out, c);
                        out.push(' ');
                        pt(&mut out, p);
                    }
                    PathSeg::CubicTo(c1, c2, p) => {
                        out.push('C');
                        pt(&mut out, c1);
                        out.push(' ');
                        pt(&mut out, c2);
                        out.push(' ');
                        pt(&mut out, p);
                    }
                }
            }
            if s.closed {
                out.push('Z');
            }
        }
        out
    }
}

/// Write one coordinate: shortest exact form, or rounded to `decimals`; never `-0`, NaN or infinity.
fn write_number(out: &mut String, v: f32, decimals: Option<usize>) {
    if !v.is_finite() || v == 0.0 {
        out.push('0');
        return;
    }
    match decimals {
        None => {
            let _ = write!(out, "{v}");
        }
        Some(d) => {
            let text = format!("{v:.d$}");
            let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { text.as_str() };
            out.push_str(if text == "-0" || text.is_empty() { "0" } else { text });
        }
    }
}

// ---------------------------------------------------------------------------
// SVG path `d` parser
// ---------------------------------------------------------------------------

/// What is wrong with a path data string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathErrorKind {
    /// The data does not begin with `M` or `m`.
    ExpectedMoveTo,
    /// A command letter was expected (for example a number follows `Z`).
    ExpectedCommand,
    /// A letter that is not a path command.
    UnknownCommand(char),
    /// A number was expected.
    ExpectedNumber,
    /// An arc flag (`0` or `1`) was expected.
    ExpectedFlag,
    /// A number or a coordinate computed from it does not fit an `f32`.
    NumberOutOfRange,
}

/// Error of [`parse_path`]: what is wrong and the byte offset in the string where it was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathError {
    /// Byte offset into the parsed string.
    pub position: usize,
    /// What was wrong there.
    pub kind: PathErrorKind,
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            PathErrorKind::ExpectedMoveTo => write!(f, "path data must begin with a move-to (byte {})", self.position),
            PathErrorKind::ExpectedCommand => write!(f, "expected a path command at byte {}", self.position),
            PathErrorKind::UnknownCommand(c) => write!(f, "unknown path command `{c}` at byte {}", self.position),
            PathErrorKind::ExpectedNumber => write!(f, "expected a number at byte {}", self.position),
            PathErrorKind::ExpectedFlag => write!(f, "expected an arc flag (0 or 1) at byte {}", self.position),
            PathErrorKind::NumberOutOfRange => write!(f, "number out of range at byte {}", self.position),
        }
    }
}

impl std::error::Error for PathError {}

/// Parse SVG path data (every command, relative forms, implicit repetition, arcs) into absolute subpaths.
///
/// An empty or blank string is an empty path. A move-to that draws nothing is dropped.
pub fn parse_path(d: &str) -> Result<PathData, PathError> {
    match parse_path_lenient(d) {
        (path, None) => Ok(path),
        (_, Some(error)) => Err(error),
    }
}

/// Parse like [`parse_path`] but keep what was read before an error, as SVG renderers do.
pub fn parse_path_lenient(d: &str) -> (PathData, Option<PathError>) {
    let mut parser = PathParser::new(d);
    let error = parser.run().err();
    let mut subpaths = parser.out;
    subpaths.retain(|s| !s.segments.is_empty() || s.closed);
    (PathData { subpaths }, error)
}

struct PathParser<'a> {
    s: &'a [u8],
    i: usize,
    /// Current point, kept in `f64` so long relative chains do not drift.
    cur: (f64, f64),
    /// Start of the current subpath.
    start: (f64, f64),
    /// Second control point of the previous command when it was a cubic.
    cubic_ctrl: Option<(f64, f64)>,
    /// Control point of the previous command when it was a quadratic.
    quad_ctrl: Option<(f64, f64)>,
    out: Vec<Subpath>,
    /// True while the last subpath of `out` takes new segments.
    open: bool,
}

impl<'a> PathParser<'a> {
    fn new(d: &'a str) -> Self {
        Self { s: d.as_bytes(), i: 0, cur: (0.0, 0.0), start: (0.0, 0.0), cubic_ctrl: None, quad_ctrl: None, out: Vec::new(), open: false }
    }

    fn err<T>(&self, position: usize, kind: PathErrorKind) -> Result<T, PathError> {
        Err(PathError { position, kind })
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn skip_wsp(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0c)) {
            self.i += 1;
        }
    }

    /// Skip white space and at most one comma; true when a comma was there.
    fn skip_comma_wsp(&mut self) -> bool {
        self.skip_wsp();
        if self.peek() == Some(b',') {
            self.i += 1;
            self.skip_wsp();
            true
        } else {
            false
        }
    }

    fn at_number_start(&self) -> bool {
        matches!(self.peek(), Some(b'0'..=b'9' | b'.' | b'+' | b'-'))
    }

    fn number(&mut self) -> Result<f64, PathError> {
        let start = self.i;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let mut digits = 0;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.i += 1;
            digits += 1;
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            self.i = start;
            return self.err(start, PathErrorKind::ExpectedNumber);
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let mut j = self.i + 1;
            if matches!(self.s.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            if matches!(self.s.get(j), Some(b'0'..=b'9')) {
                while matches!(self.s.get(j), Some(b'0'..=b'9')) {
                    j += 1;
                }
                self.i = j;
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
        match text.parse::<f32>() {
            Ok(v) if v.is_finite() => Ok(f64::from(v)),
            Ok(_) => self.err(start, PathErrorKind::NumberOutOfRange),
            Err(_) => self.err(start, PathErrorKind::ExpectedNumber),
        }
    }

    fn flag(&mut self) -> Result<bool, PathError> {
        match self.peek() {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => self.err(self.i, PathErrorKind::ExpectedFlag),
        }
    }

    fn pair(&mut self, rel: bool) -> Result<(f64, f64), PathError> {
        let x = self.number()?;
        self.skip_comma_wsp();
        let y = self.number()?;
        Ok(if rel { (self.cur.0 + x, self.cur.1 + y) } else { (x, y) })
    }

    fn vec(&self, p: (f64, f64), position: usize) -> Result<Vec2, PathError> {
        let v = Vec2::new(p.0 as f32 + 0.0, p.1 as f32 + 0.0);
        if finite(v) { Ok(v) } else { self.err(position, PathErrorKind::NumberOutOfRange) }
    }

    fn push(&mut self, seg: PathSeg) {
        if !self.open {
            let start = Vec2::new(self.start.0 as f32 + 0.0, self.start.1 as f32 + 0.0);
            self.out.push(Subpath::new(start));
            self.open = true;
        }
        if let Some(s) = self.out.last_mut() {
            s.segments.push(seg);
        }
    }

    fn move_to(&mut self, p: (f64, f64), position: usize) -> Result<(), PathError> {
        let v = self.vec(p, position)?;
        self.out.push(Subpath::new(v));
        self.open = true;
        self.cur = p;
        self.start = p;
        self.cubic_ctrl = None;
        self.quad_ctrl = None;
        Ok(())
    }

    fn line_to(&mut self, p: (f64, f64), position: usize) -> Result<(), PathError> {
        let v = self.vec(p, position)?;
        self.push(PathSeg::LineTo(v));
        self.cur = p;
        self.cubic_ctrl = None;
        self.quad_ctrl = None;
        Ok(())
    }

    fn quad_to(&mut self, c: (f64, f64), p: (f64, f64), position: usize) -> Result<(), PathError> {
        let (vc, vp) = (self.vec(c, position)?, self.vec(p, position)?);
        self.push(PathSeg::QuadTo(vc, vp));
        self.cur = p;
        self.cubic_ctrl = None;
        self.quad_ctrl = Some(c);
        Ok(())
    }

    fn cubic_to(&mut self, c1: (f64, f64), c2: (f64, f64), p: (f64, f64), position: usize) -> Result<(), PathError> {
        let (v1, v2, vp) = (self.vec(c1, position)?, self.vec(c2, position)?, self.vec(p, position)?);
        self.push(PathSeg::CubicTo(v1, v2, vp));
        self.cur = p;
        self.cubic_ctrl = Some(c2);
        self.quad_ctrl = None;
        Ok(())
    }

    fn close(&mut self) {
        if self.open && let Some(s) = self.out.last_mut() {
            s.closed = true;
        }
        self.open = false;
        self.cur = self.start;
        self.cubic_ctrl = None;
        self.quad_ctrl = None;
    }

    fn reflect(&self, ctrl: Option<(f64, f64)>) -> (f64, f64) {
        match ctrl {
            Some(c) => (2.0 * self.cur.0 - c.0, 2.0 * self.cur.1 - c.1),
            None => self.cur,
        }
    }

    fn run(&mut self) -> Result<(), PathError> {
        self.skip_wsp();
        let mut first = true;
        while let Some(c) = self.peek() {
            let position = self.i;
            if !c.is_ascii_alphabetic() {
                return self.err(position, if first { PathErrorKind::ExpectedMoveTo } else { PathErrorKind::ExpectedCommand });
            }
            let mut cmd = c.to_ascii_uppercase();
            let rel = c.is_ascii_lowercase();
            if !b"MLHVCSQTAZ".contains(&cmd) {
                return self.err(position, PathErrorKind::UnknownCommand(c as char));
            }
            if first && cmd != b'M' {
                return self.err(position, PathErrorKind::ExpectedMoveTo);
            }
            first = false;
            self.i += 1;
            if cmd == b'Z' {
                self.close();
                self.skip_wsp();
                continue;
            }
            self.skip_wsp();
            loop {
                self.argument_set(cmd, rel)?;
                if cmd == b'M' {
                    // Further pairs after a move-to are implicit line-to commands.
                    cmd = b'L';
                }
                let comma = self.skip_comma_wsp();
                if self.at_number_start() {
                    continue;
                }
                if comma {
                    return self.err(self.i, PathErrorKind::ExpectedNumber);
                }
                break;
            }
        }
        Ok(())
    }

    fn argument_set(&mut self, cmd: u8, rel: bool) -> Result<(), PathError> {
        let position = self.i;
        match cmd {
            b'M' => {
                let p = self.pair(rel)?;
                self.move_to(p, position)
            }
            b'L' => {
                let p = self.pair(rel)?;
                self.line_to(p, position)
            }
            b'H' => {
                let x = self.number()?;
                let p = (if rel { self.cur.0 + x } else { x }, self.cur.1);
                self.line_to(p, position)
            }
            b'V' => {
                let y = self.number()?;
                let p = (self.cur.0, if rel { self.cur.1 + y } else { y });
                self.line_to(p, position)
            }
            b'C' => {
                let c1 = self.pair(rel)?;
                self.skip_comma_wsp();
                let c2 = self.pair(rel)?;
                self.skip_comma_wsp();
                let p = self.pair(rel)?;
                self.cubic_to(c1, c2, p, position)
            }
            b'S' => {
                let c1 = self.reflect(self.cubic_ctrl);
                let c2 = self.pair(rel)?;
                self.skip_comma_wsp();
                let p = self.pair(rel)?;
                self.cubic_to(c1, c2, p, position)
            }
            b'Q' => {
                let c = self.pair(rel)?;
                self.skip_comma_wsp();
                let p = self.pair(rel)?;
                self.quad_to(c, p, position)
            }
            b'T' => {
                let c = self.reflect(self.quad_ctrl);
                let p = self.pair(rel)?;
                self.quad_to(c, p, position)
            }
            b'A' => {
                let rx = self.number()?;
                self.skip_comma_wsp();
                let ry = self.number()?;
                self.skip_comma_wsp();
                let rotation = self.number()?;
                self.skip_comma_wsp();
                let large = self.flag()?;
                self.skip_comma_wsp();
                let sweep = self.flag()?;
                self.skip_comma_wsp();
                let p = self.pair(rel)?;
                match arc_pieces(self.cur, rx, ry, rotation, large, sweep, p) {
                    ArcPieces::Nothing => {}
                    ArcPieces::Line => {
                        let v = self.vec(p, position)?;
                        self.push(PathSeg::LineTo(v));
                    }
                    ArcPieces::Cubics(pieces) => {
                        for [c1, c2, end] in pieces {
                            let (v1, v2, ve) = (self.vec(c1, position)?, self.vec(c2, position)?, self.vec(end, position)?);
                            self.push(PathSeg::CubicTo(v1, v2, ve));
                        }
                    }
                }
                self.cur = p;
                self.cubic_ctrl = None;
                self.quad_ctrl = None;
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------
// Elliptical arcs
// ---------------------------------------------------------------------------

enum ArcPieces {
    /// The end points coincide: the arc is omitted.
    Nothing,
    /// A radius is zero: the arc is a straight line.
    Line,
    /// Cubics as `[control 1, control 2, end]`, each spanning at most a quarter turn.
    Cubics(Vec<[(f64, f64); 3]>),
}

/// Endpoint to centre conversion of the SVG implementation notes, then one cubic per quarter turn.
fn arc_pieces(from: (f64, f64), rx: f64, ry: f64, rotation_deg: f64, large: bool, sweep: bool, to: (f64, f64)) -> ArcPieces {
    if from == to {
        return ArcPieces::Nothing;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if !(rx > 1.0e-12 && ry > 1.0e-12) || !rx.is_finite() || !ry.is_finite() || !rotation_deg.is_finite() {
        return ArcPieces::Line;
    }
    let phi = (rotation_deg % 360.0).to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx = (from.0 - to.0) * 0.5;
    let dy = (from.1 - to.1) * 0.5;
    let x1 = cos_phi * dx + sin_phi * dy;
    let y1 = -sin_phi * dx + cos_phi * dy;
    // Radii too small to span the end points are scaled up until they just do.
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    if !(den > 0.0) || !den.is_finite() {
        return ArcPieces::Line;
    }
    let mut coef = (num / den).max(0.0).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * (rx * y1 / ry);
    let cyp = coef * -(ry * x1 / rx);
    let cx = cos_phi * cxp - sin_phi * cyp + (from.0 + to.0) * 0.5;
    let cy = sin_phi * cxp + cos_phi * cyp + (from.1 + to.1) * 0.5;
    let theta1 = ((y1 - cyp) / ry).atan2((x1 - cxp) / rx);
    let theta2 = ((-y1 - cyp) / ry).atan2((-x1 - cxp) / rx);
    let mut delta = theta2 - theta1;
    if sweep && delta < 0.0 {
        delta += std::f64::consts::TAU;
    } else if !sweep && delta > 0.0 {
        delta -= std::f64::consts::TAU;
    }
    if !delta.is_finite() || !cx.is_finite() || !cy.is_finite() {
        return ArcPieces::Line;
    }
    let count = ((delta.abs() / std::f64::consts::FRAC_PI_2) - 1.0e-9).ceil().max(1.0) as usize;
    let step = delta / count as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let map = |u: f64, v: f64| (cx + cos_phi * rx * u - sin_phi * ry * v, cy + sin_phi * rx * u + cos_phi * ry * v);
    let mut pieces = Vec::with_capacity(count);
    for i in 0..count {
        let a0 = theta1 + step * i as f64;
        let a1 = a0 + step;
        let (s0, c0) = a0.sin_cos();
        let (s1, c1) = a1.sin_cos();
        let end = if i + 1 == count { to } else { map(c1, s1) };
        pieces.push([map(c0 - k * s0, s0 + k * c0), map(c1 + k * s1, s1 - k * c1), end]);
    }
    ArcPieces::Cubics(pieces)
}

/// Convert one SVG elliptical arc from `from` to `to` into segments (arc tool, importers).
///
/// Follows the SVG rules: coincident end points give nothing, a zero radius gives a straight
/// line, radii too small for the end points are scaled up, and the result is one cubic per
/// quarter turn ending exactly on `to`. Input that is not finite gives nothing.
pub fn arc_to_cubics(from: Vec2, rx: f32, ry: f32, x_axis_rotation_deg: f32, large_arc: bool, sweep: bool, to: Vec2) -> Vec<PathSeg> {
    if !finite(from) || !finite(to) {
        return Vec::new();
    }
    let vec = |p: (f64, f64)| Vec2::new(p.0 as f32 + 0.0, p.1 as f32 + 0.0);
    let pieces = arc_pieces(
        (f64::from(from.x), f64::from(from.y)),
        f64::from(rx),
        f64::from(ry),
        f64::from(x_axis_rotation_deg),
        large_arc,
        sweep,
        (f64::from(to.x), f64::from(to.y)),
    );
    match pieces {
        ArcPieces::Nothing => Vec::new(),
        ArcPieces::Line => vec![PathSeg::LineTo(to)],
        ArcPieces::Cubics(pieces) => {
            let segs: Vec<PathSeg> = pieces.iter().map(|[c1, c2, end]| PathSeg::CubicTo(vec(*c1), vec(*c2), vec(*end))).collect();
            if segs.iter().all(|s| matches!(s, PathSeg::CubicTo(a, b, c) if finite(*a) && finite(*b) && finite(*c))) { segs } else { vec![PathSeg::LineTo(to)] }
        }
    }
}

// ---------------------------------------------------------------------------
// One resolved segment
// ---------------------------------------------------------------------------

/// One segment with its own start point: what [`Subpath::curve`] resolves a [`PathSeg`] to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Curve {
    /// Straight line: start, end.
    Line(Vec2, Vec2),
    /// Quadratic Bezier: start, control, end.
    Quad(Vec2, Vec2, Vec2),
    /// Cubic Bezier: start, control 1, control 2, end.
    Cubic(Vec2, Vec2, Vec2, Vec2),
}

impl Curve {
    /// First point.
    pub fn start(&self) -> Vec2 {
        match *self {
            Curve::Line(a, _) | Curve::Quad(a, _, _) | Curve::Cubic(a, _, _, _) => a,
        }
    }

    /// Last point.
    pub fn end(&self) -> Vec2 {
        match *self {
            Curve::Line(_, b) | Curve::Quad(_, _, b) | Curve::Cubic(_, _, _, b) => b,
        }
    }

    /// Point at parameter `t`, clamped to `0..=1`.
    pub fn point_at(&self, t: f32) -> Vec2 {
        let t = clamp01(t);
        let u = 1.0 - t;
        match *self {
            Curve::Line(a, b) => lerp(a, b, t),
            Curve::Quad(a, c, b) => {
                let (wa, wc, wb) = (u * u, 2.0 * u * t, t * t);
                Vec2::new(wa * a.x + wc * c.x + wb * b.x, wa * a.y + wc * c.y + wb * b.y)
            }
            Curve::Cubic(a, c1, c2, b) => {
                let (wa, w1, w2, wb) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                Vec2::new(wa * a.x + w1 * c1.x + w2 * c2.x + wb * b.x, wa * a.y + w1 * c1.y + w2 * c2.y + wb * b.y)
            }
        }
    }

    /// Derivative at parameter `t` (clamped): the direction of travel, not normalised.
    pub fn derivative_at(&self, t: f32) -> Vec2 {
        let t = clamp01(t);
        let u = 1.0 - t;
        match *self {
            Curve::Line(a, b) => b.sub(a),
            Curve::Quad(a, c, b) => c.sub(a).scale(2.0 * u).add(b.sub(c).scale(2.0 * t)),
            Curve::Cubic(a, c1, c2, b) => c1.sub(a).scale(3.0 * u * u).add(c2.sub(c1).scale(6.0 * u * t)).add(b.sub(c2).scale(3.0 * t * t)),
        }
    }

    /// Cut at parameter `t` (clamped) into two curves of the same kind that trace the same points.
    pub fn split(&self, t: f32) -> (Curve, Curve) {
        let t = clamp01(t);
        match *self {
            Curve::Line(a, b) => {
                let m = lerp(a, b, t);
                (Curve::Line(a, m), Curve::Line(m, b))
            }
            Curve::Quad(a, c, b) => {
                let ac = lerp(a, c, t);
                let cb = lerp(c, b, t);
                let m = lerp(ac, cb, t);
                (Curve::Quad(a, ac, m), Curve::Quad(m, cb, b))
            }
            Curve::Cubic(a, c1, c2, b) => {
                let p01 = lerp(a, c1, t);
                let p12 = lerp(c1, c2, t);
                let p23 = lerp(c2, b, t);
                let p012 = lerp(p01, p12, t);
                let p123 = lerp(p12, p23, t);
                let m = lerp(p012, p123, t);
                (Curve::Cubic(a, p01, p012, m), Curve::Cubic(m, p123, p23, b))
            }
        }
    }

    /// The same points as a cubic `[start, control 1, control 2, end]` (degree elevation is exact).
    pub fn to_cubic(&self) -> [Vec2; 4] {
        match *self {
            Curve::Line(a, b) => [a, a, b, b],
            Curve::Quad(a, c, b) => [a, lerp(a, c, 2.0 / 3.0), lerp(b, c, 2.0 / 3.0), b],
            Curve::Cubic(a, c1, c2, b) => [a, c1, c2, b],
        }
    }

    /// The same curve travelled from its end to its start.
    pub fn reversed(&self) -> Curve {
        match *self {
            Curve::Line(a, b) => Curve::Line(b, a),
            Curve::Quad(a, c, b) => Curve::Quad(b, c, a),
            Curve::Cubic(a, c1, c2, b) => Curve::Cubic(b, c2, c1, a),
        }
    }

    /// The segment that draws this curve after its start point.
    pub fn to_seg(&self) -> PathSeg {
        match *self {
            Curve::Line(_, b) => PathSeg::LineTo(b),
            Curve::Quad(_, c, b) => PathSeg::QuadTo(c, b),
            Curve::Cubic(_, c1, c2, b) => PathSeg::CubicTo(c1, c2, b),
        }
    }

    /// Box around the control points: cheap, and never smaller than [`Curve::bbox`].
    pub fn hull_bbox(&self) -> Rect2 {
        let mut r = point_rect(self.start());
        match *self {
            Curve::Line(_, b) => grow_rect(&mut r, b),
            Curve::Quad(_, c, b) => {
                grow_rect(&mut r, c);
                grow_rect(&mut r, b);
            }
            Curve::Cubic(_, c1, c2, b) => {
                grow_rect(&mut r, c1);
                grow_rect(&mut r, c2);
                grow_rect(&mut r, b);
            }
        }
        r
    }

    /// Exact bounding box: the end points and the extrema of the curve, not its control points.
    pub fn bbox(&self) -> Rect2 {
        let mut r = Rect2::from_points(self.start(), self.end());
        let mut ts = [0.0f32; 4];
        let mut count = 0;
        let mut add = |t: f64| {
            if t > 0.0 && t < 1.0 && count < ts.len() {
                ts[count] = t as f32;
                count += 1;
            }
        };
        match *self {
            Curve::Line(..) => {}
            Curve::Quad(a, c, b) => {
                for (a, c, b) in [(a.x, c.x, b.x), (a.y, c.y, b.y)] {
                    let (a, c, b) = (f64::from(a), f64::from(c), f64::from(b));
                    let den = a - 2.0 * c + b;
                    if den.abs() > 1.0e-12 {
                        add((a - c) / den);
                    }
                }
            }
            Curve::Cubic(a, c1, c2, b) => {
                for (a, c1, c2, b) in [(a.x, c1.x, c2.x, b.x), (a.y, c1.y, c2.y, b.y)] {
                    let (a, c1, c2, b) = (f64::from(a), f64::from(c1), f64::from(c2), f64::from(b));
                    // Derivative / 3 = qa t^2 + qb t + qc.
                    let qa = -a + 3.0 * c1 - 3.0 * c2 + b;
                    let qb = 2.0 * (a - 2.0 * c1 + c2);
                    let qc = c1 - a;
                    let scale = qa.abs().max(qb.abs()).max(qc.abs());
                    if scale <= 0.0 || !scale.is_finite() {
                        continue;
                    }
                    if qa.abs() <= 1.0e-12 * scale {
                        if qb.abs() > 1.0e-12 * scale {
                            add(-qc / qb);
                        }
                        continue;
                    }
                    let disc = qb * qb - 4.0 * qa * qc;
                    if disc < 0.0 {
                        continue;
                    }
                    let root = disc.sqrt();
                    // Stable form: avoid subtracting nearly equal numbers.
                    let q = -0.5 * (qb + if qb >= 0.0 { root } else { -root });
                    add(q / qa);
                    if q != 0.0 {
                        add(qc / q);
                    }
                }
            }
        }
        for t in &ts[..count] {
            grow_rect(&mut r, self.point_at(*t));
        }
        r
    }

    /// Upper bound of the distance between the curve and its chord at the same parameter.
    fn chord_deviation(&self) -> f32 {
        match *self {
            Curve::Line(..) => 0.0,
            Curve::Quad(a, c, b) => Vec2::new(a.x - 2.0 * c.x + b.x, a.y - 2.0 * c.y + b.y).len() * 0.25,
            Curve::Cubic(a, c1, c2, b) => {
                let u = Vec2::new(3.0 * c1.x - 2.0 * a.x - b.x, 3.0 * c1.y - 2.0 * a.y - b.y);
                let v = Vec2::new(3.0 * c2.x - a.x - 2.0 * b.x, 3.0 * c2.y - a.y - 2.0 * b.y);
                u.len().max(v.len()) * 0.25
            }
        }
    }

    /// Append the points of a polyline within `tolerance` of the curve: every point after the start, the end last.
    pub fn flatten_into(&self, tolerance: f32, out: &mut Vec<Vec2>) {
        flatten_rec(self, sane_tolerance(tolerance), 0, out);
    }

    /// Arc length.
    pub fn length(&self) -> f32 {
        length_rec(self, 0) as f32
    }

    /// Closest point of the curve to `p`: `(t, point, distance)`.
    pub fn nearest(&self, p: Vec2) -> (f32, Vec2, f32) {
        match self.nearest_limited(p, f32::INFINITY) {
            Some(found) => found,
            None => (0.0, self.start(), self.start().distance(p)),
        }
    }

    /// Closest point of the curve no farther than `limit` from `p`, by branch and bound on the control boxes.
    fn nearest_limited(&self, p: Vec2, limit: f32) -> Option<(f32, Vec2, f32)> {
        if let Curve::Line(a, b) = *self {
            let ab = b.sub(a);
            let len2 = ab.dot(ab);
            let t = if len2 > 1.0e-12 { clamp01(p.sub(a).dot(ab) / len2) } else { 0.0 };
            let q = lerp(a, b, t);
            let distance = q.distance(p);
            return (distance <= limit).then_some((t, q, distance));
        }
        let mut search = NearestSearch { p, best_d2: if limit.is_finite() { limit * limit } else { f32::INFINITY }, best_t: 0.0, width: 1.0, found: false };
        search.visit(self, 0.0, 1.0, 0);
        if !search.found {
            return None;
        }
        // Polish inside the piece that won: it is nearly straight, so the distance has one minimum there.
        let dist2 = |t: f32| {
            let d = self.point_at(t).sub(p);
            d.dot(d)
        };
        let mut lo = (search.best_t - search.width).max(0.0);
        let mut hi = (search.best_t + search.width).min(1.0);
        for _ in 0..20 {
            let m1 = lo + (hi - lo) / 3.0;
            let m2 = hi - (hi - lo) / 3.0;
            if dist2(m1) <= dist2(m2) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        let polished = (lo + hi) * 0.5;
        let t = if dist2(polished) <= dist2(search.best_t) { polished } else { search.best_t };
        let q = self.point_at(t);
        let distance = q.distance(p);
        (distance <= limit).then_some((t, q, distance))
    }
}

/// State of the closest-point search of [`Curve::nearest`].
struct NearestSearch {
    p: Vec2,
    best_d2: f32,
    best_t: f32,
    /// Parameter width of the piece `best_t` was found in.
    width: f32,
    found: bool,
}

impl NearestSearch {
    fn visit(&mut self, curve: &Curve, t0: f32, t1: f32, depth: u32) {
        let lower = rect_distance(curve.hull_bbox(), self.p);
        if lower * lower > self.best_d2 {
            return;
        }
        if depth >= 16 || !(curve.chord_deviation() > 1.0e-3) {
            // Nearly straight: the closest point is where `p` projects on the chord.
            let (a, b) = (curve.start(), curve.end());
            let ab = b.sub(a);
            let len2 = ab.dot(ab);
            let u = if len2 > 1.0e-12 { clamp01(self.p.sub(a).dot(ab) / len2) } else { 0.0 };
            let d = curve.point_at(u).sub(self.p);
            let d2 = d.dot(d);
            if d2 < self.best_d2 || (!self.found && d2 <= self.best_d2) {
                self.best_d2 = d2;
                self.best_t = t0 + (t1 - t0) * u;
                self.width = t1 - t0;
                self.found = true;
            }
            return;
        }
        let (left, right) = curve.split(0.5);
        let mid = (t0 + t1) * 0.5;
        if rect_distance(left.hull_bbox(), self.p) <= rect_distance(right.hull_bbox(), self.p) {
            self.visit(&left, t0, mid, depth + 1);
            self.visit(&right, mid, t1, depth + 1);
        } else {
            self.visit(&right, mid, t1, depth + 1);
            self.visit(&left, t0, mid, depth + 1);
        }
    }
}

fn flatten_rec(curve: &Curve, tolerance: f32, depth: u32, out: &mut Vec<Vec2>) {
    if depth >= MAX_FLATTEN_DEPTH || !(curve.chord_deviation() > tolerance) {
        out.push(curve.end());
        return;
    }
    let (left, right) = curve.split(0.5);
    flatten_rec(&left, tolerance, depth + 1, out);
    flatten_rec(&right, tolerance, depth + 1, out);
}

fn dist64(a: Vec2, b: Vec2) -> f64 {
    let dx = f64::from(b.x) - f64::from(a.x);
    let dy = f64::from(b.y) - f64::from(a.y);
    (dx * dx + dy * dy).sqrt()
}

/// Arc length by subdivision: the chord and the control polygon bracket the length of each piece.
fn length_rec(curve: &Curve, depth: u32) -> f64 {
    let (chord, polygon, estimate) = match *curve {
        Curve::Line(a, b) => return dist64(a, b),
        Curve::Quad(a, c, b) => {
            let chord = dist64(a, b);
            let polygon = dist64(a, c) + dist64(c, b);
            (chord, polygon, (2.0 * chord + polygon) / 3.0)
        }
        Curve::Cubic(a, c1, c2, b) => {
            let chord = dist64(a, b);
            let polygon = dist64(a, c1) + dist64(c1, c2) + dist64(c2, b);
            (chord, polygon, (chord + polygon) * 0.5)
        }
    };
    if depth >= 16 || !(polygon - chord > 1.0e-4 * polygon) {
        return if estimate.is_finite() { estimate } else { 0.0 };
    }
    let (left, right) = curve.split(0.5);
    length_rec(&left, depth + 1) + length_rec(&right, depth + 1)
}

// ---------------------------------------------------------------------------
// Path geometry
// ---------------------------------------------------------------------------

/// Flattened subpath: the points of a polyline; when `closed` the last point joins the first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Polyline {
    /// Points in drawing order; a closed polyline does not repeat its first point at the end.
    pub points: Vec<Vec2>,
    /// True when the outline returns to its first point.
    pub closed: bool,
}

/// Where a path is closest to a point (see [`PathData::nearest`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathHit {
    /// Index of the subpath.
    pub subpath: usize,
    /// Index of the segment in the subpath, as [`Subpath::curve`] numbers them.
    pub segment: usize,
    /// Parameter on that segment, `0..=1`.
    pub t: f32,
    /// The closest point of the path.
    pub point: Vec2,
    /// Distance from the queried point to `point`.
    pub distance: f32,
}

fn rect_distance(r: Rect2, p: Vec2) -> f32 {
    let dx = (r.min.x - p.x).max(p.x - r.max.x).max(0.0);
    let dy = (r.min.y - p.y).max(p.y - r.max.y).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

/// Signed crossing of the ray from `p` towards +X by the line `a -> b` (half-open in Y).
fn winding_line(a: Vec2, b: Vec2, p: Vec2) -> i32 {
    let side = (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y);
    if a.y <= p.y {
        if b.y > p.y && side > 0.0 {
            return 1;
        }
    } else if b.y <= p.y && side < 0.0 {
        return -1;
    }
    0
}

/// Signed crossings of the ray from `p` towards +X by a curve, subdividing only near the ray.
fn winding_curve(curve: &Curve, p: Vec2, depth: u32) -> i32 {
    if let Curve::Line(a, b) = *curve {
        return winding_line(a, b, p);
    }
    let hull = curve.hull_bbox();
    if p.y < hull.min.y || p.y >= hull.max.y || p.x > hull.max.x {
        return 0;
    }
    let (a, b) = (curve.start(), curve.end());
    if p.x < hull.min.x {
        // Entirely to the right of the point: only the end points decide.
        return if a.y <= p.y && b.y > p.y {
            1
        } else if a.y > p.y && b.y <= p.y {
            -1
        } else {
            0
        };
    }
    if depth >= 20 || !(curve.chord_deviation() > 1.0e-3) {
        return winding_line(a, b, p);
    }
    let (left, right) = curve.split(0.5);
    winding_curve(&left, p, depth + 1) + winding_curve(&right, p, depth + 1)
}

/// Parameter at which a curve of length `total` has travelled `distance`.
fn t_at_length(curve: &Curve, distance: f32, total: f32) -> f32 {
    if !(total > 0.0) {
        return 0.0;
    }
    if let Curve::Line(..) = curve {
        return clamp01(distance / total);
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if curve.split(mid).0.length() < distance {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

impl PathData {
    /// Polylines within `tolerance` of the path, one per subpath that draws something (adaptive subdivision).
    ///
    /// A tolerance that is not a positive finite number falls back to [`DEFAULT_FLATTEN_TOLERANCE`].
    pub fn flatten(&self, tolerance: f32) -> Vec<Polyline> {
        let mut out = Vec::new();
        for s in &self.subpaths {
            if s.segments.is_empty() && !s.closed {
                continue;
            }
            let mut points = vec![s.start];
            for c in s.curves() {
                c.flatten_into(tolerance, &mut points);
            }
            if s.closed && points.len() > 1 && points.last() == points.first() {
                points.pop();
            }
            out.push(Polyline { points, closed: s.closed });
        }
        out
    }

    /// Exact bounding box of the outline (Bezier extrema, not control points); `None` for an empty path.
    pub fn bbox(&self) -> Option<Rect2> {
        let mut bbox: Option<Rect2> = None;
        for s in &self.subpaths {
            if s.segments.is_empty() && !s.closed {
                continue;
            }
            let mut r = point_rect(s.start);
            for c in s.curves() {
                r = r.union(c.bbox());
            }
            bbox = Some(bbox.map_or(r, |b| b.union(r)));
        }
        bbox.filter(|b| finite(b.min) && finite(b.max))
    }

    /// Total length of the outline, closing lines included.
    pub fn length(&self) -> f32 {
        self.subpaths.iter().flat_map(Subpath::curves).map(|c| f64::from(c.length())).sum::<f64>() as f32
    }

    /// Point at parameter `t` of segment `segment` of subpath `subpath` (the addressing of a [`PathHit`]).
    pub fn point_at(&self, subpath: usize, segment: usize, t: f32) -> Option<Vec2> {
        Some(self.subpaths.get(subpath)?.curve(segment)?.point_at(t))
    }

    /// Point reached after travelling `distance` along the outline, clamped to its two ends; `None` for an empty path.
    pub fn point_at_length(&self, distance: f32) -> Option<Vec2> {
        let mut remaining = if distance.is_finite() { distance.max(0.0) } else { 0.0 };
        let mut last = None;
        for s in &self.subpaths {
            for c in s.curves() {
                let len = c.length();
                if remaining <= len {
                    return Some(c.point_at(t_at_length(&c, remaining, len)));
                }
                remaining -= len;
                last = Some(c.end());
            }
        }
        last
    }

    /// Closest point of the outline to `p`; `None` for a path without segments or a `p` that is not finite.
    pub fn nearest(&self, p: Vec2) -> Option<PathHit> {
        self.nearest_within(p, f32::INFINITY)
    }

    /// Closest point of the outline no farther than `max_distance` from `p`.
    pub fn nearest_within(&self, p: Vec2, max_distance: f32) -> Option<PathHit> {
        if !finite(p) || max_distance.is_nan() {
            return None;
        }
        let mut best: Option<PathHit> = None;
        let mut limit = max_distance;
        for (si, s) in self.subpaths.iter().enumerate() {
            for index in 0..s.curve_count() {
                let Some(c) = s.curve(index) else { continue };
                if rect_distance(c.hull_bbox(), p) > limit {
                    continue;
                }
                let Some((t, point, distance)) = c.nearest_limited(p, limit) else { continue };
                if best.is_none_or(|b| distance < b.distance) {
                    best = Some(PathHit { subpath: si, segment: index, t, point, distance });
                    limit = distance;
                }
            }
        }
        best
    }

    /// Winding number of the outline around `p`; open subpaths count as closed, as when filling.
    pub fn winding(&self, p: Vec2) -> i32 {
        if !finite(p) {
            return 0;
        }
        let mut winding = 0;
        for s in &self.subpaths {
            let mut from = s.start;
            for seg in &s.segments {
                let curve = match *seg {
                    PathSeg::LineTo(q) => Curve::Line(from, q),
                    PathSeg::QuadTo(c, q) => Curve::Quad(from, c, q),
                    PathSeg::CubicTo(c1, c2, q) => Curve::Cubic(from, c1, c2, q),
                };
                winding += winding_curve(&curve, p, 0);
                from = seg.end();
            }
            winding += winding_line(from, s.start, p);
        }
        winding
    }

    /// True when `p` is inside the filled area under the given fill rule.
    pub fn hit_fill(&self, p: Vec2, rule: FillRule) -> bool {
        let winding = self.winding(p);
        match rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding % 2 != 0,
        }
    }

    /// True when `p` is within `half_width` of the outline (a stroke with round joins and caps).
    pub fn hit_stroke(&self, p: Vec2, half_width: f32) -> bool {
        half_width.is_finite() && half_width >= 0.0 && self.nearest_within(p, half_width).is_some()
    }
}

// ---------------------------------------------------------------------------
// Affine transforms
// ---------------------------------------------------------------------------

/// 2x3 affine matrix in the SVG layout: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Affine2 {
    /// X scale.
    pub a: f32,
    /// Y shear.
    pub b: f32,
    /// X shear.
    pub c: f32,
    /// Y scale.
    pub d: f32,
    /// X translation.
    pub e: f32,
    /// Y translation.
    pub f: f32,
}

impl Default for Affine2 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2 {
    /// The transform that changes nothing.
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    /// Matrix from its six numbers, in the order of SVG `matrix(a b c d e f)`.
    pub const fn new(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Self {
        Self { a, b, c, d, e, f }
    }

    /// The transform that changes nothing.
    pub const fn identity() -> Self {
        Self::IDENTITY
    }

    /// Move by `(dx, dy)`.
    pub const fn translate(dx: f32, dy: f32) -> Self {
        Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: dx, f: dy }
    }

    /// Scale by `(sx, sy)` about the origin.
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, e: 0.0, f: 0.0 }
    }

    /// Rotate by `radians` about the origin; positive turns X towards Y (clockwise on screen, Y down).
    pub fn rotate(radians: f32) -> Self {
        let (s, c) = radians.sin_cos();
        Self { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }

    /// Rotate by `degrees` about the origin; whole quarter turns are exact.
    pub fn rotate_deg(degrees: f32) -> Self {
        let turn = degrees.rem_euclid(360.0);
        let (s, c) = if turn == 0.0 {
            (0.0, 1.0)
        } else if turn == 90.0 {
            (1.0, 0.0)
        } else if turn == 180.0 {
            (0.0, -1.0)
        } else if turn == 270.0 {
            (-1.0, 0.0)
        } else {
            degrees.to_radians().sin_cos()
        };
        Self { a: c, b: s, c: -s, d: c, e: 0.0, f: 0.0 }
    }

    /// Shear along X by `radians` (SVG `skewX`).
    pub fn skew_x(radians: f32) -> Self {
        Self { a: 1.0, b: 0.0, c: radians.tan(), d: 1.0, e: 0.0, f: 0.0 }
    }

    /// Shear along Y by `radians` (SVG `skewY`).
    pub fn skew_y(radians: f32) -> Self {
        Self { a: 1.0, b: radians.tan(), c: 0.0, d: 1.0, e: 0.0, f: 0.0 }
    }

    /// Scale by `(sx, sy)` keeping `center` where it is.
    pub fn scale_about(sx: f32, sy: f32, center: Vec2) -> Self {
        Self { a: sx, b: 0.0, c: 0.0, d: sy, e: center.x - sx * center.x, f: center.y - sy * center.y }
    }

    /// Rotate by `radians` keeping `center` where it is.
    pub fn rotate_about(radians: f32, center: Vec2) -> Self {
        Self::translate(-center.x, -center.y).then(&Self::rotate(radians)).then(&Self::translate(center.x, center.y))
    }

    /// Rotate by `degrees` keeping `center` where it is; whole quarter turns are exact.
    pub fn rotate_deg_about(degrees: f32, center: Vec2) -> Self {
        Self::translate(-center.x, -center.y).then(&Self::rotate_deg(degrees)).then(&Self::translate(center.x, center.y))
    }

    /// Map the rectangle `from` onto `to` (resize handles). A side of `from` with no extent keeps scale 1 on that axis.
    pub fn rect_to_rect(from: Rect2, to: Rect2) -> Self {
        Self::rect_to_rect_flipped(from, to, false, false)
    }

    /// Like [`Affine2::rect_to_rect`], mirroring the content on X and/or Y (a handle dragged past the opposite side).
    pub fn rect_to_rect_flipped(from: Rect2, to: Rect2, flip_x: bool, flip_y: bool) -> Self {
        let axis = |from_min: f32, from_max: f32, to_min: f32, to_max: f32, flip: bool| -> (f32, f32) {
            let extent = from_max - from_min;
            let scale = if extent > 1.0e-9 { (to_max - to_min) / extent } else { 1.0 };
            if flip { (-scale, to_max + scale * from_min) } else { (scale, to_min - scale * from_min) }
        };
        let (sx, tx) = axis(from.min.x, from.max.x, to.min.x, to.max.x, flip_x);
        let (sy, ty) = axis(from.min.y, from.max.y, to.min.y, to.max.y, flip_y);
        Self { a: sx, b: 0.0, c: 0.0, d: sy, e: tx, f: ty }
    }

    /// The transform that applies `self` first and `next` after it.
    pub fn then(&self, next: &Affine2) -> Affine2 {
        next.multiply(self)
    }

    /// Matrix product `self * rhs`: the transform that applies `rhs` first and `self` after it.
    pub fn multiply(&self, rhs: &Affine2) -> Affine2 {
        Affine2 {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            e: self.a * rhs.e + self.c * rhs.f + self.e,
            f: self.b * rhs.e + self.d * rhs.f + self.f,
        }
    }

    /// Determinant of the linear part: the factor by which areas grow (negative when mirrored).
    pub fn determinant(&self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    /// Factor by which lengths grow on average, `sqrt(|determinant|)`: what stroke widths and font sizes scale by.
    pub fn mean_scale(&self) -> f32 {
        self.determinant().abs().sqrt()
    }

    /// The transform that undoes this one; `None` when it flattens the plane or holds a number that is not finite.
    pub fn invert(&self) -> Option<Affine2> {
        let det = f64::from(self.a) * f64::from(self.d) - f64::from(self.b) * f64::from(self.c);
        if !self.is_finite() || !det.is_finite() || det.abs() < 1.0e-12 {
            return None;
        }
        let (a, b, c, d, e, f) = (f64::from(self.a), f64::from(self.b), f64::from(self.c), f64::from(self.d), f64::from(self.e), f64::from(self.f));
        let inverse = Affine2 {
            a: (d / det) as f32,
            b: (-b / det) as f32,
            c: (-c / det) as f32,
            d: (a / det) as f32,
            e: ((c * f - d * e) / det) as f32,
            f: ((b * e - a * f) / det) as f32,
        };
        inverse.is_finite().then_some(inverse)
    }

    /// Transform a point.
    pub fn apply(&self, p: Vec2) -> Vec2 {
        Vec2::new(self.a * p.x + self.c * p.y + self.e, self.b * p.x + self.d * p.y + self.f)
    }

    /// Transform a direction or size: like [`Affine2::apply`] without the translation.
    pub fn apply_vector(&self, v: Vec2) -> Vec2 {
        Vec2::new(self.a * v.x + self.c * v.y, self.b * v.x + self.d * v.y)
    }

    /// Bounding box of a transformed rectangle.
    pub fn apply_rect(&self, r: Rect2) -> Rect2 {
        let mut out = point_rect(self.apply(r.min));
        for corner in [Vec2::new(r.max.x, r.min.y), r.max, Vec2::new(r.min.x, r.max.y)] {
            grow_rect(&mut out, self.apply(corner));
        }
        out
    }

    /// True when all six numbers are finite.
    pub fn is_finite(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.e, self.f].iter().all(|v| v.is_finite())
    }

    /// True when the transform changes nothing.
    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }
}

impl PathData {
    /// The path with every point transformed; `None` when the result would hold a number that is not finite.
    pub fn transformed(&self, m: &Affine2) -> Option<PathData> {
        if !m.is_finite() {
            return None;
        }
        let mut ok = true;
        let mut map = |p: Vec2| {
            let q = m.apply(p);
            ok &= finite(q);
            Vec2::new(q.x + 0.0, q.y + 0.0)
        };
        let subpaths = self
            .subpaths
            .iter()
            .map(|s| Subpath {
                start: map(s.start),
                segments: s
                    .segments
                    .iter()
                    .map(|seg| match *seg {
                        PathSeg::LineTo(p) => PathSeg::LineTo(map(p)),
                        PathSeg::QuadTo(c, p) => PathSeg::QuadTo(map(c), map(p)),
                        PathSeg::CubicTo(c1, c2, p) => PathSeg::CubicTo(map(c1), map(c2), map(p)),
                    })
                    .collect(),
                closed: s.closed,
            })
            .collect();
        ok.then_some(PathData { subpaths })
    }

    /// Transform every point in place; `false` (and no change) when the result would not be finite.
    pub fn transform(&mut self, m: &Affine2) -> bool {
        match self.transformed(m) {
            Some(path) => {
                *self = path;
                true
            }
            None => false,
        }
    }

    /// Move the path by `delta` (dragging a selection).
    pub fn translate(&mut self, delta: Vec2) -> bool {
        self.transform(&Affine2::translate(delta.x, delta.y))
    }

    /// Scale the path by `(sx, sy)` keeping `center` where it is.
    pub fn scale_about(&mut self, sx: f32, sy: f32, center: Vec2) -> bool {
        self.transform(&Affine2::scale_about(sx, sy, center))
    }

    /// Rotate the path by `radians` about `center` (clockwise on screen for a positive angle).
    pub fn rotate_about(&mut self, radians: f32, center: Vec2) -> bool {
        self.transform(&Affine2::rotate_about(radians, center))
    }

    /// Stretch the path so its bounding box becomes `target` (dragging a resize handle); returns the transform applied.
    ///
    /// A path with no width (or height) keeps its size on that axis and is moved to the target's minimum.
    pub fn fit_to_rect(&mut self, target: Rect2) -> Option<Affine2> {
        let bbox = self.bbox()?;
        if !finite(target.min) || !finite(target.max) {
            return None;
        }
        let target = Rect2::from_points(target.min, target.max);
        let m = Affine2::rect_to_rect(bbox, target);
        self.transform(&m).then_some(m)
    }
}

// ---------------------------------------------------------------------------
// Node editing
// ---------------------------------------------------------------------------

/// A handle shorter than this counts as retracted (no handle).
const HANDLE_EPSILON: f32 = 1.0e-6;

/// How the two handles of a [`PathNode`] are tied together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    /// The handles are independent.
    #[default]
    Corner,
    /// The handles stay on one line through the anchor; their lengths are independent.
    Smooth,
    /// The handles mirror each other through the anchor.
    Symmetric,
}

/// One of the two handles of a [`PathNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandleSide {
    /// The handle shaping the segment that arrives at the node.
    In,
    /// The handle shaping the segment that leaves the node.
    Out,
}

/// The part of a node under the cursor (see [`NodePath::hit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodePart {
    /// The anchor point itself.
    Anchor,
    /// The incoming handle.
    HandleIn,
    /// The outgoing handle.
    HandleOut,
}

/// Anchor point of a subpath with its two Bezier handles, in absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathNode {
    /// The point the outline passes through.
    pub anchor: Vec2,
    /// Control point of the arriving segment next to this node; `None` when that side is straight.
    #[serde(default)]
    pub handle_in: Option<Vec2>,
    /// Control point of the leaving segment next to this node; `None` when that side is straight.
    #[serde(default)]
    pub handle_out: Option<Vec2>,
    /// How the two handles follow each other when one is dragged.
    #[serde(default)]
    pub kind: NodeKind,
}

impl PathNode {
    /// Node without handles.
    pub fn corner(anchor: Vec2) -> Self {
        Self { anchor, handle_in: None, handle_out: None, kind: NodeKind::Corner }
    }

    /// The handle on the given side.
    pub fn handle(&self, side: HandleSide) -> Option<Vec2> {
        match side {
            HandleSide::In => self.handle_in,
            HandleSide::Out => self.handle_out,
        }
    }

    fn set_handle(&mut self, side: HandleSide, value: Option<Vec2>) {
        match side {
            HandleSide::In => self.handle_in = value,
            HandleSide::Out => self.handle_out = value,
        }
    }

    /// Kind suggested by the geometry: handles on one line through the anchor are smooth, of equal length symmetric.
    pub fn inferred_kind(&self) -> NodeKind {
        let (Some(i), Some(o)) = (self.handle_in, self.handle_out) else { return NodeKind::Corner };
        let (vi, vo) = (i.sub(self.anchor), o.sub(self.anchor));
        let (li, lo) = (vi.len(), vo.len());
        if !(li > HANDLE_EPSILON && lo > HANDLE_EPSILON) {
            return NodeKind::Corner;
        }
        let cross = vi.x * vo.y - vi.y * vo.x;
        if vi.dot(vo) < 0.0 && cross.abs() <= 1.0e-3 * li * lo {
            if (li - lo).abs() <= 1.0e-3 * li.max(lo) { NodeKind::Symmetric } else { NodeKind::Smooth }
        } else {
            NodeKind::Corner
        }
    }
}

/// One subpath seen as anchors with handles: what the node tool edits.
///
/// Segment `i` joins node `i` to node `i + 1`; in a closed path the last segment joins the last
/// node back to node 0. A side without handles on both of its nodes is a straight line. The outer
/// handles of the two end nodes of an open path are kept but draw nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NodePath {
    /// The nodes in drawing order.
    #[serde(default)]
    pub nodes: Vec<PathNode>,
    /// True when the last node joins back to the first.
    #[serde(default)]
    pub closed: bool,
}

impl NodePath {
    /// Nodes of a subpath. Quadratics are raised to cubics; a closed subpath whose last segment
    /// already returns to the start gets no duplicate node there. Kinds are inferred from the handles.
    pub fn from_subpath(subpath: &Subpath) -> Self {
        let mut nodes = vec![PathNode::corner(subpath.start)];
        for index in 0..subpath.segments.len() {
            let Some(curve) = subpath.curve(index) else { continue };
            if let Curve::Line(_, b) = curve {
                nodes.push(PathNode::corner(b));
                continue;
            }
            let [a, c1, c2, b] = curve.to_cubic();
            if let Some(last) = nodes.last_mut() {
                last.handle_out = (c1 != a).then_some(c1);
            }
            let mut node = PathNode::corner(b);
            node.handle_in = (c2 != b).then_some(c2);
            nodes.push(node);
        }
        if subpath.closed && nodes.len() > 1 && nodes[nodes.len() - 1].anchor == nodes[0].anchor {
            if let Some(last) = nodes.pop() {
                nodes[0].handle_in = last.handle_in;
            }
        }
        for node in &mut nodes {
            node.kind = node.inferred_kind();
        }
        Self { nodes, closed: subpath.closed }
    }

    /// The subpath these nodes draw: lines where both sides have no handle, cubics elsewhere.
    ///
    /// A straight closing side is left to the `closed` flag instead of being written as a line.
    pub fn to_subpath(&self) -> Subpath {
        let Some(first) = self.nodes.first() else { return Subpath::default() };
        let mut subpath = Subpath { start: first.anchor, segments: Vec::new(), closed: self.closed };
        let n = self.nodes.len();
        for index in 0..self.segment_count() {
            let (a, b) = (&self.nodes[index], &self.nodes[(index + 1) % n]);
            match (a.handle_out, b.handle_in) {
                (None, None) => {
                    if index + 1 < n {
                        subpath.segments.push(PathSeg::LineTo(b.anchor));
                    }
                }
                (out, inn) => subpath.segments.push(PathSeg::CubicTo(out.unwrap_or(a.anchor), inn.unwrap_or(b.anchor), b.anchor)),
            }
        }
        subpath
    }

    /// Number of segments: one per node when closed, one less when open.
    pub fn segment_count(&self) -> usize {
        if self.closed { self.nodes.len() } else { self.nodes.len().saturating_sub(1) }
    }

    /// Segment `index` as a curve (a line, or a cubic when either of its nodes has a handle on that side).
    pub fn segment(&self, index: usize) -> Option<Curve> {
        if index >= self.segment_count() {
            return None;
        }
        let (a, b) = (&self.nodes[index], &self.nodes[(index + 1) % self.nodes.len()]);
        Some(match (a.handle_out, b.handle_in) {
            (None, None) => Curve::Line(a.anchor, b.anchor),
            (out, inn) => Curve::Cubic(a.anchor, out.unwrap_or(a.anchor), inn.unwrap_or(b.anchor), b.anchor),
        })
    }

    /// Index of the node before `index`, if the outline has one there.
    pub fn previous(&self, index: usize) -> Option<usize> {
        let n = self.nodes.len();
        if index >= n || n < 2 {
            None
        } else if index > 0 {
            Some(index - 1)
        } else {
            self.closed.then_some(n - 1)
        }
    }

    /// Index of the node after `index`, if the outline has one there.
    pub fn next(&self, index: usize) -> Option<usize> {
        let n = self.nodes.len();
        if index >= n || n < 2 {
            None
        } else if index + 1 < n {
            Some(index + 1)
        } else {
            self.closed.then_some(0)
        }
    }

    /// Node part within `tolerance` of `p`: the closest anchor or handle, an anchor winning a tie.
    pub fn hit(&self, p: Vec2, tolerance: f32) -> Option<(usize, NodePart)> {
        if !finite(p) || !(tolerance >= 0.0) {
            return None;
        }
        let mut best: Option<(usize, NodePart, f32)> = None;
        for (index, node) in self.nodes.iter().enumerate() {
            let parts = [(NodePart::Anchor, Some(node.anchor)), (NodePart::HandleIn, node.handle_in), (NodePart::HandleOut, node.handle_out)];
            for (part, position) in parts {
                let Some(position) = position else { continue };
                let distance = position.distance(p);
                if distance <= tolerance && best.is_none_or(|(_, held, d)| distance < d || (distance == d && part == NodePart::Anchor && held != NodePart::Anchor)) {
                    best = Some((index, part, distance));
                }
            }
        }
        best.map(|(index, part, _)| (index, part))
    }

    /// Move node `index` to `to`; its handles follow by the same amount.
    pub fn move_node(&mut self, index: usize, to: Vec2) -> bool {
        let Some(node) = self.nodes.get_mut(index) else { return false };
        if !finite(to) {
            return false;
        }
        let delta = to.sub(node.anchor);
        node.anchor = to;
        node.handle_in = node.handle_in.map(|h| h.add(delta));
        node.handle_out = node.handle_out.map(|h| h.add(delta));
        true
    }

    /// Move one handle of node `index` to `to`, creating it when the side was straight.
    ///
    /// The opposite handle follows the node's kind: a `Smooth` node turns it to stay on one line
    /// (keeping its length), a `Symmetric` node mirrors it, a `Corner` leaves it. Dropping the
    /// handle on its anchor retracts it.
    pub fn move_handle(&mut self, index: usize, side: HandleSide, to: Vec2) -> bool {
        let Some(node) = self.nodes.get_mut(index) else { return false };
        if !finite(to) {
            return false;
        }
        let other = match side {
            HandleSide::In => HandleSide::Out,
            HandleSide::Out => HandleSide::In,
        };
        let v = to.sub(node.anchor);
        if !(v.len() > HANDLE_EPSILON) {
            node.set_handle(side, None);
            if node.kind == NodeKind::Symmetric {
                node.set_handle(other, None);
            }
            return true;
        }
        node.set_handle(side, Some(to));
        match node.kind {
            NodeKind::Corner => {}
            NodeKind::Smooth => {
                if let Some(opposite) = node.handle(other) {
                    let length = opposite.distance(node.anchor);
                    node.set_handle(other, Some(node.anchor.sub(v.normalized().scale(length))));
                }
            }
            NodeKind::Symmetric => node.set_handle(other, Some(node.anchor.sub(v))),
        }
        true
    }

    /// Remove one handle of node `index`, making that side of the node straight.
    pub fn retract_handle(&mut self, index: usize, side: HandleSide) -> bool {
        let Some(node) = self.nodes.get_mut(index) else { return false };
        node.set_handle(side, None);
        true
    }

    /// Add a node on segment `segment` at parameter `t` (strictly between 0 and 1) without changing the curve.
    ///
    /// Returns the index of the new node. On a curve the handles next to it are shortened (de
    /// Casteljau), so a `Symmetric` neighbour becomes `Smooth`; the new node is `Smooth`.
    pub fn insert_node(&mut self, segment: usize, t: f32) -> Option<usize> {
        if segment >= self.segment_count() || !(t > 0.0 && t < 1.0) {
            return None;
        }
        let n = self.nodes.len();
        let (i, j) = (segment, (segment + 1) % n);
        let (a, b) = (self.nodes[i], self.nodes[j]);
        let node = if a.handle_out.is_none() && b.handle_in.is_none() {
            PathNode::corner(lerp(a.anchor, b.anchor, t))
        } else {
            let curve = Curve::Cubic(a.anchor, a.handle_out.unwrap_or(a.anchor), b.handle_in.unwrap_or(b.anchor), b.anchor);
            let (Curve::Cubic(_, l1, l2, m), Curve::Cubic(_, r1, r2, _)) = curve.split(t) else { return None };
            self.nodes[i].handle_out = (l1 != a.anchor).then_some(l1);
            self.nodes[j].handle_in = (r2 != b.anchor).then_some(r2);
            for k in [i, j] {
                if self.nodes[k].kind == NodeKind::Symmetric {
                    self.nodes[k].kind = NodeKind::Smooth;
                }
            }
            PathNode { anchor: m, handle_in: (l2 != m).then_some(l2), handle_out: (r1 != m).then_some(r1), kind: NodeKind::Smooth }
        };
        self.nodes.insert(i + 1, node);
        Some(i + 1)
    }

    /// Remove node `index`; its two neighbours are joined by one segment that keeps their own handles.
    pub fn delete_node(&mut self, index: usize) -> bool {
        if index >= self.nodes.len() {
            return false;
        }
        self.nodes.remove(index);
        true
    }

    /// Change the kind of node `index` and adjust its handles to obey it.
    ///
    /// `Corner` changes nothing else. `Smooth` puts both handles on one line (from the incoming
    /// to the outgoing handle), each keeping its length; a single handle is turned to continue
    /// the straight side opposite to it; with no handle at all both are created a third of the
    /// way to each neighbour. `Symmetric` does the same and then gives both handles their mean
    /// length, creating a missing one as the mirror of the other.
    pub fn set_kind(&mut self, index: usize, kind: NodeKind) -> bool {
        if index >= self.nodes.len() {
            return false;
        }
        self.nodes[index].kind = kind;
        if kind == NodeKind::Corner {
            return true;
        }
        let node = self.nodes[index];
        let anchor = node.anchor;
        let previous = self.previous(index).map(|k| self.nodes[k].anchor).filter(|q| q.distance(anchor) > HANDLE_EPSILON);
        let next = self.next(index).map(|k| self.nodes[k].anchor).filter(|q| q.distance(anchor) > HANDLE_EPSILON);
        let h_in = node.handle_in.filter(|h| h.distance(anchor) > HANDLE_EPSILON);
        let h_out = node.handle_out.filter(|h| h.distance(anchor) > HANDLE_EPSILON);
        let (mut new_in, mut new_out) = (h_in, h_out);
        match (h_in, h_out) {
            (Some(i), Some(o)) => {
                let mut dir = o.sub(i).normalized();
                if dir == Vec2::ZERO {
                    dir = o.sub(anchor).normalized();
                }
                new_in = Some(anchor.sub(dir.scale(i.distance(anchor))));
                new_out = Some(anchor.add(dir.scale(o.distance(anchor))));
            }
            (Some(i), None) => {
                if kind == NodeKind::Symmetric {
                    new_out = Some(anchor.sub(i.sub(anchor)));
                } else if let Some(next) = next {
                    new_in = Some(anchor.sub(next.sub(anchor).normalized().scale(i.distance(anchor))));
                }
            }
            (None, Some(o)) => {
                if kind == NodeKind::Symmetric {
                    new_in = Some(anchor.sub(o.sub(anchor)));
                } else if let Some(previous) = previous {
                    new_out = Some(anchor.sub(previous.sub(anchor).normalized().scale(o.distance(anchor))));
                }
            }
            (None, None) => match (previous, next) {
                (Some(previous), Some(next)) => {
                    let mut dir = next.sub(previous).normalized();
                    if dir == Vec2::ZERO {
                        dir = next.sub(anchor).normalized();
                    }
                    new_in = Some(anchor.sub(dir.scale(previous.distance(anchor) / 3.0)));
                    new_out = Some(anchor.add(dir.scale(next.distance(anchor) / 3.0)));
                }
                (None, Some(next)) => new_out = Some(lerp(anchor, next, 1.0 / 3.0)),
                (Some(previous), None) => new_in = Some(lerp(anchor, previous, 1.0 / 3.0)),
                (None, None) => {}
            },
        }
        if kind == NodeKind::Symmetric && let (Some(i), Some(o)) = (new_in, new_out) {
            let length = (i.distance(anchor) + o.distance(anchor)) * 0.5;
            let dir = o.sub(i).normalized();
            new_in = Some(anchor.sub(dir.scale(length)));
            new_out = Some(anchor.add(dir.scale(length)));
        }
        self.nodes[index].handle_in = new_in;
        self.nodes[index].handle_out = new_out;
        true
    }

    /// Close the outline. When the last node sits on the first one they become one node; otherwise a straight side joins them.
    pub fn close(&mut self) -> bool {
        if self.closed || self.nodes.is_empty() {
            return false;
        }
        let n = self.nodes.len();
        if n > 1 && self.nodes[n - 1].anchor.distance(self.nodes[0].anchor) <= HANDLE_EPSILON {
            if let Some(last) = self.nodes.pop() {
                self.nodes[0].handle_in = last.handle_in;
                self.nodes[0].kind = self.nodes[0].inferred_kind();
            }
        }
        self.closed = true;
        true
    }

    /// Open the outline by dropping the side that joins the last node to the first.
    pub fn open(&mut self) -> bool {
        if !self.closed {
            return false;
        }
        self.closed = false;
        true
    }

    /// Open a closed outline at node `index` without removing any side: the node becomes the first
    /// node and a copy of it the last, so the shape is unchanged and the two ends can be pulled apart.
    pub fn open_at(&mut self, index: usize) -> bool {
        if !self.closed || index >= self.nodes.len() {
            return false;
        }
        self.nodes.rotate_left(index);
        let first = self.nodes[0];
        self.nodes.push(PathNode { handle_out: None, kind: NodeKind::Corner, ..first });
        self.nodes[0].handle_in = None;
        self.nodes[0].kind = NodeKind::Corner;
        self.closed = false;
        true
    }

    /// Reverse the drawing direction; a closed outline keeps its first node.
    pub fn reverse(&mut self) {
        if self.closed && self.nodes.len() > 1 {
            self.nodes[1..].reverse();
        } else {
            self.nodes.reverse();
        }
        for node in &mut self.nodes {
            std::mem::swap(&mut node.handle_in, &mut node.handle_out);
        }
    }
}

impl PathData {
    /// Nodes of subpath `subpath` (see [`NodePath::from_subpath`]).
    pub fn node_path(&self, subpath: usize) -> Option<NodePath> {
        self.subpaths.get(subpath).map(NodePath::from_subpath)
    }

    /// Replace subpath `subpath` by what `nodes` draw. A node path that draws nothing (no node, or one node of an open outline) removes the subpath.
    pub fn set_node_path(&mut self, subpath: usize, nodes: &NodePath) -> bool {
        if subpath >= self.subpaths.len() {
            return false;
        }
        if nodes.nodes.is_empty() || (nodes.nodes.len() == 1 && !nodes.closed) {
            self.subpaths.remove(subpath);
        } else {
            self.subpaths[subpath] = nodes.to_subpath();
        }
        true
    }

    /// Edit subpath `subpath` as nodes: converts it, runs `edit`, writes the result back and returns what `edit` returned.
    pub fn edit_nodes<R>(&mut self, subpath: usize, edit: impl FnOnce(&mut NodePath) -> R) -> Option<R> {
        let mut nodes = self.node_path(subpath)?;
        let result = edit(&mut nodes);
        self.set_node_path(subpath, &nodes);
        Some(result)
    }

    /// Reverse the drawing direction of subpath `subpath` (this flips its winding, so it can turn a shape into a hole).
    pub fn reverse_subpath(&mut self, subpath: usize) -> bool {
        self.edit_nodes(subpath, NodePath::reverse).is_some()
    }
}

// ---------------------------------------------------------------------------
// Shape constructors
// ---------------------------------------------------------------------------

/// Handle length of a cubic quarter circle of radius 1.
const KAPPA: f32 = 0.552_284_75;

impl PathData {
    /// Rectangle `bounds` (corners in any order) with elliptical corners of radii `rx`, `ry`.
    ///
    /// The radii are clamped to half the sides; when either is zero (or not a number) the corners
    /// are square. The outline runs clockwise on screen from the top-left corner.
    pub fn rect(bounds: Rect2, rx: f32, ry: f32) -> PathData {
        let mut path = PathData::new();
        if !finite(bounds.min) || !finite(bounds.max) {
            return path;
        }
        let r = Rect2::from_points(bounds.min, bounds.max);
        let (x0, y0, x1, y1) = (r.min.x, r.min.y, r.max.x, r.max.y);
        let rx = if rx.is_finite() { rx.clamp(0.0, (x1 - x0) * 0.5) } else { 0.0 };
        let ry = if ry.is_finite() { ry.clamp(0.0, (y1 - y0) * 0.5) } else { 0.0 };
        if !(rx > 0.0 && ry > 0.0) {
            path.move_to(r.min).line_to(Vec2::new(x1, y0)).line_to(r.max).line_to(Vec2::new(x0, y1)).close();
            return path;
        }
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        let mut s = Subpath::new(Vec2::new(x0 + rx, y0));
        let line = |s: &mut Subpath, p: Vec2| {
            if s.end() != p {
                s.segments.push(PathSeg::LineTo(p));
            }
        };
        line(&mut s, Vec2::new(x1 - rx, y0));
        s.segments.push(PathSeg::CubicTo(Vec2::new(x1 - rx + kx, y0), Vec2::new(x1, y0 + ry - ky), Vec2::new(x1, y0 + ry)));
        line(&mut s, Vec2::new(x1, y1 - ry));
        s.segments.push(PathSeg::CubicTo(Vec2::new(x1, y1 - ry + ky), Vec2::new(x1 - rx + kx, y1), Vec2::new(x1 - rx, y1)));
        line(&mut s, Vec2::new(x0 + rx, y1));
        s.segments.push(PathSeg::CubicTo(Vec2::new(x0 + rx - kx, y1), Vec2::new(x0, y1 - ry + ky), Vec2::new(x0, y1 - ry)));
        line(&mut s, Vec2::new(x0, y0 + ry));
        s.segments.push(PathSeg::CubicTo(Vec2::new(x0, y0 + ry - ky), Vec2::new(x0 + rx - kx, y0), Vec2::new(x0 + rx, y0)));
        s.closed = true;
        path.subpaths.push(s);
        path
    }

    /// Ellipse (a circle when `rx == ry`) as four cubics, clockwise on screen from its rightmost point.
    pub fn ellipse(center: Vec2, rx: f32, ry: f32) -> PathData {
        let mut path = PathData::new();
        if !finite(center) || !rx.is_finite() || !ry.is_finite() {
            return path;
        }
        let (rx, ry) = (rx.abs(), ry.abs());
        let (cx, cy) = (center.x, center.y);
        let (kx, ky) = (rx * KAPPA, ry * KAPPA);
        path.move_to(Vec2::new(cx + rx, cy))
            .cubic_to(Vec2::new(cx + rx, cy + ky), Vec2::new(cx + kx, cy + ry), Vec2::new(cx, cy + ry))
            .cubic_to(Vec2::new(cx - kx, cy + ry), Vec2::new(cx - rx, cy + ky), Vec2::new(cx - rx, cy))
            .cubic_to(Vec2::new(cx - rx, cy - ky), Vec2::new(cx - kx, cy - ry), Vec2::new(cx, cy - ry))
            .cubic_to(Vec2::new(cx + kx, cy - ry), Vec2::new(cx + rx, cy - ky), Vec2::new(cx + rx, cy))
            .close();
        path
    }

    /// Straight line from `a` to `b`.
    pub fn line(a: Vec2, b: Vec2) -> PathData {
        Self::polyline(&[a, b])
    }

    /// Open outline through `points`; empty with fewer than two points or a point that is not finite.
    pub fn polyline(points: &[Vec2]) -> PathData {
        let mut path = PathData::new();
        if points.len() < 2 || !points.iter().all(|p| finite(*p)) {
            return path;
        }
        path.move_to(points[0]);
        for p in &points[1..] {
            path.line_to(*p);
        }
        path
    }

    /// Closed outline through `points`; empty with fewer than two points or a point that is not finite.
    pub fn polygon(points: &[Vec2]) -> PathData {
        let mut path = Self::polyline(points);
        path.close();
        path
    }

    /// Regular polygon with `sides` corners (3 to 1024) on a circle; the first corner points up, turned by `rotation` radians.
    pub fn regular_polygon(center: Vec2, radius: f32, sides: usize, rotation: f32) -> PathData {
        let sides = sides.clamp(3, 1024);
        Self::radial(center, sides, rotation, |_| radius)
    }

    /// Star with `points` tips (2 to 512) at `outer_radius` and as many notches at `inner_radius`; the first tip points up, turned by `rotation` radians.
    pub fn star(center: Vec2, outer_radius: f32, inner_radius: f32, points: usize, rotation: f32) -> PathData {
        let points = points.clamp(2, 512);
        Self::radial(center, points * 2, rotation, |i| if i % 2 == 0 { outer_radius } else { inner_radius })
    }

    /// Closed polygon of `count` corners spread evenly around `center`, each at its own radius.
    fn radial(center: Vec2, count: usize, rotation: f32, radius: impl Fn(usize) -> f32) -> PathData {
        if !finite(center) || !rotation.is_finite() || !(0..count).all(|i| radius(i).is_finite()) {
            return PathData::new();
        }
        let corners: Vec<Vec2> = (0..count)
            .map(|i| {
                let angle = f64::from(rotation) - std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * i as f64 / count as f64;
                let r = f64::from(radius(i));
                Vec2::new((f64::from(center.x) + angle.cos() * r) as f32 + 0.0, (f64::from(center.y) + angle.sin() * r) as f32 + 0.0)
            })
            .collect();
        Self::polygon(&corners)
    }
}

// ---------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------

/// Colour with 8 bits per channel and straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgba {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Opacity: 0 is transparent, 255 opaque.
    pub a: u8,
}

impl Rgba {
    /// Fully transparent: what `none` and `transparent` parse to.
    pub const TRANSPARENT: Self = Self { r: 0, g: 0, b: 0, a: 0 };
    /// Opaque black.
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0, a: 255 };
    /// Opaque white.
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255, a: 255 };

    /// Colour from its four channels.
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Opaque colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// True when nothing would be painted.
    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }

    /// The colour with its alpha multiplied by `opacity` (clamped to `0..=1`; not a number counts as 1).
    pub fn with_opacity(self, opacity: f32) -> Self {
        let opacity = if opacity.is_nan() { 1.0 } else { opacity.clamp(0.0, 1.0) };
        Self { a: (f32::from(self.a) * opacity).round() as u8, ..self }
    }

    /// `#rrggbb`, or `#rrggbbaa` when not opaque: a form [`parse_color`] reads back exactly.
    pub fn to_hex(&self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }

    /// Channels as `[r, g, b, a]` in `0.0..=1.0`, for a renderer.
    pub fn to_f32(&self) -> [f32; 4] {
        [f32::from(self.r) / 255.0, f32::from(self.g) / 255.0, f32::from(self.b) / 255.0, f32::from(self.a) / 255.0]
    }
}

/// The CSS named colours as `(name, 0xRRGGBB)`.
const NAMED_COLORS: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc), ("bisque", 0xffe4c4), ("black", 0x000000), ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a), ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c),
    ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b), ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000), ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b), ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969), ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22), ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080), ("green", 0x008000),
    ("greenyellow", 0xadff2f), ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6), ("lightcoral", 0xf08080), ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3), ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de), ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32), ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff), ("maroon", 0x800000), ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee), ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970), ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1), ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead), ("navy", 0x000080), ("oldlace", 0xfdf5e6), ("olive", 0x808000), ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6), ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee), ("palevioletred", 0xdb7093), ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f),
    ("pink", 0xffc0cb), ("plum", 0xdda0dd), ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399),
    ("red", 0xff0000), ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57), ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd), ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4), ("tan", 0xd2b48c), ("teal", 0x008080), ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347), ("turquoise", 0x40e0d0), ("violet", 0xee82ee), ("wheat", 0xf5deb3), ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00), ("yellowgreen", 0x9acd32),
];

/// Parse a `fill`/`stroke` value: `none`, `transparent`, `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`,
/// `rgb()`/`rgba()` (numbers or percentages, commas or spaces, optional alpha) and the CSS colour names.
///
/// `none` and `transparent` give [`Rgba::TRANSPARENT`]; anything else that is not understood
/// (`currentColor`, `url(#gradient)`, a typo) gives `None`.
pub fn parse_color(text: &str) -> Option<Rgba> {
    let text = text.trim();
    if text.is_empty() || !text.is_ascii() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower == "none" || lower == "transparent" {
        return Some(Rgba::TRANSPARENT);
    }
    if let Some(hex) = lower.strip_prefix('#') {
        let digit = |i: usize| (hex.as_bytes()[i] as char).to_digit(16).map(|d| d as u8);
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return match hex.len() {
            3 | 4 => {
                let wide = |i: usize| digit(i).map(|d| d * 17);
                Some(Rgba { r: wide(0)?, g: wide(1)?, b: wide(2)?, a: if hex.len() == 4 { wide(3)? } else { 255 } })
            }
            6 | 8 => {
                let byte = |i: usize| Some(digit(i)? * 16 + digit(i + 1)?);
                Some(Rgba { r: byte(0)?, g: byte(2)?, b: byte(4)?, a: if hex.len() == 8 { byte(6)? } else { 255 } })
            }
            _ => None,
        };
    }
    if let Some(rest) = lower.strip_prefix("rgba").or_else(|| lower.strip_prefix("rgb")) {
        let inner = rest.trim_start().strip_prefix('(')?.strip_suffix(')')?;
        let cleaned = inner.replace([',', '/'], " ");
        let parts: Vec<&str> = cleaned.split_whitespace().collect();
        if parts.len() != 3 && parts.len() != 4 {
            return None;
        }
        let number = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
        let channel = |s: &str| -> Option<u8> {
            let value = match s.strip_suffix('%') {
                Some(percent) => number(percent)? * 2.55,
                None => number(s)?,
            };
            Some(value.clamp(0.0, 255.0).round() as u8)
        };
        let alpha = |s: &str| -> Option<u8> {
            let value = match s.strip_suffix('%') {
                Some(percent) => number(percent)? / 100.0,
                None => number(s)?,
            };
            Some((value.clamp(0.0, 1.0) * 255.0).round() as u8)
        };
        return Some(Rgba { r: channel(parts[0])?, g: channel(parts[1])?, b: channel(parts[2])?, a: if parts.len() == 4 { alpha(parts[3])? } else { 255 } });
    }
    NAMED_COLORS.iter().find(|(name, _)| *name == lower).map(|(_, rgb)| Rgba::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, *rgb as u8))
}

/// True when a `fill`/`stroke` value paints something: not empty, `none`, fully transparent or a `url()` reference.
pub fn is_painted(paint: &str) -> bool {
    let paint = paint.trim();
    if paint.is_empty() || paint.to_ascii_lowercase().contains("url(") {
        return false;
    }
    parse_color(paint).is_none_or(|c| !c.is_transparent())
}

/// True when `paint` paints something in `doc` (either a solid/alpha colour or a `url(#id)` defined in `doc.gradients`).
pub fn is_painted_in(doc: &VectorDoc, paint: &str) -> bool {
    if let Some(id) = local_gradient_ref(paint) {
        return doc.gradients.iter().any(|g| g.id == id && !g.stops.is_empty());
    }
    is_painted(paint)
}

// ---------------------------------------------------------------------------
// Document operations
// ---------------------------------------------------------------------------

/// Estimated width of one character of text, in ems: this crate has no font metrics.
pub const TEXT_ADVANCE_EM: f32 = 0.6;
/// Estimated height of a text line above its baseline, in ems.
pub const TEXT_ASCENT_EM: f32 = 0.8;
/// Estimated depth of a text line below its baseline, in ems.
pub const TEXT_DESCENT_EM: f32 = 0.2;

/// One element of a [`VectorDoc`], named by its list and its index there (what a selection holds).
///
/// Paths are painted first, in index order, and texts on top of them, so `Path(0)` is the
/// bottom-most element and the last text the top-most. Indices shift when elements are added,
/// removed or reordered: the functions that do so return the new item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum VectorItem {
    /// Index into `VectorDoc::images` (painted behind paths).
    Image(usize),
    /// Index into `VectorDoc::paths`.
    Path(usize),
    /// Index into `VectorDoc::texts`.
    Text(usize),
}

/// An element taken out of a document by [`delete`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum VectorElement {
    /// An embedded raster or reference image.
    Image(VectorImage),
    /// A path element.
    Path(VectorPath),
    /// A text element.
    Text(VectorText),
}

/// A change of stacking order (see [`reorder`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZMove {
    /// One step towards the front.
    Forward,
    /// One step towards the back.
    Backward,
    /// In front of everything in its list.
    ToFront,
    /// Behind everything in its list.
    ToBack,
}

/// Which edge or centre line [`align`] brings together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlignMode {
    /// Left edges.
    Left,
    /// Horizontal centres.
    Center,
    /// Right edges.
    Right,
    /// Top edges.
    Top,
    /// Vertical centres.
    Middle,
    /// Bottom edges.
    Bottom,
}

/// What [`distribute`] spaces evenly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DistributeMode {
    /// Left edges at equal steps.
    Left,
    /// Horizontal centres at equal steps.
    Center,
    /// Right edges at equal steps.
    Right,
    /// Top edges at equal steps.
    Top,
    /// Vertical centres at equal steps.
    Middle,
    /// Bottom edges at equal steps.
    Bottom,
    /// Equal horizontal gaps between neighbours.
    GapsHorizontal,
    /// Equal vertical gaps between neighbours.
    GapsVertical,
}

/// The items in the order they are given, without repeats or indices out of range.
fn unique_items(doc: &VectorDoc, items: &[VectorItem]) -> Vec<VectorItem> {
    let mut seen = std::collections::HashSet::new();
    items.iter().copied().filter(|item| item_exists(doc, *item) && seen.insert(*item)).collect()
}

fn item_exists(doc: &VectorDoc, item: VectorItem) -> bool {
    match item {
        VectorItem::Image(i) => i < doc.images.len(),
        VectorItem::Path(i) => i < doc.paths.len(),
        VectorItem::Text(i) => i < doc.texts.len(),
    }
}

/// `(visible, locked)` of an item.
fn item_flags(doc: &VectorDoc, item: VectorItem) -> Option<(bool, bool)> {
    match item {
        VectorItem::Image(i) => doc.images.get(i).map(|im| (im.visible, im.locked)),
        VectorItem::Path(i) => doc.paths.get(i).map(|p| (p.visible, p.locked)),
        VectorItem::Text(i) => doc.texts.get(i).map(|t| (t.visible, t.locked)),
    }
}

/// Every element of the document in paint order, bottom-most first ("select all").
pub fn all_items(doc: &VectorDoc) -> Vec<VectorItem> {
    (0..doc.images.len())
        .map(VectorItem::Image)
        .chain((0..doc.paths.len()).map(VectorItem::Path))
        .chain((0..doc.texts.len()).map(VectorItem::Text))
        .collect()
}

/// The `id` of an item.
pub fn item_id(doc: &VectorDoc, item: VectorItem) -> Option<&str> {
    match item {
        VectorItem::Image(i) => doc.images.get(i).map(|im| im.id.as_str()),
        VectorItem::Path(i) => doc.paths.get(i).map(|p| p.id.as_str()),
        VectorItem::Text(i) => doc.texts.get(i).map(|t| t.id.as_str()),
    }
}

/// The first item with the given `id` (a way to keep a selection across reordering).
pub fn find_item(doc: &VectorDoc, id: &str) -> Option<VectorItem> {
    doc.images
        .iter()
        .position(|im| im.id == id)
        .map(VectorItem::Image)
        .or_else(|| doc.paths.iter().position(|p| p.id == id).map(VectorItem::Path))
        .or_else(|| doc.texts.iter().position(|t| t.id == id).map(VectorItem::Text))
}

/// An id `prefix-N` no image, path, text or gradient of the document uses, with the smallest `N >= 1`.
pub fn unique_id(doc: &VectorDoc, prefix: &str) -> String {
    let prefix = prefix.trim();
    let prefix = if prefix.is_empty() { "item" } else { prefix };
    let used: std::collections::HashSet<&str> = doc
        .images
        .iter()
        .map(|im| im.id.as_str())
        .chain(doc.paths.iter().map(|p| p.id.as_str()))
        .chain(doc.texts.iter().map(|t| t.id.as_str()))
        .chain(doc.gradients.iter().map(|g| g.id.as_str()))
        .collect();
    let mut n = 1usize;
    loop {
        let id = format!("{prefix}-{n}");
        if !used.contains(id.as_str()) {
            return id;
        }
        n += 1;
    }
}

/// The part of an id before its `-N` counter (`rect-3` gives `rect`).
fn id_prefix(id: &str) -> &str {
    match id.rfind('-') {
        Some(k) if k > 0 && k + 1 < id.len() && id[k + 1..].bytes().all(|b| b.is_ascii_digit()) => &id[..k],
        _ => id,
    }
}

/// Add a path on top of the other paths, with a new id from `prefix` and the default style (black fill, no stroke).
pub fn add_path(doc: &mut VectorDoc, data: &PathData, prefix: &str) -> VectorItem {
    let id = unique_id(doc, if prefix.trim().is_empty() { "path" } else { prefix });
    doc.paths.push(VectorPath { id, d: data.to_svg_d(), ..VectorPath::default() });
    VectorItem::Path(doc.paths.len() - 1)
}

/// Add a line of text on top, anchored at `position` on its baseline, with a new id `text-N`.
pub fn add_text(doc: &mut VectorDoc, text: &str, position: Vec2, font_size: f32) -> VectorItem {
    let id = unique_id(doc, "text");
    let mut element = VectorText { id, text: text.to_owned(), ..VectorText::default() };
    if finite(position) {
        element.x = position.x;
        element.y = position.y;
    }
    if font_size.is_finite() && font_size > 0.0 {
        element.font_size = font_size;
    }
    doc.texts.push(element);
    VectorItem::Text(doc.texts.len() - 1)
}

/// Add an embedded raster image or tracing reference layer, returning its [`VectorItem`].
pub fn add_image(doc: &mut VectorDoc, mut image: VectorImage) -> VectorItem {
    if image.id.trim().is_empty() || find_item(doc, &image.id).is_some() {
        image.id = unique_id(doc, if image.reference { "ref" } else { "image" });
    }
    doc.images.push(image);
    VectorItem::Image(doc.images.len() - 1)
}

/// Insert or replace a gradient with the same `id` in `doc.gradients`.
pub fn upsert_gradient(doc: &mut VectorDoc, grad: VectorGradient) {
    if let Some(existing) = doc.gradients.iter_mut().find(|g| g.id == grad.id) {
        *existing = grad;
    } else {
        doc.gradients.push(grad);
    }
}

/// Remove a gradient by `id`, returning `true` if one was removed.
pub fn remove_gradient(doc: &mut VectorDoc, id: &str) -> bool {
    let before = doc.gradients.len();
    doc.gradients.retain(|g| g.id != id);
    doc.gradients.len() != before
}

/// The parsed outline of a path item (what could be read of it, as a renderer would); `None` for a text or image.
pub fn item_path(doc: &VectorDoc, item: VectorItem) -> Option<PathData> {
    match item {
        VectorItem::Path(i) => doc.paths.get(i).map(|p| parse_path_lenient(&p.d).0),
        VectorItem::Text(_) | VectorItem::Image(_) => None,
    }
}

/// Replace the outline of a path item.
pub fn set_item_path(doc: &mut VectorDoc, item: VectorItem, data: &PathData) -> bool {
    match item {
        VectorItem::Path(i) if i < doc.paths.len() => {
            doc.paths[i].d = data.to_svg_d();
            true
        }
        _ => false,
    }
}

/// Estimated box of a text line, from its font size and character count (see [`TEXT_ADVANCE_EM`]).
pub fn text_bbox(text: &VectorText) -> Rect2 {
    let size = if text.font_size.is_finite() && text.font_size > 0.0 { text.font_size } else { 0.0 };
    let width = TEXT_ADVANCE_EM * size * text.text.chars().count() as f32;
    let left = match text.anchor {
        TextAnchor::Start => text.x,
        TextAnchor::Middle => text.x - width * 0.5,
        TextAnchor::End => text.x - width,
    };
    Rect2 { min: Vec2::new(left, text.y - TEXT_ASCENT_EM * size), max: Vec2::new(left + width, text.y + TEXT_DESCENT_EM * size) }
}

/// Bounding box of an item: exact outline box of a path, estimated box of a text, or rectangle of an image.
pub fn item_bbox(doc: &VectorDoc, item: VectorItem) -> Option<Rect2> {
    match item {
        VectorItem::Image(i) => doc.images.get(i).and_then(|im| {
            let min = Vec2::new(im.x, im.y);
            let max = Vec2::new(im.x + im.width.max(0.0), im.y + im.height.max(0.0));
            (finite(min) && finite(max)).then_some(Rect2::from_points(min, max))
        }),
        VectorItem::Path(_) => item_path(doc, item)?.bbox(),
        VectorItem::Text(i) => doc.texts.get(i).map(text_bbox).filter(|b| finite(b.min) && finite(b.max)),
    }
}

/// Box around every listed item that has one (the frame drawn around a selection).
pub fn selection_bbox(doc: &VectorDoc, items: &[VectorItem]) -> Option<Rect2> {
    items.iter().filter_map(|item| item_bbox(doc, *item)).reduce(Rect2::union)
}

/// The artboard as a rectangle, for [`align_to_rect`].
pub fn artboard_rect(doc: &VectorDoc) -> Rect2 {
    Rect2 { min: Vec2::ZERO, max: Vec2::new(doc.width.max(0.0), doc.height.max(0.0)) }
}

fn reorder_list<T>(list: &mut Vec<T>, index: usize, movement: ZMove) -> Option<usize> {
    if index >= list.len() {
        return None;
    }
    let last = list.len() - 1;
    let to = match movement {
        ZMove::Forward => (index + 1).min(last),
        ZMove::Backward => index.saturating_sub(1),
        ZMove::ToFront => last,
        ZMove::ToBack => 0,
    };
    if to != index {
        let element = list.remove(index);
        list.insert(to, element);
    }
    Some(to)
}

/// Change the stacking order of an item inside its own list and return where it is now.
///
/// Texts always paint above paths, so an item only moves among the elements of its kind.
pub fn reorder(doc: &mut VectorDoc, item: VectorItem, movement: ZMove) -> Option<VectorItem> {
    match item {
        VectorItem::Image(i) => reorder_list(&mut doc.images, i, movement).map(VectorItem::Image),
        VectorItem::Path(i) => reorder_list(&mut doc.paths, i, movement).map(VectorItem::Path),
        VectorItem::Text(i) => reorder_list(&mut doc.texts, i, movement).map(VectorItem::Text),
    }
}

/// Copy an item just above the original, moved by `offset`, with a new id; returns the copy.
pub fn duplicate(doc: &mut VectorDoc, item: VectorItem, offset: Vec2) -> Option<VectorItem> {
    let offset = if finite(offset) { offset } else { Vec2::ZERO };
    let m = Affine2::translate(offset.x, offset.y);
    match item {
        VectorItem::Image(i) => {
            let mut copy = doc.images.get(i)?.clone();
            copy.id = unique_id(doc, if copy.id.is_empty() { "image" } else { id_prefix(&copy.id) });
            copy.locked = false;
            doc.images.insert(i + 1, copy);
            transform_item(doc, VectorItem::Image(i + 1), &m);
            Some(VectorItem::Image(i + 1))
        }
        VectorItem::Path(i) => {
            let mut copy = doc.paths.get(i)?.clone();
            copy.id = unique_id(doc, if copy.id.is_empty() { "path" } else { id_prefix(&copy.id) });
            copy.locked = false;
            doc.paths.insert(i + 1, copy);
            transform_item(doc, VectorItem::Path(i + 1), &m);
            Some(VectorItem::Path(i + 1))
        }
        VectorItem::Text(i) => {
            let mut copy = doc.texts.get(i)?.clone();
            copy.id = unique_id(doc, if copy.id.is_empty() { "text" } else { id_prefix(&copy.id) });
            copy.locked = false;
            doc.texts.insert(i + 1, copy);
            transform_item(doc, VectorItem::Text(i + 1), &m);
            Some(VectorItem::Text(i + 1))
        }
    }
}

/// Remove an item and return it.
pub fn delete(doc: &mut VectorDoc, item: VectorItem) -> Option<VectorElement> {
    match item {
        VectorItem::Image(i) if i < doc.images.len() => Some(VectorElement::Image(doc.images.remove(i))),
        VectorItem::Path(i) if i < doc.paths.len() => Some(VectorElement::Path(doc.paths.remove(i))),
        VectorItem::Text(i) if i < doc.texts.len() => Some(VectorElement::Text(doc.texts.remove(i))),
        _ => None,
    }
}

/// Remove every listed item (a whole selection) and return how many were removed.
pub fn delete_many(doc: &mut VectorDoc, items: &[VectorItem]) -> usize {
    let mut items = unique_items(doc, items);
    // Highest index first, so the indices still to remove stay valid.
    items.sort_by(|a, b| b.cmp(a));
    items.iter().filter(|item| delete(doc, **item).is_some()).count()
}

/// Set the layer name of an item.
pub fn rename(doc: &mut VectorDoc, item: VectorItem, name: &str) -> bool {
    match item {
        VectorItem::Image(i) if i < doc.images.len() => {
            doc.images[i].name = name.to_owned();
            true
        }
        VectorItem::Path(i) if i < doc.paths.len() => {
            doc.paths[i].name = name.to_owned();
            true
        }
        VectorItem::Text(i) if i < doc.texts.len() => {
            doc.texts[i].name = name.to_owned();
            true
        }
        _ => false,
    }
}

/// Transform one item whatever its lock; false when nothing changed.
fn transform_item(doc: &mut VectorDoc, item: VectorItem, m: &Affine2) -> bool {
    if !m.is_finite() || m.is_identity() {
        return false;
    }
    match item {
        VectorItem::Image(i) => {
            let Some(im) = doc.images.get_mut(i) else { return false };
            let p0 = m.apply(Vec2::new(im.x, im.y));
            let p1 = m.apply(Vec2::new(im.x + im.width, im.y + im.height));
            if !finite(p0) || !finite(p1) {
                return false;
            }
            let r = Rect2::from_points(p0, p1);
            im.x = r.min.x + 0.0;
            im.y = r.min.y + 0.0;
            im.width = r.width().max(1.0);
            im.height = r.height().max(1.0);
            true
        }
        VectorItem::Path(i) => {
            let Some(path) = doc.paths.get_mut(i) else { return false };
            let data = parse_path_lenient(&path.d).0;
            if data.is_empty() {
                return false;
            }
            match data.transformed(m) {
                Some(moved) => {
                    path.d = moved.to_svg_d();
                    true
                }
                None => false,
            }
        }
        VectorItem::Text(i) => {
            let Some(text) = doc.texts.get_mut(i) else { return false };
            let position = m.apply(Vec2::new(text.x, text.y));
            let size = text.font_size * m.mean_scale();
            if !finite(position) || !size.is_finite() {
                return false;
            }
            text.x = position.x + 0.0;
            text.y = position.y + 0.0;
            text.font_size = size;
            true
        }
    }
}

/// Transform the listed items and return how many changed. Locked items are left alone.
///
/// A path has the transform baked into its outline (its stroke width is kept). A text has its
/// anchor point moved and its font size scaled by [`Affine2::mean_scale`]; it cannot be rotated.
pub fn transform_items(doc: &mut VectorDoc, items: &[VectorItem], m: &Affine2) -> usize {
    unique_items(doc, items)
        .into_iter()
        .filter(|item| item_flags(doc, *item).is_some_and(|(_, locked)| !locked) && transform_item(doc, *item, m))
        .count()
}

/// Move the listed items by `delta` (dragging a selection) and return how many moved. Locked items stay.
pub fn move_items(doc: &mut VectorDoc, items: &[VectorItem], delta: Vec2) -> usize {
    if !finite(delta) {
        return 0;
    }
    transform_items(doc, items, &Affine2::translate(delta.x, delta.y))
}

/// Align the listed items to the box around all of them; returns how many moved.
///
/// Locked items stay where they are but count for the box, so a locked element works as the reference.
pub fn align(doc: &mut VectorDoc, items: &[VectorItem], mode: AlignMode) -> usize {
    match selection_bbox(doc, items) {
        Some(reference) => align_to_rect(doc, items, mode, reference),
        None => 0,
    }
}

/// Align the listed items to an edge or centre line of `reference` (for example [`artboard_rect`]); returns how many moved.
pub fn align_to_rect(doc: &mut VectorDoc, items: &[VectorItem], mode: AlignMode, reference: Rect2) -> usize {
    if !finite(reference.min) || !finite(reference.max) {
        return 0;
    }
    let mut moved = 0;
    for item in unique_items(doc, items) {
        let Some(bbox) = item_bbox(doc, item) else { continue };
        let delta = match mode {
            AlignMode::Left => Vec2::new(reference.min.x - bbox.min.x, 0.0),
            AlignMode::Center => Vec2::new((reference.min.x + reference.max.x - bbox.min.x - bbox.max.x) * 0.5, 0.0),
            AlignMode::Right => Vec2::new(reference.max.x - bbox.max.x, 0.0),
            AlignMode::Top => Vec2::new(0.0, reference.min.y - bbox.min.y),
            AlignMode::Middle => Vec2::new(0.0, (reference.min.y + reference.max.y - bbox.min.y - bbox.max.y) * 0.5),
            AlignMode::Bottom => Vec2::new(0.0, reference.max.y - bbox.max.y),
        };
        moved += move_items(doc, &[item], delta);
    }
    moved
}

/// Space the listed items evenly and return how many moved. Needs at least three unlocked items with a box.
///
/// For the edge and centre modes the items are ordered by that edge or centre; the first and the
/// last stay and the others are put at equal steps between them. For the gap modes the items are
/// ordered by their left (or top) edge, the first and the last stay, and the others are placed so
/// that the gaps between neighbours are equal. Locked items are ignored.
pub fn distribute(doc: &mut VectorDoc, items: &[VectorItem], mode: DistributeMode) -> usize {
    let horizontal = matches!(mode, DistributeMode::Left | DistributeMode::Center | DistributeMode::Right | DistributeMode::GapsHorizontal);
    // (item, low edge, high edge) along the axis being distributed.
    let mut spans: Vec<(VectorItem, f32, f32)> = unique_items(doc, items)
        .into_iter()
        .filter(|item| item_flags(doc, *item).is_some_and(|(_, locked)| !locked))
        .filter_map(|item| {
            let b = item_bbox(doc, item)?;
            Some(if horizontal { (item, b.min.x, b.max.x) } else { (item, b.min.y, b.max.y) })
        })
        .collect();
    if spans.len() < 3 {
        return 0;
    }
    let key = |span: &(VectorItem, f32, f32)| match mode {
        DistributeMode::Left | DistributeMode::Top | DistributeMode::GapsHorizontal | DistributeMode::GapsVertical => span.1,
        DistributeMode::Center | DistributeMode::Middle => (span.1 + span.2) * 0.5,
        DistributeMode::Right | DistributeMode::Bottom => span.2,
    };
    spans.sort_by(|a, b| key(a).total_cmp(&key(b)));
    let n = spans.len();
    let mut targets = Vec::with_capacity(n);
    if matches!(mode, DistributeMode::GapsHorizontal | DistributeMode::GapsVertical) {
        let total: f32 = spans.iter().map(|s| s.2 - s.1).sum();
        let gap = (spans[n - 1].2 - spans[0].1 - total) / (n - 1) as f32;
        let mut cursor = spans[0].1;
        for span in &spans {
            targets.push(cursor - span.1);
            cursor += span.2 - span.1 + gap;
        }
    } else {
        let (first, last) = (key(&spans[0]), key(&spans[n - 1]));
        for (k, span) in spans.iter().enumerate() {
            targets.push(first + (last - first) * k as f32 / (n - 1) as f32 - key(span));
        }
    }
    let mut moved = 0;
    for (span, shift) in spans.iter().zip(targets).take(n - 1).skip(1) {
        let delta = if horizontal { Vec2::new(shift, 0.0) } else { Vec2::new(0.0, shift) };
        moved += move_items(doc, &[span.0], delta);
    }
    moved
}

/// True when `p` hits the paint of an item: a visible, unlocked path's fill or stroke, or a text's box.
fn item_hit(doc: &VectorDoc, item: VectorItem, p: Vec2, tolerance: f32) -> bool {
    if !item_flags(doc, item).is_some_and(|(visible, locked)| visible && !locked) {
        return false;
    }
    match item {
        VectorItem::Image(i) => {
            let im = &doc.images[i];
            im.opacity > 0.0
                && im.width > 0.0
                && im.height > 0.0
                && rect_distance(Rect2::from_points(Vec2::new(im.x, im.y), Vec2::new(im.x + im.width, im.y + im.height)), p) <= tolerance
        }
        VectorItem::Path(i) => {
            let path = &doc.paths[i];
            let filled = is_painted_in(doc, &path.fill);
            let stroked = is_painted_in(doc, &path.stroke) && path.stroke_width > 0.0;
            if !filled && !stroked {
                return false;
            }
            let reach = tolerance + if stroked { path.stroke_width * 0.5 } else { 0.0 };
            let data = parse_path_lenient(&path.d).0;
            let Some(bbox) = data.bbox() else { return false };
            if rect_distance(bbox, p) > reach {
                return false;
            }
            (filled && data.hit_fill(p, path.fill_rule)) || data.hit_stroke(p, reach)
        }
        VectorItem::Text(i) => {
            let text = &doc.texts[i];
            is_painted_in(doc, &text.fill) && !text.text.is_empty() && rect_distance(text_bbox(text), p) <= tolerance
        }
    }
}

/// Top-most visible, unlocked element whose fill or stroke is at `p`, or within `tolerance` of it.
///
/// A path is hit inside its fill (when it has one, by its own fill rule) and along its stroke
/// (half the stroke width); an element that paints nothing cannot be picked. A text is hit
/// inside its estimated box.
pub fn hit_test(doc: &VectorDoc, p: Vec2, tolerance: f32) -> Option<VectorItem> {
    if !finite(p) {
        return None;
    }
    let tolerance = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    all_items(doc).into_iter().rev().find(|item| item_hit(doc, *item, p, tolerance))
}

/// Every element [`hit_test`] could return at `p`, top-most first (to click through a stack).
pub fn hit_test_all(doc: &VectorDoc, p: Vec2, tolerance: f32) -> Vec<VectorItem> {
    if !finite(p) {
        return Vec::new();
    }
    let tolerance = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    all_items(doc).into_iter().rev().filter(|item| item_hit(doc, *item, p, tolerance)).collect()
}

/// Visible, unlocked elements whose box lies inside `rect` (`fully_inside`) or merely touches it, bottom-most first (marquee selection).
pub fn items_in_rect(doc: &VectorDoc, rect: Rect2, fully_inside: bool) -> Vec<VectorItem> {
    if !finite(rect.min) || !finite(rect.max) {
        return Vec::new();
    }
    let rect = Rect2::from_points(rect.min, rect.max);
    all_items(doc)
        .into_iter()
        .filter(|item| item_flags(doc, *item).is_some_and(|(visible, locked)| visible && !locked))
        .filter(|item| {
            item_bbox(doc, *item).is_some_and(|b| {
                if fully_inside {
                    b.min.x >= rect.min.x && b.min.y >= rect.min.y && b.max.x <= rect.max.x && b.max.y <= rect.max.y
                } else {
                    b.min.x <= rect.max.x && b.max.x >= rect.min.x && b.min.y <= rect.max.y && b.max.y >= rect.min.y
                }
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// SVG import
// ---------------------------------------------------------------------------

/// What is wrong with an SVG document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvgErrorKind {
    /// The first element is not `<svg>`, or there is no element at all.
    NoSvgRoot,
    /// The text ends inside a tag, a comment or a CDATA section, or before every element is closed.
    UnexpectedEnd,
    /// A tag is not well formed: no name, an attribute without a quoted value.
    MalformedTag,
    /// A closing tag does not match the element that is open.
    MismatchedTag,
}

/// Error of [`import_svg`]: what is wrong and the byte offset in the text where it was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SvgError {
    /// Byte offset into the imported text.
    pub position: usize,
    /// What was wrong there.
    pub kind: SvgErrorKind,
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self.kind {
            SvgErrorKind::NoSvgRoot => "the document has no <svg> root element",
            SvgErrorKind::UnexpectedEnd => "the document ends too early",
            SvgErrorKind::MalformedTag => "malformed tag",
            SvgErrorKind::MismatchedTag => "closing tag does not match the open element",
        };
        write!(f, "{what} (byte {})", self.position)
    }
}

impl std::error::Error for SvgError {}

enum XmlEvent<'a> {
    /// `<name attr="value">`, or `<name/>` when `empty`.
    Start { name: &'a str, attrs: Vec<(&'a str, String)>, empty: bool, position: usize },
    /// `</name>`.
    End { name: &'a str, position: usize },
    /// Character data with entities decoded, or the content of a CDATA section.
    Text(String),
}

/// Minimal pull reader for the XML an SVG file is made of.
struct XmlReader<'a> {
    text: &'a str,
    i: usize,
}

fn xml_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// Replace the predefined and numeric character references; anything else is kept as written.
fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let end = rest.find(';').filter(|e| *e <= 12);
        let decoded = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            name => {
                if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        });
        match (decoded, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

impl<'a> XmlReader<'a> {
    fn err<T>(&self, position: usize, kind: SvgErrorKind) -> Result<T, SvgError> {
        Err(SvgError { position, kind })
    }

    /// The next tag or run of text; comments, processing instructions and the DOCTYPE are skipped.
    fn next(&mut self) -> Result<Option<XmlEvent<'a>>, SvgError> {
        loop {
            if self.i >= self.text.len() {
                return Ok(None);
            }
            let rest = &self.text[self.i..];
            let position = self.i;
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.i += end;
                return Ok(Some(XmlEvent::Text(decode_entities(&rest[..end]))));
            }
            if let Some(body) = rest.strip_prefix("<!--") {
                match body.find("-->") {
                    Some(k) => self.i += 4 + k + 3,
                    None => return self.err(position, SvgErrorKind::UnexpectedEnd),
                }
            } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
                match body.find("]]>") {
                    Some(k) => {
                        self.i += 9 + k + 3;
                        return Ok(Some(XmlEvent::Text(body[..k].to_owned())));
                    }
                    None => return self.err(position, SvgErrorKind::UnexpectedEnd),
                }
            } else if rest.starts_with("<?") {
                match rest.find("?>") {
                    Some(k) => self.i += k + 2,
                    None => return self.err(position, SvgErrorKind::UnexpectedEnd),
                }
            } else if rest.starts_with("<!") {
                // DOCTYPE, possibly with an [internal subset] that holds `>` characters.
                let bytes = rest.as_bytes();
                let mut depth = 0usize;
                let mut k = 2;
                loop {
                    match bytes.get(k) {
                        None => return self.err(position, SvgErrorKind::UnexpectedEnd),
                        Some(b'[') => depth += 1,
                        Some(b']') => depth = depth.saturating_sub(1),
                        Some(b'>') if depth == 0 => break,
                        Some(_) => {}
                    }
                    k += 1;
                }
                self.i += k + 1;
            } else if let Some(body) = rest.strip_prefix("</") {
                let Some(k) = body.find('>') else { return self.err(position, SvgErrorKind::UnexpectedEnd) };
                let name = body[..k].trim();
                if name.is_empty() {
                    return self.err(position, SvgErrorKind::MalformedTag);
                }
                self.i += 2 + k + 1;
                return Ok(Some(XmlEvent::End { name, position }));
            } else {
                return self.start_tag(position).map(Some);
            }
        }
    }

    fn start_tag(&mut self, position: usize) -> Result<XmlEvent<'a>, SvgError> {
        let bytes = self.text.as_bytes();
        let mut k = position + 1;
        let name_start = k;
        while k < bytes.len() && !xml_space(bytes[k]) && !matches!(bytes[k], b'/' | b'>') {
            k += 1;
        }
        if k == name_start {
            return self.err(position, SvgErrorKind::MalformedTag);
        }
        let name = &self.text[name_start..k];
        let mut attrs = Vec::new();
        loop {
            while k < bytes.len() && xml_space(bytes[k]) {
                k += 1;
            }
            match bytes.get(k) {
                None => return self.err(position, SvgErrorKind::UnexpectedEnd),
                Some(b'>') => {
                    self.i = k + 1;
                    return Ok(XmlEvent::Start { name, attrs, empty: false, position });
                }
                Some(b'/') => {
                    if bytes.get(k + 1) != Some(&b'>') {
                        return self.err(k, SvgErrorKind::MalformedTag);
                    }
                    self.i = k + 2;
                    return Ok(XmlEvent::Start { name, attrs, empty: true, position });
                }
                Some(_) => {
                    let attr_start = k;
                    while k < bytes.len() && !xml_space(bytes[k]) && !matches!(bytes[k], b'=' | b'/' | b'>') {
                        k += 1;
                    }
                    let attr_name = &self.text[attr_start..k];
                    while k < bytes.len() && xml_space(bytes[k]) {
                        k += 1;
                    }
                    if bytes.get(k) != Some(&b'=') {
                        return self.err(attr_start, if k >= bytes.len() { SvgErrorKind::UnexpectedEnd } else { SvgErrorKind::MalformedTag });
                    }
                    k += 1;
                    while k < bytes.len() && xml_space(bytes[k]) {
                        k += 1;
                    }
                    let quote = match bytes.get(k) {
                        Some(q @ (b'"' | b'\'')) => *q,
                        None => return self.err(attr_start, SvgErrorKind::UnexpectedEnd),
                        Some(_) => return self.err(k, SvgErrorKind::MalformedTag),
                    };
                    k += 1;
                    let value_start = k;
                    while k < bytes.len() && bytes[k] != quote {
                        k += 1;
                    }
                    if k >= bytes.len() {
                        return self.err(attr_start, SvgErrorKind::UnexpectedEnd);
                    }
                    attrs.push((attr_name, decode_entities(&self.text[value_start..k])));
                    k += 1;
                }
            }
        }
    }
}

/// Numbers of a list such as `points` or `viewBox`, separated by spaces and/or commas.
fn svg_numbers(text: &str) -> Vec<f32> {
    let mut scanner = PathParser::new(text);
    let mut out = Vec::new();
    loop {
        scanner.skip_comma_wsp();
        if !scanner.at_number_start() {
            break;
        }
        match scanner.number() {
            Ok(v) => out.push(v as f32),
            Err(_) => break,
        }
    }
    out
}

/// A CSS length in px: a number with an optional unit; `percent_of` is what `%` refers to.
fn svg_length(text: &str, font_size: f32, percent_of: f32) -> Option<f32> {
    let text = text.trim();
    let mut scanner = PathParser::new(text);
    let value = scanner.number().ok()? as f32;
    let factor = match text[scanner.i..].trim().to_ascii_lowercase().as_str() {
        "" | "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        "em" => font_size,
        "ex" => font_size * 0.5,
        "%" => percent_of / 100.0,
        _ => return None,
    };
    Some(value * factor).filter(|v| v.is_finite())
}

/// Parse an SVG `transform` attribute (`matrix`, `translate`, `scale`, `rotate` with or without a
/// centre, `skewX`, `skewY`, and lists of them) into one matrix; `None` when it is not valid.
pub fn parse_transform(text: &str) -> Option<Affine2> {
    let separator = |c: char| c.is_whitespace() || c == ',';
    let mut result = Affine2::IDENTITY;
    let mut rest = text.trim_matches(separator);
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let close = open + rest[open..].find(')')?;
        let args = svg_numbers(&rest[open + 1..close]);
        let m = match (rest[..open].trim(), args.as_slice()) {
            ("matrix", [a, b, c, d, e, f]) => Affine2::new(*a, *b, *c, *d, *e, *f),
            ("translate", [x]) => Affine2::translate(*x, 0.0),
            ("translate", [x, y]) => Affine2::translate(*x, *y),
            ("scale", [s]) => Affine2::scale(*s, *s),
            ("scale", [x, y]) => Affine2::scale(*x, *y),
            ("rotate", [a]) => Affine2::rotate_deg(*a),
            ("rotate", [a, cx, cy]) => Affine2::rotate_deg_about(*a, Vec2::new(*cx, *cy)),
            ("skewX", [a]) => Affine2::skew_x(a.to_radians()),
            ("skewY", [a]) => Affine2::skew_y(a.to_radians()),
            _ => return None,
        };
        // In a list the right-most transform is applied to the points first.
        result = result.multiply(&m);
        rest = rest[close + 1..].trim_start_matches(separator);
    }
    result.is_finite().then_some(result)
}

/// The style an element inherits and passes on.
#[derive(Clone)]
struct SvgStyle {
    fill: String,
    stroke: String,
    stroke_width: f32,
    /// Product of the `opacity` of the element and of every group around it.
    opacity: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    fill_rule: FillRule,
    display_none: bool,
    hidden: bool,
    color: String,
    font_size: f32,
    font_family: String,
    text_anchor: TextAnchor,
    preserve_space: bool,
}

fn svg_attr<'a>(attrs: &'a [(&str, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
}

/// A number or percentage in `0..=1`.
fn unit_interval(text: &str) -> Option<f32> {
    let text = text.trim();
    let value = match text.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok()? / 100.0,
        None => text.parse::<f32>().ok()?,
    };
    value.is_finite().then(|| value.clamp(0.0, 1.0))
}

impl SvgStyle {
    fn initial() -> Self {
        Self {
            fill: "#000000".into(),
            stroke: "none".into(),
            stroke_width: 1.0,
            opacity: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            display_none: false,
            hidden: false,
            color: "#000000".into(),
            font_size: 16.0,
            font_family: String::new(),
            text_anchor: TextAnchor::Start,
            preserve_space: false,
        }
    }

    /// The style of a child element: this one, changed by its presentation attributes and then by its inline `style`.
    fn child(&self, attrs: &[(&str, String)]) -> SvgStyle {
        let mut style = self.clone();
        let mut own_opacity = 1.0;
        let mut own_display_none = false;
        for (name, value) in attrs {
            style.set(name, value.trim(), &mut own_opacity, &mut own_display_none);
        }
        if let Some(inline) = svg_attr(attrs, "style") {
            for declaration in inline.split(';') {
                if let Some((name, value)) = declaration.split_once(':') {
                    let value = value.trim();
                    let value = value.strip_suffix("!important").map_or(value, str::trim);
                    style.set(name.trim(), value, &mut own_opacity, &mut own_display_none);
                }
            }
        }
        if let Some(space) = svg_attr(attrs, "xml:space") {
            style.preserve_space = space.trim() == "preserve";
        }
        style.opacity = self.opacity * own_opacity;
        style.display_none = self.display_none || own_display_none;
        style
    }

    fn set(&mut self, name: &str, value: &str, own_opacity: &mut f32, own_display_none: &mut bool) {
        if value.is_empty() || value == "inherit" {
            return;
        }
        match name {
            "fill" => self.fill = svg_paint_value(value),
            "stroke" => self.stroke = svg_paint_value(value),
            "stroke-width" => {
                if let Some(width) = svg_length(value, self.font_size, 0.0).filter(|w| *w >= 0.0) {
                    self.stroke_width = width;
                }
            }
            "opacity" => {
                if let Some(opacity) = unit_interval(value) {
                    *own_opacity = opacity;
                }
            }
            "fill-opacity" => {
                if let Some(opacity) = unit_interval(value) {
                    self.fill_opacity = opacity;
                }
            }
            "stroke-opacity" => {
                if let Some(opacity) = unit_interval(value) {
                    self.stroke_opacity = opacity;
                }
            }
            "fill-rule" => match value {
                "evenodd" => self.fill_rule = FillRule::EvenOdd,
                "nonzero" => self.fill_rule = FillRule::NonZero,
                _ => {}
            },
            "display" => *own_display_none = value == "none",
            "visibility" => self.hidden = matches!(value, "hidden" | "collapse"),
            "color" => {
                if !value.eq_ignore_ascii_case("currentcolor") {
                    self.color = value.to_owned();
                }
            }
            "font-size" => {
                if let Some(size) = svg_length(value, self.font_size, self.font_size).filter(|s| *s > 0.0) {
                    self.font_size = size;
                }
            }
            "font-family" => self.font_family = value.to_owned(),
            "text-anchor" => match value {
                "start" => self.text_anchor = TextAnchor::Start,
                "middle" => self.text_anchor = TextAnchor::Middle,
                "end" => self.text_anchor = TextAnchor::End,
                _ => {}
            },
            _ => {}
        }
    }

    /// The `fill` or `stroke` to store: `currentColor` resolved, local `url(#id)` kept if defined,
    /// undefined `url(...)` turned into its fallback colour or `#808080`, and opacity folded in.
    fn paint(&self, paint: &str, opacity: f32, doc: &VectorDoc) -> String {
        let paint = if paint.eq_ignore_ascii_case("currentcolor") { self.color.as_str() } else { paint };
        let trimmed = paint.trim();
        if trimmed.to_ascii_lowercase().starts_with("url(") {
            let close = trimmed.find(')');
            let url_part = close.map_or(trimmed, |k| &trimmed[..=k]);
            if let Some(id) = local_gradient_ref(url_part)
                && doc.gradients.iter().any(|g| g.id == id && !g.stops.is_empty())
            {
                return format!("url(#{id})");
            }
            let fallback = close.map(|k| trimmed[k + 1..].trim()).unwrap_or("");
            return if fallback.is_empty() { "#808080".into() } else { fallback.to_owned() };
        }
        match parse_color(trimmed) {
            Some(color) if opacity < 1.0 && !color.is_transparent() => color.with_opacity(opacity).to_hex(),
            _ => trimmed.to_owned(),
        }
    }
}

/// Keep raw paint strings during style inheritance; `url(#id)` is validated against `doc.gradients` when emitted.
fn svg_paint_value(value: &str) -> String {
    value.to_owned()
}

/// Parse a gradient coordinate: either a percentage (`50%` -> `0.5`) or a float (`0.5` or px for userSpaceOnUse).
fn grad_coord(attrs: &[(&str, String)], name: &str, units: GradientUnits, default: f32) -> f32 {
    let Some(raw) = svg_attr(attrs, name).map(str::trim) else { return default };
    if let Some(pct) = raw.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map_or(default, |v| v / 100.0);
    }
    let val = raw.parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(default);
    match units {
        GradientUnits::ObjectBoundingBox => val,
        GradientUnits::UserSpaceOnUse => val,
    }
}

fn parse_gradient_stop(attrs: &[(&str, String)]) -> GradientStop {
    let mut offset = svg_attr(attrs, "offset").and_then(unit_interval).unwrap_or(0.0);
    let mut color = svg_attr(attrs, "stop-color").unwrap_or("#000000").trim().to_owned();
    let mut opacity = svg_attr(attrs, "stop-opacity").and_then(unit_interval).unwrap_or(1.0);
    if let Some(inline) = svg_attr(attrs, "style") {
        for decl in inline.split(';') {
            if let Some((k, v)) = decl.split_once(':') {
                let v = v.trim();
                match k.trim() {
                    "stop-color" if !v.is_empty() => color = v.to_owned(),
                    "stop-opacity" => {
                        if let Some(op) = unit_interval(v) {
                            opacity = op;
                        }
                    }
                    "offset" => {
                        if let Some(off) = unit_interval(v) {
                            offset = off;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    GradientStop { offset, color, opacity }
}

fn parse_data_image_href(href: &str) -> Option<(String, String)> {
    let rest = href.trim().strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    if !matches!(mime.as_str(), "image/png" | "image/jpeg" | "image/jpg" | "image/webp") {
        return None;
    }
    if !parts.any(|p| p.trim().eq_ignore_ascii_case("base64")) {
        return None;
    }
    let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() {
        return None;
    }
    let norm_mime = if mime == "image/jpg" { "image/jpeg".to_owned() } else { mime };
    Some((norm_mime, clean))
}

struct SvgText {
    id: Option<String>,
    name: String,
    locked: bool,
    position: Vec2,
    style: SvgStyle,
    ctm: Affine2,
    content: String,
}

enum SvgNodeKind {
    /// `<svg>`, `<g>`, `<a>`, `<switch>`: passes its style and transform on to its children.
    Group { style: SvgStyle, ctm: Affine2 },
    /// `<defs>`: holds reusable gradients.
    Defs,
    /// `<linearGradient>` or `<radialGradient>` collecting `<stop>` children.
    Gradient(VectorGradient),
    /// An element whose content is not imported.
    Skip,
    /// An open `<text>` collecting its character data.
    Text(Box<SvgText>),
    /// A `<tspan>` inside a text: its characters go to the text.
    Span,
    /// The `<title>` of the document.
    Title(String),
}

struct SvgNode<'a> {
    name: &'a str,
    kind: SvgNodeKind,
}

/// Element name without its namespace prefix.
fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn collapse_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The id to give an imported element: its own when it is free, otherwise a new one.
fn import_id(doc: &VectorDoc, attrs: &[(&str, String)], kind: &str) -> String {
    match svg_attr(attrs, "id").map(str::trim) {
        Some(id) if !id.is_empty() && find_item(doc, id).is_none() => id.to_owned(),
        _ => unique_id(doc, kind),
    }
}

/// Outline of a basic shape or path element in its own coordinates; `None` when it draws nothing.
fn svg_shape(kind: &str, attrs: &[(&str, String)], style: &SvgStyle, viewport: Vec2) -> Option<PathData> {
    let diagonal = ((viewport.x * viewport.x + viewport.y * viewport.y) * 0.5).sqrt();
    let length = |name: &str, percent_of: f32| svg_attr(attrs, name).and_then(|v| svg_length(v, style.font_size, percent_of));
    let x_of = |name: &str| length(name, viewport.x).unwrap_or(0.0);
    let y_of = |name: &str| length(name, viewport.y).unwrap_or(0.0);
    let path = match kind {
        "path" => parse_path_lenient(svg_attr(attrs, "d")?).0,
        "rect" => {
            let (x, y, w, h) = (x_of("x"), y_of("y"), x_of("width"), y_of("height"));
            if !(w > 0.0 && h > 0.0) {
                return None;
            }
            // A radius given on one axis only applies to both.
            let (rx, ry) = (length("rx", viewport.x).filter(|r| *r >= 0.0), length("ry", viewport.y).filter(|r| *r >= 0.0));
            let (rx, ry) = (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0));
            PathData::rect(Rect2 { min: Vec2::new(x, y), max: Vec2::new(x + w, y + h) }, rx, ry)
        }
        "circle" => {
            let r = length("r", diagonal).unwrap_or(0.0);
            if !(r > 0.0) {
                return None;
            }
            PathData::ellipse(Vec2::new(x_of("cx"), y_of("cy")), r, r)
        }
        "ellipse" => {
            let (rx, ry) = (x_of("rx"), y_of("ry"));
            if !(rx > 0.0 && ry > 0.0) {
                return None;
            }
            PathData::ellipse(Vec2::new(x_of("cx"), y_of("cy")), rx, ry)
        }
        "line" => PathData::line(Vec2::new(x_of("x1"), y_of("y1")), Vec2::new(x_of("x2"), y_of("y2"))),
        "polyline" | "polygon" => {
            let numbers = svg_numbers(svg_attr(attrs, "points")?);
            let points: Vec<Vec2> = numbers.chunks_exact(2).map(|c| Vec2::new(c[0], c[1])).collect();
            if kind == "polygon" { PathData::polygon(&points) } else { PathData::polyline(&points) }
        }
        _ => return None,
    };
    (!path.is_empty()).then_some(path)
}

/// Read an SVG document into a [`VectorDoc`].
///
/// Understood: the `<svg>` root with `viewBox`/`width`/`height` (the document works in view box
/// units, moved so the box starts at 0,0), `<g>` nesting with `transform`, `<path>`, `<rect>`
/// (with `rx`/`ry`), `<circle>`, `<ellipse>`, `<line>`, `<polyline>`, `<polygon>`, plain `<text>`
/// (its `<tspan>` content joined into one line), `<title>` (the document name), the presentation
/// attributes `fill`, `stroke`, `stroke-width`, `opacity`, `fill-opacity`, `stroke-opacity`,
/// `fill-rule`, `display`, `visibility`, `color`, `font-size`, `font-family`, `text-anchor`, the
/// same in an inline `style`, their inheritance from groups, and what [`VectorDoc::to_svg`]
/// writes (`data-name`, `data-locked`). Transforms are baked into the path data (stroke widths
/// and font sizes are scaled by [`Affine2::mean_scale`]); group opacity is multiplied into each
/// element. Everything else (`<defs>`, `<use>`, `<style>` sheets, gradients, images, clipping,
/// unknown elements) is skipped without an error; only XML that is not well formed fails.
pub fn import_svg(text: &str) -> Result<VectorDoc, SvgError> {
    let mut reader = XmlReader { text, i: if text.starts_with('\u{feff}') { 3 } else { 0 } };
    let mut doc = VectorDoc { name: String::new(), ..VectorDoc::default() };
    let mut stack: Vec<SvgNode> = Vec::new();
    let mut seen_root = false;
    while let Some(event) = reader.next()? {
        match event {
            XmlEvent::Text(chars) => {
                for node in stack.iter_mut().rev() {
                    match &mut node.kind {
                        SvgNodeKind::Text(t) => t.content.push_str(&chars),
                        SvgNodeKind::Title(title) => title.push_str(&chars),
                        SvgNodeKind::Span => continue,
                        _ => {}
                    }
                    break;
                }
            }
            XmlEvent::Start { name, attrs, empty, position } => {
                let local = local_name(name);
                let viewport = Vec2::new(doc.width, doc.height);
                let kind = match stack.last().map(|node| &node.kind) {
                    None if seen_root => SvgNodeKind::Skip,
                    None => {
                        if local != "svg" {
                            return Err(SvgError { position, kind: SvgErrorKind::NoSvgRoot });
                        }
                        seen_root = true;
                        let style = SvgStyle::initial().child(&attrs);
                        let view_box = svg_attr(&attrs, "viewBox").map(svg_numbers).filter(|v| v.len() == 4 && v[2] > 0.0 && v[3] > 0.0);
                        let mut ctm = Affine2::IDENTITY;
                        if let Some(view_box) = view_box {
                            doc.width = view_box[2];
                            doc.height = view_box[3];
                            ctm = Affine2::translate(-view_box[0], -view_box[1]);
                        } else {
                            let size = |name: &str, default: f32| svg_attr(&attrs, name).and_then(|v| svg_length(v, 16.0, default)).filter(|v| *v > 0.0).unwrap_or(default);
                            doc.width = size("width", doc.width);
                            doc.height = size("height", doc.height);
                        }
                        SvgNodeKind::Group { style, ctm }
                    }
                    Some(SvgNodeKind::Skip | SvgNodeKind::Title(_)) => SvgNodeKind::Skip,
                    Some(SvgNodeKind::Defs) => match local {
                        "linearGradient" => {
                            let id = svg_attr(&attrs, "id").map(str::trim).unwrap_or("").to_owned();
                            let units = match svg_attr(&attrs, "gradientUnits").map(str::trim) {
                                Some("userSpaceOnUse") => GradientUnits::UserSpaceOnUse,
                                _ => GradientUnits::ObjectBoundingBox,
                            };
                            let kind = GradientKind::Linear {
                                x1: grad_coord(&attrs, "x1", units, 0.0),
                                y1: grad_coord(&attrs, "y1", units, 0.0),
                                x2: grad_coord(&attrs, "x2", units, 1.0),
                                y2: grad_coord(&attrs, "y2", units, 0.0),
                            };
                            SvgNodeKind::Gradient(VectorGradient { id, kind, units, stops: Vec::new() })
                        }
                        "radialGradient" => {
                            let id = svg_attr(&attrs, "id").map(str::trim).unwrap_or("").to_owned();
                            let units = match svg_attr(&attrs, "gradientUnits").map(str::trim) {
                                Some("userSpaceOnUse") => GradientUnits::UserSpaceOnUse,
                                _ => GradientUnits::ObjectBoundingBox,
                            };
                            let kind = GradientKind::Radial {
                                cx: grad_coord(&attrs, "cx", units, 0.5),
                                cy: grad_coord(&attrs, "cy", units, 0.5),
                                r: grad_coord(&attrs, "r", units, 0.5),
                                fx: svg_attr(&attrs, "fx").map(|_| grad_coord(&attrs, "fx", units, 0.5)),
                                fy: svg_attr(&attrs, "fy").map(|_| grad_coord(&attrs, "fy", units, 0.5)),
                            };
                            SvgNodeKind::Gradient(VectorGradient { id, kind, units, stops: Vec::new() })
                        }
                        _ => SvgNodeKind::Skip,
                    },
                    Some(SvgNodeKind::Gradient(_)) => {
                        if local == "stop" {
                            let stop = parse_gradient_stop(&attrs);
                            if let Some(SvgNode { kind: SvgNodeKind::Gradient(g), .. }) = stack.last_mut() {
                                g.stops.push(stop);
                            }
                        }
                        SvgNodeKind::Skip
                    }
                    Some(SvgNodeKind::Text(_) | SvgNodeKind::Span) => {
                        if matches!(local, "tspan" | "a" | "textPath") { SvgNodeKind::Span } else { SvgNodeKind::Skip }
                    }
                    Some(SvgNodeKind::Group { style, ctm }) => {
                        let own = svg_attr(&attrs, "transform").and_then(parse_transform).unwrap_or(Affine2::IDENTITY);
                        let name_attr = svg_attr(&attrs, "data-name").or_else(|| svg_attr(&attrs, "inkscape:label")).unwrap_or("").to_owned();
                        let locked = svg_attr(&attrs, "data-locked").is_some_and(|v| v.trim() == "true");
                        match local {
                            "defs" => SvgNodeKind::Defs,
                            "linearGradient" | "radialGradient" => {
                                let id = svg_attr(&attrs, "id").map(str::trim).unwrap_or("").to_owned();
                                let units = match svg_attr(&attrs, "gradientUnits").map(str::trim) {
                                    Some("userSpaceOnUse") => GradientUnits::UserSpaceOnUse,
                                    _ => GradientUnits::ObjectBoundingBox,
                                };
                                let kind = if local == "linearGradient" {
                                    GradientKind::Linear {
                                        x1: grad_coord(&attrs, "x1", units, 0.0),
                                        y1: grad_coord(&attrs, "y1", units, 0.0),
                                        x2: grad_coord(&attrs, "x2", units, 1.0),
                                        y2: grad_coord(&attrs, "y2", units, 0.0),
                                    }
                                } else {
                                    GradientKind::Radial {
                                        cx: grad_coord(&attrs, "cx", units, 0.5),
                                        cy: grad_coord(&attrs, "cy", units, 0.5),
                                        r: grad_coord(&attrs, "r", units, 0.5),
                                        fx: svg_attr(&attrs, "fx").map(|_| grad_coord(&attrs, "fx", units, 0.5)),
                                        fy: svg_attr(&attrs, "fy").map(|_| grad_coord(&attrs, "fy", units, 0.5)),
                                    }
                                };
                                SvgNodeKind::Gradient(VectorGradient { id, kind, units, stops: Vec::new() })
                            }
                            "g" | "a" | "switch" => SvgNodeKind::Group { style: style.child(&attrs), ctm: ctm.multiply(&own) },
                            "svg" => {
                                // A nested viewport: only its offset is honoured.
                                let offset = Affine2::translate(
                                    svg_attr(&attrs, "x").and_then(|v| svg_length(v, style.font_size, viewport.x)).unwrap_or(0.0),
                                    svg_attr(&attrs, "y").and_then(|v| svg_length(v, style.font_size, viewport.y)).unwrap_or(0.0),
                                );
                                SvgNodeKind::Group { style: style.child(&attrs), ctm: ctm.multiply(&offset) }
                            }
                            "image" => {
                                let style = style.child(&attrs);
                                let ctm = ctm.multiply(&own);
                                let href = svg_attr(&attrs, "href").or_else(|| svg_attr(&attrs, "xlink:href"));
                                if let Some((mime, data_b64)) = href.and_then(parse_data_image_href) {
                                    let x = svg_attr(&attrs, "x").and_then(|v| svg_length(v, style.font_size, viewport.x)).unwrap_or(0.0);
                                    let y = svg_attr(&attrs, "y").and_then(|v| svg_length(v, style.font_size, viewport.y)).unwrap_or(0.0);
                                    let w = svg_attr(&attrs, "width").and_then(|v| svg_length(v, style.font_size, viewport.x)).unwrap_or(0.0);
                                    let h = svg_attr(&attrs, "height").and_then(|v| svg_length(v, style.font_size, viewport.y)).unwrap_or(0.0);
                                    if w > 0.0 && h > 0.0 {
                                        let p0 = ctm.apply(Vec2::new(x, y));
                                        let p1 = ctm.apply(Vec2::new(x + w, y + h));
                                        let rect = Rect2::from_points(p0, p1);
                                        let reference = svg_attr(&attrs, "data-reference").is_some_and(|v| v.trim() == "true");
                                        doc.images.push(VectorImage {
                                            id: import_id(&doc, &attrs, "image"),
                                            name: name_attr,
                                            x: rect.min.x + 0.0,
                                            y: rect.min.y + 0.0,
                                            width: rect.width(),
                                            height: rect.height(),
                                            opacity: style.opacity,
                                            visible: !style.display_none && !style.hidden,
                                            locked,
                                            reference,
                                            mime,
                                            data_b64: data_b64.into(),
                                        });
                                    }
                                }
                                SvgNodeKind::Skip
                            }
                            "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" => {
                                let style = style.child(&attrs);
                                let ctm = ctm.multiply(&own);
                                let outline = svg_shape(local, &attrs, &style, viewport).and_then(|shape| shape.transformed(&ctm));
                                if let Some(outline) = outline {
                                    let stroke_width = style.stroke_width * ctm.mean_scale();
                                    doc.paths.push(VectorPath {
                                        id: import_id(&doc, &attrs, local),
                                        d: outline.to_svg_d(),
                                        fill: style.paint(&style.fill, style.fill_opacity, &doc),
                                        stroke: style.paint(&style.stroke, style.stroke_opacity, &doc),
                                        stroke_width: if stroke_width.is_finite() { stroke_width } else { style.stroke_width },
                                        name: name_attr,
                                        opacity: style.opacity,
                                        visible: !style.display_none && !style.hidden,
                                        locked,
                                        fill_rule: style.fill_rule,
                                    });
                                }
                                SvgNodeKind::Skip
                            }
                            "text" => {
                                let style = style.child(&attrs);
                                let first = |name: &str, percent_of: f32| {
                                    svg_attr(&attrs, name)
                                        .and_then(|v| v.split(|c: char| c.is_whitespace() || c == ',').find(|part| !part.is_empty()))
                                        .and_then(|v| svg_length(v, style.font_size, percent_of))
                                        .unwrap_or(0.0)
                                };
                                SvgNodeKind::Text(Box::new(SvgText {
                                    id: svg_attr(&attrs, "id").map(|id| id.trim().to_owned()).filter(|id| !id.is_empty()),
                                    name: name_attr,
                                    locked,
                                    position: Vec2::new(first("x", viewport.x), first("y", viewport.y)),
                                    ctm: ctm.multiply(&own),
                                    style,
                                    content: String::new(),
                                }))
                            }
                            "title" if stack.len() == 1 => SvgNodeKind::Title(String::new()),
                            _ => SvgNodeKind::Skip,
                        }
                    }
                };
                if empty {
                    finish_svg_node(&mut doc, kind);
                } else {
                    stack.push(SvgNode { name, kind });
                }
            }
            XmlEvent::End { name, position } => match stack.pop() {
                Some(node) if node.name == name => finish_svg_node(&mut doc, node.kind),
                _ => return Err(SvgError { position, kind: SvgErrorKind::MismatchedTag }),
            },
        }
    }
    if !stack.is_empty() {
        return Err(SvgError { position: text.len(), kind: SvgErrorKind::UnexpectedEnd });
    }
    if !seen_root {
        return Err(SvgError { position: text.len(), kind: SvgErrorKind::NoSvgRoot });
    }
    Ok(doc)
}

/// What closing an element adds to the document: a finished text, or the title.
fn finish_svg_node(doc: &mut VectorDoc, kind: SvgNodeKind) {
    match kind {
        SvgNodeKind::Text(text) => {
            let content = if text.style.preserve_space { text.content.clone() } else { collapse_spaces(&text.content) };
            let position = text.ctm.apply(text.position);
            let font_size = text.style.font_size * text.ctm.mean_scale();
            if content.is_empty() || !finite(position) || !font_size.is_finite() {
                return;
            }
            let id = match text.id {
                Some(id) if find_item(doc, &id).is_none() => id,
                _ => unique_id(doc, "text"),
            };
            doc.texts.push(VectorText {
                id,
                text: content,
                x: position.x + 0.0,
                y: position.y + 0.0,
                font_size,
                fill: text.style.paint(&text.style.fill, text.style.fill_opacity, doc),
                font_family: text.style.font_family.clone(),
                anchor: text.style.text_anchor,
                name: text.name,
                opacity: text.style.opacity,
                visible: !text.style.display_none && !text.style.hidden,
                locked: text.locked,
            });
        }
        SvgNodeKind::Gradient(grad) => {
            if !grad.id.is_empty() && !grad.stops.is_empty() {
                upsert_gradient(doc, grad);
            }
        }
        SvgNodeKind::Title(title) => {
            if doc.name.is_empty() {
                doc.name = collapse_spaces(&title);
            }
        }
        SvgNodeKind::Group { .. } | SvgNodeKind::Defs | SvgNodeKind::Skip | SvgNodeKind::Span => {}
    }
}
