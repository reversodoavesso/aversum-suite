//! Drawing: a paper and the marks made on it, each one still a thing of its own that can be moved or taken away. The file gets what
//! [`Doc::flat`] makes of them; the window draws the same [`Mark::lines`] while a mark is being made.

use std::sync::Arc;

use image::{Rgba, RgbaImage};

pub type Pt = (f32, f32);
pub type Colour = [u8; 3];

pub const FONT: &str = "Segoe UI";
/// The longest side of a paper.
pub const MOST: u32 = 8192;
/// How far a colour may be from the one under the pointer and still be filled.
const NEAR: i32 = 40;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Pencil,
    /// Wide, and what is under it still shows.
    Marker,
    /// Paper again.
    Eraser,
    Line,
    Arrow,
    Box { full: bool },
    Oval { full: bool },
    Text(String),
    /// Large squares in the place of what is not to be read.
    Hide,
    Picture(Arc<RgbaImage>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub kind: Kind,
    /// Where the pointer went. Shapes keep the first and the last.
    pub points: Vec<Pt>,
    pub colour: Colour,
    /// Of the line, or the height of the letters.
    pub width: f32,
}

impl Mark {
    pub fn new(kind: Kind, at: Pt, colour: Colour, width: f32) -> Self {
        let points = match &kind {
            Kind::Picture(p) => vec![at, (at.0 + p.width() as f32, at.1 + p.height() as f32)],
            _ => vec![at],
        };
        Self { kind, points, colour, width }
    }

    fn free(&self) -> bool {
        matches!(self.kind, Kind::Pencil | Kind::Marker | Kind::Eraser)
    }

    /// The pointer went on. `even`: as wide as high, or straight at an eighth of a turn.
    pub fn go(&mut self, to: Pt, even: bool) {
        let from = self.points[0];
        if self.free() {
            if self.points.last().is_none_or(|l| (l.0 - to.0).hypot(l.1 - to.1) >= 0.7) {
                self.points.push(to);
            }
            return;
        }
        let (mut x, mut y) = (to.0 - from.0, to.1 - from.1);
        if even {
            if matches!(self.kind, Kind::Line | Kind::Arrow) {
                let (long, step) = (x.hypot(y), std::f32::consts::FRAC_PI_4);
                let turn = (y.atan2(x) / step).round() * step;
                (x, y) = (long * turn.cos(), long * turn.sin());
            } else {
                let side = x.abs().max(y.abs());
                (x, y) = (side.copysign(x), side.copysign(y));
            }
        }
        self.points.truncate(1);
        self.points.push((from.0 + x, from.1 + y));
    }

    /// Whether there is anything to see.
    pub fn counts(&self) -> bool {
        match &self.kind {
            Kind::Pencil | Kind::Marker | Kind::Eraser | Kind::Picture(_) => true,
            Kind::Text(t) => !t.trim().is_empty(),
            _ => self.points.len() > 1 && { let (a, b) = self.corners(); (b.0 - a.0).max(b.1 - a.1) >= 2. },
        }
    }

    pub fn moved(&self, by: Pt) -> Self {
        Self { points: self.points.iter().map(|p| (p.0 + by.0, p.1 + by.1)).collect(), ..self.clone() }
    }

    fn corners(&self) -> (Pt, Pt) {
        let first = self.points[0];
        self.points.iter().fold((first, first), |(a, b), p| ((a.0.min(p.0), a.1.min(p.1)), (b.0.max(p.0), b.1.max(p.1))))
    }

    /// How wide its line is drawn.
    pub fn line(&self) -> f32 {
        match self.kind {
            Kind::Marker => (self.width * 3.).max(12.),
            Kind::Eraser => (self.width * 3.).max(8.),
            _ => self.width.max(1.),
        }
    }

    fn head(&self) -> f32 {
        (self.line() * 4.).max(14.)
    }

