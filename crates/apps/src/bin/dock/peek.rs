//! The windows of an app, live, above its place in the dock while the pointer rests there.

use crate::{bar::Bar, edge, hint, panel_open, switcher, win};
use gpui::{App, AppContext, Bounds, Context, Entity, Global, IntoElement, InteractiveElement, ParentElement, Render, SharedString, Styled, Window, div, point, px, size};
use kit::{Palette, WindowCard};
use rf_win::{
    dock::{
        Rect,
        model::{ClickAction, DockApp},
        panel,
        preview::{Input, Machine, Output},
        winops,
    },
    switcher::{
        layout::{Layout, plan_padded},
        thumbs::{Dwm, Picture, ThumbSet},
    },
};
use apps::dock::Edge;
use std::{rc::Rc, time::{Duration, Instant}};

/// Around the cards.
const PAD: f32 = 10.;

const LOOK: Duration = Duration::from_millis(40);
/// One frame, so that the window comes back with its new cards.
const DRAWN: Duration = Duration::from_millis(30);
/// Closing takes a program a moment, and it may ask first.
const CLOSING: Duration = Duration::from_millis(400);

pub type Drawn = Rc<dyn Fn(f32) -> gpui::AnyElement>;

/// An app and where it stands on the bar.
#[derive(Clone)]
struct Asked {
    app: DockApp,
    x: f32,
    icon: Drawn,
}

struct Peek {
    machine: Machine<String>,
    began: Instant,
    /// The app under the pointer last. The machine only knows its name.
    asked: Option<Asked>,
    /// One window, kept and hidden between two looks.
    made: Option<(isize, Entity<Cards>)>,
    /// Where it is while it shows.
    place: Option<win::Edges>,
    /// Someone watches the pointer.
    watched: bool,
    /// Counts what was shown, so that late news of an older look do nothing.
    turn: u64,
}

impl Global for Peek {}

impl Default for Peek {
    fn default() -> Self {
        Self { machine: Machine::new(), began: Instant::now(), asked: None, made: None, place: None, watched: false, turn: 0 }
    }
}

impl Peek {
    fn now(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }
}

struct Card {
    window: winops::WinRef,
    title: SharedString,
    live: bool,
}

struct Cards {
    hwnd: isize,
    list: Vec<Card>,
    layout: Option<Layout>,
    icon: Option<Drawn>,
    /// Windows draws them over ours until this goes.
    pictures: Option<ThumbSet<Dwm>>,
}

/// The pointer is over an app with windows, or over something else.
pub fn over(app: Option<(DockApp, f32, Drawn)>, cx: &mut App) {
    let peek = cx.default_global::<Peek>();
    let now = peek.now();
    let key = app.as_ref().map(|(a, ..)| a.key.clone());
    if let Some((app, x, icon)) = app {
        peek.asked = Some(Asked { app, x, icon });
    }
    let _ = peek.machine.input(now, Input::Icon(key));
    if peek.watched || peek.machine.deadline().is_none() {
        return;
    }
    peek.watched = true;
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOK).await;
            let on = cx.update(|cx| {
                look(cx);
                let peek = cx.global_mut::<Peek>();
                peek.watched = peek.machine.shown().is_some() || peek.machine.deadline().is_some();
                peek.watched
            });
            if !on {
                return;
            }
        }
    })
    .detach();
}

/// The app was pressed, which is an answer: nothing shows until the pointer comes back.
pub fn pressed(cx: &mut App) {
    let peek = cx.default_global::<Peek>();
    let now = peek.now();
    let out = peek.machine.input(now, Input::Click);
    follow(out, cx);
}

fn look(cx: &mut App) {
    let blocked = panel_open(cx) || switcher::is_open(cx);
    let inside = cx.global::<Peek>().place.zip(win::cursor()).is_some_and(|(at, cursor)| win::holds(at, cursor));
    let peek = cx.global_mut::<Peek>();
    let now = peek.now();
    if blocked != peek.machine.is_blocked() {
        let out = peek.machine.input(now, Input::Block(blocked));
        follow(out, cx);
    }
    let peek = cx.global_mut::<Peek>();
    let _ = peek.machine.input(now, Input::Preview(inside));
    let out = peek.machine.tick(now);
    follow(out, cx);
}

