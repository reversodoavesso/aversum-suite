//! The part of a picture to keep, marked by dragging.

use std::rc::Rc;

use gpui::{
    App, CursorStyle, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, anchored, black, deferred, div, px, relative, white,
};
use rf_ui::FluentBuilder as _;

/// Left, top, right and bottom, as shares of the picture.
pub type CropPart = [f32; 4];

/// The whole picture.
pub const WHOLE: CropPart = [0., 0., 1., 1.];

/// Which edges a grip moves: -1 the first one, 1 the last one, 0 neither. Both at 0 move the whole part.
type Grip = (i8, i8);

const GRIPS: [Grip; 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];
/// How large a grip is to the pointer.
const REACH: Pixels = px(18.);
/// The least that can be kept, on screen.
const LEAST: f32 = 24.;

type On = Rc<dyn Fn(CropPart, &mut Window, &mut App)>;

/// Lies over a picture: give it a parent of exactly the picture's size, with a position. Arrows move the part, with Shift its last corner.
#[derive(IntoElement)]
pub struct CropBox {
    id: ElementId,
    label: SharedString,
    part: CropPart,
    size: (f32, f32),
    change: Option<On>,
}

impl CropBox {
    /// `size` is the picture's on screen.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, part: CropPart, size: (f32, f32)) -> Self {
        Self { id: id.into(), label: label.into(), part, size: (size.0.max(1.), size.1.max(1.)), change: None }
    }

    pub fn on_change(mut self, change: impl Fn(CropPart, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(change));
        self
    }
}

/// `part` after a grip went `by`, never outside the picture nor smaller than `least`.
fn pulled(part: CropPart, grip: Grip, by: (f32, f32), least: (f32, f32)) -> CropPart {
    let one = |from: f32, to: f32, side: i8, by: f32, least: f32| {
        let least = least.min(1.);
        match side {
            -1 => ((from + by).min(to - least).max(0.), to),
            1 => (from, (to + by).max(from + least).min(1.)),
            _ if grip == (0, 0) => {
                let by = by.clamp(-from, 1. - to);
                (from + by, to + by)
            }
            _ => (from, to),
        }
    };
    let (left, right) = one(part[0], part[2], grip.0, by.0, least.0);
    let (top, bottom) = one(part[1], part[3], grip.1, by.1, least.1);
    [left, top, right, bottom]
}

fn cursor(grip: Grip) -> CursorStyle {
    match grip {
        (0, 0) => CursorStyle::ClosedHand,
        (_, 0) => CursorStyle::ResizeLeftRight,
        (0, _) => CursorStyle::ResizeUpDown,
        (x, y) if x == y => CursorStyle::ResizeUpLeftDownRight,
        _ => CursorStyle::ResizeUpRightDownLeft,
    }
}

