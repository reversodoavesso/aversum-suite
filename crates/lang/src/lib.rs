//! The languages of the suite. A text is written in Portuguese where it is used, and that is also its name in the files of
//! `words`, one for each language. README.md tells how to add a text and a language.
//!
//! ```ignore
//! t!("Abrir")                                    // &'static str
//! tf!("{name} está pronto")                      // String, with the holes of format!
//! tn!(n, "1 arquivo", "{} arquivos", n)          // String, with the plural of the language
//! const NAME: &str = m!("Calculadora");          // marks a text for the files. say(NAME) shows it
//! ```

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Mutex, OnceLock, RwLock, atomic::{AtomicPtr, Ordering}},
};

pub use lang_macros::{tf, tn};

pub mod dates;
pub mod plural;

#[cfg(test)]
extern crate self as lang;

/// The language of the code.
pub const NATIVE: &str = "pt-BR";

/// A text in the user's language.
#[macro_export]
macro_rules! t {
    ($text:literal) => {
        $crate::say($text)
    };
}

/// Marks a text of a constant, so that the files have it. [`say`] shows it.
#[macro_export]
macro_rules! m {
    ($text:literal) => {
        $text
    };
}

struct Table {
    code: String,
    words: HashMap<String, String>,
    /// Those that the language does not have and came from English.
    lent: HashSet<String>,
}

static TABLE: AtomicPtr<Table> = AtomicPtr::new(std::ptr::null_mut());
/// Tables that were read. They stay, since the texts in them are handed out for good. There are as many as languages chosen.
static READ: Mutex<Vec<&'static Table>> = Mutex::new(Vec::new());

/// `None` while the language is the code's own.
fn table() -> Option<&'static Table> {
    // SAFETY: what is put there is leaked in `choose`, and never changed.
    unsafe { TABLE.load(Ordering::Acquire).as_ref() }
}

/// The text in the user's language, or as it is when the files do not have it.
pub fn say(text: &'static str) -> &'static str {
    table().and_then(|t| t.words.get(text)).map_or(text, String::as_str)
}

/// As [`say`], for a text that was put together or read.
pub fn word(text: &str) -> &str {
    table().and_then(|t| t.words.get(text)).map_or(text, String::as_str)
}

/// The tag of the language in use, such as `de` or `pt-BR`.
pub fn code() -> &'static str {
    table().map_or(NATIVE, |t| &t.code)
}

pub fn is_native() -> bool {
    table().is_none()
}

/// Written from right to left.
pub fn is_rtl() -> bool {
    rtl(code())
}

fn rtl(code: &str) -> bool {
    matches!(code.split('-').next(), Some("ar" | "he" | "fa" | "ur" | "ug" | "ps" | "prs" | "sd")) || code.ends_with("-Arab")
}

/// The way a line runs is told by its first letter: one that starts with a Latin name or with a hole says it by a mark.
fn marked(text: &str) -> String {
    let own = |c: char| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}') && c.is_alphabetic();
    let one = |form: &str| match form.chars().find(|c| *c == '{' || c.is_alphabetic()) {
        Some(c) if !own(c) && form.chars().any(own) => format!("\u{200f}{form}"),
        _ => form.to_owned(),
    };
    text.split('|').map(one).collect::<Vec<_>>().join("|")
}

/// Puts the values in the holes of a text. What `tf!` calls.
pub fn fill(text: &'static str, values: &[(&str, String)]) -> String {
    put(say(text), values)
}

/// What `tn!` calls. The files hold the plural forms of the text for more, in the order of [`plural::form`], between `|`.
pub fn count(n: u64, one: &'static str, many: &'static str, values: &[(&str, String)]) -> String {
    let forms = table().and_then(|t| Some((t, t.words.get(many)?)));
    let text = match forms {
        Some((t, forms)) => {
            let all: Vec<_> = forms.split('|').collect();
            // A text that came from English has the forms of English.
            let at = if t.lent.contains(many) { usize::from(n != 1) } else { plural::form(&t.code, n) };
            all[at.min(all.len() - 1)].trim()
        }
        None if n == 1 => one,
        None => many,
    };
    put(text, values)
}

