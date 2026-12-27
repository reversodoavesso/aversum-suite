//! A named pipe that takes one line and gives one back, for the programs of the suite and the server that agents talk to.
//!
//! It lets in only the user who runs it, SYSTEM and administrators, and no other computer. Both ends stop waiting at a limit, so that
//! neither can hold the other. A process that runs as administrator serves nothing: any program of the user could give it orders.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT, WriteFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, NAMED_PIPE_MODE, PIPE_NOWAIT, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    PeekNamedPipe, SetNamedPipeHandleState, WaitNamedPipeW,
};
use windows::core::PCWSTR;

use crate::{single_instance, statepipe, wide::wide};

const FOLDER: &str = r"\\.\pipe\";
/// Clients served at once.
const PLACES: u32 = 2;
/// The longest line, either way.
pub const LONGEST: usize = 8 << 20;
/// How long one end waits for the other to write or read a line that has started.
const MOVE_LIMIT: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(5);

/// What waits in the pipe, without waiting for more. `None` when the other end is gone.
fn waiting(pipe: HANDLE) -> Option<usize> {
    let mut ready = 0u32;
    unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut ready), None) }.ok().map(|_| ready as usize)
}

fn read_line(pipe: HANDLE, until: Instant, stop: &dyn Fn() -> bool) -> Option<String> {
    let mut line = Vec::new();
    let mut part = vec![0u8; 64 * 1024];
    loop {
        let ready = waiting(pipe)?;
        if ready == 0 {
            if Instant::now() >= until || stop() {
                return None;
            }
            std::thread::sleep(STEP);
            continue;
        }
        let (mut got, most) = (0u32, ready.min(part.len()));
        unsafe { ReadFile(pipe, Some(&mut part[..most]), Some(&mut got), None) }.ok()?;
        line.extend_from_slice(&part[..got as usize]);
        if line.last() == Some(&b'\n') {
            line.pop();
            return String::from_utf8(line).ok();
        }
        if line.len() > LONGEST {
            return None;
        }
    }
}

fn mode(pipe: HANDLE, mode: NAMED_PIPE_MODE) -> bool {
    unsafe { SetNamedPipeHandleState(pipe, Some(&mode), None, None) }.is_ok()
}

fn write_line(pipe: HANDLE, line: &str) -> bool {
    // A write that waits would wait for ever for an end that does not read.
    if line.len() >= LONGEST || !mode(pipe, PIPE_READMODE_BYTE | PIPE_NOWAIT) {
        return false;
    }
    let until = Instant::now() + MOVE_LIMIT;
    let whole = [line.as_bytes(), b"\n"].concat();
    let mut left = &whole[..];
    while !left.is_empty() {
        let mut wrote = 0u32;
        let part = &left[..left.len().min(16 * 1024)];
        if unsafe { WriteFile(pipe, Some(part), Some(&mut wrote), None) }.is_err() || Instant::now() >= until {
            return false;
        }
        left = &left[wrote as usize..];
        if wrote == 0 {
            std::thread::sleep(STEP);
        }
    }
    mode(pipe, PIPE_READMODE_BYTE | PIPE_WAIT)
}

/// Serves `name` for as long as the process lives. `false` when it could not be, or must not. `answer` gets the line, and a question of its
/// own to ask while it waits for something: whether the one who asked is gone.
pub fn serve(name: &str, answer: impl Fn(&str, &dyn Fn() -> bool) -> String + Send + Sync + 'static) -> bool {
    // What cannot be told counts as an administrator.
    if single_instance::elevation_of(None).unwrap_or(true) {
        return false;
    }
    let Some(sid) = crate::dock::startuser::current_sid() else { return false };
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let text = wide(statepipe::sddl(&sid));
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(text.as_ptr()), SDDL_REVISION_1, &mut sd, None) }.is_err() {
        return false;
    }
    let attrs = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
    let w = wide(format!("{FOLDER}{name}"));
    // The first one is refused when somebody else took the name.
    let pipes: Vec<HANDLE> = (0..PLACES)
        .map(|i| {
            let first = if i == 0 { FILE_FLAG_FIRST_PIPE_INSTANCE } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
            let kind = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
            unsafe { CreateNamedPipeW(PCWSTR(w.as_ptr()), PIPE_ACCESS_DUPLEX | first, kind, PLACES, 64 * 1024, 64 * 1024, 0, Some(&attrs)) }
        })
        .take_while(|p| !p.is_invalid())
        .collect();
    let _ = unsafe { LocalFree(Some(HLOCAL(sd.0))) };
    let answer = Arc::new(answer);
    for pipe in &pipes {
        let (pipe, answer) = (pipe.0 as usize, answer.clone());
        let _ = std::thread::Builder::new().name("rf-agent-pipe".into()).spawn(move || {
            let pipe = HANDLE(pipe as *mut _);
            loop {
                let came = unsafe { ConnectNamedPipe(pipe, None) }.is_ok() || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                if came {
                    if let Some(asked) = read_line(pipe, Instant::now() + MOVE_LIMIT, &|| false)
                        && write_line(pipe, &answer(&asked, &|| waiting(pipe).is_none()))
                    {
                        // Letting go now would throw away what was not read yet. The other end goes first.
                        let until = Instant::now() + MOVE_LIMIT;
                        while waiting(pipe).is_some() && Instant::now() < until {
                            std::thread::sleep(STEP);
                        }
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(100));
                }
                let _ = unsafe { DisconnectNamedPipe(pipe) };
                let _ = mode(pipe, PIPE_READMODE_BYTE | PIPE_WAIT);
            }
        });
    }
    !pipes.is_empty()
}

