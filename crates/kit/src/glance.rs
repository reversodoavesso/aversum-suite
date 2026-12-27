//! What just changed, said for a moment on a surface of its own: a level, or what began to play.

use gpui::{App, IntoElement, ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, InteractiveElement, Styled, Window, div, px};
use rf_ui::{
    Icon, IconName, h_flex,
    tokens::{icon, space, typography},
    v_flex,
};

use crate::{Palette, Progress};

/// Fills its window, which takes no focus and no clicks: open it with `popup` and hide it after a second or two.
#[derive(IntoElement)]
pub struct Glance {
    icon: IconName,
    title: SharedString,
    detail: SharedString,
    level: Option<f32>,
}

impl Glance {
    pub fn new(icon: IconName, title: impl Into<SharedString>) -> Self {
        Self { icon, title: title.into(), detail: SharedString::default(), level: None }
    }

    /// A second line, or what stands beside the bar of a level.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = detail.into();
        self
    }

    /// From 0 to 1. The title is then only told to screen readers.
    pub fn level(mut self, level: f32) -> Self {
        self.level = Some(level);
        self
    }
}

impl RenderOnce for Glance {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let told = SharedString::from(format!("{}: {}", self.title, self.detail));
        let row = h_flex().id("glance").role(Role::Status).aria_label(told).size_full().px(space::LG).gap(space::MD).bg(p.window).text_color(p.text)
            .child(Icon::new(self.icon).size(icon::XL).text_color(p.text));
        match self.level {
            Some(level) => row.child(div().flex_1().child(Progress::new("level", self.title, level)))
                .child(typography::BODY.apply(div()).min_w(px(40.)).flex_shrink_0().text_right().child(self.detail)),
            None => row.child(
                v_flex().flex_1().min_w_0()
                    .child(typography::BODY.apply(div()).truncate().child(self.title))
                    .children((!self.detail.is_empty()).then(|| typography::CAPTION.apply(div()).truncate().text_color(p.text_muted).child(self.detail))),
            ),
        }
    }
}
