//! Native shell-host runtime (`--shell`): wires `rf_win::shellhost` (`workarea`, `shellhook`, `minimized`, `appcmd`,
//! and `ready`) when `Aversum Dock.exe` is started as the Windows shell by `suitefiles-shellguard.exe`.
//!
//! All Win32 shell-host work runs on a dedicated background worker so the UI thread never blocks, and every
//! subsystem re-verifies `Shell::Nobody` before touching Windows state.

use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, RecvTimeoutError, Sender},
};
use std::thread::JoinHandle;
use std::time::Duration;

use gpui::{App, Global};
use rf_win::dock::layout::DockEdge;
use rf_win::shellhost::{
    appcmd::{Shell, shell_now},
    minimized::{self, MinimizedKeeper, SystemMetrics},
    ready,
    shellhook::{self, ShellHook},
    workarea::{SystemSetter, SystemShell, WorkAreaKeeper},
};

/// Whether this dock process was started as the native shell (`--shell` or `--mode shell`).
static SHELL_MODE: AtomicBool = AtomicBool::new(false);

pub fn is_shell() -> bool {
    SHELL_MODE.load(Ordering::Relaxed)
}

pub fn set_shell_mode(on: bool) {
    SHELL_MODE.store(on, Ordering::Relaxed);
}

/// Pure CLI check: recognizes `--shell` and `--mode shell` (passed by `suitefiles-shellguard.exe`).
pub fn is_shell_args(args: &[String]) -> bool {
    if args.iter().any(|a| a == "--shell") {
        return true;
    }
    args.windows(2).any(|w| w[0] == "--mode" && w[1].eq_ignore_ascii_case("shell"))
}

enum Cmd {
    Band(Option<i32>, DockEdge),
    Stop,
}

struct Runtime {
    tx: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl Global for Runtime {}

fn workarea_allowed() -> bool {
    std::env::var("SUITEFILES_SET_WORKAREA").ok().as_deref().map(str::trim) != Some("0")
}

fn minimized_allowed() -> bool {
    !minimized::left_alone(std::env::var(minimized::ENV_KEEP).ok().as_deref())
}

/// Starts the native shell-host background runtime when `--shell` is active.
pub fn start(initial_band: Option<i32>, initial_edge: DockEdge, cx: &mut App) {
    if !is_shell() || crate::apart() || cx.has_global::<Runtime>() {
        return;
    }
    let (tx, rx) = mpsc::channel::<Cmd>();
    let thread = std::thread::Builder::new()
        .name("dock-shellhost".into())
        .spawn(move || run_worker(initial_band, initial_edge, rx))
        .ok();
    if let Some(thread) = thread {
        cx.set_global(Runtime { tx, thread: Some(thread) });
    }
}

/// Updates the dock band reserved via `SPI_SETWORKAREA` (only when nobody owns the shell window).
pub fn set_band(band: Option<i32>, edge: DockEdge, cx: &App) {
    if let Some(rt) = cx.try_global::<Runtime>() {
        let _ = rt.tx.send(Cmd::Band(band, edge));
    }
}

/// Signals `SUITEFILES_SHELL_READY_EVENT` once the dock (and desktop) are up on screen.
pub fn signal_ready(cx: &App) {
    if !is_shell() || crate::apart() {
        return;
    }
    cx.background_executor()
        .spawn(async {
            if let Err(e) = ready::signal_if_asked() {
                eprintln!("shell ready event: {e}");
            }
        })
        .detach();
}

/// Cleanly restores work area and minimized metrics and stops the shell hook on app exit.
pub fn stop(cx: &mut App) {
    if let Some(mut rt) = cx.try_global::<Runtime>().is_some().then(|| cx.remove_global::<Runtime>()) {
        let _ = rt.tx.send(Cmd::Stop);
        if let Some(t) = rt.thread.take() {
            let _ = t.join();
        }
    }
}

fn apply_workarea(keeper: &mut WorkAreaKeeper, band: Option<i32>, edge: DockEdge) {
    if !workarea_allowed() {
        return;
    }
    if let Some(mon) = rf_win::dock::system::primary_monitor() {
        let _ = keeper.apply_on(&SystemShell, &mut SystemSetter, band, mon.rect, mon.work, edge);
    }
}

fn run_worker(mut band: Option<i32>, mut edge: DockEdge, rx: mpsc::Receiver<Cmd>) {
    let mut hook: Option<ShellHook> = None;
    let mut workarea = WorkAreaKeeper::new();
    let mut minimized_keeper = MinimizedKeeper::new();

    let sync = |hook: &mut Option<ShellHook>,
                workarea: &mut WorkAreaKeeper,
                minimized_keeper: &mut MinimizedKeeper,
                band: Option<i32>,
                edge: DockEdge| {
        if shell_now() == Shell::Nobody {
            if hook.is_none() {
                match ShellHook::start() {
                    Ok(h) => *hook = Some(h),
                    Err(e) => eprintln!("shell hook did not start: {e:#}"),
                }
            } else {
                shellhook::ensure_taskman_if_missing();
            }
            if minimized_allowed() {
                let _ = minimized_keeper.apply(&SystemShell, &mut SystemMetrics, true);
            }
            apply_workarea(workarea, band, edge);
        } else {
            // Explorer or another shell appeared: step back immediately.
            hook.take();
            let _ = minimized_keeper.apply(&SystemShell, &mut SystemMetrics, false);
            apply_workarea(workarea, None, edge);
        }
    };

    sync(&mut hook, &mut workarea, &mut minimized_keeper, band, edge);

    loop {
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Cmd::Band(new_band, new_edge)) => {
                band = new_band;
                edge = new_edge;
                sync(&mut hook, &mut workarea, &mut minimized_keeper, band, edge);
            }
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                sync(&mut hook, &mut workarea, &mut minimized_keeper, band, edge);
            }
        }
    }

    // Restore work area and minimized metrics if no other shell has taken over.
    apply_workarea(&mut workarea, None, edge);
    let _ = minimized_keeper.apply(&SystemShell, &mut SystemMetrics, false);
    drop(hook);
}

/// Toggles Show Desktop (`Win+D`) on a single dedicated worker thread so overlapping calls stay ordered.
pub fn toggle_show_desktop() {
    use rf_win::desktop::showdesktop::{Driver, SystemOps, explorer_running, explorer_toggle_desktop};
    static QUEUE: OnceLock<Option<Sender<()>>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("dock-show-desktop".into())
            .spawn(move || {
                let mut driver = Driver::new(SystemOps);
                while rx.recv().is_ok() {
                    if !driver.showing() && explorer_running() && explorer_toggle_desktop().is_ok() {
                        continue;
                    }
                    driver.toggle_show_desktop();
                }
            })
            .ok()
            .map(|_| tx)
    });
    if let Some(tx) = queue {
        let _ = tx.send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn shell_args_recognize_shell_and_mode_shell() {
        assert!(is_shell_args(&s(&["--shell"])));
        assert!(is_shell_args(&s(&["--shell", "--mode", "shell"])));
        assert!(is_shell_args(&s(&["--mode", "shell"])));
        assert!(is_shell_args(&s(&["--mode", "SHELL"])));
        assert!(!is_shell_args(&s(&[])));
        assert!(!is_shell_args(&s(&["--taskbar"])));
        assert!(!is_shell_args(&s(&["--mode", "beside"])));
    }
}
