//! Alarms, a timer, a stopwatch, and time without notices. They go on with the window closed: `apps::ring` keeps them.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[macro_use]
extern crate lang;

mod ringing;

use system::{Need, offers};
use apps::ring::{self, Alarm, Book, Focus, Timer, now};
use kit::{Banner, Chips, InputEvent, Progress, ScrollArea, Stepper, Tabs, empty_state, figure, text_input};
use std::time::Duration;
use suite::prelude::*;

acts! {
    Page(usize),
    Day(usize),
    Add,
    Alarm { time: String, days: Vec<usize> },
    AlarmOn { id: i64, on: bool },
    AlarmRemove { id: i64 },
    Minutes(i64),
    Timer { minutes: i64 },
    TimerPause,
    TimerStop,
    WatchRun,
    WatchPause,
    WatchLap,
    WatchReset,
    FocusMinutes(i64),
    Focus { minutes: i64 },
    FocusEnd,
    Read,
}

const MINUTE: i64 = 60_000;
/// From Monday, as the alarms keep them.
fn days() -> [String; 7] {
    std::array::from_fn(|i| lang::dates::capital(lang::dates::day_short(i).trim_end_matches('.')))
}
/// A day: longer is an alarm.
const LONGEST: i64 = 24 * 60;

/// "1:02:03" or "02:03". What is left of a second counts as one, so that a timer shows its last second.
pub fn text(ms: i64) -> String {
    let s = (ms.max(0) + 999) / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

/// "02:03,4"
fn tenths(ms: i64) -> String {
    let whole = ms / 1000;
    format!("{},{}", text(whole * 1000), ms % 1000 / 100)
}

/// "7:30", "0730", "730" or "7".
fn hour(typed: &str) -> Option<(u8, u8)> {
    let typed = typed.trim();
    let (h, m) = match typed.split_once([':', 'h', '.']) {
        Some((h, m)) => (h, if m.is_empty() { "0" } else { m }),
        None if typed.is_ascii() && typed.len() > 2 => typed.split_at(typed.len() - 2),
        None => (typed, "0"),
    };
    Some((h.parse().ok().filter(|h| *h < 24)?, m.parse().ok().filter(|m| *m < 60)?))
}

fn on_days(on: &[bool; 7]) -> String {
    match on {
        [false, false, false, false, false, false, false] => t!("Uma vez").into(),
        [true, true, true, true, true, true, true] => t!("Todo dia").into(),
        [true, true, true, true, true, false, false] => t!("Dias de semana").into(),
        [false, false, false, false, false, true, true] => t!("Fim de semana").into(),
        some => days().iter().zip(some).filter(|(_, on)| **on).map(|(d, _)| d.to_lowercase()).collect::<Vec<_>>().join(", "),
    }
}

fn wait(ms: i64) -> String {
    let m = (ms + MINUTE - 1) / MINUTE;
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, m) => tf!("em {m} min"),
        (0, h, 0) => tf!("em {h} h"),
        (0, h, m) => tf!("em {h} h {m} min"),
        (1, ..) => t!("em 1 dia").into(),
        (d, ..) => tn!(d, "em 1 dia", "em {d} dias"),
    }
}

pub struct Clock {
    page: usize,
    book: Book,
    /// Why the alarms cannot be read.
    problem: Option<String>,
    /// Without the dock, nothing rings once this window is closed.
    dock: bool,
    time: Entity<InputState>,
    days: [bool; 7],
    minutes: i64,
    focus: i64,
    /// A focus is on its way, and the notices are not held back yet.
    starting: bool,
    /// The window closes as soon as the notices are back.
    leaving: bool,
    _tick: gpui::Task<()>,
}

impl EventEmitter<Note> for Clock {}

