//! The shared document shell of the Aversum Creative apps (`skendor`, `cromel`, `glifora`, `ondel`, `kadrel`, `plandra`, `tablen`,
//! `ignera`): the chrome around the work, and the document session that makes new, open, save, export, import, undo and unsaved
//! changes behave the same in every editor.
//!
//! | Piece | What it is |
//! |---|---|
//! | [`Header`] | The line under the title bar: what is open and whether it is saved, the subtitle, the project, undo and redo |
//! | [`Shell`] | The window's zones: header, app switcher, toolbar, left rail, canvas, bottom panel, inspector, status bar |
//! | [`toolbar_row`], [`toolbar_gap`], [`wide_row`], [`property_row`] | Rows for the toolbar and for the panels |
//! | [`DocSession`] | No interface in it: the document, its preview during a drag, undo and redo, the file and the unsaved state |
//! | [`Format`] | One way a document is written to a file and read from it, declared once |
//! | [`DocFiles`] | The one field an editor keeps: a [`DocSession`] plus what the file flows need |
//! | [`DocApp`] | Three items an editor declares to get `doc_new`, `doc_open`, `doc_save`, `doc_save_as`, `doc_export`, `doc_import`, `doc_leave`, `doc_dialog` |
//! | [`shortcut`] | The keys every editor answers the same way |
//!
//! # An editor in full
//!
//! `examples/shell_demo.rs` is this, running. A document type is `Clone + PartialEq + Send + 'static`.
//!
//! ```ignore
//! use apps::creative::{DocApp, DocFiles, Format, Header, Shell, Shortcut, shortcut, toolbar_row};
//! use gpui::{App, FocusHandle, InteractiveElement, KeyDownEvent};   // what `suite::prelude` does not bring
//!
//! acts! { New, Open, Save, SaveAs, Export(usize), Import(usize), Undo, Redo, AddWall { .. } }
//!
//! // The first format is the editor's own: what Save writes and what a file must be to keep its path.
//! const FORMATS: &[Format<FloorplanDoc>] = &[
//!     Format::json(m!("Documento"), "plan.json"),
//!     Format::new(m!("Desenho"), "dxf", |doc| Ok(export_floorplan_dxf(doc).into_bytes()), |bytes| Ok(import_dxf(std::str::from_utf8(bytes)?)?)),
//!     Format::export(m!("Imagem"), "svg", |doc| Ok(plan_svg(doc).into_bytes())),
//! ];
//!
//! struct Plandra { doc: DocFiles<FloorplanDoc>, focus: FocusHandle, selection: Selection }
//!
//! impl DocApp for Plandra {
//!     type Doc = FloorplanDoc;
//!     const APP: AppId = AppId::Plandra;
//!     const FORMATS: &'static [Format<FloorplanDoc>] = FORMATS;
//!     fn doc_files(&mut self) -> &mut DocFiles<FloorplanDoc> { &mut self.doc }
//!     // Optional. Another document took the place of the open one: nothing that pointed into the old one holds.
//!     fn doc_replaced(&mut self, _: &mut Window, _: &mut Context<Self>) { self.selection.clear(); }
//! }
//!
//! impl Part for Plandra {
//!     type Act = Act;
//!     // Not one of these is a command: programs do not see them, and commands.txt stays as it is.
//!     const INFO: Info = Info::app("plandra", "Plandra CAD", IconName::Ruler, Group::Apps, 1160., 740.)
//!         .moves(&["new", "open", "save", "save-as", "export", "import", "undo", "redo"]).built();
//!
//!     fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
//!         let focus = cx.focus_handle();
//!         focus.focus(window, cx);     // without the keyboard on the part, no shortcut reaches it
//!         Self { doc: DocFiles::new(FloorplanDoc::default()), focus, selection: Selection::default() }
//!     }
//!     fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) { self.doc_begin(args, window, cx) }
//!     fn title(&self, _: &App) -> SharedString { self.doc.title(Self::INFO.title()) }
//!     fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool { self.doc_leave(window, cx) }
//!
//!     fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
//!         match act {
//!             Act::New => self.doc_new(FloorplanDoc::default(), window, cx),
//!             Act::Open => self.doc_open(window, cx),
//!             Act::Save => self.doc_save(window, cx),
//!             Act::SaveAs => self.doc_save_as(window, cx),
//!             Act::Export(format) => self.doc_export(format, window, cx),
//!             Act::Import(format) => self.doc_import(format, window, cx),
//!             Act::Undo => drop(self.doc.undo()),
//!             Act::Redo => drop(self.doc.redo()),
//!             // One step back per edit, and none when the closure changed nothing or failed.
//!             Act::AddWall { a, b } => drop(self.doc.try_edit(t!("Nova parede"), |doc| plan::add_wall(doc, a, b)).map_err(|e| Refusal::Failed(e.to_string()))?),
//!         }
//!         done()
//!     }
//! }
//!
//! // A drag: the canvas paints `self.doc.doc()`, which is the preview while there is one.
//! fn drag(&mut self, by: Vec2) { self.doc.preview(|doc| plan::move_wall(doc, &self.held, by)); }   // from the document as it was at the press
//! fn release(&mut self) { self.doc.commit(t!("Editar")); }                                         // one step back, or none if it did not move
//! fn escape(&mut self) { self.doc.cancel(); }
//!
//! fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
//!     let act = match shortcut(&e.keystroke) {
//!         Some(Shortcut::Undo) => Act::Undo,
//!         Some(Shortcut::Save) => Act::Save,
//!         // ... the rest of the table below
//!         _ => return,
//!     };
//!     cx.stop_propagation();
//!     self.send(act, window, cx);
//! }
//!
//! fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
//!     let header = Header::new(AppId::Plandra).files(&self.doc).on_undo(press(cx, Act::Undo)).on_redo(press(cx, Act::Redo)).render(cx);
//!     let tools = toolbar_row().child(IconButton::new("save", IconName::Save, t!("Salvar")).on_click(press(cx, Act::Save)));
//!     let shell = Shell::new(AppId::Plandra).header(header).toolbar(tools).left(layers).canvas(canvas).inspector(properties)
//!         .status(format!("{}: {walls}", t!("Paredes"))).readout(format!("{x:.2} m, {y:.2} m")).readout(format!("{zoom:.0}%"))
//!         .dialog(self.doc_dialog(cx)).render(cx);
//!     div().id("plandra").size_full().track_focus(&self.focus).on_key_down(cx.listener(Self::key)).child(shell)
//! }
//! ```
//!
//! # What the session does for the editor
//!
//! * Every file is read and written on a background executor; the part hears of a failure through `Note::Refused` and of a save or an
//!   export through `Note::Done`, which the window shows as toasts. A file that cannot be read leaves the open document as it is.
//! * A file is written whole beside the old one and then takes its place, so a crash leaves the old text or the new one.
//! * New, open, import and closing the window ask first when there are unsaved changes: save, discard, or keep editing. Draw the
//!   question with [`Shell::dialog`] and [`DocApp::doc_dialog`].
//! * A save that ends after more edits marks as saved what was written, not what is on screen.
//! * With a creative project active ([`open_active_project`]) the save and export pickers start in the project's folder for that kind
//!   of document, and a document saved inside the project is registered in `studio.json`, as [`save_project_doc`] does. The open
//!   picker starts where Windows last was: this GPUI gives it no folder to start in.
//! * The pickers show every file: this GPUI gives them no filter. The format is found by the end of the file's name, and a name
//!   that ends like no format is read as the editor's own.
//!
//! # Shortcuts
//!
//! The suite binds keys by hand: the part puts `on_key_down` on its root, which must hold the keyboard (`track_focus`, and
//! `focus.focus(window, cx)` in `new` and when the canvas is pressed), turns the key into one of its actions and gives it to `self.send`.
//! An action that is in neither `Info::commands` nor `Info::moves` is refused, so declare the ones below in `moves`. [`shortcut`] reads
//! the key, so that every editor has the same table:
//!
//! | Key | [`Shortcut`] | | Key | [`Shortcut`] |
//! |---|---|---|---|---|
//! | Ctrl+Z | `Undo` | | Ctrl+N | `New` |
//! | Ctrl+Y, Ctrl+Shift+Z | `Redo` | | Ctrl+O | `Open` |
//! | Ctrl+S | `Save` | | Ctrl+Shift+S | `SaveAs` |
//! | Delete, Backspace | `Delete` | | Ctrl+A | `SelectAll` |
//! | Escape | `Escape`: give up the gesture, else the selection | | Ctrl+D | `Duplicate` |
//! | Ctrl+X, Ctrl+C, Ctrl+V | `Cut`, `Copy`, `Paste` | | Ctrl+0 | `ZoomFit` |
//! | Ctrl++, Ctrl+= | `ZoomIn` | | Ctrl+- | `ZoomOut` |
//! | Ctrl+1 | `ZoomActual` | | | |
//!
//! While a text field has the keyboard it takes its own keys first (Ctrl+Z, Ctrl+A, Ctrl+C, Delete and the like), so the part only sees
//! them when the canvas has it. Letters alone, for tools, are the editor's: do not answer them while a field is in focus. The window
//! keeps Ctrl+F, F5 and F11. Ctrl+W closes the document. Ctrl+Alt+S saves a copy,
//! Ctrl+I imports, Ctrl+E exports, and Ctrl+Shift+T reopens the last closed document.
//!
//! # Ids the shell uses
//!
//! `undo`, `redo`, `doc-name`, `status`, `status-1`.., `readout-0`.., `sat-<n>`, and the questions `doc-unsaved` and `doc-replace` with
//! their buttons (`doc-unsaved-always` saves, `-confirm` discards, `-cancel` stays; `doc-replace-confirm`, `-cancel`): do not give
//! them to other controls of the window. Programs that drive the window, such as `scripts/try-app.ps1`, find these by the same names
//! and read the texts (`read:doc-name` gives the name, and that it is not saved).
//!
//! The texts of the examples in these docs are ones the suite already has: the test of `crates/lang` reads every `t!` of this file,
//! the ones in comments too.

pub mod recovery;
mod metadata;
pub use metadata::DocumentInfo;
pub mod browser;
pub mod plan_svg;
mod previews;
mod file_menu;
use file_menu::{Page, file_dialog, menu_button, run_shortcut, remember, recents};

use std::{
    ffi::OsString,
    io,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use creative::{Actor, AppId, AssetKind, AssetStatus, DocumentStore, History, StudioProject, brand};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement, Keystroke, PathPromptOptions, Pixels, Role, Stateful,
    StatefulInteractiveElement,
};
use kit::{
    Answer, Dialog, Icon, Palette, ScrollArea, Spinner, status_bar,
    tokens::{icon, radius, typography},
};
use serde::{Serialize, de::DeserializeOwned};
use suite::prelude::*;

/// Settings key used with `suite::kept` / `suite::keep` so every satellite
/// app automatically points to the same active `studio.json` project root.
pub const ACTIVE_PROJECT_KEY: &str = "aversum-creative-project";

/// Load the shared active project directory, if one was selected. Reads a file: call it off the interface thread.
pub fn active_project_dir() -> Option<PathBuf> {
    let raw: String = suite::kept(ACTIVE_PROJECT_KEY);
    let trimmed = raw.trim();
    if trimmed.is_empty() { None } else { Some(PathBuf::from(trimmed)) }
}

