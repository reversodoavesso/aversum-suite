//! A film of the screen, with sound.

use suite::prelude::*;

acts! {
    Area(usize),
    System(bool),
    Microphone(bool),
    Start { area: usize, system: bool, microphone: bool },
    Stop,
}

pub struct Record {
    area: usize,
    system: bool,
    microphone: bool,
}

impl EventEmitter<Note> for Record {}

impl Part for Record {
    type Act = Act;
    const INFO: Info = Info::app("record", "Gravação de tela", IconName::Video, Group::Windows, 480., 380.)
        .step("2.8", "New: Windows.Graphics.Capture and Media Foundation. WinRust's recorder (MIT or Apache-2.0) is the reference. The sound is rf-win: capture")
        .moves(&["area", "system", "microphone"])
        .commands(&[
            Command::change("start", "Starts recording: area 0 a part, 1 a window, 2 the screen").with(r#"{"area":2,"system":true,"microphone":false}"#),
            Command::change("stop", "Stops and saves the video"),
        ]);

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self { area: 2, system: true, microphone: false }
    }

    fn act(&mut self, act: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        match act {
            Act::Area(area) => self.area = area,
            Act::System(on) => self.system = on,
            Act::Microphone(on) => self.microphone = on,
            _ => return later(),
        }
        done()
    }
}

impl Render for Record {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let start = Act::Start { area: self.area, system: self.system, microphone: self.microphone };
        page(v_flex()
            .child(Segmented::new("area", ["Área", "Janela", "Tela"], self.area).on_select(pick(cx, Act::Area)))
            .child(SettingRow::new("Som do computador", Switch::new("system", "Som do computador", self.system).bare().on_change(pick(cx, Act::System))).icon(IconName::Volume2))
            .child(SettingRow::new("Microfone", Switch::new("microphone", "Microfone", self.microphone).bare().on_change(pick(cx, Act::Microphone))).icon(IconName::Mic))
            .child(row().child(Button::new("start", "Gravar").kind(ButtonKind::Primary).icon(IconName::Video).on_click(press(cx, start)))))
    }
}
