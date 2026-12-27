//! A window to choose from among others: its name above a picture of it.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce, Role, SharedString,
    Styled, Window, div, px,
};
use rf_ui::{
    FluentBuilder as _, IconName,
    tokens::{radius, typography},
};

use crate::{IconButton, Palette, controls::pressable, h_flex, press::Press, v_flex};

type Click = Rc<dyn Fn(&mut Window, &mut App)>;

/// It fills what it is put in, so the place decides its size. The measures are those of `rf_win::switcher::layout`, times `factor`:
/// Windows draws live pictures over the lower part, from numbers of its own.
#[derive(IntoElement)]
pub struct WindowCard {
    id: ElementId,
    title: SharedString,
    icon: Rc<dyn Fn(f32) -> AnyElement>,
    factor: f32,
    live: bool,
    selected: bool,
    click: Option<Click>,
    close: Option<(SharedString, Click)>,
}

impl WindowCard {
    /// `icon` draws the program's icon at the side it is given.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, icon: impl Fn(f32) -> AnyElement + 'static) -> Self {
        Self { id: id.into(), title: title.into(), icon: Rc::new(icon), factor: 1., live: false, selected: false, click: None, close: None }
    }

    /// Smaller than its full size, when there are many.
    pub fn factor(mut self, factor: f32) -> Self {
        self.factor = factor;
        self
    }

    /// Windows draws the picture. Without it the icon stands there, large.
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(click));
        self
    }

    /// The button at its corner, named `label`, and the middle button of the mouse.
    pub fn on_close(mut self, label: impl Into<SharedString>, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.close = Some((label.into(), Rc::new(close)));
        self
    }
}

impl RenderOnce for WindowCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let part = |full: f32| px(full * self.factor);
        let close = self.close.clone().map(|(label, close)| {
            // Small cards have no room for a target of its usual size.
            div().flex_shrink_0().opacity(if self.selected { 1. } else { 0. }).group_hover("window-card", |s| s.opacity(1.)).child(
                IconButton::new(ElementId::from((self.id.clone(), "close")), IconName::X, label)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        close(window, cx);
                    }),
            )
        });
        pressable(self.id, Role::Button, self.title.clone(), false, &p)
            .group("window-card")
            .size_full()
            .rounded(radius::LARGE)
            .text_color(p.text)
            .bg(if self.selected { p.selected } else { p.pane })
            .when(self.selected, |d| d.border_color(p.accent))
            .when(!self.selected, |d| d.hover(|s| s.bg(p.hover)))
            .child(
                v_flex()
                    .size_full()
                    .p(part(10.))
                    .gap(part(6.))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .h(part(24.))
                            .gap(px(6.))
                            .child((self.icon)(20. * self.factor))
                            .child(typography::BODY.apply(div()).flex_1().min_w_0().truncate().child(self.title))
                            .children(close),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(radius::MEDIUM)
                            .when(!self.live, |d| d.bg(p.card).child((self.icon)(64. * self.factor))),
                    ),
            )
            .when_some(self.click, |d, click| d.on_press(move |_: &ClickEvent, window, cx| click(window, cx)))
            .when_some(self.close, |d, (_, close)| d.on_mouse_down(MouseButton::Middle, move |_, window, cx| close(window, cx)))
    }
}
