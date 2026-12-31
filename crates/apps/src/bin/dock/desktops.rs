//! Runtime driver for dock-managed virtual desktops (window groups), shell roadmap row 2.6.
//!
//! Safety invariant: every hidden window handle is persisted to `hidden-desktops.json` before
//! being hidden. On dock startup, any leftover record from a prior crash is restored immediately.
//! On dock exit, every hidden window is shown again with `ShowWindowAsync(SW_SHOWNOACTIVATE)`.

use apps::desktops::{Change, Desktops, save_hidden, take_hidden};
use gpui::{App, Global};
use rf_win::tasklist;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindowAsync};

#[derive(Default)]
struct State {
    groups: Desktops,
}

impl Global for State {}

fn set_visible(hwnd: i64, show: bool) {
    let h = HWND(hwnd as _);
    // SAFETY: asynchronous show/hide on live top-level windows; invalid handles are ignored by Windows.
    unsafe {
        if IsWindow(Some(h)).as_bool() {
            let _ = ShowWindowAsync(h, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

fn apply_change(change: Change, groups: &Desktops) {
    if change.hide.is_empty() && change.show.is_empty() {
        return;
    }
    // Persist the full hidden set BEFORE hiding anything so a crash can always recover.
    save_hidden(&apps::data_dir(), &groups.hidden());
    for hwnd in change.show {
        set_visible(hwnd, true);
    }
    for hwnd in change.hide {
        set_visible(hwnd, false);
    }
}

/// Restores any windows left hidden by a previous crashed dock session and initializes state.
pub fn init(cx: &mut App) {
    let recovered = take_hidden(&apps::data_dir());
    for hwnd in recovered {
        set_visible(hwnd, true);
    }
    cx.set_global(State::default());
}

/// Unconditionally restores every hidden window on shutdown.
pub fn restore_all(cx: &mut App) {
    let Some(state) = cx.try_global::<State>() else { return };
    let hidden = state.groups.hidden();
    for hwnd in hidden {
        set_visible(hwnd, true);
    }
    save_hidden(&apps::data_dir(), &[]);
}

/// Refreshes tracked windows from the live task list so new windows join the current desktop.
pub fn sync_open_windows(cx: &mut App) {
    let open: Vec<i64> = tasklist::tasks().into_iter().map(|t| t.hwnd as i64).collect();
    let state = cx.default_global::<State>();
    state.groups.see(&open);
    state.groups.retain_alive(|h| {
        // SAFETY: read-only liveness check.
        unsafe { IsWindow(Some(HWND(h as _))).as_bool() }
    });
}

pub fn count(cx: &App) -> usize {
    cx.try_global::<State>().map_or(1, |s| s.groups.count())
}

pub fn current(cx: &App) -> usize {
    cx.try_global::<State>().map_or(0, |s| s.groups.current())
}

pub fn add(cx: &mut App) -> usize {
    sync_open_windows(cx);
    let idx = cx.default_global::<State>().groups.add();
    go(idx, cx);
    idx
}

pub fn go(desktop: usize, cx: &mut App) {
    sync_open_windows(cx);
    let state = cx.global_mut::<State>();
    let change = state.groups.go(desktop);
    let snapshot = state.groups.clone();
    apply_change(change, &snapshot);
}

pub fn remove(desktop: usize, cx: &mut App) {
    sync_open_windows(cx);
    let state = cx.global_mut::<State>();
    let change = state.groups.remove(desktop);
    let snapshot = state.groups.clone();
    apply_change(change, &snapshot);
}

#[allow(dead_code)]
pub fn send(hwnd: isize, desktop: usize, cx: &mut App) {
    sync_open_windows(cx);
    let state = cx.global_mut::<State>();
    let change = state.groups.send(hwnd as i64, desktop);
    let snapshot = state.groups.clone();
    apply_change(change, &snapshot);
}

#[allow(dead_code)]
pub fn step(delta: isize, cx: &mut App) {
    let total = count(cx);
    if total <= 1 {
        return;
    }
    let next = (current(cx) as isize + delta).rem_euclid(total as isize) as usize;
    go(next, cx);
}
