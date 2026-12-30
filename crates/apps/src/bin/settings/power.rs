//! The battery, the power mode, and when the screen goes off and the PC sleeps.

use super::*;
use kit::Select;
use rf_win::{
    control::power::{self, ButtonKind, Timer},
    sysstatus::{power as battery, toggles},
};

const MODES: [PowerMode; 3] = [PowerMode::Efficiency, PowerMode::Balanced, PowerMode::Performance];
/// Seconds; 0 is never.
const TIMES: [u32; 14] = [60, 120, 180, 300, 600, 900, 1200, 1800, 2700, 3600, 7200, 10800, 18000, 0];

fn time_text(seconds: u32) -> String {
    match seconds {
        0 => t!("Nunca").into(),
        s if s % 3600 == 0 => format!("{} h", s / 3600),
        s if s < 60 => format!("{s} s"),
        s => format!("{} min", s / 60),
    }
}

impl Settings {
    pub(super) fn enter_power(&mut self, cx: &mut Context<Self>) {
        self.follow(cx, |tell| battery::subscribe(move |now| tell(&now)), |this, now: BatterySnapshot| this.battery = now);
        self.read_power(cx);
    }

    fn read_power(&mut self, cx: &mut Context<Self>) {
        job(
            cx,
            || {
                (
                    toggles::power_mode(),
                    power::read(Timer::Screen),
                    power::read(Timer::Sleep),
                    power::lock_timeout(),
                    power::plans(),
                    power::read_button(ButtonKind::PowerButton),
                    power::read_button(ButtonKind::Lid),
                    power::hibernation_enabled(),
                )
            },
            |this, now, _| {
                (
                    this.mode,
                    this.screen_off,
                    this.sleep,
                    this.lock_after,
                    this.plans,
                    this.power_btn,
                    this.lid_btn,
                    this.hibernation,
                ) = now;
            },
        );
    }

    pub(super) fn power_act(&mut self, act: Act, cx: &mut Context<Self>) {
        self.change(cx, move || match act {
            Act::PowerMode(i) => toggles::set_power_mode(MODES[i.min(2)]).then_some(()).ok_or_else(|| "refused".into()),
            Act::PowerPlan(guid) => power::set_plan(&guid),
            Act::PowerButton { lid, battery, action } => {
                power::write_button(if lid { ButtonKind::Lid } else { ButtonKind::PowerButton }, battery, action)
            }
            Act::Hibernation(on) => power::set_hibernation(on),
            Act::ScreenOff { battery, seconds } => power::write(Timer::Screen, battery, seconds),
            Act::SleepAfter { battery, seconds } => power::write(Timer::Sleep, battery, seconds),
            Act::LockAfter(seconds) => power::set_lock_timeout(seconds),
            _ => Ok(()),
        }, Self::read_power);
    }

