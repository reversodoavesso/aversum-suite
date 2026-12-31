//! The window around a part: its frame, the questions and the notices.

use gpui::{
    App, AppContext, Context, Div, Entity, EntityId, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString, Styled, Subscription, Task, Window, div,
    px, size,
};
use kit::{
    Answer, Badge, Button, Dialog, IconName, MenuButton, MenuItem, Palette, ScrollArea, Toasts, Tone, frame, h_flex, labels,
    tokens::{space, typography},
    v_flex,
};
use futures::{StreamExt, channel::mpsc};
use system::single_instance::{Role, acquire_app, serve_app};
use serde_json::Value;

use crate::{
    place::Place,
    act::{Caller, Command, Refusal, Risk, packed},
    consent::{Consent, Wanted, changed, question as question_of, told as told_by, too_many, too_tall},
    door::{self, No},
    part::{Note, Part},
};

struct Host<P: Part> {
    part: Entity<P>,
    toasts: Entity<Toasts>,
    asking: Option<(&'static Command, Value)>,
    consent: Consent,
    /// A question is on the screen, and the part knows it.
    over: bool,
    /// What had the keyboard before a program's question, for when nobody answers it.
    before: Option<FocusHandle>,
    /// As the taskbar shows it.
    title: SharedString,
    /// Available update or pending restart notice from `updates.json` / `setup.exe`.
    update: Option<crate::updates::Notice>,
    _notes: Subscription,
}

/// Close a window as its own button does, without asking the part again: for one that already asked.
pub fn close<P: Part>(window: &mut Window) {
    Place::of(window.window_bounds()).write(P::INFO.id);
    window.remove_window();
}

impl<P: Part> Host<P> {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let part = cx.new(|cx| P::new(window, cx));
        let _notes = cx.subscribe(&part, |this: &mut Self, _, note: &Note, cx| {
            match note {
                Note::Refused(why) => this.toasts.update(cx, |t, cx| t.show(why.text(), Tone::Warning, cx)),
                Note::Done(what) => this.toasts.update(cx, |t, cx| t.show(what.clone(), Tone::Success, cx)),
                Note::Ask(command, act) => this.asking = Some((command, act.clone())),
            }
            cx.notify();
        });
        let (leaving, me) = (part.clone(), cx.weak_entity());
        kit::before_closing(window, cx, move |window, cx| {
            let goes = leaving.update(cx, |part, cx| part.leave(window, cx));
            if goes {
                Place::of(window.window_bounds()).write(P::INFO.id);
            } else {
                let _ = me.update(cx, |this, cx| {
                    if this.consent.wanted.is_some() {
                        this.give_back(window, cx);
                    }
                    this.consent.give_way();
                    cx.notify();
                });
            }
            goes
        });
        // The part changes its title with what it shows, and is drawn without its window being drawn.
        cx.observe_in(&part, window, |this, _, window, cx| this.name(window, cx)).detach();
        if P::INFO.built && !P::INFO.bare && P::INFO.id != "setup" {
            cx.spawn(async move |this, cx| {
                let started = cx.background_spawn(async { crate::updates::started_version().map(str::to_owned) }).await;
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                cx.background_spawn(async { crate::updates::trigger_background_check() }).await;
                loop {
                    let s = started.clone();
                    let notice = cx.background_spawn(async move { crate::updates::current_notice(s.as_deref()) }).await;
                    let alive = this.update(cx, |this, cx| {
                        if this.update != notice {
                            this.update = notice;
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                    cx.background_executor().timer(std::time::Duration::from_secs(60)).await;
                }
            })
            .detach();
        }
        Self { part, toasts: cx.new(|_| Toasts::new(t!("Fechar"))), asking: None, consent: Consent::default(), over: false, before: None, title: P::INFO.title().into(), update: None, _notes }
    }

    /// What the question says a request is about, and where in the part it would happen.
    fn about(&self, order: &door::Order, cx: &mut Context<Self>) -> Result<(Vec<String>, Option<EntityId>), No> {
        let act = P::read(packed(&order.name, order.with.clone()))?;
        let told = self.part.update(cx, |part, cx| part.target(&act, cx))?;
        let place = self.part.read(cx).place(&act, cx);
        Ok((if told.is_empty() { told_by(&serde_json::to_value(&act).unwrap_or_default()["with"]) } else { told }, place))
    }

    /// What the part reads before it can tell or do this.
    fn first(&self, order: &door::Order, cx: &mut Context<Self>) -> Result<(P::Act, Option<Task<()>>), Refusal> {
        let act = P::read(packed(&order.name, order.with.clone()))?;
        let task = self.part.update(cx, |part, cx| part.prepare(&act, cx));
        Ok((act, task))
    }

    /// The keyboard goes back to what had it, when a question leaves without an answer. The dialog does it when there is one.
    fn give_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.before.take() {
            before.focus(window, cx);
        }
    }

    /// A program asks for something the door let through: do it, or ask the user first.
    fn ordered(&mut self, order: door::Order, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = P::INFO.command(&order.name) else { return order.settle(|name, _| Err(Refusal::Unknown(name.into()))) };
        match self.first(&order, cx) {
            Err(why) => order.refuse(why.into()),
            Ok((act, None)) => self.weigh(order, command, act, window, cx),
            Ok((act, Some(first))) => cx.spawn_in(window, async move |this, cx| {
                first.await;
                let _ = this.update_in(cx, |this, window, cx| this.weigh(order, command, act, window, cx));
            }).detach(),
        }
    }

    fn weigh(&mut self, order: door::Order, command: &'static Command, act: P::Act, window: &mut Window, cx: &mut Context<Self>) {
        if command.allows(Caller::Program) {
            if !P::INFO.closed && matches!(command.risk, Risk::Read)
                && !order.is_late()
                && let Some(job) = self.part.read(cx).background_read(act.clone())
            {
                if let Some((_, _, reply)) = order.begin() {
                    cx.background_spawn(async move { reply.give(job()) }).detach();
                }
                return;
            }
            if !P::INFO.closed && !order.is_late()
                && let Some(task) = self.part.update(cx, |part, cx| part.background_obey(act, window, cx))
            {
                if let Some((_, _, reply)) = order.begin() {
                    cx.spawn(async move |_, _| reply.give(task.await)).detach();
                }
                return;
            }
            return order.settle(|name, with| self.part.update(cx, |part, cx| part.order(name, with, window, cx)));
        }
        if !kit::hand::TOLD {
            return order.refuse(Refusal::NeedsUser.into());
        }
        let (about, place) = match self.about(&order, cx) {
            Ok(about) => about,
            Err(no) => return order.refuse(no),
        };
        if self.consent.given(command, &about) {
            return order.settle(|name, with| self.part.update(cx, |part, cx| part.obey(name, with, window, cx)));
        }
        let no = too_many(about.len())
            .or_else(|| too_tall(&about, window.viewport_size(), kit::style::current().text_scale()))
            .or_else(|| self.consent.closed(self.asking.is_some() || kit::dialog_open(window, cx)));
        if let Some(no) = no {
            return order.refuse(no);
        }
        self.before = window.focused(cx);
        let number = self.consent.ask(order, command, about, place);
        cx.spawn_in(window, async move |this, cx| {
            let until = std::time::Instant::now() + door::QUESTION;
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                let stays = this.update_in(cx, |this, window, cx| {
                    if this.consent.over(number, until) {
                        this.give_back(window, cx);
                        cx.notify();
                    }
                    this.consent.is(number)
                });
                if !stays.unwrap_or(false) {
                    return;
                }
            }
        }).detach();
        system::window::call_for(kit::hwnd(window));
        cx.notify();
    }

