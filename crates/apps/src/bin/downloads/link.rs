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

fn part_of(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.{PART}", path.display()))
}

fn agent() -> ureq::Agent {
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

/// Take the file. Runs on a thread of its own and ends when the file is whole, when it fails or when `run.stop` is set.
pub fn fetch(folder: &Path, limit: impl Fn() -> u64 + Sync, run: &Run) {
    let end = take(folder, &limit, run, SPLIT_FROM).map_err(|e| e.trim().to_owned());
    if let Ok(mut now) = run.now.lock() {
        now.0.parts.iter_mut().for_each(|p| p.live = false);
        now.1 = Some(end);
    }
}

type Limit<'a> = &'a (dyn Fn() -> u64 + Sync);

fn header(answer: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    answer.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
}

/// Whether the answer holds the bytes from `from` on.
fn starts_at(answer: &ureq::http::Response<ureq::Body>, from: u64) -> bool {
    answer.status().as_u16() == 206 && header(answer, "content-range").is_some_and(|r| r.trim_start_matches("bytes").trim().starts_with(&format!("{from}-")))
}

fn take(folder: &Path, limit: Limit, run: &Run, split_from: u64) -> Result<(), String> {
    let mut kept = run.now.lock().map_err(|e| e.to_string())?.0.clone();
    // While its disk is away, how far it was stays written down. A folder that was only deleted is made again.
    if !kept.path.as_os_str().is_empty() && let Err(e) = fs::metadata(&kept.path) {
        let made = fs::create_dir_all(kept.path.parent().unwrap_or(folder));
        if e.kind() != std::io::ErrorKind::NotFound || made.is_err() {
            return Err(t!("A pasta deste download não está acessível. Ligue o disco e continue.").into());
        }
    }
    if !kept.parts.is_empty() {
        let there = fs::metadata(&kept.path).is_ok_and(|m| m.len() == kept.total);
        if there && !kept.tag.is_empty() && stretches(&kept, None, limit, run)? {
            return finish(folder, run);
        }
        // The file is another one now, or what was here is gone.
        kept = run.now.lock().map_err(|e| e.to_string())?.0.clone();
        (kept.parts, kept.tag, kept.total) = (Vec::new(), String::new(), 0);
        tell(run, &kept);
    }
    let have = if kept.path.as_os_str().is_empty() || kept.tag.is_empty() { 0 } else { fs::metadata(&kept.path).map_or(0, |m| m.len()) };
    let mut ask = agent().get(&kept.url);
    let go_on = have > 0;
    if go_on {
        ask = ask.header("range", format!("bytes={have}-")).header("if-range", &kept.tag);
    }
    let answer = ask.call().map_err(|e| tf!("O servidor não respondeu: {e}"))?;
    let status = answer.status().as_u16();
    let said = |name: &str| header(&answer, name);
    let length = said("content-length").and_then(|l| l.parse::<u64>().ok()).unwrap_or(0);
    let from = match status {
        206 if go_on && starts_at(&answer, have) => have,
        200 => 0,
        // It was whole already, and only its last step was missing.
        416 if go_on && have == kept.total => have,
        404 | 410 => return Err(t!("O arquivo não existe mais neste endereço.").into()),
        401 | 403 => return Err(t!("O servidor não deixa baixar este arquivo sem entrar no site.").into()),
        s => return Err(tf!("O servidor respondeu com o erro {s}.")),
    };
    // A strong tag or a date; a weak tag does not promise the same bytes.
    kept.tag = said("etag").filter(|t| !t.starts_with("W/")).or_else(|| said("last-modified")).unwrap_or_default();
    if status != 416 {
        kept.total = if length > 0 { from + length } else { 0 };
    }
    let mut file = if kept.path.as_os_str().is_empty() {
        let name = said("content-disposition").and_then(|h| name_said(&h)).unwrap_or_else(|| name_in(&answer.get_uri().to_string()));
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
    if from == 0 && kept.total >= split_from.max(WAYS) && ranges && !coded && !kept.tag.is_empty() {
        // Without this, the first byte written near the end makes the disk fill everything before it with zeros.
        if let Err(e) = system::disk::sparse(&file) {
            eprintln!("{} is written whole: {e}", kept.path.display());
        }
        file.set_len(kept.total).map_err(|e| tf!("O disco não aceitou o arquivo: {e}"))?;
        drop(file);
        kept.parts = split(kept.total);
        tell(run, &kept);
        if !stretches(&kept, Some(Box::new(answer.into_body().into_reader())), limit, run)? {
            return Err(t!("O arquivo mudou no servidor durante o download. Continue para baixar de novo.").into());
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
        return Err(t!("A conexão caiu no meio. Continue para baixar o resto.").into());
    }
    finish(folder, run)
}

fn tell(run: &Run, kept: &Kept) {
    if let Ok(mut now) = run.now.lock() {
        now.0 = kept.clone();
    }
}


/// Give the file its final name.
fn finish(folder: &Path, run: &Run) -> Result<(), String> {
    if run.stop.load(Relaxed) {
        return Ok(());
    }
    let mut kept = run.now.lock().map_err(|e| e.to_string())?.0.clone();
    OpenOptions::new().write(true).open(&kept.path).and_then(|f| f.sync_all()).map_err(|e| e.to_string())?;
    let name = file_name(&kept.path);
    let whole = free(kept.path.parent().unwrap_or(folder), name.strip_suffix(&format!(".{PART}")).unwrap_or(&name), Path::exists);
    fs::rename(&kept.path, &whole).map_err(|e| tf!("O arquivo não pôde receber o nome final: {e}"))?;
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
    Failed(String),
}

/// Take what is missing of every stretch at the same time. `first` is an answer that already gives the file from its start. False
/// when the file on the server is not the one that was begun.
fn stretches(kept: &Kept, first: Option<Box<dyn Read + Send>>, limit: Limit, run: &Run) -> Result<bool, String> {
    run.done.store(kept.parts.iter().map(|p| p.done).sum(), Relaxed);
    let missing: Vec<usize> = (0..kept.parts.len()).filter(|i| !kept.parts[*i].whole()).collect();
    let mut first = first;
    let ends: Vec<End> = std::thread::scope(|s| {
        let threads: Vec<_> = missing.iter().map(|&i| {
            let from = if i == 0 { first.take() } else { None };
            s.spawn(move || stretch(kept, i, from, limit, run))
        }).collect();
        threads.into_iter().map(|t| t.join().unwrap_or_else(|_| End::Failed(t!("A conexão foi perdida.").into()))).collect()
    });
    if ends.iter().any(|e| matches!(e, End::Changed)) {
        return Ok(false);
    }
    // A server may allow fewer connections than were tried: what is left goes one at a time.
    for i in missing {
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
    let Some(mine) = run.now.lock().ok().and_then(|n| n.0.parts.get(i).cloned()) else { return End::Failed(t!("O download foi perdido.").into()) };
    let begin = mine.start + mine.done;
    let from: Box<dyn Read> = match from {
        Some(from) => from,
        None => {
            let ask = agent().get(&kept.url).header("range", format!("bytes={begin}-{}", mine.end - 1)).header("if-range", &kept.tag);
            match ask.call() {
                Err(e) => return End::Failed(tf!("O servidor não respondeu: {e}")),
                Ok(answer) if starts_at(&answer, begin) => Box::new(answer.into_body().into_reader()),
                Ok(answer) if matches!(answer.status().as_u16(), 200 | 206 | 416) => return End::Changed,
                Ok(answer) => return End::Failed(tf!("O servidor respondeu com o erro {}.", answer.status().as_u16())),
            }
        }
    };
    let file = OpenOptions::new().write(true).open(&kept.path).and_then(|mut f| f.seek(SeekFrom::Start(begin)).map(|_| f));
    let mut file = match file {
        Ok(f) => f,
        Err(e) => return End::Failed(tf!("O arquivo não pôde ser aberto: {e}")),
    };
    change(&mut |p| p.live = true);
    let (mut from, mut buffer, mut end) = (from.take(mine.end - begin), vec![0u8; 64 * 1024], End::Done);
    while !run.stop.load(Relaxed) {
        let started = std::time::Instant::now();
        let n = match from.read(&mut buffer) {
            Ok(0) => {
                if from.limit() > 0 {
                    end = End::Failed(t!("A conexão caiu no meio. Continue para baixar o resto.").into());
                }
                break;
            }
            Ok(n) => n,
            Err(e) => {
                end = End::Failed(tf!("A conexão caiu: {e}. Continue para baixar o resto."));
                break;
            }
        };
        if let Err(e) = file.write_all(&buffer[..n]) {
            end = End::Failed(tf!("O disco não aceitou o arquivo: {e}"));
            break;
        }
        run.done.fetch_add(n as u64, Relaxed);
        change(&mut |p| p.done += n as u64);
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

fn copy(mut from: impl Read, to: &mut File, limit: Limit, run: &Run) -> Result<(), String> {
    let mut buffer = vec![0u8; 64 * 1024];
    while !run.stop.load(Relaxed) {
        let started = std::time::Instant::now();
        let n = from.read(&mut buffer).map_err(|e| tf!("A conexão caiu: {e}. Continue para baixar o resto."))?;
        if n == 0 {
            break;
        }
        to.write_all(&buffer[..n]).map_err(|e| tf!("O disco não aceitou o arquivo: {e}"))?;
        run.done.fetch_add(n as u64, Relaxed);
        slow(n, limit(), 1, started);
    }
    Ok(())
}

/// Start the thread of one download.
pub fn start(kept: Kept, places: crate::sort::Places, limit: Arc<AtomicU64>) -> Arc<Run> {
    let folder = if kept.folder.as_os_str().is_empty() { places.usual.clone() } else { kept.folder.clone() };
    let run = Arc::new(Run { now: Mutex::new((kept, None)), places: Some(places), ..Run::default() });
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
        assert!(take(&folder, &|| 0, &run, 1000).is_err());
        let asked = served.join().unwrap();
        let mut kept = run.now.lock().unwrap().0.clone();
        assert_eq!(asked.iter().filter(|r| r.is_empty()).count(), 1, "one answer gives the first stretch: {asked:?}");
        assert!(kept.parts.len() == 4 && kept.parts.iter().all(|p| p.done >= 100_000 && !p.whole()), "{:?}", kept.parts);
        assert_eq!(kept.had(), run.done.load(Relaxed));

        let (url, served) = ranges(body.clone(), "\"v1\"", usize::MAX, 4);
        kept.url = url;
        let run = Run { now: Mutex::new((kept, None)), ..Run::default() };
        take(&folder, &|| 0, &run, 1000).unwrap();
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
        take(&folder, &|| 0, &run, 1000).unwrap();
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
}
