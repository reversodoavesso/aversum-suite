//! Texts that were not saved yet, kept from one run to the next. Each window has a file of its own and holds a lock beside it, which
//! goes away with the window however it ends: a file with no lock is waiting for somebody to take it.

use std::{
    fs, io,

    path::{Path, PathBuf},
    sync::{Mutex, PoisonError, atomic::{AtomicU64, Ordering}},
};

use apps::text_file::Encoding;
use serde::{Deserialize, Serialize};
use system::held::{Held, hold};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// The file it changes, none for a new text.
    #[serde(default, with = "any_path")]
    pub path: Option<PathBuf>,
    pub name: String,
    pub text: String,
    pub encoding: Encoding,
    pub crlf: bool,
}

/// A path as text, and one that is not Unicode as the numbers of its name: serde refuses it, and all the drafts with it.
mod any_path {
    use std::{ffi::OsString, path::{Path, PathBuf}};

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Kept {
        Text(String),
        Units(Vec<u16>),
    }

    #[cfg(windows)]
    fn units(path: &Path) -> Vec<u16> {
        std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).collect()
    }

    #[cfg(windows)]
    fn name(units: Vec<u16>) -> OsString {
        std::os::windows::ffi::OsStringExt::from_wide(&units)
    }

    #[cfg(unix)]
    fn units(path: &Path) -> Vec<u16> {
        std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).iter().map(|b| u16::from(*b)).collect()
    }

    #[cfg(unix)]
    fn name(units: Vec<u16>) -> OsString {
        std::os::unix::ffi::OsStringExt::from_vec(units.into_iter().map(|u| u as u8).collect())
    }

    pub fn serialize<S: Serializer>(path: &Option<PathBuf>, to: S) -> Result<S::Ok, S::Error> {
        path.as_ref().map(|p| p.to_str().map_or_else(|| Kept::Units(units(p)), |t| Kept::Text(t.into()))).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<Kept>::deserialize(from)?.map(|kept| match kept {
            Kept::Text(text) => text.into(),
            Kept::Units(units) => name(units).into(),
        }))
    }

    /// A name that is not Unicode, for tests.
    #[cfg(test)]
    pub fn odd() -> PathBuf {
        name(vec![0x6E, if cfg!(windows) { 0xD800 } else { 0xE3 }, 0x6F]).into()
    }
}

pub struct Drafts {
    file: PathBuf,
    _lock: Held,
    turns: AtomicU64,
    /// The turn that was written last.
    wrote: Mutex<u64>,
}


impl Drafts {
    fn take(file: PathBuf) -> io::Result<Self> {
        let _lock = hold(&file.with_extension("lock"), true)?;
        Ok(Self { file, _lock, turns: AtomicU64::new(1), wrote: Mutex::new(0) })
    }

    /// A new file of drafts, with what the windows that are gone left.
    pub fn open(dir: &Path) -> io::Result<(Self, Vec<Draft>)> {
        fs::create_dir_all(dir)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let mine = Self::take(dir.join(format!("{now}-{}.json", std::process::id())))?;
        let mut files: Vec<PathBuf> = fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        files.sort();
        let (mut all, mut taken) = (Vec::new(), Vec::new());
        for file in files {
            let Ok(other) = Self::take(file) else { continue };
            // One that cannot be read stays where it is.
            let Some(left) = fs::read_to_string(&other.file).ok().and_then(|t| serde_json::from_str::<Vec<Draft>>(&t).ok()) else { continue };
            all.extend(left);
            taken.push(other);
        }
        // Written here before they are gone from there.
        mine.keep(mine.turn(), &all)?;
        for other in taken {
            fs::remove_file(&other.file)?;
        }
        Ok((mine, all))
    }

    pub fn turn(&self) -> u64 {
        self.turns.fetch_add(1, Ordering::Relaxed)
    }

    /// `turn` is taken together with the texts: one that comes late is not written over a newer one.
    pub fn keep(&self, turn: u64, all: &[Draft]) -> io::Result<()> {
        let mut wrote = self.wrote.lock().unwrap_or_else(PoisonError::into_inner);
        if turn < *wrote {
            return Ok(());
        }
        *wrote = turn;
        if all.is_empty() {
            return match fs::remove_file(&self.file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        apps::write_whole(&self.file, &serde_json::to_string(all)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_path_is_kept() {
        let draft = |path: Option<PathBuf>| Draft { path, name: "a".into(), text: "olá".into(), encoding: Encoding::Utf8, crlf: false };
        let odd = any_path::odd();
        assert!(odd.to_str().is_none());
        let all = [draft(Some(odd)), draft(Some("ação.txt".into())), draft(None)];
        let text = serde_json::to_string(&all).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Draft>>(&text).unwrap(), all);
        // As earlier versions wrote them.
        let before = r#"[{"path":"ação.txt","name":"a","text":"olá","encoding":"Utf8","crlf":false},{"path":null,"name":"a","text":"olá","encoding":"Utf8","crlf":false}]"#;
        assert_eq!(serde_json::from_str::<Vec<Draft>>(before).unwrap(), all[1..]);
        assert_eq!(serde_json::to_string(&all[1..]).unwrap(), before);
    }

    #[test]
    fn what_a_window_left_goes_to_the_next_one_only() {
        let dir = std::env::temp_dir().join(format!("editor-drafts-{}", std::process::id()));
        let draft = |name: &str| Draft { path: None, name: name.into(), text: "olá".into(), encoding: Encoding::Utf8, crlf: true };
        let (first, none) = Drafts::open(&dir).unwrap();
        assert!(none.is_empty());
        first.keep(first.turn(), &[draft("a")]).unwrap();
        first.keep(0, &[]).unwrap();
        // While the first window is there, its texts are its own.
        let (second, none) = Drafts::open(&dir).unwrap();
        assert!(none.is_empty());
        second.keep(second.turn(), &[draft("b")]).unwrap();
        drop(first);
        drop(second);
        let (third, left) = Drafts::open(&dir).unwrap();
        assert_eq!(left.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        third.keep(third.turn(), &[]).unwrap();
        drop(third);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "nothing is left behind");
        fs::remove_dir(&dir).unwrap();
    }
}
