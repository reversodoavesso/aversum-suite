//! Torrents. The engine keeps what it was given in the suite's folder and goes on with it when it starts again.

use std::{
    collections::{BTreeMap, HashSet},
    num::NonZeroU32,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use librqbit::{ConnectionOptions, Api, ByteBufOwned, ValidatedTorrentMetaV1Info, AddTorrent, AddTorrentOptions, AddTorrentResponse, ListenerOptions, ManagedTorrent, storage::StorageFactoryExt, Session, SessionOptions, SessionPersistenceConfig, TorrentStatsState, api::TorrentIdOrHash, limits::LimitsConfig};

use crate::{Item, Shape, State, saved, share::{Careful, Place}, stream::Door, trackers, webseed::{self, Sender}};

/// Cells of the map of what has come.
const CELLS: usize = 120;

/// How long the files of a magnet link are looked for among those who have them.
const SEARCH: Duration = Duration::from_secs(90);
/// The most trackers a torrent is given by hand.
const MOST_TRACKERS: usize = 60;

/// A torrent that was read and not started: the user still chooses its files.
#[derive(Clone)]
pub struct Found {
    pub name: String,
    pub files: Vec<(String, u64)>,
    /// Its site counts who takes it: no other tracker hears of it.
    pub private: bool,
    /// The web address its files are also at.
    web: Option<Arc<webseed::Torrent>>,
    bytes: Vec<u8>,
    peers: Vec<std::net::SocketAddr>,
    pub hashes: Hashes,
}

/// The numbers a torrent is known by.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hashes {
    pub version: crate::swarm::Version,
    pub v1: String,
    /// Of a hybrid torrent.
    pub v2: Option<String>,
}

/// Where a torrent is read from.
#[derive(Clone)]
pub enum Given {
    /// A magnet link, or the path of a file.
    Text(String),
    Bytes(Vec<u8>),
}

/// What an engine is for.
#[derive(Clone, Copy, PartialEq)]
pub enum Work {
    Take,
    /// The user's own files, that stay as they are. `open`: others may call this PC.
    Give { open: bool },
}

pub struct Engine {
    /// Of the user's own files.
    pub mine: bool,
    /// For a test: nobody is asked, not even for the address of a name.
    alone: bool,
    files: Careful,
    /// The folder of the engine's own list.
    state: PathBuf,
    /// Torrents that came to the list in this run: the engine never opens their files a second time.
    fresh: Mutex<HashSet<String>>,
    /// Brings what is also at a web address.
    web: Option<Sender>,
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

/// The trackers that the engine may ask: behind a proxy, only those that go through it.
fn reachable(trackers: &[String]) -> Vec<String> {
    let proxied = crate::swarm::get().proxy.is_some();
    trackers.iter().filter(|t| !proxied || crate::swarm::through_proxy(t)).cloned().collect()
}

fn limits(down: u64) -> Option<NonZeroU32> {
    NonZeroU32::new(u32::try_from(down).unwrap_or(u32::MAX))
}

impl Engine {
    /// With `alone`, nobody is looked for: a test neither uses nor touches the network. `over` are those that ended, whose files are now
    /// the user's and are only read.
    pub fn start(state: PathBuf, folder: PathBuf, down: u64, alone: bool, work: Work, over: &HashSet<String>) -> Result<Self, String> {
        // What comes from the web would not go through the proxy.
        let web = (work == Work::Take && !alone && crate::swarm::get().proxy.is_none()).then(webseed::web).and_then(|fetch| Sender::open(fetch).inspect_err(|e| eprintln!("nothing comes from the web: {e}")).ok());
        Self::begin(state, folder, down, alone, work, over, web)
    }

