//! Plans told in plain Portuguese: "dentista amanhã às 15h", "academia toda segunda e quarta às 7h", "pagar o aluguel dia 5 todo mês".
//! In the other languages they are told to [`crate::said`].

use kit::Date;

use crate::{fold, plan::{Item, Rule, Unit}};

const MONTHS: [&str; 12] = ["janeiro", "fevereiro", "marco", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const DAYS: [&str; 7] = ["domingo", "segunda", "terca", "quarta", "quinta", "sexta", "sabado"];

/// What was understood. Without a title there is nothing to plan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Told {
    pub title: String,
    pub day: Option<Date>,
    pub minute: Option<u16>,
    pub until: Option<u16>,
    pub rule: Option<Rule>,
}

struct Reader<'a> {
    said: Vec<&'a str>,
    /// Folded, without the punctuation around.
    words: Vec<String>,
    today: Date,
}

/// Goes with a time or a day, and is not part of the title.
const LINKS: [&str; 17] = ["em", "no", "na", "nos", "nas", "as", "a", "ao", "aos", "para", "pra", "neste", "nesta", "nessa", "nesse", "de", "ate"];

impl Reader<'_> {
    fn at(&self, i: usize) -> &str {
        self.words.get(i).map_or("", String::as_str)
    }

    fn is(&self, i: usize, all: &[&str]) -> bool {
        all.iter().enumerate().all(|(n, w)| self.at(i + n) == *w)
    }

    fn number(&self, i: usize) -> Option<i32> {
        match self.at(i) {
            "um" | "uma" => Some(1),
            "dois" | "duas" => Some(2),
            "tres" => Some(3),
            "primeiro" | "1o" => Some(1),
            w => w.parse().ok().filter(|n| *n >= 0),
        }
    }

    /// A day of the week by name, and how many words it takes. `sure`: it can be nothing else, such as "segunda-feira".
    fn weekday(&self, i: usize) -> Option<(u8, usize, bool)> {
        let word = self.at(i);
        let (name, whole) = word.split_once('-').map_or((word, false), |(n, rest)| (n, matches!(rest, "feira" | "feiras")));
        let day = DAYS.iter().position(|d| *d == name || name.strip_suffix('s') == Some(d))? as u8;
        if word.contains('-') && !whole {
            return None;
        }
        let apart = matches!(self.at(i + 1), "feira" | "feiras");
        Some((day, 1 + usize::from(apart), whole || apart || matches!(day, 0 | 6)))
    }

    /// The first such day of the week after today.
    fn next(&self, weekday: u8) -> Date {
        let ahead = (i32::from(weekday) - i32::from(self.today.weekday())).rem_euclid(7);
        self.today.add_days(if ahead == 0 { 7 } else { ahead })
    }

    /// The first such day from today on, of this year or the next.
    fn soon(&self, month: u8, day: u8) -> Option<Date> {
        (0..=8).filter_map(|y| Date::new(self.today.year + y, month, day)).find(|d| *d >= self.today)
    }

    fn year(&self, i: usize) -> Option<i32> {
        self.at(i).parse().ok().filter(|y| (1900..=9999).contains(y))
    }

    fn day(&self, i: usize) -> Option<(Date, usize)> {
        let today = self.today;
        if self.is(i, &["depois", "de", "amanha"]) {
            return Some((today.add_days(2), 3));
        }
        if self.at(i) == "hoje" || self.at(i) == "amanha" {
            return Some((today.add_days(i32::from(self.at(i) == "amanha")), 1));
        }
        if self.is(i, &["semana", "que", "vem"]) || self.is(i, &["proxima", "semana"]) {
            return Some((today.add_days(7), if self.at(i) == "semana" { 3 } else { 2 }));
        }
        if self.is(i, &["mes", "que", "vem"]) || self.is(i, &["proximo", "mes"]) {
            return Some((today.add_months(1), if self.at(i) == "mes" { 3 } else { 2 }));
        }
        // "em 3 dias", "daqui a duas semanas"
        let skip = if self.is(i, &["daqui", "a"]) { 2 } else if matches!(self.at(i), "em" | "daqui") { 1 } else { 0 };
        if skip > 0 && let Some(n) = self.number(i + skip).filter(|n| *n <= 1200) {
            let to = match self.at(i + skip + 1) {
                "dia" | "dias" => Some(today.add_days(n)),
                "semana" | "semanas" => Some(today.add_days(n * 7)),
                "mes" | "meses" => Some(today.add_months(n)),
                "ano" | "anos" => Some(today.add_months(n * 12)),
                _ => None,
            };
            if let Some(to) = to {
                return Some((to, skip + 2));
            }
        }
        let near = matches!(self.at(i), "proxima" | "proximo" | "nesta" | "neste" | "essa" | "esse" | "esta" | "este");
        let led = near || (i > 0 && matches!(self.at(i - 1), "na" | "no" | "para" | "pra" | "ate" | "nesta" | "neste"));
        let from = i + usize::from(near);
        if let Some((day, taken, sure)) = self.weekday(from) {
            let after = from + taken;
            let coming = self.is(after, &["que", "vem"]);
            // Alone, "segunda" can also be "segunda via": the words around it tell.
            if sure || led || coming || after >= self.words.len() || self.time(after).is_some() || self.at(after) == "de" {
                return Some((self.next(day), after - i + if coming { 2 } else { 0 }));
            }
        }
        // 12/3, 12/03/2027, 2027-03-12
        let word = self.at(i);
        if let Ok(date) = word.parse::<Date>() && word.len() == 10 {
            return Some((date, 1));
        }
        let parts: Vec<Option<i32>> = word.split('/').map(|p| p.parse().ok()).collect();
        match parts[..] {
            [Some(d), Some(m)] => return Some((self.soon(u8::try_from(m).ok()?, u8::try_from(d).ok()?)?, 1)),
            [Some(d), Some(m), Some(y)] => return Some((Date::new(if y < 100 { y + 2000 } else { y }, u8::try_from(m).ok()?, u8::try_from(d).ok()?)?, 1)),
            _ => {}
        }
        // "dia 12", "dia 12 de março", "12 de março de 2027"
        let named = usize::from(self.at(i) == "dia");
        let day = u8::try_from(self.number(i + named)?).ok().filter(|d| (1..=31).contains(d))?;
        if self.at(i + named + 1) == "de" && let Some(m) = MONTHS.iter().position(|m| *m == self.at(i + named + 2)) {
            let end = i + named + 3;
            let year = if self.at(end) == "de" { self.year(end + 1).map(|y| (y, 2)) } else { self.year(end).map(|y| (y, 1)) };
            return match year {
                Some((y, taken)) => Some((Date::new(y, m as u8 + 1, day)?, end + taken - i)),
                None => Some((self.soon(m as u8 + 1, day)?, end - i)),
            };
        }
        if named == 0 {
            return None;
        }
        // The next month that has it.
        (0..12).map(|m| Date { day: 1, ..today }.add_months(m)).filter_map(|m| Date::new(m.year, m.month, day)).find(|d| *d >= today).map(|d| (d, 2))
    }

    /// An hour of the day, in minutes. A number alone is one only after "às".
    fn time(&self, i: usize) -> Option<(u16, usize)> {
        let led = matches!(self.at(i), "as" | "a" | "ao" | "das" | "ate" | "pelas" | "para" | "pra");
        let from = i + usize::from(led);
        let (minute, taken) = match self.at(from) {
            "meio-dia" | "meiodia" => (720, 1),
            "meia-noite" | "meianoite" => (0, 1),
            _ if self.is(from, &["meio", "dia"]) => (720, 2),
            _ if self.is(from, &["meia", "noite"]) => (0, 2),
            word => {
                let apart = matches!(self.at(from + 1), "h" | "hs" | "hora" | "horas");
                let (hour, minute, exact) = clock(word)?;
                // "duas horas de estudo" is how long, and "às duas horas" is when.
                if !exact && !(led && !matches!(self.at(i), "a" | "para" | "pra")) && !apart {
                    return None;
                }
                (hour * 60 + minute, 1 + usize::from(apart && !exact))
            }
        };
        let after = from + taken;
        let (extra, shift) = match (self.at(after), self.at(after + 1)) {
            ("da", "manha" | "madrugada") => (2, 0),
            ("da", "tarde" | "noite") => (2, 720),
            ("e", "meia") if !self.is(after, &["e", "meia", "noite"]) => (2, 30),
            _ => (0, 0),
        };
        let minute = if shift == 720 && minute >= 720 { minute } else { minute + shift };
        (minute < 1440).then_some((minute, after + extra - i))
    }

    /// Several days of the week: "segunda, quarta e sexta", "segunda a sexta".
    fn weekdays(&self, i: usize) -> Option<([bool; 7], usize)> {
        let (mut days, mut at) = ([false; 7], i);
        let (first, taken, _) = self.weekday(at)?;
        days[usize::from(first)] = true;
        at += taken;
        if matches!(self.at(at), "a" | "ate") && let Some((last, taken, _)) = self.weekday(at + 1) {
            let mut day = first;
            while day != last {
                day = (day + 1) % 7;
                days[usize::from(day)] = true;
            }
            return Some((days, at + 1 + taken - i));
        }
        loop {
            let skip = usize::from(matches!(self.at(at), "e" | "as" | "aos"));
            let skip = if self.is(at, &["e", "as"]) || self.is(at, &["e", "aos"]) { 2 } else { skip };
            let Some((day, taken, _)) = self.weekday(at + skip) else { break };
            days[usize::from(day)] = true;
            at += skip + taken;
        }
        Some((days, at - i))
    }

    fn rule(&self, i: usize) -> Option<(Rule, usize)> {
        let unit = |i| match self.at(i) {
            "dia" | "dias" => Some(Unit::Day),
            "semana" | "semanas" => Some(Unit::Week),
            "mes" | "meses" => Some(Unit::Month),
            "ano" | "anos" => Some(Unit::Year),
            _ => None,
        };
        let work = [false, true, true, true, true, true, false];
        if matches!(self.at(i), "todo" | "toda" | "todos" | "todas" | "cada") {
            let from = i + 1 + usize::from(matches!(self.at(i + 1), "os" | "as"));
            if self.is(from, &["dia", "util"]) || self.is(from, &["dias", "uteis"]) {
                return Some((Rule::on_days(work), from + 2 - i));
            }
            // "todo dia 5" is of the month.
            if self.at(from) == "dia" && self.number(from + 1).is_some() && self.clockless(from + 1) {
                return Some((Rule::every(Unit::Month), from - i));
            }
            if let Some(u) = unit(from) {
                return Some((Rule::every(u), from + 1 - i));
            }
            let (days, taken) = self.weekdays(from)?;
            return Some((Rule::on_days(days), from + taken - i));
        }
        if self.is(i, &["a", "cada"]) && let (Some(n), Some(u)) = (self.number(i + 2), unit(i + 3)) {
            return Some((Rule { each: n.clamp(1, 1200) as u32, ..Rule::every(u) }, 4));
        }
        if self.is(i, &["dias", "uteis"]) {
            return Some((Rule::on_days(work), 2));
        }
        let single = match self.at(i) {
            "diariamente" => Some(Unit::Day),
            "semanalmente" => Some(Unit::Week),
            "mensalmente" => Some(Unit::Month),
            "anualmente" => Some(Unit::Year),
            _ => None,
        };
        if let Some(u) = single {
            return Some((Rule::every(u), 1));
        }
        // "de segunda a sexta"
        let from = i + usize::from(self.at(i) == "de");
        let (days, taken) = self.weekdays(from)?;
        (self.weekday(from).is_some_and(|w| matches!(self.at(from + w.1), "a" | "ate")) && taken > 1).then(|| (Rule::on_days(days), from + taken - i))
    }

    /// The number is a day, not the hour of "todo dia 15h".
    fn clockless(&self, i: usize) -> bool {
        clock(self.at(i)).is_none_or(|c| !c.2) && !matches!(self.at(i + 1), "h" | "hs" | "horas")
    }
}

