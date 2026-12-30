//! The time (`timedate.cpl`), time zone selector, NTP sync, and keyboards.

use super::*;
use kit::Select;
use rf_win::{control::time, inputlang};

impl Settings {
    pub(super) fn enter_language(&mut self, cx: &mut Context<Self>) {
        job(
            cx,
            || {
                let layouts = inputlang::layouts()
                    .into_iter()
                    .map(|l| format!("{}, {}", inputlang::language_name(inputlang::lang_id(l)), inputlang::layout_name(l)))
                    .collect();
                (layouts, time::current_id(), time::list_zones())
            },
            |this, (layouts, zone_id, zones), _| {
                this.layouts = layouts;
                this.zone_id = zone_id;
                this.zones = zones;
            },
        );
        self.live.push(Box::new(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(apps::clock().next).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })));
    }

    pub(super) fn language_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::SetTimeZone(id) => {
                job(
                    cx,
                    move || time::set_zone(&id),
                    |_, res, cx| {
                        match res {
                            Ok(()) => cx.emit(Note::Done(t!("Fuso horário atualizado").into())),
                            Err(e) if e == "declined" => cx.emit(Note::Refused(Refusal::Failed(t!("Ação cancelada pelo usuário.").into()))),
                            Err(e) => {
                                eprintln!("time zone failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível alterar o fuso horário.").into())));
                            }
                        }
                        job(cx, time::current_id, |this, id, _| this.zone_id = id);
                    },
                );
            }
            Act::SyncTime => {
                if self.syncing_time {
                    return;
                }
                self.syncing_time = true;
                job(
                    cx,
                    time::sync_ntp,
                    |this, res, cx| {
                        this.syncing_time = false;
                        match res {
                            Ok(()) => cx.emit(Note::Done(t!("Hora sincronizada").into())),
                            Err(e) if e == "declined" => cx.emit(Note::Refused(Refusal::Failed(t!("Ação cancelada pelo usuário.").into()))),
                            Err(e) => {
                                eprintln!("ntp sync failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível sincronizar a hora.").into())));
                            }
                        }
                    },
                );
            }
            _ => {}
        }
    }

    pub(super) fn language_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = apps::clock();
        let zone_row: AnyElement = if self.zones.is_empty() {
            fact(t!("Fuso horário"), self.zone_id.clone(), cx)
        } else {
            let names: Vec<String> = self.zones.iter().map(|z| z.display.clone()).collect();
            let ids: Vec<String> = self.zones.iter().map(|z| z.id.clone()).collect();
            let selected = self.zones.iter().position(|z| z.id == self.zone_id);
            SettingRow::new(
                t!("Fuso horário"),
                Select::new("time-zone", t!("Fuso horário"), names, selected)
                    .placeholder(self.zone_id.clone())
                    .on_select(pick(cx, move |i: usize| Act::SetTimeZone(ids[i].clone()))),
            )
            .into_any_element()
        };
        let mut groups = vec![
            setting_group(t!("Idioma"), [kit::language_row()], cx).into_any_element(),
            setting_group(
                t!("Data e hora"),
                [
                    fact(t!("Agora"), format!("{}, {}", now.time, now.long), cx),
                    zone_row,
                    SettingRow::new(
                        t!("Sincronizar hora"),
                        Button::new("sync-time", t!("Sincronizar agora"))
                            .icon(IconName::RefreshCw)
                            .disabled(self.syncing_time)
                            .on_click(press(cx, Act::SyncTime)),
                    )
                    .about(t!("Sincroniza o relógio pela internet (NTP)"))
                    .into_any_element(),
                ],
                cx,
            )
            .into_any_element(),
        ];
        if !self.layouts.is_empty() {
            groups.push(setting_group(t!("Teclados"), self.layouts.iter().map(|l| fact(l.clone(), "", cx)).collect::<Vec<_>>(), cx).into_any_element());
        }
        groups
    }
}