    fn begin(state: PathBuf, folder: PathBuf, down: u64, alone: bool, work: Work, over: &HashSet<String>, web: Option<Sender>) -> Result<Self, String> {
        std::fs::create_dir_all(&state).map_err(|e| e.to_string())?;
        let mine = work != Work::Take;
        let all = saved::list(&state);
        let ended: BTreeMap<_, _> = all.iter().filter(|(id, _)| over.contains(&name_of(mine, **id))).map(|(_, t)| (t.info_hash.clone(), Place { folder: t.output_folder.clone(), only: t.only_files.clone() })).collect();
        // The engine does not remember who was there at the start, and our sender is one of them: it is given these by hand.
        let aside: saved::All = all.iter().filter(|(_, t)| web.is_some() && !ended.contains_key(&t.info_hash) && saved::torrent(&state, &t.info_hash).is_ok_and(|b| !webseed::addresses(&b).is_empty())).map(|(id, t)| (*id, t.clone())).collect();
        let aside = match saved::put_aside(&state, &all, &aside) {
            Ok(()) => aside,
            Err(e) => {
                eprintln!("what comes from the web waits: {e}");
                saved::All::new()
            }
        };
        let files = Careful::new(&state, mine, all.values().map(|t| t.info_hash.clone()).collect(), ended);
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
        let mut options = SessionOptions {
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json { folder: Some(state.clone()) }),
            default_storage_factory: Some(files.clone().boxed()),
            disable_trackers: alone,
            disable_local_service_discovery: true,
            ratelimits: LimitsConfig { download_bps: limits(down), upload_bps: None },
            // Only calls out: Windows' firewall is not asked to open a door.
            listen: None,
            ..Default::default()
        };
        if let Work::Give { open } = work {
            options.listen = open.then(|| ListenerOptions {
                enable_upnp_port_forwarding: !alone,
                listen_addr: if alone { ([127, 0, 0, 1], 0).into() } else { ListenerOptions::default().listen_addr },
                ..Default::default()
            });
            // The file with those who are known has one owner, the engine that takes.
            if let Some(dht) = &mut options.dht {
                dht.persistence = None;
            }
        }
        if alone {
            options.dht = None;
        }
        let net = crate::swarm::get();
        if let Some(proxy) = net.proxy.filter(|_| !alone) {
            // Fail closed: what cannot go through the proxy is off, and a proxy that does not answer stops the torrents.
            options.connect = Some(ConnectionOptions { proxy_url: Some(proxy), ..Default::default() });
            options.dht = None;
            options.listen = None;
        }
        options.bind_device_name = net.device.filter(|_| crate::swarm::DEVICES && !alone);
        if let Some(list) = net.blocklist.filter(|p| p.is_file()) {
            options.blocklist_url = url::Url::from_file_path(&list).ok().map(String::from);
        }
        let session = rt.block_on(Session::new_with_opts(folder, options)).map_err(|e| format!("{e:#}"))?;
        let engine = Self { mine, alone, files, state, fresh: Mutex::default(), web, api: Api::new(session.clone(), None), session, door: OnceLock::new(), rt };
        let left = aside.into_iter().filter(|(id, t)| saved::torrent(&engine.state, &t.info_hash).map_err(Into::into).and_then(|b| engine.again(*id, t, b)).inspect_err(|e| eprintln!("t{id} does not go on from the web: {e:#}")).is_err()).collect();
        if let Err(e) = saved::back(&engine.state, left) {
            eprintln!("the list of what comes from the web: {e}");
        }
        Ok(engine)
    }

    /// One that stopped with an error begins again over its own files. It is written down before it leaves the engine's list.
    fn renew(&self, id: usize, t: &ManagedTorrent) -> anyhow::Result<()> {
        let one = saved::Saved {
            info_hash: t.info_hash().as_string(), trackers: t.shared().trackers.iter().map(|u| u.to_string()).collect(), output_folder: t.output_folder().to_owned(), only_files: t.only_files(), is_paused: false,
        };
        let bytes = t.with_metadata(|m| m.torrent_bytes.to_vec())?;
        saved::back(&self.state, saved::All::from([(id, one.clone())]))?;
        self.files.trust(one.info_hash.clone());
        self.rt.block_on(self.session.delete(TorrentIdOrHash::Id(id), false))?;
        std::fs::write(self.state.join(format!("{}.torrent", one.info_hash)), &bytes)?;
        self.again(id, &one, bytes)?;
        Ok(saved::back(&self.state, saved::All::new())?)
    }

    /// Gives the engine one that it had before.
    fn again(&self, id: usize, t: &saved::Saved, bytes: Vec<u8>) -> anyhow::Result<()> {
        let list = self.rt.block_on(self.session.add_torrent(AddTorrent::from_bytes(bytes.clone()), Some(AddTorrentOptions { list_only: true, ..Default::default() })))?;
        let mut options = AddTorrentOptions {
            paused: t.is_paused,
            only_files: t.only_files.clone(),
            output_folder: Some(t.output_folder.to_string_lossy().into_owned()),
            trackers: Some(reachable(&t.trackers)),
            overwrite: true,
            preferred_id: Some(id),
            ..Default::default()
        };
        if let (Some(web), AddTorrentResponse::ListOnly(list)) = (&self.web, list) && let Some(seed) = from_the_web(&list.torrent_bytes, list.info_hash.0, &list.info) {
            web.know(seed);
            options.initial_peers = Some(vec![web.at]);
        }
        self.rt.block_on(self.session.add_torrent(AddTorrent::from_bytes(bytes), Some(options)))?;
        Ok(())
    }

