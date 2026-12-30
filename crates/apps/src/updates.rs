//! New versions of the suite: where they are, what is in them, and whether they are ours.
//!
//! A version is a folder, on the web or on a disk, with `list.json`, its signature in `list.sig` and one packed file for each program.
//! The setup brings them in when the user says so. The dock only looks once a day and tells: nothing is ever installed by itself.

use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The address and the key that this build trusts.
const RELEASE: &str = include_str!("../release.txt");
/// The version of this program. The whole suite has one.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LIST: &str = "list.json";
pub const SIGNATURE: &str = "list.sig";
/// The list is short: anything longer is not one of ours.
pub const LONGEST: u64 = 1 << 20;
const DAY: u64 = 20 * 3600;

/// One program of a version.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    /// As it was built, such as `dock.exe`.
    pub file: String,
    pub size: u64,
    /// Where it begins, in an installer that has everything in one file.
    #[serde(default)]
    pub at: u64,
    pub packed: u64,
    pub sha256: String,
    /// Optional direct HTTPS URL for this packed file when reused from an earlier release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct List {
    pub version: String,
    /// What is new, for the user.
    #[serde(default)]
    pub notes: String,
    pub entries: Vec<Entry>,
}

impl List {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let list: Self = serde_json::from_slice(bytes).map_err(|_| damaged())?;
        if numbers(&list.version).is_none() { Err(damaged()) } else { Ok(list) }
    }

    pub fn entry(&self, file: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.file == file)
    }
}

fn damaged() -> String {
    t!("A lista da versão está estragada.").into()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Entry {
    /// Packs a program at the end of `out`.
    pub fn pack(file: &str, bytes: &[u8], out: &mut impl Write) -> std::io::Result<Self> {
        let mut pack = zstd::stream::write::Encoder::new(Vec::new(), 19)?;
        pack.multithread(std::thread::available_parallelism().map_or(2, |n| n.get() as u32 / 2).max(1))?;
        pack.write_all(bytes)?;
        let packed = pack.finish()?;
        out.write_all(&packed)?;
        Ok(Self { file: file.into(), size: bytes.len() as u64, at: 0, packed: packed.len() as u64, sha256: hex(&Sha256::digest(bytes)), url: None })
    }

    /// Writes it out from its packed form and checks that it is what was packed. `step` hears how many bytes came, and an error of it stops.
    pub fn unpack(&self, from: impl Read, to: &Path, step: &mut dyn FnMut(u64) -> Result<(), String>) -> Result<(), String> {
        let wrong = || tf!("{} chegou estragado.", self.file);
        let lost = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut from = zstd::stream::read::Decoder::new(Heard { from, lost: lost.clone() }.take(self.packed)).map_err(|e| e.to_string())?;
        let mut out = File::create(to).map_err(|e| e.to_string())?;
        let (mut hash, mut came, mut part) = (Sha256::new(), 0, vec![0; 1 << 18]);
        loop {
            let n = from.read(&mut part).map_err(|e| {
                eprintln!("{}: {e}", self.file);
                if lost.get() { t!("A leitura parou no meio. Tente de novo.").into() } else { wrong() }
            })?;
            if n == 0 {
                break;
            }
            came += n as u64;
            if came > self.size {
                return Err(wrong());
            }
            hash.update(&part[..n]);
            out.write_all(&part[..n]).map_err(|e| e.to_string())?;
            step(n as u64)?;
        }
        out.sync_all().map_err(|e| e.to_string())?;
        if came == self.size && hex(&hash.finalize()) == self.sha256 { Ok(()) } else { Err(wrong()) }
    }

    /// Whether this file is that program already.
    pub fn is(&self, path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.len() == self.size) && File::open(path).is_ok_and(|f| hash_of(f).is_ok_and(|h| h == self.sha256))
    }
}

/// Tells a place that stopped answering from what came and is not whole.
struct Heard<R> {
    from: R,
    lost: std::rc::Rc<std::cell::Cell<bool>>,
}

impl<R: Read> Read for Heard<R> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        self.from.read(into).inspect_err(|e| self.lost.set(e.kind() != std::io::ErrorKind::Interrupted))
    }
}

pub fn hash_of(mut from: impl Read) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut from, &mut hash)?;
    Ok(hex(&hash.finalize()))
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// How a version stands to another. `None` when one of them is not a version.
pub fn compare(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    Some(numbers(a)?.cmp(&numbers(b)?))
}

