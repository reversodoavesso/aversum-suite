//! Who is the shell now, and the switch between Explorer and the suite.

use suite::prelude::*;
use rf_win::{shell_switch, startup::system};

acts! {
    Read,
    Try { minutes: u32 },
    On,
    Off,
}

struct Now {
    explorer: bool,
    guard: bool,
    startup: usize,
}

pub struct Session {
    now: Feed<Now>,
}

impl EventEmitter<Note> for Session {}

impl Part for Session {
    type Act = Act;
    const INFO: Info = Info::app("session", "Shell do Windows", IconName::Layers, Group::Desktop, 540., 460.)
        .step("5.3 5.4 5.11", "rf-win: shell_switch, startup (both read here), shellhost; rf-shellguard. Only to be tried in the virtual machine of 0.5")
        .commands(&[
            Command::read("read", "Tells which shell is in use"),
            Command::change("try", "Uses the suite as shell for some minutes and goes back by itself").with(r#"{"minutes":15}"#),
            Command::destructive("on", "Makes the suite the shell from the next sign-in", "No próximo início de sessão o Explorer não abre mais. Segure Shift ao entrar para voltar."),
            Command::change("off", "Gives the shell back to Explorer"),
        ]);

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let read = || Now { explorer: shell_switch::explorer_is_shell(), guard: shell_switch::guard_running(), startup: system::list().iter().filter(|e| e.enabled()).count() };
        job(cx, read, |this, read, _| this.now = Feed::Ready(read));
        Self { now: Feed::Loading }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Read => {
                let Some(now) = self.now.get() else { return Err(Refusal::Failed("Ainda lendo.".into())) };
                Ok(serde_json::json!({ "explorer": now.explorer, "guard": now.guard, "startup": now.startup }))
            }
            _ => later(),
        }
    }
}

impl Render for Session {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().min_h_0().child(self.now.show(IconName::Layers, cx, |now| {
            let yes = |on| Badge::new(if on { "Sim" } else { "Não" }, if on { Tone::Success } else { Tone::Neutral });
            page(v_flex()
                .child(SettingRow::new("O Explorer é o shell", yes(now.explorer)))
                .child(SettingRow::new("A guarda está em execução", yes(now.guard)).about("Ela devolve o Explorer se a suíte falhar"))
                .child(SettingRow::new("Programas que iniciam com o Windows", muted(now.startup.to_string(), cx)).about("Sem o Explorer, quem os inicia é a suíte"))
                .child(row()
                    .child(Button::new("try", "Experimentar por 15 minutos").on_click(press(cx, Act::Try { minutes: 15 })))
                    .child(Button::new("on", "Ligar").kind(ButtonKind::Danger).on_click(press(cx, Act::On)))))
        }))
    }
}
