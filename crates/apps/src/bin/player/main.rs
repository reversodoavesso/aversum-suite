//! Films and music: what is open, the rest of its folder, and subtitles from a file beside it.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod media;
mod subtitles;

use gpui::{AppContext, Bounds, ExternalPaths, InteractiveElement, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, Pixels, RenderImage, StyledImage, Task, canvas, img};
use kit::{Palette, Spinner, empty_state, tokens::typography};
use media::{Engine, Opened, State};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
use subtitles::Cue;
use suite::prelude::*;

acts! {
    Choose,
    Open { path: String },
    Play(bool),
    Next { back: bool },
    Go(f32),
    Seek { seconds: f64 },
    Volume(f32),
    Mute(bool),
    Repeat(bool),
    Full,
    Subtitles { path: String },
    ShowSubtitles(bool),
    Read,
    Reveal,
}

/// Between looks at our engine while a film plays: a picture is late by this at most.
const FILM: Duration = Duration::from_millis(8);
const SLOW: Duration = Duration::from_millis(100);
/// The bar stays where the user put it until the engine is there, this long at most.
const HOLD: Duration = Duration::from_millis(800);
/// A new place is sent this often while the bar is dragged: each one is decoded from the last whole picture.
const SEEK: Duration = Duration::from_millis(100);
/// In full screen, how long the controls stay after the pointer stops.
const HIDE: Duration = Duration::from_millis(2500);
/// How long Windows' player gets to open a file.
const PATIENCE: Duration = Duration::from_secs(5);

/// Shorter ones always start at the beginning.
const LONG: f64 = 10. * 60.;
const REMEMBERED: usize = 100;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    volume: f32,
    muted: bool,
    repeat: bool,
    subtitled: bool,
    /// Where long ones were left, the last one last.
    places: Vec<(PathBuf, f64)>,
}

impl Default for Kept {
    fn default() -> Self {
        Self { volume: 0.8, muted: false, repeat: false, subtitled: true, places: Vec::new() }
    }
}

impl Kept {
    fn place(&self, path: &Path) -> f64 {
        self.places.iter().find(|(p, _)| p == path).map_or(0., |(_, at)| *at)
    }

    /// Near an end there is no place to go back to.
    fn leave(&mut self, path: &Path, now: State) {
        self.places.retain(|(p, _)| p != path);
        if now.duration >= LONG && now.position > 30. && now.position < now.duration * 0.95 {
            self.places.push((path.into(), now.position));
            self.places.drain(..self.places.len().saturating_sub(REMEMBERED));
        }
    }
}

enum Stage {
    Empty,
    Opening,
    Film,
    Song,
    Failed(String),
}

pub struct Player {
    list: Vec<PathBuf>,
    at: usize,
    stage: Stage,
    engine: Option<Engine>,
    now: State,
    kept: Kept,
    /// What this window played, and where it was left: a film that is still coming has another window.
    left: Vec<(PathBuf, State)>,
    /// The size of the picture as it is meant to be seen.
    size: (f32, f32),
    picture: Option<Arc<RenderImage>>,
    /// The one before: the screen may still be showing it.
    previous: Option<Arc<RenderImage>>,
    pts: f64,
    /// What the picture is converted to, in pixels of the screen.
    target: (u32, u32),
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    placed: Option<[i32; 4]>,
    start: f64,
    /// Where the user asked to go, when, and whether the engine knows.
    aim: Option<(f64, Instant, bool)>,
    cues: Arc<Vec<Cue>>,
    song: rf_win::props::Song,
    controls: bool,
    abort: Arc<AtomicBool>,
    focus: gpui::FocusHandle,
    _hide: Option<Task<()>>,
    _run: Option<Task<()>>,
    _moved: gpui::Subscription,
}

impl EventEmitter<Note> for Player {}

