//! Pictures and films from the camera, which is off until the user turns it on and goes off with the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{path::{Path, PathBuf}, sync::Arc, time::Duration};

use futures::{StreamExt, channel::mpsc};
use gpui::{InteractiveElement, KeyDownEvent, ObjectFit, PathPromptOptions, RenderImage, StyledImage, img};
use kit::{Checkbox, Palette, Select, Spinner, empty_state, tokens::typography};
use rf_win::camera::{self, Camera, FILE, Live, Picture};
use suite::prelude::*;

acts! {
    List,
    Which(usize),
    Turn(bool),
    Mode(usize),
    Wait(usize),
    Mirror(bool),
    Sound(bool),
    Take { film: bool },
    Stop,
    Reveal,
    Open,
    Folder,
    Privacy,
}

const WAITS: [(&str, u32); 3] = [(m!("Sem espera"), 0), (m!("3 segundos"), 3), (m!("10 segundos"), 10)];
/// A video file that plays the camera, for tests.
const TRIAL: &str = "CAMERA_FILE";
const QUALITY: u8 = 95;

/// How it is seen and what was chosen, kept for the next time.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Kept {
    camera: String,
    mirror: bool,
    sound: bool,
    /// Films, not pictures.
    film: bool,
    /// Which one of [`WAITS`].
    wait: usize,
}

impl Default for Kept {
    fn default() -> Self {
        Self { camera: String::new(), mirror: true, sound: true, film: false, wait: 0 }
    }
}

/// Where that is kept.
const KEPT: &str = "camera";

pub struct Cam {
    kept: Kept,
    list: Feed<Vec<Camera>>,
    at: usize,
    live: Option<Arc<Live>>,
    /// Which one of the times it was turned on. News of another one is late.
    turn: u32,
    busy: Option<&'static str>,
    shown: Option<Arc<RenderImage>>,
    /// Seconds left before the picture is taken.
    count: Option<u32>,
    film: Option<f64>,
    last: Option<PathBuf>,
    focus: gpui::FocusHandle,
}

impl EventEmitter<Note> for Cam {}

/// What Windows says when a camera does not work, in words that help.
fn plain(e: &anyhow::Error) -> String {
    match e.downcast_ref::<windows::core::Error>().map(|e| e.code().0 as u32) {
        Some(0x8007_0005) => t!("O Windows não deixa os programas usarem a câmera. Libere em Privacidade.").into(),
        Some(0xC00D_3704 | 0xC00D_3EA3 | 0x8007_0020 | 0x8007_00AA) => t!("Outro programa está usando a câmera.").into(),
        Some(0xC00D_3EA2 | 0xC00D_36B2 | 0x8007_001F) => t!("A câmera foi desconectada.").into(),
        Some(0x8007_0490) => t!("Não há microfone. Desmarque o som para filmar sem ele.").into(),
        _ => format!("{e:#}"),
    }
}

fn folder() -> PathBuf {
    let trial = std::env::var_os(TRIAL).is_some() || std::env::var_os("SUITE_DATA_DIR").is_some();
    apps::own_folder("camera", dirs::picture_dir().filter(|_| !trial).unwrap_or_else(apps::data_dir), m!("Câmera"))
}

/// A new file for this moment, made empty so that nobody else takes its name.
fn new_file(dir: &Path, what: &str, kind: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name = format!("{what} {}", apps::now_for_a_file());
    let mut n = 1;
    loop {
        let path = dir.join(if n == 1 { format!("{name}.{kind}") } else { format!("{name} ({n}).{kind}") });
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

fn save(p: &Picture) -> anyhow::Result<PathBuf> {
    let path = new_file(&folder(), t!("Foto"), "jpg")?;
    let write = || -> anyhow::Result<()> {
        let rgb: Vec<u8> = p.bgra.chunks_exact(4).flat_map(|d| [d[2], d[1], d[0]]).collect();
        let mut out = std::io::BufWriter::new(std::fs::File::create(&path)?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY).encode(&rgb, p.width, p.height, image::ExtendedColorType::Rgb8)?;
        Ok(std::io::Write::flush(&mut out)?)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&path)))?;
    Ok(path)
}

