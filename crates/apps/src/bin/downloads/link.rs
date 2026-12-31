//! A file from an address of the web. What has come is kept in a file beside its place, so that a download goes on from where it
//! stopped, also after the program was closed.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use ureq::ResponseExt;

/// Beside the final name, while it is not whole.
const PART: &str = "part";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub id: u64,
    pub url: String,
    /// Chosen for this one alone. Empty is the usual folder.
    pub folder: PathBuf,
    /// Its category. Empty until the server told its name, when the user chose none.
    pub sort: String,
    /// The file as it is now: with [`PART`] at its end until it is whole. Empty before the server answered.
    pub path: PathBuf,
    pub total: u64,
    pub whole: bool,
    /// What the server calls this version of the file. One that changed is taken again from its start.
    pub tag: String,
    /// While it is taken in several stretches at once. Empty is from the start to the end.
    pub parts: Vec<Stretch>,
    /// When it became whole, in milliseconds since 1970.
    pub ended: i64,
    /// Other addresses of the same file, tried in turn when one fails: from a Metalink.
    pub mirrors: Vec<String>,
    /// Its name from a Metalink, for before the server says one.
    pub named: String,
    /// The hash the file must have, as `sha256:hex` or `sha512:hex`. Empty is not checked.
    pub sum: String,
    /// The hash of the whole file, once it was asked for or `sum` was given.
    pub hash: String,
    /// Bytes a second for this one alone. 0 is only the limit of all.
    pub limit: u64,
    /// Of a video of HLS: the pieces that are whole, and the bytes they take.
    pub segment: usize,
    pub mark: u64,
    /// It waits for its turn, or goes now. False is stopped by the user.
    pub queued: bool,
    /// Its place in the queue: the lower goes first.
    pub order: i64,
}

impl Kept {
    /// Bytes on the disk. Reads it.
    pub fn had(&self) -> u64 {
        if self.parts.is_empty() { fs::metadata(&self.path).map_or(0, |m| m.len()) } else { self.parts.iter().map(|p| p.done).sum() }
    }

    pub fn name(&self) -> String {
        let name = if self.path.as_os_str().is_empty() { name_in(&self.url) } else { file_name(&self.path) };
        if self.whole { name } else { name.strip_suffix(&format!(".{PART}")).map(str::to_owned).unwrap_or(name) }
    }
}

/// What the thread that downloads shares with the window.
#[derive(Default)]
pub struct Run {
    pub stop: AtomicBool,
    pub done: AtomicU64,
    /// Its own limit, in bytes a second: it may change while it goes.
    pub own: AtomicU64,
    /// How many times a failure that may pass is tried again. 0 in the tests that look at one failure.
    pub tries: u32,
    /// The folders of the categories.
    pub places: Option<crate::sort::Places>,
    /// The newest state, and how it ended.
    pub now: Mutex<(Kept, Option<Result<(), String>>)>,
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The longest name, by [`size`]. A file system takes 255: the rest is for " (2)" and [`PART`].
const LONGEST: usize = 180;
/// An ending longer than this is not the kind of the file.
const ENDING: usize = 20;

/// What a letter takes of [`LONGEST`]. Only Windows does not count the bytes of a name.
fn size(c: char) -> usize {
    if cfg!(windows) { 1 } else { c.len_utf8() }
}

/// `name` in `most` at the most, by `size`, cut before its extension.
fn shorten(name: &str, most: usize, size: impl Fn(char) -> usize) -> String {
    let long = |text: &str| text.chars().map(&size).sum::<usize>();
    if long(name) <= most {
        return name.into();
    }
    let (stem, end) = name.split_at(name.rfind('.').filter(|i| *i > 0 && long(&name[*i..]) <= ENDING).unwrap_or(name.len()));
    let mut left = most.saturating_sub(long(end));
    let stem: String = stem.chars().map_while(|c| {
        left = left.checked_sub(size(c))?;
        Some(c)
    }).collect();
    format!("{}{end}", stem.trim_end_matches(['.', ' ']))
}

/// Only what can be the name of a file here, whatever the server says.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = last.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let name = shorten(name.trim_end_matches(['.', ' ']).trim_start(), LONGEST, size);
    let name = name.as_str();
    // Names of devices since the days of DOS.
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    match name {
        "" => "download".into(),
        n if device => format!("_{n}"),
        n => n.into(),
    }
}

/// The name in an address, for before the server says a better one.
pub fn name_in(url: &str) -> String {
    let last = url::Url::parse(url).ok().and_then(|u| u.path_segments().and_then(|mut s| s.next_back().map(str::to_owned))).unwrap_or_default();
    safe_name(&apps::words::unescape(&last))
}

/// The name in a `Content-Disposition`, where the form with an encoding wins.
fn name_said(header: &str) -> Option<String> {
    let field = |key: &str| {
        header.split(';').map(str::trim).find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.trim().eq_ignore_ascii_case(key).then(|| v.trim().trim_matches('"').to_owned())
        })
    };
    field("filename*").and_then(|v| v.rsplit("''").next().map(apps::words::unescape)).or_else(|| field("filename")).filter(|n| !n.is_empty()).map(|n| safe_name(&n))
}

/// `name` in `folder`, or "name (2)" and so on: no file that is there is written over.
pub fn free(folder: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let (stem, end) = match name.rfind('.').filter(|i| *i > 0) {
        Some(i) => name.split_at(i),
        None => (name, ""),
    };
    std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{stem} ({n}){end}"))).map(|n| folder.join(n)).find(|p| !taken(p)).expect("the numbers do not end")
}

pub(crate) fn part_of(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.{PART}", path.display()))
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build().into()
}

