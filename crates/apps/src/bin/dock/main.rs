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
mod desktop;
mod desktops;
mod displays;
mod edge;
mod emoji;
mod glance;
mod hint;
mod inputs;
mod keys;
mod launcher;
mod look;
mod menu;
mod notices;
mod peek;
mod quick;
mod shell;
mod snapper;
mod sound;
mod startup;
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

/// Turn taskbar hiding on or off at runtime without closing the dock.
fn set_taskbar_hiding(on: bool, cx: &mut App) {
    if apart() {
        return;
    }
    if on {
        let already = {
            let t = cx.global_mut::<Taskbar>();
            t.shown = false;
            if let Some(hider) = &t.hider {
                hider.set_wanted(true);
                true
            } else {
                false
            }
        };
        if already {
            keep_place(kit::style::current().text_scale(), cx);
            return;
        }
        let start = cx.background_executor().spawn(async { win::hide_taskbar() });
        cx.spawn(async move |cx| {
            let hider = start.await;
            let _ = cx.update(|cx| {
                if let Some(hider) = hider {
                    let t = cx.global_mut::<Taskbar>();
                    if t.hider.is_none() {
                        t.shown = false;
                        t.hider = Some(hider);
                        keep_place(kit::style::current().text_scale(), cx);
                    } else {
                        cx.background_executor()
                            .spawn(async move { hider.finish(std::time::Duration::from_secs(3)) })
                            .detach();
                    }
                }
            });
        })
        .detach();
    } else {
        let hider = {
            let t = cx.global_mut::<Taskbar>();
            t.shown = false;
            t.hider.take()
        };
        if let Some(hider) = hider {
            cx.background_executor()
                .spawn(async move { hider.finish(std::time::Duration::from_secs(3)) })
                .detach();
        }
    }
}

