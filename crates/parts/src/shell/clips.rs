//! What was copied, newest first.

use suite::prelude::*;

acts! {
    Filter(usize),
    List,
    Paste { id: u64 },
    Keep { id: u64, on: bool },
    Forget { id: u64 },
    Clear,
}

const KINDS: [&str; 4] = ["Tudo", "Textos", "Imagens", "Arquivos"];

pub struct Clips {
    search: Entity<InputState>,
    kind: usize,
}

impl EventEmitter<Note> for Clips {}

impl Part for Clips {
    type Act = Act;
    const INFO: Info = Info::panel("clips", "Área de transferência", IconName::ClipboardPaste, Group::Shell, 420., 560.)
        .step("1.11", "rf-win: cliphist (listener, read, paste, caret). What a password manager marks as secret is never kept")
        .moves(&["filter"])
        .commands(&[
            Command::read("list", "Lists what was copied, without the contents"),
            Command::change("paste", "Pastes an item where the user was writing").with(r#"{"id":3}"#),
            Command::change("keep", "Keeps an item for good, or lets it go").with(r#"{"id":3,"on":true}"#),
            Command::destructive("forget", "Forgets one item", "Este item será apagado do histórico.").with(r#"{"id":3}"#),
            Command::destructive("clear", "Forgets everything that is not kept", "Tudo o que não está fixado será apagado do histórico."),
        ]);

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { search: text_field("Buscar no que foi copiado", window, cx), kind: 0 }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Filter(kind) => self.kind = kind,
            _ => return later(),
        }
        done()
    }
}

impl Render for Clips {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        column()
            .child(search_field(&self.search, "Limpar", cx))
            .child(Segmented::new("kind", KINDS, self.kind).on_select(pick(cx, Act::Filter)))
            .child(div().flex_1().child(not_built(IconName::ClipboardPaste, "Enter cola onde você estava escrevendo.", cx)))
            .child(row().child(Button::new("clear", "Limpar histórico").icon(IconName::Trash).on_click(press(cx, Act::Clear))))
    }
}