/// Files from this size on are taken in [`WAYS`] stretches at the same time, when the server allows it.
const SPLIT_FROM: u64 = 16 * 1024 * 1024;
const WAYS: u64 = 4;
/// A connection that ended its stretch takes half of the one with the most left, when that is twice this much or more.
const STEAL_FROM: u64 = 2 * 1024 * 1024;
/// The most stretches one file is taken in.
const MOST_STRETCHES: usize = 16;
/// Times a failure that may pass is tried again, and the longest wait between them.
pub const TRIES: u32 = 6;
const LONGEST_WAIT: Duration = Duration::from_secs(10 * 60);

/// How a try ended badly.
#[derive(Debug)]
pub(crate) enum Fail {
    /// Trying again does not help.
    Final(String),
    /// It may pass: the network or the server. With the wait the server asked for.
    Again(String, Option<Duration>),
}

impl From<String> for Fail {
    fn from(why: String) -> Self {
        Fail::Final(why)
    }
}


/// The wait a `Retry-After` asks for: seconds, or a date.
fn retry_after(said: &str, now: jiff::Timestamp) -> Option<Duration> {
    let said = said.trim();
    if let Ok(seconds) = said.parse::<u64>() {
        return Some(Duration::from_secs(seconds).min(LONGEST_WAIT));
    }
    let at = jiff::fmt::rfc2822::parse(said).ok()?.timestamp();
    Some(Duration::try_from(at.duration_since(now)).unwrap_or_default().min(LONGEST_WAIT))
}

/// The wait before try `n` (from 1), when the server said none: 1, 2, 4... seconds, a minute at the most.
fn backoff(n: u32) -> Duration {
    Duration::from_secs(1u64 << n.saturating_sub(1).min(6)).min(Duration::from_secs(60))
}

/// Whether an answer of the server is one that may pass.
fn passing(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

/// What the server answered, as a failure.
pub(crate) fn refused(answer: &ureq::http::Response<ureq::Body>) -> Fail {
    let status = answer.status().as_u16();
    match status {
        404 | 410 => Fail::Final(t!("O arquivo não existe mais neste endereço.").into()),
        401 | 403 => Fail::Final(t!("O servidor não deixa baixar este arquivo sem entrar no site.").into()),
        s if passing(s) => Fail::Again(tf!("O servidor respondeu com o erro {s}."), header(answer, "retry-after").and_then(|r| retry_after(&r, jiff::Timestamp::now()))),
        s => Fail::Final(tf!("O servidor respondeu com o erro {s}.")),
    }
}

/// Whether bytes of the file may come from where they came before: the same version, or a hash that will tell at the end.
fn trusted(kept: &Kept) -> bool {
    !kept.tag.is_empty() || !kept.sum.is_empty()
}

/// Asks for the version that was begun, where the server can tell. With a hash to check, the mirrors may differ in their tags.
fn same(ask: ureq::RequestBuilder<ureq::typestate::WithoutBody>, kept: &Kept) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    if kept.tag.is_empty() || !kept.sum.is_empty() { ask } else { ask.header("if-range", &kept.tag) }
}

/// A stretch of a file that is taken by itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stretch {
    pub start: u64,
    pub end: u64,
    /// Bytes of it that are on the disk.
    pub done: u64,
    /// A connection is on it.
    #[serde(skip)]
    pub live: bool,
}

impl Stretch {
    fn whole(&self) -> bool {
        self.start + self.done >= self.end
    }
}

/// `total` in equal stretches, the last with what is left over.
fn split(total: u64) -> Vec<Stretch> {
    let each = total / WAYS;
    (0..WAYS).map(|i| Stretch { start: i * each, end: if i + 1 == WAYS { total } else { (i + 1) * each }, ..Stretch::default() }).collect()
}

/// Take the file. Runs on a thread of its own and ends when the file is whole, when it fails or when `run.stop` is set. A failure
/// that may pass is tried again, after a longer wait each time, on the next mirror when there are any.
pub fn fetch(folder: &Path, limit: impl Fn() -> u64 + Sync, run: &Run) {
    let own = |all: u64| match (all, run.own.load(Relaxed)) {
        (0, mine) => mine,
        (all, 0) => all,
        (all, mine) => all.min(mine),
    };
    let limit = || own(limit());
    let mut tried = 0;
    let end = loop {
        match take(folder, &limit, run, SPLIT_FROM, STEAL_FROM) {
            Ok(()) => break Ok(()),
            Err(Fail::Final(why)) => break Err(why),
            Err(Fail::Again(why, after)) => {
                tried += 1;
                if tried > run.tries || run.stop.load(Relaxed) {
                    break Err(why);
                }
                next_mirror(run);
                let until = std::time::Instant::now() + after.unwrap_or_else(|| backoff(tried));
                while std::time::Instant::now() < until && !run.stop.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                if run.stop.load(Relaxed) {
                    break Ok(());
                }
            }
        }
    }.map_err(|e| e.trim().to_owned());
    if let Ok(mut now) = run.now.lock() {
        now.0.parts.iter_mut().for_each(|p| p.live = false);
        now.1 = Some(end);
    }
}

pub(crate) type Limit<'a> = &'a (dyn Fn() -> u64 + Sync);

fn header(answer: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    answer.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
}

/// Whether the answer holds the bytes from `from` on.
fn starts_at(answer: &ureq::http::Response<ureq::Body>, from: u64) -> bool {
    answer.status().as_u16() == 206 && header(answer, "content-range").is_some_and(|r| r.trim_start_matches("bytes").trim().starts_with(&format!("{from}-")))
}

/// The next address of the file, when it has more than one.
fn next_mirror(run: &Run) {
    if let Ok(mut now) = run.now.lock() && !now.0.mirrors.is_empty() {
        let next = now.0.mirrors.remove(0);
        let was = std::mem::replace(&mut now.0.url, next);
        now.0.mirrors.push(was);
    }
}

