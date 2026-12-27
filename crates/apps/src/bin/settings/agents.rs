//! What AI agents may do in each app, and what they did. Programs cannot ask for anything on this page.

use super::*;
use apps::roster::{self, Offered};
use suite::door::{self, Allowed};

/// Lines of the log shown.
const SHOWN: usize = 20;

#[derive(Default)]
pub struct Agents {
    apps: Vec<(Offered, Allowed)>,
    log: Vec<(String, String)>,
    server: Option<std::path::PathBuf>,
    /// A switch is being written. Another press waits, so that they are never written the other way round.
    saving: bool,
}

fn read() -> Agents {
    let (allowed, all) = (door::allowed(), roster::offered());
    let log = door::logged(SHOWN).into_iter().map(|e| {
        let app = all.iter().find(|o| o.id == e.app).map_or(e.app.as_str(), |o| lang::say(o.name));
        let when = jiff::Timestamp::from_second(e.at as i64).unwrap_or_default().to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%d/%m %H:%M").to_string();
        let end = if e.refused.is_some() { t!(" · recusado") } else { "" };
        (format!("{app}: {}{end}", e.command), if e.with.is_empty() { when } else { format!("{when} · {}", e.with) })
    });
    Agents { log: log.collect(), apps: all.iter().filter(|o| o.file().is_some()).map(|o| (*o, allowed.get(o.id).copied().unwrap_or_default())).collect(), server: roster::agent(), saving: false }
}

/// What most agents ask for in their settings.
fn server_text(file: &Path) -> String {
    let server = serde_json::json!({ "mcpServers": { apps::SUITE.to_lowercase(): { "command": file } } });
    serde_json::to_string_pretty(&server).unwrap_or_default()
}

impl Settings {
    pub(super) fn enter_agents(&mut self, cx: &mut Context<Self>) {
        job(cx, read, |this, now, _| this.agents = now);
    }

    pub(super) fn agents_act(&mut self, act: Act, cx: &mut Context<Self>) {
        let (id, set): (String, fn(&mut Allowed, bool)) = match &act {
            Act::AgentApp { id, .. } => (id.clone(), |a, on| *a = Allowed { on, contents: a.contents && on }),
            Act::AgentContents { id, .. } => (id.clone(), |a, on| a.contents = on && a.on),
            _ => {
                if let Some(file) = &self.agents.server {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(server_text(file)));
                    cx.emit(Note::Done(t!("Configuração copiada").into()));
                }
                return;
            }
        };
        let (Act::AgentApp { on, .. } | Act::AgentContents { on, .. }) = act else { return };
        if self.agents.saving {
            return;
        }
        let Some((_, now)) = self.agents.apps.iter_mut().find(|(o, _)| o.id == id) else { return };
        set(now, on);
        let now = *now;
        self.agents.saving = true;
        // What the page shows afterwards is what was written.
        job(cx, move || {
            door::allow(&id, now);
            read()
        }, |this, now, _| this.agents = now);
    }

    pub(super) fn agents_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let connect = SettingRow::new(t!("Conectar um agente"), Button::new("copy-agent", t!("Copiar configuração")).disabled(self.agents.server.is_none()).on_click(press(cx, Act::CopyAgent)))
            .about(if self.agents.server.is_some() { t!("Cole na lista de servidores MCP do seu agente") } else { t!("O programa de acesso não está instalado") })
            .icon(IconName::Sparkles);
        let mut rows = Vec::new();
        for (i, (app, now)) in self.agents.apps.iter().enumerate() {
            let id = app.id.to_string();
            rows.push(SettingRow::new(lang::say(app.name), Switch::new(("agent", i), lang::say(app.name), now.on).bare().on_change(pick(cx, move |on| Act::AgentApp { id: id.clone(), on }))).into_any_element());
            if app.private && now.on {
                let id = app.id.to_string();
                let label = tf!("Ler o conteúdo de {}", app.name);
                rows.push(SettingRow::new(label.clone(), Switch::new(("contents", i), label, now.contents).bare().on_change(pick(cx, move |on| Act::AgentContents { id: id.clone(), on })))
                    .about(t!("O texto vai para o agente e para o serviço que ele usa")).into_any_element());
            }
        }
        let log = self.agents.log.iter().map(|(what, when)| SettingRow::new(what.clone(), div()).about(when.clone()).into_any_element()).collect::<Vec<_>>();
        let mut groups = vec![
            setting_group(t!("Acesso"), [connect.into_any_element()], cx).into_any_element(),
            muted(t!("Um agente só usa o que estiver ligado aqui. Para apagar, usar a câmera ou o microfone, instalar, imprimir ou enviar, ele espera o seu sim na janela do aplicativo."), cx).into_any_element(),
            setting_group(t!("Aplicativos que agentes podem usar"), rows, cx).into_any_element(),
        ];
        if !log.is_empty() {
            groups.push(setting_group(t!("Feito por agentes"), log, cx).into_any_element());
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_program_can_open_the_door_for_itself() {
        for name in ["agent-app", "agent-contents", "copy-agent"] {
            assert!(Settings::INFO.command(name).is_none() && Settings::INFO.own.contains(&name), "{name}");
        }
    }

    #[test]
    fn the_configuration_names_the_program() {
        let text = server_text(Path::new(r"C:\a b\agent.exe"));
        let read: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(read["mcpServers"][apps::SUITE.to_lowercase()]["command"], r"C:\a b\agent.exe");
    }
}
