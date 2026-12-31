//! Videos of a page, through yt-dlp: the copy the user installed, found on the PATH or where the user said it is. The program is
//! never fetched or updated from here. What it takes goes into the folder of videos, and it shows in the list as it comes.

use std::{io::{BufRead, BufReader}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, Mutex}};

use super::*;

/// The template of a progress line, so that it is read the same in any language of yt-dlp.
const PROGRESS: &str = "download:aversum %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s";
const FILE: &str = "after_move:aversum-file %(filepath)s";

/// yt-dlp: where the user said, or on the PATH.
pub fn find(chosen: &Path) -> Option<PathBuf> {
    if !chosen.as_os_str().is_empty() {
        return chosen.is_file().then(|| chosen.to_owned());
    }
    let names: &[&str] = if cfg!(windows) { &["yt-dlp.exe"] } else { &["yt-dlp"] };
    std::env::split_paths(&std::env::var_os("PATH")?).flat_map(|dir| names.iter().map(move |n| dir.join(n))).find(|p| p.is_file())
}

/// What yt-dlp is told: one video, to `folder`, with lines that this program reads.
pub fn args(url: &str, folder: &Path) -> Vec<String> {
    [
        "--no-playlist", "--newline", "--progress", "--no-simulate", "--no-colors", "--restrict-filenames",
        "-P", &folder.to_string_lossy(), "-o", "%(title).120B [%(id)s].%(ext)s",
        "--progress-template", PROGRESS, "--print", FILE, "--",
    ].into_iter().map(str::to_owned).chain([url.to_owned()]).collect()
}

/// A line of yt-dlp, read.
#[derive(Debug, PartialEq)]
pub enum Said {
    /// Bytes that came, and of how many when it knows or guesses.
    Progress(u64, Option<u64>),
    File(PathBuf),
    Error(String),
}

pub fn said(line: &str) -> Option<Said> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("aversum-file ") {
        return Some(Said::File(PathBuf::from(rest)));
    }
    if let Some(rest) = line.strip_prefix("aversum ") {
        let mut n = rest.split_whitespace().map(|v| v.parse::<f64>().ok().map(|v| v as u64));
        let done = n.next().flatten()?;
        let (total, guess) = (n.next().flatten(), n.next().flatten());
        return Some(Said::Progress(done, total.or(guess)));
    }
    line.strip_prefix("ERROR:").map(|e| Said::Error(e.trim().chars().take(300).collect()))
}

/// One video that comes through yt-dlp.
#[derive(Clone, Debug, Default)]
pub struct Grab {
    #[allow(dead_code)]
    pub id: u64,
    pub url: String,
    pub folder: PathBuf,
    pub done: u64,
    pub total: u64,
    pub path: Option<PathBuf>,
    /// How it ended: None while it goes.
    pub end: Option<Result<(), String>>,
    pub pid: Option<u32>,
    pub stopped: bool,
}

/// Runs `command` (yt-dlp, or a stand-in in the tests) with [`args`] and tells `grab` what it says. Blocks until it ends.
pub fn run(mut command: Command, grab: &Mutex<Grab>) {
    let (url, folder) = grab.lock().map(|g| (g.url.clone(), g.folder.clone())).unwrap_or_default();
    command.args(args(&url, &folder)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return end(grab, Err(tf!("O yt-dlp não abriu: {e}"))),
    };
    if let Ok(mut g) = grab.lock() {
        g.pid = Some(child.id());
    }
    let errors = Arc::new(Mutex::new(None::<String>));
    let reading = child.stderr.take().map(|err| {
        let errors = errors.clone();
        std::thread::spawn(move || for line in BufReader::new(err).lines().map_while(Result::ok) {
            if let Some(Said::Error(e)) = said(&line) && let Ok(mut last) = errors.lock() {
                *last = Some(e);
            }
        })
    });
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let Ok(mut g) = grab.lock() else { break };
            match said(&line) {
                Some(Said::Progress(done, total)) => (g.done, g.total) = (done, total.unwrap_or(g.total)),
                Some(Said::File(path)) => g.path = Some(path),
                Some(Said::Error(e)) => *errors.lock().unwrap_or_else(|e| e.into_inner()) = Some(e),
                None => {}
            }
        }
    }
    let ended = child.wait();
    if let Some(r) = reading {
        let _ = r.join();
    }
    let error = errors.lock().ok().and_then(|e| e.clone());
    let stopped = grab.lock().is_ok_and(|g| g.stopped);
    let found = grab.lock().ok().and_then(|g| g.path.clone()).filter(|p| p.is_file());
    end(grab, match (ended, found) {
        _ if stopped => Ok(()),
        (Ok(s), Some(_)) if s.success() => Ok(()),
        (_, _) => Err(error.map_or_else(|| t!("O yt-dlp não conseguiu baixar este vídeo.").to_owned(), |e| tf!("O yt-dlp disse: {e}"))),
    });
}