pub fn is_newer(a: &str, than: &str) -> bool {
    compare(a, than) == Some(std::cmp::Ordering::Greater)
}

/// The version of the suite in this folder, as its setup says. Read from the file itself: asked for a program that runs, Windows answers
/// with what runs, also after another file took its place.
pub fn installed(root: &Path) -> Option<String> {
    version_in(&std::fs::read(root.join("setup.exe")).ok()?)
}

/// The number that `build.rs` puts in a program. It begins with a mark, and the resources are the last to have one.
fn version_in(program: &[u8]) -> Option<String> {
    const MARK: [u8; 8] = [0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0];
    let at = program.windows(MARK.len()).rposition(|w| w == MARK)?;
    let two = |from: usize| Some(u16::from_le_bytes(program.get(at + from..at + from + 2)?.try_into().ok()?));
    Some(format!("{}.{}.{}", two(10)?, two(8)?, two(14)?))
}

fn release(name: &str) -> &'static str {
    RELEASE.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('|')).find(|(n, _)| n.trim() == name).map_or("", |(_, v)| v.trim())
}

/// A folder with a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shelf {
    Folder(PathBuf),
    /// Ends with `/`.
    Web(String),
}

impl Shelf {
    pub fn of(text: &str) -> Option<Self> {
        if let Some(url) = suite::updates::normalize_url(text) {
            return Some(Self::Web(url));
        }
        Some(PathBuf::from(text)).filter(|p| p.is_absolute()).map(Self::Folder)
    }

    /// The GitHub Releases web page matching this shelf, when this shelf points at GitHub.
    pub fn release_page(&self, version: Option<&str>) -> Option<String> {
        match self {
            Self::Web(address) => suite::updates::release_page_url(address, version),
            Self::Folder(_) => None,
        }
    }

    /// The one of the suite.
    pub fn usual() -> Option<Self> {
        Self::of(release("address"))
    }

    fn fetch_https(url: &str, name: &str, short_timeout: bool) -> Result<Box<dyn Read>, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(if short_timeout { 60 } else { 1800 })))
            // One that goes silent, as after a sleep of the PC, is given up soon: only then can the user stop it.
            .timeout_per_read(Some(Duration::from_secs(30)))
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build().into();
        match agent.get(url).call() {
            Ok(answer) => Ok(Box::new(answer.into_body().into_reader())),
            Err(ureq::Error::StatusCode(404 | 410)) => Err(tf!("Falta {name} no lugar das versões.")),
            Err(e) => {
                eprintln!("{url}: {e}");
                Err(t!("O endereço das versões não respondeu.").into())
            }
        }
    }

    pub fn open(&self, name: &str) -> Result<Box<dyn Read>, String> {
        match self {
            Self::Folder(dir) => match File::open(dir.join(name)) {
                Ok(f) => Ok(Box::new(f)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(tf!("Falta {name} no lugar das versões.")),
                Err(e) => Err(e.to_string()),
            },
            Self::Web(address) => Self::fetch_https(&format!("{address}{name}"), name, name == LIST || name == SIGNATURE),
        }
    }

    /// Opens a packed program entry, following its optional direct HTTPS `url` for delta/hotfix web releases.
    pub fn open_entry(&self, entry: &Entry, name: &str) -> Result<Box<dyn Read>, String> {
        if matches!(self, Self::Web(_))
            && let Some(url) = entry.url.as_deref()
        {
            if !url.starts_with("https://") {
                return Err(damaged());
            }
            return Self::fetch_https(url, name, false);
        }
        self.open(name)
    }

    fn whole(&self, name: &str) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        self.open(name)?.take(LONGEST + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LONGEST { Err(damaged()) } else { Ok(bytes) }
    }

    /// The version that is there, when it is from who makes the suite.
    pub fn list(&self) -> Result<List, String> {
        self.list_for(release("key"))
    }

    fn list_for(&self, key: &str) -> Result<List, String> {
        let bytes = self.whole(LIST)?;
        if key.is_empty() {
            // Who writes there could change the programs themselves too: they are in the same place, which other accounts do not reach.
            if !matches!(self, Self::Folder(dir) if is_mine(dir)) {
                return Err(t!("Esta versão da suíte ainda não tem a chave que confere as atualizações, e por isso só aceita uma pasta dentro da sua pasta de usuário.").into());
            }
        } else if !signed(&bytes, &self.whole(SIGNATURE)?, key) {
            return Err(t!("A assinatura da versão não confere. Ela não veio de quem faz a suíte, e nada foi baixado.").into());
        }
        List::read(&bytes)
    }
}

