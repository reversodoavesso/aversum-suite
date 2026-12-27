//! The work itself, in an order that never leaves the user without a program: ours is there and answers before Windows' own goes.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, bail, ensure};
use apps::updates::{self, Entry, List, Shelf};
use rf_win::control::programs::{self, Packaged, Way};
use serde::{Deserialize, Serialize};

use super::{catalog::{self, Beside, FILES, Native}, pack::{Pack, SETUP, shelved}, place, registry, words};

/// Where the programs come from.
#[derive(Clone, Debug)]
pub enum Source {
    /// Inside an installer: this file, or one that the user chose.
    Pack(Pack),
    /// Beside this program, as they were built.
    Folder(PathBuf),
    /// A version on the web or in a folder.
    Shelf(Shelf, List),
    /// Nowhere: this is the setup that stays with the suite. It changes what is there, and brings nothing new.
    None,
}

/// Hears how many bytes came. An error of it stops the work.
type Step<'a> = &'a mut dyn FnMut(u64) -> Result<(), String>;

impl Source {
    pub fn find() -> Result<Self> {
        let exe = std::env::current_exe()?;
        if let Some(pack) = Pack::open(&exe)? {
            return Ok(Self::Pack(pack));
        }
        let here = exe.parent().context("no folder")?;
        Ok(if here.join("dock.exe").is_file() { Self::Folder(here.into()) } else { Self::None })
    }

    /// How many bytes a program takes, or `None` when it is not here.
    pub fn size(&self, id: &str) -> Option<u64> {
        catalog::files(id).iter().map(|(file, _)| self.file_size(file)).sum()
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Pack(p) => Some(&p.list.version),
            Self::Shelf(_, list) => Some(&list.version),
            Self::Folder(_) => Some(updates::VERSION),
            Self::None => None,
        }
    }

    pub fn notes(&self) -> &str {
        match self {
            Self::Pack(p) => &p.list.notes,
            Self::Shelf(_, list) => &list.notes,
            _ => "",
        }
    }

    fn entry(&self, file: &str) -> Option<&Entry> {
        match self {
            Self::Pack(p) => p.list.entry(file),
            Self::Shelf(_, list) => list.entry(file).or_else(|| list.beside.iter().flat_map(|b| &b.entries).find(|e| e.file == file)),
            _ => None,
        }
    }

    /// The version of a program beside the suite, when it is here whole. An installer has none.
    fn beside(&self, it: &Beside) -> Option<&str> {
        let Self::Shelf(_, list) = self else { return None };
        list.extra(it.item.id).filter(|e| it.files.iter().all(|(file, _)| e.entries.iter().any(|e| e.file == *file))).map(|e| &*e.version)
    }

    /// How many bytes it takes.
    pub fn beside_size(&self, it: &Beside) -> Option<u64> {
        self.beside(it)?;
        it.files.iter().map(|(file, _)| self.file_size(file)).sum()
    }

    fn file_size(&self, file: &str) -> Option<u64> {
        match self {
            Self::Folder(dir) => fs::metadata(dir.join(file)).ok().map(|m| m.len()),
            _ => self.entry(file).map(|e| e.size),
        }
    }

    /// How much has to come from outside for a program.
    fn weight(&self, file: &str) -> u64 {
        match self {
            Self::Shelf(..) => self.entry(file).map_or(0, |e| e.packed),
            _ => self.file_size(file).unwrap_or(0),
        }
    }

    /// Whether the file in `path` is the one that is here.
    fn same(&self, file: &str, path: &Path) -> bool {
        let equal = |ours: std::io::Result<String>| ours.is_ok_and(|h| fs::File::open(path).and_then(updates::hash_of).is_ok_and(|t| h == t));
        if fs::metadata(path).ok().map(|m| m.len()) != self.file_size(file) {
            return false;
        }
        match self {
            Self::Folder(dir) => equal(fs::File::open(dir.join(file)).and_then(updates::hash_of)),
            _ => self.entry(file).is_some_and(|e| e.is(path)),
        }
    }

    fn unpack(&self, file: &str, to: &Path, step: Step) -> Result<()> {
        let missing = || format!("{file} is not here");
        let said = match self {
            Self::Pack(p) if file == SETUP => {
                std::io::copy(&mut p.setup()?, &mut fs::File::create(to)?)?;
                ensure!(p.list.entry(file).is_some_and(|e| e.is(to)), tf!("{} chegou estragado.", file));
                step(p.plain)
            }
            Self::Pack(p) => {
                let e = p.list.entry(file).with_context(missing)?;
                e.unpack(p.at(e)?, to, step)
            }
            Self::Shelf(shelf, _) => {
                let e = self.entry(file).with_context(missing)?;
                e.unpack(shelf.open(&shelved(file)).map_err(anyhow::Error::msg)?, to, step)
            }
            Self::Folder(dir) => step(fs::copy(dir.join(file), to).with_context(|| file.to_string())?),
            Self::None => bail!(missing()),
        };
        said.map_err(anyhow::Error::msg)
    }

    /// Whether another setup than this one is in it, which knows better how to end the work.
    fn other(&self) -> bool {
        match self {
            Self::Shelf(..) => true,
            Self::Pack(p) => std::env::current_exe().is_ok_and(|exe| exe != p.exe),
            _ => false,
        }
    }
}

/// How what a source has stands to what is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Newer,
    /// The version that is here, whole.
    Same,
    /// The version that is here, but some of its files are others.
    Uneven,
    /// The suite is whole, and a program beside it has another version.
    Beside,
    /// Nothing is brought from it: the suite does not go back.
    Older,
}

/// What a source offers to the suite that is installed.
#[derive(Clone, Debug)]
pub struct Offer {
    pub source: Source,
    pub standing: Standing,
    pub version: String,
    /// The installed programs that change.
    pub change: BTreeSet<&'static str>,
    /// Those beside the suite that are installed and change.
    pub beside: BTreeSet<&'static str>,
    /// What has to come for them.
    pub bytes: u64,
}

impl Offer {
    /// Reads every installed program: for the background.
    pub fn of(source: Source) -> Option<Self> {
        Self::at(source, &place::root())
    }

