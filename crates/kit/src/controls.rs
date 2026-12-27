//! Controls hold no state of their own: the view passes the current value and
//! handles the change. Each one works with the keyboard and names itself to screen readers.

use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext, ClickEvent, Div, ElementId, Entity, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, RenderOnce, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Toggled, Window, div, px, relative, transparent_black,
};
use rf_ui::{
    FluentBuilder as _, Icon, IconName, Theme, h_flex,
    input::{Input, InputState},
    motion::fade,
    tokens::{BORDER, icon, motion, radius, space, typography},
    tooltip, v_flex,
};

use crate::{Palette, layout::from_start, press::Press};

pub(crate) const CONTROL: Pixels = px(32.);
const TALL_ROW: Pixels = px(48.);

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Shared by every pressable control: keyboard stop, focus ring and disabled state.
/// The border is always there, so focus never moves the content. Its id is also its name for programs that drive the
/// window (UIA's AutomationId), so keep ids stable.
pub(crate) fn pressable(id: ElementId, role: Role, name: SharedString, disabled: bool, p: &Palette) -> Stateful<Div> {
    let ring = p.accent;
    let name_for_programs = id.to_string();
    h_flex()
        .id(id)
        .accessibility_id(name_for_programs)
        .role(role)
        .aria_label(name)
        .aria_disabled(disabled)
        .border(BORDER)
        .border_color(transparent_black())
        .when(!disabled, |d| d.tab_index(0).focus_visible(move |s| s.border_color(ring)))
}

/// A button's click, which also opens and closes what the button opens.
fn pressed(d: Stateful<Div>, expanded: Option<bool>, click: Click) -> Stateful<Div> {
    let click = std::rc::Rc::new(click);
    let open = click.clone();
    d.on_press(move |e, window, cx| click(e, window, cx))
        .when(expanded.is_some(), |d| d.on_expand(move |window, cx| open(&ClickEvent::default(), window, cx)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    /// The one main action of a view.
    Primary,
    #[default]
    Secondary,
    /// No fill until hovered.
    Ghost,
    Danger,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    kind: ButtonKind,
    icon: Option<IconName>,
    compact: bool,
    disabled: bool,
    by_hand: bool,
    expanded: Option<bool>,
    click: Option<Click>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), kind: ButtonKind::default(), icon: None, compact: false, disabled: false, by_hand: false, expanded: None, click: None }
    }

    /// Only a person can press it: see [`crate::hand`]. For a yes that a program must not give in the user's place.
    pub fn by_hand(mut self) -> Self {
        self.by_hand = true;
        self
    }

    /// Small and without a fill, for a status bar.
    pub fn compact(mut self) -> Self {
        (self.compact, self.kind) = (true, ButtonKind::Ghost);
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// It opens something, which is open or not.
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    pub fn on_click(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Box::new(click));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let (fill, ink) = match self.kind {
            ButtonKind::Primary => (p.primary, p.text),
            ButtonKind::Secondary => (p.selected, p.text),
            ButtonKind::Ghost => (transparent_black(), p.text),
            ButtonKind::Danger => (p.danger.opacity(0.14), p.danger),
        };
        let filled = self.kind != ButtonKind::Ghost;
        let (type_, height, side) = if self.compact { (typography::CAPTION, px(22.), space::SM) } else { (typography::BODY, CONTROL, space::MD) };
        type_
            .apply(pressable(self.id, Role::Button, self.label.clone(), self.disabled, &p))
            .when_some(self.expanded, |d, open| d.aria_expanded(open))
            .h(height)
            .flex_shrink_0()
            .justify_center()
            .gap(space::BADGE_X)
            .px(side)
            .rounded(radius::SMALL)
            .bg(fill)
            .text_color(ink)
            .whitespace_nowrap()
            .children(self.icon.map(|name| Icon::new(name).size(icon::MD)))
            .child(self.label)
            .when(self.disabled, |d| d.opacity(0.45))
            .when(!self.disabled, |d| {
                d.hover(|s| if filled { s.opacity(0.88) } else { s.bg(p.hover) })
                    .active(|s| if filled { s.opacity(0.76) } else { s.bg(p.pressed) })
                    .when_some(self.click, |d, click| {
                        if self.by_hand {
                            // Left out, the press of a program would be turned into a click.
                            d.on_order(gpui::accesskit::Action::Click, |_, _| {})
                                .on_order(gpui::accesskit::Action::Focus, |_, _| {})
                                .on_click(move |e, window, cx| if crate::hand::pressed() { click(e, window, cx) })
                        } else {
                            pressed(d, self.expanded, click)
                        }
                    })
            })
    }
}

