//! The Windows key and Alt+Tab, answered by the dock. The layer that listens is `rf_win::winkey`: it lets every key through when this
//! process stops answering for a second, so a dock that hangs never takes the keyboard with it.

use crate::{bar::TheBar, switcher};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, Global, Task};
use rf_win::{
    switcher::chord::{Dir, Effect},
    winkey::{Combo, KeyService, Posted, shared::{HEARTBEAT_EVERY_MS, Shared}},
};
use std::{path::PathBuf, sync::Arc, time::Duration};

/// What the dock answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub keys: bool,
    pub switcher: bool,
    pub snap: bool,
    pub shell: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Presence {
    files: bool,
    capture: bool,
    settings: bool,
    tasks: bool,
}

struct Keys {
    wanted: Wanted,
    presence: Presence,
    launcher_hotkey: Option<&'static str>,
    shared: Option<Arc<Shared>>,
    /// Ends the layer when it goes.
    _beat: Task<()>,
    _posts: Task<()>,
}

impl Global for Keys {}

fn publish_status(w: Wanted, p: Presence, hook_active: bool, launcher_hotkey: Option<&'static str>, cx: &App) {
    let snap = apps::shortcuts::build_snapshot(apps::shortcuts::RuntimeInputs {
        keys_on: w.keys,
        switcher_on: w.switcher,
        snap_on: w.snap,
        shell_mode: w.shell,
        hook_active,
        has_files: p.files,
        has_capture: p.capture,
        has_settings: p.settings,
        has_tasks: p.tasks,
        launcher_hotkey,
    });
    cx.background_executor().spawn(async move { apps::shortcuts::save_snapshot(&snap) }).detach();
}

/// Records the global launcher hotkey chosen by the dock so Settings can show conflicts/fallbacks.
pub fn record_launcher_hotkey(hotkey: Option<&'static str>, cx: &mut App) {
    if cx.has_global::<Keys>() {
        let (w, p, active) = {
            let keys = cx.global_mut::<Keys>();
            keys.launcher_hotkey = hotkey;
            (keys.wanted, keys.presence, keys.shared.is_some())
        };
        publish_status(w, p, active, hotkey, cx);
    } else if !crate::apart() {
        let p = Presence::read();
        publish_status(Wanted::default(), p, false, hotkey, cx);
    }
}

/// Our file manager, when it is installed beside the dock.
fn files() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("current").join(format!("{}.exe", apps::SUITE))).filter(|p| p.exists())
}

/// Our screen capture app, when it is installed beside the dock.
fn capture() -> Option<PathBuf> {
    apps::beside("capture.exe", "Capture.exe")
}

/// Our task manager, when it is installed beside the dock.
fn tasks() -> Option<PathBuf> {
    apps::beside("tasks.exe", "Tasks.exe")
}

