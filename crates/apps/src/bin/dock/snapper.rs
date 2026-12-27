//! Fits windows into halves and quarters of the screen: dropped at its edge, or moved with Win and the arrows. Runs on the tiler's
//! thread and rests while windows are tiled.

use crate::{
    tiler::{News, at, handle, placement, put, resizable},
    win::frames,
};
use apps::{
    snap::{Step, Zone, pulled_out, screen_beside},
    tiling::{Rect, Side},
};
use std::collections::HashMap;
use windows::Win32::{
    Foundation::RECT,
    UI::WindowsAndMessaging::{
        IsHungAppWindow, IsIconic, IsWindow, IsZoomed, KillTimer, SPI_SETDOCKMOVING, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetTimer, SetWindowPlacement, ShowWindow, ShowWindowAsync, SystemParametersInfoW, WINDOWPLACEMENT,
        WPF_ASYNCWINDOWPLACEMENT,
    },
};

/// How often a drag is looked at, in milliseconds.
const LOOK: u32 = 16;
/// A window that changes screen or comes back from full size takes its place in two steps. After this long it is put right.
const SETTLE: u32 = 120;
/// How near the edge the pointer has to come, in logical pixels.
const REACH: f32 = 8.;

/// A window that is in a zone.
struct Placed {
    zone: Zone,
    rect: Rect,
    before: WINDOWPLACEMENT,
}

struct Drag {
    window: isize,
    from: RECT,
    before: WINDOWPLACEMENT,
    moved: bool,
    /// Taken while it filled the screen: Windows gives it its size back first.
    full: bool,
    /// The size it got back when it was pulled out of its zone.
    pulled: Option<(i32, i32)>,
    over: Option<(Zone, Screen)>,
}

#[derive(Clone, Copy, PartialEq)]
struct Screen {
    whole: Rect,
    /// Without the dock's place.
    area: Rect,
    scale: f32,
}

#[derive(Default)]
pub struct Snapper {
    on: bool,
    gap: i32,
    placed: HashMap<isize, Placed>,
    drag: Option<Drag>,
    settling: Option<isize>,
    timer: usize,
}

fn rect(r: rf_win::dock::Rect) -> Rect {
    Rect { x: r.left, y: r.top, w: r.width(), h: r.height() }
}

fn screens() -> Vec<Screen> {

    rf_win::dock::winmove::screens()
        .into_iter()
        .map(|s| {
            let (whole, mut area) = (rect(s.rect), rect(s.work));
            let (x, y) = whole.centre();
            let scale = rf_win::window::scale_at_screen(x, y);
            if s.primary {
                let [l, t, r, b] = crate::edge::cut([s.rect.left, s.rect.top, s.rect.right, s.rect.bottom], [s.work.left, s.work.top, s.work.right, s.work.bottom], scale);
                area = Rect { x: l, y: t, w: r - l, h: b - t };
            }
            Screen { whole, area, scale }
        })
        .collect()
}

fn size(r: &RECT) -> (i32, i32) {
    (r.right - r.left, r.bottom - r.top)
}

fn as_rect(r: &RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}