fn put(text: &str, values: &[(&str, String)]) -> String {
    let (mut out, mut next, mut rest) = (String::with_capacity(text.len() + 16), 0, text);
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let brace = &rest[at..=at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix(brace) {
            out.push_str(brace);
            rest = after;
            continue;
        }
        let Some(end) = rest.find('}').filter(|_| brace == "{") else { continue };
        let name = rest[..end].split(':').next().unwrap_or("").trim();
        rest = &rest[end + 1..];
        let value = if name.is_empty() {
            next += 1;
            let index = (next - 1).to_string();
            values.iter().find(|v| v.0 == index)
        } else {
            values.iter().find(|v| v.0 == name)
        };
        out.push_str(value.map_or("", |v| &v.1));
    }
    out.push_str(rest);
    out
}

/// Where the files are, when they are not in a folder: the installer has them inside itself.
type Source = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
static SOURCE: RwLock<Option<(Vec<String>, Source)>> = RwLock::new(None);

/// Read the languages from `read` instead of a folder. `codes` are those it has.
pub fn from(codes: Vec<String>, read: impl Fn(&str) -> Option<String> + Send + Sync + 'static) {
    *SOURCE.write().unwrap_or_else(|e| e.into_inner()) = Some((codes, Box::new(read)));
}

/// The folder of the files: `lang` beside the program or one level up, or the one in the source for a program that was just built.
fn folder() -> Option<&'static PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND.get_or_init(|| {
        if let Some(told) = std::env::var_os("SUITE_LANG_DIR") {
            return Some(told.into());
        }
        let exe = std::env::current_exe().ok()?;
        let near = exe.ancestors().skip(1).take(2).map(|d| d.join("lang"));
        let source = exe.ancestors().skip(2).take(5).map(|d| d.join("crates").join("lang").join("words"));
        near.chain(source).find(|d| d.join("en.json").is_file())
    }).as_ref()
}

/// The languages there are files for, with the code's own.
pub fn all() -> Vec<String> {
    let mut all = match &*SOURCE.read().unwrap_or_else(|e| e.into_inner()) {
        Some((codes, _)) => codes.clone(),
        None => folder().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten()
            .filter_map(|f| f.file_name().to_str()?.strip_suffix(".json").map(str::to_owned)).collect(),
    };
    all.push(NATIVE.into());
    all.sort();
    all.dedup();
    all
}

fn read(code: &str) -> Option<HashMap<String, String>> {
    let text = match &*SOURCE.read().unwrap_or_else(|e| e.into_inner()) {
        Some((_, read)) => read(code)?,
        None => std::fs::read_to_string(folder()?.join(format!("{code}.json"))).ok()?,
    };
    serde_json::from_str(&text).map_err(|e| eprintln!("the language {code} cannot be read: {e}")).ok()
}

/// The file that answers a tag of Windows, such as `de-AT` or `zh-TW`.
fn nearest(tag: &str, all: &[String]) -> Option<String> {
    let has = |c: &str| all.iter().find(|a| a.eq_ignore_ascii_case(c)).cloned();
    let low = tag.to_ascii_lowercase();
    let mut parts = low.split('-');
    let first = parts.next()?;
    let rest: Vec<_> = parts.collect();
    let of = |place: &[&str]| rest.iter().any(|r| place.contains(r));
    has(tag).or_else(|| match first {
        "zh" => has(if of(&["hant", "tw", "hk", "mo"]) { "zh-Hant" } else { "zh-Hans" }),
        "sr" => has(if of(&["cyrl"]) { "sr-Cyrl" } else { "sr-Latn" }),
        "pt" => has(if rest.is_empty() || of(&["br"]) { NATIVE } else { "pt-PT" }),
        // Spanish of the Americas, unless it is Spain's.
        "es" if !rest.is_empty() && !of(&["es"]) => has("es-MX"),
        "en" if of(&["au", "nz", "ie", "za", "in"]) => has("en-GB"),
        "no" => has("nb"),
        "iw" => has("he"),
        "tl" => has("fil"),
        "pa" | "ku" | "sd" if of(&["arab", "pk", "iq"]) => has(&format!("{first}-Arab")),
        "ca" if of(&["valencia"]) => has("ca-valencia"),
        _ => None,
    }).or_else(|| has(first)).or_else(|| all.iter().find(|a| a.to_ascii_lowercase().split('-').next() == Some(first)).cloned())
}