/// "15h", "15h30", "15:30", "15" and whether it says that it is an hour.
fn clock(word: &str) -> Option<(u16, u16, bool)> {
    let word = word.strip_suffix("min").unwrap_or(word);
    let (hour, minute, exact) = match word.split_once(['h', ':']) {
        Some((h, m)) => (h, if m.is_empty() || m == "s" { "0" } else { m }, true),
        None => (word, "0", false),
    };
    if hour.is_empty() || hour.len() > 2 || minute.len() > 2 {
        return None;
    }
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some((hour, minute, exact))
}

/// `now` is the day and its minute. What is in quotes is title, whatever it says.
pub fn read(text: &str, now: (Date, u16)) -> Told {
    if !lang::is_native() {
        return settle(crate::said::read(text, now), now);
    }
    let mut quoted = false;
    let mut words = Vec::new();
    for word in text.split_whitespace() {
        let was = quoted;
        quoted ^= word.matches('"').count() % 2 == 1;
        let inside = was || quoted || word.contains('"');
        words.push(if inside { String::new() } else { fold(word.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | '!' | '?' | '(' | ')'))) });
    }
    let r = Reader { said: text.split_whitespace().collect(), words, today: now.0 };
    let mut told = Told::default();
    let mut kept: Vec<usize> = Vec::new();
    // Where something was taken out, a word that led to it goes too.
    let unlink = |kept: &mut Vec<usize>, i: usize| while kept.last().is_some_and(|k| *k + 1 == i && LINKS.contains(&r.at(*k)) && kept.len() > 1) {
        kept.pop();
    };
    let mut i = 0;
    let mut gap = usize::MAX;
    while i < r.said.len() {
        let start = if gap == i { kept.last().map_or(0, |k| k + 1) } else { i };
        let taken = if told.rule.is_none() && let Some((rule, n)) = r.rule(i) {
            told.rule = Some(rule);
            n
        } else if told.day.is_none() && let Some((day, n)) = r.day(i) {
            told.day = Some(day);
            n
        } else if told.minute.is_none() && let Some((minute, n)) = r.time(i) {
            told.minute = Some(minute);
            // "das 14h às 16h", "14h-16h" is one word and stays as it is
            let link = usize::from(matches!(r.at(i + n), "-" | "e"));
            match r.time(i + n + link).filter(|(m, _)| *m > minute && (link == 1 || matches!(r.at(i + n), "as" | "a" | "ate"))) {
                Some((until, more)) => {
                    told.until = Some(until);
                    n + link + more
                }
                None => n,
            }
        } else {
            0
        };
        if taken == 0 {
            kept.push(i);
            i += 1;
        } else {
            unlink(&mut kept, start);
            i += taken;
            gap = i;
        }
    }
    let title = kept.iter().map(|i| r.said[*i]).collect::<Vec<_>>().join(" ").replace('"', "");
    let title = title.trim_matches([' ', ',', ';', '-', ':']);
    let mut letters = title.chars();
    told.title = letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect());

    settle(told, now)
}