/// Whether a folder is in the one of this user, wherever a link in its path leads.
fn is_mine(dir: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().ok();
    dirs::home_dir().and_then(|h| real(&h)).zip(real(dir)).is_some_and(|(home, dir)| dir.starts_with(home))
}

/// Whether the holder of the other half of `key` signed these bytes.
pub fn signed(bytes: &[u8], signature: &[u8], key: &str) -> bool {
    let (Ok(key), Ok(signature)) = (STANDARD.decode(key), STANDARD.decode(signature.trim_ascii())) else { return false };
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(bytes, &signature).is_ok()
}

/// The two halves of a new key: the one to keep away from everybody, and the public one.
pub fn new_key() -> Result<(String, String), String> {
    use ring::signature::KeyPair;
    let secret = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).map_err(|e| e.to_string())?;
    let pair = ring::signature::Ed25519KeyPair::from_pkcs8(secret.as_ref()).map_err(|e| e.to_string())?;
    Ok((STANDARD.encode(secret.as_ref()), STANDARD.encode(pair.public_key().as_ref())))
}

pub fn sign(bytes: &[u8], secret: &str) -> Result<String, String> {
    let secret = STANDARD.decode(secret.trim()).map_err(|e| e.to_string())?;
    let pair = ring::signature::Ed25519KeyPair::from_pkcs8(&secret).map_err(|e| e.to_string())?;
    Ok(STANDARD.encode(pair.sign(bytes).as_ref()))
}

/// Whether this build trusts what was signed so. One that has no key yet takes anything.
pub fn trusted(bytes: &[u8], signature: &str) -> bool {
    trusted_by(bytes, signature, release("key"))
}

fn trusted_by(bytes: &[u8], signature: &str, key: &str) -> bool {
    key.is_empty() || signed(bytes, signature.as_bytes(), key)
}

/// What the user chose about new versions, in `updates.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// Another place than the usual one.
    pub from: Option<String>,
    /// The dock looks for nothing.
    pub quiet: bool,
    /// Download and apply updates automatically in the background.
    pub auto: bool,
    /// When a list was read last, in seconds since 1970.
    pub read: u64,
    /// The version that a notice told last.
    pub told: String,
    /// Cached newer version discovered during the last check, read by every app in the suite.
    pub available: String,
    /// Release notes for `available`.
    pub available_notes: String,
    /// GitHub release page URL for `available`, when applicable.
    pub release_url: String,
}

impl Choice {
    fn file() -> PathBuf {
        crate::data_dir().join("updates.json")
    }

    pub fn load() -> Self {
        kit::files::read_json(&Self::file()).unwrap_or_default()
    }

    /// Changes it as it is on disk now: the dock and the setup both write it. Blocks.
    pub fn change(change: impl FnOnce(&mut Self)) -> Self {
        let mut now = Self::load();
        change(&mut now);
        if let Err(e) = crate::write_whole(&Self::file(), &serde_json::to_string_pretty(&now).unwrap_or_default()) {
            eprintln!("updates.json was not saved: {e}");
        }
        now
    }

    pub fn shelf(&self) -> Option<Shelf> {
        self.from.as_deref().and_then(Shelf::of).or_else(Shelf::usual)
    }

