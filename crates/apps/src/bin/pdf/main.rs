//! Aversum Documentos — Universal Document Reader.
//!
//! Reads PDF (with OCR, forms, printing, links, and selection), Markdown (GFM, Mermaid diagrams,
//! LaTeX math, GitHub alerts, YAML frontmatter, footnotes, syntax highlighting, live reload),
//! Jupyter notebooks (`.ipynb`), Word (`.docx`), EPUB, ODT, PowerPoint/ODP slides, XLSX/ODS/CSV
//! spreadsheets, RTF, HTML, CBZ comics, standalone SVGs, and source/text files in tabs.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod layout;
mod rich_view;
mod sheet_view;
mod slides_view;
mod work;

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use apps::name_of;
use apps::pdf_text::{Found, Heading, Link, Target, boxes, find};
use docs::{ComicBook, Format, LoadedDocument, SvgDocument};
use gpui::{
    AppContext, Bounds, ClipboardItem, ExternalPaths, Focusable, FontWeight, InteractiveElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, RenderImage, ScrollHandle,
    StatefulInteractiveElement, Task, canvas, img, point,
};
use kit::{
    Badge, Banner, Icon, InputEvent, Palette, ScrollArea, Spinner, Split, empty_state, password_field, text_input, toolbar,
    tokens::{radius, space, typography},
};
use layout::{LEAST, Layout, MOST, Zoom};
use notify::{RecursiveMode, Watcher};
use rf_win::ocr::{At, Text};
use rich_view::{Lightbox, RichState, render_rich, to_render_image};
use serde::{Deserialize, Serialize};
use sheet_view::{SheetState, render_sheet};
use slides_view::{SlidesState, render_slides};
use suite::prelude::*;
use work::{POINT, Said, Work};

acts! {
    Choose,
    Open { path: String },
    Unlock,
    Page { number: usize },
    ZoomIn(bool),
    Fit { page: bool },
    Find { text: String },
    Step { back: bool },
    Copy,
    SelectAll,
    Outline(bool),
    Fill,
    Print,
    Read { page: usize },
    Reveal,
    // Documentos multi-tab and multi-format actions (UI only).
    NewTab,
    SelectTab(usize),
    CloseTab(usize),
    ReopenTab,
    ToggleSource,
    CycleWidth,
    ToggleBookmark,
    NavBack,
    NavForward,
    OpenInEditor,
    ExportHtml,
    CloseLightbox,
    LightboxZoom(bool),
    JumpBlock(usize),
    SelectSlide(usize),
    ToggleSlideNotes,
    ToggleSlideContinuous,
    SelectSheet(usize),
}

const KEEP: usize = 3;
const REMEMBERED: usize = 200;
const RECENTS_MAX: usize = 16;

type Place = (usize, At);

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Bookmark {
    path: PathBuf,
    /// Page index (PDF/CBZ), block index (Rich), or slide index (Slides).
    location: usize,
    label: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Where each PDF file was left, the last one last.
    places: Vec<(PathBuf, usize, f32)>,
    recents: Vec<PathBuf>,
    bookmarks: Vec<Bookmark>,
    outline: bool,
}

impl Kept {
    fn leave(&mut self, place: (PathBuf, usize, f32)) {
        self.places.retain(|p| p.0 != place.0);
        self.places.push(place);
        self.places.drain(..self.places.len().saturating_sub(REMEMBERED));
    }

    fn note_recent(&mut self, path: &Path) {
        self.recents.retain(|p| p != path);
        self.recents.insert(0, path.to_path_buf());
        self.recents.truncate(RECENTS_MAX);
    }

    fn toggle_bookmark(&mut self, path: &Path, location: usize, label: String) -> bool {
        if let Some(pos) = self.bookmarks.iter().position(|b| b.path == path && b.location == location) {
            self.bookmarks.remove(pos);
            false
        } else {
            self.bookmarks.push(Bookmark { path: path.to_path_buf(), location, label });
            true
        }
    }
}

enum Stage {
    Empty,
    Opening,
    Locked { again: bool },
    Failed(String),
    Open,
}

struct Page {
    text: Text,
    links: Vec<Link>,
}

