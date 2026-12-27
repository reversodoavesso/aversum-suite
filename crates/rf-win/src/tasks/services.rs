//! The services of Windows. Listing is for everybody; starting and stopping asks for an administrator, once for each request.

use windows::Win32::System::Services::*;
use windows::core::PCWSTR;

pub use crate::admin::Outcome;
use crate::admin::elevated;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Stopped,
    /// On its way to one of the two, or paused.
    Between,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    pub title: String,
    pub state: State,
    /// The process it runs in, 0 when it does not run.
    pub pid: u32,
    /// It takes a request to stop.
    pub stops: bool,
}

/// By title.
pub fn read() -> Vec<Service> {
    unsafe {
        let Ok(manager) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE) else { return Vec::new() };
        let (mut needed, mut count) = (0, 0);
        let mut room: Vec<u64> = Vec::new();
        for _ in 0..4 {
            let bytes = (!room.is_empty()).then(|| std::slice::from_raw_parts_mut(room.as_mut_ptr() as *mut u8, room.len() * 8));
            let mut from = 0;
            let done = EnumServicesStatusExW(manager, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, bytes, &mut needed, &mut count, Some(&mut from), PCWSTR::null());
            if done.is_ok() {
                break;
            }
            (count, room) = (0, vec![0; (needed as usize).div_ceil(8) + 1024]);
        }
        let _ = CloseServiceHandle(manager);
        let list = if room.is_empty() { &[][..] } else { std::slice::from_raw_parts(room.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize) };
        let mut all: Vec<Service> = list.iter().map(|s| {
            let now = &s.ServiceStatusProcess;
            Service {
                name: s.lpServiceName.to_string().unwrap_or_default(),
                title: s.lpDisplayName.to_string().unwrap_or_default(),
                state: match now.dwCurrentState {
                    SERVICE_RUNNING => State::Running,
                    SERVICE_STOPPED => State::Stopped,
                    _ => State::Between,
                },
                pid: now.dwProcessId,
                stops: now.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
            }
        }).collect();
        all.sort_by_key(|s| s.title.to_lowercase());
        all
    }
}

/// Windows asks the user first. Waits for the answer and for the request to be taken.
pub fn run(name: &str, on: bool) -> Outcome {
    elevated("sc.exe", if on { "start" } else { "stop" }, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_has_services_that_run() {
        let all = read();
        assert!(all.len() > 50 && all.iter().any(|s| s.state == State::Running && s.pid != 0) && all.iter().all(|s| !s.name.is_empty()));
    }
}
