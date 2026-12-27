//! Agents in a program that is not one window of the suite's: the dock, with its panels, and the file manager, with windows of its own.
//!
//! It declares its commands as a [`Part`](crate::Part) does, and the same rules hold. What the user has to answer is asked in a small
//! window that opens for it.

use std::time::{Duration, Instant};

use futures::{StreamExt, channel::mpsc};
use gpui::{Bounds, App, AppContext, AsyncApp, Context, Entity, IntoElement, ParentElement, Render, Styled, Task, Window, div, px, size};
use kit::{
    Answer, Palette, frame, labels,
    tokens::typography,
    v_flex,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    act::{Caller, Command, Outcome, Refusal, packed},
    consent::{Consent, Wanted, changed, height_for, question, told, too_many, too_tall},
    door::{self, No, Order},
    part::Info,
};

pub trait Desk: Sized + 'static {
    /// As [`Part::Act`](crate::Part::Act), written by the same macro.
    type Act: Clone + Serialize + DeserializeOwned + 'static;
    const INFO: Info;

    /// As [`Part::target`](crate::Part::target), and it may look at the disk.
    fn target(_act: Self::Act, _cx: &mut App) -> Task<Result<Vec<String>, Refusal>> {
        Task::ready(Ok(Vec::new()))
    }

    fn act(act: Self::Act, cx: &mut App) -> Task<Outcome>;
}

/// Lets agents in, as far as the user allows.
pub fn attend<D: Desk>(cx: &mut App) {
    let (tell, mut heard) = mpsc::unbounded::<Order>();
    door::serve(const { &D::INFO }, tell);
    let desk = cx.new(|_| Asks::default());
    cx.spawn(async move |cx| while let Some(order) = heard.next().await {
        let desk = desk.clone();
        // Each on its own: a question may wait for minutes.
        cx.spawn(async move |cx| ordered::<D>(order, desk, cx).await).detach();
    }).detach();
}

#[derive(Default)]
struct Asks {
    consent: Consent,
}

fn read<D: Desk>(name: &str, with: Value) -> Result<D::Act, Refusal> {
    serde_json::from_value(packed(name, with)).map_err(|e| Refusal::Wrong(e.to_string()))
}

async fn about<D: Desk>(order: &Order, cx: &mut AsyncApp) -> Result<Vec<String>, No> {
    let act = read::<D>(&order.name, order.with.clone())?;
    let with = serde_json::to_value(&act).unwrap_or_default()["with"].take();
    let named = cx.update(|cx| D::target(act, cx)).await?;
    Ok(if named.is_empty() { told(&with) } else { named })
}

async fn run<D: Desk>(order: Order, cx: &mut AsyncApp) {
    let Some((name, with, reply)) = order.begin() else { return };
    let done = match read::<D>(&name, with) {
        Ok(act) => cx.update(|cx| D::act(act, cx)).await,
        Err(why) => Err(why),
    };
    reply.give(done);
}