    fn at(source: Source, root: &Path) -> Option<Self> {
        let version = source.version()?.to_owned();
        let here = updates::installed(root).unwrap_or_else(|| "0.0.0".into());
        let order = updates::compare(&version, &here)?;
        if order.is_lt() {
            return Some(Self { source, standing: Standing::Older, version, change: BTreeSet::new(), beside: BTreeSet::new(), bytes: 0 });
        }
        let ids: BTreeSet<_> = catalog::items().map(|i| i.id).filter(|id| catalog::installed(root, id).is_some()).collect();
        let files = needed(&source, root, &ids);
        let change = ids.into_iter().filter(|id| catalog::files(id).iter().any(|(f, _)| files.iter().any(|(n, _)| n == f))).collect();
        let more: Vec<_> = catalog::BESIDE.iter().filter(|b| b.installed(root).is_some()).map(|b| (b.item.id, needed_beside(&source, root, b))).filter(|(_, files)| !files.is_empty()).collect();
        let standing = if order.is_gt() { Standing::Newer } else if !files.is_empty() { Standing::Uneven } else if more.is_empty() { Standing::Same } else { Standing::Beside };
        let bytes = files.iter().chain(more.iter().flat_map(|(_, files)| files)).map(|(f, _)| source.weight(f)).sum();
        Some(Self { standing, version, change, beside: more.into_iter().map(|(id, _)| id).collect(), bytes, source })
    }

    pub fn has(&self, id: &str) -> bool {
        self.standing != Standing::Older && self.source.size(id).is_some()
    }

    pub fn has_beside(&self, it: &Beside) -> bool {
        self.standing != Standing::Older && self.source.beside(it).is_some()
    }

    /// The programs beside the suite that change, with the version that comes.
    pub fn besides(&self) -> impl Iterator<Item = (&'static Beside, &str)> {
        self.beside.iter().filter_map(|id| catalog::find_beside(id)).filter_map(|b| Some((b, self.source.beside(b)?)))
    }
}

/// The files of a program beside the suite that are not as the source has them. None when what is here is newer. The program goes last, as
/// it tells the version.
fn needed_beside(source: &Source, root: &Path, it: &Beside) -> Vec<(String, PathBuf)> {
    let Some(version) = source.beside(it) else { return Vec::new() };
    if it.installed(root).and_then(|p| updates::version_of(&p)).is_some_and(|here| updates::is_newer(&here, version)) {
        return Vec::new();
    }
    let home = it.home(root);
    it.files.iter().rev().map(|(file, to)| (file.to_string(), home.join(to))).filter(|(file, to)| !source.same(file, to)).collect()
}

/// The files of these programs that are not in their place as the source has them, and the setup, last: it says which version is here.
fn needed(source: &Source, root: &Path, ids: &BTreeSet<&'static str>) -> Vec<(String, PathBuf)> {
    let files = catalog::items().filter(|i| ids.contains(i.id) && source.size(i.id).is_some()).flat_map(|i| catalog::files(i.id)).chain([(SETUP.to_owned(), SETUP.into())]);
    files.map(|(file, to)| (file, root.join(to))).filter(|(file, to)| source.file_size(file).is_some() && !source.same(file, to)).collect()
}

fn with_end(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

fn stamp() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// The folder where new programs wait until all of them are there.
const INCOMING: &str = "incoming";

/// Brings these files, all or none. First each comes beside the others and is checked, and nothing changes yet. Then they take their places,
/// and when one cannot, those before it go back. A program that is running goes on with its old file: those are what it gives.
///
/// They wait in the suite's folder `root`, also those that go to a folder beside it, where the user may have files.
fn bring(source: &Source, root: &Path, files: &[(String, PathBuf)], step: &mut dyn FnMut(&str, u64) -> Result<(), String>) -> Result<Vec<PathBuf>> {
    let dir = root.join(INCOMING);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let came = files.iter().try_for_each(|(file, _)| source.unpack(file, &dir.join(file), &mut |n| step(file, n)));
    let swapped = came.and_then(|()| swap(&dir, files));
    let _ = fs::remove_dir_all(&dir);
    swapped
}

fn swap(dir: &Path, files: &[(String, PathBuf)]) -> Result<Vec<PathBuf>> {
    let end = format!(".old{}", stamp());
    let mut moved: Vec<(&PathBuf, Option<PathBuf>)> = Vec::new();
    let mut put = || -> Result<()> {
        for (file, to) in files {
            fs::create_dir_all(to.parent().context("no folder")?)?;
            let old = to.exists().then(|| with_end(to, &end));
            if let Some(old) = &old {
                fs::rename(to, old).with_context(|| to.display().to_string())?;
            }
            moved.push((to, old));
            fs::rename(dir.join(file), to).with_context(|| to.display().to_string())?;
        }
        Ok(())
    };
    if let Err(e) = put() {
        for (to, old) in moved.into_iter().rev() {
            let _ = fs::remove_file(to);
            if let Some(old) = old
                && let Err(e) = fs::rename(&old, to)
            {
                eprintln!("{} did not go back: {e}", to.display());
            }
        }
        return Err(e);
    }
    Ok(moved.into_iter().filter(|(_, old)| old.as_ref().is_some_and(|old| fs::remove_file(old).is_err())).map(|(to, _)| to.clone()).collect())
}

/// The old files of a program, from changes while it ran.
fn olds(path: &Path) -> Vec<PathBuf> {
    leftovers(path, ".old")
}

/// The files that are called as this one with an end and a number.
fn leftovers(path: &Path, end: &str) -> Vec<PathBuf> {
    let Some((dir, name)) = path.parent().zip(path.file_name()) else { return Vec::new() };
    let start = format!("{}{end}", name.to_string_lossy());
    let old = |f: &PathBuf| f.file_name().is_some_and(|n| n.to_string_lossy().strip_prefix(&start).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
    fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(old).collect()
}

/// Takes a program away, with its old files: one of those would be taken for a change that did not end.
fn clear(path: &Path) -> Result<()> {
    olds(path).iter().chain([&path.to_owned()]).try_for_each(|p| leave(p))
}

/// One that is running cannot be deleted, but it can be moved out of the way: it goes on with the file until it closes.
fn leave(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {}
    }
    fs::rename(path, with_end(path, &format!(".gone{}", stamp()))).with_context(|| path.display().to_string())
}

/// Files that earlier copies had under other names.
const FORMER: [&str; 2] = ["rustyfiles-shellguard.exe", "rustyfiles-elevated.exe"];

/// The old files of programs that were running and have closed since, and what is not used any more. An old file with no new one in its place
/// is from a change that the PC did not end, and goes back: gives those. Only while [`alone`], or a change that goes on would be one of them.
fn sweep(root: &Path) -> Vec<PathBuf> {
    let mut back = Vec::new();
    let _ = fs::remove_dir_all(root.join(INCOMING));
    for dir in [root.to_owned(), root.join("current")] {
        for f in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let of = |end: &str| name.rsplit_once(end).filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(|(of, _)| dir.join(of));
            if let Some(whole) = of(".old").filter(|p| !p.exists()) {
                if fs::rename(f.path(), &whole).is_ok() {
                    back.push(whole);
                }
            } else if of(".old").is_some() || of(".gone").is_some() || name.ends_with(".new") || FORMER.contains(&name.as_str()) {
                let _ = fs::remove_file(f.path());
            }
        }
    }
    back
}

