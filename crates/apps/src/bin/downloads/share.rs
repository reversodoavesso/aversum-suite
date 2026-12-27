//! Files the torrent engine only reads: the user's own, that are offered to others, and those of a download that ended. The engine would
//! open them to write, make them anew when they are gone, set their length and delete them. This place for the files does none of it.
//! It also keeps in the list what is on a disk that is away.

use std::{any::TypeId, collections::{BTreeMap, BTreeSet, HashSet}, fs::File, io::{ErrorKind, IoSlice, Read, Seek, SeekFrom}, path::{Path, PathBuf}, sync::{Arc, Mutex}};

use anyhow::{Context, Result, bail, ensure};
use librqbit::{ManagedTorrentShared, TorrentMetadata, storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage, filesystem::{FilesystemStorage, FilesystemStorageFactory}}};

/// Torrents with a file that is gone or another than it was.
#[derive(Clone)]
struct Broken {
    state: PathBuf,
    all: Arc<Mutex<BTreeSet<String>>>,
}

impl Broken {
    /// The engine writes down that such a torrent has nothing, and would believe it once the files are back. So this is written down too,
    /// and what the engine wrote goes before it looks there.
    fn set(&self, hash: &str, broken: bool) {
        let mut all = self.all.lock().unwrap_or_else(|e| e.into_inner());
        let mark = self.state.join(format!("{hash}.broken"));
        let done = if broken {
            all.insert(hash.to_owned());
            std::fs::write(&mark, "")
        } else {
            all.remove(hash);
            if !mark.exists() {
                return;
            }
            gone(&self.state.join(format!("{hash}.bitv"))).and_then(|()| gone(&mark))
        };
        if let Err(e) = done {
            eprintln!("{}: {e}", mark.display());
        }
    }
}

fn gone(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) })
}

/// Where the files of a torrent are, and which of them it takes.
#[derive(Clone, Debug)]
pub struct Place {
    pub folder: PathBuf,
    pub only: Option<Vec<usize>>,
}

/// Knows the folder of each torrent, by its number: the engine does not tell it to a place for files.
#[derive(Clone)]
pub struct Careful {
    file: PathBuf,
    /// The user's own files: of these only their folders are remembered.
    folders: Arc<Mutex<BTreeMap<String, PathBuf>>>,
    /// Downloads that ended.
    over: Arc<Mutex<BTreeMap<String, Place>>>,
    /// Torrents of an earlier start. A new one with no place for its files fails, and these stay in the list.
    old: Arc<Mutex<HashSet<String>>>,
    /// Whether this is for the user's own files alone.
    mine: bool,
    broken: Broken,
}

impl Careful {
    /// `state` is the folder of the engine's own list.
    pub fn new(state: &Path, mine: bool, old: HashSet<String>, over: BTreeMap<String, Place>) -> Self {
        let file = state.join("folders.json");
        let folders = if mine { kit::files::read_json(&file).unwrap_or_default() } else { BTreeMap::new() };
        Self { folders: Arc::new(Mutex::new(folders)), over: Arc::new(Mutex::new(over)), old: Arc::new(Mutex::new(old)), mine, broken: Broken { state: state.to_owned(), all: Arc::default() }, file }
    }

    pub fn is_broken(&self, hash: &str) -> bool {
        self.broken.all.lock().is_ok_and(|b| b.contains(hash))
    }

    pub fn is_over(&self, hash: &str) -> bool {
        self.over.lock().is_ok_and(|o| o.contains_key(hash))
    }

    /// From now on its files are only read.
    pub fn end(&self, hash: String, place: Place) {
        self.over.lock().unwrap_or_else(|e| e.into_inner()).insert(hash, place);
    }

    /// The files that are there are its own.
    pub fn trust(&self, hash: String) {
        self.old.lock().unwrap_or_else(|e| e.into_inner()).insert(hash);
    }

    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, PathBuf>)) -> std::io::Result<()> {
        let mut all = self.folders.lock().unwrap_or_else(|e| e.into_inner());
        change(&mut all);
        kit::files::write_whole(&self.file, &serde_json::to_string_pretty(&*all).map_err(std::io::Error::other)?)
    }

    /// Before the user's own files are given to the engine.
    pub fn know(&self, hash: String, folder: PathBuf) -> std::io::Result<()> {
        self.change(|all| drop(all.insert(hash, folder)))
    }

    pub fn forget(&self, hash: &str) -> std::io::Result<()> {
        self.old.lock().unwrap_or_else(|e| e.into_inner()).remove(hash);
        self.over.lock().unwrap_or_else(|e| e.into_inner()).remove(hash);
        self.broken.all.lock().unwrap_or_else(|e| e.into_inner()).remove(hash);
        gone(&self.broken.state.join(format!("{hash}.broken")))?;
        if self.mine { self.change(|all| drop(all.remove(hash))) } else { Ok(()) }
    }
}

impl StorageFactory for Careful {
    type Storage = Held;

