//! What is still to be built, one module each: `docs/shell-roadmap.md` tells what for. A part declares its actions, draws its
//! interface and calls what `rf-win` already has. Where that is missing it says so on screen: nothing here invents data.
//!
//! `cargo run -p parts` lists them all; `cargo run -p parts -- clips` opens one. A panel that is ready goes to the dock, and an app
//! gets a program in `crates/apps`.

pub mod desktop;
pub mod shell;
pub mod windows;

use suite::Entry;

macro_rules! parts {
    ($($part:path),* $(,)?) => { pub const ALL: &[Entry] = &[$(Entry::of::<$part>()),*]; };
}

parts![
    shell::search::Search,
    shell::start::Start,
    shell::clips::Clips,
    shell::jumps::Jumps,
    shell::inputs::Inputs,
    shell::bar::Bar,
    windows::shortcuts::Shortcuts,
    windows::desktops::Overview,
    windows::shot::Shot,
    windows::record::Record,
    windows::emoji::Emoji,
    windows::displays::Displays,
    windows::commands::Commands,
    desktop::icons::Icons,
    desktop::session::Session,
    desktop::autoplay::AutoPlay,
];

pub fn find(id: &str) -> Option<&'static Entry> {
    ALL.iter().find(|e| e.info.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Rows that are work behind other parts and have no interface of their own.
    const NO_SCREEN: &[&str] = &["0.1", "0.2", "0.5", "5.2", "5.5", "5.6", "5.7", "5.9"];

    #[test]
    fn each_part_declares_what_it_does() {
        let mut ids = HashSet::new();
        for part in ALL {
            assert!(ids.insert(part.info.id), "{} twice", part.info.id);
            assert!(!part.info.step.is_empty() && !part.info.base.is_empty(), "{} has no plan", part.info.id);
            (part.check)().unwrap_or_else(|e| panic!("{}: {e}", part.info.id));
        }
    }

    #[test]
    fn every_open_row_of_the_roadmap_has_a_part() {
        let here: HashSet<&str> = ALL.iter().flat_map(|e| e.info.step.split(' ')).chain(NO_SCREEN.iter().copied()).collect();
        let rows = include_str!("../../../docs/shell-roadmap.md").lines().filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let number = *cells.get(1)?;
            (number.contains('.') && number.starts_with(|c: char| c.is_ascii_digit())).then(|| (number, cells.contains(&"Done")))
        });
        let mut all = HashSet::new();
        for (number, done) in rows {
            all.insert(number);
            assert!(done || here.contains(number), "{number} has no part");
        }
        assert!(all.len() > 60, "the roadmap was not read");
        for number in here {
            assert!(all.contains(number), "{number} is not in the roadmap");
        }
    }
}
