//! The setup with the programs inside, in one file: the plain `setup.exe`, each file packed with zstd, a list of them in JSON, the
//! signature of the list, the length of both and a mark. `setup pack <build> <to>` writes it. Windows runs it as it runs the plain one.
//!
//! `setup release <build> <folder>` writes the same programs as a version that installed suites update from: `apps::updates` reads it.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, ensure};
use apps::updates::{self, Entry, LONGEST, List};

use super::catalog;

const MARK: &[u8; 8] = b"SUITEPK2";
/// In an installer it is not packed: it is what the installer begins with.
pub const SETUP: &str = "setup.exe";

#[derive(Clone, Debug)]
pub struct Pack {
    pub exe: PathBuf,
    /// Where the plain program ends.
    pub plain: u64,
    pub list: List,
    /// It is from who makes the suite, as far as this build can tell. One that runs already does not ask.
    pub trusted: bool,
}

impl Pack {
    /// `None` for a program that carries nothing.
    pub fn open(exe: &Path) -> Result<Option<Self>> {
        let mut f = File::open(exe)?;
        let whole = f.metadata()?.len();
        if whole < 16 {
            return Ok(None);
        }
        f.seek(SeekFrom::Start(whole - 16))?;
        let mut tail = [0; 16];
        f.read_exact(&mut tail)?;
        if &tail[8..] != MARK {
            return Ok(None);
        }
        let number = |b: &[u8]| Ok::<_, anyhow::Error>(u64::from(u32::from_le_bytes(b.try_into()?)));
        let (signature, text) = (number(&tail[..4])?, number(&tail[4..8])?);
        let long = signature + text;
        ensure!(long <= LONGEST && long + 16 <= whole, "the list of programs is damaged");
        f.seek(SeekFrom::Start(whole - 16 - long))?;
        let mut bytes = vec![0; long as usize];
        f.read_exact(&mut bytes)?;
        let (text, signature) = bytes.split_at(text as usize);
        let list = List::read(text).map_err(anyhow::Error::msg)?;
        let trusted = updates::trusted(text, &String::from_utf8_lossy(signature));
        let fits = |e: &Entry| e.at.checked_add(e.packed).is_some_and(|end| end <= whole);
        ensure!(list.entries.iter().all(fits), "the file is not whole");
        let plain = list.entry(SETUP).context("the list has no setup")?.size;
        ensure!(plain <= whole, "the file is not whole");
        Ok(Some(Self { exe: exe.into(), plain, list, trusted }))
    }

    /// The packed form of one program.
    pub fn at(&self, entry: &Entry) -> std::io::Result<File> {
        let mut f = File::open(&self.exe)?;
        f.seek(SeekFrom::Start(entry.at))?;
        Ok(f)
    }

    /// The setup itself, without what it carries.
    pub fn setup(&self) -> std::io::Result<impl Read> {
        Ok(File::open(&self.exe)?.take(self.plain))
    }
}

/// The built names of every program. All must be there.
fn names(build: &Path) -> Result<Vec<String>> {
    let mut names: Vec<String> = catalog::items().flat_map(|i| catalog::files(i.id)).map(|f| f.0).collect();
    names.sort();
    let missing: Vec<_> = names.iter().map(String::as_str).chain([SETUP]).filter(|n| !build.join(n).is_file()).collect();
    ensure!(missing.is_empty(), "not built: {}", missing.join(", "));
    ensure!(Pack::open(&build.join(SETUP))?.is_none(), "{SETUP} already carries programs");
    if let Some(home) = dirs::home_dir() {
        for file in names.iter().map(String::as_str).chain([SETUP]) {
            ensure!(!names_folder(&std::fs::read(build.join(file))?, &home), "{file} tells the name of this user's folder: build with scripts/build-release.ps1");
        }
    }
    Ok(names)
}

/// Whether the path of a folder is somewhere in a program, as the compiler leaves those of the sources.
fn names_folder(program: &[u8], folder: &Path) -> bool {
    let path = folder.to_string_lossy().to_lowercase();
    let wide: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let forms = [path.clone().into_bytes(), path.replace('\\', "/").into_bytes(), path.replace('\\', r"\\").into_bytes(), wide];
    forms.iter().any(|form| program.windows(form.len()).any(|w| w[0].eq_ignore_ascii_case(&form[0]) && w.eq_ignore_ascii_case(form)))
}

fn pack_one(build: &Path, file: &str, out: &mut impl Write) -> Result<Entry> {
    let entry = Entry::pack(file, &std::fs::read(build.join(file))?, out)?;
    println!("{file}: {} KB, {} KB packed", entry.size / 1024, entry.packed / 1024);
    Ok(entry)
}

