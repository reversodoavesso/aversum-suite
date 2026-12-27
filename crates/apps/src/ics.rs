//! Calendars as others write them (iCalendar, RFC 5545): events, when they repeat and in which time zone they are.

use std::collections::HashSet;

use jiff::{civil::DateTime, tz::TimeZone};
use kit::Date;

use crate::plan::{Rule, Unit, days};

#[derive(Clone, Debug, PartialEq)]
pub struct Calendar {
    pub name: Option<String>,
    pub events: Vec<Event>,
}

/// A moment as it was written.
#[derive(Clone, Debug, PartialEq)]
struct Moment {
    day: Date,
    minute: Option<u16>,
    /// None: wherever the reader is.
    zone: Option<TimeZone>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    title: String,
    start: Moment,
    /// Minutes, or days for one without an hour.
    length: i64,
    rule: Option<Rule>,
    except: HashSet<Date>,
}

/// One time of an event, where the reader is.
#[derive(Clone, Debug, PartialEq)]
pub struct Time {
    pub day: Date,
    pub minute: Option<u16>,
    pub until: Option<u16>,
    pub title: String,
}

/// More than this and an event is on every day.
const LONGEST: i64 = 370;

impl Event {
    pub fn between(&self, from: Date, to: Date) -> Vec<Time> {
        let long = if self.start.minute.is_some() { self.length / 1440 + 1 } else { self.length }.clamp(1, LONGEST) as i32;
        // A day in another time zone can be the one before or after here.
        let starts = days(self.start.day, self.rule.as_ref(), from.add_days(-long - 1), to.add_days(1));
        let mut all = Vec::new();
        for day in starts.into_iter().filter(|d| !self.except.contains(d)) {
            let time = |day, minute, until| Time { day, minute, until, title: self.title.clone() };
            match self.start.minute {
                None => all.extend((0..self.length.clamp(1, LONGEST) as i32).map(|n| time(day.add_days(n), None, None))),
                Some(minute) => {
                    let (day, minute) = here(day, minute, self.start.zone.as_ref());
                    let end = i64::from(minute) + self.length;
                    if end <= 1440 {
                        all.push(time(day, Some(minute), (self.length > 0).then_some(end.min(1439) as u16)));
                    } else {
                        // Over midnight: the first day has its hour, the others are whole.
                        all.push(time(day, Some(minute), None));
                        all.extend((1..=((end - 1) / 1440).min(LONGEST) as i32).map(|n| time(day.add_days(n), None, None)));
                    }
                }
            }
        }
        all.retain(|t| (from..=to).contains(&t.day));
        all
    }
}

fn civil(day: Date, minute: u16) -> Option<DateTime> {
    DateTime::new(day.year as i16, day.month as i8, day.day as i8, (minute / 60) as i8, (minute % 60) as i8, 0, 0).ok()
}

fn here(day: Date, minute: u16, zone: Option<&TimeZone>) -> (Date, u16) {
    in_zone(day, minute, zone, &TimeZone::system())
}

fn in_zone(day: Date, minute: u16, zone: Option<&TimeZone>, to: &TimeZone) -> (Date, u16) {
    let moved = zone.and_then(|z| Some(civil(day, minute)?.to_zoned_datetime(z.clone()).ok()?.with_time_zone(to.clone())));
    moved.map_or((day, minute), |t| {
        (Date { year: i32::from(t.year()), month: t.month() as u8, day: t.day() as u8 }, t.hour() as u16 * 60 + t.minute() as u16)
    })
}

/// NAME;PARAM=VALUE:text
struct Line<'a> {
    name: String,
    params: Vec<(&'a str, &'a str)>,
    value: &'a str,
}

fn line(text: &str) -> Option<Line<'_>> {
    // A colon in quotes belongs to a parameter.
    let mut quoted = false;
    let at = text.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    let mut head = text[..at].split(';');
    let name = head.next()?.to_ascii_uppercase();
    let params = head.filter_map(|p| p.split_once('=')).map(|(k, v)| (k, v.trim_matches('"'))).collect();
    Some(Line { name, params, value: &text[at + 1..] })
}

fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    out.trim().to_owned()
}

fn date(text: &str) -> Option<Date> {
    if text.len() < 8 || !text.is_ascii() {
        return None;
    }
    Date::new(text[..4].parse().ok()?, text[4..6].parse().ok()?, text[6..8].parse().ok()?)
}

fn moment(l: &Line, text: &str) -> Option<Moment> {
    let day = date(text)?;
    let Some(clock) = text.get(8..).and_then(|t| t.strip_prefix('T')) else { return Some(Moment { day, minute: None, zone: None }) };
    let minute = clock.get(..2)?.parse::<u16>().ok()? * 60 + clock.get(2..4)?.parse::<u16>().ok()?;
    let zone = if clock.ends_with('Z') {
        Some(TimeZone::UTC)
    } else {
        // A name that nobody knows is taken for the zone of the reader, which it is most of the time.
        l.params.iter().find(|p| p.0.eq_ignore_ascii_case("TZID")).and_then(|p| TimeZone::get(p.1).ok())
    };
    Some(Moment { day, minute: Some(minute), zone }).filter(|_| minute < 1440)
}

