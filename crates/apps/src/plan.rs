//! What is planned: events and things to do of our own, and calendars that are followed. In a file that the calendar changes and the
//! dock reads, which also reminds.

use std::{collections::BTreeSet, fs, io, path::{Path, PathBuf}};

use kit::Date;
use serde::{Deserialize, Serialize};

use crate::ics;

/// Years of days: a rule that finds nothing stops looking.
const MOST: usize = 40_000;

mod iso {
    use super::*;
    use serde::{Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(d: &Option<Date>, s: S) -> Result<S::Ok, S::Error> {
        d.map(|d| d.to_string()).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Date>, D::Error> {
        Option::<String>::deserialize(d)?.map(|t| t.parse().map_err(|()| D::Error::custom("not a day"))).transpose()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unit {
    Day,
    Week,
    Month,
    Year,
}

/// When something happens again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub unit: Unit,
    pub each: u32,
    /// Of a week, from Sunday. None: the day of the first time.
    #[serde(default)]
    pub days: [bool; 7],
    /// Of a month: the second Tuesday is (2, 2), the last Friday (-1, 5).
    #[serde(default)]
    pub nth: Option<(i8, u8)>,
    #[serde(default)]
    pub count: Option<u32>,
    #[serde(default, with = "iso")]
    pub until: Option<Date>,
}

impl Rule {
    pub fn every(unit: Unit) -> Self {
        Self { unit, each: 1, days: [false; 7], nth: None, count: None, until: None }
    }

    pub fn on_days(days: [bool; 7]) -> Self {
        Self { days, ..Self::every(Unit::Week) }
    }

    /// The days of its `n`th day, week, month or year.
    fn turn(&self, start: Date, n: i32) -> Vec<Date> {
        let by = n * self.each.clamp(1, 1200) as i32;
        match self.unit {
            Unit::Day => vec![start.add_days(by)],
            Unit::Week if self.days == [false; 7] => vec![start.add_days(by * 7)],
            Unit::Week => {
                // A week begins on Monday.
                let monday = start.add_days(by * 7 - i32::from((start.weekday() + 6) % 7));
                (0..7).map(|d| monday.add_days(d)).filter(|d| self.days[usize::from(d.weekday())] && *d >= start).collect()
            }
            Unit::Month | Unit::Year => {
                let month = Date { day: 1, ..start }.add_months(if self.unit == Unit::Year { by * 12 } else { by });
                let day = match self.nth {
                    // A month without that day is left out.
                    None => Date::new(month.year, month.month, start.day),
                    Some((nth, weekday)) => {
                        let all: Vec<_> = (1..=month.month_length()).map(|day| Date { day, ..month }).filter(|d| d.weekday() == weekday).collect();
                        let at = if nth < 0 { all.len() as i32 + i32::from(nth) } else { i32::from(nth) - 1 };
                        usize::try_from(at).ok().and_then(|i| all.get(i).copied())
                    }
                };
                day.filter(|d| *d >= start).into_iter().collect()
            }
        }
    }
}

/// The days between `from` and `to`, both included, that something falls on which began on `start`.
pub fn days(start: Date, rule: Option<&Rule>, from: Date, to: Date) -> Vec<Date> {
    let Some(rule) = rule else { return if (from..=to).contains(&start) { vec![start] } else { Vec::new() } };
    let (mut seen, mut found) = (0, Vec::new());
    for n in 0..MOST as i32 {
        for day in rule.turn(start, n) {
            if day > to || rule.until.is_some_and(|u| day > u) || rule.count.is_some_and(|c| seen >= c) {
                return found;
            }
            seen += 1;
            if day >= from {
                found.push(day);
            }
        }
        // A rule that skips every month must still end.
        let months = n.saturating_mul(rule.each.clamp(1, 1200) as i32) * if rule.unit == Unit::Year { 12 } else { 1 };
        if matches!(rule.unit, Unit::Month | Unit::Year) && start.add_months(months) > to {
            break;
        }
    }
    found
}

/// A named task list (To Do parity).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskList {
    pub id: u32,
    pub name: String,
}

/// A step inside a task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subtask {
    pub id: u32,
    pub title: String,
    #[serde(default)]
    pub done: bool,
}

/// Which subset of tasks the "A fazer" view displays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskFilter {
    #[default]
    All,
    Important,
    List(u32),
}

