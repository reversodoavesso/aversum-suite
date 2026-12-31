//! Type to find an app, a setting, a file or the web, to run a command or to turn the computer off.

use crate::{Kind, bar, bar::TheBar, close_panel, close_when_left, toggle_panel, win};
use gpui::{
    App, AppContext, ClipboardItem, Context, Entity, Focusable, Global, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render,
    RenderImage, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window, div, img, px,
};
use kit::{
    Badge, Button, ContextMenu, Icon, IconName, InputEvent, InputState, ListRow, MenuItem, Palette, Segmented, Tone,
    divider, empty_state, h_flex, key_hint, search_field, text_field,
    tokens::{icon, radius, space, typography},
    v_flex,
};
use rf_win::{
    apps::App as Installed,
    dock::{
        model::IconSource,
        power::{self, Action},
        startapps,
        startpins::{self, PinFile},
    },
    nameindex,
    runcmd, settingscat,
};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const WIDTH: f32 = 620.;
const HEIGHT: f32 = 460.;
const APPS: usize = 40;
const FILES: usize = 8;
const SETTINGS: usize = 5;
const PAGES: usize = 3;
const ICON: f32 = 24.;
const PAUSE: Duration = Duration::from_millis(140);
const MAX_TIMER_SECS: u64 = 24 * 60 * 60;

struct Known {
    app: Installed,
    folded: String,
}

/// A page of Windows' settings, or one thing on it.
struct Setting {
    folded: String,
    words: Vec<String>,
    entry: settingscat::Entry,
}

/// Kept between openings, so that the launcher is ready at once.
#[derive(Default)]
struct Catalog {
    apps: Arc<Vec<Known>>,
    settings: Arc<Vec<Setting>>,
    icons: HashMap<String, Option<Arc<RenderImage>>>,
    /// How often each app was started from here.
    used: HashMap<String, u32>,
    /// Start grid pinned apps and folders (`start-pins.json`).
    start_pins: PinFile,
    /// Background non-elevated whole-disk filename indexes (one per fixed drive).
    name_indexes: Arc<RwLock<Vec<nameindex::Index>>>,
    index_started: bool,
    loaded: bool,
}

impl Global for Catalog {}

/// Under this name is kept how often each app was started.
const USED: &str = "launcher";

fn start_pins_file() -> PathBuf {
    apps::data_dir().join(startpins::FILE)
}

fn load_start_pins(installed: &[Installed]) -> PinFile {
    let path = start_pins_file();
    let mut pins = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| PinFile::parse(&s))
        .unwrap_or_default();
    if !pins.seeded && !installed.is_empty() {
        let taskbar = rf_win::dock::pins::read_pins();
        pins.pins = startpins::seed(&taskbar, installed);
        pins.seeded = true;
        save_start_pins(&pins);
    }
    pins
}

fn save_start_pins(pins: &PinFile) {
    if let Err(e) = apps::write_whole(&start_pins_file(), &pins.to_json()) {
        eprintln!("start pins were not saved: {e}");
    }
}

fn cache_path_for_drive(letter: char) -> PathBuf {
    apps::data_dir().join(format!("nameindex-{}.bin", letter.to_ascii_uppercase()))
}

/// Non-elevated background loader/builder for whole-disk filename indexes.
fn start_name_index(store: Arc<RwLock<Vec<nameindex::Index>>>) {
    let _ = std::thread::Builder::new().name("launcher-index".into()).spawn(move || {
        let cancel = AtomicBool::new(false);
        let drives: Vec<_> = rf_win::drives::list_drives()
            .into_iter()
            .filter(|d| !d.external && !rf_win::drives::is_removable(&d.root))
            .collect();
        let mut built = Vec::new();
        for drive in drives {
            let cache = cache_path_for_drive(drive.letter);
            let idx = match nameindex::Index::load(&cache) {
                Ok(mut loaded) => {
                    if loaded.catch_up(&cancel).is_ok() {
                        let _ = loaded.save(&cache);
                    }
                    loaded
                }
                Err(_) => {
                    let fresh = nameindex::Index::build(&drive.root, &cancel);
                    let _ = fresh.save(&cache);
                    fresh
                }
            };
            built.push(idx);
        }
        if let Ok(mut guard) = store.write() {
            *guard = built;
        }
    });
}

/// Read the installed apps in the background. Called at the start and at each opening.
pub fn load(cx: &mut App) {
    if !cx.has_global::<Catalog>() {
        cx.set_global(Catalog { used: suite::kept(USED), ..Default::default() });
    }
    if !crate::apart() && !cx.global::<Catalog>().index_started {
        let store = cx.global::<Catalog>().name_indexes.clone();
        cx.global_mut::<Catalog>().index_started = true;
        start_name_index(store);
    }
    cx.spawn(async move |cx| {
        let (list, pins) = cx
            .background_spawn(async {
                let list = rf_win::apps::list();
                let pins = list.as_ref().ok().map(|apps| load_start_pins(apps)).unwrap_or_default();
                (list, pins)
            })
            .await;
        cx.update(|cx| {
            let catalog = cx.global_mut::<Catalog>();
            match list {
                Ok(list) => {
                    catalog.apps = Arc::new(list.into_iter().map(|app| Known { folded: apps::fold(&app.name), app }).collect());
                    catalog.start_pins = pins;
                    catalog.loaded = true;
                }
                Err(e) => eprintln!("apps were not listed: {e:#}"),
            }
        });
    })
    .detach();
    // Windows' own list of its settings takes seconds to read the first time, on a thread of its own. Asked for now, it is there later.
    settingscat::get_or_start(&apps::data_dir());
}

/// A tile in the Start grid: either a single pinned app or a folder grouping several pinned apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartTile {
    App { name: String, id: String },
    Folder { name: String, apps: Vec<(String, String)> },
}

