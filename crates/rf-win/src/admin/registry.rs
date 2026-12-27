//! The registry. Anything can be read; only what belongs to this user can be written, one value at a time, and the value that was
//! there is kept in a file first.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_registry::{CLASSES_ROOT, CURRENT_USER, Key, LOCAL_MACHINE, Type, USERS};

pub const ROOTS: [&str; 4] = ["HKEY_CURRENT_USER", "HKEY_LOCAL_MACHINE", "HKEY_CLASSES_ROOT", "HKEY_USERS"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// Empty: the value of the key itself.
    pub name: String,
    pub kind: &'static str,
    pub text: String,
    /// It can be written as text by [`write`].
    pub plain: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Read {
    pub keys: Vec<String>,
    pub values: Vec<Value>,
}

/// `HKCU\Software`, with or without the whole name of the root, as people paste it. The root's name and the rest.
pub fn parse(path: &str) -> Option<(&'static str, String)> {
    let path = path.trim().trim_matches('\\');
    let path = path.strip_prefix(r"Computer\").or_else(|| path.strip_prefix(r"Computador\")).unwrap_or(path);
    let (root, rest) = path.split_once('\\').unwrap_or((path, ""));
    let root = match root.trim_end_matches(':').to_ascii_uppercase().as_str() {
        "HKCU" | "HKEY_CURRENT_USER" => ROOTS[0],
        "HKLM" | "HKEY_LOCAL_MACHINE" => ROOTS[1],
        "HKCR" | "HKEY_CLASSES_ROOT" => ROOTS[2],
        "HKU" | "HKEY_USERS" => ROOTS[3],
        _ => return None,
    };
    Some((root, rest.trim_matches('\\').to_owned()))
}

fn root(name: &str) -> &'static Key {
    match name {
        "HKEY_LOCAL_MACHINE" => LOCAL_MACHINE,
        "HKEY_CLASSES_ROOT" => CLASSES_ROOT,
        "HKEY_USERS" => USERS,
        _ => CURRENT_USER,
    }
}

/// Bytes shown of a value that is not a text or a number.
const SHOWN: usize = 64;

fn show(name: String, value: &windows_registry::Value) -> Value {
    let bytes: &[u8] = value;
    let wide = || String::from_utf16_lossy(&bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>());
    let (kind, text, plain) = match value.ty() {
        Type::String => ("Texto", wide().trim_end_matches('\0').to_owned(), true),
        Type::ExpandString => ("Texto com variáveis", wide().trim_end_matches('\0').to_owned(), true),
        Type::MultiString => ("Lista", wide().trim_end_matches('\0').replace('\0', ", "), false),
        Type::U32 if bytes.len() == 4 => ("Número", u32::from_le_bytes(bytes.try_into().unwrap()).to_string(), true),
        Type::U64 if bytes.len() == 8 => ("Número longo", u64::from_le_bytes(bytes.try_into().unwrap()).to_string(), true),
        _ => {
            let mut text = bytes.iter().take(SHOWN).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
            if bytes.len() > SHOWN {
                text.push('…');
            }
            ("Dados", text, false)
        }
    };
    Value { name, kind, text, plain }
}

pub fn read(path: &str) -> Result<Read, String> {
    let (top, rest) = parse(path).ok_or("no such root")?;
    let key = root(top).open(&rest).map_err(|e| e.message())?;
    let mut keys: Vec<String> = key.keys().map_err(|e| e.message())?.collect();
    keys.sort_by_cached_key(|k| k.to_lowercase());
    let mut values: Vec<Value> = key.values().map_err(|e| e.message())?.map(|(name, v)| show(name, &v)).collect();
    values.sort_by_cached_key(|v| v.name.to_lowercase());
    Ok(Read { keys, values })
}

/// Keys under `path` whose name, or the name or text of a value, holds `text`. It stops at `most`, or after `patience`; the second
/// is whether everything was looked at.
pub fn find(path: &str, text: &str, most: usize, patience: Duration) -> (Vec<String>, bool) {
    let wanted = text.trim().to_lowercase();
    let Some((top, rest)) = parse(path).filter(|_| !wanted.is_empty()) else { return (Vec::new(), true) };
    let (until, mut found) = (Instant::now() + patience, Vec::new());
    let mut waiting = std::collections::VecDeque::from([rest]);
    while let Some(at) = waiting.pop_front() {
        if found.len() >= most || Instant::now() > until {
            return (found, false);
        }
        let Ok(key) = root(top).open(&at) else { continue };
        let named = at.rsplit('\\').next().is_some_and(|n| n.to_lowercase().contains(&wanted));
        let holds = || key.values().is_ok_and(|mut v| v.any(|(name, v)| name.to_lowercase().contains(&wanted) || show(String::new(), &v).text.to_lowercase().contains(&wanted)));
        if named || holds() {
            found.push(if at.is_empty() { top.to_owned() } else { format!(r"{top}\{at}") });
        }
        // The near ones before the deep ones.
        if let Ok(keys) = key.keys() {
            waiting.extend(keys.map(|k| if at.is_empty() { k } else { format!(r"{at}\{k}") }));
        }
    }
    (found, true)
}

/// What was there before a value was written: its kind and bytes, or nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    key: String,
    name: String,
    old: Option<(u32, Vec<u8>)>,
}