async fn ordered<D: Desk>(order: Order, desk: Entity<Asks>, cx: &mut AsyncApp) {
    let Some(command) = D::INFO.command(&order.name) else {
        let no = Refusal::Unknown(order.name.clone());
        return order.refuse(no.into());
    };
    if command.allows(Caller::Program) {
        return run::<D>(order, cx).await;
    }
    if !kit::hand::TOLD {
        return order.refuse(Refusal::NeedsUser.into());
    }
    let about = match about::<D>(&order, cx).await {
        Ok(about) => about,
        Err(no) => return order.refuse(no),
    };
    if desk.read_with(cx, |d, _| d.consent.given(command, &about)) {
        return run::<D>(order, cx).await;
    }
    // Room for all of it, or it is not asked.
    let scale = kit::style::current().text_scale();
    let place = size(px(WIDTH), px(height_for(&about, WIDTH, scale)));
    let room = cx.update(|cx| Bounds::centered(None, place, cx).size);
    if let Some(no) = too_many(about.len()).or_else(|| too_tall(&about, room, scale)).or_else(|| desk.read_with(cx, |d, _| d.consent.closed(false))) {
        return order.refuse(no);
    }
    let number = desk.update(cx, |d, _| d.consent.ask(order, command, about, None));
    let shown = cx.update(|cx| {
        let desk = desk.clone();
        kit::open_fixed(D::INFO.title(), place, cx, move |window, cx| {
            let gone = desk.clone();
            // Closing the window is a no.
            kit::before_closing(window, cx, move |_, cx| {
                gone.update(cx, |d, _| if d.consent.is(number) { d.consent.deny() });
                true
            });
            cx.new(|cx| Question::<D>::new(desk, number, cx))
        })
    });
    let Ok((window, _)) = shown else { return desk.update(cx, |d, _| d.consent.give_way()) };
    let _ = window.update(cx, |_, window, _| system::window::call_for(kit::hwnd(window)));
    let until = Instant::now() + door::QUESTION;
    while desk.read_with(cx, |d, _| d.consent.is(number)) {
        cx.background_executor().timer(Duration::from_millis(250)).await;
        desk.update(cx, |d, _| d.consent.over(number, until));
        // Taken away with the other windows of the program, which asks nobody.
        if window.update(cx, |_, _, _| ()).is_err() {
            desk.update(cx, |d, _| d.consent.lost(number));
        }
    }
    // Answered, or not asked any more.
    let _ = window.update(cx, |_, window, _| window.remove_window());
}

const WIDTH: f32 = 560.;

/// The window of one question.
struct Question<D> {
    desk: Entity<Asks>,
    number: u64,
    _of: std::marker::PhantomData<fn() -> D>,
}

impl<D: Desk> Question<D> {
    fn new(desk: Entity<Asks>, number: u64, cx: &mut Context<Self>) -> Self {
        cx.observe(&desk, |_, _, cx| cx.notify()).detach();
        Self { desk, number, _of: std::marker::PhantomData }
    }

    fn answered(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let number = self.number;
        let taken = self.desk.update(cx, |d, _| {
            if !d.consent.is(number) || d.consent.leave() {
                return None;
            }
            if answer == Answer::Cancel {
                d.consent.deny();
                return None;
            }
            d.consent.wanted.take()
        });
        // It goes before anything runs: what is done may have a question of its own, for the window in front.
        let gone = window.window_handle();
        window.remove_window();
        let Some(Wanted { order, command, about: seen, .. }) = taken else { return };
        let desk = self.desk.clone();
        // Not of this view, which goes with the window.
        cx.to_async().spawn(async move |cx| {
            while gone.update(cx, |_, _, _| ()).is_ok() {
                cx.background_executor().timer(Duration::from_millis(5)).await;
            }
            allowed::<D>(order, command, seen, answer == Answer::Always, desk, cx).await;
        }).detach();
    }
}

/// The user said yes to what they saw, so it is looked at once more.
async fn allowed<D: Desk>(order: Order, command: &'static Command, seen: Vec<String>, always: bool, desk: Entity<Asks>, cx: &mut AsyncApp) {
    if about::<D>(&order, cx).await.as_ref() != Ok(&seen) {
        return order.refuse(changed());
    }
    desk.update(cx, |d, _| d.consent.allow(command, seen, always));
    run::<D>(order, cx).await;
}

impl<D: Desk> Render for Question<D> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let title = D::INFO.title();
        let me = cx.weak_entity();
        let asked = self.desk.read(cx).consent.wanted.as_ref().filter(|w| w.number == self.number)
            .map(|wanted| question(wanted, title.into(), cx).on_answer(move |answer, window, cx| {
                let _ = me.update(cx, |this, cx| this.answered(answer, window, cx));
            }));
        let bar = typography::BODY.apply(div()).text_color(p.text_muted).truncate().child(title);
        frame(labels::user(), bar, v_flex().relative().flex_1().min_h_0().w_full().children(asked), cx)
    }
}
