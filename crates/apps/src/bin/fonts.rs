//! The fonts of the PC: seeing, installing and removing them.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::{ffi::OsString, path::{Path, PathBuf}};

use gpui::{ExternalPaths, FontWeight, InteractiveElement, KeyDownEvent, PathPromptOptions};
use kit::{ScrollArea, Split, tokens::typography};
use system::{fileactions::install_font_for_user, fonts::{self, Family}};
use suite::prelude::*;

acts! {
    Select(usize),
    Show(usize),
    Side(f32),
    List,
    Choose,
    Open { path: String },
    Back,
    Install { path: String },
    Remove { name: String },
}

const KINDS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];
/// It has every accent of Portuguese.
const SAMPLE: &str = m!("À noite, vovô Kowalsky vê o ímã cair no pé do pinguim");
const SIZES: [f32; 5] = [14., 18., 24., 36., 56.];

fn is_font(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The fonts of the PC, and which of them this user installed.
struct Here {
    all: Vec<Family>,
    mine: Vec<PathBuf>,
}

impl Here {
    fn read() -> anyhow::Result<Self> {
        let mut all = fonts::installed()?;
        // A name with a dot is for the system only.
        all.retain(|f| !f.name.starts_with(['.', '@']));
        Ok(Self { all, mine: fonts::mine().into_iter().map(|m| m.1).collect() })
    }

    fn is_mine(&self, family: &Family) -> bool {
        family.files.iter().any(|f| self.mine.iter().any(|m| m.as_os_str().eq_ignore_ascii_case(f.as_os_str())))
    }
}

pub struct Fonts {
    search: Entity<InputState>,
    sample: Entity<InputState>,
    here: Feed<Here>,
    selected: Option<String>,
    only_mine: bool,
    side: f32,
    /// A file that is looked at before it is installed.
    file: Option<(PathBuf, Vec<Family>)>,
    busy: bool,
    focus: gpui::FocusHandle,
    _typing: [gpui::Subscription; 2],
}

impl EventEmitter<Note> for Fonts {}

impl Fonts {
    fn shown(&self, cx: &gpui::App) -> Vec<&Family> {
        let wanted = self.search.read(cx).value().to_lowercase();
        let Some(here) = self.here.get() else { return Vec::new() };
        here.all.iter().filter(|f| f.name.to_lowercase().contains(&wanted) && (!self.only_mine || here.is_mine(f))).collect()
    }

    /// Reads the list again, and goes to `name` when it is given.
    fn load(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        job(cx, Here::read, move |this, read, cx| {
            this.here = Feed::from(read);
            this.busy = false;
            let known = |n: &String| this.here.get().is_some_and(|h| h.all.iter().any(|f| f.name == *n));
            this.selected = name.or(this.selected.take()).filter(known).or_else(|| this.shown(cx).first().map(|f| f.name.clone()));
        });
    }

    fn look(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let from = path.clone();
        let read = move || -> anyhow::Result<_> {
            let inside = fonts::in_file(&from)?;
            anyhow::ensure!(!inside.is_empty(), t!("não há fonte nele"));
            Ok((inside, std::fs::read(&from)?))
        };
        job(cx, read, move |this, read, cx| match read.and_then(|(inside, bytes)| {
            // Known to this window only.
            cx.text_system().add_fonts(vec![bytes.into()])?;
            Ok(inside)
        }) {
            Ok(inside) => this.file = Some((path, inside)),
            Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("O arquivo não abriu: {e:#}").into()))),
        });
    }

    fn install(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.busy = true;
        let work = move || -> anyhow::Result<Vec<Family>> {
            let mut names = Vec::new();
            for path in &paths {
                anyhow::ensure!(is_font(path), tf!("{} não é uma fonte", path.display()));
                names.extend(fonts::in_file(path)?);
                install_font_for_user(path)?;
            }
            Ok(names)
        };
        job(cx, work, |this, done, cx| match done {
            Ok(families) => {
                let name = families.first().map(|f| f.name.clone());
                let said = match (&name, families.len()) {
                    (Some(name), 1) => tf!("{name} instalada"),
                    (_, n) => tn!(n, "1 fonte instalada", "{n} fontes instaladas"),
                };
                cx.emit(Note::Done(said.into()));
                this.file = None;
                this.load(name, cx);
            }
            Err(e) => {
                cx.emit(Note::Refused(Refusal::Failed(tf!("A fonte não foi instalada: {e:#}").into())));
                // Some may have been, before the one that failed.
                this.load(None, cx);
            }
        });
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "o" && e.keystroke.modifiers.control {
            cx.stop_propagation();
            self.send(Act::Choose, window, cx);
        }
    }

    fn take(&mut self, mut paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        match paths.len() {
            0 => {}
            1 => self.look(paths.remove(0), cx),
            _ => self.install(paths, cx),
        }
    }
}