    /// The user answered a program's request, the one of this number.
    fn answered(&mut self, number: u64, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        // The dialog gave the keyboard back.
        self.before = None;
        if !self.consent.is(number) || self.consent.leave() {
            return;
        }
        if answer == Answer::Cancel {
            return self.consent.deny();
        }
        let Some(wanted) = self.consent.wanted.take() else { return };
        match self.first(&wanted.order, cx) {
            Err(why) => wanted.order.refuse(why.into()),
            Ok((_, None)) => self.allowed(wanted, answer, window, cx),
            Ok((_, Some(first))) => cx.spawn_in(window, async move |this, cx| {
                first.await;
                let _ = this.update_in(cx, |this, window, cx| this.allowed(wanted, answer, window, cx));
            }).detach(),
        }
    }

    fn allowed(&mut self, wanted: Wanted, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let Wanted { order, command, about, place, .. } = wanted;
        if self.about(&order, cx) != Ok((about.clone(), place)) {
            return order.refuse(changed());
        }
        self.consent.allow(command, about, answer == Answer::Always);
        if !order.is_late()
            && let Ok(act) = P::read(packed(&order.name, order.with.clone()))
            && let Some(task) = self.part.update(cx, |part, cx| part.background_obey(act, window, cx))
        {
            if let Some((_, _, reply)) = order.begin() {
                cx.spawn(async move |_, _| reply.give(task.await)).detach();
            }
            return;
        }
        order.settle(|name, with| self.part.update(cx, |part, cx| part.obey(name, with, window, cx)));
    }