fn take(folder: &Path, limit: Limit, run: &Run, split_from: u64, steal: u64) -> Result<(), Fail> {
    let mut kept = run.now.lock().map_err(|e| e.to_string())?.0.clone();
    // While its disk is away, how far it was stays written down. A folder that was only deleted is made again.
    if !kept.path.as_os_str().is_empty() && let Err(e) = fs::metadata(&kept.path) {
        let made = fs::create_dir_all(kept.path.parent().unwrap_or(folder));
        if e.kind() != std::io::ErrorKind::NotFound || made.is_err() {
            return Err(Fail::Final(t!("A pasta deste download não está acessível. Ligue o disco e continue.").into()));
        }
    }
    if crate::hls::is(&kept.url) {
        return crate::hls::take(folder, limit, run);
    }
    if !kept.parts.is_empty() {
        let there = fs::metadata(&kept.path).is_ok_and(|m| m.len() == kept.total);
        if there && trusted(&kept) && stretches(&kept, None, limit, run, steal)? {
            return finish(folder, run);
        }
        // The file is another one now, or what was here is gone.
        kept = run.now.lock().map_err(|e| e.to_string())?.0.clone();
        (kept.parts, kept.tag, kept.total) = (Vec::new(), String::new(), 0);
        tell(run, &kept);
    }
    let have = if kept.path.as_os_str().is_empty() || !trusted(&kept) { 0 } else { fs::metadata(&kept.path).map_or(0, |m| m.len()) };
    let mut ask = agent().get(&kept.url);
    let go_on = have > 0;
    if go_on {
        ask = same(ask.header("range", format!("bytes={have}-")), &kept);
    }
    let answer = ask.call().map_err(|e| Fail::Again(tf!("O servidor não respondeu: {e}"), None))?;
    let status = answer.status().as_u16();
    let said = |name: &str| header(&answer, name);
    let length = said("content-length").and_then(|l| l.parse::<u64>().ok()).unwrap_or(0);
    let from = match status {
        206 if go_on && starts_at(&answer, have) => have,
        // A server that does not take ranges gives it all again.
        200 => 0,
        // It was whole already, and only its last step was missing.
        416 if go_on && have == kept.total => have,
        _ => return Err(refused(&answer)),
    };
    // A strong tag or a date; a weak tag does not promise the same bytes.
    kept.tag = said("etag").filter(|t| !t.starts_with("W/")).or_else(|| said("last-modified")).unwrap_or_default();
    if status != 416 {
        kept.total = if length > 0 { from + length } else { 0 };
    }
    let mut file = if kept.path.as_os_str().is_empty() {
        let named = (!kept.named.is_empty()).then(|| safe_name(&kept.named));
        let name = named.or_else(|| said("content-disposition").and_then(|h| name_said(&h))).unwrap_or_else(|| name_in(&answer.get_uri().to_string()));
        let mut into = folder.to_owned();
        if let Some(places) = &run.places {
            let (sort, place) = places.of(&name, &kept.sort);
            kept.sort = sort;
            if kept.folder.as_os_str().is_empty() {
                into = place;
            }
        }
        fs::create_dir_all(&into).map_err(|e| tf!("A pasta não pôde ser criada: {e}"))?;
        let path = part_of(&free(&into, &name, |p| p.exists() || part_of(p).exists()));
        let file = OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| tf!("O arquivo não pôde ser criado: {e}"))?;
        kept.path = path;
        file
    } else {
        fs::create_dir_all(kept.path.parent().unwrap_or(folder)).map_err(|e| tf!("A pasta não pôde ser criada: {e}"))?;
        OpenOptions::new().write(true).create(true).truncate(false).open(&kept.path).map_err(|e| tf!("O arquivo não pôde ser aberto: {e}"))?
    };
    file.set_len(from).and_then(|()| file.seek(SeekFrom::Start(from))).map_err(|e| e.to_string())?;
    run.done.store(from, Relaxed);

    let coded = said("content-encoding").is_some_and(|c| !c.eq_ignore_ascii_case("identity"));
    let ranges = said("accept-ranges").is_some_and(|r| r.eq_ignore_ascii_case("bytes"));
    if from == 0 && kept.total >= split_from.max(WAYS) && ranges && !coded && trusted(&kept) {
        // Without this, the first byte written near the end makes the disk fill everything before it with zeros.
        if let Err(e) = system::disk::sparse(&file) {
            eprintln!("{} is written whole: {e}", kept.path.display());
        }
        file.set_len(kept.total).map_err(|e| tf!("O disco não aceitou o arquivo: {e}"))?;
        drop(file);
        kept.parts = split(kept.total);
        tell(run, &kept);
        if !stretches(&kept, Some(Box::new(answer.into_body().into_reader())), limit, run, steal)? {
            // The next try begins it again.
            return Err(Fail::Again(t!("O arquivo mudou no servidor durante o download. Continue para baixar de novo.").into(), Some(Duration::ZERO)));
        }
        return finish(folder, run);
    }
    tell(run, &kept);
    if status != 416 {
        copy(answer.into_body().into_reader(), &mut file, limit, run)?;
    }
    if run.stop.load(Relaxed) {
        return Ok(());
    }
    if kept.total > 0 && run.done.load(Relaxed) != kept.total {
        return Err(Fail::Again(t!("A conexão caiu no meio. Continue para baixar o resto.").into(), None));
    }
    finish(folder, run)
}

/// A hash that was given, read: its kind and its letters. `sha256:`, `sha-512 `, or only the letters, whose length tells the kind.
pub fn sum_said(text: &str) -> Option<(Kind, String)> {
    let text = text.trim().to_ascii_lowercase();
    let (kind, hex) = match text.split_once([':', ' ', '=']) {
        Some((k, h)) => (Some(k.replace('-', "")), h.trim().to_owned()),
        None => (None, text.clone()),
    };
    let kind = match (kind.as_deref(), hex.len()) {
        (Some("sha256") | None, 64) => Kind::Sha256,
        (Some("sha512") | None, 128) => Kind::Sha512,
        _ => return None,
    };
    hex.chars().all(|c| c.is_ascii_hexdigit()).then_some((kind, hex))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sha256,
    Sha512,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Sha256 => "sha256",
            Kind::Sha512 => "sha512",
        }
    }
}

