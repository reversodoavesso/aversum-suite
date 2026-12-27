//! Torrents whose files are also at an ordinary web address, as those of the Internet Archive are: often nobody else sends them, and
//! the engine knows only people. So a sender of this PC alone answers the engine as a person would and brings the parts from that
//! address. The engine checks each part as it does with anybody's.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}, mpsc},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use url::Url;

/// What is asked of the web at once.
const BLOCK: u64 = 1024 * 1024;
/// The engine leaves whom it does not hear from for 10 seconds.
const HERE: Duration = Duration::from_secs(3);
/// A file may be another by now than when the torrent was made. A part that never fits is not offered again.
const TRIES: u32 = 3;

/// Brings some bytes of an address, from the first number on, and hands them over as they come.
pub type Fetch = Arc<dyn Fn(&Url, u64, u64, &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> + Send + Sync>;

pub struct Torrent {
    pub hash: [u8; 20],
    bases: Vec<Url>,
    name: String,
    /// The path in the folder of the torrent. No path: the torrent is one file.
    files: Vec<(Vec<String>, u64)>,
    piece: u64,
    total: u64,
    asked: Mutex<HashMap<u32, u32>>,
}

/// The end of the value that begins at `at`. The engine has read the file before: here only the way through it is needed.
pub fn past(b: &[u8], at: usize, deep: u8) -> Option<usize> {
    match b.get(at)? {
        b'i' => Some(at + b[at..].iter().position(|c| *c == b'e')? + 1),
        // As deep as the engine reads.
        b'l' | b'd' if deep < 128 => {
            let mut at = at + 1;
            while *b.get(at)? != b'e' {
                at = past(b, at, deep + 1)?;
            }
            Some(at + 1)
        }
        b'0'..=b'9' => text(b, at).map(|t| t.1),
        _ => None,
    }
}

pub fn text(b: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let colon = at + b.get(at..)?.iter().take(40).position(|c| *c == b':')?;
    let long: usize = std::str::from_utf8(&b[at..colon]).ok()?.parse().ok()?;
    let end = (colon + 1).checked_add(long)?;
    Some((b.get(colon + 1..end)?, end))
}

/// The web addresses a torrent file names.
pub fn addresses(b: &[u8]) -> Vec<Url> {
    let find = || {
        let mut at = 1;
        while *b.get(at)? != b'e' {
            let (key, value) = text(b, at)?;
            if key == b"url-list" {
                return Some(value);
            }
            at = past(b, value, 0)?;
        }
        None
    };
    let Some(mut at) = find().filter(|_| b.first() == Some(&b'd')) else { return Vec::new() };
    let mut all = Vec::new();
    let many = b.get(at) == Some(&b'l');
    at += usize::from(many);
    while let Some((one, end)) = text(b, at) {
        all.extend(std::str::from_utf8(one).ok().and_then(|t| Url::parse(t).ok()).filter(|u| matches!(u.scheme(), "http" | "https")));
        at = end;
        if !many || all.len() >= 8 {
            break;
        }
    }
    all
}

impl Torrent {
    pub fn new(hash: [u8; 20], bases: Vec<Url>, name: String, files: Vec<(Vec<String>, u64)>, piece: u64) -> Self {
        let total = files.iter().map(|f| f.1).sum();
        Self { hash, bases, name, files, piece, total, asked: Mutex::default() }
    }

    fn address(&self, base: &Url, path: &[String]) -> Url {
        let mut to = base.clone();
        if path.is_empty() && !base.path().ends_with('/') {
            return to;
        }
        if let Ok(mut parts) = to.path_segments_mut() {
            parts.pop_if_empty().push(&self.name).extend(path);
        }
        to
    }

    /// Which part of which file each stretch of the torrent is: the number of the file, where it begins there, and how long it is.
    fn stretch(&self, from: u64, long: u64) -> Vec<(usize, u64, u64)> {
        let (end, mut at, mut all) = (from + long, 0, Vec::new());
        for (i, (_, size)) in self.files.iter().enumerate() {
            let (a, b) = (from.max(at), end.min(at + size));
            if a < b {
                all.push((i, a - at, b - a));
            }
            at += size;
        }
        all
    }

    fn pieces(&self) -> u64 {
        self.total.div_ceil(self.piece)
    }

    /// Which pieces are offered, one bit each.
    fn offer(&self) -> Vec<u8> {
        let asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
        let mut bits = vec![0u8; self.pieces().div_ceil(8) as usize];
        for n in 0..self.pieces() {
            if asked.get(&(n as u32)).is_none_or(|t| *t < TRIES) {
                bits[(n / 8) as usize] |= 128 >> (n % 8);
            }
        }
        bits
    }
}

pub struct Sender {
    pub at: SocketAddr,
    known: Arc<Mutex<HashMap<[u8; 20], Arc<Torrent>>>>,
}

impl Sender {
    pub fn open(fetch: Fetch) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let (at, known) = (listener.local_addr()?, Arc::<Mutex<HashMap<_, _>>>::default());
        let all = known.clone();
        std::thread::Builder::new().name("web parts".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let (all, fetch) = (all.clone(), fetch.clone());
                let one = std::thread::Builder::new().name("web parts of one".into()).spawn(move || {
                    if let Err(e) = answer(stream, &all, &fetch) {
                        eprintln!("the web gave no part: {e:#}");
                    }
                });
                if let Err(e) = one {
                    eprintln!("nobody brings the parts from the web: {e}");
                }
            }
        })?;
        Ok(Self { at, known })
    }

    pub fn know(&self, t: Arc<Torrent>) {
        self.known.lock().unwrap_or_else(|e| e.into_inner()).insert(t.hash, t);
    }

    /// The user wants it tried once more.
    pub fn again(&self, hash: &[u8; 20]) {
        if let Some(t) = self.known.lock().unwrap_or_else(|e| e.into_inner()).get(hash) {
            t.asked.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }

    pub fn forget(&self, hash: &[u8; 20]) {
        self.known.lock().unwrap_or_else(|e| e.into_inner()).remove(hash);
    }
}