    fn create(&self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> Result<Held> {
        let hash = shared.info_hash.as_string();
        let place = if self.mine {
            let folder = self.folders.lock().unwrap_or_else(|e| e.into_inner()).get(&hash).cloned();
            Some(Place { folder: folder.context("the folder of these files is not known")?, only: None })
        } else {
            self.over.lock().unwrap_or_else(|e| e.into_inner()).get(&hash).cloned()
        };
        Ok(match place {
            Some(place) => Held::Read(Files { place, open: Arc::default(), hash, broken: self.broken.clone() }),
            None => Held::Write { files: Some(FilesystemStorageFactory::default().create(shared, metadata)?), old: self.old.lock().is_ok_and(|o| o.contains(&hash)), hash, broken: self.broken.clone() },
        })
    }

    /// The engine remembers only torrents with files of its own kind. These are the same files, and this session has no other way to them.
    fn is_type_id(&self, id: TypeId) -> bool {
        id == TypeId::of::<FilesystemStorageFactory>() || id == TypeId::of::<Self>()
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

enum Slot {
    /// The room between two files.
    Gap,
    Here(Mutex<File>),
    /// One that was not taken. A piece that it shares with its neighbour may be in it.
    Other(Option<Mutex<File>>),
    Broken,
}

#[derive(Clone)]
pub struct Files {
    place: Place,
    /// Each file with its length.
    open: Arc<Vec<(Slot, u64)>>,
    hash: String,
    broken: Broken,
}

/// The file, when it is as long as it was.
fn same(path: &Path, long: u64) -> Result<File> {
    let file = File::open(path)?;
    ensure!(file.metadata()?.len() == long, "its length has changed");
    Ok(file)
}

impl Files {
    fn init(&mut self, metadata: &TorrentMetadata) {
        let files = metadata.file_infos.iter().enumerate().map(|(i, f)| {
            let path = self.place.folder.join(&f.relative_filename);
            let slot = if f.attrs.padding { Slot::Gap } else if self.place.only.as_ref().is_some_and(|o| !o.contains(&i)) { Slot::Other(File::open(&path).ok().map(Mutex::new)) } else { match same(&path, f.len) {
                Ok(file) => Slot::Here(Mutex::new(file)),
                Err(e) => {
                    eprintln!("{}: {e:#}", path.display());
                    Slot::Broken
                }
            } };
            (slot, f.len)
        }).collect::<Vec<_>>();
        self.broken.set(&self.hash, files.iter().any(|f| matches!(f.0, Slot::Broken)));
        self.open = Arc::new(files);
    }

    fn read(&self, file: usize, offset: u64, buf: &mut [u8]) -> Result<()> {
        let file = match &self.open.get(file).context("no such file")?.0 {
            Slot::Here(file) | Slot::Other(Some(file)) => file,
            Slot::Broken | Slot::Other(None) => bail!("this file has changed"),
            Slot::Gap => {
                buf.fill(0);
                return Ok(());
            }
        };
        let mut file = file.lock().unwrap_or_else(|e| e.into_inner());
        file.seek(SeekFrom::Start(offset))?;
        Ok(file.read_exact(buf)?)
    }
}

/// The files of one torrent.
pub enum Held {
    Read(Files),
    /// One that still comes. No files: its folder could not be reached.
    Write { files: Option<FilesystemStorage>, old: bool, hash: String, broken: Broken },
}

impl Held {
    fn files(&self) -> Result<&FilesystemStorage> {
        match self {
            Self::Write { files: Some(files), .. } => Ok(files),
            Self::Write { .. } => bail!("the folder is away"),
            Self::Read(_) => bail!("these files are only read"),
        }
    }
}

impl TorrentStorage for Held {
    fn init(&mut self, shared: &ManagedTorrentShared, metadata: &TorrentMetadata) -> Result<()> {
        match self {
            Self::Read(files) => files.init(metadata),
            Self::Write { files, old, hash, broken } => {
                let ready = files.as_mut().context("no files")?.init(shared, metadata);
                if let Err(e) = ready {
                    ensure!(*old, e);
                    eprintln!("{hash} waits for its folder: {e:#}");
                    *files = None;
                }
                broken.set(hash, files.is_none());
            }
        }
        Ok(())
    }

    fn pread_exact(&self, file: usize, offset: u64, buf: &mut [u8]) -> Result<()> {
        if let Self::Read(files) = self { files.read(file, offset, buf) } else { self.files()?.pread_exact(file, offset, buf) }
    }

    fn pwrite_all(&self, file: usize, offset: u64, buf: &[u8]) -> Result<()> {
        self.files()?.pwrite_all(file, offset, buf)
    }

    fn pwrite_all_vectored(&self, file: usize, offset: u64, bufs: [IoSlice<'_>; 2]) -> Result<usize> {
        self.files()?.pwrite_all_vectored(file, offset, bufs)
    }

    fn remove_file(&self, file: usize, name: &Path) -> Result<()> {
        self.files()?.remove_file(file, name)
    }

    fn remove_directory_if_empty(&self, path: &Path) -> Result<()> {
        self.files()?.remove_directory_if_empty(path)
    }

    fn ensure_file_length(&self, file: usize, length: u64) -> Result<()> {
        match self {
            Self::Read(files) => ensure!(files.open.get(file).is_some_and(|f| f.1 == length), "these files are not changed"),
            Self::Write { .. } => self.files()?.ensure_file_length(file, length)?,
        }
        Ok(())
    }

    /// The engine asks for this once it has looked the files over. An error stops the torrent, and going on with it opens them anew.
    fn take(&self) -> Result<Box<dyn TorrentStorage>> {
        match self {
            Self::Read(files) => {
                ensure!(!files.open.iter().any(|f| matches!(f.0, Slot::Broken)), "a file is gone or another than it was");
                Ok(Box::new(Self::Read(files.clone())))
            }
            Self::Write { .. } => self.files()?.take(),
        }
    }
}