impl Part for Fonts {
    type Act = Act;
    const INFO: Info = Info::app("fonts", m!("Fontes"), IconName::Type, Group::Apps, 960., 660.)
        .step("4.18", "rf-win: fonts")
        .moves(&["select", "show", "side", "choose", "back"])
        .commands(&[
            Command::read("list", "Lists the installed fonts"),
            Command::reaches("open", "Shows a font file without installing it", m!("O arquivo de fonte será aberto.")).with(r#"{"path":"C:\\Fontes\\Inter.ttf"}"#),
            Command::reaches("install", "Installs a font for this user", m!("A fonte será instalada e aparecerá em todos os programas.")).with(r#"{"path":"C:\\Fontes\\Inter.ttf"}"#),
            Command::destructive("remove", "Removes a font of this user", m!("A fonte deixa de aparecer em todos os programas.")).with(r#"{"name":"Inter"}"#),
        ])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let search = text_field(t!("Buscar fonte"), window, cx);
        let sample = text_field(t!("Texto de amostra"), window, cx);
        let _typing = [cx.observe(&search, |_, _, cx| cx.notify()), cx.observe(&sample, |_, _, cx| cx.notify())];
        let mut this = Self { search, sample, here: Feed::Loading, selected: None, only_mine: false, side: 300., file: None, busy: false, focus, _typing };
        this.load(None, cx);
        this
    }

    fn begin(&mut self, args: Vec<OsString>, _: &mut Window, cx: &mut Context<Self>) {
        self.take(args.into_iter().map(PathBuf::from).collect(), cx);
    }

    fn search(&self, _: &gpui::App) -> Option<Entity<InputState>> {
        Some(self.search.clone())
    }

    fn reload(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.load(None, cx);
    }

    fn act(&mut self, act: Act, _: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Select(row) => self.selected = self.shown(cx).get(row).map(|f| f.name.clone()),
            Act::Show(which) => {
                self.only_mine = which == 1;
                self.selected = self.shown(cx).first().map(|f| f.name.clone());
            }
            Act::Side(width) => self.side = width,
            Act::List => return Ok(self.here.get().into_iter().flat_map(|h| &h.all).map(|f| f.name.clone()).collect()),
            Act::Choose => {
                let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("Abrir").into()) });
                cx.spawn(async move |this, cx| {
                    if let Some(paths) = chosen(&this, asked, cx).await {
                        let _ = this.update(cx, |this, cx| this.take(paths, cx));
                    }
                }).detach();
            }
            Act::Open { path } => self.look(path.into(), cx),
            Act::Back => self.file = None,
            Act::Install { path } => self.install(vec![path.into()], cx),
            Act::Remove { name } => {
                let Some(files) = self.here.get().and_then(|h| h.all.iter().find(|f| f.name == name).filter(|f| h.is_mine(f))).map(|f| f.files.clone()) else {
                    return Err(Refusal::Failed(t!("Só dá para remover uma fonte que você instalou.").into()));
                };
                self.busy = true;
                job(cx, move || fonts::remove(&files), move |this, done, cx| {
                    match done {
                        Ok(_) => cx.emit(Note::Done(tf!("{name} removida").into())),
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("A fonte não foi removida: {e:#}").into()))),
                    }
                    this.load(None, cx);
                });
            }
        }
        done()
    }
}

