//! Lists of choices that open beside a button, under the pointer or below a field.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, ClickEvent, ElementId, Entity, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled, Toggled, Window, div, px,
};
use rf_ui::{
    FluentBuilder as _, Icon, IconName, h_flex,
    tokens::{icon, radius, space, typography},
};

use crate::{
    Palette,
    controls::{CONTROL, pressable},
    divider, key_cap,
    press::Press,
    overlay::{Open, Place, float, toggle, trigger, watch_place},
};

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One line of a menu.
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    icon: Option<IconName>,
    keys: Option<SharedString>,
    checked: Option<bool>,
    danger: bool,
    disabled: bool,
    line: bool,
    click: Option<Click>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), icon: None, keys: None, checked: None, danger: false, disabled: false, line: false, click: None }
    }

    /// A line between groups.
    pub fn separator() -> Self {
        Self { line: true, ..Self::new("") }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The shortcut to show. It does not bind the keys.
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// A choice that is on or off.
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(click));
        self
    }

    fn can_be_chosen(&self) -> bool {
        !self.line && !self.disabled
    }
}

/// The line that `key` moves to: past separators and disabled ones, and around the ends.
fn moved(items: &[MenuItem], from: Option<usize>, key: &str) -> Option<usize> {
    let n = items.len();
    let find = |mut order: Box<dyn Iterator<Item = usize>>| order.find(|i| items[*i].can_be_chosen());
    match key {
        "home" => find(Box::new(0..n)),
        "end" => find(Box::new((0..n).rev())),
        "down" => from.map_or_else(|| find(Box::new(0..n)), |at| find(Box::new((1..=n).map(move |d| (at + d) % n)))),
        "up" => from.map_or_else(|| find(Box::new((0..n).rev())), |at| find(Box::new((1..=n).map(move |d| (at + n - d) % n)))),
        letter => {
            let letter = letter.chars().next().filter(|c| c.is_alphanumeric() && letter.chars().count() == 1)?;
            let starts = |i: &usize| items[*i].label.chars().next().is_some_and(|c| c.to_lowercase().eq(letter.to_lowercase()));
            let at = from.map_or(n.saturating_sub(1), |at| at);
            (1..=n).map(|d| (at + d) % n).find(|i| items[*i].can_be_chosen() && starts(i))
        }
    }
}

fn run(open: &Entity<Open>, item: &MenuItem, event: &ClickEvent, window: &mut Window, cx: &mut App) {
    if item.can_be_chosen() {
        Open::close(open, window, cx);
        if let Some(f) = &item.click {
            f(event, window, cx);
        }
    }
}

/// The open list, or nothing. `width` is the least it takes. `choice` is a field's list, not a menu of actions.
fn list(open: &Entity<Open>, id: &ElementId, name: SharedString, items: Vec<MenuItem>, width: Pixels, choice: bool, window: &mut Window, cx: &App) -> Option<AnyElement> {
    let (panel, place) = Open::surface(open, id.clone(), if choice { Role::ListBox } else { Role::Menu }, name, window, cx)?;
    let p = Palette::get(cx);
    let active = open.read(cx).active;
    let scroll = open.read(cx).scroll.clone();
    let room = items.iter().any(|i| i.icon.is_some() || i.checked.is_some());
    let items = Rc::new(items);
    let rows: Vec<_> = items.iter().cloned().enumerate().map(|(i, item)| {
        if item.line {
            return div().py(space::XS).child(divider(cx)).into_any_element();
        }
        let on = active == Some(i);
        let ink = if item.disabled { p.text_faint } else if item.danger { p.danger } else { p.text };
        let role = match (choice, item.checked) {
            (true, _) => Role::ListBoxOption,
            (false, Some(_)) => Role::MenuItemCheckBox,
            (false, None) => Role::MenuItem,
        };
        let shown = if item.checked == Some(true) { Some(IconName::Check) } else { item.icon };
        let (over, press) = (open.clone(), open.clone());
        typography::BODY
            .apply(h_flex())
            .id(("item", i))
            .role(role)
            .aria_label(item.label.clone())
            .aria_disabled(item.disabled)
            .when_some(item.keys.clone(), |d, k| d.aria_keyshortcuts(k))
            .when_some(item.checked, |d, c| if choice { d.aria_selected(c) } else { d.aria_toggled(if c { Toggled::True } else { Toggled::False }) })
            .when(on, |d| d.aria_active_descendant().bg(p.hover))
            .h(px(30.))
            .flex_shrink_0()
            .gap(space::SM)
            .px(space::SM)
            .rounded(radius::SMALL)
            .text_color(ink)
            .when(room, |d| d.child(div().size(icon::MD).flex_shrink_0().children(shown.map(|n| Icon::new(n).size(icon::MD).text_color(if item.danger || item.disabled { ink } else { p.text_muted })))))
            .child(div().flex_1().min_w_0().truncate().child(item.label.clone()))
            .children(item.keys.clone().map(|k| key_cap(k, cx)))
            .on_mouse_move(move |e, _, cx| over.update(cx, |s, cx| {
                if s.pointer_moved(e.position) && s.active != Some(i) {
                    s.active = Some(i);
                    cx.notify();
                }
            }))
            .on_press(move |e, window, cx| run(&press, &item, e, window, cx))
            .into_any_element()
    }).collect();
    let keys = open.clone();
    let at = scroll.clone();
    let panel = panel
        .min_w(width.max(px(180.)))
        .max_w(px(360.).max(width))
        .max_h(px(360.))
        .p(space::XS)
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            cx.stop_propagation();
            let m = e.keystroke.modifiers;
            if m.control || m.alt || m.platform {
                return;
            }
            match e.keystroke.key.as_str() {
                "escape" => Open::close(&keys, window, cx),
                "enter" | "space" if !e.is_held => {
                    if let Some(item) = keys.read(cx).active.and_then(|i| items.get(i)) {
                        run(&keys, item, &ClickEvent::default(), window, cx);
                    }
                }
                key => {
                    if let Some(i) = moved(&items, keys.read(cx).active, key) {
                        at.scroll_to_item(i);
                        keys.update(cx, |s, cx| {
                            s.active = Some(i);
                            cx.notify();
                        });
                    }
                }
            }
        })
        .children(rows);
    Some(float(panel, place).into_any_element())
}

