//! The search, its sources, and what the user shares: what the window keeps of them and what it does.

use std::collections::{BTreeMap, HashSet};

use dredgr_engine::search::CompiledDefinition;
use gpui::{AppContext, ClipboardItem};
use zeroize::Zeroizing;

use super::*;
use crate::{find::{Ask, Fault, Filter, Got, Hit, How, Kind, Order, Sessions}, release::Group, sources::{Asks, Secrets, Source}, torrent::{Engine, Given, Work}, tracking::Tracking};

/// The file of the sources.
pub const KEPT: &str = "sources";

/// The tabs, in order.
pub const SEARCH: usize = 0;
pub const LIST: usize = 1;
pub const SHARE: usize = 2;
pub const SOURCES: usize = 3;
pub const SUBS: usize = 4;

/// What the engine that shares remembers.
pub fn folder() -> PathBuf {
    apps::data_dir().join("shared")
}

/// How a source answered the last time.
pub type Went = Result<usize, Fault>;

/// One source, while the user changes it.
pub struct Edit {
    pub source: Source,
    pub is_new: bool,
    /// Texts and secrets, by the name of the setting.
    pub fields: Vec<(String, Entity<InputState>)>,
    pub name: Entity<InputState>,
    pub address: Entity<InputState>,
    /// See [`Act::Address`].
    pub which: usize,
    pub picture: Option<Arc<gpui::Image>>,
    pub answer: Entity<InputState>,
}

/// A page over the list of the sources.
pub enum Pane {
    Source(Edit),
    Trackers(Box<Tracking>),
}

/// What a row of the results shows: a hit, and the group it leads or is in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub hit: usize,
    pub group: usize,
    /// It leads its group: the others are under it when it is open.
    pub first: bool,
}

pub struct Seek {
    pub kept: sources::Kept,
    pub defs: Vec<Arc<CompiledDefinition>>,
    pub sessions: Sessions,
    /// Every source, as the user set it.
    pub asks: Vec<Ask>,
    pub loading: bool,
    pub field: Entity<InputState>,
    pub term: String,
    pub hits: Vec<Hit>,
    places: HashMap<String, usize>,
    /// Places in `hits` of what passes the filter, in order.
    pub shown: Vec<usize>,
    /// The same release in several sources, as one row.
    pub grouped: bool,
    pub groups: Vec<Group>,
    pub rows: Vec<Shown>,
    /// Groups opened, by their first hit.
    pub open: HashSet<usize>,
    /// What the open catalogs say of one hit: asked, and the answer once it came.
    pub details: Option<(usize, Option<Result<Option<crate::meta::Meta>, String>>)>,
    pub book: Arc<std::sync::OnceLock<crate::meta::Book>>,
    pub filter: Filter,
    /// Sources of this search that have not answered yet.
    pub left: usize,
    pub asked: usize,
    pub faults: Vec<(String, String, Fault)>,
    pub faults_open: bool,
    pub stop: Arc<std::sync::atomic::AtomicBool>,
    /// Counts the searches: an answer to an older one is dropped.
    turn: u64,
    /// Those that are on their way to the list.
    pub taking: HashSet<usize>,
    pub went: HashMap<String, Went>,
    pub testing: HashSet<String>,
    pub pane: Option<Pane>,
}

#[derive(Default)]
pub struct Give {
    pub engine: Option<Arc<Engine>>,
    pub starting: bool,
    waiting: Vec<PathBuf>,
    /// What is being read to become a torrent.
    pub making: Vec<PathBuf>,
    /// Whether the engine that is here lets others in.
    open: bool,
}

impl Give {
    pub fn busy(&self) -> bool {
        self.starting || !self.making.is_empty() || !self.waiting.is_empty()
    }
}

