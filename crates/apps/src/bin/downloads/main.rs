//! Files from the web and torrents, in one list. A download goes on from where it stopped, also after the program was closed.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod feed;
mod find;
mod hls;
mod link;
mod meta;
mod metalink;
mod net;
mod panes;
mod queue;
mod release;
mod rules;
mod saved;
mod seek;
mod share;
mod sort;
mod sources;
mod stream;
mod subs;
mod swarm;
mod torrent;
mod trackers;
mod tracking;
mod tree;
mod view;
mod webseed;
mod ytdlp;

use std::{collections::{BTreeMap, HashMap, VecDeque}, ffi::OsString, fs, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicU64, Ordering::Relaxed}}, time::Duration};

use futures::{StreamExt, channel::mpsc};
use gpui::PathPromptOptions;
use kit::InputEvent;
use serde::{Deserialize, Serialize};
use suite::prelude::*;

acts! {
    List,
    Add {
        address: String,
        /// Another folder than the usual one, for this download.
        #[serde(default)]
        into: Option<PathBuf>,
    },
    Open,
    /// A folder or a file of the torrent that is asked about.
    Mark { node: usize, on: bool },
    Fold { node: usize, open: bool },
    All { on: bool },
    Take,
    Drop,
    /// The category of the torrent that is asked about, its folder for this once, and whether that folder is for all of the category.
    Sort(usize),
    Into,
    Always { on: bool },
    /// The category of the next address. The first leaves it to us.
    Next(usize),
    /// Which category the list shows. The first shows all.
    Among(usize),
    SortFolder { id: String },
    SortBack { id: String },
    SortForget { id: String },
    SortEach,
    SortNew,
    Pause { id: String },
    Resume { id: String },
    Remove { id: String },
    Erase { id: String },
    Show { id: String },
    Start { id: String },
    Pick { id: String },
    Watch { id: String },
    Clear,
    Prefs,
    Folder,
    Limit(usize),
    /// Which of [`SHARES`].
    Share(usize),
    Notices { on: bool },
    Stay { on: bool },
    /// Which of the tabs.
    Go(usize),
    Find { term: String },
    Halt,
    /// Which of the kinds, sizes, sources and orders. The first shows all.
    Kind(usize),
    Size(usize),
    From(usize),
    Order(usize),
    Alive { on: bool },
    /// Something that was found, by its place in the answers.
    Get { hit: usize },
    Page { hit: usize },
    /// The site of a source, in the browser.
    Site { id: String },
    Faults { open: bool },
    Source { id: String },
    Back,
    Use { id: String, on: bool },
    /// Which address of a source: 0 any, then those of its definition, then one of the user's.
    Address(usize),
    Set { name: String, value: String },
    Unset { name: String },
    Save,
    Test { id: String },
    TestAll,
    Picture,
    Answer,
    Import,
    NewFeed,
    Forget { id: String },
    OpenTrackers,
    SaveTrackers,
    /// MCP commands for trackers and sources.
    Trackers,
    TrackersSet {
        mode: String,
        #[serde(default)]
        trackers: Vec<String>,
        #[serde(default)]
        policy: Option<sources::TrackerPolicy>,
    },
    TrackersFetch {
        #[serde(default)]
        lists: Vec<String>,
        #[serde(default = "default_true")]
        save: bool,
    },
    TrackersTest {
        #[serde(default)]
        trackers: Vec<String>,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
    Sources,
    SourcesImport {
        #[serde(default)]
        yaml: Option<String>,
        #[serde(default)]
        path: Option<PathBuf>,
    },
    SourcesAddFeed {
        name: String,
        url: String,
        #[serde(default)]
        kind: Option<String>,
    },
    /// Offers a file or a folder of the user's to others.
    Give { folder: bool },
    CopyLink { id: String },
    SaveFile { id: String },
    Near { id: String },
    Accept { on: bool },
    /// The same release in several sources as one row, and one such row opened.
    Group { on: bool },
    Expand { hit: usize },
    /// What the open catalogs know of something that was found.
    Details { hit: usize },
    Metadata { on: bool },
    /// A feed of the catalog, by its id.
    CatalogAdd { id: String },
    /// The page of the trackers: a public list fetched, a test, the policy, and the trackers of one torrent.
    TrackersList(usize),
    TrackersProbe,
    TrackersDropDead,
    TrackersPolicy(usize),
    /// 0 is a magnet link, then the torrents of the list.
    TrackersTarget(usize),
    TrackersFind,
    TrackersApply,
    /// Subscriptions: a new one from the search, and the page of one.
    Subscribe,
    RuleNew,
    RuleEdit { id: u64 },
    RuleClose,
    RuleSave,
    RuleForget { id: u64 },
    RuleOn { id: u64, on: bool },
    RuleRun { id: u64 },
    RuleRes { which: usize, on: bool },
    RuleFeed { id: String, on: bool },
    RuleAuto { on: bool },
    RulePreview,
    /// A notice of the inbox, by its place.
    NoticeGet { at: usize },
    NoticeRead,
    NoticeClear,
    /// The queue: how many at once, a link first or last, its own limit, and the hours.
    AtOnce(usize),
    QueueFirst { id: String },
    QueueLast { id: String },
    LinkLimit { id: String, which: usize },
    HoursOn { on: bool },
    HoursFrom(usize),
    HoursTo(usize),
    SlowOn { on: bool },
    SlowFrom(usize),
    SlowTo(usize),
    SlowLimit(usize),
    /// What the PC does when all ended: 0 nothing, 1 sleep, 2 shut down. Only for this time.
    After(usize),
    AfterCancel,
    AfterNow,
    WatchFolder,
    WatchOff,
    Clipboard { on: bool },
    ClipTake,
    ClipDrop,
    /// The hash of a file that is ready, and the check of it against one given.
    Hash { id: String },
    HashCheck,
    HashCopy,
    HashClose,
    /// Microsoft Defender looks at it.
    Scan { id: String },
    /// For how long a torrent is sent on: one of [`swarm::SEEDS`].
    SeedRule { id: String, which: usize },
    CopyHash { id: String },
    ProxySave,
    ProxyOff,
    DeviceSave,
    BlocklistImport,
    BlocklistOff,
    YtdlpChoose,
    YtdlpForget,
    /// The address in the field, through yt-dlp.
    Grab,
}

fn default_true() -> bool {
    true
}

/// The file of the list.
const KEPT: &str = "downloads";
/// For tests: no peer is looked for, and this copy runs beside the user's.
const ALONE: &str = "DOWNLOADS_ALONE";
const TICK: Duration = Duration::from_secs(1);
/// Megabytes a second. The first is no limit.
const LIMITS: [u64; 6] = [0, 1, 2, 5, 10, 25];
/// For how long a torrent that is ready is sent to others.
const SHARES: [&str; 3] = [m!("Não enviar"), m!("Até enviar o mesmo tanto"), m!("Sempre")];
/// A download that goes on is written down this often.
const SAVE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    Checking,
    Going,
    #[default]
    Paused,
    /// Waits for its turn in the queue.
    Queued,
    /// Whole, and sent on to others.
    Sharing,
    Whole,
    Failed(String),
}

/// Where the parts are that have come.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Shape {
    /// From the start on.
    #[default]
    Plain,
    Split(Vec<link::Stretch>),
    /// Cells from 0 to 1.
    Map(Vec<f32>),
}

/// One download, of either kind, as the list shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// A file of the user's that is offered to others. It did not come from here, and never goes away from here.
    pub mine: bool,
    /// A folder of files.
    pub many: bool,
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    /// What to play of a torrent with many files, once it is whole. Without it the folder opens.
    pub main: Option<PathBuf>,
    pub done: u64,
    /// 0 when the server did not say.
    pub total: u64,
    pub down: u64,
    pub up: u64,
    pub sent: u64,
    pub peers: usize,
    pub state: State,
    pub torrent: bool,
    pub shape: Shape,
    /// The film or the music that can be played already: its number in the torrent and its name.
    pub watch: Option<(usize, String)>,
    /// When it became whole, in milliseconds since 1970. 0 is not known.
    pub ended: i64,
    /// Whole, and not on the disk any more.
    pub missing: bool,
    /// The site it came from.
    pub source: String,
    /// Its category. Empty for what is older than the categories.
    pub sort: String,
}

impl Item {
    fn over(&self) -> bool {
        matches!(self.state, State::Whole | State::Sharing)
    }

    /// Among those that are ready: also a torrent that ended before, while its files are looked over at the start.
    fn ready(&self) -> bool {
        self.over() || (self.state == State::Checking && self.ended > 0)
    }

    /// What opening it opens.
    fn opens(&self) -> &Path {
        self.main.as_deref().unwrap_or(&self.path)
    }

    fn active(&self) -> bool {
        matches!(self.state, State::Going | State::Checking | State::Sharing)
    }

    fn searching(&self) -> bool {
        self.torrent && self.state == State::Going && self.peers == 0 && self.down == 0
    }

