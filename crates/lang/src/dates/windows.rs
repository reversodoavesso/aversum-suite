//! The names of months and days, which Windows has in every language.

use super::{capital, write};
use windows::{
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{DATE_SHORTDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, LOCALE_ICALENDARTYPE, LOCALE_SSHORTDATE, TIME_FORMAT_FLAGS, TIME_NOSECONDS, LOCALE_IFIRSTDAYOFWEEK, LOCALE_SDECIMAL, LOCALE_SMONTHDAY, LOCALE_SMONTHNAME1, LOCALE_SNATIVEDISPLAYNAME, LOCALE_SDAYNAME1, LOCALE_SSHORTESTDAYNAME1, LOCALE_SABBREVDAYNAME1, LOCALE_SABBREVMONTHNAME1, LOCALE_SYEARMONTH},
    },
    core::{HSTRING, PCWSTR},
};

fn info(code: &str, what: u32) -> String {
    // Windows knows it only with its country.
    let code = if code == "ca-valencia" { "ca-ES-valencia" } else { code };
    let mut buffer = [0u16; 128];
    // SAFETY: the call gets the length with the buffer.
    let n = unsafe { GetLocaleInfoEx(&HSTRING::from(code), what, Some(&mut buffer)) };
    String::from_utf16_lossy(&buffer[..(n.max(1) - 1) as usize])
}

/// The hour as Windows is set to show it.
pub fn time(hour: u8, minute: u8) -> String {
    clock(hour, minute, None)
}

pub fn clock(hour: u8, minute: u8, second: Option<u8>) -> String {
    let when = SYSTEMTIME { wHour: hour.into(), wMinute: minute.into(), wSecond: second.unwrap_or(0).into(), ..Default::default() };
    let mut buffer = [0u16; 64];
    let flags = if second.is_none() { TIME_NOSECONDS } else { TIME_FORMAT_FLAGS(0) };
    // SAFETY: the call gets the length with the buffer.
    let n = unsafe { GetTimeFormatEx(PCWSTR::null(), flags, Some(&when), PCWSTR::null(), Some(&mut buffer)) };
    String::from_utf16_lossy(&buffer[..(n.max(1) - 1) as usize])
}

/// Whether a short date starts with the month.
pub fn month_first() -> bool {
    let order = info(crate::code(), LOCALE_SSHORTDATE).to_lowercase();
    order.find('m') < order.find('d')
}

/// The name a language gives itself.
pub fn own_name(code: &str) -> String {
    let name = capital(&info(code, LOCALE_SNATIVEDISPLAYNAME));
    if name.is_empty() { code.to_owned() } else { name }
}

/// From 1.
pub fn month(number: u8) -> String {
    info(crate::code(), LOCALE_SMONTHNAME1 + u32::from(number.clamp(1, 12)) - 1)
}

pub fn month_short(number: u8) -> String {
    info(crate::code(), LOCALE_SABBREVMONTHNAME1 + u32::from(number.clamp(1, 12)) - 1)
}

/// 0 is Monday.
pub fn day(from_monday: usize) -> String {
    info(crate::code(), LOCALE_SDAYNAME1 + from_monday.min(6) as u32)
}

pub fn day_short(from_monday: usize) -> String {
    info(crate::code(), LOCALE_SABBREVDAYNAME1 + from_monday.min(6) as u32)
}

/// One or two letters.
pub fn day_letter(from_monday: usize) -> String {
    info(crate::code(), LOCALE_SSHORTESTDAYNAME1 + from_monday.min(6) as u32)
}

/// 0 is Monday.
pub fn first_day() -> usize {
    info(crate::code(), LOCALE_IFIRSTDAYOFWEEK).parse().unwrap_or(0)
}

pub fn decimal() -> String {
    info(crate::code(), LOCALE_SDECIMAL)
}

/// Languages whose dates Windows writes by another calendar: Hijri and Persian. The suite's calendars are Gregorian.
fn other_calendar() -> bool {
    matches!(info(crate::code(), LOCALE_ICALENDARTYPE).as_str(), "6" | "22" | "23")
}

fn format(pattern: &str, year: i32, month: u8, day: u8) -> String {
    if other_calendar() {
        return write(pattern, year, month, day, &self::month(month));
    }
    let when = SYSTEMTIME { wYear: year as u16, wMonth: month.into(), wDay: day.into(), ..Default::default() };
    let mut buffer = [0u16; 128];
    // SAFETY: the call gets the length with the buffer.
    let n = unsafe { GetDateFormatEx(&HSTRING::from(crate::code()), ENUM_DATE_FORMATS_FLAGS(0), Some(&when), &HSTRING::from(pattern), Some(&mut buffer), None) };
    String::from_utf16_lossy(&buffer[..(n.max(1) - 1) as usize])
}

/// 25/12/2026, as Windows is set to show it.
pub fn date(year: i32, month: u8, day: u8) -> String {
    let when = SYSTEMTIME { wYear: year as u16, wMonth: month.into(), wDay: day.into(), ..Default::default() };
    let mut buffer = [0u16; 128];
    // SAFETY: the call gets the length with the buffer.
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(&when), PCWSTR::null(), Some(&mut buffer), None) };
    String::from_utf16_lossy(&buffer[..(n.max(1) - 1) as usize])
}

/// 25 de dezembro
pub fn month_day(year: i32, month: u8, day: u8) -> String {
    format(&info(crate::code(), LOCALE_SMONTHDAY), year, month, day)
}

/// 25 dez.
pub fn month_day_short(year: i32, month: u8, day: u8) -> String {
    let pattern = info(crate::code(), LOCALE_SMONTHDAY);
    if !pattern.contains("MMMM") {
        return format(&pattern, year, month, day);
    }
    // What is between quotes are words such as "de".
    let bare: Vec<_> = pattern.split('\'').step_by(2).collect();
    format(&bare.join(" ").replace("MMMM", "MMM"), year, month, day).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// dezembro de 2026
pub fn year_month(year: i32, month: u8) -> String {
    format(&info(crate::code(), LOCALE_SYEARMONTH), year, month, 1)
}
