//! What Windows and programs wrote in the log. Their text comes from anybody: it is shown, never followed.

use std::collections::HashMap;

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::EventLog::*;
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Critical,
    Error,
    Warning,
    Information,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub level: Level,
    pub source: String,
    pub number: u32,
    /// UTC, "2026-01-31T10:20:30": what they are ordered by.
    pub at: String,
    /// Year, month, day, hour, minute, here.
    pub here: Option<[u16; 5]>,
    pub text: String,
}

struct Held(EVT_HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        unsafe { let _ = EvtClose(self.0); }
    }
}

/// More than this is not read: the newest are.
const MOST: usize = 400;

/// What stands between two marks of the XML that Windows writes, which has always the same order and quotes.
fn between<'a>(xml: &'a str, from: &str, to: &str) -> Option<&'a str> {
    let rest = &xml[xml.find(from)? + from.len()..];
    Some(&rest[..rest.find(to)?])
}

fn here(at: &str) -> Option<[u16; 5]> {
    let mut n = at.get(..19)?.split(['-', 'T', ':']).map_while(|p| p.parse::<u16>().ok());
    let mut next = || n.next();
    let utc = SYSTEMTIME { wYear: next()?, wMonth: next()?, wDay: next()?, wHour: next()?, wMinute: next()?, ..Default::default() };
    let mut t = SYSTEMTIME::default();
    unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut t) }.ok()?;
    Some([t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute])
}

fn parse(xml: &str) -> Option<Event> {
    let number = between(xml, "<EventID", "</EventID>")?;
    let source = between(xml, "<Provider ", ">").and_then(|p| between(p, "Name='", "'").or_else(|| between(p, "Name=\"", "\"")))?;
    let at = between(xml, "<TimeCreated ", ">").and_then(|t| t.find("SystemTime=").map(|i| &t[i + 12..]))?;
    Some(Event {
        level: match between(xml, "<Level>", "</Level>")? { "1" => Level::Critical, "2" => Level::Error, "3" => Level::Warning, _ => Level::Information },
        source: source.replace("&amp;", "&"),
        number: number.rsplit('>').next()?.parse().ok()?,
        at: at.get(..19)?.to_owned(),
        here: here(at),
        text: String::new(),
    })
}

fn xml(event: EVT_HANDLE) -> Option<String> {
    let (mut needed, mut count) = (0, 0);
    unsafe {
        let _ = EvtRender(None, event, EvtRenderEventXml.0, 0, None, &mut needed, &mut count);
        let mut room = vec![0u16; needed as usize / 2 + 1];
        EvtRender(None, event, EvtRenderEventXml.0, (room.len() * 2) as u32, Some(room.as_mut_ptr() as *mut _), &mut needed, &mut count).ok()?;
        Some(crate::wide::from_wide(&room))
    }
}

/// What it says, in the language of Windows. A program that is gone took its texts with it.
fn message(publisher: EVT_HANDLE, event: EVT_HANDLE) -> String {
    let mut needed = 0;
    unsafe {
        let _ = EvtFormatMessage(Some(publisher), Some(event), 0, None, EvtFormatMessageEvent.0, None, &mut needed);
        let mut room = vec![0u16; needed as usize + 1];
        if needed == 0 || EvtFormatMessage(Some(publisher), Some(event), 0, None, EvtFormatMessageEvent.0, Some(&mut room), &mut needed).is_err() {
            return String::new();
        }
        crate::wide::from_wide(&room).trim().to_owned()
    }
}

