//! Controls for forms and settings.

use std::{ops::RangeInclusive, rc::Rc};

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce, Role,
    SharedString, StatefulInteractiveElement, Styled, Toggled, Window, div, px, transparent_black,
};
use rf_ui::{
    FluentBuilder as _, Icon, IconName, h_flex,
    tokens::{BORDER, icon, radius, space, typography},
    tooltip, v_flex,
};

use crate::{
    Palette,
    controls::{CONTROL, pressable},
    press::Press,
};

type OnChange<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// One of several things that can be on together, or a consent. A setting that acts at once is a `Switch`.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    label: SharedString,
    on: bool,
    mixed: bool,
    disabled: bool,
    bare: bool,
    change: Option<OnChange<bool>>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self { id: id.into(), label: label.into(), on, mixed: false, disabled: false, bare: false, change: None }
    }

    /// Some of what it stands for is on. A click turns all of it on.
    pub fn mixed(mut self, mixed: bool) -> Self {
        self.mixed = mixed;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Only the box, for a row that already shows the text. Programs and screen readers still get it.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub fn on_change(mut self, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(change));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let marked = self.on || self.mixed;
        let next = self.mixed || !self.on;
        let state = if self.mixed { Toggled::Mixed } else if self.on { Toggled::True } else { Toggled::False };
        typography::BODY
            .apply(pressable(self.id, Role::CheckBox, self.label.clone(), self.disabled, &p))
            .aria_toggled(state)
            .min_h(CONTROL)
            .gap(space::SM)
            .rounded(radius::SMALL)
            .when(self.disabled, |d| d.opacity(0.45))
            .child(
                div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().rounded(radius::Corner(4.))
                    .border(BORDER)
                    .border_color(if marked { p.accent } else { p.text_faint })
                    .when(marked, |d| {
                        d.bg(p.accent).child(Icon::new(if self.mixed { IconName::Minus } else { IconName::Check }).size(icon::XS).text_color(p.on_accent))
                    }),
            )
            .when(!self.bare, |d| d.child(div().flex_1().min_w_0().child(self.label)))
            .when_some(self.change.filter(|_| !self.disabled), |d, f| d.on_press(move |_, window, cx| f(next, window, cx)))
    }
}

/// Choices that exclude each other and need a line each, with room for what they mean.
#[derive(IntoElement)]
pub struct RadioGroup {
    id: SharedString,
    label: SharedString,
    options: Vec<(SharedString, Option<SharedString>)>,
    selected: Option<usize>,
    select: Option<OnChange<usize>>,
}

impl RadioGroup {
    /// `label` is the accessible name.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, selected: Option<usize>) -> Self {
        Self { id: id.into(), label: label.into(), options: Vec::new(), selected, select: None }
    }

    pub fn option(mut self, title: impl Into<SharedString>) -> Self {
        self.options.push((title.into(), None));
        self
    }

    pub fn option_with(mut self, title: impl Into<SharedString>, about: impl Into<SharedString>) -> Self {
        self.options.push((title.into(), Some(about.into())));
        self
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }
}

impl RenderOnce for RadioGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, options, selected, select } = self;
        v_flex().id(id.clone()).role(Role::RadioGroup).aria_label(label).gap(space::XS).children(options.into_iter().enumerate().map(|(i, (title, about))| {
            let on = selected == Some(i);
            typography::BODY
                .apply(pressable((id.clone(), i).into(), Role::RadioButton, title.clone(), false, &p))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .when_some(about.clone(), |d, a| d.aria_description(a))
                .items_start()
                .py(space::XS)
                .gap(space::SM)
                .rounded(radius::SMALL)
                .child(
                    div().size(px(18.)).mt(px(2.)).flex_shrink_0().flex().items_center().justify_center().rounded(radius::PILL)
                        .border(BORDER)
                        .border_color(if on { p.accent } else { p.text_faint })
                        .when(on, |d| d.child(div().size(px(10.)).rounded(radius::PILL).bg(p.accent))),
                )
                .child(
                    v_flex().flex_1().min_w_0().child(title)
                        .children(about.map(|a| typography::CAPTION.apply(div()).text_color(p.text_muted).child(crate::prose(a)))),
                )
                .when_some(select.clone(), |d, f| d.on_press(move |_, window, cx| f(i, window, cx)))
        }))
    }
}

/// A whole number changed in steps, by its buttons, the wheel or the arrow keys.
#[derive(IntoElement)]
pub struct Stepper {
    id: ElementId,
    label: SharedString,
    value: i64,
    range: RangeInclusive<i64>,
    step: i64,
    unit: SharedString,
    change: Option<OnChange<i64>>,
}

