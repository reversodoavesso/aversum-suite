//! The parts a window is divided into, and what tells how work is going.

use std::{f32::consts::TAU, rc::Rc, sync::OnceLock, time::Instant};

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point,
    RenderOnce, Role, ScrollHandle, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, anchored, deferred, div, px, radians,
};
use rf_ui::{
    FluentBuilder as _, Icon, IconName, Theme, h_flex,
    scrollbar::Scrollbar,
    tokens::{BORDER, icon, radius, space, typography},
    v_flex,
};

use crate::{
    IconButton, Palette, Tone,
    controls::{CONTROL, pressable},
    press::Press,
};

type On<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// `left`, from the side where reading starts. An element placed by hand is not mirrored by itself.
pub fn from_start<S: Styled>(it: S, at: impl Into<gpui::Length> + Clone) -> S {
    if gpui::layout_rtl() { it.right(at) } else { it.left(at) }
}

/// An arrow key as if everything ran from left to right: "right" is the one that goes on.
pub(crate) fn onward(key: &str) -> &str {
    match key {
        "left" if gpui::layout_rtl() => "right",
        "right" if gpui::layout_rtl() => "left",
        key => key,
    }
}

/// The parts of one window, or its open documents. For a short choice inside a page, use `Segmented`.
#[derive(IntoElement)]
pub struct Tabs {
    id: SharedString,
    tabs: Vec<(SharedString, Option<IconName>)>,
    selected: usize,
    select: Option<On<usize>>,
    close: Option<(SharedString, On<usize>)>,
}

impl Tabs {
    pub fn new(id: impl Into<SharedString>, selected: usize) -> Self {
        Self { id: id.into(), tabs: Vec::new(), selected, select: None, close: None }
    }

    pub fn tab(mut self, label: impl Into<SharedString>) -> Self {
        self.tabs.push((label.into(), None));
        self
    }

    pub fn tab_with(mut self, icon: IconName, label: impl Into<SharedString>) -> Self {
        self.tabs.push((label.into(), Some(icon)));
        self
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }

    /// Each tab can be closed: by its button, named `label`, a middle click or Delete.
    pub fn on_close(mut self, label: impl Into<SharedString>, close: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.close = Some((label.into(), Rc::new(close)));
        self
    }
}

/// Where an arrow key goes in a row of `count`.
fn beside(at: usize, count: usize, key: &str) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match key {
        "left" => at.checked_sub(1).unwrap_or(last),
        "right" => if at >= last { 0 } else { at + 1 },
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

impl RenderOnce for Tabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, tabs, selected, select, close } = self;
        let count = tabs.len();
        let tabs: Vec<_> = tabs.into_iter().enumerate().map(|(i, (label, name))| {
            let on = i == selected;
            let (keys, press) = (select.clone(), select.clone());
            let (on_delete, on_middle) = (close.clone(), close.clone());
            typography::BODY
                .apply(pressable((id.clone(), i).into(), Role::Tab, label.clone(), false, &p))
                .aria_selected(on)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(count)
                .relative()
                .h(CONTROL)
                .flex_shrink_0()
                .max_w(px(220.))
                .gap(space::SM)
                .px(space::MD)
                .when(close.is_some(), |d| d.pr(px(2.)))
                .rounded(radius::SMALL)
                .text_color(if on { p.text } else { p.text_muted })
                .hover(|s| s.bg(p.hover))
                .when(on, |d| d.child(div().absolute().bottom_0().left(space::MD).right(space::MD).h(px(2.)).rounded(radius::PILL).bg(p.accent)))
                .children(name.map(|n| Icon::new(n).size(icon::MD)))
                .child(div().min_w_0().truncate().child(label))
                .children(close.clone().map(|(label, f)| {
                    div().id("x").size(px(24.)).flex_shrink_0().flex().items_center().justify_center().rounded(radius::SMALL)
                        .aria_label(label)
                        .role(Role::Button)
                        .hover(|s| s.bg(p.pressed))
                        .child(Icon::new(IconName::X).size(icon::XS).text_color(p.text_muted))
                        .on_press(move |_, window, cx| {
                            cx.stop_propagation();
                            f(i, window, cx);
                        })
                }))
                .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    if let Some((_, f)) = &on_middle {
                        f(i, window, cx);
                    }
                })
                .on_key_down(move |e, window, cx| {
                    let key = e.keystroke.key.as_str();
                    if key == "delete" && let Some((_, f)) = &on_delete {
                        cx.stop_propagation();
                        f(i, window, cx);
                    } else if let (Some(to), Some(f)) = (beside(selected, count, onward(key)), &keys) {
                        cx.stop_propagation();
                        f(to, window, cx);
                    }
                })
                .when_some(press, |d, f| d.on_press(move |_, window, cx| f(i, window, cx)))
        }).collect();
        let strip = h_flex().id(id).role(Role::TabList).min_w_0().gap(space::XXS).overflow_x_scroll();
        if gpui::layout_rtl() {
            // Of its own width: what sticks out has to do so to the side that can be scrolled to.
            strip.child(h_flex().flex_shrink_0().min_w_full().gap(space::XXS).children(tabs))
        } else {
            strip.children(tabs)
        }
    }
}

