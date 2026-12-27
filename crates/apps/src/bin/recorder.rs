//! Records the microphone or what the PC plays, and keeps the recordings to hear and cut.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gpui::{AppContext, Focusable, InteractiveElement, KeyDownEvent, PathPromptOptions};
use kit::{InputEvent, Spinner, Waveform, card, empty_state, text_input, tokens::typography};
use rf_player::Player;
use rf_win::{
    capture::{self, Recording, Source},
    sysstatus::audio::{self, AudioSnapshot},
};
use suite::prelude::*;

acts! {
    From(usize),
    Start,
    Pause(bool),
    Stop,
    Discard,
    List,
    Select(usize),
    Play(bool),
    Seek(f32),
    MarkStart,
    MarkEnd,
    Unmark,
    Cut,
    Rename { name: String },
    Show,
    Delete,
    Privacy,
    Folder,
}

/// What was chosen, for the next time.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Kept {
    /// The sound of the PC, not the microphone.
    pc: bool,
}

/// How many bars a recording in progress shows: ten seconds.
const LIVE: usize = 200;
const KINDS: [&str; 5] = ["m4a", "wav", "mp3", "flac", "wma"];

/// Tests keep the recordings with the rest of their data.
fn folder() -> PathBuf {
    let base = if std::env::var_os("SUITE_DATA_DIR").is_some() {
        // The shell takes no path with "/".
        std::path::absolute(apps::data_dir()).unwrap_or_else(|_| apps::data_dir())
    } else {
        dirs::document_dir().unwrap_or_else(apps::data_dir).join(apps::SUITE)
    };
    apps::own_folder("recorder", base, m!("Gravações"))
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// As tall as it sounds: a voice is far below the most that a file can hold.
fn loud(level: &f32) -> f32 {
    (1. + 20. * level.max(1e-6).log10() / 48.).clamp(0., 1.)
}

/// The recordings, the newest first, with their length, which is only read for those that are not `known`.
fn read_list(known: &[(PathBuf, f64)]) -> std::io::Result<Vec<(PathBuf, f64)>> {
    let dir = folder();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut found: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str())))
        .filter_map(|p| Some((p.metadata().ok()?.created().ok()?, p))).collect();
    found.sort_by(|a, b| b.cmp(a));
    Ok(found.into_iter().map(|(_, p)| {
        let length = known.iter().find(|k| k.0 == p && k.1 > 0.).map_or_else(|| rf_player::open(&p).map_or(0., |m| m.duration()), |k| k.1);
        (p, length)
    }).collect())
}

/// What Windows says when there is no sound to record, in words that help.
fn plain(e: &anyhow::Error) -> String {
    let code = e.downcast_ref::<windows::core::Error>().map(|e| e.code().0 as u32);
    match code {
        Some(0x8007_0005) => t!("O Windows não deixa os programas usarem o microfone. Libere em Privacidade do microfone.").into(),
        Some(0x8007_0490) => t!("Não há microfone nem saída de som para gravar.").into(),
        Some(0x8889_0004) => t!("O aparelho de som foi desligado.").into(),
        _ => format!("{e:#}").into(),
    }
}

/// A name that Windows takes for a file.
fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.ends_with('.') && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
}

/// The recording that is heard.
struct Heard {
    path: PathBuf,
    levels: Rc<[f32]>,
    player: Option<Player>,
    length: f64,
    /// Shares of the whole.
    part: (f32, f32),
}

pub struct Recorder {
    input: Feed<AudioSnapshot>,
    list: Feed<Vec<(PathBuf, f64)>>,
    source: Source,
    recording: Option<Recording>,
    /// A device is being opened, or a file is being written.
    busy: Option<&'static str>,
    heard: Option<Heard>,
    name: Entity<InputState>,
    /// Whose name is in the field.
    named: Option<PathBuf>,
    ticking: bool,
    /// The window goes when the recording is saved.
    closing: bool,
    focus: gpui::FocusHandle,
}

impl EventEmitter<Note> for Recorder {}