/// The leftovers of the files that the setup put for a program beside the suite, as [`sweep`] does in the suite's folder. Here only those names
/// are ours.
fn sweep_beside(root: &Path, it: &Beside) {
    let home = it.home(root);
    for path in it.files.iter().map(|(_, name)| home.join(name)) {
        let mut old = leftovers(&path, ".old");
        if !path.exists() {
            old.sort();
            if let Some(newest) = old.pop() {
                let _ = fs::rename(newest, &path);
            }
        }
        for f in old.into_iter().chain(leftovers(&path, ".gone")) {
            let _ = fs::remove_file(f);
        }
    }
}

/// While it is there, the shortcut of a program beside the suite may not have been made.
fn begun(root: &Path, it: &Beside) -> PathBuf {
    root.join(format!("{UNSETTLED}-{}", it.item.id))
}

/// Gives why its shortcut was not made.
fn settle_beside(root: &Path, it: &Beside) -> Result<()> {
    if it.installed(root).is_some() {
        registry::start_beside(root, it)?;
    }
    match fs::remove_file(begun(root, it)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// While it is there, the languages, shortcuts and kinds of file may not be those of the programs.
const UNSETTLED: &str = "unsettled";

/// Whether this program is the setup of the suite that is installed. Another one has other languages, names and kinds of file, and leaves
/// them to that one.
fn is_ours(root: &Path) -> bool {
    updates::installed(root).is_none_or(|v| v == updates::VERSION)
}

/// Ends what a PC that went off, or a file in use, left undone. For when the window opens.
pub fn recover() {
    let root = place::root();
    if !root.is_dir() {
        return;
    }
    // Another window that works now ends its own.
    let Ok(_alone) = alone(&root) else { return };
    for b in catalog::BESIDE {
        sweep_beside(&root, b);
        if begun(&root, b).exists()
            && let Err(e) = settle_beside(&root, b)
        {
            eprintln!("{}: {e:#}", b.item.id);
        }
    }
    let back = sweep(&root);
    if (!back.is_empty() || root.join(UNSETTLED).exists())
        && is_ours(&root)
        && let Err(e) = settle()
    {
        eprintln!("the suite was not settled: {e:#}");
    }
}

/// Held while programs come and go: two windows of the setup do not work at once.
fn alone(root: &Path) -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    fs::create_dir_all(root)?;
    fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).custom_flags(DELETE_ON_CLOSE).open(root.join("working"))
        .map_err(|e| if e.raw_os_error() == Some(32) { anyhow::anyhow!(t!("Outra janela da Central está instalando algo agora.")) } else { e.into() })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub install: BTreeSet<&'static str>,
    pub replace: BTreeSet<&'static str>,
    /// Packages of Windows.
    pub remove: BTreeSet<&'static str>,
    /// Those beside the suite that are brought too. One that is not named stays as it is.
    pub beside: BTreeSet<&'static str>,
}

impl Plan {
    /// What an app of Windows waits for before it may go: ours must be in the plan.
    pub fn may_remove(&self, native: &Native) -> bool {
        native.ours.is_none_or(|id| self.install.contains(id))
    }

