//! Drawing on a blank paper or on a picture: lines, shapes, text, and what is not to be read made unreadable.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{cell::Cell, ffi::OsString, path::{Path, PathBuf}, rc::Rc, sync::Arc};

use apps::{marks::{Colour, Doc, Kind, MOST, Mark, Pt}, picture::{self, Original}};
use gpui::{
    Bounds, ClipboardEntry, CursorStyle, DispatchPhase, ExternalPaths, Focusable, InteractiveElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, PathBuilder, PathPromptOptions, Pixels, Point, RenderImage, ScrollHandle, StyledImage, canvas, img, point, rgb,
};
use image::RgbaImage;
use kit::{Answer, Checkbox, Dialog, InputEvent, Palette, ScrollArea, Spinner, Stepper, Swatches, text_input};
use system::{Need, offers};
use suite::prelude::*;

acts! {
    Tool(usize),
    Colour(usize),
    Width(i64),
    Letters(i64),
    Full(bool),
    Zoom(usize),
    ZoomIn(bool),
    New { width: u32, height: u32 },
    Open { path: String },
    Choose,
    Size { width: u32, height: u32 },
    Write { text: String, x: f32, y: f32 },
    Keep,
    KeepAs,
    Save { path: String },
    Copy,
    Paste,
    Undo,
    Redo,
    Delete,
    Discard,
    Reveal,
}

const TOOLS: [(&str, IconName); 12] = [
    (m!("Selecionar"), IconName::MousePointer),
    (m!("Lápis"), IconName::Pencil),
    (m!("Marca-texto"), IconName::Highlighter),
    (m!("Borracha"), IconName::Eraser),
    (m!("Linha"), IconName::Minus),
    (m!("Seta"), IconName::MoveUpRight),
    (m!("Retângulo"), IconName::Square),
    (m!("Elipse"), IconName::Circle),
    (m!("Texto"), IconName::Type),
    (m!("Preencher"), IconName::PaintBucket),
    (m!("Esconder"), IconName::EyeOff),
    (m!("Mover a vista"), IconName::Move),
];
const SELECT: usize = 0;
const TEXT: usize = 8;
const FILL: usize = 9;
const PAN: usize = 11;

const COLOURS: [(u32, &str); 12] = [
    (0x1b1b1b, m!("Preto")), (0x7a7a7a, m!("Cinza")), (0xffffff, m!("Branco")), (0xe5342b, m!("Vermelho")), (0xf28c28, m!("Laranja")), (0xf7c71e, m!("Amarelo")),
    (0x35a853, m!("Verde")), (0x12a5a0, m!("Turquesa")), (0x2f6fed, m!("Azul")), (0x7c4dde, m!("Roxo")), (0xe14b94, m!("Rosa")), (0x8a5a35, m!("Marrom")),
];

/// 0 is what fits.
const ZOOMS: [(&str, f32); 7] = [(m!("Ajustar"), 0.), ("25%", 0.25), ("50%", 0.5), ("100%", 1.), ("200%", 2.), ("400%", 4.), ("800%", 8.)];
const PAPER: (u32, u32) = (1280, 720);
const STEPS: usize = 200;

/// What waits for the user to let the drawing go.
#[derive(Clone)]
enum After {
    Close,
    New(u32, u32),
    Open(PathBuf),
}

enum Hand {
    Making(Mark),
    /// A mark, where it was, and where the pointer took it.
    Moving(usize, Arc<Mark>, Pt),
    Pan(Point<Pixels>, Point<Pixels>),
}

pub struct Draw {
    doc: Doc,
    before: Vec<Doc>,
    after: Vec<Doc>,
    /// What is in the file.
    kept: Doc,
    path: Option<PathBuf>,
    /// What the file said besides its picture.
    from: Option<Arc<Original>>,
    tool: usize,
    colour: usize,
    width: i64,
    letters: i64,
    full: bool,
    zoom: f32,
    hand: Option<Hand>,
    chosen: Option<usize>,
    writing: Option<(Pt, Option<usize>)>,
    field: Entity<InputState>,
    /// The size of the paper as it is typed, and the one that it says.
    size: Entity<InputState>,
    said: (u32, u32),
    /// The drawing as a picture, which one it is of, and the same for the screen.
    flat: Option<(Doc, Arc<RgbaImage>)>,
    shown: Option<Arc<RenderImage>>,
    making: bool,
    saving: bool,
    asking: Option<After>,
    /// A file that is there already, and that nobody said may be written over.
    over: Option<PathBuf>,
    /// Where the paper is on screen, and the room it has.
    sheet: Rc<Cell<Bounds<Pixels>>>,
    room: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    focus: gpui::FocusHandle,
}

impl EventEmitter<Note> for Draw {}