    /// Left, top, right and bottom of what it covers.
    pub fn bounds(&self) -> [f32; 4] {
        let (a, b) = self.corners();
        let r = match self.kind {
            Kind::Text(ref t) => {
                let size = self.width.round() as i32;
                let (w, h) = system::text_mask::draw(t, FONT, size).map_or((0, 0), |m| (m.width, m.height));
                let edge = system::text_mask::edge(size) as f32;
                return [a.0, a.1, a.0 + w as f32 - 2. * edge, a.1 + h as f32 - 2. * edge];
            }
            Kind::Hide | Kind::Picture(_) => 0.,
            Kind::Box { full: true } | Kind::Oval { full: true } => 0.,
            Kind::Arrow => self.head(),
            _ => self.line() / 2.,
        };
        [a.0 - r, a.1 - r, b.0 + r, b.1 + r]
    }

    /// Whether a click there means this one.
    pub fn hit(&self, at: Pt) -> bool {
        let inside = |[l, t, r, b]: [f32; 4]| at.0 >= l && at.0 <= r && at.1 >= t && at.1 <= b;
        match self.kind {
            // Not where it is clear.
            Kind::Picture(ref p) => inside(self.bounds()) && {
                let (x, y) = ((at.0 - self.points[0].0) as u32, (at.1 - self.points[0].1) as u32);
                x < p.width() && y < p.height() && p.get_pixel(x, y).0[3] > 0
            },
            Kind::Text(_) | Kind::Hide | Kind::Box { full: true } | Kind::Oval { full: true } => inside(self.bounds()),
            _ => {
                let reach = self.line() / 2. + 5.;
                self.lines().iter().any(|l| near(l, at) <= reach)
            }
        }
    }

    /// Its outline. A full one is closed.
    pub fn lines(&self) -> Vec<Vec<Pt>> {
        let (first, last) = (self.points[0], self.points[self.points.len() - 1]);
        let (a, b) = self.corners();
        match self.kind {
            Kind::Pencil | Kind::Marker | Kind::Eraser => vec![self.points.clone()],
            Kind::Line => vec![vec![first, last]],
            Kind::Arrow => {
                let (x, y) = (last.0 - first.0, last.1 - first.1);
                let (turn, long) = (y.atan2(x), self.head().min(x.hypot(y)));
                let side = |by: f32| (last.0 - long * (turn + by).cos(), last.1 - long * (turn + by).sin());
                vec![vec![first, last], vec![side(0.5), last, side(-0.5)]]
            }
            Kind::Box { .. } | Kind::Hide | Kind::Picture(_) => vec![vec![a, (b.0, a.1), b, (a.0, b.1), a]],
            Kind::Oval { .. } => {
                let (cx, cy, rx, ry) = ((a.0 + b.0) / 2., (a.1 + b.1) / 2., (b.0 - a.0) / 2., (b.1 - a.1) / 2.);
                let n = ((rx + ry).sqrt() * 6.).clamp(16., 360.) as usize;
                vec![(0..=n).map(|i| {
                    let (y, x) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
                    (cx + rx * x, cy + ry * y)
                }).collect()]
            }
            Kind::Text(_) => Vec::new(),
        }
    }

