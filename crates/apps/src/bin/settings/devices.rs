//! Bluetooth, the mouse and the keyboard.

use super::*;
use kit::Stepper;
use rf_win::{
    control::input,
    sysstatus::{btaudio, radio},
};

impl Settings {
    pub(super) fn enter_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bluetooth = Some(gpui::AppContext::new(cx, |cx| apps::bluetooth_list::BluetoothList::new(window, cx)));
        self.read_input(cx);
    }

    pub(super) fn read_input(&mut self, cx: &mut Context<Self>) {
        job(cx, input::read, |this, now, _| this.input = Some((now, now)));
    }

    /// Writes one change after the other, so that a slider on the move ends where it was left.
    pub(super) fn set_input(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Input)) {
        let Some((_, shown)) = &mut self.input else {
            // Asked for by a program before the page was open.
            let mut to = input::read();
            let before = to;
            change(&mut to);
            return self.change(cx, move || input::write(&before, &to), |_, _| {});
        };
        change(shown);
        self.write_input(cx);
    }

    fn write_input(&mut self, cx: &mut Context<Self>) {
        let Some((before, to)) = self.input.filter(|(is, shown)| is != shown && !self.writing) else { return };
        self.writing = true;
        job(cx, move || input::write(&before, &to), move |this, done, cx| {
            this.writing = false;
            match done {
                Ok(()) => {
                    if let Some(i) = &mut this.input {
                        i.0 = to;
                    }
                    this.write_input(cx);
                }
                Err(e) => {
                    eprintln!("not changed: {e}");
                    cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into())));
                    this.read_input(cx);
                }
            }
        });
    }

    pub(super) fn bluetooth_act(&mut self, act: Act, cx: &mut Context<Self>) {
        self.change(cx, move || match act {
            Act::Bluetooth(on) => radio::set_blocking(radio::Kind::Bluetooth, on),
            Act::DeviceSound { address, on } => btaudio::set_connected(&address, on).map(|_| ()),
            _ => Ok(()),
        }, |_, _| {});
    }

    pub(super) fn devices_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = Vec::new();
        if let Some(b) = &self.bluetooth {
            groups.push(kit::card(cx).child(b.clone()).into_any_element());
        }
        let Some((_, i)) = &self.input else { return groups };
        let speed = i.pointer_speed.saturating_sub(1) as f32 / 19.;
        groups.push(setting_group("Mouse", [
            SettingRow::new(t!("Velocidade do ponteiro"), level(Slider::new("pointer-speed", t!("Velocidade do ponteiro"), speed).on_change(pick(cx, |v: f32| Act::PointerSpeed(1 + (v * 19.).round() as u32))), i.pointer_speed.to_string())).into_any_element(),
            SettingRow::new(t!("Aceleração"), Switch::new("acceleration", t!("Aceleração"), i.acceleration).bare().on_change(pick(cx, Act::Acceleration))).about(t!("O ponteiro vai mais longe quando a mão é mais rápida")).into_any_element(),
            SettingRow::new(t!("Botão principal"), Segmented::new("main-button", [t!("Esquerdo"), t!("Direito")], usize::from(i.left_handed)).on_select(pick(cx, |b: usize| Act::LeftHanded(b == 1)))).into_any_element(),
            // (a wheel that scrolls a page at a time has a number of its own)
            SettingRow::new(t!("Linhas por giro da roda"), Stepper::new("wheel-lines", t!("Linhas por giro da roda"), i64::from(i.wheel_lines.min(100)), 1..=100).on_change(pick(cx, |v: i64| Act::WheelLines(v as u32)))).into_any_element(),
        ], cx).into_any_element());
        groups.push(setting_group(t!("Teclado"), [
            SettingRow::new(t!("Espera para repetir"), Segmented::new("repeat-delay", [t!("Curta"), t!("Média"), t!("Longa"), t!("Máxima")], i.repeat_delay as usize).on_select(pick(cx, |v: usize| Act::RepeatDelay(v as u32)))).into_any_element(),
            SettingRow::new(t!("Velocidade da repetição"), level(Slider::new("repeat-speed", t!("Velocidade da repetição"), i.repeat_speed as f32 / 31.).on_change(pick(cx, |v: f32| Act::RepeatSpeed((v * 31.).round() as u32))), i.repeat_speed.to_string())).into_any_element(),
        ], cx).into_any_element());
        groups
    }
}