/// A title that shows and hides what is under it.
#[derive(IntoElement)]
pub struct Disclosure {
    id: ElementId,
    title: SharedString,
    open: bool,
    toggle: Option<On<bool>>,
    content: Option<AnyElement>,
}

impl Disclosure {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, open: bool) -> Self {
        Self { id: id.into(), title: title.into(), open, toggle: None, content: None }
    }

    pub fn on_toggle(mut self, toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.toggle = Some(Rc::new(toggle));
        self
    }

    /// Pass it only while open when it is costly to build.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }
}

impl RenderOnce for Disclosure {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let open = self.open;
        v_flex()
            .w_full()
            .child(
                typography::BODY
                    .apply(pressable(self.id, Role::DisclosureTriangle, self.title.clone(), false, &p))
                    .aria_expanded(open)
                    .h(CONTROL)
                    .gap(space::SM)
                    .rounded(radius::SMALL)
                    .hover(|s| s.bg(p.hover))
                    .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(icon::SM).text_color(p.text_muted))
                    .child(div().flex_1().min_w_0().truncate().child(self.title))
                    .when_some(self.toggle, |d, f| {
                        let g = f.clone();
                        d.on_press(move |_, window, cx| f(!open, window, cx)).on_expand(move |window, cx| g(!open, window, cx))
                    }),
            )
            .children(self.content.filter(|_| open).map(|c| div().pl(px(22.)).py(space::XS).child(c)))
    }
}

/// Two panes with an edge between them that moves. The view keeps the width.
#[derive(IntoElement)]
pub struct Split {
    id: ElementId,
    label: SharedString,
    width: Pixels,
    range: (Pixels, Pixels),
    side: AnyElement,
    main: AnyElement,
    resize: Option<On<Pixels>>,
}

impl Split {
    /// `width` is the side's, and `label` names the edge to screen readers.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, width: Pixels, side: impl IntoElement, main: impl IntoElement) -> Self {
        Self {
            id: id.into(), label: label.into(), width, range: (px(160.), px(420.)), side: side.into_any_element(),
            main: main.into_any_element(), resize: None,
        }
    }

    pub fn range(mut self, least: Pixels, most: Pixels) -> Self {
        self.range = (least, most);
        self
    }

    pub fn on_resize(mut self, resize: impl Fn(Pixels, &mut Window, &mut App) + 'static) -> Self {
        self.resize = Some(Rc::new(resize));
        self
    }
}

