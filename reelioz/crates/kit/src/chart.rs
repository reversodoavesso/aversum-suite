//! What a value did over the last while, as a line that moves.

use std::{cell::Cell, rc::Rc};

use gpui::{
    App, Bounds, ElementId, InteractiveElement, IntoElement, ParentElement, PathBuilder, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement,
    Styled, Window, canvas, div, fill, point, px, size,
};
use rf_ui::{
    FluentBuilder as _,
    tokens::{BORDER, radius, space, typography},
};

use crate::{Palette, h_flex};

type Say = Rc<dyn Fn(usize, f32) -> SharedString>;

/// One series, so its title names it and it needs no legend. The newest value is at the right edge, and a short history leaves the
/// left empty. The pointer reads the value under it.
#[derive(IntoElement)]
pub struct History {
    id: ElementId,
    label: SharedString,
    values: Rc<[f32]>,
    slots: usize,
    say: Say,
}

impl History {
    /// `values` go from the oldest to the newest, each 0 to 1, and `slots` of them fill the width. `say` names one for the reader:
    /// how many places it is from the newest, and its value. `label` is the accessible name.
    pub fn new(
        id: impl Into<ElementId>, label: impl Into<SharedString>, values: impl Into<Rc<[f32]>>, slots: usize,
        say: impl Fn(usize, f32) -> SharedString + 'static,
    ) -> Self {
        Self { id: id.into(), label: label.into(), values: values.into(), slots: slots.max(2), say: Rc::new(say) }
    }
}

/// How far from the newest value the place `x` is, of a plot as wide as `width`. `None` where there is no value yet.
fn slot_at(x: f32, width: f32, slots: usize, held: usize) -> Option<usize> {
    if width <= 0. {
        return None;
    }
    let back = ((1. - x / width).clamp(0., 1.) * (slots - 1) as f32).round() as usize;
    (back < held).then_some(back)
}

impl RenderOnce for History {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, values, slots, say } = self;
        let seen: Rc<Cell<Bounds<Pixels>>> = window.use_keyed_state((id.clone(), "place"), cx, |_, _| Rc::new(Cell::new(Bounds::default()))).read(cx).clone();
        let over = window.use_keyed_state((id.clone(), "over"), cx, |_, _| None::<usize>);
        let at = over.read(cx).filter(|b| *b < values.len());
        let read = at.map(|back| say(back, values[values.len() - 1 - back]));
        let now = values.last().map(|v| say(0, *v)).unwrap_or_default();

        let count = values.len();
        let (place, line, wash, grid) = (seen.clone(), p.accent, p.accent.opacity(0.14), p.border);
        let plot = canvas(move |b, _, _| place.set(b), move |b, (), window, _| {
            for part in [0.25, 0.5, 0.75] {
                window.paint_quad(fill(Bounds::new(point(b.left(), b.top() + b.size.height * part), size(b.size.width, px(1.))), grid));
            }
            let spot = |i: usize| {
                let back = values.len() - 1 - i;
                // Half the line stays inside at both ends.
                let y = px(1.) + (b.size.height - px(2.)) * (1. - values[i].clamp(0., 1.));
                point(b.right() - b.size.width * (back as f32 / (slots - 1) as f32), b.top() + y)
            };
            let first = values.len().saturating_sub(slots);
            if values.len() - first < 2 {
                return;
            }
            let (mut under, mut over) = (PathBuilder::fill(), PathBuilder::stroke(px(2.)));
            under.move_to(point(spot(first).x, b.bottom()));
            over.move_to(spot(first));
            for i in first..values.len() {
                under.line_to(spot(i));
                over.line_to(spot(i));
            }
            under.line_to(point(b.right(), b.bottom()));
            under.close();
            if let Ok(path) = under.build() {
                window.paint_path(path, wash);
            }
            if let Ok(path) = over.build() {
                window.paint_path(path, line);
            }
            if let Some(back) = at {
                let s = spot(values.len() - 1 - back);
                window.paint_quad(fill(Bounds::new(point(s.x, b.top()), size(px(1.), b.size.height)), line.opacity(0.5)));
                window.paint_quad(fill(Bounds::new(point(s.x - px(4.), s.y - px(4.)), size(px(8.), px(8.))), line).corner_radii(px(4.)));
            }
        });
        let (moved, left) = (over.clone(), over);
        div()
            .id(id)
            .role(Role::Image)
            .aria_label(format!("{label}, {now}"))
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded(radius::SMALL)
            .border(BORDER)
            .border_color(p.border)
            .child(plot.size_full())
            .when_some(read, |d, text| {
                d.child(
                    h_flex().absolute().top(space::XS).left(space::XS).child(
                        typography::CAPTION.apply(div()).px(space::SM).rounded(radius::SMALL).bg(p.card).border(BORDER).border_color(p.border).text_color(p.text).child(text),
                    ),
                )
            })
            .on_mouse_move(move |e, _, cx| {
                let b = seen.get();
                let back = slot_at(f32::from(e.position.x - b.left()), f32::from(b.size.width), slots, count);
                moved.update(cx, |at, cx| {
                    if *at != back {
                        *at = back;
                        cx.notify();
                    }
                });
            })
            .on_hover(move |on, _, cx| {
                if !on {
                    left.update(cx, |at, cx| {
                        *at = None;
                        cx.notify();
                    });
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::slot_at;

    #[test]
    fn the_pointer_reads_the_nearest_value() {
        assert_eq!(slot_at(100., 100., 11, 11), Some(0));
        assert_eq!(slot_at(0., 100., 11, 11), Some(10));
        assert_eq!(slot_at(86., 100., 11, 11), Some(1));
        // Nothing was measured yet so far back, or there is no room to read.
        assert_eq!((slot_at(0., 100., 11, 4), slot_at(0., 0., 11, 11)), (None, None));
    }
}
