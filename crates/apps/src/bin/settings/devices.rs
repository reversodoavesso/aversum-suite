//! Bluetooth, the mouse, the keyboard, AutoPlay, and XInput game controllers (`joy.cpl`).

use super::*;
use gpui::AppContext;
use kit::Stepper;
use rf_win::{
    autoplay::{self, RemovableChoice},
    control::{gamepad, input},
    sysstatus::{btaudio, radio},
};
use std::time::Duration;

impl Settings {
    pub(super) fn enter_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bluetooth = Some(gpui::AppContext::new(cx, |cx| apps::bluetooth_list::BluetoothList::new(window, cx)));
        self.read_input(cx);
        job(cx, autoplay::read_state, |this, state, _| this.autoplay = Some(state));
        self.live.push(Box::new(cx.spawn(async move |this, cx| {
            loop {
                let next = cx.background_spawn(async { gamepad::poll_all() }).await;
                let alive = this.update(cx, |this, cx| {
                    if this.gamepads != next {
                        this.gamepads = next;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(120)).await;
            }
        })));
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

    pub(super) fn autoplay_act(&mut self, act: Act, cx: &mut Context<Self>) {
        self.change(cx, move || match act {
            Act::AutoPlayEnabled(on) => autoplay::write_enabled(on),
            Act::AutoPlayRemovable(which) => {
                let choice = match which {
                    1 => RemovableChoice::OpenFolder,
                    2 => RemovableChoice::Nothing,
                    _ => RemovableChoice::Ask,
                };
                autoplay::write_removable(choice)
            }
            _ => Ok(()),
        }, |_, cx| {
            job(cx, autoplay::read_state, |this, state, _| this.autoplay = Some(state));
        });
    }

    pub(super) fn devices_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = Vec::new();
        if let Some(b) = &self.bluetooth {
            groups.push(kit::card(cx).child(b.clone()).into_any_element());
        }
        if let Some((_, i)) = &self.input {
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
        }
        if let Some(ap) = self.autoplay {
            let chosen = match ap.removable {
                RemovableChoice::Ask => 0,
                RemovableChoice::OpenFolder => 1,
                RemovableChoice::Nothing => 2,
            };
            groups.push(setting_group(t!("Reprodução automática"), [
                SettingRow::new(t!("Usar reprodução automática"), Switch::new("autoplay-enabled", t!("Usar reprodução automática"), ap.enabled).bare().on_change(pick(cx, Act::AutoPlayEnabled))).into_any_element(),
                SettingRow::new(
                    t!("Unidade removível"),
                    Segmented::new("autoplay-removable", [t!("Perguntar"), t!("Abrir pasta"), t!("Não fazer nada")], chosen)
                        .on_select(pick(cx, Act::AutoPlayRemovable)),
                )
                .about(t!("Escolha o que acontece ao conectar um pendrive ou cartão"))
                .into_any_element(),
            ], cx).into_any_element());
        }
        let pad_rows: Vec<AnyElement> = if self.gamepads.is_empty() {
            vec![
                SettingRow::new(t!("Nenhum controle conectado"), Badge::new("XInput", Tone::Neutral))
                    .about(t!("Conecte um controle XInput para testar botões, gatilhos e analógicos."))
                    .into_any_element(),
            ]
        } else {
            self.gamepads
                .iter()
                .map(|pad| {
                    let pressed = gamepad::pressed_buttons(pad.buttons);
                    let buttons_text = if pressed.is_empty() {
                        t!("Nenhum").to_owned()
                    } else {
                        pressed.join(", ")
                    };
                    let axis_bar = |val: f32| ((val + 1.0) * 0.5).clamp(0.0, 1.0);
                    let body = v_flex()
                        .gap(space::XS)
                        .w(px(260.))
                        .child(muted(tf!("Botões: {buttons_text}"), cx))
                        .child(
                            h_flex().gap(space::SM).items_center()
                                .child(typography::CAPTION.apply(div()).w(px(24.)).child("LT"))
                                .child(div().flex_1().child(kit::Progress::new(format!("pad-lt-{}", pad.index), "LT", pad.left_trigger)))
                                .child(typography::CAPTION.apply(div()).w(px(24.)).child("RT"))
                                .child(div().flex_1().child(kit::Progress::new(format!("pad-rt-{}", pad.index), "RT", pad.right_trigger))),
                        )
                        .child(
                            h_flex().gap(space::SM).items_center()
                                .child(typography::CAPTION.apply(div()).w(px(24.)).child("LS"))
                                .child(div().flex_1().child(kit::Progress::new(format!("pad-lx-{}", pad.index), "LX", axis_bar(pad.lx))))
                                .child(div().flex_1().child(kit::Progress::new(format!("pad-ly-{}", pad.index), "LY", axis_bar(pad.ly)))),
                        )
                        .child(
                            h_flex().gap(space::SM).items_center()
                                .child(typography::CAPTION.apply(div()).w(px(24.)).child("RS"))
                                .child(div().flex_1().child(kit::Progress::new(format!("pad-rx-{}", pad.index), "RX", axis_bar(pad.rx))))
                                .child(div().flex_1().child(kit::Progress::new(format!("pad-ry-{}", pad.index), "RY", axis_bar(pad.ry)))),
                        );
                    SettingRow::new(tf!("Controle {}", pad.index + 1), body).into_any_element()
                })
                .collect()
        };
        groups.push(setting_group(t!("Controles de jogo"), pad_rows, cx).into_any_element());
        groups
    }
}
