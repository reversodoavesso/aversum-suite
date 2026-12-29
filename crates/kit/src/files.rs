//! The suite's folder, and files that are replaced whole.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The suite's name, in folder names. `scripts/brand.ps1` changes it.
pub const SUITE: &str = "Aversum";

/// The folder for settings and state. `SUITE_DATA_DIR` names another one, for tests.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SUITE_DATA_DIR").filter(|d| !d.is_empty()) {
        return dir.into();
    }
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join(SUITE)
}

/// What a JSON file of ours holds. `None` when there is none yet or it cannot be read. A damaged one is put aside as `name.json.damaged`, so
/// that the next save does not take the only copy away.
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    let why = match serde_json::from_slice(&bytes) {
        Ok(it) => return Some(it),
        Err(e) => e,
    };
    let mut aside = path.as_os_str().to_owned();
    aside.push(".damaged");
    eprintln!("{} is damaged and was put aside: {why}", path.display());
    if let Err(e) = fs::rename(path, &aside) {
        eprintln!("{} stays where it is: {e}", path.display());
    }
    None
}

/// The file a symbolic link leads to, there or not: replacing the link would cut it off from it.
#[cfg(unix)]
fn target(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    // As many as the system follows.
    for _ in 0..40 {
        let Ok(to) = fs::read_link(&at) else { break };
        at = at.parent().unwrap_or(Path::new("")).join(to);
    }
    at
}

#[cfg(not(unix))]
fn target(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// The part file, for the same eyes as the file it takes the place of, before anything is in it.
#[cfg(unix)]
fn create(part: &Path, path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
    let old = match fs::metadata(path) {
        Ok(old) => old,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return fs::File::create(part),
        Err(e) => return Err(e),
    };
    // One that a crash left would keep its own permissions.
    let _ = fs::remove_file(part);
    let file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(part)?;
    let group = fchown(&file, Some(old.uid()), Some(old.gid())).or_else(|_| fchown(&file, None, Some(old.gid()))).is_ok();
    let mode = old.mode() & 0o777;
    // Another group gets no more than everybody does.
    let mode = if group { mode } else { mode & (0o707 | (mode & 0o007) << 3) };
    // A disk without permissions refuses this, and has nothing to keep.
    if let Err(e) = file.set_permissions(fs::Permissions::from_mode(mode)) {
        eprintln!("{} lost its permissions: {e}", path.display());
    }
    Ok(file)
}

#[cfg(not(unix))]
fn create(part: &Path, _: &Path) -> io::Result<fs::File> {
    fs::File::create(part)
}

/// Replace a file in one step, so that a crash leaves the old text or the new one and never half of it. On Unix the new one keeps the
/// permissions, and a symbolic link stays one.
pub fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    let path = target(path);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut part = path.as_os_str().to_owned();
    // Two of our programs may write the same file.
    part.push(format!(".{}.part", std::process::id()));
    let part = PathBuf::from(part);
    {
        use io::Write;
        let mut file = create(&part, &path)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&part, &path).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("suite-files-{}", std::process::id()));
        let file = dir.join("a.json");
        write_whole(&file, "[1, 2]").unwrap();
        assert_eq!(read_json::<Vec<u8>>(&file), Some(vec![1, 2]));
        write_whole(&file, "[1, ").unwrap();
        assert_eq!(read_json::<Vec<u8>>(&file), None);
        assert!(!file.exists());
        assert_eq!(fs::read_to_string(dir.join("a.json.damaged")).unwrap(), "[1, ");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_keeps_its_permissions_and_a_link_its_file() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("suite-files-kept-{}", std::process::id()));
        fs::create_dir_all(dir.join("far")).unwrap();
        let (file, link) = (dir.join("far/a.txt"), dir.join("a.txt"));
        symlink("far/a.txt", &link).unwrap();
        // It leads to a file that is not there yet.
        write_whole(&link, "um").unwrap();
        for mode in [0o600, 0o640, 0o755] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            write_whole(&link, &format!("{mode}")).unwrap();
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, mode);
            assert_eq!(fs::read_to_string(&file).unwrap(), format!("{mode}"));
        }
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_dir(dir.join("far")).unwrap().count(), 1, "no part is left behind");
        fs::remove_dir_all(dir).unwrap();
    }
}