    fn about(&self) -> String {
        let (done, total) = (size_text(self.done), size_text(self.total));
        let of = if self.total > 0 { tf!("{done} de {total}") } else { done };
        match &self.state {
            State::Checking => t!("Conferindo o que já está no disco").into(),
            State::Going if self.searching() => tf!("{of}, procurando quem tem este arquivo"),
            State::Going => {
                let left = (self.total > self.done && self.down > 0).then(|| time_text((self.total - self.done) / self.down));
                let from = self.torrent.then(|| tn!(self.peers, "de 1 pessoa", "de {} pessoas", self.peers));
                [Some(of), Some(format!("{}/s", size_text(self.down))), left, from].into_iter().flatten().collect::<Vec<_>>().join(", ")
            }
            State::Paused => tf!("Parado em {of}"),
            State::Queued if self.done > 0 => tf!("Na fila, em {of}"),
            State::Queued => t!("Na fila").into(),
            State::Sharing => {
                let whom = tn!(self.peers, "1 pessoa", "{} pessoas", self.peers);
                let share = if self.total > 0 { self.sent * 100 / self.total } else { 0 };
                tf!("{total}, enviando a {whom}, {}/s, {} enviados ({share}%)", size_text(self.up), size_text(self.sent))
            }
            State::Whole => {
                let from = (!self.source.is_empty()).then(|| tf!("vem de {}", self.source));
                let when = (self.ended > 0).then(|| when_text(self.ended));
                [self.missing.then(|| t!("Apagado do disco").to_owned()), Some(total), from, when].into_iter().flatten().collect::<Vec<_>>().join(", ")
            }
            State::Failed(why) => why.clone(),
        }
    }
}

/// How long is left, in words that do not jump about.
fn time_text(seconds: u64) -> String {
    match seconds {
        0..60 => t!("menos de 1 min").into(),
        60..3600 => tf!("cerca de {} min", seconds.div_ceil(60)),
        3600..86400 => tf!("cerca de {} h", seconds.div_ceil(3600)),
        _ => t!("mais de um dia").into(),
    }
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// "hoje às 9h05".
fn when_text(ms: i64) -> String {
    let Ok(at) = jiff::Timestamp::from_millisecond(ms) else { return String::new() };
    let at = at.to_zoned_datetime(jiff::tz::TimeZone::system());
    let day = kit::Date { year: i32::from(at.year()), month: at.month() as u8, day: at.day() as u8 };
    format!("{}, {}", apps::words::day_text(day, apps::plan::now().0), lang::dates::time(at.hour() as u8, at.minute() as u8))
}

/// What the engine does not remember of a torrent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Torrent {
    ended: i64,
    /// Bytes sent before this start of the program.
    sent: u64,
    sort: String,
    /// For how long it is sent on: one of [`swarm::SEEDS`], 0 as the preferences say.
    seed: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Empty is Windows' own folder of downloads.
    folder: PathBuf,
    /// Which of [`LIMITS`].
    limit: usize,
    /// Whether a torrent that ended is still sent to others.
    share: bool,
    /// Only until as much was sent as was taken.
    even: bool,
    /// No notices about torrents.
    quiet: bool,
    /// Closing the window ends the downloads too.
    quit: bool,
    /// Others may call this PC for what is shared.
    accept: bool,
    /// The open catalogs may be asked about what was found. Off until the user turns it on.
    metadata: bool,
    /// How many links come at once. 0 is [`queue::AT_ONCE`].
    at_once: usize,
    /// The hours when the queue goes, and those with another speed.
    hours: queue::Hours,
    slow: queue::Hours,
    /// A folder whose torrents and Metalinks are taken by themselves. Empty is none.
    watch: PathBuf,
    /// Links that are copied are offered. Off unless the user turns it on.
    clipboard: bool,
    /// The SOCKS5 proxy of the torrents, and the network device they are bound to. Empty is none.
    proxy: String,
    device: String,
    /// The imported blocklist is used.
    blocklist: bool,
    /// Where yt-dlp is, when the user said. Empty looks on the PATH.
    ytdlp: PathBuf,
    sorts: sort::Sorts,
    links: Vec<link::Kept>,
    torrents: BTreeMap<String, Torrent>,
}

impl Kept {
    fn folder(&self) -> PathBuf {
        if self.folder.as_os_str().is_empty() { dirs::download_dir().unwrap_or_else(apps::data_dir) } else { self.folder.clone() }
    }

    fn places(&self) -> sort::Places {
        sort::Places { usual: self.folder(), sorts: self.sorts.clone() }
    }

    /// Where something of a category goes.
    fn place(&self, sort: &str) -> PathBuf {
        self.sorts.folder(sort).cloned().unwrap_or_else(|| self.folder())
    }

    fn limit(&self) -> u64 {
        LIMITS.get(self.limit).copied().unwrap_or(0) * 1024 * 1024
    }

    /// Which of [`SHARES`].
    fn sharing(&self) -> usize {
        match (self.share, self.even) {
            (false, _) => 0,
            (true, true) => 1,
            (true, false) => 2,
        }
    }
}

/// Whether a torrent that is ready has been sent for long enough. `sharing` is one of [`SHARES`].
fn sent_enough(sharing: usize, item: &Item) -> bool {
    match sharing {
        0 => true,
        1 => item.sent >= item.total,
        _ => false,
    }
}

/// The folder of `folder` that is there already, whose disk the downloads will be on.
fn nearest(folder: &Path) -> Option<&Path> {
    folder.ancestors().find(|f| f.is_dir())
}

/// Whether the system takes the window off the screen while the program goes on. Elsewhere it is only minimised, and stays the user's to close.
const HIDES: bool = cfg!(windows);

/// What closing the window does.
#[derive(Debug, PartialEq)]
enum Leaving {
    Hide,
    Minimize,
    End,
}

/// `going`: something would stop. `asked`: closing minimised the window before.
fn leaving(going: bool, hides: bool, asked: bool) -> Leaving {
    match (going, hides, asked) {
        (true, true, _) => Leaving::Hide,
        (true, false, false) => Leaving::Minimize,
        _ => Leaving::End,
    }
}

/// The suite's player, when it is here.
fn player() -> Option<PathBuf> {
    apps::beside("player.exe", "Player.exe")
}

fn alone() -> bool {
    std::env::var_os(ALONE).is_some()
}

/// What an address asks for.
#[derive(Debug, PartialEq)]
enum Asked {
    Link(String),
    Torrent(String),
    /// The addresses of one file, from the web or a file.
    Metalink(String),
}

fn asked(text: &str) -> Option<Asked> {
    let text = text.trim().trim_matches('"');
    let is = |start: &str| text.get(..start.len()).is_some_and(|s| s.eq_ignore_ascii_case(start));
    if is("magnet:?") {
        Some(Asked::Torrent(format!("magnet:{}", &text[7..])))
    } else if metalink::is(text) && ((is("https://") || is("http://")) || Path::new(text).is_file()) {
        Some(Asked::Metalink(text.into()))
    } else if (is("https://") || is("http://")) && url::Url::parse(text).is_ok_and(|u| u.host().is_some()) {
        Some(Asked::Link(text.into()))
    } else if Path::new(text).extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent")) && Path::new(text).is_file() {
        Some(Asked::Torrent(text.into()))
    } else {
        None
    }
}

/// What a start of the program asks for: an address, and `--into=folder` before it.
fn told(args: &[String]) -> Option<(String, Option<PathBuf>)> {
    let into = args.iter().find_map(|a| a.strip_prefix("--into=")).filter(|f| !f.is_empty()).map(PathBuf::from);
    args.iter().find(|a| !a.starts_with("--") && !a.trim().is_empty()).map(|a| (a.clone(), into))
}

struct Choice {
    /// Another folder than that of its category.
    into: Option<PathBuf>,
    sort: String,
    /// `into` becomes the folder of the category.
    always: bool,
    found: torrent::Found,
    tree: tree::Tree,
}

/// A torrent asked for.
struct Wish {
    from: torrent::Given,
    into: Option<PathBuf>,
    /// It is of a site that counts who takes it, so nobody else is asked.
    private: bool,
    /// Its category, when somebody told.
    sort: Option<String>,
    /// A subscription took it: it starts with all its files, nobody is asked.
    auto: bool,
}

/// What the thread that writes takes: the list, and the sources.
type Writer = std::sync::mpsc::Sender<(Kept, sources::Kept, rules::Kept)>;

pub struct Downloads {
    kept: Kept,
    tab: usize,
    seek: seek::Seek,
    give: seek::Give,
    engine: Option<Arc<torrent::Engine>>,
    /// Torrents asked for while the engine starts.
    waiting: Vec<Wish>,
    starting: bool,
    /// How many magnet links are being read.
    looking: usize,
    choices: Vec<Choice>,
    items: Vec<Item>,
    runs: HashMap<u64, Arc<link::Run>>,
    /// Bytes of each link one tick ago.
    before: HashMap<u64, u64>,
    failed: HashMap<u64, String>,
    /// Torrents whose end was seen to.
    seen: Vec<String>,
    /// What the engine said last of how much each torrent sent. It counts from nothing each time one goes on.
    sent: HashMap<String, u64>,
    /// Changes when the engine that shares begins anew.
    round: u32,
    /// Bytes that are on the disk, of the links that stand still.
    had: HashMap<u64, u64>,
    limit: Arc<AtomicU64>,
    /// One thread, so that an older list never lands after a newer one.
    writer: Option<(Writer, std::thread::JoinHandle<()>)>,
    asking: bool,
    field: Entity<InputState>,
    /// The speed of everything together, a tick each, while something comes.
    speeds: VecDeque<u64>,
    free: Option<u64>,
    picked: Option<String>,
    /// The category of the next address.
    next: Option<String>,
    /// The only category the list shows.
    among: Option<String>,
    /// The name of a new category.
    sort_name: Entity<InputState>,
    prefs: bool,
    saved: std::time::Instant,
    /// The window is closed and the downloads go on. Never where the system does not hide it: see [`HIDES`].
    hidden: bool,
    /// Closing minimised the window, and the next time it ends the program.
    minimized: bool,
    /// Whether there is a program that sends to devices nearby.
    nearby: bool,
    /// Whether there is a program to watch with.
    player: bool,
    front: bool,
    /// Presses on our notices.
    words: mpsc::UnboundedSender<String>,
    /// Those that play something that comes from here.
    players: Vec<std::process::Child>,
    subs: rules::Kept,
    /// The page of a subscription.
    rule: Option<subs::RuleEdit>,
    /// Subscriptions being looked at now.
    running: std::collections::HashSet<u64>,
    /// When the subscriptions were last looked over.
    subs_looked: i64,
    /// What the PC does when all ended, for this time only; since when it counts down; whether something went since it was chosen.
    after: Option<system::after::After>,
    ending: Option<std::time::Instant>,
    armed: bool,
    seconds: u32,
    /// The watched folder is being looked at.
    scanning: bool,
    /// A link that was copied, offered; and a mark of what the clipboard held last.
    copied: Option<String>,
    copied_mark: u64,
    check: Option<queue::Check>,
    /// Whether there is an antivirus to ask.
    antivirus: bool,
    /// Videos that come through yt-dlp, while the program runs.
    grabs: Vec<(u64, Arc<std::sync::Mutex<ytdlp::Grab>>)>,
    proxy_field: Entity<InputState>,
    device_field: Entity<InputState>,
}

