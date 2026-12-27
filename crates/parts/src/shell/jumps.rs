//! What a button of the dock opens: recent files and tasks of the app, and live pictures of its windows.

use suite::prelude::*;
use rf_win::tasklist::{self, Task};

acts! {
    Select(usize),
    Read { app: String },
    Open { app: String, item: String },
}

pub struct Jumps {
    apps: Feed<Vec<(String, Vec<Task>)>>,
    selected: Option<usize>,
}

impl EventEmitter<Note> for Jumps {}

impl Part for Jumps {
    type Act = Act;
    const INFO: Info = Info::panel("jumps", "Menu e prévias do app", IconName::ListTree, Group::Shell, 420., 520.)
        .step("1.12", "rf-win: tasklist (in use here), jumplists, dock/preview, dock/badges, dock/attention, dc_thumb")
        .moves(&["select"])
        .commands(&[
            Command::read("read", "Lists the recent files and the tasks of an app").with(r#"{"app":"code.exe"}"#),
            Command::change("open", "Opens one of them").with(r#"{"app":"code.exe","item":"C:\\projeto"}"#),
        ]);

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        job(cx, || tasklist::grouped(tasklist::tasks()), |this, read, _| this.apps = Feed::Ready(read));
        Self { apps: Feed::Loading, selected: None }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Select(app) => self.selected = Some(app),
            _ => return later(),
        }
        done()
    }
}

impl Render for Jumps {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let apps = self.apps.show(IconName::AppWindow, cx, |apps| {
            page(v_flex().children(apps.iter().enumerate().map(|(i, (_, windows))| {
                let first = windows.first();
                let name = first.and_then(|t| t.exe.as_ref()?.file_stem()).map_or_else(|| "App".into(), |s| s.to_string_lossy().into_owned());
                let about = first.map_or_else(String::new, |t| t.title.clone());
                ListRow::new(("app", i), name).icon(IconName::AppWindow).subtitle(about).selected(self.selected == Some(i))
                    .trailing(Badge::new(windows.len().to_string(), Tone::Neutral)).on_click(press(cx, Act::Select(i)))
            })))
        });
        v_flex().size_full().min_h_0().child(apps)
            .child(div().h(px(180.)).child(not_built(IconName::ListTree, "Arquivos recentes, tarefas e prévias ao vivo do app escolhido.", cx)))
    }
}
