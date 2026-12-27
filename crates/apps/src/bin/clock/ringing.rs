//! What shows when something rings: a small window over the others, with sound until it is answered.

use apps::ring::{Book, Ring, Snooze, now};
use gpui::{AppContext, Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, Styled, Task, Window, div, px, size};
use kit::{Button, ButtonKind, FluentBuilder as _, Palette, figure, frame, h_flex, labels, tokens::{space, typography}, v_flex};
use std::time::Duration;

/// Nobody is there: the window stays, the sound does not.
const LONGEST: Duration = Duration::from_secs(5 * 60);

struct Ringing {
    ring: Ring,
    focus: gpui::FocusHandle,
    _quiet: Task<()>,
}

impl Ringing {
    fn snooze(&mut self, minutes: i64, cx: &mut Context<Self>) {
        let Ring::Alarm { hour, minute } = self.ring else { return };
        system::sound::silence();
        cx.spawn(async move |_, cx| {
            let kept = cx.background_spawn(async move { Book::change(|b| b.snoozed.push(Snooze { at: now() + minutes * 60_000, hour, minute })) }).await;
            match kept {
                Ok(_) => cx.update(|cx| cx.quit()),
                // It has to be heard again: better now than never.
                Err(e) => {
                    eprintln!("the nap was not kept: {e}");
                    system::sound::alarm();
                }
            }
        })
        .detach();
    }
}

impl Render for Ringing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let (large, said) = match self.ring {
            Ring::Alarm { hour, minute } => (format!("{hour:02}:{minute:02}"), t!("Alarme")),
            Ring::Timer { total } => (super::text(total), t!("O tempo acabou")),
            Ring::Focus { .. } => (t!("Foco").into(), t!("O tempo de foco acabou")),
        };
        let nap = matches!(self.ring, Ring::Alarm { .. });
        let body = v_flex().flex_1().items_center().justify_center().gap(space::MD).p(space::LG)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| if e.keystroke.key == "escape" { cx.quit() }))
            .child(typography::BODY.apply(div()).text_color(p.text_muted).child(said))
            .child(figure(large))
            .child(h_flex().gap(space::SM).pt(space::SM)
                .when(nap, |d| d
                    .child(Button::new("nap-5", t!("Mais 5 min")).on_click(cx.listener(|this, _, _, cx| this.snooze(5, cx))))
                    .child(Button::new("nap-10", t!("Mais 10 min")).on_click(cx.listener(|this, _, _, cx| this.snooze(10, cx)))))
                .child(Button::new("stop", t!("Parar")).kind(ButtonKind::Primary).on_click(cx.listener(|_, _, _, cx| cx.quit()))));
        frame(labels::user(), div().child(t!("Relógio")), body, cx)
    }
}

pub fn run(ring: Ring) {
    kit::run(move |cx| {
        kit::open(t!("Relógio"), size(px(420.), px(250.)), cx, move |window, cx| {
            let hwnd = kit::hwnd(window);
            let _ = system::window::set_topmost(hwnd, true);
            // The end of quiet time is said once: it is not an alarm.
            if matches!(ring, Ring::Focus { .. }) { system::sound::notify() } else { system::sound::alarm() }
            cx.new(|cx: &mut Context<Ringing>| Ringing {
                ring,
                focus: cx.focus_handle(),
                _quiet: cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(LONGEST).await;
                    system::sound::silence();
                }),
            })
        })
        .expect("the window opens");
    });
}
