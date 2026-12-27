//! A large picture to press, as in a dock or a grid of apps, and the hint that names it.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Div, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Render,
    RenderOnce, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px,
};
use rf_ui::{
    FluentBuilder as _, Icon, IconName,
    tokens::{radius, space, typography},
};

use crate::{Palette, controls::pressable, press::Press};

/// Whether what the tile stands for is running.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activity {
    #[default]
    None,
    /// Running, behind other windows.
    Open,
    /// In front of the user.
    Front,
}

type Press1 = Rc<dyn Fn(&mut Window, &mut App)>;
type Move = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;
type Over = Box<dyn Fn(bool, &mut Window, &mut App)>;

/// A tile on its way to another place among those of `group`.
struct Carried {
    group: SharedString,
    from: usize,
    picture: Rc<dyn Fn() -> AnyElement>,
}

/// What follows the pointer meanwhile.
struct Ghost(Rc<dyn Fn() -> AnyElement>);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().opacity(0.8).child((self.0)())
    }
}

/// A square picture that is pressed. The label is only its accessible name: show it with a [`hint`] on `on_hover`, or beside it.
#[derive(IntoElement)]
pub struct Tile {
    id: ElementId,
    label: SharedString,
    picture: Rc<dyn Fn() -> AnyElement>,
    side: Pixels,
    activity: Activity,
    asking: bool,
    count: usize,
    expanded: Option<bool>,
    click: Option<Press1>,
    middle: Option<Press1>,
    menu: Option<Press1>,
    over: Option<Over>,
    place: Option<(SharedString, usize, Move)>,
    text: Option<(SharedString, Pixels)>,
}

impl Tile {
    /// `picture` is built each time it is drawn, also under the pointer while the tile is moved.
    pub fn new<E: IntoElement>(id: impl Into<ElementId>, label: impl Into<SharedString>, picture: impl Fn() -> E + 'static) -> Self {
        Self {
            id: id.into(), label: label.into(), picture: Rc::new(move || picture().into_any_element()), side: px(42.), activity: Activity::None,
            asking: false, count: 0, expanded: None, click: None, middle: None, menu: None, over: None, place: None, text: None,
        }
    }

    pub fn icon(id: impl Into<ElementId>, label: impl Into<SharedString>, icon: IconName) -> Self {
        Self::new(id, label, move || Icon::new(icon).size(px(22.)))
    }

    pub fn side(mut self, side: Pixels) -> Self {
        self.side = side;
        self
    }

    /// With words beside the picture, `width` wide in all. What does not fit is cut.
    pub fn text(mut self, text: impl Into<SharedString>, width: Pixels) -> Self {
        self.text = Some((text.into(), width));
        self
    }

    pub fn activity(mut self, activity: Activity) -> Self {
        self.activity = activity;
        self
    }

    /// It wants the user's attention. Say so in the label too.
    pub fn asking(mut self, asking: bool) -> Self {
        self.asking = asking;
        self
    }

    /// A number at its corner, such as unread messages. 0 shows none.
    pub fn count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// It opens something, which is open or not.
    pub fn expanded(mut self, open: bool) -> Self {
        self.expanded = Some(open);
        self
    }

    pub fn on_click(mut self, click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(click));
        self
    }

    pub fn on_middle_click(mut self, click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.middle = Some(Rc::new(click));
        self
    }

    /// The right button, the menu key or Shift+F10.
    pub fn on_menu(mut self, open: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.menu = Some(Rc::new(open));
        self
    }

    /// The pointer came over it or left.
    pub fn on_hover(mut self, over: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.over = Some(Box::new(over));
        self
    }

    /// It can be dragged onto another tile of the same `group`: `moved` hears the place it had and the one it goes to.
    pub fn movable(mut self, group: impl Into<SharedString>, place: usize, moved: impl Fn(usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.place = Some((group.into(), place, Rc::new(moved)));
        self
    }
}

