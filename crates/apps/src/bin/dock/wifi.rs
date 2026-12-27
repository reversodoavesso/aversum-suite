//! The Wi-Fi panel.

use crate::{Kind, bar::Bar, close_panel, close_when_left, quick, toggle_panel};
use apps::wifi_list::WifiList;
use gpui::{App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window, div};
use kit::{Button, ButtonKind, IconButton, IconName, Palette, divider, h_flex, tokens::space, v_flex};

pub const HEIGHT: f32 = 516.;

pub struct WifiPanel {
    bar: Entity<Bar>,
    /// Where the quick settings stand, to go back to them.
    x: f32,
    list: Entity<WifiList>,
    focus: FocusHandle,
}

pub fn toggle(bar: Entity<Bar>, x: f32, cx: &mut App) {
    toggle_panel(Kind::Wifi, x, quick::WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| WifiPanel::new(bar, x, window, cx)));
}

impl WifiPanel {
    fn new(bar: Entity<Bar>, x: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { bar, x, list: cx.new(|cx| WifiList::new(window, cx)), focus }
    }
}

impl Render for WifiPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let (bar, x) = (self.bar.clone(), self.x);
        v_flex()
            .size_full()
            .p(space::LG)
            .gap(space::MD)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(div().flex_1().min_h_0().w_full().child(self.list.clone()))
            .child(divider(cx))
            .child(
                h_flex().justify_between()
                    .child(IconButton::new("back", IconName::ChevronLeft, t!("Voltar")).on_click(move |_, _, cx| {
                        let bar = bar.clone();
                        cx.defer(move |cx| {
                            quick::toggle(bar, x, cx);
                        });
                    }))
                    .child(Button::new("more", t!("Configurações de rede")).kind(ButtonKind::Ghost).on_click(|_, _, cx| crate::open_settings("network", cx))),
            )
    }
}
