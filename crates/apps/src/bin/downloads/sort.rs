//! What a download is, guessed from what is known of it, and the folder that the user gave to each kind.

use std::{collections::BTreeMap, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize};

use crate::find::Kind;

/// The categories that are always there: how each is written down, and its name.
pub const ALL: [(&str, &str); 9] = [
    ("video", m!("Vídeos")), ("series", m!("Séries")), ("music", m!("Músicas")), ("image", m!("Imagens")), ("document", m!("Documentos")), ("book", m!("Livros")),
    ("program", m!("Programas")), ("game", m!("Jogos")), ("other", m!("Outros")),
];

/// One of the user's own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sorts {
    /// Those without one go to the usual folder.
    pub folders: BTreeMap<String, PathBuf>,
    pub own: Vec<Own>,
}

impl Sorts {
    /// Every category with its name, the user's own first.
    pub fn all(&self) -> Vec<(String, String)> {
        self.own.iter().map(|o| (o.id.clone(), o.name.clone())).chain(ALL.map(|(id, name)| (id.to_owned(), lang::say(name).to_owned()))).collect()
    }

    pub fn name(&self, id: &str) -> Option<String> {
        self.all().into_iter().find(|a| a.0 == id).map(|a| a.1)
    }

    pub fn folder(&self, id: &str) -> Option<&PathBuf> {
        self.folders.get(id).filter(|f| !f.as_os_str().is_empty())
    }

    /// Adds one of the user's own, with a folder in `usual`. `None` when its name is taken.
    pub fn add(&mut self, name: &str, usual: &Path) -> Option<String> {
        let name = name.trim();
        if name.is_empty() || self.all().iter().any(|a| a.1.to_lowercase() == name.to_lowercase()) {
            return None;
        }
        // Never the one of a category that is gone: a download may still name it.
        let id = format!("own{}", jiff::Timestamp::now().as_nanosecond());
        self.folders.insert(id.clone(), usual.join(crate::link::safe_name(name)));
        self.own.push(Own { id: id.clone(), name: name.to_owned() });
        Some(id)
    }

    pub fn forget(&mut self, id: &str) {
        self.own.retain(|o| o.id != id);
        self.folders.remove(id);
    }

    /// A folder in `usual` for each that has none.
    pub fn each(&mut self, usual: &Path) {
        for (id, name) in self.all() {
            if self.folder(&id).is_none() && id != "other" {
                self.folders.insert(id, usual.join(crate::link::safe_name(&name)));
            }
        }
    }
}

/// Where the thread of a direct download puts a file, once the server told its name.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub usual: PathBuf,
    pub sorts: Sorts,
}

impl Places {
    /// `chosen` is empty when the user left it to us.
    pub fn of(&self, name: &str, chosen: &str) -> (String, PathBuf) {
        let id = if chosen.is_empty() { of_files(name, &[(name.to_owned(), 1)]).to_owned() } else { chosen.to_owned() };
        let folder = self.sorts.folder(&id).unwrap_or(&self.usual).clone();
        (id, folder)
    }
}

fn of_ending(name: &str) -> &'static str {
    let ending = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ending.as_str() {
        "mkv" | "mp4" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "m2ts" | "ts" | "flv" | "ogv" | "vob" | "3gp" => "video",
        "mp3" | "flac" | "ogg" | "opus" | "m4a" | "m4b" | "wav" | "aac" | "wma" | "ape" | "aiff" | "mid" => "music",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "heic" | "avif" | "psd" | "raw" | "cr2" | "nef" | "dng" => "image",
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "odp" => "document",
        "epub" | "mobi" | "azw" | "azw3" | "fb2" | "cbz" | "cbr" | "cb7" | "djvu" => "book",
        "exe" | "msi" | "msix" | "msixbundle" | "appx" | "iso" | "img" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "flatpak" | "apk" | "jar" => "program",
        _ => "other",
    }
}

/// Whether a name says it is an episode or a season: S01E02, 1x02, S03, "season 2", "2ª temporada".
fn is_series(name: &str) -> bool {
    let name = name.to_lowercase();
    let mut words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).peekable();
    let number = |t: &str, from: usize, to: usize| (from..=to).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
    let mut last = "";
    while let Some(w) = words.next() {
        let of_season = w.strip_prefix('s').is_some_and(|rest| match rest.split_once('e') {
            Some((season, episode)) => number(season, 1, 2) && number(&episode.replace('e', ""), 1, 6),
            None => number(rest, 2, 2),
        });
        let crossed = w.split_once('x').is_some_and(|(season, episode)| number(season, 1, 2) && number(episode, 2, 3));
        let numbered = |t: &str| t.bytes().next().is_some_and(|b| b.is_ascii_digit());
        let told = matches!(w, "season" | "seasons" | "temporada" | "temporadas" | "saison" | "staffel") && (numbered(last) || words.peek().is_some_and(|n| numbered(n)));
        if of_season || crossed || told {
            return true;
        }
        last = w;
    }
    false
}