impl Stepper {
    /// `label` is the accessible name.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, value: i64, range: RangeInclusive<i64>) -> Self {
        Self { id: id.into(), label: label.into(), value, range, step: 1, unit: SharedString::default(), change: None }
    }

    pub fn step(mut self, step: i64) -> Self {
        self.step = step.max(1);
        self
    }

    /// Shown after the number, such as " px".
    pub fn unit(mut self, unit: impl Into<SharedString>) -> Self {
        self.unit = unit.into();
        self
    }

    pub fn on_change(mut self, change: impl Fn(i64, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(change));
        self
    }
}

/// `by` steps from `value`, held inside `range`.
fn stepped(value: i64, by: i64, step: i64, range: &RangeInclusive<i64>) -> i64 {
    value.saturating_add(by.saturating_mul(step)).min(*range.end()).max(*range.start())
}

impl RenderOnce for Stepper {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, value, range, step, unit, change } = self;
        let (least, most) = (*range.start(), *range.end());
        let to = move |by| stepped(value, by, step, &range);
        let set = {
            let (to, change) = (to.clone(), change.clone());
            Rc::new(move |by: i64, window: &mut Window, cx: &mut App| {
                let next = to(by);
                if next != value && let Some(f) = &change {
                    f(next, window, cx);
                }
            })
        };
        // Screen readers and the keyboard use the control itself, so its buttons are for the pointer alone.
        let button = |name: &'static str, icon: IconName, by: i64| {
            let (set, able) = (set.clone(), to(by) != value);
            div().id(name).size(px(26.)).flex().items_center().justify_center().rounded(radius::SMALL)
                .child(Icon::new(icon).size(crate::tokens::icon::SM).text_color(if able { p.text_muted } else { p.text_faint }))
                .when(able, |d| d.hover(|s| s.bg(p.hover)).active(|s| s.bg(p.pressed)).on_click(move |_, window, cx| set(by, window, cx)))
        };
        let shown = format!("{value}{unit}");
        let (wheel, keys) = (set.clone(), set.clone());
        typography::BODY
            .apply(pressable(id, Role::SpinButton, label, false, &p))
            .aria_value(shown.clone())
            .aria_numeric_value(value as f64)
            .aria_min_numeric_value(least as f64)
            .aria_max_numeric_value(most as f64)
            .when_some(change.clone(), |d, f| d.on_number(move |v, window, cx| {
                let v = (v.round() as i64).min(most).max(least);
                if v != value {
                    f(v, window, cx);
                }
            }))
            .flex_shrink_0()
            .h(CONTROL)
            .px(px(2.))
            .rounded(radius::SMALL)
            .bg(p.hover)
            .child(button("less", IconName::Minus, -1))
            .child(div().min_w(px(44.)).px(space::XS).text_center().child(shown))
            .child(button("more", IconName::Plus, 1))
            .on_scroll(move |e, window, cx| {
                let y = f32::from(e.delta.pixel_delta(px(16.)).y);
                if y != 0. {
                    wheel(if y > 0. { 1 } else { -1 }, window, cx);
                }
            })
            .on_key_down(move |e, window, cx| {
                let by = match e.keystroke.key.as_str() {
                    "up" | "right" => 1,
                    "down" | "left" => -1,
                    "pageup" => 10,
                    "pagedown" => -10,
                    _ => return,
                };
                cx.stop_propagation();
                keys(by, window, cx);
            })
    }
}

/// A label over a control, with a hint or what is wrong under it.
#[derive(IntoElement)]
pub struct Field {
    label: SharedString,
    control: AnyElement,
    hint: Option<SharedString>,
    error: Option<SharedString>,
}

impl Field {
    pub fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self { label: label.into(), control: control.into_any_element(), hint: None, error: None }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Takes the place of the hint. Say how to put it right.
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }
}

impl RenderOnce for Field {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let wrong = self.error.is_some();
        v_flex()
            .w_full()
            .gap(space::XS)
            .child(typography::BODY.apply(div()).text_color(p.text_muted).child(self.label.clone()))
            .child(self.control)
            .children(self.error.or(self.hint).map(|t| {
                typography::CAPTION.apply(h_flex()).id(SharedString::from(format!("note-{}", self.label))).gap(space::XS)
                    .when(wrong, |d| d.role(Role::Alert).aria_label(t.clone()).child(Icon::new(IconName::CircleAlert).size(icon::XS).text_color(p.danger)))
                    .text_color(if wrong { p.danger } else { p.text_muted })
                    .child(div().min_w_0().flex_1().child(crate::prose(t)))
            }))
    }
}

/// A line of a settings page: what it is on the left, its control on the right.
#[derive(IntoElement)]
pub struct SettingRow {
    title: SharedString,
    about: Option<SharedString>,
    icon: Option<IconName>,
    control: AnyElement,
}