/// As it is drawn. In a mirror, people move the way that they expect.
fn to_screen(p: &Picture, mirror: bool) -> Option<Arc<RenderImage>> {
    let mut bgra = p.bgra.clone();
    if mirror {
        for row in bgra.chunks_exact_mut(p.width as usize * 4) {
            let (dots, _) = row.as_chunks_mut::<4>();
            dots.reverse();
        }
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(p.width, p.height, bgra)?)])))
}

impl Cam {
    fn keep(&self, cx: &mut Context<Self>) {
        let kept = self.kept.clone();
        job(cx, move || suite::keep(KEPT, &kept), |_, (), _| {});
    }

    /// Which cameras there are now.
    fn look(&mut self, cx: &mut Context<Self>) {
        let list = || match std::env::var(TRIAL) {
            Ok(path) => Ok(vec![Camera { name: t!("Vídeo de teste").into(), id: format!("{FILE}{path}") }]),
            Err(_) => camera::list(),
        };
        job(cx, list, |this, list, _| {
            // The one that is on stays the chosen one.
            let id = this.list.get().filter(|_| this.live.is_some()).and_then(|l| l.get(this.at)).map_or_else(|| this.kept.camera.clone(), |c| c.id.clone());
            this.list = Feed::from(list.map_err(|e| plain(&e)));
            this.at = this.list.get().and_then(|l| l.iter().position(|c| c.id == id)).unwrap_or(0);
        });
    }

