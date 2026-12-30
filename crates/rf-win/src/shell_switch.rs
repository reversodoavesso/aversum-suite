//! Settings › Advanced › "suitefiles as the Windows shell" (experimental): the per-user Winlogon `Shell` value, which Windows reads at
//! sign-in instead of starting Explorer. It names `suitefiles-shellguard.exe`, the watchdog that starts suitefiles' shell and gives the
//! user Explorer back when it cannot (a crash loop, Safe Mode, Shift held at sign-in: see rf-shellguard's `machine`).
//!
//! Only `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell` is written or deleted: one value of the user's own, no
//! administrator rights, nothing machine-wide. It takes effect at the next sign-in; switching it off and signing out again brings
//! Explorer back. A running Explorer is never closed from here (on this PC, closing Explorer could hang its process: notes of
//! 2026-11-12).

use std::path::{Path, PathBuf};

pub const WINLOGON: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";

/// The guard's file name, next to suitefiles.exe in an installed copy.
pub const GUARD_FILE: &str = "suitefiles-shellguard.exe";

/// Path to Windows' `ShellAppRuntime.exe` (present on Windows 11 22H2+; absent on Windows 10),
/// matching `rf-shellguard`'s lookup.
pub fn shell_app_runtime_path_in(system_root: Option<&std::ffi::OsStr>) -> PathBuf {
    let root = system_root.filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join("ShellAppRuntime.exe")
}

/// Whether `ShellAppRuntime.exe` exists on this Windows installation. Without it (such as on Windows 10), packaged UWP apps,
/// Windows Settings, and some native file dialogs cannot complete activation or RPC when `explorer.exe` is not running.
pub fn has_shell_app_runtime() -> bool {
    shell_app_runtime_path_in(std::env::var_os("SystemRoot").as_deref()).is_file()
}

/// The guard next to `exe` (suitefiles.exe), when there is one: a build without it (a development build) cannot offer the switch.
pub fn guard_next_to(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.join(GUARD_FILE)).filter(|g| g.is_file())
}

/// The value written for `guard`: its path in quotes (a path with spaces is one program to Winlogon then).
pub fn value_for(guard: &Path) -> String {
    format!("\"{}\"", guard.display())
}

/// Whether `value` (the `Shell` value as read) names `guard`, quoted or not, in any letter case.
pub fn names_guard(value: &str, guard: &Path) -> bool {
    let v = value.trim().trim_matches('"');
    v.eq_ignore_ascii_case(&guard.display().to_string())
}

/// The user's `Shell` value now under `winlogon_key`, when there is one.
pub fn current_in(winlogon_key: &str) -> Option<String> {
    windows_registry::CURRENT_USER.open(winlogon_key).ok()?.get_string("Shell").ok().filter(|v| !v.trim().is_empty())
}

/// The user's `Shell` value now, when there is one.
pub fn current() -> Option<String> {
    current_in(WINLOGON)
}

/// Whether the switch is on under `winlogon_key`: its `Shell` value names this guard.
pub fn is_on_in(winlogon_key: &str, guard: &Path) -> bool {
    current_in(winlogon_key).is_some_and(|v| names_guard(&v, guard))
}

/// Whether the switch is on: the user's `Shell` value names this guard.
pub fn is_on(guard: &Path) -> bool {
    is_on_in(WINLOGON, guard)
}

/// Turns the shell switch on or off under `winlogon_key`. Off deletes the value only when it names a guard of ours:
/// a shell the user set up some other way is left alone.
pub fn set_in(winlogon_key: &str, guard: &Path, on: bool) -> windows::core::Result<()> {
    let key = windows_registry::CURRENT_USER.create(winlogon_key)?;
    if on {
        key.set_string("Shell", value_for(guard))
    } else {
        match key.get_string("Shell") {
            Ok(v) if v.to_ascii_lowercase().contains(&GUARD_FILE.to_ascii_lowercase()) => key.remove_value("Shell"),
            _ => Ok(()),
        }
    }
}

/// Turns it on (from the next sign-in) or off (Explorer at the next sign-in). Off deletes the value only when it names a guard of
/// ours: a shell the user set up some other way is left alone.
pub fn set(guard: &Path, on: bool) -> windows::core::Result<()> {
    set_in(WINLOGON, guard, on)
}

/// Writes `host_exe` (e.g. `Aversum Dock.exe`) to `shell-state.json` inside `state_dir` and clears any prior
/// fallback record so the guard starts the chosen host cleanly at the next sign-in.
pub fn write_host_exe(state_dir: &Path, host_exe: &Path) -> std::io::Result<()> {
    let path = rf_shellguard::statefile::path_in(state_dir);
    let mut file = rf_shellguard::statefile::ShellStateFile::load(&path);
    file.set_host_exe(&host_exe.display().to_string());
    file.clear_fallback();
    file.save(&path)
}

