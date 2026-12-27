//! Plain text in tabs, whatever its encoding. What was not saved is still there the next time.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod drafts;
mod large;

use apps::name_of;
use apps::text_file::{self, Encoding};
use drafts::{Draft, Drafts};
use gpui::{AppContext, ExternalPaths, InteractiveElement, KeyDownEvent, Task};
use kit::{InputEvent, MenuButton, MenuItem, Tabs, status_bar, text_input};
use large::{Large, Lines};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};
use suite::prelude::*;

acts! {
    New,
    Tab(usize),
    Close { tab: usize },
    Discard { tab: usize },
    Choose,
    Open { path: String },
    Save,
    SaveAs,
    Overwrite,
    Encoding(usize),
    Endings { windows: bool },
    ShowFind { replace: bool },
    HideFind,
    Exact(bool),
    Step { back: bool },
    ReplaceOne,
    Replace { find: String, with: String },
    Read,
    Reveal,
}

/// The text field lays out the whole text at once. A larger file opens to read.
const EDITED: u64 = 2 * 1024 * 1024;
const READ: u64 = 512 * 1024 * 1024;
/// After the last letter typed, until the drafts are written.
const PAUSE: Duration = Duration::from_secs(1);

struct Page {
    /// Tells it from the others while a file is being read or written.
    key: u64,
    path: Option<PathBuf>,
    name: String,
    text: Entity<InputState>,
    /// The text on the disk, and when the file was last written.
    saved: SharedString,
    stamp: Option<SystemTime>,
    /// The file changed on the disk after it was read, and was not saved over.
    newer: bool,
    encoding: Encoding,
    crlf: bool,
    /// The two as they are on the disk.
    kept: (Encoding, bool),
    mixed: bool,
    /// Different from what is on the disk.
    changed: bool,
    /// Why it can only be read.
    locked: Option<&'static str>,
    large: Option<Large>,
    _typed: [gpui::Subscription; 2],
}

/// A file as it was read.
struct Opened {
    path: PathBuf,
    decoded: text_file::Decoded,
    stamp: Option<SystemTime>,
    large: Option<Lines>,
}

fn read(path: &Path) -> io::Result<Opened> {
    let about = fs::metadata(path)?;
    if !about.is_file() || about.len() > READ {
        return Err(io::Error::other("a folder, or too large"));
    }
    let mut decoded = text_file::decode(&fs::read(path)?);
    let large = (about.len() > EDITED).then(|| Lines::new(std::mem::take(&mut decoded.text)));
    Ok(Opened { path: path.into(), decoded, stamp: about.modified().ok(), large })
}

enum Wrote {
    Done(Option<SystemTime>),
    /// Somebody else wrote the file since it was read.
    Newer,
    /// The encoding has no way to write a letter.
    Letter,
    Failed(String),
}

fn write(path: &Path, text: &str, encoding: Encoding, crlf: bool, stamp: Option<SystemTime>) -> Wrote {
    let now = || fs::metadata(path).and_then(|m| m.modified()).ok();
    if stamp.is_some() && now().is_some_and(|n| Some(n) != stamp) {
        return Wrote::Newer;
    }
    let Some(bytes) = text_file::encode(text, encoding, crlf) else { return Wrote::Letter };
    // Into the file itself, not over it: what it is linked to, who may open it and its streams stay.
    let wrote = fs::OpenOptions::new().write(true).create(true).truncate(true).open(path).and_then(|mut f| {
        io::Write::write_all(&mut f, &bytes)?;
        f.sync_all()
    });
    match wrote {
        Ok(()) => Wrote::Done(now()),
        Err(e) => Wrote::Failed(e.to_string()),
    }
}

pub struct Editor {
    pages: Vec<Page>,
    at: usize,
    keys: u64,
    drafts: Option<Arc<Drafts>>,
    /// Files asked for while the drafts are read: they open after them, and in front.
    early: Option<Vec<PathBuf>>,
    keep: Option<Task<()>>,
    /// The user was told that closing loses what could not be kept.
    warned: bool,
    finding: bool,
    replacing: bool,
    exact: bool,
    /// Where the searched text is in the tab in front, once the search is done.
    found: Vec<std::ops::Range<usize>>,
    seek: Option<Task<()>>,
    find: Entity<InputState>,
    with: Entity<InputState>,
    _find: [gpui::Subscription; 2],
}