impl Clock {
    /// Once a second, and faster while the tenths of the stopwatch show.
    async fn tick(this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp) {
        let mut turn = 0u32;
        loop {
            let Ok(fast) = this.update(cx, |this, _| this.page == 2 && this.book.watch.running()) else { return };
            if !fast || turn % 10 == 0 {
                // An alarm that rang is off now, and another window may have changed something.
                let book = cx.background_executor().spawn(async { (Book::load(), apps::dock_runs()) }).await;
                let told = this.update(cx, |this, cx| {
                    this.dock = book.1;
                    match book.0 {
                        Ok(book) => (this.book, this.problem) = (book, None),
                        Err(e) => this.problem = Some(e.to_string()),
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            } else if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
            turn = turn.wrapping_add(1);
            cx.background_executor().timer(Duration::from_millis(if fast { 100 } else { 1000 - now().rem_euclid(1000) as u64 })).await;
        }
    }

    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Book) + Send + 'static) {
        job(cx, move || Book::change(f), |this, done, cx| match done {
            Ok((book, ())) => this.book = book,
            Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("Não foi guardado: {e}").into()))),
        });
    }

    fn alarm(&mut self, hour: u8, minute: u8, days: [bool; 7], cx: &mut Context<Self>) {
        let at = now();
        self.change(cx, move |b| {
            b.alarms.push(Alarm { id: at, hour, minute, days, on: true, since: at });
            b.alarms.sort_by_key(|a| (a.hour, a.minute));
        });
    }
}