/// A square button. Its label is the tooltip and the accessible name.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconName,
    label: SharedString,
    selected: bool,
    disabled: bool,
    expanded: Option<bool>,
    click: Option<Click>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, icon: IconName, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), icon, label: label.into(), selected: false, disabled: false, expanded: None, click: None }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// It opens something, which is open or not.
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    pub fn on_click(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Box::new(click));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let ink = if self.disabled { p.text_faint } else if self.selected { p.accent } else { p.text_muted };
        let label = self.label.clone();
        pressable(self.id, Role::Button, self.label, self.disabled, &p)
            .when_some(self.expanded, |d, open| d.aria_expanded(open))
            .size(CONTROL)
            .flex_shrink_0()
            .justify_center()
            .rounded(radius::SMALL)
            .when(self.selected || self.expanded == Some(true), |d| d.bg(p.selected))
            .child(Icon::new(self.icon).size(icon::MD).text_color(ink))
            .tooltip(move |_, cx| tooltip::text(label.clone(), cx))
            .when(!self.disabled, |d| {
                d.hover(|s| s.bg(p.hover))
                    .active(|s| s.bg(p.pressed))
                    .when_some(self.click, |d, click| pressed(d, self.expanded, click))
            })
    }
}

/// One line of a list or sidebar, or two with a subtitle.
#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
    checked: Option<bool>,
    selected: bool,
    disabled: bool,
    depth: usize,
    branch: Option<bool>,
    toggle: Option<std::rc::Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    click: Option<Click>,
    menu: Option<std::rc::Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl ListRow {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(), title: title.into(), subtitle: None, leading: None, trailing: None, checked: None, selected: false,
            disabled: false, depth: 0, branch: None, toggle: None, click: None, menu: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Its level in a tree. `open` is whether what is under it shows, or none when nothing can be.
    pub fn branch(mut self, depth: usize, open: Option<bool>) -> Self {
        (self.depth, self.branch) = (depth, open);
        self
    }

    /// The arrow of a branch was clicked, or the right or left key pressed on it.
    pub fn on_toggle(mut self, toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.toggle = Some(std::rc::Rc::new(toggle));
        self
    }

    pub fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        self.subtitle = Some(text.into());
        self
    }

    pub fn icon(self, name: IconName) -> Self {
        self.leading(Icon::new(name).size(icon::LG))
    }

    pub fn leading(mut self, item: impl IntoElement) -> Self {
        self.leading = Some(item.into_any_element());
        self
    }

    pub fn trailing(mut self, item: impl IntoElement) -> Self {
        self.trailing = Some(item.into_any_element());
        self
    }

    /// A choice in a menu that is on or off. A mark at its end shows it.
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The right button, the menu key or Shift+F10, for a menu that is not ours to draw. `ContextMenu` draws one.
    pub fn on_menu(mut self, open: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.menu = Some(std::rc::Rc::new(open));
        self
    }

    pub fn on_click(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Box::new(click));
        self
    }
}