/// A button that opens a menu.
#[derive(IntoElement)]
pub struct MenuButton {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    icon_only: bool,
    compact: bool,
    items: Vec<MenuItem>,
}

impl MenuButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, items: Vec<MenuItem>) -> Self {
        Self { id: id.into(), label: label.into(), icon: None, icon_only: false, compact: false, items }
    }

    /// Small and without a fill, for a status bar.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Only the icon shows. The label becomes the tooltip.
    pub fn icon_only(mut self, icon: IconName) -> Self {
        (self.icon, self.icon_only) = (Some(icon), true);
        self
    }
}

impl RenderOnce for MenuButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = Open::of(&self.id, window, cx);
        let (place, probe) = watch_place(&self.id, window, cx);
        let first = moved(&self.items, None, "home");
        let list = list(&open, &self.id, self.label.clone(), self.items, px(0.), false, window, cx);
        let button = trigger(self.id, self.label, self.icon, self.icon_only, self.compact, list.is_some(), move |window, cx| {
            toggle(&open, place.get(), first, window, cx);
        });
        div().relative().flex_shrink_0().child(probe).child(button).children(list)
    }
}

/// A menu for whatever it wraps: right click, the menu key or Shift+F10.
#[derive(IntoElement)]
pub struct ContextMenu {
    id: ElementId,
    label: SharedString,
    child: AnyElement,
    items: Vec<MenuItem>,
    ask: Option<Rc<Cell<bool>>>,
}

impl ContextMenu {
    /// `label` names the menu to screen readers.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, child: impl IntoElement, items: Vec<MenuItem>) -> Self {
        Self { id: id.into(), label: label.into(), child: child.into_any_element(), items, ask: None }
    }

    /// Opens at the next drawing when `ask` is set, and unsets it: for a list whose keyboard stays in a field above it.
    pub fn opened_by(mut self, ask: &Rc<Cell<bool>>) -> Self {
        self.ask = Some(ask.clone());
        self
    }
}

impl RenderOnce for ContextMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = Open::of(&self.id, window, cx);
        let (place, probe) = watch_place(&self.id, window, cx);
        let first = moved(&self.items, None, "home");
        if self.ask.is_some_and(|a| a.take()) {
            let (open, place) = (open.clone(), place.clone());
            window.defer(cx, move |window, cx| Open::show(&open, Place::By(place.get()), first, window, cx));
        }
        let list = list(&open, &self.id, self.label, self.items, px(0.), false, window, cx);
        let keys = open.clone();
        div()
            .id(self.id)
            .relative()
            .child(probe)
            .child(self.child)
            .children(list)
            .on_mouse_down(MouseButton::Right, move |e, window, cx| {
                cx.stop_propagation();
                Open::show(&open, Place::At(e.position), None, window, cx);
            })
            .on_key_down(move |e, window, cx| {
                let k = &e.keystroke;
                if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                    cx.stop_propagation();
                    Open::show(&keys, Place::By(place.get()), first, window, cx);
                }
            })
    }
}