fn follow(out: Output<String>, cx: &mut App) {
    match out {
        Output::Nothing => {}
        Output::Close => hide(cx),
        Output::Open(key) | Output::Swap(key) => match cx.global::<Peek>().asked.clone().filter(|a| a.app.key == key) {
            Some(asked) => show(asked, cx),
            None => hide(cx),
        },
    }
}

fn hide(cx: &mut App) {
    let peek = cx.global_mut::<Peek>();
    peek.turn += 1;
    peek.place = None;
    if let Some((hwnd, cards)) = peek.made.clone() {
        rf_win::window::set_cloaked(hwnd, true);
        cards.update(cx, |c, cx| {
            c.pictures = None;
            c.list.clear();
            cx.notify();
        });
    }
}

fn dismiss(cx: &mut App) {
    let out = cx.global_mut::<Peek>().machine.dismiss();
    follow(out, cx);
}

/// The window with the cards stands on the dock, in what is `free` there, centred on the app at `along`.
fn stand(layout: &mut Layout, along: i32, free: Rect, on: Edge) {
    let (w, h) = (layout.window.width(), layout.window.height());
    let across = (along - w / 2).clamp(free.left, (free.right - w).max(free.left));
    let down = (along - h / 2).clamp(free.top, (free.bottom - h).max(free.top));
    let (x, y) = match on {
        Edge::Bottom => (across, free.bottom - h),
        Edge::Top => (across, free.top),
        Edge::Left => (free.left, down),
        Edge::Right => (free.right - w, down),
    };
    layout.window = Rect::from_xywh(x, y, w, h);
}

/// Whether windows show above an app now.
pub fn is_open(cx: &App) -> bool {
    cx.try_global::<Peek>().is_some_and(|p| p.place.is_some())
}

fn show(asked: Asked, cx: &mut App) {
    hint::hide(cx);
    let peek = cx.global_mut::<Peek>();
    peek.turn += 1;
    let turn = peek.turn;
    let windows = asked.app.windows.clone();
    cx.spawn(async move |cx| {
        // A window can take its time to tell its name.
        let list = cx.background_spawn(async move {
            winops::refs(&windows).into_iter().map(|w| (w, winops::window_title(w.hwnd), rf_win::window::is_minimized(w.hwnd))).collect::<Vec<_>>()
        });
        let list = list.await;
        let hwnd = cx.update(|cx| {
            if cx.global::<Peek>().turn != turn {
                return None;
            }
            if list.is_empty() {
                dismiss(cx);
                return None;
            }
            let (hwnd, cards) = made(cx)?;
            let screen = win::screen()?;
            let dock = edge::dock();
            let [left, top, right, bottom] = edge::device(edge::free(&screen, &dock), screen.scale);
            let free = Rect::new(left, top, right, bottom);
            let mut layout = plan_padded(list.len(), free, screen.scale, PAD);
            stand(&mut layout, (asked.x * screen.scale).round() as i32, free, dock.edge);
            panel::show_at(hwnd, layout.window);
            rf_win::window::look_active(hwnd);
            let r = layout.window;
            cx.global_mut::<Peek>().place = Some([r.left, r.top, r.right, r.bottom]);
            cards.update(cx, |c, cx| c.set(list, layout, asked.icon, cx));
            Some(hwnd)
        });
        let Some(hwnd) = hwnd else { return };
        cx.background_executor().timer(DRAWN).await;
        cx.update(|cx| {
            if cx.global::<Peek>().turn == turn {
                rf_win::window::set_cloaked(hwnd, false);
            }
        });
    })
    .detach();
}