    /// Read a magnet link or a torrent file, whose trackers may only be outside the user's network. Those of `more` are the user's own
    /// choice, for a magnet link. Blocks for as long as [`SEARCH`].
    pub fn look(&self, from: Given, more: &[String]) -> Result<Found, String> {
        let only_v2 = t!("Este torrent é só da versão 2 do BitTorrent, que o motor de torrents ainda não baixa. Procure uma versão híbrida ou da versão 1.");
        let v2 = match &from {
            Given::Bytes(b) => crate::swarm::version(b).is_some_and(|v| v.0 == crate::swarm::Version::V2),
            Given::Text(m) if m.starts_with("magnet:") => crate::swarm::magnet_version(m) == crate::swarm::Version::V2,
            Given::Text(file) => std::fs::read(file).ok().and_then(|b| crate::swarm::version(&b)).is_some_and(|v| v.0 == crate::swarm::Version::V2),
        };
        if v2 {
            return Err(only_v2.into());
        }
        let add = match from {
            Given::Bytes(b) => AddTorrent::from_bytes(trackers::of_file(b, !self.alone).ok_or(t!("Este arquivo de torrent não pôde ser lido."))?),
            Given::Text(m) if m.starts_with("magnet:") => AddTorrent::from_url(crate::find::with_trackers(trackers::of_magnet(&m, !self.alone), more)),
            Given::Text(file) => match std::fs::read(&file) {
                Ok(b) => AddTorrent::from_bytes(trackers::of_file(b, !self.alone).ok_or(t!("Este arquivo de torrent não pôde ser lido."))?),
                Err(_) => return Err(t!("Este arquivo de torrent não pôde ser lido.").into()),
            },
        };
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
        let web = from_the_web(&list.torrent_bytes, list.info_hash.0, &list.info);
        let (version, _, v2) = crate::swarm::version(&list.torrent_bytes).unwrap_or_default();
        let hashes = Hashes { version, v1: list.info_hash.as_string(), v2 };
        Ok(Found { web, name, files, private: list.info.info().private, bytes: list.torrent_bytes.to_vec(), peers: list.seen_peers, hashes })
    }

    fn id(&self, number: usize) -> String {
        name_of(self.mine, number)
    }

    fn number(&self, id: &str) -> Option<usize> {
        id.strip_prefix(if self.mine { 's' } else { 't' })?.parse().ok()
    }

    /// Makes a torrent of the user's file or folder and offers it. Reads all of it, which takes its time.
    pub fn give(&self, path: &Path, trackers: &[String]) -> Result<String, String> {
        let options = librqbit::CreateTorrentOptions { trackers: trackers.to_vec(), ..Default::default() };
        let made = self.rt.block_on(async { librqbit::create_torrent(path, options, &librqbit::spawn_utils::BlockingSpawner::new(1)).await });
        let made = made.map_err(|e| {
            eprintln!("no torrent of {}: {e:#}", path.display());
            t!("Os arquivos não puderam ser lidos.").to_owned()
        })?;
        if made.as_info().info.data.length.unwrap_or_default() == 0 && made.as_info().info.data.files.as_ref().is_none_or(|f| f.iter().all(|f| f.length == 0)) {
            return Err(t!("Não há nada para compartilhar aí.").into());
        }
        let bytes = made.as_bytes().map_err(|e| format!("{e:#}"))?;
        let hash = made.info_hash();
        // A copy with the same name and the same in it has the same number, and the first one keeps its folder.
        if self.session.get(TorrentIdOrHash::Hash(hash)).is_some() {
            return Err(t!("Isto já está sendo compartilhado.").into());
        }
        self.files.know(hash.as_string(), made.output_folder.clone()).map_err(|e| e.to_string())?;
        let options = AddTorrentOptions { overwrite: true, output_folder: Some(made.output_folder.to_string_lossy().into_owned()), ..Default::default() };
        match self.rt.block_on(self.session.add_torrent(AddTorrent::from_bytes(bytes), Some(options))) {
            Ok(AddTorrentResponse::Added(id, _)) => Ok(self.id(id)),
            Ok(_) => Err(t!("Isto já está sendo compartilhado.").into()),
            Err(e) => {
                let _ = self.files.forget(&hash.as_string());
                Err(tf!("O torrent não começou: {e:#}"))
            }
        }
    }

    /// The number of a torrent, its trackers, and whether it is of a private site.
    pub fn tracked(&self, id: &str) -> Option<(String, Vec<String>, bool)> {
        let t = self.find(id)?;
        let private = t.with_metadata(|m| m.info.info().private).unwrap_or(true);
        Some((t.info_hash().as_string(), t.shared().trackers.iter().map(|u| u.to_string()).collect(), private))
    }