/// Windows' own snapping at the edges, which would answer the same drag. Only for this session: what the user chose in Windows stays written.
fn dock_moving(on: bool) {
    // SAFETY: this setting takes its value in the place of the pointer.
    unsafe {
        if let Err(e) = SystemParametersInfoW(SPI_SETDOCKMOVING, 0, Some(usize::from(on) as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) {
            eprintln!("Windows kept its own snapping: {e}");
        }
    }
}

/// What the user chose in Windows.
fn chosen_in_windows() -> bool {
    windows_registry::CURRENT_USER.open(r"Control Panel\Desktop").and_then(|k| k.get_string("DockMoving")).map_or(true, |v| v != "0")
}

fn put_back(w: isize, before: &WINDOWPLACEMENT, show: i32) {
    let mut p = *before;
    p.flags |= WPF_ASYNCWINDOWPLACEMENT;
    p.showCmd = show as u32;
    // SAFETY: a window that is gone only makes this fail.
    unsafe {
        let _ = SetWindowPlacement(handle(w), &p);
    }
}

impl Snapper {
    pub fn set(&mut self, on: bool, gap: i32) {
        self.gap = gap;
        if on == self.on {
            return;
        }
        self.on = on;
        if on {
            if !crate::apart() {
                dock_moving(false);
            }
        } else {
            if !crate::apart() && chosen_in_windows() {
                dock_moving(true);
            }
            self.placed.clear();
            self.drag = None;
            self.rest();
        }
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    fn wait(&mut self, ms: u32) {
        self.rest();
        // SAFETY: a timer of this thread, answered in its message loop.
        self.timer = unsafe { SetTimer(None, 0, ms, None) };
    }

    fn rest(&mut self) {
        if self.timer != 0 {
            // SAFETY: as above.
            unsafe {
                let _ = KillTimer(None, self.timer);
            }
            self.timer = 0;
        }
    }

    /// The zone a window is in. One the user moved or resized since is free again.
    fn zone_of(&mut self, w: isize) -> Option<Zone> {
        // SAFETY: a query.
        if unsafe { IsZoomed(handle(w)) }.as_bool() {
            return Some(Zone::Full);
        }
        let placed = self.placed.get(&w)?;
        if placed.zone != Zone::Full && frames(handle(w)).is_some_and(|(seen, _)| at(seen, placed.rect)) {
            return Some(placed.zone);
        }
        self.placed.remove(&w);
        None
    }

    fn snap(&mut self, w: isize, zone: Zone, screen: Screen, before: WINDOWPLACEMENT) {
        let h = handle(w);
        // SAFETY: plain window calls. A program that does not answer is left alone, because the restore waits for it.
        unsafe {
            if IsHungAppWindow(h).as_bool() {
                return;
            }
            if IsZoomed(h).as_bool() {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        let area = zone.place(screen.area, self.gap);
        if zone == Zone::Full {
            // It fills the screen it is on, so it goes to the right one first.
            if !frames(h).is_some_and(|(seen, _)| screen.whole.holds(as_rect(&seen).centre())) {
                put(w, Zone::Left.place(screen.area, self.gap));
            }
            // SAFETY: as above.
            unsafe {
                let _ = ShowWindowAsync(h, SW_MAXIMIZE);
            }
        } else {
            put(w, area);
            self.settling = Some(w);
            self.wait(SETTLE);
        }
        self.placed.insert(w, Placed { zone, rect: area, before });
    }

    fn settle(&mut self) {
        self.rest();
        let Some(w) = self.settling.take() else { return };
        let Some(p) = self.placed.get_mut(&w) else { return };
        put(w, p.rect);
        // Some programs do not become as small as they are asked. Where they stopped counts as their place.
        if let Some((seen, _)) = frames(handle(w)) {
            let seen = as_rect(&seen);
            if (seen.x - p.rect.x).abs() <= 2 && (seen.y - p.rect.y).abs() <= 2 {
                p.rect = seen;
            }
        }
    }

    /// Win and an arrow, for the window in front.
    pub fn step(&mut self, side: Side) {
        let w = rf_win::window::foreground();
        if !self.on || self.drag.is_some() || !resizable(w) || !rf_win::tasklist::tasks().iter().any(|t| t.hwnd == w) {
            return;
        }
        self.settle();
        let now = self.zone_of(w);
        let Some(current) = placement(handle(w)) else { return };
        let before = self.placed.get(&w).map_or(current, |p| p.before);
        let all = screens();
        let Some((seen, _)) = frames(handle(w)) else { return };
        let centre = as_rect(&seen).centre();
        let Some(here) = all.iter().find(|s| s.whole.holds(centre)).or(all.first()).copied() else { return };
        match Zone::step(now, side) {
            Step::To(zone) => self.snap(w, zone, here, before),
            Step::Across(to, zone) => {
                let whole: Vec<_> = all.iter().map(|s| s.whole).collect();
                if let Some(i) = screen_beside(here.whole, &whole, to) {
                    self.snap(w, zone, all[i], before);
                }
            }
            Step::Back => match self.placed.remove(&w) {
                Some(p) => put_back(w, &p.before, SW_SHOWNOACTIVATE.0),
                // SAFETY: plain window call.
                None => unsafe {
                    let _ = ShowWindowAsync(handle(w), SW_RESTORE);
                },
            },
            // SAFETY: plain window call.
            Step::Minimise => unsafe {
                let _ = ShowWindowAsync(handle(w), SW_MINIMIZE);
            },
            Step::Stay => {}
        }
    }

    /// The user took a window by its title or its edge.
    pub fn grab(&mut self, w: isize) {
        self.drag = None;
        // SAFETY: a query.
        self.placed.retain(|w, _| unsafe { IsWindow(Some(handle(*w))).as_bool() });
        if !self.on || !resizable(w) {
            return;
        }
        self.settle();
        let full = self.zone_of(w) == Some(Zone::Full);
        if let (Some((_, from)), Some(before)) = (frames(handle(w)), placement(handle(w))) {
            self.drag = Some(Drag { window: w, from, before, moved: false, full, pulled: None, over: None });
            self.wait(LOOK);
        }
    }

    pub fn tick(&mut self, say: &dyn Fn(News)) {
        if self.drag.is_none() {
            return self.settle();
        }
        let gap = self.gap;
        let Some(drag) = &mut self.drag else { return };
        let w = drag.window;
        let (Some((seen, now)), Some(pointer)) = (frames(handle(w)), crate::win::cursor()) else { return };
        if drag.full && size(&now) != size(&drag.from) {
            (drag.full, drag.moved) = (false, true);
            self.placed.remove(&w);
        }
        if !drag.moved && size(&now) != size(&drag.from) {
            // By an edge: this only changes its size.
            self.drag = None;
            return self.rest();
        }
        if !drag.moved {
            if (now.left, now.top) == (drag.from.left, drag.from.top) {
                return;
            }
            drag.moved = true;
            if let Some(p) = self.placed.remove(&w).filter(|p| p.zone != Zone::Full) {
                let normal = p.before.rcNormalPosition;
                drag.before = p.before;
                drag.pulled = Some(size(&normal));
                let to = pulled_out(as_rect(&seen), size(&normal), pointer);
                rf_win::window::place_quietly(w, [to.x, to.y, to.x + to.w, to.y + to.h]);
            }
        }
        let over = screens().into_iter().find_map(|s| Some((Zone::at(pointer, s.whole, (REACH * s.scale) as i32)?, s)));
        if over != drag.over {
            drag.over = over;
            say(News::Zone(over.map(|(zone, s)| {
                let mut r = zone.place(s.area, gap);
                if zone == Zone::Full {
                    r = Rect { x: r.x + gap, y: r.y + gap, w: r.w - 2 * gap, h: r.h - 2 * gap };
                }
                (w, r)
            })));
        }
    }

    pub fn drop(&mut self, say: &dyn Fn(News)) {
        let Some(drag) = self.drag.take() else { return };
        self.rest();
        if drag.over.is_some() {
            say(News::Zone(None));
        }
        let w = drag.window;
        // SAFETY: a query.
        if !drag.moved || unsafe { IsIconic(handle(w)) }.as_bool() {
            return;
        }
        if let Some((zone, screen)) = drag.over {
            return self.snap(w, zone, screen, drag.before);
        }
        // Some programs hold on to the size they had when the drag began.
        if let (Some(size_before), Some((_, now))) = (drag.pulled, frames(handle(w)))
            && size(&now) != size_before
        {
            rf_win::window::place_quietly(w, [now.left, now.top, now.left + size_before.0, now.top + size_before.1]);
        }
    }
}
