//! What the administration app reads, and the few things it changes. Reading needs no administrator. A change that does is made by
//! one of Windows' own programs, started for that change alone: Windows asks the user each time. Off the interface thread.

pub mod devices;
pub mod disks;
pub mod events;
pub mod registry;
pub mod schedule;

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

/// Starts a program of Windows' own folder as an administrator and waits up to half a minute after the yes. `name` goes at the end
/// of `arguments`, between quotes: one that could be more than a name is refused.
pub fn elevated(program: &str, arguments: &str, name: &str) -> Outcome {
    if !plain(name) {
        return Outcome::Failed;
    }
    // With its folder, so that nothing beside us can take its place.
    let program = HSTRING::from(crate::dock::taskmgr::system_dir().join(program).as_os_str());
    let arguments = HSTRING::from(format!("{arguments} \"{name}\""));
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

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn a_name_that_could_be_more_than_a_name_is_refused() {
        for name in ["Spooler", r"\Microsoft\Windows\Defrag\ScheduledDefrag", r"USB\VID_046D&PID_C52B\5&1"] {
            assert!(plain(name), "{name}");
        }
        for name in ["", "a\" /delete \"b", "a\nb", r"a\"] {
            assert!(!plain(name), "{name}");
        }
    }
}