    fn draw(&self, on: &mut RgbaImage) {
        let (w, h) = (on.width() as i32, on.height() as i32);
        match &self.kind {
            Kind::Pencil | Kind::Line | Kind::Arrow | Kind::Box { full: false } | Kind::Oval { full: false } => Cover::strokes(&self.lines(), self.line(), w, h).ink(on, self.colour, 1.),
            Kind::Marker => Cover::strokes(&self.lines(), self.line(), w, h).ink(on, self.colour, 0.4),
            Kind::Eraser => Cover::strokes(&self.lines(), self.line(), w, h).ink(on, [255; 3], 1.),
            Kind::Box { full: true } => {
                let (a, b) = self.corners();
                // How much of a dot lies between two edges.
                let share = |at: i32, from: f32, to: f32| ((at + 1) as f32).min(to) - (at as f32).max(from);
                Cover::of(self.bounds(), w, h, |x, y| share(x, a.0, b.0).clamp(0., 1.) * share(y, a.1, b.1).clamp(0., 1.)).ink(on, self.colour, 1.);
            }
            Kind::Oval { full: true } => {
                let (a, b) = self.corners();
                let (cx, cy, rx, ry) = ((a.0 + b.0) / 2., (a.1 + b.1) / 2., ((b.0 - a.0) / 2.).max(0.5), ((b.1 - a.1) / 2.).max(0.5));
                Cover::of(self.bounds(), w, h, |x, y| {
                    let (x, y) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                    let (k, slope) = ((x / rx).hypot(y / ry), (x / (rx * rx)).hypot(y / (ry * ry)));
                    if slope == 0. { 1. } else { (0.5 - k * (k - 1.) / slope).clamp(0., 1.) }
                }).ink(on, self.colour, 1.);
            }
            Kind::Text(t) => {
                let size = self.width.round() as i32;
                let Some(m) = system::text_mask::draw(t, FONT, size) else { return };
                let edge = system::text_mask::edge(size);
                let (x, y) = (self.points[0].0.round() as i32 - edge, self.points[0].1.round() as i32 - edge);
                Cover::of([x as f32, y as f32, (x + m.width as i32) as f32, (y + m.height as i32) as f32], w, h, |cx, cy| {
                    let (cx, cy) = ((cx - x) as usize, (cy - y) as usize);
                    if cx < m.width && cy < m.height { f32::from(m.cover[cy * m.width + cx]) / 255. } else { 0. }
                }).ink(on, self.colour, 1.);
            }
            Kind::Hide => hide(on, self.bounds()),
            Kind::Picture(p) => image::imageops::overlay(on, &**p, self.points[0].0.round() as i64, self.points[0].1.round() as i64),
        }
    }
}

/// The distance from a point to a line of many points.
fn near(line: &[Pt], at: Pt) -> f32 {
    if let [one] = line {
        return (at.0 - one.0).hypot(at.1 - one.1);
    }
    line.windows(2).map(|w| apart(w[0], w[1], at)).fold(f32::MAX, f32::min)
}

fn apart(a: Pt, b: Pt, at: Pt) -> f32 {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let long = x * x + y * y;
    let t = if long == 0. { 0. } else { (((at.0 - a.0) * x + (at.1 - a.1) * y) / long).clamp(0., 1.) };
    (at.0 - a.0 - t * x).hypot(at.1 - a.1 - t * y)
}

/// How much of each dot a mark covers, so that a line that crosses itself is inked once.
struct Cover {
    x: i32,
    y: i32,
    wide: i32,
    dots: Vec<f32>,
}

impl Cover {
    /// The dots that these bounds touch on a paper of `w` by `h`.
    fn room([l, t, r, b]: [f32; 4], w: i32, h: i32) -> (i32, i32, i32, i32) {
        ((l.floor() as i32).clamp(0, w), (t.floor() as i32).clamp(0, h), (r.ceil() as i32).clamp(0, w), (b.ceil() as i32).clamp(0, h))
    }

    fn of(bounds: [f32; 4], w: i32, h: i32, share: impl Fn(i32, i32) -> f32) -> Self {
        let (l, t, r, b) = Self::room(bounds, w, h);
        Self { x: l, y: t, wide: r - l, dots: (t..b).flat_map(|y| (l..r).map(move |x| (x, y))).map(|(x, y)| share(x, y)).collect() }
    }