impl EventEmitter<Note> for Editor {}

fn folder() -> PathBuf {
    apps::data_dir().join("editor")
}

fn said(kept: io::Result<()>) {
    if let Err(e) = kept {
        eprintln!("the drafts were not kept: {e}");
    }
}

/// Line and column, from 1.
fn place(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..at.min(text.len())];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (before.matches('\n').count() + 1, before[start..].chars().count() + 1)
}

impl Editor {
    fn page(&self) -> &Page {
        &self.pages[self.at]
    }

    fn by_key(&mut self, key: u64) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.key == key)
    }

    /// A name for a new text that no other tab has.
    fn untitled(&self) -> String {
        (1..).map(|n| tf!("Sem título {n}")).find(|n| self.pages.iter().all(|p| p.name != *n)).expect("some number is free")
    }

    fn add(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.keys += 1;
        let key = self.keys;
        let text = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(t!("Escreva aqui")).rows(20).tabs();
            state.set_context_menu_enabled(false);
            state
        });
        let _typed = [
            // The status bar tells where the caret is.
            cx.observe(&text, |_, _, cx| cx.notify()),
            cx.subscribe(&text, move |this: &mut Self, text, e: &InputEvent, cx| {
                if !matches!(e, InputEvent::Change) {
                    return;
                }
                let now = text.read(cx).value();
                let Some(page) = this.by_key(key).filter(|p| p.locked.is_none()) else { return };
                page.changed = page.kept != (page.encoding, page.crlf) || now != page.saved;
                this.keep_later(cx);
                this.look(cx);
            }),
        ];
        self.pages.push(Page {
            key, path: None, name, text, saved: SharedString::default(), stamp: None, newer: false, encoding: Encoding::Utf8, crlf: text_file::CRLF, kept: (Encoding::Utf8, text_file::CRLF), mixed: false, changed: false,
            locked: None, large: None, _typed,
        });
        self.at = self.pages.len() - 1;
    }

    /// The tab in front is a new one with nothing in it.
    fn blank(&self, cx: &gpui::App) -> bool {
        let p = self.page();
        p.path.is_none() && !p.changed && p.text.read(cx).value().is_empty()
    }

    /// `draft` is a text over it that was not saved.
    fn put(&mut self, file: Opened, draft: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if draft.is_none() && let Some(tab) = self.pages.iter().position(|p| p.path.as_ref() == Some(&file.path)) {
            self.at = tab;
            return self.focus(window, cx);
        }
        if !self.blank(cx) {
            self.add(String::new(), window, cx);
        }
        let Opened { path, decoded, stamp, large } = file;
        let page = &mut self.pages[self.at];
        page.name = name_of(&path);
        page.path = Some(path);
        page.stamp = stamp;
        (page.encoding, page.crlf, page.mixed) = (decoded.encoding, decoded.crlf, decoded.mixed);
        page.kept = (page.encoding, page.crlf);
        page.saved = decoded.text.into();
        page.locked = if large.is_some() { Some(t!("Grande demais para editar aqui")) } else if decoded.lossy { Some(t!("Não é texto simples")) } else { None };
        page.large = large.map(Large::new);
        let (text, saved) = (page.text.clone(), page.saved.clone());
        text.update(cx, |t, cx| t.set_value(saved.clone(), window, cx));
        // The field cannot hold every letter: what it changed must not be written.
        let page = &mut self.pages[self.at];
        if page.locked.is_none() && text.read(cx).value() != saved {
            page.locked = Some(t!("Tem letras que não aparecem"));
        }
        if let Some(draft) = draft.filter(|_| page.locked.is_none()) {
            page.changed = true;
            text.update(cx, |t, cx| t.set_value(draft, window, cx));
        }
        self.focus(window, cx);
    }

    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.look(cx);
        self.page().text.update(cx, |t, cx| t.focus(window, cx));
        cx.notify();
    }

    fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        cx.spawn_in(window, async move |this, cx| {
            let from = path.clone();
            let file = cx.background_spawn(async move { read(&from) }).await;
            let _ = this.update_in(cx, |this, window, cx| match file {
                Ok(file) => this.put(file, None, window, cx),
                // The name is kept for a file that is made when it is saved.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if !this.blank(cx) {
                        this.add(String::new(), window, cx);
                    }
                    let at = this.at;
                    (this.pages[at].name, this.pages[at].path) = (name_of(&path), Some(path));
                    this.focus(window, cx);
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("{} não abriu: {e}", name_of(&path)).into()))),
            });
        })
        .detach();
    }

    fn open_all(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.early {
            Some(early) => early.extend(paths),
            None => paths.into_iter().for_each(|p| self.open(p, window, cx)),
        }
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("Abrir").into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Some(files) = chosen(&this, asked, cx).await else { return };
            let _ = this.update_in(cx, |this, window, cx| files.into_iter().for_each(|f| this.open(f, window, cx)));
        })
        .detach();
    }

    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page();
        let key = page.key;
        let dir = page.path.as_ref().and_then(|p| p.parent()).map(Path::to_owned).or_else(dirs::document_dir).unwrap_or_else(apps::data_dir);
        let name = if page.path.is_some() { page.name.clone() } else { format!("{}.txt", page.name) };
        let asked = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = chosen(&this, asked, cx).await else { return };
            let _ = this.update(cx, |this, cx| {
                let Some(page) = this.by_key(key) else { return };
                (page.name, page.path, page.stamp) = (name_of(&path), Some(path), None);
                // Until it is written there.
                page.changed = true;
                this.save(key, cx);
            });
        })
        .detach();
    }

    /// A file that is only shown in part, or was not read well, would be written damaged.
    fn may_overwrite(&self) -> Result<(), Refusal> {
        match self.page() {
            page if page.locked.is_some() => failed(t!("Este arquivo está aberto só para ler.")),
            page if page.path.is_none() => failed(t!("Esta aba ainda não tem arquivo.")),
            _ => Ok(()),
        }
    }

    fn save(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(page) = self.by_key(key) else { return };
        let Some(path) = page.path.clone() else { return };
        let (encoding, crlf, stamp) = (page.encoding, page.crlf, page.stamp);
        let text = page.text.read(cx).value();
        let wrote = text.clone();
        job(cx, move || write(&path, &wrote, encoding, crlf, stamp), move |this, done, cx| {
            let Some(page) = this.by_key(key) else { return };
            let why = match done {
                Wrote::Done(stamp) => {
                    page.kept = (encoding, crlf);
                    page.changed = page.kept != (page.encoding, page.crlf) || page.text.read(cx).value() != text;
                    (page.saved, page.stamp, page.mixed, page.newer) = (text, stamp, false, false);
                    return this.keep_later(cx);
                }
                Wrote::Newer => {
                    page.newer = true;
                    let command = Self::INFO.command("overwrite").expect("it is declared");
                    return cx.emit(Note::Ask(command, serde_json::to_value(Act::Overwrite).unwrap_or_default()));
                }
                Wrote::Letter => t!("O ANSI não tem alguma letra deste texto. Escolha UTF-8 embaixo e salve de novo.").into(),
                Wrote::Failed(e) => tf!("Não foi salvo: {e}"),
            };
            cx.emit(Note::Refused(Refusal::Failed(why.into())));
        });
    }

    fn close(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.pages.remove(tab);
        // The tab in front stays in front.
        self.at = self.at - usize::from(self.at > tab);
        if self.pages.is_empty() {
            self.at = 0;
            self.add(t!("Sem título 1").into(), window, cx);
        }
        self.at = self.at.min(self.pages.len() - 1);
        self.focus(window, cx);
        self.keep_later(cx);
    }

    fn left(&self, cx: &gpui::App) -> Vec<Draft> {
        self.pages.iter().filter(|p| p.changed).map(|p| Draft {
            path: p.path.clone(), name: p.name.clone(), text: p.text.read(cx).value().to_string(), encoding: p.encoding, crlf: p.crlf,
        }).collect()
    }

    fn keep_later(&mut self, cx: &mut Context<Self>) {
        self.warned = false;
        self.keep = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(Some((drafts, turn, left))) = this.update(cx, |this, cx| this.drafts.clone().map(|d| (d.clone(), d.turn(), this.left(cx)))) else { return };
            // Not dropped with the next letter: it is short, and an older one never writes over a newer one.
            cx.background_spawn(async move { said(drafts.keep(turn, &left)) }).detach();
        }));
    }

    /// False when a text that was not saved is only here.
    fn keep_now(&mut self, cx: &gpui::App) -> bool {
        self.keep = None;
        let left = self.left(cx);
        let kept = match &self.drafts {
            Some(drafts) => drafts.keep(drafts.turn(), &left),
            None if left.is_empty() => Ok(()),
            None => Err(io::Error::other("they are not open")),
        };
        let safe = kept.is_ok() || left.is_empty();
        said(kept);
        safe
    }

    /// Looks for the text again, away from the interface: the file may be large. A newer search drops the one before.
    fn look(&mut self, cx: &mut Context<Self>) {
        if !self.finding {
            return;
        }
        let wanted = self.find.read(cx).value();
        let exact = self.exact;
        let large = self.page().large.as_ref().map(|l| l.text());
        let text = self.page().text.read(cx).value();
        let work = cx.background_spawn(async move { text_file::find_all(large.as_deref().unwrap_or(&text), &wanted, exact) });
        self.seek = Some(cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                this.found = found;
                cx.notify();
            });
        }));
    }

    fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        // A text that can be edited is short, and may have just changed.
        if self.page().large.is_none() {
            self.found = text_file::find_all(&self.page().text.read(cx).value(), &self.find.read(cx).value(), self.exact);
        }
        let all = &self.found;
        if all.is_empty() {
            return;
        }
        let at = self.at;
        if let Some(l) = &mut self.pages[at].large {
            let mut lines: Vec<usize> = all.iter().map(|r| l.line_of(r.start)).collect();
            lines.dedup();
            let next = match (l.at, back) {
                (Some(at), false) => lines.iter().find(|n| **n > at).or(lines.first()),
                (Some(at), true) => lines.iter().rev().find(|n| **n < at).or(lines.last()),
                (None, _) => lines.first(),
            };
            l.show(*next.expect("there is one"));
            return cx.notify();
        }
        let text = self.page().text.clone();
        let now = text.read(cx).selected_range();
        let next = if back { all.iter().rev().find(|r| r.end <= now.start).or(all.last()) } else { all.iter().find(|r| r.start >= now.end).or(all.first()) };
        let next = next.expect("there is one").clone();
        text.update(cx, |t, cx| t.set_selected_range(next, cx));
    }

    fn replace_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.page().text.clone();
        let now = text.read(cx).selected_range();
        if self.page().locked.is_none() && text_file::find_all(&text.read(cx).value()[now.clone()], &self.find.read(cx).value(), self.exact) == [0..now.len()] {
            let with = self.with.read(cx).value();
            text.update(cx, |t, cx| t.replace_range(now, &with, window, cx));
        }
        self.step(false, cx);
    }

    fn replace_all(&mut self, find: &str, with: &str, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let text = self.page().text.clone();
        let before = text.read(cx).value();
        let all = text_file::find_all(&before, find, self.exact);
        if all.is_empty() {
            return 0;
        }
        let mut after = String::with_capacity(before.len());
        let mut from = 0;
        for r in &all {
            after.push_str(&before[from..r.start]);
            after.push_str(with);
            from = r.end;
        }
        after.push_str(&before[from..]);
        // One step to undo.
        text.update(cx, |t, cx| t.replace_range(0..before.len(), &after, window, cx));
        all.len()
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let act = match (k.key.as_str(), k.modifiers.control, k.modifiers.shift, k.modifiers.alt) {
            ("n" | "t", true, false, false) => Act::New,
            ("o", true, false, false) => Act::Choose,
            ("s", true, false, false) => self.saving(),
            ("s", true, true, false) => Act::SaveAs,
            ("w" | "f4", true, false, false) => return self.ask_close(self.at, window, cx),
            ("f", true, false, false) => Act::ShowFind { replace: false },
            ("h", true, false, false) => Act::ShowFind { replace: true },
            ("f3", false, back, false) => Act::Step { back },
            ("tab", true, back, false) => {
                let n = self.pages.len();
                Act::Tab(if back { (self.at + n - 1) % n } else { (self.at + 1) % n })
            }
            ("escape", false, false, false) if self.finding => Act::HideFind,
            _ => return,
        };
        cx.stop_propagation();
        self.send(act, window, cx);
    }

    /// What saving means for the tab in front. Only the user is asked where a new text goes: a program is refused.
    fn saving(&self) -> Act {
        if self.page().path.is_some() { Act::Save } else { Act::SaveAs }
    }

    /// Asks only when something would be lost.
    fn ask_close(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        let lost = self.pages.get(tab).is_some_and(|p| p.changed);
        self.send(if lost { Act::Discard { tab } } else { Act::Close { tab } }, window, cx);
    }
}