/// Groups resolved `startpins::PinFile` entries into standalone app tiles and folder tiles.
pub fn group_start_pins(pins: &PinFile, installed: &[Installed]) -> Vec<StartTile> {
    let mut out = Vec::new();
    let mut folder_slots: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, pin) in pins.resolve(installed) {
        let app = &installed[idx];
        match pin.folder.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(folder_name) => {
                if let Some(&slot) = folder_slots.get(folder_name) {
                    if let Some(StartTile::Folder { apps, .. }) = out.get_mut(slot) {
                        apps.push((app.name.clone(), app.id.clone()));
                    }
                } else {
                    let slot = out.len();
                    folder_slots.insert(folder_name.to_string(), slot);
                    out.push(StartTile::Folder {
                        name: folder_name.to_string(),
                        apps: vec![(app.name.clone(), app.id.clone())],
                    });
                }
            }
            None => out.push(StartTile::App { name: app.name.clone(), id: app.id.clone() }),
        }
    }
    out
}

/// Parses natural launcher timer queries such as `timer 10`, `timer 90s`, `timer 1h 30m`,
/// `timer 1:30`, `temporizador 5m`. Rejects 0s and durations > 24h.
pub fn parse_timer(query: &str) -> Option<Duration> {
    let trimmed = query.trim();
    let folded = apps::fold(trimmed);
    let rest = folded
        .strip_prefix("temporizador ")
        .or_else(|| folded.strip_prefix("timer "))
        .or_else(|| folded.strip_prefix("alarme "))?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    // `mm:ss` or `hh:mm:ss`
    if rest.contains(':') && !rest.contains(' ') {
        let parts: Result<Vec<u64>, _> = rest.split(':').map(|p| p.parse::<u64>()).collect();
        let parts = parts.ok()?;
        let secs = match parts.as_slice() {
            [m, s] if *s < 60 => m.checked_mul(60)?.checked_add(*s)?,
            [h, m, s] if *m < 60 && *s < 60 => h.checked_mul(3600)?.checked_add(m.checked_mul(60)?)?.checked_add(*s)?,
            _ => return None,
        };
        return (secs > 0 && secs <= MAX_TIMER_SECS).then(|| Duration::from_secs(secs));
    }
    // Plain number means minutes (`timer 10` -> 10m).
    if let Ok(minutes) = rest.parse::<u64>() {
        let secs = minutes.checked_mul(60)?;
        return (secs > 0 && secs <= MAX_TIMER_SECS).then(|| Duration::from_secs(secs));
    }
    // Unit tokens: `1h 30m`, `2m30s`, `90s`, `15min`, `2h`.
    let mut total: u64 = 0;
    let mut saw_any = false;
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        let val: u64 = chars[start..i].iter().collect::<String>().parse().ok()?;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let ustart = i;
        while i < chars.len() && chars[i].is_ascii_alphabetic() {
            i += 1;
        }
        let unit: String = chars[ustart..i].iter().collect();
        let mul = match unit.as_str() {
            "" | "m" | "min" | "mins" | "minuto" | "minutos" | "minute" | "minutes" => 60,
            "s" | "sec" | "secs" | "seg" | "segundo" | "segundos" | "second" | "seconds" => 1,
            "h" | "hr" | "hrs" | "hora" | "horas" | "hour" | "hours" => 3600,
            _ => return None,
        };
        total = total.checked_add(val.checked_mul(mul)?)?;
        saw_any = true;
    }
    (saw_any && total > 0 && total <= MAX_TIMER_SECS).then(|| Duration::from_secs(total))
}

fn format_timer_duration(d: Duration) -> String {
    let total = d.as_secs();
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h} h"));
    }
    if m > 0 {
        parts.push(format!("{m} min"));
    }
    if s > 0 {
        parts.push(format!("{s} s"));
    }
    parts.join(" ")
}

/// Searches pre-built `nameindex::Index` instances first without touching the disk or requesting elevation.
fn search_indexes(indexes: &[nameindex::Index], query: &str, max: usize, stop: &AtomicBool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for idx in indexes {
        if stop.load(Ordering::Relaxed) || out.len() >= max {
            break;
        }
        if let Some(hits) = idx.search(query, None, false, max * 8) {
            for p in hits {
                if !out.contains(&p) {
                    out.push(p);
                }
                if out.len() >= max * 2 {
                    break;
                }
            }
        }
    }
    out
}

/// Best match first, then the most used, then by name. Returns places in `apps`, each with how well it matches.
fn rank(apps: &[Known], query: &str, used: &HashMap<String, u32>) -> Vec<(u32, usize)> {
    let query = apps::fold(query.trim());
    let mut found: Vec<_> = apps
        .iter()
        .enumerate()
        .filter_map(|(i, k)| Some((apps::score(&k.folded, &query)?, used.get(&k.app.id).copied().unwrap_or(0), i)))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(apps[a.2].folded.cmp(&apps[b.2].folded)));
    // Where one of ours does what a program of Windows with the same name does, ours goes first.
    for at in 0..found.len() {
        let i = found[at].2;
        if is_ours(&apps[i].app)
            && let Some(twin) = found[..at].iter().position(|f| apps[f.2].folded == apps[i].folded)
        {
            found.swap(at, twin);
        }
    }
    found.into_iter().take(APPS).map(|(s, _, i)| (s, i)).collect()
}

/// The installed suite's folder has its name.
fn is_ours(app: &Installed) -> bool {
    app.id.to_lowercase().contains(&format!(r"\{}\", apps::SUITE.to_lowercase()))
}

/// The settings that answer `query`. A search word counts less than the name: Windows gives a page dozens of them.
fn settings_for(settings: &[Setting], query: &str) -> Vec<(u32, usize)> {
    let query = apps::fold(query.trim());
    if query.chars().count() < 2 {
        return Vec::new();
    }
    let mut found: Vec<_> = settings
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let name = apps::score(&s.folded, &query);
            Some((name.or_else(|| s.words.iter().any(|w| w.starts_with(&query)).then_some(20))?, i))
        })
        .collect();
    // A whole page before one thing on a page, and a short name before a long one.
    let order = |i: usize| (!settings[i].entry.place.is_empty(), settings[i].folded.len());
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| order(a.1).cmp(&order(b.1))));
    found.truncate(SETTINGS);
    found
}

/// The pages of our settings that answer `query`. The best one goes before any of Windows' settings, whose best has `theirs`.
fn pages_for(query: &str, theirs: u32) -> Vec<(u32, usize)> {
    let mut found = apps::pages::find(&apps::fold(query));
    found.truncate(PAGES);
    if let Some(best) = found.first_mut() {
        best.0 = best.0.max(theirs);
    }
    found
}