/// The first day of a rule, or of an hour that came with no day.
fn settle(mut told: Told, now: (Date, u16)) -> Told {
    let passed = told.minute.is_some_and(|m| m <= now.1);
    if let Some(rule) = &mut told.rule {
        // The first day that the rule has, from the one that was said or from today.
        let from = told.day.unwrap_or(if passed { now.0.add_days(1) } else { now.0 });
        told.day = Some((0..7).map(|n| from.add_days(n)).find(|d| rule.days == [false; 7] || rule.days[usize::from(d.weekday())]).unwrap_or(from));
    } else if told.day.is_none() && told.minute.is_some() {
        told.day = Some(now.0.add_days(i32::from(passed)));
    }
    told
}

fn hour(minute: u16) -> String {
    let (h, m) = (minute / 60, minute % 60);
    if m == 0 { format!("{h}h") } else { format!("{h}h{m:02}") }
}

const SHORT: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
const NAMES: [&str; 7] = ["domingo", "segunda", "terça", "quarta", "quinta", "sexta", "sábado"];
const MONTH_NAMES: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];

/// "hoje", "amanhã" or "qua, 30 de dezembro".
pub fn day_text(day: Date, today: Date) -> String {
    if !lang::is_native() {
        return crate::said::day_text(day, today);
    }
    match day.days_since(today) {
        0 => "hoje".into(),
        1 => "amanhã".into(),
        -1 => "ontem".into(),
        _ => {
            let year = if day.year == today.year || (0..180).contains(&day.days_since(today)) { String::new() } else { format!(" de {}", day.year) };
            format!("{}, {} de {}{year}", SHORT[usize::from(day.weekday())], day.day, MONTH_NAMES[usize::from(day.month) - 1])
        }
    }
}