fn made(cx: &mut App) -> Option<(isize, Entity<Cards>)> {
    if let Some(made) = cx.global::<Peek>().made.clone() {
        return Some(made);
    }
    let first = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(200.)));
    let (_, cards) = kit::popup(first, false, cx, |window, cx| {
        let hwnd = kit::hwnd(window);
        rf_win::window::set_cloaked(hwnd, true);
        win::never_activate(hwnd);
        rf_win::window::answer_no_activate(hwnd);
        cx.new(|_| Cards { hwnd, list: Vec::new(), layout: None, icon: None, pictures: None })
    })
    .map_err(|e| eprintln!("no window for the previews: {e:#}"))
    .ok()?;
    let made = (cards.read(cx).hwnd, cards);
    cx.global_mut::<Peek>().made = Some(made.clone());
    Some(made)
}

impl Cards {
    fn set(&mut self, list: Vec<(winops::WinRef, String, bool)>, layout: Layout, icon: Drawn, cx: &mut Context<Self>) {
        self.pictures = None;
        let boxes: Vec<_> = list.iter().take(layout.visible).enumerate().map(|(i, (w, _, small))| (w.hwnd, *small, layout.picture(i))).collect();
        let mut set = ThumbSet::new(Dwm, self.hwnd);
        let live = set.show(&boxes);
        self.list = list.into_iter().zip(live).map(|((window, title, _), picture)| Card {
            window, live: matches!(picture, Picture::Live(_)), title: if title.trim().is_empty() { t!("Sem título").into() } else { title.into() },
        }).collect();
        (self.pictures, self.layout, self.icon) = (Some(set), Some(layout), Some(icon));
        cx.notify();
    }
}

fn close(window: winops::WinRef, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_spawn(async move { winops::close_window(window) }).await;
        cx.background_executor().timer(CLOSING).await;
        cx.update(|cx| {
            let peek = cx.global_mut::<Peek>();
            let Some(asked) = peek.asked.as_mut().filter(|a| peek.machine.shown() == Some(&a.app.key)) else { return };
            // One that asks before it closes is still there.
            if panel::exists(window.hwnd) {
                return;
            }
            asked.app.windows.retain(|w| *w != window.hwnd);
            let asked = asked.clone();
            show(asked, cx);
        });
    })
    .detach();
}

impl Render for Cards {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // What is here is placed by hand, and the pointer is counted from the left.
        window.keep_left_to_right(true);
        let p = Palette::get(cx);
        let ground = div().id("peek").size_full().relative().bg(p.window).text_color(p.text);
        let (Some(layout), Some(icon)) = (self.layout, self.icon.clone()) else { return ground };
        let lg = |v: i32| px(v as f32 / layout.scale);
        ground.children(self.list.iter().enumerate().map(|(i, c)| {
            let (at, window, icon) = (layout.card(i), c.window, icon.clone());
            let card = WindowCard::new(("peek", window.hwnd as usize), c.title.clone(), move |side| icon(side)).factor(layout.factor).live(c.live)
                .on_click(move |_, cx| {
                    cx.defer(dismiss);
                    Bar::act(ClickAction::Raise(window.hwnd), None, cx);
                })
                .on_close(tf!("Fechar {}", c.title), move |_, cx| close(window, cx));
            div().absolute().left(lg(at.left)).top(lg(at.top)).w(lg(at.width())).h(lg(at.height())).child(card)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cards_stand_on_the_dock_and_stay_on_the_screen() {
        let work = Rect::new(8, 0, 1912, 1000);
        for on in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            for (n, x) in [(1, 20), (3, 960), (40, 1900)] {
                let mut l = plan_padded(n, work, 1., PAD);
                stand(&mut l, x, work, on);
                let r = l.window;
                assert!(r.left >= 8 && r.right <= 1912 && r.top >= 0 && r.bottom <= 1000, "{on:?} {n}: {r:?}");
                assert!(match on { Edge::Bottom => r.bottom == 1000, Edge::Top => r.top == 0, Edge::Left => r.left == 8, Edge::Right => r.right == 1912 }, "{on:?} {n}: {r:?}");
            }
        }
        let mut one = plan_padded(1, work, 1., PAD);
        stand(&mut one, 960, work, Edge::Bottom);
        assert_eq!((one.window.left + one.window.right) / 2, 960);
        assert_eq!(one.window.width(), 224 + 20);
    }
}