impl Seek {
    pub fn new(window: &mut Window, cx: &mut Context<Downloads>) -> Self {
        let field = text_field(t!("O que você procura?"), window, cx);
        cx.subscribe_in(&field, window, |this, field, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => {
                let term = field.read(cx).value().to_string();
                this.settle(Act::Find { term }, window, cx);
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        Self {
            kept: suite::kept(KEPT), defs: Vec::new(), sessions: Sessions::default(), asks: Vec::new(), loading: true, field, term: String::new(), hits: Vec::new(), places: HashMap::new(),
            shown: Vec::new(), grouped: true, groups: Vec::new(), rows: Vec::new(), open: HashSet::new(), details: None, book: Arc::default(), filter: Filter { alive: true, ..Filter::default() }, left: 0, asked: 0, faults: Vec::new(), faults_open: false, stop: Arc::default(), turn: 0, taking: HashSet::new(),
            went: HashMap::new(), testing: HashSet::new(), pane: None,
        }
    }

    pub fn ask(&self, id: &str) -> Option<&Ask> {
        self.asks.iter().find(|a| a.source.id == id)
    }

    /// Those that a search goes to.
    pub fn on(&self) -> impl Iterator<Item = &Ask> {
        self.asks.iter().filter(|a| !a.source.off && !a.lacks_login())
    }

    pub(crate) fn sort_out(&mut self) {
        self.asks = sources::all(&self.defs, &self.kept, &self.sessions);
    }

    pub(crate) fn filter(&mut self) {
        self.shown = self.filter.of(&self.hits);
        self.groups = crate::release::group(&self.hits, &self.shown);
        self.rows = if self.grouped {
            self.groups.iter().enumerate().flat_map(|(g, group)| {
                let open = self.open.contains(&group.first);
                group.members.iter().enumerate().filter(move |(n, _)| *n == 0 || open).map(move |(n, &hit)| Shown { hit, group: g, first: n == 0 })
            }).collect()
        } else {
            self.shown.iter().map(|&hit| Shown { hit, group: usize::MAX, first: true }).collect()
        };
    }

    /// Sources that found something, for the filter: id and name.
    pub fn finders(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = Vec::new();
        for h in &self.hits {
            for (id, name) in std::iter::once((&h.source, &h.from)).chain(h.also.iter().map(|a| (&a.0, &a.1))) {
                if !all.iter().any(|(i, _)| i == id) {
                    all.push((id.clone(), name.clone()));
                }
            }
        }
        all.sort_by_key(|(_, name)| name.to_lowercase());
        all
    }

    /// Forgets that the user is logged in there.
    fn leave(&self, id: &str) {
        if let Ok(mut all) = self.sessions.lock() {
            all.remove(id);
        }
    }

    /// The settings of `source` in place of those before.
    pub(crate) fn put(&mut self, source: Source) {
        match self.kept.sources.iter_mut().find(|s| s.id == source.id) {
            Some(old) => *old = source,
            None => self.kept.sources.push(source),
        }
        self.sort_out();
    }
}

impl Downloads {
    pub(crate) fn load_sources(&mut self, cx: &mut Context<Self>) {
        self.seek.loading = true;
        job(cx, sources::load, |this, defs, _| {
            this.seek.loading = false;
            this.seek.defs = defs;
            this.seek.sort_out();
        });
    }

    pub(crate) fn start_giving(&mut self, cx: &mut Context<Self>) {
        if self.give.starting || self.give.engine.is_some() {
            return;
        }
        self.give.starting = true;
        let (home, open) = (self.kept.folder(), self.kept.accept);
        self.give.open = open;
        job(cx, move || Engine::start(folder(), home, 0, alone(), Work::Give { open }, &HashSet::new()), |this, made, cx| {
            this.give.starting = false;
            match made {
                Ok(engine) => {
                    this.give.engine = Some(Arc::new(engine));
                    for path in std::mem::take(&mut this.give.waiting) {
                        this.offer(path, cx);
                    }
                    this.settle_door(cx);
                    this.tick(cx);
                }
                Err(e) => {
                    this.give.waiting.clear();
                    cx.emit(Note::Refused(Refusal::Failed(tf!("Não foi possível compartilhar: {e}"))));
                }
            }
        });
    }

    /// Makes a torrent of a file or a folder and keeps it for others.
    pub(crate) fn offer(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(engine) = self.give.engine.clone() else {
            self.give.waiting.push(path);
            return self.start_giving(cx);
        };
        self.give.making.push(path.clone());
        let trackers = self.seek.kept.trackers.clone();
        let from = path.clone();
        job(cx, move || engine.give(&from, &trackers), move |this, made, cx| {
            if let Some(at) = this.give.making.iter().position(|p| *p == path) {
                this.give.making.remove(at);
            }
            match made {
                Ok(_) => cx.emit(Note::Done(t!("Pronto. Copie o link e mande para quem vai baixar.").into())),
                Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
            }
            this.settle_door(cx);
            this.tick(cx);
        });
    }

    fn accept(&mut self, on: bool, cx: &mut Context<Self>) {
        self.kept.accept = on;
        self.keep();
        self.settle_door(cx);
    }

    /// The door is opened when the engine starts, so it starts anew when the user chose otherwise. Not while something is made in it.
    fn settle_door(&mut self, cx: &mut Context<Self>) {
        if self.give.starting || !self.give.making.is_empty() || self.give.open == self.kept.accept {
            return;
        }
        let Some(mut engine) = self.give.engine.take() else { return };
        self.give.starting = true;
        // The next one counts from nothing.
        self.fold_shared();
        // Two engines never work on the same folder.
        job(cx, move || loop {
            engine = match Arc::try_unwrap(engine) {
                Ok(engine) => return engine.stop(),
                Err(held) => held,
            };
            std::thread::sleep(Duration::from_millis(50));
        }, |this, (), cx| {
            this.give.starting = false;
            this.start_giving(cx);
        });
    }

    pub(crate) fn bring(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        job(cx, move || sources::import(&paths), |this, (came, not), cx| {
            // A site may be another one now.
            if let Ok(mut all) = this.seek.sessions.lock() {
                all.clear();
            }
            match (came, not.first()) {
                (0, None) => cx.emit(Note::Refused(Refusal::Failed(t!("Não há definições aí. Elas são arquivos .yml.").into()))),
                (0, Some(why)) => cx.emit(Note::Refused(Refusal::Failed(tf!("A definição não serve: {why}")))),
                (_, None) => cx.emit(Note::Done(tn!(came, "1 fonte importada", "{} fontes importadas", came).into())),
                (_, Some(why)) => cx.emit(Note::Refused(Refusal::Failed(tf!("Importadas: {came}. Não servem: {}. A primeira: {why}", not.len())))),
            }
            this.load_sources(cx);
        });
    }

    fn find(&mut self, term: String, cx: &mut Context<Self>) -> Outcome {
        let term = term.split_whitespace().collect::<Vec<_>>().join(" ");
        if term.is_empty() {
            return failed(t!("Escreva o que procurar."));
        }
        // An address in the field of the search goes where the user meant it to.
        if asked(&term).is_some() {
            self.tab = LIST;
            return self.add(&term, None, cx);
        }
        // A feed is asked only for the kind the filter shows.
        let cats = self.seek.filter.kind.map(find::cats_of).unwrap_or_default();
        let asks: Vec<Ask> = self.seek.on().cloned().map(|mut a| {
            if matches!(a.how, How::Feed) && a.source.feed_kind != "rss" {
                a.cats = cats.clone();
            }
            a
        }).collect();
        if asks.is_empty() {
            return failed(t!("Nenhuma fonte está ligada. Ligue uma na aba Fontes."));
        }
        let s = &mut self.seek;
        s.stop.store(true, Relaxed);
        s.stop = Arc::default();
        s.turn += 1;
        s.hits.clear();
        s.places.clear();
        s.shown.clear();
        s.rows.clear();
        s.groups.clear();
        s.open.clear();
        s.details = None;
        s.faults.clear();
        s.taking.clear();
        s.filter.source = None;
        (s.term, s.asked, s.left) = (term.clone(), asks.len(), asks.len());
        let (turn, (to, mut heard)) = (s.turn, mpsc::unbounded());
        find::start(asks, term, s.stop.clone(), to);
        cx.spawn(async move |this, cx| {
            while let Some(answer) = heard.next().await {
                let go = this.update(cx, |this, cx| this.heard(turn, answer, cx));
                if !go.unwrap_or(false) {
                    return;
                }
            }
            // The sources that were not asked any more.
            let _ = this.update(cx, |this, cx| if this.seek.turn == turn {
                this.seek.left = 0;
                cx.notify();
            });
        }).detach();
        done()
    }

    fn heard(&mut self, turn: u64, (id, found): find::Answer, cx: &mut Context<Self>) -> bool {
        let s = &mut self.seek;
        if s.turn != turn || s.stop.load(Relaxed) {
            return false;
        }
        s.left = s.left.saturating_sub(1);
        s.went.insert(id.clone(), found.as_ref().map(Vec::len).map_err(Clone::clone));
        match found {
            Ok(hits) => {
                find::gather(&mut s.hits, &mut s.places, hits);
                s.filter();
            }
            Err(why) => {
                let name = s.ask(&id).map(|a| a.name.clone()).unwrap_or_default();
                s.faults.push((id, name, why));
            }
        }
        cx.notify();
        true
    }

    fn get(&mut self, at: usize, cx: &mut Context<Self>) -> Outcome {
        let Some(hit) = self.seek.hits.get(at).cloned() else { return done() };
        let Some(ask) = self.seek.ask(&hit.source).cloned() else { return failed(t!("A fonte deste resultado não existe mais.")) };
        if !self.seek.taking.insert(at) {
            return done();
        }
        let (turn, private) = (self.seek.turn, hit.private);
        let sort = crate::sort::of_kind(hit.kind(), &hit.title).map(str::to_owned);
        job(cx, move || ask.fetch(&hit), move |this, got, cx| {
            if this.seek.turn == turn {
                this.seek.taking.remove(&at);
            }
            match got {
                Ok(Got::Magnet(m)) => this.look(Wish { from: Given::Text(m), into: None, private, sort, auto: false }, cx),
                Ok(Got::File(b)) => this.look(Wish { from: Given::Bytes(b), into: None, private, sort, auto: false }, cx),
                Err(why) => cx.emit(Note::Refused(Refusal::Failed(why.text()))),
            }
        });
        done()
    }

    fn test(&mut self, asks: Vec<Ask>, cx: &mut Context<Self>) {
        if asks.is_empty() {
            return;
        }
        self.seek.testing.extend(asks.iter().map(|a| a.source.id.clone()));
        // What a Torznab feed can do is asked with its test.
        let feeds: Vec<Ask> = asks.iter().filter(|a| matches!(a.how, How::Feed) && a.source.feed_kind != "rss").cloned().collect();
        if !feeds.is_empty() {
            job(cx, move || feeds.into_iter().filter_map(|a| Some((a.source.id.clone(), a.caps().ok()?))).collect::<Vec<_>>(), |this, all, _| {
                for (id, caps) in all {
                    if let Some(s) = this.seek.kept.sources.iter_mut().find(|s| s.id == id) {
                        s.caps = Some(caps);
                    }
                }
                this.seek.sort_out();
                this.keep();
            });
        }
        let (to, mut heard) = mpsc::unbounded();
        find::start(asks, sources::TERM.into(), Arc::default(), to);
        cx.spawn(async move |this, cx| while let Some((id, found)) = heard.next().await {
            let _ = this.update(cx, |this, cx| {
                this.seek.testing.remove(&id);
                let captcha = matches!(found, Err(Fault::Captcha));
                let checked = sources::Checked { at: now_ms(), found: found.as_ref().ok().map(Vec::len), fault: found.as_ref().err().map(Fault::text).unwrap_or_default() };
                if let Some(ask) = this.seek.ask(&id).cloned() {
                    this.seek.put(Source { checked: Some(checked), ..ask.source });
                    this.keep();
                }
                this.seek.went.insert(id.clone(), found.map(|h| h.len()));
                if captcha && matches!(&this.seek.pane, Some(Pane::Source(e)) if e.source.id == id) {
                    this.picture(cx);
                }
                cx.notify();
            });
        }).detach();
    }

    /// The picture whose text the site asks for.
    fn picture(&mut self, cx: &mut Context<Self>) {
        let Some(Pane::Source(e)) = &self.seek.pane else { return };
        let id = e.source.id.clone();
        let Some(ask) = self.seek.ask(&id).cloned() else { return };
        job(cx, move || ask.picture(), move |this, got, cx| match got {
            Ok(Some((kind, bytes))) => if let Some(Pane::Source(e)) = this.seek.pane.as_mut().filter(|p| matches!(p, Pane::Source(e) if e.source.id == id)) {
                let format = gpui::ImageFormat::from_mime_type(kind.split(';').next().unwrap_or_default().trim()).unwrap_or(gpui::ImageFormat::PNG);
                e.picture = Some(Arc::new(gpui::Image::from_bytes(format, bytes)));
            },
            Ok(None) => {}
            Err(why) => cx.emit(Note::Refused(Refusal::Failed(why.text()))),
        });
    }

    fn edit(&mut self, ask: &Ask, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let source = ask.source.clone();
        let set = |text: &str, hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let field = text_field(hint, window, cx);
            field.update(cx, |f, cx| f.set_value(text.to_owned(), window, cx));
            field
        };
        let fields = ask.rows().into_iter().filter_map(|r| {
            let field = match r.asks {
                Asks::Text => set(source.values.get(&r.name).unwrap_or(&r.default), "", window, cx),
                Asks::Secret => {
                    let hint = if source.secrets.0.contains_key(&r.name) { t!("Guardado. Escreva para trocar.") } else { "" };
                    cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(true))
                }
                _ => return None,
            };
            Some((r.name, field))
        }).collect();
        let links = match &ask.how {
            How::Site(d) => d.definition.links.clone(),
            How::Feed => Vec::new(),
        };
        let which = if source.address.is_empty() { 0 } else { links.iter().position(|l| *l == source.address).map_or(links.len() + 1, |i| i + 1) };
        let own = if which > links.len() { source.address.as_str() } else { "" };
        let (name, address) = (set(&source.name, t!("Nome"), window, cx), set(own, "https://", window, cx));
        let answer = text_field(t!("Texto da imagem"), window, cx);
        self.seek.pane = Some(Pane::Source(Edit { source, is_new, fields, name, address, which, picture: None, answer }));
    }