fn name_of(path: &Path) -> String {
    if let Some(name) = media::coming(path).and_then(|a| a.rsplit('/').next()) {
        return name_of(Path::new(&apps::words::unescape(name)));
    }
    path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// The largest with the shape of `size` that fits `room`, and how far it is from its corner.
fn fit(size: (f32, f32), room: (f32, f32)) -> [f32; 4] {
    let k = (room.0 / size.0).min(room.1 / size.1).max(0.);
    let (w, h) = ((size.0 * k).floor(), (size.1 * k).floor());
    [((room.0 - w) / 2.).floor(), ((room.1 - h) / 2.).floor(), w, h]
}

impl Player {
    fn path(&self) -> Option<&PathBuf> {
        self.list.get(self.at)
    }

    /// Where the bar stands.
    fn position(&self) -> f64 {
        self.aim.map_or(self.now.position, |(to, ..)| to)
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // A film that is still coming stands alone.
        if media::coming(&path).is_some() {
            (self.list, self.at) = (vec![path], 0);
            return self.start(cx);
        }
        let path = std::path::absolute(&path).unwrap_or(path);
        if !self.list.contains(&path) {
            self.list = vec![path.clone()];
            let from = path.clone();
            job(cx, move || apps::folder::beside(&from, media::plays), move |this, list, _| {
                if this.path() == Some(&path) && let Some(at) = list.iter().position(|p| *p == path) {
                    (this.list, this.at) = (list, at);
                }
            });
            self.at = 0;
        } else {
            self.at = self.list.iter().position(|p| *p == path).unwrap_or(0);
        }
        self.start(cx);
    }

    /// Lets go of what plays.
    fn stop(&mut self, cx: &mut Context<Self>) {
        rf_win::sysstatus::toggles::set_awake(false);
        self.abort.store(true, Ordering::Relaxed);
        self.abort = Arc::default();
        (self.engine, self._run, self.aim, self.placed) = (None, None, None, None);
        for old in [self.picture.take(), self.previous.take()].into_iter().flatten() {
            cx.drop_image(old, None);
        }
    }

    fn leave_place(&mut self) {
        if let Some(path) = self.path().cloned() && self.engine.is_some() && media::coming(&path).is_none() {
            self.kept.leave(&path, self.now);
            self.left.push((path, self.now));
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        let Some(path) = self.path().cloned() else { return };
        (self.stage, self.now, self.pts) = (Stage::Opening, State::default(), f64::NAN);
        (self.cues, self.song) = (Arc::default(), Default::default());
        self.start = self.kept.place(&path);
        let abort = self.abort.clone();
        self._run = Some(cx.spawn(async move |this, cx| {
            let from = path.clone();
            let opened = cx.background_spawn(async move { media::open(&from, abort) }).await;
            let song = matches!(opened, Opened::Song(_));
            let _ = this.update(cx, |this, cx| {
                let engine = match opened {
                    Opened::Film(media, size) => {
                        (this.stage, this.size) = (Stage::Film, size);
                        Engine::ours(media)
                    }
                    Opened::Song(media) => {
                        this.stage = Stage::Song;
                        Engine::ours(media)
                    }
                    Opened::Windows(size) => {
                        (this.stage, this.size) = (Stage::Film, size.unwrap_or((16., 9.)));
                        Engine::windows(path.clone())
                    }
                    Opened::Failed(why) => {
                        eprintln!("not played: {why}");
                        this.stage = Stage::Failed(why);
                        return cx.notify();
                    }
                };
                let engine = this.engine.insert(engine);
                engine.sound(this.kept.volume, this.kept.muted);
                if let Engine::Ours(p) = engine {
                    if this.start > 0. {
                        p.seek(this.start);
                    }
                    p.play();
                }
                cx.notify();
            });
            // What is beside it, or in it, comes after the first picture.
            let from = path.clone();
            let about = cx.background_spawn(async move {
                if media::coming(&from).is_some() {
                    Default::default()
                } else if song {
                    (Vec::new(), rf_win::props::song(&from), rf_win::thumbs::picture_only(&from, 440))
                } else {
                    (subtitles::beside(&from).and_then(|p| subtitles::read(&p).ok()).unwrap_or_default(), Default::default(), None)
                }
            });
            let watch = this.clone();
            cx.spawn(async move |cx| {
                let (cues, song, cover) = about.await;
                let _ = watch.update(cx, |this, cx| {
                    if this.path() == Some(&path) {
                        if this.cues.is_empty() {
                            this.cues = Arc::new(cues);
                        }
                        this.song = song;
                        if matches!(this.stage, Stage::Song) {
                            this.picture = cover.and_then(apps::icons::to_image);
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
            Self::run(this, cx).await;
        }));
        cx.notify();
    }

    /// Follows the engine until something else is opened.
    async fn run(this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp) {
        let opened = Instant::now();
        let mut said = State::default();
        loop {
            let Ok((ours, wait)) = this.update(cx, |this, _| (matches!(this.engine, Some(Engine::Ours(_))), if this.now.playing && matches!(this.stage, Stage::Film) { FILM } else { SLOW })) else { return };
            cx.background_executor().timer(if ours { wait } else { SLOW }).await;
            let theirs = if ours { None } else { media::windows_state().await };
            let frame = this.update(cx, |this, cx| {
                let now = match &this.engine {
                    Some(Engine::Ours(p)) => {
                        let s = p.state();
                        State { playing: s.playing, position: s.position, duration: s.duration, ended: s.ended }
                    }
                    Some(Engine::Windows { .. }) => {
                        if theirs.is_none_or(|s| s.duration <= 0.) && opened.elapsed() > PATIENCE {
                            this.engine = None;
                            this.stage = Stage::Failed(t!("nem nós nem o Windows lemos este formato").into());
                            cx.notify();
                            return Err(());
                        }
                        theirs.unwrap_or_default()
                    }
                    None => return Err(()),
                };
                this.follow(now, cx);
                let coarse = |s: &State| ((s.position * 4.) as i64, s.playing, s.ended, s.duration as i64);
                if coarse(&now) != coarse(&said) {
                    said = now;
                    cx.notify();
                }
                let Some(Engine::Ours(p)) = &this.engine else { return Ok(None) };
                if !matches!(this.stage, Stage::Film) || this.target.0 == 0 {
                    return Ok(None);
                }
                Ok(p.current_frame().filter(|f| f.pts != this.pts).map(|f| (f, this.target)))
            });
            let Ok(Ok(frame)) = frame else { return };
            let Some((frame, (w, h))) = frame else { continue };
            let pts = frame.pts;
            let bytes = cx.background_spawn(async move { rf_player::to_bgra(&frame, w, h) }).await;
            let picture = image::RgbaImage::from_raw(w, h, bytes).map(|b| Arc::new(RenderImage::new(vec![image::Frame::new(b)])));
            let shown = this.update(cx, |this, cx| {
                this.pts = pts;
                if let Some(old) = this.previous.take() {
                    cx.drop_image(old, None);
                }
                this.previous = std::mem::replace(&mut this.picture, picture);
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
        }
    }

    fn follow(&mut self, now: State, cx: &mut Context<Self>) {
        let ended = now.ended && !self.now.ended;
        self.now = now;
        if let Some((to, at, sent)) = self.aim {
            if !sent && at.elapsed() >= SEEK {
                self.aim = Some((to, Instant::now(), true));
                if let Some(e) = &mut self.engine {
                    e.seek(to, now.duration);
                }
            } else if sent && (at.elapsed() > HOLD || (now.position - to).abs() < 1.) {
                self.aim = None;
            }
        }
        // The screen stays on for a film, and the PC awake for both.
        rf_win::sysstatus::toggles::set_awake(now.playing && matches!(self.stage, Stage::Film));
        if ended {
            if self.kept.repeat {
                if let Some(e) = &mut self.engine {
                    e.seek(0., now.duration);
                    e.play(true);
                }
            } else if matches!(self.stage, Stage::Song) && self.at + 1 < self.list.len() {
                self.at += 1;
                // Not from here: this is the task that `start` ends.
                let this = cx.weak_entity();
                cx.spawn(async move |_, cx| {
                    let _ = this.update(cx, |this, cx| this.start(cx));
                })
                .detach();
            }
        }
    }

    fn go(&mut self, to: f64, cx: &mut Context<Self>) {
        if self.engine.is_none() {
            return;
        }
        let to = to.clamp(0., self.now.duration.max(0.));
        // The first one goes at once, the ones of a drag at a pace.
        let fresh = self.aim.is_none();
        if fresh && let Some(e) = &mut self.engine {
            e.seek(to, self.now.duration);
        }
        self.aim = Some((to, self.aim.filter(|a| !a.2).map_or_else(Instant::now, |a| a.1), fresh));
        cx.notify();
    }

    fn sound(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = &mut self.engine {
            e.sound(self.kept.volume, self.kept.muted);
        }
        cx.notify();
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        if !self.controls {
            self.controls = true;
            cx.notify();
        }
        self._hide = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIDE).await;
            let _ = this.update(cx, |this, cx| {
                this.controls = false;
                cx.notify();
            });
        }));
    }

    fn load_subtitles(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        job(cx, move || subtitles::read(&path), |this, read, cx| match read {
            Ok(cues) if !cues.is_empty() => (this.cues, this.kept.subtitled) = (Arc::new(cues), true),
            Ok(_) => cx.emit(Note::Refused(Refusal::Failed(t!("Não há legendas neste arquivo.").into()))),
            Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A legenda não abriu: {e}").into()))),
        });
    }

    /// A film, a song or subtitles, from a drop or a dialog.
    fn take(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let (subs, media): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| subtitles::is_one(f));
        if let Some(first) = media.first().cloned() {
            self.leave_place();
            // Several at once are the list themselves.
            if media.len() > 1 {
                self.list = media;
            }
            self.open(first, cx);
        }
        if let Some(sub) = subs.into_iter().next() {
            self.load_subtitles(sub, cx);
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.modifiers.control && e.keystroke.key == "o" {
            cx.stop_propagation();
            return self.send(Act::Choose, window, cx);
        }
        if e.keystroke.modifiers.control || e.keystroke.modifiers.alt {
            return;
        }
        // A button has its own use for the space.
        let free = self.focus.is_focused(window);
        let act = match e.keystroke.key.as_str() {
            "space" if free => Act::Play(!self.now.playing),
            "k" => Act::Play(!self.now.playing),
            "left" => Act::Seek { seconds: self.position() - 5. },
            "right" => Act::Seek { seconds: self.position() + 5. },
            "up" => Act::Volume(self.kept.volume + 0.05),
            "down" => Act::Volume(self.kept.volume - 0.05),
            "home" => Act::Seek { seconds: 0. },
            "m" => Act::Mute(!self.kept.muted),
            "n" | "pagedown" => Act::Next { back: false },
            "p" | "pageup" => Act::Next { back: true },
            "f" | "f11" => Act::Full,
            "escape" if window.is_fullscreen() => Act::Full,
            _ => return,
        };
        cx.stop_propagation();
        self.wake(cx);
        self.send(act, window, cx);
    }
}

impl Part for Player {
    type Act = Act;
    const INFO: Info = Info::app("player", m!("Vídeo e música"), IconName::Play, Group::Apps, 960., 640.)
        .step("4.10", "rf-player, and Windows' own player for what it cannot do")
        .moves(&["choose", "go", "full", "reveal"])
        .commands(&[
            Command::reaches("open", "Opens a film or a song, with the rest of its folder after it", m!("O arquivo será aberto.")).with(r#"{"path":"C:\\Videos\\beach.mp4"}"#),
            Command::change("play", "Plays or pauses").with("true"),
            Command::change("next", "Goes to the next of the folder, or back").with(r#"{"back":false}"#),
            Command::change("seek", "Goes to a second").with(r#"{"seconds":90}"#),
            Command::change("volume", "Sets the volume, from 0 to 1").with("0.5"),
            Command::change("mute", "Turns the sound off or on").with("true"),
            Command::change("repeat", "Plays the same one again when it ends").with("true"),
            Command::reaches("subtitles", "Loads subtitles", m!("O arquivo de legendas será aberto.")).with(r#"{"path":"C:\\Videos\\beach.srt"}"#),
            Command::change("show-subtitles", "Shows or hides the subtitles").with("true"),
            Command::read("read", "Tells what plays and where it is"),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.on_release(|this, cx| {
            this.engine = None;
            for old in [this.picture.take(), this.previous.take()].into_iter().flatten() {
                cx.drop_image(old, None);
            }
        })
        .detach();
        Self {
            list: Vec::new(), at: 0, stage: Stage::Empty, engine: None, now: State::default(), kept: suite::kept("player"), left: Vec::new(), size: (16., 9.),
            picture: None, previous: None, pts: f64::NAN, target: (0, 0), area: Rc::default(), placed: None, start: 0., aim: None, cues: Arc::default(),
            song: Default::default(), controls: true, abort: Arc::default(), focus, _hide: None, _run: None,
            // Windows' picture is a window over ours: it goes where ours goes.
            _moved: cx.observe_window_bounds(window, |_, _, cx| cx.notify()),
        }
    }

    /// A film that is still coming has a window of its own: the downloads app sends it for as long as the program it started runs.
    fn share(args: &[OsString]) -> Option<String> {
        args.iter().all(|a| media::coming(Path::new(a)).is_none())
            .then(|| args.iter().map(|a| std::path::absolute(a).unwrap_or(a.into()).to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n"))
    }

    fn again(&mut self, told: String, _: &mut Window, cx: &mut Context<Self>) {
        self.take(told.lines().map(PathBuf::from).collect(), cx);
    }

    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        let events = cx.weak_entity();
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        rf_win::preview_host::set_media_events(move |e| {
            let _ = tx.unbounded_send(e);
        });
        cx.spawn_in(window, async move |_, cx| {
            use futures::StreamExt;
            while let Some(e) = rx.next().await {
                if matches!(e, rf_win::preview_host::MediaEvent::DoubleClick) && events.update_in(cx, |_, window, _| window.toggle_fullscreen()).is_err() {
                    return;
                }
            }
        })
        .detach();
        self.take(args.into_iter().map(PathBuf::from).collect(), cx);
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        self.path().map_or(Self::INFO.title().into(), |p| name_of(p).into())
    }

    fn leave(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.leave_place();
        self.kept = suite::change_kept("player", |kept: &mut Kept| {
            self.left.drain(..).for_each(|(path, now)| kept.leave(&path, now));
            *kept = Kept { places: std::mem::take(&mut kept.places), ..self.kept.clone() };
        });
        self.engine = None;
        true
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Choose => {
                let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("Abrir").into()) });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(files))) = asked.await else { return };
                    let _ = this.update(cx, |this, cx| this.take(files, cx));
                })
                .detach();
            }
            Act::Open { path } => self.take(vec![path.into()], cx),
            Act::Play(on) => match &mut self.engine {
                Some(e) => {
                    e.play(on);
                    self.now.playing = on;
                }
                None => return Err(Refusal::Failed(t!("Nada está aberto.").into())),
            },
            Act::Next { back } => {
                let n = self.list.len();
                if n > 1 {
                    self.leave_place();
                    self.at = if back { (self.at + n - 1) % n } else { (self.at + 1) % n };
                    self.start(cx);
                }
            }
            Act::Go(share) => self.go(f64::from(share) * self.now.duration, cx),
            Act::Seek { seconds } => self.go(seconds, cx),
            Act::Volume(volume) => {
                (self.kept.volume, self.kept.muted) = (if volume.is_finite() { volume.clamp(0., 1.) } else { 0. }, false);
                self.sound(cx);
            }
            Act::Mute(on) => {
                self.kept.muted = on;
                self.sound(cx);
            }
            Act::Repeat(on) => self.kept.repeat = on,
            Act::Full => {
                window.toggle_fullscreen();
                self.wake(cx);
            }
            Act::Subtitles { path } => self.load_subtitles(path.into(), cx),
            Act::ShowSubtitles(on) => self.kept.subtitled = on,
            Act::Reveal => if let Some(path) = self.path().cloned() {
                cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
            },
            Act::Read => return Ok(serde_json::json!({
                "path": self.path(), "playing": self.now.playing, "position": self.now.position, "duration": self.now.duration, "volume": self.kept.volume, "muted": self.kept.muted,
            })),
        }
        done()
    }
}

impl Player {
    fn film(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (area, this) = (self.area.clone(), cx.weak_entity());
        let seen = canvas(move |b, _, cx| {
            if area.get() != Some(b) {
                area.set(Some(b));
                // While it draws, a window does not take the request to draw again.
                let this = this.clone();
                cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
            }
        }, |_, _, _, _| {}).absolute().size_full();
        let mut ground = div().id("picture").relative().flex_1().min_h_0().overflow_hidden().bg(gpui::black()).child(seen)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                // The second press of a double click takes the first one back.
                this.send(Act::Play(!this.now.playing), window, cx);
                if e.click_count % 2 == 0 {
                    this.send(Act::Full, window, cx);
                }
            }));
        let Some(b) = self.area.get() else { return ground.into_any_element() };
        let room = (f32::from(b.size.width), f32::from(b.size.height));
        let [x, y, w, h] = fit(self.size, room);
        let scale = window.scale_factor();
        // Never made larger than the film: the graphics card stretches it.
        let k = (self.size.0 / (w * scale).max(1.)).min(1.);
        let target = (((w * scale * k) as u32).max(2), ((h * scale * k) as u32).max(2));
        if self.target != target {
            // A paused film too is converted again, for its new size.
            (self.target, self.pts) = (target, f64::NAN);
        }
        if let Some(e @ Engine::Windows { .. }) = &mut self.engine {
            let o = window.bounds().origin;
            let at = |v: f32, from: Pixels| ((f32::from(from) + v) * scale) as i32;
            let (left, top) = (o.x + b.origin.x, o.y + b.origin.y);
            let rect = [at(x, left), at(y, top), at(x + w, left), at(y + h, top)];
            if self.placed != Some(rect) {
                self.placed = Some(rect);
                e.place(kit::hwnd(window), rect, self.start);
            }
        }
        if let Some(picture) = self.picture.clone() {
            ground = ground.child(img(picture).absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).object_fit(ObjectFit::Fill));
        }
        let said = self.said().filter(|_| matches!(self.engine, Some(Engine::Ours(_))));
        ground.children(said.map(|t| subtitle(t, room.1).absolute().left_0().right_0().bottom(px(y + 16.)))).into_any_element()
    }

    /// The subtitle of now. Windows' picture covers ours, so there it goes below.
    fn said(&self) -> Option<String> {
        subtitles::at(&self.cues, self.now.position).filter(|_| self.kept.subtitled).map(str::to_owned)
    }

    fn cover(&self, cx: &gpui::App) -> gpui::AnyElement {
        let p = Palette::get(cx);
        let art = div().size(px(220.)).rounded(kit::tokens::radius::LARGE).overflow_hidden().bg(p.selected).flex().items_center().justify_center();
        let art = match self.picture.clone() {
            Some(picture) => art.child(img(picture).size_full().object_fit(ObjectFit::Cover)),
            None => art.child(kit::Icon::new(IconName::Music).size(px(64.)).text_color(p.text_faint)),
        };
        let title = self.song.title.clone().or_else(|| self.path().map(|p| name_of(p))).unwrap_or_default();
        let by: Vec<_> = [&self.song.artist, &self.song.album].into_iter().flatten().cloned().collect();
        v_flex().flex_1().min_h_0().items_center().justify_center().gap(space::LG).child(art)
            .child(v_flex().items_center().gap(space::XS).max_w(px(560.))
                .child(typography::TITLE.apply(div()).truncate().child(title))
                .child(muted(by.join(", "), cx)))
            .into_any_element()
    }

    fn bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let some = self.engine.is_some();
        let (at, all) = (self.position(), self.now.duration);
        let many = self.list.len() > 1;
        let play = if self.now.playing { (IconName::Pause, t!("Pausar")) } else { (IconName::Play, t!("Tocar")) };
        let muted_now = self.kept.muted || self.kept.volume == 0.;
        let below = matches!(self.engine, Some(Engine::Windows { .. })).then(|| self.said()).flatten();
        v_flex().flex_shrink_0().px(space::MD).py(space::SM).gap(space::XS)
            .on_mouse_move(cx.listener(|this, _, _, cx| this.wake(cx)))
            .children(below.map(|t| subtitle(t, 400.)))
            .child(h_flex().gap(space::MD)
                .child(muted(apps::span(at), cx))
                .child(div().flex_1().child(Slider::new("position", t!("Posição"), if all > 0. { (at / all) as f32 } else { 0. }).disabled(!some).on_change(pick(cx, Act::Go))))
                .child(muted(apps::span(all), cx)))
            .child(h_flex().gap(space::XS)
                .child(IconButton::new("back", IconName::SkipBack, t!("Anterior")).disabled(!many).on_click(press(cx, Act::Next { back: true })))
                .child(IconButton::new("play", play.0, play.1).disabled(!some).on_click(press(cx, Act::Play(!self.now.playing))))
                .child(IconButton::new("next", IconName::SkipForward, t!("Próximo")).disabled(!many).on_click(press(cx, Act::Next { back: false })))
                .child(IconButton::new("repeat", IconName::Repeat, t!("Repetir")).selected(self.kept.repeat).on_click(press(cx, Act::Repeat(!self.kept.repeat))))
                .child(div().flex_1())
                .when(!self.cues.is_empty(), |d| d.child(IconButton::new("subtitles", IconName::Captions, t!("Legendas")).selected(self.kept.subtitled).on_click(press(cx, Act::ShowSubtitles(!self.kept.subtitled)))))
                .child(IconButton::new("mute", if muted_now { IconName::VolumeX } else { IconName::Volume2 }, if self.kept.muted { t!("Ligar o som") } else { t!("Desligar o som") }).on_click(press(cx, Act::Mute(!self.kept.muted))))
                .child(div().w(px(110.)).child(Slider::new("volume", t!("Volume"), if self.kept.muted { 0. } else { self.kept.volume }).on_change(pick(cx, Act::Volume))))
                .child(IconButton::new("reveal", IconName::FolderSearch, t!("Mostrar na pasta")).disabled(self.path().is_none_or(|p| media::coming(p).is_some())).on_click(press(cx, Act::Reveal)))
                .child(IconButton::new("choose", IconName::FolderOpen, t!("Abrir")).on_click(press(cx, Act::Choose)))
                .child(IconButton::new("full", if window.is_fullscreen() { IconName::Minimize2 } else { IconName::Maximize2 }, t!("Tela cheia")).on_click(press(cx, Act::Full))))
    }
}