/// P1DT2H30M, in minutes.
fn duration(text: &str) -> Option<i64> {
    let (mut total, mut number) = (0, 0i64);
    for c in text.trim_start_matches(['+', 'P']).chars() {
        let each = match c {
            '0'..='9' => {
                number = number.checked_mul(10)?.checked_add(i64::from(c as u32 - '0' as u32))?;
                continue;
            }
            'W' => 7 * 1440,
            'D' => 1440,
            'H' => 60,
            'M' => 1,
            'S' | 'T' => 0,
            _ => return None,
        };
        total += number.checked_mul(each)?;
        number = 0;
    }
    Some(total)
}

const DAYS: [&str; 7] = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];

fn rule(text: &str) -> Option<Rule> {
    let part = |name: &str| text.split(';').filter_map(|p| p.split_once('=')).find(|p| p.0.eq_ignore_ascii_case(name)).map(|p| p.1);
    let unit = match part("FREQ")? {
        "DAILY" => Unit::Day,
        "WEEKLY" => Unit::Week,
        "MONTHLY" => Unit::Month,
        "YEARLY" => Unit::Year,
        _ => return None,
    };
    let mut rule = Rule {
        each: part("INTERVAL").and_then(|n| n.parse().ok()).unwrap_or(1),
        count: part("COUNT").and_then(|n| n.parse().ok()),
        until: part("UNTIL").and_then(date),
        ..Rule::every(unit)
    };
    for day in part("BYDAY").into_iter().flat_map(|d| d.split(',')) {
        let (nth, name) = day.split_at(day.len().checked_sub(2)?);
        let day = DAYS.iter().position(|d| *d == name)?;
        match (unit, nth.parse::<i8>().ok().or_else(|| part("BYSETPOS")?.parse().ok())) {
            (Unit::Month | Unit::Year, Some(n)) => rule.nth = Some((n, day as u8)),
            (Unit::Week, _) => rule.days[day] = true,
            // Every day of a kind is the same as those days of each week.
            (Unit::Day, _) => (rule.unit, rule.days[day]) = (Unit::Week, true),
            _ => {}
        }
    }
    Some(rule)
}

