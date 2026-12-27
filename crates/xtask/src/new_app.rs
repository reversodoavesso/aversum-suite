//! `cargo xtask new-app <id> <name> [icon]`: a program of the suite that opens, passes its tests and can be installed. Everything is
//! worked out first, and nothing is written when something is wrong.

use std::path::{Path, PathBuf};

const APP: &str = include_str!("new_app/app.txt");
/// Names that Cargo or Windows keep for themselves, and that of the file manager.
const TAKEN: [&str; 9] = ["test", "build", "deps", "examples", "incremental", "con", "nul", "aux", "suitefiles"];

pub struct Ask<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub glyph: &'a str,
}

/// "calendar-days" is `CalendarDays`.
fn pascal(name: &str) -> String {
    name.split('-').map(|w| w[..1].to_uppercase() + &w[1..]).collect()
}

/// Puts `new` before the first `end` that comes after `start`.
fn insert(text: &str, start: &str, end: &str, new: &str) -> Option<String> {
    let from = text.find(start)?;
    let at = from + text[from..].find(end)?;
    Some(format!("{}{new}{}", &text[..at], &text[at..]))
}

/// The files to write, whole, and how many languages show the name as it was given.
pub fn plan(root: &Path, ask: &Ask) -> Result<(Vec<(PathBuf, String)>, usize), String> {
    let Ask { id, title, glyph } = *ask;
    let letters = |s: &str, more: &str| !s.is_empty() && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || more.contains(c));
    if !letters(id, "") || id.len() > 20 || TAKEN.contains(&id) {
        return Err(format!("\"{id}\" cannot name a program: use up to 20 small letters and digits, beginning with a letter"));
    }
    if title.is_empty() || title.trim() != title || title.chars().count() > 40 || title.chars().any(|c| c.is_control() || "\"\\|{}".contains(c)) {
        return Err("the name is what people read: up to 40 characters, with none of \" \\ | { }".into());
    }
    if !letters(glyph, "-") || glyph.split('-').any(str::is_empty) {
        return Err(format!("\"{glyph}\" is not the name of an icon, such as calendar-days"));
    }
    let read = |file: &str| std::fs::read_to_string(root.join(file)).map(|t| t.replace("\r\n", "\n")).map_err(|e| format!("{file}: {e}"));

    let programs = read("crates/apps/programs.txt")?;
    let bins = root.join("crates/apps/src/bin");
    if programs.lines().any(|l| l.split('|').next().is_some_and(|n| n.trim() == id)) || bins.join(id).exists() || bins.join(format!("{id}.rs")).exists() {
        return Err(format!("there is already a program named {id}"));
    }
    if programs.lines().filter(|l| !l.starts_with('#')).any(|l| l.rsplit('|').next().is_some_and(|n| n.trim() == title)) {
        return Err(format!("there is already a program that people see as {title}"));
    }
    let entry = format!("{} => \"{glyph}\",", pascal(glyph));
    if !read("crates/rf-ui/src/icons.rs")?.lines().any(|l| l.trim() == entry) {
        return Err(format!("the kit has no icon {glyph}: crates/rf-ui/src/icons.rs lists them"));
    }

    let app = APP.replace("@title@", title).replace("@id@", id).replace("@Id@", &pascal(id)).replace("@Glyph@", &pascal(glyph));
    let programs = format!("{}\n{id} | {{}} {}.exe | {{}} {title} | {glyph} | {title}\n", programs.trim_end(), pascal(id));

    let mut lines: Vec<_> = read("crates/apps/commands.txt")?.lines().map(str::to_owned).collect();
    let at = lines.iter().position(|l| !l.starts_with('#') && l.split('.').next().is_some_and(|app| app > id)).unwrap_or(lines.len());
    lines.insert(at, format!("{id}.add change"));

    let item = format!("\n        item(\"{id}\", IconName::{}, m!(\"{title}\"), m!(\"{title}\")),", pascal(glyph));
    let catalog = insert(&read("crates/apps/src/bin/setup/catalog.rs")?, "Group { name: m!(\"Documentos\")", "\n    ] }", &item).ok_or("setup/catalog.rs has no group of documents any more: say in new_app.rs where a new program goes")?;

    let mut all = vec![
        (bins.join(format!("{id}.rs")), app),
        (root.join("crates/apps/programs.txt"), programs),
        (root.join("crates/apps/commands.txt"), lines.join("\n") + "\n"),
        (bins.join("setup/catalog.rs"), catalog),
    ];
    let before = all.len();
    let words = root.join("crates/lang/words");
    let mut files: Vec<_> = std::fs::read_dir(&words).map_err(|e| format!("{}: {e}", words.display()))?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    for file in files {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?.replace("\r\n", "\n");
        if !text.lines().any(|l| l.trim_start().strip_prefix(&format!("\"{title}\"")).is_some_and(|l| l.trim_start().starts_with(':'))) {
            let rest = text.strip_prefix("{\n").ok_or_else(|| format!("{} does not begin with a line of its own", file.display()))?;
            all.push((file, format!("{{\n\"{title}\" : \"{title}\",\n{rest}")));
        }
    }
    let named = all.len() - before;
    Ok((all, named))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        crate::root()
    }

    fn of(id: &str, title: &str, glyph: &str) -> Result<(Vec<(PathBuf, String)>, usize), String> {
        plan(&root(), &Ask { id, title, glyph })
    }

    #[test]
    fn a_new_program_enters_every_list_once() {
        let (files, named) = of("zzagenda", "Zz Agenda", "calendar-days").unwrap();
        let text = |end: &str| &files.iter().find(|f| f.0.ends_with(end)).unwrap().1;
        assert!(!text("bin/zzagenda.rs").contains('@') && text("bin/zzagenda.rs").contains("struct ZzagendaApp"));
        assert!(text("programs.txt").ends_with("\nzzagenda | {} Zzagenda.exe | {} Zz Agenda | calendar-days | Zz Agenda\n"));
        for (file, once) in [("commands.txt", "zzagenda.add change\n"), ("setup/catalog.rs", "item(\"zzagenda\", IconName::CalendarDays,"), ("words/de.json", "\"Zz Agenda\" : \"Zz Agenda\",")] {
            assert_eq!(text(file).matches(once).count(), 1, "{file}");
        }
        assert_eq!(files.len(), 4 + named);
        assert!(named > 80, "every language: {named}");
    }

    #[test]
    fn a_text_that_is_translated_already_is_left_alone() {
        assert_eq!(of("zzagenda", "Histórico", "calendar-days").unwrap().1, 0);
    }

    #[test]
    fn what_cannot_be_is_refused_before_anything_is_written() {
        for (id, title, glyph) in [
            ("Agenda", "Agenda", "star"), ("my-app", "Agenda", "star"), ("1st", "Agenda", "star"), ("", "Agenda", "star"), ("test", "Agenda", "star"),
            ("notes", "Agenda", "star"), ("clock", "Agenda", "star"), ("agenda", "", "star"), ("agenda", "a | b", "star"), ("agenda", "say \"a\"", "star"),
            ("agenda", "Notas", "star"), ("agenda", "Agenda", "no-such-icon"), ("agenda", "Agenda", "../star"), ("agenda", "Agenda", "star-"),
        ] {
            assert!(of(id, title, glyph).is_err(), "{id}, {title}, {glyph}");
        }
    }
}