impl EventEmitter<Note> for Downloads {}

fn engine_folder() -> PathBuf {
    apps::data_dir().join("torrents")
}

fn writer(mut before: sources::Kept, mut subs: rules::Kept) -> (Writer, std::thread::JoinHandle<()>) {
    let (to, asked) = std::sync::mpsc::channel::<(Kept, sources::Kept, rules::Kept)>();
    let thread = std::thread::spawn(move || while let Ok(mut kept) = asked.recv() {
        while let Ok(newer) = asked.try_recv() {
            kept = newer;
        }
        suite::keep(KEPT, &kept.0);
        if before != kept.1 {
            suite::keep(seek::KEPT, &kept.1);
            before = kept.1;
        }
        if subs != kept.2 {
            suite::keep(rules::KEPT, &kept.2);
            subs = kept.2;
        }
    });
    (to, thread)
}

fn link_id(id: &str) -> Option<u64> {
    id.strip_prefix('l')?.parse().ok()
}

impl Downloads {
    fn keep(&self) {
        if let Some((to, _)) = &self.writer {
            let _ = to.send((self.kept.clone(), self.seek.kept.clone(), self.subs.clone()));
        }
    }

    fn start_engine(&mut self, cx: &mut Context<Self>) {
        if self.starting || self.engine.is_some() {
            return;
        }
        self.starting = true;
        let (folder, limit) = (self.kept.folder(), self.kept.limit());
        let over = self.kept.torrents.iter().filter(|(_, t)| t.ended > 0).map(|(id, _)| id.clone()).collect();
        job(cx, move || torrent::Engine::start(engine_folder(), folder, limit, alone(), torrent::Work::Take, &over), |this, made, cx| {
            this.starting = false;
            match made {
                Ok(engine) => {
                    let engine = Arc::new(engine);
                    // What had ended before this start needs no notice, also when its files are still looked over.
                    this.seen = this.kept.torrents.iter().filter(|(_, t)| t.ended > 0).map(|(id, _)| id.clone()).collect();
                    this.engine = Some(engine);
                    for wish in std::mem::take(&mut this.waiting) {
                        this.look(wish, cx);
                    }
                    this.tick(cx);
                }
                Err(e) => {
                    this.waiting.clear();
                    cx.emit(Note::Refused(Refusal::Failed(tf!("Os torrents não funcionam agora: {e}"))));
                }
            }
        });
    }

