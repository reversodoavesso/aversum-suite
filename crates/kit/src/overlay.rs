//! What opens over the window: panels, dialogs and passing notices.
//!
//! A surface that is open lives in the window's own state, under the id of its control. The view only says what
//! is in it. Each one takes the keyboard when it opens and gives it back when it closes.

use std::{rc::Rc, time::{Duration, Instant}};

use gpui::{
    Anchor, AnyElement, App, Bounds, Context, Div, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Pixels, Point, Render, RenderOnce, Role, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, px,
};
use rf_ui::{
    FluentBuilder as _, IconName, h_flex,
    input::{NextField, PreviousField},
    tokens::{self, dialog, space, typography},
    v_flex,
};

use crate::{Button, ButtonKind, IconButton, Palette, Tone, press};

/// Where Tab and Shift+Tab are bound to `NextField` and `PreviousField`.
const KEYS: &str = "RfDialog";
const GAP: Pixels = px(4.);

#[derive(Clone, Copy)]
pub(crate) enum Place {
    /// Beside a control, on the side with more room.
    By(Bounds<Pixels>),
    At(Point<Pixels>),
}

/// A surface that opens and closes.
pub(crate) struct Open {
    pub place: Option<Place>,
    pub focus: FocusHandle,
    /// The line the arrow keys are on.
    pub active: Option<usize>,
    pub scroll: ScrollHandle,
    pointer: Option<Point<Pixels>>,
    before: Option<FocusHandle>,
}

