//! Alt+Tab and Win+Tab: every open window with a live picture. `rf_win::switcher` lists, lays out and activates; this draws it.

use crate::{bar, keys, win};
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement, Render,
    RenderImage, SharedString, Styled, Task, Window, div, img, point, px, size,
};
use kit::{Icon, IconName, Palette, WindowCard, tokens::typography};
use rf_win::{
    dock::{Rect, panel, winops},
    switcher::{
        self, ComRoute, Options,
        activate::{Win32Ops, activate},
        chord::{Dir, Effect, Scope},
        layout::{Layout, plan},
        session::{Session, Step},
        thumbs::{Dwm, Picture, ThumbSet},
        watch,
    },
};
use std::{collections::HashMap, sync::Arc, time::{Duration, Instant}};

const LOOK: Duration = Duration::from_millis(50);
/// Icons kept between openings.
const ICONS: usize = 96;

/// The switcher from the first key to the last.
#[derive(Default)]
struct Now {
    /// Counts the openings, so that a list that comes late for one that is over does nothing.
    turn: u64,
    /// The keyboard layer's number for this opening. None when it was opened to stay.
    seq: Option<u16>,
    /// Windows is still being asked for its windows. What the user pressed meanwhile waits here: a quick Alt+Tab ends before
    /// anything is shown.
    waiting: Option<Vec<Effect>>,
    open: Option<(AnyWindowHandle, Entity<Switcher>)>,
    icons: HashMap<String, Arc<RenderImage>>,
}

impl Global for Now {}

pub fn is_open(cx: &App) -> bool {
    cx.try_global::<Now>().is_some_and(|n| n.open.is_some() || n.waiting.is_some())
}

/// Win+Tab: opened to stay. Pressed again it goes to the next window.
pub fn overview(cx: &mut App) {
    if is_open(cx) { apply(Effect::Step { backwards: false }, cx) } else { open(Scope::AllWindows, false, None, cx) }
}

/// `seq` is there when the keys come from the keyboard layer, while Alt is held.
pub fn open(scope: Scope, backwards: bool, seq: Option<u16>, cx: &mut App) {
    if is_open(cx) {
        close(None, cx);
    }
    crate::close_panel(cx);
    crate::hint::hide(cx);
    let now = cx.default_global::<Now>();
    now.turn += 1;
    (now.seq, now.waiting) = (seq, Some(Vec::new()));
    let turn = now.turn;
    cx.spawn(async move |cx| {
        let found = cx.background_spawn(async {
            let screen = switcher::monitor_at_cursor()?;
            Some((switcher::list(ComRoute::OwnThread, Options::default()), rf_win::dock::foreground_root(), screen))
        });
        let found = found.await;
        cx.update(|cx| {
            let now = cx.global_mut::<Now>();
            if now.turn != turn {
                return;
            }
            let Some(pressed) = now.waiting.take() else { return };
            let Some((list, previous, screen)) = found else { return over(cx) };
            let mut session = Session::open_from(list.items, scope, backwards, list.front_listed);
            let layout = plan(session.items().len(), screen.work, screen.scale());
            session.fit(&layout);
            for effect in pressed {
                match session.apply(effect) {
                    Step::Choose(w) => {
                        over(cx);
                        return raise(w, cx);
                    }
                    Step::Cancel => return over(cx),
                    Step::Close(hwnd, pid) => {
                        cx.background_spawn(async move { winops::close_window(winops::WinRef { hwnd, pid }) }).detach();
                    }
                    Step::Nothing | Step::Redraw => {}
                }
            }
            show(session, screen.work, screen.scale(), previous, cx);
        });
    })
    .detach();
}

fn raise(window: isize, cx: &mut App) {
    cx.background_spawn(async move { activate(&mut Win32Ops, window) }).detach();
}

/// The keyboard layer stops taking Tab, the arrows and Escape for a switcher that is gone.
fn over(cx: &mut App) {
    let now = cx.global_mut::<Now>();
    now.waiting = None;
    if let Some(seq) = now.seq.take() {
        keys::chord_closed(seq, cx);
    }
}