impl Recorder {
    fn load(&mut self, choose: Option<PathBuf>, cx: &mut Context<Self>) {
        let known = self.list.get().cloned().unwrap_or_default();
        job(cx, move || read_list(&known), move |this, read, cx| {
            this.list = Feed::from(read);
            if let Some(path) = choose {
                this.hear(path, cx);
            }
        });
    }

    fn hear(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.heard = Some(Heard { path: path.clone(), levels: Rc::default(), player: None, length: 0., part: (0., 1.) });
        let from = path.clone();
        let read = move || -> anyhow::Result<_> {
            let media = rf_player::open(&from)?;
            let sink = rf_player::wasapi_sink().unwrap_or_else(|_| Box::new(rf_player::NullSink::new(48_000, 2)));
            Ok((media.duration(), Player::new(media, sink), capture::levels(&from)?.iter().map(loud).collect::<Vec<_>>()))
        };
        job(cx, read, move |this, read, cx| {
            let Some(heard) = this.heard.as_mut().filter(|h| h.path == path) else { return };
            match read {
                Ok((length, player, levels)) => (heard.length, heard.player, heard.levels) = (length, Some(player), levels.into()),
                Err(e) => {
                    this.heard = None;
                    cx.emit(Note::Refused(Refusal::Failed(tf!("A gravação não abriu: {e:#}").into())));
                }
            }
        });
    }

    fn playing(&self) -> bool {
        self.heard.as_ref().and_then(|h| h.player.as_ref()).is_some_and(|p| p.state().playing)
    }

    /// Draws again while something moves.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.ticking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(50)).await;
                let Ok(on) = this.update(cx, |this, cx| {
                    if this.recording.as_ref().is_some_and(|r| r.ended()) {
                        this.stop(cx);
                    }
                    // The end of the marked part is the end of what is heard.
                    if let Some(h) = &mut this.heard && let Some(p) = &mut h.player
                        && h.part.1 < 1. && p.state().playing && p.state().position >= f64::from(h.part.1) * h.length
                    {
                        p.pause();
                    }
                    cx.notify();
                    this.ticking = this.recording.is_some() || this.playing();
                    this.ticking
                }) else { return };
                if !on {
                    return;
                }
            }
        }).detach();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(recording) = self.recording.take() else { return };
        self.busy = Some(t!("Salvando"));
        let work = move || {
            let (path, end) = recording.finish();
            (capture::keep(path), end)
        };
        job(cx, work, |this, (kept, end), cx| {
            this.busy = None;
            if let Err(e) = end {
                this.closing = false;
                cx.emit(Note::Refused(Refusal::Failed(tf!("A gravação parou antes: {}", plain(&e)).into())));
            }
            match kept {
                Ok(path) => this.load(Some(path), cx),
                Err(e) => {
                    this.closing = false;
                    cx.emit(Note::Refused(Refusal::Failed(tf!("A gravação não foi salva: {e:#}").into())));
                }
            }
        });
    }

    fn with_player(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Heard)) -> Outcome {
        match self.heard.as_mut().filter(|h| h.player.is_some()) {
            Some(heard) => {
                f(heard);
                self.tick(cx);
                done()
            }
            None => failed(t!("Escolha uma gravação.")),
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // In the field a space is a space, and a button has its own use for it.
        let free = self.focus.is_focused(window);
        let bare = !e.keystroke.modifiers.modified() && !self.name.focus_handle(cx).is_focused(window) && self.heard.is_some();
        let act = match (e.keystroke.key.as_str(), &self.recording) {
            ("delete", None) if bare => Act::Delete,
            ("f2", None) if bare => {
                cx.stop_propagation();
                return self.name.update(cx, |n, cx| {
                    n.focus(window, cx);
                    n.select_all(window, cx);
                });
            }
            ("space", Some(r)) if free => Act::Pause(!r.paused()),
            ("space", None) if free && self.heard.is_some() => Act::Play(!self.playing()),
            ("r", None) if e.keystroke.modifiers.control => Act::Start,
            _ => return,
        };
        cx.stop_propagation();
        self.send(act, window, cx);
    }
}