    pub(super) fn power_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = Vec::new();
        let b = self.battery;
        if b.present {
            let left = b.minutes_left.map(|m| tf!("Restam {} h {:02} min", m / 60, m % 60)).unwrap_or_default();
            let state = match (b.charging, b.on_ac) {
                (true, _) => t!("Carregando").to_owned(),
                (_, true) => t!("Na tomada").to_owned(),
                _ => left,
            };
            let at = f32::from(b.percent.unwrap_or(0)) / 100.;
            groups.push(setting_group(t!("Bateria"), [
                SettingRow::new(percent(at), div().w(px(200.)).child(kit::Progress::new("battery", t!("Bateria"), at))).about(state).into_any_element(),
            ], cx).into_any_element());
        }
        if let Some(mode) = self.mode {
            groups.push(setting_group(t!("Modo de energia"), [
                SettingRow::new(t!("Preferência"), Segmented::new("power-mode", [t!("Economia"), t!("Equilíbrio"), t!("Desempenho")], MODES.iter().position(|m| *m == mode).unwrap_or(1)).on_select(pick(cx, Act::PowerMode))).into_any_element(),
            ], cx).into_any_element());
        }
        if self.plans.len() > 1 {
            let names: Vec<String> = self.plans.iter().map(|p| p.name.clone()).collect();
            let guids: Vec<String> = self.plans.iter().map(|p| p.guid.clone()).collect();
            let active = self.plans.iter().position(|p| p.active);
            groups.push(
                setting_group(
                    t!("Plano de energia"),
                    [SettingRow::new(
                        t!("Plano ativo"),
                        Select::new("power-plan", t!("Plano ativo"), names, active)
                            .on_select(pick(cx, move |i: usize| Act::PowerPlan(guids[i].clone()))),
                    )
                    .into_any_element()],
                    cx,
                )
                .into_any_element(),
            );
        }
        let times = |id: &'static str, title: &'static str, now: Option<u32>, act: fn(u32) -> Act| {
            now.map(|now| {
                // One that is not in the list was set elsewhere, and is shown as it is.
                SettingRow::new(title, Select::new(id, title, TIMES.map(time_text), TIMES.iter().position(|t| *t == now)).placeholder(time_text(now)).on_select(pick(cx, move |i: usize| act(TIMES[i])))).into_any_element()
            })
        };
        let plugged: Vec<_> = [
            times("screen-plugged", t!("Desligar a tela após"), self.screen_off.plugged, |seconds| Act::ScreenOff { battery: false, seconds }),
            times("sleep-plugged", t!("Suspender após"), self.sleep.plugged, |seconds| Act::SleepAfter { battery: false, seconds }),
        ].into_iter().flatten().collect();
        let unplugged: Vec<_> = [
            times("screen-battery", t!("Desligar a tela após"), self.screen_off.battery, |seconds| Act::ScreenOff { battery: true, seconds }),
            times("sleep-battery", t!("Suspender após"), self.sleep.battery, |seconds| Act::SleepAfter { battery: true, seconds }),
        ].into_iter().flatten().collect();
        if !plugged.is_empty() {
            groups.push(setting_group(if b.present { t!("Na tomada") } else { t!("Sem uso") }, plugged, cx).into_any_element());
        }
        if b.present && !unplugged.is_empty() {
            groups.push(setting_group(t!("Na bateria"), unplugged, cx).into_any_element());
        }
        if let Some(row) = times("lock-after", t!("Bloquear a tela após"), self.lock_after, Act::LockAfter) {
            groups.push(setting_group(t!("Tela de bloqueio"), [row], cx).into_any_element());
        }
        let actions = [t!("Nada"), t!("Suspender"), t!("Hibernar"), t!("Desligar")];
        let btn_row = |id: &'static str, title: &'static str, now: Option<u32>, lid: bool, battery: bool| {
            now.filter(|&v| v <= 3).map(|v| {
                SettingRow::new(
                    title,
                    Select::new(id, title, actions, Some(v as usize))
                        .on_select(pick(cx, move |i: usize| Act::PowerButton { lid, battery, action: i as u32 })),
                )
                .into_any_element()
            })
        };
        let mut buttons: Vec<AnyElement> = Vec::new();
        buttons.extend(btn_row("power-btn-ac", t!("Botão ligar (na tomada)"), self.power_btn.plugged, false, false));
        if b.present {
            buttons.extend(btn_row("power-btn-dc", t!("Botão ligar (na bateria)"), self.power_btn.battery, false, true));
            buttons.extend(btn_row("lid-ac", t!("Fechar a tampa (na tomada)"), self.lid_btn.plugged, true, false));
            buttons.extend(btn_row("lid-dc", t!("Fechar a tampa (na bateria)"), self.lid_btn.battery, true, true));
        }
        if !buttons.is_empty() {
            groups.push(setting_group(t!("Botões e tampa"), buttons, cx).into_any_element());
        }
        if let Some(on) = self.hibernation {
            groups.push(
                setting_group(
                    t!("Hibernação"),
                    [SettingRow::new(
                        t!("Ativar hibernação"),
                        Switch::new("hibernation", t!("Ativar hibernação"), on)
                            .bare()
                            .on_change(pick(cx, Act::Hibernation)),
                    )
                    .about(t!("Salva a sessão no disco ao desligar"))
                    .into_any_element()],
                    cx,
                )
                .into_any_element(),
            );
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_are_short() {
        assert_eq!([0, 45, 300, 5400, 7200].map(super::time_text), ["Nunca", "45 s", "5 min", "90 min", "2 h"]);
    }
}
