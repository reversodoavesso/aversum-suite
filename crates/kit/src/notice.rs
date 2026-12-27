//! A notice that stays in a list until it is dealt with. The ones that leave by themselves are [`crate::Toasts`].

use std::rc::Rc;

use gpui::{App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Window, div};
use rf_ui::{
    FluentBuilder as _, IconName,
    tokens::{radius, space, typography},
};

use crate::{IconButton, Palette, controls::pressable, h_flex, press::Press, v_flex};

type Click = Rc<dyn Fn(&mut Window, &mut App)>;

/// What happened, a few lines about it, and when.
#[derive(IntoElement)]
pub struct NoticeCard {
    id: ElementId,
    title: SharedString,
    body: SharedString,
    when: SharedString,
    click: Option<Click>,
    dismiss: Option<(SharedString, Click)>,
}

impl NoticeCard {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, body: impl Into<SharedString>, when: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), body: body.into(), when: when.into(), click: None, dismiss: None }
    }

    pub fn on_click(mut self, click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(click));
        self
    }

    /// The button that takes it away, named `label`.
    pub fn on_dismiss(mut self, label: impl Into<SharedString>, dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some((label.into(), Rc::new(dismiss)));
        self
    }
}

impl RenderOnce for NoticeCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let small = |text: SharedString| typography::CAPTION.apply(div()).text_color(p.text_muted).child(crate::prose(text));
        let name: SharedString = [&self.title, &self.body, &self.when].into_iter().filter(|t| !t.is_empty()).map(|t| t.as_ref()).collect::<Vec<_>>().join(", ").into();
        let dismiss = self.dismiss.map(|(label, dismiss)| {
            IconButton::new(ElementId::from((self.id.clone(), "dismiss")), IconName::X, label).on_click(move |_, window, cx| {
                cx.stop_propagation();
                dismiss(window, cx);
            })
        });
        pressable(self.id, Role::Button, name, false, &p)
            .w_full()
            .items_start()
            .gap(space::SM)
            .pl(space::MD)
            .pr(space::XS)
            .py(space::XS)
            .rounded(radius::MEDIUM)
            .bg(p.pane)
            .text_color(p.text)
            .when_some(self.click, |d, click| {
                d.hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)).on_press(move |_: &ClickEvent, window, cx| click(window, cx))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .py(space::XS)
                    .child(
                        h_flex()
                            .gap(space::SM)
                            .child(typography::LABEL.apply(div()).flex_1().min_w_0().truncate().child(self.title))
                            .child(small(self.when).flex_shrink_0()),
                    )
                    .when(!self.body.is_empty(), |d| d.child(small(self.body).line_clamp(3))),
            )
            .children(dismiss)
    }
}
