//! How much of something has come, when it does not come from its start to its end.

use std::rc::Rc;

use gpui::{App, Bounds, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px, relative, size};
use rf_ui::{FluentBuilder as _, tokens::radius};

use crate::{Palette, h_flex};

/// One stretch of the whole that fills by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Its size, in any unit the others have too.
    pub share: f32,
    /// How much of it is there, 0 to 1.
    pub full: f32,
    /// Something is coming into it now.
    pub live: bool,
}

enum Shape {
    Split(Vec<Piece>),
    Map(Rc<[f32]>),
}

/// A bar as [`crate::Progress`], drawn by where the parts are.
#[derive(IntoElement)]
pub struct Pieces {
    id: ElementId,
    label: SharedString,
    value: f32,
    shape: Shape,
}

fn part(value: f32) -> f32 {
    if value.is_nan() { 0. } else { value.clamp(0., 1.) }
}

impl Pieces {
    /// A few stretches that fill at the same time, each as wide as its share. `value` is how much of the whole is there.
    pub fn split(id: impl Into<ElementId>, label: impl Into<SharedString>, value: f32, pieces: impl IntoIterator<Item = Piece>) -> Self {
        Self { id: id.into(), label: label.into(), value: part(value), shape: Shape::Split(pieces.into_iter().collect()) }
    }

    /// Many equal cells, each as dark as it is full: about a hundred of them read well.
    pub fn map(id: impl Into<ElementId>, label: impl Into<SharedString>, value: f32, cells: impl Into<Rc<[f32]>>) -> Self {
        Self { id: id.into(), label: label.into(), value: part(value), shape: Shape::Map(cells.into()) }
    }
}

/// The share of the width of each, which add up to 1.
fn widths(pieces: &[Piece]) -> Vec<f32> {
    let whole = pieces.iter().map(|p| p.share.max(0.)).sum::<f32>();
    pieces.iter().map(|p| if whole > 0. { p.share.max(0.) / whole } else { 1. / pieces.len() as f32 }).collect()
}

impl RenderOnce for Pieces {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let bar = h_flex().id(self.id).role(Role::ProgressIndicator).aria_label(self.label).aria_numeric_value(f64::from(self.value)).aria_max_numeric_value(1.)
            .w_full().h(px(4.));
        match self.shape {
            Shape::Split(pieces) => {
                let last = pieces.len().saturating_sub(1);
                bar.children(widths(&pieces).into_iter().zip(pieces).enumerate().map(|(i, (width, piece))| {
                    let full = part(piece.full);
                    div().h_full().w(relative(width)).when(i < last, |d| d.pr(px(2.))).child(
                        div().size_full().rounded(radius::PILL).bg(p.pressed).child(
                            h_flex().h_full().w(relative(full)).justify_end().rounded(radius::PILL).bg(p.accent)
                                // (where it grows, a brighter end)
                                .when(piece.live && full < 1., |d| d.child(div().h_full().w(px(3.)).rounded(radius::PILL).bg(p.text))),
                        ),
                    )
                }))
            }
            Shape::Map(cells) => {
                let (accent, count) = (p.accent, cells.len().max(1) as f32);
                bar.rounded(radius::PILL).overflow_hidden().bg(p.pressed).child(canvas(|_, _, _| (), move |b, (), window, _| {
                    let wide = b.size.width / count;
                    for (i, full) in cells.iter().enumerate().filter(|(_, f)| **f > 0.) {
                        // Half a pixel over the next one, so that no line shows between two.
                        let cell = Bounds::new(point(b.left() + wide * i as f32, b.top()), size(wide + px(0.5), b.size.height));
                        window.paint_quad(fill(cell, accent.opacity(0.2 + 0.8 * part(*full))));
                    }
                }).size_full())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stretches_fill_the_width() {
        let piece = |share| Piece { share, full: 0., live: false };
        assert_eq!(widths(&[piece(1.), piece(3.)]), [0.25, 0.75]);
        assert_eq!(widths(&[piece(0.), piece(0.)]), [0.5, 0.5]);
        assert!(widths(&[]).is_empty());
        assert_eq!(part(f32::NAN), 0.);
    }
}