fn number(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn answer(mut to: TcpStream, known: &Mutex<HashMap<[u8; 20], Arc<Torrent>>>, fetch: &Fetch) -> Result<()> {
    to.set_read_timeout(Some(Duration::from_secs(10)))?;
    to.set_write_timeout(Some(Duration::from_secs(30)))?;
    to.set_nodelay(true)?;
    let mut hello = [0u8; 68];
    to.read_exact(&mut hello)?;
    ensure!(&hello[..20] == b"\x13BitTorrent protocol", "another protocol");
    let hash: [u8; 20] = hello[28..48].try_into()?;
    let t = known.lock().unwrap_or_else(|e| e.into_inner()).get(&hash).cloned().context("nobody asked for this torrent")?;
    let mut back = b"\x13BitTorrent protocol\0\0\0\0\0\0\0\0".to_vec();
    back.extend(hash);
    back.extend(b"-LW0001-webparts0000");
    let bits = t.offer();
    back.extend((bits.len() as u32 + 1).to_be_bytes());
    back.push(5);
    back.extend(bits);
    // Whoever asks may ask.
    back.extend([0, 0, 0, 1, 1]);
    to.write_all(&back)?;

    // A paused torrent has nothing to say for a long time.
    to.set_read_timeout(Some(Duration::from_secs(300)))?;
    let mut kept: VecDeque<(u64, Vec<u8>)> = VecDeque::new();
    loop {
        let mut long = [0u8; 4];
        if to.read_exact(&mut long).is_err() {
            return Ok(());
        }
        let long = number(&long) as usize;
        if long == 0 {
            to.write_all(&[0; 4])?;
            continue;
        }
        ensure!(long <= 4 * 1024 * 1024, "a message too long");
        let mut said = vec![0u8; long];
        to.read_exact(&mut said)?;
        // The rest is what it has and wants, and changes nothing here.
        if said[0] != 6 {
            continue;
        }
        ensure!(long == 13, "a request that is none");
        let (piece, begin, size) = (number(&said[1..]), number(&said[5..]), number(&said[9..]));
        let from = u64::from(piece) * t.piece + u64::from(begin);
        ensure!(size <= 128 * 1024 && u64::from(begin) < t.piece && from + u64::from(size) <= t.total, "a part that is not there");
        if begin == 0 {
            let asked = t.asked.lock().unwrap_or_else(|e| e.into_inner());
            ensure!(asked.get(&piece).is_none_or(|times| *times < TRIES), "the piece {piece} is another on the web");
        }
        let mut part: Vec<u8> = Vec::with_capacity(size as usize);
        while part.len() < size as usize {
            let at = from + part.len() as u64;
            let start = at / BLOCK * BLOCK;
            if !kept.iter().any(|k| k.0 == start) {
                let block = bring(&t, start, BLOCK.min(t.total - start), fetch, &mut to)?;
                kept.push_back((start, block));
                if kept.len() > 8 {
                    kept.pop_front();
                }
            }
            let block = &kept.iter().find(|k| k.0 == start).context("the block is gone")?.1;
            let inside = (at - start) as usize;
            part.extend(&block[inside..block.len().min(inside + size as usize - part.len())]);
        }
        let mut out = (size + 9).to_be_bytes().to_vec();
        out.push(7);
        out.extend(&said[1..9]);
        out.extend(part);
        to.write_all(&out)?;
        // Handed over whole. When it is asked for again, it was not what the torrent says.
        let end = from + u64::from(size);
        if end == t.total || end == (u64::from(piece) + 1) * t.piece {
            *t.asked.lock().unwrap_or_else(|e| e.into_inner()).entry(piece).or_default() += 1;
        }
    }
}

/// One block of the torrent from the web. Meanwhile the engine hears that somebody is here, also while a site takes its time to answer.
fn bring(t: &Torrent, from: u64, long: u64, fetch: &Fetch, to: &mut TcpStream) -> Result<Vec<u8>> {
    let (over, gone) = (mpsc::channel::<()>(), AtomicBool::new(false));
    std::thread::scope(|s| {
        let (end, ended) = over;
        s.spawn(|| {
            let ended = ended;
            while let Err(mpsc::RecvTimeoutError::Timeout) = ended.recv_timeout(HERE) {
                if to.write_all(&[0; 4]).is_err() {
                    gone.store(true, Relaxed);
                    return;
                }
            }
        });
        let block = from_any(t, from, long, fetch, &gone);
        drop(end);
        block
    })
}

fn from_any(t: &Torrent, from: u64, long: u64, fetch: &Fetch, gone: &AtomicBool) -> Result<Vec<u8>> {
    let mut last = None;
    for base in &t.bases {
        let mut block = Vec::with_capacity(long as usize);
        let got = t.stretch(from, long).into_iter().try_for_each(|(file, at, long)| {
            let end = block.len() + long as usize;
            if crate::tree::is_filling(t.files[file].0.iter().map(String::as_str)) {
                block.resize(end, 0);
                return Ok(());
            }
            fetch(&t.address(base, &t.files[file].0), at, long, &mut |some| {
                ensure!(block.len() + some.len() <= end, "more than was asked for");
                ensure!(!gone.load(Relaxed), "the engine left");
                block.extend(some);
                Ok(())
            })?;
            ensure!(block.len() == end, "less than was asked for");
            Ok(())
        });
        match got {
            Ok(()) => return Ok(block),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("it has no address")))
}

/// How the parts come from the real web. An address of the user's own network is refused, also when a site leads there.
pub fn web() -> Fetch {
    let (agent, proxied) = crate::net::outside();
    // Where a site led to: asked once, not for every part.
    let led: Mutex<HashMap<Url, Url>> = Mutex::default();
    Arc::new(move |url, from, long, hand| {
        let mut at = led.lock().unwrap_or_else(|e| e.into_inner()).get(url).cloned().unwrap_or_else(|| url.clone());
        let mut seen = HashSet::new();
        loop {
            ensure!(crate::net::is_outside(&at) && !(proxied && crate::trackers::leads_home(&at)), "an address of the own network");
            ensure!(seen.insert(at.clone()) && seen.len() < 6, "it leads in circles");
            let mut r = agent.get(at.as_str()).header("Range", format!("bytes={from}-{}", from + long - 1)).call()?;
            let status = r.status().as_u16();
            if (300..400).contains(&status) {
                let next = r.headers().get("location").and_then(|l| l.to_str().ok()).context("it leads nowhere")?;
                at = at.join(next)?;
                continue;
            }
            // Who does not know parts sends everything, which serves only from the start.
            if status != 206 && !(status == 200 && from == 0) {
                led.lock().unwrap_or_else(|e| e.into_inner()).remove(url);
                bail!("{} answered {status}", at.host_str().unwrap_or_default());
            }
            let mut body = r.body_mut().as_reader().take(long);
            let mut some = [0u8; 16 * 1024];
            loop {
                match body.read(&mut some)? {
                    0 => break,
                    n => hand(&some[..n])?,
                }
            }
            led.lock().unwrap_or_else(|e| e.into_inner()).insert(url.clone(), at);
            return Ok(());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_addresses_are_found_wherever_they_are() {
        let read = |b: &[u8]| addresses(b).iter().map(|u| u.to_string()).collect::<Vec<_>>();
        assert_eq!(read(b"d8:announce3:abc4:infod6:lengthi5ee8:url-listl20:https://a.example/x/10:ftp://a.b/18:http://b.example/yee"), ["https://a.example/x/", "http://b.example/y"]);
        assert_eq!(read(b"d8:url-list20:https://a.example/x/e"), ["https://a.example/x/"]);
        // Only the torrent's own, not a name inside it, and nothing breaks it.
        for none in [&b"d4:infod8:url-list20:https://a.example/x/ee"[..], b"d8:url-list0:e", b"", b"d", b"d99999999999:", b"d8:url-listl999:https", b"l8:url-list1:ae"] {
            assert!(read(none).is_empty(), "{}", String::from_utf8_lossy(none));
        }
        assert!(read(&[b'd'].repeat(100_000)).is_empty());
    }

    #[test]
    fn a_stretch_goes_over_files() {
        let t = Torrent::new([0; 20], vec![], "Fotos de A&B".into(), vec![(vec!["a".into()], 10), (vec!["vazio".into()], 0), (vec!["b c".into(), "d?".into()], 5)], 8);
        assert_eq!(t.stretch(8, 7), [(0, 8, 2), (2, 0, 5)]);
        assert_eq!(t.stretch(0, 3), [(0, 0, 3)]);
        assert_eq!((t.pieces(), t.offer()), (2, vec![0b1100_0000]));
        for base in ["https://a.example/x", "https://a.example/x/"] {
            assert_eq!(t.address(&Url::parse(base).unwrap(), &t.files[2].0).as_str(), "https://a.example/x/Fotos%20de%20A&B/b%20c/d%3F");
        }
        let one = Torrent::new([0; 20], vec![], "f.iso".into(), vec![(vec![], 10)], 8);
        assert_eq!(one.address(&Url::parse("https://a.example/f.iso").unwrap(), &[]).as_str(), "https://a.example/f.iso");
        assert_eq!(one.address(&Url::parse("https://a.example/x/").unwrap(), &[]).as_str(), "https://a.example/x/f.iso");
        t.asked.lock().unwrap().insert(1, TRIES);
        assert_eq!(t.offer(), [0b1000_0000]);
    }

    /// Needs the network: `LIOZ_NET=1 cargo test … webseed -- --ignored`.
    #[test]
    #[ignore = "asks the Internet Archive"]
    fn the_web_gives_a_part() {
        let mut got: Vec<u8> = Vec::new();
        web()(&Url::parse("https://archive.org/download/thingiverse-57593/thingiverse-57593_archive.torrent").unwrap(), 1, 10, &mut |b| { got.extend(b); Ok(()) }).unwrap();
        assert_eq!(got, b"8:announce");
        assert!(web()(&Url::parse("http://127.0.0.1/").unwrap(), 0, 1, &mut |_| Ok(())).is_err());
    }
}