/// Persist the shared active project directory across all creative apps.
pub fn set_active_project_dir(path: &Path) {
    suite::keep(ACTIVE_PROJECT_KEY, &path.to_string_lossy().to_string());
}

/// Try opening the shared active `studio.json` project on disk. Reads files: call it off the interface thread.
pub fn open_active_project() -> Option<StudioProject> {
    let dir = active_project_dir()?;
    StudioProject::open(dir).ok()
}

/// Save a creative document inside `<project>/<rel_path>` and register it in `studio.json`.
pub fn save_project_doc<T: Serialize>(
    project: &mut StudioProject,
    asset_id: &str,
    name: &str,
    kind: AssetKind,
    rel_path: &str,
    doc: &T,
) -> Result<(), String> {
    let full = project.root.join(rel_path);
    DocumentStore::save_json(&full, doc).map_err(|e| e.to_string())?;
    project
        .register_asset(asset_id, name, kind, rel_path, Vec::new())
        .map_err(|e| e.to_string())?;
    project.save().map_err(|e| e.to_string())
}

/// Load a typed creative document from `<project>/<rel_path>`.
pub fn load_project_doc<T: DeserializeOwned>(project: &StudioProject, rel_path: &str) -> Option<T> {
    DocumentStore::load_json(&project.root.join(rel_path))
}

/// Normalize a value inside `[min, max]` to `0.0..=1.0` for `kit::Slider`.
pub fn norm01(value: f32, min: f32, max: f32) -> f32 {
    if (max - min).abs() <= 1e-6 {
        0.0
    } else {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    }
}

/// Map a normalized `kit::Slider` value (`0.0..=1.0`) back to `[min, max]`.
pub fn denorm01(t: f32, min: f32, max: f32) -> f32 {
    min + t.clamp(0.0, 1.0) * (max - min)
}

/// Resolve the [`IconName`] matching `creative::AppId::icon_slug()`.
pub const fn app_icon(app: AppId) -> IconName {
    match app {
        AppId::Skendor => IconName::Layers,
        AppId::Cromel => IconName::Palette,
        AppId::Glifora => IconName::PenTool,
        AppId::Ondel => IconName::Music,
        AppId::Kadrel => IconName::Film,
        AppId::Plandra => IconName::Ruler,
        AppId::Tablen => IconName::BookOpen,
        AppId::Ignera => IconName::Sparkles,
    }
}

/// What an app is for, in the user's language. The headless crate holds the same words as a constant, which no language file reaches.
pub fn subtitle(app: AppId) -> &'static str {
    match app {
        AppId::Skendor => t!("Cena 3D, mundo, câmera e orquestração"),
        AppId::Cromel => t!("Foto, pintura, texturas PBR e cor"),
        AppId::Glifora => t!("Vetor, UI/HUD, ícones e tipografia"),
        AppId::Ondel => t!("DAW, SFX, mixagem e trilha sonora"),
        AppId::Kadrel => t!("Vídeo, cutscenes, VFX e legendas"),
        AppId::Plandra => t!("Plantas 2D, interiores e blockout"),
        AppId::Tablen => t!("Planilhas, balanceamento e narrativa"),
        AppId::Ignera => t!("IA generativa, moodboards e aprovações"),
    }
}

/// Resolve a design token without slicing through a multibyte character.
pub fn accent_color(hex: &str) -> Hsla {
    let raw = hex.strip_prefix('#').unwrap_or(hex);
    let value = (raw.len() == 6 && raw.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(raw, 16).ok()).flatten().unwrap_or(0x22d3ee);
    gpui::rgb(value).into()
}

/// Human-readable badge for a `studio.json` asset lineage state.
pub fn status_badge(status: AssetStatus) -> Badge {
    match status {
        AssetStatus::Clean => Badge::new(t!("Sincronizado"), Tone::Success),
        AssetStatus::Dirty => Badge::new(t!("Alterado"), Tone::Warning),
        AssetStatus::Uncompiled => Badge::new(t!("Não compilado"), Tone::Neutral),
        AssetStatus::MissingSource => Badge::new(t!("Ausente"), Tone::Danger),
        AssetStatus::PendingApproval => Badge::new(t!("Aguardando"), Tone::Warning),
    }
}

/// Compact read-only key/value inspector row. A value too long for the row goes on to more lines.
pub fn property_row(id: impl Into<ElementId>, label: impl Into<SharedString>, value: impl Into<SharedString>, cx: &App) -> AnyElement {
    let p = Palette::get(cx);
    h_flex()
        .id(id.into())
        .w_full()
        .items_start()
        .justify_between()
        .gap(space::SM)
        .px(space::XS)
        .py(space::XXS)
        .child(typography::CAPTION.apply(div()).flex_shrink_0().text_color(p.text_muted).child(label.into()))
        .child(typography::CAPTION.apply(div()).min_w_0().text_right().text_color(p.text).child(value.into()))
        .into_any_element()
}

/// Launch a sibling creative app binary if installed beside the running app. Looks at the disk: call it off the interface thread.
pub fn launch_satellite(app: AppId) {
    let built = format!("{}.exe", app.id());
    let installed = format!("{}.exe", app.short_name());
    if let Some(exe) = crate::beside(&built, &installed) {
        let _ = crate::start(&mut std::process::Command::new(exe));
    }
}

/// A text that programs can read by `id`, as `scripts/try-app.ps1` does with `read:<id>`. A label is named by its value.
fn label(id: String, text: SharedString) -> Stateful<Div> {
    div().id(SharedString::from(id.clone())).accessibility_id(id).role(Role::Label).aria_value(text.clone()).child(text)
}

/// Compact top strip allowing one-click switching between all 8 Aversum Creative apps. The app that is open is the marked one, and
/// is not a button.
pub fn satellite_strip(active: AppId, cx: &App) -> AnyElement {
    let p = Palette::get(cx);
    let buttons = AppId::ALL.into_iter().map(|app| {
        if app == active {
            let mode = if p.dark { creative::ThemeMode::Dark } else { creative::ThemeMode::Light };
            let accent = app.accent().tokens(mode);
            return typography::CAPTION
                .apply(h_flex())
                .id(("sat", app as usize))
                .accessibility_id(format!("sat-{}", app as usize))
                .role(Role::Label)
                .aria_value(app.short_name())
                .h(px(22.))
                .flex_shrink_0()
                .px(space::SM)
                .gap(space::BADGE_X)
                .rounded(radius::SMALL)
                .bg(accent_color(accent.subtle))
                .border_1()
                .border_color(accent_color(accent.border))
                .text_color(accent_color(accent.text))
                .font_weight(FontWeight::SEMIBOLD)
                .child(Icon::new(app_icon(app)).size(icon::MD))
                .child(app.short_name())
                .into_any_element();
        }
        Button::new(("sat", app as usize), app.short_name())
            .compact()
            .icon(app_icon(app))
            .on_click(move |_, _, cx| cx.background_executor().spawn(async move { launch_satellite(app) }).detach())
            .into_any_element()
    });
    h_flex()
        .w_full()
        .flex_shrink_0()
        .flex_wrap()
        .px(space::SM)
        .py(space::XXS)
        .gap(space::XXS)
        .border_b_1()
        .border_color(p.border)
        .children(buttons)
        .into_any_element()
}

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The line under the title bar: what the user is working on and whether it is saved, what the app is for, the project, and undo
/// and redo.
///
/// ```ignore
/// Header::new(AppId::Glifora).files(&self.doc).on_undo(press(cx, Act::Undo)).on_redo(press(cx, Act::Redo)).render(cx)
/// ```
///
/// Undo and redo are buttons only when they are given something to do. An app without a [`DocFiles`] says the rest itself:
/// [`Header::document`], [`Header::unsaved`], [`Header::history`], [`Header::project`].
pub struct Header {
    app: AppId,
    document: Option<SharedString>,
    unsaved: bool,
    saving: bool,
    project: Option<SharedString>,
    subtitle: Option<SharedString>,
    pending: usize,
    can: (bool, bool),
    undo: Option<Click>,
    redo: Option<Click>,
    trailing: Vec<AnyElement>,
}

impl Header {
    pub fn new(app: AppId) -> Self {
        Self {
            app, document: None, unsaved: false, saving: false, project: None, subtitle: None, pending: 0, can: (false, false), undo: None, redo: None,
            trailing: Vec::new(),
        }
    }

    /// The name of what is open: an empty one reads "Sem título". Without this call the header shows the app's own name.
    pub fn document(mut self, name: impl Into<SharedString>) -> Self {
        self.document = Some(name.into());
        self
    }

    /// The muted words after the name, in place of [`subtitle`]: for what the app is doing now, such as a mode.
    pub fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        self.subtitle = Some(text.into());
        self
    }

    /// The document has changes that are in no file.
    pub fn unsaved(mut self, unsaved: bool) -> Self {
        self.unsaved = unsaved;
        self
    }

    /// Whether there is something to take back and to do again.
    pub fn history(mut self, can_undo: bool, can_redo: bool) -> Self {
        self.can = (can_undo, can_redo);
        self
    }

    /// The document's name, its unsaved state and what undo and redo can do, from a session.
    pub fn session<T: Clone + PartialEq>(self, session: &DocSession<T>) -> Self {
        self.document(session.name()).unsaved(session.dirty()).history(session.can_undo(), session.can_redo())
    }

    /// Everything [`Header::session`] says, and the project and the save in progress as well.
    pub fn files<T: Clone + PartialEq>(mut self, files: &DocFiles<T>) -> Self {
        (self.saving, self.project) = (files.saving(), files.project());
        self.session(&files.session)
    }

    /// The name of the open creative project. `None` reads "Sem projeto".
    pub fn project(mut self, name: Option<impl Into<SharedString>>) -> Self {
        self.project = name.map(Into::into);
        self
    }

    /// How many things of the project wait for something, such as assets to compile. Shown only above zero.
    pub fn pending(mut self, count: usize) -> Self {
        self.pending = count;
        self
    }

    pub fn on_undo(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.undo = Some(Box::new(click));
        self
    }

    pub fn on_redo(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.redo = Some(Box::new(click));
        self
    }

    /// Something more at the end of the line.
    pub fn child(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }

    pub fn render(self, cx: &App) -> AnyElement {
        let p = Palette::get(cx);
        let name: SharedString = match self.document {
            Some(name) if !name.trim().is_empty() => name,
            Some(_) => t!("Sem título").into(),
            None => brand::spec(self.app).title.into(),
        };
        let said: SharedString = if self.unsaved { tf!("{name}, não salvo").into() } else { name.clone() };
        let count = self.pending;
        let (can_undo, can_redo) = self.can;
        h_flex()
            .w_full()
            .flex_shrink_0()
            .min_h(px(44.))
            .px(space::MD)
            .gap(space::MD)
            .border_b_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(space::SM)
                    .child(Icon::new(app_icon(self.app)).size(icon::MD).text_color(p.text_muted))
                    .child(
                        typography::LABEL
                            .apply(div())
                            .id("doc-name")
                            .accessibility_id("doc-name")
                            .role(Role::Label)
                            .aria_value(said)
                            .flex_shrink_0()
                            .max_w(gpui::relative(0.6))
                            .truncate()
                            .text_color(p.text)
                            .child(name),
                    )
                    .when(self.unsaved, |d| d.child(Badge::new(t!("Não salvo"), Tone::Warning)))
                    .when(self.saving, |d| d.child(Spinner::new(t!("Salvando"))))
                    .child(typography::CAPTION.apply(div()).min_w_0().truncate().text_color(p.text_muted).child(self.subtitle.unwrap_or_else(|| subtitle(self.app).into()))),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(space::XS)
                    .child(Badge::new(self.project.unwrap_or_else(|| t!("Sem projeto").into()), Tone::Neutral))
                    .when(count > 0, |d| d.child(Badge::new(tf!("{count} pendentes"), Tone::Warning)))
                    .children(self.undo.map(|click| IconButton::new("undo", IconName::Undo2, t!("Desfazer")).disabled(!can_undo).on_click(click)))
                    .children(self.redo.map(|click| IconButton::new("redo", IconName::Redo2, t!("Refazer")).disabled(!can_redo).on_click(click)))
                    .children(self.trailing),
            )
            .into_any_element()
    }
}