impl Part for Recorder {
    type Act = Act;
    const INFO: Info = Info::app("recorder", m!("Gravador de som"), IconName::Mic, Group::Apps, 620., 720.)
        .step("4.15", "rf-win: capture. rf-player: hearing")
        .moves(&["from", "select", "play", "seek", "mark-start", "mark-end", "unmark", "show", "privacy", "pause", "folder"])
        .commands(&[
            Command::reaches("start", "Starts recording", m!("O som será gravado a partir de agora.")).each_time(),
            Command::change("stop", "Stops and saves"),
            Command::destructive("discard", "Stops and throws the recording away", m!("O que foi gravado agora será perdido.")),
            Command::read("list", "Lists the recordings"),
            Command::change("cut", "Saves the marked part as a new recording"),
            Command::change("rename", "Renames the chosen recording").with(r#"{"name":"Reunião"}"#),
            Command::destructive("delete", "Moves the chosen recording to the recycle bin", m!("A gravação vai para a Lixeira.")),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        job(cx, audio::read_input_once, |this, read, _| this.input = Feed::Ready(read));
        let name = text_field(t!("Nome da gravação"), window, cx);
        cx.observe(&name, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&name, window, |this, field, e: &InputEvent, window, cx| if matches!(e, InputEvent::PressEnter { .. }) {
            let name = field.read(cx).value().trim().to_string();
            if this.heard.as_ref().is_some_and(|h| stem(&h.path) != name) {
                this.send(Act::Rename { name }, window, cx);
            }
            this.focus.focus(window, cx);
        }).detach();
        cx.observe_window_activation(window, |this, window, cx| if window.is_window_active() {
            this.load(None, cx);
        }).detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self { input: Feed::Loading, list: Feed::Loading, source: if suite::kept::<Kept>("recorder").pc { Source::Pc } else { Source::Microphone }, recording: None, busy: None, heard: None, name, named: None, ticking: false, closing: false, focus };
        this.load(None, cx);
        this
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.load(None, cx);
    }

    /// What is being recorded is saved before the window goes.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.recording.is_none() && self.busy.is_none() {
            return true;
        }
        if std::mem::replace(&mut self.closing, true) {
            return false;
        }
        self.stop(cx);
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let over = this.update_in(cx, |this, window, _| {
                let saved = this.recording.is_none() && this.busy.is_none();
                if saved && this.closing {
                    suite::close::<Self>(window);
                }
                saved || !this.closing
            });
            if over.unwrap_or(true) {
                return;
            }
        }).detach();
        cx.notify();
        false
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        match act {
            Act::Delete => self.heard.as_ref().map(|h| vec![h.path.display().to_string()]).ok_or_else(|| Refusal::Failed(t!("Escolha uma gravação.").into())),
            Act::Discard if self.recording.is_none() => failed(t!("Nada está sendo gravado.")),
            _ => Ok(Vec::new()),
        }
    }

    fn act(&mut self, act: Act, _: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::From(which) => {
                let pc = which == 1;
                self.source = if pc { Source::Pc } else { Source::Microphone };
                cx.background_spawn(async move { suite::keep("recorder", &Kept { pc }) }).detach();
            }
            Act::Start => {
                if self.recording.is_some() || self.busy.is_some() {
                    return failed(t!("Já há uma gravação em andamento."));
                }
                // It would hear itself.
                if let Some(p) = self.heard.as_mut().and_then(|h| h.player.as_mut()) {
                    p.pause();
                }
                self.busy = Some(t!("Abrindo o som"));
                let source = self.source;
                let work = move || Recording::start(source, &folder(), &tf!("Gravação {}", apps::now_for_a_file()));
                job(cx, work, |this, started, cx| {
                    this.busy = None;
                    match started {
                        Ok(r) => {
                            this.recording = Some(r);
                            this.tick(cx);
                            // The window was closed while the sound was being opened.
                            if this.closing {
                                this.stop(cx);
                            }
                        }
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(plain(&e).into()))),
                    }
                });
            }
            Act::Pause(on) => match &self.recording {
                Some(r) => r.pause(on),
                None => return failed(t!("Nada está sendo gravado.")),
            },
            Act::Stop => {
                if self.recording.is_none() {
                    return failed(t!("Nada está sendo gravado."));
                }
                self.stop(cx);
            }
            Act::Discard => {
                let Some(r) = self.recording.take() else { return failed(t!("Nada está sendo gravado.")) };
                job(cx, move || std::fs::remove_file(r.finish().0), |_, gone, cx| if let Err(e) = gone {
                    cx.emit(Note::Refused(Refusal::Failed(tf!("O arquivo ficou na pasta: {e}").into())));
                });
            }
            Act::List => return Ok(self.list.get().into_iter().flatten().map(|(p, t)| format!("{}, {}", stem(p), apps::span(*t))).collect()),
            Act::Select(row) => {
                let path = self.list.get().and_then(|l| l.get(row)).map(|(p, _)| p.clone());
                if let Some(path) = path.filter(|p| self.heard.as_ref().is_none_or(|h| h.path != *p)) {
                    self.hear(path, cx);
                }
            }
            Act::Play(on) => return self.with_player(cx, |h| if let Some(p) = &mut h.player {
                if !on {
                    return p.pause();
                }
                let (s, from) = (p.state(), f64::from(h.part.0) * h.length);
                if s.ended || s.position < from || s.position >= f64::from(h.part.1) * h.length {
                    p.seek(from);
                }
                p.play();
            }),
            Act::Seek(to) => return self.with_player(cx, |h| if let Some(p) = &mut h.player { p.seek(f64::from(to.clamp(0., 1.)) * h.length) }),
            Act::MarkStart => return self.with_player(cx, |h| {
                let at = h.at();
                h.part = (at, if h.part.1 > at { h.part.1 } else { 1. });
            }),
            Act::MarkEnd => return self.with_player(cx, |h| {
                let at = h.at();
                h.part = (if h.part.0 < at { h.part.0 } else { 0. }, at);
            }),
            Act::Unmark => return self.with_player(cx, |h| h.part = (0., 1.)),
            Act::Cut => {
                let Some(h) = self.heard.as_ref().filter(|h| h.part != (0., 1.) && h.part.0 < h.part.1) else { return failed(t!("Marque o começo ou o fim do trecho.")) };
                let (path, from, to) = (h.path.clone(), f64::from(h.part.0) * h.length, f64::from(h.part.1) * h.length);
                self.busy = Some(t!("Salvando o trecho"));
                job(cx, move || capture::cut(&path, &tf!("{} (trecho)", stem(&path)), from, to), |this, made, cx| {
                    this.busy = None;
                    match made {
                        Ok(path) => {
                            cx.emit(Note::Done(tf!("Salvo como {}", stem(&path)).into()));
                            this.load(Some(path), cx);
                        }
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O trecho não foi salvo: {e:#}").into()))),
                    }
                });
            }
            Act::Rename { name } => {
                let name = name.trim().to_owned();
                let Some(from) = self.heard.as_ref().map(|h| h.path.clone()) else { return failed(t!("Escolha uma gravação.")) };
                if !is_name(&name) {
                    return failed(t!("Este nome não serve para um arquivo."));
                }
                let to = from.with_file_name(format!("{name}.{}", from.extension().unwrap_or_default().to_string_lossy()));
                // The player holds the file open.
                self.heard = None;
                let work = move || {
                    let there = to.exists() && to != from;
                    let moved = if there { Err(t!("Já existe uma gravação com este nome.").to_owned()) } else { std::fs::rename(&from, &to).map_err(|e| e.to_string()) };
                    (if moved.is_ok() { to } else { from }, moved)
                };
                job(cx, work, |this, (path, moved), cx| {
                    if let Err(e) = moved {
                        cx.emit(Note::Refused(Refusal::Failed(e.into())));
                    }
                    this.load(Some(path), cx);
                });
            }
            Act::Show => {
                let Some(path) = self.heard.as_ref().map(|h| h.path.clone()) else { return failed(t!("Escolha uma gravação.")) };
                cx.background_spawn(async move { apps::reveal(&path) }).detach();
            }
            Act::Delete => {
                let Some(gone) = self.heard.take().map(|h| h.path.clone()) else { return failed(t!("Escolha uma gravação.")) };
                job(cx, move || rf_win::fileops::shell_delete_quiet(&[gone], true), |this, end, cx| {
                    if let Err(e) = end {
                        cx.emit(Note::Refused(Refusal::Failed(tf!("A gravação não foi apagada: {e:#}").into())));
                    }
                    this.load(None, cx);
                });
            }
            Act::Privacy => cx.open_url("ms-settings:privacy-microphone"),
            Act::Folder => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("Usar esta pasta").into()) });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = asked.await else { return };
                    let Some(dir) = paths.into_iter().next() else { return };
                    let kept = cx.background_spawn(async move { apps::choose_folder("recorder", &dir) }).await;
                    let _ = this.update(cx, |this, cx| {
                        match kept {
                            // One that is being recorded ends where it began.
                            Ok(()) => {
                                this.heard = None;
                                this.load(None, cx);
                            }
                            Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A pasta não foi trocada: {e}")))),
                        }
                        cx.notify();
                    });
                }).detach();
            }
        }
        done()
    }
}