    fn save_source(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let Some(Pane::Source(e)) = &self.seek.pane else { return done() };
        let mut source = e.source.clone();
        let how = self.seek.ask(&source.id).map_or(How::Feed, |a| a.how.clone());
        let secret: HashSet<String> = match &how {
            How::Site(d) => sources::rows(&d.definition).into_iter().filter(|r| r.asks == Asks::Secret).map(|r| r.name).collect(),
            How::Feed => HashSet::from(["apikey".to_owned()]),
        };
        for (name, field) in &e.fields {
            let text = field.read(cx).value().trim().to_owned();
            if !secret.contains(name) {
                source.values.insert(name.clone(), text);
            } else if !text.is_empty() {
                source.secrets.0.insert(name.clone(), Zeroizing::new(text));
            }
        }
        let links: &[String] = if let How::Site(d) = &how { &d.definition.links } else { &[] };
        let own = e.address.read(cx).value().trim().to_owned();
        source.address = if source.feed { own } else { match e.which {
            0 => String::new(),
            n => links.get(n - 1).cloned().unwrap_or(own),
        } };
        if (source.feed || e.which > links.len()) && !find::web(&source.address) {
            return failed(t!("Escreva o endereço inteiro, com https:// ou http://."));
        }
        if source.feed {
            source.name = e.name.read(cx).value().trim().to_owned();
            if source.name.is_empty() {
                source.name = url::Url::parse(&source.address).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
            }
        }
        // Who fills in an account wants to use it.
        if source.off && source.secrets != e.source.secrets {
            source.off = false;
        }
        if let How::Site(d) = &how {
            source.hosts = source.sites(&d.definition);
        }
        self.seek.leave(&source.id);
        let id = source.id.clone();
        self.seek.put(source);
        self.keep();
        if let Some(ask) = self.seek.ask(&id).cloned() {
            self.edit(&ask, false, window, cx);
            if !ask.lacks_login() {
                self.test(vec![ask], cx);
            }
        }
        done()
    }