    fn on(&mut self, cx: &mut Context<Self>) -> Outcome {
        let Some(camera) = self.list.get().and_then(|l| l.get(self.at)).cloned() else { return failed(t!("Não há câmera ligada a este PC.")) };
        if self.busy.is_some() {
            return failed(t!("A câmera ainda está sendo preparada."));
        }
        self.off(cx);
        self.busy = Some(t!("Ligando a câmera"));
        self.turn += 1;
        let turn = self.turn;
        // One place in the line: a picture that was not drawn yet is not worth drawing any more.
        let (mut tx, mut rx) = mpsc::channel::<()>(0);
        let open = move || Live::open(&camera.id, move || drop(tx.try_send(())));
        job(cx, open, move |this, opened, cx| {
            this.busy = None;
            match opened {
                Ok(live) if this.turn == turn => this.live = Some(Arc::new(live)),
                // Turned off while it started.
                Ok(live) => cx.background_executor().spawn(async move { drop(live) }).detach(),
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A câmera não ligou: {}", plain(&e))))),
            }
        });
        cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                let Ok(Some((live, mirror))) = this.update(cx, |this, _| (this.turn == turn).then(|| (this.live.clone(), this.kept.mirror))) else { return };
                // The first picture may come before the news that it is on.
                let Some(live) = live else { continue };
                if let Some(why) = live.ended() {
                    let _ = this.update(cx, |this, cx| {
                        this.off(cx);
                        cx.emit(Note::Refused(Refusal::Failed(tf!("A câmera parou: {}", plain(&why)))));
                    });
                    return;
                }
                let shown = cx.background_executor().spawn(async move { live.picture().and_then(|p| to_screen(&p, mirror)) }).await;
                let _ = this.update(cx, |this, cx| {
                    if this.turn != turn || this.live.is_none() {
                        return;
                    }
                    if let Some(old) = std::mem::replace(&mut this.shown, shown) {
                        cx.drop_image(old, None);
                    }
                    if this.film.is_some() {
                        this.film = this.live.as_ref().and_then(|l| l.filming());
                    }
                    cx.notify();
                });
            }
        }).detach();
        done()
    }

    fn off(&mut self, cx: &mut Context<Self>) {
        self.turn += 1;
        (self.count, self.film) = (None, None);
        if let Some(old) = self.shown.take() {
            cx.drop_image(old, None);
        }
        // It ends a film and waits for the camera: not here.
        if let Some(live) = self.live.take() {
            cx.background_executor().spawn(async move { drop(live) }).detach();
        }
        cx.notify();
    }

    fn picture(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.clone() else { return };
        let work = move || save(&*live.picture().ok_or_else(|| anyhow::anyhow!(t!("A câmera ainda não mostrou nada.")))?);
        job(cx, work, |this, saved, cx| match saved {
            Ok(path) => {
                this.last = Some(path);
                cx.emit(Note::Done(t!("Foto salva").into()));
            }
            Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A foto não foi salva: {}", plain(&e))))),
        });
    }

    fn film(&mut self, cx: &mut Context<Self>) {
        let (Some(live), sound) = (self.live.clone(), self.kept.sound) else { return };
        self.busy = Some(t!("Preparando o vídeo"));
        let work = move || {
            let path = new_file(&folder(), t!("Vídeo"), "mp4")?;
            live.film(path.clone(), sound).inspect_err(|_| drop(std::fs::remove_file(&path)))
        };
        job(cx, work, |this, started, cx| {
            this.busy = None;
            match started {
                Ok(()) => this.film = Some(0.),
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O vídeo não começou: {}", plain(&e))))),
            }
        });
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.clone() else { return };
        self.film = None;
        self.busy = Some(t!("Salvando o vídeo"));
        job(cx, move || live.cut(), |this, saved, cx| {
            this.busy = None;
            match saved {
                Ok(path) => {
                    this.last = Some(path);
                    cx.emit(Note::Done(t!("Vídeo salvo").into()));
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O vídeo não foi salvo: {}", plain(&e))))),
            }
        });
    }

    fn take(&mut self, film: bool, cx: &mut Context<Self>) -> Outcome {
        if self.live.is_none() {
            return failed(t!("Ligue a câmera primeiro."));
        }
        if self.busy.is_some() || self.film.is_some() || self.count.is_some() {
            return failed(t!("Espere terminar o que está sendo feito."));
        }
        let go = move |this: &mut Self, cx: &mut Context<Self>| if film { this.film(cx) } else { this.picture(cx) };
        let wait = WAITS[self.kept.wait.min(WAITS.len() - 1)].1;
        if wait == 0 {
            go(self, cx);
            return done();
        }
        self.count = Some(wait);
        let turn = self.turn;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let on = this.update(cx, |this, cx| {
                // Stopped, or the camera went off.
                let Some(left) = this.count.filter(|_| this.turn == turn) else { return false };
                this.count = Some(left - 1).filter(|n| *n > 0);
                if this.count.is_none() {
                    go(this, cx);
                }
                cx.notify();
                this.count.is_some()
            });
            if !on.unwrap_or(false) {
                return;
            }
        }).detach();
        done()
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // On a button, a space presses it.
        if e.keystroke.key == "space" && self.focus.is_focused(window) && self.live.is_some() {
            cx.stop_propagation();
            let act = if self.film.is_some() || self.count.is_some() { Act::Stop } else { Act::Take { film: self.kept.film } };
            self.send(act, window, cx);
        }
    }
}

