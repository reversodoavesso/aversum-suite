//! What `rf-linux` leaves out and the suite asks for. Where a desktop has a program for it, that program is asked; without it nothing
//! happens, or [`crate::offers`] says so before.

use std::{path::PathBuf, process::{Command, Stdio}};

pub mod agentpipe;
pub mod dock;
pub mod fonts;
pub mod seal;

/// Window pixel capture for agents. Not implemented on Linux yet.
pub mod window_capture;
/// MP4 encoder stub on Linux.
pub mod film;

fn quiet(program: &str, args: &[&str]) -> Command {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// What a program prints, when it ends well.
fn says(program: &str, args: &[&str]) -> Option<String> {
    let done = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

/// As the system has it, with its domain when it has one.
pub(crate) fn host_name() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: the call writes in a place of ours, whose size it is told.
    let told = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } == 0;
    let name = std::ffi::CStr::from_bytes_until_nul(&name).ok()?;
    told.then(|| name.to_string_lossy().into_owned())
}

/// One copy of a program, decided by a lock beside its socket. Who holds the lock has the socket, also before it answers there.
pub mod single_instance {
    use std::{
        io::{BufRead, BufReader, ErrorKind, Write}, os::unix::net::UnixStream, path::PathBuf, sync::{Mutex, PoisonError}, thread::sleep,
        time::{Duration, Instant},
    };

    use crate::{held::{Held, hold}, line::{fold, unfold}};
    pub use rf_linux::single_instance::*;

    /// How long the first copy may take to answer: it does when its window is open.
    const PATIENCE: Duration = Duration::from_secs(8);

    /// The programs that run in this process without being the first. Their socket is of another.
    static BESIDE: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// Keep it for the life of the process.
    pub struct InstanceGuard {
        _held: Option<Held>,
    }

    pub enum Role {
        Primary(InstanceGuard),
        Forwarded,
    }

    /// The same place as in `rf-linux`.
    fn place(app: &str, end: &str) -> PathBuf {
        // SAFETY: it only returns a value.
        let user = unsafe { libc::getuid() };
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        dir.join(format!("{app}-{user}.{end}"))
    }

    /// The first copy of `app` takes its socket. A later one hands `message` to it and is told to end.
    pub fn acquire_app(app: &str, message: &str) -> Role {
        acquire(app, message, PATIENCE)
    }

    fn acquire(app: &str, message: &str, patience: Duration) -> Role {
        let (lock, until) = (place(app, "lock"), Instant::now() + patience);
        loop {
            let held = match hold(&lock, false) {
                Ok(held) => Some(held),
                // Another has it, or let it go at this moment.
                Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::NotFound && lock.parent().is_some_and(|dir| dir.is_dir()) => {
                    if hand_over(app, message, until) {
                        return Role::Forwarded;
                    }
                    if Instant::now() >= until {
                        // It hangs. This one runs on its own, as on Windows, and leaves the socket alone.
                        BESIDE.lock().unwrap_or_else(PoisonError::into_inner).push(app.to_owned());
                        return Role::Primary(InstanceGuard { _held: None });
                    }
                    sleep(Duration::from_millis(50));
                    continue;
                }
                // No lock can be had in this folder.
                Err(_) => None,
            };
            rf_linux::handover::bind(app);
            return Role::Primary(InstanceGuard { _held: held });
        }
    }

    /// Whether the first copy took it. Once sent, its answer is waited for: the line stays in the socket, and a second one would be done twice.
    fn hand_over(app: &str, message: &str, until: Instant) -> bool {
        let Ok(stream) = UnixStream::connect(place(app, "sock")) else { return false };
        let left = Some(until.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
        let mut answer = String::new();
        stream.set_write_timeout(left).is_ok()
            && stream.set_read_timeout(left).is_ok()
            && (&stream).write_all((fold(message) + "\n").as_bytes()).is_ok()
            && BufReader::new(&stream).read_line(&mut answer).is_ok()
            && answer.trim() == "ok"
    }

    /// Whether a running `app` took it.
    pub fn send_to(app: &str, message: &str) -> bool {
        rf_linux::single_instance::send_to(app, &fold(message))
    }

    /// Every message that comes to `app`, whole, on a thread of its own.
    pub fn serve_app(app: &str, on_message: impl Fn(String) + Send + Sync + 'static) {
        if !BESIDE.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|a| a == app) {
            rf_linux::single_instance::serve_app(app, move |line| on_message(unfold(&line)));
        }
    }