/// One choice out of many, or of a number not known beforehand. For two to five short ones, use `Segmented`.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    label: SharedString,
    options: Vec<SharedString>,
    selected: Option<usize>,
    empty: SharedString,
    disabled: bool,
    select: Option<Rc<dyn Fn(usize, &mut Window, &mut App)>>,
}

impl Select {
    /// `label` is the accessible name.
    pub fn new(
        id: impl Into<ElementId>, label: impl Into<SharedString>, options: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: Option<usize>,
    ) -> Self {
        Self {
            id: id.into(), label: label.into(), options: options.into_iter().map(Into::into).collect(), selected,
            empty: SharedString::default(), disabled: false, select: None,
        }
    }

    /// Shown while nothing is chosen.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.empty = text.into();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let open = Open::of(&self.id, window, cx);
        let (place, probe) = watch_place(&self.id, window, cx);
        let shown = self.selected.and_then(|i| self.options.get(i)).cloned();
        let items: Vec<_> = self.options.into_iter().enumerate().map(|(i, label)| {
            let select = self.select.clone();
            MenuItem::new(label).checked(self.selected == Some(i)).on_click(move |_, window, cx| {
                if let Some(f) = &select {
                    f(i, window, cx);
                }
            })
        }).collect();
        let first = self.selected.or(if items.is_empty() { None } else { Some(0) });
        let list = list(&open, &self.id, self.label.clone(), items, place.get().size.width, true, window, cx);
        let keys = open.clone();
        let (at, disabled) = (place.clone(), self.disabled);
        let (asked, asked_at) = (open.clone(), place.clone());
        div().relative().w_full().child(probe).child(
            typography::BODY
                .apply(pressable(self.id, Role::ComboBox, self.label, disabled, &p))
                .aria_expanded(list.is_some())
                .when_some(shown.clone(), |d, v| d.aria_value(v))
                .h(CONTROL)
                .w_full()
                .gap(space::SM)
                .px(px(10.))
                .rounded(radius::SMALL)
                .bg(p.hover)
                .when(disabled, |d| d.opacity(0.45))
                .child(div().flex_1().min_w_0().truncate().text_color(if shown.is_some() { p.text } else { p.text_muted }).child(shown.unwrap_or(self.empty)))
                .child(Icon::new(IconName::ChevronDown).size(icon::SM).text_color(p.text_muted))
                .when(!disabled, |d| {
                    d.hover(|s| s.bg(p.pressed))
                        .on_press(move |_, window, cx| toggle(&open, place.get(), first, window, cx))
                        .on_expand(move |window, cx| toggle(&asked, asked_at.get(), first, window, cx))
                        .on_key_down(move |e, window, cx| {
                            if matches!(e.keystroke.key.as_str(), "down" | "up") {
                                cx.stop_propagation();
                                Open::show(&keys, Place::By(at.get()), first, window, cx);
                            }
                        })
                }),
        ).children(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_skips_what_cannot_be_chosen_and_goes_around() {
        let items = [
            MenuItem::separator(), MenuItem::new("Abrir"), MenuItem::new("Apagar").disabled(true), MenuItem::separator(),
            MenuItem::new("Água"), MenuItem::new("abc"),
        ];
        assert_eq!(moved(&items, None, "down"), Some(1));
        assert_eq!(moved(&items, None, "up"), Some(5));
        assert_eq!(moved(&items, Some(1), "down"), Some(4));
        assert_eq!(moved(&items, Some(5), "down"), Some(1));
        assert_eq!(moved(&items, Some(1), "up"), Some(5));
        assert_eq!((moved(&items, Some(4), "home"), moved(&items, Some(1), "end")), (Some(1), Some(5)));
        // The same letter again goes on to the next one.
        assert_eq!((moved(&items, None, "a"), moved(&items, Some(1), "a"), moved(&items, Some(5), "a")), (Some(1), Some(5), Some(1)));
        assert_eq!(moved(&items, Some(1), "x"), None);
        assert_eq!(moved(&items, Some(1), "f5"), None);
    }

    #[test]
    fn a_menu_with_nothing_to_choose_stays_still() {
        for key in ["home", "end", "up", "down", "a"] {
            assert_eq!(moved(&[], None, key), None);
            assert_eq!(moved(&[MenuItem::separator()], None, key), None);
        }
    }
}