/// One line to the program that serves `name`, and its answer within `limit`. `None` when nobody of this user answers, or when `stop` says
/// that the answer is not wanted any more: the other end notices.
pub fn ask(name: &str, line: &str, limit: Duration, stop: &dyn Fn() -> bool) -> Option<String> {
    let until = Instant::now() + limit;
    let w = wide(format!("{FOLDER}{name}"));
    let pipe = loop {
        let how = SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
        match unsafe { CreateFileW(PCWSTR(w.as_ptr()), GENERIC_READ.0 | GENERIC_WRITE.0, FILE_SHARE_NONE, None, OPEN_EXISTING, how, None) } {
            Ok(pipe) => break pipe,
            Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() && Instant::now() < until => {
                let _ = unsafe { WaitNamedPipeW(PCWSTR(w.as_ptr()), 200) };
            }
            Err(_) => return None,
        }
    };
    let told = (single_instance::server_is_this_user(pipe) && write_line(pipe, line)).then(|| read_line(pipe, until, stop)).flatten();
    let _ = unsafe { CloseHandle(pipe) };
    told
}

/// The pipes there are now whose names start with `start`.
pub fn names(start: &str) -> Vec<String> {
    let all = std::fs::read_dir(FOLDER).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    let mut found: Vec<_> = all.filter(|n| n.starts_with(start)).collect();
    // One for each place.
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(5);

    fn name(what: &str) -> String {
        format!("suite-test-{what}-{}", std::process::id())
    }

    #[test]
    fn a_long_line_goes_and_comes_back_whole() {
        let name = name("long");
        // An administrator's build machine serves nothing, which is right.
        if !serve(&name, |asked, _| asked.chars().rev().collect()) {
            assert!(single_instance::elevation_of(None).unwrap_or(true));
            return;
        }
        assert_eq!(names(&name), [name.clone()]);
        let long: String = (0..60_000).map(|i| format!("{i},")).collect();
        for _ in 0..3 {
            assert_eq!(ask(&name, &long, LIMIT, &|| false).unwrap(), long.chars().rev().collect::<String>());
        }
        let many: Vec<_> = (0..12).map(|i| std::thread::spawn({ let name = name.clone(); move || ask(&name, &format!("{i}a"), LIMIT, &|| false) })).collect();
        for (i, one) in many.into_iter().enumerate() {
            assert_eq!(one.join().unwrap().unwrap().chars().rev().collect::<String>(), format!("{i}a"));
        }
        assert!(!serve(&name, |_, _| String::new()), "the name is taken");
    }

    #[test]
    fn nobody_waits_for_an_end_that_says_nothing() {
        let name = name("slow");
        if !serve(&name, |_, _| { std::thread::sleep(Duration::from_secs(2)); "late".into() }) {
            return;
        }
        let start = Instant::now();
        assert_eq!(ask(&name, "x", Duration::from_millis(300), &|| false), None);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(ask(&format!("{name}-none"), "x", LIMIT, &|| false), None);
    }

    #[test]
    fn who_answers_notices_that_nobody_waits() {
        let name = name("gone");
        let (tell, told) = std::sync::mpsc::channel();
        let served = serve(&name, move |_, gone| {
            let until = Instant::now() + LIMIT;
            assert!(!gone());
            while !gone() && Instant::now() < until {
                std::thread::sleep(STEP);
            }
            let _ = tell.send(gone());
            String::new()
        });
        if served {
            let start = Instant::now();
            assert_eq!(ask(&name, "x", LIMIT, &|| start.elapsed() > Duration::from_millis(200)), None);
            assert!(told.recv_timeout(LIMIT).unwrap());
        }
    }
}
