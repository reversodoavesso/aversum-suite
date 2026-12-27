//! Where windows go when they are tiled. Numbers only: `tiler` in the dock talks to Windows.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn centre(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    pub fn holds(self, (x, y): (i32, i32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn inset(self, by: i32) -> Self {
        Self { x: self.x + by, y: self.y + by, w: (self.w - 2 * by).max(1), h: (self.h - 2 * by).max(1) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

pub const RATIO: f32 = 0.5;

/// Each window halves what the ones before it left, across the longer side. `ratio` is the first window's share.
/// `gap` lies between windows and around them.
pub fn dwindle(area: Rect, count: usize, gap: i32, ratio: f32) -> Vec<Rect> {
    let mut out = Vec::with_capacity(count);
    // Half a gap on every side of every tile makes one whole gap between neighbours.
    let mut rest = area.inset(gap / 2);
    for i in 0..count {
        if i + 1 == count {
            out.push(rest);
            break;
        }
        let share = if i == 0 { ratio.clamp(0.2, 0.8) } else { 0.5 };
        let (tile, left) = if rest.w >= rest.h {
            let w = (rest.w as f32 * share) as i32;
            (Rect { w, ..rest }, Rect { x: rest.x + w, w: rest.w - w, ..rest })
        } else {
            let h = (rest.h as f32 * share) as i32;
            (Rect { h, ..rest }, Rect { y: rest.y + h, h: rest.h - h, ..rest })
        };
        out.push(tile);
        rest = left;
    }
    out.into_iter().map(|r| r.inset(gap / 2)).collect()
}

/// The nearest tile beyond that edge of `from`. One that faces it comes before one that is off to a side.
pub fn neighbour(tiles: &[Rect], from: usize, side: Side) -> Option<usize> {
    let own = *tiles.get(from)?;
    let faces = |a: i32, b: i32, c: i32, d: i32| a < c + d && c < a + b;
    tiles
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != from)
        .filter_map(|(i, t)| {
            let away = match side {
                Side::Left => own.x - (t.x + t.w),
                Side::Right => t.x - (own.x + own.w),
                Side::Up => own.y - (t.y + t.h),
                Side::Down => t.y - (own.y + own.h),
            };
            let ((x, y), (cx, cy)) = (own.centre(), t.centre());
            let (facing, across) = match side {
                Side::Left | Side::Right => (faces(own.y, own.h, t.y, t.h), cy - y),
                Side::Up | Side::Down => (faces(own.x, own.w, t.x, t.w), cx - x),
            };
            (away >= 0).then_some((!facing, away, across.abs(), i))
        })
        .min()
        .map(|(.., i)| i)
}

/// Keep the order of windows that are still here and add new ones after `active`, or at the end.
pub fn reconcile(order: &mut Vec<isize>, now: &[isize], active: Option<isize>) {
    order.retain(|w| now.contains(w));
    let mut at = active.and_then(|a| order.iter().position(|w| *w == a)).map_or(order.len(), |i| i + 1);
    for w in now {
        if !order.contains(w) {
            order.insert(at, *w);
            at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };

    #[test]
    fn one_window_fills_the_screen_but_for_the_gap() {
        assert_eq!(dwindle(SCREEN, 1, 10, RATIO), [Rect { x: 10, y: 10, w: 1900, h: 1060 }]);
        assert!(dwindle(SCREEN, 0, 10, RATIO).is_empty());
    }

    #[test]
    fn tiles_never_overlap_nor_leave_the_screen() {
        for area in [SCREEN, Rect { x: -1080, y: 200, w: 1080, h: 1920 }] {
            for n in 1..9 {
                let tiles = dwindle(area, n, 8, 0.6);
                assert_eq!(tiles.len(), n);
                for (i, a) in tiles.iter().enumerate() {
                    assert!(a.w > 0 && a.h > 0);
                    assert!(a.x >= area.x + 8 && a.y >= area.y + 8);
                    assert!(a.x + a.w <= area.x + area.w - 8 && a.y + a.h <= area.y + area.h - 8);
                    for b in &tiles[i + 1..] {
                        let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                        assert!(apart, "{a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn arrows_reach_the_tile_on_that_side() {
        // 0 fills the left half, 1 the top right, 2 and 3 share the bottom right.
        let t = dwindle(SCREEN, 4, 0, RATIO);
        assert_eq!(neighbour(&t, 1, Side::Left), Some(0));
        assert_eq!(neighbour(&t, 1, Side::Down), Some(2));
        assert_eq!(neighbour(&t, 2, Side::Right), Some(3));
        assert_eq!(neighbour(&t, 3, Side::Up), Some(1));
        assert_eq!(neighbour(&t, 0, Side::Left), None);
        assert_eq!(neighbour(&t, 0, Side::Up), None);
        // The same with room between the tiles.
        let t = dwindle(SCREEN, 4, 8, RATIO);
        assert_eq!(neighbour(&t, 3, Side::Left), Some(2));
        assert_eq!(neighbour(&t, 2, Side::Left), Some(0));
    }

    #[test]
    fn a_new_window_opens_beside_the_active_one() {
        let mut order = vec![1, 2, 3];
        reconcile(&mut order, &[3, 9, 1], Some(1));
        assert_eq!(order, [1, 9, 3]);
        reconcile(&mut order, &[1, 9, 3, 4], None);
        assert_eq!(order, [1, 9, 3, 4]);
    }
}