/// The header as the apps that keep no [`DocFiles`] asked for it: the project by its label and how much of it is pending. It has no
/// undo and redo, which need something to call: see [`Header`].
pub fn creative_header(app: AppId, project_label: &str, dirty_count: usize, can_undo: bool, can_redo: bool, cx: &App) -> AnyElement {
    Header::new(app).project(Some(project_label.to_owned())).pending(dirty_count).history(can_undo, can_redo).render(cx)
}

/// A row of tools and actions for [`Shell::toolbar`]. It goes on to a second line where the window is too narrow for one.
pub fn toolbar_row() -> Div {
    h_flex().w_full().min_h(px(44.)).flex_wrap().px(space::SM).py(space::XXS).gap(space::XS)
}

/// A row of a panel for a control that cannot get narrower than it is, such as a `Segmented` of four choices: where the panel is too
/// narrow for it, the row scrolls sideways, with the wheel too, and the control is not cut.
pub fn wide_row(id: impl Into<ElementId>, control: impl IntoElement) -> Stateful<Div> {
    div().id(id.into()).w_full().flex().overflow_x_scroll().child(div().flex_shrink_0().child(control))
}

/// A hairline between two groups of a [`toolbar_row`].
pub fn toolbar_gap(cx: &App) -> Div {
    div().w(px(1.)).h(px(20.)).mx(space::XS).flex_shrink_0().bg(Palette::get(cx).border)
}

/// The zones of a creative app's window, from top to bottom: header, app switcher, toolbar, then left rail, canvas over the bottom
/// panel and inspector side by side, then the status bar. Only what is given is drawn.
///
/// ```ignore
/// Shell::new(AppId::Tablen).header(header).toolbar(tools).left(sheets).canvas(grid).bottom(issues).inspector(cell)
///     .status(tf!("{} linhas", rows)).readout("B4").readout("100%").dialog(self.doc_dialog(cx)).render(cx)
/// ```
///
/// The rail, the inspector and the bottom panel scroll when their content is taller than they are, and text in them goes on to more
/// lines. A control that cannot get narrower than it is goes in a [`wide_row`], which scrolls sideways where the panel is too narrow
/// for it; content that says how wide it must be (`min_w`) makes the whole panel scroll sideways. The sizes are for the usual text size
/// and grow with the user's.
pub struct Shell {
    app: Option<AppId>,
    satellites: bool,
    header: Option<AnyElement>,
    toolbar: Option<AnyElement>,
    left: Option<AnyElement>,
    left_width: Pixels,
    canvas: Option<AnyElement>,
    bottom: Option<AnyElement>,
    bottom_height: Pixels,
    inspector: Option<AnyElement>,
    inspector_width: Pixels,
    status: Vec<SharedString>,
    readouts: Vec<SharedString>,
    over: Vec<AnyElement>,
}

impl Shell {
    pub const LEFT_WIDTH: Pixels = px(250.);
    pub const INSPECTOR_WIDTH: Pixels = px(320.);
    pub const BOTTOM_HEIGHT: Pixels = px(200.);

    pub fn new(app: AppId) -> Self {
        Self { app: Some(app), ..Self::bare() }
    }

    fn bare() -> Self {
        Self {
            app: None, satellites: true, header: None, toolbar: None, left: None, left_width: Self::LEFT_WIDTH, canvas: None, bottom: None,
            bottom_height: Self::BOTTOM_HEIGHT, inspector: None, inspector_width: Self::INSPECTOR_WIDTH, status: Vec::new(), readouts: Vec::new(), over: Vec::new(),
        }
    }

    /// Usually a [`Header`].
    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    /// Whether the strip that goes to the other creative apps is drawn. It is, unless this says otherwise.
    pub fn satellites(mut self, shown: bool) -> Self {
        self.satellites = shown;
        self
    }

    /// Tools and actions, under the header: a [`toolbar_row`], or anything else.
    pub fn toolbar(mut self, toolbar: impl IntoElement) -> Self {
        self.toolbar = Some(toolbar.into_any_element());
        self
    }

    pub fn left(mut self, rail: impl IntoElement) -> Self {
        self.left = Some(rail.into_any_element());
        self
    }

    /// [`Shell::LEFT_WIDTH`] unless this says otherwise.
    pub fn left_width(mut self, width: Pixels) -> Self {
        self.left_width = width;
        self
    }

    /// What the window is about. It gets all the room the other zones leave, and is clipped to it.
    pub fn canvas(mut self, canvas: impl IntoElement) -> Self {
        self.canvas = Some(canvas.into_any_element());
        self
    }

    /// A panel under the canvas, between the rail and the inspector.
    pub fn bottom(mut self, panel: impl IntoElement) -> Self {
        self.bottom = Some(panel.into_any_element());
        self
    }

    /// [`Shell::BOTTOM_HEIGHT`] unless this says otherwise.
    pub fn bottom_height(mut self, height: Pixels) -> Self {
        self.bottom_height = height;
        self
    }

    pub fn inspector(mut self, inspector: impl IntoElement) -> Self {
        self.inspector = Some(inspector.into_any_element());
        self
    }

    /// [`Shell::INSPECTOR_WIDTH`] unless this says otherwise.
    pub fn inspector_width(mut self, width: Pixels) -> Self {
        self.inspector_width = width;
        self
    }

    /// A text at the start of the status bar. Each call adds one; the first gives way to the others when there is no room, and an
    /// empty one is not drawn.
    pub fn status(mut self, text: impl Into<SharedString>) -> Self {
        self.status.push(text.into());
        self
    }

    /// A short value at the end of the status bar, such as the pointer's place or the zoom. Each call adds one, in order.
    pub fn readout(mut self, text: impl Into<SharedString>) -> Self {
        self.readouts.push(text.into());
        self
    }

    /// A question over the window, when there is one: [`DocApp::doc_dialog`], or a `Dialog` of the app.
    pub fn dialog(mut self, dialog: Option<impl IntoElement>) -> Self {
        self.over.extend(dialog.map(IntoElement::into_any_element));
        self
    }

    pub fn render(self, cx: &App) -> AnyElement {
        let p = Palette::get(cx);
        let scale = kit::style::current().text_scale();
        let id = ElementId::from(self.app.map_or("shell", AppId::id));
        let scrolls = |name: &'static str, content: AnyElement| ScrollArea::new((id.clone(), name), content).both();
        let left = self.left.map(|rail| div().w(self.left_width * scale).flex_shrink_0().border_r_1().border_color(p.border).child(scrolls("left-rail", v_flex().w_full().children(self.app.map(browser::BrowserHost)).child(div().flex_shrink_0().w_full().child(rail)).into_any_element())));
        let inspector =
            self.inspector.map(|i| div().w(self.inspector_width * scale).flex_shrink_0().border_l_1().border_color(p.border).child(scrolls("inspector", i)));
        let bottom = self.bottom.map(|b| div().w_full().h(self.bottom_height * scale).flex_shrink_0().border_t_1().border_color(p.border).child(scrolls("bottom", b)));
        let middle = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(div().relative().w_full().flex_1().min_h_0().overflow_hidden().children(self.canvas))
            .children(bottom);
        let status = (!self.status.is_empty() || !self.readouts.is_empty()).then(|| {
            // An empty one takes no room and keeps its number, so that the others are found by the same ids.
            let texts = self.status.into_iter().enumerate().filter(|(_, text)| !text.is_empty()).map(|(i, text)| {
                let text = label(if i == 0 { "status".into() } else { format!("status-{i}") }, text).truncate();
                if i == 0 { text.min_w_0() } else { text.flex_shrink_0() }
            });
            let readouts =
                self.readouts.into_iter().enumerate().filter(|(_, text)| !text.is_empty()).map(|(i, text)| label(format!("readout-{i}"), text).flex_shrink_0().whitespace_nowrap());
            status_bar(cx).children(texts).child(div().flex_1()).children(readouts)
        });
        v_flex()
            .size_full()
            .min_h_0()
            .children(self.header)
            .children(self.app.filter(|_| self.satellites).map(|app| satellite_strip(app, cx)))
            .children(self.toolbar.map(|t| div().w_full().flex_shrink_0().border_b_1().border_color(p.border).child(t)))
            .child(h_flex().flex_1().min_h_0().items_stretch().children(left).child(middle).children(inspector))
            .children(status)
            .children(self.over)
            .into_any_element()
    }
}

/// Standard 3-zone creative studio shell: left rail, main canvas, right inspector.
pub fn workspace_shell(header: AnyElement, left_rail: AnyElement, canvas: AnyElement, inspector: AnyElement, cx: &App) -> AnyElement {
    Shell::bare().header(header).left(left_rail).canvas(canvas).inspector(inspector).render(cx)
}

/// Full 4-zone creative studio shell with satellite switcher strip and status bar. [`Shell`] has the widths, a toolbar, a bottom
/// panel and readouts as well.
pub fn workspace_shell_full(
    app: AppId,
    header: AnyElement,
    left_rail: AnyElement,
    canvas: AnyElement,
    inspector: AnyElement,
    status_text: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    Shell::new(app).header(header).left(left_rail).canvas(canvas).inspector(inspector).status(status_text).render(cx)
}

/// What a key means in every creative editor. The table is in the module's docs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    New,
    Open,
    Save,
    SaveAs,
    SaveCopy,
    Import,
    Export,
    Close,
    Reopen,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    SelectAll,
    /// Give up the gesture in hand, else the selection.
    Escape,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    /// One to one.
    ZoomActual,
}

/// The shared meaning of a keystroke when the editor receives it.
pub fn shortcut(key: &Keystroke) -> Option<Shortcut> {
    let m = key.modifiers;
    if m.alt && m.control && !m.platform && !m.shift && key.key == "s" {
        return Some(Shortcut::SaveCopy);
    }
    if m.alt || m.platform {
        return None;
    }
    Some(match (key.key.as_str(), m.control, m.shift) {
        ("z", true, false) => Shortcut::Undo,
        ("y", true, false) | ("z", true, true) => Shortcut::Redo,
        ("s", true, false) => Shortcut::Save,
        ("s", true, true) => Shortcut::SaveAs,
        ("w", true, false) => Shortcut::Close,
        ("i", true, false) => Shortcut::Import,
        ("e", true, false) => Shortcut::Export,
        ("t", true, true) => Shortcut::Reopen,
        ("o", true, false) => Shortcut::Open,
        ("n", true, false) => Shortcut::New,
        ("x", true, false) => Shortcut::Cut,
        ("c", true, false) => Shortcut::Copy,
        ("v", true, false) => Shortcut::Paste,
        ("d", true, false) => Shortcut::Duplicate,
        ("a", true, false) => Shortcut::SelectAll,
        ("+" | "=", true, _) => Shortcut::ZoomIn,
        ("-", true, false) => Shortcut::ZoomOut,
        ("0", true, false) => Shortcut::ZoomFit,
        ("1", true, false) => Shortcut::ZoomActual,
        ("delete" | "backspace", false, false) => Shortcut::Delete,
        ("escape", false, false) => Shortcut::Escape,
        _ => return None,
    })
}