/// What the computer does by a word, with the other words that find it.
const ACTIONS: [(Action, &str, &str, IconName); 6] = [
    (Action::Lock, m!("Bloquear"), m!("travar lock"), IconName::Lock),
    (Action::Sleep, m!("Suspender"), m!("dormir sleep"), IconName::Moon),
    (Action::Hibernate, m!("Hibernar"), "hibernate", IconName::CloudMoon),
    (Action::SignOut, m!("Sair da conta"), m!("logoff encerrar sessao sign out"), IconName::LogOut),
    (Action::Restart, m!("Reiniciar"), m!("restart reboot"), IconName::RotateCw),
    (Action::Shutdown, m!("Desligar"), m!("shutdown encerrar"), IconName::Power),
];

fn actions_for(query: &str, hibernate: bool) -> Vec<(u32, usize)> {
    let query = apps::fold(query.trim());
    if query.chars().count() < 3 {
        return Vec::new();
    }
    let find = |(i, a): (usize, &(Action, &'static str, &'static str, IconName))| {
        let by_word = || [a.2, lang::say(a.2)].iter().any(|all| all.split(' ').any(|w| apps::fold(w).starts_with(&query))).then_some(60);
        Some((apps::score(&apps::fold(lang::say(a.1)), &query).filter(|s| *s >= 60).or_else(by_word)?, i))
    };
    ACTIONS.iter().enumerate().filter(|(_, a)| hibernate || a.0 != Action::Hibernate).filter_map(find).collect()
}

/// These end what is open, so they are asked for twice.
fn asks(action: Action) -> bool {
    matches!(action, Action::SignOut | Action::Restart | Action::Shutdown)
}

#[derive(Clone)]
enum Entry {
    App { name: SharedString, id: String },
    /// A page of our settings.
    Page(usize),
    Setting(usize),
    Power(usize),
    /// A program with what was typed after it.
    Run(runcmd::Found),
    File(PathBuf),
    Web(String),
    /// The answer to a sum, copied when chosen.
    Sum(String),
    /// A countdown timer started in the shared clock book (`apps::ring`).
    Timer(Duration),
}

pub struct Launcher {
    field: Entity<InputState>,
    entries: Vec<Entry>,
    files: Vec<PathBuf>,
    run: Option<runcmd::Found>,
    command: Option<Task<()>>,
    /// What waits for a second press, and since when.
    asking: Option<(Action, Instant)>,
    hibernate: bool,
    /// Our settings app is installed.
    ours: bool,
    /// Set to open the menu of the chosen result.
    menu: Rc<Cell<bool>>,
    /// 0 = Pinned Start grid, 1 = All apps / search list. Only shown when the search field is empty.
    view_tab: usize,
    /// Currently open Start folder name when browsing inside a grouped folder tile.
    open_folder: Option<String>,
    chosen: usize,
    scroll: ScrollHandle,
    search: Option<(Task<()>, Arc<AtomicBool>)>,
    _subs: [Subscription; 2],
}

pub fn toggle(cx: &mut App) {
    toggle_panel(Kind::Launcher, crate::edge::middle(), WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Launcher::new(window, cx)));
}

