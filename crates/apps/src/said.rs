//! Plans told in the other languages. Portuguese has a reader of its own ([`crate::words`]). This one knows the words that the
//! translations and Windows have: today and tomorrow, the days of the week, the hour, a date and what repeats.

use kit::Date;

use crate::{fold, plan::{Item, Rule, Unit}, words::Told};

/// The text of what repeats, with `{}` where the number goes.
fn every(unit: Unit) -> [&'static str; 2] {
    match unit {
        Unit::Day => [t!("todo dia"), t!("a cada {} dias")],
        Unit::Week => [t!("toda semana"), t!("a cada {} semanas")],
        Unit::Month => [t!("todo mês"), t!("a cada {} meses")],
        Unit::Year => [t!("todo ano"), t!("a cada {} anos")],
    }
}

fn day_name(from_sunday: usize) -> String {
    lang::dates::day((from_sunday + 6) % 7)
}

pub fn rule_text(rule: &Rule) -> String {
    let each = match (rule.unit, rule.each) {
        (unit, 1) => every(unit)[0].to_owned(),
        (Unit::Day, n) => tn!(n, "todo dia", "a cada {} dias", n),
        (Unit::Week, n) => tn!(n, "toda semana", "a cada {} semanas", n),
        (Unit::Month, n) => tn!(n, "todo mês", "a cada {} meses", n),
        (Unit::Year, n) => tn!(n, "todo ano", "a cada {} anos", n),
    };
    if rule.unit != Unit::Week || rule.days == [false; 7] {
        return each;
    }
    let days: Vec<_> = (0..7).filter(|d| rule.days[*d]).map(day_name).collect();
    format!("{each}: {}", days.join(", "))
}

pub fn day_text(day: Date, today: Date) -> String {
    match day.days_since(today) {
        0 => t!("hoje").into(),
        1 => t!("amanhã").into(),
        -1 => t!("ontem").into(),
        ahead => {
            let date = lang::dates::month_day(day.year, day.month, day.day);
            let week = lang::dates::day_short((usize::from(day.weekday()) + 6) % 7);
            if day.year == today.year || (0..180).contains(&ahead) { format!("{week}, {date}") } else { format!("{week}, {date}, {}", day.year) }
        }
    }
}

pub fn time_text(minute: u16, until: Option<u16>) -> String {
    let hour = |m: u16| lang::dates::time((m / 60) as u8, (m % 60) as u8);
    until.map_or_else(|| hour(minute), |u| format!("{} – {}", hour(minute), hour(u)))
}

/// An item in words that [`read`] takes for the same.
pub fn say(item: &Item) -> String {
    let hour = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
    let title = if read(&item.title, (Date { year: 2000, month: 1, day: 1 }, 0)).title == item.title { item.title.clone() } else { format!("\"{}\"", item.title) };
    let day = item.day.map(|d| format!(" {d}")).unwrap_or_default();
    let time = item.minute.map(|m| format!(" {}{}", hour(m), item.until.map(|u| format!("-{}", hour(u))).unwrap_or_default())).unwrap_or_default();
    let rule = item.rule.as_ref().map(|r| format!(" {}", rule_text(r))).unwrap_or_default();
    title + &day + &time + &rule
}

/// The text as it is searched, and where each letter of it came from. What is in quotes is blank: it is title, whatever it says.
struct Text {
    letters: Vec<char>,
    from: Vec<usize>,
    taken: Vec<bool>,
}

impl Text {
    fn new(text: &str) -> Self {
        let (mut letters, mut from, mut quoted, mut count) = (Vec::new(), Vec::new(), false, 0);
        for (i, c) in text.chars().enumerate() {
            count += 1;
            quoted ^= c == '"';
            if quoted || c == '"' {
                letters.push('\0');
                from.push(i);
                continue;
            }
            // A mark that `fold` would take away stays, so that what is found is found whole.
            let plain = fold(&c.to_string());
            for p in plain.chars() {
                letters.push(p);
                from.push(i);
            }
        }
        Self { letters, from, taken: vec![false; count] }
    }

    fn word(&self, i: usize) -> bool {
        // Languages that put no space between words have no ends to look for.
        self.letters.get(i).is_some_and(|c| c.is_alphanumeric() && !matches!(*c as u32, 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3040..=0x9FFF | 0xAC00..=0xD7AF))
    }

    /// Whether `phrase` is at `i`, whole. Gives where it ends.
    fn at(&self, i: usize, phrase: &[char]) -> Option<usize> {
        let end = i + phrase.len();
        let ends = |at: usize| at == 0 || !self.word(at - 1) || !self.word(at);
        (!phrase.is_empty() && self.letters.get(i..end)? == phrase && ends(i) && ends(end)).then_some(end)
    }

