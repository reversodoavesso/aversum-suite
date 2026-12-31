//! Subscriptions: a search or some feeds that are looked at again every so often, and a rule that says what of it the user wants.
//! What fits goes to the app's inbox and a notice. Downloading it by itself is off unless the user turns it on for that one rule, and a
//! preview shows beforehand what the rule takes and why each thing was left out.

use serde::{Deserialize, Serialize};

use crate::{find::Hit, release::Release};

/// The file of the subscriptions.
pub const KEPT: &str = "subscriptions";
/// The most notices the inbox keeps.
const INBOX: usize = 200;
/// The most of what a rule saw that it remembers.
const SEEN: usize = 2000;
/// A subscription is not looked at more often than this, in minutes.
pub const EVERY_LEAST: u32 = 15;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: u64,
    pub name: String,
    /// It is looked at by itself, also with the window closed.
    pub on: bool,
    /// What is searched in the sources that are on. Empty reads the feeds of `feeds` as they are.
    pub term: String,
    /// Feeds to read, by the id of their source. With a term, empty is every source that is on.
    pub feeds: Vec<String>,
    /// Words that must all be in the name, and words that must not be.
    pub must: Vec<String>,
    pub never: Vec<String>,
    /// Resolutions it takes, as "1080p". Empty is any.
    pub resolutions: Vec<String>,
    /// In bytes. 0 is no limit.
    pub least: u64,
    pub most: u64,
    pub seeds: u64,
    /// Minutes between two looks.
    pub every: u32,
    /// Downloads what fits by itself. Never on unless the user said so for this rule.
    pub auto: bool,
    /// When it was looked at last, in milliseconds since 1970.
    pub last: i64,
    /// What it told of already, by hash or link: nothing comes twice.
    pub seen: Vec<String>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: 0, name: String::new(), on: true, term: String::new(), feeds: Vec::new(), must: Vec::new(), never: Vec::new(), resolutions: Vec::new(), least: 0, most: 0, seeds: 0,
            every: 60, auto: false, last: 0, seen: Vec::new(),
        }
    }
}

/// Something a subscription found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notice {
    pub at: i64,
    pub rule: u64,
    pub title: String,
    pub size: Option<u64>,
    pub magnet: Option<String>,
    pub link: Option<String>,
    /// The source it came from, by id and name.
    pub source: String,
    pub from: String,
    /// The address of the source that answered, and whether it is a private site.
    pub base: String,
    pub private: bool,
    /// It went to the downloads, by the rule or by the user.
    pub taken: bool,
    pub read: bool,
}