/// From the category the source gave. `None` leaves it to the files.
pub fn of_kind(kind: Kind, title: &str) -> Option<&'static str> {
    Some(match kind {
        Kind::Video if is_series(title) => "series",
        Kind::Video => "video",
        Kind::Music => "music",
        Kind::Program => "program",
        Kind::Game => "game",
        Kind::Book => "book",
        Kind::Other => return None,
    })
}

/// From the kind of file that takes up the most room.
pub fn of_files(name: &str, files: &[(String, u64)]) -> &'static str {
    let mut room = BTreeMap::<&str, u64>::new();
    for (file, size) in files {
        *room.entry(of_ending(file)).or_default() += size.max(&1);
    }
    match room.into_iter().max_by_key(|r| r.1).map_or("other", |r| r.0) {
        "video" if is_series(name) || files.iter().filter(|f| of_ending(&f.0) == "video" && is_series(&f.0)).count() > 0 => "series",
        kind => kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_is_shows_in_its_files_and_name() {
        let of = |name: &str, files: &[(&str, u64)]| of_files(name, &files.iter().map(|(f, s)| ((*f).to_owned(), *s)).collect::<Vec<_>>());
        assert_eq!(of("Sintel", &[("Sintel/Sintel.mkv", 900), ("Sintel/capa.jpg", 2), ("Sintel/leia.txt", 1)]), "video");
        assert_eq!(of("Album", &[("a/01.FLAC", 30), ("a/02.flac", 30), ("a/clipe.mp4", 40)]), "music");
        assert_eq!(of("Mostra", &[("Mostra/Mostra.1x02.mkv", 9)]), "series");
        assert_eq!(of("debian.iso", &[("debian.iso", 0)]), "program");
        assert_eq!(of("nada", &[]), "other");
        for yes in ["Show.S01E02.1080p", "Show s2e10e11", "Show 3x07", "Show S03 Complete", "Show Season 2", "Mostra 2ª Temporada", "Show Staffel 1"] {
            assert!(is_series(yes), "{yes}");
        }
        for no in ["Filme 1920x1080", "Sintel 2010 H264", "A última temporada", "Open Season", "Samsung S23e", "Ls 16x9", "sete", ""] {
            assert!(!is_series(no), "{no}");
        }
        assert_eq!((of_kind(Kind::Video, "Show S01E01"), of_kind(Kind::Game, "S01E01"), of_kind(Kind::Other, "x")), (Some("series"), Some("game"), None));
    }

    #[test]
    fn a_folder_is_only_another_one_when_the_user_gave_it() {
        let usual = Path::new("baixados");
        let mut p = Places { usual: usual.into(), ..Places::default() };
        assert_eq!(p.of("a.mp3", ""), ("music".into(), usual.into()));
        p.sorts.folders.insert("music".into(), "sons".into());
        assert_eq!(p.of("a.mp3", ""), ("music".into(), "sons".into()));
        assert_eq!(p.of("a.mp3", "video"), ("video".into(), usual.into()));

        let id = p.sorts.add(" Aulas: física ", usual).unwrap();
        assert_eq!(p.sorts.name(&id).as_deref(), Some("Aulas: física"));
        let folder = p.sorts.folder(&id).unwrap().clone();
        assert_eq!(folder.parent(), Some(usual), "one folder in the usual one: {}", folder.display());
        assert!(p.sorts.add("aulas: FÍSICA", usual).is_none() && p.sorts.add("  ", usual).is_none() && p.sorts.add("..", usual).is_some_and(|id| p.sorts.folder(&id).unwrap().parent() == Some(usual)));
        p.sorts.each(usual);
        assert_eq!(p.sorts.folder("music").unwrap(), Path::new("sons"));
        assert_eq!(p.sorts.folder("video").unwrap().parent(), Some(usual));
        assert!(p.sorts.folder("other").is_none());
        p.sorts.forget(&id);
        assert_eq!(p.of("a.mp3", &id).1, usual, "one that is gone");
    }
}