fn number(kind: Type) -> u32 {
    kind.into()
}

/// Writes the text or the number into a value that is there, keeping its kind. The old one goes to the end of `journal` first.
pub fn write(path: &str, name: &str, text: &str, journal: &Path) -> Result<(), String> {
    let (top, rest) = parse(path).ok_or("no such root")?;
    if top != ROOTS[0] || rest.is_empty() {
        return Err("only what belongs to this user is written".into());
    }
    let key = CURRENT_USER.options().read().write().open(&rest).map_err(|e| e.message())?;
    let old = key.get_value(name).map_err(|e| e.message())?;
    let kept = Kept { key: rest, name: name.into(), old: Some((number(old.ty()), old.to_vec())) };
    let wide = || text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let new = match old.ty() {
        Type::String | Type::ExpandString => wide(),
        Type::U32 => text.trim().parse::<u32>().map_err(|e| e.to_string())?.to_le_bytes().to_vec(),
        Type::U64 => text.trim().parse::<u64>().map_err(|e| e.to_string())?.to_le_bytes().to_vec(),
        _ => return Err("this kind of value is not written as text".into()),
    };
    let line = serde_json::to_string(&kept).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(journal).map_err(|e| e.to_string())?;
    writeln!(file, "{line}").and_then(|()| file.sync_all()).map_err(|e| e.to_string())?;
    key.set_bytes(name, old.ty(), &new).map_err(|e| e.message())
}

/// Puts the last value written back, and forgets it. The key it was in, or `None` when nothing is left to undo. It has to be `expected`,
/// the one the user saw: other windows write to the same journal.
pub fn undo(journal: &Path, expected: &Kept) -> Result<Option<String>, String> {
    let Ok(text) = std::fs::read_to_string(journal) else { return Ok(None) };
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let Some(last) = lines.pop() else { return Ok(None) };
    let kept: Kept = serde_json::from_str(last).map_err(|e| e.to_string())?;
    if kept != *expected {
        return Err("another value was written since".into());
    }
    let key = CURRENT_USER.options().read().write().open(&kept.key).map_err(|e| e.message())?;
    match &kept.old {
        Some((kind, bytes)) => key.set_bytes(&kept.name, Type::from(*kind), bytes),
        None => key.remove_value(&kept.name),
    }.map_err(|e| e.message())?;
    let rest: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(journal, rest).map_err(|e| e.to_string())?;
    Ok(Some(format!(r"{}\{}", ROOTS[0], kept.key)))
}

