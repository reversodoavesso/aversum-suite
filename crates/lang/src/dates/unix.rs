//! From the locales of the C library. Only those that the system has made are there: for the others, English.
#![cfg_attr(windows, allow(dead_code))]

/// What is asked of a locale.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    /// From 0, as it is said beside a day: "25 декабря".
    Month(u8),
    /// By itself: "декабрь".
    MonthAlone(u8),
    MonthShort(u8),
    /// 0 is Monday.
    Day(u8),
    DayShort(u8),
    Date,
    Time,
    Decimal,
}

fn english(item: Item) -> &'static str {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    match item {
        Item::Month(n) | Item::MonthAlone(n) => MONTHS[usize::from(n) % 12],
        Item::MonthShort(n) => &MONTHS[usize::from(n) % 12][..3],
        Item::Day(n) => DAYS[usize::from(n) % 7],
        Item::DayShort(n) => &DAYS[usize::from(n) % 7][..3],
        Item::Date => "%m/%d/%Y",
        Item::Time => "%r",
        Item::Decimal => ".",
    }
}

/// `pt-BR` as the C library writes it. A language alone gets the country most of its people live in, as far as its letters tell.
fn locale(code: &str) -> String {
    let mut parts = code.split('-');
    let language = parts.next().unwrap_or("en");
    let country = parts.find(|p| p.len() == 2).map_or_else(|| {
        match code {
            "en" => "US", "ja" => "JP", "ko" => "KR", "zh-Hans" => "CN", "zh-Hant" => "TW", "ar" => "EG", "he" => "IL", "fa" => "IR",
            "hi" | "ta" | "te" | "bn" | "mr" | "gu" | "kn" | "ml" | "pa" | "or" | "as" => "IN",
            "uk" => "UA", "cs" => "CZ", "da" => "DK", "el" => "GR", "et" => "EE", "sl" => "SI", "sv" => "SE", "nb" | "nn" => "NO",
            "vi" => "VN", "ur" => "PK", "ca" | "eu" | "gl" | "ca-valencia" => "ES", "cy" => "GB", "ga" => "IE", "sq" => "AL",
            "sr-Latn" | "sr-Cyrl" => "RS", "bs" => "BA", "ka" => "GE", "hy" => "AM", "kk" => "KZ", "ms" => "MY", "fil" => "PH",
            "af" => "ZA", "am" => "ET", "be" => "BY", "gd" => "GB", "km" => "KH", "kok" => "IN", "lb" => "LU", "lo" => "LA", "mi" => "NZ",
            "ne" => "NP", "quz" => "PE", "tt" => "RU", "ug" => "CN",
            _ => return language.to_uppercase(),
        }
        .to_owned()
    }, str::to_owned);
    format!("{language}_{country}.UTF-8{}", if code == "sr-Latn" { "@latin" } else { "" })
}

/// Twelve hours, with a word for the half of the day.
fn half_days(time: &str) -> bool {
    ["%r", "%I", "%l", "%p"].iter().any(|p| time.contains(p))
}

fn starts_with_month(date: &str) -> bool {
    let at = |marks: &[&str]| marks.iter().filter_map(|m| date.find(m)).min().unwrap_or(usize::MAX);
    date.contains("%D") || at(&["%m", "%b", "%B", "%-m"]) < at(&["%d", "%e", "%-d"])
}

/// Whether a day is written after its month, in words. A form that starts with the year does not tell.
fn day_after_month(date: &str) -> bool {
    starts_with_month(date) && !date.starts_with("%Y") && !date.starts_with("%y") && !date.starts_with("%F")
}

/// The whole name of a day, which the C library cuts short in Portuguese of Brazil: "segunda".
fn whole_day(code: &str, from_monday: usize, name: String) -> String {
    if code.starts_with("pt") && from_monday < 5 && !name.contains('-') { name + "-feira" } else { name }
}

/// The first day of the week in the country of a locale. 0 is Monday. The C library has it only as numbers of its own.
fn week_starts(locale: &str) -> usize {
    match locale.split(['_', '.']).nth(1).unwrap_or_default() {
        "US" | "BR" | "CA" | "MX" | "PE" | "CO" | "VE" | "PT" | "JP" | "KR" | "TW" | "HK" | "IN" | "NP" | "BD" | "PK" | "IL" | "SA" | "PH" | "ID" | "TH"
        | "KH" | "LA" | "SG" | "ZA" | "ET" | "KE" => 6,
        "EG" | "IR" | "AF" => 5,
        _ => 0,
    }
}

