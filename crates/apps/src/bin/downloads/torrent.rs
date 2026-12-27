//! Torrents. The engine keeps what it was given in the suite's folder and goes on with it when it starts again.

use std::{
    num::NonZeroU32,
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use librqbit::{Api, AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session, SessionOptions, SessionPersistenceConfig, TorrentStatsState, api::TorrentIdOrHash, limits::LimitsConfig};

use crate::{Item, Shape, State, stream::Door};

/// Cells of the map of what has come.
const CELLS: usize = 120;

/// How long the files of a magnet link are looked for among those who have them.
const SEARCH: Duration = Duration::from_secs(90);

/// A torrent that was read and not started: the user still chooses its files.
#[derive(Clone)]
pub struct Found {
    pub name: String,
    pub files: Vec<(String, u64)>,
    bytes: Vec<u8>,
    peers: Vec<std::net::SocketAddr>,
}

pub struct Engine {
    session: Arc<Session>,
    api: Api,
    door: OnceLock<Door>,
    rt: tokio::runtime::Runtime,
}

/// How much of each stretch of the torrent is here, from its pieces.
fn cells(have: impl ExactSizeIterator<Item = bool>) -> Vec<f32> {
    let pieces = have.len();
    let count = pieces.min(CELLS);
    let mut cells = vec![(0u32, 0u32); count];
    for (i, here) in have.enumerate() {
        let cell = &mut cells[i * count / pieces];
        *cell = (cell.0 + u32::from(here), cell.1 + 1);
    }
    cells.into_iter().map(|(here, of)| here as f32 / of.max(1) as f32).collect()
}

/// A name that is one folder and nothing else, on any system the files may end up on.
fn one_folder(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    !name.contains('\\') && matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None))
}

fn limits(down: u64) -> Option<NonZeroU32> {
    NonZeroU32::new(u32::try_from(down).unwrap_or(u32::MAX))
}