/// What [`undo`] would put back.
pub fn last(journal: &Path) -> Option<Kept> {
    let text = std::fs::read_to_string(journal).ok()?;
    serde_json::from_str(text.lines().rfind(|l| !l.trim().is_empty())?).ok()
}

impl Kept {
    /// The key and the name of the value.
    pub fn place(&self) -> String {
        format!(r"{}\{}\{}", ROOTS[0], self.key, self.name)
    }

    /// The value it had, as text.
    pub fn before(&self) -> String {
        let Some((kind, bytes)) = &self.old else { return String::new() };
        let number = |bytes: &[u8]| bytes.iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b));
        match Type::from(*kind) {
            Type::String | Type::ExpandString => String::from_utf16_lossy(&bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>()).trim_end_matches('\0').into(),
            Type::U32 | Type::U64 => number(bytes).to_string(),
            _ => format!("{bytes:02X?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_taken_as_people_write_it() {
        assert_eq!(parse(r"HKCU\Software"), Some((ROOTS[0], "Software".into())));
        assert_eq!(parse(r"Computador\HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\"), Some((ROOTS[1], r"SOFTWARE\Microsoft".into())));
        assert_eq!(parse("hklm:"), Some((ROOTS[1], String::new())));
        assert_eq!(parse("Software"), None);
    }

    #[test]
    fn windows_is_read_and_found() {
        let read = read(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion").unwrap();
        assert!(read.keys.iter().any(|k| k == "Fonts") && read.values.iter().any(|v| v.name == "ProductName" && v.plain && v.text.starts_with("Windows")));
        let (found, _) = find(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "productname", 1, Duration::from_secs(5));
        assert_eq!(found, [r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion"]);
    }

    #[test]
    fn only_the_users_own_part_is_written() {
        let journal = std::env::temp_dir().join("lioz-registry-none.txt");
        for key in [r"HKLM\SOFTWARE", "HKCU", r"HKCR\.txt"] {
            assert!(write(key, "x", "1", &journal).is_err(), "{key}");
        }
        assert!(!journal.exists());
    }

    /// Writes to a key of its own, which it takes away.
    #[test]
    fn a_value_that_was_written_goes_back() {
        const KEY: &str = r"Software\lioz-registry-test";
        let journal = std::env::temp_dir().join(format!("lioz-registry-{}.txt", std::process::id()));
        let key = CURRENT_USER.create(KEY).unwrap();
        key.set_string("text", "before").unwrap();
        key.set_u32("number", 7).unwrap();
        let path = format!(r"HKCU\{KEY}");
        write(&path, "text", "depois é", &journal).unwrap();
        write(&path, "number", "9", &journal).unwrap();
        assert!(write(&path, "number", "nine", &journal).is_err());
        assert_eq!((key.get_string("text").unwrap(), key.get_u32("number").unwrap()), ("depois é".into(), 9));
        let last_one = last(&journal).unwrap();
        assert_eq!((last_one.place(), last_one.before()), (format!(r"HKEY_CURRENT_USER\{KEY}\number"), "7".into()));
        assert_eq!(undo(&journal, &last_one).unwrap(), Some(format!(r"HKEY_CURRENT_USER\{KEY}")));
        assert_eq!((key.get_string("text").unwrap(), key.get_u32("number").unwrap()), ("depois é".into(), 7));
        assert!(undo(&journal, &last_one).is_err(), "it is not the last one any more");
        let first = last(&journal).unwrap();
        assert_eq!(first.before(), "before");
        undo(&journal, &first).unwrap();
        assert_eq!((key.get_string("text").unwrap(), last(&journal), undo(&journal, &first).unwrap()), ("before".into(), None, None));
        drop(key);
        CURRENT_USER.remove_tree(KEY).unwrap();
        std::fs::remove_file(&journal).unwrap();
    }
}