/// Something of the user's own. With an hour it is an event, without one something to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: u32,
    pub title: String,
    #[serde(default, with = "iso")]
    pub day: Option<Date>,
    /// Of the day it begins at, and ends at.
    #[serde(default)]
    pub minute: Option<u16>,
    #[serde(default)]
    pub until: Option<u16>,
    #[serde(default)]
    pub rule: Option<Rule>,
    /// The last day it was done for. One without a day has the day on which it was done.
    #[serde(default, with = "iso")]
    pub done: Option<Date>,
    /// Optional task list id.
    #[serde(default)]
    pub list: Option<u32>,
    /// Ordered checklist steps inside a task.
    #[serde(default)]
    pub subtasks: Vec<Subtask>,
    /// Highlighted / starred priority task.
    #[serde(default)]
    pub important: bool,
}

impl Item {
    pub fn is_task(&self) -> bool {
        self.minute.is_none()
    }

    pub fn is_done_on(&self, day: Date) -> bool {
        self.is_done(day)
    }

    fn is_done(&self, day: Date) -> bool {
        self.done.is_some_and(|d| self.rule.is_none() || d >= day)
    }
}

/// A calendar from the web or from a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Followed {
    pub id: u32,
    pub name: String,
    /// None for one that came from a file.
    pub address: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// The id of the item, and for something to do whether it is done.
    Mine(u32, Option<bool>),
    /// The id of the calendar.
    Followed(u32),
}

/// One time that something happens.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub day: Date,
    pub minute: Option<u16>,
    pub until: Option<u16>,
    pub title: String,
    pub whose: Whose,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub items: Vec<Item>,
    pub lists: Vec<TaskList>,
    pub followed: Vec<Followed>,
    /// Minutes before an event that it is told. None: never.
    pub warn: Option<u16>,
    /// Up to when events were told, in minutes since 1970.
    pub told: i64,
}

impl Default for Book {
    fn default() -> Self {
        Self { items: Vec::new(), lists: Vec::new(), followed: Vec::new(), warn: Some(10), told: 0 }
    }
}

impl Book {
    fn file(dir: &Path) -> PathBuf {
        dir.join("plan.json")
    }

    /// Nothing kept yet is an empty book. One that cannot be read is an error, so that it is never written over.
    fn read(dir: &Path) -> io::Result<Self> {
        match fs::read_to_string(Self::file(dir)) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Read, change and write with nobody in between.
    pub fn change<T>(f: impl FnOnce(&mut Self) -> T) -> io::Result<(Self, T)> {
        Self::change_in(&crate::data_dir(), f)
    }

    fn change_in<T>(dir: &Path, f: impl FnOnce(&mut Self) -> T) -> io::Result<(Self, T)> {
        fs::create_dir_all(dir)?;
        let _lock = crate::ring::lock(&dir.join("plan.lock"))?;
        let before = Self::read(dir)?;
        let mut book = before.clone();
        let out = f(&mut book);
        if book != before {
            crate::write_whole(&Self::file(dir), &serde_json::to_string_pretty(&book)?)?;
        }
        Ok((book, out))
    }

    /// An id that neither an item, a list, a subtask nor a calendar has.
    pub fn free_id(&self) -> u32 {
        self.items
            .iter()
            .map(|i| i.id)
            .chain(self.items.iter().flat_map(|i| i.subtasks.iter().map(|s| s.id)))
            .chain(self.lists.iter().map(|l| l.id))
            .chain(self.followed.iter().map(|f| f.id))
            .max()
            .unwrap_or(0)
            + 1
    }
}

/// The book with what the followed calendars say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub book: Book,
    pub events: Vec<(u32, Vec<ics::Event>)>,
}

