//! Where the dock stands, and what stands beside it. `along` is a place on the screen measured along the dock's edge: across for a dock
//! at the bottom or the top, down for one at a side.

use crate::win::{self, Edges, Screen};
use apps::dock::{Dock, Edge, Form, Show};
use gpui::{Bounds, Pixels, point, px, size};
use std::sync::{LazyLock, RwLock};

/// The threads that place windows read it too.
static NOW: LazyLock<RwLock<Dock>> = LazyLock::new(|| RwLock::new(Dock::load()));

/// Between what opens and the ends of the screen.
const ASIDE: f32 = 8.;

pub fn dock() -> Dock {
    *NOW.read().unwrap_or_else(|p| p.into_inner())
}

pub fn set(dock: Dock) {
    *NOW.write().unwrap_or_else(|p| p.into_inner()) = dock;
}

pub fn device(b: Bounds<Pixels>, scale: f32) -> Edges {
    let dev = |v: Pixels| (f32::from(v) * scale).round() as i32;
    [dev(b.left()), dev(b.top()), dev(b.right()), dev(b.bottom())]
}

fn bounds(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(left), px(top)), size(px(width), px(height)))
}

/// Where the edge starts on the screen, and its length.
pub fn line(screen: &Screen, dock: &Dock) -> (f32, f32) {
    if dock.edge.upright() { (screen.top, screen.height) } else { (screen.left, screen.width) }
}

/// The middle of the edge.
pub fn middle() -> f32 {
    win::screen().map_or(0., |s| {
        let (start, length) = line(&s, &dock());
        start + length / 2.
    })
}

/// Where the pointer is along the edge.
pub fn pointer() -> f32 {
    let upright = dock().edge.upright();
    win::screen().zip(win::cursor()).map_or(0., |(s, at)| if upright { at.1 as f32 } else { at.0 as f32 } / s.scale)
}

/// A piece of the dock from `start` on, `long` along the edge. `away` moves it off the screen: 0 stands, 1 is out of sight.
pub fn piece(screen: &Screen, dock: &Dock, start: f32, long: f32, away: f32) -> Bounds<Pixels> {
    let m = dock.measures();
    let off = m.margin - away * (m.thick + 2. * m.margin);
    let at = line(screen, dock).0 + start;
    match dock.edge {
        Edge::Bottom => bounds(at, screen.top + screen.height - m.thick - off, long, m.thick),
        Edge::Top => bounds(at, screen.top + off, long, m.thick),
        Edge::Left => bounds(screen.left + off, at, m.thick, long),
        Edge::Right => bounds(screen.left + screen.width - m.thick - off, at, m.thick, long),
    }
}

/// What the pointer has to touch for the dock at `home` to stay, or to come back when it is `away`: then the last row of the screen only.
pub fn reach(screen: &Screen, dock: &Dock, home: Edges, away: bool) -> Edges {
    const ROW: i32 = 3;
    let all = device(bounds(screen.left, screen.top, screen.width, screen.height), screen.scale);
    let mut r = home;
    match dock.edge {
        Edge::Bottom => (r[1], r[3]) = (if away { all[3] - ROW } else { r[1] }, all[3]),
        Edge::Top => (r[1], r[3]) = (all[1], if away { all[1] + ROW } else { r[3] }),
        Edge::Left => (r[0], r[2]) = (all[0], if away { all[0] + ROW } else { r[2] }),
        Edge::Right => (r[0], r[2]) = (if away { all[2] - ROW } else { r[0] }, all[2]),
    }
    r
}

/// What the dock leaves of the screen, for what opens beside it.
pub fn free(screen: &Screen, dock: &Dock) -> Bounds<Pixels> {
    let room = dock.room();
    let (mut left, mut top, mut right, mut bottom) = (screen.left + ASIDE, screen.top + ASIDE, screen.left + screen.width - ASIDE, screen.top + screen.height - ASIDE);
    match dock.edge {
        Edge::Bottom => bottom = screen.top + screen.height - room,
        Edge::Top => top = screen.top + room,
        Edge::Left => left = screen.left + room,
        Edge::Right => right = screen.left + screen.width - room,
    }
    bounds(left, top, right - left, bottom - top)
}

/// Something `width` by `height` that stands on the dock, centred on `along` as far as the screen allows, and no larger than what is free.
pub fn beside(screen: &Screen, dock: &Dock, along: f32, width: f32, height: f32) -> Bounds<Pixels> {
    let f = free(screen, dock);
    let (left, top, right, bottom) = (f32::from(f.left()), f32::from(f.top()), f32::from(f.right()), f32::from(f.bottom()));
    let (width, height) = (width.min(right - left), height.min(bottom - top));
    let across = (along - width / 2.).clamp(left, right - width);
    let down = (along - height / 2.).clamp(top, bottom - height);
    match dock.edge {
        Edge::Bottom => bounds(across, bottom - height, width, height),
        Edge::Top => bounds(across, top, width, height),
        Edge::Left => bounds(left, down, width, height),
        Edge::Right => bounds(right - width, down, width, height),
    }
}

