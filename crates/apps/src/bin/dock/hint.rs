//! The name of what is under the pointer, above the dock. The dock's own window is too low to hold it.

use crate::{edge, panel_open, win};
use gpui::{App, AppContext, Bounds, Context, Entity, Global, IntoElement, Render, SharedString, Window};
use std::time::Duration;

const HEIGHT: f32 = 32.;

const WAIT: Duration = Duration::from_millis(350);
/// One frame, so that the window comes back with its new words.
const DRAWN: Duration = Duration::from_millis(30);

struct Words(SharedString);

impl Render for Words {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        kit::hint(self.0.clone(), cx)
    }
}

/// One window, kept and hidden: opening one takes longer than moving it.
#[derive(Default)]
struct Hint {
    made: Option<(isize, Entity<Words>)>,
    shown: bool,
    /// Counts what was asked for, so that a late answer to an old question does nothing.
    turn: u64,
}

impl Global for Hint {}

/// A window that is only looked at: no focus, no clicks, and hidden until it is uncloaked.
pub fn quiet<V: Render>(bounds: Bounds<gpui::Pixels>, cx: &mut App, view: V) -> Option<(isize, Entity<V>)> {
    let made = kit::popup(bounds, false, cx, |window, cx| {
        let hwnd = kit::hwnd(window);
        win::never_activate(hwnd);
        rf_win::window::set_click_through(hwnd);
        rf_win::window::set_cloaked(hwnd, true);
        cx.new(|_| view)
    });
    let (window, view) = made.map_err(|e| eprintln!("no window: {e:#}")).ok()?;
    Some((window.update(cx, |_, window, _| kit::hwnd(window)).ok()?, view))
}

/// Name what stands at `x` along the dock's edge, the centre of it. The first name waits a moment, the next ones follow the pointer.
pub fn show(text: SharedString, x: f32, window: &Window, cx: &mut App) {
    let width = f32::from(kit::hint_width(&text, window));
    let hint = cx.default_global::<Hint>();
    hint.turn += 1;
    let (turn, wait) = (hint.turn, if hint.shown { Duration::ZERO } else { WAIT });
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        let ready = cx.update(|cx| {
            if cx.global::<Hint>().turn != turn || panel_open(cx) {
                return None;
            }
            let screen = win::screen()?;
            let height = HEIGHT * kit::style::current().text_scale().max(1.);
            let bounds = edge::beside(&screen, &edge::dock(), x, width, height);
            let (hwnd, words) = match cx.global::<Hint>().made.clone() {
                Some(made) => made,
                None => {
                    let (hwnd, words) = quiet(bounds, cx, Words(text.clone()))?;
                    cx.global_mut::<Hint>().made = Some((hwnd, words.clone()));
                    (hwnd, words)
                }
            };
            words.update(cx, |w, cx| {
                w.0 = text;
                cx.notify();
            });
            win::place(hwnd, edge::device(bounds, screen.scale));
            Some(hwnd)
        });
        let Some(hwnd) = ready else { return };
        cx.background_executor().timer(DRAWN).await;
        cx.update(|cx| {
            let hint = cx.global_mut::<Hint>();
            if hint.turn == turn {
                hint.shown = true;
                rf_win::window::look_active(hwnd);
                rf_win::dock::island::raise(hwnd);
                rf_win::window::set_cloaked(hwnd, false);
            }
        });
    })
    .detach();
}

/// The pointer left, or something opened in its place.
pub fn hide(cx: &mut App) {
    let hint = cx.default_global::<Hint>();
    hint.turn += 1;
    let turn = hint.turn;
    // Between two icons there is a gap. The hint stays over it.
    cx.spawn(async move |cx| {
        cx.background_executor().timer(DRAWN * 2).await;
        cx.update(|cx| {
            let hint = cx.global_mut::<Hint>();
            if hint.turn == turn {
                hint.shown = false;
                if let Some((hwnd, _)) = &hint.made {
                    rf_win::window::set_cloaked(*hwnd, true);
                }
            }
        });
    })
    .detach();
}