impl Engine {
    /// With `alone`, nobody is looked for: a test neither uses nor touches the network.
    pub fn start(state: PathBuf, folder: PathBuf, down: u64, alone: bool) -> Result<Self, String> {
        std::fs::create_dir_all(&state).map_err(|e| e.to_string())?;
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
        let mut options = SessionOptions {
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json { folder: Some(state) }),
            disable_trackers: alone,
            disable_local_service_discovery: true,
            ratelimits: LimitsConfig { download_bps: limits(down), upload_bps: None },
            // Only calls out: Windows' firewall is not asked to open a door.
            listen: None,
            ..Default::default()
        };
        if alone {
            options.dht = None;
        }
        let session = rt.block_on(Session::new_with_opts(folder, options)).map_err(|e| format!("{e:#}"))?;
        Ok(Self { api: Api::new(session.clone(), None), session, door: OnceLock::new(), rt })
    }

    /// Read a magnet link or a torrent file. Blocks for as long as [`SEARCH`].
    pub fn look(&self, from: &str) -> Result<Found, String> {
        let add = if from.starts_with("magnet:") { AddTorrent::from_url(from.to_owned()) } else { AddTorrent::from_local_filename(from).map_err(|_| t!("Este arquivo de torrent não pôde ser lido.").to_owned())? };
        let options = AddTorrentOptions { list_only: true, ..Default::default() };
        let read = self.rt.block_on(async { tokio::time::timeout(SEARCH, self.session.add_torrent(add, Some(options))).await });
        let list = match read {
            Err(_) => return Err(t!("Ninguém com este torrent respondeu. Tente mais tarde.").into()),
            Ok(Err(e)) => {
                eprintln!("the torrent was not read: {e:#}");
                return Err(t!("O torrent não pôde ser lido. O arquivo ou o link está com defeito.").into());
            }
            Ok(Ok(AddTorrentResponse::ListOnly(list))) => list,
            Ok(Ok(_)) => return Err(t!("Este torrent já está na lista.").into()),
        };
        let files = list.info.iter_file_details().map(|f| (f.filename.to_pathbuf().to_string_lossy().into_owned(), f.len)).collect::<Vec<_>>();
        let name = list.info.name().map(|n| n.into_owned()).filter(|n| !n.is_empty()).or_else(|| files.first().map(|f| f.0.clone())).unwrap_or_default();
        Ok(Found { name, files, bytes: list.torrent_bytes.to_vec(), peers: list.seen_peers })
    }

    /// Start the chosen files of `found`. Nothing that is in the folder is written over.
    pub fn add(&self, found: Found, chosen: Vec<usize>, folder: &Path) -> Result<String, String> {
        let into = if found.files.len() < 2 { folder.to_owned() } else {
            if !one_folder(&found.name) {
                return Err(t!("O nome deste torrent não serve para uma pasta.").into());
            }
            crate::link::free(folder, &crate::link::safe_name(&found.name), Path::exists)
        };
        let options = AddTorrentOptions {
            only_files: (chosen.len() < found.files.len()).then_some(chosen),
            output_folder: Some(into.to_string_lossy().into_owned()),
            initial_peers: Some(found.peers).filter(|p| !p.is_empty()),
            ..Default::default()
        };
        match self.rt.block_on(self.session.add_torrent(AddTorrent::from_bytes(found.bytes), Some(options))) {
            Ok(AddTorrentResponse::AlreadyManaged(..)) => Err(t!("Este torrent já está na lista.").into()),
            Ok(AddTorrentResponse::Added(id, _)) => Ok(format!("t{id}")),
            Ok(_) => Err(t!("O torrent não começou.").into()),
            Err(e) => Err(tf!("O torrent não começou: {e:#}")),
        }
    }

    fn all(&self) -> Vec<(usize, Arc<ManagedTorrent>)> {
        self.session.with_torrents(|all| all.map(|(id, t)| (id, t.clone())).collect())
    }

    pub fn items(&self) -> Vec<Item> {
        self.all().into_iter().map(|(id, t)| {
            let s = t.stats();
            let live = s.live.as_ref();
            let play = main_file(&t).filter(|(_, file)| rf_player::can_open(file));
            let many = t.with_metadata(|m| m.file_infos.len() > 1).unwrap_or(false);
            Item {
                id: format!("t{id}"),
                name: t.name().unwrap_or_else(|| t!("Torrent").into()),
                path: place(&t),
                main: play.as_ref().filter(|_| many).map(|(_, file)| t.output_folder().join(file)),
                done: s.progress_bytes, total: s.total_bytes,
                down: live.map_or(0, |l| l.download_speed.as_bytes()), up: live.map_or(0, |l| l.upload_speed.as_bytes()),
                sent: s.uploaded_bytes,
                peers: live.map_or(0, |l| l.snapshot.peer_stats.live as usize),
                state: match (&s.error, s.state) {
                    (Some(e), _) => State::Failed(tf!("O torrent parou: {e}")),
                    (_, TorrentStatsState::Initializing { .. }) => State::Checking,
                    (_, TorrentStatsState::Paused) if !s.finished => State::Paused,
                    (_, TorrentStatsState::Live) if s.finished => State::Sharing,
                    _ if s.finished => State::Whole,
                    _ => State::Going,
                },
                torrent: true,
                shape: Shape::Map(if s.finished { Vec::new() } else { self.map(id) }),
                watch: play.filter(|_| !s.finished).and_then(|(i, file)| Some((i, file.file_name()?.to_string_lossy().into_owned()))),
                ..Item::default()
            }
        }).collect()
    }

    fn map(&self, id: usize) -> Vec<f32> {
        self.api.api_dump_haves(TorrentIdOrHash::Id(id)).map(|(have, pieces)| cells(have.iter().by_vals().take(pieces as usize).collect::<Vec<_>>().into_iter())).unwrap_or_default()
    }

    /// Where the player reads a file of a torrent that is still coming.
    pub fn watch(&self, id: &str, file: usize, name: &str) -> Result<String, String> {
        let id = id.strip_prefix('t').and_then(|n| n.parse().ok()).ok_or(t!("Só um torrent pode ser assistido enquanto baixa."))?;
        if self.door.get().is_none() {
            let door = self.rt.block_on(Door::open(self.session.clone())).map_err(|e| tf!("O filme não pôde ser aberto: {e}"))?;
            let _ = self.door.set(door);
        }
        Ok(self.door.get().ok_or(t!("O filme não pôde ser aberto."))?.address(id, file, name))
    }

    /// The files of a torrent that ended, for the mark that Windows gives to what comes from elsewhere.
    pub fn files(&self, id: &str) -> Vec<PathBuf> {
        let Some(t) = self.find(id) else { return Vec::new() };
        let folder = t.output_folder().to_owned();
        t.with_metadata(|m| m.file_infos.iter().map(|f| folder.join(&f.relative_filename)).collect()).unwrap_or_default()
    }

    fn find(&self, id: &str) -> Option<Arc<ManagedTorrent>> {
        self.session.get(TorrentIdOrHash::Id(id.strip_prefix('t')?.parse().ok()?))
    }

    pub fn pause(&self, id: &str, on: bool) -> Result<(), String> {
        let Some(t) = self.find(id) else { return Ok(()) };
        if t.is_paused() == on {
            return Ok(());
        }
        self.rt.block_on(async { if on { self.session.pause(&t).await } else { self.session.unpause(&t).await } }).map_err(|e| format!("{e:#}"))
    }

    pub fn remove(&self, id: &str, files: bool) -> Result<(), String> {
        let Some(t) = self.find(id) else { return Ok(()) };
        self.rt.block_on(self.session.delete(TorrentIdOrHash::Id(t.id()), files)).map_err(|e| format!("{e:#}"))
    }

    pub fn limit(&self, down: u64) {
        self.session.ratelimits.set_download_bps(limits(down));
    }

    pub fn stop(self) {
        self.rt.block_on(self.session.stop());
        self.rt.shutdown_timeout(Duration::from_secs(3));
    }
}

