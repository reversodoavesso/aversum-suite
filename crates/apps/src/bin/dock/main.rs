//! One small process: the dock, the launcher and the quick settings.
//!
//! `--taskbar` also hides Windows' taskbar while the dock runs. Without it the dock only floats above.
//! `--windows` shows every window and `--step left` moves the one in front, and `--volume up` (or `down`, `mute`)
//! turns the sound, `--style` reads `dock.json` again, and `--peek 2` shows the windows of the second app for a moment, all in the dock that already runs.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod agents;
mod bar;
mod blue;
mod clips;
mod commands;
mod displays;
mod edge;
mod emoji;
mod glance;
mod hint;
mod keys;
mod launcher;
mod look;
mod menu;
mod notices;
mod peek;
mod quick;
mod snapper;
mod sound;
mod switcher;
mod tiler;
mod tray;
mod weather;
mod wifi;
mod win;
mod zone;

use gpui::{AnyWindowHandle, App, Bounds, Entity, Global, Pixels, Render, Window};

const HOTKEYS: [&str; 2] = ["alt-space", "ctrl-alt-space"];

/// The programs open at once also after the PC started again: Windows examines them now, and not when the user opens one.
fn ready() {
    let _ = std::thread::Builder::new().name("ready".into()).spawn(|| {
        // After the dock itself is on screen.
        std::thread::sleep(std::time::Duration::from_secs(5));
        let mut setup = std::process::Command::new(match std::env::current_exe() { Ok(here) => here.with_file_name("setup.exe"), Err(_) => return });
        std::os::windows::process::CommandExt::creation_flags(&mut setup, 0x0800_0000 /* CREATE_NO_WINDOW */ | 0x4000 /* BELOW_NORMAL_PRIORITY_CLASS */);
        if let Err(e) = setup.arg("ready").status() {
            eprintln!("the programs were not made ready: {e}");
        }
    });
}

/// A dock with data of its own is a test: it leaves the keyboard and Windows' settings alone.
fn apart() -> bool {
    std::env::var_os("SUITE_DATA_DIR").is_some()
}


/// The panel on screen. One at a time.
#[derive(Default)]
struct Panels {
    open: Option<(Kind, AnyWindowHandle)>,
    /// Centre, width and height it was asked for, at the usual text size.
    asked: [f32; 3],
}

impl Global for Panels {}

/// Windows' taskbar while the dock hides it. The user can have it back for a moment, for the icons beside its clock.
struct Taskbar {
    hider: Option<rf_win::taskbar_hide::TaskbarHider>,
    shown: bool,
}

impl Global for Taskbar {}

/// Whether Windows' taskbar shows, or none when it is not the dock's to hide.
fn taskbar_shown(cx: &App) -> Option<bool> {
    let t = cx.global::<Taskbar>();
    t.hider.is_some().then_some(t.shown)
}

fn show_taskbar(on: bool, cx: &mut App) {
    let t = cx.global_mut::<Taskbar>();
    t.shown = on;
    if let Some(hider) = &t.hider {
        hider.set_wanted(!on);
    }
}

/// Keep the place of the dock free of maximised windows, or give it back. Only in the place of Windows' taskbar.
fn keep_place(scale: f32, cx: &App) {
    if let Some(hider) = &cx.global::<Taskbar>().hider {
        let (band, edge) = edge::kept(&edge::dock(), scale);
        hider.set_band_on(band, edge);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Launcher,
    Quick,
    Notices,
    Look,
    Wifi,
    Sound,
    Blue,
    Clips,
    Emoji,
    Displays,
    Commands,
    Weather,
    Menu,
    More,
    Tray,
}

fn panel_open(cx: &App) -> bool {
    cx.global::<Panels>().open.is_some()
}

/// Our settings app, where it is installed.
fn our_settings() -> Option<std::path::PathBuf> {
    apps::beside("settings.exe", "Settings.exe")
}

/// What Windows has for a page of ours.
fn windows_page(page: &str) -> &'static str {
    match page {
        "display" => "ms-settings:display",
        "sound" => "ms-settings:sound",
        "network" => "ms-settings:network",
        "devices" => "ms-settings:bluetooth",
        "dock" => "ms-settings:taskbar",
        _ => "ms-settings:",
    }
}

/// A page of our settings, or the one of Windows where ours are not installed.
fn open_settings(page: &'static str, cx: &mut App) {
    close_panel(cx);
    match our_settings() {
        Some(exe) => cx.background_executor().spawn(async move {
            if let Err(e) = std::process::Command::new(exe).arg(page).spawn() {
                eprintln!("the settings did not open: {e}");
            }
        }).detach(),
        None => cx.open_url(windows_page(page)),
    }
}

/// Our task manager, or the one of Windows where ours is not installed.
fn open_tasks(cx: &mut App) {
    close_panel(cx);
    match apps::beside("tasks.exe", "Tasks.exe") {
        Some(exe) => cx.background_executor().spawn(async move {
            if let Err(e) = std::process::Command::new(exe).spawn() {
                eprintln!("the task manager did not open: {e}");
            }
        }).detach(),
        None => bar::Bar::act(rf_win::dock::model::ClickAction::Start, Some(rf_win::dock::taskmgr::launch()), cx),
    }
}

fn close_panel(cx: &mut App) {
    if let Some((_, window)) = cx.global_mut::<Panels>().open.take() {
        // Later: the window may be the one handling this event.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        });
    }
}

