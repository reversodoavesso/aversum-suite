//! The names of months and days, which the system has in every language.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(any(not(windows), test))]
mod unix;
#[cfg(not(windows))]
pub use unix::*;

/// With a capital letter first.
pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
}

/// A pattern of Windows with numbers and names of the Gregorian calendar. `name` is the month, as it is said in this pattern.
fn write(pattern: &str, year: i32, at: u8, day: u8, name: &str) -> String {
    let (mut out, mut left, mut quoted) = (String::new(), pattern, false);
    while let Some(c) = left.chars().next() {
        let n = if quoted { 1 } else { left.chars().take_while(|x| *x == c).count() };
        left = &left[n * c.len_utf8()..];
        match (c, n) {
            ('\'', _) => quoted = !quoted,
            ('d', 1 | 2) if !quoted => out.push_str(&day.to_string()),
            ('d', _) if !quoted => {}
            ('M', 1 | 2) if !quoted => out.push_str(&at.to_string()),
            ('M', 3) if !quoted => out.push_str(&month_short(at)),
            ('M', _) if !quoted => out.push_str(name),
            ('y', _) if !quoted => out.push_str(&year.to_string()),
            _ => out.extend(std::iter::repeat_n(c, n)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_is_filled() {
        assert_eq!(capital("élan"), "Élan");
        assert_eq!(write("d 'de' MMMM, yyyy", 2026, 12, 25, "dezembro"), "25 de dezembro, 2026");
    }

    #[cfg(windows)]
    #[test]
    fn windows_has_the_names() {
        assert_eq!((month(12).as_str(), day(4).as_str()), ("dezembro", "sexta-feira"));
        assert_eq!(month_day(2026, 12, 25), "25 de dezembro");
        assert_eq!(month_day_short(2026, 12, 25).trim_end_matches('.'), "25 dez");
        assert_eq!(year_month(2026, 12), "dezembro de 2026");
        assert!(!month_first());
        assert_eq!(own_name("de"), "Deutsch");
        assert_eq!(decimal(), ",");
        assert!(own_name("ca-valencia").to_lowercase().starts_with("valenci"));
    }
}