fn show(session: Session, work: Rect, scale: f32, previous: isize, cx: &mut App) {
    let held = cx.global::<Now>().seq.is_some();
    // Its place follows once it is there: the first bounds are in the measures of the main screen.
    let first = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(300.)));
    let made = kit::popup(first, false, cx, |window, cx| {
        let hwnd = kit::hwnd(window);
        rf_win::window::set_cloaked(hwnd, true);
        if held {
            // The program in front keeps the keyboard until a window is chosen.
            win::never_activate(hwnd);
            rf_win::window::answer_no_activate(hwnd);
        }
        window.on_window_should_close(cx, |_, cx| {
            cx.defer(|cx| close(None, cx));
            false
        });
        cx.new(|cx| Switcher::new(hwnd, session, work, scale, previous, held, cx))
    });
    let (window, view) = match made {
        Ok(made) => made,
        Err(e) => {
            eprintln!("the switcher did not open: {e:#}");
            return over(cx);
        }
    };
    cx.global_mut::<Now>().open = Some((window, view.clone()));
    // Placing a window sends it messages, so nothing may be borrowed then.
    cx.spawn(async move |cx| {
        let (hwnd, place) = cx.update(|cx| view.update(cx, |v, _| (v.hwnd, v.layout.window)));
        switcher::mark_shell_window(hwnd);
        panel::show_at(hwnd, place);
        rf_win::window::look_active(hwnd);
        cx.update(|cx| view.update(cx, |v, cx| v.place_pictures(cx)));
        cx.background_executor().timer(Duration::from_millis(20)).await;
        rf_win::window::set_cloaked(hwnd, false);
        if !held {
            rf_win::window::bring_to_front_quietly(hwnd);
            let _ = cx.update(|cx| window.update(cx, |_, window, cx| {
                let focus = view.read(cx).focus.clone();
                focus.focus(window, cx);
            }));
        }
    })
    .detach();
}

/// What a key of the chord does.
pub fn apply(effect: Effect, cx: &mut App) {
    let Some(now) = cx.try_global::<Now>() else { return };
    if let Some((_, view)) = now.open.clone() {
        view.update(cx, |v, cx| v.apply(effect, cx));
    } else if let Some(waiting) = &mut cx.global_mut::<Now>().waiting {
        waiting.push(effect);
    }
}

/// Put it away and go to `chosen`, or back to where the user was.
pub fn close(chosen: Option<isize>, cx: &mut App) {
    if !is_open(cx) {
        return;
    }
    cx.global_mut::<Now>().turn += 1;
    let open = cx.global_mut::<Now>().open.take();
    over(cx);
    let Some((window, view)) = open else { return };
    let (hwnd, previous) = view.update(cx, |v, _| {
        v.pictures = None;
        (v.hwnd, v.previous)
    });
    rf_win::window::set_cloaked(hwnd, true);
    cx.spawn(async move |cx| {
        // The switcher goes last: while it is in front, Windows lets it pass that on.
        let front = rf_win::dock::foreground_root();
        match chosen {
            Some(w) => {
                cx.background_spawn(async move { activate(&mut Win32Ops, w) }).await;
            }
            None => {
                if let Some(back) = panel::restore_to(previous, front, hwnd, panel::exists(previous)) {
                    panel::give_back(back);
                }
            }
        }
        switcher::unmark_shell_window(hwnd);
        let _ = cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()));
    })
    .detach();
}

struct Switcher {
    hwnd: isize,
    session: Session,
    layout: Layout,
    work: Rect,
    scale: f32,
    previous: isize,
    /// Registered with Windows, which draws them over ours until this goes.
    pictures: Option<ThumbSet<Dwm>>,
    live: Vec<bool>,
    held: bool,
    focus: FocusHandle,
    _watch: Task<()>,
}

impl Switcher {
    fn new(hwnd: isize, session: Session, work: Rect, scale: f32, previous: isize, held: bool, cx: &mut Context<Self>) -> Self {
        let layout = plan(session.items().len(), work, scale);
        let mut this = Self {
            hwnd, session, layout, work, scale, previous, pictures: None, live: Vec::new(), held, focus: cx.focus_handle(), _watch: Task::ready(()),
        };
        this.load_icons(cx);
        this._watch = this.watch(held, cx);
        this
    }