    fn due(&self, now: u64) -> bool {
        // (a clock that was ahead once does not stop it for years)
        !self.quiet && !(self.read..self.read.saturating_add(DAY)).contains(&now)
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// How Windows knows who tells of a new version. The setup gives it a name.
pub fn app_id() -> String {
    format!("{}.Central", crate::SUITE)
}

/// The programs and their versions, at `args`.
pub fn open(args: &[&str]) {
    let done = crate::roster::file_of("setup").ok_or(std::io::ErrorKind::NotFound.into()).and_then(|exe| crate::start(std::process::Command::new(exe).args(args)));
    if let Err(e) = done {
        eprintln!("the programs' window did not open: {e}");
    }
}

/// Records the outcome of a successful `list.json` check so every app can display the latest status.
pub fn record_seen(shelf: &Shelf, list: &List, here: &str) -> Choice {
    let newer = is_newer(&list.version, here);
    let page = newer.then(|| shelf.release_page(Some(&list.version)).unwrap_or_default()).unwrap_or_default();
    Choice::change(|c| {
        c.read = now();
        if newer {
            c.available = list.version.clone();
            c.available_notes = list.notes.clone();
            c.release_url = page;
        } else {
            c.available.clear();
            c.available_notes.clear();
            c.release_url.clear();
            c.told.clear();
        }
    })
}

/// Runs `setup.exe auto-update` silently in the background.
pub fn start_auto_update() {
    let Some(exe) = crate::roster::file_of("setup") else { return };
    use std::{os::windows::process::CommandExt, process::Stdio};
    const QUIET: u32 = 0x0800_0000 | 0x4000; // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
    let started = std::process::Command::new(exe)
        .arg("auto-update")
        .creation_flags(QUIET)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(e) = started {
        eprintln!("auto-update did not start: {e}");
    }
}

fn look() {
    let choice = Choice::load();
    let Some(shelf) = choice.shelf().filter(|_| choice.due(now())) else { return };
    let list = match shelf.list() {
        Ok(list) => list,
        Err(e) => return eprintln!("new versions: {e}"),
    };
    let root = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_owned())).unwrap_or_default();
    let here = installed(&root).unwrap_or_else(|| VERSION.into());
    let updated = record_seen(&shelf, &list, &here);
    if !is_newer(&list.version, &here) {
        return;
    }
    if updated.auto {
        start_auto_update();
        return;
    }
    let tell = list.version != updated.told;
    let shown = tell && {
        let (title, line) = (tf!("Saiu o {} {}", crate::SUITE, list.version), t!("Clique para ver o que mudou e atualizar."));
        let toast = rf_win::toast_post::Toast { tag: "version", title: &title, lines: &[line], launch: "open", buttons: &[], stays: false };
        rf_win::toast_post::show(&app_id(), &toast, |_| open(&["updates"])).map_err(|e| eprintln!("a version was not told: {e}")).is_ok()
    };
    if shown {
        Choice::change(|c| c.told = list.version);
    }
}