    fn take(&mut self, start: usize, end: usize) {
        for i in start..end {
            self.taken[self.from[i]] = true;
            self.letters[i] = '\0';
        }
    }

    fn find(&mut self, phrase: &str) -> bool {
        let phrase: Vec<char> = fold(phrase).chars().collect();
        let Some((start, end)) = (0..self.letters.len()).find_map(|i| Some((i, self.at(i, &phrase)?))) else { return false };
        self.take(start, end);
        true
    }

    /// The number in a phrase such as "every {} days".
    fn find_number(&mut self, phrase: &str) -> Option<u16> {
        let (before, after) = phrase.split_once("{}")?;
        let (before, after): (Vec<char>, Vec<char>) = (fold(before).chars().collect(), fold(after).chars().collect());
        for i in 0..self.letters.len() {
            if self.letters.get(i..i + before.len()) != Some(&before[..]) || (i > 0 && self.word(i) && self.word(i - 1)) {
                continue;
            }
            let start = i + before.len();
            let digits = self.letters[start..].iter().take_while(|c| c.is_ascii_digit()).count();
            let end = start + digits + after.len();
            if digits == 0 || self.letters.get(start + digits..end) != Some(&after[..]) || (self.word(end) && self.word(end - 1)) {
                continue;
            }
            let n = self.letters[start..start + digits].iter().collect::<String>().parse().ok().filter(|n| *n > 0)?;
            self.take(i, end);
            return Some(n);
        }
        None
    }

    /// The runs of letters, digits and the marks of a date or an hour: where they start and end.
    fn runs(&self) -> Vec<(usize, usize, String)> {
        let mut all: Vec<(usize, usize, String)> = Vec::new();
        for (i, c) in self.letters.iter().enumerate() {
            if !(c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '-' | '.' | '–')) {
                continue;
            }
            match all.last_mut().filter(|r| r.1 == i) {
                Some(r) => { r.1 += 1; r.2.push(*c) }
                None => all.push((i, i + 1, c.to_string())),
            }
        }
        all
    }
}

/// "15:30", "3pm", "3:30pm", and with `after` the "pm" that is a word of its own.
fn hour(word: &str, after: &str) -> Option<(u16, bool)> {
    let word = word.trim_end_matches('.');
    let half = |w: &str| match w { "am" | "a.m" => Some(0), "pm" | "p.m" => Some(12), _ => None };
    let digits = word.find(|c: char| !c.is_ascii_digit() && c != ':').unwrap_or(word.len());
    let (number, rest) = word.split_at(digits);
    let (part, own) = if rest.is_empty() { (half(after.trim_end_matches('.')), false) } else { (Some(half(rest)?), true) };
    let (h, m) = number.split_once(':').map_or((number, None), |(h, m)| (h, Some(m)));
    if part.is_none() && m.is_none() || m.is_some_and(|m| m.len() != 2) {
        return None;
    }
    let (h, m): (u16, u16) = (h.parse().ok()?, m.map_or(Ok(0), str::parse).ok()?);
    let h = match part { Some(add) if (1..=12).contains(&h) => h % 12 + add, Some(_) => return None, None => h };
    (h < 24 && m < 60).then_some((h * 60 + m, part.is_some() && !own))
}

/// 2026-12-25, or the day and the month in the order of the language.
fn date(word: &str, today: Date) -> Option<Date> {
    if let Ok(date) = word.parse::<Date>() && word.len() == 10 {
        return Some(date);
    }
    let parts: Vec<i32> = word.split('/').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let first = |a: i32, b: i32| if lang::dates::month_first() { (a as u8, b as u8) } else { (b as u8, a as u8) };
    match parts[..] {
        [a, b] => { let (month, day) = first(a, b); (0..=8).filter_map(|y| Date::new(today.year + y, month, day)).find(|d| *d >= today) }
        [y, m, d] if y > 999 => Date::new(y, m as u8, d as u8),
        [a, b, y] => { let (month, day) = first(a, b); Date::new(if y < 100 { 2000 + y } else { y }, month, day) }
        _ => None,
    }
}

