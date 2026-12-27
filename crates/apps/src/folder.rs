//! The files beside the one that is open, for the arrows that go to the next.

use std::path::{Path, PathBuf};

/// "Foto 2" before "Foto 10".
pub fn natural(name: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let digits = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
        let (text, tail) = rest.split_at(digits);
        let end = tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len());
        let (number, tail) = tail.split_at(end);
        out.push((crate::fold(text), number.parse().unwrap_or(u64::MAX)));
        rest = tail;
    }
    out
}

/// The files of a kind in the folder of `path`, by name, with `path` among them. Reads the disk.
pub fn beside(path: &Path, kind: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = path
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p == path || kind(p))
        .collect();
    if !list.iter().any(|p| p == path) {
        list.push(path.to_path_buf());
    }
    list.sort_by_cached_key(|p| natural(&p.file_name().unwrap_or_default().to_string_lossy()));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_names_count_as_numbers() {
        let mut names = ["Foto 10.png", "foto 2.png", "Álbum.png", "Foto 1.png"];
        names.sort_by_key(|n| natural(n));
        assert_eq!(names, ["Álbum.png", "Foto 1.png", "foto 2.png", "Foto 10.png"]);
    }

    #[test]
    fn a_folder_lists_its_kind_and_the_open_file() {
        let dir = std::env::temp_dir().join(format!("folder-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["b.PNG", "a.jpg", "c.txt", "d.odd"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let picture = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png") || e == "jpg");
        assert_eq!(beside(&dir.join("d.odd"), picture), [dir.join("a.jpg"), dir.join("b.PNG"), dir.join("d.odd")]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