    /// Gives a torrent more trackers. The engine keeps them fixed, so it leaves the list and comes back over its own files: what came
    /// stays, and the engine looks it over again. A torrent of a private site gets none. Gives back how many were new.
    pub fn retrack(&self, id: &str, more: &[String]) -> Result<usize, String> {
        let t = self.find(id).ok_or(t!("Este torrent não está mais na lista."))?;
        if t.with_metadata(|m| m.info.info().private).unwrap_or(true) {
            return Err(t!("Este torrent é de um site privado e não recebe rastreadores de fora.").into());
        }
        let had: Vec<String> = t.shared().trackers.iter().map(|u| u.to_string()).collect();
        let (all, added) = trackers::merge_trackers(&had, &trackers::validate_public_list(more, trackers::MAX_BATCH)?, MOST_TRACKERS);
        if added == 0 {
            return Ok(0);
        }
        let number = t.id();
        let one = saved::Saved { info_hash: t.info_hash().as_string(), trackers: all, output_folder: t.output_folder().to_owned(), only_files: t.only_files(), is_paused: t.is_paused() };
        let bytes = t.with_metadata(|m| m.torrent_bytes.to_vec()).map_err(|e| format!("{e:#}"))?;
        (|| -> anyhow::Result<()> {
            saved::back(&self.state, saved::All::from([(number, one.clone())]))?;
            self.files.trust(one.info_hash.clone());
            self.rt.block_on(self.session.delete(TorrentIdOrHash::Id(number), false))?;
            std::fs::write(self.state.join(format!("{}.torrent", one.info_hash)), &bytes)?;
            self.again(number, &one, bytes)?;
            Ok(saved::back(&self.state, saved::All::new())?)
        })().map_err(|e| format!("{e:#}"))?;
        Ok(added)
    }

    /// The torrent file.
    pub fn bytes(&self, id: &str) -> Option<Vec<u8>> {
        self.find(id)?.with_metadata(|m| m.torrent_bytes.to_vec()).ok()
    }

    /// The link that leads others to it.
    pub fn magnet(&self, id: &str) -> Option<String> {
        let t = self.find(id)?;
        let trackers: Vec<String> = t.shared().trackers.iter().map(|t| t.to_string()).collect();
        Some(crate::find::with_trackers(crate::find::magnet(&t.info_hash().as_string(), &t.name().unwrap_or_default()), &trackers))
    }