impl Part for Editor {
    type Act = Act;
    const INFO: Info = Info::app("editor", m!("Editor de texto"), IconName::FileText, Group::Apps, 880., 640.)
        .step("4.9", "kit::text_area, apps::text_file")
        .moves(&["new", "tab", "choose", "save-as", "show-find", "hide-find", "exact", "step", "replace-one", "reveal"])
        .commands(&[
            Command::reaches("open", "Opens a file in a tab", m!("O arquivo será aberto, e o texto dele pode ser lido por quem pediu.")).with(r#"{"path":"C:\\notes.txt"}"#),
            Command::read("read", "Reads the tab in front: its file, its text and whether it is saved").private(),
            Command::change("save", "Saves the tab in front to its file"),
            Command::destructive("overwrite", "Saves over a file that changed on the disk", m!("O arquivo mudou no disco desde que foi aberto. Salvar troca o que está lá pelo texto desta aba.")),
            Command::change("encoding", "Chooses the encoding to save in: UTF-8, UTF-8 with mark, UTF-16 LE, UTF-16 BE, ANSI").with("0"),
            Command::change("endings", "Chooses Windows' line endings or Unix'").with(r#"{"windows":true}"#),
            Command::change("replace", "Replaces a text everywhere in the tab in front").with(r#"{"find":"a","with":"b"}"#),
            Command::change("close", "Closes a tab that is saved, counted from 0").with(r#"{"tab":0}"#),
            Command::destructive("discard", "Closes a tab, counted from 0, with what was not saved", m!("O texto desta aba não foi salvo e será perdido.")).with(r#"{"tab":0}"#),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = text_field(t!("Buscar"), window, cx);
        let with = text_field(t!("Trocar por"), window, cx);
        let _find = [
            cx.subscribe(&find, |this: &mut Self, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter { shift, .. } => this.step(*shift, cx),
                InputEvent::Change => this.look(cx),
                _ => {}
            }),
            cx.subscribe_in(&with, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.replace_one(window, cx);
                }
            }),
        ];
        let mut this = Self {
            pages: Vec::new(), at: 0, keys: 0, drafts: None, early: None, keep: None, warned: false, finding: false, replacing: false, exact: false, found: Vec::new(), seek: None, find, with, _find,
        };
        this.add(t!("Sem título 1").into(), window, cx);
        this
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        self.page().name.clone().into()
    }

    /// A second start opens its files here.
    fn share(args: &[OsString]) -> Option<String> {
        Some(args.iter().map(|a| std::path::absolute(a).unwrap_or(a.into()).to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n"))
    }

    fn again(&mut self, told: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_all(told.lines().map(PathBuf::from).collect(), window, cx);
    }

    /// What was left unsaved comes back, and then the files to open.
    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        self.early = Some(args.into_iter().map(PathBuf::from).collect());
        cx.spawn_in(window, async move |this, cx| {
            let left = cx.background_spawn(async move {
                let (drafts, left) = Drafts::open(&folder())?;
                let left: Vec<_> = left.into_iter().map(|d| {
                    let file = d.path.as_ref().and_then(|p| read(p).ok()).filter(|f| f.large.is_none() && !f.decoded.lossy);
                    (d, file)
                }).collect();
                io::Result::Ok((drafts, left))
            })
            .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match left {
                    Ok((drafts, left)) => {
                        this.drafts = Some(Arc::new(drafts));
                        for (draft, file) in left {
                            let (encoding, crlf) = (draft.encoding, draft.crlf);
                            match file {
                                Some(file) => this.put(file, Some(draft.text), window, cx),
                                // Its file is gone, or it never had one.
                                None => {
                                    if !this.blank(cx) {
                                        this.add(String::new(), window, cx);
                                    }
                                    let at = this.at;
                                    (this.pages[at].name, this.pages[at].path, this.pages[at].changed) = (draft.name, draft.path, true);
                                    this.pages[at].text.clone().update(cx, |t, cx| t.set_value(draft.text, window, cx));
                                }
                            }
                            let at = this.at;
                            (this.pages[at].encoding, this.pages[at].crlf) = (encoding, crlf);
                        }
                        this.focus(window, cx);
                    }
                    Err(e) => eprintln!("the drafts were not opened: {e}"),
                }
                let early = this.early.take().unwrap_or_default();
                this.open_all(early, window, cx);
            });
        })
        .detach();
        self.focus(window, cx);
    }

    /// Nothing is asked: what was not saved is kept as a draft. When it cannot be, the window stays until it is closed again.
    fn leave(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.keep_now(cx) || self.warned {
            return true;
        }
        self.warned = true;
        cx.emit(Note::Refused(Refusal::Failed(t!("O rascunho não foi guardado. Feche de novo para sair sem salvar.").into())));
        false
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        let page = match act {
            Act::Overwrite => {
                self.may_overwrite()?;
                if !self.page().newer {
                    return Err(Refusal::Failed("the file did not change on the disk: use save".into()));
                }
                self.page()
            }
            Act::Discard { tab } => {
                let page = self.pages.get(*tab).ok_or_else(|| Refusal::Failed(t!("Esta aba não existe.").into()))?;
                if !page.changed {
                    return Err(Refusal::Failed("this tab has nothing unsaved: use close".into()));
                }
                page
            }
            _ => return Ok(Vec::new()),
        };
        Ok(vec![page.path.as_ref().map_or_else(|| page.name.clone(), |p| p.display().to_string())])
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::New => {
                self.add(self.untitled(), window, cx);
                self.focus(window, cx);
            }
            Act::Tab(tab) => {
                self.at = tab.min(self.pages.len() - 1);
                self.focus(window, cx);
            }
            Act::Close { tab } | Act::Discard { tab } if tab >= self.pages.len() => return Err(Refusal::Failed(t!("Esta aba não existe.").into())),
            Act::Close { tab } if self.pages[tab].changed => return Err(Refusal::Failed(t!("Esta aba não foi salva.").into())),
            Act::Close { tab } | Act::Discard { tab } => self.close(tab, window, cx),
            Act::Choose => self.choose(window, cx),
            Act::Open { path } => self.open(path.into(), window, cx),
            Act::Save => {
                self.may_overwrite()?;
                self.save(self.page().key, cx);
            }
            Act::SaveAs if self.page().locked.is_some() => return Err(Refusal::Failed(t!("Este arquivo está aberto só para ler.").into())),
            Act::SaveAs => self.save_as(window, cx),
            Act::Overwrite => {
                self.may_overwrite()?;
                let at = self.at;
                self.pages[at].stamp = None;
                self.save(self.page().key, cx);
            }
            Act::Reveal => if let Some(path) = self.page().path.clone() {
                cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
            },
            Act::Encoding(i) => {
                let at = self.at;
                let encoding = Encoding::ALL[i.min(Encoding::ALL.len() - 1)];
                if self.pages[at].encoding != encoding && self.pages[at].locked.is_none() {
                    (self.pages[at].encoding, self.pages[at].changed) = (encoding, true);
                    self.keep_later(cx);
                }
            }
            Act::Endings { windows } => {
                let at = self.at;
                if self.pages[at].crlf != windows && self.pages[at].locked.is_none() {
                    (self.pages[at].crlf, self.pages[at].changed) = (windows, true);
                    self.keep_later(cx);
                }
            }
            Act::ShowFind { replace } => {
                (self.finding, self.replacing) = (true, replace && self.page().locked.is_none());
                // What is selected is what is looked for, when it is one line.
                let text = self.page().text.read(cx);
                let chosen = text.value()[text.selected_range()].to_owned();
                self.find.update(cx, |f, cx| {
                    if !chosen.is_empty() && !chosen.contains('\n') {
                        f.set_value(chosen, window, cx);
                    }
                    f.focus(window, cx);
                    f.select_all(window, cx);
                });
                self.look(cx);
            }
            Act::HideFind => {
                self.finding = false;
                self.focus(window, cx);
            }
            Act::Exact(on) => {
                self.exact = on;
                self.look(cx);
            }
            Act::Step { back } => self.step(back, cx),
            Act::ReplaceOne => self.replace_one(window, cx),
            Act::Replace { .. } if self.page().locked.is_some() => return Err(Refusal::Failed(t!("Este arquivo está aberto só para ler.").into())),
            Act::Replace { find, with } => return Ok(serde_json::json!({ "replaced": self.replace_all(&find, &with, window, cx) })),
            Act::Read => {
                let p = self.page();
                return Ok(serde_json::json!({ "path": p.path.as_ref().map(|p| p.to_string_lossy()), "text": p.text.read(cx).value().to_string(), "saved": !p.changed, "read_only": p.locked.is_some() }));
            }
        }
        done()
    }
}

impl Editor {
    fn find_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = self.found.len();
        let found = if self.find.read(cx).value().is_empty() { String::new() } else if count == 0 { t!("Nada").into() } else { tn!(count, "1 vez", "{count} vezes") };
        let all = Act::Replace { find: self.find.read(cx).value().to_string(), with: self.with.read(cx).value().to_string() };
        let line = |field: &Entity<InputState>, cx: &gpui::App| div().w(px(260.)).flex_shrink_0().child(text_input(field, cx));
        v_flex().flex_shrink_0().px(space::MD).pb(space::SM).gap(space::XS)
            .child(h_flex().gap(space::XS)
                .child(line(&self.find, cx))
                .child(IconButton::new("before", IconName::ArrowUp, t!("Anterior")).disabled(count == 0).on_click(press(cx, Act::Step { back: true })))
                .child(IconButton::new("after", IconName::ArrowDown, t!("Próximo")).disabled(count == 0).on_click(press(cx, Act::Step { back: false })))
                .child(kit::Checkbox::new("exact", t!("Diferenciar maiúsculas"), self.exact).on_change(pick(cx, Act::Exact)))
                .child(muted(found, cx).flex_1())
                .child(IconButton::new("hide-find", IconName::X, t!("Fechar a busca")).on_click(press(cx, Act::HideFind))))
            .when(self.replacing, |d| d.child(h_flex().gap(space::XS)
                .child(line(&self.with, cx))
                .child(Button::new("replace-one", t!("Trocar")).disabled(count == 0).on_click(press(cx, Act::ReplaceOne)))
                .child(Button::new("replace", t!("Trocar todas")).disabled(count == 0).on_click(press(cx, all)))))
    }

    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = self.page();
        let state = match page.locked {
            Some(why) => tf!("Só leitura: {}", why.to_lowercase()),
            None if page.path.is_none() && !page.changed => String::new(),
            None if page.changed => t!("Não salvo").into(),
            None => t!("Salvo").into(),
        };
        let at = match &page.large {
            Some(l) => tn!(l.count(), "1 linha", "{} linhas", l.count()),
            None => {
                let text = page.text.read(cx);
                let value = text.value();
                let chosen = text.selected_range();
                let (line, column) = place(&value, text.cursor());
                let many = value[if chosen.is_empty() { 0..value.len() } else { chosen.clone() }].chars().count();
                let count = if chosen.is_empty() { tn!(many, "1 caractere", "{many} caracteres") } else { tn!(many, "1 selecionado", "{many} selecionados") };
                tf!("Linha {line}, coluna {column}, {count}")
            }
        };
        let encodings = Encoding::ALL.iter().enumerate().map(|(i, e)| MenuItem::new(e.name()).checked(*e == page.encoding).on_click(press(cx, Act::Encoding(i)))).collect();
        let endings = [("Windows (CRLF)", true), ("Unix (LF)", false)]
            .map(|(name, windows)| MenuItem::new(name).checked(windows == page.crlf).on_click(press(cx, Act::Endings { windows }))).into();
        let ending = if page.mixed { t!("Finais misturados") } else if page.crlf { "CRLF" } else { "LF" };
        status_bar(cx).child(at).child(div().flex_1().child(state))
            .child(MenuButton::new("endings", ending, endings).compact())
            .child(MenuButton::new("encodings", page.encoding.name(), encodings).compact())
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.pages.iter().fold(Tabs::new("pages", self.at), |tabs, p| tabs.tab(if p.changed { format!("{} •", p.name) } else { p.name.clone() }));
        let close = cx.listener(|this, tab: &usize, window, cx| this.ask_close(*tab, window, cx));
        let page = self.page();
        let body = match &page.large {
            Some(l) => l.draw(&cx.entity(), cx),
            None => kit::text_area(&page.text).into_any_element(),
        };
        v_flex().id("editor").size_full().min_h_0().on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| files.paths().iter().for_each(|f| this.open(f.clone(), window, cx))))
            .child(h_flex().flex_shrink_0().p(space::SM).gap(space::XS)
                .child(div().flex_1().min_w_0().child(tabs.on_select(pick(cx, Act::Tab)).on_close(t!("Fechar"), move |tab, window, cx| close(&tab, window, cx))))
                .child(IconButton::new("new", IconName::Plus, t!("Nova aba")).on_click(press(cx, Act::New)))
                .child(IconButton::new("choose", IconName::FolderOpen, t!("Abrir")).on_click(press(cx, Act::Choose)))
                .child(IconButton::new("find", IconName::Search, t!("Buscar e trocar")).on_click(press(cx, Act::ShowFind { replace: true })))
                .child(IconButton::new("reveal", IconName::FolderSearch, t!("Mostrar na pasta")).disabled(page.path.is_none()).on_click(press(cx, Act::Reveal)))
                .child(IconButton::new("save", IconName::Save, t!("Salvar")).on_click(press(cx, self.saving()))))
            .when(self.finding, |d| d.child(self.find_bar(cx)))
            .child(div().flex_1().min_h_0().px(space::MD).child(body))
            .child(self.status(cx))
    }
}

