//! From process start to a styled window.

use gpui::{
    AnyWindowHandle, App, Bounds, Entity, IntoElement, ParentElement, Pixels, Render, SharedString, Size, Styled,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use rf_ui::{
    IconAssets, Interface, root,
    title_bar::{self, Labels, Surface, TitleBar},
    tokens::caption,
    v_flex,
};

use crate::Palette;

/// Accessible names of the caption buttons.
pub mod labels {
    use rf_ui::title_bar::Labels;

    pub const EN: Labels = Labels { minimize: "Minimize", maximize: "Maximize", restore: "Restore", close: "Close" };
    pub const PT_BR: Labels =
        Labels { minimize: "Minimizar", maximize: "Maximizar", restore: "Restaurar", close: "Fechar" };
}

/// Start the app. `launch` opens the first window. The process ends with the last one.
pub fn run(launch: impl FnOnce(&mut App) + 'static) {
    gpui_platform::application().with_assets(IconAssets).run(move |cx| {
        rf_ui::init(cx, Interface::Workspace);
        crate::style::load();
        Palette::follow(cx.window_appearance(), cx);
        crate::style::follow(cx, restyle);
        launch(cx);
        cx.activate(true);
    });
}

/// Marks the windows with no frame.
#[derive(Default)]
struct Popups(std::collections::HashSet<gpui::WindowId>);

impl gpui::Global for Popups {}

/// Every window in the shared look, after it changed.
fn restyle(cx: &mut App) {
    Palette::follow(cx.window_appearance(), cx);
    // Later: the window that made the change may still be handling its event.
    cx.defer(|cx| {
        for window in cx.windows() {
            let bare = cx.default_global::<Popups>().0.contains(&window.window_id());
            let _ = window.update(cx, |_, window, _| if bare { crate::style::fit(window) } else { crate::style::dress(window) });
        }
        cx.refresh_windows();
    });
}

/// Open a blurred window that follows the system's light and dark modes.
pub fn open<V: Render>(
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<(AnyWindowHandle, Entity<V>)> {
    let title = title.into();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
        window_background: crate::style::backdrop(),
        window_min_size: Some(gpui::size(size.width * 0.6, size.height * 0.6)),
        ..title_bar::window_options()
    };
    root::open(options, cx, move |window, cx| {
        window.set_window_title(&title);
        crate::style::dress(window);
        window.observe_window_appearance(|window, cx| Palette::follow(window.appearance(), cx)).detach();
        build(window, cx)
    })
}

/// Open a blurred surface with no title bar that stays above other windows and out of the taskbar: a dock, a
/// menu, a panel. `bounds` is in logical pixels on the primary display. Fill the view with `Palette::window`.
/// The view closes itself, for example when its window stops being active.
pub fn popup<V: Render>(
    bounds: Bounds<Pixels>,
    focus: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<(AnyWindowHandle, Entity<V>)> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Blurred,
        ..Default::default()
    };
    root::open(options, cx, move |window, cx| {
        crate::style::fit(window);
        let id = window.window_handle().window_id();
        cx.default_global::<Popups>().0.insert(id);
        window.observe_window_appearance(|window, cx| Palette::follow(window.appearance(), cx)).detach();
        build(window, cx)
    })
}

/// The Win32 handle of a window, or 0 elsewhere.
pub fn hwnd(window: &Window) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

/// The window's ground, a title bar with `bar` in it, and `body` below.
pub fn frame(labels: Labels, bar: impl IntoElement, body: impl IntoElement, cx: &App) -> impl IntoElement {
    let p = Palette::get(cx);
    let bar = Windowed(title_bar(labels, bar, cx).into_any_element());
    v_flex().size_full().bg(p.window).text_color(p.text).child(bar).child(body)
}

/// What a window has and a full screen does not.
#[derive(IntoElement)]
struct Windowed(gpui::AnyElement);

impl gpui::RenderOnce for Windowed {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        if window.is_fullscreen() { gpui::Empty.into_any_element() } else { self.0 }
    }
}

/// The title bar alone, with no fill, for a view that lays out its own ground. A window drawn by someone else, such
/// as a web page, sits under ours and shows only where nothing is painted.
pub fn title_bar(labels: Labels, bar: impl IntoElement, cx: &App) -> impl IntoElement {
    let p = Palette::get(cx);
    TitleBar {
        surface: Surface::Window {
            background: gpui::transparent_black(),
            text: p.text_muted,
            hover: p.hover,
            pressed: p.pressed,
        },
        labels,
        height: caption::HEIGHT,
        content: bar.into_any_element(),
    }
}