impl Fonts {
    /// How a family looks: every size, then every style.
    fn specimen(&self, family: &Family, cx: &gpui::App) -> impl IntoElement + use<> {
        let typed = self.sample.read(cx).value();
        let sample: SharedString = if typed.trim().is_empty() { lang::say(SAMPLE).into() } else { typed };
        let name = SharedString::from(family.name.clone());
        let line = {
            let (name, sample) = (name.clone(), sample.clone());
            move |size: f32, weight: u32, italic: bool| {
                div().font_family(name.clone()).font_weight(FontWeight(weight as f32)).when(italic, |d| d.italic())
                    .text_size(px(size)).line_height(px(size * 1.4)).child(sample.clone())
            }
        };
        let regular = family.styles.iter().min_by_key(|s| (s.italic, s.weight.abs_diff(400))).map_or((400, false), |s| (s.weight, s.italic));
        v_flex().gap(space::LG)
            .children(SIZES.map(|size| v_flex().child(muted(format!("{size}"), cx)).child(line(size, regular.0, regular.1))))
            .child(v_flex().child(muted(t!("Letras e números"), cx)).child(
                div().font_family(name).font_weight(FontWeight(regular.0 as f32)).text_size(px(24.)).line_height(px(34.))
                    .child(t!("ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz ÁÂÃÀÇÉÊÍÓÔÕÚ áâãàçéêíóôõú 0123456789 R$ € % & @ ? ! ( ) [ ] { } # * + ="))))
            .when(family.styles.len() > 1, |d| d.child(section_label(t!("Estilos"), cx))
                .children(family.styles.iter().map(|s| v_flex().child(muted(s.name.clone(), cx)).child(line(24., s.weight, s.italic)))))
    }
}

impl Render for Fonts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown(cx);
        let at = self.selected.as_ref().and_then(|s| shown.iter().position(|f| f.name == *s))
            // The chosen one may not be among those found.
            .or((!shown.is_empty()).then_some(0));
        let rows: Vec<Vec<SharedString>> = shown.iter().map(|f| vec![f.name.clone().into(), f.styles.len().to_string().into()]).collect();
        let none = rows.is_empty();
        let list = self.here.show(IconName::Type, cx, |_| {
            if none {
                kit::empty_state(IconName::Type, t!("Nenhuma fonte"), if self.only_mine { t!("As que você instalar aparecem aqui.") } else { t!("Tente outro nome.") }, cx).into_any_element()
            } else {
                table("fonts", t!("Fontes"), &[(t!("Nome"), 0.), (t!("Estilos"), 72.)], rows, at, pick(cx, Act::Select)).into_any_element()
            }
        });
        let side = column()
            .child(search_field(&self.search, t!("Limpar"), cx))
            .child(Segmented::new("show", [t!("Todas"), t!("Instaladas por mim")], usize::from(self.only_mine)).on_select(pick(cx, Act::Show)))
            .child(v_flex().flex_1().min_h_0().child(list))
            .child(Button::new("choose", t!("Instalar fonte")).icon(IconName::Plus).disabled(self.busy).on_click(press(cx, Act::Choose)));
        let sheet = |head: gpui::Div, families: Vec<&Family>| {
            let many = families.len() > 1;
            column().child(head).child(kit::text_input(&self.sample, cx))
                .child(ScrollArea::new("specimen", v_flex().gap(space::LG).pb(space::LG).children(families.into_iter().map(|f| {
                    v_flex().gap(space::LG).when(many, |d| d.child(section_label(f.name.clone(), cx))).child(self.specimen(f, cx))
                }))))
        };
        let title = |name: String| typography::TITLE.apply(div()).flex_1().min_w_0().truncate().child(name);
        let main = match (&self.file, at.map(|i| shown[i])) {
            (Some((path, inside)), _) => {
                let have = self.here.get().is_some_and(|h| inside.iter().all(|f| h.all.iter().any(|a| a.name == f.name && f.styles.iter().all(|s| a.styles.contains(s)))));
                sheet(row().child(IconButton::new("back", IconName::ChevronLeft, t!("Voltar às fontes")).on_click(press(cx, Act::Back)))
                    .child(title(inside[0].name.clone()))
                    .when(have, |d| d.child(Badge::new(t!("Já instalada"), Tone::Neutral)))
                    .child(Button::new("install", t!("Instalar")).kind(ButtonKind::Primary).icon(IconName::Plus).disabled(have || self.busy)
                        .on_click(press(cx, Act::Install { path: path.display().to_string() }))), inside.iter().collect())
            }
            (None, Some(family)) => {
                let mine = self.here.get().is_some_and(|h| h.is_mine(family));
                sheet(row().child(title(family.name.clone()))
                    .when(mine, |d| d.child(Button::new("remove", t!("Remover")).kind(ButtonKind::Danger).disabled(self.busy).on_click(press(cx, Act::Remove { name: family.name.clone() })))), vec![family])
            }
            (None, None) => column(),
        };
        div().id("fonts-app").size_full().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.take(files.paths().to_vec(), cx)))
            .child(Split::new("split", t!("Largura da lista"), px(self.side), side, main).on_resize(pick(cx, |w: gpui::Pixels| Act::Side(f32::from(w)))))
    }
}

fn main() {
    suite::run::<Fonts>();
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<super::Fonts>().check)().unwrap();
    }
}