/// Keep the place of the dock free of maximised windows, or give it back. Only in the place of Windows' taskbar,
/// or via `WorkAreaKeeper` in native `--shell` mode.
fn keep_place(scale: f32, cx: &App) {
    let (band, edge) = edge::kept(&edge::dock(), scale);
    if let Some(hider) = &cx.global::<Taskbar>().hider {
        hider.set_band_on(band, edge);
    }
    if shell::is_shell() {
        shell::set_band(band, edge, cx);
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
    Inputs,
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

/// Panels grow and shrink with the text in them. On multi-monitor setups, targets the screen containing the pointer.
fn panel_bounds([x, width, height]: [f32; 3]) -> Option<Bounds<Pixels>> {
    let screen = if edge::dock().all_monitors {
        let cur = win::cursor();
        win::displays()
            .into_iter()
            .find(|d| {
                cur.is_some_and(|(cx, cy)| {
                    cx >= d.info.rect.left && cx < d.info.rect.right && cy >= d.info.rect.top && cy < d.info.rect.bottom
                })
            })
            .map(|d| win::screen_of(&d.info))
            .or_else(win::screen)?
    } else {
        win::screen()?
    };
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
    if shell::is_shell_args(args) {
        return "shell";
    }
    match args.first().map(String::as_str) {
        Some("--quit") => "quit",
        Some("--taskbar") | Some("--taskbar-on") => "taskbar-on",
        Some("--taskbar-off") => "taskbar-off",
        Some("--windows") => "windows",
        Some("--clips") => "clips",
        Some("--emoji") => "emoji",
        Some("--displays") => "displays",
        Some("--commands") => "commands",
        Some("--weather") => "weather",
        Some("--inputs") => "inputs",
        Some("--style") => apps::dock::CHANGED,
        Some("--settings") => apps::dock::SETTINGS,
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

/// Whether `setup` has enabled the dock replacement in `HKCU\...\Run\Aversum Dock`.
fn dock_replaced_in_registry() -> bool {
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let name = format!("{} Dock", apps::SUITE);
    windows_registry::CURRENT_USER.open(RUN).ok().and_then(|k| k.get_string(&name).ok()).is_some()
}

/// Pure decision for whether the dock starts with Windows' taskbar hidden.
fn should_hide_taskbar(args: &[String], is_apart: bool, replaced_in_registry: bool) -> bool {
    if is_apart || shell::is_shell_args(args) || args.iter().any(|a| a == "--no-taskbar" || a == "--taskbar-off") {
        return false;
    }
    if args.iter().any(|a| a == "--taskbar" || a == "--taskbar-on") {
        return true;
    }
    replaced_in_registry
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
    if args.iter().any(|a| a == "--desktop-preview") {
        kit::run(|cx| {
            if let Err(e) = desktop::open_preview(cx) {
                eprintln!("the desktop preview did not open: {e:#}");
                cx.quit();
            }
        });
        return;
    }
    let message = message(&args);
    let _guard = match rf_win::single_instance::acquire_app(apps::dock::app_name(), message) {
        rf_win::single_instance::Role::Primary(guard) => guard,
        rf_win::single_instance::Role::Forwarded => return,
    };
    if matches!(message, "quit" | "taskbar-off") {
        return;
    }
    let shell_mode = shell::is_shell_args(&args);
    shell::set_shell_mode(shell_mode);
    let hide = should_hide_taskbar(&args, apart(), dock_replaced_in_registry());
    let hider = hide.then(win::hide_taskbar).flatten();
    kit::run_many(move |cx| {
        cx.set_global(Panels::default());
        cx.set_global(Taskbar { hider, shown: false });
        cx.observe_global::<kit::Palette>(refit_panel).detach();
        cx.on_app_quit(|cx| {
            desktops::restore_all(cx);
            tray::end(cx);
            shell::stop(cx);
            // Give the taskbar back before the process ends.
            if let Some(t) = cx.global_mut::<Taskbar>().hider.take() {
                t.finish(std::time::Duration::from_secs(3));
            }
            async {}
        })
        .detach();
        desktops::init(cx);
        inputs::init(cx);
        if shell_mode {
            let (band, edge) = edge::kept(&edge::dock(), kit::style::current().text_scale());
            shell::start(band, edge, cx);
        }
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
        } else if shell_mode {
            if let Err(e) = desktop::open(cx) {
                eprintln!("the desktop did not open: {e:#}");
            }
            shell::signal_ready(cx);
            startup::run_once_per_sign_in();
        }
        suite::attend::<agents::Agents>(cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn taskbar_messages_do_not_fall_back_to_launcher() {
        assert_eq!(message(&s(&["--taskbar-on"])), "taskbar-on");
        assert_eq!(message(&s(&["--taskbar-off"])), "taskbar-off");
        assert_eq!(message(&s(&["--taskbar"])), "taskbar-on");
        assert_eq!(message(&s(&["--settings"])), apps::dock::SETTINGS);
    }

    #[test]
    fn taskbar_auto_hiding_respects_flags_sandbox_and_registry() {
        // Explicit flags win over registry.
        assert!(should_hide_taskbar(&s(&["--taskbar"]), false, false));
        assert!(should_hide_taskbar(&s(&["--taskbar-on"]), false, false));
        assert!(!should_hide_taskbar(&s(&["--no-taskbar"]), false, true));
        assert!(!should_hide_taskbar(&s(&["--taskbar-off"]), false, true));
        // Isolated test runs (SUITE_DATA_DIR) never hide the real taskbar.
        assert!(!should_hide_taskbar(&s(&["--taskbar"]), true, true));
        assert!(!should_hide_taskbar(&s(&[]), true, true));
        // Plain start follows the registry state.
        assert!(should_hide_taskbar(&s(&[]), false, true));
        assert!(!should_hide_taskbar(&s(&[]), false, false));
        // Native shell mode never uses Explorer's TaskbarHider.
        assert!(!should_hide_taskbar(&s(&["--shell"]), false, true));
        assert!(!should_hide_taskbar(&s(&["--shell", "--mode", "shell"]), false, true));
        assert_eq!(message(&s(&["--shell", "--mode", "shell"])), "shell");
    }
}