/// A document being edited, with no interface in it: what is committed, what a drag shows meanwhile, the steps back and forth, the
/// file it is kept in and whether that file has all of it.
///
/// The canvas paints [`DocSession::doc`]. A change is [`DocSession::edit`] (one step back), or during a drag
/// [`DocSession::preview`] on every move and [`DocSession::commit`] at the release (one step back for the whole drag).
/// A new edit, undo, redo and a new document all end a preview that was left open, without keeping it.
#[derive(Clone, Debug)]
pub struct DocSession<T: Clone + PartialEq> {
    history: History<T>,
    preview: Option<T>,
    path: Option<PathBuf>,
    /// For a document without a file: the name it came with, such as the file it was imported from.
    name: Option<String>,
}

impl<T: Clone + PartialEq> DocSession<T> {
    /// How many steps can be taken back, unless [`DocSession::with_depth`] says otherwise.
    pub const DEPTH: usize = 200;

    /// A document that is in no file yet and has nothing to save.
    pub fn new(doc: T) -> Self {
        Self::with_depth(doc, Self::DEPTH)
    }

    /// Each step keeps a copy of the document: fewer of them for documents that are large.
    pub fn with_depth(doc: T, steps: usize) -> Self {
        Self { history: History::new(doc, steps.saturating_add(1)), preview: None, path: None, name: None }
    }

    /// The document to show: as the drag in hand would leave it, else as it is.
    pub fn doc(&self) -> &T {
        self.preview.as_ref().unwrap_or_else(|| self.history.current())
    }

    /// The document without the drag in hand: what a save writes.
    pub fn committed(&self) -> &T {
        self.history.current()
    }

    /// Changes the document, as one step that can be taken back. A closure that leaves it as it was makes no step. `label` names the
    /// step for the user, in their language. Gives back what the closure gives.
    pub fn edit<R>(&mut self, label: impl Into<String>, change: impl FnOnce(&mut T) -> R) -> R {
        self.preview = None;
        let mut next = self.history.current().clone();
        let out = change(&mut next);
        self.history.push(label, Actor::Human, next);
        out
    }

    /// [`DocSession::edit`] for a change that can fail: on `Err` the document stays as it was, whatever the closure did before failing.
    pub fn try_edit<R, E>(&mut self, label: impl Into<String>, change: impl FnOnce(&mut T) -> Result<R, E>) -> Result<R, E> {
        let mut next = self.history.current().clone();
        let out = change(&mut next)?;
        self.preview = None;
        self.history.push(label, Actor::Human, next);
        Ok(out)
    }

    /// Shows the document as `change` makes it, without a step: for every move of a drag. It starts each time from the document as
    /// it was before the drag, so give it the whole movement since the press, not the last bit of it.
    pub fn preview(&mut self, change: impl FnOnce(&mut T)) {
        let mut next = self.history.current().clone();
        change(&mut next);
        self.preview = Some(next);
    }

    /// [`DocSession::preview`] that goes on from what the preview shows, for a gesture that is told in small steps.
    pub fn preview_more(&mut self, change: impl FnOnce(&mut T)) {
        let mut next = self.preview.take().unwrap_or_else(|| self.history.current().clone());
        change(&mut next);
        self.preview = Some(next);
    }

    pub fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    /// The drag ended: what the preview shows becomes the document, as one step. False when there was no preview or it changed nothing.
    pub fn commit(&mut self, label: impl Into<String>) -> bool {
        self.preview.take().is_some_and(|doc| self.history.push(label, Actor::Human, doc))
    }

    /// The drag was given up: the document is shown as it is. False when there was no preview.
    pub fn cancel(&mut self) -> bool {
        self.preview.take().is_some()
    }

    /// False when there was nothing to take back.
    pub fn undo(&mut self) -> bool {
        self.preview = None;
        self.history.undo().is_some()
    }

    /// False when there was nothing to do again.
    pub fn redo(&mut self) -> bool {
        self.preview = None;
        self.history.redo().is_some()
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// The label of the step that undo would take back.
    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo_label()
    }

    /// The label of the step that redo would do again.
    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo_label()
    }

    /// The steps, for a list of them.
    pub fn history_mut(&mut self) -> &mut History<T> {
        self.preview = None;
        &mut self.history
    }

    pub fn history(&self) -> &History<T> {
        &self.history
    }

    /// Whether the document has changes that are in no file. A preview is not one.
    pub fn dirty(&self) -> bool {
        self.history.is_dirty()
    }

    /// What is committed now, for a save that ends later: give it to [`DocSession::saved_at`].
    pub fn stamp(&self) -> u64 {
        self.history.stamp()
    }

    /// The document as it is now is in its file.
    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
    }

    /// The document as it was at `stamp` was written to `path`, which is its file from now on. False, and nothing changes, when
    /// another document took its place in the meantime.
    pub fn saved_at(&mut self, path: PathBuf, stamp: u64) -> bool {
        let same = self.history.holds(stamp);
        if same {
            self.history.mark_saved_at(stamp);
            (self.path, self.name) = (Some(path), None);
        }
        same
    }

    /// Another document takes the place of this one, as on new and open: nothing is left to take back, and it counts as saved.
    /// `path` is the file it was read from.
    pub fn replace(&mut self, doc: T, path: Option<PathBuf>) {
        self.history.reset(doc);
        (self.preview, self.path, self.name) = (None, path, None);
    }

    /// [`DocSession::replace`] for a document that is in no file of ours, as after an import: it has no file and counts as unsaved.
    /// `name` is what to call it until it is saved.
    pub fn replace_unsaved(&mut self, doc: T, name: Option<String>) {
        self.replace(doc, None);
        self.history.mark_unsaved();
        self.name = name.filter(|n| !n.trim().is_empty());
    }

    /// The file the document is kept in.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The file a save will write, for a document that is in none yet.
    pub fn set_path(&mut self, path: PathBuf) {
        (self.path, self.name) = (Some(path), None);
    }

    /// The name of its file, with the extension.
    pub fn file_name(&self) -> Option<String> {
        self.path.as_deref().map(crate::name_of)
    }

    /// What to call the document in the header: its file, else the name it came with, else "Sem título".
    pub fn name(&self) -> String {
        self.file_name().or_else(|| self.name.clone()).unwrap_or_else(|| t!("Sem título").into())
    }

    /// For [`Part::title`], as the taskbar and Alt+Tab show it: the file, or the app's name while there is none, and that it is not
    /// saved.
    pub fn title(&self, app: &str) -> SharedString {
        let name = self.file_name().unwrap_or_else(|| app.to_owned());
        if self.dirty() { tf!("{name}, não salvo").into() } else { name.into() }
    }
}

/// One way a document is written to a file and read from it. An editor lists the ones it knows in [`DocApp::FORMATS`], its own first.
///
/// `encode` and `decode` are plain functions (a closure that captures nothing is one). They run off the interface thread.
pub struct Format<T> {
    /// What the user calls it, marked with `m!`: [`Format::label`] says it in their language.
    pub name: &'static str,
    /// The end of its files' names, in lower case and without the first dot. It may have two parts, as `plan.json`.
    pub extension: &'static str,
    /// Missing for a format that is only read.
    pub encode: Option<fn(&T) -> anyhow::Result<Vec<u8>>>,
    /// Missing for a format that is only written.
    pub decode: Option<fn(&[u8]) -> anyhow::Result<T>>,
}

impl<T> Format<T> {
    pub const fn new(name: &'static str, extension: &'static str, encode: fn(&T) -> anyhow::Result<Vec<u8>>, decode: fn(&[u8]) -> anyhow::Result<T>) -> Self {
        Self { name, extension, encode: Some(encode), decode: Some(decode) }
    }

    /// A format that is only written.
    pub const fn export(name: &'static str, extension: &'static str, encode: fn(&T) -> anyhow::Result<Vec<u8>>) -> Self {
        Self { name, extension, encode: Some(encode), decode: None }
    }

    /// A format that is only read.
    pub const fn import(name: &'static str, extension: &'static str, decode: fn(&[u8]) -> anyhow::Result<T>) -> Self {
        Self { name, extension, encode: None, decode: Some(decode) }
    }

    /// Its name in the user's language, for a menu or a button.
    pub fn label(&self) -> &'static str {
        lang::say(self.name)
    }
}

impl<T: Serialize + DeserializeOwned> Format<T> {
    /// The document as indented JSON, the way the creative apps keep theirs.
    pub const fn json(name: &'static str, extension: &'static str) -> Self {
        Self::new(name, extension, to_json::<T>, from_json::<T>)
    }
}

fn to_json<T: Serialize>(doc: &T) -> anyhow::Result<Vec<u8>> {
    Ok(serde_json::to_vec_pretty(doc)?)
}

fn from_json<T: DeserializeOwned>(bytes: &[u8]) -> anyhow::Result<T> {
    Ok(serde_json::from_slice(bytes)?)
}

/// Whether a file's name ends with `.extension`, in any case.
fn ends_with(path: &Path, extension: &str) -> bool {
    let name = crate::name_of(path).to_lowercase();
    name.len() > extension.len() + 1 && name.ends_with(&extension.to_lowercase()) && name.as_bytes()[name.len() - extension.len() - 1] == b'.'
}

/// The format a file is in, by the end of its name: of two that fit, the longer one.
fn format_of<T>(formats: &[Format<T>], path: &Path) -> Option<usize> {
    (0..formats.len()).filter(|&i| ends_with(path, formats[i].extension)).max_by_key(|&i| formats[i].extension.len())
}

/// A file's name without the extension of the format it is in, or without what follows its last dot.
fn stem_of<T>(formats: &[Format<T>], path: &Path) -> String {
    let name = crate::name_of(path);
    match format_of(formats, path) {
        Some(i) => name[..name.len() - formats[i].extension.len() - 1].to_owned(),
        None => path.file_stem().map_or(name.clone(), |s| s.to_string_lossy().into_owned()),
    }
}

/// The path a picker gave, with the format's extension when the name was typed without any. True when it was added: Windows asked
/// about the name as it was typed, and not about the one it has now.
fn named(path: PathBuf, extension: &str) -> (PathBuf, bool) {
    if crate::name_of(&path).contains('.') {
        return (path, false);
    }
    let mut with = path.into_os_string();
    with.push(format!(".{extension}"));
    (with.into(), true)
}

/// Reads a document in the format `format`, or the one its name ends like, or the editor's own. Gives the format it was read in.
#[cfg(test)]
fn read_file<T>(formats: &[Format<T>], path: &Path, format: Option<usize>) -> anyhow::Result<(T, usize)> {
    read_revision(formats, path, format, None).map(|(doc, index, _, _)| (doc, index))
}

