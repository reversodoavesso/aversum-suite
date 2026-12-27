//! Win+X: the tools for whoever looks after the PC. Ours first, then the ones of Windows.

use suite::prelude::*;
use std::path::Path;

acts! {
    Open { tool: String },
}

/// Identifier, name, and what starts it. `None`: one of ours that is not ready.
const TOOLS: &[(&str, &str, Option<&str>)] = &[
    ("tasks", "Gerenciador de tarefas", None),
    ("settings", "Configurações", None),
    ("installed", "Apps instalados", None),
    ("devices", "Dispositivos (Windows)", Some("devmgmt.msc")),
    ("disks", "Discos (Windows)", Some("diskmgmt.msc")),
    ("events", "Eventos (Windows)", Some("eventvwr.msc")),
    ("services", "Serviços (Windows)", Some("services.msc")),
    ("network", "Conexões de rede (Windows)", Some("ncpa.cpl")),
];

pub struct Commands;

impl EventEmitter<Note> for Commands {}

impl Part for Commands {
    type Act = Act;
    const INFO: Info = Info::panel("commands", "Menu de comandos", IconName::Command, Group::Windows, 340., 480.)
        .step("2.11", "rf-win: shell::open (in use here). Our own tools replace the first rows as they get ready")
        .commands(&[Command::change("open", "Opens one of the tools of the list").with(r#"{"tool":"devices"}"#)]);

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self
    }

    fn act(&mut self, act: Act, _: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let Act::Open { tool } = act;
        match TOOLS.iter().find(|(id, ..)| *id == tool) {
            // `open` starts the work and takes its time, so not here.
            Some((_, _, Some(file))) => launch(cx, || rf_win::shell::open(Path::new(file))),
            Some(_) => return later(),
            None => return Err(Refusal::Unknown(tool)),
        }
        done()
    }
}

impl Render for Commands {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        page(v_flex().children(TOOLS.iter().map(|&(id, name, file)| {
            ListRow::new(id, name).icon(if file.is_some() { IconName::Wrench } else { IconName::AppWindow }).on_click(press(cx, Act::Open { tool: id.into() }))
        })))
    }
}