/// The hash of a file, as `kind:letters`. Reads it whole: never on the thread of the window.
pub fn hash_file(path: &Path, kind: Kind, stop: &AtomicBool) -> std::io::Result<String> {
    fn read<D: sha2::Digest>(mut file: File, stop: &AtomicBool) -> std::io::Result<String> {
        let (mut digest, mut buffer) = (D::new(), vec![0u8; 1024 * 1024]);
        loop {
            if stop.load(Relaxed) {
                return Err(std::io::Error::other("stopped"));
            }
            match file.read(&mut buffer)? {
                0 => return Ok(digest.finalize().iter().map(|b| format!("{b:02x}")).collect()),
                n => digest.update(&buffer[..n]),
            }
        }
    }
    let file = File::open(path)?;
    let hex = match kind {
        Kind::Sha256 => read::<sha2::Sha256>(file, stop)?,
        Kind::Sha512 => read::<sha2::Sha512>(file, stop)?,
    };
    Ok(format!("{}:{hex}", kind.name()))
}

pub(crate) fn tell(run: &Run, kept: &Kept) {
    if let Ok(mut now) = run.now.lock() {
        now.0 = kept.clone();
    }
}


/// Give the file its final name, once its hash is the one it should have.
pub(crate) fn finish(folder: &Path, run: &Run) -> Result<(), Fail> {
    if run.stop.load(Relaxed) {
        return Ok(());
    }
    let mut kept = run.now.lock().map_err(|e| e.to_string())?.0.clone();
    OpenOptions::new().write(true).open(&kept.path).and_then(|f| f.sync_all()).map_err(|e| e.to_string())?;
    if let Some((kind, want)) = sum_said(&kept.sum) {
        let got = hash_file(&kept.path, kind, &run.stop).map_err(|e| tf!("O arquivo não pôde ser lido: {e}"))?;
        if got != format!("{}:{want}", kind.name()) {
            // What came is not the file: it is begun again on the next try.
            let _ = fs::remove_file(&kept.path);
            (kept.parts, kept.tag, kept.total, kept.path) = (Vec::new(), String::new(), 0, PathBuf::new());
            run.done.store(0, Relaxed);
            tell(run, &kept);
            return Err(Fail::Final(t!("O arquivo baixado não confere com o hash esperado e foi apagado. Continue para baixar de novo.").into()));
        }
        kept.hash = got;
    }
    let name = file_name(&kept.path);
    let whole = free(kept.path.parent().unwrap_or(folder), name.strip_suffix(&format!(".{PART}")).unwrap_or(&name), Path::exists);
    fs::rename(&kept.path, &whole).map_err(|e| Fail::Final(tf!("O arquivo não pôde receber o nome final: {e}")))?;
    if let Err(e) = system::fileinfo::mark_downloaded(&whole, &kept.url) {
        eprintln!("{} was not marked: {e}", whole.display());
    }
    (kept.path, kept.total, kept.whole, kept.parts) = (whole, run.done.load(Relaxed), true, Vec::new());
    tell(run, &kept);
    Ok(())
}

/// How one stretch ended.
enum End {
    /// As far as it goes, or the user stopped it.
    Done,
    /// The server gives another file now.
    Changed,
    Failed(Fail),
}

/// Half of what is left of the live stretch with the most left becomes a stretch of its own, for a connection that is free. Its
/// number, or nothing when no stretch has `least` twice over left.
fn steal(run: &Run, least: u64) -> Option<usize> {
    let mut now = run.now.lock().ok()?;
    let parts = &mut now.0.parts;
    if parts.len() >= MOST_STRETCHES {
        return None;
    }
    let (i, left) = parts.iter().enumerate().filter(|(_, p)| p.live).map(|(i, p)| (i, p.end.saturating_sub(p.start + p.done))).max_by_key(|s| s.1)?;
    if left < least.saturating_mul(2) {
        return None;
    }
    let cut = parts[i].start + parts[i].done + left / 2;
    let end = std::mem::replace(&mut parts[i].end, cut);
    parts.push(Stretch { start: cut, end, done: 0, live: true });
    Some(parts.len() - 1)
}

/// Take what is missing of every stretch at the same time. `first` is an answer that already gives the file from its start. False
/// when the file on the server is not the one that was begun. A connection whose stretch is whole helps the slowest.
fn stretches(kept: &Kept, first: Option<Box<dyn Read + Send>>, limit: Limit, run: &Run, least: u64) -> Result<bool, Fail> {
    run.done.store(kept.parts.iter().map(|p| p.done).sum(), Relaxed);
    let missing: Vec<usize> = (0..kept.parts.len()).filter(|i| !kept.parts[*i].whole()).collect();
    let mut first = first;
    let ends: Vec<End> = std::thread::scope(|s| {
        let threads: Vec<_> = missing.iter().map(|&i| {
            let from = if i == 0 { first.take() } else { None };
            s.spawn(move || {
                let (mut i, mut from) = (i, from);
                loop {
                    let end = stretch(kept, i, from.take(), limit, run);
                    if !matches!(end, End::Done) || run.stop.load(Relaxed) {
                        return end;
                    }
                    match steal(run, least) {
                        Some(next) => i = next,
                        None => return End::Done,
                    }
                }
            })
        }).collect();
        threads.into_iter().map(|t| t.join().unwrap_or_else(|_| End::Failed(Fail::Again(t!("A conexão foi perdida.").into(), None)))).collect()
    });
    if ends.iter().any(|e| matches!(e, End::Changed)) {
        return Ok(false);
    }
    // A server may allow fewer connections than were tried: what is left goes one at a time.
    let count = run.now.lock().map_err(|e| e.to_string())?.0.parts.len();
    for i in 0..count {
        let left = run.now.lock().map_err(|e| e.to_string())?.0.parts.get(i).is_some_and(|p| !p.whole());
        if left && !run.stop.load(Relaxed) {
            match stretch(kept, i, None, limit, run) {
                End::Done => {}
                End::Changed => return Ok(false),
                End::Failed(why) => return Err(why),
            }
        }
    }
    Ok(true)
}

