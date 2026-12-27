//! The list the torrent engine keeps, read and changed while the engine is off.

use std::{collections::BTreeMap, fs, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize};

/// The engine's own list, and ours of those it is given again by hand.
const ITS: &str = "session.json";
const ASIDE: &str = "aside.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub info_hash: String,
    pub trackers: Vec<String>,
    pub output_folder: PathBuf,
    pub only_files: Option<Vec<usize>>,
    pub is_paused: bool,
}

pub type All = BTreeMap<usize, Saved>;

#[derive(Default, Serialize, Deserialize)]
struct List {
    torrents: All,
}

fn read(state: &Path, name: &str) -> Option<All> {
    let text = match fs::read(state.join(name)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(All::new()),
        read => read.inspect_err(|e| eprintln!("{name}: {e}")).ok()?,
    };
    serde_json::from_slice::<List>(&text).inspect_err(|e| eprintln!("{name}: {e}")).ok().map(|l| l.torrents)
}

fn write(state: &Path, name: &str, torrents: All) -> std::io::Result<()> {
    kit::files::write_whole(&state.join(name), &serde_json::to_string(&List { torrents }).map_err(std::io::Error::other)?)
}

/// What the engine will start with. What an earlier start did not give back to it is in there again.
pub fn list(state: &Path) -> All {
    // A list that is not understood stays as it is.
    let Some(mut all) = read(state, ITS) else { return All::new() };
    let aside = read(state, ASIDE).unwrap_or_default();
    if aside.is_empty() {
        return all;
    }
    for (id, one) in aside {
        if !all.values().any(|t| t.info_hash == one.info_hash) {
            let id = if all.contains_key(&id) { all.keys().max().map_or(0, |m| m + 1) } else { id };
            all.insert(id, one);
        }
    }
    if let Err(e) = write(state, ITS, all.clone()) {
        eprintln!("the list of torrents: {e}");
    }
    all
}

/// Takes some out of the engine's list, for us to give them to it. They are written down before they go.
pub fn put_aside(state: &Path, all: &All, which: &All) -> std::io::Result<()> {
    if which.is_empty() {
        return back(state, All::new());
    }
    write(state, ASIDE, which.clone())?;
    write(state, ITS, all.iter().filter(|(id, _)| !which.contains_key(id)).map(|(id, t)| (*id, t.clone())).collect())
}

/// The engine has them again, all but `left`.
pub fn back(state: &Path, left: All) -> std::io::Result<()> {
    if left.is_empty() && !state.join(ASIDE).exists() { Ok(()) } else { write(state, ASIDE, left) }
}

pub fn torrent(state: &Path, hash: &str) -> std::io::Result<Vec<u8>> {
    fs::read(state.join(format!("{hash}.torrent")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_lost_between_the_two_lists() {
        let state = std::env::temp_dir().join(format!("lioz-saved-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        fs::create_dir_all(&state).unwrap();
        assert!(list(&state).is_empty());
        let one = |hash: &str| Saved { info_hash: hash.into(), trackers: vec![], output_folder: "x".into(), only_files: None, is_paused: false };
        let all = All::from([(0, one("a")), (2, one("b"))]);
        write(&state, ITS, all.clone()).unwrap();
        put_aside(&state, &all, &All::from([(2, one("b"))])).unwrap();
        assert_eq!(read(&state, ITS).unwrap().len(), 1);
        // It ended there, and starts again.
        assert_eq!(list(&state), all);
        // Another took the number meanwhile.
        write(&state, ITS, All::from([(2, one("c"))])).unwrap();
        assert_eq!(list(&state), All::from([(2, one("c")), (3, one("b"))]));
        back(&state, All::new()).unwrap();
        write(&state, ITS, All::from([(2, one("c"))])).unwrap();
        assert_eq!(list(&state).len(), 1);
        fs::write(state.join(ITS), "{").unwrap();
        assert!(list(&state).is_empty() && fs::read(state.join(ITS)).unwrap() == b"{");
        fs::remove_dir_all(&state).unwrap();
    }
}
