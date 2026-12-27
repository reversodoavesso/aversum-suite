//! Reads PDF files: search, copy, links, table of contents, and paper.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod layout;
mod work;

use apps::name_of;
use apps::pdf_text::{Found, Heading, Link, Target, boxes, find};
use gpui::{
    AppContext, Bounds, ClipboardItem, ExternalPaths, Focusable, InteractiveElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, RenderImage, ScrollHandle,
    Task, canvas, img, point,
};
use kit::{Banner, InputEvent, Palette, ScrollArea, Spinner, Split, empty_state, password_field, text_input, toolbar, tokens::typography};
use layout::{LEAST, Layout, MOST, Zoom};
use rf_win::ocr::{At, Text};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};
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
}

/// Pages drawn and kept above and below the ones in view.
const KEEP: usize = 3;
const REMEMBERED: usize = 200;

/// A page and a word in it.
type Place = (usize, At);

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Where each file was left, the last one last.
    places: Vec<(PathBuf, usize, f32)>,
    outline: bool,
}

impl Kept {
    fn leave(&mut self, place: (PathBuf, usize, f32)) {
        self.places.retain(|p| p.0 != place.0);
        self.places.push(place);
        self.places.drain(..self.places.len().saturating_sub(REMEMBERED));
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

pub struct Pdf {
    path: Option<PathBuf>,
    password: Option<String>,
    stage: Stage,
    work: Option<Work>,
    _said: Option<Task<()>>,
    /// In 1/96 inch.
    sizes: Vec<(f32, f32)>,
    zoom: Zoom,
    layout: Layout,
    scroll: ScrollHandle,
    room: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where to go once the pages are laid out.
    goal: Option<(usize, f32)>,
    pictures: HashMap<usize, (u32, Arc<RenderImage>)>,
    asked: HashSet<(usize, u32)>,
    pages: BTreeMap<usize, Page>,
    headings: Rc<Vec<Heading>>,
    form: bool,
    wanted: String,
    found: BTreeMap<usize, Vec<Found>>,
    /// The one in front: its page and which of that page.
    hit: Option<(usize, usize)>,
    selected: Option<(Place, Place)>,
    dragging: bool,
    over: Over,
    printing: Option<String>,
    kept: Kept,
    /// What this window changes in what is kept: another one may be open.
    left: Vec<(PathBuf, usize, f32)>,
    outlined: bool,
    /// The program that fills forms in, where it is installed.
    browser: Option<PathBuf>,
    search: Entity<InputState>,
    number: Entity<InputState>,
    secret: Entity<InputState>,
    focus: gpui::FocusHandle,
    _heard: Vec<gpui::Subscription>,
}

#[derive(Clone, Copy, PartialEq)]
enum Over {
    Nothing,
    Text,
    Link,
}

impl EventEmitter<Note> for Pdf {}

fn ordered((a, b): (Place, Place)) -> (Place, Place) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The part of a selection that is in `page`, as `boxes` takes it.
fn part_in(page: usize, text: &Text, selected: (Place, Place)) -> Option<Found> {
    let (a, b) = ordered(selected);
    let (first, last) = text.bounds()?;
    let from = if page == a.0 { a.1 } else { first };
    let to = if page == b.0 { b.1 } else { last };
    (a.0 <= page && page <= b.0 && from <= to).then_some(Found { from, to, start: 0., end: 1. })
}

impl Pdf {
    /// The page in view: the one a third of the way down the window.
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

    fn open(&mut self, path: PathBuf, password: Option<String>, cx: &mut Context<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        self.leave_place();
        self.close(cx);
        self.goal = self.kept.places.iter().find(|p| p.0 == path).map(|p| (p.1, p.2));
        self.stage = Stage::Opening;
        let (work, mut said) = Work::start(path.clone(), password.clone());
        (self.path, self.password, self.work) = (Some(path), password, Some(work));
        self._said = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(one) = said.next().await {
                if this.update(cx, |this, cx| this.hear(one, cx)).is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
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
        self.scroll.set_offset(Point::default());
    }

    fn leave_place(&mut self) {
        if let (Some(path), Stage::Open) = (&self.path, &self.stage) {
            let (page, share) = self.layout.mark(self.top());
            let place = (path.clone(), page, share);
            self.kept.leave(place.clone());
            self.left.push(place);
        }
    }

    fn hear(&mut self, said: Said, cx: &mut Context<Self>) {
        match said {
            Said::Opened(sizes) if sizes.is_empty() => self.stage = Stage::Failed(t!("Ele não tem páginas.").into()),
            Said::Opened(sizes) => (self.sizes, self.stage) = (sizes, Stage::Open),
            Said::Locked => {
                self.stage = Stage::Locked { again: self.password.is_some() };
                self.password = None;
            }
            Said::Failed(why) => self.stage = Stage::Failed(why),
            Said::Sizes { from, sizes } => {
                // A place far down is found again when the pages above it have their size.
                if let Some(part) = self.sizes.get_mut(from..from + sizes.len())
                    && *part != *sizes
                {
                    part.copy_from_slice(&sizes);
                } else {
                    return;
                }
            }
            Said::Drawn { page, width, picture } => {
                self.asked.remove(&(page, width));
                let Some(picture) = apps::icons::to_image(picture) else { return };
                if let Some((_, old)) = self.pictures.insert(page, (width, picture)) {
                    cx.drop_image(old, None);
                }
            }
            Said::About { headings, form } => (self.headings, self.form) = (Rc::new(headings), form),
            Said::Read { page, text, links } => {
                let found = find(&text, &self.wanted);
                self.pages.insert(page, Page { text, links });
                if !found.is_empty() {
                    self.found.insert(page, found);
                    if self.hit.is_none() {
                        self.first_hit();
                    }
                } else if self.wanted.is_empty() && self.over == Over::Nothing {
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
        self.wanted = text;
        self.hit = None;
        self.found = self.pages.iter().map(|(n, p)| (*n, find(&p.text, &self.wanted))).filter(|(_, f)| !f.is_empty()).collect();
        self.first_hit();
        cx.notify();
    }

    /// From the page in view on, and from the start when there is none.
    fn first_hit(&mut self) {
        let from = self.page();
        if let Some(page) = self.found.range(from..).next().or_else(|| self.found.iter().next()).map(|f| *f.0) {
            self.hit = Some((page, 0));
            self.show_hit();
        }
    }

    fn step(&mut self, back: bool) {
        let Some((page, i)) = self.hit else { return self.first_hit() };
        let here = self.found.get(&page).map_or(0, Vec::len);
        self.hit = if back {
            match i.checked_sub(1) {
                Some(i) => Some((page, i)),
                None => self.found.range(..page).next_back().or_else(|| self.found.iter().next_back()).map(|(p, f)| (*p, f.len() - 1)),
            }
        } else if i + 1 < here {
            Some((page, i + 1))
        } else {
            self.found.range(page + 1..).next().or_else(|| self.found.iter().next()).map(|(p, _)| (*p, 0))
        };
        self.show_hit();
    }

    /// Scrolls only when it is not in view.
    fn show_hit(&mut self) {
        let Some((n, i)) = self.hit else { return };
        let (Some(page), Some(found), Some(at), Some(room)) = (self.pages.get(&n), self.found.get(&n).and_then(|f| f.get(i)), self.layout.pages.get(n), self.room.get()) else { return };
        let Some([x, y, w, h]) = boxes(&page.text, *found).first().map(|b| b.map(|v| v * self.layout.zoom / POINT)) else { return };
        let (x, y) = (at[0] + x, at[1] + y);
        let (left, top) = (-f32::from(self.scroll.offset().x), self.top());
        let (wide, tall) = (f32::from(room.size.width), f32::from(room.size.height));
        let to_x = if x < left || x + w > left + wide { x - wide / 3. } else { left };
        let to_y = if y < top || y + h > top + tall { y - tall / 3. } else { top };
        self.scroll_to(to_x, to_y);
    }

    /// Which hit is in front, and of how many.
    fn count(&self) -> (usize, usize) {
        let before: usize = self.hit.map_or(0, |(page, i)| self.found.range(..page).map(|f| f.1.len()).sum::<usize>() + i + 1);
        (before, self.found.values().map(Vec::len).sum())
    }

    /// The page under a point of the window, or the nearest, and where on it that is, in points.
    fn under(&self, at: Point<Pixels>) -> Option<(usize, f32, f32)> {
        let from = self.room.get()?.origin + self.scroll.offset();
        let (x, y) = (f32::from(at.x - from.x), f32::from(at.y - from.y));
        let page = self.layout.at(y);
        let [left, top, ..] = *self.layout.pages.get(page)?;
        let k = POINT / self.layout.zoom;
        Some((page, (x - left) * k, (y - top) * k))
    }

    fn link(&self, at: Point<Pixels>) -> Option<&Target> {
        let (page, x, y) = self.under(at)?;
        self.pages.get(&page)?.links.iter().find(|l| (l.at[0]..l.at[0] + l.at[2]).contains(&x) && (l.at[1]..l.at[1] + l.at[3]).contains(&y)).map(|l| &l.to)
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
        self.selected = None;
        if let Some((page, x, y)) = self.under(e.position)
            && let Some(text) = self.pages.get(&page).map(|p| &p.text)
        {
            if e.click_count >= 2 {
                self.selected = text.word_under(x, y, 2.).map(|w| {
                    let last = text.lines[w.0].len() - 1;
                    if e.click_count == 2 { ((page, w), (page, w)) } else { ((page, (w.0, 0)), (page, (w.0, last))) }
                });
            } else {
                // It becomes a selection when the pointer moves.
                self.dragging = true;
            }
        }
        cx.notify();
    }

    fn moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.dragging && e.pressed_button == Some(MouseButton::Left) {
            if let Some(room) = self.room.get() {
                // Past an edge, the pages come along.
                let by = f32::from((e.position.y - room.bottom()).max(px(0.)) + (e.position.y - room.top()).min(px(0.)));
                if by != 0. {
                    self.scroll_to(-f32::from(self.scroll.offset().x), self.top() + by);
                }
            }
            let place = self.under(e.position).and_then(|(page, x, y)| Some((page, self.pages.get(&page)?.text.nearest(x, y)?)));
            if let Some(place) = place {
                let from = self.selected.map_or(place, |s| s.0);
                if self.selected != Some((from, place)) {
                    self.selected = Some((from, place));
                    cx.notify();
                }
            }
            return;
        }
        self.dragging = false;
        let over = if self.link(e.position).is_some() {
            Over::Link
        } else if self.under(e.position).is_some_and(|(page, x, y)| self.pages.get(&page).is_some_and(|p| p.text.word_under(x, y, 3.).is_some())) {
            Over::Text
        } else {
            Over::Nothing
        };
        if self.over != over {
            self.over = over;
            cx.notify();
        }
    }

    fn selection(&self) -> Option<String> {
        let selected = self.selected?;
        let (a, b) = ordered(selected);
        let parts = self.pages.range(a.0..=b.0).filter_map(|(n, p)| part_in(*n, &p.text, selected).map(|f| p.text.between(f.from, f.to)));
        Some(parts.collect::<Vec<_>>().join("\r\n")).filter(|t| !t.is_empty())
    }

    fn go(&mut self, page: usize) {
        let page = page.min(self.sizes.len().saturating_sub(1));
        self.goal = Some((page, -layout::GAP / self.layout.pages.get(page).map_or(1000., |p| p[3])));
    }

    fn print(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let (Some(path), Stage::Open, None) = (self.path.clone(), &self.stage, &self.printing) else {
            return Err(Refusal::Failed(t!("Não há o que imprimir agora.").into()));
        };
        let (owner, password, count) = (kit::hwnd(window), self.password.clone(), self.sizes.len() as u32);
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
        let here = self.focus.is_focused(window);
        let tall = self.room.get().map_or(600., |b| f32::from(b.size.height));
        let mut by = |y: f32| {
            self.scroll_to(-f32::from(self.scroll.offset().x), self.top() + y);
            cx.notify();
            cx.stop_propagation();
        };
        let act = match (k, m.control) {
            ("o", true) => Act::Choose,
            ("p", true) => Act::Print,
            ("c", true) if here => Act::Copy,
            ("a", true) if here => Act::SelectAll,
            ("=" | "+", true) => Act::ZoomIn(true),
            ("-", true) => Act::ZoomIn(false),
            ("0", true) => Act::Fit { page: false },
            ("f3", false) => Act::Step { back: m.shift },
            ("home", _) if here => Act::Page { number: 1 },
            ("end", _) if here => Act::Page { number: usize::MAX },
            ("pagedown", false) => return by(tall * 0.9),
            ("pageup", false) => return by(-tall * 0.9),
            ("space", false) if here => return by(if m.shift { -tall * 0.9 } else { tall * 0.9 }),
            ("down", false) if here => return by(60.),
            ("up", false) if here => return by(-60.),
            ("right", false) if here => Act::Page { number: self.page() + 2 },
            ("left", false) if here => Act::Page { number: self.page().max(1) },
            ("escape", false) if !here => {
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
    const INFO: Info = Info::app("pdf", m!("Leitor de PDF"), IconName::BookOpen, Group::Apps, 960., 780.)
        .step("4.11", "Windows' own PDF engine for the pages, apps::pdf_text for the words. Forms are filled in in the browser")
        .moves(&["choose", "unlock", "zoom-in", "fit", "step", "select-all", "outline", "reveal"])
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
        Self {
            path: None, password: None, stage: Stage::Empty, work: None, _said: None, sizes: Vec::new(), zoom: Zoom::Width, layout: Layout::default(),
            scroll: ScrollHandle::new(), room: Rc::default(), goal: None, pictures: HashMap::new(), asked: HashSet::new(), pages: BTreeMap::new(),
            headings: Rc::default(), form: false, wanted: String::new(), found: BTreeMap::new(), hit: None, selected: None, dragging: false,
            over: Over::Nothing, printing: None, kept: suite::kept("pdf"), left: Vec::new(), outlined: false,
            browser: apps::roster::file_of("browser"), search, number, secret, focus, _heard: heard,
        }
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = args.into_iter().next() {
            self.open(path.into(), None, cx);
        }
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        self.path.as_deref().map_or(Self::INFO.title().into(), |p| name_of(p).into())
    }

    fn leave(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.leave_place();
        self.kept = suite::change_kept("pdf", |kept: &mut Kept| {
            self.left.drain(..).for_each(|place| kept.leave(place));
            if self.outlined {
                kept.outline = self.kept.outline;
            }
        });
        true
    }

    fn search(&self, _: &gpui::App) -> Option<Entity<InputState>> {
        matches!(self.stage, Stage::Open).then(|| self.search.clone())
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.path.clone() {
            self.open(path, self.password.clone(), cx);
        }
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            Act::Fill | Act::Print => self.path.as_ref().map(|p| vec![p.display().to_string()]).ok_or_else(|| Refusal::Failed(t!("Nada está aberto.").into())),
            _ => Ok(Vec::new()),
        }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Choose => {
                let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Abrir").into()) });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = asked.await
                        && let Some(path) = paths.into_iter().next()
                    {
                        let _ = this.update(cx, |this, cx| this.open(path, None, cx));
                    }
                })
                .detach();
            }
            Act::Open { path } => self.open(path.into(), None, cx),
            Act::Unlock => {
                let secret = self.secret.read(cx).value().to_string();
                self.secret.update(cx, |s, cx| s.set_value("", window, cx));
                if let Some(path) = self.path.clone().filter(|_| !secret.is_empty()) {
                    self.focus.focus(window, cx);
                    self.open(path, Some(secret), cx);
                }
            }
            Act::Page { number } => self.go(number.saturating_sub(1)),
            Act::ZoomIn(more) => {
                let k = self.layout.zoom * if more { 1.2 } else { 1. / 1.2 };
                self.zoom = Zoom::Times(k.clamp(LEAST, MOST));
            }
            Act::Fit { page } => self.zoom = if page { Zoom::Page } else { Zoom::Width },
            Act::Find { text } => {
                self.search.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
                self.look_for(text, cx);
                let pages: Vec<_> = self.found.iter().map(|(n, f)| serde_json::json!({ "page": n + 1, "times": f.len() })).collect();
                return Ok(serde_json::json!({ "pages": pages, "read": self.pages.len(), "of": self.sizes.len() }));
            }
            Act::Step { back } => self.step(back),
            Act::Copy => match self.selection() {
                Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                None => return Err(Refusal::Failed(t!("Nenhum texto está selecionado.").into())),
            },
            Act::SelectAll => {
                let mut ends = self.pages.iter().filter_map(|(n, p)| p.text.bounds().map(|(a, b)| ((*n, a), (*n, b))));
                self.selected = ends.next().map(|first| (first.0, ends.next_back().unwrap_or(first).1));
            }
            Act::Outline(on) => (self.kept.outline, self.outlined) = (on, true),
            Act::Fill => {
                let Some(browser) = self.browser.clone() else { return failed(t!("O navegador não está instalado.")) };
                let Some(path) = self.path.clone() else { return failed(t!("Nada está aberto.")) };
                launch(cx, move || std::process::Command::new(browser).arg(path).spawn().map(drop));
            }
            Act::Print => return self.print(window, cx),
            Act::Reveal => if let Some(path) = self.path.clone() {
                cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
            },
            Act::Read { page } => {
                let text = page.checked_sub(1).and_then(|p| self.pages.get(&p)).map(|p| p.text.all());
                return text.map(|t| serde_json::json!({ "page": page, "text": t })).ok_or_else(|| Refusal::Failed(t!("Esta página ainda não foi lida.").into()));
            }
        }
        done()
    }
}

impl Pdf {
    /// Lays the pages out for the room they have, and stays at the same place of the document.
    fn arrange(&mut self) {
        let Some(room) = self.room.get() else { return };
        let size = (f32::from(room.size.width), f32::from(room.size.height));
        let new = Layout::new(&self.sizes, self.zoom, size);
        let went = self.goal.take();
        if new != self.layout || went.is_some() {
            let old = self.layout.mark(self.top());
            let middle = (-f32::from(self.scroll.offset().x) + size.0 / 2.) / self.layout.width.max(1.);
            let first = self.layout.pages.is_empty();
            self.layout = new;
            let top = self.layout.find(went.unwrap_or(old));
            self.scroll_to(middle * self.layout.width - size.0 / 2., if first && went.is_none() { 0. } else { top });
        }
    }

    fn paper(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.arrange();
        let p = Palette::get(cx);
        let (room, this) = (self.room.clone(), cx.weak_entity());
        let measure = canvas(move |b, _, cx| {
            if room.get() != Some(b) {
                room.set(Some(b));
                // While it draws, a window does not take the request to draw again.
                let this = this.clone();
                cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
            }
        }, |_, _, _, _| {}).absolute().size_full();
        let tall = self.room.get().map_or(0., |b| f32::from(b.size.height));
        let seen = self.layout.at(self.top())..(self.layout.at(self.top() + tall) + 1).min(self.sizes.len());
        if let Some(work) = &self.work {
            work.near(seen.start);
        }
        let near = seen.start.saturating_sub(KEEP)..seen.end + KEEP;
        let far: Vec<usize> = self.pictures.keys().copied().filter(|n| !near.contains(n)).collect();
        for n in far {
            if let Some((_, picture)) = self.pictures.remove(&n) {
                cx.drop_image(picture, None);
            }
        }
        let shown = seen.start.saturating_sub(1)..(seen.end + 1).min(self.sizes.len());
        let pages: Vec<_> = shown.filter(|_| tall > 0.).map(|n| self.sheet(n, window, &p)).collect();
        let sheets = div().relative().w(px(self.layout.width)).h(px(self.layout.height)).children(pages);
        let cursor = match self.over {
            Over::Nothing => gpui::CursorStyle::Arrow,
            Over::Text => gpui::CursorStyle::IBeam,
            Over::Link => gpui::CursorStyle::PointingHand,
        };
        div().id("paper").relative().flex_1().min_h_0().min_w_0().overflow_hidden().bg(p.pane).cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|this, e, _, cx| this.moved(e, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, window, cx| {
                let by = f32::from(e.delta.pixel_delta(px(20.)).y);
                if e.modifiers.control && by != 0. {
                    this.send(Act::ZoomIn(by > 0.), window, cx);
                    cx.stop_propagation();
                } else {
                    // The pages that come into view are drawn.
                    cx.notify();
                }
            }))
            .child(measure)
            .child(ScrollArea::new("pages", sheets).track(&self.scroll).both())
            .into_any_element()
    }

    fn sheet(&mut self, n: usize, window: &Window, p: &Palette) -> impl IntoElement + use<> {
        let [x, y, w, h] = self.layout.pages[n];
        let width = ((w * window.scale_factor()).round() as u32).clamp(16, rf_win::look::pdf::MAX_WIDTH);
        let have = self.pictures.get(&n).cloned();
        if have.as_ref().is_none_or(|(drawn, _)| *drawn != width)
            && let Some(work) = &self.work
            && self.asked.insert((n, width))
        {
            work.draw(n, width);
        }
        let k = self.layout.zoom / POINT;
        let mark = |[x, y, w, h]: [f32; 4], ink: gpui::Hsla| div().absolute().left(px(x * k)).top(px(y * k)).w(px(w * k)).h(px(h * k)).bg(ink);
        let mut marks = Vec::new();
        if let Some(page) = self.pages.get(&n) {
            for (i, found) in self.found.get(&n).into_iter().flatten().enumerate() {
                let front = self.hit == Some((n, i));
                marks.extend(boxes(&page.text, *found).into_iter().map(|b| mark(b, p.warning.opacity(if front { 0.45 } else { 0.2 }))));
            }
            if let Some(part) = self.selected.and_then(|s| part_in(n, &page.text, s)) {
                // Paper is white in both themes.
                marks.extend(boxes(&page.text, part).into_iter().map(|b| mark(b, gpui::black().opacity(0.2))));
            }
        }
        // Until the sharp one is there, the one before is stretched.
        div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(gpui::white()).children(have.map(|(_, picture)| img(picture).size_full())).children(marks)
    }

    fn contents(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (headings, this) = (self.headings.clone(), cx.weak_entity());
        let here = self.page();
        let now = headings.iter().rposition(|h| h.page.is_some_and(|p| p <= here));
        gpui::uniform_list("contents", headings.len(), move |range: Range<usize>, _, cx| {
            range.map(|i| {
                let h = &headings[i];
                let row = ListRow::new(i, h.title.clone()).branch(h.depth, None).selected(now == Some(i)).disabled(h.page.is_none());
                match h.page {
                    Some(page) => {
                        let this = this.clone();
                        let go = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| drop(this.update(cx, |this, cx| this.send(Act::Page { number: page + 1 }, window, cx)));
                        row.trailing(muted((page + 1).to_string(), cx)).on_click(go)
                    }
                    None => row,
                }
            }).collect::<Vec<_>>()
        }).size_full()
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = matches!(self.stage, Stage::Open);
        let (at, all) = self.count();
        let said = match all {
            _ if self.wanted.trim().is_empty() => None,
            0 if self.pages.len() < self.sizes.len() => Some(tf!("Lendo {} de {}", self.pages.len(), self.sizes.len())),
            0 => Some(t!("Nada").into()),
            _ => Some(tf!("{at} de {all}")),
        };
        let outline = self.kept.outline && !self.headings.is_empty();
        toolbar().px(space::MD).py(space::SM)
            .child(IconButton::new("choose", IconName::FolderOpen, t!("Abrir")).on_click(press(cx, Act::Choose)))
            .child(IconButton::new("reveal", IconName::FolderSearch, t!("Mostrar na pasta")).disabled(self.path.is_none()).on_click(press(cx, Act::Reveal)))
            .child(IconButton::new("print", IconName::Printer, t!("Imprimir")).disabled(!open || self.printing.is_some()).on_click(press(cx, Act::Print)))
            .child(IconButton::new("outline", IconName::PanelLeft, t!("Sumário")).disabled(self.headings.is_empty()).selected(outline).on_click(press(cx, Act::Outline(!outline))))
            .when(open, |d| d
                .child(div().w(px(56.)).child(text_input(&self.number, cx)))
                .child(muted(tf!("de {}", self.sizes.len()), cx).flex_shrink_0())
                .child(IconButton::new("zoom-out", IconName::ZoomOut, t!("Diminuir")).on_click(press(cx, Act::ZoomIn(false))))
                .child(muted(format!("{:.0}%", self.layout.zoom * 100.), cx).w(px(44.)).text_center().flex_shrink_0())
                .child(IconButton::new("zoom-in", IconName::ZoomIn, t!("Aumentar")).on_click(press(cx, Act::ZoomIn(true))))
                .child(IconButton::new("fit-width", IconName::MoveHorizontal, t!("Largura da janela")).selected(self.zoom == Zoom::Width).on_click(press(cx, Act::Fit { page: false })))
                .child(IconButton::new("fit-page", IconName::File, t!("Página inteira")).selected(self.zoom == Zoom::Page).on_click(press(cx, Act::Fit { page: true }))))
            .child(div().flex_1())
            .when(open, |d| d
                .children(said.map(|t| muted(t, cx).flex_shrink_0()))
                .when(all > 0, |d| d
                    .child(IconButton::new("before", IconName::ChevronUp, t!("Anterior")).on_click(press(cx, Act::Step { back: true })))
                    .child(IconButton::new("after", IconName::ChevronDown, t!("Próximo")).on_click(press(cx, Act::Step { back: false }))))
                .child(div().w(px(220.)).child(search_field(&self.search, t!("Limpar"), cx))))
    }
}

impl Render for Pdf {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.stage {
            Stage::Empty => v_flex().flex_1()
                .child(div().flex_1().child(empty_state(IconName::BookOpen, t!("Nada aberto"), t!("Abra um PDF ou solte o arquivo aqui."), cx)))
                .child(h_flex().justify_center().pb(px(120.)).child(Button::new("open", t!("Abrir arquivo")).icon(IconName::FolderOpen).kind(ButtonKind::Primary).on_click(press(cx, Act::Choose))))
                .into_any_element(),
            Stage::Opening => v_flex().flex_1().items_center().justify_center().child(Spinner::new(t!("Abrindo"))).into_any_element(),
            Stage::Failed(why) => div().flex_1().child(empty_state(IconName::CircleAlert, t!("Este PDF não abriu"), why.clone(), cx)).into_any_element(),
            Stage::Locked { again } => v_flex().flex_1().items_center().justify_center().gap(space::MD)
                .child(kit::Icon::new(IconName::Lock).size(px(40.)))
                .child(typography::TITLE.apply(div()).child(t!("Este PDF pede uma senha")))
                .when(*again, |d| d.child(muted(t!("A senha não é esta."), cx)))
                .child(h_flex().gap(space::SM)
                    .child(div().w(px(240.)).child(password_field(&self.secret, cx)))
                    .child(Button::new("unlock", t!("Abrir")).kind(ButtonKind::Primary).on_click(press(cx, Act::Unlock))))
                .into_any_element(),
            Stage::Open => {
                let paper = self.paper(window, cx);
                if self.kept.outline && !self.headings.is_empty() {
                    let side = v_flex().size_full().p(space::SM).child(self.contents(cx));
                    div().flex_1().min_h_0().child(Split::new("split", t!("Largura do sumário"), px(260.), side, h_flex().size_full().items_stretch().child(paper))).into_any_element()
                } else {
                    h_flex().flex_1().min_h_0().items_stretch().child(paper).into_any_element()
                }
            }
        };
        let now = (self.page() + 1).to_string();
        if !self.number.focus_handle(cx).is_focused(window) && self.number.read(cx).value() != now.as_str() {
            self.number.update(cx, |n, cx| n.set_value(now, window, cx));
        }
        v_flex().id("pdf").size_full().min_h_0().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| {
                if let Some(path) = files.paths().first() {
                    this.open(path.clone(), None, cx);
                }
            }))
            .child(self.bar(cx))
            .children((self.form && self.browser.is_some() && matches!(self.stage, Stage::Open)).then(|| div().px(space::MD).pb(space::SM).child(
                Banner::new("form", t!("Este documento tem campos para preencher."), Tone::Neutral)
                    .action(Button::new("fill", t!("Preencher no navegador")).compact().on_click(press(cx, Act::Fill)))
                    .on_close(t!("Dispensar"), { let this = cx.entity(); move |_, cx| this.update(cx, |this, cx| { this.form = false; cx.notify(); }) }))))
            .children(self.printing.clone().map(|t| div().px(space::MD).pb(space::SM).child(Spinner::new(t))))
            .child(body)
    }
}

fn main() {
    suite::run::<Pdf>();
    // Everything is saved and closed: Windows' engine can keep the process from ending.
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

    /// Needs the printer that writes PDF files. `PDF_FROM` and `PDF_TO` say which file goes where.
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