/// The newest first, from the system and from programs, of the last hours, as bad as `worst_from` or worse.
pub fn read(hours: u32, least: Level) -> Vec<Event> {
    let levels: Vec<String> = (1..=least as u32 + 1).map(|l| format!("Level={l}")).collect();
    // 0 says no level: information.
    let levels = if least == Level::Information { format!("Level=0 or Level=4 or {}", levels.join(" or ")) } else { levels.join(" or ") };
    let query = HSTRING::from(format!("*[System[({levels}) and TimeCreated[timediff(@SystemTime) <= {}]]]", u64::from(hours) * 3_600_000));
    let mut all = Vec::new();
    let mut publishers: HashMap<String, Option<Held>> = HashMap::new();
    for log in ["System", "Application"] {
        let Ok(found) = (unsafe { EvtQuery(None, &HSTRING::from(log), &query, EvtQueryChannelPath.0 | EvtQueryReverseDirection.0) }).map(Held) else { continue };
        let mut taken = 0;
        while taken < MOST {
            let (mut events, mut count) = ([0isize; 32], 0);
            if unsafe { EvtNext(found.0, &mut events, 2000, 0, &mut count) }.is_err() || count == 0 {
                break;
            }
            for event in events[..count as usize].iter().map(|e| Held(EVT_HANDLE(*e))) {
                taken += 1;
                let Some(mut read) = xml(event.0).as_deref().and_then(parse) else { continue };
                let publisher = publishers.entry(read.source.clone())
                    .or_insert_with(|| unsafe { EvtOpenPublisherMetadata(None, &HSTRING::from(read.source.as_str()), PCWSTR::null(), 0, 0) }.ok().map(Held));
                read.text = publisher.as_ref().map(|p| message(p.0, event.0)).unwrap_or_default();
                all.push(read);
            }
        }
    }
    all.sort_by(|a, b| b.at.cmp(&a.at));
    all.truncate(MOST);
    all
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReliabilityKind {
    AppCrash,
    WindowsFailure,
    Update,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReliabilityEntry {
    pub kind: ReliabilityKind,
    pub day: String,
    pub event: Event,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReliabilityDay {
    pub day: String,
    /// Stability index scaled 10..=100 (show as `score / 10`, e.g. `10.0`, `7.5`).
    pub score: u8,
    pub app_crashes: usize,
    pub windows_failures: usize,
    pub updates: usize,
    pub entries: Vec<ReliabilityEntry>,
}

pub fn classify_reliability(e: &Event) -> Option<ReliabilityKind> {
    let s = e.source.as_str();
    if (s.contains("Application Error") && e.number == 1000)
        || (s.contains("Application Hang") && e.number == 1002)
        || (s.contains("Windows Error Reporting") && e.number == 1001)
    {
        return Some(ReliabilityKind::AppCrash);
    }
    if (s.contains("Kernel-Power") && e.number == 41)
        || (s.contains("BugCheck") && e.number == 1001)
        || (s == "EventLog" && e.number == 6008)
    {
        return Some(ReliabilityKind::WindowsFailure);
    }
    if (s.contains("MsiInstaller") && matches!(e.number, 1033 | 11707 | 11724))
        || (s.contains("WindowsUpdateClient") && matches!(e.number, 19 | 20))
    {
        return Some(ReliabilityKind::Update);
    }
    None
}

fn day_of(e: &Event) -> String {
    if let Some([y, m, d, ..]) = e.here {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        e.at.get(..10).unwrap_or(&e.at).to_owned()
    }
}

pub fn reliability_timeline(events: &[Event]) -> Vec<ReliabilityDay> {
    let mut by_day: std::collections::BTreeMap<String, Vec<ReliabilityEntry>> = std::collections::BTreeMap::new();
    for e in events {
        if let Some(kind) = classify_reliability(e) {
            let day = day_of(e);
            by_day
                .entry(day.clone())
                .or_default()
                .push(ReliabilityEntry { kind, day, event: e.clone() });
        }
    }
    by_day
        .into_iter()
        .rev()
        .map(|(day, entries)| {
            let app_crashes = entries.iter().filter(|x| x.kind == ReliabilityKind::AppCrash).count();
            let windows_failures = entries.iter().filter(|x| x.kind == ReliabilityKind::WindowsFailure).count();
            let updates = entries.iter().filter(|x| x.kind == ReliabilityKind::Update).count();
            let penalty = windows_failures.saturating_mul(25).saturating_add(app_crashes.saturating_mul(10));
            let score = 100usize.saturating_sub(penalty).max(10) as u8;
            ReliabilityDay { day, score, app_crashes, windows_failures, updates, entries }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_windows_writes_is_read() {
        let xml = "<Event xmlns='x'><System><Provider Name='Service Control Manager' Guid='{5}' EventSourceName='S'/><EventID Qualifiers='49152'>7000</EventID><Version>0</Version><Level>2</Level><TimeCreated SystemTime='2026-01-31T10:20:30.1234567Z'/></System></Event>";
        let e = parse(xml).unwrap();
        assert_eq!((e.level, e.source.as_str(), e.number, e.at.as_str()), (Level::Error, "Service Control Manager", 7000, "2026-01-31T10:20:30"));
        assert_eq!(parse("<Event/>"), None);
    }

    #[test]
    fn the_log_of_this_machine_is_read_newest_first() {
        let all = read(24 * 30, Level::Information);
        assert!(!all.is_empty() && all.len() <= MOST && all.windows(2).all(|e| e[0].at >= e[1].at));
        assert!(all.iter().any(|e| !e.text.is_empty()));
        assert!(read(24 * 30, Level::Error).iter().all(|e| e.level <= Level::Error));
    }

    #[test]
    fn reliability_classifies_and_scores_days() {
        let mk = |source: &str, number: u32, day: [u16; 5]| Event {
            level: Level::Error,
            source: source.into(),
            number,
            at: format!("{:04}-{:02}-{:02}T10:00:00", day[0], day[1], day[2]),
            here: Some(day),
            text: String::new(),
        };
        let list = vec![
            mk("Application Error", 1000, [2026, 12, 20, 10, 0]),
            mk("Microsoft-Windows-Kernel-Power", 41, [2026, 12, 20, 9, 0]),
            mk("Microsoft-Windows-WindowsUpdateClient", 19, [2026, 12, 21, 8, 0]),
            mk("Noise", 123, [2026, 12, 21, 7, 0]),
        ];
        let days = reliability_timeline(&list);
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].day, "2026-12-21");
        assert_eq!((days[0].score, days[0].updates), (100, 1));
        assert_eq!(days[1].day, "2026-12-20");
        assert_eq!((days[1].score, days[1].app_crashes, days[1].windows_failures), (65, 1, 1));
    }
}