impl RenderOnce for ListRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let height = if self.subtitle.is_some() { TALL_ROW } else { CONTROL };
        let tree = self.toggle.is_some() || self.depth > 0 || self.branch.is_some();
        let (keys, press, branch) = (self.toggle.clone(), self.toggle, self.branch);
        pressable(self.id, if tree { Role::TreeItem } else { Role::ListBoxOption }, self.title.clone(), self.disabled, &p)
            .when_some(self.checked, |d, on| d.aria_toggled(if on { Toggled::True } else { Toggled::False }))
            .aria_selected(self.selected)
            .when(tree, |d| d.aria_level(self.depth + 1))
            .when_some(branch, |d, open| d.aria_expanded(open))
            .when(self.disabled, |d| d.opacity(0.45))
            .relative()
            .w_full()
            .h(height)
            .flex_shrink_0()
            .gap(space::SM)
            .px(space::MD)
            .rounded(radius::SMALL)
            .text_color(if self.selected { p.text } else { p.text_muted })
            .when(!self.disabled, |d| d.hover(|s| s.bg(if self.selected { p.selected } else { p.hover })).active(|s| s.bg(p.pressed)))
            .when(self.selected, |d| {
                d.bg(p.selected).child(
                    from_start(div(), px(0.)).absolute().top(relative(0.28)).h(relative(0.44)).w(px(3.)).rounded(radius::PILL).bg(p.accent),
                )
            })
            .when(tree, |d| {
                let arrow = branch.map(|open| {
                    Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(icon::SM).text_color(p.text_muted)
                });
                d.pl(px(4. + 16. * self.depth as f32)).child(
                    div().id("arrow").size(px(20.)).flex_shrink_0().flex().items_center().justify_center().children(arrow)
                        .when_some(press.zip(branch), |d, (f, open)| d.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            f(!open, window, cx);
                        })),
                )
            })
            .when_some(keys.clone().zip(branch).filter(|_| !self.disabled), |d, (f, open)| d.on_expand(move |window, cx| f(!open, window, cx)))
            .when_some(keys.zip(branch), |d, (f, open)| d.on_key_down(move |e, window, cx| {
                if crate::layout::onward(&e.keystroke.key) == if open { "left" } else { "right" } {
                    cx.stop_propagation();
                    f(!open, window, cx);
                }
            }))
            .children(self.leading)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(typography::BODY.apply(div()).truncate().text_color(p.text).child(self.title))
                    .children(self.subtitle.map(|text| {
                        typography::CAPTION.apply(div()).truncate().text_color(p.text_muted).child(text)
                    })),
            )
            .when(self.checked == Some(true), |d| d.child(Icon::new(IconName::Check).size(icon::MD).text_color(p.text)))
            .children(self.trailing)
            .when_some(self.menu.filter(|_| !self.disabled), |d, open| {
                let key = open.clone();
                d.on_mouse_up(gpui::MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    open(window, cx);
                })
                .on_key_down(move |e, window, cx| {
                    let k = &e.keystroke;
                    if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                        cx.stop_propagation();
                        key(window, cx);
                    }
                })
            })
            .when_some(self.click.filter(|_| !self.disabled), |d, click| d.on_press(click))
    }
}

/// An on/off setting that takes effect at once.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    label: SharedString,
    on: bool,
    disabled: bool,
    bare: bool,
    change: Option<Box<dyn Fn(bool, &mut Window, &mut App)>>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self { id: id.into(), label: label.into(), on, disabled: false, bare: false, change: None }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Only the switch, for a row that already shows the text. Programs and screen readers still get it.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub fn on_change(mut self, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Box::new(change));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let on = self.on;
        let animate = (cx.global::<Theme>().animations)();
        let slide = window.use_keyed_state(self.id.clone(), cx, |_, _| (on, None::<Instant>));
        if slide.read(cx).0 != on {
            slide.update(cx, |s, _| *s = (on, Some(Instant::now())));
        }
        let (from, to) = if on { (0., 1.) } else { (1., 0.) };
        let at = match slide.read(cx).1 {
            Some(start) if animate && start.elapsed() < motion::QUICK => {
                window.request_animation_frame();
                fade(from, to, start.elapsed(), motion::QUICK, true)
            }
            _ => to,
        };
        let track = if on { p.accent } else { p.pressed };
        let knob = if on { p.on_accent } else { p.text_muted };
        typography::BODY
            .apply(pressable(self.id, Role::Switch, self.label.clone(), self.disabled, &p))
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .when(self.disabled, |d| d.opacity(0.45))
            .min_h(CONTROL)
            .gap(space::MD)
            .rounded(radius::SMALL)
            .when(!self.bare, |d| d.child(div().flex_1().min_w_0().child(self.label)))
            .child(
                div().relative().flex_shrink_0().w(px(38.)).h(px(20.)).rounded(radius::PILL).bg(track).child(
                    from_start(div(), px(4.) + px(18.) * at).absolute().top(px(4.)).size(px(12.)).rounded(radius::PILL).bg(knob),
                ),
            )
            .when_some(self.change.filter(|_| !self.disabled), |d, change| d.on_press(move |_, window, cx| change(!on, window, cx)))
    }
}

/// Two to five choices that exclude each other.
#[derive(IntoElement)]
pub struct Segmented {
    id: SharedString,
    options: Vec<SharedString>,
    selected: usize,
    disabled: bool,
    select: Option<std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>>,
}

