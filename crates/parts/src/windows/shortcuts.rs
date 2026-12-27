//! Every shortcut of the suite in one list, and who wins when two want the same keys.

use suite::prelude::*;

acts! {
    Select(usize),
    List,
    Set { action: String, keys: String },
    Enable(bool),
}

/// What the Windows key will open, before the user changes it.
const PLANNED: &[(&str, &str)] = &[
    ("Win", "Todos os apps e busca"),
    ("Win+A", "Ajustes rápidos"),
    ("Win+N", "Notificações"),
    ("Win+V", "Área de transferência"),
    ("Win+E", "Gerenciador de arquivos"),
    ("Win+I", "Configurações"),
    ("Win+R", "Executar"),
    ("Win+X", "Menu de comandos"),
    ("Win+.", "Emojis e símbolos"),
    ("Win+P", "Monitores"),
    ("Win+Shift+S", "Captura de tela"),
    ("Win+Tab", "Visão geral"),
    ("Alt+Tab", "Alternar janelas"),
    ("Win+Setas", "Encaixar a janela"),
    ("Win+Ctrl+Setas", "Trocar de área de trabalho"),
];

pub struct Shortcuts {
    selected: Option<usize>,
}

impl EventEmitter<Note> for Shortcuts {}

impl Part for Shortcuts {
    type Act = Act;
    const INFO: Info = Info::app("shortcuts", "Atalhos", IconName::Keyboard, Group::Windows, 560., 600.)
        .step("0.4", "rf-win: winkey, keys, hotkey. The dock owns the list; an app registers its own keys with it")
        .moves(&["select"])
        .commands(&[
            Command::read("list", "Lists the shortcuts, what each does, and conflicts"),
            Command::change("set", "Gives other keys to an action").with(r#"{"action":"clips","keys":"win-v"}"#),
            Command::change("enable", "Lets the suite answer the Windows key, or gives it back to Windows").with("true"),
        ]);

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self { selected: None }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Select(row) => self.selected = Some(row),
            _ => return later(),
        }
        done()
    }
}

impl Render for Shortcuts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = PLANNED.iter().map(|&(keys, what)| vec![keys.into(), what.into()]).collect();
        column()
            .child(SettingRow::new("Usar a tecla Windows", Switch::new("enable", "Usar a tecla Windows", false).bare().on_change(pick(cx, Act::Enable))).about("Desligado, ela continua com o Windows"))
            .child(muted("Lista planejada. Nenhum destes atalhos está ligado.", cx))
            .child(div().flex_1().min_h_0().child(table("shortcuts", "Atalhos", &[("Teclas", 160.), ("Ação", 0.)], rows, self.selected, pick(cx, Act::Select))))
    }
}
