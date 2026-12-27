//! Where one is in a sequence of pages, such as an installer's.

use gpui::{App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Window, div, px};
use rf_ui::{
    FluentBuilder as _, Icon, IconName,
    tokens::{BORDER, icon, radius, space, typography},
};

use crate::{Palette, h_flex};

/// The names of the pages in their order: those done with a mark, the one in sight, and those to come. It only shows; the way
/// through is a pair of buttons at the foot of the page.
#[derive(IntoElement)]
pub struct Steps {
    id: ElementId,
    label: SharedString,
    names: Vec<SharedString>,
    at: usize,
}

impl Steps {
    /// `at` counts from 0. A value past the last one means that all are done.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, names: impl IntoIterator<Item = impl Into<SharedString>>, at: usize) -> Self {
        Self { id: id.into(), label: label.into(), names: names.into_iter().map(Into::into).collect(), at }
    }
}

impl RenderOnce for Steps {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let last = self.names.len().saturating_sub(1);
        let said = match self.names.get(self.at) {
            Some(name) => format!("{}: {} ({}/{})", self.label, name, self.at + 1, self.names.len()).into(),
            None => self.label,
        };
        let steps = self.names.into_iter().enumerate().map(|(i, name)| {
            let (done, here) = (i < self.at, i == self.at);
            let mark = div().size(px(22.)).flex_shrink_0().flex().items_center().justify_center().rounded(radius::PILL).border(BORDER)
                .border_color(if done || here { p.accent } else { p.border })
                .when(here, |d| d.bg(p.accent).text_color(p.on_accent))
                .map(|d| if done {
                    d.child(Icon::new(IconName::Check).size(icon::XS).text_color(p.accent))
                } else {
                    d.child(typography::CAPTION.apply(div()).child((i + 1).to_string()))
                });
            h_flex().gap(space::SM).when(i < last, |d| d.flex_1()).min_w_0()
                .text_color(if here { p.text } else { p.text_muted })
                .child(mark)
                .child(typography::BODY.apply(div()).truncate().child(name))
                .when(i < last, |d| d.child(div().flex_1().min_w(px(12.)).h(BORDER).bg(p.border)))
        });
        h_flex().id(self.id).role(Role::Status).aria_label(said).w_full().gap(space::SM).children(steps)
    }
}