fn read_revision<T>(formats: &[Format<T>], path: &Path, format: Option<usize>, app: Option<AppId>) -> anyhow::Result<(T, usize, String, Option<DocumentInfo>)> {
    let index = format.or_else(|| format_of(formats, path)).unwrap_or(0);
    let decode = formats.get(index).and_then(|f| f.decode).with_context(|| t!("Este formato só pode ser exportado."))?;
    let bytes = std::fs::read(path)?;
    let info = app.filter(|_| index == 0).map(|app| DocumentInfo::read(&bytes, app)).transpose()?.flatten();
    Ok((decode(&bytes)?, index, creative::sha2_bytes(&bytes), info))
}

#[cfg(test)]
fn write_file<T>(formats: &[Format<T>], format: usize, doc: &T, path: &Path) -> anyhow::Result<()> {
    publish(formats, format, doc, path, revision(path)?, None).map(drop)
}

fn publish<T>(formats: &[Format<T>], format: usize, doc: &T, path: &Path, expected: Option<String>, info: Option<&DocumentInfo>) -> anyhow::Result<String> {
    let encode = formats.get(format).and_then(|f| f.encode).with_context(|| t!("Este formato só pode ser importado."))?;
    let mut bytes = encode(doc)?;
    if format == 0 {
        if let Some(info) = info && bytes.first() == Some(&b'{') { bytes = info.attach(bytes)?; }
        let decode = formats[0].decode.with_context(|| t!("Este formato só pode ser exportado."))?;
        decode(&bytes)?;
    }
    write_bytes(path, &bytes, expected)?;
    Ok(creative::sha2_bytes(&bytes))
}

fn validate_filename(name: &std::ffi::OsStr) -> anyhow::Result<()> {
    let text = name.to_str().context("invalid filename encoding")?;
    anyhow::ensure!(
        !text.is_empty() && !text.ends_with([' ', '.']) && !text.chars().any(|c| c.is_control()),
        "invalid filename: {text}"
    );
    #[cfg(windows)]
    {
        let stem = text.split('.').next().unwrap_or(text).to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL"
                | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
                | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
        );
        anyhow::ensure!(!reserved, "reserved filename: {text}");
    }
    Ok(())
}

