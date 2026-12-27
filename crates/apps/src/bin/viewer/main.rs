//! Shows a picture, and the others in its folder with the arrow keys. It changes one only when told to: turned, cut, brighter.
#![cfg_attr(windows, windows_subsystem = "windows")]


#[macro_use]
extern crate lang;

use apps::picture::{self as edit, Original, Recipe};
use gpui::{Bounds, ExternalPaths, InteractiveElement, KeyDownEvent, ObjectFit, PathPromptOptions, Pixels, RenderImage, StatefulInteractiveElement, StyledImage, canvas, img};
use kit::{Answer, CropBox, Dialog, Palette, Spinner, empty_state, tokens::typography};
use std::{
    cell::Cell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::SystemTime,
};
use suite::prelude::*;

acts! {
    Choose,
    Open { path: String },
    Step { back: bool },
    Full(bool),
    Edit(bool),
    Turn { right: bool },
    Mirror,
    Shape(usize),
    Crop { left: f32, top: f32, right: f32, bottom: f32 },
    Light(f32),
    Contrast(f32),
    Colour(f32),
    Reset,
    Draw,
    SaveCopy,
    Replace,
    Copy,
    Reveal,
    Delete,
    Confirm,
}

const KINDS: [&str; 9] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff"];

const SHAPES: [(&str, Option<f32>); 5] = [(m!("Livre"), None), ("1:1", Some(1.)), ("4:3", Some(4. / 3.)), ("16:9", Some(16. / 9.)), ("3:4", Some(3. / 4.))];

fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Takes `gone` out of the list and tells where the one in view is from now on: in its place, or the next one when it is the one that went.
fn without(list: &mut Vec<PathBuf>, at: usize, gone: &Path) -> usize {
    let Some(i) = list.iter().position(|p| p == gone) else { return at };
    list.remove(i);
    (at - usize::from(i < at)).min(list.len().saturating_sub(1))
}

/// What waits for the answer of the user.
#[derive(Clone)]
enum After {
    Close,
    /// Lets the changes go and shows the picture as it is.
    Stop,
    Show(PathBuf),
    Delete(PathBuf),
}

/// A picture being changed.
struct Editing {
    original: Arc<Original>,
    /// Small enough for a change to be seen as a slider moves.
    trial: Arc<image::RgbaImage>,
    recipe: Recipe,
    shape: usize,
    shown: Option<Arc<RenderImage>>,
    /// A picture is being made; and another is wanted after it.
    making: bool,
    again: bool,
    saving: bool,
}

pub struct Viewer {
    list: Vec<PathBuf>,
    at: usize,
    /// Real size instead of the size that fits.
    full: bool,
    editing: Option<Editing>,
    opening: bool,
    /// When the file in view was last written, once that is known. `None` inside when it is not there.
    date: Option<Option<SystemTime>>,
    /// The program that draws, where it is installed.
    draw: Option<PathBuf>,
    asking: Option<After>,
    room: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: gpui::FocusHandle,
}

impl EventEmitter<Note> for Viewer {}

impl Viewer {
    fn path(&self) -> Option<&PathBuf> {
        self.list.get(self.at)
    }

    fn show(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        self.stop(cx);
        self.forget(cx);
        (self.list, self.at, self.full) = (vec![path], 0, false);
        // The picture is on screen at once, its neighbours follow.
        self.neighbours(cx);
        self.look_again(cx);
        cx.notify();
    }

    fn neighbours(&self, cx: &mut Context<Self>) {
        let Some(path) = self.path().cloned() else { return };
        let from = path.clone();
        job(cx, move || apps::folder::beside(&from, is_picture), move |this, list, _| {
            if this.path() == Some(&path) && let Some(at) = list.iter().position(|p| *p == path) {
                (this.list, this.at) = (list, at);
            }
        });
    }

    /// Lets go of the decoded picture in view: they are large, and it is read again if it comes back.
    fn forget(&mut self, cx: &mut Context<Self>) {
        self.date = None;
        if let Some(path) = self.path().cloned() {
            gpui::ImageSource::from(path).remove_asset(cx);
        }
    }

