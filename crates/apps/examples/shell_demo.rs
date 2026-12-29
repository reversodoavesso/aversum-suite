//! The document shell of the creative apps, running: what `apps::creative` gives an editor, around the smallest document there is, a
//! line of text.
//!
//! ```text
//! cargo +nightly run --profile fast -p apps --example shell_demo -- C:\tmp\recado.note.json
//! ```
//!
//! The argument is the file to open, or the one the first save writes when it is not there yet. Without it, saving asks where.
//!
//! Every action is in `Info::moves`: the demo offers programs nothing, and has no line in `commands.txt` or `programs.txt`. It stands
//! where Tablen would in a project, only because a document has to be of one of the eight apps.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

use std::ffi::OsString;

use apps::creative::{DocApp, DocFiles, Format, Header, Shell, Shortcut, property_row, shortcut, toolbar_gap, toolbar_row, wide_row};
use creative::AppId;
use gpui::{App, FocusHandle, InteractiveElement, KeyDownEvent, Subscription};
use kit::{InputEvent, Palette, text_input, tokens::typography};
use serde::{Deserialize, Serialize};
use suite::prelude::*;

/// The whole document.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Memo {
    text: String,
}

/// The demo's own format first, then one that is read and written as well, to export to and import from.
const FORMATS: &[Format<Memo>] = &[
    Format::json(m!("Recado"), "note.json"),
    Format::new(m!("Texto puro"), "txt", |memo| Ok(memo.text.clone().into_bytes()), |bytes| Ok(Memo { text: String::from_utf8(bytes.to_vec())?.trim_end().to_owned() })),
];
const PLAIN: usize = 1;

acts! {
    New,
    Open,
    Save,
    SaveAs,
    Export,
    Import,
    Undo,
    Redo,
    /// An edit that does not come from the field.
    Shout,
    /// How large the text is drawn: of the view, not of the document.
    Size(usize),
    Panel,
    Narrow,
}

struct Demo {
    doc: DocFiles<Memo>,
    field: Entity<InputState>,
    focus: FocusHandle,
    size: usize,
    panel: bool,
    narrow: bool,
    _typed: Subscription,
}

impl EventEmitter<Note> for Demo {}

impl DocApp for Demo {
    type Doc = Memo;
    const APP: AppId = AppId::Tablen;
    const FORMATS: &'static [Format<Memo>] = FORMATS;

    fn doc_files(&mut self) -> &mut DocFiles<Memo> {
        &mut self.doc
    }

    fn doc_replaced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(window, cx);
    }
}

impl Demo {
    /// The field shows the document, after anything but typing changed it.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.doc.doc().text.clone();
        if self.field.read(cx).value() != text {
            self.field.update(cx, |field, cx| field.set_value(text, window, cx));
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let act = match shortcut(&e.keystroke) {
            Some(Shortcut::New) => Act::New,
            Some(Shortcut::Open) => Act::Open,
            Some(Shortcut::Save) => Act::Save,
            Some(Shortcut::SaveAs) => Act::SaveAs,
            Some(Shortcut::Undo) => Act::Undo,
            Some(Shortcut::Redo) => Act::Redo,
            // Escape gives up what is in hand: here, the panel that was opened.
            Some(Shortcut::Escape) if self.panel => Act::Panel,
            _ => return,
        };
        cx.stop_propagation();
        self.send(act, window, cx);
    }
}

