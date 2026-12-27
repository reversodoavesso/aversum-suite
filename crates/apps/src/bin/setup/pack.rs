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
use apps::updates::{self, Entry, Extra, LONGEST, List};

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
    no_home(build, names.iter().map(String::as_str).chain([SETUP]))?;
    Ok(names)
}

fn no_home<'a>(build: &Path, files: impl Iterator<Item = &'a str>) -> Result<()> {
    let Some(home) = dirs::home_dir() else { return Ok(()) };
    for file in files {
        ensure!(!names_folder(&std::fs::read(build.join(file))?, &home), "{file} tells the name of this user's folder: build with scripts/build-release.ps1");
    }
    Ok(())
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
    let plain = Entry { file: SETUP.into(), size: plain.len() as u64, at: 0, packed: 0, sha256: updates::hash_of(&plain[..])? };
    let mut list = List { version: updates::VERSION.into(), notes: notes.into(), entries: vec![plain], ..Default::default() };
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

/// Writes a version into `to`. The list goes last, so that who looks meanwhile finds nothing half done, or a program that does not fit the
/// list and is refused. `secret` signs it.
pub fn release(build: &Path, to: &Path, notes: &str, secret: Option<&str>) -> Result<u64> {
    let names = names(build)?;
    let versions = catalog::BESIDE.iter().map(|b| beside(build, b)).collect::<Result<Vec<_>>>()?;
    std::fs::create_dir_all(to)?;
    let mut list = List { version: updates::VERSION.into(), notes: notes.into(), ..Default::default() };
    let put = |file: &str| -> Result<Entry> {
        let mut bytes = Vec::new();
        let entry = pack_one(build, file, &mut bytes)?;
        std::fs::write(to.join(shelved(file)), bytes)?;
        Ok(entry)
    };
    for file in names.iter().map(String::as_str).chain([SETUP]) {
        list.entries.push(put(file)?);
    }
    for (b, version) in catalog::BESIDE.iter().zip(versions) {
        list.beside.push(Extra { id: b.item.id.into(), version, entries: b.files.iter().map(|(file, _)| put(file)).collect::<Result<_>>()? });
    }
    let text = serde_json::to_string_pretty(&list)?;
    match signature(text.as_bytes(), secret)? {
        Some(signature) => std::fs::write(to.join(updates::SIGNATURE), signature)?,
        None => match std::fs::remove_file(to.join(updates::SIGNATURE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        },
    }
    apps::write_whole(&to.join(updates::LIST), &text).context(updates::LIST)?;
    Ok(list.entries.iter().chain(list.beside.iter().flat_map(|b| &b.entries)).map(|e| e.packed).sum())
}

/// The version of a program beside the suite, when all that goes with it is in the build.
fn beside(build: &Path, it: &catalog::Beside) -> Result<String> {
    let missing: Vec<_> = it.files.iter().map(|f| f.0).filter(|n| !build.join(n).is_file()).collect();
    ensure!(missing.is_empty(), "not built: {}", missing.join(", "));
    no_home(build, it.files.iter().map(|f| f.0))?;
    updates::version_of(&build.join(it.files[0].0)).with_context(|| format!("{} tells no version", it.files[0].0))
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
        for (file, _) in catalog::BESIDE.iter().flat_map(|b| b.files) {
            std::fs::write(dir.join(file), numbered(file, [1, 2, 3])).unwrap();
        }
    }

    /// Something with the number that Windows keeps in a program.
    pub fn numbered(text: &str, v: [u8; 3]) -> Vec<u8> {
        let number = [0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0, v[1], 0, v[0], 0, 0, 0, v[2], 0];
        [text.repeat(300).as_bytes(), &number].concat()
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
}