/// Where what a followed calendar said last is kept.
fn copy(dir: &Path, id: u32) -> PathBuf {
    dir.join("calendars").join(format!("{id}.ics"))
}

impl Plan {
    pub fn load() -> io::Result<Self> {
        Self::load_from(&crate::data_dir())
    }

    fn load_from(dir: &Path) -> io::Result<Self> {
        let book = Book::read(dir)?;
        // One that was never reached is empty.
        let events = book.followed.iter().filter_map(|f| Some((f.id, ics::read(&fs::read_to_string(copy(dir, f.id)).ok()?)?.events))).collect();
        Ok(Self { book, events })
    }

    /// Everything between two days, both included, in the order of the clock. What has no hour comes first.
    pub fn between(&self, from: Date, to: Date) -> Vec<Entry> {
        let mut all = Vec::new();
        for item in &self.book.items {
            let Some(start) = item.day else { continue };
            all.extend(days(start, item.rule.as_ref(), from, to).into_iter().map(|day| Entry {
                day, minute: item.minute, until: item.until, title: item.title.clone(),
                whose: Whose::Mine(item.id, item.is_task().then(|| item.is_done(day))),
            }));
        }
        for (id, events) in &self.events {
            all.extend(events.iter().flat_map(|e| e.between(from, to)).map(|t| Entry { day: t.day, minute: t.minute, until: t.until, title: t.title, whose: Whose::Followed(*id) }));
        }
        all.sort_by(|a, b| (a.day, a.minute, a.until, &a.title).cmp(&(b.day, b.minute, b.until, &b.title)));
        all
    }

    /// What there is to do without a day, and what was left behind before `today`.
    pub fn waiting(&self, today: Date) -> Vec<&Item> {
        let mut all: Vec<_> = self.book.items.iter()
            .filter(|i| i.is_task() && i.rule.is_none() && i.day.is_none_or(|d| d < today))
            // What was done today stays in sight until the day ends.
            .filter(|i| i.done.is_none_or(|d| d == today)).collect();
        all.sort_by_key(|i| (i.done.is_some(), !i.important, i.day.is_none(), i.day, i.id));
        all
    }

    /// Tasks matching `filter` for the To Do view (undated, overdue, upcoming, and recurring tasks).
    pub fn tasks_for(&self, today: Date, filter: TaskFilter) -> Vec<&Item> {
        let mut all: Vec<_> = self.book.items.iter()
            .filter(|i| i.is_task())
            .filter(|i| match filter {
                TaskFilter::All => true,
                TaskFilter::Important => i.important,
                TaskFilter::List(id) => i.list == Some(id),
            })
            .filter(|i| i.rule.is_some() || i.done.is_none_or(|d| d >= today))
            .collect();
        all.sort_by_key(|i| (i.is_done(today), !i.important, i.day.is_none(), i.day, i.id));
        all
    }

    /// Count of incomplete tasks in `filter` on `today`, for sidebar badges.
    pub fn open_task_count(&self, today: Date, filter: TaskFilter) -> usize {
        self.tasks_for(today, filter).into_iter().filter(|i| !i.is_done(today)).count()
    }

    /// The days of a month that have something, with the days beside it that a page of the calendar shows. What is on every day marks none.
    pub fn marks(&self, month: Date) -> BTreeSet<Date> {
        let daily = |e: &Entry| matches!(e.whose, Whose::Mine(id, _) if self.book.items.iter().any(|i| i.id == id && i.rule.as_ref().is_some_and(|r| r.unit == Unit::Day && r.each == 1)));
        let first = Date { day: 1, ..month }.add_days(-7);
        self.between(first, first.add_days(51)).into_iter().filter(|e| !daily(e)).map(|e| e.day).collect()
    }