/// What is left of `area` for the windows of the primary monitor, all in device pixels. A dock that hides takes nothing.
pub fn cut(whole: Edges, area: Edges, scale: f32) -> Edges {
    let dock = dock();
    let mut a = area;
    if let Some(band) = band(&dock, scale) {
        match dock.edge {
            Edge::Bottom => a[3] = a[3].min(whole[3] - band),
            Edge::Top => a[1] = a[1].max(whole[1] + band),
            Edge::Left => a[0] = a[0].max(whole[0] + band),
            Edge::Right => a[2] = a[2].min(whole[2] - band),
        }
    }
    a
}

fn band(dock: &Dock, scale: f32) -> Option<i32> {
    (dock.show() != Show::Hide).then(|| (dock.band() * scale) as i32)
}

/// What Windows keeps free of maximised windows: only a dock that never leaves asks for it.
pub fn kept(dock: &Dock, scale: f32) -> (Option<i32>, rf_win::dock::layout::DockEdge) {
    use rf_win::dock::layout::DockEdge;
    let edge = if dock.edge == Edge::Right { DockEdge::Right } else { DockEdge::Bottom };
    (band(dock, scale).filter(|_| dock.show() == Show::Always), edge)
}

/// A piece that touches the edge has no corners to round.
pub fn flush(dock: &Dock) -> bool {
    dock.form == Form::Bar
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Screen = Screen { left: 100., top: 50., width: 1920., height: 1080., scale: 1. };
    const EDGES: [Edge; 4] = [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right];

    #[test]
    fn a_piece_stands_on_the_screen_and_leaves_it_whole() {
        let all = device(bounds(SCREEN.left, SCREEN.top, SCREEN.width, SCREEN.height), 1.);
        for edge in EDGES {
            for form in [Form::Float, Form::Bar] {
                let dock = Dock { edge, form, ..Dock::default() };
                let b = |away| device(piece(&SCREEN, &dock, 200., 300., away), 1.);
                let here = b(0.);
                assert!(here[0] >= all[0] && here[1] >= all[1] && here[2] <= all[2] && here[3] <= all[3], "{edge:?}: {here:?}");
                let gone = b(1.);
                assert!(gone[0] >= all[2] || gone[1] >= all[3] || gone[2] <= all[0] || gone[3] <= all[1], "{edge:?}: {gone:?}");
                let strip = reach(&SCREEN, &dock, here, true);
                assert_eq!((strip[2] - strip[0]).min(strip[3] - strip[1]), 3, "{edge:?}: {strip:?}");
                let whole = reach(&SCREEN, &dock, here, false);
                assert!(whole[0] <= here[0] && whole[1] <= here[1] && whole[2] >= here[2] && whole[3] >= here[3], "{edge:?}: {whole:?}");
            }
        }
    }

    #[test]
    fn what_opens_never_lies_over_the_dock_nor_leaves_the_screen() {
        for edge in EDGES {
            let dock = Dock { edge, ..Dock::default() };
            let home = device(piece(&SCREEN, &dock, 0., line(&SCREEN, &dock).1, 0.), 1.);
            for along in [0., 700., 5000.] {
                for (w, h) in [(300., 200.), (5000., 5000.)] {
                    let b = device(beside(&SCREEN, &dock, along, w, h), 1.);
                    assert!(b[0] >= 100 && b[1] >= 50 && b[2] <= 2020 && b[3] <= 1130, "{edge:?}: {b:?}");
                    assert!(b[0] >= home[2] || b[1] >= home[3] || b[2] <= home[0] || b[3] <= home[1], "{edge:?}: {b:?} over {home:?}");
                }
            }
        }
    }

    #[test]
    fn only_a_dock_that_stays_keeps_its_place_free() {
        let kept = |edge, show| kept(&Dock { edge, show, ..Dock::default() }, 1.5).0;
        assert_eq!((kept(Edge::Bottom, Show::Dodge), kept(Edge::Bottom, Show::Hide)), (None, None));
        assert_eq!(kept(Edge::Right, Show::Always), Some(111));
        // Windows' own taskbar stands in the way of the other two, so the dock steps aside there.
        assert_eq!((kept(Edge::Top, Show::Always), kept(Edge::Left, Show::Always)), (None, None));
    }
}