/// "15h" or "das 14h às 16h".
pub fn time_text(minute: u16, until: Option<u16>) -> String {
    if !lang::is_native() {
        return crate::said::time_text(minute, until);
    }
    match until {
        Some(u) => format!("das {} às {}", hour(minute), hour(u)),
        None => hour(minute),
    }
}

pub fn rule_text(rule: &Rule) -> String {
    if !lang::is_native() {
        return crate::said::rule_text(rule);
    }
    if rule.unit == Unit::Week && rule.days != [false; 7] && rule.each == 1 {
        if rule.days == [false, true, true, true, true, true, false] {
            return "de segunda a sexta".into();
        }
        if rule.days == [true; 7] {
            return "todo dia".into();
        }
        let names: Vec<_> = (0..7).filter(|d| rule.days[*d]).map(|d| NAMES[d]).collect();
        let every = if rule.days[0] || (rule.days[6] && names.len() == 1) { "todo" } else { "toda" };
        return match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{every} {} e {last}", rest.join(", ")),
            _ => format!("{every} {}", names.concat()),
        };
    }
    let (one, many) = match rule.unit {
        Unit::Day => ("todo dia", "dias"),
        Unit::Week => ("toda semana", "semanas"),
        Unit::Month => ("todo mês", "meses"),
        Unit::Year => ("todo ano", "anos"),
    };
    if rule.each == 1 { one.into() } else { format!("a cada {} {many}", rule.each) }
}