/// Reads `host_exe` from `shell-state.json` inside `state_dir` without modifying the file.
pub fn read_host_exe(state_dir: &Path) -> Option<String> {
    let path = rf_shellguard::statefile::path_in(state_dir);
    rf_shellguard::statefile::ShellStateFile::peek(&path).host_exe().map(str::to_string)
}

/// Whether a `Shell` value (as read) is one of ours: it names the guard, wherever that copy was installed. Pure.
pub fn is_ours(value: &str) -> bool {
    value.to_ascii_lowercase().contains(&GUARD_FILE.to_ascii_lowercase())
}

/// Whether Explorer is this session's shell right now: the shell's window is a visible window of an explorer.exe process.
pub fn explorer_is_shell() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, IsWindowVisible};
    // SAFETY: plain queries; the process handle is closed here.
    unsafe {
        let hwnd = GetShellWindow();
        if hwnd.0.is_null() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        named && Path::new(&String::from_utf16_lossy(&buf[..len as usize])).file_name().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"))
    }
}

/// The event a guard watching this session's shell keeps open for its whole life (its escape chord's, see rf-shellguard's `main`).
pub const GUARD_EVENT: &str = "Local\\suitefiles-shellguard-escape";

/// Whether a guard may be watching this session's shell: its event can be opened, or any `suitefiles-shellguard.exe` runs in this
/// session. The process counts too because a guard Winlogon has just started makes its event only after it has started the app in
/// the background (the sign-in of 2026-12-11: that app saw no event, started a second guard, the two shell hosts met, and the first
/// guard fell back to Explorer with the Shell value deleted). After an update none runs at all: Velopack ends them all.
pub fn guard_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{GetCurrentProcessId, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE};
    let name: Vec<u16> = GUARD_EVENT.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `name` is NUL-terminated; every handle opened is closed here.
    unsafe {
        if let Ok(h) = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, windows::core::PCWSTR(name.as_ptr())) {
            let _ = CloseHandle(h);
            return true;
        }
        let mut mine = 0u32;
        let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut mine);
        // a list that cannot be read counts as "a guard runs": starting a second one is the harm to avoid
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return true };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(GUARD_FILE) {
                let mut session = u32::MAX;
                if ProcessIdToSessionId(e.th32ProcessID, &mut session).is_err() || session == mine {
                    found = true;
                    break;
                }
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Lets this process, and every program it starts, take Ctrl+C again. A process started in a process group of its own (the Dock's,
/// started by the main app; the guard, when [`start_guard`] starts it again) has Ctrl+C turned off, and what it starts inherits
/// that: `ping -t` in a cmd opened from there could not be stopped (issue 3318; PowerShell and Windows Terminal turn it back on for
/// themselves, cmd does not).
pub fn allow_ctrl_c() {
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: no handler is added; this only clears the process's "ignore Ctrl+C" mark.
    unsafe {
        let _ = SetConsoleCtrlHandler(None, false);
    }
}

/// Starts `guard` as this session's shell, the way Winlogon starts it at sign-in: its own process, no console, its working folder
/// the user's profile (one inside the install folder would keep the next update from replacing it), and without the shell host's
/// ready event in its environment (the guard makes its own).
pub fn start_guard(guard: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let mut cmd = std::process::Command::new(guard);
    if let Some(home) = std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()) {
        cmd.current_dir(home);
    }
    cmd.env_remove(crate::shellhost::ready::VAR)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map(|_| ())
}

/// At uninstall: Windows gets Explorer back. Returns whether the switch was on.
///
/// WHY (issue 1086: "Uninstall leaves HKCU\...\Winlogon\Shell pointing to deleted suitefiles-shellguard.exe"). The uninstall took
/// every other change in Windows back but not this one, so the next sign-in tried to start a file that was gone and the user had
/// no desktop and no taskbar until the value was deleted by hand. The value goes first, which is what the next sign-in reads. And
/// when suitefiles is the shell of THIS session, Explorer is started so that the session is not left with no shell either: with
/// the value gone and no shell running, a started explorer.exe becomes the shell. When Explorer is the shell already (the switch
/// was only set for the next sign-in) nothing is started: a second explorer.exe would just open a folder window.
/// NOT tried on a session whose shell is suitefiles (the real shell is never switched on this PC).
/// Like [`undo_for_uninstall`], targeting `winlogon_key` (allows sandboxed tests without touching real Winlogon).
pub fn undo_in(winlogon_key: &str, spawn_explorer: bool) -> bool {
    if !current_in(winlogon_key).is_some_and(|v| is_ours(&v)) {
        return false;
    }
    if let Err(e) = set_in(winlogon_key, Path::new(""), false) {
        log::warn!("uninstall: the Winlogon Shell value could not be removed: {e}");
    }
    if spawn_explorer && !explorer_is_shell() {
        let root = std::env::var_os("SystemRoot").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        if let Err(e) = std::process::Command::new(root.join("explorer.exe")).spawn() {
            log::warn!("uninstall: Explorer could not be started: {e}");
        }
    }
    true
}

pub fn undo_for_uninstall() -> bool {
    undo_in(WINLOGON, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_value_is_ours_when_it_names_the_guard_wherever_it_was_installed() {
        assert!(is_ours(r#""C:\Users\Me\AppData\Local\suitefiles\current\suitefiles-shellguard.exe""#));
        assert!(is_ours(r"D:\Apps\SUITEFILES-SHELLGUARD.EXE"));
        assert!(!is_ours("explorer.exe"));
        assert!(!is_ours(r"C:\Program Files\OtherShell\shell.exe"));
    }

    /// (on a developer's or CI's ordinary session Explorer is the shell; where the tests run with no desktop there is no shell
    /// window at all and the answer is no)
    #[test]
    fn the_shell_question_answers_without_failing() {
        let _ = explorer_is_shell();
    }

    #[test]
    fn the_value_is_the_guard_in_quotes_and_is_recognised_either_way() {
        let g = Path::new(r"C:\Users\Me\AppData\Local\suitefiles\current\suitefiles-shellguard.exe");
        assert_eq!(value_for(g), r#""C:\Users\Me\AppData\Local\suitefiles\current\suitefiles-shellguard.exe""#);
        assert!(names_guard(&value_for(g), g));
        assert!(names_guard(r"c:\users\me\appdata\local\suitefiles\current\SUITEFILES-SHELLGUARD.EXE", g));
        assert!(!names_guard("explorer.exe", g));
    }

    #[test]
    fn shell_app_runtime_path_falls_back_to_c_windows() {
        use std::ffi::OsStr;
        assert_eq!(shell_app_runtime_path_in(None), Path::new(r"C:\Windows\System32\ShellAppRuntime.exe"));
        assert_eq!(shell_app_runtime_path_in(Some(OsStr::new(""))), Path::new(r"C:\Windows\System32\ShellAppRuntime.exe"));
        assert_eq!(shell_app_runtime_path_in(Some(OsStr::new(r"D:\Win"))), Path::new(r"D:\Win\System32\ShellAppRuntime.exe"));
    }

    #[test]
    fn scratch_winlogon_set_undo_and_host_state_work_safely() {
        let scratch = format!(r"Software\aversum-test-shell-switch-{}", std::process::id());
        let winlogon = format!(r"{scratch}\Winlogon");
        let _ = windows_registry::CURRENT_USER.remove_tree(&scratch);

        let guard = Path::new(r"C:\Apps\Aversum\suitefiles-shellguard.exe");
        assert!(!is_on_in(&winlogon, guard));

        // Another shell is never deleted by turning ours off or undoing.
        windows_registry::CURRENT_USER.create(&winlogon).unwrap().set_string("Shell", r"C:\Other\shell.exe").unwrap();
        assert!(!undo_in(&winlogon, false));
        set_in(&winlogon, guard, false).unwrap();
        assert_eq!(current_in(&winlogon).as_deref(), Some(r"C:\Other\shell.exe"));

        // Enabling sets our guard; disabling and undo clear it cleanly.
        set_in(&winlogon, guard, true).unwrap();
        assert!(is_on_in(&winlogon, guard));
        assert!(undo_in(&winlogon, false));
        assert!(!is_on_in(&winlogon, guard));
        assert_eq!(current_in(&winlogon), None);

        // host_exe writes into shell-state.json cleanly.
        let dir = std::env::temp_dir().join(format!("rf-shell-switch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dock = Path::new(r"C:\Apps\Aversum\Aversum Dock.exe");
        write_host_exe(&dir, dock).unwrap();
        let state = rf_shellguard::statefile::ShellStateFile::peek(&rf_shellguard::statefile::path_in(&dir));
        assert_eq!(state.host_exe(), Some(r"C:\Apps\Aversum\Aversum Dock.exe"));

        let _ = std::fs::remove_dir_all(&dir);
        let _ = windows_registry::CURRENT_USER.remove_tree(&scratch);
    }
}
