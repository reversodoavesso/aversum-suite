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
}

struct Keys {
    wanted: Wanted,
    shared: Option<Arc<Shared>>,
    /// Ends the layer when it goes.
    _beat: Task<()>,
    _posts: Task<()>,
}

impl Global for Keys {}

/// Our file manager, when it is installed beside the dock.
fn files() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("current").join(format!("{}.exe", apps::SUITE))).filter(|p| p.exists())
}

/// Our screen capture app, when it is installed beside the dock.
fn capture() -> Option<PathBuf> {
    apps::beside("capture.exe", "Capture.exe")
}

fn tell(shared: &Shared, w: Wanted) {
    shared.set_digits(w.keys);
    shared.set_search(w.keys);
    shared.set_panels(w.keys, w.keys);
    shared.set_win_e(w.keys && files().is_some());
    shared.set_windows(w.keys && w.snap, w.keys && w.switcher);
    shared.set_settings(w.keys);
    shared.set_snip(w.keys && capture().is_some());
    shared.set_task_manager(w.keys);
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
        if cx.has_global::<Keys>() {
            cx.remove_global::<Keys>();
        }
        return;
    }
    if let Some(keys) = cx.try_global::<Keys>() {
        if let Some(shared) = &keys.shared {
            tell(shared, wanted);
        }
        cx.global_mut::<Keys>().wanted = wanted;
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
                let keys = cx.global_mut::<Keys>();
                if keys.shared.is_none() {
                    tell(&shared, keys.wanted);
                    keys.shared = Some(shared);
                }
            });
            cx.background_executor().timer(Duration::from_millis(HEARTBEAT_EVERY_MS)).await;
            if tick.unbounded_send(()).is_err() {
                break;
            }
        }
    });
    cx.set_global(Keys { wanted, shared: None, _beat, _posts });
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
        Posted::WinCombo(Combo::Run) => crate::launcher::toggle(cx),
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
