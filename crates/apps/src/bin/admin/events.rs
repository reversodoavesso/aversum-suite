//! What Windows and programs wrote in the log, plus a Reliability Monitor timeline.

use super::*;
use kit::ScrollArea;
use rf_win::admin::events::{self, Level, ReliabilityKind};

const HOURS: [(u32, &str); 4] = [(24, m!("Um dia")), (24 * 7, m!("Uma semana")), (24 * 30, m!("Um mês")), (24 * 365, m!("Um ano"))];
const WORST: [(Level, &str); 3] = [(Level::Error, m!("Erros")), (Level::Warning, m!("E avisos")), (Level::Information, m!("Tudo"))];

fn name(l: Level) -> &'static str {
    match l {
        Level::Critical => t!("Crítico"),
        Level::Error => t!("Erro"),
        Level::Warning => t!("Aviso"),
        Level::Information => t!("Informação"),
    }
}

fn reliability_label(k: ReliabilityKind) -> (&'static str, Tone) {
    match k {
        ReliabilityKind::AppCrash => (t!("Falha de app"), Tone::Warning),
        ReliabilityKind::WindowsFailure => (t!("Falha do Windows"), Tone::Danger),
        ReliabilityKind::Update => (t!("Atualização"), Tone::Accent),
    }
}

impl Admin {
    pub(super) fn read_events(&mut self, cx: &mut Context<Self>) {
        let (i, j) = (self.hours.min(HOURS.len() - 1), self.worst.min(WORST.len() - 1));
        if self.page_id() == "events" {
            self.selected = None;
        }
        self.events = Feed::Loading;
        job(cx, move || events::read(HOURS[i].0, WORST[j].0), move |this, all, _| {
            // (another choice was made in the meantime)
            if (this.hours, this.worst) == (i, j) {
                this.events = Feed::Ready(all);
            }
        });
    }

    pub(super) fn events_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view_switch = Segmented::new(
            "events-view",
            [t!("Registro de eventos"), t!("Confiabilidade")],
            self.events_view,
        )
        .on_select(pick(cx, Act::EventsView));
        let top = h_flex().flex_shrink_0().flex_wrap().gap(space::SM)
            .child(view_switch)
            .when(self.events_view == 0, |r| r.child(Segmented::new("worst", WORST.map(|w| lang::say(w.1)), self.worst).on_select(pick(cx, Act::Worst))))
            .child(Segmented::new("hours", HOURS.map(|h| lang::say(h.1)), self.hours).on_select(pick(cx, Act::Hours)));

        if self.events_view == 1 {
            let timeline = match &self.events {
                Feed::Loading => h_flex().size_full().justify_center().child(kit::Spinner::new(t!("Lendo"))).into_any_element(),
                Feed::Failed(why) => kit::empty_state(IconName::ScrollText, t!("Não foi possível ler"), why.clone(), cx).into_any_element(),
                Feed::Ready(all) => {
                    let days = events::reliability_timeline(all);
                    if days.is_empty() {
                        kit::empty_state(
                            IconName::Check,
                            t!("Sem incidentes de confiabilidade"),
                            t!("Nenhuma falha ou atualização registrada nesse período."),
                            cx,
                        )
                        .into_any_element()
                    } else {
                        let cards: Vec<AnyElement> = days
                            .into_iter()
                            .map(|day| {
                                let tone = if day.score >= 80 {
                                    Tone::Success
                                } else if day.score >= 50 {
                                    Tone::Warning
                                } else {
                                    Tone::Danger
                                };
                                let score_text = format!("{:.1}", f32::from(day.score) / 10.0);
                                let summary = tf!(
                                    "{} falhas de app · {} falhas do Windows · {} atualizações",
                                    day.app_crashes,
                                    day.windows_failures,
                                    day.updates
                                );
                                let lines: Vec<AnyElement> = day
                                    .entries
                                    .into_iter()
                                    .take(8)
                                    .map(|entry| {
                                        let (label, etone) = reliability_label(entry.kind);
                                        let src = entry.event.source.strip_prefix("Microsoft-Windows-").unwrap_or(&entry.event.source);
                                        let msg = entry.event.text.lines().next().unwrap_or_default();
                                        h_flex()
                                            .gap(space::SM)
                                            .child(Badge::new(label, etone))
                                            .child(typography::CAPTION.apply(div()).font_weight(gpui::FontWeight::MEDIUM).child(src.to_owned()))
                                            .child(muted(msg.to_owned(), cx).flex_1().min_w_0().truncate())
                                            .into_any_element()
                                    })
                                    .collect();
                                card(cx)
                                    .gap(space::XS)
                                    .child(
                                        h_flex()
                                            .gap(space::SM)
                                            .child(typography::LABEL.apply(div()).child(day.day))
                                            .child(Badge::new(score_text, tone))
                                            .child(muted(summary, cx).flex_1().min_w_0().truncate()),
                                    )
                                    .children(lines)
                                    .into_any_element()
                            })
                            .collect();
                        ScrollArea::new("reliability", v_flex().gap(space::SM).children(cards)).into_any_element()
                    }
                }
            };
            return vec![top.into_any_element(), v_flex().flex_1().min_h_0().child(timeline).into_any_element()];
        }

        let shown = self.found(self.events.get().map_or(&[], |e| e), |e| format!("{} {} {}", e.source, e.number, e.text), cx);
        let at = self.row((0..shown.len()).map(|i| i.to_string()));
        let list = self.events.show(IconName::ScrollText, cx, |all| {
            if all.is_empty() {
                return kit::empty_state(IconName::Check, t!("Nada registrado"), t!("Escolha um período maior."), cx).into_any_element();
            }
            let rows = shown.iter().map(|e| {
                let line = e.text.lines().next().unwrap_or_default().to_owned();
                vec![name(e.level).into(), when(e.here), e.source.strip_prefix("Microsoft-Windows-").unwrap_or(&e.source).to_owned().into(), line.into()]
            }).collect();
            table("events", t!("Eventos"), &[(t!("Gravidade"), 100.), (t!("Quando"), 140.), (t!("Origem"), 190.), (t!("O que diz"), 0.)], rows, at, pick(cx, Act::Select)).into_any_element()
        });
        let about = at.and_then(|i| shown.get(i)).map(|e| {
            let text = if e.text.is_empty() { t!("O programa que escreveu isto não deixou o texto no Windows.").to_owned() } else { e.text.clone() };
            details(e.source.clone(), [(t!("Gravidade"), name(e.level).into()), (t!("Quando"), when(e.here).to_string()), (t!("Número"), e.number.to_string()), (t!("O que diz"), text)], cx)
        });
        [top.into_any_element(), v_flex().flex_1().min_h_0().child(list).into_any_element()].into_iter().chain(about).collect()
    }
}