/// Open a panel of `width` by `height` that stands on the dock, centred on `x` along its edge. The same button closes it.
fn toggle_panel<V: Render>(
    kind: Kind, x: f32, width: f32, height: f32, cx: &mut App, build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) {
    let same = cx.global::<Panels>().open.as_ref().is_some_and(|(k, _)| *k == kind && kind != Kind::Menu);
    hint::hide(cx);
    close_panel(cx);
    if same {
        return;
    }
    let Some(bounds) = panel_bounds([x, width, height]) else { return };
    match kit::popup(bounds, true, cx, build) {
        Ok((window, _)) => {
            let panels = cx.global_mut::<Panels>();
            (panels.open, panels.asked) = (Some((kind, window)), [x, width, height]);
            let _ = window.update(cx, |_, window, _| {
                let hwnd = kit::hwnd(window);
                rf_win::window::bring_to_front(hwnd);
            });
        }
        Err(e) => eprintln!("{kind:?} did not open: {e:#}"),
    }
}

/// Panels grow and shrink with the text in them.
fn panel_bounds([x, width, height]: [f32; 3]) -> Option<Bounds<Pixels>> {
    let screen = win::screen()?;
    let scale = kit::style::current().text_scale();
    Some(edge::beside(&screen, &edge::dock(), x, width * scale, height * scale))
}

/// Fit the open panel to a new text size.
fn refit_panel(cx: &mut App) {
    cx.defer(|cx| {
        let panels = cx.global::<Panels>();
        let (Some((_, window)), Some(bounds), Some(screen)) = (panels.open, panel_bounds(panels.asked), win::screen()) else { return };
        if let Ok(hwnd) = window.update(cx, |_, window, _| kit::hwnd(window)) {
            win::place(hwnd, edge::device(bounds, screen.scale));
        }
    });
}

/// Every panel closes when the user turns to something else.
fn close_when_left<V: Render>(window: &mut Window, cx: &mut gpui::Context<V>) {
    let mut seen = window.is_window_active();
    cx.observe_window_activation(window, move |_, window, cx| {
        if window.is_window_active() {
            seen = true;
        } else if seen {
            let this = window.window_handle();
            if cx.global::<Panels>().open.as_ref().is_some_and(|(_, w)| *w == this) {
                cx.global_mut::<Panels>().open = None;
            }
            window.remove_window();
        }
    })
    .detach();
}

/// What a second start asks of the dock that runs.
fn message(args: &[String]) -> &str {
    const PEEKS: [&str; 9] = ["peek-1", "peek-2", "peek-3", "peek-4", "peek-5", "peek-6", "peek-7", "peek-8", "peek-9"];
    match args.first().map(String::as_str) {
        Some("--quit") => "quit",
        Some("--windows") => "windows",
        Some("--clips") => "clips",
        Some("--emoji") => "emoji",
        Some("--displays") => "displays",
        Some("--commands") => "commands",
        Some("--weather") => "weather",
        Some("--style") => apps::dock::CHANGED,
        // For the window in front, as Win and an arrow do.
        Some("--step") => args.get(1).map(String::as_str).filter(|s| side(s).is_some()).unwrap_or("launcher"),
        Some("--peek") => args.get(1).and_then(|n| n.parse::<usize>().ok()).and_then(|n| PEEKS.get(n.wrapping_sub(1)).copied()).unwrap_or("launcher"),
        Some("--volume") => match args.get(1).map(String::as_str) {
            Some("up") => "volume-up",
            Some("down") => "volume-down",
            Some("mute") => "volume-mute",
            _ => "launcher",
        },
        _ => "launcher",
    }
}

fn volume_key(message: &str) -> Option<rf_win::winkey::queue::VolumeKey> {
    use rf_win::winkey::queue::VolumeKey;
    Some(match message {
        "volume-up" => VolumeKey::Up,
        "volume-down" => VolumeKey::Down,
        "volume-mute" => VolumeKey::Mute,
        _ => return None,
    })
}

fn side(name: &str) -> Option<apps::tiling::Side> {
    use apps::tiling::Side;
    Some(match name {
        "left" => Side::Left,
        "right" => Side::Right,
        "up" => Side::Up,
        "down" => Side::Down,
        _ => return None,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let message = message(&args);
    let _guard = match rf_win::single_instance::acquire_app(apps::dock::app_name(), message) {
        rf_win::single_instance::Role::Primary(guard) => guard,
        rf_win::single_instance::Role::Forwarded => return,
    };
    if message == "quit" {
        return;
    }
    let hider = args.iter().any(|a| a == "--taskbar").then(win::hide_taskbar).flatten();
    kit::run_many(move |cx| {
        cx.set_global(Panels::default());
        cx.set_global(Taskbar { hider, shown: false });
        cx.observe_global::<kit::Palette>(refit_panel).detach();
        cx.on_app_quit(|cx| {
            tray::end(cx);
            // Give the taskbar back before the process ends.
            if let Some(t) = cx.global_mut::<Taskbar>().hider.take() {
                t.finish(std::time::Duration::from_secs(3));
            }
            async {}
        })
        .detach();
        // Alarms ring with the clock closed.
        apps::ring::keep();
        apps::plan::keep_watch();
        if !apart() {
            apps::updates::keep_watch();
            ready();
        }
        launcher::load(cx);
        clips::init(cx);
        weather::init(cx);
        if let Err(e) = bar::open(cx) {
            eprintln!("the dock did not open: {e:#}");
            cx.quit();
        }
        suite::attend::<agents::Agents>(cx);
    });
}
