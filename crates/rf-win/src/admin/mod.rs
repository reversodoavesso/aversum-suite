//! What the administration app reads, and the few things it changes. Reading needs no administrator. A change that does is made by
//! one of Windows' own programs, started for that change alone: Windows asks the user each time. Off the interface thread.

pub mod certificates;
pub mod credentials;
pub mod devices;
pub mod disks;
pub mod events;
pub mod firewall;
pub mod registry;
pub mod schedule;
pub mod system;
pub mod users;

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The user said no to Windows' question.
    Declined,
    Failed,
}

/// Starts a program of Windows' own folder as an administrator and waits up to half a minute after the yes. `name` goes between
/// quotes after `arguments`: one that could be more than a name is refused.
pub fn elevated(program: &str, arguments: &str, name: &str) -> Outcome {
    elevated_with_tail(program, arguments, name, "")
}

/// Like [`elevated`], appending optional trailing arguments after the quoted `name` (for example `sc.exe config "Spooler" start= auto`).
pub fn elevated_with_tail(program: &str, head: &str, name: &str, tail: &str) -> Outcome {
    if !plain(name) {
        return Outcome::Failed;
    }
    // With its folder, so that nothing beside us can take its place.
    let program = HSTRING::from(crate::dock::taskmgr::system_dir().join(program).as_os_str());
    let params = if tail.is_empty() {
        format!("{head} \"{name}\"")
    } else {
        format!("{head} \"{name}\" {tail}")
    };
    let arguments = HSTRING::from(params);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return if e.code() == ERROR_CANCELLED.to_hresult() { Outcome::Declined } else { Outcome::Failed };
        }
        if info.hProcess.is_invalid() {
            return Outcome::Failed;
        }
        let mut code = 1;
        let ok = WaitForSingleObject(info.hProcess, 30_000) == WAIT_OBJECT_0 && GetExitCodeProcess(info.hProcess, &mut code).is_ok() && code == 0;
        let _ = CloseHandle(info.hProcess);
        if ok { Outcome::Done } else { Outcome::Failed }
    }
}

/// Whether it stays one argument between quotes. A backslash at the end would take the quote with it.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.ends_with('\\') && !name.chars().any(|c| c == '"' || c.is_control())
}

/// Validates and quotes arguments for `ShellExecuteExW`, rejecting control chars, quotes, or trailing backslashes.
pub(crate) fn format_args(args: &[&str]) -> Option<String> {
    let mut parts = Vec::with_capacity(args.len());
    for &arg in args {
        if arg.ends_with('\\') || arg.chars().any(|c| c == '"' || c.is_control()) {
            return None;
        }
        if arg.is_empty() || arg.chars().any(char::is_whitespace) {
            parts.push(format!("\"{arg}\""));
        } else {
            parts.push(arg.to_owned());
        }
    }
    Some(parts.join(" "))
}

/// Starts a program inside Windows' system directory elevated once via UAC, returning `Outcome::Done` if its exit code is in `ok_codes`.
pub fn elevated_cmd(program: &str, args: &[&str], ok_codes: &[u32]) -> Outcome {
    let Some(joined) = format_args(args) else {
        return Outcome::Failed;
    };
    let program = HSTRING::from(crate::dock::taskmgr::system_dir().join(program).as_os_str());
    let arguments = HSTRING::from(joined);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return if e.code() == ERROR_CANCELLED.to_hresult() { Outcome::Declined } else { Outcome::Failed };
        }
        if info.hProcess.is_invalid() {
            return Outcome::Failed;
        }
        let mut code = u32::MAX;
        let ok = WaitForSingleObject(info.hProcess, 60_000) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code).is_ok()
            && ok_codes.contains(&code);
        let _ = CloseHandle(info.hProcess);
        if ok { Outcome::Done } else { Outcome::Failed }
    }
}

#[cfg(test)]
mod tests {
    use super::{format_args, plain};

    #[test]
    fn a_name_that_could_be_more_than_a_name_is_refused() {
        for name in ["Spooler", r"\Microsoft\Windows\Defrag\ScheduledDefrag", r"USB\VID_046D&PID_C52B\5&1"] {
            assert!(plain(name), "{name}");
        }
        for name in ["", "a\" /delete \"b", "a\nb", r"a\"] {
            assert!(!plain(name), "{name}");
        }
    }

    #[test]
    fn elevated_cmd_quotes_and_rejects_unsafe_args() {
        assert_eq!(format_args(&["C:", "/O"]).as_deref(), Some("C: /O"));
        assert_eq!(format_args(&["a b", "c"]).as_deref(), Some("\"a b\" c"));
        assert_eq!(format_args(&[""]).as_deref(), Some("\"\""));
        assert_eq!(format_args(&["bad\"arg"]), None);
        assert_eq!(format_args(&["bad\\"]), None);
        assert_eq!(format_args(&["bad\narg"]), None);
    }
}
