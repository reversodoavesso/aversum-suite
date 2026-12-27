//! Which half or quarter of the screen a window goes to. Numbers only: `snapper` in the dock talks to Windows.

use crate::tiling::{Rect, Side};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Left,
    Right,
    Full,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// What Win and an arrow do to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    To(Zone),
    /// To this zone of the next screen on that side, or nowhere when there is none.
    Across(Side, Zone),
    /// Back to the size and place it had.
    Back,
    Minimise,
    Stay,
}

impl Zone {
    /// For a pointer at `at` on a screen. `reach` is how near the edge it has to be.
    pub fn at((x, y): (i32, i32), screen: Rect, reach: i32) -> Option<Self> {
        if !screen.holds((x, y)) {
            return None;
        }
        let (left, right) = (x < screen.x + reach, x >= screen.x + screen.w - reach);
        // A corner is easier to hit than its edge is thick.
        let corner = screen.h / 6;
        let (high, low) = (y < screen.y + corner, y >= screen.y + screen.h - corner);
        Some(match (left, right, high, low) {
            (true, _, true, _) => Self::TopLeft,
            (true, _, _, true) => Self::BottomLeft,
            (true, ..) => Self::Left,
            (_, true, true, _) => Self::TopRight,
            (_, true, _, true) => Self::BottomRight,
            (_, true, ..) => Self::Right,
            _ if y < screen.y + reach => Self::Full,
            _ => return None,
        })
    }

    /// Its place in a work area, with `gap` between windows and around them. The whole area has none: a maximised window touches the
    /// edges.
    pub fn place(self, area: Rect, gap: i32) -> Rect {
        if self == Self::Full {
            return area;
        }
        // Half a gap on every side of every window makes one whole gap between neighbours.
        let half = gap / 2;
        let inner = Rect { x: area.x + half, y: area.y + half, w: area.w - 2 * half, h: area.h - 2 * half };
        let (w, h) = (inner.w / 2, inner.h / 2);
        let left = matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft);
        let (top, bottom) = (matches!(self, Self::TopLeft | Self::TopRight), matches!(self, Self::BottomLeft | Self::BottomRight));
        let (x, w) = if left { (inner.x, w) } else { (inner.x + w, inner.w - w) };
        let (y, h) = if top { (inner.y, h) } else if bottom { (inner.y + h, inner.h - h) } else { (inner.y, inner.h) };
        Rect { x: x + half, y: y + half, w: (w - 2 * half).max(1), h: (h - 2 * half).max(1) }
    }

    /// Where an arrow takes a window that is in `now`, or free when that is none.
    pub fn step(now: Option<Self>, side: Side) -> Step {
        use Side::{Down, Left, Right, Up};
        use Step::{Across, Back, Minimise, Stay, To};
        match (now, side) {
            (None, Left) => To(Self::Left),
            (None, Right) => To(Self::Right),
            (None, Up) => To(Self::Full),
            (None, Down) => Minimise,
            (Some(Self::Full), Left) => To(Self::Left),
            (Some(Self::Full), Right) => To(Self::Right),
            (Some(Self::Full), Up) => Stay,
            (Some(Self::Full), Down) => Back,
            (Some(Self::Left), Left) => Across(Left, Self::Right),
            (Some(Self::Left), Right) | (Some(Self::Right), Left) => Back,
            (Some(Self::Right), Right) => Across(Right, Self::Left),
            (Some(Self::Left), Up) => To(Self::TopLeft),
            (Some(Self::Left), Down) => To(Self::BottomLeft),
            (Some(Self::Right), Up) => To(Self::TopRight),
            (Some(Self::Right), Down) => To(Self::BottomRight),
            (Some(Self::TopLeft), Left) => Across(Left, Self::TopRight),
            (Some(Self::TopLeft), Right) => To(Self::TopRight),
            (Some(Self::TopRight), Left) => To(Self::TopLeft),
            (Some(Self::TopRight), Right) => Across(Right, Self::TopLeft),
            (Some(Self::TopLeft | Self::TopRight), Up) => To(Self::Full),
            (Some(Self::TopLeft), Down) => To(Self::Left),
            (Some(Self::TopRight), Down) => To(Self::Right),
            (Some(Self::BottomLeft), Left) => Across(Left, Self::BottomRight),
            (Some(Self::BottomLeft), Right) => To(Self::BottomRight),
            (Some(Self::BottomRight), Left) => To(Self::BottomLeft),
            (Some(Self::BottomRight), Right) => Across(Right, Self::BottomLeft),
            (Some(Self::BottomLeft), Up) => To(Self::Left),
            (Some(Self::BottomRight), Up) => To(Self::Right),
            (Some(Self::BottomLeft | Self::BottomRight), Down) => Minimise,
        }
    }
}

