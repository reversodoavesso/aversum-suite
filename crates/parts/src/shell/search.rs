//! What the launcher still lacks: sums, commands, a timer, and files of whole disks.

use suite::prelude::*;

acts! {
    Scope(usize),
    Find { text: String },
    Calculate { text: String },
    Run { command: String },
    Timer { minutes: u32 },
}

const SCOPES: [&str; 4] = ["Tudo", "Arquivos", "Contas", "Comandos"];

pub struct Search {
    text: Entity<InputState>,
    scope: usize,
}

impl EventEmitter<Note> for Search {}

impl Part for Search {
    type Act = Act;
    const INFO: Info = Info::panel("search", "Busca", IconName::Search, Group::Shell, 560., 480.)
        .step("1.4 1.17", "rf-app/src/calc.rs to move out, rf-win: runcmd, nameindex, usn, wsearch; the timer is the one of `clock`")
        .moves(&["scope"])
        .commands(&[
            Command::read("find", "Finds files by name on every disk").with(r#"{"text":"contrato pdf"}"#),
            Command::read("calculate", "Works out a sum or a conversion").with(r#"{"text":"15% de 80"}"#),
            Command::change("run", "Runs a command line, as Windows' Run box does").with(r#"{"command":"notepad"}"#),
            Command::change("timer", "Starts a timer").with(r#"{"minutes":10}"#),
        ]);

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { text: text_field("Arquivo, conta ou comando", window, cx), scope: 0 }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Scope(scope) => self.scope = scope,
            _ => return later(),
        }
        done()
    }
}

impl Render for Search {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        column()
            .child(search_field(&self.text, "Limpar", cx))
            .child(Segmented::new("scope", SCOPES, self.scope).on_select(pick(cx, Act::Scope)))
            .child(div().flex_1().child(not_built(IconName::Search, "Uma lista só: arquivos de todos os discos, contas, comandos e \"timer 10\".", cx)))
    }
}