    /// Alt+Tab, the taskbar and the dock tell windows of one app apart by what is open in them.
    fn name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.part.read(cx).title(cx);
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
            cx.notify();
        }
    }

    /// The keys that mean the same everywhere. A part that uses one for something else takes it first.
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        match e.keystroke.key.as_str() {
            _ if m.alt || m.shift || m.platform => return,
            "w" if m.control => {
                if self.part.update(cx, |part, cx| part.leave(window, cx)) {
                    close::<P>(window);
                }
            }
            "f" if m.control => {
                let Some(field) = self.part.read(cx).search(cx) else { return };
                field.update(cx, |f, cx| f.focus(window, cx));
            }
            "f5" if !m.control => self.part.update(cx, |part, cx| part.reload(window, cx)),
            "f11" if !m.control => window.toggle_fullscreen(),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl<P: Part> Render for Host<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let over = self.asking.is_some() || self.consent.wanted.is_some();
        if std::mem::replace(&mut self.over, over) != over {
            self.part.update(cx, |part, cx| part.covered(over, window, cx));
        }
        let update_badge = self.update.as_ref().map(|notice| {
            let version = notice.version.clone();
            if notice.ready {
                let part = self.part.clone();
                Button::new("suite-update-restart", tf!("Reiniciar ({})", version))
                    .compact()
                    .icon(IconName::RotateCw)
                    .on_click(move |_, window, cx| {
                        if part.update(cx, |part, cx| part.leave(window, cx)) {
                            crate::updates::relaunch_self();
                            close::<P>(window);
                        }
                    })
                    .into_any_element()
            } else {
                let mut items = vec![
                    MenuItem::new(t!("Atualizar agora")).icon(IconName::Download).on_click(|_, _, cx| {
                        cx.background_spawn(async { crate::updates::open_updates(true) }).detach();
                    }),
                    MenuItem::new(t!("Ver o que mudou")).icon(IconName::RefreshCw).on_click(|_, _, cx| {
                        cx.background_spawn(async { crate::updates::open_updates(false) }).detach();
                    }),
                ];
                if !notice.release_url.is_empty() {
                    let url = notice.release_url.clone();
                    items.push(MenuItem::new(t!("Abrir no GitHub")).icon(IconName::ExternalLink).on_click(move |_, _, cx| {
                        cx.open_url(&url);
                    }));
                }
                MenuButton::new("suite-update-menu", tf!("Atualizar {}", version), items)
                    .compact()
                    .icon(IconName::Download)
                    .into_any_element()
            }
        });
        let bar = h_flex().gap(space::SM)
            .child(typography::BODY.apply(div()).text_color(p.text_muted).truncate().child(self.title.clone()))
            .children((!P::INFO.built).then(|| Badge::new(t!("Em construção"), Tone::Neutral)))
            .children(update_badge);
        let question = self.asking.clone().map(|(command, act)| {
            let me = cx.entity();
            let lost = match command.risk {
                Risk::Destructive(text) | Risk::Reaches(text) => lang::say(text),
                Risk::Read | Risk::Change => "",
            };
            Dialog::new("suite-question", t!("Continuar?"), t!("Continuar")).text(lost).cancel(t!("Cancelar")).danger().on_answer(move |answer, window, cx| {
                me.update(cx, |this, cx| {
                    this.asking = None;
                    if answer == Answer::Confirm
                        && let Ok(act) = P::read(act.clone())
                    {
                        this.part.update(cx, |part, cx| part.settle(act, window, cx));
                    }
                    cx.notify();
                });
            })
        });
        let asked = self.consent.wanted.as_ref().map(|wanted| {
            let (me, number) = (cx.entity(), wanted.number);
            question_of(wanted, P::INFO.title().into(), cx).on_answer(move |answer, window, cx| me.update(cx, |this, cx| this.answered(number, answer, window, cx)))
        });
        let body = v_flex().flex_1().min_h_0().on_key_down(cx.listener(Self::key)).child(self.part.clone()).children(question).children(asked).child(self.toasts.clone());
        if P::INFO.bare {
            return body.size_full().into_any_element();
        }
        if kit::titled_by_system(window) {
            return kit::plain_frame(body, cx).into_any_element();
        }
        frame(labels::user(), bar, body, cx).into_any_element()
    }
}

