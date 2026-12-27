//! What the apps told the user, do not disturb, and the month. Windows still shows each notice as it arrives, because only there can
//! it be answered; what stays of it is here.

use crate::{Kind, bar::TheBar, close_panel, close_when_left, toggle_panel};
use apps::{plan::{self, Plan}, words};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, AppContext, Context, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, px};
use kit::{
    Button, ButtonKind, Calendar, CalendarNames, Date, FluentBuilder as _, IconName, NoticeCard, Palette, ScrollArea, SettingRow, Switch, divider, empty_state, h_flex,
    section_label, tokens::{space, typography}, v_flex,
};
use rf_win::{
    dock::{identity, launch},
    toasts::{self, Access, Ago, Snapshot, Toast, hint, listener, mute},
};
use std::time::Duration;

const WIDTH: f32 = 360.;
const HEIGHT: f32 = 780.;

/// How many notices wait, for the mark beside the clock.
struct Waiting {
    count: usize,
    dot: hint::Dot,
}

impl Global for Waiting {}

pub fn waiting(cx: &App) -> usize {
    cx.try_global::<Waiting>().map_or(0, |w| w.count)
}

fn redraw_bar(cx: &mut App) {
    if let Some(bar) = cx.try_global::<TheBar>().and_then(|b| b.0.upgrade()) {
        bar.update(cx, |_, cx| cx.notify());
    }
}

/// Count from now on. Windows tells when its list changes, so nothing is asked in between.
pub fn start(cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded();
    let dot = hint::start(move |c| {
        let _ = tx.unbounded_send(c);
    });
    cx.set_global(Waiting { count: 0, dot });
    cx.spawn(async move |cx| {
        while let Some(c) = rx.next().await {
            cx.update(|cx| {
                cx.global_mut::<Waiting>().count = if c.access.may_read() { c.count } else { 0 };
                redraw_bar(cx);
            });
        }
    })
    .detach();
}

pub fn toggle(x: f32, cx: &mut App) {
    toggle_panel(Kind::Notices, x, WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Notices::new(window, cx)));
}

struct Notices {
    list: Option<Snapshot>,
    /// Ends the reading when it goes.
    watch: listener::Watch,
    quiet: Option<bool>,
    day: Date,
    plan: std::sync::Arc<Plan>,
    /// Our calendar is installed.
    planner: bool,
    focus: FocusHandle,
}

fn today() -> Date {
    plan::now().0
}