/// The languages Windows shows itself in, the first the user wants most.
#[cfg(windows)]
fn windows_languages() -> Vec<String> {
    use windows::{Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME}, core::PWSTR};
    let (mut count, mut size) = (0, 0);
    // SAFETY: the first call only asks for the size, the second gets a buffer of it.
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut size).is_err() {
            return Vec::new();
        }
        let mut buffer = vec![0u16; size as usize];
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(PWSTR(buffer.as_mut_ptr())), &mut size).is_err() {
            return Vec::new();
        }
        buffer.split(|c| *c == 0).filter(|w| !w.is_empty()).map(String::from_utf16_lossy).collect()
    }
}

#[cfg(not(windows))]
fn windows_languages() -> Vec<String> {
    dates::languages()
}

/// Speak the language with this tag, or Windows' when it is `None`. Without a file for it, English.
pub fn choose(tag: Option<&str>) {
    let all = all();
    let asked = tag.map(|t| vec![t.to_owned()]).filter(|t| nearest(&t[0], &all).is_some()).unwrap_or_else(windows_languages);
    let to = asked.iter().find_map(|t| nearest(t, &all)).or_else(|| nearest("en", &all)).unwrap_or_else(|| NATIVE.into());
    if to == code() {
        return;
    }
    let mut known = READ.lock().unwrap_or_else(|e| e.into_inner());
    let found = if to == NATIVE { None } else {
        known.iter().find(|t| t.code == to).copied().or_else(|| {
            // What a language does not have yet is in English.
            let mut words = read(&to)?;
            let mut lent = HashSet::new();
            if to != "en" {
                for (key, text) in read("en").unwrap_or_default() {
                    if !words.contains_key(&key) {
                        lent.insert(key.clone());
                        words.insert(key, text);
                    }
                }
            }
            if rtl(&to) {
                words.values_mut().for_each(|text| *text = marked(text));
            }
            let new: &'static Table = Box::leak(Box::new(Table { code: to, words, lent }));
            known.push(new);
            Some(new)
        })
    };
    TABLE.store(found.map_or(std::ptr::null_mut(), |t| std::ptr::from_ref(t).cast_mut()), Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_from_right_to_left_that_starts_with_a_name_says_so() {
        assert_eq!(marked("Bluetooth والأجهزة"), "\u{200f}Bluetooth والأجهزة");
        assert_eq!(marked("{} ملف|{} ملفات"), "\u{200f}{} ملف|\u{200f}{} ملفات");
        assert_eq!((marked("الشاشة {}").as_str(), marked("Bluetooth").as_str()), ("الشاشة {}", "Bluetooth"));
    }

    #[test]
    fn a_text_is_filled_in_any_order() {
        let (name, hour) = ("ata", 7);
        assert_eq!(tf!("{name} às {:02}:{:02}", hour, 5), "ata às 07:05");
        assert_eq!(tf!("{a} e {{{}}}", 2, a = 1 + 1), "2 e {2}");
        let values = [("0", "x".to_owned()), ("1", "y".to_owned()), ("n", "z".to_owned())];
        assert_eq!(put("{1} {0} {n:>3} {", &values), "y x z ");
        assert_eq!(put("{} {}", &values), "x y");
    }

    #[test]
    fn more_than_one_is_told_apart() {
        let say = |n: usize| tn!(n, "1 arquivo", "{} arquivos", n);
        assert_eq!([say(0), say(1), say(2)], ["0 arquivos", "1 arquivo", "2 arquivos"]);
    }

    #[test]
    fn a_tag_of_windows_finds_its_file() {
        let all: Vec<String> = ["de", "en", "en-GB", "es", "es-MX", "nb", "pt-BR", "pt-PT", "sr-Cyrl", "sr-Latn", "zh-Hans", "zh-Hant"].map(String::from).into();
        let of = |t| nearest(t, &all).unwrap_or_default();
        assert_eq!(["de-AT", "zh-TW", "zh-CN", "sr-Latn-RS", "sr-Cyrl-BA", "pt-AO", "pt", "es-AR", "es-ES", "en-US", "en-AU", "no"].map(of),
            ["de", "zh-Hant", "zh-Hans", "sr-Latn", "sr-Cyrl", "pt-PT", "pt-BR", "es-MX", "es", "en", "en-GB", "nb"]);
        assert_eq!(nearest("fi-FI", &all), None);
    }
}
