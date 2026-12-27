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

    /// In the user's language.
    pub fn user() -> Labels {
        Labels { minimize: t!("Minimizar"), maximize: t!("Maximizar"), restore: t!("Restaurar"), close: t!("Fechar") }
    }
}

/// Start an app with one window, which `launch` opens. The process ends with it.
pub fn run(launch: impl FnOnce(&mut App) + 'static) {
    #[cfg(windows)]
    crate::fast_start::ask();
    run_many(|cx| {
        launch(cx);
        #[cfg(windows)]
        crate::fast_start::remember(cx);
    });
}

/// Start an app that has more than one window. The process ends with the last one.
pub fn run_many(launch: impl FnOnce(&mut App) + 'static) {
    gpui_platform::application().with_assets(IconAssets).run(move |cx| {
        rf_ui::init(cx, Interface::Workspace);
        crate::palette::bring_font(cx);
        crate::style::load();
        gpui::set_layout_rtl(lang::is_rtl());
        Palette::follow(cx.window_appearance(), cx);
        crate::style::follow(cx, restyle);
        launch(cx);
        cx.activate(true);
    });
}

/// The windows with no frame, and whether each lies flush against an edge of the screen.
#[derive(Default)]
struct Popups(std::collections::HashMap<gpui::WindowId, bool>);

impl gpui::Global for Popups {}

/// Every window in the shared look, after it changed.
fn restyle(cx: &mut App) {
    gpui::set_layout_rtl(lang::is_rtl());
    Palette::follow(cx.window_appearance(), cx);
    // Later: the window that made the change may still be handling its event.
    cx.defer(|cx| {
        for window in cx.windows() {
            let bare = cx.default_global::<Popups>().0.get(&window.window_id()).copied();
            let _ = window.update(cx, |_, window, _| match bare {
                Some(flush) => fit(window, flush),
                None => crate::style::dress(window),
            });
        }
        cx.refresh_windows();
    });
}

fn fit(window: &mut Window, flush: bool) {
    crate::style::fit(window);
    if flush {
        crate::style::frame_corners(hwnd(window), crate::style::Corners::Square);
    }
}

/// A [`popup`] that touches the edges of the screen has square corners, whatever the look is.
pub fn flush(window: &mut Window, on: bool, cx: &mut App) {
    cx.default_global::<Popups>().0.insert(window.window_handle().window_id(), on);
    fit(window, on);
}

/// Open a blurred window that follows the system's light and dark modes.
pub fn open<V: Render>(
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<(AnyWindowHandle, Entity<V>)> {
    open_at(title, size, None, cx, build)
}

/// [`open`] where the window was before. With no place it opens in the middle, `size` large.
pub fn open_at<V: Render>(
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    place: Option<WindowBounds>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<(AnyWindowHandle, Entity<V>)> {
    opened(title.into(), size, place, true, cx, build)
}

/// [`open`] for a question or a notice: it keeps the size it was given, so whoever tiles windows, our dock too, leaves it alone.
pub fn open_fixed<V: Render>(
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<(AnyWindowHandle, Entity<V>)> {
    opened(title.into(), size, None, false, cx, build)
}

fn opened<V: Render>(
    title: SharedString,
    size: Size<Pixels>,
    place: Option<WindowBounds>,
    is_resizable: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<(AnyWindowHandle, Entity<V>)> {
    let whole = |part: f32| gpui::size(size.width * part + root::margin(), size.height * part + root::margin());
    // No larger than the screen, the smallest size too: a larger one would win.
    let middle = Bounds::centered(None, whole(1.), cx);
    let options = WindowOptions {
        window_bounds: Some(place.unwrap_or(WindowBounds::Windowed(middle))),
        window_background: crate::style::backdrop(),
        window_min_size: Some(if is_resizable { whole(0.6) } else { middle.size }),
        is_resizable,
        ..title_bar::window_options()
    };
    root::open_rounded(options, cx, move |window, cx| {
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
        cx.default_global::<Popups>().0.insert(id, false);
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
    Ground(v_flex().size_full().bg(p.window).text_color(p.text).child(bar).child(body))
}

/// What a window stands on, with the corners of the window where it is we who draw them.
#[derive(IntoElement)]
struct Ground(gpui::Div);

impl gpui::RenderOnce for Ground {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // Inside the line around the window.
        self.0.rounded((root::corner(window) - rf_ui::tokens::BORDER).max(gpui::px(0.)))
    }
}

/// The window's ground and `body` alone, for a window whose title the system already shows: [`titled_by_system`].
pub fn plain_frame(body: impl IntoElement, cx: &App) -> impl IntoElement {
    let p = Palette::get(cx);
    v_flex().size_full().bg(p.window).text_color(p.text).child(body)
}

/// Whether the system draws a bar of its own above the window, with its title and buttons. We ask it not to, and a desktop of Linux that
/// is very plain, or that keeps to its own, does so all the same.
pub fn titled_by_system(window: &Window) -> bool {
    cfg!(target_os = "linux") && matches!(window.window_decorations(), gpui::Decorations::Server)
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