impl SettingRow {
    pub fn new(title: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self { title: title.into(), about: None, icon: None, control: control.into_any_element() }
    }

    pub fn about(mut self, about: impl Into<SharedString>) -> Self {
        self.about = Some(about.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        h_flex()
            .w_full()
            .min_h(CONTROL)
            .gap(space::MD)
            .children(self.icon.map(|n| Icon::new(n).size(icon::LG).text_color(p.text_muted)))
            .child(
                v_flex().flex_1().min_w_0().child(typography::BODY.apply(div()).child(self.title))
                    .children(self.about.map(|a| typography::CAPTION.apply(div()).text_color(p.text_muted).child(crate::prose(a)))),
            )
            .child(div().flex_shrink_0().max_w(gpui::relative(0.6)).child(self.control))
    }
}

/// Settings that belong together: a name, and the rows with a line between them. The rows are `SettingRow` or anything as wide.
pub fn setting_group(title: impl Into<SharedString>, rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let p = Palette::get(cx);
    let rows = rows.into_iter().enumerate().map(|(i, row)| {
        div().w_full().px(space::MD).py(space::SM).when(i > 0, |d| d.border_t(BORDER).border_color(p.border)).child(row)
    });
    v_flex()
        .w_full()
        .flex_shrink_0()
        .gap(space::XS)
        .child(crate::section_label(title, cx))
        .child(v_flex().w_full().rounded(radius::LARGE).border(BORDER).border_color(p.border).bg(p.pane).children(rows))
}

/// Goes somewhere: a page, a folder, another window. What changes something is a `Button`.
#[derive(IntoElement)]
pub struct Link {
    id: ElementId,
    label: SharedString,
    click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
}

impl Link {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), click: None }
    }

    pub fn on_click(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(click));
        self
    }
}

impl RenderOnce for Link {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        typography::BODY
            .apply(pressable(self.id, Role::Link, self.label.clone(), false, &p))
            .flex_shrink_0()
            .rounded(radius::Corner(4.))
            .cursor_pointer()
            .text_color(p.text)
            .underline()
            .hover(|s| s.opacity(0.76))
            .child(self.label)
            .when_some(self.click, |d, f| d.on_press(move |e, window, cx| f(e, window, cx)))
    }
}

/// Colours to choose from. Each one has a name, so the choice is not by sight alone.
#[derive(IntoElement)]
pub struct Swatches {
    id: SharedString,
    label: SharedString,
    colors: Vec<(Hsla, SharedString)>,
    selected: Option<usize>,
    select: Option<OnChange<usize>>,
}

impl Swatches {
    /// `label` is the accessible name of the group.
    pub fn new(
        id: impl Into<SharedString>, label: impl Into<SharedString>, colors: impl IntoIterator<Item = (Hsla, impl Into<SharedString>)>,
        selected: Option<usize>,
    ) -> Self {
        Self { id: id.into(), label: label.into(), colors: colors.into_iter().map(|(c, n)| (c, n.into())).collect(), selected, select: None }
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }
}

impl RenderOnce for Swatches {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, colors, selected, select } = self;
        h_flex().id(id.clone()).role(Role::RadioGroup).aria_label(label).flex_wrap().gap(space::XS).children(colors.into_iter().enumerate().map(|(i, (color, name))| {
            let on = selected == Some(i);
            pressable((id.clone(), i).into(), Role::RadioButton, name.clone(), false, &p)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .size(px(28.))
                .justify_center()
                .rounded(radius::PILL)
                .border_color(if on { p.text } else { transparent_black() })
                .child(
                    div().size(px(20.)).flex().items_center().justify_center().rounded(radius::PILL).bg(color)
                        .when(on, |d| d.child(Icon::new(IconName::Check).size(icon::SM).text_color(crate::palette::ink_on(color)))),
                )
                .tooltip(move |_, cx| tooltip::text(name.clone(), cx))
                .when_some(select.clone(), |d, f| d.on_press(move |_, window, cx| f(i, window, cx)))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::stepped;

    #[test]
    fn a_step_never_leaves_the_range() {
        assert_eq!(stepped(5, 1, 2, &(0..=10)), 7);
        assert_eq!((stepped(9, 1, 5, &(0..=10)), stepped(1, -1, 5, &(0..=10))), (10, 0));
        // A value from outside comes back in, whichever way it goes.
        assert_eq!((stepped(50, 1, 1, &(0..=10)), stepped(-50, -1, 1, &(0..=10))), (10, 0));
        assert_eq!(stepped(i64::MAX, 10, i64::MAX, &(0..=i64::MAX)), i64::MAX);
    }
}
