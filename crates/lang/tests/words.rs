//! Every text of the code is in every language, with the same holes. With `WORDS_OUT=folder` it only writes there what each
//! language lacks, one text to a line, and all of them for a language that is to be made.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

fn sources(dir: &Path, all: &mut Vec<PathBuf>) {
    for path in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
        if path.is_dir() {
            sources(&path, all);
        } else if path.extension().is_some_and(|e| e == "rs") {
            all.push(path);
        }
    }
}

/// The value of the literal that starts at `text`, and what comes after it.
fn literal(text: &str) -> Option<(String, &str)> {
    let inside = text.strip_prefix('"')?;
    let mut left = inside.char_indices().peekable();
    let mut out = String::new();
    while let Some((at, c)) = left.next() {
        match c {
            '"' => return Some((out, &inside[at + 1..])),
            '\\' => match left.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'u' => {
                    let code: String = left.by_ref().map(|c| c.1).skip(1).take_while(|c| *c != '}').collect();
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                }
                '\n' => while left.next_if(|c| c.1.is_whitespace()).is_some() {},
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Plain,
    Filled,
    Counted,
}

/// The texts of the code, and where each is.
fn texts() -> BTreeMap<String, (Kind, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for name in ["kit", "suite", "apps"] {
        sources(&crates.join(name).join("src"), &mut files);
    }
    // The rest of the file manager has languages of its own.
    files.push(crates.join("rf-app/src/agents.rs"));
    files.sort();
    let mut all = BTreeMap::new();
    for file in files {
        let code = std::fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
        // Tests come last in a file, and what they say is not shown.
        let code = code.split("#[cfg(test)]\nmod tests {").next().unwrap();
        for (mark, kind) in [("t!(", Kind::Plain), ("m!(", Kind::Plain), ("tf!(", Kind::Filled), ("tn!(", Kind::Counted)] {
            for (at, _) in code.match_indices(mark) {
                if code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let mut rest = code[at + mark.len()..].trim_start();
                if kind == Kind::Counted {
                    // The number, the text for one, and the text for more, which is the name of both.
                    let Some((_, after)) = rest.find('"').and_then(|first| literal(&rest[first..])) else { continue };
                    rest = after.trim_start_matches(',').trim_start();
                }
                let Some((text, _)) = literal(rest) else { continue };
                let name = file.strip_prefix(crates).unwrap().display().to_string().replace('\\', "/");
                let entry = all.entry(text).or_insert((kind, format!("{name}:{}", code[..at].matches('\n').count() + 1)));
                entry.0 = entry.0.max(kind);
            }
        }
    }
    all
}

/// The names of the holes. Those without one have their number.
fn holes(text: &str) -> BTreeSet<String> {
    let (mut all, mut next, mut rest) = (BTreeSet::new(), 0, text);
    while let Some(at) = rest.find(['{', '}']) {
        let brace = &rest[at..=at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix(brace) {
            rest = after;
        } else if let Some(end) = rest.find('}') {
            let name = rest[..end].split(':').next().unwrap().trim();
            all.insert(if name.is_empty() { next += 1; (next - 1).to_string() } else { name.to_owned() });
            rest = &rest[end + 1..];
        }
    }
    all
}

/// How many plural forms a language uses.
fn forms(code: &str) -> usize {
    (0..200).map(|n| lang::plural::form(code, n)).max().unwrap() + 1
}

fn wrong(code: &str, key: &str, kind: Kind, said: &str) -> Option<String> {
    if said.trim().is_empty() {
        return Some("is empty".into());
    }
    if key.starts_with(' ') != said.starts_with(' ') || key.ends_with(' ') != said.ends_with(' ') {
        return Some("does not keep the space at its ends".into());
    }
    if key.matches('\n').count() != said.matches('\n').count() {
        return Some("has other line breaks".into());
    }
    let all = holes(key);
    if kind == Kind::Filled && all != holes(said) {
        return Some(format!("has the holes {:?}, not {all:?}", holes(said)));
    }
    if kind != Kind::Counted {
        return None;
    }
    let said: Vec<_> = said.split('|').map(holes).collect();
    if said.len() != forms(code) {
        return Some(format!("has {} forms, not {}", said.len(), forms(code)));
    }
    // A form for one number alone may write the number.
    let fits = said.iter().all(|h| h.is_subset(&all) && h.len() + 1 >= all.len()) && said.last() == Some(&all);
    (!fits).then(|| "has other holes".into())
}

#[test]
fn every_language_has_every_text() {
    let texts = texts();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("words");
    let mut languages: Vec<(String, BTreeMap<String, String>)> = std::fs::read_dir(folder).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).map(|p| {
        let words = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        (p.file_stem().unwrap().to_str().unwrap().to_owned(), words)
    }).collect();
    if let Some(out) = std::env::var_os("WORDS_OUT").map(PathBuf::from) {
        languages.push(("new".into(), BTreeMap::new()));
        for (code, words) in languages {
            let missing = texts.iter().filter(|(text, _)| !words.contains_key(*text));
            let lines: Vec<_> = missing.map(|(text, (kind, place))| serde_json::json!([text, format!("{kind:?}"), place]).to_string()).collect();
            std::fs::write(out.join(format!("{code}.jsonl")), lines.join("\n")).unwrap();
        }
        return;
    }
    let mut bad = Vec::new();
    for (code, words) in languages {
        bad.extend(texts.iter().filter(|(text, _)| !words.contains_key(*text)).map(|(text, (_, place))| format!("{code}: {text:?} of {place} is missing")));
        for (key, said) in &words {
            match texts.get(key) {
                None => bad.push(format!("{code}: {key:?} is not in the code any more")),
                Some((kind, _)) => bad.extend(wrong(&code, key, *kind, said).map(|why| format!("{code}: {key:?} {why}: {said:?}"))),
            }
        }
    }
    assert!(bad.is_empty(), "{} problems, such as:\n{}", bad.len(), bad[..bad.len().min(60)].join("\n"));
}