    fn strokes(lines: &[Vec<Pt>], width: f32, w: i32, h: i32) -> Self {
        let reach = width / 2. + 1.;
        let around = |points: &mut dyn Iterator<Item = Pt>| points.fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |[l, t, r, b], p| [l.min(p.0 - reach), t.min(p.1 - reach), r.max(p.0 + reach), b.max(p.1 + reach)]);
        let mut out = Self::of(around(&mut lines.iter().flatten().copied()), w, h, |_, _| 0.);
        for line in lines {
            let mut one = |a: Pt, b: Pt| {
                let (l, t, r, bottom) = Self::room(around(&mut [a, b].into_iter()), w, h);
                for y in t..bottom {
                    for x in l..r {
                        let share = (width / 2. + 0.5 - apart(a, b, (x as f32 + 0.5, y as f32 + 0.5))).clamp(0., 1.);
                        let dot = &mut out.dots[((y - out.y) * out.wide + x - out.x) as usize];
                        *dot = dot.max(share);
                    }
                }
            };
            match line[..] {
                [p] => one(p, p),
                _ => line.windows(2).for_each(|w| one(w[0], w[1])),
            }
        }
        out
    }

    fn ink(&self, on: &mut RgbaImage, colour: Colour, strength: f32) {
        for (i, &share) in self.dots.iter().enumerate().filter(|d| *d.1 > 0.) {
            let (x, y) = (self.x + i as i32 % self.wide, self.y + i as i32 / self.wide);
            let dot = on.get_pixel_mut(x as u32, y as u32);
            let over = share * strength;
            let under = f32::from(dot.0[3]) / 255. * (1. - over);
            let all = over + under;
            for (to, from) in dot.0.iter_mut().zip(colour) {
                *to = ((f32::from(from) * over + f32::from(*to) * under) / all).round() as u8;
            }
            dot.0[3] = (all * 255.).round() as u8;
        }
    }
}