impl Segmented {
    pub fn new(
        id: impl Into<SharedString>, options: impl IntoIterator<Item = impl Into<SharedString>>, selected: usize,
    ) -> Self {
        Self { id: id.into(), options: options.into_iter().map(Into::into).collect(), selected, disabled: false, select: None }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(std::rc::Rc::new(select));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, options, selected, disabled, select } = self;
        let select = select.filter(|_| !disabled);
        h_flex().id(id.clone()).role(Role::RadioGroup).flex_shrink_0().p(px(2.)).gap(px(2.)).rounded(radius::MEDIUM).bg(p.hover).when(disabled, |d| d.opacity(0.45)).children(
            options.into_iter().enumerate().map(move |(i, label)| {
                let on = i == selected;
                let select = select.clone();
                typography::BODY
                    .apply(pressable((id.clone(), i).into(), Role::RadioButton, label.clone(), disabled, &p))
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .h(px(28.))
                    .px(space::MD)
                    .rounded(radius::SMALL)
                    .text_color(if on { p.text } else { p.text_muted })
                    .when(on, |d| d.bg(p.selected))
                    .when(!on && !disabled, |d| d.hover(|s| s.bg(p.hover)))
                    .child(label)
                    .when_some(select, |d, select| d.on_press(move |_, window, cx| select(i, window, cx)))
            }),
        )
    }
}

/// A few things of which any number can be on, in little room: days of the week, filters. For ones that need a line each, use `Checkbox`.
#[derive(IntoElement)]
pub struct Chips {
    id: SharedString,
    label: SharedString,
    options: Vec<(SharedString, bool)>,
    toggle: Option<std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>>,
}

impl Chips {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, options: impl IntoIterator<Item = (impl Into<SharedString>, bool)>) -> Self {
        Self { id: id.into(), label: label.into(), options: options.into_iter().map(|(l, on)| (l.into(), on)).collect(), toggle: None }
    }

    /// The one to turn on, or off when it is on.
    pub fn on_toggle(mut self, toggle: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.toggle = Some(std::rc::Rc::new(toggle));
        self
    }
}

impl RenderOnce for Chips {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, options, toggle } = self;
        h_flex().id(id.clone()).role(Role::Group).aria_label(label).flex_wrap().gap(space::XS).children(options.into_iter().enumerate().map(move |(i, (label, on))| {
            typography::BODY
                .apply(pressable((id.clone(), i).into(), Role::CheckBox, label.clone(), false, &p))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .h(px(30.))
                .px(space::MD)
                .rounded(radius::SMALL)
                .border_1()
                .border_color(if on { p.accent } else { p.border })
                .text_color(if on { p.text } else { p.text_muted })
                .bg(if on { p.selected } else { transparent_black() })
                .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                .child(label)
                .when_some(toggle.clone(), |d, toggle| d.on_press(move |_, window, cx| toggle(i, window, cx)))
        }))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

impl Tone {
    pub(crate) fn ink(self, p: &Palette) -> Hsla {
        match self {
            Self::Neutral => p.text_muted,
            Self::Accent => p.accent,
            Self::Success => p.success,
            Self::Warning => p.warning,
            Self::Danger => p.danger,
        }
    }

    /// Its icon, so that the tone is not told by colour alone.
    pub(crate) fn mark(self, p: &Palette) -> Icon {
        let name = match self {
            Self::Neutral | Self::Accent => IconName::Info,
            Self::Success => IconName::CircleCheck,
            Self::Warning => IconName::TriangleAlert,
            Self::Danger => IconName::CircleAlert,
        };
        Icon::new(name).size(icon::MD).text_color(self.ink(p))
    }
}

/// A short status. Say it in words: colour alone does not reach everyone.
#[derive(IntoElement)]
pub struct Badge {
    label: SharedString,
    tone: Tone,
}

impl Badge {
    pub fn new(label: impl Into<SharedString>, tone: Tone) -> Self {
        Self { label: label.into(), tone }
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = self.tone.ink(&Palette::get(cx));
        typography::CAPTION
            .apply(div())
            .flex_shrink_0()
            .px(space::SM)
            .py(space::XXS)
            .rounded(radius::PILL)
            .bg(ink.opacity(0.12))
            .text_color(ink)
            .whitespace_nowrap()
            .child(self.label)
    }
}

/// A value from 0 to 1, set by pointer, wheel or arrow keys.
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    label: SharedString,
    value: f32,
    disabled: bool,
    change: Option<std::rc::Rc<dyn Fn(f32, &mut Window, &mut App)>>,
}

impl Slider {
    /// `label` is the accessible name.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, value: f32) -> Self {
        Self { id: id.into(), label: label.into(), value: unit(value), disabled: false, change: None }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, change: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(std::rc::Rc::new(change));
        self
    }
}

/// Out of range is clamped and NaN counts as zero.
fn unit(value: f32) -> f32 {
    if value.is_nan() { 0. } else { value.clamp(0., 1.) }
}

const KNOB: f32 = 14.;