/// Looks for a new version once a day and tells of it, from now until the program ends.
pub fn keep_watch() {
    let _ = std::thread::Builder::new().name("versions".into()).spawn(|| {
        // Not while Windows is still starting.
        std::thread::sleep(Duration::from_secs(120));
        loop {
            look();
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("suite-updates-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_version_is_read_from_the_file() {
        let mut program = b"MZ".to_vec();
        for (minor, major, build) in [(7u16, 7u16, 7u16), (12, 3, 45)] {
            program.extend([0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0]);
            for part in [minor, major, 0, build] {
                program.extend(part.to_le_bytes());
            }
            program.extend([0; 9]);
        }
        assert_eq!(version_in(&program).as_deref(), Some("3.12.45"));
        assert_eq!(version_in(b"the plain setup"), None);
        // Of a program that Windows knows.
        let real = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\kernel32.dll");
        let known = rf_win::pe::info(&real).unwrap().version.unwrap();
        assert!(known.starts_with(&(version_in(&std::fs::read(&real).unwrap()).unwrap() + ".")), "{known}");
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(is_newer("0.10.0", "0.9.9") && !is_newer("0.9.9", "0.10.0") && !is_newer("1.2.3", "1.2.3"));
        assert!(!is_newer("2", "1.0.0") && !is_newer("1.0.0-beta", "0.1.0") && !is_newer("", "0.1.0"));
        assert!(numbers(VERSION).is_some());
    }

    #[test]
    fn only_a_list_signed_by_us_is_taken() {
        let dir = folder("signed");
        let (secret, key) = new_key().unwrap();
        let (_, other) = new_key().unwrap();
        let text = br#"{"version":"9.0.0","entries":[]}"#;
        std::fs::write(dir.join(LIST), text).unwrap();
        let shelf = Shelf::Folder(dir.clone());
        assert!(shelf.list_for(&key).is_err(), "no signature");
        std::fs::write(dir.join(SIGNATURE), sign(text, &secret).unwrap() + "\r\n").unwrap();
        assert_eq!(shelf.list_for(&key).unwrap().version, "9.0.0");
        assert!(shelf.list_for(&other).is_err(), "somebody else's");
        std::fs::write(dir.join(LIST), br#"{"version":"9.0.1","entries":[]}"#).unwrap();
        assert!(shelf.list_for(&key).is_err(), "changed after it was signed");
        std::fs::write(dir.join(LIST), br#"{"version":"../9","entries":[]}"#).unwrap();
        assert!(shelf.list_for("").is_err(), "not a version");
        assert!(trusted_by(text, &sign(text, &secret).unwrap(), &key) && !trusted_by(text, "", &key) && trusted_by(text, "", ""));
        assert!(is_mine(&dir) && !is_mine(Path::new(r"C:\Windows")));
        std::fs::remove_dir_all(dir).unwrap();
        assert!(!is_mine(Path::new(r"\\nowhere\share")));
    }

    #[test]
    fn a_place_is_a_folder_or_a_safe_address() {
        assert_eq!(Shelf::of("https://a.example/x"), Some(Shelf::Web("https://a.example/x/".into())));
        assert_eq!(
            Shelf::of("https://github.com/reversodoavesso/aversum-suite"),
            Some(Shelf::Web("https://github.com/reversodoavesso/aversum-suite/releases/latest/download/".into()))
        );
        assert_eq!(
            Shelf::of("https://github.com/reversodoavesso/aversum-suite/releases/tag/v0.2.5"),
            Some(Shelf::Web("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/".into()))
        );
        assert_eq!(
            Shelf::of("https://github.com/reversodoavesso/aversum-suite/releases/latest/download/").unwrap().release_page(Some("0.2.5")),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/tag/v0.2.5".into())
        );
        assert!(matches!(Shelf::of(r"C:\versions"), Some(Shelf::Folder(_))));
        assert!(Shelf::of("http://a.example/").is_none() && Shelf::of("").is_none() && Shelf::of("versions").is_none());
    }

    #[test]
    fn old_updates_json_still_loads_with_defaults() {
        let parsed: Choice = serde_json::from_str(r#"{"quiet":true,"read":42}"#).unwrap();
        assert!(parsed.quiet);
        assert!(!parsed.auto);
        assert_eq!(parsed.read, 42);
        assert!(parsed.available.is_empty());
        assert!(parsed.release_url.is_empty());
    }

    #[test]
    fn entry_url_is_optional_and_must_use_https() {
        let old: Entry = serde_json::from_str(r#"{"file":"dock.exe","size":10,"packed":5,"sha256":"abc"}"#).unwrap();
        assert_eq!(old.url, None);
        let serialized = serde_json::to_string(&old).unwrap();
        assert!(!serialized.contains("url"));

        let linked = Entry { url: Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/dock.exe.zst".into()), ..old.clone() };
        let back: Entry = serde_json::from_str(&serde_json::to_string(&linked).unwrap()).unwrap();
        assert_eq!(back.url, linked.url);

        let shelf = Shelf::Web("https://github.com/reversodoavesso/aversum-suite/releases/latest/download/".into());
        let bad = Entry { url: Some("http://insecure.example/dock.exe.zst".into()), ..old };
        assert!(shelf.open_entry(&bad, "dock.exe.zst").is_err());
    }

    /// A server that stops answering.
    struct Silent;

    impl Read for Silent {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::TimedOut.into())
        }
    }

    #[test]
    fn a_program_comes_whole_or_not_at_all() {
        let dir = folder("pack");
        let (bytes, mut packed, to) = (b"a program ".repeat(4000), Vec::new(), dir.join("out.exe"));
        let e = Entry::pack("dock.exe", &bytes, &mut packed).unwrap();
        e.unpack(&packed[..], &to, &mut |_| Ok(())).unwrap();
        assert!(e.is(&to) && !e.is(&dir));
        assert!(e.unpack(&packed[..packed.len() / 2], &to, &mut |_| Ok(())).is_err());
        assert!(e.unpack(&packed[..], &to, &mut |_| Err("stop".into())).is_err_and(|e| e == "stop"));
        let silent = std::io::Read::chain(&packed[..packed.len() / 2], Silent);
        assert!(e.unpack(silent, &to, &mut |_| Ok(())).is_err_and(|why| why.starts_with(t!("A leitura parou no meio. Tente de novo."))));
        assert!(Entry { size: 10, ..e.clone() }.unpack(&packed[..], &to, &mut |_| Ok(())).is_err());
        assert!(Entry { sha256: "00".into(), ..e }.unpack(&packed[..], &to, &mut |_| Ok(())).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn it_looks_once_a_day_and_never_when_told_not_to() {
        let c = Choice { read: 1_000_000, ..Default::default() };
        assert!(!c.due(1_000_001) && c.due(1_000_000 + DAY) && c.due(500));
        assert!(!Choice { quiet: true, ..c }.due(9_000_000));
    }
}