/// Everything of one colour around a point, in another one: what it painted, as a mark of its own.
pub fn fill(mut on: RgbaImage, at: Pt, colour: Colour) -> Option<Mark> {
    let before = on.clone();
    let (w, h) = (on.width() as i32, on.height() as i32);
    let (x, y) = (at.0.floor() as i32, at.1.floor() as i32);
    if x < 0 || y < 0 || x >= w || y >= h {
        return None;
    }
    let seed = on.get_pixel(x as u32, y as u32).0;
    let like = |d: &Rgba<u8>| d.0.iter().zip(seed).all(|(&a, b)| (i32::from(a) - i32::from(b)).abs() <= NEAR);
    let mut seen = vec![false; (w * h) as usize];
    let mut next = vec![(x, y)];
    let new = Rgba([colour[0], colour[1], colour[2], 255]);
    // Whole rows at a time.
    while let Some((x, y)) = next.pop() {
        if seen[(y * w + x) as usize] {
            continue;
        }
        let open = |x: i32, seen: &[bool]| !seen[(y * w + x) as usize] && like(on.get_pixel(x as u32, y as u32));
        let (mut l, mut r) = (x, x);
        while l > 0 && open(l - 1, &seen) {
            l -= 1;
        }
        while r < w - 1 && open(r + 1, &seen) {
            r += 1;
        }
        for x in l..=r {
            seen[(y * w + x) as usize] = true;
        }
        for up in [y - 1, y + 1] {
            if up < 0 || up >= h {
                continue;
            }
            let mut inside = false;
            for x in l..=r {
                let now = !seen[(up * w + x) as usize] && like(on.get_pixel(x as u32, up as u32));
                if now && !inside {
                    next.push((x, up));
                }
                inside = now;
            }
        }
    }
    // The soft edge of a line has some of the old colour in it: that share changes too, or a pale rim would stay.
    let mut rim = std::collections::HashSet::new();
    for (i, _) in seen.iter().enumerate().filter(|s| *s.1) {
        let (x, y) = (i as i32 % w, i as i32 / w);
        on.put_pixel(x as u32, y as u32, new);
        rim.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].into_iter().filter(|&(x, y)| x >= 0 && y >= 0 && x < w && y < h && !seen[(y * w + x) as usize]));
    }
    for (x, y) in rim {
        let dot = on.get_pixel_mut(x as u32, y as u32);
        let far = dot.0[..3].iter().zip(seed).map(|(&a, b)| a.abs_diff(b)).max().unwrap_or(0);
        let old = 1. - f32::from(far) / 255.;
        for ((to, was), now) in dot.0.iter_mut().zip(seed).zip(colour) {
            *to = (f32::from(*to) + (f32::from(now) - f32::from(was)) * old).round().clamp(0., 255.) as u8;
        }
    }
    let new = on.enumerate_pixels().filter(|(x, y, d)| before.get_pixel(*x, *y) != *d);
    let [l, t, r, b] = new.clone().fold([u32::MAX, u32::MAX, 0, 0], |[l, t, r, b], (x, y, _)| [l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
    if l >= r {
        return None;
    }
    let mut out = RgbaImage::new(r - l, b - t);
    new.for_each(|(x, y, d)| out.put_pixel(x - l, y - t, *d));
    Some(Mark::new(Kind::Picture(Arc::new(out)), (l as f32, t as f32), colour, 1.))
}

fn hide(on: &mut RgbaImage, bounds: [f32; 4]) {
    let (l, t, r, b) = Cover::room(bounds, on.width() as i32, on.height() as i32);
    // Few squares: from small ones, letters can be guessed.
    let side = ((r - l).min(b - t) / 4).clamp(12, 64);
    for y in (t..b).step_by(side as usize) {
        for x in (l..r).step_by(side as usize) {
            let dots = || (y..(y + side).min(b)).flat_map(move |y| (x..(x + side).min(r)).map(move |x| (x as u32, y as u32)));
            let (mut sum, mut n) = ([0u32; 4], 0);
            for (x, y) in dots() {
                n += 1;
                sum.iter_mut().zip(on.get_pixel(x, y).0).for_each(|(s, v)| *s += u32::from(v));
            }
            let mean = Rgba(sum.map(|s| (s / n.max(1)) as u8));
            dots().for_each(|(x, y)| on.put_pixel(x, y, mean));
        }
    }
}

/// Cheap to copy: what does not change is shared, so that each step back is one of these.
#[derive(Clone)]
pub struct Doc {
    pub paper: Arc<RgbaImage>,
    pub marks: Vec<Arc<Mark>>,
}

impl PartialEq for Doc {
    fn eq(&self, other: &Self) -> bool {
        self.marks.len() == other.marks.len() && self.grew(other)
    }
}

impl Doc {
    pub fn blank(width: u32, height: u32) -> Self {
        Self { paper: Arc::new(RgbaImage::from_pixel(width.clamp(1, MOST), height.clamp(1, MOST), Rgba([255; 4]))), marks: Vec::new() }
    }

    pub fn size(&self) -> (u32, u32) {
        self.paper.dimensions()
    }

    /// Whether it is `before` with nothing but more marks on top.
    pub fn grew(&self, before: &Self) -> bool {
        Arc::ptr_eq(&self.paper, &before.paper) && self.marks.len() >= before.marks.len() && self.marks.iter().zip(&before.marks).all(|(a, b)| Arc::ptr_eq(a, b))
    }

    /// Another size, from the left top corner. What is new is white.
    pub fn sized(&self, width: u32, height: u32) -> Self {
        let mut paper = RgbaImage::from_pixel(width.clamp(1, MOST), height.clamp(1, MOST), Rgba([255; 4]));
        image::imageops::replace(&mut paper, &*self.paper, 0, 0);
        Self { paper: Arc::new(paper), marks: self.marks.clone() }
    }

    /// The mark on top there.
    pub fn at(&self, at: Pt) -> Option<usize> {
        self.marks.iter().rposition(|m| m.kind != Kind::Eraser && m.hit(at))
    }

    /// The whole as one picture. With one made before, only what came since is drawn.
    pub fn flat(&self, before: Option<(&Self, &RgbaImage)>) -> RgbaImage {
        let (mut out, from) = match before {
            Some((doc, picture)) if self.grew(doc) => (picture.clone(), doc.marks.len()),
            _ => ((*self.paper).clone(), 0),
        };
        self.marks[from..].iter().for_each(|m| m.draw(&mut out));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Colour = [255, 0, 0];

    fn mark(kind: Kind, from: Pt, to: Pt, width: f32) -> Mark {
        let mut m = Mark::new(kind, from, RED, width);
        m.go(to, false);
        m
    }

    fn drawn(marks: Vec<Mark>) -> RgbaImage {
        Doc { marks: marks.into_iter().map(Arc::new).collect(), ..Doc::blank(100, 80) }.flat(None)
    }

    #[test]
    fn a_line_is_as_wide_as_asked() {
        let p = drawn(vec![mark(Kind::Line, (10., 40.), (90., 40.), 4.)]);
        let red = (0..80).filter(|&y| p.get_pixel(50, y).0 == [255, 0, 0, 255]).count();
        assert_eq!(red, 4);
        assert_eq!(p.get_pixel(50, 30).0, [255; 4]);
    }

    #[test]
    fn a_marker_that_crosses_itself_is_inked_once() {
        let mut m = Mark::new(Kind::Marker, (10., 40.), RED, 4.);
        for to in [(90., 40.), (10., 40.)] {
            m.go(to, false);
        }
        assert_eq!(drawn(vec![m]).get_pixel(50, 40).0, [255, 153, 153, 255]);
    }

    #[test]
    fn a_fill_stops_at_the_line() {
        let frame = mark(Kind::Box { full: false }, (20., 20.), (60., 60.), 3.);
        let paint = fill(drawn(vec![frame.clone()]), (40., 40.), [0, 0, 255]).unwrap();
        assert!(paint.hit((40., 40.)) && !paint.hit((5., 5.)));
        let p = drawn(vec![frame, paint]);
        assert_eq!(p.get_pixel(40, 40).0, [0, 0, 255, 255]);
        assert_eq!(p.get_pixel(5, 5).0, [255; 4]);
        assert_eq!(p.get_pixel(20, 40).0, [255, 0, 0, 255]);
    }

    #[test]
    fn full_shapes_cover_their_middle_and_nothing_outside() {
        for kind in [Kind::Box { full: true }, Kind::Oval { full: true }] {
            let p = drawn(vec![mark(kind, (60., 60.), (20., 20.), 1.)]);
            assert_eq!(p.get_pixel(40, 40).0, [255, 0, 0, 255]);
            assert_eq!((p.get_pixel(18, 40).0, p.get_pixel(61, 40).0), ([255; 4], [255; 4]));
        }
    }

    #[test]
    fn what_is_hidden_has_one_colour_in_each_square() {
        let p = drawn(vec![mark(Kind::Line, (0., 40.), (100., 40.), 6.), mark(Kind::Hide, (0., 24.), (48., 72.), 1.)]);
        assert_eq!(p.get_pixel(1, 37), p.get_pixel(10, 47));
        assert_ne!(p.get_pixel(1, 37).0, [255, 0, 0, 255]);
    }

    #[test]
    fn even_shapes_and_straight_lines() {
        let mut m = Mark::new(Kind::Box { full: false }, (10., 10.), RED, 1.);
        m.go((40., -5.), true);
        assert_eq!(m.points[1], (40., -20.));
        let mut m = Mark::new(Kind::Line, (10., 10.), RED, 1.);
        m.go((50., 13.), true);
        assert!((m.points[1].1 - 10.).abs() < 0.01);
    }

    #[test]
    fn a_click_finds_the_mark_on_top() {
        let doc = Doc { marks: vec![Arc::new(mark(Kind::Box { full: true }, (10., 10.), (60., 60.), 1.)), Arc::new(mark(Kind::Line, (0., 30.), (90., 30.), 2.))], ..Doc::blank(100, 80) };
        assert_eq!((doc.at((40., 31.)), doc.at((40., 50.)), doc.at((90., 75.))), (Some(1), Some(0), None));
    }

    #[test]
    fn drawing_on_what_was_drawn_gives_the_same() {
        let first = Doc { marks: vec![Arc::new(mark(Kind::Line, (5., 5.), (90., 60.), 3.))], ..Doc::blank(100, 80) };
        let mut second = first.clone();
        let more = if system::offers(system::Need::Letters) { Mark::new(Kind::Text("Olá".into()), (10., 10.), RED, 30.) } else { mark(Kind::Line, (5., 60.), (90., 5.), 3.) };
        second.marks.push(Arc::new(more));
        assert!(second.grew(&first) && !first.grew(&second));
        assert_eq!(second.flat(Some((&first, &first.flat(None)))), second.flat(None));
        assert_ne!(second.flat(None), first.flat(None));
    }
}
