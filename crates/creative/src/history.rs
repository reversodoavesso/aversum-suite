//! Reusable undo/redo history with actor attribution for human and agent edits.

use serde::{Deserialize, Serialize};

/// Who performed an edit in the document history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Actor {
    Human,
    Agent { name: String },
}

/// One immutable snapshot in the history stack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry<T> {
    pub label: String,
    pub actor: Actor,
    pub state: T,
}

/// Bounded undo/redo stack with dirty tracking relative to the last save point.
///
/// Every snapshot carries a stamp that is never used twice. The save point is a stamp, not a
/// position, so a save that finishes later (see [`History::stamp`] and
/// [`History::mark_saved_at`]) still marks the snapshot that was written, whatever was pushed,
/// undone or dropped in the meantime.
#[derive(Clone, Debug)]
pub struct History<T: Clone + PartialEq> {
    entries: Vec<HistoryEntry<T>>,
    /// The stamp of each entry, in step with `entries`.
    stamps: Vec<u64>,
    next_stamp: u64,
    cursor: usize,
    saved_stamp: Option<u64>,
    max_entries: usize,
}

impl<T: Clone + PartialEq> History<T> {
    /// Create a history seeded with `initial` as both current and saved state.
    pub fn new(initial: T, max_entries: usize) -> Self {
        let cap = max_entries.max(2);
        Self {
            entries: vec![HistoryEntry { label: "initial".into(), actor: Actor::Human, state: initial }],
            stamps: vec![0],
            next_stamp: 1,
            cursor: 0,
            saved_stamp: Some(0),
            max_entries: cap,
        }
    }

    /// Replace the whole document, as on open or new: every earlier snapshot is dropped, nothing
    /// can be undone, and `initial` counts as saved.
    pub fn reset(&mut self, initial: T) {
        let stamp = self.next_stamp;
        self.next_stamp += 1;
        self.entries = vec![HistoryEntry { label: "initial".into(), actor: Actor::Human, state: initial }];
        self.stamps = vec![stamp];
        self.cursor = 0;
        self.saved_stamp = Some(stamp);
    }

    /// Current active state.
    pub fn current(&self) -> &T {
        &self.entries[self.cursor].state
    }

    /// Current entry metadata and state.
    pub fn current_entry(&self) -> &HistoryEntry<T> {
        &self.entries[self.cursor]
    }

