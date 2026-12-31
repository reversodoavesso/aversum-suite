//! Dock-managed virtual desktops (window groups), shell roadmap row 2.6.
//!
//! Pure state machine promoted from `crates/parts/src/windows/desktops.rs` and extended with
//! crash-recovery serialization (`hidden-desktops.json`) so a crashed dock never leaves user
//! windows permanently hidden.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Which windows to hide and show during a desktop transition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub hide: Vec<i64>,
    pub show: Vec<i64>,
}

/// Pure window-group state machine. Knows nothing about Win32 handles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Desktops {
    count: usize,
    current: usize,
    /// Map from window handle (as `i64`) to zero-based desktop index.
    of: BTreeMap<i64, usize>,
}

impl Default for Desktops {
    fn default() -> Self {
        Self { count: 1, current: 0, of: BTreeMap::new() }
    }
}

impl Desktops {
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn desktop_of(&self, window: i64) -> Option<usize> {
        self.of.get(&window).copied()
    }

    /// Windows assigned to `desktop`.
    pub fn on(&self, desktop: usize) -> Vec<i64> {
        self.of.iter().filter(|(_, d)| **d == desktop).map(|(w, _)| *w).collect()
    }

    /// Registers newly discovered open windows on the current desktop.
    /// Hidden windows from other desktops remain tracked.
    pub fn see(&mut self, open: &[i64]) {
        for &window in open {
            self.of.entry(window).or_insert(self.current);
        }
    }

    /// Removes a closed window from tracking.
    pub fn closed(&mut self, window: i64) {
        self.of.remove(&window);
    }

    /// Retains only windows that are still alive (`alive(hwnd) == true`).
    pub fn retain_alive(&mut self, mut alive: impl FnMut(i64) -> bool) {
        self.of.retain(|w, _| alive(*w));
    }

    /// Creates a new empty desktop and returns its zero-based index.
    pub fn add(&mut self) -> usize {
        self.count += 1;
        self.count - 1
    }

    /// Switches to `desktop`, returning which windows to hide and show.
    pub fn go(&mut self, desktop: usize) -> Change {
        if desktop >= self.count || desktop == self.current {
            return Change::default();
        }
        let change = Change { hide: self.on(self.current), show: self.on(desktop) };
        self.current = desktop;
        change
    }

    /// Moves one window to `desktop`.
    pub fn send(&mut self, window: i64, desktop: usize) -> Change {
        if desktop >= self.count {
            return Change::default();
        }
        let from = self.of.insert(window, desktop).unwrap_or(self.current);
        match (from == self.current, desktop == self.current) {
            (true, false) => Change { hide: vec![window], show: vec![] },
            (false, true) => Change { hide: vec![], show: vec![window] },
            _ => Change::default(),
        }
    }

    /// Removes `desktop`; its windows move to the adjacent desktop. Refuses to remove the last desktop.
    pub fn remove(&mut self, desktop: usize) -> Change {
        if self.count == 1 || desktop >= self.count {
            return Change::default();
        }
        let shown = self.on(self.current);
        for of in self.of.values_mut().filter(|d| **d > desktop || (**d == desktop && desktop > 0)) {
            *of -= 1;
        }
        if self.current > desktop || (self.current == desktop && desktop > 0) {
            self.current -= 1;
        }
        self.count -= 1;
        Change {
            hide: vec![],
            show: self.on(self.current).into_iter().filter(|w| !shown.contains(w)).collect(),
        }
    }

    /// Every window currently hidden on non-active desktops (must be restored on shutdown).
    pub fn hidden(&self) -> Vec<i64> {
        self.of.iter().filter(|(_, d)| **d != self.current).map(|(w, _)| *w).collect()
    }
}

/// Crash-recovery record written whenever any window is hidden by virtual desktops.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenRecord {
    pub windows: Vec<i64>,
}

pub fn recovery_file(dir: &Path) -> PathBuf {
    dir.join("hidden-desktops.json")
}

/// Persists currently hidden windows atomically, or removes the record when none are hidden.
pub fn save_hidden(dir: &Path, windows: &[i64]) {
    let path = recovery_file(dir);
    if windows.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if let Ok(json) = serde_json::to_string(&HiddenRecord { windows: windows.to_vec() }) {
        let _ = crate::write_whole(&path, &json);
    }
}

/// Reads and consumes any leftover hidden-window recovery record from a prior crashed session.
pub fn take_hidden(dir: &Path) -> Vec<i64> {
    let path = recovery_file(dir);
    let Ok(text) = std::fs::read_to_string(&path) else { return Vec::new() };
    let _ = std::fs::remove_file(&path);
    serde_json::from_str::<HiddenRecord>(&text).map(|r| r.windows).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> Desktops {
        let mut d = Desktops::default();
        d.see(&[1, 2]);
        d.add();
        d
    }

    #[test]
    fn switching_hides_old_group_and_shows_new_group() {
        let mut d = two();
        assert_eq!(d.send(2, 1), Change { hide: vec![2], show: vec![] });
        assert_eq!(d.go(1), Change { hide: vec![1], show: vec![2] });
        d.see(&[3]);
        assert_eq!(d.go(0), Change { hide: vec![2, 3], show: vec![1] });
        assert_eq!(d.go(9), Change::default());
        assert_eq!(d.hidden(), vec![2, 3]);
    }

    #[test]
    fn removing_desktop_preserves_every_window() {
        let mut d = two();
        d.send(2, 1);
        assert_eq!(d.remove(1), Change { hide: vec![], show: vec![2] });
        assert!(d.hidden().is_empty());
        assert_eq!(d.remove(0), Change::default());

        let mut d = two();
        d.send(2, 1);
        assert_eq!(d.remove(0).show, [2]);
        assert_eq!((d.current(), d.on(0)), (0, vec![1, 2]));
    }

    #[test]
    fn crash_recovery_round_trips_and_clears_when_empty() {
        let dir = std::env::temp_dir().join(format!("desktops-recovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        save_hidden(&dir, &[101, 202]);
        assert_eq!(take_hidden(&dir), vec![101, 202]);
        assert!(take_hidden(&dir).is_empty());
        save_hidden(&dir, &[303]);
        save_hidden(&dir, &[]);
        assert!(!recovery_file(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