/// The largest of the chosen files, which is what a torrent is about: its number and its place in the folder.
fn main_file(t: &ManagedTorrent) -> Option<(usize, PathBuf)> {
    let chosen = t.only_files();
    t.with_metadata(|m| {
        let files = m.file_infos.iter().enumerate().filter(|(i, _)| chosen.as_ref().is_none_or(|c| c.contains(i)));
        let (i, file) = files.max_by_key(|(_, f)| f.len)?;
        Some((i, file.relative_filename.clone()))
    }).ok()?
}

/// The folder of a torrent with many files, or its only file. Empty while its files are not known, so that nobody takes the folder of
/// all the downloads for it.
fn place(t: &ManagedTorrent) -> PathBuf {
    let folder = t.output_folder().to_owned();
    match t.with_metadata(|m| if let [one] = m.file_infos.as_slice() { Some(one.relative_filename.clone()) } else { None }) {
        Ok(Some(one)) => folder.join(one),
        Ok(None) => folder,
        Err(_) => PathBuf::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_says_how_much_of_each_stretch_is_here() {
        assert_eq!(cells([true, false, true].into_iter()), [1., 0., 1.]);
        let many = cells((0..240).map(|i| i < 121).collect::<Vec<_>>().into_iter());
        assert_eq!((many.len(), many[59], many[60], many[61]), (120, 1., 0.5, 0.));
        assert!(cells(Vec::new().into_iter()).is_empty());
    }

    #[test]
    fn a_torrent_cannot_choose_where_it_goes() {
        assert!(one_folder("Fotos 2026"));
        for bad in ["..", "a/b", r"a\b", r"C:\x", "", "/x"] {
            assert!(!one_folder(bad), "{bad}");
        }
    }

    /// One copy has the files and another one takes them, both here and with nobody else.
    #[test]
    fn a_torrent_comes_whole_from_another_computer() {
        let base = std::env::temp_dir().join(format!("lioz-peers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (source, to) = (base.join("Fotos"), base.join("baixados"));
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let whole: Vec<u8> = (0..700_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(source.join("a.bin"), &whole).unwrap();
        std::fs::write(source.join("b.bin"), b"outro").unwrap();

        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let (giver, bytes) = rt.block_on(async {
            let made = librqbit::create_torrent(&source, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await.unwrap().as_bytes().unwrap();
            let listen = librqbit::ListenerOptions { mode: librqbit::ListenerMode::TcpOnly, listen_addr: ([127, 0, 0, 1], 0).into(), ..Default::default() };
            let giver = Session::new_with_opts(base.clone(), SessionOptions { dht: None, disable_trackers: true, disable_local_service_discovery: true, listen: Some(listen), ..Default::default() }).await.unwrap();
            let options = AddTorrentOptions { overwrite: true, output_folder: Some(source.to_string_lossy().into_owned()), ..Default::default() };
            giver.add_torrent(AddTorrent::from_bytes(made.clone()), Some(options)).await.unwrap().into_handle().unwrap().wait_until_completed().await.unwrap();
            (giver, made)
        });
        let file = base.join("fotos.torrent");
        std::fs::write(&file, &bytes).unwrap();

        let engine = Engine::start(base.join("estado"), to.clone(), 0, true).unwrap();
        let mut found = engine.look(&file.to_string_lossy()).unwrap();
        found.peers = vec![giver.listen_addr().unwrap()];
        engine.add(found, vec![0, 1], &to).unwrap();
        let over = (0..300).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            matches!(engine.items()[0].state, State::Sharing | State::Whole)
        });
        assert!(over, "{:?}", engine.items());
        // The player reads it from this PC, any part of it.
        let first = engine.files("t0").iter().position(|f| f.ends_with("a.bin")).unwrap();
        let address = engine.watch("t0", first, "a.bin").unwrap();
        let mut sent = ureq::get(&address).header("range", "bytes=300000-300099").call().unwrap();
        assert_eq!((sent.status().as_u16(), sent.headers()["content-range"].to_str().unwrap()), (206, "bytes 300000-300099/700000"));
        assert!(sent.body_mut().read_to_vec().unwrap() == whole[300_000..300_100]);
        assert!(ureq::get(address.replace("/0/", "/7/")).call().is_err(), "a torrent that is not here");
        let mut files = engine.files("t0").iter().map(|f| std::fs::read(f).unwrap()).collect::<Vec<_>>();
        files.sort_by_key(Vec::len);
        assert!(files == [b"outro".to_vec(), whole]);
        engine.stop();
        rt.block_on(giver.stop());
        drop(rt);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Without a network: files that are here make a torrent, another folder reads it, and the choice of files is kept.
    #[test]
    fn a_torrent_is_read_started_and_remembered() {
        let base = std::env::temp_dir().join(format!("lioz-torrent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (source, to, state) = (base.join("Fotos"), base.join("baixados"), base.join("estado"));
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(source.join("a.txt"), vec![1u8; 40_000]).unwrap();
        std::fs::write(source.join("b.txt"), vec![2u8; 50_000]).unwrap();
        let file = base.join("fotos.torrent");

        let engine = Engine::start(state.clone(), to.clone(), 0, true).unwrap();
        let made = engine.rt.block_on(async { librqbit::create_torrent(&source, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await }).unwrap();
        std::fs::write(&file, made.as_bytes().unwrap()).unwrap();
        let found = engine.look(&file.to_string_lossy()).unwrap();
        assert_eq!(found.name, "Fotos");
        assert_eq!(found.files.iter().map(|f| f.1).sum::<u64>(), 90_000);
        assert!(engine.items().is_empty(), "nothing starts before the choice");
        engine.add(found.clone(), vec![0], &to).unwrap();
        assert!(engine.add(found, vec![0], &to).is_err(), "twice the same");
        engine.stop();

        let engine = Engine::start(state, to.clone(), 0, true).unwrap();
        let items = engine.items();
        assert_eq!((items.len(), items[0].name.as_str(), items[0].path.clone()), (1, "Fotos", to.join("Fotos")));
        engine.remove(&items[0].id, false).unwrap();
        assert!(engine.items().is_empty());
        engine.stop();
        std::fs::remove_dir_all(&base).unwrap();
    }
}