    pub(crate) fn seek_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Find { term } => return self.find(term, cx),
            Act::Halt => {
                self.seek.stop.store(true, Relaxed);
                self.seek.left = 0;
            }
            Act::Kind(n) => {
                self.seek.filter.kind = n.checked_sub(1).and_then(|n| Kind::ALL.get(n)).map(|k| k.0);
                self.seek.filter();
            }
            Act::Size(n) => {
                self.seek.filter.size = n.min(find::SIZES.len() - 1);
                self.seek.filter();
            }
            Act::From(n) => {
                self.seek.filter.source = n.checked_sub(1).and_then(|n| self.seek.finders().get(n).map(|f| f.0.clone()));
                self.seek.filter();
            }
            Act::Order(n) => {
                self.seek.filter.order = Order::ALL.get(n).map(|o| o.0).unwrap_or_default();
                self.seek.filter();
            }
            Act::Alive { on } => {
                self.seek.filter.alive = on;
                self.seek.filter();
            }
            Act::Group { on } => {
                self.seek.grouped = on;
                self.seek.filter();
            }
            Act::Expand { hit } => {
                if !self.seek.open.remove(&hit) {
                    self.seek.open.insert(hit);
                }
                self.seek.filter();
            }
            Act::Details { hit } => {
                let Some(h) = self.seek.hits.get(hit).cloned() else { return done() };
                if !self.kept.metadata {
                    return failed(t!("Ligue os detalhes de catálogos abertos nas Preferências."));
                }
                if alone() {
                    return failed(t!("Sem rede neste modo de teste."));
                }
                self.seek.details = Some((hit, None));
                let book = self.seek.book.clone();
                job(cx, move || {
                    let book = book.get_or_init(|| crate::meta::Book::open(&apps::data_dir()));
                    let catalog = crate::meta::Catalog::of(h.kind());
                    book.look(&net::outside().0, catalog, catalog.host(), &h.title)
                }, move |this, got, _| if this.seek.details.as_ref().is_some_and(|d| d.0 == hit) {
                    this.seek.details = Some((hit, Some(got)));
                });
            }
            Act::CatalogAdd { id } => if let Some(c) = sources::CATALOG.iter().find(|c| c.id == id) {
                if self.seek.ask(&id).is_none() {
                    self.seek.put(sources::listed(c));
                    self.keep();
                }
                if let Some(ask) = self.seek.ask(&id).cloned() {
                    self.test(vec![ask], cx);
                }
            },
            Act::Get { hit } => return self.get(hit, cx),
            Act::Page { hit } => if let Some(page) = self.seek.hits.get(hit).and_then(|h| h.page.as_deref()) {
                cx.open_url(page);
            },
            Act::Site { id } => {
                let site = self.seek.ask(&id).map(|a| match (self.seek.went.get(&id), &a.how) {
                    (Some(Err(Fault::Robots(to))), _) => to.clone(),
                    (_, How::Site(d)) if a.source.address.is_empty() => d.definition.links.first().cloned().unwrap_or_default(),
                    _ => a.source.address.clone(),
                });
                if let Some(site) = site.filter(|s| find::web(s)) {
                    cx.open_url(&site);
                }
            }
            Act::Faults { open } => self.seek.faults_open = open,
            Act::Source { id } => if let Some(ask) = self.seek.ask(&id).cloned() {
                (self.tab, self.prefs) = (SOURCES, false);
                self.edit(&ask, false, window, cx);
            },
            Act::Back => self.seek.pane = None,
            Act::Use { id, on } => if let Some(ask) = self.seek.ask(&id).cloned() {
                if on && ask.lacks_login() {
                    self.edit(&ask, false, window, cx);
                    return failed(t!("Este site só funciona com a sua conta. Preencha e salve."));
                }
                self.seek.put(Source { off: !on, ..ask.source });
                self.keep();
            },
            Act::Address(n) => if let Some(Pane::Source(e)) = &mut self.seek.pane {
                e.which = n;
            },
            Act::Set { name, value } => if let Some(Pane::Source(e)) = &mut self.seek.pane {
                e.source.values.insert(name, value);
            },
            Act::Unset { name } => if let Some(Pane::Source(e)) = &mut self.seek.pane {
                // The rest of the page stays as the user left it.
                e.source.secrets.0.remove(&name);
                if let Some((_, field)) = e.fields.iter().find(|f| f.0 == name) {
                    field.update(cx, |f, cx| f.set_placeholder("", window, cx));
                }
                let id = e.source.id.clone();
                if let Some(ask) = self.seek.ask(&id).cloned() {
                    let mut secrets: BTreeMap<_, _> = ask.source.secrets.0.clone();
                    secrets.remove(&name);
                    self.seek.put(Source { secrets: Secrets(secrets), ..ask.source });
                    self.keep();
                }
                self.seek.leave(&id);
            },
            Act::Save => return self.save_source(window, cx),
            Act::Test { id } => if let Some(ask) = self.seek.ask(&id).cloned() {
                self.test(vec![ask], cx);
            },
            Act::TestAll => {
                let all = self.seek.on().cloned().collect();
                self.test(all, cx);
            }
            Act::Picture => self.picture(cx),
            Act::Answer => if let Some(Pane::Source(e)) = &mut self.seek.pane {
                let (text, id) = (e.answer.read(cx).value().trim().to_owned(), e.source.id.clone());
                e.picture = None;
                e.answer.update(cx, |f, cx| f.set_value("", window, cx));
                if let Some(ask) = self.seek.ask(&id).cloned() {
                    ask.answer(&text);
                    self.test(vec![ask], cx);
                }
            },
            Act::Import => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("Importar").into()) });
                cx.spawn(async move |this, cx| if let Some(paths) = chosen(&this, asked, cx).await {
                    let _ = this.update(cx, |this, cx| this.bring(paths, cx));
                }).detach();
            }
            Act::NewFeed => {
                let n = self.seek.kept.sources.iter().filter_map(|s| s.id.strip_prefix("feed-")?.parse::<u32>().ok()).max().unwrap_or(0) + 1;
                let source = Source { id: format!("feed-{n}"), feed: true, ..Source::default() };
                let ask = Ask { source, how: How::Feed, name: String::new(), sessions: self.seek.sessions.clone(), cats: Vec::new() };
                self.edit(&ask, true, window, cx);
            }
            Act::Forget { id } => {
                self.seek.leave(&id);
                self.seek.pane = None;
                self.seek.kept.sources.retain(|s| s.id != id);
                self.seek.went.remove(&id);
                self.seek.sort_out();
                self.keep();
                if !sources::is_ours(&id) {
                    job(cx, move || sources::forget(&id), |this, gone, cx| {
                        if let Err(why) = gone {
                            cx.emit(Note::Refused(Refusal::Failed(tf!("A fonte não foi tirada: {why}"))));
                        }
                        this.load_sources(cx);
                    });
                }
            }
            Act::OpenTrackers => {
                let tracking = Tracking::new(&self.seek.kept, window, cx);
                self.seek.pane = Some(Pane::Trackers(Box::new(tracking)));
            }
            Act::SaveTrackers => if let Some(Pane::Trackers(t)) = &self.seek.pane {
                match sources::trackers(&t.field.read(cx).value()) {
                    Ok(all) => {
                        self.seek.kept.trackers = all;
                        self.seek.kept.tracker_policy = t.policy;
                        self.seek.pane = None;
                        self.keep();
                    }
                    Err(line) => return failed(tf!("Esta linha não é o endereço de um rastreador: {line}")),
                }
            },
            Act::Trackers => {
                let curated: Vec<_> = trackers::CURATED_LISTS.iter().map(|c| serde_json::json!({
                    "id": c.id,
                    "label": c.label,
                    "url": c.url,
                })).collect();
                return Ok(serde_json::json!({
                    "trackers": self.seek.kept.trackers,
                    "count": self.seek.kept.trackers.len(),
                    "policy": self.seek.kept.tracker_policy.as_str(),
                    "default_count": sources::DEFAULT_TRACKERS.len(),
                    "curated_lists": curated,
                }));
            }
            Act::TrackersSet { mode, trackers: incoming, policy } => {
                let mut next = self.seek.kept.clone();
                let payload = self.apply_trackers_set(&mut next, &mode, &incoming, policy)?;
                self.seek.kept = next;
                self.sync_trackers_pane(window, cx);
                self.keep();
                return Ok(payload);
            }
            Act::TrackersTest { trackers: list, timeout_ms } => {
                let to_test = if list.is_empty() { self.seek.kept.trackers.clone() } else { list };
                if to_test.len() > trackers::MAX_TEST_BATCH {
                    return Err(Refusal::Wrong(format!("too many trackers to test at once (max {})", trackers::MAX_TEST_BATCH)));
                }
                let results = trackers::probe_trackers(&to_test, timeout_ms.unwrap_or(2500), alone());
                let alive = results.iter().filter(|r| r.alive).count();
                let dead = results.len().saturating_sub(alive);
                return Ok(serde_json::json!({
                    "tested": results.len(),
                    "alive": alive,
                    "dead": dead,
                    "results": results,
                }));
            }
            Act::Sources => {
                let list: Vec<_> = self.seek.asks.iter().map(|ask| {
                    let (kind, privacy, verified, addresses) = match &ask.how {
                        How::Site(d) => {
                            let privacy = match d.definition.privacy {
                                Some(dredgr_engine::definition::Privacy::Private) => "private",
                                Some(dredgr_engine::definition::Privacy::SemiPrivate) => "semi-private",
                                _ => "public",
                            };
                            let addrs: Vec<String> = ask.source.bases(&d.definition).into_iter().map(|a| sources::redact_url(&a)).collect();
                            ("site", privacy, sources::is_ours(&ask.source.id), addrs)
                        }
                        How::Feed => {
                            let kind = if ask.source.feed_kind == "rss" { "rss" } else { "torznab" };
                            let addrs = if ask.source.address.is_empty() { Vec::new() } else { vec![sources::redact_url(&ask.source.address)] };
                            (kind, "public", false, addrs)
                        }
                    };
                    let health = if self.seek.testing.contains(&ask.source.id) {
                        serde_json::json!({ "status": "testing" })
                    } else if ask.lacks_login() {
                        serde_json::json!({ "status": "needs_login" })
                    } else {
                        match self.seek.went.get(&ask.source.id) {
                            Some(Ok(n)) => serde_json::json!({ "status": "ok", "results": n }),
                            Some(Err(why)) => serde_json::json!({ "status": "error", "reason": why.text() }),
                            None => serde_json::json!({ "status": "untested" }),
                        }
                    };
                    serde_json::json!({
                        "id": ask.source.id,
                        "name": ask.name,
                        "kind": kind,
                        "privacy": privacy,
                        "verified": verified,
                        "enabled": !ask.source.off,
                        "lacks_login": ask.lacks_login(),
                        "addresses": addresses,
                        "health": health,
                    })
                }).collect();
                let enabled = list.iter().filter(|s| s["enabled"] == true && s["lacks_login"] == false).count();
                return Ok(serde_json::json!({
                    "count": list.len(),
                    "enabled": enabled,
                    "sources": list,
                }));
            }
            Act::TrackersFetch { .. } | Act::SourcesImport { .. } | Act::SourcesAddFeed { .. } => {
                // Handled asynchronously in Part::background_obey so network and disk I/O never block the UI thread.
                return Err(Refusal::Failed("command requires async execution".into()));
            }
            Act::Give { folder } => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: !folder, prompt: Some(t!("Compartilhar").into()) });
                cx.spawn(async move |this, cx| if let Some(paths) = chosen(&this, asked, cx).await {
                    let _ = this.update(cx, |this, cx| paths.into_iter().for_each(|p| this.offer(p, cx)));
                }).detach();
            }
            Act::CopyLink { id } => if let Some(link) = self.give.engine.as_ref().and_then(|e| e.magnet(&id)) {
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                cx.emit(Note::Done(t!("Link copiado").into()));
            },
            Act::SaveFile { id } => {
                let Some(bytes) = self.give.engine.as_ref().and_then(|e| e.bytes(&id)) else { return done() };
                let name = self.items.iter().find(|i| i.id == id).map(|i| format!("{}.torrent", link::safe_name(&i.name))).unwrap_or_default();
                let asked = cx.prompt_for_new_path(&self.kept.folder(), Some(&name));
                cx.spawn(async move |this, cx| {
                    let Some(to) = chosen(&this, asked, cx).await else { return };
                    let _ = this.update(cx, |_, cx| job(cx, move || fs::write(to, bytes), |_, wrote, cx| match wrote {
                        Ok(()) => cx.emit(Note::Done(t!("Arquivo .torrent salvo").into())),
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O arquivo não foi salvo: {e}")))),
                    }));
                }).detach();
            }
            Act::Near { id } => if let Some(path) = self.items.iter().find(|i| i.id == id).map(|i| i.path.clone()) {
                launch(cx, move || -> Result<(), String> {
                    let program = near().ok_or("not installed")?;
                    apps::start(std::process::Command::new(program).arg(path)).map_err(|e| e.to_string())
                });
            },
            Act::Accept { on } => self.accept(on, cx),
            // The others are seen to before.
            _ => {}
        }
        done()
    }

    pub(crate) fn sync_trackers_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Pane::Trackers(t)) = &mut self.seek.pane {
            let text = self.seek.kept.trackers.join("\n");
            t.field.update(cx, |f, cx| f.set_value(text, window, cx));
            t.policy = self.seek.kept.tracker_policy;
        }
    }

    pub(crate) fn apply_trackers_set(
        &self,
        kept: &mut sources::Kept,
        mode: &str,
        incoming: &[String],
        policy: Option<sources::TrackerPolicy>,
    ) -> Result<serde_json::Value, Refusal> {
        let mut added = 0usize;
        let mut removed = 0usize;
        match mode {
            "merge" => {
                let valid = trackers::validate_public_list(incoming, trackers::MAX_BATCH).map_err(Refusal::Wrong)?;
                let (merged, count) = trackers::merge_trackers(&kept.trackers, &valid, trackers::MAX_TRACKERS);
                added = count;
                kept.trackers = merged;
            }
            "replace" => {
                let valid = trackers::validate_public_list(incoming, trackers::MAX_TRACKERS).map_err(Refusal::Wrong)?;
                removed = kept.trackers.iter().filter(|t| !valid.contains(t)).count();
                added = valid.iter().filter(|t| !kept.trackers.contains(t)).count();
                kept.trackers = valid;
            }
            "remove" => {
                let targets: HashSet<String> = incoming.iter().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
                let before = kept.trackers.len();
                kept.trackers.retain(|t| !targets.contains(t));
                removed = before.saturating_sub(kept.trackers.len());
            }
            other => return Err(Refusal::Wrong(format!("mode must be 'merge', 'replace', or 'remove', got '{other}'"))),
        }
        if let Some(p) = policy {
            kept.tracker_policy = p;
        }
        Ok(serde_json::json!({
            "mode": mode,
            "added": added,
            "removed": removed,
            "total": kept.trackers.len(),
            "policy": kept.tracker_policy.as_str(),
            "trackers": kept.trackers,
        }))
    }
}

/// The suite's program that sends to devices nearby, when it is here.
pub fn near() -> Option<PathBuf> {
    apps::beside("nearby.exe", "Nearby.exe")
}
