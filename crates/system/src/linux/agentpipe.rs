//! The door for agents, as a socket in a folder that only this user can enter.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::{DirBuilderExt, MetadataExt, PermissionsExt}, net::{UnixListener, UnixStream}},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

/// A line that is longer is not read.
pub const LONGEST: usize = 8 << 20;
const PATIENCE: Duration = Duration::from_secs(30);

/// None when the folder is not ours alone, for then another user could stand at the door.
fn folder() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("suite-agents");
    if !dir.is_dir() {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).ok()?;
    }
    let is = fs::symlink_metadata(&dir).ok()?;
    // SAFETY: it only returns a value.
    let me = unsafe { libc::getuid() };
    (is.is_dir() && is.uid() == me && is.permissions().mode() & 0o077 == 0).then_some(dir)
}

fn line(from: &UnixStream) -> Option<String> {
    let mut text = String::new();
    BufReader::new(from.take(LONGEST as u64)).read_line(&mut text).ok()?;
    text.ends_with('\n').then(|| text.trim_end().to_owned())
}

/// Answers every line that comes, each on a thread of its own. Only returns when the door cannot be opened. Whether the one who asked is
/// gone is not told here: nothing waits for the user on this system.
pub fn serve(name: &str, answer: impl Fn(&str, &dyn Fn() -> bool) -> String + Send + Sync + 'static) -> bool {
    let Some(path) = folder().map(|d| d.join(name)) else { return false };
    // What a process with this number left behind.
    let _ = fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { return false };
    let answer = Arc::new(answer);
    for stream in listener.incoming().flatten() {
        let answer = answer.clone();
        std::thread::spawn(move || {
            let _ = stream.set_read_timeout(Some(PATIENCE));
            let _ = stream.set_write_timeout(Some(PATIENCE));
            if let Some(asked) = line(&stream) {
                let _ = (&stream).write_all((answer(&asked, &|| false) + "\n").as_bytes());
            }
        });
    }
    true
}

pub fn ask(name: &str, text: &str, limit: Duration, _stop: &dyn Fn() -> bool) -> Option<String> {
    let stream = UnixStream::connect(folder()?.join(name)).ok()?;
    stream.set_read_timeout(Some(limit)).ok()?;
    stream.set_write_timeout(Some(limit)).ok()?;
    (&stream).write_all((text.to_owned() + "\n").as_bytes()).ok()?;
    line(&stream)
}

/// Whether the process whose number ends the name is there. It may not answer yet.
fn lives(name: &str) -> bool {
    name.rsplit('-').next().is_some_and(|n| std::path::Path::new("/proc").join(n).exists())
}

/// The doors whose name starts so and that somebody answers. One whose process is gone is cleared away.
pub fn names(start: &str) -> Vec<String> {
    let Some(all) = folder().and_then(|d| fs::read_dir(d).ok()) else { return Vec::new() };
    all.flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, path)| {
            let answers = name.starts_with(start) && UnixStream::connect(path).is_ok();
            if name.starts_with(start) && !answers && !lives(name) {
                let _ = fs::remove_file(path);
            }
            answers
        })
        .map(|(name, _)| name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_answered() {
        if folder().is_none() {
            return;
        }
        let name = format!("test-{}", std::process::id());
        let served = name.clone();
        std::thread::spawn(move || serve(&served, |asked, _| format!("{asked}!")));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(ask(&name, "oi", Duration::from_secs(2), &|| false).as_deref(), Some("oi!"));
        assert_eq!(names(&name), [name]);
    }
}
