//! Startup programs at sign-in when `Aversum Dock.exe --shell` runs as the Windows shell.
//!
//! Reuses `rf_win::startup` (once-per-sign-in session marker, `ShellModeToken`, `StartupApproved` filtering,
//! staggered launch) while explicitly skipping our own Dock and `suitefiles-shellguard` entries. Everything runs
//! on a background thread so the UI thread is never blocked.

use std::io::Write as _;

use rf_win::startup::{self, FileSessionMarker, RegistryRunOnce, ShellLauncher, ShellModeToken, StartupEntry, ThreadPacer};

pub const LOG_FILE: &str = "shell-startup.log";

/// Skips entries that would launch the dock itself or the shell guard again at sign-in.
pub fn is_own_entry(entry: &StartupEntry) -> bool {
    let check = |s: &str| {
        let low = s.to_ascii_lowercase();
        low.contains("suitefiles-shellguard")
            || low.contains(&format!("{} dock", apps::SUITE.to_ascii_lowercase()))
            || low.ends_with("\\dock.exe")
            || low == "dock.exe"
    };
    if check(&entry.name) || check(&entry.command) || check(&entry.expanded) || check(&entry.program) {
        return true;
    }
    false
}

/// Runs enabled startup programs once per Windows logon session when running as the native shell.
pub fn run_once_per_sign_in() {
    if !crate::shell::is_shell() || crate::apart() {
        return;
    }
    let _ = std::thread::Builder::new().name("dock-startup".into()).spawn(|| {
        let token = match ShellModeToken::detect() {
            Ok(t) => t,
            Err(why) => {
                eprintln!("shell startup skipped: {why:?}");
                return;
            }
        };
        let dir = apps::data_dir();
        let Some(mut marker) = FileSessionMarker::for_this_sign_in(&dir) else {
            eprintln!("shell startup skipped: logon session id unavailable");
            return;
        };
        let entries: Vec<StartupEntry> = startup::list().into_iter().filter(|e| !is_own_entry(e)).collect();
        let plan = startup::plan::shell_plan(&entries, startup::session_options(), rf_win::desktop::wallhost::is_running());
        let mut launcher = ShellLauncher::new(&token);
        let mut store = RegistryRunOnce::new(&token);
        let mut pacer = ThreadPacer::new(None, None);
        if let Some(report) = startup::run_session(&entries, &plan, &mut launcher, &mut store, &mut pacer, &mut marker) {
            let text = report.log_lines(&entries).join("\r\n");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::File::create(dir.join(LOG_FILE)).and_then(|mut f| f.write_all(text.as_bytes()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_win::startup::{Approval, Presence, Running, ShortcutState, Source};

    fn sample(name: &str, cmd: &str, program: &str) -> StartupEntry {
        StartupEntry {
            source: Source::RunUser,
            ordinal: 1,
            name: name.into(),
            command: cmd.into(),
            expanded: cmd.into(),
            program: program.into(),
            args: String::new(),
            working_dir: String::new(),
            show: None,
            file_path: None,
            runonce: None,
            shortcut: ShortcutState::NotShortcut,
            run_as_admin: false,
            approval: Approval::Enabled { changed: None },
            presence: Presence::Found,
            running: Running::No,
        }
    }

    #[test]
    fn skips_dock_and_shellguard_but_keeps_other_programs() {
        assert!(is_own_entry(&sample("Aversum Dock", r#""C:\Apps\Aversum Dock.exe" --taskbar"#, r"C:\Apps\Aversum Dock.exe")));
        assert!(is_own_entry(&sample("Guard", r#""C:\Apps\suitefiles-shellguard.exe""#, r"C:\Apps\suitefiles-shellguard.exe")));
        assert!(is_own_entry(&sample("DevDock", r"C:\target\dock.exe", r"C:\target\dock.exe")));
        assert!(!is_own_entry(&sample("OneDrive", r#""C:\Program Files\OneDrive\OneDrive.exe" /background"#, r"C:\Program Files\OneDrive\OneDrive.exe")));
        assert!(!is_own_entry(&sample("Discord", r#""C:\Users\Me\AppData\Local\Discord\Update.exe""#, r"C:\Users\Me\AppData\Local\Discord\Update.exe")));
    }
}
