//! The services of Windows. Listing and reading details is for everybody; starting, stopping, and changing startup type ask for an
//! administrator, once for each request.

use windows::Win32::System::Services::*;
use windows::core::{HSTRING, PCWSTR};

pub use crate::admin::Outcome;
use crate::admin::{elevated, elevated_with_tail};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Stopped,
    /// On its way to one of the two, or paused.
    Between,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Startup {
    Automatic,
    Delayed,
    Manual,
    Disabled,
    #[default]
    Other,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceDetail {
    pub name: String,
    pub startup: Startup,
    pub account: String,
    pub binary: String,
    pub description: String,
    pub dependencies: Vec<String>,
}

pub(crate) fn parse_multi_sz_slice(words: &[u16]) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &w) in words.iter().enumerate() {
        if w == 0 {
            if i == start {
                break;
            }
            out.push(String::from_utf16_lossy(&words[start..i]));
            start = i + 1;
        }
    }
    out
}

unsafe fn parse_multi_sz(ptr: *const u16) -> Vec<String> {
    if ptr.is_null() {
        return Vec::new();
    }
    let mut len = 0usize;
    // Cap scan defensively in case a malformed buffer omits double null.
    unsafe {
        while len < 8192 {
            if *ptr.add(len) == 0 && (len == 0 || *ptr.add(len - 1) == 0) {
                len += 1;
                break;
            }
            len += 1;
        }
        parse_multi_sz_slice(std::slice::from_raw_parts(ptr, len))
    }
}

/// Reads startup type, account, binary path, dependencies, and description for one service.
pub fn detail(name: &str) -> Option<ServiceDetail> {
    unsafe {
        let manager = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).ok()?;
        let wide_name = HSTRING::from(name);
        let svc = match OpenServiceW(manager, PCWSTR(wide_name.as_ptr()), SERVICE_QUERY_CONFIG) {
            Ok(h) => h,
            Err(_) => {
                let _ = CloseServiceHandle(manager);
                return None;
            }
        };

        let mut needed = 0u32;
        let _ = QueryServiceConfigW(svc, None, 0, &mut needed);
        let mut out = ServiceDetail { name: name.to_owned(), ..Default::default() };

        if needed > 0 {
            let mut buf = vec![0u64; (needed as usize).div_ceil(8) + 8];
            if QueryServiceConfigW(
                svc,
                Some(buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>()),
                (buf.len() * 8) as u32,
                &mut needed,
            )
            .is_ok()
            {
                let cfg = &*(buf.as_ptr().cast::<QUERY_SERVICE_CONFIGW>());
                out.startup = match cfg.dwStartType {
                    SERVICE_AUTO_START => Startup::Automatic,
                    SERVICE_DEMAND_START => Startup::Manual,
                    SERVICE_DISABLED => Startup::Disabled,
                    _ => Startup::Other,
                };
                out.account = if cfg.lpServiceStartName.is_null() {
                    String::new()
                } else {
                    cfg.lpServiceStartName.to_string().unwrap_or_default()
                };
                out.binary = if cfg.lpBinaryPathName.is_null() {
                    String::new()
                } else {
                    cfg.lpBinaryPathName.to_string().unwrap_or_default()
                };
                out.dependencies = if cfg.lpDependencies.is_null() {
                    Vec::new()
                } else {
                    parse_multi_sz(cfg.lpDependencies.0)
                };
            }
        }

        let mut desc_needed = 0u32;
        let _ = QueryServiceConfig2W(svc, SERVICE_CONFIG_DESCRIPTION, None, &mut desc_needed);
        if desc_needed > 0 {
            let mut desc_buf = vec![0u8; desc_needed as usize + 8];
            if QueryServiceConfig2W(
                svc,
                SERVICE_CONFIG_DESCRIPTION,
                Some(&mut desc_buf),
                &mut desc_needed,
            )
            .is_ok()
            {
                let desc = &*(desc_buf.as_ptr().cast::<SERVICE_DESCRIPTIONW>());
                if !desc.lpDescription.is_null() {
                    out.description = desc.lpDescription.to_string().unwrap_or_default();
                }
            }
        }

        if out.startup == Startup::Automatic {
            let mut delayed_buf = vec![0u8; size_of::<SERVICE_DELAYED_AUTO_START_INFO>()];
            let mut delayed_needed = 0u32;
            if QueryServiceConfig2W(
                svc,
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some(&mut delayed_buf),
                &mut delayed_needed,
            )
            .is_ok()
            {
                let info = &*(delayed_buf.as_ptr().cast::<SERVICE_DELAYED_AUTO_START_INFO>());
                if info.fDelayedAutostart.as_bool() {
                    out.startup = Startup::Delayed;
                }
            }
        }

        let _ = CloseServiceHandle(svc);
        let _ = CloseServiceHandle(manager);
        Some(out)
    }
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

/// Changes a service's startup type via `sc.exe config` (elevated once per change).
pub fn set_startup(name: &str, startup: Startup) -> Outcome {
    let tail = match startup {
        Startup::Automatic => "start= auto",
        Startup::Delayed => "start= delayed-auto",
        Startup::Manual => "start= demand",
        Startup::Disabled => "start= disabled",
        Startup::Other => return Outcome::Failed,
    };
    elevated_with_tail("sc.exe", "config", name, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_has_services_that_run() {
        let all = read();
        assert!(all.len() > 50 && all.iter().any(|s| s.state == State::Running && s.pid != 0) && all.iter().all(|s| !s.name.is_empty()));
    }

    #[test]
    fn multi_sz_splits_dependencies() {
        let raw: Vec<u16> = "RPCSS\0EventSystem\0\0".encode_utf16().collect();
        assert_eq!(parse_multi_sz_slice(&raw), vec!["RPCSS", "EventSystem"]);
        let empty: Vec<u16> = "\0\0".encode_utf16().collect();
        assert!(parse_multi_sz_slice(&empty).is_empty());
        assert!(parse_multi_sz_slice(&[]).is_empty());
    }

    #[test]
    fn service_detail_reads_known_service() {
        let d = detail("EventLog").or_else(|| read().first().and_then(|s| detail(&s.name)));
        let d = d.expect("expected at least one readable service detail");
        assert!(!d.name.is_empty());
        assert!(!d.binary.is_empty());
    }
}