/// Open `P` in a window of its own.
pub fn open<P: Part>(cx: &mut App) -> gpui::Result<Entity<P>> {
    let (w, h) = P::INFO.size;
    let place = Place::read(P::INFO.id, cx);
    let (_, host) = kit::open_at(P::INFO.title(), size(px(w), px(h)), place, cx, |window, cx| cx.new(|cx| Host::<P>::new(window, cx)))?;
    Ok(host.read(cx).part.clone())
}

/// The name one copy of a program is known by. One with data of its own is a test, and runs beside the user's.
pub(crate) fn known(id: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    match std::env::var_os("SUITE_DATA_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => {
            let mut hash = DefaultHasher::new();
            dir.hash(&mut hash);
            format!("suite-{id}-{:x}", hash.finish())
        }
        None => format!("suite-{id}"),
    }
}

/// The whole of a program made of one part. Its arguments go to [`Part::begin`], or to the copy that runs when [`Part::share`] says so.
pub fn run<P: Part>() {
    crate::common::translate_borrowed();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--commands-json") {
        println!("{}", serde_json::to_string_pretty(&P::INFO.schema()).unwrap_or_else(|_| "{}".into()));
        return;
    }
    let cli_do = match crate::act::parse_cli_do(&args) {
        Ok(Some(call)) => match P::INFO.check_cli_call(&call) {
            Ok(_) => Some(call),
            Err(why) => {
                eprintln!("{}", why.text());
                std::process::exit(2);
            }
        },
        Ok(None) => None,
        Err(why) => {
            eprintln!("{}", why.text());
            std::process::exit(2);
        }
    };
    let name = known(P::INFO.id);
    let shared = P::share(&args);
    let _guard = match shared.as_ref().map(|told| acquire_app(&name, told)) {
        Some(Role::Forwarded) => return,
        Some(Role::Primary(guard)) => Some(guard),
        None => None,
    };
    kit::run(move |cx| {
        let (w, h) = P::INFO.size;
        let place = Place::read(P::INFO.id, cx);
        kit::open_at(P::INFO.title(), size(px(w), px(h)), place, cx, |window, cx| {
            let host = cx.new(|cx| Host::<P>::new(window, cx));
            let part = host.read(cx).part.clone();
            part.update(cx, |part, cx| part.begin(args, window, cx));
            if let Some(call) = cli_do {
                let res = part.update(cx, |part, cx| part.order(&call.name, call.with, window, cx));
                match res {
                    Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap_or_else(|_| "null".into())),
                    Err(e) => {
                        eprintln!("{}", e.text());
                        std::process::exit(1);
                    }
                }
                cx.quit();
                return host;
            }
            host.update(cx, |host, cx| host.name(window, cx));
            if P::INFO.built && !P::INFO.closed {
                let (tell, mut heard) = mpsc::unbounded::<door::Order>();
                door::serve(&P::INFO, tell);
                host.update(cx, |_, cx| {
                    cx.spawn_in(window, async move |this, cx| while let Some(order) = heard.next().await {
                        if this.update_in(cx, |this, window, cx| this.ordered(order, window, cx)).is_err() {
                            return;
                        }
                    }).detach();
                });
            }
            if shared.is_some() {
                let (tell, mut heard) = mpsc::unbounded();
                serve_app(&name, move |told| {
                    let _ = tell.unbounded_send(told);
                });
                part.update(cx, |_, cx| {
                    cx.spawn_in(window, async move |this, cx| while let Some(told) = heard.next().await {
                        let gone = this.update_in(cx, |this, window, cx| {
                            system::window::bring_to_front(kit::hwnd(window));
                            window.activate_window();
                            this.again(told, window, cx);
                            cx.notify();
                        });
                        if gone.is_err() {
                            return;
                        }
                    }).detach();
                });
            }
            host
        })
        .expect("the window opens");
    });
}

/// A body that scrolls when it is taller than its room.
pub fn page(content: Div) -> impl IntoElement {
    v_flex().size_full().min_h_0().child(ScrollArea::new("page", content.p(space::LG).gap(space::MD)))
}

/// A body that keeps to its room, for a part with a list that scrolls by itself.
pub fn column() -> Div {
    v_flex().size_full().min_h_0().p(space::LG).gap(space::MD)
}