enum DocContent {
    None,
    Pdf,
    Rich(RichState),
    Slides(SlidesState),
    Sheet(SheetState),
    Comic {
        book: ComicBook,
        page: usize,
        image: Option<Arc<RenderImage>>,
        loading: bool,
    },
    Svg {
        doc: Arc<SvgDocument>,
        image: Option<Arc<RenderImage>>,
        zoom: f32,
        show_source: bool,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Over {
    Nothing,
    Text,
    Link,
}

struct DocTab {
    path: Option<PathBuf>,
    format: Option<Format>,
    stage: Stage,
    content: DocContent,
    // PDF-specific state (kept directly on the tab so switching tabs preserves every page/zoom/selection).
    password: Option<String>,
    work: Option<Work>,
    _said: Option<Task<()>>,
    sizes: Vec<(f32, f32)>,
    zoom: Zoom,
    layout: Layout,
    scroll: ScrollHandle,
    room: Rc<Cell<Option<Bounds<Pixels>>>>,
    goal: Option<(usize, f32)>,
    pictures: HashMap<usize, (u32, Arc<RenderImage>)>,
    asked: HashSet<(usize, u32)>,
    pages: BTreeMap<usize, Page>,
    headings: Rc<Vec<Heading>>,
    form: bool,
    found: BTreeMap<usize, Vec<Found>>,
    hit: Option<(usize, usize)>,
    selected: Option<(Place, Place)>,
    over: Over,
    // Relative-link navigation history for Rich documents.
    nav_back: Vec<PathBuf>,
    nav_forward: Vec<PathBuf>,
    load_gen: u64,
}

impl DocTab {
    fn empty() -> Self {
        Self {
            path: None,
            format: None,
            stage: Stage::Empty,
            content: DocContent::None,
            password: None,
            work: None,
            _said: None,
            sizes: Vec::new(),
            zoom: Zoom::Width,
            layout: Layout::default(),
            scroll: ScrollHandle::new(),
            room: Rc::default(),
            goal: None,
            pictures: HashMap::new(),
            asked: HashSet::new(),
            pages: BTreeMap::new(),
            headings: Rc::default(),
            form: false,
            found: BTreeMap::new(),
            hit: None,
            selected: None,
            over: Over::Nothing,
            nav_back: Vec::new(),
            nav_forward: Vec::new(),
            load_gen: 0,
        }
    }

    fn label(&self) -> String {
        if let Some(path) = &self.path {
            return name_of(path);
        }
        t!("Nova aba").into()
    }

    fn has_outline(&self, bookmarks_len: usize) -> bool {
        if bookmarks_len > 0 {
            return true;
        }
        match &self.content {
            DocContent::Pdf => !self.headings.is_empty(),
            DocContent::Rich(r) => !r.doc.outline.is_empty(),
            DocContent::Slides(s) => !s.deck.slides.is_empty(),
            DocContent::Comic { book, .. } => !book.pages.is_empty(),
            _ => false,
        }
    }

    fn clear(&mut self, cx: &mut Context<Pdf>) {
        (self.work, self._said, self.goal, self.hit, self.selected) = (None, None, None, None, None);
        for (_, (_, picture)) in self.pictures.drain() {
            cx.drop_image(picture, None);
        }
        self.asked.clear();
        self.pages.clear();
        self.found.clear();
        self.sizes.clear();
        self.layout = Layout::default();
        self.headings = Rc::default();
        self.form = false;
        self.content = DocContent::None;
        self.scroll.set_offset(Point::default());
    }

    fn page(&self) -> usize {
        self.layout.at(self.top() + self.room.get().map_or(0., |b| f32::from(b.size.height)) / 3.)
    }

    fn top(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    fn scroll_to(&self, x: f32, y: f32) {
        let room = self.room.get().map_or((0., 0.), |b| (f32::from(b.size.width), f32::from(b.size.height)));
        let x = x.clamp(0., (self.layout.width - room.0).max(0.));
        let y = y.clamp(0., (self.layout.height - room.1).max(0.));
        self.scroll.set_offset(point(px(-x), px(-y)));
    }
}

pub struct Pdf {
    tabs: Vec<DocTab>,
    active: usize,
    closed_tabs: Vec<PathBuf>,
    wanted: String,
    dragging: bool,
    printing: Option<String>,
    kept: Kept,
    left: Vec<(PathBuf, usize, f32)>,
    outlined: bool,
    dirty_kept: bool,
    lightbox: Option<Lightbox>,
    _watcher: Option<notify::RecommendedWatcher>,
    watched_path: Option<PathBuf>,
    browser: Option<PathBuf>,
    editor: Option<PathBuf>,
    asset_tx: futures::channel::mpsc::UnboundedSender<(usize, u64, String, rich_view::RenderedAsset)>,
    search: Entity<InputState>,
    number: Entity<InputState>,
    secret: Entity<InputState>,
    focus: gpui::FocusHandle,
    _heard: Vec<gpui::Subscription>,
}

impl EventEmitter<Note> for Pdf {}

fn ordered((a, b): (Place, Place)) -> (Place, Place) {
    if a <= b { (a, b) } else { (b, a) }
}

fn part_in(page: usize, text: &Text, selected: (Place, Place)) -> Option<Found> {
    let (a, b) = ordered(selected);
    let (first, last) = text.bounds()?;
    let from = if page == a.0 { a.1 } else { first };
    let to = if page == b.0 { b.1 } else { last };
    (a.0 <= page && page <= b.0 && from <= to).then_some(Found { from, to, start: 0., end: 1. })
}

fn is_pdf_ext(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn is_web_url(url: &str) -> bool {
    let u = url.trim_start();
    u.split_once(':').is_some_and(|(s, _)| ["http", "https", "mailto"].iter().any(|k| s.eq_ignore_ascii_case(k)))
}

impl Pdf {
    fn tab(&self) -> &DocTab {
        &self.tabs[self.active.min(self.tabs.len() - 1)]
    }

    fn tab_mut(&mut self) -> &mut DocTab {
        let idx = self.active.min(self.tabs.len() - 1);
        &mut self.tabs[idx]
    }

    fn watch_active(&mut self, cx: &mut Context<Self>) {
        let target = self.tab().path.clone().filter(|_| matches!(self.tab().content, DocContent::Rich(_) | DocContent::Svg { .. } | DocContent::Sheet(_)));
        if target == self.watched_path {
            return;
        }
        self._watcher = None;
        self.watched_path = target.clone();
        let Some(path) = target else { return };
        let Some(parent) = path.parent().map(Path::to_path_buf) else { return };
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let wanted = path.clone();
        let Ok(mut watcher) = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && ev.paths.iter().any(|p| p == &wanted)
                && matches!(ev.kind, notify::EventKind::Modify(_) | notify::EventKind::Create(_))
            {
                let _ = tx.unbounded_send(());
            }
        }) else {
            return;
        };
        if watcher.watch(&parent, RecursiveMode::NonRecursive).is_ok() {
            self._watcher = Some(watcher);
            let tab_path = path;
            cx.spawn(async move |this, cx| {
                use futures::StreamExt;
                let mut last = Instant::now() - Duration::from_secs(1);
                while rx.next().await.is_some() {
                    if last.elapsed() < Duration::from_millis(300) {
                        continue;
                    }
                    last = Instant::now();
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                    let target = tab_path.clone();
                    let alive = this.update(cx, |this, cx| {
                        if this.tab().path.as_ref() == Some(&target) {
                            this.open_in_tab(this.active, target.clone(), None, false, cx);
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
    }

    fn open(&mut self, path: PathBuf, password: Option<String>, cx: &mut Context<Self>) {
        self.open_in_tab(self.active, path, password, true, cx);
    }

    fn open_new_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if matches!(self.tab().stage, Stage::Empty) && self.tab().path.is_none() {
            self.open(path, None, cx);
            return;
        }
        if let Some(existing) = self.tabs.iter().position(|t| t.path.as_deref() == Some(path.as_path())) {
            self.active = existing;
            self.watch_active(cx);
            cx.notify();
            return;
        }
        self.tabs.push(DocTab::empty());
        let idx = self.tabs.len() - 1;
        self.active = idx;
        self.open_in_tab(idx, path, None, true, cx);
    }

    fn open_in_tab(&mut self, idx: usize, path: PathBuf, password: Option<String>, record_recent: bool, cx: &mut Context<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if idx >= self.tabs.len() {
            return;
        }
        self.leave_place_for(idx);
        if record_recent {
            self.kept.note_recent(&path);
            self.dirty_kept = true;
        }
        let format = if is_pdf_ext(&path) {
            Format::Pdf
        } else {
            docs::detect_format(&path, &[]).unwrap_or(Format::Code)
        };
        let tab = &mut self.tabs[idx];
        tab.load_gen += 1;
        let load_id = tab.load_gen;
        tab.clear(cx);
        tab.path = Some(path.clone());
        tab.format = Some(format);
        tab.stage = Stage::Opening;
        tab.password = password.clone();

        if format == Format::Pdf {
            tab.goal = self.kept.places.iter().find(|p| p.0 == path).map(|p| (p.1, p.2));
            let (work, mut said) = Work::start(path, password);
            tab.work = Some(work);
            tab.content = DocContent::Pdf;
            tab._said = Some(cx.spawn(async move |this, cx| {
                use futures::StreamExt;
                while let Some(one) = said.next().await {
                    if this.update(cx, |this, cx| this.hear_pdf(idx, load_id, one, cx)).is_err() {
                        return;
                    }
                }
            }));
        } else {
            let p_clone = path.clone();
            let dark = Palette::get(cx).dark;
            let wanted = self.wanted.clone();
            cx.spawn(async move |this, cx| {
                let loaded = cx.background_spawn(async move {
                    let mut head = [0u8; 8];
                    if let Ok(mut f) = std::fs::File::open(&p_clone) {
                        use std::io::Read;
                        let n = f.read(&mut head).unwrap_or(0);
                        if head[..n].starts_with(b"%PDF-") {
                            return Ok(None);
                        }
                    }
                    docs::load_document(&p_clone).map(Some)
                }).await;
                let _ = this.update(cx, |this, cx| {
                    let Some(tab) = this.tabs.get_mut(idx) else { return };
                    if tab.load_gen != load_id {
                        return;
                    }
                    match loaded {
                        Ok(None) => {
                            let path = tab.path.clone().unwrap();
                            let pw = tab.password.clone();
                            tab.format = Some(Format::Pdf);
                            tab.goal = this.kept.places.iter().find(|p| p.0 == path).map(|p| (p.1, p.2));
                            let (work, mut said) = Work::start(path, pw);
                            tab.work = Some(work);
                            tab.content = DocContent::Pdf;
                            tab._said = Some(cx.spawn(async move |this, cx| {
                                use futures::StreamExt;
                                while let Some(one) = said.next().await {
                                    if this.update(cx, |this, cx| this.hear_pdf(idx, load_id, one, cx)).is_err() {
                                        return;
                                    }
                                }
                            }));
                        }
                        Ok(Some((fmt, doc))) => {
                            tab.format = Some(fmt);
                            tab.stage = Stage::Open;
                            match doc {
                                LoadedDocument::Rich(rich) => {
                                    let base = tab.path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf));
                                    let hits = if wanted.trim().is_empty() {
                                        Vec::new()
                                    } else {
                                        docs::search_document(&LoadedDocument::Rich(rich.clone()), &wanted)
                                    };
                                    let mut state = RichState::new(rich, base, dark);
                                    if !hits.is_empty() {
                                        state.hit = Some(0);
                                        state.hits = hits;
                                    }
                                    tab.content = DocContent::Rich(state);
                                }
                                LoadedDocument::Slides(deck) => {
                                    tab.content = DocContent::Slides(SlidesState::new(deck));
                                }
                                LoadedDocument::Sheet(sheet) => {
                                    let hits = if wanted.trim().is_empty() {
                                        Vec::new()
                                    } else {
                                        docs::search_document(&LoadedDocument::Sheet(sheet.clone()), &wanted)
                                    };
                                    let mut state = SheetState::new(sheet);
                                    if !hits.is_empty() {
                                        state.hit = Some(0);
                                        state.hits = hits;
                                    }
                                    tab.content = DocContent::Sheet(state);
                                }
                                LoadedDocument::Comic(book) => {
                                    tab.content = DocContent::Comic { book, page: 0, image: None, loading: false };
                                    this.load_comic_page(idx, 0, cx);
                                }
                                LoadedDocument::Svg(svg_doc) => {
                                    let src = svg_doc.source.clone();
                                    tab.content = DocContent::Svg { doc: Arc::new(svg_doc), image: None, zoom: 1.0, show_source: false };
                                    this.render_svg_tab(idx, load_id, src, cx);
                                }
                            }
                            this.watch_active(cx);
                        }
                        Err(e) => tab.stage = Stage::Failed(format!("{e:#}")),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn load_comic_page(&mut self, tab_idx: usize, page: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(tab_idx) else { return };
        let load_id = tab.load_gen;
        let DocContent::Comic { book, page: cur, loading, .. } = &mut tab.content else { return };
        if book.pages.is_empty() {
            return;
        }
        let target = page.min(book.pages.len() - 1);
        *cur = target;
        *loading = true;
        let path = book.path.clone();
        let entry = book.pages[target].clone();
        cx.spawn(async move |this, cx| {
            let decoded = cx
                .background_spawn(async move {
                    docs::office::load_comic_page(&path, &entry)
                        .map_err(|e| format!("{e:#}"))
                        .and_then(|bytes| docs::svg_render::decode_image_bgra(&bytes, Some(2400)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(tab) = this.tabs.get_mut(tab_idx) else { return };
                if tab.load_gen != load_id {
                    return;
                }
                if let DocContent::Comic { page: cur, image, loading, .. } = &mut tab.content
                    && *cur == target
                {
                    *loading = false;
                    if let Ok(raster) = decoded {
                        *image = to_render_image(raster);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_svg_tab(&mut self, tab_idx: usize, load_id: u64, source: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let raster = cx.background_spawn(async move { docs::svg_render::render_svg_bgra(&source, 1.5, Some(2400)) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(tab) = this.tabs.get_mut(tab_idx) else { return };
                if tab.load_gen != load_id {
                    return;
                }
                if let DocContent::Svg { image, .. } = &mut tab.content
                    && let Ok(r) = raster
                {
                    *image = to_render_image(r);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn leave_place_for(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get(idx) else { return };
        if let (Some(path), Stage::Open, DocContent::Pdf) = (&tab.path, &tab.stage, &tab.content) {
            let (page, share) = tab.layout.mark(tab.top());
            let place = (path.clone(), page, share);
            self.kept.leave(place.clone());
            self.left.push(place);
            self.dirty_kept = true;
        }
    }

    fn hear_pdf(&mut self, idx: usize, load_id: u64, said: Said, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(idx) else { return };
        if tab.load_gen != load_id {
            return;
        }
        let wanted = self.wanted.clone();
        match said {
            Said::Opened(sizes) if sizes.is_empty() => tab.stage = Stage::Failed(t!("Ele não tem páginas.").into()),
            Said::Opened(sizes) => (tab.sizes, tab.stage) = (sizes, Stage::Open),
            Said::Locked => {
                tab.stage = Stage::Locked { again: tab.password.is_some() };
                tab.password = None;
            }
            Said::Failed(why) => tab.stage = Stage::Failed(why),
            Said::Sizes { from, sizes } => {
                if let Some(part) = tab.sizes.get_mut(from..from + sizes.len())
                    && *part != *sizes
                {
                    part.copy_from_slice(&sizes);
                } else {
                    return;
                }
            }
            Said::Drawn { page, width, picture } => {
                tab.asked.remove(&(page, width));
                let Some(picture) = apps::icons::to_image(picture) else { return };
                if let Some((_, old)) = tab.pictures.insert(page, (width, picture)) {
                    cx.drop_image(old, None);
                }
            }
            Said::About { headings, form } => (tab.headings, tab.form) = (Rc::new(headings), form),
            Said::Read { page, text, links } => {
                let found = find(&text, &wanted);
                tab.pages.insert(page, Page { text, links });
                if !found.is_empty() {
                    tab.found.insert(page, found);
                    if tab.hit.is_none() {
                        self.first_hit_pdf();
                    }
                } else if wanted.is_empty() && tab.over == Over::Nothing {
                    return;
                }
            }
        }
        cx.notify();
    }

    fn look_for(&mut self, text: String, cx: &mut Context<Self>) {
        if text == self.wanted {
            return;
        }
        self.wanted = text.clone();
        match &mut self.tabs[self.active].content {
            DocContent::Pdf => {
                let tab = self.tab_mut();
                tab.hit = None;
                tab.found = tab.pages.iter().map(|(n, p)| (*n, find(&p.text, &text))).filter(|(_, f)| !f.is_empty()).collect();
                self.first_hit_pdf();
            }
            DocContent::Rich(rich) => {
                rich.hits = if text.trim().is_empty() {
                    Vec::new()
                } else {
                    docs::search_document(&LoadedDocument::Rich((*rich.doc).clone()), &text)
                };
                rich.hit = (!rich.hits.is_empty()).then_some(0);
            }
            DocContent::Slides(slides) => {
                let hits = if text.trim().is_empty() {
                    Vec::new()
                } else {
                    docs::search_document(&LoadedDocument::Slides((*slides.deck).clone()), &text)
                };
                if let Some(first) = hits.first() {
                    slides.current = first.location;
                }
            }
            DocContent::Sheet(sheet) => {
                sheet.hits = if text.trim().is_empty() {
                    Vec::new()
                } else {
                    docs::search_document(&LoadedDocument::Sheet((*sheet.doc).clone()), &text)
                };
                sheet.hit = (!sheet.hits.is_empty()).then_some(0);
                if let Some(first) = sheet.hits.first() {
                    sheet.active = first.location;
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn first_hit_pdf(&mut self) {
        let from = self.tab().page();
        if let Some(page) = self.tab().found.range(from..).next().or_else(|| self.tab().found.iter().next()).map(|f| *f.0) {
            self.tab_mut().hit = Some((page, 0));
            self.show_hit_pdf();
        }
    }

    fn step(&mut self, back: bool) {
        match &mut self.tabs[self.active].content {
            DocContent::Pdf => {
                let tab = self.tab();
                let Some((page, i)) = tab.hit else { return self.first_hit_pdf() };
                let here = tab.found.get(&page).map_or(0, Vec::len);
                let next = if back {
                    match i.checked_sub(1) {
                        Some(i) => Some((page, i)),
                        None => tab.found.range(..page).next_back().or_else(|| tab.found.iter().next_back()).map(|(p, f)| (*p, f.len() - 1)),
                    }
                } else if i + 1 < here {
                    Some((page, i + 1))
                } else {
                    tab.found.range(page + 1..).next().or_else(|| tab.found.iter().next()).map(|(p, _)| (*p, 0))
                };
                self.tab_mut().hit = next;
                self.show_hit_pdf();
            }
            DocContent::Rich(rich) => {
                if rich.hits.is_empty() {
                    return;
                }
                let n = rich.hits.len();
                let cur = rich.hit.unwrap_or(0);
                rich.hit = Some(if back { (cur + n - 1) % n } else { (cur + 1) % n });
            }
            DocContent::Sheet(sheet) => {
                if sheet.hits.is_empty() {
                    return;
                }
                let n = sheet.hits.len();
                let cur = sheet.hit.unwrap_or(0);
                let next = if back { (cur + n - 1) % n } else { (cur + 1) % n };
                sheet.hit = Some(next);
                sheet.active = sheet.hits[next].location;
            }
            _ => {}
        }
    }

    fn show_hit_pdf(&mut self) {
        let tab = self.tab();
        let Some((n, i)) = tab.hit else { return };
        let (Some(page), Some(found), Some(at), Some(room)) = (tab.pages.get(&n), tab.found.get(&n).and_then(|f| f.get(i)), tab.layout.pages.get(n), tab.room.get()) else { return };
        let Some([x, y, w, h]) = boxes(&page.text, *found).first().map(|b| b.map(|v| v * tab.layout.zoom / POINT)) else { return };
        let (x, y) = (at[0] + x, at[1] + y);
        let (left, top) = (-f32::from(tab.scroll.offset().x), tab.top());
        let (wide, tall) = (f32::from(room.size.width), f32::from(room.size.height));
        let to_x = if x < left || x + w > left + wide { x - wide / 3. } else { left };
        let to_y = if y < top || y + h > top + tall { y - tall / 3. } else { top };
        tab.scroll_to(to_x, to_y);
    }

    fn count(&self) -> (usize, usize) {
        match &self.tab().content {
            DocContent::Pdf => {
                let tab = self.tab();
                let before: usize = tab.hit.map_or(0, |(page, i)| tab.found.range(..page).map(|f| f.1.len()).sum::<usize>() + i + 1);
                (before, tab.found.values().map(Vec::len).sum())
            }
            DocContent::Rich(rich) => (rich.hit.map_or(0, |i| i + 1), rich.hits.len()),
            DocContent::Sheet(sheet) => (sheet.hit.map_or(0, |i| i + 1), sheet.hits.len()),
            _ => (0, 0),
        }
    }

    fn current_location(&self) -> (usize, String) {
        let tab = self.tab();
        match &tab.content {
            DocContent::Pdf => {
                let p = tab.page();
                (p, tf!("Página {}", p + 1))
            }
            DocContent::Slides(s) => (s.current, tf!("Slide {}", s.current + 1)),
            DocContent::Comic { page, .. } => (*page, tf!("Página {}", page + 1)),
            DocContent::Sheet(s) => (s.active, s.doc.sheets.get(s.active).map_or_else(|| "1".into(), |sh| sh.name.clone())),
            _ => (0, t!("Início").into()),
        }
    }

    fn under(&self, at: Point<Pixels>) -> Option<(usize, f32, f32)> {
        let tab = self.tab();
        let from = tab.room.get()?.origin + tab.scroll.offset();
        let (x, y) = (f32::from(at.x - from.x), f32::from(at.y - from.y));
        let page = tab.layout.at(y);
        let [left, top, ..] = *tab.layout.pages.get(page)?;
        let k = POINT / tab.layout.zoom;
        Some((page, (x - left) * k, (y - top) * k))
    }

    fn link(&self, at: Point<Pixels>) -> Option<&Target> {
        let (page, x, y) = self.under(at)?;
        self.tab().pages.get(&page)?.links.iter().find(|l| (l.at[0]..l.at[0] + l.at[2]).contains(&x) && (l.at[1]..l.at[1] + l.at[3]).contains(&y)).map(|l| &l.to)
    }

    fn press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if let Some(to) = self.link(e.position).cloned() {
            match to {
                Target::Page(n) => self.go(n),
                Target::Address(address) => cx.open_url(&address),
            }
            return cx.notify();
        }
        self.tab_mut().selected = None;
        if let Some((page, x, y)) = self.under(e.position)
            && let Some(text) = self.tab().pages.get(&page).map(|p| &p.text)
        {
            if e.click_count >= 2 {
                self.tab_mut().selected = text.word_under(x, y, 2.).map(|w| {
                    let last = text.lines[w.0].len() - 1;
                    if e.click_count == 2 { ((page, w), (page, w)) } else { ((page, (w.0, 0)), (page, (w.0, last))) }
                });
            } else {
                self.dragging = true;
            }
        }
        cx.notify();
    }

    fn moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.dragging && e.pressed_button == Some(MouseButton::Left) {
            if let Some(room) = self.tab().room.get() {
                let by = f32::from((e.position.y - room.bottom()).max(px(0.)) + (e.position.y - room.top()).min(px(0.)));
                if by != 0. {
                    let tab = self.tab();
                    tab.scroll_to(-f32::from(tab.scroll.offset().x), tab.top() + by);
                }
            }
            let place = self.under(e.position).and_then(|(page, x, y)| Some((page, self.tab().pages.get(&page)?.text.nearest(x, y)?)));
            if let Some(place) = place {
                let from = self.tab().selected.map_or(place, |s| s.0);
                if self.tab().selected != Some((from, place)) {
                    self.tab_mut().selected = Some((from, place));
                    cx.notify();
                }
            }
            return;
        }
        self.dragging = false;
        let over = if self.link(e.position).is_some() {
            Over::Link
        } else if self.under(e.position).is_some_and(|(page, x, y)| self.tab().pages.get(&page).is_some_and(|p| p.text.word_under(x, y, 3.).is_some())) {
            Over::Text
        } else {
            Over::Nothing
        };
        if self.tab().over != over {
            self.tab_mut().over = over;
            cx.notify();
        }
    }

    fn selection(&self) -> Option<String> {
        let tab = self.tab();
        let selected = tab.selected?;
        let (a, b) = ordered(selected);
        let parts = tab.pages.range(a.0..=b.0).filter_map(|(n, p)| part_in(*n, &p.text, selected).map(|f| p.text.between(f.from, f.to)));
        Some(parts.collect::<Vec<_>>().join("\r\n")).filter(|t| !t.is_empty())
    }

    fn go(&mut self, page: usize) {
        let tab_idx = self.active;
        match &self.tabs[tab_idx].content {
            DocContent::Pdf => {
                let tab = &mut self.tabs[tab_idx];
                let page = page.min(tab.sizes.len().saturating_sub(1));
                tab.goal = Some((page, -layout::GAP / tab.layout.pages.get(page).map_or(1000., |p| p[3])));
            }
            DocContent::Comic { book, .. } => {
                if page < book.pages.len() {
                    let _ = page;
                }
            }
            _ => {}
        }
    }

    fn handle_rich_link(&mut self, url: String, cx: &mut Context<Self>) {
        if url.starts_with('#') {
            return;
        }
        if is_web_url(&url) {
            cx.open_url(&url);
            return;
        }
        let Some(current) = self.tab().path.clone() else { return };
        let Some(parent) = current.parent() else { return };
        let candidate = parent.join(url.split('#').next().unwrap_or(&url));
        if candidate.is_file() {
            let idx = self.active;
            self.tabs[idx].nav_back.push(current);
            self.tabs[idx].nav_forward.clear();
            self.open_in_tab(idx, candidate, None, true, cx);
        } else {
            cx.open_url(&url);
        }
    }

    fn export_svg(&mut self, svg: String, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_new_path(std::env::current_dir().unwrap_or_default().as_path(), Some("diagram.svg"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = asked.await {
                let res = cx.background_spawn(async move { std::fs::write(&dest, svg.as_bytes()) }).await;
                let _ = this.update(cx, |_, cx| match res {
                    Ok(()) => cx.emit(Note::Done(t!("SVG exportado.").into())),
                    Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
                });
            }
        })
        .detach();
    }

    fn export_html(&mut self, cx: &mut Context<Self>) -> Outcome {
        let DocContent::Rich(rich) = &self.tab().content else {
            return failed(t!("Exportar HTML está disponível para documentos estruturados."));
        };
        let doc = (*rich.doc).clone();
        let dark = Palette::get(cx).dark;
        let default_name = self.tab().path.as_ref().and_then(|p| p.file_stem()).map(|s| format!("{}.html", s.to_string_lossy())).unwrap_or_else(|| "document.html".into());
        let start_dir = self.tab().path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let asked = cx.prompt_for_new_path(&start_dir, Some(&default_name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = asked.await {
                let res = cx.background_spawn(async move {
                    let html = docs::export_html(&doc, dark);
                    std::fs::write(&dest, html.as_bytes())
                }).await;
                let _ = this.update(cx, |_, cx| match res {
                    Ok(()) => cx.emit(Note::Done(t!("HTML exportado.").into())),
                    Err(e) => cx.emit(Note::Refused(Refusal::Failed(e.to_string()))),
                });
            }
        })
        .detach();
        done()
    }

    fn print(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let tab = self.tab();
        let (Some(path), Stage::Open, DocContent::Pdf, None) = (tab.path.clone(), &tab.stage, &tab.content, &self.printing) else {
            return Err(Refusal::Failed(t!("Não há o que imprimir agora.").into()));
        };
        let (owner, password, count) = (kit::hwnd(window), tab.password.clone(), tab.sizes.len() as u32);
        self.printing = Some(t!("Escolhendo a impressora").into());
        let (say, mut said) = futures::channel::mpsc::unbounded();
        let work = move || -> anyhow::Result<bool> {
            let Some(job) = rf_win::print::ask(owner, count) else { return Ok(false) };
            let pdf = rf_win::look::pdf::Pdf::open(&path, password.as_deref())?;
            let all = job.pages.1 - job.pages.0 + 1;
            let go_on = |done: u32| say.unbounded_send(tf!("Imprimindo {} de {all}", done % all + 1)).is_ok();
            job.run(&name_of(&path), None, |n| pdf.page_size(n), |n, width| pdf.render_up_to(n, width, rf_win::look::pdf::MAX_EXPORT_WIDTH), go_on)
        };
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(step) = said.next().await {
                let _ = this.update(cx, |this, cx| {
                    this.printing = Some(step);
                    cx.notify();
                });
            }
        })
        .detach();
        job(cx, work, |this, printed, cx| {
            this.printing = None;
            match printed {
                Ok(true) => cx.emit(Note::Done(t!("Enviado para a impressora.").into())),
                Ok(false) => {}
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("Não foi impresso: {e:#}").into()))),
            }
        });
        done()
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (k, m) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        if k == "escape" && self.lightbox.is_some() {
            self.lightbox = None;
            cx.stop_propagation();
            return cx.notify();
        }
        let here = self.focus.is_focused(window);
        let tall = self.tab().room.get().map_or(600., |b| f32::from(b.size.height));
        let mut by = |y: f32| {
            let tab = self.tab();
            tab.scroll_to(-f32::from(tab.scroll.offset().x), tab.top() + y);
            cx.notify();
            cx.stop_propagation();
        };
        let act = match (k, m.control, m.shift) {
            ("o", true, false) => Act::Choose,
            ("t", true, false) => Act::NewTab,
            ("t", true, true) => Act::ReopenTab,
            ("w", true, false) if self.tabs.len() > 1 => Act::CloseTab(self.active),
            ("tab", true, false) if self.tabs.len() > 1 => Act::SelectTab((self.active + 1) % self.tabs.len()),
            ("tab", true, true) if self.tabs.len() > 1 => Act::SelectTab((self.active + self.tabs.len() - 1) % self.tabs.len()),
            ("b", true, false) => Act::ToggleBookmark,
            ("p", true, false) => Act::Print,
            ("c", true, false) if here => Act::Copy,
            ("a", true, false) if here => Act::SelectAll,
            ("=" | "+", true, _) => Act::ZoomIn(true),
            ("-", true, _) => Act::ZoomIn(false),
            ("0", true, _) => Act::Fit { page: false },
            ("f3", false, shift) => Act::Step { back: shift },
            ("home", _, _) if here => Act::Page { number: 1 },
            ("end", _, _) if here => Act::Page { number: usize::MAX },
            ("pagedown", false, false) if matches!(self.tab().content, DocContent::Pdf) => return by(tall * 0.9),
            ("pageup", false, false) if matches!(self.tab().content, DocContent::Pdf) => return by(-tall * 0.9),
            ("space", false, shift) if here && matches!(self.tab().content, DocContent::Pdf) => return by(if shift { -tall * 0.9 } else { tall * 0.9 }),
            ("down", false, false) if here && matches!(self.tab().content, DocContent::Pdf) => return by(60.),
            ("up", false, false) if here && matches!(self.tab().content, DocContent::Pdf) => return by(-60.),
            ("right", false, false) if here => match &self.tab().content {
                DocContent::Pdf => Act::Page { number: self.tab().page() + 2 },
                DocContent::Comic { page, .. } => Act::Page { number: page + 2 },
                DocContent::Slides(s) => Act::SelectSlide(s.current + 1),
                _ => return,
            },
            ("left", false, false) if here => match &self.tab().content {
                DocContent::Pdf => Act::Page { number: self.tab().page().max(1) },
                DocContent::Comic { page, .. } => Act::Page { number: (*page).max(1) },
                DocContent::Slides(s) => Act::SelectSlide(s.current.saturating_sub(1)),
                _ => return,
            },
            ("escape", false, false) if !here => {
                self.focus.focus(window, cx);
                return cx.notify();
            }
            _ => return,
        };
        cx.stop_propagation();
        self.send(act, window, cx);
    }
}

impl Part for Pdf {
    type Act = Act;
    const INFO: Info = Info::app("pdf", m!("Documentos"), IconName::BookOpen, Group::Apps, 1020., 760.)
        .step("4.11", "Universal document reader: PDF, Markdown (Mermaid/LaTeX), Jupyter, DOCX, EPUB, ODT, PPTX, ODP, XLSX/CSV, RTF, HTML, CBZ, SVG")
        .moves(&[
            "choose", "unlock", "zoom-in", "fit", "step", "select-all", "outline", "reveal",
            "new-tab", "select-tab", "close-tab", "reopen-tab", "toggle-source", "cycle-width",
            "toggle-bookmark", "nav-back", "nav-forward", "open-in-editor", "export-html",
            "close-lightbox", "lightbox-zoom", "jump-block", "select-slide",
            "toggle-slide-notes", "toggle-slide-continuous", "select-sheet",
        ])
        .commands(&[
            Command::reaches("open", "Opens a PDF", m!("O PDF será aberto, e o texto dele pode ser lido por quem pediu.")).with(r#"{"path":"C:\\contract.pdf"}"#),
            Command::change("page", "Goes to a page").with(r#"{"number":3}"#),
            Command::read("find", "Finds a text and tells the pages that have it").private().with(r#"{"text":"deadline"}"#),
            Command::read("read", "Tells what a page says").private().with(r#"{"page":1}"#),
            Command::change("copy", "Copies the selected text"),
            Command::reaches("fill", "Opens the file in the browser, where its fields can be filled in", m!("O arquivo será aberto no navegador.")),
            Command::reaches("print", "Opens the print dialog", m!("A janela de impressão será aberta.")),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let search = text_field(t!("Buscar no documento"), window, cx);
        let number = text_field(t!("Página"), window, cx);
        let secret = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Senha")).masked(true));
        let heard = vec![
            cx.subscribe(&search, |this: &mut Self, search, e: &InputEvent, cx| match e {
                InputEvent::Change => {
                    let text = search.read(cx).value().to_string();
                    this.look_for(text, cx);
                }
                InputEvent::PressEnter { shift, .. } => {
                    this.step(*shift);
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe_in(&number, window, |this: &mut Self, number, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    if let Ok(n) = number.read(cx).value().trim().parse::<usize>() {
                        this.send(Act::Page { number: n }, window, cx);
                    }
                    this.focus.focus(window, cx);
                }
            }),
            cx.subscribe_in(&secret, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.send(Act::Unlock, window, cx);
                }
            }),
        ];
        let (asset_tx, mut asset_rx) = futures::channel::mpsc::unbounded::<(usize, u64, String, rich_view::RenderedAsset)>();
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some((tab_idx, load_id, key, asset)) = asset_rx.next().await {
                let alive = this.update(cx, |this, cx| {
                    if let Some(tab) = this.tabs.get_mut(tab_idx)
                        && tab.load_gen == load_id
                        && let DocContent::Rich(rich) = &mut tab.content
                    {
                        rich.apply_asset(key, asset);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self {
            tabs: vec![DocTab::empty()],
            active: 0,
            closed_tabs: Vec::new(),
            wanted: String::new(),
            dragging: false,
            printing: None,
            kept: suite::kept("pdf"),
            left: Vec::new(),
            outlined: false,
            dirty_kept: false,
            lightbox: None,
            _watcher: None,
            watched_path: None,
            browser: apps::roster::file_of("browser"),
            editor: apps::roster::file_of("editor"),
            asset_tx,
            search,
            number,
            secret,
            focus,
            _heard: heard,
        }
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        let mut first = true;
        for arg in args {
            let path = PathBuf::from(arg);
            if first {
                self.open(path, None, cx);
                first = false;
            } else {
                self.open_new_tab(path, cx);
            }
        }
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        match &self.tab().path {
            Some(p) => format!("{} — {}", name_of(p), Self::INFO.title()).into(),
            None => Self::INFO.title().into(),
        }
    }

    fn leave(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        for i in 0..self.tabs.len() {
            self.leave_place_for(i);
        }
        if self.dirty_kept || self.outlined {
            let recents = self.kept.recents.clone();
            let bookmarks = self.kept.bookmarks.clone();
            let outline = self.kept.outline;
            let outlined = self.outlined;
            self.kept = suite::change_kept("pdf", |kept: &mut Kept| {
                self.left.drain(..).for_each(|place| kept.leave(place));
                kept.recents = recents;
                kept.bookmarks = bookmarks;
                if outlined {
                    kept.outline = outline;
                }
            });
        }
        true
    }

    fn search(&self, _: &gpui::App) -> Option<Entity<InputState>> {
        matches!(self.tab().stage, Stage::Open).then(|| self.search.clone())
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.tab().path.clone() {
            let pw = self.tab().password.clone();
            self.open(path, pw, cx);
        }
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            Act::Fill | Act::Print => self.tab().path.as_ref().map(|p| vec![p.display().to_string()]).ok_or_else(|| Refusal::Failed(t!("Nada está aberto.").into())),
            _ => Ok(Vec::new()),
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Choose => {
                let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("Abrir").into()) });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = asked.await {
                        let _ = this.update(cx, |this, cx| {
                            for (i, path) in paths.into_iter().enumerate() {
                                if i == 0 && matches!(this.tab().stage, Stage::Empty) {
                                    this.open(path, None, cx);
                                } else {
                                    this.open_new_tab(path, cx);
                                }
                            }
                        });
                    }
                })
                .detach();
            }
            Act::Open { path } => self.open(path.into(), None, cx),
            Act::NewTab => {
                self.tabs.push(DocTab::empty());
                self.active = self.tabs.len() - 1;
                self.watch_active(cx);
            }
            Act::SelectTab(idx) => {
                if idx < self.tabs.len() {
                    self.active = idx;
                    self.watch_active(cx);
                }
            }
            Act::CloseTab(idx) => {
                if idx < self.tabs.len() {
                    self.leave_place_for(idx);
                    if let Some(p) = self.tabs[idx].path.clone() {
                        self.closed_tabs.push(p);
                    }
                    self.tabs[idx].clear(cx);
                    if self.tabs.len() == 1 {
                        self.tabs[0] = DocTab::empty();
                        self.active = 0;
                    } else {
                        self.tabs.remove(idx);
                        if self.active >= self.tabs.len() {
                            self.active = self.tabs.len() - 1;
                        }
                    }
                    self.watch_active(cx);
                }
            }
            Act::ReopenTab => {
                if let Some(path) = self.closed_tabs.pop() {
                    self.open_new_tab(path, cx);
                }
            }
            Act::Unlock => {
                let secret = self.secret.read(cx).value().to_string();
                self.secret.update(cx, |s, cx| s.set_value("", window, cx));
                if let Some(path) = self.tab().path.clone().filter(|_| !secret.is_empty()) {
                    self.focus.focus(window, cx);
                    self.open(path, Some(secret), cx);
                }
            }
            Act::Page { number } => {
                let target = number.saturating_sub(1);
                let active = self.active;
                match &self.tabs[active].content {
                    DocContent::Pdf => {
                        let tab = &mut self.tabs[active];
                        let page = target.min(tab.sizes.len().saturating_sub(1));
                        tab.goal = Some((page, -layout::GAP / tab.layout.pages.get(page).map_or(1000., |p| p[3])));
                    }
                    DocContent::Comic { book, .. } => {
                        if target < book.pages.len() {
                            self.load_comic_page(active, target, cx);
                        }
                    }
                    DocContent::Slides(s) => {
                        let max = s.deck.slides.len().saturating_sub(1);
                        if let DocContent::Slides(s) = &mut self.tabs[active].content {
                            s.current = target.min(max);
                        }
                    }
                    _ => {}
                }
            }
            Act::ZoomIn(more) => match &mut self.tabs[self.active].content {
                DocContent::Pdf => {
                    let tab = self.tab_mut();
                    let k = tab.layout.zoom * if more { 1.2 } else { 1. / 1.2 };
                    tab.zoom = Zoom::Times(k.clamp(LEAST, MOST));
                }
                DocContent::Rich(r) => {
                    r.font_scale = (r.font_scale * if more { 1.1 } else { 1. / 1.1 }).clamp(0.7, 2.0);
                }
                DocContent::Svg { zoom, .. } => {
                    *zoom = (*zoom * if more { 1.2 } else { 1. / 1.2 }).clamp(0.25, 4.0);
                }
                _ => {}
            },
            Act::Fit { page } => {
                if matches!(self.tab().content, DocContent::Pdf) {
                    self.tab_mut().zoom = if page { Zoom::Page } else { Zoom::Width };
                }
            }
            Act::ToggleSource => match &mut self.tabs[self.active].content {
                DocContent::Rich(r) => r.show_source = !r.show_source,
                DocContent::Svg { show_source, .. } => *show_source = !*show_source,
                _ => {}
            },
            Act::CycleWidth => {
                if let DocContent::Rich(r) = &mut self.tabs[self.active].content {
                    r.width = r.width.next();
                }
            }
            Act::ToggleBookmark => {
                if let Some(path) = self.tab().path.clone() {
                    let (loc, label) = self.current_location();
                    let added = self.kept.toggle_bookmark(&path, loc, label);
                    self.dirty_kept = true;
                    cx.emit(Note::Done(if added { t!("Marcador adicionado.").into() } else { t!("Marcador removido.").into() }));
                }
            }
            Act::NavBack => {
                let idx = self.active;
                if let Some(prev) = self.tabs[idx].nav_back.pop() {
                    if let Some(cur) = self.tabs[idx].path.clone() {
                        self.tabs[idx].nav_forward.push(cur);
                    }
                    self.open_in_tab(idx, prev, None, false, cx);
                }
            }
            Act::NavForward => {
                let idx = self.active;
                if let Some(next) = self.tabs[idx].nav_forward.pop() {
                    if let Some(cur) = self.tabs[idx].path.clone() {
                        self.tabs[idx].nav_back.push(cur);
                    }
                    self.open_in_tab(idx, next, None, false, cx);
                }
            }
            Act::OpenInEditor => {
                let Some(editor) = self.editor.clone() else { return failed(t!("O editor não está instalado.")) };
                let Some(path) = self.tab().path.clone() else { return failed(t!("Nada está aberto.")) };
                launch(cx, move || std::process::Command::new(editor).arg(path).spawn().map(drop));
            }
            Act::ExportHtml => return self.export_html(cx),
            Act::CloseLightbox => self.lightbox = None,
            Act::LightboxZoom(more) => {
                if let Some(lb) = &mut self.lightbox {
                    lb.zoom = (lb.zoom * if more { 1.25 } else { 1. / 1.25 }).clamp(0.4, 4.0);
                }
            }
            Act::JumpBlock(block_idx) => {
                if let DocContent::Rich(rich) = &mut self.tabs[self.active].content {
                    rich.hits = vec![docs::SearchHit { location: block_idx, row: None, snippet: String::new() }];
                    rich.hit = Some(0);
                }
            }
            Act::SelectSlide(s) => {
                if let DocContent::Slides(slides) = &mut self.tabs[self.active].content {
                    slides.current = s.min(slides.deck.slides.len().saturating_sub(1));
                }
            }
            Act::ToggleSlideNotes => {
                if let DocContent::Slides(slides) = &mut self.tabs[self.active].content {
                    slides.show_notes = !slides.show_notes;
                }
            }
            Act::ToggleSlideContinuous => {
                if let DocContent::Slides(slides) = &mut self.tabs[self.active].content {
                    slides.continuous = !slides.continuous;
                }
            }
            Act::SelectSheet(s) => {
                if let DocContent::Sheet(sheet) = &mut self.tabs[self.active].content {
                    sheet.active = s.min(sheet.doc.sheets.len().saturating_sub(1));
                }
            }
            Act::Find { text } => {
                self.search.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
                self.look_for(text, cx);
                let tab = self.tab();
                let pages: Vec<_> = tab.found.iter().map(|(n, f)| serde_json::json!({ "page": n + 1, "times": f.len() })).collect();
                return Ok(serde_json::json!({ "pages": pages, "read": tab.pages.len(), "of": tab.sizes.len() }));
            }
            Act::Step { back } => self.step(back),
            Act::Copy => match self.selection() {
                Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                None => return Err(Refusal::Failed(t!("Nenhum texto está selecionado.").into())),
            },
            Act::SelectAll => {
                let mut ends = self.tab().pages.iter().filter_map(|(n, p)| p.text.bounds().map(|(a, b)| ((*n, a), (*n, b))));
                self.tab_mut().selected = ends.next().map(|first| (first.0, ends.next_back().unwrap_or(first).1));
            }
            Act::Outline(on) => (self.kept.outline, self.outlined) = (on, true),
            Act::Fill => {
                let Some(browser) = self.browser.clone() else { return failed(t!("O navegador não está instalado.")) };
                let Some(path) = self.tab().path.clone() else { return failed(t!("Nada está aberto.")) };
                launch(cx, move || std::process::Command::new(browser).arg(path).spawn().map(drop));
            }
            Act::Print => return self.print(window, cx),
            Act::Reveal => {
                if let Some(path) = self.tab().path.clone() {
                    cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
                }
            }
            Act::Read { page } => {
                let text = page.checked_sub(1).and_then(|p| self.tab().pages.get(&p)).map(|p| p.text.all());
                return text.map(|t| serde_json::json!({ "page": page, "text": t })).ok_or_else(|| Refusal::Failed(t!("Esta página ainda não foi lida.").into()));
            }
        }
        done()
    }
}

impl Pdf {
    fn arrange(&mut self) {
        let tab = self.tab_mut();
        let Some(room) = tab.room.get() else { return };
        let size = (f32::from(room.size.width), f32::from(room.size.height));
        let new = Layout::new(&tab.sizes, tab.zoom, size);
        let went = tab.goal.take();
        if new != tab.layout || went.is_some() {
            let old = tab.layout.mark(tab.top());
            let middle = (-f32::from(tab.scroll.offset().x) + size.0 / 2.) / tab.layout.width.max(1.);
            let first = tab.layout.pages.is_empty();
            tab.layout = new;
            let top = tab.layout.find(went.unwrap_or(old));
            tab.scroll_to(middle * tab.layout.width - size.0 / 2., if first && went.is_none() { 0. } else { top });
        }
    }

    fn paper(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.arrange();
        let p = Palette::get(cx);
        let (room, this) = (self.tab().room.clone(), cx.weak_entity());
        let measure = canvas(
            move |b, _, cx| {
                if room.get() != Some(b) {
                    room.set(Some(b));
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let tall = self.tab().room.get().map_or(0., |b| f32::from(b.size.height));
        let seen = self.tab().layout.at(self.tab().top())..(self.tab().layout.at(self.tab().top() + tall) + 1).min(self.tab().sizes.len());
        if let Some(work) = &self.tab().work {
            work.near(seen.start);
        }
        let near = seen.start.saturating_sub(KEEP)..seen.end + KEEP;
        let far: Vec<usize> = self.tab().pictures.keys().copied().filter(|n| !near.contains(n)).collect();
        for n in far {
            if let Some((_, picture)) = self.tab_mut().pictures.remove(&n) {
                cx.drop_image(picture, None);
            }
        }
        let shown = seen.start.saturating_sub(1)..(seen.end + 1).min(self.tab().sizes.len());
        let pages: Vec<_> = shown.filter(|_| tall > 0.).map(|n| self.sheet(n, window, &p)).collect();
        let sheets = div().relative().w(px(self.tab().layout.width)).h(px(self.tab().layout.height)).children(pages);
        let cursor = match self.tab().over {
            Over::Nothing => gpui::CursorStyle::Arrow,
            Over::Text => gpui::CursorStyle::IBeam,
            Over::Link => gpui::CursorStyle::PointingHand,
        };
        div()
            .id("paper")
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(p.pane)
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|this, e, _, cx| this.moved(e, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, window, cx| {
                let by = f32::from(e.delta.pixel_delta(px(20.)).y);
                if e.modifiers.control && by != 0. {
                    this.send(Act::ZoomIn(by > 0.), window, cx);
                    cx.stop_propagation();
                } else {
                    cx.notify();
                }
            }))
            .child(measure)
            .child(ScrollArea::new("pages", sheets).track(&self.tab().scroll).both())
            .into_any_element()
    }

    fn sheet(&mut self, n: usize, window: &Window, p: &Palette) -> impl IntoElement + use<> {
        let tab = self.tab_mut();
        let [x, y, w, h] = tab.layout.pages[n];
        let width = ((w * window.scale_factor()).round() as u32).clamp(16, rf_win::look::pdf::MAX_WIDTH);
        let have = tab.pictures.get(&n).cloned();
        if have.as_ref().is_none_or(|(drawn, _)| *drawn != width)
            && let Some(work) = &tab.work
            && tab.asked.insert((n, width))
        {
            work.draw(n, width);
        }
        let k = tab.layout.zoom / POINT;
        let mark = |[x, y, w, h]: [f32; 4], ink: gpui::Hsla| div().absolute().left(px(x * k)).top(px(y * k)).w(px(w * k)).h(px(h * k)).bg(ink);
        let mut marks = Vec::new();
        if let Some(page) = tab.pages.get(&n) {
            for (i, found) in tab.found.get(&n).into_iter().flatten().enumerate() {
                let front = tab.hit == Some((n, i));
                marks.extend(boxes(&page.text, *found).into_iter().map(|b| mark(b, p.warning.opacity(if front { 0.45 } else { 0.2 }))));
            }
            if let Some(part) = tab.selected.and_then(|s| part_in(n, &page.text, s)) {
                marks.extend(boxes(&page.text, part).into_iter().map(|b| mark(b, gpui::black().opacity(0.2))));
            }
        }
        div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(gpui::white()).children(have.map(|(_, picture)| img(picture).size_full())).children(marks)
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let this = cx.weak_entity();
        let tab = self.tab();
        let bookmarks: Vec<Bookmark> = tab.path.as_ref().map(|p| self.kept.bookmarks.iter().filter(|b| &b.path == p).cloned().collect()).unwrap_or_default();
        let mut col = v_flex().size_full().gap(space::SM).p(space::SM);
        if !bookmarks.is_empty() {
            col = col.child(section_label(t!("Marcadores"), cx));
            for (bi, bm) in bookmarks.into_iter().enumerate() {
                let t_click = this.clone();
                let is_rich = matches!(tab.content, DocContent::Rich(_));
                col = col.child(
                    ListRow::new(("bm", bi), bm.label.clone()).icon(IconName::Bookmark).on_click(move |_, window, cx| {
                        let _ = t_click.update(cx, |this, cx| {
                            if is_rich {
                                this.send(Act::JumpBlock(bm.location), window, cx);
                            } else {
                                this.send(Act::Page { number: bm.location + 1 }, window, cx);
                            }
                        });
                    }),
                );
            }
        }
        let body = match &tab.content {
            DocContent::Pdf => {
                let (headings, here) = (tab.headings.clone(), tab.page());
                let now = headings.iter().rposition(|h| h.page.is_some_and(|p| p <= here));
                let t_list = this.clone();
                gpui::uniform_list("contents", headings.len(), move |range: Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let h = &headings[i];
                            let row = ListRow::new(i, h.title.clone()).branch(h.depth, None).selected(now == Some(i)).disabled(h.page.is_none());
                            match h.page {
                                Some(page) => {
                                    let t = t_list.clone();
                                    row.trailing(muted((page + 1).to_string(), cx)).on_click(move |_, window, cx| {
                                        let _ = t.update(cx, |this, cx| this.send(Act::Page { number: page + 1 }, window, cx));
                                    })
                                }
                                None => row,
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .size_full()
                .into_any_element()
            }
            DocContent::Rich(rich) => {
                let mut list = v_flex().gap(px(2.));
                for (i, item) in rich.doc.outline.iter().enumerate() {
                    let t = this.clone();
                    let blk = item.block_index;
                    list = list.child(
                        ListRow::new(("out", i), item.title.clone()).branch(item.level.saturating_sub(1) as usize, None).on_click(move |_, window, cx| {
                            let _ = t.update(cx, |this, cx| this.send(Act::JumpBlock(blk), window, cx));
                        }),
                    );
                }
                ScrollArea::new("rich-outline", list).into_any_element()
            }
            DocContent::Slides(slides) => {
                let mut list = v_flex().gap(px(2.));
                for (i, s) in slides.deck.slides.iter().enumerate() {
                    let t = this.clone();
                    list = list.child(
                        ListRow::new(("sl", i), format!("{}. {}", s.number, s.title)).selected(slides.current == i).on_click(move |_, window, cx| {
                            let _ = t.update(cx, |this, cx| this.send(Act::SelectSlide(i), window, cx));
                        }),
                    );
                }
                ScrollArea::new("slide-outline", list).into_any_element()
            }
            DocContent::Comic { book, page, .. } => {
                let mut list = v_flex().gap(px(2.));
                for (i, name) in book.pages.iter().enumerate() {
                    let t = this.clone();
                    list = list.child(
                        ListRow::new(("cp", i), format!("{}. {name}", i + 1)).selected(*page == i).on_click(move |_, window, cx| {
                            let _ = t.update(cx, |this, cx| this.send(Act::Page { number: i + 1 }, window, cx));
                        }),
                    );
                }
                ScrollArea::new("comic-outline", list).into_any_element()
            }
            _ => div().into_any_element(),
        };
        col.child(div().flex_1().min_h_0().child(body)).into_any_element()
    }

    fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::get(cx);
        let mut strip = h_flex().flex_shrink_0().h(px(34.)).px(space::SM).gap(px(4.)).items_center().border_b_1().border_color(p.border.opacity(0.5)).bg(p.pane.opacity(0.5));
        for (i, tab) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            let label = tab.label();
            let badge = tab.format.map(|f| f.label());
            let row = h_flex()
                .id(("tab", i))
                .h(px(26.))
                .max_w(px(220.))
                .px(space::SM)
                .gap(space::XS)
                .rounded(radius::SMALL)
                .cursor_pointer()
                .bg(if active { p.window } else { gpui::transparent_black() })
                .when(active, |d| d.border_1().border_color(p.border))
                .when(!active, |d| d.hover(|s| s.bg(p.hover)))
                .on_click(press(cx, Act::SelectTab(i)))
                .children(badge.map(|b| Badge::new(b, Tone::Neutral)))
                .child(div().text_size(px(12.5)).truncate().text_color(if active { p.text } else { p.text_muted }).child(label))
                .when(self.tabs.len() > 1 || tab.path.is_some(), |d| {
                    d.child(IconButton::new(("tab-close", i), IconName::X, t!("Fechar")).on_click(press(cx, Act::CloseTab(i))))
                });
            strip = strip.child(row);
        }
        strip.child(IconButton::new("tab-new", IconName::Plus, t!("Nova aba")).on_click(press(cx, Act::NewTab)))
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tab = self.tab();
        let open = matches!(tab.stage, Stage::Open);
        let is_pdf = matches!(tab.content, DocContent::Pdf);
        let is_rich = matches!(tab.content, DocContent::Rich(_));
        let is_svg = matches!(tab.content, DocContent::Svg { .. });
        let can_source = matches!(&tab.content, DocContent::Rich(r) if r.doc.source_text.is_some()) || is_svg;
        let can_edit = self.editor.is_some() && tab.format.is_some_and(Format::is_editable_text);
        let has_bookmarks = tab.path.as_ref().is_some_and(|p| self.kept.bookmarks.iter().any(|b| &b.path == p));
        let can_outline = tab.has_outline(if has_bookmarks { 1 } else { 0 });
        let outline_on = self.kept.outline && can_outline;
        let (at, all) = self.count();
        let said = match all {
            _ if self.wanted.trim().is_empty() => None,
            0 if is_pdf && tab.pages.len() < tab.sizes.len() => Some(tf!("Lendo {} de {}", tab.pages.len(), tab.sizes.len())),
            0 => Some(t!("Nada").into()),
            _ => Some(tf!("{at} de {all}")),
        };
        let is_bookmarked = tab.path.as_ref().is_some_and(|p| {
            let (loc, _) = self.current_location();
            self.kept.bookmarks.iter().any(|b| &b.path == p && b.location == loc)
        });
        let page_count = match &tab.content {
            DocContent::Pdf => tab.sizes.len(),
            DocContent::Comic { book, .. } => book.pages.len(),
            _ => 0,
        };
        let zoom_label = match &tab.content {
            DocContent::Pdf => format!("{:.0}%", tab.layout.zoom * 100.),
            DocContent::Rich(r) => format!("{:.0}%", r.font_scale * 100.),
            DocContent::Svg { zoom, .. } => format!("{:.0}%", zoom * 100.),
            _ => "100%".into(),
        };
        toolbar()
            .px(space::MD)
            .py(space::SM)
            .child(IconButton::new("choose", IconName::FolderOpen, t!("Abrir")).on_click(press(cx, Act::Choose)))
            .child(IconButton::new("reveal", IconName::FolderSearch, t!("Mostrar na pasta")).disabled(tab.path.is_none()).on_click(press(cx, Act::Reveal)))
            .when(!tab.nav_back.is_empty() || !tab.nav_forward.is_empty(), |d| {
                d.child(IconButton::new("nav-back", IconName::ArrowLeft, t!("Voltar")).disabled(tab.nav_back.is_empty()).on_click(press(cx, Act::NavBack)))
                    .child(IconButton::new("nav-fwd", IconName::ArrowRight, t!("Avançar")).disabled(tab.nav_forward.is_empty()).on_click(press(cx, Act::NavForward)))
            })
            .when(open && is_pdf, |d| {
                d.child(IconButton::new("print", IconName::Printer, t!("Imprimir")).disabled(self.printing.is_some()).on_click(press(cx, Act::Print)))
            })
            .when(open && is_rich, |d| {
                d.child(IconButton::new("export-html", IconName::Download, t!("Exportar HTML")).on_click(press(cx, Act::ExportHtml)))
            })
            .when(open && can_edit, |d| {
                d.child(IconButton::new("open-editor", IconName::ExternalLink, t!("Abrir no Editor")).on_click(press(cx, Act::OpenInEditor)))
            })
            .child(IconButton::new("outline", IconName::PanelLeft, t!("Sumário")).disabled(!can_outline).selected(outline_on).on_click(press(cx, Act::Outline(!outline_on))))
            .when(open, |d| {
                d.child(IconButton::new("bookmark", IconName::Bookmark, t!("Marcador")).selected(is_bookmarked).on_click(press(cx, Act::ToggleBookmark)))
            })
            .when(open && page_count > 0, |d| {
                d.child(div().w(px(56.)).child(text_input(&self.number, cx)))
                    .child(muted(tf!("de {}", page_count), cx).flex_shrink_0())
            })
            .when(open && (is_pdf || is_rich || is_svg), |d| {
                d.child(IconButton::new("zoom-out", IconName::ZoomOut, t!("Diminuir")).on_click(press(cx, Act::ZoomIn(false))))
                    .child(muted(zoom_label, cx).w(px(44.)).text_center().flex_shrink_0())
                    .child(IconButton::new("zoom-in", IconName::ZoomIn, t!("Aumentar")).on_click(press(cx, Act::ZoomIn(true))))
            })
            .when(open && is_pdf, |d| {
                d.child(IconButton::new("fit-width", IconName::MoveHorizontal, t!("Largura da janela")).selected(tab.zoom == Zoom::Width).on_click(press(cx, Act::Fit { page: false })))
                    .child(IconButton::new("fit-page", IconName::File, t!("Página inteira")).selected(tab.zoom == Zoom::Page).on_click(press(cx, Act::Fit { page: true })))
            })
            .when(open && is_rich, |d| {
                d.child(IconButton::new("read-width", IconName::Columns2, t!("Largura de leitura")).on_click(press(cx, Act::CycleWidth)))
            })
            .when(open && can_source, |d| {
                let active_src = matches!(&tab.content, DocContent::Rich(r) if r.show_source) || matches!(&tab.content, DocContent::Svg { show_source: true, .. });
                d.child(IconButton::new("source", IconName::FileCode, t!("Código-fonte")).selected(active_src).on_click(press(cx, Act::ToggleSource)))
            })
            .child(div().flex_1())
            .when(open, |d| {
                d.children(said.map(|t| muted(t, cx).flex_shrink_0()))
                    .when(all > 0, |d| {
                        d.child(IconButton::new("before", IconName::ChevronUp, t!("Anterior")).on_click(press(cx, Act::Step { back: true })))
                            .child(IconButton::new("after", IconName::ChevronDown, t!("Próximo")).on_click(press(cx, Act::Step { back: false })))
                    })
                    .child(div().w(px(220.)).child(search_field(&self.search, t!("Limpar"), cx)))
            })
    }

    fn home_view(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = Palette::get(cx);
        let mut center = v_flex().flex_1().items_center().justify_center().gap(space::LG).p(space::LG);
        center = center.child(empty_state(
            IconName::BookOpen,
            t!("Nada aberto"),
            t!("Abra PDF, Markdown (com Mermaid e LaTeX), EPUB, Word, planilhas, slides, quadrinhos ou código."),
            cx,
        ));
        center = center.child(Button::new("open", t!("Abrir arquivo")).icon(IconName::FolderOpen).kind(ButtonKind::Primary).on_click(press(cx, Act::Choose)));

        let recents: Vec<PathBuf> = self.kept.recents.iter().take(8).cloned().collect();
        if !recents.is_empty() {
            let mut list = v_flex().w_full().max_w(px(540.)).gap(px(2.)).p(space::SM).rounded(radius::MEDIUM).border_1().border_color(p.border).bg(p.pane);
            list = list.child(div().px(space::XS).pb(space::XS).child(section_label(t!("Recentes"), cx)));
            for (i, path) in recents.into_iter().enumerate() {
                let p_str = path.display().to_string();
                let fmt = docs::detect_format(&path, &[]).map(|f| f.label()).unwrap_or("Doc");
                list = list.child(
                    ListRow::new(("rec", i), name_of(&path))
                        .icon(IconName::FileText)
                        .trailing(Badge::new(fmt, Tone::Neutral))
                        .on_click(press(cx, Act::Open { path: p_str })),
                );
            }
            center = center.child(list);
        }
        center.into_any_element()
    }

    fn lightbox_overlay(&self, lb: &Lightbox, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = Palette::get(cx);
        let (w, h) = (lb.width * lb.zoom, lb.height * lb.zoom);
        let code_opt = lb.source.clone();
        let svg_opt = lb.svg.clone();
        let weak = cx.weak_entity();
        div()
            .id("lightbox")
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.72))
            .flex()
            .flex_col()
            .p(space::LG)
            .gap(space::MD)
            .child(
                h_flex().px(space::MD).py(space::SM).rounded(radius::MEDIUM).bg(p.window).border_1().border_color(p.border).gap(space::SM)
                    .child(typography::BODY.apply(div()).font_weight(FontWeight::SEMIBOLD).child(lb.title.clone()))
                    .child(div().flex_1())
                    .child(IconButton::new("lb-out", IconName::ZoomOut, t!("Diminuir")).on_click(press(cx, Act::LightboxZoom(false))))
                    .child(muted(format!("{:.0}%", lb.zoom * 100.), cx))
                    .child(IconButton::new("lb-in", IconName::ZoomIn, t!("Aumentar")).on_click(press(cx, Act::LightboxZoom(true))))
                    .children(code_opt.map(|c| Button::new("lb-copy", t!("Copiar código")).compact().icon(IconName::Copy).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(c.clone())))))
                    .children(svg_opt.map(|s| Button::new("lb-svg", "SVG").compact().icon(IconName::Download).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.export_svg(s.clone(), cx));
                    })))
                    .child(IconButton::new("lb-close", IconName::X, t!("Fechar")).on_click(press(cx, Act::CloseLightbox))),
            )
            .child(
                div().flex_1().min_h_0().rounded(radius::MEDIUM).bg(p.window).overflow_hidden().child(
                    ScrollArea::new("lb-scroll", h_flex().p(space::LG).justify_center().items_center().child(img(lb.image.clone()).w(px(w)).h(px(h)))).both(),
                ),
            )
            .into_any_element()
    }
}

impl Render for Pdf {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = Palette::get(cx).dark;
        let scale = window.scale_factor();
        let weak = cx.weak_entity();
        let tab_idx = self.active;

        let body = match &self.tabs[tab_idx].stage {
            Stage::Empty => self.home_view(cx),
            Stage::Opening => v_flex().flex_1().items_center().justify_center().child(Spinner::new(t!("Abrindo"))).into_any_element(),
            Stage::Failed(why) => div().flex_1().child(empty_state(IconName::CircleAlert, t!("Este documento não abriu"), why.clone(), cx)).into_any_element(),
            Stage::Locked { again } => v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(space::MD)
                .child(Icon::new(IconName::Lock).size(px(40.)))
                .child(typography::TITLE.apply(div()).child(t!("Este PDF pede uma senha")))
                .when(*again, |d| d.child(muted(t!("A senha não é esta."), cx)))
                .child(
                    h_flex()
                        .gap(space::SM)
                        .child(div().w(px(240.)).child(password_field(&self.secret, cx)))
                        .child(Button::new("unlock", t!("Abrir")).kind(ButtonKind::Primary).on_click(press(cx, Act::Unlock))),
                )
                .into_any_element(),
            Stage::Open => {
                let tab_gen = self.tabs[tab_idx].load_gen;
                let main_view = match &mut self.tabs[tab_idx].content {
                    DocContent::Pdf => self.paper(window, cx),
                    DocContent::Rich(rich) => {
                        let tx = self.asset_tx.clone();
                        let w2 = weak.clone();
                        let w3 = weak.clone();
                        let w4 = weak.clone();
                        let w5 = weak.clone();
                        render_rich(
                            rich,
                            dark,
                            scale,
                            move |key, val| {
                                let _ = tx.unbounded_send((tab_idx, tab_gen, key, val));
                            },
                            Rc::new(move |url, _, cx| {
                                let _ = w2.update(cx, |this, cx| this.handle_rich_link(url.clone(), cx));
                            }),
                            Rc::new(move |lb, cx| {
                                let _ = w3.update(cx, |this, cx| {
                                    this.lightbox = Some(lb.clone());
                                    cx.notify();
                                });
                            }),
                            Rc::new(move |cx| {
                                let _ = w4.update(cx, |this, cx| {
                                    if let DocContent::Rich(r) = &mut this.tabs[this.active].content {
                                        r.frontmatter_open = !r.frontmatter_open;
                                        cx.notify();
                                    }
                                });
                            }),
                            Rc::new(move |svg, cx| {
                                let _ = w5.update(cx, |this, cx| this.export_svg(svg.clone(), cx));
                            }),
                            cx,
                        )
                    }
                    DocContent::Slides(slides) => {
                        let w_nav = weak.clone();
                        let w_notes = weak.clone();
                        let w_cont = weak.clone();
                        render_slides(
                            slides,
                            move |idx, cx| {
                                let _ = w_nav.update(cx, |this, cx| {
                                    if let DocContent::Slides(s) = &mut this.tabs[this.active].content {
                                        s.current = idx;
                                        cx.notify();
                                    }
                                });
                            },
                            move |cx| {
                                let _ = w_notes.update(cx, |this, cx| {
                                    if let DocContent::Slides(s) = &mut this.tabs[this.active].content {
                                        s.show_notes = !s.show_notes;
                                        cx.notify();
                                    }
                                });
                            },
                            move |cx| {
                                let _ = w_cont.update(cx, |this, cx| {
                                    if let DocContent::Slides(s) = &mut this.tabs[this.active].content {
                                        s.continuous = !s.continuous;
                                        cx.notify();
                                    }
                                });
                            },
                            cx,
                        )
                    }
                    DocContent::Sheet(sheet) => {
                        let w_tab = weak.clone();
                        render_sheet(
                            sheet,
                            move |idx, cx| {
                                let _ = w_tab.update(cx, |this, cx| {
                                    if let DocContent::Sheet(s) = &mut this.tabs[this.active].content {
                                        s.active = idx;
                                        cx.notify();
                                    }
                                });
                            },
                            cx,
                        )
                    }
                    DocContent::Comic { image, loading, page, book } => {
                        let total = book.pages.len();
                        let cur = *page;
                        let nav = h_flex().flex_shrink_0().px(space::LG).py(space::SM).gap(space::SM).justify_center()
                            .child(Button::new("c-prev", t!("Anterior")).compact().icon(IconName::ChevronLeft).disabled(cur == 0).on_click(press(cx, Act::Page { number: cur })))
                            .child(muted(format!("{} / {total}", cur + 1), cx))
                            .child(Button::new("c-next", t!("Próximo")).compact().icon(IconName::ChevronRight).disabled(cur + 1 >= total).on_click(press(cx, Act::Page { number: cur + 2 })));
                        let view = if *loading {
                            h_flex().flex_1().justify_center().items_center().child(Spinner::new(t!("Abrindo"))).into_any_element()
                        } else if let Some(picture) = image.clone() {
                            ScrollArea::new("comic-page", h_flex().p(space::MD).justify_center().child(img(picture).max_w_full())).both().into_any_element()
                        } else {
                            empty_state(IconName::Image, t!("Página indisponível"), "", cx).into_any_element()
                        };
                        v_flex().size_full().min_h_0().child(nav).child(div().flex_1().min_h_0().child(view)).into_any_element()
                    }
                    DocContent::Svg { doc, image, zoom, show_source } => {
                        if *show_source {
                            let p = Palette::get(cx);
                            ScrollArea::new("svg-src", div().p(space::LG).child(rich_view::render_code_block("svg-source", "xml", &doc.source, dark, 13.5, &p))).into_any_element()
                        } else if let Some(picture) = image.clone() {
                            let (w, h) = (doc.width * *zoom, doc.height * *zoom);
                            ScrollArea::new("svg-view", h_flex().p(space::LG).justify_center().items_center().child(img(picture).w(px(w)).h(px(h)))).both().into_any_element()
                        } else {
                            h_flex().flex_1().justify_center().items_center().child(Spinner::new(t!("Abrindo"))).into_any_element()
                        }
                    }
                    DocContent::None => div().flex_1().into_any_element(),
                };
                let has_bm = self.tab().path.as_ref().is_some_and(|p| self.kept.bookmarks.iter().any(|b| &b.path == p));
                if self.kept.outline && self.tab().has_outline(if has_bm { 1 } else { 0 }) {
                    let side = self.sidebar(cx);
                    div().flex_1().min_h_0().child(Split::new("split", t!("Largura do sumário"), px(260.), side, h_flex().size_full().items_stretch().child(main_view))).into_any_element()
                } else {
                    h_flex().flex_1().min_h_0().items_stretch().child(main_view).into_any_element()
                }
            }
        };

        let now = match &self.tab().content {
            DocContent::Pdf => (self.tab().page() + 1).to_string(),
            DocContent::Comic { page, .. } => (page + 1).to_string(),
            _ => "1".into(),
        };
        if !self.number.focus_handle(cx).is_focused(window) && self.number.read(cx).value() != now.as_str() {
            self.number.update(cx, |n, cx| n.set_value(now, window, cx));
        }

        let lightbox = self.lightbox.as_ref().map(|lb| self.lightbox_overlay(lb, cx));
        v_flex()
            .id("pdf")
            .relative()
            .size_full()
            .min_h_0()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                for (i, path) in files.paths().iter().enumerate() {
                    if i == 0 && matches!(this.tab().stage, Stage::Empty) {
                        this.open(path.clone(), None, cx);
                    } else {
                        this.open_new_tab(path.clone(), cx);
                    }
                }
            }))
            .children((self.tabs.len() > 1 || self.tab().path.is_some()).then(|| self.tab_strip(cx)))
            .child(self.bar(cx))
            .children((self.tab().form && self.browser.is_some() && matches!(self.tab().stage, Stage::Open)).then(|| {
                div().px(space::MD).pb(space::SM).child(
                    Banner::new("form", t!("Este documento tem campos para preencher."), Tone::Neutral)
                        .action(Button::new("fill", t!("Preencher no navegador")).compact().on_click(press(cx, Act::Fill)))
                        .on_close(t!("Dispensar"), {
                            let this = cx.entity();
                            move |_, cx| {
                                this.update(cx, |this, cx| {
                                    this.tab_mut().form = false;
                                    cx.notify();
                                })
                            }
                        }),
                )
            }))
            .children(self.printing.clone().map(|t| div().px(space::MD).pb(space::SM).child(Spinner::new(t))))
            .child(body)
            .children(lightbox)
    }
}

fn main() {
    suite::run::<Pdf>();
    rf_win::look::pdf::end_process_after_use(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_win::ocr::Word;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Pdf>().check)().unwrap();
    }

    #[test]
    #[ignore]
    fn prints_to_a_file() {
        let [from, to] = ["PDF_FROM", "PDF_TO"].map(|n| PathBuf::from(std::env::var_os(n).unwrap()));
        let pdf = rf_win::look::pdf::Pdf::open(&from, None).unwrap();
        let job = rf_win::print::Job::on("Microsoft Print to PDF", (0, pdf.page_count() - 1)).unwrap();
        assert!(job.run("test", Some(&to), |n| pdf.page_size(n), |n, w| pdf.render(n, w), |_| true).unwrap());
    }

    #[test]
    fn a_place_is_kept_once_and_the_oldest_go() {
        let mut kept = Kept::default();
        for i in 0..REMEMBERED + 1 {
            kept.leave((i.to_string().into(), 1, 0.));
        }
        kept.leave(("7".into(), 4, 0.5));
        assert_eq!((kept.places.len(), &kept.places[0].0), (REMEMBERED, &PathBuf::from("1")));
        assert_eq!(kept.places.iter().filter(|p| p.0 == PathBuf::from("7")).map(|p| p.1).collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn a_selection_is_cut_at_its_pages() {
        let word = |t: &str| Word { text: t.into(), x: 0., y: 0., w: 1., h: 1. };
        let text = Text { lines: vec![vec![word("a"), word("b")], vec![word("c")]], spaced: true };
        let selected = ((2, (0, 1)), (0, (1, 0)));
        let ends = |page| part_in(page, &text, selected).map(|f| (f.from, f.to));
        assert_eq!([0, 1, 2, 3].map(ends), [Some(((1, 0), (1, 0))), Some(((0, 0), (1, 0))), Some(((0, 0), (0, 1))), None]);
    }
}
