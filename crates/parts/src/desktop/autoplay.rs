//! What happens when a drive or a card is plugged in.

use suite::prelude::*;
use rf_win::autoplay::{self, Arrival};

acts! {
    Arrival(usize),
    Open { letter: char },
}

pub struct AutoPlay {
    now: Feed<String>,
}

impl EventEmitter<Note> for AutoPlay {}

impl Part for AutoPlay {
    type Act = Act;
    const INFO: Info = Info::panel("autoplay", "Ao conectar uma unidade", IconName::Usb, Group::Desktop, 420., 360.)
        .step("5.8", "rf-win: autoplay (in use here), shell_window for \"show in folder\" and programs that call explorer.exe")
        .commands(&[
            Command::change("arrival", "What a new drive does: 0 asks, 1 opens the folder, 2 nothing").with("1"),
            Command::change("open", "Opens a drive").with(r#"{"letter":"E"}"#),
        ]);

    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let read = || match autoplay::on_removable_arrival() {
            Arrival::OpenDrive => "Pelo ajuste do Windows, a suíte vai abrir a unidade.",
            Arrival::Nothing => "Pelo ajuste do Windows, a suíte não vai fazer nada.",
        };
        job(cx, read, |this, read, _| this.now = Feed::Ready(read.into()));
        Self { now: Feed::Loading }
    }

    fn act(&mut self, _: Act, _: &mut Window, _: &mut Context<Self>) -> Outcome {
        later()
    }
}

impl Render for AutoPlay {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().min_h_0().child(self.now.show(IconName::Usb, cx, |now| {
            page(v_flex()
                .child(muted(now.clone(), cx))
                .child(kit::RadioGroup::new("arrival", "Ao conectar", None).option("Perguntar").option("Abrir a pasta").option("Não fazer nada").on_select(pick(cx, Act::Arrival))))
        }))
    }
}