    /// Events that begin after `after` and until `until`, in minutes since 1970 of the clock where the user is.
    fn starting(&self, after: i64, until: i64) -> Vec<Entry> {
        let day = |m: i64| epoch().add_days(m.div_euclid(1440) as i32);
        self.between(day(after), day(until)).into_iter().filter(|e| {
            e.minute.is_some_and(|m| (after + 1..=until).contains(&minutes(e.day, m)))
        }).collect()
    }
}

fn epoch() -> Date {
    Date { year: 1970, month: 1, day: 1 }
}

pub fn minutes(day: Date, minute: u16) -> i64 {
    i64::from(day.days_since(epoch())) * 1440 + i64::from(minute)
}

/// The day and its minute, where the user is.
pub fn now() -> (Date, u16) {
    let t = system::dock::clock::local_time();
    (Date { year: i32::from(t.year), month: t.month as u8, day: t.day as u8 }, t.hour as u16 * 60 + t.minute as u16)
}

/// The events to tell now, each once, whoever asks. `plan` is what the asker knows already.
pub fn due(plan: &Plan, now: (Date, u16)) -> io::Result<Vec<Entry>> {
    due_in(&crate::data_dir(), plan, now)
}

fn due_in(dir: &Path, plan: &Plan, now: (Date, u16)) -> io::Result<Vec<Entry>> {
    let Some(warn) = plan.book.warn else { return Ok(Vec::new()) };
    let now = minutes(now.0, now.1);
    let until = now + i64::from(warn);
    // An event that began while the PC was off is not news. One that was told is not either, unless the clock went back.
    let after = |told: i64| if told > until { now - 1 } else { told.max(now - 1) };
    if plan.starting(after(plan.book.told), until).is_empty() {
        return Ok(Vec::new());
    }
    Ok(Book::change_in(dir, |b| {
        let found = plan.starting(after(b.told), until);
        b.told = until;
        found
    })?.1)
}

const LARGEST: u64 = 20 << 20;