    /// A click elsewhere puts it away. One that was opened to stay also goes when the user turns to another window.
    fn watch(&self, held: bool, cx: &mut Context<Self>) -> Task<()> {
        let (hwnd, since) = (self.hwnd, Instant::now());
        cx.spawn(async move |this, cx| {
            let (mut was_down, mut been_front) = (panel::any_button_down(), false);
            loop {
                cx.background_executor().timer(LOOK).await;
                let Ok(rect) = this.update(cx, |this, _| this.layout.window) else { return };
                let (foreground, down) = (rf_win::dock::foreground_root(), panel::any_button_down());
                been_front |= foreground == hwnd;
                let look = watch::Look {
                    hwnd, foreground, been_front, since_open_ms: since.elapsed().as_millis() as u64, was_down, down, cursor: panel::cursor(), rect,
                };
                was_down = down;
                if watch::should_dismiss(&look, held) {
                    return cx.update(|cx| close(None, cx));
                }
            }
        })
    }

    fn place_pictures(&mut self, cx: &mut Context<Self>) {
        self.pictures = None;
        let cards: Vec<_> =
            self.session.items().iter().enumerate().map(|(i, w)| (w.hwnd, w.no_live_picture(), self.layout.picture(i))).collect();
        let mut set = ThumbSet::new(Dwm, self.hwnd);
        self.live = set.show(&cards).iter().map(|p| matches!(p, Picture::Live(_))).collect();
        self.pictures = Some(set);
        cx.notify();
    }

    fn icon_side(&self) -> u32 {
        self.layout.large_icon().max(32) as u32
    }