impl Part for Clock {
    type Act = Act;
    const INFO: Info = Info::app("clock", m!("Relógio"), IconName::Clock, Group::Apps, 520., 600.)
        .step("4.13", "apps::ring, which the dock keeps too")
        .moves(&["page", "day", "add", "minutes", "focus-minutes"])
        .commands(&[
            Command::read("read", "Reads the alarms, the timer, the stopwatch and the time without notices"),
            Command::change("alarm", "Sets an alarm. Days count from 0, Monday; with none it rings once").with(r#"{"time":"07:30","days":[0,1,2,3,4]}"#),
            Command::change("alarm-on", "Turns an alarm on or off").with(r#"{"id":1,"on":true}"#),
            Command::change("alarm-remove", "Removes an alarm").with(r#"{"id":1}"#),
            Command::change("timer", "Starts a timer, in the place of the one that runs").with(r#"{"minutes":10}"#),
            Command::change("timer-pause", "Stops the timer for a while, or lets it go on"),
            Command::change("timer-stop", "Ends the timer without a ring"),
            Command::change("watch-run", "Starts the stopwatch"),
            Command::change("watch-pause", "Stops the stopwatch"),
            Command::change("watch-lap", "Marks the stopwatch's time"),
            Command::change("watch-reset", "Puts the stopwatch back to zero"),
            Command::change("focus", "Holds notices back for some minutes").with(r#"{"minutes":25}"#),
            Command::change("focus-end", "Lets notices show again"),
        ])
        .built();

    /// What rings has a window of its own, and never comes here.
    fn share(_: &[std::ffi::OsString]) -> Option<String> {
        Some(String::new())
    }

    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        ring::keep();
        let time = text_field("07:30", window, cx);
        cx.subscribe_in(&time, window, |this: &mut Self, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => this.send(Act::Add, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Self { page: 0, book: Book::default(), problem: None, dock: true, time, days: [false; 7], minutes: 10, focus: 25, starting: false, leaving: false, _tick: cx.spawn(async move |this, cx| Self::tick(this, cx).await) }
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::Page(page) => {
                let page = page.min(if offers(Need::Quiet) { 3 } else { 2 });
                self.page = page;
                // The pace is another one on the page of the stopwatch.
                self._tick = cx.spawn(async move |this, cx| Self::tick(this, cx).await);
            }
            Act::Day(day) => self.days[day.min(6)] ^= true,
            Act::Add => {
                let (h, m) = hour(&self.time.read(cx).value()).ok_or(Refusal::Failed(t!("Escreva a hora assim: 07:30.").into()))?;
                self.alarm(h, m, self.days, cx);
                self.days = [false; 7];
                self.time.update(cx, |t, cx| t.set_value("", window, cx));
            }
            Act::Alarm { time, days } => {
                let (h, m) = hour(&time).ok_or(Refusal::Wrong("the time is written as 07:30".into()))?;
                let mut on = [false; 7];
                for day in days {
                    *on.get_mut(day).ok_or(Refusal::Wrong("days go from 0 to 6".into()))? = true;
                }
                self.alarm(h, m, on, cx);
            }
            Act::AlarmOn { id, on } => self.change(cx, move |b| {
                if let Some(a) = b.alarms.iter_mut().find(|a| a.id == id) {
                    (a.on, a.since) = (on, now());
                }
            }),
            Act::AlarmRemove { id } => self.change(cx, move |b| b.alarms.retain(|a| a.id != id)),
            Act::Minutes(minutes) => self.minutes = minutes,
            Act::Timer { minutes } => {
                let total = minutes.clamp(1, LONGEST) * MINUTE;
                self.change(cx, move |b| b.timer = Some(Timer { total, ends: now() + total, left: None }));
            }
            Act::TimerPause => self.change(cx, |b| {
                if let Some(t) = &mut b.timer {
                    match t.left.take() {
                        Some(left) => t.ends = now() + left,
                        None => t.left = Some(t.left(now())),
                    }
                }
            }),
            Act::TimerStop => self.change(cx, |b| b.timer = None),
            Act::WatchRun => {
                self.change(cx, |b| b.watch.run(now()));
                self.book.watch.run(now());
                self._tick = cx.spawn(async move |this, cx| Self::tick(this, cx).await);
            }
            Act::WatchPause => self.change(cx, |b| b.watch.pause(now())),
            Act::WatchLap => self.change(cx, |b| {
                let passed = b.watch.passed(now());
                b.watch.laps.push(passed);
            }),
            Act::WatchReset => self.change(cx, |b| b.watch = Default::default()),
            Act::FocusMinutes(minutes) => self.focus = minutes,
            Act::Focus { .. } if !offers(Need::Quiet) => return Err(Refusal::Wrong("this system cannot hold notices back".into())),
            Act::Focus { .. } if self.leaving => {}
            Act::Focus { minutes } => {
                self.starting = true;
                let long = minutes.clamp(1, LONGEST) * MINUTE;
                job(cx, move || {
                    let was_quiet = !system::toasts::mute::banners_enabled();
                    // Written first: if this program ends here, the notices still come back.
                    let (book, _) = Book::change(|b| {
                        let before = b.focus.map_or(was_quiet, |f| f.was_quiet);
                        b.focus = Some(Focus { from: now(), until: now() + long, was_quiet: before });
                    })?;
                    Ok::<_, std::io::Error>((book, system::toasts::mute::set_banners_enabled(false)))
                }, |this, done, cx| {
                    this.starting = false;
                    match done {
                        Ok((book, quiet)) => {
                            this.book = book;
                            if !quiet {
                                cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não deixou segurar os avisos. O tempo está contando.").into())));
                            }
                        }
                        Err(e) => cx.emit(Note::Refused(Refusal::Failed(tf!("Não foi guardado: {e}").into()))),
                    }
                });
            }
            Act::FocusEnd => self.change(cx, |b| {
                if let Some(f) = b.focus.take() && !f.was_quiet {
                    system::toasts::mute::set_banners_enabled(true);
                }
            }),
            Act::Read if self.problem.is_some() => return failed(self.unread()),
            Act::Read => return Ok(serde_json::to_value(&self.book).unwrap_or_default()),
        }
        done()
    }

    /// The dock ends a focus whose clock is closed. Without one the focus ends here, or no program would show a notice any more.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if offers(Need::Dock) || !offers(Need::Quiet) {
            return true;
        }
        if !self.leaving {
            self.leaving = true;
            cx.spawn_in(window, async move |this, cx| {
                // One that is just starting would hold them back after they were given back.
                let known = loop {
                    match this.update_in(cx, |this, _, _| (this.starting, this.book.focus)) {
                        Ok((true, _)) => cx.background_executor().timer(Duration::from_millis(50)).await,
                        Ok((false, known)) => break known,
                        Err(_) => return,
                    }
                };
                cx.background_executor().spawn(async move { ring::leave_focus(known) }).await;
                let _ = this.update_in(cx, |_, window, _| suite::close::<Self>(window));
            }).detach();
        }
        false
    }
}

impl Clock {
    fn unread(&self) -> String {
        let file = apps::data_dir().join("clock.json");
        tf!("O arquivo {} está danificado ou não abre: {}", file.display(), self.problem.as_deref().unwrap_or_default())
    }

    fn alarms(&self, cx: &mut Context<Self>) -> gpui::Div {
        let typed = self.time.read(cx).value();
        let new = v_flex().flex_shrink_0().gap(space::SM)
            .child(h_flex().gap(space::SM)
                .child(div().w(px(110.)).child(text_input(&self.time, cx)))
                .child(Button::new("add", t!("Novo alarme")).kind(ButtonKind::Primary).icon(IconName::Plus).disabled(hour(&typed).is_none()).on_click(press(cx, Act::Add))))
            .child(Chips::new("days", t!("Dias da semana"), days().into_iter().zip(self.days)).on_toggle(pick(cx, Act::Day)));
        let now = now();
        let rows: Vec<_> = self.book.alarms.iter().map(|a| {
            let id = a.id;
            let when = a.wait(now).map_or(on_days(&a.days), |w| format!("{}, {}", on_days(&a.days), wait(w)));
            h_flex().gap(space::MD).py(space::XS)
                .child(v_flex().flex_1().min_w_0()
                    .child(kit::tokens::typography::TITLE.apply(div()).when(!a.on, |d| d.text_color(kit::Palette::get(cx).text_muted)).child(lang::dates::time(a.hour, a.minute)))
                    .child(muted(when, cx)))
                .child(Switch::new(("alarm-on", id as usize), tf!("Alarme das {}", lang::dates::time(a.hour, a.minute)), a.on).bare().on_change(pick(cx, move |on| Act::AlarmOn { id, on })))
                .child(IconButton::new(("alarm-remove", id as usize), IconName::Trash, t!("Apagar o alarme")).on_click(press(cx, Act::AlarmRemove { id })))
        }).collect();
        let list = if rows.is_empty() {
            v_flex().flex_1().child(empty_state(IconName::Bell, t!("Nenhum alarme"), t!("Escreva a hora e escolha os dias. Sem dias, toca uma vez."), cx))
        } else {
            v_flex().flex_1().min_h_0().child(ScrollArea::new("alarms", v_flex().gap(space::XS).children(rows)))
        };
        v_flex().flex_1().min_h_0().gap(space::MD).child(new).child(list)
            .when(self.dock, |d| d.child(muted(t!("Tocam com o relógio fechado, com o PC ligado e acordado."), cx)))
    }

    fn timer(&self, cx: &mut Context<Self>) -> gpui::Div {
        let middle = v_flex().flex_1().items_center().justify_center().gap(space::LG);
        let Some(t) = self.book.timer else {
            let quick = h_flex().gap(space::SM).children([1, 5, 10, 25, 60].map(|m| {
                Button::new(("quick", m as usize), if m == 60 { "1 h".into() } else { format!("{m} min") }).on_click(press(cx, Act::Timer { minutes: m }))
            }));
            return middle.child(quick)
                .child(h_flex().gap(space::SM)
                    .child(Stepper::new("minutes", t!("Minutos"), self.minutes, 1..=LONGEST).unit("min").on_change(pick(cx, Act::Minutes)))
                    .child(Button::new("timer", t!("Iniciar")).kind(ButtonKind::Primary).icon(IconName::Play).on_click(press(cx, Act::Timer { minutes: self.minutes }))));
        };
        let left = t.left(now());
        let paused = t.left.is_some();
        middle.child(figure(text(left)))
            .child(div().w(px(260.)).child(Progress::new("timer-left", t!("Tempo que falta"), left as f32 / t.total.max(1) as f32)))
            .child(h_flex().gap(space::SM)
                .child(Button::new("timer-pause", if paused { t!("Continuar") } else { t!("Pausar") }).kind(ButtonKind::Primary).icon(if paused { IconName::Play } else { IconName::Pause }).on_click(press(cx, Act::TimerPause)))
                .child(Button::new("timer-stop", t!("Cancelar")).on_click(press(cx, Act::TimerStop))))
    }

    fn watch(&self, cx: &mut Context<Self>) -> gpui::Div {
        let w = &self.book.watch;
        let passed = w.passed(now());
        let main = if w.running() {
            Button::new("watch-pause", t!("Pausar")).icon(IconName::Pause).on_click(press(cx, Act::WatchPause))
        } else {
            Button::new("watch-run", if passed > 0 { t!("Continuar") } else { t!("Iniciar") }).icon(IconName::Play).on_click(press(cx, Act::WatchRun))
        };
        let laps: Vec<_> = w.laps.iter().enumerate().rev().map(|(i, at)| {
            let before = if i == 0 { 0 } else { w.laps[i - 1] };
            h_flex().gap(space::MD).py(space::XS).child(muted(tf!("Volta {}", i + 1), cx).flex_1()).child(tenths(at - before)).child(muted(tenths(*at), cx))
        }).collect();
        v_flex().flex_1().min_h_0().items_center().gap(space::LG).pt(px(40.))
            .child(figure(tenths(passed)))
            .child(h_flex().gap(space::SM).child(main.kind(ButtonKind::Primary))
                .child(Button::new("watch-lap", t!("Volta")).disabled(!w.running()).on_click(press(cx, Act::WatchLap)))
                .child(Button::new("watch-reset", t!("Zerar")).disabled(passed == 0).on_click(press(cx, Act::WatchReset))))
            .child(div().w(px(320.)).flex_1().min_h_0().child(ScrollArea::new("laps", v_flex().children(laps))))
    }

    fn focus(&self, cx: &mut Context<Self>) -> gpui::Div {
        let middle = v_flex().flex_1().items_center().justify_center().gap(space::LG);
        let Some(f) = self.book.focus else {
            return middle.child(muted(t!("Os avisos ficam guardados na lista, sem aparecer nem tocar."), cx))
                .child(h_flex().gap(space::SM)
                    .child(Stepper::new("focus-minutes", t!("Minutos"), self.focus, 5..=LONGEST).step(5).unit("min").on_change(pick(cx, Act::FocusMinutes)))
                    .child(Button::new("focus", t!("Começar")).kind(ButtonKind::Primary).icon(IconName::BellOff).on_click(press(cx, Act::Focus { minutes: self.focus }))));
        };
        let left = (f.until - now()).max(0);
        middle.child(figure(text(left)))
            .child(div().w(px(260.)).child(Progress::new("focus-left", t!("Tempo que falta"), left as f32 / (f.until - f.from).max(1) as f32)))
            .child(muted(t!("Os avisos estão guardados até o fim."), cx))
            .child(Button::new("focus-end", t!("Terminar agora")).on_click(press(cx, Act::FocusEnd)))
    }
}

impl Render for Clock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = Tabs::new("pages", self.page).tab_with(IconName::Bell, t!("Alarmes")).tab_with(IconName::Timer, t!("Timer"))
            .tab_with(IconName::Clock, t!("Cronômetro"));
        let tabs = if offers(Need::Quiet) { tabs.tab_with(IconName::BellOff, t!("Foco")) } else { tabs };
        let body = match self.page {
            // Never as if there were no alarms.
            _ if self.problem.is_some() => v_flex().flex_1().child(empty_state(IconName::Clock, t!("Não foi possível ler"), self.unread(), cx)),
            0 => self.alarms(cx),
            1 => self.timer(cx),
            2 => self.watch(cx),
            _ => self.focus(cx),
        };
        // The stopwatch tells nothing by itself.
        let why = if offers(Need::Dock) { t!("O dock está fechado. Alarmes, timer e foco só avisam com esta janela aberta.") } else { t!("Alarmes, timer e foco só avisam com esta janela aberta.") };
        let alone = (!self.dock && self.page != 2).then(|| Banner::new("alone", why, Tone::Warning));
        column().child(tabs.on_select(pick(cx, Act::Page))).children(alone).child(body)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match ring::from_args(&args) {
        Some(ring) => ringing::run(ring),
        None => suite::run::<Clock>(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declaration_fits_the_actions() {
        (suite::Entry::of::<Clock>().check)().unwrap();
    }

    #[test]
    fn hours_are_read_as_people_write_them() {
        assert_eq!(["7:30", "0730", "730", "7", "23h", "7h05"].map(hour), [Some((7, 30)), Some((7, 30)), Some((7, 30)), Some((7, 0)), Some((23, 0)), Some((7, 5))]);
        assert_eq!(["", "24:00", "7:60", "x", "7:3a", "é30"].map(hour), [None; 6]);
    }

    #[test]
    fn times_and_days_are_said_shortly() {
        assert_eq!((text(75_000), text(3_723_000), text(1), text(0)), ("01:15".into(), "1:02:03".into(), "00:01".into(), "00:00".into()));
        assert_eq!(tenths(61_250), "01:01,2");
        assert_eq!([30_000, 60 * MINUTE, 61 * MINUTE, 3000 * MINUTE].map(wait), ["em 1 min", "em 1 h", "em 1 h 1 min", "em 2 dias"]);
        assert_eq!(on_days(&[true, false, true, false, false, false, false]), "seg, qua");
        assert_eq!(on_days(&[true, true, true, true, true, false, false]), "Dias de semana");
    }
}