    /// Whether it answers at its socket. Nothing is sent.
    pub fn app_runs(app: &str) -> bool {
        UnixStream::connect(place(app, "sock")).is_ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::mpsc;

        #[test]
        fn several_lines_reach_a_first_copy_that_is_slow_to_answer() {
            let app = format!("suite-test-one-{}", std::process::id());
            let Role::Primary(first) = acquire_app(&app, "") else { panic!("nobody else runs") };
            let (tell, heard) = mpsc::channel();
            let served = app.clone();
            let slow = std::thread::spawn(move || {
                sleep(Duration::from_millis(300));
                serve_app(&served, move |told| {
                    let _ = tell.send(told);
                });
            });
            assert!(matches!(acquire_app(&app, "/a b\n/c\\n"), Role::Forwarded));
            slow.join().unwrap();
            assert_eq!(heard.recv_timeout(Duration::from_secs(2)).unwrap(), "/a b\n/c\\n");
            assert!(send_to(&app, "--into=/x\nhttps://a.example"));
            assert_eq!(heard.recv_timeout(Duration::from_secs(2)).unwrap(), "--into=/x\nhttps://a.example");
            assert!(heard.try_recv().is_err(), "each came once");
            drop(first);
            assert!(!place(&app, "lock").exists());
            let _ = std::fs::remove_file(place(&app, "sock"));
        }

        #[test]
        fn one_that_gets_no_answer_leaves_the_socket_to_the_first() {
            use std::os::unix::fs::MetadataExt;
            let app = format!("suite-test-hung-{}", std::process::id());
            let socket = place(&app, "sock");
            let Role::Primary(_first) = acquire_app(&app, "") else { panic!("nobody else runs") };
            let before = std::fs::metadata(&socket).unwrap().ino();
            assert!(matches!(acquire(&app, "x", Duration::from_millis(200)), Role::Primary(InstanceGuard { _held: None })));
            serve_app(&app, |_| {});
            assert_eq!(std::fs::metadata(&socket).unwrap().ino(), before);
            let _ = std::fs::remove_file(socket);
        }
    }
}

pub mod fileops {
    use super::*;
    pub use rf_linux::fileops::*;

    /// Whether the trash takes it. Here what it does not take is an error, and nothing is deleted for good instead.
    pub fn recycles(_: &Path) -> bool {
        true
    }

    /// Every one of them, or an error. To the trash, or for good. Where each went is not told.
    pub fn shell_delete_quiet(paths: &[PathBuf], recycle: bool) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
        anyhow::ensure!(delete(paths, !recycle)?, "it was stopped");
        Ok(Vec::new())
    }
}

pub mod encoding {
    pub use rf_linux::encoding::*;

    /// Where Windows-1252 differs from Latin-1: the bytes from 0x80 to 0x9F. The five it leaves out are themselves, as on Windows.
    const APART: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
        '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];

    /// Files that are not Unicode are read as Windows-1252, the most common of the old encodings.
    pub fn decode_ansi(raw: &[u8]) -> Option<String> {
        Some(raw.iter().map(|&b| if let 0x80..=0x9F = b { APART[usize::from(b - 0x80)] } else { char::from(b) }).collect())
    }

    /// `None` when there is no byte for a letter.
    pub fn encode_ansi(text: &str) -> Option<Vec<u8>> {
        text.chars().map(|c| match u8::try_from(u32::from(c)) {
            Ok(b) if !(0x80..=0x9F).contains(&b) => Some(b),
            _ => APART.iter().position(|a| *a == c).map(|i| 0x80 + i as u8),
        }).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn every_byte_goes_back_as_it_came() {
            let all: Vec<u8> = (0..=255).collect();
            assert_eq!(encode_ansi(&decode_ansi(&all).unwrap()).unwrap(), all);
            assert_eq!(encode_ansi("5 €").unwrap(), b"5 \x80");
            assert!(encode_ansi("日本").is_none());
        }
    }
}