    /// Start the chosen files of `found`. Nothing that is in the folder is written over.
    pub fn add(&self, found: Found, chosen: Vec<usize>, folder: &Path, trackers: &[String]) -> Result<String, String> {
        let into = if found.files.len() < 2 { folder.to_owned() } else {
            if !one_folder(&found.name) {
                return Err(t!("O nome deste torrent não serve para uma pasta.").into());
            }
            crate::link::free(folder, &crate::link::safe_name(&found.name), Path::exists)
        };
        let mut peers = found.peers;
        if let Some(web) = &self.web && let Some(seed) = found.web {
            web.know(seed);
            peers.insert(0, web.at);
        }
        let options = AddTorrentOptions {
            only_files: (chosen.len() < found.files.len()).then_some(chosen),
            output_folder: Some(into.to_string_lossy().into_owned()),
            initial_peers: Some(peers).filter(|p| !p.is_empty()),
            trackers: (!found.private && !trackers.is_empty()).then(|| reachable(trackers)),
            ..Default::default()
        };
        match self.rt.block_on(self.session.add_torrent(AddTorrent::from_bytes(found.bytes), Some(options))) {
            Ok(AddTorrentResponse::AlreadyManaged(..)) => Err(t!("Este torrent já está na lista.").into()),
            Ok(AddTorrentResponse::Added(id, t)) => {
                self.fresh.lock().unwrap_or_else(|e| e.into_inner()).insert(t.info_hash().as_string());
                Ok(self.id(id))
            }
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
            let hash = t.info_hash().as_string();
            let (broken, over, checking) = (self.files.is_broken(&hash), self.files.is_over(&hash), matches!(s.state, TorrentStatsState::Initializing { paused: false }));
            Item {
                mine: self.mine,
                many,
                id: self.id(id),
                name: t.name().unwrap_or_else(|| t!("Torrent").into()),
                path: place(&t),
                main: play.as_ref().filter(|_| many).map(|(_, file)| t.output_folder().join(file)),
                done: s.progress_bytes, total: s.total_bytes,
                down: live.map_or(0, |l| l.download_speed.as_bytes()), up: live.map_or(0, |l| l.upload_speed.as_bytes()),
                sent: s.uploaded_bytes,
                peers: live.map_or(0, |l| l.snapshot.peer_stats.live as usize),
                state: match (&s.error, s.state) {
                    _ if self.mine && broken => State::Failed(t!("Os arquivos mudaram ou saíram do lugar. Tire da lista e compartilhe de novo.").into()),
                    // It was whole once, and what the user did with its files since then is up to the user.
                    _ if over && !checking && !s.finished => State::Whole,
                    _ if broken && !checking => State::Failed(t!("A pasta deste download não está acessível. Ligue o disco e continue.").into()),
                    (Some(e), _) => State::Failed(tf!("O torrent parou: {e}")),
                    (_, TorrentStatsState::Initializing { paused }) => if paused && !self.mine { State::Paused } else { State::Checking },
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
        let id = self.number(id).ok_or(t!("Só um torrent pode ser assistido enquanto baixa."))?;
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
        self.session.get(TorrentIdOrHash::Id(self.number(id)?))
    }

    pub fn pause(&self, id: &str, on: bool) -> Result<(), String> {
        let Some(t) = self.find(id) else { return Ok(()) };
        // What it does, not what it was last asked: one that was stopped while its files were looked over may go on all the same.
        use TorrentStatsState as S;
        let state = t.stats().state;
        let already = match state {
            S::Paused | S::Initializing { paused: true } => on,
            S::Live | S::Initializing { paused: false } => !on,
            S::Error => on,
        };
        if already {
            return Ok(());
        }
        if matches!(state, S::Error) && self.fresh.lock().unwrap_or_else(|e| e.into_inner()).remove(&t.info_hash().as_string()) {
            return self.renew(t.id(), &t).map_err(|e| format!("{e:#}"));
        }
        if let Some(web) = &self.web {
            web.again(&t.info_hash().0);
        }
        self.rt.block_on(async {
            if on {
                return self.session.pause(&t).await;
            }
            self.session.unpause(&t).await?;
            // While its files are looked over the engine takes no wish to go on, and stands still at the end. Unless the user stops it again.
            while matches!(state, S::Initializing { .. }) && !t.is_paused() {
                match t.stats().state {
                    S::Initializing { .. } => tokio::time::sleep(Duration::from_millis(200)).await,
                    S::Paused => return self.session.unpause(&t).await,
                    S::Live | S::Error => break,
                }
            }
            Ok(())
        }).map_err(|e| format!("{e:#}"))
    }

    pub fn remove(&self, id: &str, files: bool) -> Result<(), String> {
        let Some(t) = self.find(id) else { return Ok(()) };
        if let Some(web) = &self.web {
            web.forget(&t.info_hash().0);
        }
        let hash = t.info_hash().as_string();
        // What is the user's own is never deleted from here, nor what is whole. One that is still looked over may be.
        let part = files && !self.mine && !self.files.is_over(&hash) && !self.files.is_broken(&hash) && {
            if matches!(t.stats().state, TorrentStatsState::Initializing { paused: false }) {
                let _ = self.rt.block_on(async { tokio::time::timeout(Duration::from_secs(20), t.wait_until_initialized()).await });
            }
            let now = t.stats();
            !now.finished && !matches!(now.state, TorrentStatsState::Initializing { .. })
        };
        self.rt.block_on(self.session.delete(TorrentIdOrHash::Id(t.id()), part)).map_err(|e| format!("{e:#}"))?;
        self.fresh.lock().unwrap_or_else(|e| e.into_inner()).remove(&hash);
        if let Err(e) = self.files.forget(&hash) {
            eprintln!("the folder of {id} is still known: {e}");
        }
        Ok(())
    }

    /// It is whole: from now on its files are only read.
    pub fn end(&self, id: &str) {
        if let Some(t) = self.find(id) {
            self.files.end(t.info_hash().as_string(), Place { folder: t.output_folder().to_owned(), only: t.only_files() });
        }
    }

    pub fn limit(&self, down: u64) {
        self.session.ratelimits.set_download_bps(limits(down));
    }

    pub fn stop(self) {
        self.rt.block_on(self.session.stop());
        self.rt.shutdown_timeout(Duration::from_secs(3));
    }
}

/// The name of a torrent in the list, from its number in an engine.
fn name_of(mine: bool, number: usize) -> String {
    format!("{}{number}", if mine { 's' } else { 't' })
}

fn from_the_web(bytes: &[u8], hash: [u8; 20], info: &ValidatedTorrentMetaV1Info<ByteBufOwned>) -> Option<Arc<webseed::Torrent>> {
    let bases = webseed::addresses(bytes);
    if bases.is_empty() {
        return None;
    }
    let one = info.info().files.is_none();
    let files = info.iter_file_details().map(|f| {
        let path = if one { Vec::new() } else { f.filename.to_pathbuf().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect() };
        (path, f.len)
    }).collect();
    Some(Arc::new(webseed::Torrent::new(hash, bases, info.name()?.into_owned(), files, info.lengths().default_piece_length().into())))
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

        let engine = Engine::start(base.join("estado"), to.clone(), 0, true, Work::Take, &HashSet::new()).unwrap();
        let mut found = engine.look(Given::Text(file.to_string_lossy().into_owned()), &[]).unwrap();
        found.peers = vec![giver.listen_addr().unwrap()];
        engine.add(found, vec![0, 1], &to, &[]).unwrap();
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

    /// Nobody has it: all of it comes from a web address, over the join of two files, and goes on after a restart.
    #[test]
    fn a_torrent_comes_from_the_web() {
        let base = std::env::temp_dir().join(format!("lioz-web-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (source, to) = (base.join("Fotos"), base.join("baixados"));
        std::fs::create_dir_all(source.join("mais")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let whole: Vec<u8> = (0..2_700_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(source.join("a.bin"), &whole).unwrap();
        std::fs::write(source.join("mais").join("b c.bin"), b"outro").unwrap();
        std::fs::create_dir_all(source.join(".____padding_file")).unwrap();
        std::fs::write(source.join(".____padding_file").join("1"), [0; 700]).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut bytes = rt.block_on(async { librqbit::create_torrent(&source, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await.unwrap().as_bytes().unwrap().to_vec() });
        // The key comes after all the others.
        assert_eq!(bytes.pop(), Some(b'e'));
        bytes.extend(b"8:url-list18:https://a.example/e");

        let there = source.clone();
        let fetch: webseed::Fetch = Arc::new(move |url, from, long, hand| {
            let path = match url.as_str() {
                "https://a.example/Fotos/a.bin" => there.join("a.bin"),
                "https://a.example/Fotos/mais/b%20c.bin" => there.join("mais").join("b c.bin"),
                other => anyhow::bail!("{other}"),
            };
            std::thread::sleep(Duration::from_millis(20));
            std::fs::read(path)?[from as usize..(from + long) as usize].chunks(9000).try_for_each(hand)
        });
        let start = || {
            Engine::begin(base.join("estado"), to.clone(), 0, true, Work::Take, &HashSet::new(), Some(Sender::open(fetch.clone()).unwrap())).unwrap()
        };
        let engine = start();
        let id = engine.add(engine.look(Given::Bytes(bytes), &[]).unwrap(), vec![0, 1, 2], &to, &[]).unwrap();
        engine.pause(&id, true).unwrap();
        engine.stop();

        let engine = start();
        settled(&engine);
        assert_eq!(engine.items().iter().map(|i| (i.id.clone(), i.state.clone())).collect::<Vec<_>>(), [(id.clone(), State::Paused)]);
        engine.pause(&id, false).unwrap();
        let over = (0..300).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            matches!(engine.items()[0].state, State::Sharing | State::Whole)
        });
        assert!(over && std::fs::read(to.join("Fotos").join("a.bin")).unwrap() == whole, "{:?}", engine.items());
        assert_eq!(std::fs::read(to.join("Fotos").join("mais").join("b c.bin")).unwrap(), b"outro");
        engine.stop();
        drop(rt);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Trackers given to a torrent that goes on: it keeps its files, its place and its number, and gets them.
    #[test]
    fn a_torrent_gets_more_trackers_and_keeps_what_came() {
        let base = std::env::temp_dir().join(format!("lioz-retrack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (source, to) = (base.join("Dados"), base.join("baixados"));
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let whole: Vec<u8> = (0..400_000u32).map(|n| (n % 241) as u8).collect();
        std::fs::write(source.join("a.bin"), &whole).unwrap();
        std::fs::write(source.join("b.bin"), b"b").unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let bytes = rt.block_on(async { librqbit::create_torrent(&source, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await.unwrap().as_bytes().unwrap().to_vec() });
        let engine = Engine::start(base.join("estado"), to.clone(), 0, true, Work::Take, &HashSet::new()).unwrap();
        let found = engine.look(Given::Bytes(bytes), &[]).unwrap();
        let id = engine.add(found, vec![0, 1], &to, &["udp://tracker.one.example:6969/announce".into()]).unwrap();
        settled(&engine);
        // What came meanwhile: all of it, written where the engine keeps it. Nobody else is here to send it.
        let place = engine.items()[0].path.clone();
        std::fs::write(place.join("a.bin"), &whole).unwrap();
        std::fs::write(place.join("b.bin"), b"b").unwrap();
        let (hash, before, private) = engine.tracked(&id).unwrap();
        assert!(!private && before.len() == 1, "{before:?}");
        let added = engine.retrack(&id, &["udp://tracker.two.example:1337/announce".into(), before[0].clone()]).unwrap();
        assert_eq!(added, 1);
        let (same, after, _) = engine.tracked(&id).unwrap();
        assert_eq!((same, after.len()), (hash, 2));
        assert!(engine.retrack(&id, &["http://192.168.0.1/announce".into()]).is_err(), "never a tracker of the user's network");
        let over = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            matches!(engine.items()[0].state, State::Sharing | State::Whole)
        });
        assert!(over, "{:?}", engine.items());
        assert_eq!(engine.items()[0].path, place, "the same place");
        assert!(std::fs::read(place.join("a.bin")).unwrap() == whole);
        engine.stop();
        drop(rt);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[track_caller]
    fn settled(engine: &Engine) -> State {
        for _ in 0..200 {
            if engine.items()[0].state != State::Checking {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        engine.items()[0].state.clone()
    }

    /// The user's own files reach another folder, are offered again after a restart, and are there and the same after everything that
    /// can be done with them here.
    #[test]
    fn what_is_shared_is_never_touched() {
        let base = std::env::temp_dir().join(format!("lioz-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (source, to, state) = (base.join("Minhas fotos"), base.join("baixados"), base.join("dados"));
        std::fs::create_dir_all(source.join("dentro")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let whole: Vec<u8> = (0..600_000u32).map(|n| (n % 253) as u8).collect();
        std::fs::write(source.join("a.bin"), &whole).unwrap();
        std::fs::write(source.join("dentro").join("b.txt"), b"oi").unwrap();
        let same = || std::fs::read(source.join("a.bin")).unwrap() == whole && std::fs::read(source.join("dentro").join("b.txt")).unwrap() == b"oi";

        let give = || Engine::start(state.clone(), base.clone(), 0, true, Work::Give { open: true }, &HashSet::new()).unwrap();
        let giver = give();
        let id = giver.give(&source, &["udp://a.example:1/announce".into()]).unwrap();
        assert_eq!(settled(&giver), State::Sharing);
        assert!(giver.give(&source, &[]).is_err(), "twice the same");
        let item = giver.items().remove(0);
        assert_eq!((item.mine, item.id.as_str(), item.name.as_str(), item.path.as_path()), (true, id.as_str(), "Minhas fotos", source.as_path()));
        let magnet = giver.magnet(&id).unwrap();
        assert!(magnet.starts_with("magnet:?xt=urn:btih:") && magnet.contains("&dn=Minhas%20fotos&tr=udp%3A%2F%2Fa.example%3A1%2Fannounce"), "{magnet}");
        let bytes = giver.bytes(&id).unwrap();
        giver.pause(&id, true).unwrap();
        giver.stop();

        let giver = give();
        settled(&giver);
        assert!(giver.items()[0].mine && giver.items()[0].state == State::Whole, "stopped before, and still");
        giver.pause(&id, false).unwrap();
        assert_eq!(settled(&giver), State::Sharing);

        let taker = Engine::start(base.join("estado"), to.clone(), 0, true, Work::Take, &HashSet::new()).unwrap();
        let mut found = taker.look(Given::Bytes(bytes), &[]).unwrap();
        found.peers = vec![giver.session.listen_addr().unwrap()];
        taker.add(found, vec![0, 1], &to, &[]).unwrap();
        let over = (0..300).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            matches!(taker.items()[0].state, State::Sharing | State::Whole)
        });
        assert!(over && std::fs::read(to.join("Minhas fotos").join("a.bin")).unwrap() == whole, "{:?}", taker.items());
        taker.stop();

        // Also when it is asked to delete the files.
        giver.remove(&id, true).unwrap();
        assert!(giver.items().is_empty() && same());
        let id = giver.give(&source.join("a.bin"), &[]).unwrap();
        assert_eq!(settled(&giver), State::Sharing);
        assert_eq!(giver.items()[0].path.file_name().unwrap(), "a.bin");
        giver.stop();

        // One that changed is not put right with what others have.
        std::fs::write(source.join("a.bin"), b"outro").unwrap();
        let giver = give();
        assert!(matches!(settled(&giver), State::Failed(_)), "{:?}", giver.items());
        assert_eq!(std::fs::read(source.join("a.bin")).unwrap(), b"outro");
        giver.remove(&id, true).unwrap();
        assert!(source.join("a.bin").is_file());
        giver.stop();
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// What came is the user's: it can grow, go and move, and nothing here puts it back. One whose disk is away waits in the list.
    #[test]
    fn what_ended_is_the_users_and_what_is_away_waits() {
        let base = std::env::temp_dir().join(format!("lioz-ended-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (source, to, state) = (base.join("Fotos"), base.join("disco"), base.join("estado"));
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a.txt"), vec![1u8; 40_000]).unwrap();
        std::fs::write(source.join("b.txt"), vec![2u8; 50_000]).unwrap();
        let start = |over: &[&str]| Engine::start(state.clone(), base.clone(), 0, true, Work::Take, &over.iter().map(|o| o.to_string()).collect()).unwrap();

        // It stops, and finds everything there when it starts again.
        std::fs::create_dir_all(&to).unwrap();
        let engine = start(&[]);
        let made = engine.rt.block_on(async { librqbit::create_torrent(&source, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await }).unwrap();
        let id = engine.add(engine.look(Given::Bytes(made.as_bytes().unwrap().to_vec()), &[]).unwrap(), vec![0, 1], &to, &[]).unwrap();
        settled(&engine);
        engine.stop();
        copy(&source, &to.join("Fotos"));
        for part in std::fs::read_dir(&state).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "bitv")) {
            std::fs::remove_file(part.path()).unwrap();
        }
        let engine = start(&[]);
        assert_eq!(settled(&engine), State::Sharing);
        engine.stop();

        let there = to.join("Fotos").join("a.txt");
        std::fs::write(&there, vec![1u8; 41_000]).unwrap();
        std::fs::remove_file(to.join("Fotos").join("b.txt")).unwrap();
        let engine = start(&[&id]);
        assert_eq!(settled(&engine), State::Whole);
        let _ = engine.pause(&id, false);
        settled(&engine);
        engine.stop();
        assert!(std::fs::metadata(&there).unwrap().len() == 41_000 && !to.join("Fotos").join("b.txt").exists());

        // Now as one that did not end, on a disk that is away: a file is in the place of its folder.
        let away = base.join("longe");
        std::fs::rename(&to, &away).unwrap();
        std::fs::write(&to, "").unwrap();
        let engine = start(&[]);
        assert!(matches!(settled(&engine), State::Failed(_)), "{:?}", engine.items());
        assert_eq!(engine.items()[0].id, id);
        engine.stop();
        std::fs::remove_file(&to).unwrap();
        std::fs::rename(&away, &to).unwrap();
        copy(&source, &to.join("Fotos"));
        let engine = start(&[]);
        assert!(matches!(settled(&engine), State::Sharing), "{:?}", engine.items());
        assert_eq!(engine.items()[0].done, 90_000);
        engine.stop();
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Taken off the list, a file is only the user's: the same torrent does not go over it, and cancelling does not delete what is whole.
    #[test]
    fn what_is_whole_is_never_cancelled_away() {
        let base = std::env::temp_dir().join(format!("lioz-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (source, to) = (base.join("filme.bin"), base.join("baixados"));
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(&source, vec![3u8; 70_000]).unwrap();
        let start = || Engine::start(base.join("estado"), to.clone(), 0, true, Work::Take, &HashSet::new()).unwrap();
        let engine = start();
        let bytes = engine.rt.block_on(async { librqbit::create_torrent(&source, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await }).unwrap().as_bytes().unwrap().to_vec();
        let look = |engine: &Engine| engine.look(Given::Bytes(bytes.clone()), &[]).unwrap();
        let id = engine.add(look(&engine), vec![0], &to, &[]).unwrap();
        settled(&engine);
        let there = to.join("filme.bin");
        std::fs::write(&there, vec![3u8; 70_000]).unwrap();

        // As after an error: it begins again over its own file.
        let t = engine.find(&id).unwrap();
        engine.renew(t.id(), &t).unwrap();
        assert_eq!(settled(&engine), State::Sharing);
        engine.stop();
        let engine = start();
        assert_eq!((engine.items().len(), settled(&engine)), (1, State::Sharing));
        engine.remove(&id, true).unwrap();
        assert_eq!(std::fs::metadata(&there).unwrap().len(), 70_000);
        assert!(engine.add(look(&engine), vec![0], &to, &[]).is_err());
        assert!(engine.items().is_empty() && std::fs::metadata(&there).unwrap().len() == 70_000);
        engine.stop();
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for f in std::fs::read_dir(from).unwrap().flatten() {
            std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
        }
    }

    /// The user's own files keep their place when the same is shared from another, and are whole again once their disk is back.
    #[test]
    fn what_is_shared_outlives_a_disk_that_was_away() {
        let base = std::env::temp_dir().join(format!("lioz-away-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (one, two) = (base.join("um").join("Fotos"), base.join("dois").join("Fotos"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::write(one.join("a.bin"), vec![7u8; 90_000]).unwrap();
        copy(&one, &two);
        let start = || Engine::start(base.join("dados"), base.clone(), 0, true, Work::Give { open: false }, &HashSet::new()).unwrap();
        let engine = start();
        engine.give(&one, &[]).unwrap();
        assert!(engine.give(&two, &[]).is_err());
        settled(&engine);
        engine.stop();
        std::fs::remove_dir_all(&two).unwrap();

        let away = base.join("longe");
        std::fs::rename(&one, &away).unwrap();
        let engine = start();
        assert!(matches!(settled(&engine), State::Failed(_)), "{:?}", engine.items());
        engine.stop();
        std::fs::rename(&away, &one).unwrap();
        let engine = start();
        assert_eq!(settled(&engine), State::Sharing);
        assert!(engine.items()[0].path.starts_with(&one));
        engine.stop();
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

        let engine = Engine::start(state.clone(), to.clone(), 0, true, Work::Take, &HashSet::new()).unwrap();
        let made = engine.rt.block_on(async { librqbit::create_torrent(&source, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await }).unwrap();
        std::fs::write(&file, made.as_bytes().unwrap()).unwrap();
        let found = engine.look(Given::Bytes(std::fs::read(&file).unwrap()), &[]).unwrap();
        assert_eq!(found.name, "Fotos");
        assert_eq!(found.files.iter().map(|f| f.1).sum::<u64>(), 90_000);
        assert!(engine.items().is_empty(), "nothing starts before the choice");
        engine.add(found.clone(), vec![0], &to, &[]).unwrap();
        assert!(engine.add(found, vec![0], &to, &[]).is_err(), "twice the same");
        engine.stop();

        let engine = Engine::start(state, to.clone(), 0, true, Work::Take, &HashSet::new()).unwrap();
        let items = engine.items();
        assert_eq!((items.len(), items[0].name.as_str(), items[0].path.clone()), (1, "Fotos", to.join("Fotos")));
        engine.remove(&items[0].id, false).unwrap();
        assert!(engine.items().is_empty());
        engine.stop();
        std::fs::remove_dir_all(&base).unwrap();
    }
}