fn main() {
    suite::run::<Editor>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Editor>().check)().unwrap();
    }

    #[test]
    fn a_place_is_a_line_and_a_column() {
        assert_eq!([0, 2, 3, 7].map(|i| place("ab\ncé\n", i)), [(1, 1), (1, 3), (2, 1), (3, 1)]);
    }

    #[test]
    fn a_file_somebody_else_wrote_is_not_written_over() {
        let file = std::env::temp_dir().join(format!("editor-write-{}.txt", std::process::id()));
        fs::write(&file, "antes\r\n").unwrap();
        let opened = read(&file).unwrap();
        assert!(matches!(write(&file, "meu\n", Encoding::Utf8, true, Some(SystemTime::UNIX_EPOCH)), Wrote::Newer));
        assert_eq!(fs::read(&file).unwrap(), b"antes\r\n");
        let Wrote::Done(stamp) = write(&file, "meu\n", opened.decoded.encoding, opened.decoded.crlf, opened.stamp) else { panic!() };
        assert_eq!(fs::read(&file).unwrap(), b"meu\r\n");
        assert!(matches!(write(&file, "日", Encoding::Ansi, true, stamp), Wrote::Letter));
        assert_eq!(fs::read(&file).unwrap(), b"meu\r\n", "a letter that cannot be written costs nothing");
        fs::remove_file(&file).unwrap();
    }
}