impl Drop for Launcher {
    fn drop(&mut self) {
        if let Some((_, stop)) = &self.search {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Launcher {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let field = text_field(t!("Buscar apps, configurações, arquivos e na web"), window, cx);
        field.update(cx, |f, cx| f.focus(window, cx));
        let typed = cx.subscribe(&field, |this: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.chosen = 0;
                this.files.clear();
                this.asking = None;
                this.look_for_command(cx);
                this.look_for_files(cx);
                this.fill(cx);
                this.scroll.scroll_to_item(0);
            }
            InputEvent::PressEnter { .. } => this.start(this.chosen, false, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        });
        // The list may still be loading when the launcher opens for the first time.
        let listed = cx.observe_global::<Catalog>(|this, cx| this.fill(cx));
        load(cx);
        let mut this = Self {
            field, entries: Vec::new(), files: Vec::new(), run: None, command: None, asking: None,
            hibernate: power::hibernate_offered(), ours: crate::our_settings().is_some(), menu: Rc::default(),
            view_tab: 0, open_folder: None, chosen: 0, scroll: ScrollHandle::new(), search: None,
            _subs: [typed, listed],
        };
        this.fill(cx);
        this
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        let query = self.field.read(cx).value();
        if cx.global::<Catalog>().settings.is_empty()
            && let Some(read) = settingscat::get_or_start(&apps::data_dir())
        {
            let settings = read.iter().map(|e| Setting {
                folded: apps::fold(&e.name),
                words: e.keywords.split(';').map(|w| apps::fold(w.trim())).filter(|w| !w.is_empty()).collect(),
                entry: e.clone(),
            });
            let settings = Arc::new(settings.collect::<Vec<_>>());
            // An empty list stays unread, and telling the observers of it would come back here for ever.
            if !settings.is_empty() {
                cx.global_mut::<Catalog>().settings = settings;
            }
        }
        let catalog = cx.global::<Catalog>();
        let (apps, settings) = (catalog.apps.clone(), catalog.settings.clone());
        let found = rank(&apps, &query, &catalog.used);
        let missing: Vec<String> =
            found.iter().map(|&(_, i)| apps[i].app.id.clone()).filter(|id| !catalog.icons.contains_key(id)).collect();
        let settings = settings_for(&settings, &query);
        let pages = if self.ours { pages_for(&query, settings.first().map_or(0, |s| s.0)) } else { Vec::new() };
        // Equal matches stay in this order: apps, what the computer does, our settings, those of Windows.
        let mut entries: Vec<(u32, Entry)> = found
            .iter()
            .map(|&(s, i)| (s, Entry::App { name: apps[i].app.name.clone().into(), id: apps[i].app.id.clone() }))
            .chain(actions_for(&query, self.hibernate).into_iter().map(|(s, i)| (s, Entry::Power(i))))
            .chain(pages.into_iter().map(|(s, i)| (s, Entry::Page(i))))
            .chain(settings.into_iter().map(|(s, i)| (s, Entry::Setting(i))))
            .collect();
        entries.sort_by(|a, b| b.0.cmp(&a.0));
        let best = entries.first().map_or(0, |e| e.0);
        self.entries = entries.into_iter().map(|(_, e)| e).chain(self.files.iter().cloned().map(Entry::File)).collect();
        if let Some(run) = self.run.clone() {
            // A word that names an app well means the app. With words after it, or a path, it is a command.
            let at = if best >= 80 { self.entries.len() } else { 0 };
            self.entries.insert(at, Entry::Run(run));
        }
        if let Some(answer) = apps::calc::quick(&query) {
            self.entries.insert(0, Entry::Sum(answer));
        }
        if let Some(duration) = parse_timer(&query) {
            self.entries.insert(0, Entry::Timer(duration));
        }
        if !query.trim().is_empty() {
            self.entries.push(Entry::Web(query.trim().to_string()));
        }
        self.chosen = self.chosen.min(self.entries.len().saturating_sub(1));
        if !missing.is_empty() {
            self.load_icons(missing, cx);
        }
        cx.notify();
    }

    fn load_icons(&self, ids: Vec<String>, cx: &mut Context<Self>) {
        // Written without telling observers: this view redraws itself below.
        cx.spawn(async move |this, cx| {
            let scale = win::screen().map_or(1., |s| s.scale);
            for id in ids {
                let source = IconSource::Shell(rf_win::apps::parsing_of(&id));
                let wanted = this.update(cx, |this, _| this.entries.iter().any(|e| matches!(e, Entry::App { id: i, .. } if *i == id)));
                match wanted {
                    Err(_) => return,
                    Ok(false) => continue,
                    Ok(true) => {}
                }
                let icon = cx.background_spawn(async move { bar::load_icon(&[source], ICON, scale) }).await;
                let shown = this.update(cx, |this, cx| {
                    this.keep_icon(id, icon.and_then(bar::to_image), cx);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn keep_icon(&self, id: String, icon: Option<Arc<RenderImage>>, cx: &mut App) {
        // A global that is mutated tells its observers, and `fill` is one. The icon is then known, so it ends there.
        cx.global_mut::<Catalog>().icons.insert(id, icon);
    }

    /// Search whole-disk `nameindex` caches first, falling back to Windows Search once the user stops typing.
    fn look_for_files(&mut self, cx: &mut Context<Self>) {
        if let Some((_, stop)) = self.search.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let query = self.field.read(cx).value().trim().to_string();
        let Some(home) = dirs::home_dir().filter(|_| query.chars().count() >= 3) else { return };
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let indexes = cx.global::<Catalog>().name_indexes.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let files = cx
                .background_spawn(async move {
                    let mut files = Vec::new();
                    if let Ok(guard) = indexes.read() && !guard.is_empty() {
                        files = search_indexes(&guard, &query, FILES, &stopped);
                    }
                    if files.len() < FILES && !stopped.load(Ordering::Relaxed) {
                        // Fails when Windows' index is off. Apps, nameindex and the web are still there.
                        let mut ws = Vec::new();
                        let _ = rf_win::wsearch::search(&home, &query, FILES * 12, &|| stopped.load(Ordering::Relaxed), &mut |hits| {
                            ws.extend(hits.into_iter().map(|h| h.path));
                        });
                        ws.retain(|p: &PathBuf| p.strip_prefix(&home).is_ok_and(is_the_users));
                        for p in ws {
                            if !files.contains(&p) {
                                files.push(p);
                            }
                        }
                    }
                    files.sort_by_key(|p| !p.strip_prefix(&home).is_ok_and(is_the_users));
                    files.truncate(FILES);
                    files
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.files = files;
                this.fill(cx);
            });
        });
        self.search = Some((task, stop));
    }

    /// Find the program a command names. The disk is asked, so it is known a moment later.
    fn look_for_command(&mut self, cx: &mut Context<Self>) {
        self.run = None;
        let query = self.field.read(cx).value().trim().to_string();
        if query.chars().count() < 2 {
            self.command = None;
            return;
        }
        self.command = Some(cx.spawn(async move |this, cx| {
            let home = dirs::home_dir().unwrap_or_default();
            let run = cx.background_spawn(async move { runcmd::find(&rf_core::addrcmd::split_command(&query), &home) }).await;
            let _ = this.update(cx, |this, cx| {
                if run.is_some() {
                    this.run = run;
                    this.fill(cx);
                }
            });
        }));
    }

    fn start(&mut self, i: usize, admin: bool, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(i).cloned() else { return };
        match entry {
            Entry::App { id, name } => {
                let catalog = cx.global_mut::<Catalog>();
                *catalog.used.entry(id.clone()).or_default() += 1;
                let used = catalog.used.clone();
                in_background(cx, move || {
                    suite::keep(USED, &used);
                    let app = Installed { name: name.to_string(), id };
                    if admin { startapps::launch_as_admin(&app) } else { rf_win::apps::launch(&app) }
                });
            }
            Entry::Page(i) => return crate::open_settings(apps::pages::PAGES[i].id, cx),
            Entry::Setting(i) => {
                let Some(launch) = cx.global::<Catalog>().settings.get(i).map(|s| s.entry.launch.clone()) else { return };
                in_background(cx, move || settingscat::open(&launch));
            }
            Entry::Power(at) => {
                let action = ACTIONS[at].0;
                if asks(action) {
                    match self.asking {
                        // Two quick presses are one press that slipped.
                        Some((a, since)) if a == action => if !power::yes_counts(since.elapsed().as_millis() as u64) { return },
                        _ => {
                            self.asking = Some((action, Instant::now()));
                            self.chosen = i;
                            return cx.notify();
                        }
                    }
                }
                in_background(cx, move || power::perform(action));
            }
            Entry::Run(found) => in_background(cx, move || {
                if admin {
                    return startapps::launch_file_as_admin(&found.exe);
                }
                match runcmd::start(&found, &dirs::home_dir().unwrap_or_default()) {
                    runcmd::Started::Failed(e) => anyhow::bail!(e),
                    _ => Ok(()),
                }
            }),
            Entry::File(path) => in_background(cx, move || {
                win::open_path(&path);
                Ok(())
            }),
            Entry::Sum(answer) => cx.write_to_clipboard(ClipboardItem::new_string(answer)),
            Entry::Timer(duration) => in_background(cx, move || {
                apps::ring::start_timer(duration)?;
                Ok(())
            }),
            Entry::Web(query) => cx.open_url(&search_url(&query)),
        }
        close_panel(cx);
    }

    fn toggle_start_pin(&mut self, app: Installed, cx: &mut Context<Self>) {
        let pins = {
            let cat = cx.global_mut::<Catalog>();
            if cat.start_pins.is_pinned(&app.id) {
                cat.start_pins.unpin(&app.id);
            } else {
                cat.start_pins.pin(&app);
            }
            cat.start_pins.clone()
        };
        cx.background_spawn(async move { save_start_pins(&pins) }).detach();
        cx.notify();
    }

    fn set_pin_folder(&mut self, id: String, folder: Option<String>, cx: &mut Context<Self>) {
        let pins = {
            let cat = cx.global_mut::<Catalog>();
            if let Some(pin) = cat.start_pins.pins.iter_mut().find(|p| startpins::same_id(&p.id, &id)) {
                pin.folder = folder;
            }
            cat.start_pins.clone()
        };
        cx.background_spawn(async move { save_start_pins(&pins) }).detach();
        cx.notify();
    }

    fn start_app_by_id(&mut self, name: String, id: String, cx: &mut Context<Self>) {
        let catalog = cx.global_mut::<Catalog>();
        *catalog.used.entry(id.clone()).or_default() += 1;
        let used = catalog.used.clone();
        in_background(cx, move || {
            suite::keep(USED, &used);
            rf_win::apps::launch(&Installed { name, id })
        });
        close_panel(cx);
    }

    /// What a right click on a result offers.
    fn choices(&self, i: usize, entry: &Entry, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let open = |label: &'static str, admin: bool, icon, cx: &mut Context<Self>| {
            MenuItem::new(label).icon(icon).on_click(cx.listener(move |this, _, _, cx| this.start(i, admin, cx)))
        };
        let reveal = |look: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>| {
            let look: Arc<dyn Fn() -> Option<PathBuf> + Send + Sync> = look.into();
            MenuItem::new(t!("Abrir o local do arquivo")).icon(IconName::FolderOpen).on_click(move |_, _, cx| {
                close_panel(cx);
                let look = look.clone();
                in_background(cx, move || {
                    win::reveal(&look().ok_or_else(|| anyhow::anyhow!("it is not a file"))?);
                    Ok(())
                });
            })
        };
        match entry {
            Entry::App { name, id } => {
                let app = Installed { name: name.to_string(), id: id.clone() };
                let mut items = vec![
                    open(t!("Abrir"), false, IconName::Play, cx).keys("Enter"),
                    open(t!("Executar como administrador"), true, IconName::ShieldCheck, cx).keys("Ctrl+Shift+Enter"),
                    MenuItem::separator(),
                ];
                if let Some(bar) = cx.global::<TheBar>().0.upgrade() {
                    let pinned = bar.read(cx).has_pin(&app);
                    let (label, icon) = if pinned { (t!("Desafixar do dock"), IconName::PinOff) } else { (t!("Fixar no dock"), IconName::Pin) };
                    let app = app.clone();
                    items.push(MenuItem::new(label).icon(icon).on_click(move |_, _, cx| {
                        close_panel(cx);
                        bar.update(cx, |bar, cx| bar.pin_app(app.clone(), !pinned, cx));
                    }));
                }
                let start_pinned = cx.global::<Catalog>().start_pins.is_pinned(&id);
                let start_app = app.clone();
                let (s_label, s_icon) = if start_pinned { (t!("Desafixar do Início"), IconName::PinOff) } else { (t!("Fixar no Início"), IconName::LayoutGrid) };
                items.push(MenuItem::new(s_label).icon(s_icon).on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_start_pin(start_app.clone(), cx);
                })));
                // An app of the store has an id like family!app, and no file to show.
                if !id.contains('!') {
                    items.push(reveal(Box::new(move || startapps::location(&app))));
                }
                items
            }
            Entry::File(path) => {
                let (here, text) = (path.clone(), path.display().to_string());
                vec![
                    open(t!("Abrir"), false, IconName::Play, cx).keys("Enter"),
                    reveal(Box::new(move || Some(here.clone()))),
                    MenuItem::new(t!("Copiar o caminho")).icon(IconName::Copy).on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        close_panel(cx);
                    }),
                ]
            }
            Entry::Run(_) => vec![
                open(t!("Executar"), false, IconName::Play, cx).keys("Enter"),
                open(t!("Executar como administrador"), true, IconName::ShieldCheck, cx).keys("Ctrl+Shift+Enter"),
            ],
            _ => Vec::new(),
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // An open menu has the keyboard then, and its own arrows.
        if !self.field.focus_handle(cx).is_focused(window) {
            return;
        }
        let last = self.entries.len().saturating_sub(1);
        let m = e.keystroke.modifiers;
        if e.keystroke.key == "enter" && m.control && m.shift {
            cx.stop_propagation();
            let able = matches!(self.entries.get(self.chosen), Some(Entry::App { .. } | Entry::Run(_)));
            return if able { self.start(self.chosen, true, cx) };
        }
        if e.keystroke.key == "menu" || (e.keystroke.key == "f10" && m.shift) {
            cx.stop_propagation();
            self.menu.set(true);
            return cx.notify();
        }
        self.chosen = match e.keystroke.key.as_str() {
            "escape" => return close_panel(cx),
            "down" => if self.chosen >= last { 0 } else { self.chosen + 1 },
            "up" => if self.chosen == 0 { last } else { self.chosen - 1 },
            "pagedown" => (self.chosen + 8).min(last),
            "pageup" => self.chosen.saturating_sub(8),
            _ => return,
        };
        self.asking = None;
        self.scroll.scroll_to_item(self.chosen);
        cx.stop_propagation();
        cx.notify();
    }
}