impl Open {
    pub fn of(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<Self> {
        window.use_keyed_state((id.clone(), "open"), cx, |_, cx| Self {
            place: None, focus: cx.focus_handle(), active: None, scroll: ScrollHandle::new(), pointer: None, before: None,
        })
    }

    pub fn show(this: &Entity<Self>, place: Place, active: Option<usize>, window: &mut Window, cx: &mut App) {
        let before = window.focused(cx);
        let focus = this.update(cx, |s, cx| {
            // Opened again somewhere else, it still gives the keyboard back to where it was first.
            if s.place.is_none() {
                s.before = before;
            }
            (s.place, s.active, s.pointer) = (Some(place), active, None);
            cx.notify();
            s.focus.clone()
        });
        focus.focus(window, cx);
    }

    /// Whether the pointer moved since it opened. Windows reports a move for one that lies still when what is under
    /// it changes, and the line the keyboard chose must not go to it.
    pub fn pointer_moved(&mut self, to: Point<Pixels>) -> bool {
        self.pointer.replace(to).is_some_and(|from| from != to)
    }

    pub fn close(this: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let (inside, before) = this.update(cx, |s, cx| {
            s.place = None;
            cx.notify();
            (s.focus.clone(), s.before.take())
        });
        // Not when a click has already put it somewhere else.
        if inside.contains_focused(window, cx) {
            give_back(before, window, cx);
        }
    }

    /// The surface itself, for as long as it is open. `None` keeps a closed one free of cost.
    pub fn surface(this: &Entity<Self>, id: ElementId, role: Role, name: SharedString, window: &mut Window, cx: &App) -> Option<(Stateful<Div>, Place)> {
        if this.read(cx).place.is_some() {
            // The keyboard can go elsewhere without a click outside, when a program sends it there.
            let left = this.clone();
            window.on_next_frame(move |window, cx| {
                let s = left.read(cx);
                if s.place.is_some() && !s.focus.contains_focused(window, cx) {
                    Self::close(&left, window, cx);
                }
            });
        }
        let place = this.read(cx).place.filter(|_| !press::behind_dialog(window, cx))?;
        let p = Palette::get(cx);
        let (outside, tab, back) = (this.clone(), this.clone(), this.clone());
        let panel = tokens::raised(v_flex())
            .id((id, "surface"))
            .role(role)
            .aria_label(name)
            .occlude()
            .bg(p.card)
            .border_color(p.border)
            .text_color(p.text)
            .track_focus(&this.read(cx).focus)
            .key_context(KEYS)
            // Leaving with Tab closes it, as in Windows.
            .on_action(move |_: &NextField, window, cx| leave(&tab, false, window, cx))
            .on_action(move |_: &PreviousField, window, cx| leave(&back, true, window, cx))
            .on_mouse_down_out(move |e, window, cx| {
                // The control's own click closes it. Closing here too would let that click open it again.
                if !matches!(place, Place::By(control) if control.contains(&e.position)) {
                    Self::close(&outside, window, cx);
                }
            });
        Some((panel, place))
    }
}

fn leave(open: &Entity<Open>, back: bool, window: &mut Window, cx: &mut App) {
    Open::close(open, window, cx);
    if back { window.focus_prev(cx) } else { window.focus_next(cx) }
}

fn give_back(before: Option<FocusHandle>, window: &mut Window, cx: &mut App) {
    match before.filter(|f| f.is_rendered(window)) {
        Some(f) => f.focus(window, cx),
        None => window.blur(cx),
    }
}

pub(crate) fn float(panel: impl IntoElement, place: Place) -> impl IntoElement {
    let at = match place {
        Place::By(control) => anchored().attach(control, Anchor::BottomLeft).offset(point(px(0.), GAP)),
        Place::At(point) => anchored().position(point),
    };
    deferred(at.snap_to_window_with_margin(gpui::Edges::all(GAP)).child(panel)).with_priority(2)
}

/// Remembers where a control is drawn, so that a surface can open beside it.
pub(crate) fn watch_place(id: &ElementId, window: &mut Window, cx: &mut App) -> (Rc<std::cell::Cell<Bounds<Pixels>>>, impl IntoElement + use<>) {
    let state = window.use_keyed_state((id.clone(), "place"), cx, |_, _| Rc::new(std::cell::Cell::new(Bounds::default())));
    let cell = state.read(cx).clone();
    let seen = cell.clone();
    (cell, gpui::canvas(move |b, _, _| seen.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
}

/// A button that opens a panel with anything in it. Escape or a click outside closes it.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    icon_only: bool,
    width: Pixels,
    content: Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>,
}

impl Popover {
    /// `content` is called only while the panel is open.
    pub fn new<E: IntoElement>(
        id: impl Into<ElementId>, label: impl Into<SharedString>, content: impl Fn(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        Self {
            id: id.into(), label: label.into(), icon: None, icon_only: false, width: px(280.),
            content: Rc::new(move |window, cx| content(window, cx).into_any_element()),
        }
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

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = Open::of(&self.id, window, cx);
        let (place, probe) = watch_place(&self.id, window, cx);
        let panel = Open::surface(&open, self.id.clone(), Role::Dialog, self.label.clone(), window, cx);
        let trigger = trigger(self.id, self.label, self.icon, self.icon_only, false, panel.is_some(), {
            let open = open.clone();
            move |window, cx| toggle(&open, place.get(), None, window, cx)
        });
        let content = panel.is_some().then(|| (self.content)(window, cx));
        div().relative().flex_shrink_0().child(probe).child(trigger).children(panel.zip(content).map(|((panel, place), content)| {
            float(
                panel.w(self.width).p(space::MD).gap(space::SM).child(content).on_key_down(move |e, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        Open::close(&open, window, cx);
                    }
                }),
                place,
            )
        }))
    }
}

pub(crate) fn toggle(open: &Entity<Open>, control: Bounds<Pixels>, active: Option<usize>, window: &mut Window, cx: &mut App) {
    if open.read(cx).place.is_some() {
        Open::close(open, window, cx);
    } else {
        Open::show(open, Place::By(control), active, window, cx);
    }
}

pub(crate) fn trigger(
    id: ElementId, label: SharedString, icon: Option<IconName>, icon_only: bool, compact: bool, open: bool,
    click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    match icon {
        Some(icon) if icon_only => IconButton::new(id, icon, label).expanded(open).on_click(move |_, window, cx| click(window, cx)).into_any_element(),
        icon => {
            let mut button = Button::new(id, label).expanded(open).on_click(move |_, window, cx| click(window, cx));
            if let Some(icon) = icon {
                button = button.icon(icon);
            }
            if compact {
                button = button.compact();
            }
            button.into_any_element()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Confirm,
    /// Confirmed, and the same for what comes after it. Only a dialog with [`Dialog::always`] gives it.
    Always,
    Cancel,
}

type OnAnswer = Rc<dyn Fn(Answer, &mut Window, &mut App)>;

/// A question over the window. Draw it while the question stands. An answer always ends it: take it out of the
/// view in `on_answer`. For a form, keep `confirm_disabled` until what was typed can be accepted.
#[derive(IntoElement)]
pub struct Dialog {
    id: ElementId,
    title: SharedString,
    text: Option<SharedString>,
    content: Option<AnyElement>,
    confirm: SharedString,
    cancel: Option<SharedString>,
    always: Option<SharedString>,
    danger: bool,
    by_hand: bool,
    disabled: bool,
    answer: Option<OnAnswer>,
}

impl Dialog {
    /// `confirm` says what happens, such as "Delete", and not "OK".
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, confirm: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(), title: title.into(), text: None, content: None, confirm: confirm.into(), cancel: None, always: None,
            danger: false, by_hand: false, disabled: false, answer: None,
        }
    }

    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Without a second button, the dialog only informs.
    pub fn cancel(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel = Some(label.into());
        self
    }

    /// What it does cannot be undone. The keyboard starts on the way out.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// A second yes, which counts for the next times too.
    pub fn always(mut self, label: impl Into<SharedString>) -> Self {
        self.always = Some(label.into());
        self
    }

    /// Asked by a program: only a person can say yes, and nothing pressed while it comes up is an answer.
    pub fn by_hand(mut self) -> Self {
        self.by_hand = true;
        self
    }

    pub fn confirm_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_answer(mut self, answer: impl Fn(Answer, &mut Window, &mut App) + 'static) -> Self {
        self.answer = Some(Rc::new(answer));
        self
    }
}

struct Modal {
    scope: FocusHandle,
    before: Option<FocusHandle>,
    since: Instant,
}

/// What a hand was already doing when a question came up ends within this.
const COMING_UP: Duration = Duration::from_millis(700);

/// To the next stop inside `scope`, past the ones behind it.
fn step(scope: &FocusHandle, back: bool, window: &mut Window, cx: &mut App) {
    for _ in 0..1000 {
        if back { window.focus_prev(cx) } else { window.focus_next(cx) }
        if scope.contains_focused(window, cx) && !scope.is_focused(window) {
            return;
        }
    }
    scope.focus(window, cx);
}

/// The keyboard on the first stop, or on the way out. The stops exist once the dialog is drawn.
fn begin(scope: &FocusHandle, danger: bool, window: &mut Window, cx: &mut App) {
    scope.focus(window, cx);
    step(scope, false, window, cx);
    if danger {
        // Cancel comes right before the last stop.
        scope.focus(window, cx);
        step(scope, true, window, cx);
        step(scope, true, window, cx);
    }
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = Palette::get(cx);
        let danger = (self.danger || self.by_hand) && self.cancel.is_some();
        let modal = window.use_keyed_state((self.id.clone(), "modal"), cx, |window, cx| {
            let scope = cx.focus_handle();
            let inside = scope.clone();
            window.on_next_frame(move |window, cx| begin(&inside, danger, window, cx));
            Modal { scope, before: window.focused(cx), since: Instant::now() }
        });
        let scope = modal.read(cx).scope.clone();
        press::opened(&scope, window, cx);
        // A screen reader or an agent can put the keyboard behind the dialog, where Escape would not reach it.
        let (held, again) = (scope.clone(), modal.clone());
        window.on_next_frame(move |window, cx| {
            if held.is_rendered(window) && !held.contains_focused(window, cx) && press::on_top(&held, window, cx) {
                begin(&held, danger, window, cx);
                // A key on its way to what had the keyboard is no answer.
                again.update(cx, |m, _| m.since = Instant::now());
            }
        });
        let answer: OnAnswer = {
            let (answer, by_hand) = (self.answer, self.by_hand);
            Rc::new(move |given, window, cx| {
                if by_hand && modal.read(cx).since.elapsed() < COMING_UP {
                    return;
                }
                let before = modal.update(cx, |m, _| m.before.take());
                give_back(before, window, cx);
                if let Some(f) = &answer {
                    f(given, window, cx);
                }
            })
        };
        let can_cancel = self.cancel.is_some();
        let press = |given: Answer| {
            let answer = answer.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| answer(given, window, cx)
        };
        let yes = |id: &'static str, label: SharedString, given: Answer| {
            let button = Button::new((self.id.clone(), id), label).disabled(self.disabled).on_click(press(given));
            if self.by_hand { button.by_hand() } else { button }
        };
        let buttons = h_flex()
            .justify_end()
            .flex_wrap()
            .flex_none()
            .gap(space::SM)
            .children(self.always.map(|label| yes("always", label, Answer::Always)))
            .children(self.cancel.map(|label| Button::new((self.id.clone(), "cancel"), label).on_click(press(Answer::Cancel))))
            .child(
                yes("confirm", self.confirm, Answer::Confirm).kind(if self.danger { ButtonKind::Danger } else { ButtonKind::Primary }),
            );
        let (room, mut view) = (rf_ui::root::margins(window), window.viewport_size());
        view.width -= room.left + room.right;
        view.height -= room.top + room.bottom;
        let card = tokens::raised(v_flex())
            .w(px(420.).min(view.width - px(32.)))
            .max_h(view.height - px(32.))
            .p(space::LG)
            .gap(space::MD)
            .bg(p.card)
            .border_color(p.border)
            .text_color(p.text)
            .child(typography::LABEL.apply(div()).text_size(px(16.)).flex_none().child(self.title.clone()))
            .children(self.text.clone().map(|t| typography::BODY.apply(div()).flex_none().text_color(p.text_muted).child(crate::prose(t))))
            .children(self.content.map(|c| div().id("content").min_h_0().overflow_y_scroll().child(c)))
            .child(buttons);
        let (next, back) = (scope.clone(), scope.clone());
        // A program that moves the keyboard to the yes would leave the user's next Enter there.
        let strange = move || self.by_hand && !crate::hand::pressed();
        let veil = v_flex()
            .id(self.id)
            .role(Role::AlertDialog)
            .aria_label(self.title)
            .when_some(self.text, |d, t| d.aria_description(t))
            .when(window.is_a11y_active(), |d| d.a11y_synthetic_children(|b| b.parent_node().set_modal()))
            .size_full()
            .w(view.width)
            .h(view.height)
            .rounded(rf_ui::root::corner(window))
            .items_center()
            .justify_center()
            .occlude()
            .bg(dialog::VEIL)
            .track_focus(&scope)
            .key_context(KEYS)
            .on_action(move |_: &NextField, window, cx| if !strange() { step(&next, false, window, cx) })
            .on_action(move |_: &PreviousField, window, cx| if !strange() { step(&back, true, window, cx) })
            .capture_any_mouse_down(move |_, window, cx| if strange() {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_key_down(move |e: &KeyDownEvent, window, cx| {
                // Nothing typed here reaches the view behind.
                cx.stop_propagation();
                if e.keystroke.key == "escape" && !e.is_held {
                    answer(if can_cancel { Answer::Cancel } else { Answer::Confirm }, window, cx);
                }
            })
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(press::Inside::new(card));
        deferred(anchored().position(point(room.left, room.top)).child(veil)).with_priority(1)
    }
}

struct Toast {
    id: usize,
    text: SharedString,
    tone: Tone,
    action: Option<(SharedString, Rc<dyn Fn(&mut Window, &mut App)>)>,
}

/// Short notices in the corner of the window that leave by themselves. Make one per window with
/// `cx.new(|_| Toasts::new("Close"))` and draw it as the last child of the view.
///
/// Only for what the user can miss. What needs an answer is a `Dialog`, what stays true is a `Banner`.
pub struct Toasts {
    close: SharedString,
    shown: Vec<Toast>,
    next: usize,
    hovered: bool,
}

/// More would cover the window.
const MOST: usize = 3;

fn stays(action: bool) -> Duration {
    Duration::from_secs(if action { 8 } else { 4 })
}

impl Toasts {
    /// `close` names the button that takes a notice away.
    pub fn new(close: impl Into<SharedString>) -> Self {
        Self { close: close.into(), shown: Vec::new(), next: 0, hovered: false }
    }