/// What it is and when, for the user to see before it is kept.
pub fn when(told: &Told, today: Date) -> String {
    let parts = [told.day.map(|d| day_text(d, today)), told.minute.map(|m| time_text(m, told.until)), told.rule.as_ref().map(rule_text)];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// An item in words that `read` takes for the same, to change it.
pub fn say(item: &Item) -> String {
    if !lang::is_native() {
        return crate::said::say(item);
    }
    let title = if read(&item.title, (Date { year: 2000, month: 1, day: 1 }, 0)).title == item.title { item.title.clone() } else { format!("\"{}\"", item.title) };
    let day = item.day.map(|d| format!(" {}/{}/{}", d.day, d.month, d.year)).unwrap_or_default();
    let time = item.minute.map(|m| if item.until.is_some() { format!(" {}", time_text(m, item.until)) } else { format!(" às {}", hour(m)) }).unwrap_or_default();
    let rule = item.rule.as_ref().map(|r| format!(" {}", rule_text(r))).unwrap_or_default();
    title + &day + &time + &rule
}

/// Text of an address without its `%20`s.
pub fn unescape(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Saturday, at ten.
    const NOW: (Date, u16) = (Date { year: 2026, month: 12, day: 26 }, 600);

    fn told(text: &str) -> (String, String) {
        let t = read(text, NOW);
        let day = t.day.map_or("-".into(), |d| d.to_string());
        let time = t.minute.map(|m| format!(" {m}")).unwrap_or_default() + &t.until.map(|m| format!("-{m}")).unwrap_or_default();
        (t.title, day + &time + &t.rule.as_ref().map(|r| format!(" {}", rule_text(r))).unwrap_or_default())
    }

    #[test]
    fn plain_words_are_understood() {
        for (text, title, when) in [
            ("dentista amanhã às 15h", "Dentista", "2026-12-27 900"),
            ("comprar pão", "Comprar pão", "-"),
            ("Reunião com a Ana sexta 15h30", "Reunião com a Ana", "2027-01-01 930"),
            ("reunião na segunda-feira das 14h às 16h", "Reunião", "2026-12-28 840-960"),
            ("almoço hoje ao meio-dia", "Almoço", "2026-12-26 720"),
            ("jantar às 8 da noite", "Jantar", "2026-12-26 1200"),
            ("ligar às 9h", "Ligar", "2026-12-27 540"),
            ("relatório para depois de amanhã", "Relatório", "2026-12-28"),
            ("pagar o aluguel dia 5", "Pagar o aluguel", "2027-01-05"),
            ("pagar o aluguel todo dia 5", "Pagar o aluguel", "2027-01-05 todo mês"),
            ("aniversário da Bia 12/3 todo ano", "Aniversário da Bia", "2027-03-12 todo ano"),
            ("show dia 12 de março de 2028 às 21:00", "Show", "2028-03-12 1260"),
            ("viagem em 3 semanas", "Viagem", "2027-01-16"),
            ("revisão do carro daqui a 6 meses", "Revisão do carro", "2027-06-26"),
            ("academia toda segunda e quarta às 7h", "Academia", "2026-12-28 420 toda segunda e quarta"),
            ("tomar remédio todo dia às 8h", "Tomar remédio", "2026-12-27 480 todo dia"),
            ("stand-up de segunda a sexta às 9h15", "Stand-up", "2026-12-28 555 de segunda a sexta"),
            ("regar as plantas a cada 3 dias", "Regar as plantas", "2026-12-26 a cada 3 dias"),
            ("sábado que vem praia", "Praia", "2027-01-02"),
            ("cinema 20 horas", "Cinema", "2026-12-26 1200"),
        ] {
            assert_eq!(told(text), (title.to_owned(), when.to_owned()), "{text}");
        }
    }

    #[test]
    fn a_title_keeps_what_is_its_own() {
        for text in ["Pedir a segunda via do boleto", "Ler 20 páginas", "Comprar 2 ingressos para a Ana", "Estudar de manhã", "Levar 3 caixas a pé", "31/2", "Terminar a parte 4 de 5"] {
            assert_eq!(told(text), (text.to_owned(), "-".to_owned()), "{text}");
        }
        assert_eq!(told("\"Bom dia amanhã\" hoje"), ("Bom dia amanhã".into(), "2026-12-26".into()));
        assert_eq!(told("amanhã"), (String::new(), "2026-12-27".into()));
        assert_eq!(told(""), (String::new(), "-".into()));
    }

    #[test]
    fn an_item_can_be_said_and_read_again() {
        for text in ["dentista amanhã às 15h", "reunião dia 3 das 14h às 16h30", "academia toda segunda e quarta às 7h", "\"filme de sexta às 20h\" sábado", "comprar pão", "luz todo dia 10", "ensaio a cada 2 semanas às 19h", "missa todo domingo às 10h"] {
            let t = read(text, NOW);
            let item = Item { id: 1, title: t.title.clone(), day: t.day, minute: t.minute, until: t.until, rule: t.rule.clone(), done: None, list: None, subtasks: Vec::new(), important: false };
            assert_eq!(read(&say(&item), NOW), t, "{text}: {}", say(&item));
        }
    }

    #[test]
    fn days_are_told_shortly() {
        let d = |t: &str| day_text(t.parse().unwrap(), NOW.0);
        assert_eq!([d("2026-12-26"), d("2026-12-27"), d("2026-12-30"), d("2027-01-01"), d("2028-01-01")], ["hoje", "amanhã", "qua, 30 de dezembro", "sex, 1 de janeiro", "sáb, 1 de janeiro de 2028"]);
        assert_eq!(when(&read("aula amanhã das 8h às 9h30 toda semana", NOW), NOW.0), "amanhã, das 8h às 9h30, toda semana");
    }
}
