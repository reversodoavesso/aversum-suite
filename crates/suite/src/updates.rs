//! Shared update status, GitHub URL normalization, and background check helpers for every app of the suite.
//!
//! Reads `updates.json` written by the dock and Agorel Central, compares against the version embedded in `setup.exe`
//! on disk, and tells any app whether a newer version is available or already installed waiting for a restart.
//! Never talks to the network itself: that stays inside `setup.exe` and `apps::updates`.

use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{OnceLock, atomic::{AtomicBool, Ordering as AtomicOrdering}},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;

/// `setup.exe` check-update interval triggered opportunistically when any app opens (6 hours).
const CHECK_INTERVAL: u64 = 6 * 3600;

/// Subset of `apps::updates::Choice` persisted in `updates.json`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct State {
    pub from: Option<String>,
    pub quiet: bool,
    pub auto: bool,
    pub read: u64,
    pub told: String,
    pub available: String,
    pub available_notes: String,
    pub release_url: String,
}

impl State {
    pub fn file() -> PathBuf {
        kit::files::data_dir().join("updates.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
}

/// What a running app shows in its header or panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub version: String,
    pub notes: String,
    pub release_url: String,
    /// True when `setup.exe` on disk is already newer than the version that was there when this app started.
    pub ready: bool,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// How a version stands to another. `None` when one of them is not a `major.minor.patch` version.
pub fn compare(a: &str, b: &str) -> Option<Ordering> {
    Some(numbers(a)?.cmp(&numbers(b)?))
}

pub fn is_newer(a: &str, than: &str) -> bool {
    compare(a, than) == Some(Ordering::Greater)
}

/// The version number that `build.rs` embeds in a Windows executable (`VS_FIXEDFILEINFO`).
/// Reads the last marker in the file, matching `apps::updates::installed`.
pub fn version_in(program: &[u8]) -> Option<String> {
    const MARK: [u8; 8] = [0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0];
    let at = program.windows(MARK.len()).rposition(|w| w == MARK)?;
    let two = |from: usize| Some(u16::from_le_bytes(program.get(at + from..at + from + 2)?.try_into().ok()?));
    Some(format!("{}.{}.{}", two(10)?, two(8)?, two(14)?))
}

/// The suite's install root beside this executable (handles both `<root>\<app>.exe` and `<root>\current\<app>.exe`).
pub fn suite_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    if parent.join("setup.exe").is_file() {
        return Some(parent.to_path_buf());
    }
    let grand = parent.parent()?;
    if grand.join("setup.exe").is_file() {
        return Some(grand.to_path_buf());
    }
    None
}

/// The version embedded in `setup.exe` inside `root`.
pub fn installed_in(root: &Path) -> Option<String> {
    version_in(&std::fs::read(root.join("setup.exe")).ok()?)
}

/// The version of the suite currently on disk.
pub fn installed_version() -> Option<String> {
    installed_in(&suite_root()?)
}

/// The version of the suite captured the first time this process asked (usually on startup).
pub fn started_version() -> Option<&'static str> {
    static STARTED: OnceLock<Option<String>> = OnceLock::new();
    STARTED.get_or_init(installed_version).as_deref()
}

/// Parses `https://github.com/<owner>/<repo>` into `(owner, repo, rest)`.
fn github_parts(raw: &str) -> Option<(&str, &str, &str)> {
    let rest = raw.trim().strip_prefix("https://github.com/")?;
    let (owner, after_owner) = rest.split_once('/')?;
    if owner.is_empty() {
        return None;
    }
    let (repo_raw, tail) = match after_owner.split_once('/') {
        Some((r, t)) => (r, t.trim_matches('/')),
        None => (after_owner, ""),
    };
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    if repo.is_empty() {
        return None;
    }
    Some((owner, repo, tail))
}

/// Normalizes an `https://` release source URL into a download directory ending with `/`.
///
/// Accepts GitHub repository links (`https://github.com/owner/repo`), `.../releases`, `.../releases/latest`,
/// `.../releases/tag/<tag>`, `.../releases/download/<tag>`, and plain HTTPS folder URLs.
pub fn normalize_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("https://") {
        return None;
    }
    if let Some((owner, repo, tail)) = github_parts(trimmed) {
        let base = format!("https://github.com/{owner}/{repo}");
        if tail.is_empty() || tail == "releases" || tail == "releases/latest" || tail == "releases/latest/download" {
            return Some(format!("{base}/releases/latest/download/"));
        }
        if let Some(tag) = tail.strip_prefix("releases/tag/").or_else(|| tail.strip_prefix("releases/download/")) {
            let tag = tag.split('/').next().unwrap_or("");
            if !tag.is_empty() {
                return Some(format!("{base}/releases/download/{tag}/"));
            }
        }
    }
    Some(format!("{}/", trimmed.trim_end_matches('/')))
}

