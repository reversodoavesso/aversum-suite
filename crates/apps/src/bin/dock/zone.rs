//! Shows where a dragged window will go, as a pane of glass behind it.

use crate::win;
use apps::tiling::Rect;
use gpui::{App, AppContext, Bounds, Context, Global, IntoElement, ParentElement, Render, Styled, Window, div, point, px, size};
use kit::{Palette, tokens::space};

struct Pane;

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        div().size_full().p(space::XS).bg(p.pane).child(div().size_full().rounded(kit::tokens::radius::LARGE).bg(p.selected).border_1().border_color(p.border))
    }
}

/// Kept hidden between two drags.
#[derive(Default)]
struct Shown(Option<isize>);

impl Global for Shown {}

pub fn show(at: Option<(isize, Rect)>, cx: &mut App) {
    let made = cx.default_global::<Shown>().0;
    let Some((dragged, r)) = at else {
        if let Some(hwnd) = made {
            rf_win::window::set_cloaked(hwnd, true);
        }
        return;
    };
    let hwnd = made.or_else(|| {
        let first = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(200.)));
        let (window, _) = kit::popup(first, false, cx, |window, cx| {
            let hwnd = kit::hwnd(window);
            win::never_activate(hwnd);
            rf_win::window::set_click_through(hwnd);
            rf_win::window::set_cloaked(hwnd, true);
            cx.new(|_| Pane)
        })
        .map_err(|e| eprintln!("no preview: {e:#}"))
        .ok()?;
        window.update(cx, |_, window, _| kit::hwnd(window)).ok()
    });
    let Some(hwnd) = hwnd else { return };
    cx.global_mut::<Shown>().0 = Some(hwnd);
    win::place(hwnd, [r.x, r.y, r.x + r.w, r.y + r.h]);
    rf_win::window::look_active(hwnd);
    rf_win::window::place_behind(hwnd, dragged);
    rf_win::window::set_cloaked(hwnd, false);
}