fn stretch(kept: &Kept, i: usize, from: Option<Box<dyn Read + Send>>, limit: Limit, run: &Run) -> End {
    let change = |f: &mut dyn FnMut(&mut Stretch)| if let Ok(mut now) = run.now.lock() && let Some(p) = now.0.parts.get_mut(i) {
        f(p);
    };
    let Some(mine) = run.now.lock().ok().and_then(|n| n.0.parts.get(i).cloned()) else { return End::Failed(Fail::Final(t!("O download foi perdido.").into())) };
    let begin = mine.start + mine.done;
    let from: Box<dyn Read> = match from {
        Some(from) => from,
        None => {
            let url = run.now.lock().map_or_else(|_| kept.url.clone(), |n| n.0.url.clone());
            let ask = same(agent().get(&url).header("range", format!("bytes={begin}-{}", mine.end - 1)), kept);
            match ask.call() {
                Err(e) => return End::Failed(Fail::Again(tf!("O servidor não respondeu: {e}"), None)),
                Ok(answer) if starts_at(&answer, begin) => Box::new(answer.into_body().into_reader()),
                Ok(answer) if matches!(answer.status().as_u16(), 200 | 206 | 416) => return End::Changed,
                Ok(answer) => return End::Failed(refused(&answer)),
            }
        }
    };
    let file = OpenOptions::new().write(true).open(&kept.path).and_then(|mut f| f.seek(SeekFrom::Start(begin)).map(|_| f));
    let mut file = match file {
        Ok(f) => f,
        Err(e) => return End::Failed(Fail::Final(tf!("O arquivo não pôde ser aberto: {e}"))),
    };
    change(&mut |p| p.live = true);
    let (mut from, mut buffer, mut end) = (from.take(mine.end - begin), vec![0u8; 64 * 1024], End::Done);
    while !run.stop.load(Relaxed) {
        let started = std::time::Instant::now();
        let n = match from.read(&mut buffer) {
            Ok(0) => {
                if from.limit() > 0 {
                    end = End::Failed(Fail::Again(t!("A conexão caiu no meio. Continue para baixar o resto.").into(), None));
                }
                break;
            }
            Ok(n) => n,
            Err(e) => {
                end = End::Failed(Fail::Again(tf!("A conexão caiu: {e}. Continue para baixar o resto."), None));
                break;
            }
        };
        // Another connection may have taken the end of this stretch meanwhile.
        let room = run.now.lock().ok().and_then(|now| now.0.parts.get(i).map(|p| p.end.saturating_sub(p.start + p.done))).unwrap_or(0);
        let n = n.min(usize::try_from(room).unwrap_or(usize::MAX));
        if let Err(e) = file.write_all(&buffer[..n]) {
            end = End::Failed(Fail::Final(tf!("O disco não aceitou o arquivo: {e}")));
            break;
        }
        run.done.fetch_add(n as u64, Relaxed);
        change(&mut |p| p.done += n as u64);
        if n as u64 >= room {
            break;
        }
        let others = run.now.lock().map_or(1, |now| now.0.parts.iter().filter(|p| p.live).count().max(1));
        slow(n, limit(), others, started);
    }
    change(&mut |p| p.live = false);
    end
}

/// Wait for as long as `n` bytes take at `most` a second, shared by `ways` connections.
fn slow(n: usize, most: u64, ways: usize, started: std::time::Instant) {
    if most > 0 {
        std::thread::sleep(Duration::from_secs_f64((n * ways) as f64 / most as f64).saturating_sub(started.elapsed()));
    }
}

pub(crate) fn copy(mut from: impl Read, to: &mut File, limit: Limit, run: &Run) -> Result<(), Fail> {
    let mut buffer = vec![0u8; 64 * 1024];
    while !run.stop.load(Relaxed) {
        let started = std::time::Instant::now();
        let n = from.read(&mut buffer).map_err(|e| Fail::Again(tf!("A conexão caiu: {e}. Continue para baixar o resto."), None))?;
        if n == 0 {
            break;
        }
        to.write_all(&buffer[..n]).map_err(|e| Fail::Final(tf!("O disco não aceitou o arquivo: {e}")))?;
        run.done.fetch_add(n as u64, Relaxed);
        slow(n, limit(), 1, started);
    }
    Ok(())
}