impl RenderOnce for CropBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, label, part, size, change } = self;
        // The grip, and where the pointer and the part were when the drag began.
        let drag = window.use_keyed_state((id.clone(), "drag"), cx, |_, _| None::<(Grip, Point<Pixels>, CropPart)>);
        let least = (LEAST / size.0, LEAST / size.1);
        let set: On = Rc::new(move |to, window, cx| {
            if to != part && let Some(f) = &change {
                f(to, window, cx);
            }
        });
        let [left, top, right, bottom] = part;
        // A picture has any colour, so these are the same in both modes.
        let dark = |x: f32, y: f32, w: f32, h: f32| div().absolute().left(relative(x)).top(relative(y)).w(relative(w)).h(relative(h)).bg(black().opacity(0.55));
        let line = || div().absolute().bg(white().opacity(0.35));
        let grips = GRIPS.map(|grip| {
            let start = drag.clone();
            let at = |side: i8| relative([0., 0.5, 1.][(side + 1) as usize]);
            let corner = grip.0 != 0 && grip.1 != 0;
            // An edge is held anywhere along it, a corner only at its end.
            let held = div().absolute().cursor(cursor(grip)).on_mouse_down(MouseButton::Left, move |e, _, cx| {
                cx.stop_propagation();
                start.update(cx, |d, cx| {
                    *d = Some((grip, e.position, part));
                    cx.notify();
                });
            });
            let held = match grip {
                (_, 0) => held.left(at(grip.0)).ml(-REACH / 2.).top_0().bottom_0().w(REACH),
                (0, _) => held.top(at(grip.1)).mt(-REACH / 2.).left_0().right_0().h(REACH),
                _ => held.left(at(grip.0)).top(at(grip.1)).ml(-REACH / 2.).mt(-REACH / 2.).size(REACH),
            };
            held.flex().items_center().justify_center().when(corner, |d| d.child(div().size(px(10.)).rounded_full().bg(white()).shadow_md()))
        });
        let (start, stop, moves, keys) = (drag.clone(), drag.clone(), set.clone(), set);
        let frame = div().id(id).absolute().left(relative(left)).top(relative(top)).w(relative(right - left)).h(relative(bottom - top))
            .role(Role::Group).aria_label(label).tab_index(0).border_1().border_color(white()).cursor(CursorStyle::OpenHand)
            .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                cx.stop_propagation();
                start.update(cx, |d, cx| {
                    *d = Some(((0, 0), e.position, part));
                    cx.notify();
                });
            })
            .on_key_down(move |e, window, cx| {
                let by = match e.keystroke.key.as_str() {
                    "left" => (-0.01, 0.),
                    "right" => (0.01, 0.),
                    "up" => (0., -0.01),
                    "down" => (0., 0.01),
                    _ => return,
                };
                cx.stop_propagation();
                keys(pulled(part, if e.keystroke.modifiers.shift { (1, 1) } else { (0, 0) }, by, least), window, cx);
            })
            // Thirds, to compose with.
            .children([1. / 3., 2. / 3.].map(|at| line().left(relative(at)).top_0().bottom_0().w(px(1.))))
            .children([1. / 3., 2. / 3.].map(|at| line().top(relative(at)).left_0().right_0().h(px(1.))))
            .children(grips);
        let view = window.viewport_size();
        // While it moves, the pointer belongs to it wherever it goes.
        let sheet = (*drag.read(cx)).map(|(grip, from, was)| {
            let end = stop.clone();
            deferred(anchored().position(Point::default()).child(
                div().w(view.width).h(view.height).occlude().cursor(cursor(grip))
                    .on_mouse_move(move |e, window, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            let by = (f32::from(e.position.x - from.x) / size.0, f32::from(e.position.y - from.y) / size.1);
                            moves(pulled(was, grip, by, least), window, cx);
                        } else {
                            // Let go outside the window.
                            end.update(cx, |d, cx| {
                                *d = None;
                                cx.notify();
                            });
                        }
                    })
                    .on_mouse_up(MouseButton::Left, move |_, _, cx| stop.update(cx, |d, cx| {
                        *d = None;
                        cx.notify();
                    })),
            )).with_priority(4)
        });
        div().absolute().inset_0()
            .children([dark(0., 0., 1., top), dark(0., bottom, 1., 1. - bottom), dark(0., top, left, bottom - top), dark(right, top, 1. - right, bottom - top)])
            .child(frame)
            .children(sheet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_stays_in_its_picture() {
        let (part, least) = ([0.25, 0.25, 0.75, 0.75], (0.125, 0.125));
        assert_eq!(pulled(part, (0, 0), (0.5, -0.125), least), [0.5, 0.125, 1., 0.625]);
        assert_eq!(pulled(part, (-1, -1), (-1., 0.125), least), [0., 0.375, 0.75, 0.75]);
        assert_eq!(pulled(part, (1, 0), (-1., 1.), least), [0.25, 0.25, 0.375, 0.75]);
        assert_eq!(pulled(part, (0, 1), (0., 1.), least), [0.25, 0.25, 0.75, 1.]);
        // On a tiny picture nothing can be cut off.
        assert_eq!(pulled(WHOLE, (1, 1), (-0.5, -0.5), (3., 3.)), WHOLE);
    }
}
