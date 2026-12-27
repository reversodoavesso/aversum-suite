//! Every app, and those the user pinned.

use suite::prelude::*;
use rf_win::apps;

acts! {
    Select(usize),
    OpenSelected,
    List,
    Open { id: String },
    Pin { id: String, on: bool },
}

pub struct Start {
    search: Entity<InputState>,
    apps: Feed<Vec<apps::App>>,
    selected: Option<String>,
    _search: gpui::Subscription,
}

impl EventEmitter<Note> for Start {}

impl Start {
    fn shown(&self, cx: &gpui::App) -> Vec<apps::App> {
        let wanted = self.search.read(cx).value().to_lowercase();
        self.apps.get().into_iter().flatten().filter(|a| a.name.to_lowercase().contains(&wanted)).cloned().collect()
    }
}

impl Part for Start {
    type Act = Act;
    const INFO: Info = Info::panel("start", "Todos os apps", IconName::LayoutGrid, Group::Shell, 520., 600.)
        .step("1.16", "rf-win: apps (in use here), dock/startpins, dock/startlist")
        .moves(&["select", "open-selected"])
        .commands(&[
            Command::read("list", "Lists the installed apps with their ids"),
            Command::change("open", "Starts an app").with(r#"{"id":"Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"}"#),
            Command::change("pin", "Pins an app, or unpins it").with(r#"{"id":"Microsoft.WindowsCalculator_8wekyb3d8bbwe!App","on":true}"#),
        ]);

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        job(cx, apps::list, |this, read, _| this.apps = Feed::from(read));
        let search = text_field("Buscar app", window, cx);
        let _search = cx.observe(&search, |_, _, cx| cx.notify());
        Self { search, apps: Feed::Loading, selected: None, _search }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Select(row) => self.selected = self.shown(cx).get(row).map(|a| a.id.clone()),
            Act::OpenSelected => match self.selected.clone() {
                Some(id) => return self.act(Act::Open { id }, window, cx),
                None => return Err(Refusal::Failed("Escolha um app.".into())),
            },
            Act::List => {
                let apps = self.apps.get().ok_or_else(|| Refusal::Failed("A lista ainda está sendo lida.".into()))?;
                return Ok(apps.iter().map(|a| serde_json::json!({ "name": a.name, "id": a.id })).collect());
            }
            Act::Open { id } => {
                let app = self.apps.get().and_then(|a| a.iter().find(|a| a.id == id)).cloned();
                let app = app.ok_or_else(|| Refusal::Failed("Este app não está instalado.".into()))?;
                launch(cx, move || apps::launch(&app));
            }
            Act::Pin { .. } => return later(),
        }
        done()
    }
}

impl Render for Start {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown(cx);
        let at = self.selected.as_ref().and_then(|id| shown.iter().position(|a| a.id == *id));
        let rows = shown.iter().map(|a| vec![a.name.clone().into()]).collect();
        let list = self.apps.show(IconName::LayoutGrid, cx, |_| {
            table("apps", "Apps", &[("Nome", 0.)], rows, at, pick(cx, Act::Select)).on_open(pick(cx, |_| Act::OpenSelected))
        });
        let id = self.selected.clone().unwrap_or_default();
        column()
            .child(search_field(&self.search, "Limpar", cx))
            .child(list)
            .child(row()
                .child(Button::new("open", "Abrir").kind(ButtonKind::Primary).disabled(at.is_none()).on_click(press(cx, Act::OpenSelected)))
                .child(Button::new("pin", "Fixar").icon(IconName::Pin).disabled(at.is_none()).on_click(press(cx, Act::Pin { id, on: true }))))
    }
}