/// The sounds of the desktop's theme.
pub mod sound {
    use super::quiet;
    use std::{process::Child, sync::{Mutex, PoisonError}, time::Duration};

    /// Which alarm rings, counted so that an old one knows it is over, and its sound.
    static RINGING: Mutex<(u64, Option<Child>)> = Mutex::new((0, None));

    fn play(name: &str) -> Option<Child> {
        quiet("canberra-gtk-play", &["-i", name]).spawn().ok()
    }

    pub fn notify() {
        once("message-new-instant");
    }

    pub fn error() {
        once("dialog-error");
    }

    fn once(name: &'static str) {
        std::thread::spawn(move || play(name).map(|mut sound| sound.wait()));
    }

    /// Over and over until [`silence`], or until this program ends.
    pub fn alarm() {
        silence();
        let mine = RINGING.lock().unwrap_or_else(PoisonError::into_inner).0;
        std::thread::spawn(move || loop {
            let mut now = RINGING.lock().unwrap_or_else(PoisonError::into_inner);
            if now.0 != mine {
                return;
            }
            match &mut now.1 {
                None => match play("alarm-clock-elapsed") {
                    Some(sound) => now.1 = Some(sound),
                    None => return,
                },
                Some(sound) => match sound.try_wait() {
                    Ok(None) => {}
                    Ok(Some(done)) if done.success() => now.1 = None,
                    _ => return,
                },
            }
            drop(now);
            std::thread::sleep(Duration::from_millis(200));
        });
    }

    pub fn silence() {
        let mut now = RINGING.lock().unwrap_or_else(PoisonError::into_inner);
        now.0 += 1;
        if let Some(mut sound) = now.1.take() {
            let _ = sound.kill();
            let _ = sound.wait();
        }
    }
}

pub mod toasts {
    use super::dock::clock::{ClockTime, local};

    pub fn local_clock(unix: i64) -> Option<ClockTime> {
        local(unix, 0)
    }

    /// The notices of the whole desktop. Only GNOME's is known.
    pub mod mute {
        use crate::linux::{quiet, says};

        const WHERE: [&str; 2] = ["org.gnome.desktop.notifications", "show-banners"];

        fn asked() -> Option<String> {
            says("gsettings", &["get", WHERE[0], WHERE[1]])
        }

        pub fn known() -> bool {
            static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            let gnome = || std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_lowercase().split(':').any(|d| d == "gnome"));
            *KNOWN.get_or_init(|| gnome() && asked().is_some())
        }

        pub fn banners_enabled() -> bool {
            asked().is_none_or(|a| a != "false")
        }

        pub fn set_banners_enabled(on: bool) -> bool {
            let to = if on { "true" } else { "false" };
            quiet("gsettings", &["set", WHERE[0], WHERE[1], to]).status().is_ok_and(|s| s.success())
        }
    }
}

/// Text as a picture. There is none here yet: [`crate::Need::Letters`].
pub mod text_mask {
    pub struct Mask {
        pub width: usize,
        pub height: usize,
        pub cover: Vec<u8>,
    }

    pub fn draw(_text: &str, _font: &str, _size: i32) -> Option<Mask> {
        None
    }

    pub fn edge(size: i32) -> i32 {
        size / 4 + 1
    }
}

/// Puts a PNG in the clipboard, with the program of the session's kind. It goes through a pipe: no other user can read it on the way.
pub fn picture_to_clipboard(png: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut command = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        quiet("wl-copy", &["--type", "image/png"])
    } else {
        quiet("xclip", &["-selection", "clipboard", "-t", "image/png"])
    };
    let mut program = command.stdin(Stdio::piped()).spawn()?;
    // The pipe closes at the end of the line, which tells the program that this is all.
    let sent = program.stdin.take().map_or(Ok(()), |mut pipe| pipe.write_all(png));
    let done = program.wait()?;
    if done.success() { sent } else { Err(std::io::Error::other(done.to_string())) }
}