impl Heard {
    fn at(&self) -> f32 {
        let at = self.player.as_ref().map_or(0., |p| p.state().position);
        if self.length > 0. { (at / self.length).clamp(0., 1.) as f32 } else { 0. }
    }
}

impl Recorder {
    fn desk(&self, cx: &mut Context<Self>) -> gpui::Div {
        let head = card(cx);
        if let Some(r) = &self.recording {
            let paused = r.paused();
            let live = r.levels(|l| {
                let new = &l[l.len().saturating_sub(LIVE)..];
                let mut all = vec![0.; LIVE - new.len()];
                all.extend(new.iter().map(loud));
                all
            });
            return head
                .child(h_flex().gap(space::SM)
                    .child(typography::DISPLAY.apply(div()).child(apps::span(r.length())))
                    .child(div().flex_1())
                    .child(Badge::new(if paused { t!("Em pausa") } else { t!("Gravando") }, if paused { Tone::Neutral } else { Tone::Danger })))
                .child(div().h(px(72.)).child(Waveform::new("live", t!("O som que está sendo gravado"), live)))
                .child(row()
                    .child(Button::new("stop", t!("Parar e salvar")).kind(ButtonKind::Primary).icon(IconName::Square).on_click(press(cx, Act::Stop)))
                    .child(Button::new("pause", if paused { t!("Continuar") } else { t!("Pausar") }).icon(if paused { IconName::Mic } else { IconName::Pause }).on_click(press(cx, Act::Pause(!paused))))
                    .child(div().flex_1())
                    .child(Button::new("discard", t!("Descartar")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Discard))));
        }
        let microphone: SharedString = match self.input.get() {
            _ if self.source == Source::Pc => t!("Tudo o que sai do som do computador").into(),
            None => t!("Lendo").into(),
            Some(i) if i.available && i.muted => tf!("{}, sem som", i.device).into(),
            Some(i) if i.available => i.device.clone().into(),
            Some(_) => t!("Nenhum microfone encontrado").into(),
        };
        head.child(SettingRow::new(t!("Gravar"), Segmented::new("from", [t!("Microfone"), t!("Som do PC")], usize::from(self.source == Source::Pc)).on_select(pick(cx, Act::From)))
                .about(microphone).icon(if self.source == Source::Pc { IconName::Volume2 } else { IconName::Mic }))
            .child(row()
                .child(Button::new("start", t!("Gravar")).kind(ButtonKind::Primary).icon(IconName::Mic).disabled(self.busy.is_some()).on_click(press(cx, Act::Start)))
                .children(self.busy.map(Spinner::new))
                .child(div().flex_1())
                .child(Button::new("privacy", t!("Privacidade do microfone")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Privacy)))
                .child(IconButton::new("folder", IconName::FolderCog, t!("Escolher a pasta das gravações")).on_click(press(cx, Act::Folder))))
    }

    fn hearing(&self, h: &Heard, cx: &mut Context<Self>) -> gpui::Div {
        let (at, playing) = (h.at(), self.playing());
        let ready = h.player.is_some();
        let marked = h.part != (0., 1.);
        let name = self.name.read(cx).value();
        let renamed = !name.trim().is_empty() && *name.trim() != stem(&h.path);
        card(cx)
            .child(row()
                .child(div().flex_1().min_w_0().child(text_input(&self.name, cx)))
                .when(renamed, |d| d.child(Button::new("rename", t!("Renomear")).on_click(press(cx, Act::Rename { name: name.to_string() }))))
                .child(IconButton::new("show", IconName::FolderOpen, t!("Mostrar na pasta")).on_click(press(cx, Act::Show)))
                .child(IconButton::new("delete", IconName::Trash, t!("Apagar")).on_click(press(cx, Act::Delete))))
            .child(div().h(px(72.)).child(Waveform::new("wave", t!("Ponto da gravação"), h.levels.clone()).at(at).part(h.part.0, h.part.1).on_seek(pick(cx, Act::Seek))))
            .child(row()
                .child(IconButton::new("play", if playing { IconName::Pause } else { IconName::Play }, if playing { t!("Pausar") } else { t!("Ouvir") }).disabled(!ready).on_click(press(cx, Act::Play(!playing))))
                .child(muted(tf!("{} de {}", apps::span(f64::from(at) * h.length), apps::span(h.length)), cx))
                .child(div().flex_1())
                .when(marked, |d| d.child(Button::new("unmark", t!("Desmarcar")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Unmark))))
                .child(Button::new("mark-start", t!("Começo aqui")).disabled(!ready).on_click(press(cx, Act::MarkStart)))
                .child(Button::new("mark-end", t!("Fim aqui")).disabled(!ready).on_click(press(cx, Act::MarkEnd)))
                .when(marked, |d| d.child(Button::new("cut", t!("Salvar trecho")).kind(ButtonKind::Primary).disabled(self.busy.is_some()).on_click(press(cx, Act::Cut)))))
    }
}