/// White on a dark ground, whatever is behind.
fn subtitle(text: String, room: f32) -> gpui::Div {
    let size = (room * 0.045).clamp(16., 40.);
    h_flex().justify_center().px(space::LG).child(div().px(space::SM).rounded(kit::tokens::radius::SMALL).bg(gpui::black().opacity(0.6)).text_color(gpui::white())
        .text_size(px(size)).line_height(px(size * 1.3)).text_center().child(text))
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let full = window.is_fullscreen();
        let body = match &self.stage {
            Stage::Empty => v_flex().flex_1()
                .child(div().flex_1().child(empty_state(IconName::Play, t!("Nada aberto"), t!("Abra um vídeo ou uma música, ou solte o arquivo aqui."), cx)))
                .child(h_flex().justify_center().pb(px(120.)).child(Button::new("open", t!("Abrir arquivo")).icon(IconName::FolderOpen).kind(ButtonKind::Primary).on_click(press(cx, Act::Choose))))
                .into_any_element(),
            Stage::Opening => v_flex().flex_1().items_center().justify_center().child(Spinner::new(t!("Abrindo"))).into_any_element(),
            Stage::Failed(why) => div().flex_1().child(empty_state(IconName::CircleAlert, t!("Este arquivo não toca"), why.clone(), cx)).into_any_element(),
            Stage::Film => self.film(window, cx),
            Stage::Song => self.cover(cx),
        };
        // Windows' picture takes the pointer, so nothing would bring the controls back over it.
        let controls = !full || self.controls || !matches!(self.stage, Stage::Film) || !matches!(self.engine, Some(Engine::Ours(_)));
        v_flex().id("player").size_full().min_h_0().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.wake(cx)))
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, window, cx| {
                let by = f32::from(e.delta.pixel_delta(px(20.)).y);
                if by != 0. {
                    this.send(Act::Volume(this.kept.volume + 0.04 * by.signum()), window, cx);
                }
            }))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.take(files.paths().to_vec(), cx)))
            .child(body)
            .when(controls, |d| d.child(self.bar(window, cx)))
    }
}