/// "1280 x 720", with anything between the numbers.
fn sides(text: &str) -> Option<(u32, u32)> {
    let mut numbers = text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().ok());
    let two = (numbers.next()??, numbers.next()??);
    numbers.next().is_none().then_some(two)
}

impl Draw {
    fn ink(&self) -> Colour {
        let [_, r, g, b] = COLOURS[self.colour].0.to_be_bytes();
        [r, g, b]
    }

    fn k(&self) -> f32 {
        if self.zoom > 0. {
            return self.zoom;
        }
        let ((w, h), room) = (self.doc.size(), self.room.get().size);
        (f32::from(room.width - px(32.)) / w as f32).min(f32::from(room.height - px(32.)) / h as f32).clamp(0.02, 1.)
    }

    fn spot(&self, at: Point<Pixels>) -> Pt {
        let (o, k) = (self.sheet.get().origin, self.k());
        (f32::from(at.x - o.x) / k, f32::from(at.y - o.y) / k)
    }

    /// A step that can be taken back.
    fn change(&mut self, doc: Doc, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.doc, doc);
        self.before.push(old);
        if self.before.len() > STEPS {
            self.before.remove(0);
        }
        self.after.clear();
        self.make(cx);
    }

    fn add(&mut self, mark: Mark, cx: &mut Context<Self>) {
        let mut doc = self.doc.clone();
        doc.marks.push(Arc::new(mark));
        self.change(doc, cx);
    }

    /// Makes the picture of the drawing as it is, one at a time.
    fn make(&mut self, cx: &mut Context<Self>) {
        if self.making || self.flat.as_ref().is_some_and(|f| f.0 == self.doc) {
            return;
        }
        self.making = true;
        let (doc, last) = (self.doc.clone(), self.flat.clone());
        let work = move || {
            let picture = doc.flat(last.as_ref().map(|(d, p)| (d, &**p)));
            let shown = picture::to_screen(picture.clone());
            (doc, Arc::new(picture), shown)
        };
        job(cx, work, |this, (doc, picture, shown), cx| {
            this.making = false;
            this.flat = Some((doc, picture));
            if let Some(old) = this.shown.replace(shown) {
                cx.drop_image(old, None);
            }
            // It may have changed since.
            this.make(cx);
        });
    }

    fn start(&mut self, doc: Doc, path: Option<PathBuf>, from: Option<Arc<Original>>, cx: &mut Context<Self>) {
        (self.kept, self.doc, self.path, self.from) = (doc.clone(), doc, path, from);
        // As thick to the eye on a large picture as on a small one.
        let long = i64::from(self.doc.size().0.max(self.doc.size().1));
        (self.width, self.letters) = ((long / 320).clamp(1, 64), (long / 40).clamp(8, 400));
        (self.before, self.after, self.hand, self.chosen, self.writing, self.zoom) = (Vec::new(), Vec::new(), None, None, None, 0.);
        self.make(cx);
        cx.notify();
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        let from = path.clone();
        job(cx, move || picture::read(&from), move |this, read, cx| match read {
            Ok(o) if o.picture.width().max(o.picture.height()) > MOST => cx.emit(Note::Refused(Refusal::Failed(tf!("A imagem passa de {MOST} pontos de lado.")))),
            Ok(o) => {
                let doc = Doc { paper: Arc::new(o.picture.clone()), marks: Vec::new() };
                this.start(doc, Some(path), Some(Arc::new(o)), cx);
            }
            Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A imagem não abriu: {e:#}")))),
        });
    }

    fn changed(&self) -> bool {
        self.doc != self.kept
    }

    /// Now, or once the user lets the drawing go.
    fn then(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        if self.changed() {
            self.asking = Some(after);
        } else {
            self.follow(after, window, cx);
        }
    }

    fn follow(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        match after {
            After::Close => suite::close::<Self>(window),
            After::New(w, h) => self.start(Doc::blank(w, h), None, None, cx),
            After::Open(path) => self.open(path, cx),
        }
    }

    fn save(&mut self, to: PathBuf, cx: &mut Context<Self>) -> Outcome {
        if self.saving {
            return failed(t!("O desenho já está sendo salvo."));
        }
        let to = if to.extension().is_none() { to.with_extension("png") } else { to };
        if !picture::writes(&to) {
            return failed(t!("Salve como PNG, JPG, WebP, BMP ou TIFF."));
        }
        self.saving = true;
        let (doc, last, from, path) = (self.doc.clone(), self.flat.clone(), self.from.clone(), to.clone());
        let work = move || {
            let flat = doc.flat(last.as_ref().map(|(d, p)| (d, &**p)));
            let whole = from.as_ref().map_or_else(|| Original::new(flat.clone()), |o| o.with(flat.clone()));
            picture::write(&whole, &picture::Recipe::default(), &path).map(|()| doc)
        };
        job(cx, work, move |this, saved, cx| {
            this.saving = false;
            match saved {
                Ok(doc) => {
                    cx.emit(Note::Done(tf!("Salvo como {}", to.file_name().unwrap_or_default().to_string_lossy()).into()));
                    (this.kept, this.path) = (doc, Some(to));
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O desenho não foi salvo: {e:#}")))),
            }
        });
        done()
    }

    fn save_as(&mut self, cx: &mut Context<Self>) {
        let dir = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).or_else(dirs::picture_dir).unwrap_or_default();
        let name = self.path.as_ref().and_then(|p| p.file_name()).map_or("Desenho.png".into(), |n| n.to_string_lossy().into_owned());
        let asked = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Some(mut path) = chosen(&this, asked, cx).await else { return };
            // Windows asked about the name as it was typed, and not about the one it gets here.
            let there = path.extension().is_none() && {
                path.set_extension("png");
                let to = path.clone();
                cx.background_executor().spawn(async move { to.exists() }).await
            };
            let _ = this.update(cx, |this, cx| {
                if there {
                    this.over = Some(path);
                    cx.notify();
                } else if let Err(why) = this.save(path, cx) {
                    cx.emit(Note::Refused(why));
                }
            });
        }).detach();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let (doc, last) = (self.doc.clone(), self.flat.clone());
        let work = move || picture::to_clipboard(doc.flat(last.as_ref().map(|(d, p)| (d, &**p))));
        job(cx, work, |_, copied, cx| cx.emit(match copied {
            Ok(()) => Note::Done(t!("Desenho copiado").into()),
            Err(e) => Note::Refused(Refusal::Failed(tf!("O desenho não foi copiado: {e}"))),
        }));
    }

    fn paste(&mut self, cx: &mut Context<Self>) -> Outcome {
        let entries = cx.read_from_clipboard().map(|c| c.into_entries().collect::<Vec<_>>()).unwrap_or_default();
        for entry in entries {
            let read: Box<dyn FnOnce() -> anyhow::Result<RgbaImage> + Send> = match entry {
                ClipboardEntry::Image(i) => Box::new(move || Ok(image::load_from_memory(&i.bytes)?.into_rgba8())),
                ClipboardEntry::ExternalPaths(p) if p.paths().len() == 1 => {
                    let path = p.paths()[0].clone();
                    Box::new(move || Ok(picture::read(&path)?.picture))
                }
                ClipboardEntry::String(s) if offers(Need::Letters) && !s.text().trim().is_empty() => {
                    self.add(Mark::new(Kind::Text(s.text().trim().chars().take(2000).collect()), (16., 16.), self.ink(), self.letters as f32), cx);
                    self.pick_last();
                    return done();
                }
                _ => continue,
            };
            job(cx, read, |this, read, cx| match read {
                Ok(p) => {
                    // A paper with nothing on it takes the size of the picture.
                    let (w, h) = this.doc.size();
                    if this.doc.marks.is_empty() && this.path.is_none() && (p.width() > w || p.height() > h) && p.width().max(p.height()) <= MOST {
                        let doc = Doc { paper: Arc::new(p), marks: Vec::new() };
                        this.change(doc, cx);
                    } else {
                        this.add(Mark::new(Kind::Picture(Arc::new(p)), (0., 0.), [0; 3], 1.), cx);
                        this.pick_last();
                    }
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A imagem copiada não abriu: {e:#}")))),
            });
            return done();
        }
        failed(t!("Não há imagem nem texto copiado."))
    }

    fn pick_last(&mut self) {
        (self.tool, self.chosen) = (SELECT, self.doc.marks.len().checked_sub(1));
    }

    fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        let (from, to) = if back { (&mut self.before, &mut self.after) } else { (&mut self.after, &mut self.before) };
        if let Some(doc) = from.pop() {
            to.push(std::mem::replace(&mut self.doc, doc));
            self.chosen = None;
            self.make(cx);
        }
    }

    /// Puts what was written on the paper.
    fn written(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, old)) = self.writing.take() else { return };
        let text = self.field.read(cx).value().trim().to_string();
        self.focus.focus(window, cx);
        let mut doc = self.doc.clone();
        match old.filter(|&i| i < doc.marks.len()) {
            Some(i) if text.is_empty() => drop(doc.marks.remove(i)),
            Some(i) => doc.marks[i] = Arc::new(Mark { kind: Kind::Text(text), ..(*doc.marks[i]).clone() }),
            None if text.is_empty() => return,
            None => doc.marks.push(Arc::new(Mark::new(Kind::Text(text), at, self.ink(), self.letters as f32))),
        }
        self.chosen = None;
        if doc != self.doc {
            self.change(doc, cx);
        }
    }

    fn write(&mut self, at: Pt, old: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let text = old.and_then(|i| match &self.doc.marks[i].kind {
            Kind::Text(t) => Some(t.clone()),
            _ => None,
        }).unwrap_or_default();
        self.writing = Some((at, old));
        self.field.update(cx, |f, cx| {
            f.set_value(text, window, cx);
            f.focus(window, cx);
        });
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The focus is given here: to the paper, or to the text that is written on it.
        window.prevent_default();
        let at = self.spot(e.position);
        if self.writing.is_some() {
            return self.written(window, cx);
        }
        self.focus.focus(window, cx);
        let kind = match self.tool {
            SELECT => {
                self.chosen = self.doc.at(at);
                if let Some(i) = self.chosen {
                    let mark = self.doc.marks[i].clone();
                    if e.click_count > 1 && matches!(mark.kind, Kind::Text(_)) {
                        self.write(mark.points[0], Some(i), window, cx);
                    } else {
                        self.hand = Some(Hand::Moving(i, mark, at));
                    }
                }
                return cx.notify();
            }
            TEXT => {
                self.write((at.0, at.1 - self.letters as f32 * 0.7), None, window, cx);
                return cx.notify();
            }
            FILL => {
                let (doc, last, ink) = (self.doc.clone(), self.flat.clone(), self.ink());
                let work = move || apps::marks::fill(doc.flat(last.as_ref().map(|(d, p)| (d, &**p))), at, ink);
                return job(cx, work, |this, paint, cx| if let Some(paint) = paint {
                    this.add(paint, cx);
                });
            }
            PAN => {
                self.hand = Some(Hand::Pan(e.position, self.scroll.offset()));
                return;
            }
            1 => Kind::Pencil,
            2 => Kind::Marker,
            3 => Kind::Eraser,
            4 => Kind::Line,
            5 => Kind::Arrow,
            6 => Kind::Box { full: self.full },
            7 => Kind::Oval { full: self.full },
            _ => Kind::Hide,
        };
        self.hand = Some(Hand::Making(Mark::new(kind, at, self.ink(), self.width as f32)));
        cx.notify();
    }

    fn drag(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let at = self.spot(e.position);
        match &mut self.hand {
            // Let go outside the window.
            Some(_) if e.pressed_button != Some(MouseButton::Left) => return self.up(cx),
            Some(Hand::Making(mark)) => mark.go(at, e.modifiers.shift),
            Some(Hand::Moving(i, was, from)) => {
                let by = (at.0 - from.0, at.1 - from.1);
                // The mark under the pointer is the drawing's; the step back is made when it is let go.
                self.doc.marks[*i] = if by == (0., 0.) { was.clone() } else { Arc::new(was.moved(by)) };
                self.make(cx);
            }
            Some(Hand::Pan(from, was)) => self.scroll.set_offset(*was + (e.position - *from)),
            None => return,
        }
        cx.notify();
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        match self.hand.take() {
            Some(Hand::Making(mark)) if mark.counts() => self.add(mark, cx),
            Some(Hand::Moving(i, was, _)) if !Arc::ptr_eq(&self.doc.marks[i], &was) => {
                let now = self.doc.clone();
                self.doc.marks[i] = was;
                self.change(now, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if self.writing.is_some() {
            if e.keystroke.key == "escape" {
                self.writing = None;
                self.focus.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // What is typed in the size of the paper is not a shortcut.
        if self.size.focus_handle(cx).contains_focused(window, cx) {
            return;
        }
        let tool = |t| Act::Tool(t);
        let act = match (e.keystroke.key.as_str(), m.control, m.shift) {
            ("z", true, false) => Act::Undo,
            ("y", true, false) | ("z", true, true) => Act::Redo,
            ("s", true, false) => Act::Keep,
            ("s", true, true) => Act::KeepAs,
            ("o", true, false) => Act::Choose,
            ("n", true, false) => return self.then(After::New(PAPER.0, PAPER.1), window, cx),
            ("c", true, false) => Act::Copy,
            ("v", true, false) => Act::Paste,
            ("+" | "=", true, _) => Act::ZoomIn(true),
            ("-", true, _) => Act::ZoomIn(false),
            ("0", true, _) => Act::Zoom(0),
            ("delete" | "backspace", false, _) if self.chosen.is_some() => Act::Delete,
            ("escape", false, _) => {
                (self.chosen, self.hand) = (None, None);
                return cx.notify();
            }
            ("v", false, false) => tool(SELECT),
            ("p", false, false) => tool(1),
            ("m", false, false) => tool(2),
            ("e", false, false) => tool(3),
            ("l", false, false) => tool(4),
            ("a", false, false) => tool(5),
            ("r", false, false) => tool(6),
            ("o", false, false) => tool(7),
            ("t", false, false) => tool(TEXT),
            ("f", false, false) => tool(FILL),
            ("h", false, false) => tool(PAN),
            _ => return,
        };
        cx.stop_propagation();
        self.send(act, window, cx);
    }
}

impl Part for Draw {
    type Act = Act;
    const INFO: Info = Info::app("draw", m!("Desenho"), IconName::Paintbrush, Group::Apps, 1080., 720.)
        .step("4.17", "apps: marks")
        .moves(&["tool", "colour", "width", "letters", "full", "zoom", "zoom-in", "choose", "keep", "keep-as", "paste", "delete", "discard", "reveal"])
        .commands(&[
            Command::change("new", "Starts an empty picture").with(r#"{"width":1280,"height":720}"#),
            Command::reaches("open", "Opens a picture to draw on", m!("A imagem será aberta.")).with(r#"{"path":"C:\\Imagens\\mapa.png"}"#),
            Command::change("size", "Changes the size of the paper, from its left top corner").with(r#"{"width":800,"height":600}"#),
            Command::change("write", "Writes a text on the paper").with(r#"{"text":"Aqui","x":40,"y":60}"#),
            Command::change("save", "Saves the picture as a new file").with(r#"{"path":"C:\\Imagens\\mapa 2.png"}"#),
            Command::change("copy", "Copies the picture"),
            Command::change("undo", "Takes back the last step"),
            Command::change("redo", "Does again the step that was taken back"),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let field = text_field(t!("Escreva e tecle Enter"), window, cx);
        cx.subscribe_in(&field, window, |this, _, e: &InputEvent, window, cx| if matches!(e, InputEvent::PressEnter { .. }) {
            this.written(window, cx);
            cx.notify();
        }).detach();
        let size = text_field(t!("Largura x altura"), window, cx);
        cx.subscribe_in(&size, window, |this, field, e: &InputEvent, window, cx| if matches!(e, InputEvent::PressEnter { .. }) {
            match sides(&field.read(cx).value()) {
                Some((width, height)) => this.send(Act::Size { width, height }, window, cx),
                None => cx.emit(Note::Refused(Refusal::Failed(t!("Escreva a largura e a altura, como 1280 x 720.").into()))),
            }
        }).detach();
        let doc = Doc::blank(PAPER.0, PAPER.1);
        let mut this = Self {
            kept: doc.clone(), doc, before: Vec::new(), after: Vec::new(), path: None, from: None, tool: 1, colour: 0, width: 4, letters: 32, full: false, zoom: 0., hand: None,
            chosen: None, writing: None, field, size, said: (0, 0), flat: None, shown: None, making: false, saving: false, asking: None, over: None, sheet: Rc::default(), room: Rc::default(),
            scroll: ScrollHandle::new(), focus,
        };
        this.make(cx);
        this
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = args.into_iter().next() {
            self.open(path.into(), cx);
        }
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map_or(t!("Desenho").into(), |n| n.to_string_lossy().into_owned());
        if self.changed() { tf!("{name}, não salvo").into() } else { name.into() }
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.written(window, cx);
        if self.changed() {
            self.asking = Some(After::Close);
            cx.notify();
        }
        self.asking.is_none()
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        self.written(window, cx);
        match act {
            Act::Tool(TEXT) | Act::Write { .. } if !offers(Need::Letters) => return Err(Refusal::Wrong("this system cannot write in a picture".into())),
            Act::Tool(tool) => {
                self.tool = tool.min(TOOLS.len() - 1);
                self.chosen = None;
                self.focus.focus(window, cx);
            }
            Act::Colour(i) => {
                self.colour = i.min(COLOURS.len() - 1);
                self.restyle(cx, |m, this| m.colour = this.ink());
            }
            Act::Width(w) => {
                self.width = w.clamp(1, 64);
                self.restyle(cx, |m, this| if !matches!(m.kind, Kind::Text(_)) {
                    m.width = this.width as f32;
                });
            }
            Act::Letters(h) => {
                self.letters = h.clamp(8, 400);
                self.restyle(cx, |m, this| if matches!(m.kind, Kind::Text(_)) {
                    m.width = this.letters as f32;
                });
            }
            Act::Full(on) => {
                self.full = on;
                self.restyle(cx, |m, _| if let Kind::Box { full } | Kind::Oval { full } = &mut m.kind {
                    *full = on;
                });
            }
            Act::Zoom(i) => self.zoom = ZOOMS[i.min(ZOOMS.len() - 1)].1,
            Act::ZoomIn(more) => {
                let now = self.k();
                let steps = ZOOMS[1..].iter().map(|z| z.1);
                self.zoom = if more { steps.into_iter().find(|z| *z > now * 1.01) } else { steps.rev().find(|z| *z < now * 0.99) }.unwrap_or(self.zoom);
            }
            Act::New { .. } | Act::Open { .. } if self.changed() => return failed(t!("O desenho atual ainda não foi salvo.")),
            Act::New { width, height } => self.follow(After::New(width, height), window, cx),
            Act::Open { path } => self.follow(After::Open(path.into()), window, cx),
            Act::Choose => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Abrir").into()) });
                cx.spawn_in(window, async move |this, cx| {
                    if let Some(paths) = chosen(&this, asked, cx).await && let Some(path) = paths.into_iter().next() {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.then(After::Open(path), window, cx);
                            cx.notify();
                        });
                    }
                }).detach();
            }
            Act::Size { width, height } => {
                if width == 0 || height == 0 || width.max(height) > MOST {
                    return failed(tf!("A folha vai de 1 a {MOST} pontos de lado."));
                }
                if (width, height) != self.doc.size() {
                    let doc = self.doc.sized(width, height);
                    self.change(doc, cx);
                }
            }
            Act::Write { text, x, y } => {
                let mark = Mark::new(Kind::Text(text), (x, y), self.ink(), self.letters as f32);
                if !mark.counts() || !x.is_finite() || !y.is_finite() {
                    return failed(t!("Falta o texto, ou o lugar dele."));
                }
                self.add(mark, cx);
            }
            Act::Keep => match self.path.clone().filter(|p| picture::writes(p)) {
                Some(path) => return self.save(path, cx),
                None => self.save_as(cx),
            },
            Act::KeepAs => self.save_as(cx),
            Act::Save { path } => {
                let path = PathBuf::from(path);
                if path.exists() || path.with_extension("png").exists() && path.extension().is_none() {
                    return failed(t!("Já existe um arquivo com esse nome."));
                }
                return self.save(path, cx);
            }
            Act::Copy => self.copy(cx),
            Act::Paste => return self.paste(cx),
            Act::Undo => self.step(true, cx),
            Act::Redo => self.step(false, cx),
            Act::Delete => if let Some(i) = self.chosen.take().filter(|&i| i < self.doc.marks.len()) {
                let mut doc = self.doc.clone();
                doc.marks.remove(i);
                self.change(doc, cx);
            },
            Act::Discard => if let Some(after) = self.asking.take() {
                self.kept = self.doc.clone();
                self.follow(after, window, cx);
            },
            Act::Reveal => if let Some(path) = self.path.clone() {
                cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
            },
        }
        done()
    }
}

impl Draw {
    /// Gives the chosen mark the look that was just picked.
    fn restyle(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Mark, &Self)) {
        let Some(i) = self.chosen.filter(|&i| i < self.doc.marks.len()) else { return };
        let mut mark = (*self.doc.marks[i]).clone();
        change(&mut mark, self);
        if mark != *self.doc.marks[i] {
            let mut doc = self.doc.clone();
            doc.marks[i] = Arc::new(mark);
            self.change(doc, cx);
        }
    }

    fn paper(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::get(cx);
        let (k, (w, h)) = (self.k(), self.doc.size());
        let this = cx.entity();
        let sheet = self.sheet.clone();
        // What is not in the picture yet: the mark in the hand, and the ones that wait for the next picture.
        let mut fresh: Vec<Arc<Mark>> = match &self.flat {
            Some((doc, _)) if self.doc.grew(doc) => self.doc.marks[doc.marks.len()..].to_vec(),
            _ => Vec::new(),
        };
        if let Some(Hand::Making(mark)) = &self.hand {
            fresh.push(Arc::new(mark.clone()));
        }
        let held = self.hand.is_some();
        let over = canvas(move |b, _, _| sheet.set(b), move |b, (), window, _| {
            let at = |p: Pt| point(b.origin.x + px(p.0 * k), b.origin.y + px(p.1 * k));
            for mark in fresh.iter().filter(|m| !matches!(m.kind, Kind::Picture(_))) {
                let (full, ink) = match mark.kind {
                    Kind::Box { full } | Kind::Oval { full } => (full, 1.),
                    Kind::Hide => (true, 0.5),
                    Kind::Marker => (false, 0.4),
                    _ => (false, 1.),
                };
                let [r, g, bl] = if mark.kind == Kind::Eraser { [255; 3] } else if mark.kind == Kind::Hide { [128; 3] } else { mark.colour };
                let colour = gpui::Hsla::from(rgb(u32::from_be_bytes([0, r, g, bl]))).opacity(ink);
                let wide = mark.line() * k;
                for line in mark.lines() {
                    let mut path = if full { PathBuilder::fill() } else { PathBuilder::stroke(px(wide)) };
                    path.move_to(at(line[0]));
                    match line[..] {
                        [p] => path.line_to(at((p.0 + 0.5, p.1))),
                        _ => line[1..].iter().for_each(|p| path.line_to(at(*p))),
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour);
                    }
                }
            }
            if held {
                // Wherever the pointer goes, it still has the mark.
                let (moves, ends) = (this.clone(), this.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| if phase == DispatchPhase::Capture {
                    moves.update(cx, |this, cx| this.drag(e, cx));
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                    ends.update(cx, |this, cx| this.up(cx));
                });
            }
        }).absolute().size_full();
        let frame = self.chosen.and_then(|i| self.doc.marks.get(i)).map(|m| {
            let [l, t, r, b] = m.bounds();
            div().absolute().left(px(l * k - 4.)).top(px(t * k - 4.)).w(px((r - l) * k + 8.)).h(px((b - t) * k + 8.))
                // Seen on any colour.
                .border_1().border_color(gpui::black().opacity(0.7)).child(div().size_full().border_1().border_dashed().border_color(gpui::white()))
        });
        let field = self.writing.map(|(at, _)| div().absolute().left(px(at.0 * k)).top(px(at.1 * k)).w(px(280.)).occlude().rounded(kit::tokens::radius::MEDIUM).bg(rgb(if p.dark { 0x2b2b2b } else { 0xffffff })).shadow_md().child(text_input(&self.field, cx)));
        let cursor = match self.tool {
            SELECT => CursorStyle::Arrow,
            TEXT => CursorStyle::IBeam,
            PAN => CursorStyle::OpenHand,
            _ => CursorStyle::Crosshair,
        };
        div().id("sheet").relative().flex_shrink_0().w(px(w as f32 * k)).h(px(h as f32 * k)).bg(gpui::white()).shadow_md().cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .children(self.shown.clone().map(|s| img(s).absolute().size_full().object_fit(ObjectFit::Fill)))
            .child(over).children(frame).children(field)
    }

    fn side(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
                let chosen = self.chosen.and_then(|i| self.doc.marks.get(i)).map(|m| m.kind.clone());
        let text = self.tool == TEXT || matches!(chosen, Some(Kind::Text(_)));
        let shape = matches!(self.tool, 6 | 7) || matches!(chosen, Some(Kind::Box { .. } | Kind::Oval { .. }));
        let colours = COLOURS.map(|(c, name)| (gpui::Hsla::from(rgb(c)), lang::say(name)));
        let zoom = ZOOMS.iter().position(|z| z.1 == self.zoom);
        v_flex().w(px(250.)).flex_shrink_0().h_full().p(space::LG).gap(space::LG)
            .child(v_flex().gap(space::SM).child(section_label(t!("Cor"), cx)).child(Swatches::new("colour", t!("Cor"), colours, Some(self.colour)).on_select(pick(cx, Act::Colour))))
            .child(if text {
                v_flex().gap(space::SM).child(section_label(t!("Tamanho da letra"), cx)).child(Stepper::new("letters", t!("Tamanho da letra"), self.letters, 8..=400).unit("px").on_change(pick(cx, Act::Letters)))
            } else {
                v_flex().gap(space::SM).child(section_label(t!("Espessura"), cx)).child(Stepper::new("width", t!("Espessura"), self.width, 1..=64).unit("px").on_change(pick(cx, Act::Width)))
            })
            .when(shape, |d| d.child(Checkbox::new("full", t!("Cheia por dentro"), self.full).on_change(pick(cx, Act::Full))))
            .when(chosen.is_some(), |d| d.child(Button::new("delete", t!("Apagar o que está marcado")).icon(IconName::Trash).on_click(press(cx, Act::Delete))))
            .child(v_flex().gap(space::SM).child(section_label(t!("Folha"), cx))
                .child(text_input(&self.size, cx)))
            .child(v_flex().gap(space::SM).child(section_label(t!("Vista"), cx))
                .child(kit::Select::new("zoom", t!("Vista"), ZOOMS.map(|z| lang::say(z.0)), zoom).placeholder(format!("{:.0}%", self.k() * 100.)).on_select(pick(cx, Act::Zoom))))
            .child(div().flex_1())
            .when(self.saving, |d| d.child(Spinner::new(t!("Salvando"))))
            .child(Button::new("keep", t!("Salvar")).kind(ButtonKind::Primary).icon(IconName::Save).disabled(self.saving || !self.changed() && self.path.is_some()).on_click(press(cx, Act::Keep)))
            .child(Button::new("keep-as", t!("Salvar como")).disabled(self.saving).on_click(press(cx, Act::KeepAs)))
    }
}

impl Render for Draw {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        if self.said != self.doc.size() {
            self.said = self.doc.size();
            let text = format!("{} x {}", self.said.0, self.said.1);
            self.size.update(cx, |f, cx| f.set_value(text, window, cx));
        }
        let (room, me) = (self.room.clone(), cx.weak_entity());
        let measure = canvas(move |b, _, cx| {
            if room.get() != b {
                room.set(b);
                // While it draws, a window does not take the request to draw again.
                let me = me.clone();
                cx.defer(move |cx| drop(me.update(cx, |_, cx| cx.notify())));
            }
        }, |_, _, _, _| {}).absolute().size_full();
        let tools = TOOLS.iter().enumerate().filter(|(i, _)| *i != TEXT || offers(Need::Letters)).map(|(i, &(name, icon))| IconButton::new(("tool", i), icon, lang::say(name)).selected(i == self.tool).on_click(press(cx, Act::Tool(i)))).collect::<Vec<_>>();
        let blank = cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
            this.written(window, cx);
            this.then(After::New(PAPER.0, PAPER.1), window, cx);
            cx.notify();
        });
        let bar = h_flex().flex_shrink_0().px(space::LG).py(space::SM).gap(space::XS).flex_wrap()
            .child(IconButton::new("blank", IconName::FilePlus, t!("Folha nova")).on_click(blank))
            .child(IconButton::new("choose", IconName::FolderOpen, t!("Abrir imagem")).on_click(press(cx, Act::Choose)))
            .child(div().w(space::MD))
            .children(tools)
            .child(div().flex_1())
            .child(IconButton::new("undo", IconName::Undo2, t!("Desfazer")).disabled(self.before.is_empty()).on_click(press(cx, Act::Undo)))
            .child(IconButton::new("redo", IconName::Redo2, t!("Refazer")).disabled(self.after.is_empty()).on_click(press(cx, Act::Redo)))
            .child(IconButton::new("copy", IconName::Copy, t!("Copiar o desenho")).on_click(press(cx, Act::Copy)))
            .child(IconButton::new("reveal", IconName::FolderSearch, t!("Mostrar na pasta")).disabled(self.path.is_none()).on_click(press(cx, Act::Reveal)));
        let (k, size, view) = (self.k(), self.doc.size(), self.room.get().size);
        // In the middle while it fits, and with room around it to scroll.
        let (wide, tall) = (px(size.0 as f32 * k + 32.).max(view.width), px(size.1 as f32 * k + 32.).max(view.height));
        let sheet = div().w(wide).h(tall).flex().items_center().justify_center().child(self.paper(cx));
        let stage = div().id("stage").relative().flex_1().min_w_0().min_h_0().overflow_hidden().bg(p.pane)
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, window, cx| {
                let by = f32::from(e.delta.pixel_delta(px(20.)).y);
                if e.modifiers.control && by != 0. {
                    this.send(Act::ZoomIn(by > 0.), window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(measure).child(ScrollArea::new("paper", sheet).track(&self.scroll).both());
        let me = cx.entity();
        let question = self.asking.is_some().then(|| Dialog::new("unsaved", t!("O desenho não foi salvo"), t!("Descartar")).text(t!("O que você desenhou será perdido.")).cancel(t!("Continuar desenhando")).danger()
            .on_answer(move |answer, window, cx| me.update(cx, |this, cx| {
                if answer == Answer::Confirm {
                    this.send(Act::Discard, window, cx);
                }
                this.asking = None;
                cx.notify();
            })));
        let me = cx.entity();
        let over = self.over.clone().map(|path| Dialog::new("over", t!("Já existe um arquivo com esse nome."), t!("Substituir")).text(apps::name_of(&path)).cancel(t!("Cancelar")).danger()
            .on_answer(move |answer, _, cx| me.update(cx, |this, cx| {
                this.over = None;
                if answer == Answer::Confirm && let Err(why) = this.save(path.clone(), cx) {
                    cx.emit(Note::Refused(why));
                }
                cx.notify();
            })));
        v_flex().id("draw").size_full().min_h_0().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| if let Some(path) = files.paths().first() {
                this.then(After::Open(path.clone()), window, cx);
                cx.notify();
            }))
            .child(bar)
            .child(h_flex().flex_1().min_h_0().items_stretch().child(stage).child(self.side(cx)))
            .children(question).children(over)
    }
}

fn main() {
    suite::run::<Draw>();
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_are_read_as_people_write_them() {
        assert_eq!(super::sides("1280 x 720"), Some((1280, 720)));
        assert_eq!(super::sides("800×600 px"), Some((800, 600)));
        assert_eq!((super::sides("800"), super::sides("1 2 3")), (None, None));
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<super::Draw>().check)().unwrap();
    }
}