pub fn read(text: &str, now: (Date, u16)) -> Told {
    let mut t = Text::new(text);
    let mut told = Told::default();
    for unit in [Unit::Day, Unit::Week, Unit::Month, Unit::Year] {
        let [one, many] = every(unit);
        let each = many.split('|').find_map(|form| t.find_number(form.trim())).or_else(|| t.find(one).then_some(1));
        if let Some(each) = each {
            told.rule = Some(Rule { each: each.into(), ..Rule::every(unit) });
            break;
        }
    }
    // Every day of the week that was said is of the rule, or the first one is the day.
    let weekly = told.rule.as_ref().is_some_and(|r| r.unit == Unit::Week);
    let mut days = [false; 7];
    for (i, day) in days.iter_mut().enumerate() {
        *day = (weekly || told.day.is_none()) && t.find(&day_name(i));
        if *day && !weekly {
            let ahead = (i as i32 - i32::from(now.0.weekday())).rem_euclid(7);
            told.day = Some(now.0.add_days(if ahead == 0 { 7 } else { ahead }));
        }
    }
    if weekly && let Some(rule) = &mut told.rule {
        rule.days = days;
    }
    for (word, ahead) in [(t!("amanhã"), 1), (t!("hoje"), 0)] {
        if told.day.is_none() && t.find(word) {
            told.day = Some(now.0.add_days(ahead));
        }
    }
    let runs = t.runs();
    for (i, (start, end, word)) in runs.iter().enumerate() {
        let after = runs.get(i + 1).filter(|r| r.0 == end + 1).map_or("", |r| r.2.as_str());
        if told.day.is_none() && let Some(day) = date(word, now.0) {
            told.day = Some(day);
            t.take(*start, *end);
        } else if told.minute.is_none() {
            let (from, to) = word.split_once(['-', '–']).map_or((word.as_str(), None), |(a, b)| (a, Some(b)));
            let Some((minute, half)) = hour(from, if to.is_some() { "" } else { after }) else { continue };
            let until = to.map(|to| hour(to, after));
            if until == Some(None) {
                continue;
            }
            told.minute = Some(minute);
            let until = until.flatten();
            told.until = until.map(|u| u.0).filter(|u| *u > minute);
            t.take(*start, *end);
            if half || until.is_some_and(|u| u.1) {
                t.take(runs[i + 1].0, runs[i + 1].1);
            }
        }
    }
    let title: String = text.chars().zip(&t.taken).map(|(c, gone)| if *gone { ' ' } else { c }).filter(|c| *c != '"').collect();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = title.trim_matches([' ', ',', ';', '-', ':']);
    let mut letters = title.chars();
    told.title = letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect());
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Saturday, at ten. The words of the tests are the ones of the code, which any language takes the place of.
    const NOW: (Date, u16) = (Date { year: 2026, month: 12, day: 26 }, 600);

    #[test]
    fn what_was_said_is_found_in_any_place() {
        for (text, title, day, minute, until) in [
            ("Dentist amanhã 3pm", "Dentist", Some("2026-12-27"), Some(900), None),
            ("Dentist amanhã 3:30 pm", "Dentist", Some("2026-12-27"), Some(930), None),
            ("Meeting segunda-feira 14:00-16:30", "Meeting", Some("2026-12-28"), Some(840), Some(990)),
            ("Trip 2027-03-12", "Trip", Some("2027-03-12"), None, None),
            ("Trip 12/3", "Trip", Some("2027-03-12"), None, None),
            ("Buy 2 tickets", "Buy 2 tickets", None, None, None),
            ("\"See you amanhã\" hoje", "See you amanhã", Some("2026-12-26"), None, None),
            ("歯医者 hoje 15:00", "歯医者", Some("2026-12-26"), Some(900), None),
        ] {
            let t = read(text, NOW);
            assert_eq!((t.title.as_str(), t.day.map(|d| d.to_string()).as_deref(), t.minute, t.until), (title, day, minute, until), "{text}");
        }
    }

    #[test]
    fn an_item_can_be_said_and_read_again() {
        let day = Date::new(2026, 12, 28);
        let weekly = Rule { days: [false, true, false, true, false, false, false], ..Rule::every(Unit::Week) };
        for (title, minute, until, rule) in [
            ("Bread", None, None, None),
            ("Gym", Some(420), None, Some(weekly)),
            ("Rent", None, None, Some(Rule::every(Unit::Month))),
            ("Plants", Some(1200), Some(1260), Some(Rule { each: 3, ..Rule::every(Unit::Day) })),
            ("Film hoje 20:00", None, None, None),
        ] {
            let item = Item { id: 1, title: title.into(), day, minute, until, rule, done: None, list: None, subtasks: Vec::new(), important: false };
            let t = read(&say(&item), NOW);
            assert_eq!((t.title, t.day, t.minute, t.until, t.rule), (item.title.clone(), day, minute, until, item.rule.clone()), "{}", say(&item));
        }
    }
}