impl RenderOnce for Split {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, width, range: (least, most), side, main, resize } = self;
        // Where the pointer and the edge were when the drag began.
        let drag = window.use_keyed_state((id.clone(), "drag"), cx, |_, _| None::<(Pixels, Pixels)>);
        let dragging = *drag.read(cx);
        let set: On<Pixels> = Rc::new(move |to, window, cx| {
            let to = to.min(most).max(least);
            if to != width && let Some(f) = &resize {
                f(to, window, cx);
            }
        });
        let (keys, moves, given) = (set.clone(), set.clone(), set);
        let (start, stop) = (drag.clone(), drag);
        // The side stands where reading starts, so it grows to the other hand.
        let grows = if gpui::layout_rtl() { -1. } else { 1. };
        let edge = pressable(id, Role::Splitter, label, false, &p)
            .aria_numeric_value(f64::from(f32::from(width)))
            .aria_min_numeric_value(f64::from(f32::from(least)))
            .aria_max_numeric_value(f64::from(f32::from(most)))
            .on_number(move |v, window, cx| given(px(v as f32), window, cx))
            .w(px(7.))
            .mx(px(-3.))
            .h_full()
            .flex_shrink_0()
            .justify_center()
            .cursor_col_resize()
            .child(div().w(BORDER).h_full().bg(if dragging.is_some() { p.accent } else { p.border }))
            .on_mouse_down(MouseButton::Left, move |e, _, cx| start.update(cx, |d, cx| {
                *d = Some((e.position.x, width));
                cx.notify();
            }))
            .on_key_down(move |e, window, cx| {
                let by = match onward(&e.keystroke.key) {
                    "left" => px(-16.),
                    "right" => px(16.),
                    _ => return,
                };
                cx.stop_propagation();
                keys(width + by, window, cx);
            });
        let view = window.viewport_size();
        // While it moves, the pointer belongs to it wherever it goes.
        let sheet = dragging.map(|(from, was)| {
            let end = stop.clone();
            deferred(anchored().position(Point::default()).child(
                div().w(view.width).h(view.height).occlude().cursor_col_resize()
                    .on_mouse_move(move |e, window, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            moves(was + (e.position.x - from) * grows, window, cx);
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
        h_flex()
            .size_full()
            .min_h_0()
            .items_stretch()
            .child(div().w(width).h_full().flex_shrink_0().min_h_0().child(side))
            .child(edge)
            .child(div().flex_1().h_full().min_w_0().min_h_0().child(main))
            .children(sheet)
    }
}

/// A column of a table.
#[derive(Clone)]
pub struct Column {
    title: SharedString,
    width: Option<Pixels>,
    end: bool,
}

impl Column {
    /// Takes the room that the others leave.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), width: None, end: false }
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    /// Against the right edge, for numbers.
    pub fn end(mut self) -> Self {
        self.end = true;
        self
    }

    fn cell(&self, cell: Div) -> Div {
        let cell = h_flex().min_w_0().px(space::SM).when(self.end, |d| d.justify_end()).child(cell.min_w_0().truncate());
        match self.width {
            Some(w) => cell.w(w).flex_shrink_0(),
            None => cell.flex_1(),
        }
    }
}

type Cell = Rc<dyn Fn(usize, usize, &mut Window, &mut App) -> AnyElement>;

/// Rows and columns. Only the rows in sight are built, so a long table costs what a short one does.
/// It fills the height it is given. The arrow keys move the selection and Enter opens the row.
#[derive(IntoElement)]
pub struct Table {
    id: ElementId,
    label: SharedString,
    columns: Vec<Column>,
    rows: usize,
    cell: Cell,
    sorted: Option<(usize, bool)>,
    selected: Option<usize>,
    sort: Option<On<usize>>,
    select: Option<On<usize>>,
    open: Option<On<usize>>,
}

impl Table {
    /// `cell` gives what is at a row and a column.
    pub fn new<E: IntoElement>(
        id: impl Into<ElementId>, label: impl Into<SharedString>, columns: Vec<Column>, rows: usize,
        cell: impl Fn(usize, usize, &mut Window, &mut App) -> E + 'static,
    ) -> Self {
        Self {
            id: id.into(), label: label.into(), columns, rows,
            cell: Rc::new(move |row, column, window, cx| cell(row, column, window, cx).into_any_element()),
            sorted: None, selected: None, sort: None, select: None, open: None,
        }
    }

    /// The column the rows are in order of, and whether from the last to the first. The view sorts.
    pub fn sorted(mut self, column: usize, descending: bool) -> Self {
        self.sorted = Some((column, descending));
        self
    }

    pub fn selected(mut self, row: Option<usize>) -> Self {
        self.selected = row;
        self
    }

    pub fn on_sort(mut self, sort: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.sort = Some(Rc::new(sort));
        self
    }

    pub fn on_select(mut self, select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }

    /// A double click or Enter.
    pub fn on_open(mut self, open: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.open = Some(Rc::new(open));
        self
    }
}

/// The row that `key` moves to.
fn row_after(at: Option<usize>, rows: usize, key: &str) -> Option<usize> {
    const PAGE: usize = 12;
    let last = rows.checked_sub(1)?;
    Some(match (key, at) {
        ("home", _) => 0,
        ("end", _) => last,
        ("down" | "pagedown", None) => 0,
        ("up" | "pageup", None) => last,
        ("down", Some(i)) => (i + 1).min(last),
        ("up", Some(i)) => i.saturating_sub(1).min(last),
        ("pagedown", Some(i)) => (i + PAGE).min(last),
        ("pageup", Some(i)) => i.saturating_sub(PAGE).min(last),
        _ => return None,
    })
}

impl RenderOnce for Table {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let Self { id, label, columns, rows, cell, sorted, selected, sort, select, open } = self;
        let scroll = window.use_keyed_state((id.clone(), "scroll"), cx, |_, _| UniformListScrollHandle::new()).read(cx).clone();
        let head = h_flex().w_full().h(CONTROL).flex_shrink_0().px(space::XS).border_b(BORDER).border_color(p.border).children(columns.iter().enumerate().map(|(i, c)| {
            let order = sorted.filter(|(at, _)| *at == i).map(|(_, down)| down);
            let title = typography::CAPTION.apply(div()).text_color(if order.is_some() { p.text } else { p.text_muted }).child(c.title.clone());
            let cell = c.cell(title).h_full().gap(space::XS).children(order.map(|down| {
                Icon::new(if down { IconName::ArrowDown } else { IconName::ArrowUp }).size(icon::XS).text_color(p.text_muted)
            }));
            let cell = cell.id(("column", i)).role(Role::ColumnHeader).aria_label(c.title.clone()).aria_column_index(i + 1);
            match sort.clone() {
                Some(f) => cell.tab_index(0).rounded(radius::SMALL).border(BORDER).border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(p.accent))
                    .hover(|s| s.bg(p.hover))
                    .on_press(move |_, window, cx| f(i, window, cx)),
                None => cell,
            }
        }));
        let (keys, enter, at) = (select.clone(), open.clone(), scroll.clone());
        let focus = window.use_keyed_state((id.clone(), "focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let own = focus.clone();
        let columns = Rc::new(columns);
        let count = columns.len();
        let name = id.to_string();
        let rows_named = name.clone();
        let list = gpui::uniform_list("rows", rows, move |range, window, cx| {
            let p = Palette::get(cx);
            range.map(|row| {
                let on = selected == Some(row);
                let (select, open) = (select.clone(), open.clone());
                h_flex()
                    .id(row)
                    .accessibility_id(format!("{rows_named}-{row}"))
                    .role(Role::Row)
                    .aria_row_index(row + 1)
                    // Said only of the chosen one: Windows gets no way to press a row that has a state (accesskit has no tables yet).
                    .when(on, |d| d.aria_selected(true).aria_active_descendant().bg(p.selected))
                    .w_full()
                    .h(CONTROL)
                    .px(space::XS)
                    .rounded(radius::SMALL)
                    .when(!on, |d| d.hover(|s| s.bg(p.hover)))
                    .children(columns.iter().enumerate().map(|(i, c)| {
                        c.cell(typography::BODY.apply(div()).child(cell(row, i, window, cx))).id(("cell", i)).role(Role::Cell).aria_column_index(i + 1)
                    }))
                    .on_press(move |e, window, cx| {
                        if let Some(f) = &select {
                            f(row, window, cx);
                        }
                        if e.click_count() == 2 && let Some(f) = &open {
                            f(row, window, cx);
                        }
                    })
            }).collect::<Vec<_>>()
        });
        let ring = p.accent;
        v_flex()
            .id(id)
            .accessibility_id(name)
            .role(Role::Table)
            .aria_label(label)
            .track_focus(&focus)
            .rounded(radius::SMALL)
            .border(BORDER)
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(ring))
            .on_key_down(move |e, window, cx| {
                // Not the keys of a column's title.
                if !own.is_focused(window) {
                    return;
                }
                let key = e.keystroke.key.as_str();
                if key == "enter" && let (Some(row), Some(f)) = (selected, &enter) {
                    cx.stop_propagation();
                    f(row, window, cx);
                } else if let (Some(row), Some(f)) = (row_after(selected, rows, key), &keys) {
                    cx.stop_propagation();
                    at.scroll_to_item(row, ScrollStrategy::Nearest);
                    f(row, window, cx);
                }
            })
            .aria_row_count(rows)
            .aria_column_count(count)
            .size_full()
            .min_h_0()
            .child(head)
            .child(
                div().id("body").relative().flex_1().min_h_0()
                    .child(list.size_full().track_scroll(&scroll))
                    .child(Scrollbar::list("bar", &scroll, crate::style::scrollbars())),
            )
    }
}

/// What goes in an area that scrolls sideways. From right to left it would stick out to the left, where nothing scrolls to: here it is held
/// by its left edge.
pub fn sideways(content: impl IntoElement) -> AnyElement {
    if gpui::layout_rtl() {
        div().absolute().left_0().top_0().min_w_full().min_h_full().child(content).into_any_element()
    } else {
        content.into_any_element()
    }
}

/// Content that can be taller than its room, with the suite's scroll bar. It fills the height it is given.
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    content: AnyElement,
    handle: Option<ScrollHandle>,
    both: bool,
}

impl ScrollArea {
    pub fn new(id: impl Into<ElementId>, content: impl IntoElement) -> Self {
        Self { id: id.into(), content: content.into_any_element(), handle: None, both: false }
    }

    /// For a view that has to know the place it is at, or to go to another.
    pub fn track(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    /// Sideways too.
    pub fn both(mut self) -> Self {
        self.both = true;
        self
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = match self.handle {
            Some(handle) => handle,
            None => window.use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| ScrollHandle::new()).read(cx).clone(),
        };
        let area = div().id("area").size_full().track_scroll(&handle).child(if self.both { sideways(self.content) } else { self.content });
        div().id(self.id).relative().size_full().min_h_0()
            .child(if self.both { area.overflow_scroll() } else { area.overflow_y_scroll() })
            .child(Scrollbar::vertical("bar", &handle, crate::style::scrollbars()))
            .when(self.both, |d| d.child(Scrollbar::horizontal("bar-across", &handle, crate::style::scrollbars())))
    }
}

/// Buttons in a row over what they act on.
pub fn toolbar() -> Div {
    h_flex().w_full().h(px(44.)).flex_shrink_0().px(space::SM).gap(space::XS)
}

/// The line at the foot of a window: counts, state, hints.
pub fn status_bar(cx: &App) -> Div {
    let p = Palette::get(cx);
    typography::CAPTION.apply(h_flex()).w_full().h(px(28.)).flex_shrink_0().px(space::MD).gap(space::MD)
        .border_t(BORDER).border_color(p.border).text_color(p.text_muted)
}

/// Something that stays true until it is dealt with: no connection, a file that cannot be written.
#[derive(IntoElement)]
pub struct Banner {
    id: ElementId,
    text: SharedString,
    tone: Tone,
    action: Option<AnyElement>,
    close: Option<(SharedString, Rc<dyn Fn(&mut Window, &mut App)>)>,
}

impl Banner {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>, tone: Tone) -> Self {
        Self { id: id.into(), text: text.into(), tone, action: None, close: None }
    }

    /// Usually a `Button` that deals with it.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn on_close(mut self, label: impl Into<SharedString>, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.close = Some((label.into(), Rc::new(close)));
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        typography::BODY
            .apply(h_flex())
            .id(self.id)
            .role(if self.tone == Tone::Danger { Role::Alert } else { Role::Status })
            .aria_label(self.text.clone())
            .w_full()
            .min_h(px(44.))
            .px(space::MD)
            .py(space::XS)
            .gap(space::SM)
            .rounded(radius::MEDIUM)
            .bg(self.tone.ink(&p).opacity(0.12))
            .child(self.tone.mark(&p))
            .child(div().flex_1().min_w_0().child(crate::prose(self.text)))
            .children(self.action)
            .children(self.close.map(|(label, f)| IconButton::new("close", IconName::X, label).on_click(move |_, window, cx| f(window, cx))))
    }
}