/// `build` holds the programs under their built names.
pub fn write(build: &Path, to: &Path, notes: &str, secret: Option<&str>) -> Result<u64> {
    let names = names(build)?;
    let part = to.with_extension("part");
    let mut out = File::create(&part)?;
    let plain = std::fs::read(build.join(SETUP))?;
    out.write_all(&plain)?;
    let plain = Entry { file: SETUP.into(), size: plain.len() as u64, at: 0, packed: 0, sha256: updates::hash_of(&plain[..])?, url: None };
    let mut list = List { version: updates::VERSION.into(), notes: notes.into(), entries: vec![plain] };
    for file in names {
        let at = out.stream_position()?;
        list.entries.push(Entry { at, ..pack_one(build, &file, &mut out)? });
    }
    let text = serde_json::to_vec(&list)?;
    let signature = signature(&text, secret)?.unwrap_or_default();
    out.write_all(&text)?;
    out.write_all(signature.as_bytes())?;
    for long in [signature.len(), text.len()] {
        out.write_all(&(long as u32).to_le_bytes())?;
    }
    out.write_all(MARK)?;
    out.sync_all()?;
    let whole = out.stream_position()?;
    drop(out);
    std::fs::rename(&part, to)?;
    Ok(whole)
}

fn signature(text: &[u8], secret: Option<&str>) -> Result<Option<String>> {
    let Some(secret) = secret else { return Ok(None) };
    let signature = updates::sign(text, secret).map_err(|e| anyhow!("the key: {e}"))?;
    // (a test signs with a key of its own)
    ensure!(cfg!(test) || updates::trusted(text, &signature), "this is not the key whose other half is in release.txt");
    Ok(Some(signature))
}

/// How a program is called in the folder of a version.
pub fn shelved(file: &str) -> String {
    format!("{file}.zst")
}

/// Options controlling how a release folder is generated.
#[derive(Clone, Debug, Default)]
pub struct ReleaseOptions<'a> {
    pub notes: &'a str,
    pub secret: Option<&'a str>,
    /// Folder containing an earlier `list.json` (and optionally `*.exe.zst`) to reuse unchanged entries by SHA-256.
    pub reuse: Option<&'a Path>,
    /// Base HTTPS download URL of the earlier release (e.g. `https://github.com/owner/repo/releases/download/v0.2.5/`).
    /// When set, unchanged non-setup entries are omitted from `to` and linked via `Entry.url`.
    pub base_url: Option<&'a str>,
}

/// Summary of what `release_with` packed, reused from cache, or linked from a base release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReleaseStats {
    pub packed_bytes: u64,
    pub packed_count: usize,
    pub reused_cache: usize,
    pub linked_base: usize,
}

/// Writes a version into `to`. The list goes last, so that who looks meanwhile finds nothing half done, or a program that does not fit the
/// list and is refused. `secret` signs it.
#[allow(dead_code)]
pub fn release(build: &Path, to: &Path, notes: &str, secret: Option<&str>) -> Result<u64> {
    Ok(release_with(build, to, ReleaseOptions { notes, secret, ..Default::default() })?.packed_bytes)
}

fn load_previous_list(dir: &Path, required: bool) -> Result<Option<List>> {
    let path = dir.join(updates::LIST);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !required => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("read previous list {}", path.display())),
    };
    List::read(&bytes).map(Some).map_err(|e| anyhow!("{}: {e}", path.display()))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Writes a version into `to`, optionally reusing unchanged `.exe.zst` files from a cache folder or linking them to a base HTTPS release.
