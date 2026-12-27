//! Which plural form a number takes, by the rules of Unicode for whole numbers.

/// The place of the form of `n` among the forms of a language:
/// - one form: ja, ko, zh, vi, th, lo, km, id, ms and others that do not change the word;
/// - one, few, many: ru, uk, be, pl;
/// - one, few, other: cs, sk, hr, sr, bs, lt, ro, mt has one, few, many, other;
/// - one, two, few, other: sl, gd;
/// - one, two, few, many, other: ga;
/// - zero, one, two, few, many, other: ar, cy;
/// - zero, one, other: lv; one, two, other: he;
/// - one, other: the rest.
pub fn form(code: &str, n: u64) -> usize {
    let (ten, hundred) = (n % 10, n % 100);
    let slavic = ten == 1 && hundred != 11;
    let few = (2..=4).contains(&ten) && !(12..=14).contains(&hundred);
    let pick = |rules: &[bool]| rules.iter().position(|r| *r).unwrap_or(rules.len());
    match code.split('-').next().unwrap_or(code) {
        "ja" | "ko" | "zh" | "vi" | "th" | "lo" | "km" | "id" | "ms" | "my" | "wo" | "yo" | "ig" => 0,
        "ru" | "uk" | "be" | "hr" | "sr" | "bs" => pick(&[slavic, few]),
        "pl" => pick(&[n == 1, few]),
        "cs" | "sk" => pick(&[n == 1, (2..=4).contains(&n)]),
        "lt" => pick(&[ten == 1 && !(11..=19).contains(&hundred), (2..=9).contains(&ten) && !(11..=19).contains(&hundred)]),
        "lv" => pick(&[ten == 0 || (11..=19).contains(&hundred), slavic]),
        "ro" => pick(&[n == 1, n == 0 || (1..=19).contains(&hundred)]),
        "sl" => pick(&[hundred == 1, hundred == 2, hundred == 3 || hundred == 4]),
        "gd" => pick(&[n == 1 || n == 11, n == 2 || n == 12, (3..=19).contains(&n)]),
        "ga" => pick(&[n == 1, n == 2, (3..=6).contains(&n), (7..=10).contains(&n)]),
        "ar" => pick(&[n == 0, n == 1, n == 2, (3..=10).contains(&hundred), (11..=99).contains(&hundred)]),
        "cy" => pick(&[n == 0, n == 1, n == 2, n == 3, n == 6]),
        "mt" => pick(&[n == 1, n == 0 || (2..=10).contains(&hundred), (11..=19).contains(&hundred)]),
        "he" => pick(&[n == 1, n == 2]),
        "is" | "mk" => pick(&[slavic]),
        "fil" => pick(&[!matches!(ten, 4 | 6 | 9)]),
        "fr" | "hy" | "hi" | "bn" | "as" | "gu" | "kn" | "fa" | "am" | "zu" | "pa" | "si" | "ti" | "nso" => pick(&[n < 2]),
        _ => pick(&[n == 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::form;

    #[test]
    fn the_forms_follow_the_number() {
        assert_eq!([1, 2, 5, 11, 21, 22, 112].map(|n| form("ru", n)), [0, 1, 2, 2, 0, 1, 2]);
        assert_eq!([1, 2, 5, 21, 22].map(|n| form("pl", n)), [0, 1, 2, 2, 1]);
        assert_eq!([0, 1, 2, 3, 11, 100].map(|n| form("ar", n)), [0, 1, 2, 3, 4, 5]);
        assert_eq!([0, 1, 2].map(|n| form("fr-CA", n)), [0, 0, 1]);
        assert_eq!([1, 9].map(|n| form("ja", n)), [0, 0]);
        assert_eq!([0, 1, 5, 20, 101].map(|n| form("ro", n)), [1, 0, 1, 2, 1]);
    }
}