/// Work whose length is not known. When it is, use `Progress`. `label` says what is going on.
#[derive(IntoElement)]
pub struct Spinner {
    label: SharedString,
    size: Pixels,
}

impl Spinner {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), size: icon::MD }
    }

    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }
}

/// Seconds on one clock, so that several move together, and another frame asked for. None with animations off.
pub(crate) fn beat(window: &mut Window, cx: &App) -> Option<f32> {
    static START: OnceLock<Instant> = OnceLock::new();
    (cx.global::<Theme>().animations)().then(|| {
        window.request_animation_frame();
        START.get_or_init(Instant::now).elapsed().as_secs_f32()
    })
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let turn = beat(window, cx).map_or(0., |t| t.fract() * TAU);
        div().id(self.label.clone()).role(Role::ProgressIndicator).aria_label(self.label).flex_shrink_0()
            .child(Icon::new(IconName::LoaderCircle).size(self.size).text_color(Palette::get(cx).text_muted).rotate(radians(turn)))
    }
}

/// The shape of a line of text that is still coming. Give it a width.
pub fn skeleton(cx: &App) -> Div {
    div().h(px(12.)).rounded(radius::SMALL).bg(Palette::get(cx).hover)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_around_the_tabs() {
        assert_eq!((beside(0, 3, "left"), beside(2, 3, "right"), beside(1, 3, "right")), (Some(2), Some(0), Some(2)));
        assert_eq!((beside(1, 3, "home"), beside(1, 3, "end"), beside(1, 3, "a")), (Some(0), Some(2), None));
        assert_eq!(beside(0, 0, "right"), None);
    }

    #[test]
    fn the_keyboard_never_leaves_the_rows() {
        assert_eq!((row_after(None, 5, "down"), row_after(None, 5, "up")), (Some(0), Some(4)));
        assert_eq!((row_after(Some(4), 5, "down"), row_after(Some(0), 5, "up")), (Some(4), Some(0)));
        assert_eq!((row_after(Some(1), 100, "pagedown"), row_after(Some(1), 5, "pagedown")), (Some(13), Some(4)));
        // The rows may be fewer than when it was selected.
        assert_eq!((row_after(Some(90), 5, "up"), row_after(Some(90), 5, "down")), (Some(4), Some(4)));
        assert_eq!((row_after(Some(0), 0, "down"), row_after(Some(0), 5, "x")), (None, None));
    }
}