    /// Total number of retained entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        self.cursor + 1 < self.entries.len()
    }

    /// True when the active state diverges from the last saved snapshot.
    pub fn is_dirty(&self) -> bool {
        self.saved_stamp != Some(self.stamps[self.cursor])
    }

    /// Mark the current cursor position as saved on disk.
    pub fn mark_saved(&mut self) {
        self.saved_stamp = Some(self.stamps[self.cursor]);
    }

    /// Identifies the active snapshot. Take it when a save starts and give it to
    /// [`History::mark_saved_at`] when the file is written.
    pub fn stamp(&self) -> u64 {
        self.stamps[self.cursor]
    }

    /// Mark the snapshot that had `stamp` as the one on disk. When the active snapshot is
    /// another one by now, the history stays dirty until that one is active again.
    pub fn mark_saved_at(&mut self, stamp: u64) {
        self.saved_stamp = Some(stamp);
    }

    /// Whether the snapshot that had `stamp` is still kept. False after [`History::reset`]: a save
    /// of the document that was open before says nothing about this one.
    pub fn holds(&self, stamp: u64) -> bool {
        self.stamps.contains(&stamp)
    }

    /// Forget the save point: no snapshot is on disk, as after an import from another format.
    pub fn mark_unsaved(&mut self) {
        self.saved_stamp = None;
    }

    /// Label of the step that [`History::undo`] would take back.
    pub fn undo_label(&self) -> Option<&str> {
        self.can_undo().then(|| self.entries[self.cursor].label.as_str())
    }

    /// Label of the step that [`History::redo`] would bring back.
    pub fn redo_label(&self) -> Option<&str> {
        self.entries.get(self.cursor + 1).map(|e| e.label.as_str())
    }

    /// Push a new snapshot if it differs from the current state. Returns `true` when recorded.
    pub fn push(&mut self, label: impl Into<String>, actor: Actor, state: T) -> bool {
        if self.entries[self.cursor].state == state {
            return false;
        }
        // Discard any redo tail. A save point in it is gone with it: its stamp never comes back.
        self.entries.truncate(self.cursor + 1);
        self.stamps.truncate(self.cursor + 1);
        self.entries.push(HistoryEntry { label: label.into(), actor, state });
        self.stamps.push(self.next_stamp);
        self.next_stamp += 1;
        self.cursor = self.entries.len() - 1;
        if self.entries.len() > self.max_entries {
            let overflow = self.entries.len() - self.max_entries;
            self.entries.drain(0..overflow);
            self.stamps.drain(0..overflow);
            self.cursor -= overflow;
        }
        true
    }

    /// Step backward one snapshot.
    pub fn undo(&mut self) -> Option<&T> {
        if !self.can_undo() {
            return None;
        }
        self.cursor -= 1;
        Some(self.current())
    }

    /// Step forward one snapshot.
    pub fn redo(&mut self) -> Option<&T> {
        if !self.can_redo() {
            return None;
        }
        self.cursor += 1;
        Some(self.current())
    }

    /// Read-only list of entries for history timelines.
    pub fn entries(&self) -> &[HistoryEntry<T>] {
        &self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_save_marks_the_snapshot_that_was_written() {
        let mut h = History::new("a", 8);
        h.push("b", Actor::Human, "b");
        let written = h.stamp();
        // The user goes on while the file is being written.
        h.push("c", Actor::Human, "c");
        h.mark_saved_at(written);
        assert!(h.is_dirty());
        h.undo();
        assert!(!h.is_dirty());
        // A new step in the place of the saved one is not the saved one.
        h.undo();
        h.push("d", Actor::Human, "d");
        assert!(h.is_dirty());
        h.undo();
        assert!(h.is_dirty());
    }

    #[test]
    fn the_save_point_survives_the_depth_limit_only_while_it_is_kept() {
        let mut h = History::new(0, 3);
        h.push("one", Actor::Human, 1);
        h.mark_saved();
        h.push("two", Actor::Human, 2);
        h.push("three", Actor::Human, 3);
        assert_eq!((h.len(), *h.current()), (3, 3));
        h.undo();
        h.undo();
        assert_eq!(*h.current(), 1);
        assert!(!h.is_dirty() && !h.can_undo());
        h.redo();
        h.push("four", Actor::Human, 4);
        h.push("five", Actor::Human, 5);
        // The saved snapshot fell off the far end.
        while h.undo().is_some() {}
        assert!(h.is_dirty());
    }

    #[test]
    fn reset_starts_over_and_counts_as_saved() {
        let mut h = History::new(1, 8);
        h.push("two", Actor::Human, 2);
        let old = h.stamp();
        h.reset(10);
        assert_eq!((*h.current(), h.len()), (10, 1));
        assert!(!h.is_dirty() && !h.can_undo() && !h.can_redo());
        // A save of the document that was open before does not count for this one.
        assert!(!h.holds(old) && h.holds(h.stamp()));
        h.mark_saved_at(old);
        assert!(h.is_dirty());
        h.mark_saved();
        h.mark_unsaved();
        assert!(h.is_dirty());
    }

    #[test]
    fn labels_name_the_step_each_way() {
        let mut h = History::new(0, 8);
        assert_eq!((h.undo_label(), h.redo_label()), (None, None));
        h.push("move", Actor::Human, 1);
        h.push("paint", Actor::Human, 2);
        assert_eq!((h.undo_label(), h.redo_label()), (Some("paint"), None));
        h.undo();
        assert_eq!((h.undo_label(), h.redo_label()), (Some("move"), Some("paint")));
    }
}