impl Part for Cam {
    type Act = Act;
    const INFO: Info = Info::app("camera", m!("Câmera"), IconName::Camera, Group::Apps, 880., 720.)
        .step("4.16", "rf-win: camera and film")
        // Only a person at the window turns a camera on.
        .moves(&["which", "turn", "mode", "wait", "mirror", "sound", "reveal", "open", "folder", "privacy"])
        .commands(&[
            Command::read("list", "Lists the cameras"),
            Command::reaches("take", "With the camera on, takes a picture or starts a film", m!("A câmera será usada para uma foto ou um filme.")).with(r#"{"film":false}"#).each_time(),
            Command::change("stop", "Ends the film and saves it"),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.observe_window_activation(window, |this: &mut Self, window, cx| if window.is_window_active() {
            this.look(cx);
        }).detach();
        let mut this = Self { kept: suite::kept(KEPT), list: Feed::Loading, at: 0, live: None, turn: 0, busy: None, shown: None, count: None, film: None, last: None, focus };
        this.look(cx);
        this
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.look(cx);
    }

    fn leave(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        // A film that is being made is ended and kept before the window goes.
        self.turn += 1;
        if let Some(live) = self.live.take() && self.film.is_some() {
            let _ = live.cut();
        }
        true
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        let Act::Take { film } = act else { return Ok(Vec::new()) };
        Ok(vec![if *film { t!("Vídeo") } else { t!("Foto") }.into()])
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::List => return Ok(self.list.get().into_iter().flatten().map(|c| c.name.clone()).collect()),
            Act::Which(at) => {
                let Some(camera) = self.list.get().and_then(|l| l.get(at)) else { return done() };
                self.kept.camera = camera.id.clone();
                self.at = at;
                self.keep(cx);
                if self.live.is_some() {
                    return self.on(cx);
                }
            }
            Act::Turn(true) => {
                self.focus.focus(window, cx);
                return self.on(cx);
            }
            Act::Turn(false) => self.off(cx),
            Act::Mode(mode) => {
                self.kept.film = mode == 1;
                self.keep(cx);
            }
            Act::Wait(wait) => {
                self.kept.wait = wait.min(WAITS.len() - 1);
                self.keep(cx);
            }
            Act::Mirror(on) => {
                self.kept.mirror = on;
                self.keep(cx);
            }
            Act::Sound(on) => {
                self.kept.sound = on;
                self.keep(cx);
            }
            Act::Take { film } => return self.take(film, cx),
            Act::Stop if self.count.take().is_some() => {}
            Act::Stop if self.film.is_some() => self.cut(cx),
            Act::Stop => return failed(t!("Nada está sendo filmado.")),
            Act::Reveal => if let Some(path) = self.last.clone() {
                cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
            },
            Act::Open => if let Some(path) = self.last.clone() {
                let with = if path.extension().is_some_and(|e| e == "mp4") { "player" } else { "viewer" };
                let work = move || {
                    let opened = apps::roster::file_of(with).is_some_and(|exe| std::process::Command::new(exe).arg(&path).spawn().is_ok());
                    (path, opened)
                };
                // Without ours, the program that Windows has for it.
                job(cx, work, |_, (path, opened), cx| if !opened {
                    cx.open_with_system(&path);
                });
            },
            Act::Folder => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("Usar esta pasta").into()) });
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(paths))) = asked.await else { return };
                    let Some(dir) = paths.into_iter().next() else { return };
                    let name = apps::name_of(&dir);
                    let kept = cx.background_executor().spawn(async move { apps::choose_folder("camera", &dir) }).await;
                    let _ = this.update(cx, |_, cx| cx.emit(match kept {
                        Ok(()) => Note::Done(tf!("As próximas fotos e vídeos vão para {name}").into()),
                        Err(e) => Note::Refused(Refusal::Failed(tf!("A pasta não foi trocada: {e}"))),
                    }));
                }).detach();
            }
            Act::Privacy => cx.open_url("ms-settings:privacy-webcam"),
        }
        done()
    }
}

