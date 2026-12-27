//! The languages, which the setup has inside: it speaks before there is a folder to read them from, and writes that folder.

use std::{collections::BTreeMap, path::Path, sync::LazyLock};

use anyhow::Result;

/// The tag of each language and its file. `build.rs` packs them.
static ALL: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let list = zstd::decode_all(&include_bytes!(concat!(env!("OUT_DIR"), "/words.zst"))[..]).expect("packed by build.rs");
    serde_json::from_slice(&list).expect("packed by build.rs")
});

pub fn speak() {
    lang::from(ALL.keys().cloned().collect(), |code| ALL.get(code).cloned());
}

/// Files that are the same stay, and those of languages that are no longer there go.
pub fn put(root: &Path) -> Result<()> {
    let dir = root.join("lang");
    std::fs::create_dir_all(&dir)?;
    for old in std::fs::read_dir(&dir)?.flatten().map(|f| f.path()) {
        if old.file_stem().and_then(|n| n.to_str()).is_some_and(|n| !ALL.contains_key(n)) && old.extension().is_some_and(|e| e == "json") {
            let _ = std::fs::remove_file(old);
        }
    }
    for (code, text) in ALL.iter() {
        let file = dir.join(format!("{code}.json"));
        if std::fs::read_to_string(&file).ok().as_ref() != Some(text) {
            apps::write_whole(&file, text)?;
        }
    }
    Ok(())
}

pub fn leave(root: &Path) {
    let dir = root.join("lang");
    for code in ALL.keys() {
        let _ = std::fs::remove_file(dir.join(format!("{code}.json")));
    }
    let _ = std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_languages_are_put_and_taken() {
        let root = std::env::temp_dir().join(format!("suite-words-{}", std::process::id()));
        super::put(&root).unwrap();
        std::fs::write(root.join("lang/xx.json"), "{}").unwrap();
        super::put(&root).unwrap();
        assert!(root.join("lang/en.json").is_file() && !root.join("lang/xx.json").exists());
        super::leave(&root);
        assert!(!root.join("lang").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
