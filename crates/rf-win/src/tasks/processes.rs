//! The processes: one call gives them all with their times, memory and transfers, so no process has to be opened to be listed.

use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, IsProcessCritical, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess,
};

/// One process at one moment. The times and the transfers are totals since it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// When it started, in 100 ns since 1601. With the number it tells a process from a later one that was given the same number.
    pub started: i64,
    /// Its file's name.
    pub name: String,
    /// 100 ns of processor.
    pub busy: i64,
    /// What only it uses, as Windows' own Task Manager counts.
    pub memory: u64,
    /// Read and written, on disks, networks and other programs.
    pub moved: u64,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
}

/// `SYSTEM_PROCESS_INFORMATION`, as the 64-bit Windows this is built for lays it out.
#[repr(C)]
struct Raw {
    next: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    most_threads: u32,
    cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name_bytes: u16,
    name_room: u16,
    name: *const u16,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    /// Virtual memory, page faults, working set and quotas.
    _sizes: [usize; 12],
    /// Reads, writes and others, counted.
    _operations: [i64; 3],
    read: i64,
    written: i64,
    other: i64,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, out: *mut c_void, room: u32, wrote: *mut u32) -> i32;
}

const PROCESSES: u32 = 5;
const TOO_SMALL: i32 = 0xC0000004_u32 as i32;

/// Asks until the room is enough.
pub(super) fn ask(class: u32) -> Vec<u64> {
    let mut room = vec![0u64; 64 * 1024];
    for _ in 0..8 {
        let mut wrote = 0;
        match unsafe { NtQuerySystemInformation(class, room.as_mut_ptr() as *mut c_void, (room.len() * 8) as u32, &mut wrote) } {
            0 => {
                room.truncate((wrote as usize).div_ceil(8));
                return room;
            }
            // (more can start in between)
            TOO_SMALL => room.resize((wrote as usize / 8).max(room.len()) + 16 * 1024, 0),
            _ => break,
        }
    }
    Vec::new()
}

/// Every process but the idle one, which only stands for what is left of the processor.
pub fn read() -> Vec<Process> {
    let room = ask(PROCESSES);
    let mut all = Vec::new();
    let mut at = 0usize;
    while at + size_of::<Raw>() <= room.len() * 8 {
        // SAFETY: the kernel wrote whole records, each at the distance the one before it tells; the names lie in the same room.
        let raw = unsafe { &*(room.as_ptr() as *const u8).add(at).cast::<Raw>() };
        let name = if raw.name.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(raw.name, usize::from(raw.name_bytes) / 2) }) };
        if raw.pid != 0 {
            all.push(Process {
                pid: raw.pid as u32,
                parent: raw.parent as u32,
                started: raw.created,
                name,
                busy: raw.user + raw.kernel,
                memory: raw.private_working_set as u64,
                moved: (raw.read + raw.written) as u64,
                threads: raw.threads,
                handles: raw.handles,
                session: raw.session,
            });
        }
        if raw.next == 0 {
            break;
        }
        at += raw.next as usize;
    }
    all
}

/// What a process did between two readings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pace {
    /// Of the whole processor, 0 to 1.
    pub processor: f32,
    /// Bytes a second.
    pub moved: f64,
}

/// By process number. `seconds` passed between the two. A process that was not there before has done nothing yet.
pub fn paces(before: &[Process], now: &[Process], seconds: f64, processors: usize) -> HashMap<u32, Pace> {
    let old: HashMap<u32, &Process> = before.iter().map(|p| (p.pid, p)).collect();
    let whole = seconds * 1e7 * processors.max(1) as f64;
    now.iter()
        .map(|p| {
            let pace = old.get(&p.pid).filter(|o| o.started == p.started && seconds > 0.).map(|o| Pace {
                processor: ((p.busy - o.busy).max(0) as f64 / whole).clamp(0., 1.) as f32,
                moved: p.moved.saturating_sub(o.moved) as f64 / seconds,
            });
            (p.pid, pace.unwrap_or_default())
        })
        .collect()
}


/// What a program calls itself ("Google Chrome"), or nothing. Reads the file: once for each program.
pub fn description(file: &std::path::Path) -> String {
    crate::pe::info(file).and_then(|v| v.description).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    /// It was gone already, or its number is another's now.
    Gone,
    /// Windows stops without it.
    Critical,
    /// It belongs to another user or runs as administrator.
    Refused,
}

fn started_of(process: HANDLE) -> Option<i64> {
    let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [a, b, c] = &mut other;
    unsafe { GetProcessTimes(process, &mut created, a, b, c) }.ok()?;
    Some((i64::from(created.dwHighDateTime) << 32) | i64::from(created.dwLowDateTime))
}

/// Ends one process at once. `started` holds it to the one that was meant.
pub fn end(pid: u32, started: i64) -> Ended {
    if pid <= 4 || pid == unsafe { GetCurrentProcessId() } {
        return Ended::Critical;
    }
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return if read().iter().any(|p| p.pid == pid && p.started == started) { Ended::Refused } else { Ended::Gone };
        };
        let mut critical = windows::core::BOOL::default();
        let ended = if started_of(process) != Some(started) {
            Ended::Gone
        } else if IsProcessCritical(process, &mut critical).is_err() || critical.as_bool() {
            Ended::Critical
        } else if TerminateProcess(process, 1).is_ok() {
            Ended::Done
        } else {
            Ended::Refused
        };
        let _ = CloseHandle(process);
        ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(all: &[Process]) -> Process {
        all.iter().find(|p| p.pid == std::process::id()).cloned().expect("this process is listed")
    }

    #[test]
    fn this_process_is_listed_as_it_is() {
        let p = me(&read());
        assert!(p.memory > 100_000 && p.threads > 0 && p.handles > 0 && p.name.ends_with(".exe"), "{p:?}");
        let handle = unsafe { windows::Win32::System::Threading::GetCurrentProcess() };
        assert_eq!(started_of(handle), Some(p.started));
    }

    #[test]
    fn the_pace_is_what_was_done_in_between() {
        let p = |busy, moved, started| Process { pid: 9, parent: 0, started, name: String::new(), busy, memory: 0, moved, threads: 1, handles: 1, session: 1 };
        let pace = |a: Process, b: Process| paces(&[a], &[b], 2., 4)[&9];
        // Half of one processor of four, for two seconds.
        assert_eq!(pace(p(0, 100, 1), p(10_000_000, 2100, 1)), Pace { processor: 0.125, moved: 1000. });
        // Another process under the same number.
        assert_eq!(pace(p(0, 0, 1), p(10_000_000, 2000, 2)), Pace::default());
    }

    #[test]
    fn only_the_process_that_was_meant_is_ended() {
        // `ping` waits a second between its answers, so it is still there.
        let mut child = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let p = read().into_iter().find(|p| p.pid == child.id()).unwrap();
        assert_eq!(end(p.pid, p.started + 1), Ended::Gone);
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(end(p.pid, p.started), Ended::Done);
        assert_eq!(child.wait().unwrap().code(), Some(1));
        assert_eq!((end(4, 0), end(std::process::id(), 0)), (Ended::Critical, Ended::Critical));
    }
}