/// `None` for a text that is not a calendar. An event that makes no sense is left out.
pub fn read(text: &str) -> Option<Calendar> {
    // A long line goes on in the next one, after a space.
    let text = text.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut lines = text.trim_start_matches('\u{feff}').lines().filter_map(line);
    lines.next().filter(|l| l.name == "BEGIN" && l.value.eq_ignore_ascii_case("VCALENDAR"))?;
    let (mut name, mut events) = (None, Vec::new());
    // The times of an event that were moved or taken out have an entry of their own: whose, and which day.
    let mut moved: Vec<(String, Date)> = Vec::new();
    while let Some(l) = lines.next() {
        match (l.name.as_str(), l.value) {
            ("X-WR-CALNAME" | "NAME", v) => name = Some(plain(v)).filter(|n| !n.is_empty()),
            ("BEGIN", "VEVENT") => {
                let (mut id, mut title, mut start, mut end, mut length, mut again) = (String::new(), String::new(), None, None, None, None);
                let (mut except, mut instead, mut off, mut inner) = (Vec::new(), None, false, 0);
                for l in lines.by_ref() {
                    match l.name.as_str() {
                        "END" if l.value == "VEVENT" => break,
                        // An alarm inside has a summary of its own.
                        "BEGIN" => inner += 1,
                        "END" => inner -= 1,
                        _ if inner > 0 => {}
                        "UID" => id = l.value.to_owned(),
                        "SUMMARY" => title = plain(l.value),
                        "DTSTART" => start = moment(&l, l.value),
                        "DTEND" => end = moment(&l, l.value),
                        "DURATION" => length = duration(l.value),
                        "RRULE" => again = rule(l.value),
                        "EXDATE" => except.extend(l.value.split(',').filter_map(|d| moment(&l, d))),
                        "RECURRENCE-ID" => instead = moment(&l, l.value),
                        "STATUS" => off = l.value == "CANCELLED",
                        _ => {}
                    }
                }
                let Some(start) = start else { continue };
                // The day in the time zone that the event itself is told in.
                let day = |m: &Moment, of: &Moment| match (m.minute, &m.zone, &of.zone) {
                    (Some(minute), Some(_), Some(to)) => in_zone(m.day, minute, m.zone.as_ref(), to).0,
                    _ => m.day,
                };
                if let Some(m) = &instead {
                    moved.push((id.clone(), day(m, &start)));
                }
                if off {
                    continue;
                }
                let whole = start.minute.is_none();
                let length = end.map(|e| {
                    let of = |m: &Moment| {
                        let (d, minute) = here(m.day, m.minute.unwrap_or(0), m.zone.as_ref());
                        i64::from(d.days_since(Date { year: 1970, month: 1, day: 1 })) * 1440 + i64::from(minute)
                    };
                    of(&e) - of(&start)
                }).or(length).unwrap_or(0).max(0);
                let except = except.iter().map(|m| day(m, &start)).collect();
                events.push((id, instead.is_some(), Event { title, start, length: if whole { (length / 1440).max(1) } else { length }, rule: again, except }));
            }
            _ => {}
        }
    }
    for (id, own, event) in &mut events {
        if !*own && event.rule.is_some() {
            event.except.extend(moved.iter().filter(|m| m.0 == *id).map(|m| m.1));
        }
    }
    Some(Calendar { name, events: events.into_iter().map(|e| e.2).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn calendar(events: &str) -> Calendar {
        read(&format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Trabalho\\, casa\r\n{}\r\nEND:VCALENDAR\r\n", events.replace('\n', "\r\n"))).unwrap()
    }

    fn times(c: &Calendar, from: &str, to: &str) -> Vec<String> {
        let mut all: Vec<_> = c.events.iter().flat_map(|e| e.between(d(from), d(to))).collect();
        all.sort_by_key(|t| (t.day, t.minute));
        all.iter().map(|t| format!("{} {} {}", t.day, t.minute.map_or("-".into(), |m| m.to_string()), t.title)).collect()
    }

    #[test]
    fn events_are_read_with_their_length() {
        let c = calendar("BEGIN:VEVENT\nUID:1\nDTSTART;VALUE=DATE:20261224\nDTEND;VALUE=DATE:20261226\nSUMMARY:Um nome muito\n  longo\\; de fato\nBEGIN:VALARM\nSUMMARY:não\nEND:VALARM\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART:20261225T230000\nDURATION:PT2H\nSUMMARY:Festa\nEND:VEVENT\nBEGIN:VEVENT\nSUMMARY:sem dia\nEND:VEVENT");
        assert_eq!(c.name.as_deref(), Some("Trabalho, casa"));
        assert_eq!(times(&c, "2026-12-25", "2026-12-31"), ["2026-12-25 - Um nome muito longo; de fato", "2026-12-25 1380 Festa", "2026-12-26 - Festa"]);
        assert!(read("<html>").is_none() && read("").is_none());
    }

    #[test]
    fn one_time_can_be_moved_or_taken_out() {
        let c = calendar("BEGIN:VEVENT\nUID:a\nDTSTART:20261207T100000\nDTEND:20261207T110000\nRRULE:FREQ=WEEKLY;BYDAY=MO;UNTIL=20270104T235959Z\nEXDATE:20261214T100000\nSUMMARY:Reunião\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20261221T100000\nDTSTART:20261222T150000\nDTEND:20261222T160000\nSUMMARY:Reunião\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20261228T100000\nDTSTART:20261228T100000\nSTATUS:CANCELLED\nEND:VEVENT");
        assert_eq!(times(&c, "2026-12-01", "2027-02-01"), ["2026-12-07 600 Reunião", "2026-12-22 900 Reunião", "2027-01-04 600 Reunião"]);
        assert_eq!(c.events[0].between(d("2026-12-07"), d("2026-12-07"))[0].until, Some(660));
    }

    #[test]
    fn hours_come_from_their_time_zone() {
        let (paulo, york) = (TimeZone::get("America/Sao_Paulo").unwrap(), TimeZone::get("America/New_York").unwrap());
        // Two hours apart in winter, one in summer.
        assert_eq!(in_zone(d("2026-01-10"), 600, Some(&york), &paulo), (d("2026-01-10"), 720));
        assert_eq!(in_zone(d("2026-07-10"), 600, Some(&york), &paulo), (d("2026-07-10"), 660));
        assert_eq!(in_zone(d("2026-01-10"), 60, Some(&TimeZone::UTC), &paulo), (d("2026-01-09"), 1320));
        assert_eq!(in_zone(d("2026-01-10"), 60, None, &paulo), (d("2026-01-10"), 60));
        let l = line("DTSTART;TZID=\"America/New_York\":20260110T100000").unwrap();
        assert_eq!(moment(&l, l.value).unwrap().zone, Some(york));
        let l = line("DTSTART;TZID=Nowhere:20260110T100000").unwrap();
        assert_eq!(moment(&l, l.value).unwrap().zone, None);
    }

    #[test]
    fn rules_are_read() {
        assert_eq!(rule("FREQ=MONTHLY;BYDAY=-1FR;INTERVAL=2").unwrap(), Rule { each: 2, nth: Some((-1, 5)), ..Rule::every(Unit::Month) });
        assert_eq!(rule("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=2").unwrap().nth, Some((2, 2)));
        assert_eq!(rule("FREQ=DAILY;COUNT=4").unwrap().count, Some(4));
        assert!(rule("FREQ=SECONDLY").is_none() && rule("").is_none());
        assert_eq!((duration("P1DT2H30M"), duration("PT45M"), duration("x")), (Some(1590), Some(45), None));
    }
}