impl Part for Demo {
    type Act = Act;
    const INFO: Info = Info::app("shell-demo", "Shell demo", IconName::BookOpen, Group::Apps, 1100., 680.)
        .moves(&["new", "open", "save", "save-as", "export", "import", "undo", "redo", "shout", "size", "panel", "narrow"])
        .built();

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = text_field(t!("Escreva o recado"), window, cx);
        // Each change of the field is one step. What `show` puts there is the document already, and makes none.
        let _typed = cx.subscribe_in(&field, window, |this: &mut Self, field, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                let text = field.read(cx).value().to_string();
                this.doc.edit(t!("Escrever"), |memo| memo.text = text);
                cx.notify();
            }
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self { doc: DocFiles::new(Memo::default()), field, focus, size: 1, panel: false, narrow: false, _typed }
    }

    fn begin(&mut self, args: Vec<OsString>, window: &mut Window, cx: &mut Context<Self>) {
        self.doc_begin(args, window, cx);
    }

    fn title(&self, _: &App) -> SharedString {
        self.doc.title(Self::INFO.title())
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.doc_leave(window, cx)
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::New => self.doc_new(Memo::default(), window, cx),
            Act::Open => self.doc_open(window, cx),
            Act::Save => self.doc_save(window, cx),
            Act::SaveAs => self.doc_save_as(window, cx),
            Act::Export => self.doc_export(PLAIN, window, cx),
            Act::Import => self.doc_import(PLAIN, window, cx),
            Act::Undo => drop(self.doc.undo()),
            Act::Redo => drop(self.doc.redo()),
            Act::Shout => self.doc.edit(t!("Maiúsculas"), |memo| memo.text = memo.text.to_uppercase()),
            Act::Size(size) => self.size = size.min(3),
            Act::Panel => self.panel = !self.panel,
            Act::Narrow => self.narrow = !self.narrow,
        }
        self.show(window, cx);
        done()
    }
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let dialog = self.doc_dialog(cx);
        let memo = self.doc.doc();
        let (chars, words) = (memo.text.chars().count(), memo.text.split_whitespace().count());

        let header = Header::new(Self::APP)
            .files(&self.doc)
            .subtitle(t!("Demonstração da moldura de documento"))
            .on_undo(press(cx, Act::Undo))
            .on_redo(press(cx, Act::Redo))
            .render(cx);

        let tools = toolbar_row()
            .child(IconButton::new("new", IconName::FilePlus, t!("Novo")).on_click(press(cx, Act::New)))
            .child(IconButton::new("open", IconName::FolderOpen, t!("Abrir")).on_click(press(cx, Act::Open)))
            .child(IconButton::new("save", IconName::Save, t!("Salvar")).disabled(self.doc.saving()).on_click(press(cx, Act::Save)))
            .child(IconButton::new("save-as", IconName::FilePen, t!("Salvar como")).on_click(press(cx, Act::SaveAs)))
            .child(toolbar_gap(cx))
            .child(Button::new("import", t!("Importar texto")).icon(IconName::Download).on_click(press(cx, Act::Import)))
            .child(Button::new("export", t!("Exportar texto")).icon(IconName::Upload).on_click(press(cx, Act::Export)))
            .child(toolbar_gap(cx))
            .child(Button::new("shout", t!("Maiúsculas")).icon(IconName::CaseSensitive).disabled(memo.text.is_empty()).on_click(press(cx, Act::Shout)))
            .child(div().flex_1())
            .child(IconButton::new("panel", IconName::PanelBottom, t!("Painel de baixo")).selected(self.panel).on_click(press(cx, Act::Panel)))
            .child(IconButton::new("narrow", IconName::PanelRight, t!("Inspetor estreito")).selected(self.narrow).on_click(press(cx, Act::Narrow)));

        // The steps, the newest last, and where the document is among them.
        let history = self.doc.history();
        let steps = history.entries().iter().enumerate().map(|(i, step)| {
            let here = std::ptr::eq(step, history.current_entry());
            let name: SharedString = if i == 0 { t!("Início").into() } else { step.label.clone().into() };
            typography::CAPTION
                .apply(div())
                .px(space::SM)
                .py(space::XXS)
                .rounded(kit::tokens::radius::SMALL)
                .when(here, |d| d.bg(p.selected))
                .text_color(if here { p.text } else { p.text_muted })
                .child(name)
        });
        let left = v_flex().p(space::SM).gap(space::XXS).child(section_label(t!("Passos"), cx)).children(steps);

        let sizes = [typography::CAPTION, typography::BODY, typography::LABEL, typography::TITLE];
        let canvas = v_flex()
            .size_full()
            .p(space::LG)
            .gap(space::LG)
            .child(text_input(&self.field, cx))
            .child(
                sizes[self.size.min(3)]
                    .apply(div())
                    .flex_1()
                    .min_h_0()
                    .text_color(if memo.text.is_empty() { p.text_faint } else { p.text })
                    .child(if memo.text.is_empty() { SharedString::from(t!("Nada escrito ainda.")) } else { memo.text.clone().into() }),
            );

        let file = self.doc.path().map_or_else(|| t!("Sem arquivo").to_owned(), |path| path.display().to_string());
        let inspector = v_flex()
            .p(space::SM)
            .gap(space::SM)
            .child(section_label(t!("Tamanho do texto"), cx))
            .child(wide_row("size-row", Segmented::new("size", [t!("Pequeno"), t!("Normal"), t!("Destaque"), t!("Título")], self.size).on_select(pick(cx, Act::Size))))
            .child(section_label(t!("Documento"), cx))
            .child(property_row("chars", t!("Caracteres"), chars.to_string(), cx))
            .child(property_row("words", t!("Palavras"), words.to_string(), cx))
            .child(property_row("file", t!("Arquivo"), file.clone(), cx))
            .child(property_row("undoes", t!("Desfazer"), self.doc.undo_label().unwrap_or("-").to_owned(), cx))
            .child(property_row("redoes", t!("Refazer"), self.doc.redo_label().unwrap_or("-").to_owned(), cx));

        // What a save would write.
        let written = (FORMATS[0].encode.expect("the own format is written"))(memo).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        let bottom = self.panel.then(|| {
            v_flex()
                .p(space::SM)
                .gap(space::XS)
                .child(section_label(t!("O que será salvo"), cx))
                .child(typography::CAPTION.apply(div()).px(space::MD).font_family("Consolas").text_color(p.text_muted).child(written))
        });

        let mut shell = Shell::new(Self::APP)
            .satellites(false)
            .header(header)
            .toolbar(tools)
            .left(left)
            .canvas(canvas)
            .inspector(inspector)
            .status(file)
            .status(self.doc.undo_label().map(|step| tf!("Último passo: {step}")).unwrap_or_default())
            .readout(tf!("{chars} caracteres"))
            .readout(tf!("{words} palavras"))
            .dialog(dialog);
        if let Some(bottom) = bottom {
            shell = shell.bottom(bottom).bottom_height(px(140.));
        }
        if self.narrow {
            shell = shell.inspector_width(px(200.));
        }
        div().id("shell-demo").size_full().track_focus(&self.focus).on_key_down(cx.listener(Self::key)).child(shell.render(cx))
    }
}

fn main() {
    suite::run::<Demo>();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With every action in `moves` and no command, `commands.txt` has nothing to hold for the demo.
    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Demo>().check)().unwrap();
    }
}