    fn load_icons(&self, cx: &mut Context<Self>) {
        let side = self.icon_side();
        let known = &mut cx.default_global::<Now>().icons;
        if known.len() > ICONS {
            known.clear();
        }
        let mut wanted: HashMap<_, _> = HashMap::new();
        for item in self.session.items() {
            let key = item.icon_key(side);
            // A key that names a window can mean another one next time.
            if !known.contains_key(&key) || !item.icon_key_is_stable() {
                wanted.insert(key, item.icon_chain());
            }
        }
        for (key, chain) in wanted {
            cx.spawn(async move |this, cx| {
                let icon = cx.background_spawn(async move { bar::load_icon(&chain, side as f32, 1.) }).await.and_then(bar::to_image);
                let Some(icon) = icon else { return };
                let _ = this.update(cx, |_, cx| {
                    cx.global_mut::<Now>().icons.insert(key, icon);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn apply(&mut self, effect: Effect, cx: &mut Context<Self>) {
        let step = self.session.apply(effect);
        self.follow(step, cx);
    }

    fn follow(&mut self, step: Step, cx: &mut Context<Self>) {
        match step {
            Step::Nothing => {}
            Step::Redraw => cx.notify(),
            Step::Choose(w) => cx.defer(move |cx| close(Some(w), cx)),
            Step::Cancel => cx.defer(|cx| close(None, cx)),
            Step::Close(hwnd, pid) => {
                cx.background_spawn(async move { winops::close_window(winops::WinRef { hwnd, pid }) }).detach();
                if self.session.is_empty() {
                    return cx.defer(|cx| close(None, cx));
                }
                self.layout = plan(self.session.items().len(), self.work, self.scale);
                let layout = self.layout;
                self.session.fit(&layout);
                let me = self.hwnd;
                cx.spawn(async move |this, cx| {
                    panel::show_at(me, layout.window);
                    let _ = this.update(cx, |this, cx| this.place_pictures(cx));
                })
                .detach();
            }
        }
    }
}

/// Keys of a switcher that was opened to stay. While Alt is held they never come here.
fn effect_of(key: &str, shift: bool) -> Option<Effect> {
    Some(match key {
        "tab" => Effect::Step { backwards: shift },
        "left" => Effect::Move(Dir::Left),
        "right" => Effect::Move(Dir::Right),
        "up" => Effect::Move(Dir::Up),
        "down" => Effect::Move(Dir::Down),
        "enter" | "space" => Effect::Choose,
        "escape" => Effect::Cancel,
        "delete" | "w" => Effect::Close,
        _ => return None,
    })
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // What is here is placed by hand, and the pointer is counted from the left.
        window.keep_left_to_right(true);
        let p = Palette::get(cx);
        let lg = |v: i32| px(v as f32 / self.scale);
        let ground = div().size_full().relative().bg(p.window).text_color(p.text).track_focus(&self.focus).capture_key_down(cx.listener(
            |this, e: &gpui::KeyDownEvent, _, cx| {
                if let Some(effect) = effect_of(&e.keystroke.key, e.keystroke.modifiers.shift) {
                    cx.stop_propagation();
                    this.apply(effect, cx);
                }
            },
        ));
        if self.session.is_empty() && crate::desktops::count(cx) <= 1 {
            return ground.flex().items_center().justify_center().child(typography::BODY.apply(div()).text_color(p.text_muted).child(t!("Nenhuma janela aberta")));
        }
        let desktop_bar = (!self.held).then(|| {
            let count = crate::desktops::count(cx);
            let cur = crate::desktops::current(cx);
            let mut row = div().absolute().top(px(16.)).left(px(0.)).right(px(0.)).flex().items_center().justify_center().gap(px(8.));
            for d in 0..count {
                let active = d == cur;
                row = row.child(
                    kit::Button::new(("vd-go", d), tf!("Área {}", d + 1))
                        .compact()
                        .kind(if active { kit::ButtonKind::Primary } else { kit::ButtonKind::Secondary })
                        .on_click(move |_, _, cx| {
                            crate::desktops::go(d, cx);
                            close(None, cx);
                        }),
                );
            }
            if count > 1 {
                row = row.child(
                    kit::IconButton::new("vd-remove", IconName::X, t!("Fechar área")).on_click(move |_, _, cx| {
                        crate::desktops::remove(cur, cx);
                        close(None, cx);
                    }),
                );
            }
            row = row.child(
                kit::Button::new("vd-add", t!("Nova área"))
                    .compact()
                    .icon(IconName::Plus)
                    .on_click(|_, _, cx| {
                        crate::desktops::add(cx);
                        close(None, cx);
                    }),
            );
            row
        });
        let side = self.icon_side();
        let cards: Vec<_> = self.session.items().iter().enumerate().map(|(i, item)| {
            let at = self.layout.card(i);
            let icon = cx.global::<Now>().icons.get(&item.icon_key(side)).cloned();
            let title: SharedString = if item.title.trim().is_empty() { t!("Sem título").into() } else { item.title.clone().into() };
            let card = WindowCard::new(("window", item.hwnd as usize), title, move |side| match icon.clone() {
                Some(icon) => img(icon).size(px(side)).flex_shrink_0().into_any_element(),
                None => Icon::new(IconName::AppWindow).size(px(side)).into_any_element(),
            })
            .factor(self.layout.factor)
            .live(self.live.get(i).copied().unwrap_or(true))
            .selected(self.session.selected() == Some(i))
            .on_click({
                let this = cx.entity();
                move |_, cx| this.update(cx, |this, cx| {
                    let step = this.session.click(i);
                    this.follow(step, cx);
                })
            })
            .on_close(tf!("Fechar {}", item.title), {
                let this = cx.entity();
                move |_, cx| this.update(cx, |this, cx| {
                    let step = this.session.close_at(i);
                    this.follow(step, cx);
                })
            });
            div().absolute().left(lg(at.left)).top(lg(at.top)).w(lg(at.width())).h(lg(at.height())).child(card)
        }).collect();
        ground.children(cards).children(desktop_bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overview_has_keys_of_its_own() {
        assert_eq!(effect_of("tab", true), Some(Effect::Step { backwards: true }));
        assert_eq!(effect_of("escape", false), Some(Effect::Cancel));
        assert_eq!(effect_of("a", false), None);
    }
}