    /// Another program may have written the file since it was read.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path().cloned() else { return };
        let from = path.clone();
        job(cx, move || std::fs::metadata(from).and_then(|m| m.modified()).ok(), move |this, now, cx| {
            if this.path() != Some(&path) {
                return;
            }
            if this.date.is_some_and(|before| before != now) {
                this.forget(cx);
            }
            this.date = Some(now);
        });
    }

    fn changed(&self) -> bool {
        self.editing.as_ref().is_some_and(|e| e.recipe != Recipe::default())
    }

    /// Now, or once the user lets the changes go.
    fn then(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        if self.changed() {
            self.asking = Some(after);
        } else {
            self.follow(after, window, cx);
        }
        cx.notify();
    }

    fn follow(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        match after {
            After::Close => suite::close::<Self>(window),
            After::Stop => self.stop(cx),
            After::Show(path) => self.show(path, cx),
            After::Delete(path) => self.delete(path, cx),
        }
    }

    fn delete(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let gone = path.clone();
        let work = move || -> anyhow::Result<()> {
            // Windows would delete it for good and say nothing.
            anyhow::ensure!(!system::fastrecycle::bin_refuses_any(std::slice::from_ref(&gone)), t!("a Lixeira deste disco não aceita este arquivo"));
            system::fileops::shell_delete_quiet(std::slice::from_ref(&gone), true)?;
            anyhow::ensure!(!gone.exists(), t!("ele está em uso"));
            Ok(())
        };
        job(cx, work, move |this, done, cx| {
            if let Err(e) = done {
                return cx.emit(Note::Refused(Refusal::Failed(tf!("O arquivo não foi para a Lixeira: {e:#}"))));
            }
            let here = this.path() == Some(&path);
            if here {
                this.stop(cx);
                this.forget(cx);
            }
            this.at = without(&mut this.list, this.at, &path);
            if here {
                this.full = false;
                this.look_again(cx);
            }
        });
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let Some(path) = self.path().cloned() else { return };
        let work = move || edit::read(&path).map_err(|e| format!("{e:#}")).and_then(|o| edit::to_clipboard(o.picture));
        job(cx, work, |_, copied, cx| cx.emit(match copied {
            Ok(()) => Note::Done(t!("Imagem copiada").into()),
            Err(e) => Note::Refused(Refusal::Failed(tf!("A imagem não foi copiada: {e}"))),
        }));
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Abrir").into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Some(paths) = chosen(&this, asked, cx).await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| this.then(After::Show(path), window, cx));
            }
        })
        .detach();
    }

    /// Lets the changes go.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.opening = false;
        if let Some(shown) = self.editing.take().and_then(|e| e.shown) {
            cx.drop_image(shown, None);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path().cloned().filter(|_| self.editing.is_none() && !self.opening) else { return };
        self.opening = true;
        let from = path.clone();
        let read = move || edit::read(&from).map(|o| (edit::trial(&o.picture), o));
        job(cx, read, move |this, read, cx| {
            if this.path() != Some(&path) || !std::mem::take(&mut this.opening) {
                return;
            }
            match read {
                Ok((trial, original)) => {
                    this.editing = Some(Editing {
                        original: Arc::new(original), trial: Arc::new(trial), recipe: Recipe::default(), shape: 0, shown: None, making: false, again: false, saving: false,
                    });
                    this.make(cx);
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A imagem não abriu para editar: {e:#}").into()))),
            }
        });
    }

    /// Makes the picture of the recipe as it is, one at a time.
    fn make(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &mut self.editing else { return };
        if std::mem::replace(&mut e.making, true) {
            e.again = true;
            return;
        }
        let (trial, recipe, original) = (e.trial.clone(), e.recipe, e.original.clone());
        job(cx, move || edit::to_screen(recipe.whole(&trial)), move |this, made, cx| {
            let Some(e) = this.editing.as_mut().filter(|e| Arc::ptr_eq(&e.original, &original)) else { return };
            e.making = false;
            if let Some(old) = e.shown.replace(made) {
                cx.drop_image(old, None);
            }
            if std::mem::take(&mut e.again) {
                this.make(cx);
            }
        });
    }

    fn save(&mut self, over: bool, cx: &mut Context<Self>) -> Outcome {
        let (Some(path), Some(e)) = (self.path().cloned(), &mut self.editing) else { return Err(Refusal::Failed(t!("Nenhuma imagem está sendo editada.").into())) };
        if e.saving {
            return Err(Refusal::Failed(t!("A imagem já está sendo salva.").into()));
        }
        if over && !edit::writes(&path) {
            return Err(Refusal::Failed(t!("Este tipo de arquivo só pode ser salvo como cópia.").into()));
        }
        e.saving = true;
        let (original, recipe, from) = (e.original.clone(), e.recipe, path.clone());
        let write = move || {
            let to = if over { from } else { edit::copy_name(&from) };
            edit::write(&original, &recipe, &to).map(|()| to)
        };
        job(cx, write, move |this, saved, cx| {
            if let Some(e) = &mut this.editing {
                e.saving = false;
            }
            match saved {
                Ok(to) => {
                    // The one on screen may be the one that changed.
                    gpui::ImageSource::from(to.clone()).remove_asset(cx);
                    cx.emit(Note::Done(tf!("Salva como {}", to.file_name().unwrap_or_default().to_string_lossy()).into()));
                    // What was changed while it was being saved stays to be saved.
                    if this.path() == Some(&path) && this.editing.as_ref().is_none_or(|e| e.recipe == recipe) {
                        if !matches!(this.asking, Some(After::Delete(_))) {
                            this.asking = None;
                        }
                        this.show(to, cx);
                    }
                }
                Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A imagem não foi salva: {e:#}").into()))),
            }
        });
        done()
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Editing)) -> Outcome {
        let Some(e) = &mut self.editing else { return Err(Refusal::Failed(t!("Nenhuma imagem está sendo editada.").into())) };
        let before = Recipe { part: kit::WHOLE, ..e.recipe };
        change(e);
        // The part to keep is drawn over the picture, not in it.
        if before != (Recipe { part: kit::WHOLE, ..e.recipe }) {
            self.make(cx);
        }
        done()
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The question has the keyboard.
        if self.asking.is_some() {
            return;
        }
        let editing = self.editing.is_some();
        // A button has its own use for the space.
        let free = self.focus.is_focused(window);
        let act = match (e.keystroke.key.as_str(), e.keystroke.modifiers.control) {
            ("o", true) => Act::Choose,
            ("s", true) if editing => Act::SaveCopy,
            ("escape", false) if window.is_fullscreen() => {
                cx.stop_propagation();
                return window.toggle_fullscreen();
            }
            ("escape", false) => {
                cx.stop_propagation();
                return self.then(if editing { After::Stop } else { After::Close }, window, cx);
            }
            ("c", true) if !editing => Act::Copy,
            ("delete", false) if !editing => Act::Delete,
            ("left", false) if !editing => Act::Step { back: true },
            ("right", false) if !editing => Act::Step { back: false },
            ("space", false) if !editing && free => Act::Step { back: false },
            ("z", false) if !editing => Act::Full(!self.full),
            ("e", false) if !editing => Act::Edit(true),
            _ => return,
        };
        cx.stop_propagation();
        self.send(act, window, cx);
    }
}

impl Part for Viewer {
    type Act = Act;
    const INFO: Info = Info::app("viewer", m!("Imagens"), IconName::Image, Group::Apps, 960., 680.)
        .step("4.7 and 4.8", "gpui::img to see, edit.rs to change")
        .moves(&["choose", "full", "shape", "draw", "copy", "reveal", "delete", "confirm"])
        .commands(&[
            Command::reaches("open", "Opens a picture, with the others of its folder beside it", m!("A imagem será aberta.")).with(r#"{"path":"C:\\Pictures\\sea.jpg"}"#),
            Command::change("step", "Goes to the next picture of the folder, or back").with(r#"{"back":false}"#),
            Command::change("edit", "Starts to change the picture, or lets the changes go").with("true"),
            Command::change("turn", "Turns the picture a quarter").with(r#"{"right":true}"#),
            Command::change("mirror", "Swaps left and right"),
            Command::change("crop", "Marks the part to keep, as shares of the picture").with(r#"{"left":0.1,"top":0,"right":0.9,"bottom":1}"#),
            Command::change("light", "Sets the light, from 0 to 1. In the middle nothing changes").with("0.6"),
            Command::change("contrast", "Sets the contrast, from 0 to 1. In the middle nothing changes").with("0.6"),
            Command::change("colour", "Sets how strong the colours are, from 0 to 1. In the middle nothing changes").with("0.6"),
            Command::change("reset", "Takes the changes back"),
            Command::change("save-copy", "Saves the changed picture beside the original"),
            Command::destructive("replace", "Saves the changed picture in the place of the original", m!("A imagem original será trocada pela editada.")),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.observe_window_activation(window, |this, window, cx| if window.is_window_active() {
            this.look_again(cx);
        }).detach();
        Self { list: Vec::new(), at: 0, full: false, editing: None, opening: false, date: None, draw: apps::roster::file_of("draw"), asking: None, room: Rc::default(), focus }
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = args.into_iter().next() {
            self.show(path.into(), cx);
        }
    }

    fn title(&self, _: &gpui::App) -> SharedString {
        let Some(name) = self.path().and_then(|p| p.file_name()) else { return Self::INFO.title().into() };
        let name = name.to_string_lossy();
        if self.list.len() > 1 { tf!("{name}, {} de {}", self.at + 1, self.list.len()).into() } else { name.into_owned().into() }
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_none() {
            self.forget(cx);
            self.neighbours(cx);
            self.look_again(cx);
        }
    }

    fn leave(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.changed() {
            self.asking = Some(After::Close);
            cx.notify();
        }
        !self.changed()
    }

    fn target(&mut self, act: &Act, _: &mut Context<Self>) -> Result<Vec<String>, Refusal> {
        Ok(self.path().filter(|_| matches!(act, Act::Replace)).map(|p| p.display().to_string()).into_iter().collect())
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let level = |v: f32| if v.is_finite() { v.clamp(0., 1.) * 2. - 1. } else { 0. };
        match act {
            Act::Choose => self.choose(window, cx),
            Act::Open { .. } | Act::Step { .. } if self.changed() => return failed(t!("As mudanças na imagem ainda não foram salvas.")),
            Act::Open { path } => self.show(path.into(), cx),
            Act::Step { back } => {
                let n = self.list.len();
                if n > 1 {
                    self.stop(cx);
                    self.forget(cx);
                    self.at = if back { (self.at + n - 1) % n } else { (self.at + 1) % n };
                    self.full = false;
                    self.look_again(cx);
                }
            }
            Act::Full(on) => self.full = on,
            Act::Edit(true) => self.start(cx),
            Act::Edit(false) => self.stop(cx),
            Act::Turn { right } => return self.change(cx, |e| e.recipe.turn(right)),
            Act::Mirror => return self.change(cx, |e| e.recipe.mirror()),
            Act::Shape(i) => return self.change(cx, |e| {
                if let Some((_, shape)) = SHAPES.get(i) {
                    e.shape = i;
                    e.recipe.shape(e.original.picture.dimensions(), *shape);
                }
            }),
            Act::Crop { left, top, right, bottom } => {
                let part = [left, top, right, bottom];
                if !(part.iter().all(|v| (0.0..=1.).contains(v)) && left < right && top < bottom) {
                    return Err(Refusal::Failed(t!("Esta parte não cabe na imagem.").into()));
                }
                return self.change(cx, |e| (e.recipe.part, e.shape) = (part, 0));
            }
            Act::Light(v) => return self.change(cx, |e| e.recipe.light = level(v)),
            Act::Contrast(v) => return self.change(cx, |e| e.recipe.contrast = level(v)),
            Act::Colour(v) => return self.change(cx, |e| e.recipe.colour = level(v)),
            Act::Reset => return self.change(cx, |e| (e.recipe, e.shape) = (Recipe::default(), 0)),
            Act::Draw => {
                if let Some((path, exe)) = self.path().cloned().zip(self.draw.clone()) {
                    launch(cx, move || apps::start(std::process::Command::new(exe).arg(path)));
                }
            }
            Act::SaveCopy => return self.save(false, cx),
            Act::Replace => return self.save(true, cx),
            Act::Copy => self.copy(cx),
            Act::Reveal => if let Some(path) = self.path().cloned() {
                cx.background_executor().spawn(async move { apps::reveal(&path) }).detach();
            },
            Act::Delete => self.asking = self.path().cloned().map(After::Delete),
            Act::Confirm => if let Some(after) = self.asking.take() {
                self.follow(after, window, cx);
            },
        }
        done()
    }
}

impl Viewer {
    fn viewing(&self, path: PathBuf, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let faint = Palette::get(cx).text_muted;
        let many = self.list.len() > 1;
        let picture = img(path).with_fallback(move || div().p(space::LG).text_color(faint).child(t!("Não foi possível abrir esta imagem")).into_any_element());
        let stage = div().id("stage").flex_1().min_h_0().w_full();
        let size = if self.full { (IconName::Minimize2, t!("Ajustar à janela")) } else { (IconName::Maximize2, t!("Tamanho real")) };
        v_flex().flex_1().min_h_0()
            .child(if self.full {
                stage.overflow_scroll().child(kit::sideways(picture.flex_shrink_0()))
            } else {
                // Held by its edges: in the flow, a picture as wide as the window sets a height of its own.
                stage.relative().child(picture.absolute().inset_0().size_full().object_fit(ObjectFit::ScaleDown))
            })
            .child(h_flex().justify_center().gap(space::XS).p(space::SM)
                .child(IconButton::new("back", IconName::ChevronLeft, t!("Anterior")).disabled(!many).on_click(press(cx, Act::Step { back: true })))
                .child(IconButton::new("next", IconName::ChevronRight, t!("Próxima")).disabled(!many).on_click(press(cx, Act::Step { back: false })))
                .child(IconButton::new("size", size.0, size.1).on_click(press(cx, Act::Full(!self.full))))
                .child(IconButton::new("edit", IconName::SlidersHorizontal, t!("Editar")).disabled(self.opening).on_click(press(cx, Act::Edit(true))))
                .when(self.draw.is_some(), |d| d.child(IconButton::new("draw", IconName::Paintbrush, t!("Desenhar nela")).on_click(press(cx, Act::Draw))))
                .child(IconButton::new("reveal", IconName::FolderSearch, t!("Mostrar na pasta")).on_click(press(cx, Act::Reveal)))
                .child(IconButton::new("delete", IconName::Trash, t!("Mandar para a Lixeira")).on_click(press(cx, Act::Delete)))
                .child(IconButton::new("choose", IconName::FolderOpen, t!("Abrir imagem")).on_click(press(cx, Act::Choose))))
    }

    fn working(&self, e: &Editing, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (room, this) = (self.room.clone(), cx.weak_entity());
        let measure = canvas(move |b, _, cx| {
            if room.get() != Some(b) {
                room.set(Some(b));
                // While it draws, a window does not take the request to draw again.
                let this = this.clone();
                cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
            }
        }, |_, _, _, _| {}).absolute().size_full();
        let (w, h) = e.recipe.size(e.original.picture.dimensions());
        let picture = self.room.get().zip(e.shown.clone()).map(|(b, shown)| {
            let k = (f32::from(b.size.width) / w as f32).min(f32::from(b.size.height) / h as f32).min(1.);
            let (wide, tall) = ((w as f32 * k).max(1.), (h as f32 * k).max(1.));
            div().relative().w(px(wide)).h(px(tall)).flex_shrink_0().child(img(shown).size_full().object_fit(ObjectFit::Fill))
                .child(CropBox::new("crop", t!("Parte que fica"), e.recipe.part, (wide, tall))
                    .on_change(pick(cx, |[left, top, right, bottom]: kit::CropPart| Act::Crop { left, top, right, bottom })))
        });
        let [l, t, r, b] = e.recipe.part;
        let left_over = format!("{} x {}", ((r - l) * w as f32).round(), ((b - t) * h as f32).round());
        let slider = |id: &'static str, name: &'static str, value: f32, act: fn(f32) -> Act| {
            v_flex().gap(space::XS).child(section_label(name, cx)).child(Slider::new(id, name, (value + 1.) / 2.).on_change(pick(cx, act)))
        };
        let changed = e.recipe != Recipe::default() && !e.saving;
        let tools = v_flex().w(px(290.)).flex_shrink_0().h_full().p(space::LG).gap(space::LG)
            .child(h_flex().gap(space::XS)
                .child(IconButton::new("left", IconName::RotateCcw, t!("Girar à esquerda")).on_click(press(cx, Act::Turn { right: false })))
                .child(IconButton::new("right", IconName::RotateCw, t!("Girar à direita")).on_click(press(cx, Act::Turn { right: true })))
                .child(IconButton::new("mirror", IconName::FlipHorizontal, t!("Espelhar")).on_click(press(cx, Act::Mirror)))
                .child(div().flex_1())
                .child(IconButton::new("reset", IconName::Undo2, t!("Desfazer tudo")).disabled(!changed).on_click(press(cx, Act::Reset))))
            .child(v_flex().gap(space::XS).child(section_label(t!("Corte"), cx))
                .child(Segmented::new("shape", SHAPES.map(|s| lang::say(s.0)), e.shape).on_select(pick(cx, Act::Shape)))
                .child(muted(left_over, cx)))
            .child(slider("light", t!("Luz"), e.recipe.light, Act::Light))
            .child(slider("contrast", t!("Contraste"), e.recipe.contrast, Act::Contrast))
            .child(slider("colour", t!("Cor"), e.recipe.colour, Act::Colour))
            .child(div().flex_1())
            .child(v_flex().gap(space::SM)
                .when(e.saving, |d| d.child(Spinner::new(t!("Salvando"))))
                .child(Button::new("save-copy", t!("Salvar cópia")).kind(ButtonKind::Primary).icon(IconName::Save).disabled(!changed).on_click(press(cx, Act::SaveCopy)))
                .when(self.path().is_some_and(|p| edit::writes(p)), |d| d.child(Button::new("replace", t!("Substituir original")).disabled(!changed).on_click(press(cx, Act::Replace))))
                .child(Button::new("cancel", t!("Cancelar")).kind(ButtonKind::Ghost).on_click(cx.listener(|this, _, window, cx| this.then(After::Stop, window, cx)))));
        h_flex().flex_1().min_h_0().items_stretch()
            .child(div().flex_1().min_w_0().p(space::LG).child(div().size_full().relative().flex().items_center().justify_center().child(measure).children(picture)))
            .child(tools)
    }
}

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match (&self.editing, self.path().cloned()) {
            (Some(e), _) => self.working(e, cx).into_any_element(),
            (None, Some(path)) => self.viewing(path, cx).into_any_element(),
            (None, None) => v_flex().flex_1()
                .child(div().flex_1().child(empty_state(IconName::Image, t!("Nenhuma imagem aberta"), t!("Escolha um arquivo ou solte ele aqui."), cx)))
                .child(h_flex().justify_center().pb(px(120.)).child(typography::BODY.apply(div())
                    .child(Button::new("choose", t!("Abrir imagem")).icon(IconName::FolderOpen).kind(ButtonKind::Primary).on_click(press(cx, Act::Choose)))))
                .into_any_element(),
        };
        let me = cx.entity();
        let question = self.asking.as_ref().map(|after| match after {
            After::Delete(_) => Dialog::new("remove", t!("Mandar a imagem para a Lixeira?"), t!("Mandar para a Lixeira")).cancel(t!("Cancelar")),
            _ => Dialog::new("unsaved", t!("As mudanças não foram salvas"), t!("Descartar")).text(t!("O que você mudou na imagem será perdido.")).cancel(t!("Continuar editando")),
        }.danger().on_answer(move |answer, window, cx| me.update(cx, |this, cx| {
            if answer == Answer::Confirm {
                this.send(Act::Confirm, window, cx);
            }
            this.asking = None;
            cx.notify();
        })));
        v_flex().id("viewer").size_full().min_h_0().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| {
                if let Some(path) = files.paths().first() {
                    this.then(After::Show(path.clone()), window, cx);
                }
            }))
            .child(body)
            .children(question)
    }
}

fn main() {
    suite::run::<Viewer>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_that_goes_leaves_the_next_in_view() {
        let gone = |at, name: &str| {
            let mut list: Vec<PathBuf> = ["a", "b", "c"].map(PathBuf::from).into();
            let at = without(&mut list, at, Path::new(name));
            list[at].display().to_string()
        };
        assert_eq!([gone(1, "b"), gone(2, "c"), gone(2, "a"), gone(0, "c"), gone(1, "x")], ["c", "b", "c", "a", "b"]);
        assert_eq!(without(&mut vec!["a".into()], 0, Path::new("a")), 0);
    }

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<super::Viewer>().check)().unwrap();
    }
}
