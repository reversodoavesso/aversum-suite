//! A whole and how it is divided: a disk and its partitions.

use std::rc::Rc;

use gpui::{App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Window, div, px, relative};
use rf_ui::{
    FluentBuilder as _,
    tokens::{BORDER, radius, space, typography},
};

use crate::{Palette, controls::pressable, h_flex, press::Press, v_flex};

pub struct Portion {
    share: f32,
    name: SharedString,
    about: SharedString,
    /// How full it is, 0 to 1.
    full: f32,
}

impl Portion {
    /// `share` is its size, in any unit the others have too.
    pub fn new(share: f32, name: impl Into<SharedString>, about: impl Into<SharedString>) -> Self {
        Self { share, name: name.into(), about: about.into(), full: 0. }
    }

    pub fn full(mut self, full: f32) -> Self {
        self.full = full.clamp(0., 1.);
        self
    }
}

/// The parts side by side, as wide as their share. One too small to be seen is drawn a little wider, and its text is cut: what it
/// says belongs in a list too.
#[derive(IntoElement)]
pub struct Portions {
    id: SharedString,
    label: SharedString,
    parts: Vec<Portion>,
    selected: Option<usize>,
    select: Option<Rc<dyn Fn(usize, &mut Window, &mut App)>>,
}

impl Portions {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, parts: impl IntoIterator<Item = Portion>) -> Self {
        Self { id: id.into(), label: label.into(), parts: parts.into_iter().collect(), selected: None, select: None }
    }

    pub fn selected(mut self, part: Option<usize>) -> Self {
        self.selected = part;
        self
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }
}

/// The least of the width a part takes.
const LEAST: f32 = 0.03;

/// The share of the width of each, which add up to 1.
fn widths(shares: &[f32]) -> Vec<f32> {
    let whole = shares.iter().map(|s| s.max(0.)).sum::<f32>().max(f32::MIN_POSITIVE);
    let least = LEAST.min(1. / shares.len().max(1) as f32);
    let wide: Vec<f32> = shares.iter().map(|s| (s.max(0.) / whole).max(least)).collect();
    // What the small ones gained is taken from the rest, by what each has over the least.
    let over = wide.iter().sum::<f32>() - 1.;
    let room = wide.iter().map(|w| w - least).sum::<f32>();
    wide.iter().map(|w| if room > 0. { w - (w - least) / room * over } else { *w }).collect()
}

impl RenderOnce for Portions {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, parts, selected, select } = self;
        let widths = widths(&parts.iter().map(|p| p.share).collect::<Vec<_>>());
        let parts = parts.into_iter().zip(widths).enumerate().map(|(i, (part, width))| {
            let on = selected == Some(i);
            let select = select.clone();
            let name = if part.about.is_empty() { part.name.clone() } else { format!("{}, {}", part.name, part.about).into() };
            div().w(relative(width)).h_full().min_w_0().px(px(1.)).child(
                pressable((id.clone(), i).into(), Role::Button, name, false, &p)
                    .size_full()
                    .relative()
                    .overflow_hidden()
                    .rounded(radius::SMALL)
                    .bg(p.hover)
                    .border(BORDER)
                    .border_color(if on { p.accent } else { gpui::transparent_black() })
                    .child(crate::layout::from_start(div(), px(0.)).absolute().top_0().h_full().w(relative(part.full)).bg(p.pressed))
                    // (no room for a letter: the name is there for who asks)
                    .when(width > 0.06, |d| d.child(
                        v_flex().relative().size_full().justify_center().px(space::SM).overflow_hidden()
                            .child(typography::LABEL.apply(div()).truncate().child(part.name))
                            .child(typography::CAPTION.apply(div()).truncate().text_color(p.text_muted).child(part.about)),
                    ))
                    .when_some(select, |d, f| d.cursor_pointer().on_press(move |_, window, cx| f(i, window, cx))),
            )
        });
        h_flex().id(id.clone()).role(Role::Group).aria_label(label).w_full().h(px(64.)).children(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_small_ones_are_seen_and_the_whole_is_kept() {
        let w = widths(&[100., 16., 900_000., 700.]);
        assert!((w.iter().sum::<f32>() - 1.).abs() < 1e-4, "{w:?}");
        assert!(w.iter().all(|w| *w >= LEAST - 1e-6) && w[2] > 0.9);
        assert_eq!(widths(&[1., 1.]), [0.5, 0.5]);
        assert!(widths(&[]).is_empty());
        assert!((widths(&[0.; 60]).iter().sum::<f32>() - 1.).abs() < 1e-3);
    }
}