fn main() {
    suite::run::<Player>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_that_is_coming_has_its_own_name() {
        assert_eq!(name_of(Path::new("http://127.0.0.1:5000/abc/0/1/Meu%20filme%20%231%20a+b&c=d.mkv")), "Meu filme #1 a+b&c=d");
        assert_eq!(name_of(Path::new("C:\\v\\a.b.mkv")), "a.b");
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Player>().check)().unwrap();
    }

    #[test]
    fn a_picture_fits_its_room() {
        assert_eq!(fit((1920., 1080.), (960., 640.)), [0., 50., 960., 540.]);
        assert_eq!(fit((1080., 1920.), (960., 640.)), [300., 0., 360., 640.]);
    }

    #[test]
    fn only_long_ones_left_in_the_middle_are_remembered() {
        let mut kept = Kept::default();
        let film = Path::new("film.mp4");
        let at = |position, duration| State { position, duration, ..Default::default() };
        kept.leave(film, at(100., 200.));
        assert_eq!(kept.place(film), 0.);
        kept.leave(film, at(100., 5000.));
        assert_eq!(kept.place(film), 100.);
        kept.leave(film, at(4990., 5000.));
        assert_eq!(kept.place(film), 0.);
        for i in 0..2 * REMEMBERED {
            kept.leave(&PathBuf::from(i.to_string()), at(100., 5000.));
        }
        assert_eq!(kept.places.len(), REMEMBERED);
    }

    #[test]
    fn only_a_film_that_is_coming_has_its_own_window() {
        let told = |args: &[&str]| Player::share(&args.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(told(&["C:\\v\\a.mkv", "C:\\v\\a.srt"]).as_deref(), Some("C:\\v\\a.mkv\nC:\\v\\a.srt"));
        assert_eq!(told(&[]).as_deref(), Some(""));
        assert_eq!(told(&["http://127.0.0.1:5000/a.mkv"]), None);
    }
}
