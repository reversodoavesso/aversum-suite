//! What the shells of a window have started and is still at work, which ends when they close.

use std::{fs::File, io::{Read, Seek, SeekFrom}, path::Path};

use rf_win::{switcher::source::exe_of, tasks::processes::{self, Process}};

/// Parses one Linux `/proc/<pid>/stat` line into `(pid, name, ppid, starttime)`.
#[cfg(any(unix, test))]
pub fn parse_proc_stat(line: &str) -> Option<(u32, String, u32, i64)> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    let pid: u32 = line[..open].trim().parse().ok()?;
    let name = line[open + 1..close].to_owned();
    let rest: Vec<&str> = line[close + 1..].split_whitespace().collect();
    // Fields after `(comm)`: 0=state, 1=ppid, ..., 19=starttime
    let ppid: u32 = rest.get(1)?.parse().ok()?;
    let started: i64 = rest.get(19)?.parse().ok()?;
    Some((pid, name, ppid, started))
}

/// The names of the programs under `shells`, each once. Reads the system: call it away from the interface.
#[cfg(windows)]
pub fn under(shells: &[u32]) -> Vec<String> {
    below(shells, &processes::read(), |pid| exe_of(pid).is_some_and(|exe| has_windows(&exe)))
}

#[cfg(unix)]
pub fn under(shells: &[u32]) -> Vec<String> {
    let mut all = Vec::new();
    let Ok(rd) = std::fs::read_dir("/proc") else { return Vec::new() };
    for entry in rd.flatten() {
        let Some(name) = entry.file_name().to_str() else { continue };
        if !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
        if let Some((pid, comm, parent, started)) = parse_proc_stat(&stat) {
            all.push(Process { pid, parent, started, name: comm, busy: 0, memory: 0, moved: 0, threads: 1, handles: 1, session: 0 });
        }
    }
    below(shells, &all, |_| false)
}

/// `apart` tells the programs with windows of their own, which stay open without the terminal.
fn below(shells: &[u32], all: &[Process], apart: impl Fn(u32) -> bool) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for shell in shells {
        let Some(first) = all.iter().find(|p| p.pid == *shell) else { continue };
        let mut left = vec![first];
        while let Some(parent) = left.pop() {
            // The number of a parent that is gone may have been given to a later process.
            for p in all.iter().filter(|p| p.parent == parent.pid && p.pid != parent.pid && p.started >= parent.started) {
                if p.name.eq_ignore_ascii_case("conhost.exe") || apart(p.pid) {
                    continue;
                }
                left.push(p);
                // Git Bash and the Linux subsystem start themselves once more.
                if !p.name.eq_ignore_ascii_case(&first.name) && !names.contains(&p.name) {
                    names.push(p.name.clone());
                }
            }
        }
    }
    names
}

/// Whether a program was built for windows and not for a console, from its header.
fn has_windows(exe: &Path) -> bool {
    let read = || {
        let mut file = File::open(exe).ok()?;
        let (mut at, mut kind) = ([0; 4], [0; 2]);
        file.seek(SeekFrom::Start(0x3c)).ok()?;
        file.read_exact(&mut at).ok()?;
        file.seek(SeekFrom::Start(u64::from(u32::from_le_bytes(at)) + 0x5c)).ok()?;
        file.read_exact(&mut kind).ok()?;
        Some(u16::from_le_bytes(kind))
    };
    read() == Some(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, started: i64, name: &str) -> Process {
        Process { pid, parent, started, name: name.into(), busy: 0, memory: 0, moved: 0, threads: 1, handles: 1, session: 1 }
    }

    #[test]
    fn only_work_that_would_end_is_told() {
        let all = [
            process(1, 0, 10, "cmd.exe"),
            process(2, 1, 11, "conhost.exe"),
            process(3, 1, 12, "cargo.exe"),
            process(4, 3, 13, "rustc.exe"),
            process(5, 3, 13, "rustc.exe"),
            process(6, 1, 14, "notepad.exe"),
            process(7, 1, 5, "older.exe"),
            process(20, 0, 10, "bash.exe"),
            process(21, 20, 11, "bash.exe"),
        ];
        let names = |shells: &[u32]| below(shells, &all, |pid| pid == 6);
        assert_eq!(names(&[1]), ["cargo.exe", "rustc.exe"]);
        assert!(names(&[20]).is_empty() && names(&[99]).is_empty());
    }

    #[test]
    fn programs_with_windows_are_told_from_the_others() {
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        assert!(!has_windows(&system.join("cmd.exe")) && !has_windows(&system.join("nothing.exe")));
        assert!(has_windows(&system.join("mspaint.exe")) || has_windows(&system.join("dwm.exe")));
    }

    #[test]
    fn a_program_that_was_started_is_found() {
        let mut child = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let found = under(&[std::process::id()]);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(found.iter().any(|n| n.eq_ignore_ascii_case("ping.exe")), "{found:?}");
    }

    #[test]
    fn parses_linux_proc_stat_with_spaces_in_comm() {
        let stat = "4210 (my worker) S 100 100 100 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 987654 0 0";
        assert_eq!(parse_proc_stat(stat), Some((4210, "my worker".into(), 100, 987654)));
    }
}
