//! The printers, and what waits in each.

use super::*;
use rf_win::control::printers::{self, Order, Printer};
use std::time::Duration;

impl Settings {
    /// Read again every few seconds while the page is open: a queue moves by itself.
    pub(super) fn enter_printers(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            loop {
                let all = cx.background_executor().spawn(async { printers::list() }).await;
                let kept = this.update(cx, |this, cx| {
                    if this.printers.get() != Some(&all) {
                        this.printers = Feed::Ready(all);
                        cx.notify();
                    }
                });
                if kept.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        });
        self.live.push(Box::new(task));
    }

    pub(super) fn read_printers(&mut self, cx: &mut Context<Self>) {
        job(cx, printers::list, |this, all, _| this.printers = Feed::Ready(all));
    }

    pub(super) fn printers_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::DefaultPrinter { printer } => self.change(cx, move || printers::set_default(&printer), Self::read_printers),
            Act::HoldPrint { printer, job, on } => self.change(cx, move || printers::tell(&printer, job, if on { Order::Pause } else { Order::Resume }), Self::read_printers),
            Act::CancelPrint { printer, job } => self.change(cx, move || printers::tell(&printer, job, Order::Cancel), Self::read_printers),
            _ => {}
        }
    }

    pub(super) fn printers_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(all) = self.printers.get() else { return vec![Spinner::new(t!("Lendo")).into_any_element()] };
        if all.is_empty() {
            return vec![empty_state(IconName::Printer, t!("Nenhuma impressora"), t!("Adicione uma no Windows. Ela aparece aqui."), cx).into_any_element()];
        }
        let rows = all.iter().enumerate().map(|(i, p)| {
            let choose = Button::new(("default-printer", i), if p.default { t!("É a padrão") } else { t!("Tornar padrão") }).disabled(p.default).on_click(press(cx, Act::DefaultPrinter { printer: p.name.clone() }));
            SettingRow::new(p.name.clone(), choose).about(about(p)).icon(IconName::Printer).into_any_element()
        });
        let mut groups = vec![setting_group(t!("Impressoras"), rows.collect::<Vec<_>>(), cx).into_any_element()];
        for (i, p) in all.iter().enumerate().filter(|(_, p)| !p.jobs.is_empty()) {
            let rows = p.jobs.iter().map(|j| {
                let (printer, job) = (p.name.clone(), j.id);
                let hold = Act::HoldPrint { printer: printer.clone(), job, on: !j.paused };
                let state = if j.failed { t!("Precisa de atenção") } else if j.paused { t!("Em pausa") } else { t!("Na fila") };
                let pages = if j.pages > 0 { tn!(j.pages, ", {} de 1 página", ", {} de {} páginas", j.printed, j.pages) } else { String::new() };
                SettingRow::new(if j.document.is_empty() { t!("Documento").to_owned() } else { j.document.clone() }, h_flex().gap(space::SM)
                    .child(Button::new(SharedString::from(format!("hold-{i}-{job}")), if j.paused { t!("Continuar") } else { t!("Pausar") }).kind(ButtonKind::Ghost).on_click(press(cx, hold)))
                    .child(Button::new(SharedString::from(format!("cancel-{i}-{job}")), t!("Cancelar")).on_click(press(cx, Act::CancelPrint { printer, job }))))
                    .about(tf!("{state}{pages}, de {}", j.owner)).into_any_element()
            });
            groups.push(setting_group(tf!("Fila de {}", p.name), rows.collect::<Vec<_>>(), cx).into_any_element());
        }
        groups
    }
}

fn about(p: &Printer) -> String {
    let state = if p.offline { t!("Fora de alcance") } else if p.paused { t!("Em pausa") } else if p.jobs.is_empty() { t!("Pronta") } else { t!("Imprimindo") };
    if p.place.is_empty() { state.into() } else { format!("{state}, {}", p.place) }
}