impl Notice {
    pub fn of(rule: u64, hit: &Hit, at: i64) -> Self {
        let magnet = hit.magnet.clone().or_else(|| hit.hash.as_deref().map(|h| crate::find::magnet(h, &hit.title)));
        Self { at, rule, title: hit.title.clone(), size: hit.size, magnet, link: hit.link.clone(), source: hit.source.clone(), from: hit.from.clone(), base: hit.base.clone(), private: hit.private, taken: false, read: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub rules: Vec<Rule>,
    pub inbox: Vec<Notice>,
}

impl Kept {
    pub fn unread(&self) -> usize {
        self.inbox.iter().filter(|n| !n.read).count()
    }

    pub fn tell(&mut self, notices: Vec<Notice>) {
        self.inbox.splice(0..0, notices);
        self.inbox.truncate(INBOX);
    }

    pub fn rule(&self, id: u64) -> Option<&Rule> {
        self.rules.iter().find(|r| r.id == id)
    }

    pub fn next_id(&self) -> u64 {
        self.rules.iter().map(|r| r.id).max().unwrap_or(0) + 1
    }
}

/// The words of a field: split by commas, without the empty ones.
pub fn words(text: &str) -> Vec<String> {
    text.split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// What tells one thing from another, for [`Rule::seen`].
pub fn mark(hit: &Hit) -> String {
    hit.hash.clone().or_else(|| hit.link.clone()).or_else(|| hit.magnet.clone()).unwrap_or_else(|| hit.title.to_lowercase())
}

impl Rule {
    /// Whether the rule takes `hit`, or why not.
    pub fn judge(&self, hit: &Hit) -> Result<(), String> {
        let title = hit.title.to_lowercase();
        if let Some(w) = self.must.iter().find(|w| !title.contains(w.as_str())) {
            return Err(tf!("Falta a palavra \"{w}\""));
        }
        if let Some(w) = self.never.iter().find(|w| title.contains(w.as_str())) {
            return Err(tf!("Tem a palavra \"{w}\""));
        }
        if !self.resolutions.is_empty() {
            let r = Release::parse(&hit.title).resolution.unwrap_or_default();
            if !self.resolutions.iter().any(|w| w.eq_ignore_ascii_case(r)) {
                return Err(if r.is_empty() { t!("Não diz a resolução").into() } else { tf!("A resolução {r} não está na regra") });
            }
        }
        if self.least > 0 && hit.size.is_some_and(|s| s < self.least) {
            return Err(t!("Pequeno demais").into());
        }
        if self.most > 0 && hit.size.is_none_or(|s| s > self.most) {
            return Err(t!("Grande demais, ou não diz o tamanho").into());
        }
        if self.seeds > 0 && hit.seeds.is_some_and(|s| s < self.seeds) {
            return Err(t!("Poucas pessoas enviando").into());
        }
        if hit.private && self.auto {
            return Err(t!("É de um site privado: baixe à mão").into());
        }
        Ok(())
    }

    /// The preview: for each hit, whether the rule takes it and why not. Nothing is written down.
    pub fn dry_run(&self, hits: &[Hit]) -> Vec<Result<(), String>> {
        hits.iter().map(|h| {
            self.judge(h)?;
            if self.seen.contains(&mark(h)) {
                return Err(t!("Já foi avisado antes").into());
            }
            Ok(())
        }).collect()
    }

    /// What is new and fits, each once; and it is written down as seen.
    pub fn take_new(&mut self, hits: &[Hit]) -> Vec<usize> {
        let mut new = Vec::new();
        for (i, h) in hits.iter().enumerate() {
            let m = mark(h);
            if self.judge(h).is_ok() && !self.seen.contains(&m) {
                self.seen.push(m);
                new.push(i);
            }
        }
        let over = self.seen.len().saturating_sub(SEEN);
        self.seen.drain(..over);
        new
    }

    /// Whether it is time to look again.
    pub fn due(&self, now: i64) -> bool {
        self.on && now - self.last >= i64::from(self.every.max(EVERY_LEAST)) * 60_000
    }

    /// Whether there is anything to look at.
    pub fn looks(&self) -> bool {
        !self.term.trim().is_empty() || !self.feeds.is_empty()
    }
}

/// Only the hits of a search that has no term are those of the feeds; with a term, only those whose name holds all its words.
pub fn of_term(term: &str, hits: Vec<Hit>) -> Vec<Hit> {
    let words: Vec<String> = term.split_whitespace().map(str::to_lowercase).collect();
    hits.into_iter().filter(|h| {
        let t = h.title.to_lowercase();
        words.iter().all(|w| t.contains(w.as_str()))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(title: &str, size: u64, seeds: u64) -> Hit {
        Hit { title: title.into(), size: Some(size), seeds: Some(seeds), hash: Some(format!("{title}-{size}")), ..Hit::default() }
    }

    const GB: u64 = 1 << 30;

    #[test]
    fn a_rule_says_why_it_leaves_something_out() {
        let rule = Rule { must: words("show, s02"), never: words("cam"), resolutions: vec!["1080p".into()], least: GB / 2, most: 4 * GB, seeds: 3, ..Rule::default() };
        assert_eq!(rule.judge(&hit("Show.S02E01.1080p.WEB-DL-X", GB, 10)), Ok(()));
        assert_eq!(rule.judge(&hit("Show.S01E01.1080p.WEB-DL-X", GB, 10)), Err("Falta a palavra \"s02\"".into()));
        assert_eq!(rule.judge(&hit("Show.S02E01.1080p.CAM-X", GB, 10)), Err("Tem a palavra \"cam\"".into()));
        assert_eq!(rule.judge(&hit("Show.S02E01.720p.WEB-DL-X", GB, 10)), Err("A resolução 720p não está na regra".into()));
        assert_eq!(rule.judge(&hit("Show.S02E01.1080p.WEB-DL-X", GB / 10, 10)), Err("Pequeno demais".into()));
        assert!(rule.judge(&hit("Show.S02E01.1080p.WEB-DL-X", 8 * GB, 10)).is_err());
        assert_eq!(rule.judge(&hit("Show.S02E01.1080p.WEB-DL-X", GB, 1)), Err("Poucas pessoas enviando".into()));
        let private = Hit { private: true, ..hit("Show.S02E01.1080p.WEB-DL-X", GB, 10) };
        assert!(Rule { auto: true, ..rule.clone() }.judge(&private).is_err(), "what is private is never taken by itself");
        assert!(rule.judge(&private).is_ok(), "it may still be told of");
    }

    #[test]
    fn the_preview_writes_nothing_down_and_a_run_tells_each_thing_once() {
        let mut rule = Rule { must: words("show"), ..Rule::default() };
        let hits = vec![hit("Show 1", 1, 1), hit("Other", 1, 1), hit("Show 2", 1, 1)];
        let preview = rule.dry_run(&hits);
        assert_eq!(preview.iter().filter(|p| p.is_ok()).count(), 2);
        assert!(rule.seen.is_empty());
        assert_eq!(rule.take_new(&hits), [0, 2]);
        assert!(rule.take_new(&hits).is_empty(), "nothing twice");
        assert_eq!(rule.dry_run(&hits)[0], Err("Já foi avisado antes".into()));
    }

    #[test]
    fn auto_download_is_off_and_a_rule_is_not_looked_at_too_often() {
        let rule: Rule = serde_json::from_str(r#"{"name":"x","term":"linux"}"#).unwrap();
        assert!(!rule.auto && rule.on && rule.looks());
        let quick = Rule { every: 1, last: 0, ..Rule::default() };
        assert!(!quick.due(10 * 60_000), "never more often than every 15 minutes");
        assert!(quick.due(15 * 60_000));
        assert!(!Rule { on: false, ..Rule::default() }.due(i64::MAX));
        let kept: Kept = serde_json::from_str("{}").unwrap();
        assert!(kept.rules.is_empty() && kept.inbox.is_empty());
    }

    #[test]
    fn the_inbox_keeps_the_newest() {
        let mut kept = Kept::default();
        kept.tell((0..150).map(|i| Notice { at: i, ..Notice::default() }).collect());
        kept.tell((0..100).map(|i| Notice { at: 1000 + i, ..Notice::default() }).collect());
        assert_eq!((kept.inbox.len(), kept.inbox[0].at, kept.unread()), (200, 1000, 200));
        assert_eq!(of_term("show s02", vec![hit("Show.S02E01", 1, 1), hit("Show.S01E01", 1, 1)]).len(), 1);
    }
}