/// The knob's centre travels the track less one knob, so it never hangs over an end. The least is where reading starts.
fn slider_value(x: f32, left: f32, width: f32, rtl: bool) -> f32 {
    let at = unit((x - left - KNOB / 2.) / (width - KNOB).max(1.));
    if rtl { 1. - at } else { at }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, value, disabled, change } = self;
        let change = change.filter(|_| !disabled);
        let rtl = gpui::layout_rtl();
        // The track's place on screen, known once it is drawn.
        let track = window.use_keyed_state(id.clone(), cx, |_, _| std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default())));
        let track: std::rc::Rc<std::cell::Cell<gpui::Bounds<Pixels>>> = track.read(cx).clone();
        let (seen, press, drag) = (track.clone(), track.clone(), track);
        let at = move |x: Pixels, b: gpui::Bounds<Pixels>| slider_value(f32::from(x), f32::from(b.origin.x), f32::from(b.size.width), rtl);
        let (on_press, on_drag, on_key, on_wheel) = (change.clone(), change.clone(), change.clone(), change.clone());
        pressable(id, Role::Slider, label, disabled, &p)
            .aria_numeric_value(f64::from(value))
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(1.)
            .when_some(change, |d, f| d.on_number(move |v, window, cx| f(unit(v as f32), window, cx)))
            .when(disabled, |d| d.opacity(0.45))
            .relative()
            .w_full()
            .h(px(24.))
            .rounded(radius::SMALL)
            .child(gpui::canvas(move |b, _, _| seen.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(
                div().w_full().h(px(4.)).rounded(radius::PILL).bg(p.pressed)
                    .child(div().h_full().w(relative(value)).rounded(radius::PILL).bg(p.accent)),
            )
            .child(
                div().absolute().map(|d| if rtl { d.right_0().left(px(KNOB)) } else { d.left_0().right(px(KNOB)) }).top(px(4.)).h(px(KNOB)).child(
                    from_start(div(), relative(value)).absolute().size(px(KNOB)).rounded(radius::PILL).bg(p.accent),
                ),
            )
            .on_mouse_down(gpui::MouseButton::Left, move |e, window, cx| {
                if let Some(f) = &on_press { f(at(e.position.x, press.get()), window, cx) }
            })
            .on_mouse_move(move |e, window, cx| {
                if e.pressed_button == Some(gpui::MouseButton::Left)
                    && let Some(f) = &on_drag
                {
                    f(at(e.position.x, drag.get()), window, cx)
                }
            })
            .on_scroll(move |e, window, cx| {
                let y = f32::from(e.delta.pixel_delta(px(16.)).y);
                if y != 0. && let Some(f) = &on_wheel { f(unit(value + 0.02 * y.signum()), window, cx) }
            })
            .on_key_down(move |e, window, cx| {
                let next = match e.keystroke.key.as_str() {
                    "left" if rtl => value + 0.05,
                    "right" if rtl => value - 0.05,
                    "left" | "down" => value - 0.05,
                    "right" | "up" => value + 0.05,
                    "home" => 0.,
                    "end" => 1.,
                    _ => return,
                };
                if let Some(f) = &on_key { f(unit(next), window, cx) }
            })
    }
}

/// A bar for work whose length is known, from 0 to 1.
#[derive(IntoElement)]
pub struct Progress {
    id: ElementId,
    label: SharedString,
    /// None while its length is not known.
    value: Option<f32>,
}

impl Progress {
    /// `label` says what is measured, to programs and screen readers. Values out of range are clamped and NaN counts as zero.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, value: f32) -> Self {
        Self { id: id.into(), label: label.into(), value: Some(if value.is_nan() { 0. } else { value.clamp(0., 1.) }) }
    }

    /// Something goes on and nobody knows for how long. A stripe goes along the bar, and stands still with animations off.
    pub fn busy(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), value: None }
    }
}

impl RenderOnce for Progress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let bar = div().id(self.id).role(Role::ProgressIndicator).aria_label(self.label).w_full().h(px(4.)).rounded(radius::PILL).bg(p.pressed);
        match self.value {
            Some(value) => bar.aria_numeric_value(f64::from(value)).aria_max_numeric_value(1.)
                .child(div().h_full().w(relative(value)).rounded(radius::PILL).bg(p.accent)),
            None => {
                let at = crate::layout::beat(window, cx).map_or(0.35, |t| (t / 1.4).fract() * 1.3 - 0.3);
                bar.relative().overflow_hidden().child(from_start(div(), relative(at)).absolute().top_0().h_full().w(relative(0.3)).rounded(radius::PILL).bg(p.accent.opacity(0.7)))
            }
        }
    }
}