pub fn release_with(build: &Path, to: &Path, opts: ReleaseOptions<'_>) -> Result<ReleaseStats> {
    let names = names(build)?;
    let base_url = match opts.base_url {
        Some(raw) => Some(suite::updates::normalize_url(raw).ok_or_else(|| anyhow!("base URL must start with https://: {raw}"))?),
        None => None,
    };
    if base_url.is_some() && opts.reuse.is_none() {
        anyhow::bail!("--base-url requires --reuse pointing to a folder with the base release's list.json");
    }
    let previous = match opts.reuse {
        Some(dir) => load_previous_list(dir, base_url.is_some())?,
        None => None,
    };
    std::fs::create_dir_all(to)?;
    let mut list = List { version: updates::VERSION.into(), notes: opts.notes.into(), ..Default::default() };
    let mut stats = ReleaseStats::default();
    for file in names.iter().map(String::as_str).chain([SETUP]) {
        let raw = std::fs::read(build.join(file)).with_context(|| format!("read {file}"))?;
        let size = raw.len() as u64;
        let sha256 = updates::hash_of(&raw[..])?;
        let prev = previous.as_ref().and_then(|l| l.entry(file)).filter(|e| e.size == size && e.sha256 == sha256);
        let out_file = to.join(shelved(file));

        if file != SETUP
            && let (Some(base), Some(prev)) = (base_url.as_deref(), prev)
        {
            match std::fs::remove_file(&out_file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            let url = prev.url.clone().or_else(|| Some(format!("{base}{}", shelved(file))));
            list.entries.push(Entry { file: file.into(), size, at: 0, packed: prev.packed, sha256, url });
            stats.linked_base += 1;
            println!("{file}: linked from base release ({} KB packed)", prev.packed / 1024);
            continue;
        }

        if let (Some(reuse_dir), Some(prev)) = (opts.reuse, prev)
            && !same_dir(reuse_dir, to)
        {
            let cached = reuse_dir.join(shelved(file));
            if std::fs::metadata(&cached).is_ok_and(|m| m.is_file() && m.len() == prev.packed) {
                std::fs::copy(&cached, &out_file).with_context(|| format!("copy cached {}", cached.display()))?;
                list.entries.push(Entry { file: file.into(), size, at: 0, packed: prev.packed, sha256, url: None });
                stats.packed_bytes += prev.packed;
                stats.reused_cache += 1;
                println!("{file}: reused cached .zst ({} KB packed)", prev.packed / 1024);
                continue;
            }
        }

        let mut bytes = Vec::new();
        let entry = Entry::pack(file, &raw, &mut bytes)?;
        std::fs::write(&out_file, bytes)?;
        println!("{file}: {} KB, {} KB packed", entry.size / 1024, entry.packed / 1024);
        stats.packed_bytes += entry.packed;
        stats.packed_count += 1;
        list.entries.push(entry);
    }
    let text = serde_json::to_string_pretty(&list)?;
    match signature(text.as_bytes(), opts.secret)? {
        Some(signature) => std::fs::write(to.join(updates::SIGNATURE), signature)?,
        None => match std::fs::remove_file(to.join(updates::SIGNATURE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        },
    }
    apps::write_whole(&to.join(updates::LIST), &text).context(updates::LIST)?;
    Ok(stats)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn a_program_that_tells_the_users_folder_is_found() {
        let home = Path::new(r"C:\Users\ana");
        let wide: Vec<u8> = "xC:\\Users\\ana\\y".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(names_folder(br"at c:\users\ANA\.cargo\x.rs", home) && names_folder(b"C:/Users/ana/x", home) && names_folder(br"C:\\Users\\ana", home) && names_folder(&wide, home));
        assert!(!names_folder(br"at ~\.cargo\x.rs, C:\Users\Public", home));
    }

    /// A build with a small file in the place of each program.
    pub fn build(dir: &Path) {
        for (file, _) in catalog::items().flat_map(|i| catalog::files(i.id)) {
            std::fs::write(dir.join(&file), format!("this is {file} ").repeat(500)).unwrap();
        }
        std::fs::write(dir.join(SETUP), b"the plain setup, as it was built").unwrap();
    }

    pub fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("suite-setup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn what_goes_in_comes_out_and_damage_is_noticed() {
        let dir = folder("pack");
        build(&dir);
        let (to, out) = (dir.join("one.exe"), dir.join("out"));
        assert!(Pack::open(&dir.join(SETUP)).unwrap().is_none());
        let (secret, public) = updates::new_key().unwrap();
        write(&dir, &to, "news", Some(&secret)).unwrap();
        {
            // The signature is of the list, which holds the sums of everything, the plain setup too.
            let bytes = std::fs::read(&to).unwrap();
            let long = |at: usize| u32::from_le_bytes(bytes[bytes.len() - at..bytes.len() - at + 4].try_into().unwrap()) as usize;
            let (end, sign, text) = (bytes.len() - 16, long(16), long(12));
            assert!(updates::signed(&bytes[end - sign - text..end - sign], &bytes[end - sign..end], &public));
        }
        let pack = Pack::open(&to).unwrap().unwrap();
        assert_eq!((pack.plain, pack.list.version.as_str(), pack.list.notes.as_str()), (std::fs::metadata(dir.join(SETUP)).unwrap().len(), updates::VERSION, "news"));
        let dock = pack.list.entry("dock.exe").unwrap();
        let mut came = 0;
        dock.unpack(pack.at(dock).unwrap(), &out, &mut |n| { came += n; Ok(()) }).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(dir.join("dock.exe")).unwrap());
        assert_eq!(came, dock.size);

        let mut bytes = std::fs::read(&to).unwrap();
        bytes[(dock.at + dock.packed / 2) as usize] ^= 0xff;
        std::fs::write(&to, bytes).unwrap();
        assert!(dock.unpack(pack.at(dock).unwrap(), &out, &mut |_| Ok(())).is_err());
        assert!(write(&dir.join("nothing"), &to, "", None).unwrap_err().to_string().starts_with("not built"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn release_reuses_unchanged_zst_cache() {
        let dir = folder("reuse-cache");
        let (build_dir, v1, v2) = (dir.join("build"), dir.join("v1"), dir.join("v2"));
        std::fs::create_dir_all(&build_dir).unwrap();
        build(&build_dir);
        let (secret, _) = updates::new_key().unwrap();
        let s1 = release_with(&build_dir, &v1, ReleaseOptions { notes: "v1", secret: Some(&secret), ..Default::default() }).unwrap();
        let total = s1.packed_count;
        assert!(total > 2 && s1.reused_cache == 0 && s1.linked_base == 0);

        let updated_notes = b"updated notes binary payload ".repeat(500);
        std::fs::write(build_dir.join("notes.exe"), &updated_notes).unwrap();
        let s2 = release_with(&build_dir, &v2, ReleaseOptions { notes: "v2", secret: Some(&secret), reuse: Some(&v1), ..Default::default() }).unwrap();
        assert_eq!(s2.packed_count, 1);
        assert_eq!(s2.reused_cache, total - 1);
        assert_eq!(s2.linked_base, 0);

        let list = updates::List::read(&std::fs::read(v2.join(updates::LIST)).unwrap()).unwrap();
        assert!(list.entries.iter().all(|e| e.url.is_none()));
        let notes = list.entry("notes.exe").unwrap();
        let unpacked = dir.join("notes-unpacked.exe");
        notes.unpack(std::fs::File::open(v2.join(shelved("notes.exe"))).unwrap(), &unpacked, &mut |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(&unpacked).unwrap(), updated_notes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn delta_release_links_unchanged_files_and_chains() {
        let dir = folder("delta-chain");
        let (build_dir, v1, v2, v3) = (dir.join("build"), dir.join("v1"), dir.join("v2"), dir.join("v3"));
        std::fs::create_dir_all(&build_dir).unwrap();
        build(&build_dir);
        let (secret, _) = updates::new_key().unwrap();
        let s1 = release_with(&build_dir, &v1, ReleaseOptions { notes: "v1", secret: Some(&secret), ..Default::default() }).unwrap();

        // v2 changes only notes.exe and links unchanged apps to v0.2.5
        std::fs::write(build_dir.join("notes.exe"), b"notes v2 payload ".repeat(500)).unwrap();
        let s2 = release_with(
            &build_dir,
            &v2,
            ReleaseOptions {
                notes: "v2",
                secret: Some(&secret),
                reuse: Some(&v1),
                base_url: Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/"),
            },
        )
        .unwrap();
        assert_eq!(s2.packed_count, 1); // notes.exe
        assert_eq!(s2.reused_cache, 1); // setup.exe reused from local cache
        assert_eq!(s2.linked_base, s1.packed_count - 2);
        assert!(v2.join(shelved("notes.exe")).is_file());
        assert!(v2.join(shelved(SETUP)).is_file());
        assert!(v2.join(updates::LIST).is_file());
        assert!(v2.join(updates::SIGNATURE).is_file());
        assert!(!v2.join(shelved("dock.exe")).exists());

        let l2 = updates::List::read(&std::fs::read(v2.join(updates::LIST)).unwrap()).unwrap();
        assert_eq!(l2.entry("notes.exe").unwrap().url, None);
        assert_eq!(l2.entry(SETUP).unwrap().url, None);
        assert_eq!(
            l2.entry("dock.exe").unwrap().url.as_deref(),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/dock.exe.zst")
        );

        // v3 chains on top of v2 and changes only clock.exe
        std::fs::write(build_dir.join("clock.exe"), b"clock v3 payload ".repeat(500)).unwrap();
        let s3 = release_with(
            &build_dir,
            &v3,
            ReleaseOptions {
                notes: "v3",
                secret: Some(&secret),
                reuse: Some(&v2),
                base_url: Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.6/"),
            },
        )
        .unwrap();
        assert_eq!(s3.packed_count, 1); // clock.exe
        assert_eq!(s3.reused_cache, 1); // setup.exe reused from local cache
        assert_eq!(s3.linked_base, s1.packed_count - 2);
        let l3 = updates::List::read(&std::fs::read(v3.join(updates::LIST)).unwrap()).unwrap();
        assert_eq!(l3.entry("clock.exe").unwrap().url, None);
        assert_eq!(
            l3.entry("notes.exe").unwrap().url.as_deref(),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.6/notes.exe.zst")
        );
        assert_eq!(
            l3.entry("dock.exe").unwrap().url.as_deref(),
            Some("https://github.com/reversodoavesso/aversum-suite/releases/download/v0.2.5/dock.exe.zst")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
