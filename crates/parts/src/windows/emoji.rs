//! Emojis and symbols, typed where the user was writing.

use suite::prelude::*;

acts! {
    Group(usize),
    Type { text: String },
}

const GROUPS: [&str; 4] = ["Recentes", "Emojis", "Símbolos", "Kaomoji"];

pub struct Emoji {
    search: Entity<InputState>,
    group: usize,
}

impl EventEmitter<Note> for Emoji {}

impl Part for Emoji {
    type Act = Act;
    const INFO: Info = Info::panel("emoji", "Emojis e símbolos", IconName::FaceGrinning, Group::Windows, 400., 460.)
        .step("2.9", "rf-app/src/emoji_panel to move to the kit; rf-win: emoji, cliphist/paste, cliphist/caret")
        .moves(&["group"])
        .commands(&[Command::change("type", "Types a character where the user was writing").with(r#"{"text":"→"}"#)]);

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { search: text_field("Buscar por nome", window, cx), group: 0 }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Group(group) => self.group = group,
            Act::Type { .. } => return later(),
        }
        done()
    }
}

impl Render for Emoji {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        column()
            .child(search_field(&self.search, "Limpar", cx))
            .child(Segmented::new("group", GROUPS, self.group).on_select(pick(cx, Act::Group)))
            .child(div().flex_1().child(not_built(IconName::FaceGrinning, "O painel já existe no gerenciador de arquivos e vem para cá.", cx)))
    }
}