pub fn section_label(text: impl Into<SharedString>, cx: &App) -> Div {
    typography::CAPTION
        .apply(div())
        .px(space::MD)
        .py(space::XS)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Palette::get(cx).text_muted)
        .child(text.into())
}

pub fn key_cap(key: impl Into<SharedString>, cx: &App) -> Div {
    let p = Palette::get(cx);
    typography::CAPTION
        .apply(div())
        .flex_shrink_0()
        .px(space::BADGE_X)
        .rounded(px(4.))
        .bg(p.key)
        .text_color(p.text_muted)
        .child(key.into())
}

/// What a key does, for a footer.
pub fn key_hint(action: impl Into<SharedString>, key: impl Into<SharedString>, cx: &App) -> Div {
    typography::CAPTION
        .apply(h_flex())
        .flex_shrink_0()
        .gap(space::SM)
        .text_color(Palette::get(cx).text_muted)
        .child(action.into())
        .child(key_cap(key, cx))
}

/// Groups related content. Do not nest cards.
pub fn card(cx: &App) -> Div {
    let p = Palette::get(cx);
    v_flex().p(space::LG).gap(space::MD).rounded(radius::LARGE).border(BORDER).border_color(p.border).bg(p.pane)
}

pub fn divider(cx: &App) -> Div {
    div().w_full().h(BORDER).flex_shrink_0().bg(Palette::get(cx).border)
}

/// Shown where content would be. Say what happened and what to do next.
pub fn empty_state(name: IconName, title: impl Into<SharedString>, next: impl Into<SharedString>, cx: &App) -> Div {
    let p = Palette::get(cx);
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(space::SM)
        .child(Icon::new(name).size(px(32.)).text_color(p.text_faint))
        .child(typography::LABEL.apply(div()).child(title.into()))
        .child(typography::BODY.apply(div()).text_color(p.text_muted).child(crate::prose(next)))
}

/// Turn a `cx.listener` into a callback of a control that passes its value, such as a switch.
pub fn adapt<T: 'static>(
    listener: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> impl Fn(T, &mut Window, &mut App) + 'static {
    move |value, window, cx| listener(&value, window, cx)
}

/// Create a field's state once, in the view's constructor.
pub fn text_field(placeholder: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        state.set_context_menu_enabled(false);
        state
    })
}

/// A text box of `rows` lines that scrolls. Its state needs `InputState::rows`.
pub fn text_area(state: &Entity<InputState>) -> rf_ui::input::Textarea {
    fn no_menu(_: &Entity<InputState>, _: Point<Pixels>, _: &mut Window, _: &mut App) {}
    rf_ui::input::Textarea::dialog(state, no_menu, transparent_black(), Some(transparent_black()))
}

/// A line of text. For one with a label and an error, put it in a `Field`.
pub fn text_input(state: &Entity<InputState>, cx: &App) -> Input {
    fn no_menu(_: &Entity<InputState>, _: Point<Pixels>, _: &mut Window, _: &mut App) {}
    Input::new(state, no_menu).filled(CONTROL, Palette::get(cx).hover)
}

/// `clear` names the button that empties the field.
pub fn search_field(state: &Entity<InputState>, clear: &'static str, cx: &App) -> Input {
    fn no_menu(_: &Entity<InputState>, _: Point<Pixels>, _: &mut Window, _: &mut App) {}
    let p = Palette::get(cx);
    Input::new(state, no_menu)
        .filled(CONTROL, p.hover)
        .prefix(Icon::new(IconName::Search).size(icon::MD).text_color(p.text_muted))
        .clear_button(clear)
}

/// A field whose text stays hidden. Make its state with `InputState::masked`.
pub fn password_field(state: &Entity<InputState>, cx: &App) -> Input {
    text_input(state, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_never_leaves_its_track() {
        for (given, shown) in [(-1., 0.), (0.4, 0.4), (7., 1.), (f32::NAN, 0.)] {
            assert_eq!(Progress::new("p", "", given).value, Some(shown));
        }
    }

    #[test]
    fn each_tone_has_its_own_colour() {
        let p = Palette::new(true, None);
        let inks = [Tone::Neutral, Tone::Accent, Tone::Success, Tone::Warning, Tone::Danger].map(|t| t.ink(&p));
        for (i, ink) in inks.iter().enumerate() {
            assert!(!inks[..i].contains(ink));
        }
    }
}