impl RenderOnce for Tile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let (front, picture) = (self.activity == Activity::Front, self.picture);
        pressable(self.id, Role::Button, self.label, false, &p)
            .when_some(self.expanded, |d, open| d.aria_expanded(open))
            .relative()
            .flex_shrink_0()
            .justify_center()
            .size(self.side)
            .rounded(radius::MEDIUM)
            .text_color(p.text)
            .when(front || self.expanded == Some(true), |d| d.bg(p.selected))
            .hover(|s| s.bg(p.hover))
            .active(|s| s.bg(p.pressed))
            .when_some(self.text.as_ref().map(|t| t.1), |d, width| d.w(width).justify_start().px(space::SM).gap(space::SM))
            .child(picture())
            .children(self.text.map(|(text, _)| typography::BODY.apply(div()).flex_1().min_w_0().truncate().child(text)))
            .when(self.activity != Activity::None, |d| {
                d.child(
                    div().absolute().bottom_0().left(gpui::relative(0.5)).ml(px(if front { -7. } else { -2. })).h(px(3.)).rounded(radius::PILL).w(px(if front { 14. } else { 4. }))
                        .bg(if front { p.accent } else { p.text_muted }),
                )
            })
            .when(self.asking || self.count > 0, |d| {
                let text: SharedString = match self.count {
                    0 => "!".into(),
                    1..=99 => self.count.to_string().into(),
                    _ => "99+".into(),
                };
                d.child(
                    typography::CAPTION.apply(div()).absolute().top_0().right_0().min_w(px(16.)).h(px(16.)).px(px(4.)).flex().items_center()
                        .justify_center().rounded(radius::PILL).text_size(px(10.)).bg(p.warning).text_color(p.card).child(text),
                )
            })
            .when_some(self.click, |d, click| {
                let again = click.clone();
                d.on_press(move |_: &ClickEvent, window, cx| click(window, cx))
                    .when(self.expanded.is_some(), |d| d.on_expand(move |window, cx| again(window, cx)))
            })
            .when_some(self.middle, |d, click| d.on_mouse_down(MouseButton::Middle, move |_, window, cx| click(window, cx)))
            .when_some(self.menu, |d, open| {
                let keys = open.clone();
                d.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    open(window, cx);
                })
                .on_key_down(move |e, window, cx| {
                    let k = &e.keystroke;
                    if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                        cx.stop_propagation();
                        keys(window, cx);
                    }
                })
            })
            .when_some(self.over, |d, over| d.on_hover(move |on, window, cx| over(*on, window, cx)))
            .when_some(self.place, |d, (group, to, moved)| {
                let (here, there, ring) = (group.clone(), group.clone(), p.accent);
                d.on_drag(Carried { group, from: to, picture }, |c, _, _, cx| {
                    let picture = c.picture.clone();
                    cx.new(|_| Ghost(picture))
                })
                .drag_over::<Carried>(move |s, c, _, _| if c.group == here && c.from != to { s.border_color(ring) } else { s })
                .on_drop::<Carried>(move |c, window, cx| {
                    if c.group == there && c.from != to {
                        moved(c.from, to, window, cx);
                    }
                })
            })
    }
}

/// Ground to press with anything on it, for what no other control draws: a status area, a card that opens something. It lights up under
/// the pointer. Size it and give it its children.
pub fn plate(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App, click: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    let p = Palette::get(cx);
    pressable(id.into(), Role::Button, label.into(), false, &p)
        .rounded(radius::MEDIUM)
        .text_color(p.text)
        .hover(|s| s.bg(p.hover))
        .active(|s| s.bg(p.pressed))
        .on_press(move |_, window, cx| click(window, cx))
}

/// Where the item at `from` goes when it is dropped on the one at `to`: the order the places have after.
pub fn moved_order(len: usize, from: usize, to: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    if from < len && to < len {
        let item = order.remove(from);
        order.insert(to, item);
    }
    order
}

/// A few words on a surface of their own, for a window too low to show a tooltip inside itself. Size its window with [`hint_width`].
pub fn hint(text: SharedString, cx: &App) -> impl IntoElement {
    let p = Palette::get(cx);
    typography::BODY.apply(div()).id("hint").accessibility_id("hint").role(Role::Tooltip).aria_label(text.clone()).size_full().flex().items_center().justify_center().px(space::MD).bg(p.window).text_color(p.text)
        .child(div().min_w_0().truncate().child(text))
}

/// The width that `text` takes in a [`hint`], in pixels.
pub fn hint_width(text: &SharedString, window: &Window) -> Pixels {
    let size = px(14. * crate::style::current().text_scale());
    let run = window.text_style().to_run(text.len());
    // One pixel more: a width rounded down would cut the last letter.
    window.text_system().shape_line(text.clone(), size, &[run], None).width + window.rem_size() * 1.5 + px(1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_takes_the_place_it_is_dropped_on() {
        assert_eq!(moved_order(4, 0, 2), [1, 2, 0, 3]);
        assert_eq!(moved_order(4, 3, 0), [3, 0, 1, 2]);
        assert_eq!(moved_order(4, 1, 1), [0, 1, 2, 3]);
        assert_eq!(moved_order(2, 5, 0), [0, 1]);
    }
}