/// The day and month of a language, and the month and year, as patterns of Windows.
fn patterns(code: &str, month_first: bool) -> (&'static str, &'static str) {
    match code.split('-').next().unwrap_or_default() {
        "pt" | "es" | "gl" => ("d 'de' MMMM", "MMMM 'de' yyyy"),
        "ja" | "zh" => ("M'月'd'日'", "yyyy'年'M'月'"),
        "ko" => ("M'월' d'일'", "yyyy'년' M'월'"),
        "hu" => ("MMMM d.", "yyyy. MMMM"),
        "lt" => ("MMMM d 'd'.", "yyyy 'm'. MMMM"),
        "lv" => ("d. MMMM", "yyyy. 'gada' MMMM"),
        "de" | "da" | "nb" | "nn" | "fi" | "cs" | "sk" | "sl" | "et" => ("d. MMMM", "MMMM yyyy"),
        _ if month_first => ("MMMM d", "MMMM yyyy"),
        _ => ("d MMMM", "MMMM yyyy"),
    }
}

/// The languages of the user in the variables of the system, the first they want most: `pt_BR.UTF-8` is `pt-BR`.
fn asked(get: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name| get(name).filter(|v| !v.is_empty());
    let locale = set("LC_ALL").or_else(|| set("LC_MESSAGES")).or_else(|| set("LANG")).unwrap_or_default();
    // The list counts for nothing when the language is that of the machine.
    let list = if matches!(locale.as_str(), "" | "C" | "POSIX") { None } else { set("LANGUAGE") };
    list.iter().flat_map(|l| l.split(':')).chain([locale.as_str()])
        .map(|l| l.split(['.', '@']).next().unwrap_or_default().replace('_', "-"))
        .filter(|l| !matches!(l.as_str(), "" | "C" | "POSIX"))
        .collect()
}

#[cfg(not(windows))]
mod here {
    use super::{Item, asked, day_after_month, english, half_days, locale, patterns, starts_with_month, week_starts, whole_day};
    use crate::{code, dates::{capital, write}};
    use std::ffi::{CStr, CString};

    /// `ALTMON_1` of glibc since 2.27, which `libc` does not name. One that does not know it gives an empty text.
    const ALONE: libc::nl_item = 0x2006f;

    fn info(item: Item) -> String {
        from(&locale(code()), item).unwrap_or_else(|| english(item).to_owned())
    }

    fn written() -> (&'static str, &'static str) {
        patterns(code(), day_after_month(&info(Item::Date)))
    }

    fn from(name: &str, item: Item) -> Option<String> {
        let what = match item {
            Item::Month(n) => libc::MON_1 + libc::nl_item::from(n % 12),
            Item::MonthAlone(n) => ALONE + libc::nl_item::from(n % 12),
            Item::MonthShort(n) => libc::ABMON_1 + libc::nl_item::from(n % 12),
            // Theirs start on Sunday.
            Item::Day(n) => libc::DAY_1 + libc::nl_item::from((n + 1) % 7),
            Item::DayShort(n) => libc::ABDAY_1 + libc::nl_item::from((n + 1) % 7),
            Item::Date => libc::D_FMT,
            Item::Time => libc::T_FMT,
            Item::Decimal => libc::RADIXCHAR,
        };
        let name = CString::new(name).ok()?;
        // SAFETY: the name ends in a zero. The text belongs to the locale and is copied before that is freed.
        unsafe {
            let locale = libc::newlocale(libc::LC_ALL_MASK, name.as_ptr(), std::ptr::null_mut());
            if locale.is_null() {
                return None;
            }
            let text = libc::nl_langinfo_l(what, locale);
            let text = (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned());
            libc::freelocale(locale);
            text.filter(|t| !t.is_empty())
        }
    }

    /// The user's own, for hours and dates that are not words.
    fn users(kind: &str, item: Item) -> String {
        let set = ["LC_ALL", kind, "LANG"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()));
        set.and_then(|name| from(&name, item)).unwrap_or_else(|| info(item))
    }

    pub fn languages() -> Vec<String> {
        asked(|name| std::env::var(name).ok())
    }

    pub fn time(hour: u8, minute: u8) -> String {
        clock(hour, minute, None)
    }

    pub fn clock(hour: u8, minute: u8, second: Option<u8>) -> String {
        let second = second.map_or(String::new(), |s| format!(":{s:02}"));
        if half_days(&users("LC_TIME", Item::Time)) {
            let half = if hour < 12 { "AM" } else { "PM" };
            return format!("{}:{minute:02}{second} {half}", (hour + 11) % 12 + 1);
        }
        format!("{hour:02}:{minute:02}{second}")
    }

    /// Whether a short date starts with the month.
    pub fn month_first() -> bool {
        starts_with_month(&info(Item::Date))
    }

    /// The name a language gives itself. The C library has none: its code.
    pub fn own_name(code: &str) -> String {
        code.to_owned()
    }

    /// From 1.
    pub fn month(number: u8) -> String {
        let at = number.clamp(1, 12) - 1;
        from(&locale(code()), Item::MonthAlone(at)).unwrap_or_else(|| info(Item::Month(at)))
    }

    fn month_beside_a_day(number: u8) -> String {
        info(Item::Month(number.clamp(1, 12) - 1))
    }

    pub fn month_short(number: u8) -> String {
        info(Item::MonthShort(number.clamp(1, 12) - 1))
    }

    /// 0 is Monday.
    pub fn day(from_monday: usize) -> String {
        let at = from_monday.min(6);
        match from(&locale(code()), Item::Day(at as u8)) {
            Some(name) => whole_day(code(), at, name),
            None => english(Item::Day(at as u8)).to_owned(),
        }
    }

    pub fn day_short(from_monday: usize) -> String {
        info(Item::DayShort(from_monday.min(6) as u8))
    }

    /// One letter.
    pub fn day_letter(from_monday: usize) -> String {
        capital(&day_short(from_monday)).chars().take(1).collect()
    }

    /// 0 is Monday.
    pub fn first_day() -> usize {
        week_starts(&locale(code()))
    }

    pub fn decimal() -> String {
        info(Item::Decimal)
    }

    /// 25/12/2026, as the system is set to show it.
    pub fn date(year: i32, month: u8, day: u8) -> String {
        let form = users("LC_TIME", Item::Date);
        if form.starts_with("%Y") {
            format!("{year}-{month:02}-{day:02}")
        } else if starts_with_month(&form) {
            format!("{month:02}/{day:02}/{year}")
        } else {
            let mark = if form.contains('.') { '.' } else { '/' };
            format!("{day:02}{mark}{month:02}{mark}{year}")
        }
    }

    /// 25 de dezembro
    pub fn month_day(year: i32, month: u8, day: u8) -> String {
        write(written().0, year, month, day, &month_beside_a_day(month))
    }

    /// 25 dez.
    pub fn month_day_short(year: i32, month: u8, day: u8) -> String {
        write(&written().0.replace(" 'de'", "").replace("MMMM", "MMM"), year, month, day, "")
    }

    /// dezembro de 2026
    pub fn year_month(year: i32, month: u8) -> String {
        write(written().1, year, month, 1, &self::month(month))
    }
}