fn replace_flag(id: &str) -> Option<bool> {
    let key = format!(r"Software\{}\Replace", apps::SUITE);
    let value = windows_registry::CURRENT_USER.open(key).ok()?.get_string(id).ok()?;
    match value.as_str() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

fn replace_allows(id: &str) -> bool {
    replace_flag(id).unwrap_or(true)
}

impl Presence {
    fn read() -> Self {
        let files_on = files().is_some()
            && replace_flag("suitefiles").unwrap_or_else(|| rf_win::default_fm::is_enabled(r"Software\Classes"));
        Self {
            files: files_on,
            capture: capture().is_some() && replace_allows("capture"),
            settings: crate::our_settings().is_some() && replace_allows("settings"),
            tasks: tasks().is_some() && replace_allows("tasks"),
        }
    }
}

fn tell(shared: &Shared, w: Wanted, p: Presence) {
    shared.set_combos(w.keys && w.shell);
    shared.set_digits(w.keys);
    shared.set_search(w.keys);
    shared.set_panels(w.keys, w.keys);
    shared.set_win_e(w.keys && p.files);
    shared.set_windows(w.keys && w.snap, w.keys && w.switcher);
    shared.set_settings(w.keys && p.settings);
    shared.set_snip(w.keys && p.capture);
    shared.set_print_screen(w.keys && p.capture);
    shared.set_task_manager(w.keys && p.tasks);
    shared.set_displays(w.keys);
    shared.set_system_menu(w.keys);
    shared.set_run(w.keys);
    shared.set_volume(w.keys);
    shared.set_history(w.keys);
    shared.set_emoji(w.keys);
    shared.set_wanted(w.keys, w.switcher);
}

/// Start, stop or change what is answered.
pub fn set(wanted: Wanted, cx: &mut App) {
    if crate::apart() {
        return;
    }
    if !wanted.keys && !wanted.switcher {
        let prev_hotkey = cx.try_global::<Keys>().and_then(|k| k.launcher_hotkey);
        if cx.has_global::<Keys>() {
            cx.remove_global::<Keys>();
        }
        publish_status(wanted, Presence::default(), false, prev_hotkey, cx);
        return;
    }
    let read_presence = cx.background_executor().spawn(async { Presence::read() });
    if cx.has_global::<Keys>() {
        cx.global_mut::<Keys>().wanted = wanted;
        cx.spawn(async move |cx| {
            let presence = read_presence.await;
            let _ = cx.update(|cx| {
                if cx.has_global::<Keys>() {
                    let (w, active, hk) = {
                        let keys = cx.global_mut::<Keys>();
                        keys.presence = presence;
                        if let Some(shared) = &keys.shared {
                            tell(shared, keys.wanted, keys.presence);
                        }
                        (keys.wanted, keys.shared.is_some(), keys.launcher_hotkey)
                    };
                    publish_status(w, presence, active, hk, cx);
                }
            });
        })
        .detach();
        return;
    }
    let (tx, mut rx) = mpsc::unbounded();
    let _posts = cx.spawn(async move |cx| {
        while let Some(p) = rx.next().await {
            cx.update(|cx| answer(p, cx));
        }
    });
    // Installing the hook can wait on Windows, so it is done there. Only this thread says that it is alive.
    let (tick, mut ticks) = mpsc::unbounded::<()>();
    let (report, mut reports) = mpsc::unbounded::<(Arc<Shared>, bool)>();
    cx.background_executor().spawn(async move {
        let mut service = KeyService::system(Arc::new(move |p| {
            let _ = tx.unbounded_send(p);
        }), false);
        if let Err(e) = service.start_disarmed() {
            eprintln!("the Windows key stays with Windows: {e:#}");
        }
        let Some(shared) = service.shared() else { return };
        loop {
            shared.set_remote(rf_win::winkey::remote::foreground_is_remote_client());
            let full = rf_win::dock::fullscreen::exclusive_d3d();
            if report.unbounded_send((shared.clone(), full)).is_err() || ticks.next().await.is_none() {
                break;
            }
            service.check_hook();
        }
    })
    .detach();
    let _beat = cx.spawn(async move |cx| {
        while let Some((shared, full)) = reports.next().await {
            cx.update(|cx| {
                shared.beat(full);
                let publish = {
                    let keys = cx.global_mut::<Keys>();
                    if keys.shared.is_none() {
                        tell(&shared, keys.wanted, keys.presence);
                        keys.shared = Some(shared);
                        Some((keys.wanted, keys.presence, keys.launcher_hotkey))
                    } else {
                        None
                    }
                };
                if let Some((w, p, hk)) = publish {
                    publish_status(w, p, true, hk, cx);
                }
            });
            cx.background_executor().timer(Duration::from_millis(HEARTBEAT_EVERY_MS)).await;
            if tick.unbounded_send(()).is_err() {
                break;
            }
        }
    });
    cx.set_global(Keys { wanted, presence: Presence::default(), launcher_hotkey: None, shared: None, _beat, _posts });
    cx.spawn(async move |cx| {
        let presence = read_presence.await;
        let _ = cx.update(|cx| {
            if cx.has_global::<Keys>() {
                let (w, active, hk) = {
                    let keys = cx.global_mut::<Keys>();
                    keys.presence = presence;
                    if let Some(shared) = &keys.shared {
                        tell(shared, keys.wanted, keys.presence);
                    }
                    (keys.wanted, keys.shared.is_some(), keys.launcher_hotkey)
                };
                publish_status(w, presence, active, hk, cx);
            }
        });
    })
    .detach();
}

/// The switcher of this opening is gone, however that came about: its keys are the user's again.
pub fn chord_closed(seq: u16, cx: &App) {
    if let Some(shared) = cx.try_global::<Keys>().and_then(|k| k.shared.as_ref()) {
        shared.chord_closed(seq);
    }
}

fn answer(posted: Posted, cx: &mut App) {
    let bar = cx.try_global::<TheBar>().and_then(|b| b.0.upgrade());
    match posted {
        Posted::StartTap | Posted::WinCombo(Combo::Search) => {
            switcher::close(None, cx);
            crate::launcher::toggle(cx);
        }
        Posted::WinCombo(Combo::ControlCentre) => {
            if let Some(bar) = bar {
                crate::bar::open_quick(bar, cx);
            }
        }
        Posted::WinCombo(Combo::Notifications) => {
            if let Some(bar) = bar {
                crate::bar::open_notices(bar, cx);
            }
        }
        Posted::WinCombo(Combo::Settings) => crate::open_settings("display", cx),
        Posted::TaskManager => crate::open_tasks(cx),
        Posted::Volume(key) => {
            if let Some(bar) = bar {
                crate::bar::turn_volume(&bar, key, cx);
            }
        }
        Posted::WinCombo(Combo::App(n)) => {
            if let Some(bar) = bar {
                let app = bar.read(cx).nth(usize::from(n));
                if let Some(app) = app {
                    crate::bar::Bar::press(&app, cx);
                }
            }
        }
        Posted::WinCombo(Combo::Explorer) => {
            if let Some(exe) = files() {
                cx.background_executor().spawn(async move {
                    if let Err(e) = std::process::Command::new(exe).spawn() {
                        eprintln!("the file manager did not open: {e}");
                    }
                })
                .detach();
            }
        }
        Posted::WinCombo(Combo::Arrow(dir)) => {
            use apps::tiling::Side;
            let side = match dir {
                Dir::Left => Side::Left,
                Dir::Right => Side::Right,
                Dir::Up => Side::Up,
                Dir::Down => Side::Down,
            };
            if let Some(bar) = bar {
                bar.read(cx).step(side);
            }
        }
        Posted::WinCombo(Combo::TaskView) => switcher::overview(cx),
        Posted::WinCombo(Combo::InputPanel(rf_win::shellhost::input_panel::View::Clipboard)) => crate::clips::toggle_at_center(cx),
        Posted::WinCombo(Combo::InputPanel(rf_win::shellhost::input_panel::View::Emoji)) => crate::emoji::toggle_at_center(cx),
        Posted::WinCombo(Combo::SystemMenu) => crate::commands::toggle_at_center(cx),
        Posted::WinCombo(Combo::Displays) => crate::displays::toggle_at_center(cx),
        Posted::WinCombo(Combo::Run) => crate::launcher::toggle(cx),
        Posted::WinCombo(Combo::Desktop) => crate::shell::toggle_show_desktop(),
        Posted::WinCombo(Combo::NextLayout) => {
            cx.background_executor()
                .spawn(async {
                    let _ = rf_win::shellhost::input_panel::next_keyboard_layout();
                })
                .detach();
        }
        Posted::WinCombo(Combo::Snip) => {
            if let Some(exe) = capture() {
                cx.background_executor().spawn(async move {
                    if let Err(e) = std::process::Command::new(exe).spawn() {
                        eprintln!("the capture app did not open: {e}");
                    }
                })
                .detach();
            }
        }
        Posted::Chord { effect: Effect::Open { scope, backwards }, seq } => {
            switcher::open(scope, backwards, Some(seq), cx);
        }
        Posted::Chord { effect, .. } => switcher::apply(effect, cx),
        Posted::Lost => switcher::close(None, cx),
        // The others are never asked for.
        _ => {}
    }
}
