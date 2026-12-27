//! What a screen reader, a test or an agent does to a control reaches that control and nothing else.
//!
//! Left alone, the toolkit turns such a press into a click at the control's place on screen, which lands on
//! whatever covers it, and does nothing at all to open or close. Every control of the kit listens for itself.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, Element, ElementId, FocusHandle, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Stateful, StatefulInteractiveElement, Window,
    accesskit::{Action, ActionData},
};

thread_local! {
    /// Whether what is being drawn now is inside a dialog.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// The dialog open in each window. One that is no longer drawn does not count.
#[derive(Default)]
struct Modals(Vec<FocusHandle>);
impl gpui::Global for Modals {}

pub(crate) fn opened(scope: &FocusHandle, window: &Window, cx: &mut App) {
    let open = &mut cx.default_global::<Modals>().0;
    open.retain(|f| f == scope || f.is_rendered(window));
    if !open.contains(scope) {
        open.push(scope.clone());
    }
}

/// Whether a question is open in this window: another one would lie over it.
pub fn dialog_open(window: &Window, cx: &App) -> bool {
    !reachable(false, window, cx)
}

/// Of the dialogs open in this window, the last one has the keyboard. Two that take it from each other would never end.
pub(crate) fn on_top(scope: &FocusHandle, window: &Window, cx: &App) -> bool {
    cx.try_global::<Modals>().and_then(|m| m.0.iter().rev().find(|f| f.is_rendered(window))).is_none_or(|f| f == scope)
}

/// A person cannot press what is behind a dialog, so a program cannot either.
fn reachable(inside: bool, window: &Window, cx: &App) -> bool {
    inside || !cx.try_global::<Modals>().is_some_and(|m| m.0.iter().any(|f| f.is_rendered(window)))
}

/// The same for what is being drawn now: a menu left open does not stay over a dialog.
pub(crate) fn behind_dialog(window: &Window, cx: &App) -> bool {
    !reachable(INSIDE.get(), window, cx)
}

pub(crate) trait Press: StatefulInteractiveElement + Sized {
    /// A click, by whatever means.
    fn on_press(self, press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let press = Rc::new(press);
        self.on_click({
            let press = press.clone();
            move |e, window, cx| press(e, window, cx)
        })
        .on_order(Action::Click, move |window, cx| press(&ClickEvent::default(), window, cx))
    }

    /// Asked to open or to close, a control that has been told its state does the same: the other one.
    fn on_expand(self, toggle: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let toggle = Rc::new(toggle);
        let close = toggle.clone();
        self.on_order(Action::Expand, move |window, cx| toggle(window, cx)).on_order(Action::Collapse, move |window, cx| close(window, cx))
    }

    fn on_number(self, set: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        let inside = INSIDE.get();
        self.on_a11y_action(Action::SetValue, move |data, window, cx| {
            if let Some(ActionData::NumericValue(v)) = data
                && v.is_finite()
                && reachable(inside, window, cx)
            {
                set(*v, window, cx);
            }
        })
    }

    fn on_order(self, action: Action, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let inside = INSIDE.get();
        self.on_a11y_action(action, move |_, window, cx| {
            if reachable(inside, window, cx) {
                f(window, cx);
            }
        })
    }
}
impl Press for Stateful<Div> {}

/// Marks what a dialog holds.
pub(crate) struct Inside(AnyElement);

impl Inside {
    pub fn new(content: impl IntoElement) -> Self {
        Self(content.into_any_element())
    }
}

fn marked<R>(f: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            INSIDE.set(self.0);
        }
    }
    let _back = Back(INSIDE.replace(true));
    f()
}

impl Element for Inside {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (marked(|| self.0.request_layout(window, cx)), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        marked(|| { self.0.prepaint(window, cx); });
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        marked(|| self.0.paint(window, cx));
    }
}