fn revision(path: &Path) -> io::Result<Option<String>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => creative::sha2_file(path).map(Some),
        Ok(_) => Err(io::Error::new(io::ErrorKind::InvalidInput, path.display().to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Serialize cooperating windows through a persistent lock in the suite data
/// directory. Keeping it outside the project avoids indexing our own locks.
pub fn write_bytes(path: &Path, bytes: &[u8], expected: Option<String>) -> anyhow::Result<()> {
    use io::Write;
    let file_name = path.file_name().context("missing document filename")?;
    validate_filename(file_name)?;
    let dir = path.parent().context("missing document directory")?;
    std::fs::create_dir_all(dir)?;
    let locks = crate::data_dir().join("document-locks");
    std::fs::create_dir_all(&locks)?;
    let target = dir.canonicalize()?.join(file_name);
    let key = creative::sha2_bytes(target.to_string_lossy().to_lowercase().as_bytes());
    let mut part = tempfile::Builder::new().prefix(creative::draft::TEMP_PREFIX).tempfile_in(dir)?;
    part.write_all(bytes)?;
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(locks.join(key))?;
    lock.lock()?;
    if revision(path)? != expected {
        anyhow::bail!("{}", t!("O arquivo mudou no disco. Recarregue ou salve como outro arquivo."));
    }
    if expected.is_some() {
        let permissions = std::fs::metadata(path)?.permissions();
        if permissions.readonly() {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        }
        part.as_file().set_permissions(permissions)?;
    }
    part.as_file().sync_all()?;
    if expected.is_some() {
        part.persist(path)?;
    } else {
        part.persist_noclobber(path)?;
    }
    Ok(())
}

/// The kind of asset an app's own documents are in a project.
const fn asset_kind(app: AppId) -> AssetKind {
    match app {
        AppId::Skendor => AssetKind::Scene,
        AppId::Cromel => AssetKind::Material,
        AppId::Glifora => AssetKind::Vector,
        AppId::Ondel => AssetKind::Audio,
        AppId::Kadrel => AssetKind::Motion,
        AppId::Plandra => AssetKind::Floorplan,
        AppId::Tablen => AssetKind::Codex,
        AppId::Ignera => AssetKind::Concept,
    }
}

/// Registers a saved document in the project it lies in, as [`save_project_doc`] does, and keeps what the project already said about
/// that file: its id, name, tags and notes. False, and nothing is written, for a file outside the project.
fn register_in(project: &mut StudioProject, path: &Path, kind: AssetKind) -> anyhow::Result<bool> {
    let (Ok(root), Ok(file)) = (project.root.canonicalize(), path.canonicalize()) else { return Ok(false) };
    let Ok(rel) = file.strip_prefix(&root) else { return Ok(false) };
    let rel = rel.to_string_lossy().replace('\\', "/");
    let old = project.manifest.assets.iter().find(|a| a.source_rel == rel).cloned();
    let (id, name, tags, notes) = match old {
        Some(a) => (a.id, a.name, a.tags, a.notes),
        None => {
            let base = rel.replace(['/', '.', ' '], "-");
            let mut id = base.clone();
            let mut suffix = 1;
            while project.manifest.assets.iter().chain(project.manifest.removed.iter().map(|r| &r.asset))
                .any(|a| a.id.eq_ignore_ascii_case(&id)) {
                suffix += 1;
                id = format!("{base}-{suffix}");
            }
            (id, path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), Vec::new(), String::new())
        }
    };
    project.register_asset(id.clone(), name, kind, rel, tags)?;
    if let Some(asset) = project.manifest.assets.iter_mut().find(|a| a.id == id) {
        asset.notes = notes;
    }
    project.save()?;
    Ok(true)
}

/// The folder a save picker starts in: the document's own, else the active project's folder for this kind of document, else the
/// user's documents. Looks at the disk.
fn start_dir(current: Option<&Path>, app: AppId) -> PathBuf {
    if let Some(dir) = current.and_then(Path::parent).filter(|d| d.is_dir()) {
        return dir.to_owned();
    }
    if let Some(project) = open_active_project() {
        let paths = &project.manifest.paths;
        let of_kind = match app {
            AppId::Skendor => &paths.scenes,
            AppId::Cromel => &paths.surfaces,
            AppId::Glifora => &paths.vectors,
            AppId::Ondel => &paths.audio,
            AppId::Kadrel => &paths.motion,
            AppId::Plandra => &paths.plans,
            AppId::Tablen => &paths.codex,
            AppId::Ignera => &paths.ai_staging,
        };
        let dir = project.root.join(of_kind);
        return if dir.is_dir() { dir } else { project.root };
    }
    dirs::document_dir().unwrap_or_else(crate::data_dir)
}

/// A document that waits to take the place of the open one.
struct Loaded<T> {
    info: Option<DocumentInfo>,
    claim: Option<creative::handoff::HandoffClaim>,
    doc: T,
    /// The file it is kept in, when it was read in the editor's own format.
    path: Option<PathBuf>,
    name: Option<String>,
    /// It is in no file of ours, as after an import.
    unsaved: bool,
    revision: Option<String>,
}

/// What waits for the user to let the open document go.
enum After<T> {
    Close,
    Take(Loaded<T>),
}

/// A file about to be written.
struct Write<T> {
    to: PathBuf,
    expected: Option<String>,
    format: usize,
    /// It becomes the document's file. Otherwise it is an export, and the document stays where it is.
    save: bool,
    then: Option<After<T>>,
}

enum Question<T> {
    Menu(Page),
    /// The document has unsaved changes, and something wants its place.
    Unsaved(After<T>),
    /// The name got its extension here, and a file of that name is there already.
    Replace(Write<T>),
}

/// The one field an editor keeps for its document: the [`DocSession`], which it reads and changes through this as if it were one
/// (`self.doc.doc()`, `self.doc.edit(..)`, `self.doc.undo()`), and what [`DocApp`] needs to open, save and ask.
pub struct DocFiles<T: Clone + PartialEq> {
    session: DocSession<T>,
    asking: Option<Question<T>>,
    busy: bool,
    loading: bool,
    picking: bool,
    revision: Option<String>,
    info: Option<DocumentInfo>,
    initial: T,
    recent: Vec<PathBuf>,
    inbox: Vec<creative::HandoffTicket>,
    closed: Option<PathBuf>,
    project: Option<SharedString>,
}

impl<T: Clone + PartialEq> DocFiles<T> {
    /// A new document, in no file.
    pub fn new(doc: T) -> Self {
        Self::of(DocSession::new(doc))
    }

    /// For a session made with [`DocSession::with_depth`].
    pub fn of(session: DocSession<T>) -> Self {
        Self { info: None, initial: session.committed().clone(), session, asking: None, busy: false, loading: false, picking: false,
            revision: None, recent: Vec::new(), inbox: Vec::new(), closed: None, project: None }
    }

    pub fn info(&self) -> Option<&DocumentInfo> { self.info.as_ref() }

    pub fn set_info(&mut self, info: Option<DocumentInfo>) { self.info = info; }

    pub fn revision(&self) -> Option<&str> { self.revision.as_deref() }

    pub fn set_revision(&mut self, revision: Option<String>) {
        self.revision = revision;
    }

    pub fn blocked(&self) -> bool {
        self.busy || self.loading || self.picking || self.asking.is_some()
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    /// A file is being written: a second save is refused until it ends.
    pub fn saving(&self) -> bool {
        self.busy
    }

    /// The name of the active creative project, once [`DocApp::doc_begin`] or a save has looked for it.
    pub fn project(&self) -> Option<SharedString> {
        self.project.clone()
    }
}

impl<T: Clone + PartialEq> Deref for DocFiles<T> {
    type Target = DocSession<T>;

    fn deref(&self) -> &DocSession<T> {
        &self.session
    }
}

impl<T: Clone + PartialEq> DerefMut for DocFiles<T> {
    fn deref_mut(&mut self) -> &mut DocSession<T> {
        &mut self.session
    }
}

/// What an editor declares to have its document opened, saved, exported and imported the way every creative app does. The three
/// items without a body are all it has to write; the module's docs show a whole editor.
///
/// The `doc_*` methods are called from [`Part::act`], [`Part::begin`], [`Part::leave`] and `render`. They return at once: pickers,
/// disk work and questions go on by themselves, and the part is drawn again when something changed.
pub trait DocApp: Part {
    type Doc: Clone + PartialEq + Send + 'static;
    /// Which creative app this is: where in a project its documents go, and as what kind of asset.
    const APP: AppId;
    /// The formats it reads and writes. The first is its own: it must do both, and it is what save writes.
    const FORMATS: &'static [Format<Self::Doc>];

    fn doc_files(&mut self) -> &mut DocFiles<Self::Doc>;

    fn blank(&mut self) -> Self::Doc { self.doc_files().initial.clone() }

    /// Validate a native document before writing or accepting it from disk.
    fn validate(_doc: &Self::Doc) -> anyhow::Result<()> { Ok(()) }

    /// Return asset IDs or relative paths referenced by this document.
    fn dependencies(_doc: &Self::Doc) -> Vec<String> { Vec::new() }

    /// Trigger the editor's draft version history view from the File menu.
    fn doc_open_history(&mut self, _cx: &mut Context<Self>) {}

    /// Recover the current on-disk draft snapshot as an unsaved candidate.
    fn doc_recover_draft(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Flush any pending autosave draft when saving all.
    fn doc_flush_draft(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// Called on a worker. Reference imports never replace the current document.
    fn reference(_doc: &mut Self::Doc, _id: &str, _path: &Path) -> anyhow::Result<()> {
        anyhow::bail!("{}", t!("Formato inválido."))
    }

    fn doc_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        menu_button(self, cx)
    }

    fn doc_shortcut(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        run_shortcut(self, key, window, cx)
    }

    /// Another document took the place of the open one (new, open, import): drop the selection, fit the view, fill the fields.
    fn doc_replaced(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// A file in another format than the editor's own was read. As it comes, it takes the place of the open document as one that is
    /// not saved yet, after asking about unsaved changes. An editor that takes it into the open document instead, such as a table
    /// into a workbook, does so here with [`DocSession::edit`]. `name` is the file's, without its extension.
    fn doc_imported(&mut self, doc: Self::Doc, name: String, window: &mut Window, cx: &mut Context<Self>) {
        then(self, After::Take(Loaded { info: None, claim: None, doc, path: None, revision: None, name: Some(name), unsaved: true }), window, cx);
    }

    /// For [`Part::begin`]: opens the file the program was started with, and finds the active project for the header. A path
    /// that has no file yet becomes the file the first save writes.
    fn doc_begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        if args.first().is_some_and(|arg| arg == "--handoff") {
            if let Some(id) = args.get(1).and_then(|id| id.to_str()) {
                receive(self, id.to_owned(), args.get(2).map(PathBuf::from), window, cx);
            }
            return;
        }
        let path = args.into_iter().next().map(PathBuf::from);
        let files = self.doc_files();
        let stamp = files.stamp();
        // Skendor can give a recovered draft a proposed main.scene.json path before
        // that file exists. Only a matching saved revision and document can clear it.
        let initial_path = files.path().map(Path::to_owned);
        let recovered = (initial_path.is_none() || (files.dirty() && files.revision().is_none()))
            .then(|| files.committed().clone());
        let work = cx.background_spawn(async move {
            let project = open_active_project().map(|p| p.manifest.name);
            let path = path.map(|p| std::path::absolute(&p).unwrap_or(p));
            let there = path.as_ref().is_some_and(|p| p.exists());
            let restored = recovered.and_then(|doc| file_menu::resume(Self::APP, Self::FORMATS, &doc));
            (project, path, there, recents(Self::APP), restored)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (project, path, there, recent, restored) = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.doc_files().project = project.map(Into::into);
                if this.doc_files().recent.is_empty() { this.doc_files().recent = recent; }
                let files = this.doc_files();
                if files.stamp() != stamp || files.blocked() { cx.notify(); return; }
                if files.path() == initial_path.as_deref() && files.revision().is_none()
                    && let Some((path, revision, info)) = restored
                {
                    files.set_path(path);
                    files.revision = Some(revision);
                    files.info = info;
                    files.mark_saved();
                }
                match path {
                    Some(path) if there => load(this, path, None, window, cx),
                    Some(path) if files.path().is_none() && format_of(Self::FORMATS, &path).is_none_or(|f| f == 0) => {
                        files.session.set_path(path);
                        files.revision = None;
                    }
                    Some(path) => refuse(cx, format!("{} · {}",t!("Arquivo"),path.display())),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `doc` takes the place of the open document, as one that has no file. Asks first when there are unsaved changes.
    fn doc_new(&mut self, doc: Self::Doc, window: &mut Window, cx: &mut Context<Self>) {
        then(self, After::Take(Loaded { info: None, claim: None, doc, path: None, revision: None, name: None, unsaved: false }), window, cx);
    }

    /// Lets the user choose a file and opens it. One in another format than the editor's own goes to [`DocApp::doc_imported`].
    fn doc_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        choose(self, None, window, cx);
    }

    /// Opens this file, as [`DocApp::doc_open`] does with the one the user chose.
    fn doc_open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        load(self, path, None, window, cx);
    }

    /// Writes the document to its file. One that has none yet is asked for, as in [`DocApp::doc_save_as`].
    fn doc_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        save(self, None, window, cx);
    }

    /// Lets the user choose a new file for the document, in the editor's own format, and writes it there.
    fn doc_save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        pick_and_write(self, 0, true, None, window, cx);
    }

    /// Writes a copy in `FORMATS[format]` to a file the user chooses. The document stays in its own file, saved or not as it was.
    fn doc_export(&mut self, format: usize, window: &mut Window, cx: &mut Context<Self>) {
        pick_and_write(self, format, false, None, window, cx);
    }

    /// Lets the user choose a file and reads it as `FORMATS[format]`, whatever its name ends like. It goes to
    /// [`DocApp::doc_imported`], or is opened when the format is the editor's own.
    fn doc_import(&mut self, format: usize, window: &mut Window, cx: &mut Context<Self>) {
        choose(self, Some(format), window, cx);
    }

    /// For [`Part::leave`]: whether the window may close now. With unsaved changes it asks, and closes the window itself after the
    /// answer.
    fn doc_leave(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        let files = self.doc_files();
        if files.busy {
            refuse(cx, t!("O documento já está sendo salvo."));
            return false;
        }
        if files.loading || files.picking {
            refuse(cx, t!("Aguarde a operação de arquivo terminar."));
            return false;
        }
        if files.session.dirty() && !matches!(files.asking, Some(Question::Unsaved(After::Close))) {
            files.asking = Some(Question::Unsaved(After::Close));
            cx.notify();
        }
        self.doc_files().asking.is_none()
    }

    /// The question that stands over the window, when there is one: about unsaved changes, or about a file that would be written
    /// over. Draw it with [`Shell::dialog`], or as a child of the part's root.
    fn doc_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let me = cx.weak_entity();
        let answered = move |given: Answer, window: &mut Window, cx: &mut App| {
            let _ = me.update(cx, |this, cx| answer(this, given, window, cx));
        };
        if let Some(Question::Menu(page)) = self.doc_files().asking.as_ref() {
            let page = *page;
            return Some(file_dialog(self, page, cx));
        }
        Some(match self.doc_files().asking.as_ref()? {
            Question::Menu(_) => unreachable!(),
            Question::Unsaved(_) => Dialog::new("doc-unsaved", t!("O documento não foi salvo"), t!("Descartar"))
                .text(t!("O que você mudou neste documento será perdido."))
                .always(t!("Salvar"))
                .cancel(t!("Continuar editando"))
                .danger()
                .on_answer(answered)
                .into_any_element(),
            Question::Replace(write) => Dialog::new("doc-replace", t!("Já existe um arquivo com esse nome."), t!("Substituir"))
                .text(crate::name_of(&write.to))
                .cancel(t!("Cancelar"))
                .danger()
                .on_answer(answered)
                .into_any_element(),
        })
    }
}

fn refuse<P: Part>(cx: &mut Context<P>, why: impl Into<String>) {
    cx.emit(Note::Refused(Refusal::Failed(why.into())));
}

/// Now, or once the user lets the open document go.
fn then<P: DocApp>(this: &mut P, after: After<P::Doc>, window: &mut Window, cx: &mut Context<P>) {
    if this.doc_files().blocked() { return refuse(cx, t!("Aguarde a operação de arquivo terminar.")); }
    if this.doc_files().session.dirty() {
        this.doc_files().asking = Some(Question::Unsaved(after));
    } else {
        follow(this, after, window, cx);
    }
    cx.notify();
}

fn follow<P: DocApp>(this: &mut P, after: After<P::Doc>, window: &mut Window, cx: &mut Context<P>) {
    match after {
        After::Close => suite::close::<P>(window),
        After::Take(Loaded { info, claim, doc, path, name, unsaved, revision }) => {
            let files = this.doc_files();
            if let Some(old) = files.session.path().filter(|old| Some(*old) != path.as_deref()) {
                files.closed = Some(old.to_owned());
            }
            files.info = info;
            files.revision = revision;
            remember::<P>(files, path.as_deref(), cx);
            let session = &mut files.session;
            if unsaved { session.replace_unsaved(doc, name) } else { session.replace(doc, path) }
            this.doc_replaced(window, cx);
            if let Some(claim) = claim { settle(claim, creative::HandoffStatus::Completed, cx); }
        }
    }
}

/// The user answered the question that [`DocApp::doc_dialog`] drew.
fn answer<P: DocApp>(this: &mut P, given: Answer, window: &mut Window, cx: &mut Context<P>) {
    match (this.doc_files().asking.take(), given) {
        (Some(Question::Unsaved(After::Take(Loaded { claim: Some(claim), .. }))), Answer::Cancel) =>
            settle(claim, creative::HandoffStatus::Cancelled, cx),
        (None, _) | (Some(Question::Menu(_)), _) | (Some(_), Answer::Cancel) => {}
        // The second yes of this question is the save.
        (Some(Question::Unsaved(after)), Answer::Always) => save(this, Some(after), window, cx),
        (Some(Question::Unsaved(after)), Answer::Confirm) => follow(this, after, window, cx),
        (Some(Question::Replace(write)), _) => self::write(this, write, window, cx),
    }
    cx.notify();
}

/// Lets the user choose one file, and reads it.
fn choose<P: DocApp>(this: &mut P, format: Option<usize>, window: &mut Window, cx: &mut Context<P>) {
    if this.doc_files().blocked() { return refuse(cx, t!("Aguarde a operação de arquivo terminar.")); }
    this.doc_files().picking = true;
    let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Abrir").into()) });
    cx.spawn_in(window, async move |this, cx| {
        let path = chosen(&this, asked, cx).await.and_then(|paths| paths.into_iter().next());
        let _ = this.update_in(cx, |this, window, cx| {
            this.doc_files().picking = false;
            if let Some(path) = path { load(this, path, format, window, cx); }
            cx.notify();
        });
    })
    .detach();
}

/// Reads a file away from the interface. One that cannot be read is told, and the open document stays.
fn settle<P: DocApp>(claim: creative::handoff::HandoffClaim, status: creative::HandoffStatus, cx: &mut Context<P>) {
    let task = cx.background_spawn(async move { claim.finish(status) });
    cx.spawn(async move |this, cx| {
        if let Err(e) = task.await {
            let _ = this.update(cx, |_, cx| refuse(cx, format!("{e:#}")));
        }
    }).detach();
}

fn receive<P: DocApp>(this: &mut P, id: String, root: Option<PathBuf>, window: &mut Window, cx: &mut Context<P>) {
    if this.doc_files().blocked() { return refuse(cx, t!("Aguarde a operação de arquivo terminar.")); }
    this.doc_files().loading = true;
    cx.notify();
    let stamp = this.doc_files().stamp();
    let mut current = this.doc_files().committed().clone();
    let work = cx.background_spawn(async move {
        let active = active_project_dir().context(t!("Abra um projeto no Skendor."))?;
        if let Some(root) = root { anyhow::ensure!(root.canonicalize()? == active.canonicalize()?, "studio.json"); }
        let store = creative::HandoffStore::open(&active);
        let claim = store.claim(&id, P::APP)?;
        let link = claim.ticket().action == "reference";
        let read = claim.source().and_then(|path| {
            if link {
                let id = claim.ticket().asset_id.as_deref().context("missing asset ID")?;
                P::reference(&mut current, id, &path)?;
                P::validate(&current)?;
                return Ok((current, usize::MAX, path, String::new(), None));
            }
            let (doc, format, revision, info) = read_revision(P::FORMATS, &path, None, Some(P::APP))?;
            if format == 0 { P::validate(&doc)?; }
            Ok((doc, format, path, revision, info))
        });
        match read {
            Ok((doc, format, path, revision, info)) => {
                let native = format == 0;
                let name = (!native).then(|| stem_of(P::FORMATS, &path));
                anyhow::Ok((link, Loaded { info, claim: Some(claim), doc, name, unsaved: !native,
                    path: native.then_some(path), revision: native.then_some(revision) }))
            }
            Err(e) => { claim.finish(creative::HandoffStatus::Failed)?; Err(e) }
        }
    });
    cx.spawn_in(window, async move |this, cx| {
        let result = work.await;
        let _ = this.update_in(cx, |this, window, cx| {
            this.doc_files().loading = false;
            match result {
                Ok((true,loaded)) => {
                    if this.doc_files().stamp() != stamp {
                        refuse(cx,t!("O documento não foi salvo"));
                        return;
                    }
                    this.doc_files().history_mut().push("reference", Actor::Human, loaded.doc);
                    this.doc_replaced(window,cx);
                    this.doc_flush_draft(window, cx);
                    if let Some(claim) = loaded.claim { settle(claim, creative::HandoffStatus::Completed,cx); }
                }
                Ok((false,loaded)) => then(this, After::Take(loaded), window, cx),
                Err(e) => refuse(cx, tf!("O arquivo não abriu: {e:#}")),
            }
            cx.notify();
        });
    }).detach();
}

fn load<P: DocApp>(this: &mut P, path: PathBuf, format: Option<usize>, window: &mut Window, cx: &mut Context<P>) {
    if this.doc_files().blocked() { return refuse(cx, t!("Aguarde a operação de arquivo terminar.")); }
    this.doc_files().loading = true;
    cx.notify();
    let work = cx.background_spawn(async move {
        let path = std::path::absolute(&path).unwrap_or(path);
        let (doc, format, revision, info) = read_revision(P::FORMATS, &path, format, Some(P::APP))?;
        if format == 0 { P::validate(&doc)?; }
        anyhow::Ok((doc, format, path, revision, info))
    });
    cx.spawn_in(window, async move |this, cx| {
        let read = work.await;
        let _ = this.update_in(cx, |this, window, cx| {
            this.doc_files().loading = false;
            match read {
                Ok((doc, 0, path, revision, info)) => then(this, After::Take(Loaded { info, claim: None, doc, revision: Some(revision), path: Some(path), name: None, unsaved: false }), window, cx),
                Ok((doc, _, path, _, _)) => this.doc_imported(doc, stem_of(P::FORMATS, &path), window, cx),
                Err(e) => refuse(cx, tf!("O arquivo não abriu: {e:#}")),
            }
            cx.notify();
        });
    })
    .detach();
}

/// Writes the document to its file, or to one the user chooses when it has none. `then` follows a save that went well.
fn save<P: DocApp>(this: &mut P, then: Option<After<P::Doc>>, window: &mut Window, cx: &mut Context<P>) {
    match this.doc_files().session.path().map(Path::to_owned) {
        Some(to) => {
            let expected = this.doc_files().revision.clone();
            write(this, Write { to, expected, format: 0, save: true, then }, window, cx);
        }
        None => pick_and_write(this, 0, true, then, window, cx),
    }
}

/// Lets the user choose where a file goes, and writes it there. Giving up the choice gives up `then` as well.
fn pick_and_write<P: DocApp>(this: &mut P, format: usize, save: bool, then: Option<After<P::Doc>>, window: &mut Window, cx: &mut Context<P>) {
    let Some(extension) = P::FORMATS.get(format).filter(|f| f.encode.is_some()).map(|f| f.extension) else {
        return refuse(cx, t!("Este formato só pode ser importado."));
    };
    if this.doc_files().blocked() { return refuse(cx, t!("Aguarde a operação de arquivo terminar.")); }
    this.doc_files().picking = true;
    let session = &this.doc_files().session;
    let current = session.path().map(Path::to_owned);
    let stem = current.as_deref().map_or_else(|| session.name(), |p| stem_of(P::FORMATS, p));
    let suggested = format!("{stem}.{extension}");
    cx.spawn_in(window, async move |this, cx| {
        let dir = cx.background_spawn(async move { start_dir(current.as_deref(), P::APP) }).await;
        let Ok(asked) = cx.update(|_, cx| cx.prompt_for_new_path(&dir, Some(&suggested))) else { return };
        let Some(path) = chosen(&this, asked, cx).await else {
            let _ = this.update_in(cx, |this, _, cx| { this.doc_files().picking = false; cx.notify(); });
            return;
        };
        let (to, _) = named(path, extension);
        let inspected = {
            let to = to.clone();
            cx.background_spawn(async move { revision(&to) }).await
        };
        let _ = this.update_in(cx, |this, window, cx| {
            let files = this.doc_files();
            files.picking = false;
            if files.blocked() { return refuse(cx, t!("Aguarde a operação de arquivo terminar.")); }
            let expected = match inspected {
                Ok(value) => value,
                Err(e) => return refuse(cx, tf!("Não foi salvo: {e}")),
            };
            if files.path().is_some_and(|p| p == to || (cfg!(windows) && p.as_os_str().eq_ignore_ascii_case(to.as_os_str()))) {
                if !save { return refuse(cx, t!("Escolha um arquivo diferente do original.")); }
                return self::save(this, then, window, cx);
            }
            let write = Write { to, expected, format, save, then };
            if write.expected.is_some() {
                this.doc_files().asking = Some(Question::Replace(write));
            } else {
                self::write(this, write, window, cx);
            }
            cx.notify();
        });
    })
    .detach();
}

/// Writes the document as it is now, away from the interface, and tells how it went.
fn write<P: DocApp>(this: &mut P, write: Write<P::Doc>, window: &mut Window, cx: &mut Context<P>) {
    let files = this.doc_files();
    if files.blocked() {
        return refuse(cx, t!("Aguarde a operação de arquivo terminar."));
    }
    files.busy = true;
    cx.notify();
    let (doc, stamp, dirty) = (files.session.committed().clone(), files.session.stamp(), files.session.dirty());
    let info = files.info.clone();
    let Write { to, expected, format, save, then: after } = write;
    let path = to.clone();
    let work = cx.background_spawn(async move {
        if format == 0 { P::validate(&doc)?; }
        let mut project = save.then(open_active_project).flatten();
        let was_none = info.is_none();
        let mut info = match info {
            None if format == 0 && P::FORMATS[0].extension.ends_with(".json") => Some(DocumentInfo::new(P::APP)?),
            other => other,
        };
        if save && format == 0 && (was_none || dirty) && let Some(info) = &mut info {
            info.touch(project.as_ref().map(|p| p.manifest.id.clone()));
        }
        let revision = publish(P::FORMATS, format, &doc, &path, expected, info.as_ref())?;
        if !save {
            return anyhow::Ok((None, Ok(false), revision, info));
        }
        // The file is written. What the project says about it comes after, and failing there does not undo the save.
        let registered = project.as_mut().map_or(Ok(false), |p| register_in(p, &path, asset_kind(P::APP)));
        Ok((project.map(|p| p.manifest.name), registered, revision, info))
    });
    cx.spawn_in(window, async move |this, cx| {
        let written = work.await;
        let _ = this.update_in(cx, |this, window, cx| {
            let files = this.doc_files();
            files.busy = false;
            match written {
                Ok((project, registered, revision, info)) => {
                    let name = crate::name_of(&to);
                    if save {
                        files.project = project.map(Into::into);
                        if files.session.saved_at(to.clone(), stamp) {
                            files.info = info;
                            files.revision = Some(revision);
                            remember::<P>(files, Some(&to), cx);
                        }
                    }
                    cx.emit(Note::Done(if save { tf!("Salvo como {}", name) } else { tf!("Exportado como {}", name) }.into()));
                    if let Err(e) = registered {
                        refuse(cx, tf!("O projeto não foi atualizado: {e:#}"));
                    }
                    // Saving before reload has already made this file current.
                    if matches!(&after, Some(After::Take(Loaded { path: Some(next), .. })) if next == &to) {
                        cx.notify();
                        return;
                    }
                    if let Some(after) = after {
                        // Asks again when the document changed while it was written.
                        then(this, after, window, cx);
                    }
                }
                Err(e) => {
                    let e = format!("{e:#}");
                    refuse(cx, tf!("Não foi salvo: {e}"));
                }
            }
            cx.notify();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apps-creative-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const TEXTS: &[Format<String>] = &[
        Format::json("Texto", "txt.json"),
        Format::new("Texto puro", "txt", |doc| Ok(doc.clone().into_bytes()), |bytes| Ok(String::from_utf8(bytes.to_vec())?)),
        Format::export("Gritado", "loud", |doc| Ok(doc.to_uppercase().into_bytes())),
        Format::import("Bytes", "bin", |bytes| Ok(format!("{} bytes", bytes.len()))),
    ];

    #[test]
    fn an_edit_is_one_step_and_no_step_when_nothing_changed() {
        let mut s = DocSession::new(String::from("a"));
        assert!(!s.dirty() && !s.can_undo());
        assert_eq!(s.edit("Escrever", |d| { d.push('b'); d.len() }), 2);
        assert_eq!((s.doc().as_str(), s.dirty(), s.can_undo(), s.undo_label()), ("ab", true, true, Some("Escrever")));
        s.edit("Nada", |_| ());
        assert_eq!(s.history().len(), 2);
        assert!(s.undo() && !s.undo());
        assert_eq!((s.doc().as_str(), s.dirty(), s.redo_label()), ("a", false, Some("Escrever")));
        assert!(s.redo() && !s.redo());
        assert_eq!(s.doc(), "ab");
    }

    #[test]
    fn a_failed_edit_leaves_the_document() {
        let mut s = DocSession::new(vec![1]);
        let failed: Result<(), &str> = s.try_edit("Quebrar", |d| { d.clear(); Err("no") });
        assert_eq!((failed, s.doc().len(), s.dirty()), (Err("no"), 1, false));
        assert_eq!(s.try_edit("Somar", |d| { d.push(2); Ok::<_, ()>(d.len()) }), Ok(2));
        assert!(s.dirty());
    }

    #[test]
    fn a_drag_is_shown_at_once_and_is_one_step_at_the_release() {
        let mut s = DocSession::new(10);
        s.preview(|d| *d += 1);
        s.preview(|d| *d += 5);
        // Each move starts from the document as it was at the press.
        assert_eq!((*s.doc(), *s.committed(), s.dirty(), s.can_undo(), s.previewing()), (15, 10, false, false, true));
        s.preview_more(|d| *d += 1);
        assert_eq!(*s.doc(), 16);
        assert!(s.commit("Mover"));
        assert_eq!((*s.doc(), s.history().len(), s.previewing()), (16, 2, false));
        s.undo();
        assert_eq!(*s.doc(), 10);
        // Given up, or back where it started: no step.
        s.preview(|d| *d = 99);
        assert!(s.cancel() && !s.cancel());
        s.preview(|_| ());
        assert!(!s.commit("Mover") && !s.commit("Mover"));
        assert_eq!((*s.doc(), s.history().len()), (10, 2));
        // What was left open is not kept by what comes next.
        s.preview(|d| *d = 99);
        s.edit("Somar", |d| *d += 1);
        assert_eq!(*s.doc(), 11);
        s.preview(|d| *d = 99);
        s.undo();
        assert_eq!((*s.doc(), s.previewing()), (10, false));
    }

    #[test]
    fn saved_is_what_was_written() {
        let mut s = DocSession::new(String::from("a"));
        s.edit("b", |d| d.push('b'));
        let written = s.stamp();
        s.edit("c", |d| d.push('c'));
        assert!(s.saved_at("C:/x/a.txt.json".into(), written));
        assert_eq!((s.dirty(), s.name().as_str()), (true, "a.txt.json"));
        s.undo();
        assert!(!s.dirty());
        s.redo();
        s.mark_saved();
        assert!(!s.dirty());
        // A save of the document that was here before says nothing about the one that took its place.
        let old = s.stamp();
        s.replace(String::from("z"), None);
        assert!(!s.saved_at("C:/x/old.txt.json".into(), old));
        assert_eq!((s.path(), s.dirty()), (None, false));
    }

    #[test]
    fn another_document_starts_over() {
        let mut s = DocSession::with_depth(1, 2);
        (0..5).for_each(|i| s.edit("Somar", |d| *d += i + 1));
        // Two steps back are kept.
        assert!(s.undo() && s.undo() && !s.undo());
        s.preview(|d| *d = 0);
        s.replace(7, Some("C:/x/Sete.txt.json".into()));
        assert_eq!((*s.doc(), s.dirty(), s.can_undo(), s.can_redo(), s.previewing()), (7, false, false, false, false));
        assert_eq!((s.name().as_str(), s.title("Demo").as_ref()), ("Sete.txt.json", "Sete.txt.json"));
        s.replace_unsaved(8, Some("planta".into()));
        assert_eq!((s.path(), s.dirty(), s.can_undo(), s.name().as_str()), (None, true, false, "planta"));
        let name = "Demo";
        assert_eq!(s.title(name).as_ref(), tf!("{name}, não salvo").as_str());
        s.replace(9, None);
        assert_eq!((s.name().as_str(), s.title("Demo").as_ref()), (t!("Sem título"), "Demo"));
        s.set_path("C:/x/novo.txt.json".into());
        assert_eq!((s.file_name().as_deref(), s.dirty()), (Some("novo.txt.json"), false));
    }

    #[test]
    fn a_format_is_known_by_the_end_of_the_name() {
        let of = |name: &str| format_of(TEXTS, Path::new(name));
        assert_eq!((of("C:/a/Lista.TXT.JSON"), of("lista.txt"), of("lista.loud"), of("lista.json"), of("txt"), of(".txt")), (Some(0), Some(1), Some(2), None, None, None));
        assert_eq!(stem_of(TEXTS, Path::new("C:/a/lista.de.compras.txt.json")), "lista.de.compras");
        assert_eq!((stem_of(TEXTS, Path::new("lista.txt")), stem_of(TEXTS, Path::new("lista.docx")), stem_of(TEXTS, Path::new("lista"))), ("lista".into(), "lista".into(), "lista".into()));
        assert_eq!(named("C:/a/lista".into(), "txt.json"), (PathBuf::from("C:/a/lista.txt.json"), true));
        assert_eq!(named("C:/a/lista.md".into(), "txt.json"), (PathBuf::from("C:/a/lista.md"), false));
    }

    #[test]
    fn files_are_written_whole_and_read_back() {
        let dir = folder("files");
        let own = dir.join("deep").join("nota.txt.json");
        write_file(TEXTS, 0, &String::from("olá"), &own).unwrap();
        assert_eq!(read_file(TEXTS, &own, None).unwrap(), (String::from("olá"), 0));
        // Written over, and nothing left beside it.
        write_file(TEXTS, 0, &String::from("de novo"), &own).unwrap();
        assert_eq!(read_file(TEXTS, &own, None).unwrap().0, "de novo");
        assert_eq!(std::fs::read_dir(own.parent().unwrap()).unwrap().count(), 1);
        // Another format, by its name and by request, and one that is not text.
        let plain = dir.join("nota.txt");
        write_file(TEXTS, 1, &String::from("puro"), &plain).unwrap();
        assert_eq!(read_file(TEXTS, &plain, None).unwrap(), (String::from("puro"), 1));
        assert_eq!(read_file(TEXTS, &plain, Some(3)).unwrap(), (String::from("4 bytes"), 3));
        let raw = dir.join("raw.bin");
        write_bytes(&raw, &[0xff, 0xfe, 0x00], None).unwrap();
        assert_eq!(std::fs::read(&raw).unwrap(), [0xff, 0xfe, 0x00]);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        // A name that ends like no format is read as the editor's own.
        let other = dir.join("nota.bak");
        std::fs::copy(&own, &other).unwrap();
        assert_eq!(read_file(TEXTS, &other, None).unwrap(), (String::from("de novo"), 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stale_writes_cannot_clobber_another_window_or_recreate_a_removed_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("shared.txt.json");
        let base = publish(TEXTS, 0, &"first".into(), &path, None, None).unwrap();
        let next = publish(TEXTS, 0, &"next".into(), &path, Some(base.clone()), None).unwrap();
        assert!(publish(TEXTS, 0, &"late".into(), &path, Some(base), None).is_err());
        assert!(publish(TEXTS, 0, &"late".into(), &path, None, None).is_err());
        assert_eq!(read_file(TEXTS, &path, None).unwrap().0, "next");
        std::fs::remove_file(&path).unwrap();
        assert!(publish(TEXTS, 0, &"late".into(), &path, Some(next), None).is_err());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn what_cannot_be_read_or_written_is_an_error() {
        let dir = folder("broken");
        let broken = dir.join("nota.txt.json");
        std::fs::write(&broken, "{ not json").unwrap();
        assert!(read_file(TEXTS, &broken, None).is_err());
        // It stays where it is, as it is: it is the user's file.
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), "{ not json");
        assert!(read_file(TEXTS, &dir.join("missing.txt"), None).is_err());
        // One way only.
        let loud = dir.join("nota.loud");
        write_file(TEXTS, 2, &String::from("psiu"), &loud).unwrap();
        assert_eq!(std::fs::read_to_string(&loud).unwrap(), "PSIU");
        assert!(read_file(TEXTS, &loud, None).is_err());
        assert!(write_file(TEXTS, 3, &String::new(), &dir.join("nota.bin")).is_err());
        assert!(write_file(TEXTS, 9, &String::new(), &dir.join("nota.x")).is_err());
        assert!(!dir.join("nota.bin").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_document_saved_in_the_project_is_registered_once() {
        let dir = folder("project");
        let mut project = StudioProject::init(dir.join("jogo"), "Jogo").unwrap();
        let plan = project.root.join("raw").join("plans").join("casa nova.plan.json");
        std::fs::write(&plan, "{}").unwrap();
        assert!(register_in(&mut project, &plan, AssetKind::Floorplan).unwrap());
        let asset = project.manifest.assets[0].clone();
        assert_eq!((asset.id.as_str(), asset.name.as_str(), asset.source_rel.as_str(), asset.kind), ("raw-plans-casa-nova-plan-json", "casa nova.plan", "raw/plans/casa nova.plan.json", AssetKind::Floorplan));
        // Saved again: the same asset, with what was said about it.
        project.manifest.assets[0].notes = "térreo".into();
        project.manifest.assets[0].tags = vec!["casa".into()];
        std::fs::write(&plan, "{ }").unwrap();
        assert!(register_in(&mut project, &plan, AssetKind::Floorplan).unwrap());
        let again = StudioProject::open(&project.root).unwrap().manifest.assets;
        assert_eq!((again.len(), again[0].notes.as_str(), again[0].tags.len()), (1, "térreo", 1));
        assert_ne!(again[0].source_sha256, asset.source_sha256);
        // Outside the project, nothing.
        let out = dir.join("fora.plan.json");
        std::fs::write(&out, "{}").unwrap();
        assert!(!register_in(&mut project, &out, AssetKind::Floorplan).unwrap());
        assert_eq!(project.manifest.assets.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_keys_mean_the_same_in_every_editor() {
        let of = |keys: &'static str| shortcut(&Keystroke::parse(keys).unwrap());
        assert_eq!((of("ctrl-z"), of("ctrl-y"), of("ctrl-shift-z")), (Some(Shortcut::Undo), Some(Shortcut::Redo), Some(Shortcut::Redo)));
        assert_eq!((of("ctrl-s"), of("ctrl-shift-s"), of("ctrl-o"), of("ctrl-n")), (Some(Shortcut::Save), Some(Shortcut::SaveAs), Some(Shortcut::Open), Some(Shortcut::New)));
        assert_eq!((of("delete"), of("backspace"), of("escape"), of("ctrl-a"), of("ctrl-d")), (Some(Shortcut::Delete), Some(Shortcut::Delete), Some(Shortcut::Escape), Some(Shortcut::SelectAll), Some(Shortcut::Duplicate)));
        assert_eq!((of("ctrl-x"), of("ctrl-c"), of("ctrl-v")), (Some(Shortcut::Cut), Some(Shortcut::Copy), Some(Shortcut::Paste)));
        assert_eq!((of("ctrl-="), of("ctrl-shift-+"), of("ctrl--"), of("ctrl-0"), of("ctrl-1")), (Some(Shortcut::ZoomIn), Some(Shortcut::ZoomIn), Some(Shortcut::ZoomOut), Some(Shortcut::ZoomFit), Some(Shortcut::ZoomActual)));
        assert_eq!((of("ctrl-alt-s"), of("ctrl-i"), of("ctrl-e"), of("ctrl-w"), of("ctrl-shift-t")),
            (Some(Shortcut::SaveCopy), Some(Shortcut::Import), Some(Shortcut::Export), Some(Shortcut::Close), Some(Shortcut::Reopen)));
        // A letter alone is a tool of the editor, and the window keeps its own keys.
        assert_eq!((of("z"), of("s"), of("ctrl-f"), of("alt-z"), of("shift-delete")), (None, None, None, None, None));
    }

    #[test]
    fn every_app_says_what_it_is_for() {
        for app in AppId::ALL {
            assert!(!subtitle(app).is_empty());
        }
    }

    #[test]
    fn filenames_reject_invalid_and_reserved_names() {
        assert!(validate_filename(std::ffi::OsStr::new("scene.json")).is_ok());
        assert!(validate_filename(std::ffi::OsStr::new("foo.")).is_err());
        assert!(validate_filename(std::ffi::OsStr::new("foo ")).is_err());
        assert!(validate_filename(std::ffi::OsStr::new("bad\nname.json")).is_err());
        #[cfg(windows)]
        {
            assert!(validate_filename(std::ffi::OsStr::new("CON")).is_err());
            assert!(validate_filename(std::ffi::OsStr::new("nul.json")).is_err());
        }
    }
}