/// Reads a calendar from the web, and keeps what it says. The error is for the user.
pub fn fetch(address: &str) -> Result<String, String> {
    let address = address.trim();
    // The scheme that calendars are offered with is only a name for the usual one.
    let address = address.strip_prefix("webcal://").map_or_else(|| address.to_owned(), |rest| format!("https://{rest}"));
    if !address.starts_with("https://") && !address.starts_with("http://") {
        return Err(t!("O endereço começa com https:// ou webcal://").into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build().into();
    let read = || agent.get(&address).call()?.body_mut().with_config().limit(LARGEST).read_to_string();
    let text = read().map_err(|e| match e {
        ureq::Error::StatusCode(404 | 410) => t!("Não há calendário neste endereço.").to_owned(),
        ureq::Error::StatusCode(401 | 403) => t!("Este calendário é privado. Use o endereço secreto dele.").to_owned(),
        e => {
            eprintln!("a calendar was not reached: {e}");
            t!("O endereço não respondeu.").to_owned()
        }
    })?;
    if ics::read(&text).is_none() { Err(t!("O que há neste endereço não é um calendário.").into()) } else { Ok(text) }
}

/// Follows a calendar that was read already. Gives its name.
pub fn follow(address: Option<&str>, text: &str, fallback: &str) -> io::Result<String> {
    follow_in(&crate::data_dir(), address, text, fallback)
}

fn follow_in(dir: &Path, address: Option<&str>, text: &str, fallback: &str) -> io::Result<String> {
    let said = ics::read(text);
    let name = said.as_ref().and_then(|c| c.name.clone()).unwrap_or_else(|| fallback.to_owned());
    let (_, id) = Book::change_in(dir, |b| {
        // From the web, the same address. From a file, one that says the same: another file may only have the same name.
        let same = b.followed.iter().find(|f| f.address.as_deref() == address && (address.is_some() || said.is_some() && fs::read_to_string(copy(dir, f.id)).is_ok_and(|t| ics::read(&t) == said))).map(|f| f.id);
        same.unwrap_or_else(|| {
            let id = b.free_id();
            b.followed.push(Followed { id, name: name.clone(), address: address.map(str::to_owned) });
            id
        })
    })?;
    keep(dir, id, text)?;
    Ok(name)
}

fn keep(dir: &Path, id: u32, text: &str) -> io::Result<()> {
    let file = copy(dir, id);
    fs::create_dir_all(file.parent().expect("it has a folder"))?;
    crate::write_whole(&file, text)
}

pub fn unfollow(id: u32) -> io::Result<()> {
    Book::change(|b| b.followed.retain(|f| f.id != id))?;
    let _ = fs::remove_file(copy(&crate::data_dir(), id));
    Ok(())
}

/// Reads again the calendars that are older than an hour. True when one of them was read.
pub fn refresh() -> bool {
    let dir = crate::data_dir();
    let Ok(book) = Book::read(&dir) else { return false };
    let old = |id| {
        let age = fs::metadata(copy(&dir, id)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        age.is_none_or(|a| a.as_secs() > 3600)
    };
    let mut read = false;
    for f in book.followed.iter().filter(|f| old(f.id)) {
        if let Some(address) = &f.address && let Ok(text) = fetch(address) {
            read |= keep(&dir, f.id, &text).is_ok();
        }
    }
    read
}

/// When the book or a calendar changed last, to know that it must be read again.
pub fn stamp() -> Option<std::time::SystemTime> {
    let dir = crate::data_dir();
    let time = |p: PathBuf| fs::metadata(p).and_then(|m| m.modified()).ok();
    let copies = fs::read_dir(dir.join("calendars")).into_iter().flatten().flatten().filter_map(|e| time(e.path()));
    copies.chain(time(Book::file(&dir))).max()
}

/// How Windows knows who tells an event. `setup.rs` gives it a name.
pub fn app_id() -> String {
    format!("{}.Planner", crate::SUITE)
}

/// Tells events when their time comes, and keeps the followed calendars fresh, from now until the program ends.
pub fn keep_watch() {
    let _ = std::thread::Builder::new().name("plan".into()).spawn(|| {
        let (mut seen, mut plan, mut asked) = (None, Plan::default(), std::time::Instant::now());
        refresh();
        loop {
            let now_seen = stamp();
            if now_seen != seen {
                match Plan::load() {
                    Ok(p) => (seen, plan) = (now_seen, p),
                    Err(e) => eprintln!("the plan was not read: {e}"),
                }
            }
            match due(&plan, now()) {
                Ok(all) => all.iter().for_each(tell),
                Err(e) => eprintln!("the plan was not kept: {e}"),
            }
            if asked.elapsed().as_secs() > 1800 {
                asked = std::time::Instant::now();
                refresh();
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
    });
}

/// The calendar's window, on today.
pub fn open() {
    let done = crate::beside("planner.exe", "Planner.exe").ok_or(io::ErrorKind::NotFound.into()).and_then(|exe| crate::start(&mut std::process::Command::new(exe)));
    if let Err(e) = done {
        eprintln!("the calendar did not open: {e}");
    }
}

fn tell(e: &Entry) {
    let (today, minute) = now();
    let at = e.minute.map(|m| crate::words::time_text(m, e.until)).unwrap_or_default();
    let when = match minutes(e.day, e.minute.unwrap_or(0)) - minutes(today, minute) {
        ..=0 => tf!("Agora, {at}"),
        n @ 1..60 => tn!(n, "Em 1 minuto, {at}", "Em {n} minutos, {at}"),
        _ => format!("{}, {at}", crate::words::day_text(e.day, today)),
    };
    let toast = system::toast_post::Toast { tag: &format!("{}-{:?}", e.day, e.minute), title: &e.title, lines: &[&when], launch: "open", buttons: &[], stays: false };
    if let Err(e) = system::toast_post::show(&app_id(), &toast, |_| open()) {
        eprintln!("an event was not told: {e}");
        system::sound::notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn found(start: &str, rule: Rule, from: &str, to: &str) -> Vec<String> {
        days(d(start), Some(&rule), d(from), d(to)).iter().map(Date::to_string).collect()
    }

    #[test]
    fn a_rule_falls_on_its_days() {
        let mut work = [true; 7];
        (work[0], work[6]) = (false, false);
        // It begins on a Saturday, so the first time is the Monday after.
        assert_eq!(found("2026-12-26", Rule::on_days(work), "2026-12-01", "2026-12-30"), ["2026-12-28", "2026-12-29", "2026-12-30"]);
        let two = Rule { each: 2, count: Some(3), ..Rule::every(Unit::Week) };
        assert_eq!(found("2026-01-05", two, "2026-01-06", "2027-01-01"), ["2026-01-19", "2026-02-02"]);
        assert_eq!(found("2026-01-31", Rule::every(Unit::Month), "2026-01-01", "2026-05-31"), ["2026-01-31", "2026-03-31", "2026-05-31"]);
        let second = Rule { nth: Some((2, 2)), ..Rule::every(Unit::Month) };
        assert_eq!(found("2026-01-13", second, "2026-01-01", "2026-03-31"), ["2026-01-13", "2026-02-10", "2026-03-10"]);
        let last = Rule { nth: Some((-1, 5)), until: Some(d("2026-02-28")), ..Rule::every(Unit::Month) };
        assert_eq!(found("2026-01-30", last, "2026-01-01", "2026-12-31"), ["2026-01-30", "2026-02-27"]);
        assert_eq!(found("2024-02-29", Rule::every(Unit::Year), "2024-01-01", "2032-12-31"), ["2024-02-29", "2028-02-29", "2032-02-29"]);
        assert_eq!(found("2016-01-01", Rule::every(Unit::Day), "2026-12-26", "2026-12-26").len(), 1);
        assert!(days(d("2026-12-26"), None, d("2026-12-27"), d("2027-01-01")).is_empty());
        // One that never falls on a day ends too.
        assert!(found("2026-12-26", Rule { nth: Some((6, 1)), ..Rule::every(Unit::Month) }, "2026-12-01", "2027-12-01").is_empty());
    }

    fn item(id: u32, day: Option<&str>, minute: Option<u16>) -> Item {
        Item { id, title: format!("i{id}"), day: day.map(d), minute, until: None, rule: None, done: None, list: None, subtasks: Vec::new(), important: false }
    }

    #[test]
    fn a_day_is_in_the_order_of_the_clock() {
        let mut weekly = item(3, Some("2026-12-19"), None);
        weekly.rule = Some(Rule::every(Unit::Week));
        weekly.done = Some(d("2026-12-19"));
        let mut plan = Plan::default();
        plan.book.items = vec![item(1, Some("2026-12-26"), Some(900)), item(2, Some("2026-12-26"), Some(60)), weekly, item(4, Some("2026-12-20"), None), item(5, None, None)];
        let day = d("2026-12-26");
        let all: Vec<_> = plan.between(day, day).into_iter().map(|e| e.whose).collect();
        assert_eq!(all, [Whose::Mine(3, Some(false)), Whose::Mine(2, None), Whose::Mine(1, None)]);
        assert_eq!(plan.between(d("2026-12-19"), d("2026-12-19"))[0].whose, Whose::Mine(3, Some(true)));
        assert_eq!(plan.waiting(day).iter().map(|i| i.id).collect::<Vec<_>>(), [4, 5]);
        plan.book.items[3].done = Some(day);
        plan.book.items[4].done = Some(d("2026-12-25"));
        assert_eq!(plan.waiting(day).iter().map(|i| i.id).collect::<Vec<_>>(), [4]);
        assert!(plan.marks(day).contains(&day) && !plan.marks(day).contains(&d("2026-12-24")));
    }

    #[test]
    fn an_event_is_told_once() {
        let dir = std::env::temp_dir().join(format!("plan-{}", std::process::id()));
        let day = d("2026-12-31");
        let (book, _) = Book::change_in(&dir, |b| b.items = vec![item(1, Some("2027-01-01"), Some(5)), item(2, Some("2026-12-31"), Some(1435))]).unwrap();
        let ask = |at: u16| {
            let plan = Plan::load_from(&dir).unwrap();
            due_in(&dir, &plan, (day, at)).unwrap().iter().map(|e| e.whose).collect::<Vec<_>>()
        };
        assert_eq!(book.warn, Some(10));
        assert!(ask(1424).is_empty());
        assert_eq!(ask(1425), [Whose::Mine(2, None)]);
        assert!(ask(1426).is_empty());
        // The one after midnight.
        assert_eq!(ask(1436), [Whose::Mine(1, None)]);
        assert!(ask(1437).is_empty());
        assert_eq!(Plan::load_from(&dir).unwrap().book.items.len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_same_calendar_is_followed_once() {
        let dir = std::env::temp_dir().join(format!("plan-same-{}", std::process::id()));
        let text = |title: &str, stamp: &str| format!("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTAMP:{stamp}\r\nDTSTART;VALUE=DATE:20261224\r\nSUMMARY:{title}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
        let count = || Book::read(&dir).unwrap().followed.len();
        follow_in(&dir, None, &text("a", "20261201T000000Z"), "casa").unwrap();
        // Written again on another day, it says the same.
        follow_in(&dir, None, &text("a", "20261202T000000Z"), "casa").unwrap();
        assert_eq!(count(), 1);
        follow_in(&dir, None, &text("b", "20261201T000000Z"), "casa").unwrap();
        assert_eq!(count(), 2, "only the name is the same");
        for title in ["a", "b"] {
            follow_in(&dir, Some("https://x/y.ics"), &text(title, "20261201T000000Z"), "x").unwrap();
        }
        assert_eq!(count(), 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_plan_json_loads_with_todo_defaults() {
        let raw = r#"{"items":[{"id":1,"title":"Comprar pão"}],"followed":[],"warn":10,"told":0}"#;
        let book: Book = serde_json::from_str(raw).unwrap();
        assert!(book.lists.is_empty());
        assert_eq!(book.items.len(), 1);
        assert_eq!(book.items[0].list, None);
        assert!(book.items[0].subtasks.is_empty());
        assert!(!book.items[0].important);
    }

    #[test]
    fn tasks_filter_by_list_priority_and_recurrence() {
        let today = d("2026-12-26");
        let mut plan = Plan::default();
        plan.book.lists = vec![TaskList { id: 10, name: "Compras".into() }];
        let mut starred = item(1, None, None);
        starred.important = true;
        let mut listed = item(2, None, None);
        listed.list = Some(10);
        let mut daily = item(3, Some("2026-12-26"), None);
        daily.rule = Some(Rule::every(Unit::Day));
        let mut done_old = item(4, None, None);
        done_old.done = Some(d("2026-12-20"));
        let event = item(5, Some("2026-12-26"), Some(900));
        plan.book.items = vec![listed, daily, starred, done_old, event];

        let all_ids: Vec<u32> = plan.tasks_for(today, TaskFilter::All).into_iter().map(|i| i.id).collect();
        assert_eq!(all_ids, vec![1, 3, 2], "important first, then dated tasks before undated; old done and events excluded");
        assert_eq!(plan.open_task_count(today, TaskFilter::All), 3);
        assert_eq!(plan.tasks_for(today, TaskFilter::Important).into_iter().map(|i| i.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(plan.tasks_for(today, TaskFilter::List(10)).into_iter().map(|i| i.id).collect::<Vec<_>>(), vec![2]);
        assert_eq!(plan.between(today, today).len(), 2, "recurring task and event both appear on calendar");
    }
}