    fn look(&mut self, wish: Wish, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            self.waiting.push(wish);
            return self.start_engine(cx);
        };
        let Wish { from, into, private, sort, auto } = wish;
        self.looking += 1;
        let has_existing = match &from {
            torrent::Given::Text(m) if m.starts_with("magnet:") => trackers::magnet_has_trackers(m),
            _ => false,
        };
        let trackers = trackers::extra_for_policy(self.seek.kept.tracker_policy, has_existing, &self.seek.kept.trackers, private);
        job(cx, move || engine.look(from, &trackers), move |this, read, cx| {
            this.looking -= 1;
            match read {
                Ok(mut found) => {
                    found.private |= private;
                    // The user may have deleted it meanwhile.
                    let sort = sort.filter(|s| this.kept.sorts.name(s).is_some()).unwrap_or_else(|| sort::of_files(&found.name, &found.files).to_owned());
                    if auto {
                        return this.take_all(found, sort, cx);
                    }
                    this.prefs = false;
                    this.choices.push(Choice { tree: tree::Tree::new(&found.files), found, into, sort, always: false });
                }
                Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
            }
        });
    }

    fn add(&mut self, address: &str, into: Option<PathBuf>, cx: &mut Context<Self>) -> Outcome {
        if into.as_ref().is_some_and(|f| !f.is_absolute() || !f.is_dir()) {
            return failed(t!("A pasta escolhida para este download não existe."));
        }
        match asked(address) {
            Some(Asked::Torrent(from)) => {
                let sort = self.next.take();
                self.look(Wish { from: torrent::Given::Text(from), into, private: false, sort, auto: false }, cx);
            }
            Some(Asked::Metalink(from)) => self.add_metalink(from, into, cx),
            Some(Asked::Link(url)) => {
                let sort = self.next.take().unwrap_or_default();
                let id = self.kept.links.iter().map(|l| l.id).max().unwrap_or(0) + 1;
                let order = self.kept.links.iter().map(|l| l.order).max().unwrap_or(0) + 1;
                self.kept.links.push(link::Kept { id, url, sort, folder: into.unwrap_or_default(), queued: true, order, ..Default::default() });
                self.queue();
                self.keep();
                self.tick(cx);
            }
            None => return failed(t!("Cole um endereço https, um link magnet ou o caminho de um arquivo .torrent.")),
        }
        done()
    }

    fn run(&mut self, id: u64) {
        // One that is whole would begin again over its own file.
        if let Some(l) = self.kept.links.iter().find(|l| l.id == id && !l.whole) {
            self.failed.remove(&id);
            self.runs.insert(id, link::start(l.clone(), self.kept.places(), self.limit.clone()));
        }
    }

    /// Take in what the threads of the links did since the last time.
    fn gather_links(&mut self, cx: &mut Context<Self>) -> Vec<Item> {
        let mut changed = false;
        let mut whole = Vec::new();
        for (id, run) in self.runs.clone() {
            let Some((now, end)) = run.now.lock().ok().map(|n| n.clone()) else { continue };
            if let Some(mine) = self.kept.links.iter_mut().find(|l| l.id == id && **l != now) {
                // How far it is changes all the time, and is written down now and then.
                changed |= mine.path != now.path || mine.total != now.total || mine.parts.is_empty() != now.parts.is_empty();
                *mine = now.clone();
            }
            if let Some(end) = end {
                self.runs.remove(&id);
                self.before.remove(&id);
                self.had.insert(id, run.done.load(Relaxed));
                // It left the queue: whole, failed, or stopped by the user, who took it out before.
                if let Some(mine) = self.kept.links.iter_mut().find(|l| l.id == id) && (now.whole || end.is_err()) {
                    mine.queued = false;
                }
                match end {
                    Err(why) => {
                        self.failed.insert(id, why);
                    }
                    Ok(()) if now.whole => {
                        if let Some(mine) = self.kept.links.iter_mut().find(|l| l.id == id) {
                            mine.ended = now_ms();
                        }
                        whole.push((format!("l{id}"), now.name()));
                    }
                    Ok(()) => {}
                }
                changed = true;
            }
        }
        for (id, name) in whole {
            self.tell_ready(&id, &name, false, cx);
        }
        if changed || (!self.runs.is_empty() && self.saved.elapsed() >= SAVE) {
            self.saved = std::time::Instant::now();
            self.keep();
        }
        self.kept.links.iter().map(|l| {
            let run = self.runs.get(&l.id);
            let done = match run {
                Some(run) => run.done.load(Relaxed),
                None if l.whole => l.total,
                None => self.had.get(&l.id).copied().unwrap_or(0),
            };
            let down = if run.is_some() { done.saturating_sub(self.before.insert(l.id, done).unwrap_or(done)) } else { 0 };
            let state = match (run, self.failed.get(&l.id)) {
                (Some(_), _) => State::Going,
                _ if l.whole => State::Whole,
                (_, Some(why)) => State::Failed(why.clone()),
                _ if l.queued => State::Queued,
                _ => State::Paused,
            };
            Item {
                id: format!("l{}", l.id), sort: l.sort.clone(), name: l.name(), path: l.path.clone(), done, total: l.total, down, state, shape: Shape::Split(l.parts.clone()), ended: l.ended,
                source: url::Url::parse(&l.url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned())).unwrap_or_default(),
                ..Item::default()
            }
        }).collect()
    }

    /// Say that something is ready: in the window when the user is there, and otherwise as a notice of Windows.
    fn tell_ready(&self, id: &str, name: &str, torrent: bool, cx: &mut Context<Self>) {
        if self.front && !(torrent && !self.kept.quiet) {
            return cx.emit(Note::Done(tf!("{name} está pronto").into()));
        }
        if !(torrent && self.kept.quiet) {
            self.notice(id, name, t!("Pronto"), (t!("Mostrar na pasta"), format!("show {id}")), cx);
        }
    }

    /// A notice of Windows. A later one about the same download takes its place.
    fn notice(&self, id: &str, title: &str, line: &str, (label, argument): (&str, String), cx: &mut Context<Self>) {
        if alone() {
            return;
        }
        let (id, title, line, words) = (id.to_owned(), title.to_owned(), line.to_owned(), self.words.clone());
        let button = system::toast_post::Button { label: label.into(), argument: argument.clone() };
        cx.background_executor().spawn(async move {
            let toast = system::toast_post::Toast { tag: &id, title: &title, lines: &[&line], launch: &argument, buttons: &[button], stays: false };
            let told = system::toast_post::show(&apps::downloads_app_id(), &toast, move |pressed| {
                let _ = words.unbounded_send(pressed);
            });
            if let Err(e) = told {
                eprintln!("the notice about {title} was not shown: {e}");
            }
        }).detach();
    }

    /// The window is back, also when it was closed while the downloads went on.
    fn come_back(&mut self, window: &mut Window) {
        (self.hidden, self.minimized) = (false, false);
        system::window::bring_to_front(kit::hwnd(window));
        window.activate_window();
    }

    /// Something is going on that ends with the program.
    fn busy(&self) -> bool {
        !self.runs.is_empty() || !self.players.is_empty() || self.starting || self.give.busy() || self.looking > 0 || self.items.iter().any(Item::active) || self.subscribed()
    }

    /// Ends the program when nobody sees it and nothing is left to do.
    fn rest(&mut self, window: &mut Window) {
        // A film that is ready still comes from here to the player that has it open.
        self.players.retain_mut(|p| p.try_wait().is_ok_and(|ended| ended.is_none()));
        let busy = self.busy() || self.asking || (!self.hidden && !self.choices.is_empty());
        self.minimized &= busy;
        if self.hidden && !busy {
            self.end();
            suite::close::<Self>(window);
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let mut items = self.gather_links(cx);
        items.extend(self.grab_items());
        self.asking = true;
        let round = self.round;
        let engines = [self.engine.clone(), self.give.engine.clone()];
        let (sharing, seen, kept, folder, before) = (self.kept.sharing(), self.seen.clone(), self.kept.torrents.clone(), self.kept.folder(), self.sent.clone());
        let work = cx.background_executor().spawn(async move {
            let (mut ended, mut counts) = (Vec::new(), HashMap::new());
            for engine in engines.into_iter().flatten() {
                let mut torrents = engine.items();
                for i in &mut torrents {
                    counts.insert(i.id.clone(), i.sent);
                    let earlier = anew(before.get(&i.id), i.sent);
                    let k = kept.get(&i.id).cloned().unwrap_or_default();
                    (i.ended, i.sent, i.sort) = (k.ended, i.sent + earlier + k.sent, k.sort);
                    if i.mine {
                        continue;
                    }
                    if i.over() && !seen.contains(&i.id) {
                        for file in engine.files(&i.id).iter().filter(|f| f.is_file()) {
                            if let Err(e) = system::fileinfo::mark_downloaded(file, &format!("torrent:{}", i.name)) {
                                eprintln!("{} was not marked: {e}", file.display());
                            }
                        }
                        i.ended = now_ms();
                        engine.end(&i.id);
                        ended.push((i.id.clone(), i.name.clone(), i.ended));
                    }
                    let enough = crate::swarm::sent_enough(k.seed, i.sent, i.total, i.ended, now_ms()).unwrap_or_else(|| sent_enough(sharing, i));
                    if i.state == State::Sharing && enough && let Err(e) = engine.pause(&i.id, true) {
                        eprintln!("{} is still shared: {e}", i.name);
                    }
                }
                items.extend(torrents);
            }
            for i in items.iter_mut().filter(|i| i.ready()) {
                i.missing = !i.path.exists();
                i.main.take_if(|m| !m.exists());
            }
            let root = if cfg!(windows) { folder.components().next().map(|c| PathBuf::from(c.as_os_str())) } else { nearest(&folder).map(Path::to_owned) };
            (items, ended, counts, root.and_then(|r| system::volume::volume_info(&r).ok()).map(|v| v.free), player().is_some())
        });
        cx.spawn(async move |this, cx| {
            let (items, ended, mut counts, free, player) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = false;
                if this.round != round {
                    counts.retain(|id, _| !is_mine(id));
                }
                for (id, now) in &counts {
                    let earlier = anew(this.sent.get(id), *now);
                    if earlier > 0 {
                        this.kept.torrents.entry(id.clone()).or_default().sent += earlier;
                        this.keep();
                    }
                }
                this.sent = counts;
                for (id, name, at) in ended {
                    this.seen.push(id.clone());
                    this.kept.torrents.entry(id.clone()).or_default().ended = at;
                    this.keep();
                    this.tell_ready(&id, &name, true, cx);
                }
                let down: u64 = items.iter().filter(|i| !i.over()).map(|i| i.down).sum();
                if items.iter().any(|i| i.state == State::Going) {
                    this.speeds.push_back(down);
                } else {
                    this.speeds.clear();
                }
                while this.speeds.len() > view::HISTORY {
                    this.speeds.pop_front();
                }
                // What was taken off the list while this was on its way stays off.
                let there: Vec<Item> = items.into_iter().filter(|i| link_id(&i.id).is_none_or(|l| this.kept.links.iter().any(|k| k.id == l))).collect();
                if this.items != there || this.free != free || this.player != player || !this.speeds.is_empty() {
                    (this.items, this.free, this.player) = (there, free, player);
                    cx.notify();
                }
            });
        }).detach();
    }

    /// Writes down what the engine that shares has sent, before it goes.
    fn fold_shared(&mut self) {
        self.round += 1;
        for (id, sent) in self.sent.extract_if(|id, sent| is_mine(id) && *sent > 0) {
            self.kept.torrents.entry(id).or_default().sent += sent;
        }
        self.keep();
    }

    /// Something to do with a torrent, away from the interface.
    fn torrent(&self, id: &str, cx: &mut Context<Self>, work: impl FnOnce(&torrent::Engine) -> Result<(), String> + Send + 'static) {
        let engine = if is_mine(id) { &self.give.engine } else { &self.engine };
        let Some(engine) = engine.clone() else { return };
        job(cx, move || work(&engine), |this, done, cx| {
            if let Err(why) = done {
                cx.emit(Note::Refused(Refusal::Failed(why)));
            }
            this.tick(cx);
        });
    }

    fn remove(&mut self, id: &str, files: bool, cx: &mut Context<Self>) -> Outcome {
        if let Some(n) = ytdlp::grab_id(id) {
            let path = self.items.iter().find(|i| i.id == id && i.state == State::Whole).map(|i| i.path.clone()).filter(|_| files);
            self.grab_act(n, &Act::Remove { id: id.to_owned() }, cx)?;
            if let Some(path) = path {
                job(cx, move || to_bin(path), |_, gone, cx| if let Err(why) = gone {
                    cx.emit(Note::Refused(Refusal::Failed(why)));
                });
            }
            return done();
        }
        if is_mine(id) {
            if files {
                return failed(t!("Estes arquivos são seus e não vieram de um download. Aqui só dá para parar de compartilhar."));
            }
            self.kept.torrents.remove(id);
            self.keep();
            let own = id.to_owned();
            self.torrent(id, cx, move |e| e.remove(&own, false));
            return done();
        }
        let known = self.items.iter().find(|i| i.id == id);
        // One that ended stays whole while its files are looked over.
        let whole = known.is_some_and(Item::over) || self.kept.torrents.get(id).is_some_and(|t| t.ended > 0);
        let part = known.is_some() && !whole;
        let item = known.cloned().unwrap_or_default();
        // What is whole goes to the bin. The rest is of no use to anybody.
        let bin = (files && whole && !item.missing && !item.path.as_os_str().is_empty()).then(|| item.path.clone());
        let Some(link) = link_id(id) else {
            let Some(engine) = self.engine.clone() else { return done() };
            let id = id.to_owned();
            let own = id.clone();
            job(cx, move || {
                // What cannot go to the bin stays in the list too.
                bin.as_deref().map_or(Ok(()), bin_takes)?;
                engine.remove(&own, part)?;
                Ok(bin)
            }, move |this, gone: Result<Option<PathBuf>, String>, cx| {
                match gone {
                    Ok(bin) => {
                        // Before the files go: the next torrent may get the same number.
                        this.unknow(&id);
                        if let Some(path) = bin {
                            job(cx, move || to_bin(path), |_, gone, cx| if let Err(why) = gone {
                                cx.emit(Note::Refused(Refusal::Failed(why)));
                            });
                        }
                    }
                    Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
                }
                this.tick(cx);
            });
            return done();
        };
        if let Some(path) = bin {
            job(cx, move || to_bin(path), move |this, gone, cx| match gone {
                Ok(()) => {
                    this.kept.links.retain(|l| l.id != link);
                    this.keep();
                    this.tick(cx);
                }
                Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
            });
            return done();
        }
        let run = self.runs.remove(&link);
        if let Some(run) = &run {
            run.stop.store(true, Relaxed);
        }
        self.before.remove(&link);
        self.failed.remove(&link);
        let Some(at) = self.kept.links.iter().position(|l| l.id == link) else { return done() };
        let gone = self.kept.links.remove(at);
        self.keep();
        // What is not whole is of no use to anybody without its place in this list.
        if !gone.whole {
            cx.background_executor().spawn(async move {
                let mut path = gone.path;
                if let Some(run) = run {
                    // Until the thread lets go of the file.
                    for _ in 0..600 {
                        if run.now.lock().is_ok_and(|n| n.1.is_some()) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    path = run.now.lock().map(|n| n.0.path.clone()).unwrap_or(path);
                }
                if !path.as_os_str().is_empty() && let Err(e) = fs::remove_file(&path) && e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("{} was not deleted: {e}", path.display());
                }
            }).detach();
        }
        self.tick(cx);
        done()
    }

    fn unknow(&mut self, id: &str) {
        self.seen.retain(|s| s != id);
        self.sent.remove(id);
        self.kept.torrents.remove(id);
        self.keep();
    }

    fn take(&mut self, cx: &mut Context<Self>) -> Outcome {
        if self.choices.is_empty() {
            return done();
        }
        let chosen = self.choices[0].tree.chosen();
        if chosen.is_empty() {
            return failed(t!("Escolha pelo menos um arquivo."));
        }
        let Some(engine) = self.engine.clone() else { return failed(t!("Os torrents não funcionam agora.")) };
        let Choice { found, into, sort, always, .. } = self.choices.remove(0);
        if let Some(into) = into.as_ref().filter(|_| always) {
            self.kept.sorts.folders.insert(sort.clone(), into.clone());
            self.keep();
        }
        let folder = into.unwrap_or_else(|| self.kept.place(&sort));
        let name = found.name.clone();
        let main = chosen.iter().max_by_key(|i| found.files[**i].1).map(|i| PathBuf::from(&found.files[*i].0));
        let trackers = trackers::extra_for_policy(self.seek.kept.tracker_policy, false, &self.seek.kept.trackers, found.private);
        job(cx, move || engine.add(found, chosen, &folder, &trackers).map(|id| (id, player().is_some())), move |this, begun, cx| {
            match begun {
                Ok((id, player)) => {
                    // Nothing of one that had this number before.
                    this.unknow(&id);
                    this.kept.torrents.insert(id.clone(), Torrent { sort, ..Torrent::default() });
                    this.keep();
                    if !this.kept.quiet {
                        let film = player && main.is_some_and(|m| rf_player::can_open(&m));
                        let button = if film { (t!("Assistir"), format!("watch {id}")) } else { (t!("Ver os downloads"), "open".to_owned()) };
                        this.notice(&id, &name, t!("Baixando o torrent"), button, cx);
                    }
                }
                Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
            }
            this.tick(cx);
        });
        done()
    }

    /// Starts a torrent with all its files, in the folder of its category: a subscription took it.
    fn take_all(&mut self, found: torrent::Found, sort: String, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        let folder = self.kept.place(&sort);
        let (name, chosen) = (found.name.clone(), (0..found.files.len()).collect::<Vec<_>>());
        let trackers = trackers::extra_for_policy(self.seek.kept.tracker_policy, false, &self.seek.kept.trackers, found.private);
        job(cx, move || engine.add(found, chosen, &folder, &trackers), move |this, begun, cx| {
            match begun {
                Ok(id) => {
                    this.unknow(&id);
                    this.kept.torrents.insert(id.clone(), Torrent { sort, ..Torrent::default() });
                    this.keep();
                    if !this.kept.quiet {
                        this.notice(&id, &name, t!("Uma assinatura começou a baixar"), (t!("Ver os downloads"), "open".to_owned()), cx);
                    }
                }
                Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
            }
            this.tick(cx);
        });
    }

    /// Plays a torrent that is still coming, in the suite's player.
    fn watch(&self, id: String, cx: &mut Context<Self>) -> Outcome {
        let item = self.items.iter().find(|i| i.id == id);
        // It may have ended since the notice that offers it.
        if let Some(i) = item.filter(|i| i.ready()) {
            cx.open_with_system(i.opens());
            return done();
        }
        let Some((file, name)) = item.and_then(|i| i.watch.clone()) else { return failed(t!("Este torrent não tem um vídeo ou uma música que possa tocar agora.")) };
        let Some(engine) = self.engine.clone() else { return failed(t!("Os torrents não funcionam agora.")) };
        job(cx, move || {
            let address = engine.watch(&id, file, &name)?;
            let player = player().ok_or(t!("O player não está instalado."))?;
            std::process::Command::new(player).arg(address).spawn().map_err(|e| tf!("O player não abriu: {e}"))
        }, |this, begun: Result<_, String>, cx| match begun {
            Ok(player) => this.players.push(player),
            Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
        });
        done()
    }

    /// Stops the threads and lets the engine write what it has.
    fn end(&mut self) {
        self.runs.values().for_each(|r| r.stop.store(true, Relaxed));
        for (id, run) in &self.runs {
            if let (Ok(now), Some(l)) = (run.now.lock(), self.kept.links.iter_mut().find(|l| l.id == *id)) {
                *l = now.0.clone();
            }
        }
        for (id, sent) in self.sent.drain().filter(|s| s.1 > 0) {
            self.kept.torrents.entry(id).or_default().sent += sent;
        }
        self.keep();
        if let Some((to, thread)) = self.writer.take() {
            drop(to);
            let _ = thread.join();
        }
        self.seek.stop.store(true, Relaxed);
        for engine in [self.engine.take(), self.give.engine.take()].into_iter().flatten().filter_map(Arc::into_inner) {
            engine.stop();
        }
    }
}