    /// Without what no longer holds after a program was left out.
    pub fn settle(&mut self) {
        self.replace.retain(|id| self.install.contains(id));
        let gone: Vec<_> = self.remove.iter().copied().filter(|p| catalog::find_native(p).is_none_or(|n| !self.may_remove(n))).collect();
        for package in gone {
            self.remove.remove(package);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub doing: String,
    /// 0 to 1
    pub done: f32,
    /// Nothing has changed yet, and the user can still give it up.
    pub waits: bool,
    /// The suite has changed already, and what goes on is a program beside it.
    pub rest: bool,
    /// The user gave it up.
    pub stop: bool,
}

pub type Told = Arc<Mutex<Progress>>;

fn tell(told: &Told, doing: impl Into<String>, done: f32) {
    if let Ok(mut t) = told.lock() {
        (t.doing, t.done) = (doing.into(), done);
    }
}

fn may_stop(told: &Told, yes: bool) {
    if let Ok(mut t) = told.lock() {
        t.waits = yes;
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub removed: Vec<&'static str>,
    /// What did not work, for the user.
    pub failed: Vec<String>,
    /// Files of programs that go on as they were until they close.
    pub busy: Vec<PathBuf>,
    /// The user gave it up before anything changed.
    pub stopped: bool,
}

impl Report {
    /// The programs that have to be opened again.
    pub fn to_reopen(&self, root: &Path) -> Vec<&'static catalog::Item> {
        let beside = catalog::BESIDE.iter().filter(|b| self.busy.contains(&b.program(root))).map(|b| &b.item);
        catalog::items().filter(|i| catalog::files(i.id).iter().any(|(_, f)| self.busy.contains(&root.join(f)))).chain(beside).collect()
    }

    pub fn setup_changed(&self, root: &Path) -> bool {
        self.busy.contains(&root.join(SETUP))
    }
}

/// An app of Windows that was taken away here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removed {
    pub package: String,
    pub family: String,
}

fn removed_file() -> PathBuf {
    apps::data_dir().join("removed.json")
}

pub fn removed() -> Vec<Removed> {
    let read = |text: String| serde_json::from_str(&text).map_err(|e| eprintln!("removed.json: {e}")).ok();
    fs::read_to_string(removed_file()).ok().and_then(read).unwrap_or_default()
}

fn keep_removed(all: &[Removed]) -> Result<()> {
    Ok(apps::write_whole(&removed_file(), &serde_json::to_string_pretty(all)?)?)
}

/// The apps of Windows that this user has and may take away.
pub fn natives() -> Result<Vec<Packaged>, String> {
    let names: Vec<_> = catalog::NATIVES.iter().map(|n| n.package).collect();
    let mut found = programs::packaged(&names)?;
    if place::sandbox().is_some() {
        let gone = removed();
        found.retain(|p| !gone.iter().any(|g| g.package == p.name));
    }
    Ok(found)
}

fn remove(native: &'static Native) -> Result<()> {
    let found: Vec<_> = natives().map_err(anyhow::Error::msg)?.into_iter().filter(|p| p.name == native.package).collect();
    // Noted before, so that the way back is known even when this program stops in the middle.
    let mut all = removed();
    for p in &found {
        let it = Removed { package: p.name.clone(), family: p.family.clone() };
        if !all.contains(&it) {
            all.push(it);
        }
    }
    keep_removed(&all)?;
    for p in found.iter().filter(|_| place::sandbox().is_none()) {
        if let Err(e) = programs::uninstall(&Way::Package(p.full.clone())) {
            all.retain(|r| r.package != p.name);
            keep_removed(&all)?;
            anyhow::bail!(e);
        }
    }
    Ok(())
}

/// `Ok(false)`: Windows no longer keeps it, and the Store's page for it was opened.
pub fn bring_back(it: &Removed) -> Result<bool, String> {
    let here = place::sandbox().is_some() || programs::bring_back(&it.family).is_ok();
    if here {
        let mut all = removed();
        all.retain(|r| r != it);
        keep_removed(&all).map_err(|e| e.to_string())?;
    } else {
        rf_win::shell::open(Path::new(&programs::store_page(&it.family))).map_err(|e| e.to_string())?;
    }
    Ok(here)
}

/// An app that came back by the Store is no longer missing.
pub fn forget_what_came_back(present: &[Packaged]) -> Vec<Removed> {
    let mut all = removed();
    let before = all.len();
    all.retain(|r| !present.iter().any(|p| p.family == r.family));
    if all.len() != before {
        let _ = keep_removed(&all);
    }
    all
}

/// The dock keeps Windows' taskbar out of sight: it gives it back when it is asked to close.
fn close_dock(root: &Path) {
    if place::sandbox().is_none()
        && let Some(dock) = catalog::installed(root, "dock")
    {
        let _ = std::process::Command::new(dock).arg("--quit").status();
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
}

/// The dock as it is now in its folder, in the place of the one that runs.
pub fn restart_dock() -> std::io::Result<()> {
    let root = place::root();
    let Some(dock) = catalog::installed(&root, "dock").filter(|_| place::sandbox().is_none()) else { return Ok(()) };
    close_dock(&root);
    for _ in 0..50 {
        if !apps::dock_runs() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    std::process::Command::new(dock).args(registry::is_on("dock").then_some("--taskbar")).spawn().map(drop)
}

/// They go wherever the programs go.
const LICENCES: [(&str, &str); 3] = [
    ("LICENSE.txt", include_str!("../../../../../LICENSE")),
    ("THIRD-PARTY-NOTICES.md", include_str!("../../../../../THIRD-PARTY-NOTICES.md")),
    ("LIBRARIES.txt", include_str!("../../../libraries.txt")),
];

/// What the file manager starts with. Its settings are beside itself.
const FILES_SETTINGS: &str = r#"language = "system"
theme = "system"
backdrop = "acrylic"
auto_update = false
run_in_background = false
show_whats_new = false
star_asked = true
donate_never = true
tips_off = true
quick_setup_closed = true
quick_search = false
dock_enabled = false
seasonal_decor = false
seasonal_desktop_snow = false
"#;

/// Gives the files of programs that go on with their old one.
fn install(source: &Source, root: &Path, plan: &Plan, told: &Told) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(root.join("current"))?;
    fs::create_dir_all(root.join("data"))?;
    let here = updates::installed(root);
    ensure!(!here.is_some_and(|h| source.version().is_some_and(|v| updates::is_newer(&h, v))), t!("A versão instalada é mais nova que esta."));
    // Those that are there to be put and are not here already. One that is only installed stays as it is.
    let files = needed(source, root, &plan.install);
    let whole = files.iter().filter_map(|(f, _)| source.file_size(f)).sum::<u64>().max(1) as f32;
    let name = |file: &str| catalog::items().find(|i| catalog::files(i.id).iter().any(|(f, _)| f == file)).map_or(t!("Central de aplicativos"), |i| lang::say(i.name));
    let mut came = 0;
    fs::write(root.join(UNSETTLED), "")?;
    may_stop(told, true);
    let busy = bring(source, root, &files, &mut |file, n| {
        came += n;
        tell(told, tf!("Copiando {}", name(file)), 0.8 * came as f32 / whole);
        if told.lock().is_ok_and(|t| t.stop) { Err("stopped".into()) } else { Ok(()) }
    });
    may_stop(told, false);
    let busy = busy?;
    if is_ours(root) {
        about(root)?;
    }
    let settings = root.join("data").join("settings.toml");
    if plan.install.contains(FILES) && !settings.exists() {
        fs::write(settings, FILES_SETTINGS)?;
    }
    for item in catalog::items().filter(|i| plan.install.contains(i.id)) {
        ensure!(catalog::installed(root, item.id).is_some(), tf!("{} não foi copiado", lang::say(item.name)));
    }
    Ok(busy)
}

/// What goes with the programs: the languages and the licences.
fn about(root: &Path) -> Result<()> {
    words::put(root)?;
    for (name, text) in LICENCES {
        fs::write(root.join(name), text)?;
    }
    let marker = root.join(".portable");
    if !marker.exists() {
        fs::write(marker, "")?;
    }
    Ok(())
}

/// The programs that are here, and those of them in the place of Windows' own.
pub fn present() -> Plan {
    let root = place::root();
    let install: BTreeSet<_> = catalog::items().map(|i| i.id).filter(|id| catalog::installed(&root, id).is_some()).collect();
    Plan { replace: install.iter().copied().filter(|id| registry::is_on(id)).collect(), install, ..Default::default() }
}

/// What the setup of a new version does once its programs are in place: it knows its own languages, names and kinds of file.
pub fn settle() -> Result<()> {
    let root = place::root();
    about(&root)?;
    registry::apply(&root, &present().replace)?;
    lists(&root)?;
    settled(&root)?;
    ready_soon(&root);
    Ok(())
}

/// Every program that is here opens at once the next time, also the first one. It takes a minute or so when all are new.
pub fn ready(root: &Path) {
    // One at a time. The programs may have changed since the other one began, so this one comes after it.
    let turn = std::env::temp_dir().join(format!("{}-ready", apps::SUITE));
    let Some(_turn) = (0..180).find_map(|i| {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        system::held::hold(&turn, false).ok()
    }) else { return };
    // The one that the setup offers to open goes first.
    let ids = ["dock"].into_iter().chain(catalog::items().map(|i| i.id).filter(|id| *id != "dock"));
    let beside = catalog::BESIDE.iter().filter_map(|b| b.installed(root));
    for program in ids.flat_map(catalog::files).map(|(_, f)| root.join(f)).chain(beside) {
        // (one may have gone meanwhile)
        if program.is_file() && let Err(e) = system::ready::examine(&program) {
            eprintln!("{}: {e}", program.display());
        }
    }
}

/// [`ready`] in another process, which nobody waits for.
fn ready_soon(root: &Path) {
    use std::{os::windows::process::CommandExt, process::Stdio};
    const QUIET: u32 = 0x0800_0000 | 0x4000; // no window, below normal priority
    let started = std::process::Command::new(root.join(SETUP)).arg("ready").creation_flags(QUIET).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Err(e) = started {
        eprintln!("the programs were not made ready: {e}");
    }
}

fn settled(root: &Path) -> Result<()> {
    match fs::remove_file(root.join(UNSETTLED)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// The Start menu and Windows' list of installed programs, as what is in `root` now.
pub fn lists(root: &Path) -> Result<()> {
    let bytes = catalog::items().flat_map(|i| catalog::files(i.id)).filter_map(|(_, f)| fs::metadata(root.join(f)).ok()).map(|m| m.len()).sum();
    registry::start_menu(root)?;
    registry::list_in_windows(root, bytes)
}

/// Puts a program beside the suite in its folder, with its shortcut, and tells its files that go on with the old one. `Ok(false)`: the user gave it
/// up, and it is as it was. The bar goes on from where it is.
fn install_beside(source: &Source, root: &Path, it: &Beside, told: &Told, report: &mut Report) -> Result<bool> {
    let home = it.home(root);
    sweep_beside(root, it);
    let from = told.lock().map_or(0., |t| t.done);
    let files = needed_beside(source, root, it);
    let whole = files.iter().filter_map(|(f, _)| source.file_size(f)).sum::<u64>().max(1) as f32;
    let mut came = 0;
    if !files.is_empty() {
        fs::write(begun(root, it), "")?;
        may_stop(told, true);
        let mut gave_up = false;
        let busy = bring(source, root, &files, &mut |_, n| {
            came += n;
            tell(told, tf!("Copiando {}", lang::say(it.item.name)), from + (0.95 - from) * came as f32 / whole);
            gave_up = told.lock().is_ok_and(|t| t.stop);
            if gave_up { Err("stopped".into()) } else { Ok(()) }
        });
        may_stop(told, false);
        if busy.is_err() {
            let _ = fs::remove_file(begun(root, it));
            // Goes only when it is empty: it was made for this.
            let _ = fs::remove_dir(&home);
            if gave_up {
                return Ok(false);
            }
        }
        report.busy.extend(busy?);
    }
    ensure!(it.installed(root).is_some(), tf!("{} não foi copiado", lang::say(it.item.name)));
    // The program is there all the same, and the next time the window opens it is tried again.
    if let Err(e) = settle_beside(root, it) {
        report.failed.push(tf!("O menu Iniciar não foi atualizado: {e:#}"));
    }
    Ok(true)
}

/// Brings only this program, and leaves the suite as it is.
pub fn add_beside(source: &Source, it: &Beside, told: &Told) -> Report {
    let root = place::root();
    let mut report = Report::default();
    tell(told, t!("Preparando"), 0.);
    let _alone = match alone(&root) {
        Ok(held) => held,
        Err(e) => {
            report.failed.push(format!("{e:#}"));
            return report;
        }
    };
    match install_beside(source, &root, it, told, &mut report) {
        Ok(true) => ready_soon(&root),
        Ok(false) => report.stopped = true,
        Err(e) => report.failed.push(tf!("A cópia parou: {e:#}. Nada do Windows foi mudado.")),
    }
    tell(told, t!("Pronto"), 1.);
    report
}

/// Takes away what was brought, and nothing that the user has beside it.
fn clear_beside(root: &Path, it: &Beside) -> Result<()> {
    let home = it.home(root);
    // The shortcut first, while it can be told whose it is.
    registry::leave_beside(root, it)?;
    let files = it.files.iter().map(|(_, name)| home.join(name));
    for (i, file) in files.flat_map(|f| [leftovers(&f, ".old"), leftovers(&f, ".gone"), vec![f]].concat()).enumerate() {
        // One that is running goes to the folder for temporary files: here nothing may look for it again.
        let away = || fs::rename(&file, std::env::temp_dir().join(format!("{}-{}-{}-{i}.old", it.item.id, std::process::id(), stamp())));
        if file.exists() && fs::remove_file(&file).is_err() && away().is_err() {
            leave(&file)?;
        }
    }
    let _ = fs::remove_file(begun(root, it));
    let _ = fs::remove_dir(&home);
    Ok(())
}

pub fn remove_beside(it: &Beside, told: &Told) -> Report {
    let root = place::root();
    let mut report = Report::default();
    tell(told, t!("Retirando os programas"), 0.5);
    if let Err(e) = alone(&root).and_then(|_alone| clear_beside(&root, it)) {
        report.failed.push(tf!("{} não foi retirado: {e:#}", lang::say(it.item.name)));
    }
    tell(told, t!("Pronto"), 1.);
    report
}

/// Everything in `plan`. Nothing of Windows is removed when anything before it failed.
pub fn run(source: &Source, plan: &Plan, told: &Told) -> Report {
    let root = place::root();
    let mut report = Report::default();
    tell(told, t!("Preparando"), 0.);
    let _alone = match alone(&root) {
        Ok(held) => held,
        Err(e) => {
            report.failed.push(format!("{e:#}"));
            return report;
        }
    };
    // One that comes back from a change that did not end was not here when the plan was made: it is not one to take away.
    let back = sweep(&root);
    let mut plan = plan.clone();
    for item in catalog::items().filter(|i| catalog::files(i.id).iter().any(|(_, f)| back.contains(&root.join(f)))) {
        plan.install.insert(item.id);
        if registry::is_on(item.id) {
            plan.replace.insert(item.id);
        }
    }
    let plan = &plan;
    match install(source, &root, plan, told) {
        Ok(busy) => {
            report.busy = busy;
            // One that came too late to stop the suite is not for what follows.
            if let Ok(mut t) = told.lock() {
                (t.stop, t.rest) = (false, true);
            }
        }
        Err(_) if told.lock().is_ok_and(|t| t.stop) => {
            let _ = settled(&root);
            report.stopped = true;
            return report;
        }
        Err(e) => {
            report.failed.push(tf!("A cópia parou: {e:#}. Nada do Windows foi mudado."));
            return report;
        }
    }
    tell(told, t!("Entrando no lugar dos aplicativos do Windows"), 0.82);
    let left: Vec<_> = catalog::items().filter(|i| !plan.install.contains(i.id) && catalog::installed(&root, i.id).is_some()).collect();
    let dock_goes = left.iter().any(|i| i.id == "dock") || registry::is_on("dock") && !plan.replace.contains("dock");
    // The place is given back first: nothing may point at a program that is no longer there.
    if let Err(e) = registry::apply(&root, &plan.replace) {
        report.failed.push(tf!("Uma substituição não funcionou: {e:#}"));
    }
    if dock_goes {
        close_dock(&root);
    }
    for item in left {
        for (_, file) in catalog::files(item.id) {
            if let Err(e) = clear(&root.join(file)) {
                report.failed.push(tf!("{} não foi retirado: {e:#}", lang::say(item.name)));
            }
        }
    }
    if source.other() || !is_ours(&root) {
        match std::process::Command::new(root.join(SETUP)).arg("settle").status() {
            Ok(s) if s.success() => {}
            said => {
                eprintln!("setup settle: {said:?}");
                report.failed.push(t!("Os programas são os novos, mas os textos e os atalhos podem ser os antigos. Abra a Central de novo para terminar.").into());
            }
        }
    } else {
        if let Err(e) = lists(&root).and_then(|()| settled(&root)) {
            report.failed.push(tf!("O menu Iniciar não foi atualizado: {e:#}"));
        }
        ready_soon(&root);
    }
    let beside: Vec<_> = plan.beside.iter().filter_map(|id| catalog::find_beside(id)).collect();
    for it in &beside {
        if let Err(e) = install_beside(source, &root, it, told, &mut report) {
            report.failed.push(tf!("{} não foi copiado", lang::say(it.item.name)) + &format!(": {e:#}"));
        }
    }
    if !beside.is_empty() {
        ready_soon(&root);
    }
    let going: Vec<_> = plan.remove.iter().filter_map(|p| catalog::find_native(p)).collect();
    if !report.failed.is_empty() {
        if !going.is_empty() {
            report.failed.push(t!("Por isso, nenhum aplicativo do Windows foi removido.").into());
        }
        return report;
    }
    for (i, native) in going.iter().enumerate() {
        tell(told, tf!("Removendo {} do Windows", lang::say(native.name)), 0.88 + 0.12 * i as f32 / going.len() as f32);
        if native.ours.is_some_and(|id| catalog::installed(&root, id).is_none()) {
            continue;
        }
        match remove(native) {
            Ok(()) => report.removed.push(lang::say(native.name)),
            Err(e) => report.failed.push(tf!("{} não foi removido: {e:#}", lang::say(native.name))),
        }
    }
    tell(told, t!("Pronto"), 1.);
    report
}

/// Gives Windows its place back and takes the programs away. What the user made and chose with them stays.
pub fn uninstall(told: &Told) -> Report {
    let root = place::root();
    let mut report = Report::default();
    let _alone = match alone(&root) {
        Ok(held) => held,
        Err(e) => {
            report.failed.push(format!("{e:#}"));
            return report;
        }
    };
    tell(told, t!("Devolvendo o lugar aos aplicativos do Windows"), 0.1);
    if let Err(e) = registry::apply(&root, &BTreeSet::new()) {
        report.failed.push(tf!("O Windows não voltou ao que era, e por isso os programas ficaram: {e:#}"));
        return report;
    }
    close_dock(&root);
    tell(told, t!("Retirando os programas"), 0.5);
    // Without the setup nothing else would take these away.
    for it in catalog::BESIDE {
        if let Err(e) = clear_beside(&root, it) {
            report.failed.push(tf!("{} não foi retirado: {e:#}", lang::say(it.item.name)));
        }
    }
    let setup = root.join("setup.exe");
    let files = catalog::items().flat_map(|i| catalog::files(i.id)).map(|(_, f)| root.join(f)).chain(LICENCES.map(|(name, _)| root.join(name))).chain([root.join(".portable"), root.join(UNSETTLED), setup]);
    // With what earlier changes left of programs that ran.
    let files = files.flat_map(|f| olds(&f).into_iter().chain([f]));
    for (i, file) in files.enumerate() {
        // One that is running, as this one may be, goes to the folder for temporary files, which Windows empties.
        let away = || fs::rename(&file, std::env::temp_dir().join(format!("{}-{}-{i}.old", apps::SUITE, std::process::id())));
        if file.exists() && fs::remove_file(&file).is_err() && away().is_err() {
            report.failed.push(tf!("{} está em uso e ficou no lugar.", file.display()));
        }
    }
    sweep(&root);
    if let Err(e) = registry::start_menu(&root) {
        report.failed.push(tf!("O menu Iniciar não foi limpo: {e:#}"));
    }
    registry::leave_windows_list();
    words::leave(&root);
    drop(_alone);
    // Each goes only when it is empty.
    let _ = fs::remove_dir(root.join("current"));
    let _ = fs::remove_dir(&root);
    tell(told, t!("Pronto"), 1.);
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::tests::{build, folder};

    #[test]
    fn an_app_of_windows_waits_for_ours() {
        let mut plan = Plan { install: ["calculator", "viewer"].into(), replace: ["calculator", "dock"].into(), remove: ["Microsoft.WindowsCalculator", "Microsoft.Paint", "Microsoft.Copilot"].into(), ..Default::default() };
        plan.settle();
        assert_eq!(plan.replace, ["calculator"].into());
        assert_eq!(plan.remove, ["Microsoft.Copilot", "Microsoft.WindowsCalculator"].into());
        plan.install.remove("calculator");
        plan.settle();
        assert_eq!(plan.remove, ["Microsoft.Copilot"].into());
    }

    #[test]
    fn a_program_is_replaced_whole_or_not_at_all() {
        let dir = folder("work");
        let (from, root) = (dir.join("from"), dir.join("root"));
        fs::create_dir_all(&from).unwrap();
        build(&from);
        let source = Source::Folder(from.clone());
        let told = Told::default();
        let plan = Plan { install: ["calculator", FILES].into(), ..Default::default() };
        assert!(source.size(FILES).unwrap() > source.size("calculator").unwrap());
        install(&source, &root, &plan, &told).unwrap();
        assert!(catalog::installed(&root, "calculator").is_some() && catalog::installed(&root, FILES).is_some());
        assert!(catalog::installed(&root, "dock").is_none());
        assert!(root.join("data/settings.toml").is_file() && root.join("setup.exe").is_file());

        // What is the same is not put again.
        assert!(needed(&source, &root, &plan.install).is_empty());

        // The file is gone from the source: the installed one stays.
        fs::remove_file(from.join("calculator.exe")).unwrap();
        assert!(source.size("calculator").is_none());
        install(&source, &root, &plan, &told).unwrap();
        assert!(catalog::installed(&root, "calculator").is_some());
        assert!(root.join(UNSETTLED).exists(), "until the shortcuts are made too");

        // One in use makes room, and the old file is swept once it is free.
        let calc = catalog::installed(&root, "calculator").unwrap();
        let old = with_end(&calc, ".old123");
        fs::write(&old, "").unwrap();
        fs::write(root.join("Meu.oldies"), "").unwrap();
        sweep(&root);
        assert!(!old.exists() && root.join("Meu.oldies").exists());

        // The PC went off between the two halves of a change: the old one goes back. One that was taken away does not.
        fs::rename(&calc, &old).unwrap();
        fs::write(root.join("Other.exe.gone5"), "").unwrap();
        assert_eq!(sweep(&root), [calc.clone()]);
        assert!(calc.is_file() && !old.exists() && !root.join("Other.exe").exists() && !root.join("Other.exe.gone5").exists());

        // One that is taken away does not come back by its old file.
        fs::write(&old, "").unwrap();
        clear(&calc).unwrap();
        assert!(sweep(&root).is_empty() && !calc.exists() && !old.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    fn version(dir: &Path, mark: &str) -> Source {
        let (from, to) = (dir.join(format!("build-{mark}")), dir.join(format!("shelf-{mark}")));
        fs::create_dir_all(&from).unwrap();
        build(&from);
        for file in ["calculator.exe", "viewer.exe", SETUP] {
            fs::write(from.join(file), format!("{file} {mark}").repeat(3000)).unwrap();
        }
        crate::pack::release(&from, &to, "news", None).unwrap();
        // (`updates` has the tests of the signature)
        let list = updates::List::read(&fs::read(to.join(updates::LIST)).unwrap()).unwrap();
        let shelf = Shelf::Folder(to);
        assert!(shelf.list().is_err(), "a version with no signature is not taken");
        Source::Shelf(shelf, list)
    }

    fn text(root: &Path, id: &str) -> String {
        fs::read_to_string(catalog::installed(root, id).unwrap()).unwrap()
    }

    #[test]
    fn a_version_brings_only_what_changed() {
        let dir = folder("version");
        let root = dir.join("root");
        let (one, two) = (version(&dir, "one"), version(&dir, "two"));
        let plan = Plan { install: ["calculator", "viewer", "notes"].into(), ..Default::default() };
        install(&one, &root, &plan, &Told::default()).unwrap();
        assert_eq!(Offer::at(one, &root).unwrap().change, BTreeSet::new());
        let offer = Offer::at(two.clone(), &root).unwrap();
        assert_eq!(offer.change, ["calculator", "viewer"].into());
        assert!(offer.bytes > 0 && offer.has("dock") && offer.standing == Standing::Newer);

        // The setup goes last: it says which version is here.
        let files = needed(&two, &root, &plan.install);
        assert_eq!(files.len(), 3);
        assert_eq!(files[2].0, SETUP);
        install(&two, &root, &plan, &Told::default()).unwrap();
        assert!(text(&root, "viewer").starts_with("viewer.exe two") && !root.join(INCOMING).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    /// The same version of the suite, with this version of what is beside it.
    fn beside_version(dir: &Path, mark: &str, v: [u8; 3]) -> Source {
        let from = dir.join(format!("build-{mark}"));
        let Source::Shelf(Shelf::Folder(to), _) = version(dir, mark) else { unreachable!() };
        for (file, _) in catalog::BESIDE[0].files {
            fs::write(from.join(file), crate::pack::tests::numbered(&format!("{file} {mark} "), v)).unwrap();
        }
        let suite: Vec<u8> = updates::VERSION.split('.').map(|n| n.parse().unwrap()).collect();
        fs::write(from.join(SETUP), crate::pack::tests::numbered("the same setup", suite.try_into().unwrap())).unwrap();
        fs::write(from.join("calculator.exe"), "the same calculator").unwrap();
        crate::pack::release(&from, &to, "", None).unwrap();
        let list = List::read(&fs::read(to.join(updates::LIST)).unwrap()).unwrap();
        Source::Shelf(Shelf::Folder(to), list)
    }

    #[test]
    fn a_program_beside_the_suite_comes_changes_and_goes_alone() {
        let dir = folder("beside");
        let root = dir.join("root");
        let it = &catalog::BESIDE[0];
        let (one, two) = (beside_version(&dir, "one", [0, 8, 7]), beside_version(&dir, "two", [0, 8, 8]));
        let home = it.home(&root);
        let put = |source: &Source, told: &Told| {
            let files = needed_beside(source, &root, it);
            bring(source, &root, &files, &mut |_, _| if told.lock().is_ok_and(|t| t.stop) { Err("stopped".into()) } else { Ok(()) })
        };
        let begins = |mark: &str| fs::read(it.program(&root)).unwrap().starts_with(format!("reelioz.exe {mark}").as_bytes());

        // Those who do not have it are told of no change, and a suite that does not know of it reads the same list.
        let plan = Plan { install: ["calculator"].into(), ..Default::default() };
        install(&one, &root, &plan, &Told::default()).unwrap();
        let offer = Offer::at(one.clone(), &root).unwrap();
        assert!(offer.has_beside(it) && offer.beside.is_empty() && offer.standing == Standing::Same);
        assert!(one.beside_size(it).unwrap() > 0 && Source::Folder(dir.join("build-one")).beside(it).is_none());

        put(&one, &Told::default()).unwrap();
        assert!(it.files.iter().all(|(_, f)| home.join(f).is_file()) && needed_beside(&one, &root, it).is_empty());
        // What the user keeps there.
        fs::create_dir_all(home.join("definitions")).unwrap();
        fs::write(home.join("definitions/site.yml"), "mine").unwrap();
        fs::write(home.join("ffmpeg.exe"), "mine").unwrap();
        let kept = || fs::read_to_string(home.join("definitions/site.yml")).unwrap() == "mine" && fs::read_to_string(home.join("ffmpeg.exe")).unwrap() == "mine";

        let offer = Offer::at(two.clone(), &root).unwrap();
        assert!(offer.beside == [it.item.id].into() && offer.change.is_empty() && offer.bytes > 0 && offer.standing == Standing::Beside);
        assert_eq!(offer.besides().map(|(b, v)| (b.item.id, v)).collect::<Vec<_>>(), [("reelioz", "0.8.8")]);
        // Given up, it stays as it was.
        let told = Told::default();
        told.lock().unwrap().stop = true;
        assert!(put(&two, &told).is_err() && begins("one"));
        put(&two, &Told::default()).unwrap();
        assert!(begins("two") && kept() && !home.join(INCOMING).exists());
        // Never back.
        assert!(needed_beside(&one, &root, it).is_empty());

        // Names that the suite's own sweep would take away are the user's here. Only leftovers of our files go, and come back when needed.
        fs::create_dir_all(home.join(INCOMING)).unwrap();
        let theirs = ["incoming/film.mkv", "ffmpeg.exe.old1", "config.new", "x.gone5"];
        for f in theirs {
            fs::write(home.join(f), "mine").unwrap();
        }
        fs::write(home.join("Reelioz.exe.old3"), "").unwrap();
        fs::write(home.join("Reelioz.exe.gone4"), "").unwrap();
        sweep_beside(&root, it);
        assert!(!home.join("Reelioz.exe.old3").exists() && !home.join("Reelioz.exe.gone4").exists());
        fs::rename(it.program(&root), home.join("Reelioz.exe.old3")).unwrap();
        sweep_beside(&root, it);
        assert!(begins("two"));

        for (_, file) in it.files {
            clear(&home.join(file)).unwrap();
        }
        sweep_beside(&root, it);
        assert!(it.installed(&root).is_none() && kept() && theirs.iter().all(|f| home.join(f).is_file()));
        // The suite did not notice.
        assert!(catalog::installed(&root, "calculator").is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_change_that_stops_leaves_everything_as_it_was() {
        let dir = folder("stops");
        let root = dir.join("root");
        let (one, two) = (version(&dir, "one"), version(&dir, "two"));
        let plan = Plan { install: ["calculator", "viewer"].into(), ..Default::default() };
        install(&one, &root, &plan, &Told::default()).unwrap();
        let whole = |root: &Path| text(root, "calculator").starts_with("calculator.exe one") && text(root, "viewer").starts_with("viewer.exe one");

        // The user gives it up.
        let told = Told::default();
        told.lock().unwrap().stop = true;
        assert!(install(&two, &root, &plan, &told).is_err() && whole(&root));

        // The last one is damaged on the way.
        fs::write(dir.join("shelf-two").join(shelved(SETUP)), "x").unwrap();
        assert!(install(&two, &root, &plan, &Told::default()).is_err() && whole(&root) && !root.join(INCOMING).exists());

        // One of them has no way into its place.
        let ready = dir.join("ready");
        fs::create_dir_all(&ready).unwrap();
        fs::write(ready.join("calculator.exe"), "new").unwrap();
        let files = ["calculator", "viewer"].map(|id| (format!("{id}.exe"), catalog::installed(&root, id).unwrap()));
        assert!(swap(&ready, &files).is_err() && whole(&root));
        assert!(fs::read_dir(&root).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().contains(".old")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_that_runs_is_told() {
        let dir = folder("runs");
        let root = dir.join("root");
        let (one, two) = (version(&dir, "one"), version(&dir, "two"));
        let plan = Plan { install: ["calculator", "viewer"].into(), ..Default::default() };
        install(&one, &root, &plan, &Told::default()).unwrap();
        // A program that runs, in the place of the calculator: it waits for a line.
        let calc = catalog::installed(&root, "calculator").unwrap();
        fs::copy(PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe"), &calc).unwrap();
        let mut runs = std::process::Command::new(&calc).args(["/d", "/c", "set /p x="]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let busy = install(&two, &root, &plan, &Told::default()).unwrap();
        assert!(text(&root, "calculator").starts_with("calculator.exe two"));
        let report = Report { busy, ..Default::default() };
        assert_eq!(report.to_reopen(&root).iter().map(|i| i.id).collect::<Vec<_>>(), ["calculator"]);
        assert!(!report.setup_changed(&root));
        runs.kill().unwrap();
        runs.wait().unwrap();

        let first = alone(&root).unwrap();
        assert!(alone(&root).is_err());
        drop(first);
        alone(&root).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
