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

/// Replace a file in one step, so that a crash leaves the old text or the new one and never half of it.
pub fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut part = path.as_os_str().to_owned();
    // Two of our programs may write the same file.
    part.push(format!(".{}.part", std::process::id()));
    let part = PathBuf::from(part);
    {
        use io::Write;
        let mut file = fs::File::create(&part)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&part, path).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}
