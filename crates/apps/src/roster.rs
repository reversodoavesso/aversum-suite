//! The programs of the suite that agents can be let into.

use std::path::PathBuf;

const PROGRAMS: &str = include_str!("../programs.txt");
/// The file manager is a package of its own and not in that list. It has a folder to itself where the suite is installed.
const FILES: &str = "files | current\\{}.exe | - | - | Arquivos";
const COMMANDS: &str = include_str!("../commands.txt");

/// A program that offers commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offered {
    pub id: &'static str,
    /// As the Start menu shows it.
    pub name: &'static str,
    installed: &'static str,
    /// Some of its commands give what the user wrote or keeps.
    pub private: bool,
}

/// In the order of the file.
pub fn offered() -> Vec<Offered> {
    let mut all: Vec<Offered> = Vec::new();
    for line in COMMANDS.lines().filter(|l| !l.starts_with('#') && !l.ends_with(" closed")) {
        let Some((id, _)) = line.split_once('.') else { continue };
        let private = line.ends_with(", private");
        match all.iter_mut().find(|o| o.id == id) {
            Some(known) => known.private |= private,
            None => all.extend(program(id).map(|(installed, name)| Offered { id, name, installed, private })),
        }
    }
    all
}

fn program(id: &str) -> Option<(&'static str, &'static str)> {
    PROGRAMS.lines().filter(|l| !l.starts_with('#')).chain([FILES]).find_map(|l| {
        let cells: Vec<_> = l.split('|').map(str::trim).collect();
        // What stays out of the Start menu, such as the dock, is known by what Windows calls it.
        let name = if cells.last() == Some(&"-") { cells.get(2)?.trim_start_matches("{} ") } else { *cells.last()? };
        (cells.len() == 5 && cells[0] == id).then_some((cells[1], name))
    })
}

impl Offered {
    pub fn file(&self) -> Option<PathBuf> {
        let built = if self.id == "files" { "suitefiles" } else { self.id };
        crate::found([&self.installed.replace("{}", crate::SUITE), &format!("{built}.exe")])
    }
}

/// The file of a program of the suite, when it is installed beside this one. `id` is its name in `programs.txt`.
pub fn file_of(id: &str) -> Option<PathBuf> {
    crate::found([&program(id)?.0.replace("{}", crate::SUITE), &format!("{id}.exe")])
}

/// The program that agents start.
pub fn agent() -> Option<PathBuf> {
    file_of("agent")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_program_with_commands_is_offered_and_the_closed_one_is_not() {
        let all = offered();
        assert!(all.iter().any(|o| o.id == "notes" && o.private) && all.iter().any(|o| o.id == "clock" && !o.private));
        assert!(all.iter().all(|o| o.id != "setup" && !o.name.is_empty()));
        for line in COMMANDS.lines().filter(|l| !l.starts_with('#') && !l.ends_with(" closed")) {
            assert!(all.iter().any(|o| line.starts_with(&format!("{}.", o.id))), "{line}");
        }
        assert!(program("agent").is_some());
    }
}