/// Builds the GitHub Release page URL corresponding to an update source address.
pub fn release_page_url(address: &str, version: Option<&str>) -> Option<String> {
    let (owner, repo, _) = github_parts(address)?;
    let base = format!("https://github.com/{owner}/{repo}/releases");
    match version.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => {
            let tag = if v.starts_with('v') { v.to_owned() } else { format!("v{v}") };
            Some(format!("{base}/tag/{tag}"))
        }
        None => Some(format!("{base}/latest")),
    }
}

/// Computes the notice to show right now. Runs disk I/O — call on a background executor/thread.
pub fn current_notice(started_version: Option<&str>) -> Option<Notice> {
    let on_disk = installed_version();
    let state = State::load();
    if let (Some(started), Some(disk)) = (started_version, on_disk.as_deref())
        && is_newer(disk, started)
    {
        let release_url = if !state.release_url.is_empty() && state.available == disk {
            state.release_url
        } else {
            state.from.as_deref().and_then(|u| release_page_url(u, Some(disk))).unwrap_or_default()
        };
        return Some(Notice { version: disk.to_owned(), notes: String::new(), release_url, ready: true });
    }
    let here = on_disk.as_deref()?;
    if !state.available.is_empty() && is_newer(&state.available, here) {
        return Some(Notice {
            version: state.available,
            notes: state.available_notes,
            release_url: state.release_url,
            ready: false,
        });
    }
    None
}

/// Shared UI labels referenced from `rf-app` via `lang::say` so `crates/lang/tests/words.rs` tracks them in every locale.
pub fn file_manager_labels() -> (&'static str, &'static str) {
    (t!("Atualização disponível — abrir Agorel Central"), t!("Reiniciar para concluir a atualização"))
}

fn setup_command(args: &[&str], hidden: bool) -> Option<Command> {
    let exe = suite_root()?.join("setup.exe");
    let mut cmd = Command::new(exe);
    cmd.args(args);
    if hidden {
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
    }
    Some(cmd)
}

/// Starts a silent `setup.exe check-update` at most once per process when the cache is older than 6 hours.
/// Runs disk I/O — call on a background executor/thread.
pub fn trigger_background_check() {
    static TRIED: AtomicBool = AtomicBool::new(false);
    if TRIED.swap(true, AtomicOrdering::Relaxed) {
        return;
    }
    let state = State::load();
    if state.quiet {
        return;
    }
    let time = now();
    if (state.read..state.read.saturating_add(CHECK_INTERVAL)).contains(&time) {
        return;
    }
    if let Some(mut cmd) = setup_command(&["check-update"], true) {
        let _ = cmd.spawn();
    }
}

/// Opens Agorel Central on the Updates tab. When `apply` is true, starts applying the update automatically.
pub fn open_updates(apply: bool) {
    let args: &[&str] = if apply { &["updates", "--apply"] } else { &["updates"] };
    if let Some(mut cmd) = setup_command(args, false) {
        let _ = cmd.spawn();
    }
}

/// Spawns a fresh copy of the current executable so a running app can restart into a newly installed version.
pub fn relaunch_self() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    Command::new(exe).spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_github_and_https_urls() {
        assert_eq!(
            normalize_url("https://github.com/reversodoavesso/aversum-suite"),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/latest/download/".into())
        );
        assert_eq!(
            normalize_url("https://github.com/reversodoavesso/aversum-suite.git"),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/latest/download/".into())
        );
        assert_eq!(
            normalize_url("https://github.com/reversodoavesso/aversum-suite/releases/latest"),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/latest/download/".into())
        );
        assert_eq!(
            normalize_url("https://github.com/reversodoavesso/aversum-suite/releases/tag/v0.2.5"),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/".into())
        );
        assert_eq!(
            normalize_url("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/"),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/".into())
        );
        assert_eq!(
            normalize_url("https://a.example/x"),
            Some("https://a.example/x/".into())
        );
        assert_eq!(normalize_url("http://github.com/a/b"), None);
        assert_eq!(normalize_url(""), None);
    }

    #[test]
    fn builds_github_release_page_urls() {
        let addr = "https://github.com/reversodoavesso/aversum-suite/releases/latest/download/";
        assert_eq!(
            release_page_url(addr, Some("0.2.5")),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/tag/v0.2.5".into())
        );
        assert_eq!(
            release_page_url(addr, Some("v0.2.5")),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/tag/v0.2.5".into())
        );
        assert_eq!(
            release_page_url(addr, None),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/latest".into())
        );
        assert_eq!(release_page_url("https://a.example/x/", Some("0.2.5")), None);
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.2.4", "0.2.4"));
        assert!(!is_newer("0.2.3", "0.2.4"));
        assert!(!is_newer("v0.2.5", "0.2.4"));
    }
}