fn end(grab: &Mutex<Grab>, how: Result<(), String>) {
    if let Ok(mut g) = grab.lock() {
        (g.end, g.pid) = (Some(how), None);
        if let Some(path) = &g.path && g.end == Some(Ok(())) {
            if let Err(e) = system::fileinfo::mark_downloaded(path, &g.url) {
                eprintln!("{} was not marked: {e}", path.display());
            }
            g.total = std::fs::metadata(path).map_or(g.done, |m| m.len());
            g.done = g.total;
        }
    }
}

/// Ends a program by its number, with what it started.
fn stop(pid: u32) {
    #[cfg(windows)]
    let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    #[cfg(not(windows))]
    let _ = Command::new("kill").arg(pid.to_string()).status();
}

pub fn grab_id(id: &str) -> Option<u64> {
    id.strip_prefix('y')?.parse().ok()
}

impl Downloads {
    pub(crate) fn ytdlp(&self) -> Option<PathBuf> {
        find(&self.kept.ytdlp)
    }

    /// Starts a video of a page.
    pub(crate) fn grab(&mut self, url: String, cx: &mut Context<Self>) -> Outcome {
        let Some(program) = self.ytdlp() else { return failed(t!("O yt-dlp não foi encontrado. Instale-o, ou diga nas Preferências onde ele está.")) };
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return failed(t!("Cole o endereço de uma página com vídeo."));
        }
        let id = self.grabs.iter().map(|g| g.0).max().unwrap_or(0) + 1;
        let folder = self.kept.place("video");
        let grab = Arc::new(Mutex::new(Grab { id, url, folder, ..Grab::default() }));
        self.grabs.push((id, grab.clone()));
        self.go_grab(program, grab, cx);
        done()
    }

    fn go_grab(&self, program: PathBuf, grab: Arc<Mutex<Grab>>, cx: &mut Context<Self>) {
        if let Ok(mut g) = grab.lock() {
            (g.end, g.stopped) = (None, false);
        }
        job(cx, move || {
            if let Ok(folder) = grab.lock().map(|g| g.folder.clone()) {
                let _ = std::fs::create_dir_all(folder);
            }
            run(Command::new(program), &grab)
        }, |this, (), cx| this.tick(cx));
    }

    pub(crate) fn grab_act(&mut self, n: u64, act: &Act, cx: &mut Context<Self>) -> Outcome {
        let Some(grab) = self.grabs.iter().find(|g| g.0 == n).map(|g| g.1.clone()) else { return done() };
        match act {
            Act::Pause { .. } | Act::Remove { .. } => {
                let pid = grab.lock().ok().and_then(|mut g| {
                    g.stopped = true;
                    g.pid
                });
                if let Some(pid) = pid {
                    cx.background_executor().spawn(async move { stop(pid) }).detach();
                }
                if matches!(act, Act::Remove { .. }) {
                    self.grabs.retain(|g| g.0 != n);
                }
            }
            Act::Resume { .. } => {
                // yt-dlp goes on from its own .part file.
                let Some(program) = self.ytdlp() else { return failed(t!("O yt-dlp não foi encontrado. Instale-o, ou diga nas Preferências onde ele está.")) };
                if grab.lock().is_ok_and(|g| g.pid.is_some()) {
                    return failed(t!("O download ainda está parando. Tente em um instante."));
                }
                self.go_grab(program, grab, cx);
            }
            _ => {}
        }
        self.tick(cx);
        done()
    }

    /// The videos of yt-dlp as the list shows them.
    pub(crate) fn grab_items(&self) -> Vec<Item> {
        self.grabs.iter().filter_map(|(id, g)| {
            let g = g.lock().ok()?;
            let name = g.path.as_deref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| g.url.clone());
            let state = match &g.end {
                None => State::Going,
                Some(Ok(())) if g.stopped => State::Paused,
                Some(Ok(())) => State::Whole,
                Some(Err(e)) => State::Failed(e.clone()),
            };
            Some(Item {
                id: format!("y{id}"), name, path: g.path.clone().unwrap_or_else(|| g.folder.clone()), done: g.done, total: g.total, state, sort: "video".into(),
                source: url::Url::parse(&g.url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned())).unwrap_or_default(),
                ..Item::default()
            })
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_yt_dlp_are_read() {
        assert_eq!(said("aversum 1024 4096 NA"), Some(Said::Progress(1024, Some(4096))));
        assert_eq!(said("aversum 10 NA 99.5"), Some(Said::Progress(10, Some(99))));
        assert_eq!(said("aversum-file C:\\V\\a [x].mp4"), Some(Said::File(PathBuf::from("C:\\V\\a [x].mp4"))));
        assert_eq!(said("ERROR: [generic] Unsupported URL"), Some(Said::Error("[generic] Unsupported URL".into())));
        assert_eq!(said("[youtube] abc: Downloading webpage"), None);
        let a = args("https://v.example/w?v=1", Path::new("V"));
        assert_eq!(&a[a.len() - 2..], ["--", "https://v.example/w?v=1"], "the address is never read as a switch");
    }

    #[test]
    fn a_video_comes_through_a_stand_in_for_yt_dlp() {
        let folder = std::env::temp_dir().join(format!("lioz-ytdlp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("video [x].mp4");
        // It ignores what it is told, as the real one would not, and says what yt-dlp says.
        let command = if cfg!(windows) {
            let script = folder.join("fake.cmd");
            std::fs::write(&script, format!("@echo off\r\necho [generic] Extracting URL\r\necho aversum 5 10 NA\r\necho aversum 10 10 NA\r\necho video> \"{}\"\r\necho aversum-file {}\r\n", file.display(), file.display())).unwrap();
            let mut c = Command::new("cmd");
            c.args(["/D", "/C"]).arg(&script);
            c
        } else {
            let script = folder.join("fake.sh");
            std::fs::write(&script, format!("echo aversum 5 10 NA\necho aversum 10 10 NA\necho video > '{}'\necho 'aversum-file {}'\n", file.display(), file.display())).unwrap();
            let mut c = Command::new("sh");
            c.arg(&script);
            c
        };
        let grab = Mutex::new(Grab { id: 1, url: "https://v.example/w?v=1".into(), folder: folder.clone(), ..Grab::default() });
        run(command, &grab);
        let g = grab.into_inner().unwrap();
        assert_eq!(g.end, Some(Ok(())));
        assert_eq!(g.path.as_deref(), Some(file.as_path()));
        assert!(g.done > 0 && g.done == g.total);

        let failing = if cfg!(windows) {
            let script = folder.join("bad.cmd");
            std::fs::write(&script, "@echo off\r\necho ERROR: Unsupported URL 1>&2\r\nexit /b 1\r\n").unwrap();
            let mut c = Command::new("cmd");
            c.args(["/D", "/C"]).arg(&script);
            c
        } else {
            let mut c = Command::new("sh");
            c.args(["-c", "echo 'ERROR: Unsupported URL' >&2; exit 1"]);
            c
        };
        let grab = Mutex::new(Grab { id: 2, url: "https://v.example/x".into(), folder: folder.clone(), ..Grab::default() });
        run(failing, &grab);
        assert_eq!(grab.into_inner().unwrap().end, Some(Err("O yt-dlp disse: Unsupported URL".into())));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