#[cfg(not(windows))]
pub use here::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locale_is_named_as_the_c_library_does() {
        let names = ["pt-BR", "de", "ja", "zh-Hans", "ca-valencia", "sr-Latn", "es-MX"].map(locale);
        assert_eq!(names, ["pt_BR.UTF-8", "de_DE.UTF-8", "ja_JP.UTF-8", "zh_CN.UTF-8", "ca_ES.UTF-8", "sr_RS.UTF-8@latin", "es_MX.UTF-8"]);
    }

    #[test]
    fn the_languages_of_the_user_are_read_from_the_variables() {
        let read = |set: &[(&str, &str)]| asked(|n| set.iter().find(|(k, _)| *k == n).map(|(_, v)| (*v).to_owned()));
        assert_eq!(read(&[("LANG", "pt_BR.UTF-8")]), ["pt-BR"]);
        assert_eq!(read(&[("LANG", "de_DE.UTF-8"), ("LANGUAGE", "de:en_GB")]), ["de", "en-GB", "de-DE"]);
        assert!(read(&[("LANG", "C.UTF-8"), ("LANGUAGE", "")]).is_empty() && read(&[]).is_empty());
        assert!(read(&[("LANG", "C"), ("LANGUAGE", "de")]).is_empty());
    }

    #[test]
    fn no_language_of_the_suite_is_left_without_a_country() {
        let words = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("words");
        for file in std::fs::read_dir(words).unwrap().flatten() {
            let name = file.file_name().into_string().unwrap();
            let code = name.trim_end_matches(".json");
            let made = locale(code);
            let (language, country) = made.split('.').next().unwrap().split_once('_').unwrap();
            // Those whose country has the letters of the language.
            let same = ["az", "bg", "de", "es", "fi", "fr", "hr", "hu", "id", "is", "it", "lt", "lv", "mk", "mt", "nl", "pl", "pt", "ro", "ru", "sk", "so", "th", "tr", "uz"];
            assert!(country.to_lowercase() != language || same.contains(&language), "{code}: {made}");
        }
    }

    #[test]
    fn a_day_has_its_whole_name() {
        assert_eq!(whole_day("pt-BR", 0, "segunda".into()), "segunda-feira");
        assert_eq!(whole_day("pt-PT", 1, "terça-feira".into()), "terça-feira");
        assert_eq!((whole_day("pt-BR", 5, "sábado".into()), whole_day("de", 0, "Montag".into())), ("sábado".into(), "Montag".into()));
    }

    #[test]
    fn weeks_start_where_they_do() {
        assert_eq!(["pt-BR", "de", "ar", "fa", "en", "sv"].map(|c| week_starts(&locale(c))), [6, 0, 5, 5, 6, 0]);
        assert!(!day_after_month("%Y-%m-%d") && day_after_month("%m/%d/%Y") && !day_after_month("%d/%m/%Y"));
    }

    #[test]
    fn forms_are_told_apart() {
        assert!(starts_with_month("%m/%d/%Y") && !starts_with_month("%d.%m.%Y") && !starts_with_month("%d/%m/%y"));
        assert!(half_days("%r") && !half_days("%T"));
        assert_eq!((english(Item::MonthShort(11)), english(Item::Day(6))), ("Dec", "Sunday"));
    }
}