/// Start the thread of one download.
pub fn start(kept: Kept, places: crate::sort::Places, limit: Arc<AtomicU64>) -> Arc<Run> {
    let folder = if kept.folder.as_os_str().is_empty() { places.usual.clone() } else { kept.folder.clone() };
    let own = AtomicU64::new(kept.limit);
    let run = Arc::new(Run { now: Mutex::new((kept, None)), places: Some(places), own, tries: TRIES, ..Run::default() });
    let mine = run.clone();
    std::thread::spawn(move || fetch(&folder, || limit.load(Relaxed), &mine));
    run
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_name_from_the_web_cannot_leave_the_folder() {
        for (said, name) in [("../../a.txt", "a.txt"), (r"C:\Windows\b.exe", "b.exe"), ("c:d.txt", "c_d.txt"), ("..", "download"), ("con.txt", "_con.txt"), ("x. ", "x"), ("", "download")] {
            assert_eq!(safe_name(said), name, "{said}");
        }
        assert_eq!(name_in("https://a.example/x/relat%C3%B3rio%20final.pdf?v=2"), "relatório final.pdf");
        assert_eq!(name_in("https://a.example/%2e%2e%2f%2e%2e%2fa.txt"), "a.txt");
        assert_eq!(name_in("https://a.example/"), "download");
    }

    #[test]
    fn a_long_name_fits_and_keeps_its_kind() {
        let long = format!("{}.tar.gz", "日本語の長い名前".repeat(20));
        let short = shorten(&long, 180, char::len_utf8);
        assert!(short.len() <= 180 && short.len() > 170 && short.ends_with(".gz"), "{short}");
        assert!(long.starts_with(short.trim_end_matches(".gz")), "no letter is cut in two");
        let part = part_of(&free(Path::new(""), &short, |p| !p.to_string_lossy().contains("(12)")));
        assert!(part.to_string_lossy().ends_with(" (12).gz.part") && part.as_os_str().len() <= 255);
        // By letters, as on Windows, it is not that long.
        let whole = format!("{}.pdf", "名".repeat(100));
        assert_eq!(shorten(&whole, 180, |_| 1), whole);
        // What comes after a dot is not always the kind of the file.
        assert_eq!(shorten(&format!("a.{}", "é".repeat(200)), 11, char::len_utf8), format!("a.{}", "é".repeat(4)));
        assert!(safe_name(&"ab".repeat(400)).len() == 180 && safe_name(&format!("{}.zip", "x".repeat(400))).ends_with("x.zip"));
    }

    #[test]
    fn the_name_the_server_says() {
        assert_eq!(name_said(r#"attachment; filename="foto 1.jpg""#).as_deref(), Some("foto 1.jpg"));
        assert_eq!(name_said("attachment; filename=\"x.jpg\"; filename*=UTF-8''fot%C3%B3.jpg").as_deref(), Some("fotó.jpg"));
        assert_eq!(name_said("inline"), None);
    }

    #[test]
    fn a_file_that_is_there_is_not_written_over() {
        let there = ["a.tar.gz", "a.tar (2).gz"];
        assert_eq!(free(Path::new("x"), "a.tar.gz", |p| there.contains(&file_name(p).as_str())), Path::new("x").join("a.tar (3).gz"));
    }

    #[test]
    fn a_file_is_split_without_a_hole() {
        let parts = split(1003);
        assert_eq!(parts.len() as u64, WAYS);
        assert!(parts.windows(2).all(|w| w[0].end == w[1].start) && parts[0].start == 0 && parts[3].end == 1003);
    }

    /// A server that answers ranges of `body`, `cut` bytes at most for each, until it was asked `most` times. Gives back the ranges.
    fn ranges(body: Arc<Vec<u8>>, tag: &'static str, cut: usize, most: usize) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/grande.bin", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let answers: Vec<_> = (0..most).map(|_| {
                let (mut s, _) = listener.accept().unwrap();
                let body = body.clone();
                std::thread::spawn(move || {
                    let (mut asked, mut byte) = (Vec::new(), [0u8]);
                    while !asked.ends_with(b"\r\n\r\n") && s.read(&mut byte).unwrap() == 1 {
                        asked.push(byte[0]);
                    }
                    let asked = String::from_utf8(asked).unwrap().to_lowercase();
                    let range = asked.lines().find_map(|l| l.strip_prefix("range: bytes=")).map(str::to_owned);
                    let same = asked.lines().find_map(|l| l.strip_prefix("if-range: ")).is_none_or(|t| t == tag);
                    let (head, from, to) = match range.as_deref().filter(|_| same).and_then(|r| r.split_once('-')) {
                        Some((a, b)) => {
                            let (a, b) = (a.parse::<usize>().unwrap(), b.parse::<usize>().map_or(body.len(), |b| b + 1));
                            (format!("HTTP/1.1 206 Partial Content\r\ncontent-range: bytes {a}-{}/{}\r\n", b - 1, body.len()), a, b)
                        }
                        None => ("HTTP/1.1 200 OK\r\naccept-ranges: bytes\r\n".into(), 0, body.len()),
                    };
                    let _ = s.write_all(format!("{head}content-length: {}\r\netag: {tag}\r\nconnection: close\r\n\r\n", to - from).as_bytes());
                    // (whoever took enough hangs up)
                    let _ = s.write_all(&body[from..to.min(from.saturating_add(cut))]);
                    range.unwrap_or_default()
                })
            }).collect();
            answers.into_iter().map(|a| a.join().unwrap()).collect()
        });
        (url, served)
    }

    fn big() -> Arc<Vec<u8>> {
        Arc::new((0..3_000_001u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect())
    }

    #[test]
    fn a_large_file_comes_in_stretches_and_each_goes_on_where_it_stopped() {
        let folder = std::env::temp_dir().join(format!("lioz-link-ways-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let body = big();
        // Every connection breaks after 100 000 bytes, the first time of asking and the second.
        let (url, served) = ranges(body.clone(), "\"v1\"", 100_000, 5);
        let run = Run { now: Mutex::new((Kept { id: 1, url, ..Kept::default() }, None)), ..Run::default() };
        assert!(take(&folder, &|| 0, &run, 1000, u64::MAX).is_err());
        let asked = served.join().unwrap();
        let mut kept = run.now.lock().unwrap().0.clone();
        assert_eq!(asked.iter().filter(|r| r.is_empty()).count(), 1, "one answer gives the first stretch: {asked:?}");
        assert!(kept.parts.len() == 4 && kept.parts.iter().all(|p| p.done >= 100_000 && !p.whole()), "{:?}", kept.parts);
        assert_eq!(kept.had(), run.done.load(Relaxed));

        let (url, served) = ranges(body.clone(), "\"v1\"", usize::MAX, 4);
        kept.url = url;
        let run = Run { now: Mutex::new((kept, None)), ..Run::default() };
        take(&folder, &|| 0, &run, 1000, u64::MAX).unwrap();
        assert!(served.join().unwrap().iter().all(|r| !r.is_empty() && !r.starts_with("0-")));
        let kept = run.now.lock().unwrap().0.clone();
        assert!(kept.whole && kept.parts.is_empty() && kept.name() == "grande.bin");
        assert!(fs::read(&kept.path).unwrap() == *body);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn stretches_of_two_versions_are_not_mixed() {
        let folder = std::env::temp_dir().join(format!("lioz-link-mixed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let (body, path) = (big(), folder.join("grande.bin.part"));
        fs::write(&path, vec![9u8; body.len()]).unwrap();
        let mut parts = split(body.len() as u64);
        parts.iter_mut().for_each(|p| p.done = 500);
        // Four are told that it changed, then it comes again: one whole answer and three more stretches.
        let (url, served) = ranges(body.clone(), "\"v2\"", usize::MAX, 8);
        let kept = Kept { id: 1, url, path, total: body.len() as u64, tag: "\"v1\"".into(), parts, ..Kept::default() };
        let run = Run { now: Mutex::new((kept, None)), ..Run::default() };
        take(&folder, &|| 0, &run, 1000, u64::MAX).unwrap();
        served.join().unwrap();
        assert!(fs::read(folder.join("grande.bin")).unwrap() == *body);
        fs::remove_dir_all(&folder).unwrap();
    }

    /// A server for one answer after the other. Gives back what was asked for.
    fn serve(answers: Vec<Vec<u8>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/lista.txt", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || answers.into_iter().map(|answer| {
            let (mut s, _) = listener.accept().unwrap();
            let (mut asked, mut byte) = (Vec::new(), [0u8]);
            while !asked.ends_with(b"\r\n\r\n") && s.read(&mut byte).unwrap() == 1 {
                asked.push(byte[0]);
            }
            s.write_all(&answer).unwrap();
            String::from_utf8(asked).unwrap().to_lowercase()
        }).collect());
        (url, served)
    }

    #[test]
    fn a_download_that_broke_goes_on_and_ends_whole() {
        let folder = std::env::temp_dir().join(format!("lioz-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let (url, served) = serve(vec![
            b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\netag: \"v1\"\r\nconnection: close\r\n\r\n0123".to_vec(),
            b"HTTP/1.1 206 Partial Content\r\ncontent-length: 6\r\ncontent-range: bytes 4-9/10\r\netag: \"v1\"\r\nconnection: close\r\n\r\n456789".to_vec(),
        ]);
        // Its category has a folder of its own.
        let mut places = crate::sort::Places { usual: folder.join("nenhuma"), ..Default::default() };
        places.sorts.folders.extend(crate::sort::ALL.map(|(id, _)| (id.to_owned(), folder.clone())));
        let run = Run { now: Mutex::new((Kept { id: 1, url, ..Kept::default() }, None)), places: Some(places), ..Run::default() };
        fetch(&folder.join("nenhuma"), || 0, &run);
        assert!(!run.now.lock().unwrap().0.sort.is_empty());
        let broken = run.now.lock().unwrap().clone();
        assert!(broken.1.unwrap().is_err());
        assert_eq!((broken.0.name().as_str(), broken.0.total, broken.0.whole), ("lista.txt", 10, false));
        assert_eq!(fs::read(&broken.0.path).unwrap(), b"0123");

        let run = Run { now: Mutex::new((broken.0, None)), ..Run::default() };
        fetch(&folder, || 0, &run);
        let (kept, end) = run.now.lock().unwrap().clone();
        assert_eq!(end, Some(Ok(())));
        assert!(kept.whole && !part_of(&kept.path).exists());
        assert_eq!(fs::read(&kept.path).unwrap(), b"0123456789");
        let asked = served.join().unwrap();
        assert!(!asked[0].contains("range:") && asked[1].contains("range: bytes=4-") && asked[1].contains("if-range: \"v1\""), "{asked:?}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_file_that_changed_on_the_server_starts_again() {
        let folder = std::env::temp_dir().join(format!("lioz-link-again-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("lista.txt.part");
        fs::write(&path, "old and longer").unwrap();
        let (url, served) = serve(vec![b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\netag: \"v2\"\r\nconnection: close\r\n\r\nnew".to_vec()]);
        let run = Run { now: Mutex::new((Kept { id: 1, url, path, total: 20, tag: "\"v1\"".into(), ..Kept::default() }, None)), ..Run::default() };
        fetch(&folder, || 0, &run);
        served.join().unwrap();
        let (kept, end) = run.now.lock().unwrap().clone();
        assert_eq!(end, Some(Ok(())));
        assert_eq!(fs::read(&kept.path).unwrap(), b"new");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_server_says_how_long_to_wait() {
        let now = jiff::Timestamp::from_second(1_700_000_000).unwrap();
        assert_eq!(retry_after("120", now), Some(Duration::from_secs(120)));
        assert_eq!(retry_after("999999", now), Some(LONGEST_WAIT));
        let later = jiff::fmt::rfc2822::to_string(&(now + jiff::SignedDuration::from_secs(30)).in_tz("UTC").unwrap()).unwrap();
        assert_eq!(retry_after(&later, now), Some(Duration::from_secs(30)));
        assert_eq!(retry_after("Tue, 14 Nov 2000 22:13:20 +0000", now), Some(Duration::ZERO), "a date that went by");
        assert_eq!(retry_after("logo", now), None);
        assert_eq!([1, 2, 3, 7, 30].map(backoff), [1, 2, 4, 60, 60].map(Duration::from_secs));
        assert!(passing(503) && passing(429) && !passing(404));
    }

    #[test]
    fn a_hash_is_read_and_checked() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sum_said(&format!("SHA-256: {}", abc.to_uppercase())), Some((Kind::Sha256, abc.into())));
        assert_eq!(sum_said(abc), Some((Kind::Sha256, abc.into())));
        assert_eq!(sum_said(&"a".repeat(128)).map(|s| s.0), Some(Kind::Sha512));
        assert!(sum_said("sha512:abc").is_none() && sum_said(&"g".repeat(64)).is_none());
        let folder = std::env::temp_dir().join(format!("lioz-link-hash-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("abc"), "abc").unwrap();
        assert_eq!(hash_file(&folder.join("abc"), Kind::Sha256, &AtomicBool::new(false)).unwrap(), format!("sha256:{abc}"));
        assert!(hash_file(&folder.join("abc"), Kind::Sha512, &AtomicBool::new(false)).unwrap().starts_with("sha512:ddaf35a193617aba"));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_busy_server_is_asked_again_after_the_wait_it_says() {
        let folder = std::env::temp_dir().join(format!("lioz-link-busy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let (url, served) = serve(vec![
            b"HTTP/1.1 503 Service Unavailable\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec(),
            b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\nconnection: close\r\n\r\nabc".to_vec(),
        ]);
        let sum = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned();
        let run = Run { now: Mutex::new((Kept { id: 1, url, sum: sum.clone(), ..Kept::default() }, None)), tries: 2, ..Run::default() };
        let started = std::time::Instant::now();
        fetch(&folder, || 0, &run);
        assert!(started.elapsed() < Duration::from_secs(1), "Retry-After: 0 is no wait");
        let (kept, end) = run.now.lock().unwrap().clone();
        assert_eq!(end, Some(Ok(())));
        assert_eq!((fs::read(&kept.path).unwrap().as_slice(), kept.hash), (&b"abc"[..], sum));
        served.join().unwrap();
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_file_with_another_hash_is_not_kept() {
        let folder = std::env::temp_dir().join(format!("lioz-link-wrong-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let (url, served) = serve(vec![b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\nconnection: close\r\n\r\nabd".to_vec()]);
        let sum = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned();
        let run = Run { now: Mutex::new((Kept { id: 1, url, sum, ..Kept::default() }, None)), tries: 3, ..Run::default() };
        fetch(&folder, || 0, &run);
        served.join().unwrap();
        let (kept, end) = run.now.lock().unwrap().clone();
        assert!(end.unwrap().is_err() && !kept.whole && kept.path.as_os_str().is_empty());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "nothing is left on the disk");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_mirror_takes_over_when_an_address_fails() {
        let folder = std::env::temp_dir().join(format!("lioz-link-mirror-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        // A port where nobody answers.
        let dead = format!("http://{}/lista.txt", TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
        let (url, served) = serve(vec![b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_vec()]);
        let run = Run { now: Mutex::new((Kept { id: 1, url: dead.clone(), mirrors: vec![url.clone()], named: "da lista.txt".into(), ..Kept::default() }, None)), tries: 1, ..Run::default() };
        fetch(&folder, || 0, &run);
        served.join().unwrap();
        let (kept, end) = run.now.lock().unwrap().clone();
        assert_eq!(end, Some(Ok(())));
        assert_eq!((kept.url.clone(), kept.mirrors.clone()), (url, vec![dead]));
        assert_eq!((kept.name(), fs::read(&kept.path).unwrap()), ("da lista.txt".to_owned(), b"ok".to_vec()));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_free_connection_takes_over_the_end_of_a_slow_stretch() {
        let folder = std::env::temp_dir().join(format!("lioz-link-steal-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let body = big();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/grande.bin", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicU64::new(0));
        let count = asked.clone();
        let serving = body.clone();
        // The stretch from the start comes slowly, every other one at once. Nobody waits for this thread.
        std::thread::spawn(move || for s in listener.incoming() {
            let (Ok(mut s), body) = (s, serving.clone()) else { continue };
            count.fetch_add(1, Relaxed);
            std::thread::spawn(move || {
                let (mut asked, mut byte) = (Vec::new(), [0u8]);
                while !asked.ends_with(b"\r\n\r\n") && s.read(&mut byte).unwrap_or(0) == 1 {
                    asked.push(byte[0]);
                }
                let asked = String::from_utf8(asked).unwrap().to_lowercase();
                let range = asked.lines().find_map(|l| l.strip_prefix("range: bytes=")).and_then(|r| r.split_once('-')).map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap() + 1));
                let (head, from, to) = match range {
                    Some((a, b)) => (format!("HTTP/1.1 206 Partial Content\r\ncontent-range: bytes {a}-{}/{}\r\n", b - 1, body.len()), a, b),
                    None => ("HTTP/1.1 200 OK\r\naccept-ranges: bytes\r\n".into(), 0, body.len()),
                };
                let _ = s.write_all(format!("{head}content-length: {}\r\netag: \"v1\"\r\nconnection: close\r\n\r\n", to - from).as_bytes());
                for chunk in body[from..to].chunks(8 * 1024) {
                    if from == 0 {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    if s.write_all(chunk).is_err() {
                        break;
                    }
                }
            });
        });
        let run = Run { now: Mutex::new((Kept { id: 1, url, ..Kept::default() }, None)), ..Run::default() };
        take(&folder, &|| 0, &run, 1000, 100_000).unwrap();
        let kept = run.now.lock().unwrap().0.clone();
        assert!(kept.whole && fs::read(&kept.path).unwrap() == *body);
        assert!(asked.load(Relaxed) > WAYS, "the slow stretch was shared: {} connections", asked.load(Relaxed));
        fs::remove_dir_all(&folder).unwrap();
    }
}
