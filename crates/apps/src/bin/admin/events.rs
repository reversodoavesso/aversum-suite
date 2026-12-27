//! What Windows and programs wrote in the log.

use super::*;
use rf_win::admin::events::{self, Level};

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
        let shown = self.found(self.events.get().map_or(&[], |e| e), |e| format!("{} {} {}", e.source, e.number, e.text), cx);
        let at = self.row((0..shown.len()).map(|i| i.to_string()));
        let top = h_flex().flex_shrink_0().flex_wrap().gap(space::SM)
            .child(Segmented::new("worst", WORST.map(|w| lang::say(w.1)), self.worst).on_select(pick(cx, Act::Worst)))
            .child(Segmented::new("hours", HOURS.map(|h| lang::say(h.1)), self.hours).on_select(pick(cx, Act::Hours)));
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
        [top.into_any_element(), list].into_iter().chain(about).collect()
    }
}