    pub fn show(&mut self, text: impl Into<SharedString>, tone: Tone, cx: &mut Context<Self>) {
        self.add(text.into(), tone, None, cx);
    }

    /// With one thing to do about it, such as "Undo".
    pub fn show_with(
        &mut self, text: impl Into<SharedString>, tone: Tone, label: impl Into<SharedString>,
        act: impl Fn(&mut Window, &mut App) + 'static, cx: &mut Context<Self>,
    ) {
        self.add(text.into(), tone, Some((label.into(), Rc::new(act))), cx);
    }

    fn add(&mut self, text: SharedString, tone: Tone, action: Option<(SharedString, Rc<dyn Fn(&mut Window, &mut App)>)>, cx: &mut Context<Self>) {
        let (id, time) = (self.next, stays(action.is_some()));
        self.next += 1;
        self.shown.push(Toast { id, text, tone, action });
        if self.shown.len() > MOST {
            self.shown.remove(0);
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(time).await;
                // One under the pointer is being read.
                let wait = this.update(cx, |this, cx| {
                    if !this.hovered {
                        this.remove(id, cx);
                    }
                    this.hovered && this.shown.iter().any(|t| t.id == id)
                });
                if !wait.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn remove(&mut self, id: usize, cx: &mut Context<Self>) {
        self.shown.retain(|t| t.id != id);
        // A notice that goes away under the pointer sends no word of it.
        self.hovered &= !self.shown.is_empty();
        cx.notify();
    }
}

impl Render for Toasts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.shown.is_empty() {
            return div().into_any_element();
        }
        let p = Palette::get(cx);
        let speaks = window.is_a11y_active();
        let list = v_flex().id("toasts").gap(space::SM).items_end().on_hover(cx.listener(|this, on, _, _| this.hovered = *on)).children(
            self.shown.iter().map(|t| {
                let id = t.id;
                tokens::raised(typography::BODY.apply(h_flex()))
                    .id(("toast", id))
                    .role(if t.tone == Tone::Danger { Role::Alert } else { Role::Status })
                    .aria_label(t.text.clone())
                    .when(speaks, |d| {
                        d.a11y_synthetic_children(|b| b.parent_node().set_live(gpui::accesskit::Live::Polite))
                    })
                    .occlude()
                    .max_w(px(420.))
                    .pl(space::MD)
                    .pr(space::XS)
                    .py(space::XS)
                    .gap(space::SM)
                    .bg(p.card)
                    .border_color(p.border)
                    .text_color(p.text)
                    .child(t.tone.mark(&p))
                    .child(div().flex_1().min_w_0().child(t.text.clone()))
                    .children(t.action.clone().map(|(label, act)| {
                        Button::new(("act", id), label).kind(ButtonKind::Ghost).on_click(cx.listener(move |this, _, window, cx| {
                            this.remove(id, cx);
                            act(window, cx);
                        }))
                    }))
                    .child(IconButton::new(("close", id), IconName::X, self.close.clone()).on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx))))
            }),
        );
        let view = window.viewport_size();
        let room = rf_ui::root::margins(window);
        deferred(anchored().anchor(Anchor::BottomRight).position(point(view.width - room.right - px(16.), view.height - room.bottom - px(16.))).child(list))
            .with_priority(3)
            .into_any_element()
    }
}
