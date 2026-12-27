//! A sound drawn by how loud it is.

use std::{cell::Cell, rc::Rc};

use gpui::{App, Bounds, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px, size};
use rf_ui::tokens::radius;

use crate::{Palette, controls::pressable, press::Press as _};

/// A bar and the room after it.
const BAR: f32 = 2.;
const STEP: f32 = 4.;

type On = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// Bars from the first level to the last over the whole width. With `on_seek` it is a slider: the pointer and the arrows choose a place.
#[derive(IntoElement)]
pub struct Waveform {
    id: ElementId,
    label: SharedString,
    levels: Rc<[f32]>,
    at: Option<f32>,
    part: (f32, f32),
    seek: Option<On>,
}

impl Waveform {
    /// `levels` are 0 to 1.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, levels: impl Into<Rc<[f32]>>) -> Self {
        Self { id: id.into(), label: label.into(), levels: levels.into(), at: None, part: (0., 1.), seek: None }
    }

    /// The place that is heard, as a share of the whole.
    pub fn at(mut self, at: f32) -> Self {
        self.at = Some(at.clamp(0., 1.));
        self
    }

    /// What is outside these shares is dim.
    pub fn part(mut self, from: f32, to: f32) -> Self {
        self.part = (from, to);
        self
    }

    pub fn on_seek(mut self, seek: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.seek = Some(Rc::new(seek));
        self
    }
}

/// The loudest level under each of `count` bars. With fewer levels than bars, some share one.
fn bars(levels: &[f32], count: usize) -> impl Iterator<Item = f32> + '_ {
    (0..count).map(move |i| {
        let from = i * levels.len() / count;
        let to = ((i + 1) * levels.len() / count).max(from + 1);
        levels.get(from..to.min(levels.len())).unwrap_or_default().iter().fold(0., |a: f32, b| a.max(*b)).min(1.)
    })
}

impl RenderOnce for Waveform {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, levels, at, part, seek } = self;
        let place: Rc<Cell<Bounds<Pixels>>> = window.use_keyed_state((id.clone(), "place"), cx, |_, _| Rc::new(Cell::new(Bounds::default()))).read(cx).clone();
        let (seen, heard, rest) = (place.clone(), p.accent, p.text_muted.opacity(0.6));
        let plot = canvas(move |b, _, _| seen.set(b), move |b, (), window, _| {
            let count = (f32::from(b.size.width) / STEP) as usize;
            for (i, level) in bars(&levels, count).enumerate() {
                let share = (i as f32 + 0.5) / count as f32;
                let tall = (b.size.height * level).max(px(BAR));
                let color = if at.is_none_or(|at| share <= at) { heard } else { rest };
                let color = if (part.0..=part.1).contains(&share) { color } else { color.opacity(0.25) };
                let bar = Bounds::new(point(b.left() + px(i as f32 * STEP), b.center().y - tall / 2.), size(px(BAR), tall));
                window.paint_quad(fill(bar, color).corner_radii(px(BAR / 2.)));
            }
            if let Some(at) = at {
                window.paint_quad(fill(Bounds::new(point(b.left() + (b.size.width - px(1.)) * at, b.top()), size(px(1.), b.size.height)), heard));
            }
        }).size_full();
        let Some(seek) = seek else {
            return div().id(id).role(Role::Image).aria_label(label).size_full().child(plot).into_any_element();
        };
        let share = move |x: Pixels, b: Bounds<Pixels>| (f32::from(x - b.left()) / f32::from(b.size.width).max(1.)).clamp(0., 1.);
        let now = at.unwrap_or(0.);
        let (down, moved, keys, number) = (seek.clone(), seek.clone(), seek.clone(), seek);
        let over = place.clone();
        pressable(id, Role::Slider, label, false, &p)
            .aria_numeric_value(f64::from(now)).aria_min_numeric_value(0.).aria_max_numeric_value(1.)
            .on_number(move |v, window, cx| number((v as f32).clamp(0., 1.), window, cx))
            .size_full().rounded(radius::SMALL).child(plot)
            .on_mouse_down(MouseButton::Left, move |e, window, cx| down(share(e.position.x, place.get()), window, cx))
            .on_mouse_move(move |e, window, cx| if e.pressed_button == Some(MouseButton::Left) {
                moved(share(e.position.x, over.get()), window, cx)
            })
            .on_key_down(move |e, window, cx| {
                let to = match e.keystroke.key.as_str() {
                    "left" => now - 0.02,
                    "right" => now + 0.02,
                    "home" => 0.,
                    "end" => 1.,
                    _ => return,
                };
                cx.stop_propagation();
                keys(to.clamp(0., 1.), window, cx)
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::bars;

    #[test]
    fn a_bar_is_as_tall_as_the_loudest_it_covers() {
        let of = |levels: &[f32], count| bars(levels, count).collect::<Vec<_>>();
        assert_eq!(of(&[0.1, 0.9, 0.2, 0.3], 2), [0.9, 0.3]);
        assert_eq!(of(&[0.5, 1.5], 4), [0.5, 0.5, 1., 1.]);
        assert_eq!(of(&[], 2), [0., 0.]);
        assert!(of(&[0.5], 0).is_empty());
    }
}
