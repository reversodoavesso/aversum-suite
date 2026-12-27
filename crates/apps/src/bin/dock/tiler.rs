//! Tiles the open windows, when the user asks for it. Off, it only listens for its own shortcut.
//!
//! Everything runs on one thread with a message loop: the shortcuts and Windows' notice that a drag ended arrive
//! there, and a program that answers slowly never holds up the dock.

use crate::{snapper::Snapper, win::frames};
use apps::tiling::{RATIO, Rect, Side, dwindle, neighbour, reconcile};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::mpsc,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
            VK_DOWN, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_UP,
        },
        WindowsAndMessaging::{
            EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, GWL_EXSTYLE, GWL_STYLE, GetMessageW,
            GetWindowLongPtrW, GetWindowPlacement, IsIconic, IsWindow, IsZoomed, MSG,
            MONITORINFOF_PRIMARY, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
            SWP_NOZORDER, SetWindowPlacement, SetWindowPos, ShowWindow, WINDOWPLACEMENT, WINEVENT_OUTOFCONTEXT,
            WINEVENT_SKIPOWNPROCESS, WM_APP, WM_HOTKEY, WM_TIMER, WPF_ASYNCWINDOWPLACEMENT, WS_EX_TOPMOST, WS_THICKFRAME,
        },
    },
};

const LAYOUT: u32 = WM_APP + 1;
const MODE: u32 = WM_APP + 2;
const END: u32 = WM_APP + 3;
const DRAG: u32 = WM_APP + 4;
const SNAP: u32 = WM_APP + 5;
const STEP: u32 = WM_APP + 6;
const GAP: u32 = WM_APP + 7;

const TOGGLE: i32 = 1;
/// Shortcuts that exist only while tiling is on. All with Ctrl+Alt.
const KEYS: [(i32, bool, u16); 11] = [
    (10, false, VK_LEFT.0),
    (11, false, VK_RIGHT.0),
    (12, false, VK_UP.0),
    (13, false, VK_DOWN.0),
    (20, true, VK_LEFT.0),
    (21, true, VK_RIGHT.0),
    (22, true, VK_UP.0),
    (23, true, VK_DOWN.0),
    (30, false, b'F' as u16),
    (31, false, VK_PRIOR.0),
    (32, false, VK_NEXT.0),
];

/// What the thread tells the dock.
pub enum News {
    /// The user's shortcut turned tiling on or off.
    Tiling(bool),
    /// The window being dragged would go here, or nowhere special.
    Zone(Option<(isize, Rect)>),
}