/// Whether a file found under the home folder is the user's own, not a program's. Hidden folders and build output
/// hold thousands of files nobody looks for by name.
fn is_the_users(path: &std::path::Path) -> bool {
    !path.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        name.starts_with('.') || matches!(&*name, "AppData" | "node_modules" | "target" | "__pycache__")
    })
}

/// Windows can take its time to start something. The launcher does not wait for it.
fn in_background(cx: &App, job: impl FnOnce() -> anyhow::Result<()> + Send + 'static) {
    cx.background_spawn(async move {
        if let Err(e) = job() {
            eprintln!("did not start: {e:#}");
        }
    })
    .detach();
}

/// Everything but letters and digits is escaped, byte by byte.
fn search_url(query: &str) -> String {
    let mut url = String::from("https://www.google.com/search?q=");
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() { url.push(b as char) } else { url.push_str(&format!("%{b:02X}")) }
    }
    url
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let settings = cx.global::<Catalog>().settings.clone();
        // Only those in the list: the rest of the catalogue is not copied.
        let icons: HashMap<_, _> = self.entries.iter().filter_map(|e| match e {
            Entry::App { id, .. } => Some((id.clone(), cx.global::<Catalog>().icons.get(id).cloned()?)),
            _ => None,
        }).collect();
        let rows: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let glyph = |name: IconName| div().size(px(ICON)).flex().items_center().justify_center().child(Icon::new(name).size(icon::XL).text_color(p.text_muted));
                let row = match entry {
                    Entry::App { name, id } => ListRow::new(i, name.clone()).leading(match icons.get(id).cloned().flatten() {
                        Some(picture) => img(picture).size(px(ICON)).into_any_element(),
                        None => glyph(IconName::AppWindow).into_any_element(),
                    }),
                    Entry::Page(at) => {
                        let page = &apps::pages::PAGES[*at];
                        ListRow::new(i, lang::say(page.name)).subtitle(t!("Ajustes")).leading(glyph(page.icon))
                    }
                    Entry::Setting(at) => {
                        let (name, place) = settings.get(*at).map(|s| (s.entry.name.clone(), s.entry.place.clone())).unwrap_or_default();
                        ListRow::new(i, name).subtitle(if place.is_empty() { t!("Configurações do Windows").to_string() } else { place }).leading(glyph(IconName::Settings))
                    }
                    Entry::Power(at) => {
                        let (action, name, _, icon) = ACTIONS[*at];
                        let name = lang::say(name);
                        let sure = self.asking.is_some_and(|(a, _)| a == action);
                        let row = ListRow::new(i, name).leading(glyph(icon));
                        if sure { row.subtitle(t!("Escolha de novo para confirmar. O que não foi salvo pode se perder.")) } else { row }
                    }
                    Entry::Run(run) => {
                        let name = run.exe.file_name().unwrap_or_default().to_string_lossy();
                        ListRow::new(i, tf!("Executar {name} {}", run.args).trim_end().to_string()).subtitle(run.exe.display().to_string()).leading(glyph(IconName::SquareTerminal))
                    }
                    Entry::File(path) => {
                        let text = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
                        ListRow::new(i, text(path.file_name())).subtitle(text(path.parent().map(|d| d.as_os_str()))).leading(glyph(IconName::File))
                    }
                    Entry::Sum(answer) => ListRow::new(i, answer.clone()).subtitle(t!("Copiar o resultado")).leading(glyph(IconName::Calculator)),
                    Entry::Timer(duration) => {
                        let long = format_timer_duration(*duration);
                        ListRow::new(i, tf!("Iniciar temporizador de {long}")).subtitle(t!("Toca mesmo com o Relógio fechado")).leading(glyph(IconName::Timer))
                    }
                    Entry::Web(query) => ListRow::new(i, tf!("Buscar \u{201c}{query}\u{201d} na web")).leading(glyph(IconName::Globe)),
                };
                let row = row.selected(i == self.chosen).on_click(cx.listener(move |this, _, _, cx| this.start(i, false, cx)));
                match self.choices(i, entry, cx) {
                    items if items.is_empty() => row.into_any_element(),
                    items => {
                        let menu = ContextMenu::new(("choices", i), t!("O que fazer com ele"), row, items);
                        if i == self.chosen { menu.opened_by(&self.menu).into_any_element() } else { menu.into_any_element() }
                    }
                }
            })
            .collect();
        let query_empty = self.field.read(cx).value().trim().is_empty();
        let installed: Vec<Installed> = cx.global::<Catalog>().apps.iter().map(|k| k.app.clone()).collect();
        let tiles = if query_empty && self.view_tab == 0 {
            group_start_pins(&cx.global::<Catalog>().start_pins, &installed)
        } else {
            Vec::new()
        };
        let show_grid = query_empty && self.view_tab == 0 && (!tiles.is_empty() || self.open_folder.is_some());
        let missing_grid_icons: Vec<String> = if show_grid {
            let cat = cx.global::<Catalog>();
            tiles
                .iter()
                .flat_map(|tile| match tile {
                    StartTile::App { id, .. } => vec![id.clone()],
                    StartTile::Folder { apps, .. } => apps.iter().map(|(_, id)| id.clone()).collect(),
                })
                .filter(|id| !cat.icons.contains_key(id))
                .collect()
        } else {
            Vec::new()
        };
        if !missing_grid_icons.is_empty() {
            self.load_icons(missing_grid_icons, cx);
        }

        let grid_body = show_grid.then(|| {
            let all_icons: HashMap<_, _> = cx.global::<Catalog>().icons.clone();
            if let Some(folder_name) = self.open_folder.clone() {
                let apps_in_folder = tiles
                    .iter()
                    .find_map(|t| match t {
                        StartTile::Folder { name, apps } if name == &folder_name => Some(apps.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let header = h_flex()
                    .px(space::MD)
                    .pb(space::XS)
                    .gap(space::SM)
                    .child(Button::new("folder-back", t!("Voltar")).compact().icon(IconName::ChevronLeft).on_click(cx.listener(|this, _, _, cx| {
                        this.open_folder = None;
                        cx.notify();
                    })))
                    .child(typography::BODY.apply(div()).child(folder_name));
                let cards = apps_in_folder.into_iter().enumerate().map(|(i, (name, id))| {
                    let pic = all_icons.get(&id).cloned().flatten();
                    let (cn, ci) = (name.clone(), id.clone());
                    let rid = id.clone();
                    let tile = v_flex()
                        .id(("folder-app", i))
                        .w(px(108.))
                        .h(px(86.))
                        .p(space::SM)
                        .gap(space::XS)
                        .items_center()
                        .justify_center()
                        .rounded(radius::MEDIUM)
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.start_app_by_id(cn.clone(), ci.clone(), cx)))
                        .child(match pic {
                            Some(picture) => img(picture).size(px(28.)).into_any_element(),
                            None => Icon::new(IconName::AppWindow).size(px(28.)).text_color(p.text_muted).into_any_element(),
                        })
                        .child(typography::CAPTION.apply(div()).max_w_full().truncate().text_center().child(name));
                    ContextMenu::new(
                        ("folder-app-menu", i),
                        t!("O que fazer com ele"),
                        tile,
                        vec![MenuItem::new(t!("Remover da pasta")).icon(IconName::X).on_click(cx.listener(move |this, _, _, cx| {
                            this.set_pin_folder(rid.clone(), None, cx);
                        }))],
                    )
                    .into_any_element()
                });
                return v_flex()
                    .id("folder-grid")
                    .flex_1()
                    .min_h_0()
                    .child(header)
                    .child(div().id("folder-cards").flex_1().min_h_0().flex().flex_wrap().content_start().px(space::MD).gap(space::SM).overflow_y_scroll().children(cards))
                    .into_any_element();
            }

            let cards = tiles.into_iter().enumerate().map(|(i, tile)| match tile {
                StartTile::App { name, id } => {
                    let pic = all_icons.get(&id).cloned().flatten();
                    let (cn, ci) = (name.clone(), id.clone());
                    let unpin_app = Installed { name: name.clone(), id: id.clone() };
                    let card = v_flex()
                        .id(("pin-tile", i))
                        .w(px(108.))
                        .h(px(86.))
                        .p(space::SM)
                        .gap(space::XS)
                        .items_center()
                        .justify_center()
                        .rounded(radius::MEDIUM)
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.start_app_by_id(cn.clone(), ci.clone(), cx)))
                        .child(match pic {
                            Some(picture) => img(picture).size(px(28.)).into_any_element(),
                            None => Icon::new(IconName::AppWindow).size(px(28.)).text_color(p.text_muted).into_any_element(),
                        })
                        .child(typography::CAPTION.apply(div()).max_w_full().truncate().text_center().child(name));
                    ContextMenu::new(
                        ("pin-tile-menu", i),
                        t!("O que fazer com ele"),
                        card,
                        vec![MenuItem::new(t!("Desafixar do Início")).icon(IconName::PinOff).on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_start_pin(unpin_app.clone(), cx);
                        }))],
                    )
                    .into_any_element()
                }
                StartTile::Folder { name, apps } => {
                    let open_name = name.clone();
                    v_flex()
                        .id(("pin-folder", i))
                        .w(px(108.))
                        .h(px(86.))
                        .p(space::SM)
                        .gap(space::XS)
                        .items_center()
                        .justify_center()
                        .rounded(radius::MEDIUM)
                        .bg(p.card)
                        .border_1()
                        .border_color(p.border)
                        .hover(|s| s.bg(p.hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_folder = Some(open_name.clone());
                            cx.notify();
                        }))
                        .child(h_flex().gap(space::XXS).child(Icon::new(IconName::Folder).size(px(24.)).text_color(p.text_muted)).child(Badge::new(apps.len().to_string(), Tone::Neutral)))
                        .child(typography::CAPTION.apply(div()).max_w_full().truncate().text_center().child(name))
                        .into_any_element()
                }
            });
            div()
                .id("start-grid")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_wrap()
                .content_start()
                .px(space::MD)
                .pb(space::SM)
                .gap(space::SM)
                .overflow_y_scroll()
                .children(cards)
                .into_any_element()
        });

        let this = cx.entity();
        let tabs_bar = query_empty.then(|| {
            div().px(space::MD).pb(space::XS).child(
                Segmented::new("launcher-tab", [t!("Fixados"), t!("Todos os apps")], self.view_tab)
                    .on_select(move |i: usize, _, cx| {
                        this.update(cx, |this, cx| {
                            this.view_tab = i;
                            this.open_folder = None;
                            cx.notify();
                        });
                    }),
            )
        });

        let loaded = cx.global::<Catalog>().loaded;
        v_flex()
            .size_full()
            .bg(p.window)
            .text_color(p.text)
            .capture_key_down(cx.listener(Self::key))
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(div().p(space::MD).child(search_field(&self.field, t!("Limpar"), cx)))
            .children(tabs_bar)
            .child(if let Some(grid) = grid_body {
                grid
            } else if rows.is_empty() {
                let (title, next) = if loaded { (t!("Nenhum app encontrado"), t!("Digite para buscar arquivos e na web")) } else { (t!("Lendo os apps"), t!("Leva só um instante")) };
                div().flex_1().child(empty_state(IconName::Search, title, next, cx)).into_any_element()
            } else {
                v_flex().id("results").flex_1().min_h_0().px(space::SM).gap(space::XXS).overflow_y_scroll().track_scroll(&self.scroll).children(rows).into_any_element()
            })
            .child(divider(cx))
            .child(
                h_flex().px(space::MD).py(space::SM).gap(space::LG).justify_end()
                    .child(key_hint(t!("Escolher"), "↑ ↓", cx))
                    .child(key_hint(t!("Abrir"), "Enter", cx))
                    .child(key_hint(t!("Mais opções"), "Shift F10", cx))
                    .child(key_hint(t!("Fechar"), "Esc", cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(names: &[&str]) -> Vec<Known> {
        names
            .iter()
            .map(|n| Known { folded: apps::fold(n), app: rf_win::apps::App { name: n.to_string(), id: n.to_string() } })
            .collect()
    }

    fn names(apps: &[Known], query: &str, used: &HashMap<String, u32>) -> Vec<usize> {
        rank(apps, query, used).into_iter().map(|(_, i)| i).collect()
    }

    #[test]
    fn a_better_match_beats_a_used_app_and_use_breaks_ties() {
        let apps = known(&["Calculadora", "Calendário", "Localizador"]);
        let used = HashMap::from([("Calendário".to_string(), 3), ("Localizador".to_string(), 9)]);
        assert_eq!(names(&apps, "cal", &used), [1, 0, 2]);
        assert_eq!(names(&apps, "calendario", &used), [1]);
        assert_eq!(names(&apps, "", &used), [2, 1, 0]);
    }

    #[test]
    fn ours_goes_before_the_windows_program_of_the_same_name() {
        let app = |id: &str| Known { folded: "calculadora".into(), app: Installed { name: "Calculadora".into(), id: id.into() } };
        let ours = format!(r"C:\Users\a\Programs\{}\x.exe", apps::SUITE);
        let apps = [app("Microsoft.WindowsCalculator!App"), app(&ours)];
        let used = HashMap::from([("Microsoft.WindowsCalculator!App".to_string(), 9)]);
        assert_eq!(names(&apps, "calc", &used), [1, 0]);
    }

    #[test]
    fn a_setting_is_found_by_its_name_first_and_then_by_its_words() {
        let one = |name: &str, words: &str, place: &str| Setting {
            folded: apps::fold(name),
            words: words.split(';').map(apps::fold).collect(),
            entry: settingscat::Entry { name: name.into(), place: place.into(), keywords: words.into(), launch: settingscat::Launch::Page(name.into()) },
        };
        let all = [one("Vídeo", "tela;resolução", ""), one("Tela de bloqueio", "", ""), one("Tela cheia", "", "Jogos")];
        let found = |q| settings_for(&all, q).into_iter().map(|(_, i)| i).collect::<Vec<_>>();
        assert_eq!(found("tela"), [1, 2, 0]);
        assert_eq!(found("resolucao"), [0]);
        assert!(found("t").is_empty());
    }

    #[test]
    fn a_page_of_ours_goes_before_the_settings_of_windows() {
        let id = |(score, i): (u32, usize)| (score, apps::pages::PAGES[i].id);
        assert_eq!(id(pages_for("Resolução", 80)[0]), (80, "display"));
        assert_eq!(id(pages_for("som", 60)[0]), (100, "sound"));
        assert!(pages_for("", 0).is_empty() && pages_for("firefox", 100).is_empty());
    }

    #[test]
    fn what_ends_the_session_is_asked_twice() {
        let found = |q: &str| actions_for(q, false).into_iter().map(|(_, i)| ACTIONS[i].0).collect::<Vec<_>>();
        assert_eq!(found("reboot"), [Action::Restart]);
        assert_eq!(found("desligar"), [Action::Shutdown]);
        assert!(found("hibernar").is_empty() && found("re").is_empty());
        assert!([Action::SignOut, Action::Restart, Action::Shutdown].into_iter().all(asks));
        assert!(!asks(Action::Lock) && !asks(Action::Sleep));
    }

    #[test]
    fn files_of_programs_are_left_out() {
        let own = |p: &str| is_the_users(std::path::Path::new(p));
        assert!(own(r"Documents\Notas\not.txt"));
        assert!(own("notas.v2.txt"));
        assert!(!own(r".cargo\registry\not.rs"));
        assert!(!own(r"projeto\node_modules\a.js"));
    }

    #[test]
    fn a_search_cannot_add_to_the_address() {
        assert_eq!(search_url("a&b=ç"), "https://www.google.com/search?q=a%26b%3D%C3%A7");
    }

    #[test]
    fn parse_timer_handles_pt_en_and_rejects_invalid() {
        assert_eq!(parse_timer("timer 10"), Some(Duration::from_secs(600)));
        assert_eq!(parse_timer("timer 90s"), Some(Duration::from_secs(90)));
        assert_eq!(parse_timer("timer 1h 30m"), Some(Duration::from_secs(5400)));
        assert_eq!(parse_timer("timer 2m30s"), Some(Duration::from_secs(150)));
        assert_eq!(parse_timer("timer 1:30"), Some(Duration::from_secs(90)));
        assert_eq!(parse_timer("temporizador 5m"), Some(Duration::from_secs(300)));
        assert_eq!(parse_timer("timer 0"), None);
        assert_eq!(parse_timer("timer 25h"), None);
        assert_eq!(parse_timer("cronometro 10"), None);
        assert_eq!(parse_timer("timer abc"), None);
    }

    #[test]
    fn group_start_pins_merges_folders_and_skips_missing_apps() {
        let installed = vec![
            Installed { name: "Calc".into(), id: "calc".into() },
            Installed { name: "Notes".into(), id: "notes".into() },
            Installed { name: "Draw".into(), id: "draw".into() },
        ];
        let pins = PinFile {
            version: 1,
            seeded: true,
            pins: vec![
                startpins::Pin { id: "calc".into(), name: "Calc".into(), folder: None },
                startpins::Pin { id: "notes".into(), name: "Notes".into(), folder: Some("Criação".into()) },
                startpins::Pin { id: "draw".into(), name: "Draw".into(), folder: Some("Criação".into()) },
                startpins::Pin { id: "gone".into(), name: "Gone".into(), folder: Some("Criação".into()) },
            ],
        };
        let grouped = group_start_pins(&pins, &installed);
        assert_eq!(
            grouped,
            vec![
                StartTile::App { name: "Calc".into(), id: "calc".into() },
                StartTile::Folder {
                    name: "Criação".into(),
                    apps: vec![("Notes".into(), "notes".into()), ("Draw".into(), "draw".into())],
                },
            ]
        );
    }

    #[test]
    fn nameindex_searches_temp_tree_without_elevation() {
        let dir = std::env::temp_dir().join(format!("launcher-nameindex-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        let target = dir.join("docs").join("contrato-aversum-2026.txt");
        std::fs::write(&target, b"hello").unwrap();
        let cancel = AtomicBool::new(false);
        let idx = nameindex::Index::build(&dir, &cancel);
        let hits = search_indexes(&[idx], "contrato-aversum", 8, &cancel);
        assert_eq!(hits, vec![target]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