impl Render for Cam {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let on = self.live.is_some();
        let free = self.busy.is_none() && self.film.is_none() && self.count.is_none();
        let names: Vec<_> = self.list.get().into_iter().flatten().map(|c| c.name.clone()).collect();
        let none = matches!(self.list, Feed::Ready(_)) && names.is_empty();
        // On top of any picture, so the same in both themes.
        let badge = |text: String| div().absolute().top(space::MD).left(space::MD).px(space::MD).py(space::XS).rounded(kit::tokens::radius::PILL).bg(gpui::black().opacity(0.6)).text_color(gpui::white())
            .child(typography::BODY.apply(div()).child(text));
        let stage = div().relative().flex_1().min_h_0().w_full().rounded(kit::tokens::radius::LARGE).overflow_hidden().bg(p.pane)
            .children(self.shown.clone().map(|s| img(s).absolute().inset_0().size_full().object_fit(ObjectFit::Contain)))
            .when(self.shown.is_none(), |d| d.child(match (none, self.busy) {
                (true, _) => empty_state(IconName::Camera, t!("Nenhuma câmera encontrada"), t!("Ligue uma câmera ao PC e aperte F5."), cx).into_any_element(),
                (_, Some(busy)) => div().size_full().flex().items_center().justify_center().child(Spinner::new(busy)).into_any_element(),
                _ if on => div().size_full().flex().items_center().justify_center().child(Spinner::new(t!("Esperando a imagem"))).into_any_element(),
                _ => empty_state(IconName::Camera, t!("A câmera está desligada"), t!("Ela só liga quando você pede, e desliga ao fechar esta janela."), cx).into_any_element(),
            }))
            .children(self.film.map(|t| badge(tf!("Filmando {}", apps::span(t)))))
            .children(self.count.map(|n| div().absolute().inset_0().flex().items_center().justify_center().text_size(px(120.)).text_color(gpui::white()).child(n.to_string())));
        let action = if self.film.is_some() || self.count.is_some() {
            Button::new("stop", if self.film.is_some() { t!("Parar") } else { t!("Cancelar") }).kind(ButtonKind::Primary).icon(IconName::Square).on_click(press(cx, Act::Stop))
        } else {
            let film = self.kept.film;
            Button::new("take", if film { t!("Filmar") } else { t!("Fotografar") }).kind(ButtonKind::Primary).icon(if film { IconName::Video } else { IconName::Camera }).disabled(!on || !free)
                .on_click(press(cx, Act::Take { film }))
        };
        let top = row()
            .child(div().w(px(260.)).child(Select::new("which", t!("Câmera"), names, Some(self.at)).disabled(!free || none).on_select(pick(cx, Act::Which))))
            .child(Button::new("turn", if on { t!("Desligar a câmera") } else { t!("Ligar a câmera") }).kind(if on { ButtonKind::Secondary } else { ButtonKind::Primary }).disabled(none || self.busy.is_some()).on_click(press(cx, Act::Turn(!on))))
            .child(div().flex_1())
            .child(Button::new("privacy", t!("Privacidade")).kind(ButtonKind::Ghost).on_click(press(cx, Act::Privacy)))
            .child(IconButton::new("folder", IconName::FolderCog, t!("Escolher a pasta das fotos e vídeos")).on_click(press(cx, Act::Folder)));
        let bottom = row()
            .child(Segmented::new("mode", [t!("Foto"), t!("Vídeo")], usize::from(self.kept.film)).on_select(pick(cx, Act::Mode)))
            .child(div().w(px(150.)).child(Select::new("wait", t!("Espera"), WAITS.map(|w| lang::say(w.0)), Some(self.kept.wait.min(WAITS.len() - 1))).on_select(pick(cx, Act::Wait))))
            .child(action)
            .child(div().flex_1())
            .when(self.kept.film, |d| d.child(Checkbox::new("sound", t!("Gravar o som"), self.kept.sound).disabled(!free).on_change(pick(cx, Act::Sound))))
            .child(Checkbox::new("mirror", t!("Ver como espelho"), self.kept.mirror).on_change(pick(cx, Act::Mirror)));
        let saved = self.last.as_ref().map(|path| row()
            .child(div().flex_1().min_w_0().truncate().child(muted(apps::name_of(path), cx)))
            .child(Button::new("open", t!("Abrir")).on_click(press(cx, Act::Open)))
            .child(Button::new("reveal", t!("Mostrar na pasta")).on_click(press(cx, Act::Reveal))));
        column().id("camera").track_focus(&self.focus).on_key_down(cx.listener(Self::key)).child(top).child(stage).child(bottom).children(saved)
    }
}

fn main() {
    suite::run::<Cam>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Cam>().check)().unwrap();
    }

    #[test]
    fn no_program_turns_the_camera_on() {
        assert!(Cam::INFO.command("turn").is_none());
    }

    #[test]
    fn a_mirror_swaps_left_and_right() {
        let p = Picture { width: 2, height: 1, bgra: vec![1, 2, 3, 255, 4, 5, 6, 255] };
        assert_eq!(to_screen(&p, true).unwrap().as_bytes(0).unwrap(), [4, 5, 6, 255, 1, 2, 3, 255]);
    }
}