impl Notices {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let (tx, mut rx) = mpsc::unbounded();
        let watch = listener::watch(toasts::POLL_EVERY, move |s| {
            let _ = tx.unbounded_send(s.clone());
        });
        // While the list is on screen it is read here, and what it says is the count too.
        if let Some(w) = cx.try_global::<Waiting>() {
            w.dot.pause(true);
        }
        cx.on_release(|this, cx| {
            if let Some(w) = cx.try_global::<Waiting>() {
                if let Some(s) = &this.list {
                    w.dot.set(hint::DotCount { access: s.access, count: s.toasts.len() });
                }
                w.dot.pause(false);
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(list) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    if cx.has_global::<Waiting>() {
                        cx.global_mut::<Waiting>().count = list.toasts.len();
                    }
                    this.list = Some(list);
                    cx.defer(redraw_bar);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let read = cx.background_spawn(async { Plan::load() }).await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(plan) => {
                    this.plan = plan.into();
                    cx.notify();
                }
                Err(e) => eprintln!("the plan was not read: {e}"),
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let quiet = cx.background_spawn(async { !mute::banners_enabled() }).await;
            let _ = this.update(cx, |this, cx| {
                this.quiet = Some(quiet);
                cx.notify();
            });
            // The ages grow while the panel is open.
            loop {
                cx.background_executor().timer(Duration::from_secs(30)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self { list: None, watch, quiet: None, day: today(), plan: std::sync::Arc::default(), planner: apps::roster::file_of("planner").is_some(), focus }
    }

    fn set_quiet(&mut self, on: bool, cx: &mut Context<Self>) {
        self.quiet = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            // What is shown afterwards is what Windows says, not what was asked.
            let quiet = cx.background_spawn(async move { apps::ring::set_quiet(on) }).await;
            let _ = this.update(cx, |this, cx| {
                this.quiet = Some(quiet);
                cx.notify();
            });
        })
        .detach();
    }

    /// What is on the chosen day. The rest is in the calendar.
    fn agenda(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const MOST: usize = 3;
        let p = Palette::get(cx);
        let all = self.plan.between(self.day, self.day);
        let more = all.len().saturating_sub(MOST);
        let line = |e: &plan::Entry| {
            let done = matches!(e.whose, plan::Whose::Mine(_, Some(true)));
            typography::BODY.apply(h_flex()).gap(space::SM)
                .child(div().w(px(64.)).flex_shrink_0().text_color(p.text_muted).child(e.minute.map_or(t!("tarefa").into(), |m| words::time_text(m, None))))
                .child(div().flex_1().min_w_0().truncate().when(done, |d| d.line_through().text_color(p.text_muted)).child(e.title.clone()))
        };
        v_flex().flex_shrink_0().gap(space::XS)
            .child(h_flex().justify_between()
                .child(section_label(words::day_text(self.day, today()), cx))
                .children(self.planner.then(|| Button::new("planner", t!("Abrir calendário")).kind(ButtonKind::Ghost).on_click(|_, _, cx| {
                    close_panel(cx);
                    cx.background_spawn(async { plan::open() }).detach();
                }))))
            .child(v_flex().px(space::MD).gap(space::XS)
                .when(all.is_empty(), |d| d.child(typography::BODY.apply(div()).text_color(p.text_muted).child(t!("Nada neste dia"))))
                .children(all.iter().take(MOST).map(line))
                .when(more > 0, |d| d.child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(tf!("e mais {more}")))))
    }

    fn list(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(list) = &self.list else { return div().into_any_element() };
        if !list.access.may_read() {
            return v_flex()
                .size_full()
                .child(div().flex_1().child(empty_state(IconName::BellOff, t!("O Windows não deixa ler os avisos"), match list.access {
                    Access::Unavailable => t!("Este Windows não oferece a lista de avisos."),
                    _ => t!("Permita o acesso às notificações nas configurações de privacidade."),
                }, cx)))
                .when(list.access != Access::Unavailable, |d| {
                    d.child(h_flex().justify_center().child(Button::new("allow", t!("Abrir configurações")).on_click(|_, _, cx| {
                        close_panel(cx);
                        cx.open_url(toasts::PRIVACY_PAGE);
                    })))
                })
                .into_any_element();
        }
        if list.toasts.is_empty() {
            return empty_state(IconName::Bell, t!("Nenhum aviso"), t!("O que os apps avisarem fica aqui."), cx).into_any_element();
        }
        let (now, day, removable) = (toasts::now_unix(), toasts::local_day(toasts::now_unix()), list.removal_offered());
        let groups = toasts::group(&list.toasts).into_iter().map(|group| {
            let cards: Vec<_> = group.items.iter().map(|&i| {
                let t = &list.toasts[i];
                let (id, opens) = (t.id, t.clone());
                NoticeCard::new(("notice", id as usize), t.title.clone(), toasts::clamp_text(&t.body, 3, 240), when(t.created, now, day))
                    .when(!t.app_id.trim().is_empty(), |c| c.on_click(move |_, cx| open(&opens, cx)))
                    .when(removable, |c| {
                        let this = cx.entity();
                        c.on_dismiss(t!("Dispensar"), move |_, cx| this.update(cx, |this, _| this.watch.remove(id)))
                    })
            }).collect();
            v_flex().gap(space::XS).child(section_label(group.app, cx).truncate()).children(cards)
        });
        ScrollArea::new("notices", v_flex().gap(space::SM).children(groups)).into_any_element()
    }
}

/// Bring the app that told it to the front, or start it. What the notice itself would do only Windows can.
fn open(notice: &Toast, cx: &mut App) {
    close_panel(cx);
    let app = rf_win::apps::App { name: notice.app.clone(), id: notice.app_id.trim().to_owned() };
    cx.background_spawn(async move {
        let running = identity::running_groups().into_iter().find(|(id, _)| id.eq_ignore_ascii_case(&app.id)).and_then(|(_, w)| w.first().map(|t| t.hwnd));
        match running {
            Some(window) => {
                launch::activate(window);
            }
            None => {
                if let Err(e) = rf_win::apps::launch(&app) {
                    eprintln!("the app of a notice did not start: {e:#}");
                }
            }
        }
    })
    .detach();
}

fn when(created: i64, now: i64, today: i64) -> SharedString {
    match toasts::age_of(created, now, today, || toasts::local_day(created)) {
        None => "".into(),
        Some(Ago::Now) => t!("agora").into(),
        Some(Ago::Minutes(n)) => format!("{n} min").into(),
        Some(Ago::Hours(n)) => format!("{n} h").into(),
        Some(Ago::Yesterday) => t!("ontem").into(),
        Some(Ago::Date) => toasts::local_clock(created).map_or_else(SharedString::default, |t| lang::dates::month_day_short(t.year.into(), t.month as u8, t.day as u8).into()),
    }
}

impl Render for Notices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let this = cx.entity();
        let clear = self.list.as_ref().is_some_and(Snapshot::removal_offered).then(|| {
            let this = this.clone();
            Button::new("clear", t!("Limpar tudo")).on_click(move |_, _, cx| this.update(cx, |this, _| this.watch.clear()))
        });
        let marks = self.plan.marks(self.day);
        let (quiet, chosen) = (this.clone(), this);
        v_flex()
            .size_full()
            .p(space::LG)
            .gap(space::MD)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(h_flex().h(px(32.)).justify_between().child(typography::TITLE.apply(div()).child(t!("Notificações"))).children(clear))
            .child(div().flex_1().min_h_0().child(self.list(cx)))
            .child(
                SettingRow::new(t!("Não perturbe"), Switch::new("quiet", t!("Não perturbe"), self.quiet == Some(true)).bare().disabled(self.quiet.is_none())
                    .on_change(move |on, _, cx| quiet.update(cx, |this, cx| this.set_quiet(on, cx))))
                    .icon(IconName::BellOff),
            )
            .child(divider(cx))
            .child(Calendar::new("month", self.day, CalendarNames::user()).today(today()).marked(move |d| marks.contains(&d)).on_select(move |day, _, cx| chosen.update(cx, |this, cx| {
                this.day = day;
                cx.notify();
            })))
            .child(self.agenda(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_are_short_and_an_unknown_time_says_nothing() {
        let now = 1_000_000;
        assert_eq!(when(now - 5, now, 0), "agora");
        assert_eq!(when(now - 600, now, 0), "10 min");
        assert_eq!(when(now - 7_300, now, 0), "2 h");
        assert_eq!(when(0, now, 0), "");
    }
}
