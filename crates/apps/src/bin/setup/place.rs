//! Where everything goes. `SETUP_SANDBOX` names a folder that takes the place of Windows for a test: the programs, the Start menu and
//! a branch of the registry of its own. Nothing of Windows is changed then, and the apps of Windows only seem to go.

use std::{path::{Path, PathBuf}, sync::OnceLock};

use anyhow::{Context, Result};

pub fn sandbox() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| std::env::var_os("SETUP_SANDBOX").filter(|d| !d.is_empty()).map(PathBuf::from)).as_deref()
}

/// The name of a key of this user's registry.
pub fn key(name: &str) -> String {
    match sandbox() {
        // (one for each folder, so that one test does not find what another left)
        Some(dir) => format!(r"Software\{}-setup-test\{}\{name}", apps::SUITE, dir.file_name().unwrap_or_default().to_string_lossy()),
        None => name.into(),
    }
}

pub fn start_folder() -> Result<PathBuf> {
    if let Some(dir) = sandbox() {
        return Ok(dir.join("Start"));
    }
    Ok(dirs::config_dir().context("no folder for the Start menu")?.join(r"Microsoft\Windows\Start Menu\Programs").join(apps::SUITE))
}

/// Where the suite is, or will be.
pub fn root() -> PathBuf {
    if let Some(dir) = sandbox() {
        return dir.join(apps::SUITE);
    }
    let here = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_owned()));
    if let Some(dir) = here.filter(|d| d.join(".portable").is_file() && d.join("current").is_dir()) {
        return dir;
    }
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("Programs").join(apps::SUITE)
}
