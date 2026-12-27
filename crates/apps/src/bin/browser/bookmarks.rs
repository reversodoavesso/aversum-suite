//! Bookmarks, kept on this PC in one JSON file. `merge` joins them with those of the user's other PCs.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// A PC that was away for longer than this may bring a removed bookmark back.
const REMEMBER_REMOVED: u64 = 365 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    /// When it was last added or removed, in milliseconds since 1970. The later change wins.
    #[serde(default)]
    pub at: u64,
    /// Removed. Kept so that another PC does not bring it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

#[derive(Default)]
pub struct Bookmarks {
    file: PathBuf,
    /// Oldest first, with the removed ones.
    all: Vec<Bookmark>,
    /// The file is there and could not be read, so it must not be written over.
    damaged: bool,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The same result on every PC, whichever side is "mine".
pub fn merge(mine: &[Bookmark], theirs: &[Bookmark], now: u64) -> Vec<Bookmark> {
    let mut by_url: BTreeMap<&str, &Bookmark> = BTreeMap::new();
    let rank = |b: &Bookmark| (b.at, b.gone, b.title.clone());
    for b in mine.iter().chain(theirs) {
        let kept = by_url.entry(&b.url).or_insert(b);
        if rank(b) > rank(kept) {
            *kept = b;
        }
    }
    let mut out: Vec<Bookmark> =
        by_url.into_values().filter(|b| !b.gone || b.at.saturating_add(REMEMBER_REMOVED) > now).cloned().collect();
    // By address before this, so that equal times do not shuffle.
    out.sort_by_key(|b| b.at);
    out
}

impl Bookmarks {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("bookmarks.json");
        let (mut all, damaged) = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).map_or((Vec::new(), true), |all: Vec<Bookmark>| (all, false)),
            Err(e) => (Vec::new(), e.kind() != std::io::ErrorKind::NotFound),
        };
        if damaged {
            eprintln!("bookmarks could not be read and will not be changed: {}", file.display());
        }
        // Files from before syncing have no times. These keep their order and lose to any real change.
        for (i, b) in all.iter_mut().enumerate() {
            if b.at == 0 {
                b.at = i as u64 + 1;
            }
        }
        Self { file, all, damaged }
    }

    pub fn list(&self) -> impl Iterator<Item = &Bookmark> {
        self.all.iter().filter(|b| !b.gone)
    }

    /// With the removed ones, for syncing. None when the file is damaged: what is missing is then not known.
    pub fn all(&self) -> Option<&[Bookmark]> {
        (!self.damaged).then_some(self.all.as_slice())
    }

    pub fn has(&self, url: &str) -> bool {
        self.list().any(|b| b.url == url)
    }

    /// Add the page, or take it out if it is there.
    pub fn toggle(&mut self, title: &str, url: &str) {
        let gone = self.has(url);
        // Later than everything known, even if a clock was wrong.
        let at = now().max(self.all.last().map_or(0, |b| b.at) + 1);
        let title = match title.trim() {
            _ if gone => "",
            "" => url,
            title => title,
        };
        self.all.retain(|b| b.url != url);
        self.all.push(Bookmark { title: title.into(), url: url.into(), at, gone });
    }

    /// Take in changes from the other PCs. False when there was nothing new.
    pub fn take_in(&mut self, theirs: &[Bookmark]) -> bool {
        let merged = merge(&self.all, theirs, now());
        let new = merged != self.all;
        self.all = merged;
        new
    }

    /// The write to run away from the interface thread. None when the file must be left alone.
    pub fn save(&self) -> Option<impl FnOnce() -> std::io::Result<()> + Send + 'static> {
        if self.damaged {
            return None;
        }
        let (file, text) = (self.file.clone(), serde_json::to_string_pretty(&self.all).ok()?);
        Some(move || apps::write_whole(&file, &text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(url: &str, at: u64, gone: bool) -> Bookmark {
        Bookmark { title: if gone { String::new() } else { url.into() }, url: url.into(), at, gone }
    }

    #[test]
    fn bookmarks_come_back_and_a_damaged_file_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("bookmarks-test-{}", std::process::id()));
        let mut marks = Bookmarks::load(&dir);
        marks.toggle(" Um ", "https://a.com/");
        marks.toggle("", "https://b.com/");
        marks.save().unwrap()().unwrap();
        let mut again = Bookmarks::load(&dir);
        assert_eq!(again.all, marks.all);
        assert_eq!(again.list().map(|b| b.title.as_str()).collect::<Vec<_>>(), ["Um", "https://b.com/"]);
        again.toggle("Um", "https://a.com/");
        assert!(!again.has("https://a.com/") && again.has("https://b.com/"));

        std::fs::write(dir.join("bookmarks.json"), "[{").unwrap();
        let damaged = Bookmarks::load(&dir);
        assert!(damaged.save().is_none() && damaged.all().is_none());

        // Written before there was syncing.
        std::fs::write(dir.join("bookmarks.json"), r#"[{"title":"Z","url":"https://z.com/"},{"title":"A","url":"https://a.com/"}]"#).unwrap();
        let mut old = Bookmarks::load(&dir);
        assert!(!old.take_in(&[]));
        assert_eq!(old.list().map(|b| b.title.as_str()).collect::<Vec<_>>(), ["Z", "A"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_later_change_wins_on_every_pc() {
        let one = [mark("a", 10, false), mark("b", 20, true), mark("c", 5, false)];
        let two = [mark("a", 30, true), mark("b", 15, false), mark("d", 7, false)];
        let merged = merge(&one, &two, 100);
        assert_eq!(merged, merge(&two, &one, 100));
        assert_eq!(merged, merge(&merged, &one, 100));
        assert_eq!(merged.iter().filter(|b| !b.gone).map(|b| b.url.as_str()).collect::<Vec<_>>(), ["c", "d"]);
        // Added again after it was removed.
        assert!(!merge(&merged, &[mark("a", 31, false)], 100).iter().any(|b| b.url == "a" && b.gone));
    }

    #[test]
    fn removals_are_forgotten_in_the_end() {
        let gone = [mark("a", 10, true)];
        assert_eq!(merge(&gone, &[], 10 + REMEMBER_REMOVED - 1).len(), 1);
        assert!(merge(&gone, &[], 10 + REMEMBER_REMOVED).is_empty());
    }
}
