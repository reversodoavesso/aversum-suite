//! Keys to press in a grid, and the large figure they write.

use std::rc::Rc;

use gpui::{
    App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, transparent_black,
};
use rf_ui::{
    FluentBuilder as _, h_flex,
    tokens::{radius, space, typography},
    v_flex,
};

use crate::{ButtonKind, Palette, controls::pressable, press::Press};

pub struct PadKey {
    label: SharedString,
    name: SharedString,
    kind: ButtonKind,
    disabled: bool,
}

impl PadKey {
    pub fn new(label: impl Into<SharedString>) -> Self {
        let label = label.into();
        Self { name: label.clone(), label, kind: ButtonKind::Secondary, disabled: false }
    }

    /// How a screen reader says it, when the label is a sign.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = name.into();
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

type Press1 = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Rows of equal keys that share the room they are given.
#[derive(IntoElement)]
pub struct Keypad {
    id: SharedString,
    rows: Vec<Vec<PadKey>>,
    press: Option<Press1>,
}

impl Keypad {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), rows: Vec::new(), press: None }
    }

    pub fn row(mut self, keys: impl IntoIterator<Item = PadKey>) -> Self {
        self.rows.push(keys.into_iter().collect());
        self
    }

    /// Gets the place of the key, counted from 0 along the rows.
    pub fn on_press(mut self, press: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.press = Some(Rc::new(press));
        self
    }
}

impl RenderOnce for Keypad {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let mut at = 0;
        let (id, press) = (self.id, self.press);
        let rows: Vec<_> = self.rows.into_iter().map(|keys| {
            let mut keys: Vec<_> = keys.into_iter().map(|key| {
                let place = at;
                at += 1;
                let (fill, ink) = match key.kind {
                    ButtonKind::Primary => (p.primary, p.text),
                    ButtonKind::Secondary => (p.hover, p.text),
                    ButtonKind::Ghost => (transparent_black(), p.text_muted),
                    ButtonKind::Danger => (p.danger.opacity(0.14), p.danger),
                };
                let press = press.clone();
                typography::BODY.apply(pressable(ElementId::NamedInteger(id.clone(), place as u64), Role::Button, key.name, key.disabled, &p))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .justify_center()
                    .rounded(radius::SMALL)
                    .bg(fill)
                    .text_color(ink)
                    .child(key.label)
                    .when(key.disabled, |d| d.opacity(0.45))
                    .when(!key.disabled, |d| {
                        d.hover(|s| s.bg(p.selected))
                            .active(|s| s.bg(p.pressed))
                            .when_some(press, |d, press| d.on_press(move |_, window, cx| press(place, window, cx)))
                    })
            }).collect();
            // Numbers go from left to right in every language.
            if gpui::layout_rtl() {
                keys.reverse();
            }
            h_flex().flex_1().min_h(px(32.)).items_stretch().gap(space::XS).children(keys)
        }).collect();
        v_flex().id(id).size_full().role(Role::Group).gap(space::XS).children(rows)
    }
}

/// A figure that is what the window is about, such as a result or a time.
pub fn figure(text: impl Into<SharedString>) -> Div {
    typography::DISPLAY.apply(div()).whitespace_nowrap().child(text.into())
}