/// Which screen lies next on that side: the nearest one whose centre is beyond the edge of `from`.
pub fn screen_beside(from: Rect, all: &[Rect], side: Side) -> Option<usize> {
    let beyond = |r: &Rect| {
        let (x, y) = r.centre();
        match side {
            Side::Left => from.x - x,
            Side::Right => x - (from.x + from.w),
            Side::Up => from.y - y,
            Side::Down => y - (from.y + from.h),
        }
    };
    all.iter().enumerate().filter(|(_, r)| beyond(r) > 0).min_by_key(|(_, r)| beyond(r)).map(|(i, _)| i)
}

/// Where a window of `size` goes when it is pulled out of the zone `from`: under the pointer, as far along its title as before.
pub fn pulled_out(from: Rect, size: (i32, i32), at: (i32, i32)) -> Rect {
    let along = (at.0 - from.x) as f32 / from.w.max(1) as f32;
    Rect { x: at.0 - (along.clamp(0., 1.) * size.0 as f32) as i32, y: from.y, w: size.0, h: size.1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { x: 100, y: 50, w: 1200, h: 600 };

    #[test]
    fn edges_halve_and_corners_quarter() {
        let at = |x, y| Zone::at((100 + x, 50 + y), SCREEN, 8);
        assert_eq!(at(0, 300), Some(Zone::Left));
        assert_eq!(at(1199, 300), Some(Zone::Right));
        assert_eq!(at(600, 0), Some(Zone::Full));
        assert_eq!(at(0, 20), Some(Zone::TopLeft));
        assert_eq!(at(1199, 590), Some(Zone::BottomRight));
        assert_eq!(at(600, 599), None);
        assert_eq!(at(600, 300), None);
        assert_eq!(at(-1, 300), None);
    }

    #[test]
    fn neighbours_keep_one_gap_and_the_edge_too() {
        let area = Rect { x: 0, y: 0, w: 1000, h: 700 };
        let (l, r) = (Zone::Left.place(area, 8), Zone::Right.place(area, 8));
        assert_eq!((l.x, l.y, r.x + r.w, l.y + l.h), (8, 8, 992, 692));
        assert_eq!(r.x - (l.x + l.w), 8);
        let (t, b) = (Zone::TopLeft.place(area, 8), Zone::BottomLeft.place(area, 8));
        assert_eq!((t.x, t.w, b.y - (t.y + t.h), b.y + b.h), (l.x, l.w, 8, 692));
        assert_eq!(Zone::Full.place(area, 8), area);
    }

    #[test]
    fn halves_cover_an_odd_width_without_gaps() {
        let area = Rect { x: 3, y: 0, w: 1001, h: 701 };
        let (l, r) = (Zone::Left.place(area, 0), Zone::Right.place(area, 0));
        assert_eq!((l.x, l.x + l.w, r.x + r.w), (3, r.x, 1004));
    }

    #[test]
    fn arrows_lead_there_and_back() {
        use Side::{Down, Left, Right, Up};
        assert_eq!(Zone::step(None, Left), Step::To(Zone::Left));
        assert_eq!(Zone::step(Some(Zone::Left), Up), Step::To(Zone::TopLeft));
        assert_eq!(Zone::step(Some(Zone::TopLeft), Down), Step::To(Zone::Left));
        assert_eq!(Zone::step(Some(Zone::Left), Right), Step::Back);
        assert_eq!(Zone::step(Some(Zone::Full), Down), Step::Back);
        assert_eq!(Zone::step(None, Down), Step::Minimise);
        assert_eq!(Zone::step(Some(Zone::Right), Right), Step::Across(Right, Zone::Left));
    }

    #[test]
    fn the_nearest_screen_on_that_side_is_next() {
        let at = |x| Rect { x, y: 0, w: 100, h: 100 };
        let all = [at(0), at(100), at(200)];
        assert_eq!(screen_beside(all[0], &all, Side::Right), Some(1));
        assert_eq!(screen_beside(all[2], &all, Side::Left), Some(1));
        assert_eq!(screen_beside(all[0], &all, Side::Left), None);
        assert_eq!(screen_beside(all[0], &all, Side::Down), None);
    }

    #[test]
    fn a_window_pulled_out_stays_under_the_pointer() {
        let from = Rect { x: 0, y: 10, w: 1000, h: 600 };
        let to = pulled_out(from, (400, 300), (750, 20));
        assert_eq!(to, Rect { x: 450, y: 10, w: 400, h: 300 });
        assert!(to.holds((750, 20)));
    }
}
