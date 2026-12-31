//! What the clock keeps: alarms, the timer, the stopwatch and time without notices. In one file that the clock changes and the dock
//! watches, so that an alarm rings with the clock closed. Whoever takes a ring first, under the file's lock, is the one that shows it.
//!
//! Times are milliseconds since 1970, in UTC. An alarm is an hour of the day where the user is.

use std::{
    fs, io,

    path::{Path, PathBuf},
    process::Command,
    sync::Once,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use system::held::{Held, hold};

const MINUTE: i64 = 60_000;
/// An alarm still rings this late, when the PC slept through it. After that it is of no use.
const LATE: i64 = 30 * MINUTE;


pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Alarm {
    pub id: i64,
    pub hour: u8,
    pub minute: u8,
    /// From Monday. None: it rings once.
    pub days: [bool; 7],
    pub on: bool,
    /// It rings for hours after this one: when it was made, turned on or rang last.
    pub since: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timer {
    pub total: i64,
    pub ends: i64,
    /// What was left when it was stopped.
    pub left: Option<i64>,
}

impl Timer {
    pub fn left(&self, now: i64) -> i64 {
        self.left.unwrap_or(self.ends - now).clamp(0, self.total)
    }
}

/// Time that can be stopped and go on, also with the window closed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Watch {
    before: i64,
    since: Option<i64>,
    /// The time at each mark, the first one first.
    pub laps: Vec<i64>,
}

impl Watch {
    pub fn passed(&self, now: i64) -> i64 {
        self.before + self.since.map_or(0, |s| (now - s).max(0))
    }

    pub fn run(&mut self, now: i64) {
        self.since.get_or_insert(now);
    }

    pub fn pause(&mut self, now: i64) {
        (self.before, self.since) = (self.passed(now), None);
    }

    pub fn running(&self) -> bool {
        self.since.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Focus {
    pub from: i64,
    pub until: i64,
    /// Notices were already held back, and stay so afterwards.
    pub was_quiet: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snooze {
    pub at: i64,
    /// What the alarm says: its hour.
    pub hour: u8,
    pub minute: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ring {
    Alarm { hour: u8, minute: u8 },
    Timer { total: i64 },
    /// Time without notices is over. `quiet`: how it was before.
    Focus { was_quiet: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub alarms: Vec<Alarm>,
    pub snoozed: Vec<Snooze>,
    pub timer: Option<Timer>,
    pub watch: Watch,
    pub focus: Option<Focus>,
}

/// Day of the week from Monday, hour and minute, where the user is.
fn local(at: i64) -> (usize, u8, u8) {
    let t = system::toasts::local_clock(at.div_euclid(1000));
    t.map_or((0, 0, 0), |t| (system::dock::clock::weekday_mon0(t.year, t.month, t.day).min(6), t.hour, t.minute))
}

impl Alarm {
    fn rings_at(&self, (day, hour, minute): (usize, u8, u8)) -> bool {
        (hour, minute) == (self.hour, self.minute) && (self.days == [false; 7] || self.days[day])
    }

    /// Whether one of its hours came after `since` and until `now`.
    fn due(&self, now: i64, local: &impl Fn(i64) -> (usize, u8, u8)) -> bool {
        // (whole minutes: every offset from UTC in use is one)
        let mut at = now.div_euclid(MINUTE) * MINUTE;
        while at > self.since.max(now - LATE) {
            if self.rings_at(local(at)) {
                return true;
            }
            at -= MINUTE;
        }
        false
    }

    /// How long until it rings.
    pub fn wait(&self, now: i64) -> Option<i64> {
        self.wait_as(now, &local)
    }

    fn wait_as(&self, now: i64, local: &impl Fn(i64) -> (usize, u8, u8)) -> Option<i64> {
        let first = now.div_euclid(MINUTE) * MINUTE + MINUTE;
        (0..=8 * 24 * 60).map(|m| first + m * MINUTE).find(|at| self.rings_at(local(*at))).map(|at| at - now).filter(|_| self.on)
    }
}

impl Book {
    fn take_due(&mut self, now: i64, local: &impl Fn(i64) -> (usize, u8, u8)) -> Vec<Ring> {
        let mut rings = Vec::new();
        for a in self.alarms.iter_mut().filter(|a| a.on) {
            if a.due(now, local) {
                rings.push(Ring::Alarm { hour: a.hour, minute: a.minute });
                a.since = now;
                a.on = a.days != [false; 7];
            }
        }
        self.snoozed.retain(|s| {
            let due = s.at <= now;
            if due && now - s.at < LATE {
                rings.push(Ring::Alarm { hour: s.hour, minute: s.minute });
            }
            !due
        });
        if let Some(t) = self.timer.filter(|t| t.left.is_none() && t.ends <= now) {
            rings.push(Ring::Timer { total: t.total });
            self.timer = None;
        }
        if let Some(f) = self.focus.filter(|f| f.until <= now) {
            rings.push(Ring::Focus { was_quiet: f.was_quiet });
            self.focus = None;
        }
        rings
    }

    /// Ends the focus, and has the notices back with `give_back` unless they were held back before it. When that fails the focus stays, so that
    /// the next start tries again. `known` stands for a focus that is not in the book any more.
    fn end_focus(&mut self, known: Option<Focus>, give_back: impl FnOnce() -> bool) {
        if let Some(f) = self.focus.or(known) && (f.was_quiet || give_back()) {
            self.focus = None;
        }
    }

    fn file(dir: &Path) -> PathBuf {
        dir.join("clock.json")
    }

    /// Nothing kept yet is an empty book. One that cannot be read is an error, so that it is never written over.
    fn read(dir: &Path) -> io::Result<Self> {
        match fs::read_to_string(Self::file(dir)) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn load() -> io::Result<Self> {
        Self::read(&crate::data_dir())
    }

    /// Read, change and write with nobody in between.
    pub fn change<T>(f: impl FnOnce(&mut Self) -> T) -> io::Result<(Self, T)> {
        Self::change_in(&crate::data_dir(), f)
    }

    fn change_in<T>(dir: &Path, f: impl FnOnce(&mut Self) -> T) -> io::Result<(Self, T)> {
        fs::create_dir_all(dir)?;
        let _lock = lock(&dir.join("clock.lock"))?;
        let before = Self::read(dir)?;
        let mut book = before.clone();
        let out = f(&mut book);
        if book != before {
            crate::write_whole(&Self::file(dir), &serde_json::to_string_pretty(&book)?)?;
        }
        Ok((book, out))
    }
}

/// Starts a timer immediately in the shared clock book so `keep()` (in the dock) rings it when due.
pub fn start_timer(duration: Duration) -> io::Result<Timer> {
    start_timer_in(&crate::data_dir(), duration, now())
}

fn start_timer_in(dir: &Path, duration: Duration, at: i64) -> io::Result<Timer> {
    let total = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX).max(1_000);
    let timer = Timer { total, ends: at.saturating_add(total), left: None };
    Book::change_in(dir, |b| b.timer = Some(timer))?;
    Ok(timer)
}

/// "Do not disturb", from any switch. A focus of the clock turns the same one: silence asked for by hand stays when the focus ends, and asking for the
/// notices back ends the focus. Gives whether it is quiet now, by what Windows says.
pub fn set_quiet(on: bool) -> bool {
    use system::toasts::mute;
    let asked = Book::change(|b| match (on, &mut b.focus) {
        (true, Some(f)) => f.was_quiet = true,
        (false, f) => *f = None,
        (true, None) => {}
    });
    if let Err(e) = asked {
        eprintln!("the focus was not changed: {e}");
    }
    mute::set_banners_enabled(!on);
    !mute::banners_enabled()
}

/// For a clock that closes where no dock goes on for it: the focus ends and the notices are back. `known` is the focus its window shows, since
/// [`keep`] may have taken it a moment ago, or the file may not open. Blocks.
pub fn leave_focus(known: Option<Focus>) {
    let give_back = || system::toasts::mute::set_banners_enabled(true);
    if let Err(e) = Book::change(|b| b.end_focus(known, give_back)) {
        eprintln!("the focus was not ended: {e}");
        if known.is_some_and(|f| !f.was_quiet) {
            give_back();
        }
    }
}

/// Gone with its owner, however that ends.
pub(crate) fn lock(file: &Path) -> io::Result<Held> {
    let mut tries = 0;
    loop {
        match hold(file, false) {
            Err(_) if tries < 100 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

/// What the ringing window is started with, and reads back.
pub fn to_args(ring: &Ring) -> Vec<String> {
    let (kind, a, b) = match *ring {
        Ring::Alarm { hour, minute } => ("alarm", i64::from(hour), i64::from(minute)),
        Ring::Timer { total } => ("timer", total, 0),
        Ring::Focus { was_quiet } => ("focus", i64::from(was_quiet), 0),
    };
    vec!["--ring".into(), kind.into(), a.to_string(), b.to_string()]
}

pub fn from_args(args: &[String]) -> Option<Ring> {
    let [flag, kind, a, b] = args else { return None };
    let (a, b): (i64, i64) = (a.parse().ok()?, b.parse().ok()?);
    match (flag.as_str(), kind.as_str()) {
        ("--ring", "alarm") => Some(Ring::Alarm { hour: u8::try_from(a).ok().filter(|h| *h < 24)?, minute: u8::try_from(b).ok().filter(|m| *m < 60)? }),
        ("--ring", "timer") => Some(Ring::Timer { total: a }),
        ("--ring", "focus") => Some(Ring::Focus { was_quiet: a != 0 }),
        _ => None,
    }
}

/// Rings what is due, from now until the program ends. Asking for it twice does nothing.
pub fn keep() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = std::thread::Builder::new().name("alarms".into()).spawn(|| {
            let dir = crate::data_dir();
            let (mut stamp, mut book) = (None, Book::default());
            loop {
                let now_stamp = fs::metadata(Book::file(&dir)).and_then(|m| m.modified()).ok();
                if now_stamp != stamp {
                    match Book::read(&dir) {
                        Ok(b) => (stamp, book) = (now_stamp, b),
                        Err(e) => eprintln!("the alarms were not read: {e}"),
                    }
                }
                // On a copy first: the file is only locked when something rings.
                if !book.clone().take_due(now(), &local).is_empty() {
                    match Book::change_in(&dir, |b| b.take_due(now(), &local)) {
                        Ok((_, rings)) => rings.iter().for_each(show),
                        Err(e) => eprintln!("the alarms were not kept: {e}"),
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    });
}

fn show(ring: &Ring) {
    if let Ring::Focus { was_quiet: false } = ring {
        system::toasts::mute::set_banners_enabled(true);
    }
    let done = crate::beside("clock.exe", "Clock.exe").ok_or(io::ErrorKind::NotFound.into()).and_then(|exe| crate::start(Command::new(exe).args(to_args(ring))));
    if let Err(e) = done {
        eprintln!("the alarm was not shown: {e}");
        system::sound::notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    /// Day 0 is a Monday.
    fn plain(at: i64) -> (usize, u8, u8) {
        (at.div_euclid(DAY).rem_euclid(7) as usize, (at.rem_euclid(DAY) / HOUR) as u8, (at.rem_euclid(HOUR) / MINUTE) as u8)
    }

    fn alarm(hour: u8, days: [bool; 7]) -> Alarm {
        Alarm { id: 1, hour, minute: 30, days, on: true, since: 0 }
    }

    #[test]
    fn an_alarm_rings_once_an_hour_of_its_own() {
        let at = 7 * HOUR + 30 * MINUTE;
        let mut book = Book { alarms: vec![alarm(7, [false; 7])], ..Default::default() };
        assert!(book.take_due(at - 1, &plain).is_empty());
        assert_eq!(book.take_due(at + 400, &plain), [Ring::Alarm { hour: 7, minute: 30 }]);
        assert!(!book.alarms[0].on, "with no days, once");
        assert!(book.take_due(at + 900, &plain).is_empty());
        // Every Tuesday.
        let mut days = [false; 7];
        days[1] = true;
        let mut book = Book { alarms: vec![alarm(7, days)], ..Default::default() };
        assert!(book.take_due(at, &plain).is_empty());
        assert_eq!(book.take_due(DAY + at, &plain).len(), 1);
        assert!(book.take_due(DAY + at + MINUTE, &plain).is_empty() && book.alarms[0].on);
        assert_eq!(book.take_due(8 * DAY + at + 5 * MINUTE, &plain).len(), 1, "a little late, after sleep");
        assert!(book.take_due(15 * DAY + at + LATE + MINUTE, &plain).is_empty(), "too late");
    }

    #[test]
    fn one_made_after_its_hour_waits_for_the_next_day() {
        let at = 7 * HOUR + 30 * MINUTE;
        let made = Alarm { since: at + 5 * MINUTE, ..alarm(7, [false; 7]) };
        let mut book = Book { alarms: vec![made.clone()], ..Default::default() };
        assert!(book.take_due(at + 6 * MINUTE, &plain).is_empty());
        assert_eq!(made.wait_as(at + 6 * MINUTE, &plain), Some(DAY - 6 * MINUTE));
        assert_eq!(Alarm { on: false, ..made }.wait_as(at, &plain), None);
    }

    #[test]
    fn a_timer_a_nap_and_the_quiet_end() {
        let mut book = Book {
            timer: Some(Timer { total: 10, ends: 100, left: None }), focus: Some(Focus { from: 0, until: 100, was_quiet: true }),
            snoozed: vec![Snooze { at: 100, hour: 7, minute: 0 }, Snooze { at: 200, hour: 8, minute: 0 }], ..Default::default()
        };
        assert!(book.take_due(99, &plain).is_empty());
        assert_eq!(book.take_due(100, &plain).len(), 3);
        assert_eq!((book.timer, book.focus, book.snoozed.len()), (None, None, 1));
        let mut stopped = Book { timer: Some(Timer { total: 10, ends: 100, left: Some(4) }), ..Default::default() };
        assert!(stopped.take_due(1000, &plain).is_empty());
        assert_eq!(stopped.timer.unwrap().left(1000), 4);
    }

    #[test]
    fn a_focus_that_ends_early_gives_the_notices_back() {
        let focus = |was_quiet| Some(Focus { from: 0, until: 100, was_quiet });
        let end = |now: Option<Focus>, known: Option<Focus>, works: bool| {
            let (mut book, mut asked) = (Book { focus: now, ..Default::default() }, false);
            book.end_focus(known, || {
                asked = true;
                works
            });
            (book.focus, asked)
        };
        assert_eq!(end(focus(false), None, true), (None, true));
        assert_eq!(end(focus(true), None, true), (None, false), "silence asked for by hand stays");
        assert_eq!(end(focus(false), None, false), (focus(false), true), "the next start tries again");
        assert_eq!(end(None, focus(false), true), (None, true), "taken a moment ago");
        assert_eq!(end(None, None, true), (None, false));
    }

    #[test]
    fn a_pause_keeps_the_time() {
        let mut w = Watch::default();
        w.run(0);
        w.run(5);
        w.pause(10);
        assert_eq!(w.passed(99), 10);
        w.run(100);
        assert_eq!((w.passed(105), w.running()), (15, true));
    }

    #[test]
    fn only_one_takes_a_ring() {
        let dir = std::env::temp_dir().join(format!("ring-test-{}", std::process::id()));
        Book::change_in(&dir, |b| b.timer = Some(Timer { total: 1, ends: 1, left: None })).unwrap();
        let taken: usize = std::thread::scope(|s| {
            let all: Vec<_> = (0..4).map(|_| s.spawn(|| Book::change_in(&dir, |b| b.take_due(5, &plain)).unwrap().1.len())).collect();
            all.into_iter().map(|t| t.join().unwrap()).sum()
        });
        assert_eq!(taken, 1);
        // A damaged file is left alone.
        fs::write(Book::file(&dir), "{").unwrap();
        assert!(Book::change_in(&dir, |b| b.alarms.clear()).is_err());
        assert_eq!(fs::read_to_string(Book::file(&dir)).unwrap(), "{");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_ring_goes_through_the_command_line() {
        for ring in [Ring::Alarm { hour: 7, minute: 5 }, Ring::Timer { total: 90_000 }, Ring::Focus { was_quiet: true }] {
            assert_eq!(from_args(&to_args(&ring)), Some(ring));
        }
        assert_eq!(from_args(&["--ring".into(), "alarm".into(), "25".into(), "0".into()]), None);
    }

    #[test]
    fn start_timer_writes_a_due_timer_to_the_book() {
        let dir = std::env::temp_dir().join(format!("ring-start-timer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let timer = start_timer_in(&dir, Duration::from_secs(600), 10_000).unwrap();
        assert_eq!(timer, Timer { total: 600_000, ends: 610_000, left: None });
        let mut read = Book::read(&dir).unwrap();
        assert!(read.take_due(609_999, &plain).is_empty());
        assert_eq!(read.take_due(610_000, &plain), [Ring::Timer { total: 600_000 }]);
        let _ = fs::remove_dir_all(&dir);
    }
}
