//! Win+P: what the monitors show.

use suite::prelude::*;
use rf_win::dock::monitors::{Display, displays};

acts! {
    Read,
    Show(usize),
}

pub struct Displays {
    displays: Feed<Vec<Display>>,
}

impl EventEmitter<Note> for Displays {}

impl Part for Displays {
    type Act = Act;
    const INFO: Info = Info::panel("displays", "Monitores", IconName::Monitor, Group::Windows, 380., 420.)
        .step("2.10", "rf-win: dock/monitors (in use here). New: SetDisplayConfig, with the way back if the user does not answer in 15 seconds")
        .commands(&[
            Command::read("read", "Lists the monitors with size and scale"),
            Command::change("show", "0 this screen only, 1 duplicate, 2 extend, 3 the second screen only").with("2"),
        ]);

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        job(cx, displays, |this, read, _| this.displays = Feed::Ready(read));
        Self { displays: Feed::Loading }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Read => Ok(self.displays.get().into_iter().flatten().map(|d| {
                let r = d.info.rect;
                serde_json::json!({ "name": d.name, "primary": d.primary, "width": r.right - r.left, "height": r.bottom - r.top, "dpi": d.info.dpi })
            }).collect()),
            Act::Show(_) => later(),
        }
    }
}

impl Render for Displays {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const WAYS: [(&str, IconName); 4] =
            [("Só nesta tela", IconName::Monitor), ("Duplicar", IconName::Copy), ("Estender", IconName::Columns2), ("Só na segunda tela", IconName::Projector)];
        let count = self.displays.get().map_or(0, Vec::len);
        page(v_flex()
            .child(muted(if count == 1 { "Um monitor ligado".to_string() } else { format!("{count} monitores ligados") }, cx))
            .children(WAYS.iter().enumerate().map(|(i, &(name, icon))| ListRow::new(("way", i), name).icon(icon).on_click(press(cx, Act::Show(i))))))
    }
}