/// Dropping it puts every window back where it was and ends the thread.
pub struct Tiler {
    thread: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Tiler {
    pub fn start(on: bool, snap: bool, gap: i32, say: impl Fn(News) + Send + 'static) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let join = std::thread::Builder::new().name("tiler".into()).spawn(move || run(on, snap, gap, say, tx)).ok()?;
        Some(Self { thread: rx.recv().ok()?, join: Some(join) })
    }

    fn post(&self, message: u32, value: usize) {
        // SAFETY: posting to a thread that has ended fails and does nothing.
        unsafe {
            let _ = PostThreadMessageW(self.thread, message, WPARAM(value), LPARAM(0));
        }
    }

    /// Windows opened, closed or changed state.
    pub fn refresh(&self) {
        self.post(LAYOUT, 0);
    }

    pub fn set(&self, on: bool) {
        self.post(MODE, usize::from(on));
    }

    pub fn set_snap(&self, on: bool) {
        self.post(SNAP, usize::from(on));
    }

    pub fn set_gap(&self, gap: i32) {
        self.post(GAP, gap.max(0) as usize);
    }

    /// Win and an arrow: to a side of the screen, or to the place of the next tile.
    pub fn step(&self, side: Side) {
        self.post(STEP, side as usize);
    }
}

impl Drop for Tiler {
    fn drop(&mut self) {
        self.post(END, 0);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

struct State {
    on: bool,
    gap: i32,
    ratio: f32,
    dragging: bool,
    /// Windows of each monitor in tiling order.
    order: HashMap<isize, Vec<isize>>,
    tiles: HashMap<isize, Vec<Rect>>,
    /// How each window was before it was first tiled.
    before: HashMap<isize, WINDOWPLACEMENT>,
    floating: HashSet<isize>,
    /// Windows that refuse to move, such as those of a program run as administrator.
    stuck: HashSet<isize>,
}

thread_local! {
    static THREAD: RefCell<u32> = const { RefCell::new(0) };
}

unsafe extern "system" fn moved(_: HWINEVENTHOOK, event: u32, h: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == 0 {
        let start = usize::from(event == EVENT_SYSTEM_MOVESIZESTART);
        THREAD.with_borrow(|t| unsafe {
            let _ = PostThreadMessageW(*t, DRAG, WPARAM(start), LPARAM(h.0 as isize));
        });
    }
}

pub fn handle(w: isize) -> HWND {
    HWND(w as _)
}

fn keys(on: bool) {
    for (id, shift, key) in KEYS {
        // SAFETY: a shortcut that is taken by another program fails here and stays theirs.
        unsafe {
            if on {
                let mut with = MOD_CONTROL | MOD_ALT;
                if shift {
                    with |= MOD_SHIFT;
                }
                if RegisterHotKey(None, id, with, u32::from(key)).is_err() {
                    eprintln!("tiling shortcut {id} is taken");
                }
            } else {
                let _ = UnregisterHotKey(None, id);
            }
        }
    }
}

fn run(on: bool, snap: bool, gap: i32, say: impl Fn(News), ready: mpsc::Sender<u32>) {
    let mut s = State {
        on: false, gap, ratio: RATIO, dragging: false, order: HashMap::new(), tiles: HashMap::new(),
        before: HashMap::new(), floating: HashSet::new(), stuck: HashSet::new(),
    };
    let mut snapper = Snapper::default();
    // SAFETY: the hook and the shortcuts belong to this thread and are taken back before it ends.
    unsafe {
        let mut msg = MSG::default();
        // The queue must exist before anyone posts to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let thread = GetCurrentThreadId();
        THREAD.set(thread);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, None, Some(moved), 0, 0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        let toggle: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let _ = RegisterHotKey(None, TOGGLE, toggle, u32::from(b'T'));
        let _ = ready.send(thread);
        s.set(on);
        snapper.set(snap && !on, gap);
        let (mut snap, mut gap) = (snap, gap);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            match msg.message {
                LAYOUT => s.layout(),
                MODE => {
                    s.set(msg.wParam.0 != 0);
                    snapper.set(snap && !s.on, gap);
                }
                SNAP => {
                    snap = msg.wParam.0 != 0;
                    snapper.set(snap && !s.on, gap);
                }
                GAP => {
                    gap = msg.wParam.0 as i32;
                    snapper.set(snap && !s.on, gap);
                    if s.gap != gap {
                        s.gap = gap;
                        s.layout();
                    }
                }
                STEP if s.on => s.key(20 + msg.wParam.0 as i32),
                STEP => snapper.step([Side::Left, Side::Right, Side::Up, Side::Down][msg.wParam.0 & 3]),
                WM_TIMER if snapper.is_on() => snapper.tick(&say),
                DRAG if s.on => s.drag(msg.wParam.0 != 0, msg.lParam.0),
                DRAG if msg.wParam.0 != 0 => snapper.grab(msg.lParam.0),
                DRAG => snapper.drop(&say),
                WM_HOTKEY if msg.wParam.0 as i32 == TOGGLE => {
                    s.set(!s.on);
                    snapper.set(snap && !s.on, gap);
                    say(News::Tiling(s.on));
                }
                WM_HOTKEY => s.key(msg.wParam.0 as i32),
                END => break,
                _ => {
                    windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
                }
            }
        }
        s.set(false);
        snapper.set(false, gap);
        let _ = UnregisterHotKey(None, TOGGLE);
        let _ = UnhookWinEvent(hook);
    }
}

/// Whether the user can change its size, and it does not float above others by choice.
pub fn resizable(w: isize) -> bool {
    // SAFETY: queries.
    unsafe {
        let style = GetWindowLongPtrW(handle(w), GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(handle(w), GWL_EXSTYLE) as u32;
        style & WS_THICKFRAME.0 != 0 && ex & WS_EX_TOPMOST.0 == 0
    }
}

pub fn placement(h: HWND) -> Option<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    // SAFETY: writes one WINDOWPLACEMENT.
    unsafe { GetWindowPlacement(h, &mut p) }.ok().map(|_| p)
}

fn monitor(h: HWND) -> Option<(isize, Rect)> {
    // SAFETY: writes one MONITORINFO.
    unsafe {
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = GetMonitorInfoW(HMONITOR(m.0), &mut info).as_bool().then_some(info.rcWork)?;
        // The dock stands at an edge of the primary monitor, and no tile goes under it.
        if info.dwFlags & MONITORINFOF_PRIMARY != 0 && let Some(screen) = crate::win::screen() {
            let all = info.rcMonitor;
            [r.left, r.top, r.right, r.bottom] = crate::edge::cut([all.left, all.top, all.right, all.bottom], [r.left, r.top, r.right, r.bottom], screen.scale);
        }
        Some((m.0 as isize, Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }))
    }
}

pub fn at(r: RECT, t: Rect) -> bool {
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    near(r.left, t.x) && near(r.top, t.y) && near(r.right, t.x + t.w) && near(r.bottom, t.y + t.h)
}

/// False when Windows refused.
pub fn put(w: isize, t: Rect) -> bool {
    let h = handle(w);
    let Some((seen, whole)) = frames(h) else { return true };
    if at(seen, t) {
        return true;
    }
    let (l, u) = (seen.left - whole.left, seen.top - whole.top);
    let (r, d) = (whole.right - seen.right, whole.bottom - seen.bottom);
    // SAFETY: plain window call. Asynchronous, so a program that hangs does not hang this thread.
    unsafe {
        SetWindowPos(h, None, t.x - l, t.y - u, t.w + l + r, t.h + u + d, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_ok()
    }
}

impl State {
    fn set(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        keys(on);
        if on {
            self.layout();
            return;
        }
        for (w, mut p) in self.before.drain() {
            // SAFETY: a window that is gone is skipped, and one the user minimised stays so.
            unsafe {
                if IsWindow(Some(handle(w))).as_bool() && !IsIconic(handle(w)).as_bool() {
                    p.flags |= WPF_ASYNCWINDOWPLACEMENT;
                    let _ = SetWindowPlacement(handle(w), &p);
                }
            }
        }
        self.order.clear();
        self.tiles.clear();
        self.floating.clear();
        self.stuck.clear();
    }

    /// The windows to tile now with their monitor, the front one first.
    fn windows(&mut self) -> Vec<(isize, isize, Rect)> {
        let own = std::process::id();
        let mut out = Vec::new();
        for task in rf_win::tasklist::tasks() {
            let (w, h) = (task.hwnd, handle(task.hwnd));
            if task.pid == own || task.minimized || self.floating.contains(&w) || self.stuck.contains(&w) {
                continue;
            }
            // SAFETY: queries, and a restore of a window seen for the first time.
            unsafe {
                if !resizable(w) {
                    continue;
                }
                let new = !self.before.contains_key(&w);
                if new && let Some(p) = placement(h) {
                    self.before.insert(w, p);
                }
                if IsZoomed(h).as_bool() {
                    if !new {
                        // Maximised while tiled: the user wants it over the others for now.
                        continue;
                    }
                    let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                }
                if let Some((m, area)) = monitor(h) {
                    out.push((w, m, area));
                }
            }
        }
        out
    }

    fn layout(&mut self) {
        if !self.on || self.dragging {
            return;
        }
        // SAFETY: a query.
        self.before.retain(|w, _| unsafe { IsWindow(Some(handle(*w))).as_bool() });
        let now = self.windows();
        let front = rf_win::window::foreground();
        self.tiles.clear();
        self.order.retain(|m, _| now.iter().any(|(_, n, _)| n == m));
        let mut areas: HashMap<isize, (Rect, Vec<isize>)> = HashMap::new();
        for (w, m, area) in now {
            areas.entry(m).or_insert((area, Vec::new())).1.push(w);
        }
        for (m, (area, list)) in areas {
            let order = self.order.entry(m).or_default();
            // A new window is the front one, so the active one is the next that is already placed.
            let active = if order.contains(&front) { Some(front) } else { list.iter().copied().find(|w| order.contains(w)) };
            reconcile(order, &list, active);
            let tiles = dwindle(area, order.len(), self.gap, self.ratio);
            for (w, t) in order.iter().zip(&tiles) {
                if !put(*w, *t) {
                    self.stuck.insert(*w);
                }
            }
            self.tiles.insert(m, tiles);
        }
    }

    fn find(&self, w: isize) -> Option<(isize, usize)> {
        self.order.iter().find_map(|(m, o)| Some((*m, o.iter().position(|x| *x == w)?)))
    }

    /// A tile dropped on another changes places with it. Dropped elsewhere it goes back.
    fn drag(&mut self, start: bool, w: isize) {
        self.dragging = start && self.on;
        if start || !self.on {
            return;
        }
        if let Some((m, i)) = self.find(w)
            && let (Some(at), Some(tiles)) = (crate::win::cursor(), self.tiles.get(&m))
            && let Some(j) = tiles.iter().position(|t| t.holds(at))
            && let Some(order) = self.order.get_mut(&m)
        {
            order.swap(i, j);
        }
        self.layout();
    }

    fn key(&mut self, id: i32) {
        let front = rf_win::window::foreground();
        match id {
            30 => {
                if !self.floating.remove(&front) && self.find(front).is_some() {
                    self.floating.insert(front);
                }
                return self.layout();
            }
            31 | 32 => {
                self.ratio = (self.ratio + if id == 31 { 0.05 } else { -0.05 }).clamp(0.2, 0.8);
                return self.layout();
            }
            _ => {}
        }
        let side = match id % 10 {
            0 => Side::Left,
            1 => Side::Right,
            2 => Side::Up,
            _ => Side::Down,
        };
        let Some((m, i)) = self.find(front) else { return };
        let Some(j) = self.tiles.get(&m).and_then(|t| neighbour(t, i, side)) else { return };
        if id >= 20 {
            if let Some(order) = self.order.get_mut(&m) {
                order.swap(i, j);
            }
            self.layout();
        } else if let Some(w) = self.order.get(&m).and_then(|o| o.get(j)) {
            rf_win::window::bring_to_front_quietly(*w);
        }
    }
}