/// Whether the id is of something the user shares.
fn is_mine(id: &str) -> bool {
    id.starts_with('s')
}

/// What was sent before the engine began to count anew, when it did.
fn anew(before: Option<&u64>, now: u64) -> u64 {
    before.copied().filter(|b| now < *b).unwrap_or(0)
}

/// Windows deletes for good what the bin of its disk does not take.
fn bin_takes(path: &Path) -> Result<(), String> {
    if !path.exists() || system::fileops::recycles(path) { Ok(()) } else { Err(t!("Este disco não tem Lixeira, ou o arquivo não cabe nela. Apague pelo gerenciador de arquivos.").into()) }
}

fn to_bin(path: PathBuf) -> Result<(), String> {
    bin_takes(&path)?;
    system::fileops::shell_delete_quiet(&[path], true).map(drop).map_err(|e| tf!("O arquivo não foi para a Lixeira: {e:#}"))
}

impl Part for Downloads {
    type Act = Act;
    const INFO: Info = Info::app("downloads", m!("Downloads"), IconName::Download, Group::Apps, 960., 720.)
        .step("4.20", "librqbit, ureq")
        .moves(&["open", "mark", "fold", "all", "take", "drop", "show", "start", "pick", "watch", "folder", "prefs", "notices", "stay"])
        // Where the search goes, with which account, and what of the user's others get: only the user's hand.
        .own(&["sort", "into", "always", "next", "among", "sort-folder", "sort-back", "sort-forget", "sort-each", "sort-new", "go", "find", "halt", "kind", "size", "from", "order", "alive", "get", "page", "site", "faults", "source", "back", "use", "address", "set", "unset", "save", "test", "test-all",
            "picture", "answer", "import", "new-feed", "forget", "open-trackers", "save-trackers", "give", "copy-link", "save-file", "near", "accept",
            "group", "expand", "details", "metadata", "catalog-add", "trackers-list", "trackers-probe", "trackers-drop-dead", "trackers-policy", "trackers-target", "trackers-find", "trackers-apply",
            "subscribe", "rule-new", "rule-edit", "rule-close", "rule-save", "rule-forget", "rule-on", "rule-run", "rule-res", "rule-feed", "rule-auto", "rule-preview", "notice-get", "notice-read", "notice-clear",
            "at-once", "queue-first", "queue-last", "link-limit", "hours-on", "hours-from", "hours-to", "slow-on", "slow-from", "slow-to", "slow-limit", "after", "after-cancel", "after-now",
            "watch-folder", "watch-off", "clipboard", "clip-take", "clip-drop", "hash", "hash-check", "hash-copy", "hash-close", "scan",
            "seed-rule", "copy-hash", "proxy-save", "proxy-off", "device-save", "blocklist-import", "blocklist-off", "ytdlp-choose", "ytdlp-forget", "grab"])
        .commands(&[
            Command::read("list", "Lists the downloads, with how far each one is"),
            Command::reaches("add", "Downloads an address, or reads a magnet link or a .torrent file so that the user chooses its files", m!("O endereço será acessado e o arquivo dele baixado.")).with(r#"{"address":"https://example.com/file.zip"}"#),
            Command::change("pause", "Stops a download for now").with(r#"{"id":"l1"}"#),
            Command::change("resume", "Goes on with a download").with(r#"{"id":"l1"}"#),
            Command::change("remove", "Takes a download off the list and keeps the files that are whole. One that is not whole is cancelled").with(r#"{"id":"l1"}"#),
            Command::destructive("erase", "Takes a download off the list and its files to the recycle bin", m!("Os arquivos deste download vão para a Lixeira.")).with(r#"{"id":"l1"}"#),
            Command::change("clear", "Takes what is ready off the list and keeps the files"),
            Command::change("limit", "Limits the speed: 0 none, then 1, 2, 5, 10 and 25 MB/s").with("0"),
            Command::reaches("share", "For how long torrents that ended are sent to others: 0 not at all, 1 until as much was sent as was taken, 2 always", m!("Os torrents baixados podem ser enviados a outras pessoas.")).with("0"),
            Command::read("trackers", "Lists saved public trackers, attachment policy, and available curated tracker lists"),
            Command::change("trackers-set", "Updates public trackers (mode: merge, replace, or remove) and optional attachment policy (always, when-missing, never). Rejects local/private addresses").with(r#"{"mode":"merge","trackers":["udp://tracker.opentrackr.org:1337/announce"],"policy":"always"}"#),
            Command::reaches("trackers-fetch", "Fetches curated public tracker lists from the internet and merges valid public trackers into the saved list", m!("Buscar listas públicas de rastreadores na internet e mesclar à sua lista?")).with(r#"{"lists":["ngosang-best"],"save":true}"#),
            Command::read("trackers-test", "Probes public tracker reachability and latency without altering the saved list. Omit trackers to test the saved list").with(r#"{"trackers":["udp://tracker.opentrackr.org:1337/announce"],"timeout_ms":2500}"#),
            Command::read("sources", "Lists configured search sources, their type, privacy, and health status without secrets"),
            Command::change("sources-import", "Imports a Cardigann YAML definition from inline `yaml` text or a local `.yml`/`.yaml` `path` with safe id validation").with(r#"{"yaml":"id: example\nname: Example\ndescription: An example public site\nlanguage: en-US\ntype: public\nencoding: UTF-8\nlinks:\n  - https://example.com/\ncaps:\n  categorymappings:\n    - {id: 1, cat: Other, desc: Other, default: true}\n  modes:\n    search: [q]\nsearch:\n  paths:\n    - path: /\n  rows:\n    selector: tr\n  fields:\n    title:\n      selector: a\n    download:\n      selector: a\n      attribute: href\n    size:\n      selector: td.size\n    seeders:\n      selector: td.seeders\n"}"#),
            Command::reaches("sources-add-feed", "Adds an external public Torznab or RSS/Atom feed as a search source", m!("Adicionar este endereço externo como fonte de busca?")).with(r#"{"name":"Public Feed","url":"https://example.com/torznab/api","kind":"torznab"}"#),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kept: Kept = suite::kept(KEPT);
        let proxy_field = text_field(t!("socks5://endereço:porta"), window, cx);
        let device_field = text_field(t!("wg0"), window, cx);
        device_field.update(cx, |f, cx| f.set_value(kept.device.clone(), window, cx));
        let field = text_field(t!("Endereço, link magnet ou arquivo .torrent"), window, cx);
        cx.subscribe_in(&field, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => this.from_field(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let gone = this.update_in(cx, |this, window, cx| {
                this.front = window.is_window_active() && !this.hidden;
                this.rest(window);
                this.tick(cx);
                this.every_second(cx);
                this.subscriptions(cx);
            });
            if gone.is_err() {
                return;
            }
        }).detach();
        let (words, mut heard) = mpsc::unbounded::<String>();
        cx.spawn_in(window, async move |this, cx| while let Some(pressed) = heard.next().await {
            let told = this.update_in(cx, |this, window, cx| match pressed.split_once(' ') {
                Some(("show", id)) => this.settle(Act::Show { id: id.into() }, window, cx),
                Some(("watch", id)) => this.settle(Act::Watch { id: id.into() }, window, cx),
                _ => {
                    if pressed == "subs" {
                        (this.tab, this.prefs) = (seek::SUBS, false);
                    }
                    this.come_back(window);
                }
            });
            if told.is_err() {
                return;
            }
        }).detach();
        let sort_name = text_field(t!("Nova categoria"), window, cx);
        cx.subscribe_in(&sort_name, window, |this, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => this.send(Act::SortNew, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        let seek = seek::Seek::new(window, cx);
        // What the user came to do last time is not known, and a list with something in it is what one looks after.
        let tab = if kept.links.is_empty() && kept.torrents.is_empty() { seek::SEARCH } else { seek::LIST };
        let subs: rules::Kept = suite::kept(rules::KEPT);
        let writer = writer(seek.kept.clone(), subs.clone());
        let mut this = Self {
            tab, seek, give: seek::Give::default(), limit: Arc::new(AtomicU64::new(kept.limit())), kept, engine: None, waiting: Vec::new(), starting: false, looking: 0, choices: Vec::new(), items: Vec::new(),
            runs: HashMap::new(), before: HashMap::new(), failed: HashMap::new(), had: HashMap::new(), seen: Vec::new(), sent: HashMap::new(), round: 0, writer: Some(writer), asking: false, field,
            speeds: VecDeque::new(), free: None, picked: None, next: None, among: None, sort_name, prefs: false, saved: std::time::Instant::now(), hidden: false, minimized: false, player: false, nearby: seek::near().is_some(), front: true, words, players: Vec::new(),
            subs, rule: None, running: Default::default(), subs_looked: 0,
            after: None, ending: None, armed: false, seconds: 0, scanning: false, copied: None, copied_mark: 0, check: None, antivirus: system::scan::offered(),
            grabs: Vec::new(), proxy_field, device_field,
        };
        // Read once: what changes in the preferences counts from the next start.
        swarm::set(this.net());
        let halves: Vec<_> = this.kept.links.iter().filter(|l| !l.whole).cloned().collect();
        job(cx, move || halves.into_iter().map(|l| (l.id, l.had())).collect::<HashMap<_, _>>(), |this, had, cx| {
            this.had = had.into_iter().chain(this.had.drain()).collect();
            this.tick(cx);
        });
        // The engine and the network are left alone until there is a torrent.
        if fs::read_dir(engine_folder()).is_ok_and(|mut d| d.next().is_some()) {
            this.start_engine(cx);
        }
        if fs::read_dir(seek::folder()).is_ok_and(|mut d| d.next().is_some()) {
            this.start_giving(cx);
        }
        this.load_sources(cx);
        this.tick(cx);
        this
    }

    fn share(args: &[OsString]) -> Option<String> {
        let whole = |a: &OsString| {
            let file = std::path::absolute(a).ok().filter(|p| p.is_file());
            file.map_or_else(|| a.to_string_lossy().into_owned(), |p| p.to_string_lossy().into_owned()).replace(['\r', '\n'], " ")
        };
        (!alone()).then(|| args.iter().map(whole).collect::<Vec<_>>().join("\n"))
    }

    fn again(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        (self.hidden, self.minimized) = (false, false);
        if let Some((address, into)) = told(&message.lines().map(str::to_owned).collect::<Vec<_>>()) {
            self.settle(Act::Add { address, into }, window, cx);
        }
    }

    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((address, into)) = told(&args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>()) {
            self.settle(Act::Add { address, into }, window, cx);
        }
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            Act::Erase { id } => self.items.iter().find(|i| i.id == *id).map(|i| vec![i.name.clone()]).ok_or_else(|| Refusal::Unknown(id.clone())),
            Act::Share(which) => SHARES.get(*which).map(|s| vec![lang::say(s).to_owned()]).ok_or_else(|| Refusal::Unknown(which.to_string())),
            Act::TrackersFetch { lists, .. } => {
                if lists.is_empty() {
                    return Ok(vec![format!("{} ({})", trackers::CURATED_LISTS[0].id, trackers::CURATED_LISTS[0].url)]);
                }
                let mut shown = Vec::new();
                for id in lists {
                    let Some(c) = trackers::CURATED_LISTS.iter().find(|c| c.id == id) else {
                        let valid = trackers::CURATED_LISTS.iter().map(|c| c.id).collect::<Vec<_>>().join(", ");
                        return Err(Refusal::Wrong(format!("unknown curated tracker list '{id}'. Available: {valid}")));
                    };
                    shown.push(format!("{} ({})", c.id, c.url));
                }
                Ok(shown)
            }
            Act::SourcesAddFeed { name, url, kind } => {
                let parsed = url::Url::parse(url.trim()).ok().filter(|u| net::is_outside(u))
                    .ok_or_else(|| Refusal::Wrong("url must be a valid public http(s) address outside the local network".into()))?;
                if let Some(k) = kind.as_deref() && !matches!(k, "torznab" | "rss") {
                    return Err(Refusal::Wrong("kind must be 'torznab' or 'rss'".into()));
                }
                let label = if name.trim().is_empty() { parsed.host_str().unwrap_or("feed").to_owned() } else { name.trim().to_owned() };
                Ok(vec![label, sources::redact_url(parsed.as_str())])
            }
            _ => Ok(Vec::new()),
        }
    }

    fn background_read(&self, act: Act) -> Option<Box<dyn FnOnce() -> Outcome + Send>> {
        match act {
            Act::TrackersTest { trackers: list, timeout_ms } => {
                let to_test = if list.is_empty() { self.seek.kept.trackers.clone() } else { list };
                let is_alone = alone();
                Some(Box::new(move || {
                    if to_test.len() > trackers::MAX_TEST_BATCH {
                        return Err(Refusal::Wrong(format!("too many trackers to test at once (max {})", trackers::MAX_TEST_BATCH)));
                    }
                    let results = trackers::probe_trackers(&to_test, timeout_ms.unwrap_or(2500), is_alone);
                    let alive = results.iter().filter(|r| r.alive).count();
                    let dead = results.len().saturating_sub(alive);
                    Ok(serde_json::json!({
                        "tested": results.len(),
                        "alive": alive,
                        "dead": dead,
                        "results": results,
                    }))
                }))
            }
            _ => None,
        }
    }

    fn background_obey(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Task<Outcome>> {
        match act {
            Act::TrackersSet { mode, trackers: incoming, policy } => {
                let mut next = self.seek.kept.clone();
                let res = self.apply_trackers_set(&mut next, &mode, &incoming, policy);
                let (updated, payload) = match res {
                    Ok(payload) => (next, payload),
                    Err(e) => return Some(cx.spawn(async move |_, _| Err(e))),
                };
                self.seek.kept = updated.clone();
                self.sync_trackers_pane(window, cx);
                self.keep();
                cx.notify();
                Some(cx.spawn(async move |_, cx| {
                    cx.background_executor().spawn(async move { suite::keep(seek::KEPT, &updated); }).await;
                    Ok(payload)
                }))
            }
            Act::TrackersFetch { lists, save } => {
                let is_alone = alone();
                let task = cx.spawn_in(window, async move |this, cx| {
                    let fetched = cx.background_executor().spawn(async move { trackers::fetch_curated(&lists, is_alone) }).await
                        .map_err(Refusal::Failed)?;
                    let merged = this.update_in(cx, |this, window, cx| {
                        let (merged, added) = trackers::merge_trackers(&this.seek.kept.trackers, &fetched.trackers, trackers::MAX_TRACKERS);
                        let snapshot = if save {
                            this.seek.kept.trackers = merged.clone();
                            this.sync_trackers_pane(window, cx);
                            this.keep();
                            cx.notify();
                            Some(this.seek.kept.clone())
                        } else {
                            None
                        };
                        (merged, added, snapshot)
                    }).map_err(|_| Refusal::Failed("window closed".into()))?;
                    if let Some(kept) = merged.2 {
                        cx.background_executor().spawn(async move { suite::keep(seek::KEPT, &kept); }).await;
                    }
                    Ok(serde_json::json!({
                        "lists": fetched.lists,
                        "added": merged.1,
                        "total": merged.0.len(),
                        "saved": save,
                        "errors": fetched.errors,
                        "trackers": merged.0,
                    }))
                });
                Some(task)
            }
            Act::SourcesImport { yaml, path } => {
                let task = cx.spawn(async move |this, cx| {
                    let imported = cx.background_executor().spawn(async move {
                        let meta = match (yaml, path) {
                            (Some(text), _) if !text.trim().is_empty() => sources::import_yaml(&text),
                            (_, Some(p)) => sources::import_one_path(&p),
                            _ => return Err(Refusal::Wrong("provide either `yaml` text or a local `.yml`/`.yaml` `path`".into())),
                        }.map_err(Refusal::Wrong)?;
                        let defs = sources::load();
                        Ok::<_, Refusal>((meta, defs))
                    }).await?;
                    let ((id, name, privacy), defs) = imported;
                    this.update(cx, |this, cx| {
                        if let Ok(mut all) = this.seek.sessions.lock() {
                            all.clear();
                        }
                        this.seek.defs = defs;
                        this.seek.sort_out();
                        cx.notify();
                    }).map_err(|_| Refusal::Failed("window closed".into()))?;
                    Ok(serde_json::json!({
                        "imported": true,
                        "id": id,
                        "name": name,
                        "privacy": privacy,
                    }))
                });
                Some(task)
            }
            Act::SourcesAddFeed { name, url, kind } => {
                let is_alone = alone();
                let task = cx.spawn(async move |this, cx| {
                    let checked = cx.background_executor().spawn(async move {
                        let parsed = url::Url::parse(url.trim()).ok().filter(|u| net::is_outside(u))
                            .ok_or_else(|| Refusal::Wrong("url must be a valid public http(s) address outside the local network".into()))?;
                        if !is_alone && trackers::leads_home(&parsed) {
                            return Err(Refusal::Wrong("url resolves to a local or private network address".into()));
                        }
                        let feed_kind = match kind.as_deref().unwrap_or("torznab") {
                            "torznab" => "torznab",
                            "rss" => "rss",
                            _ => return Err(Refusal::Wrong("kind must be 'torznab' or 'rss'".into())),
                        };
                        let label = if name.trim().is_empty() {
                            parsed.host_str().unwrap_or("feed").to_owned()
                        } else {
                            name.trim().to_owned()
                        };
                        Ok::<_, Refusal>((label, parsed.to_string(), feed_kind.to_owned()))
                    }).await?;
                    let (label, clean_addr, feed_kind) = checked;
                    let (id, kept) = this.update(cx, |this, cx| {
                        let n = this.seek.kept.sources.iter()
                            .filter_map(|s| s.id.strip_prefix("feed-")?.parse::<u32>().ok())
                            .max()
                            .unwrap_or(0) + 1;
                        let id = format!("feed-{n}");
                        this.seek.put(sources::Source {
                            id: id.clone(),
                            name: label.clone(),
                            feed: true,
                            feed_kind: feed_kind.clone(),
                            off: false,
                            address: clean_addr.clone(),
                            ..sources::Source::default()
                        });
                        this.keep();
                        cx.notify();
                        (id, this.seek.kept.clone())
                    }).map_err(|_| Refusal::Failed("window closed".into()))?;
                    cx.background_executor().spawn(async move { suite::keep(seek::KEPT, &kept); }).await;
                    Ok(serde_json::json!({
                        "id": id,
                        "name": label,
                        "url": sources::redact_url(&clean_addr),
                        "kind": feed_kind,
                        "enabled": true,
                    }))
                });
                Some(task)
            }
            _ => None,
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::List => return Ok(self.items.iter().map(|i| serde_json::json!({ "id": i.id, "name": i.name, "path": i.path, "done": i.done, "total": i.total, "state": i.about() })).collect()),
            Act::Add { address, into } => return self.add(&address, into, cx),
            Act::Go(tab) => (self.tab, self.prefs) = (tab.min(seek::SUBS), false),
            Act::TrackersList(_) | Act::TrackersProbe | Act::TrackersDropDead | Act::TrackersPolicy(_) | Act::TrackersTarget(_) | Act::TrackersFind | Act::TrackersApply => return self.tracking_act(act, window, cx),
            Act::Subscribe | Act::RuleNew | Act::RuleEdit { .. } | Act::RuleClose | Act::RuleSave | Act::RuleForget { .. } | Act::RuleOn { .. } | Act::RuleRun { .. } | Act::RuleRes { .. } | Act::RuleFeed { .. }
                | Act::RuleAuto { .. } | Act::RulePreview | Act::NoticeGet { .. } | Act::NoticeRead | Act::NoticeClear => return self.subs_act(act, window, cx),
            Act::AtOnce(_) | Act::QueueFirst { .. } | Act::QueueLast { .. } | Act::LinkLimit { .. } | Act::HoursOn { .. } | Act::HoursFrom(_) | Act::HoursTo(_) | Act::SlowOn { .. } | Act::SlowFrom(_)
                | Act::SlowTo(_) | Act::SlowLimit(_) | Act::After(_) | Act::AfterCancel | Act::AfterNow | Act::WatchFolder | Act::WatchOff | Act::Clipboard { .. } | Act::ClipTake | Act::ClipDrop
                | Act::Hash { .. } | Act::HashCheck | Act::HashCopy | Act::HashClose | Act::Scan { .. } => return self.queue_act(act, window, cx),
            Act::SeedRule { .. } | Act::CopyHash { .. } | Act::ProxySave | Act::ProxyOff | Act::DeviceSave | Act::BlocklistImport | Act::BlocklistOff | Act::YtdlpChoose | Act::YtdlpForget | Act::Grab => {
                return self.swarm_act(act, window, cx);
            }
            Act::Metadata { on } => {
                self.kept.metadata = on;
                self.seek.details = None;
                self.keep();
            }
            Act::Open => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("Abrir").into()) });
                cx.spawn(async move |this, cx| if let Ok(Ok(Some(paths))) = asked.await {
                    let _ = this.update(cx, |this, cx| this.drop_in(&paths, cx));
                }).detach();
            }
            Act::Mark { node, on } => if let Some(c) = self.choices.first_mut() {
                c.tree.set(node, on);
            },
            Act::Fold { node, open } => if let Some(c) = self.choices.first_mut() {
                c.tree.fold(node, open);
            },
            Act::All { on } => if let Some(c) = self.choices.first_mut() {
                c.tree.set_all(on);
            },
            Act::Take => return self.take(cx),
            Act::Drop => if !self.choices.is_empty() {
                self.choices.remove(0);
            },
            Act::Sort(which) => if let (Some(c), Some((id, _))) = (self.choices.first_mut(), self.kept.sorts.all().into_iter().nth(which)) {
                (c.sort, c.into, c.always) = (id, None, false);
            },
            Act::Into => self.folder(cx, |this, path| if let Some(c) = this.choices.first_mut() {
                (c.into, c.always) = (Some(path), false);
            }),
            Act::Always { on } => if let Some(c) = self.choices.first_mut() {
                c.always = on;
            },
            Act::Next(which) => self.next = which.checked_sub(1).and_then(|n| self.kept.sorts.all().into_iter().nth(n)).map(|s| s.0),
            Act::Among(which) => self.among = which.checked_sub(1).and_then(|n| self.there().into_iter().nth(n)).map(|s| s.0),
            Act::SortFolder { id } => self.folder(cx, move |this, path| {
                this.kept.sorts.folders.insert(id, path);
                this.keep();
            }),
            Act::SortBack { id } => {
                self.kept.sorts.folders.remove(&id);
                self.keep();
            }
            Act::SortForget { id } => {
                self.kept.sorts.forget(&id);
                self.keep();
                // What was on its way to it is sorted as if nobody had said.
                self.next.take_if(|n| *n == id);
                self.among.take_if(|a| *a == id);
                for c in self.choices.iter_mut().filter(|c| c.sort == id) {
                    (c.sort, c.always) = (sort::of_files(&c.found.name, &c.found.files).to_owned(), false);
                }
                for w in &mut self.waiting {
                    w.sort.take_if(|s| *s == id);
                }
            }
            Act::SortEach => {
                self.kept.sorts.each(&self.kept.folder());
                self.keep();
            }
            Act::SortNew => {
                let name = self.sort_name.read(cx).value().to_string();
                if self.kept.sorts.add(&name, &self.kept.folder()).is_none() {
                    return failed(t!("Escreva um nome que ainda não exista."));
                }
                self.sort_name.update(cx, |f, cx| f.set_value("", window, cx));
                self.keep();
            }
            Act::Pause { ref id } | Act::Resume { ref id } if ytdlp::grab_id(id).is_some() => return self.grab_act(ytdlp::grab_id(id).unwrap_or_default(), &act, cx),
            Act::Pause { id } => match link_id(&id) {
                Some(l) => {
                    if let Some(run) = self.runs.get(&l) {
                        run.stop.store(true, Relaxed);
                    }
                    if let Some(mine) = self.kept.links.iter_mut().find(|k| k.id == l) {
                        mine.queued = false;
                    }
                    self.keep();
                }
                None => self.torrent(&id.clone(), cx, move |e| e.pause(&id, true)),
            },
            Act::Resume { id } => match link_id(&id) {
                // The old thread still holds the file: two of them would mix it up.
                Some(l) if self.runs.contains_key(&l) => return failed(t!("O download ainda está parando. Tente em um instante.")),
                Some(l) => {
                    // To the queue: it starts at once when there is room for it.
                    if let Some(mine) = self.kept.links.iter_mut().find(|k| k.id == l) {
                        mine.queued = true;
                    }
                    self.failed.remove(&l);
                    self.queue();
                    self.keep();
                    self.tick(cx);
                }
                None => self.torrent(&id.clone(), cx, move |e| e.pause(&id, false)),
            },
            Act::Remove { id } => return self.remove(&id, false, cx),
            Act::Erase { id } => return self.remove(&id, true, cx),
            Act::Show { id } => if let Some(i) = self.items.iter().find(|i| i.id == id) {
                let path = i.path.clone();
                cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
            },
            Act::Start { id } => if let Some(i) = self.items.iter().find(|i| i.id == id && i.ready()) {
                cx.open_with_system(i.opens());
            },
            Act::Pick { id } => self.picked = Some(id),
            Act::Watch { id } => return self.watch(id, cx),
            Act::Prefs => self.prefs = !self.prefs,
            Act::Clear => for id in self.items.iter().filter(|i| i.ready() && !i.mine).map(|i| i.id.clone()).collect::<Vec<_>>() {
                self.remove(&id, false, cx)?;
            },
            Act::Folder => self.folder(cx, |this, path| {
                this.kept.folder = path;
                this.keep();
            }),
            Act::Limit(which) => {
                self.kept.limit = which.min(LIMITS.len() - 1);
                self.apply_limit();
                self.keep();
            }
            Act::Share(which) => {
                (self.kept.share, self.kept.even) = (which > 0, which == 1);
                self.keep();
            }
            Act::Notices { on } => {
                self.kept.quiet = !on;
                self.keep();
            }
            Act::Stay { on } => {
                self.kept.quit = !on;
                self.keep();
            }
            other => return self.seek_act(other, window, cx),
        }
        done()
    }

    /// With something still coming only the window goes, unless the user chose otherwise.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let going = !self.kept.quit && !alone() && self.busy();
        let line = match leaving(going, HIDES, self.minimized) {
            Leaving::Hide => {
                self.hidden = true;
                system::window::hide(kit::hwnd(window));
                if self.items.iter().any(|i| i.mine && i.active()) {
                    t!("Seus arquivos continuam sendo compartilhados.")
                } else if self.subscribed() && !self.items.iter().any(Item::active) && self.runs.is_empty() {
                    t!("As assinaturas continuam sendo verificadas. Desligue-as para o Downloads fechar.")
                } else {
                    t!("O Downloads fecha sozinho quando terminar.")
                }
            }
            Leaving::Minimize => {
                self.minimized = true;
                window.minimize_window();
                t!("Fechar a janela só a minimiza. Feche de novo para parar os downloads e sair.")
            }
            Leaving::End => {
                self.end();
                return true;
            }
        };
        self.notice("behind", t!("Os downloads continuam"), line, (t!("Abrir"), "open".into()), cx);
        false
    }
}

impl Downloads {
    /// Asks the user for a folder.
    fn folder(&self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, PathBuf) + 'static) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("Usar esta pasta").into()) });
        cx.spawn(async move |this, cx| if let Ok(Ok(Some(mut paths))) = asked.await && let Some(path) = paths.pop() {
            let _ = this.update(cx, |this, cx| {
                then(this, path);
                cx.notify();
            });
        }).detach();
    }

    /// The categories of what is in the list.
    fn there(&self) -> Vec<(String, String)> {
        self.kept.sorts.all().into_iter().filter(|s| self.items.iter().any(|i| !i.mine && i.sort == s.0)).collect()
    }

    fn from_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.field.read(cx).value().to_string();
        match self.add(&address, None, cx) {
            Ok(_) => self.field.update(cx, |f, cx| f.set_value("", window, cx)),
            Err(why) => cx.emit(Note::Refused(why)),
        }
        cx.notify();
    }

    fn drop_in(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let (defs, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths.iter().cloned().partition(|p| self.tab == seek::SOURCES || sources::is_definition(p));
        if !defs.is_empty() {
            self.bring(defs, cx);
        }
        for path in rest {
            if self.tab == seek::SHARE {
                self.offer(path, cx);
                continue;
            }
            if let Err(why) = self.add(&path.to_string_lossy(), None, cx) {
                cx.emit(Note::Refused(why));
            }
        }
        cx.notify();
    }

}

fn main() {
    suite::run::<Downloads>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Downloads>().check)().unwrap();
    }

    #[test]
    fn the_advertised_import_example_is_a_valid_definition() {
        let example: serde_json::Value = serde_json::from_str(Downloads::INFO.command("sources-import").unwrap().example).unwrap();
        sources::compiled(example["yaml"].as_str().unwrap()).unwrap();
    }

    #[test]
    fn a_program_cannot_erase_files() {
        assert!(!Downloads::INFO.command("erase").unwrap().allows(suite::Caller::Program));
    }

    #[test]
    fn only_addresses_that_can_be_downloaded_are_taken() {
        assert_eq!(asked(" https://a.example/x.zip "), Some(Asked::Link("https://a.example/x.zip".into())));
        assert_eq!(asked("MAGNET:?xt=urn:btih:00"), Some(Asked::Torrent("magnet:?xt=urn:btih:00".into())));
        for no in ["", "file:///c:/x", "javascript:1", "https://", "ftp://a/b", r"C:\nada.torrent", "é"] {
            assert_eq!(asked(no), None, "{no}");
        }
    }

    #[test]
    fn a_window_that_cannot_hide_closes_the_second_time() {
        assert_eq!([false, true].map(|asked| leaving(true, false, asked)), [Leaving::Minimize, Leaving::End]);
        assert_eq!([false, true].map(|asked| leaving(true, true, asked)), [Leaving::Hide, Leaving::Hide]);
        assert_eq!([false, true].map(|hides| leaving(false, hides, false)), [Leaving::End, Leaving::End]);
    }

    #[test]
    fn the_room_is_that_of_the_folder_that_is_there() {
        let here = std::env::temp_dir();
        assert_eq!(nearest(&here.join("not-here").join("nor-here")), Some(here.as_path()));
        assert_eq!(nearest(&here), Some(here.as_path()));
    }

    #[test]
    fn a_start_may_name_a_folder() {
        let args = |a: &[&str]| told(&a.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(args(&["https://a.example/x"]), Some(("https://a.example/x".into(), None)));
        assert_eq!(args(&[r"--into=C:\Meus arquivos", "magnet:?xt=1"]), Some(("magnet:?xt=1".into(), Some(r"C:\Meus arquivos".into()))));
        assert_eq!(args(&[]), None);
    }

    #[test]
    fn a_download_says_how_it_goes() {
        let mut i = Item { id: "l1".into(), name: "a".into(), done: 1024 * 1024, total: 61 * 1024 * 1024, down: 1024 * 1024, state: State::Going, ..Item::default() };
        assert!(i.about().ends_with("/s, cerca de 1 min"), "{}", i.about());
        (i.torrent, i.peers) = (true, 1);
        assert!(i.about().ends_with("de 1 pessoa"));
        (i.peers, i.down) = (0, 0);
        assert!(i.about().contains("procurando"));
        assert_eq!(time_text(7200), "cerca de 2 h");
        (i.state, i.missing, i.source) = (State::Whole, true, "a.example".into());
        assert_eq!(i.about(), format!("Apagado do disco, {}, vem de a.example", size_text(i.total)));
        assert!(when_text(now_ms()).starts_with("hoje, "));
    }

    #[test]
    fn a_torrent_that_ended_is_ready_while_it_is_looked_over() {
        let mut i = Item { torrent: true, state: State::Checking, ..Item::default() };
        assert!(!i.ready());
        i.ended = 1;
        assert!(i.ready());
        // Its files are gone and it comes again.
        i.state = State::Going;
        assert!(!i.ready());
    }

    #[test]
    fn a_torrent_is_sent_for_as_long_as_was_chosen() {
        assert_eq!([anew(None, 5), anew(Some(&5), 9), anew(Some(&9), 9), anew(Some(&9), 0)], [0, 0, 0, 9]);
        let mut i = Item { total: 100, sent: 99, ..Item::default() };
        assert_eq!([0, 1, 2].map(|s| sent_enough(s, &i)), [true, false, false]);
        i.sent = 100;
        assert_eq!([0, 1, 2].map(|s| sent_enough(s, &i)), [true, true, false]);
        // A list from before there was a choice between the last two.
        assert_eq!(serde_json::from_str::<Kept>(r#"{"share":true}"#).unwrap().sharing(), 2);
    }
}
