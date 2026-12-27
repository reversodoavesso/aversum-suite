//! How the dock behaves: on which monitors, and when it gets out of the way.

use suite::prelude::*;
use rf_win::dock::monitors::{Display, displays};

acts! {
    Everywhere(bool),
    Hide(usize),
}

pub struct Bar {
    displays: Feed<Vec<Display>>,
}

impl EventEmitter<Note> for Bar {}

impl Part for Bar {
    type Act = Act;
    const INFO: Info = Info::panel("bar", "Comportamento do dock", IconName::PanelBottom, Group::Shell, 460., 460.)
        .step("1.13 1.14", "rf-win: dock/monitors (in use here), dock/fullscreen, dock/covered, dock/triggers. Its settings go to the dock's file")
        .commands(&[
            Command::change("everywhere", "Shows a dock on every monitor, or on the main one").with("true"),
            Command::change("hide", "When the dock hides: 0 never, 1 when a window covers it, 2 always").with("1"),
        ]);

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        job(cx, displays, |this, read, _| this.displays = Feed::Ready(read));
        Self { displays: Feed::Loading }
    }

    fn act(&mut self, _: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        later()
    }
}

impl Render for Bar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().min_h_0().child(self.displays.show(IconName::Monitor, cx, |displays| {
            page(v_flex()
                .child(SettingRow::new("Em todos os monitores", Switch::new("everywhere", "Em todos os monitores", false).bare().on_change(pick(cx, Act::Everywhere))).about("Hoje o dock só conhece o principal"))
                .child(SettingRow::new("Esconder", Segmented::new("hide", ["Nunca", "Se coberto", "Sempre"], 0).on_select(pick(cx, Act::Hide))).about("Em tela cheia ele sempre sai da frente"))
                .child(section_label("Monitores", cx))
                .children(displays.iter().enumerate().map(|(i, d)| {
                    let r = d.info.rect;
                    let about = format!("{} × {}, escala de {}%", r.right - r.left, r.bottom - r.top, d.info.dpi * 100 / 96);
                    SettingRow::new(format!("Monitor {}", i + 1), div().when(d.primary, |x| x.child(Badge::new("Principal", Tone::Accent)))).about(about).icon(IconName::Monitor)
                })))
        }))
    }
}