impl Render for Recorder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A recording is also chosen where there is no window at hand, such as when it was just saved.
        if let Some(h) = self.heard.as_ref().filter(|h| self.named.as_ref() != Some(&h.path)) {
            self.named = Some(h.path.clone());
            self.name.update(cx, |n, cx| n.set_value(stem(&h.path), window, cx));
        }
        let list = self.list.show(IconName::Mic, cx, |all| {
            if all.is_empty() {
                return empty_state(IconName::Mic, t!("Nenhuma gravação"), t!("O que você gravar aparece aqui."), cx).into_any_element();
            }
            let at = self.heard.as_ref().and_then(|h| all.iter().position(|(p, _)| *p == h.path));
            let rows = all.iter().map(|(p, t)| vec![stem(p).into(), apps::span(*t).into()]).collect();
            table("recordings", t!("Gravações"), &[(t!("Nome"), 0.), (t!("Duração"), 96.)], rows, at, pick(cx, Act::Select)).into_any_element()
        });
        let desk = self.desk(cx);
        let hearing = self.heard.as_ref().filter(|_| self.recording.is_none()).map(|h| self.hearing(h, cx));
        div().id("recorder").size_full().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .child(column().child(desk).child(v_flex().flex_1().min_h_0().child(list)).children(hearing))
    }
}

fn main() {
    suite::run::<Recorder>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Recorder>().check)().unwrap();
    }

    #[test]
    fn a_name_is_one_that_windows_takes() {
        assert!(is_name("Reunião 3") && !is_name("") && !is_name("a/b") && !is_name("fim."));
    }
}
