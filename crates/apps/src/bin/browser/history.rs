//! The pages visited, kept on this PC only, and the tabs of the last time.

use crate::{address, bookmarks::{Bookmark, now}};
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, sync::Mutex};

/// The oldest go first.
const KEPT: usize = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub url: String,
    pub title: String,
    /// The last time, in milliseconds since 1970.
    pub at: u64,
    pub times: u32,
}

#[derive(Default)]
pub struct History {
    file: PathBuf,
    /// Latest first, one for each address.
    all: Vec<Visit>,
}

/// Something to open for what is being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Guess {
    pub url: String,
    pub title: String,
    pub marked: bool,
}

/// An address as people type it.
fn bare(url: &str) -> String {
    let url = url.split_once("://").map_or(url, |(_, rest)| rest);
    url.strip_prefix("www.").unwrap_or(url).trim_end_matches('/').to_lowercase()
}

/// How well it answers `words`, all of which must be somewhere in it. None when it does not.
fn score(words: &[String], url: &str, title: &str, times: u32) -> Option<u32> {
    let (url, title) = (bare(url), title.to_lowercase());
    let mut sum = times.min(20);
    for w in words {
        sum += match () {
            _ if url.starts_with(w.as_str()) => 100,
            _ if title.split_whitespace().any(|t| t.starts_with(w.as_str())) => 40,
            _ if url.contains(w.as_str()) => 20,
            _ if title.contains(w.as_str()) => 10,
            _ => return None,
        };
    }
    // The front page of a site before the pages inside it.
    Some(sum + if url.contains('/') { 0 } else { 15 })
}

impl History {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("history.json");
        let all = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).map_err(|e| eprintln!("history: {e}")).ok()).unwrap_or_default();
        Self { file, all }
    }

    pub fn visited(&mut self, url: &str) {
        if address::origin(url).is_none() || self.all.first().is_some_and(|v| v.url == url) {
            return;
        }
        let old = self.all.iter().position(|v| v.url == url).map(|i| self.all.remove(i));
        let (title, times) = old.map_or((String::new(), 0), |v| (v.title, v.times));
        self.all.insert(0, Visit { url: url.into(), title, at: now(), times: times.saturating_add(1) });
        self.all.truncate(KEPT);
    }

    pub fn named(&mut self, url: &str, title: &str) {
        if let Some(v) = self.all.iter_mut().find(|v| v.url == url) {
            v.title = title.into();
        }
    }

    pub fn all(&self) -> &[Visit] {
        &self.all
    }

    pub fn forget(&mut self, url: &str) {
        self.all.retain(|v| v.url != url);
    }

    pub fn clear(&mut self) {
        self.all.clear();
    }

    /// To run away from the interface thread, unless the browser is ending.
    pub fn save(&self) -> impl FnOnce() -> anyhow::Result<()> + Send + use<> {
        let (file, all) = (self.file.clone(), self.all.clone());
        move || {
            // The one of the end waits for one that is being written.
            static WRITING: Mutex<()> = Mutex::new(());
            let _alone = WRITING.lock();
            apps::write_whole(&file, &serde_json::to_string(&all)?).map_err(Into::into)
        }
    }

    /// Bookmarks and visited pages for what is being typed, the best first.
    pub fn guesses<'a>(&self, typed: &str, marks: impl Iterator<Item = &'a Bookmark>, most: usize) -> Vec<Guess> {
        let words: Vec<String> = bare(typed.trim()).split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<(u32, Guess)> = marks
            .filter_map(|m| Some((score(&words, &m.url, &m.title, 20)? + 30, Guess { url: m.url.clone(), title: m.title.clone(), marked: true })))
            .collect();
        for v in &self.all {
            if let Some(s) = score(&words, &v.url, &v.title, v.times)
                && !out.iter().any(|(_, g)| g.url == v.url)
            {
                out.push((s, Guess { url: v.url.clone(), title: v.title.clone(), marked: false }));
            }
        }
        // Stable: among equals the latest stays first.
        out.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
        out.into_iter().take(most).map(|(_, g)| g).collect()
    }
}

fn tabs_file(dir: &Path) -> PathBuf {
    dir.join("tabs.json")
}

/// The addresses of the tabs that were open when the browser was last closed.
pub fn last_tabs(dir: &Path) -> Vec<String> {
    let read: Vec<String> = std::fs::read_to_string(tabs_file(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    read.into_iter().filter(|u| address::origin(u).is_some()).collect()
}

pub fn keep_tabs(dir: &Path, tabs: &[String]) {
    if let Err(e) = apps::write_whole(&tabs_file(dir), &serde_json::to_string(tabs).unwrap_or_default()) {
        eprintln!("the tabs were not kept: {e}");
    }
}

/// "Hoje", "Ontem" or the date, for a heading of the list.
pub fn day(at: u64) -> String {
    use jiff::{Timestamp, tz::TimeZone};
    let Some(then) = i64::try_from(at).ok().and_then(|at| Timestamp::from_millisecond(at).ok()) else { return String::new() };
    let then = TimeZone::system().to_datetime(then).date();
    let Some(then) = kit::Date::new(i32::from(then.year()), then.month() as u8, then.day() as u8) else { return String::new() };
    let text = apps::words::day_text(then, apps::plan::now().0);
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + letters.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(urls: &[(&str, &str)]) -> History {
        let mut h = History::default();
        for (url, title) in urls {
            h.visited(url);
            h.named(url, title);
        }
        h
    }

    #[test]
    fn a_page_is_kept_once_and_the_latest_is_first() {
        let mut h = seen(&[("https://a.com/", "A"), ("https://b.com/", "B"), ("https://a.com/", "A")]);
        assert_eq!(h.all().iter().map(|v| (v.title.as_str(), v.times)).collect::<Vec<_>>(), [("A", 2), ("B", 1)]);
        h.visited("about:blank");
        h.visited("file:///c:/a.html");
        assert_eq!(h.all().len(), 2);
        h.forget("https://a.com/");
        assert_eq!(h.all().len(), 1);
    }

    #[test]
    fn what_is_typed_finds_sites_by_their_address_and_title() {
        let h = seen(&[("https://github.com/rust-lang/rust", "Rust"), ("https://www.github.com/", "GitHub"), ("https://news.example/git", "Notícias")]);
        let mark = Bookmark { title: "Ferrugem e git".into(), url: "https://doc.example/".into(), at: 1, gone: false };
        let find = |t: &str| h.guesses(t, [&mark].into_iter(), 5).into_iter().map(|g| g.url).collect::<Vec<_>>();
        assert_eq!(find("gith"), ["https://www.github.com/", "https://github.com/rust-lang/rust"]);
        assert_eq!(find("rust github"), ["https://github.com/rust-lang/rust"]);
        assert_eq!(find("ferru"), ["https://doc.example/"]);
        assert_eq!(find("https://www.github.com")[0], "https://www.github.com/");
        assert!(find(" ").is_empty() && find("zzz").is_empty());
    }
}
