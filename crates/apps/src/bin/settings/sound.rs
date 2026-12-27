//! Where sound plays, the microphone, and the volume of each app.

use super::*;
use gpui::AppContext;
use kit::Select;
use rf_win::{appvolume, sysstatus::audio};
use std::time::Duration;

impl Settings {
    pub(super) fn enter_sound(&mut self, cx: &mut Context<Self>) {
        self.follow(cx, audio::subscribe, |this, now: AudioSnapshot| this.output = Some(now));
        self.follow(cx, audio::subscribe_input, |this, now: AudioSnapshot| this.microphone = Some(now));
        // Windows does not tell when an app starts to play.
        self.live.push(Box::new(cx.spawn(async move |this, cx| {
            loop {
                let mixer = cx.background_spawn(async { appvolume::mixer() }).await;
                let kept = this.update(cx, |this, cx| {
                    if this.mixer != mixer {
                        this.mixer = mixer;
                        cx.notify();
                    }
                });
                if kept.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        })));
    }

    pub(super) fn sound_act(&mut self, act: Act, cx: &mut Context<Self>) {
        // The snapshot that follows says what the sound really is.
        cx.background_spawn(async move {
            match act {
                Act::Output { id } => audio::set_default_output(&id),
                Act::Volume(v) => apps::set_volume(v),
                Act::Mute(on) => audio::set_muted(on),
                Act::Input { id } => audio::set_default_input(&id),
                Act::InputVolume(v) => audio::set_input_volume(v.clamp(0., 1.)),
                Act::InputMute(on) => audio::set_input_muted(on),
                Act::AppVolume { device, app, volume } => appvolume::set_mixer_level(&device, &app, volume.clamp(0., 1.)),
                _ => {}
            }
        })
        .detach();
    }

    pub(super) fn sound_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = Vec::new();
        let end = |id: &'static str, now: &AudioSnapshot, choose: fn(String) -> Act, loud: fn(f32) -> Act, mute: fn(bool) -> Act| {
            let ids: Vec<String> = now.devices.iter().map(|d| d.id.clone()).collect();
            let at = audio::volume_to_slider(now.volume);
            vec![
                SettingRow::new(t!("Aparelho"), Select::new(id, t!("Aparelho"), now.devices.iter().map(|d| d.name.clone()), now.devices.iter().position(|d| d.default))
                    .on_select(pick(cx, move |to: usize| choose(ids[to].clone())))).into_any_element(),
                SettingRow::new(t!("Volume"), level(Slider::new((id, 1usize), t!("Volume"), at).on_change(pick(cx, loud)), percent(at))).into_any_element(),
                SettingRow::new(t!("Silenciar"), Switch::new((id, 2usize), t!("Silenciar"), now.muted).bare().on_change(pick(cx, mute))).into_any_element(),
            ]
        };
        match &self.output {
            Some(now) if now.available => groups.push(setting_group(t!("Saída"), end("output", now, |id| Act::Output { id }, Act::Volume, Act::Mute), cx).into_any_element()),
            Some(_) => groups.push(setting_group(t!("Saída"), [fact(t!("Nenhum aparelho de som"), "", cx)], cx).into_any_element()),
            None => {}
        }
        match &self.microphone {
            Some(now) if now.available => groups.push(setting_group(t!("Entrada"), end("input", now, |id| Act::Input { id }, Act::InputVolume, Act::InputMute), cx).into_any_element()),
            Some(_) => groups.push(setting_group(t!("Entrada"), [fact(t!("Nenhum microfone"), "", cx)], cx).into_any_element()),
            None => {}
        }
        for (d, device) in self.mixer.iter().enumerate().filter(|(_, d)| !d.apps.is_empty()) {
            let rows = device.apps.iter().enumerate().map(|(i, app)| {
                let (to, name) = (device.id.clone(), app.name.clone());
                let shown = if app.system { t!("Sons do sistema").into() } else { app.name.clone() };
                let at = if app.level.muted { 0. } else { app.level.volume };
                let slider = Slider::new(("app", d * 1000 + i), shown.clone(), at).on_change(pick(cx, move |volume| Act::AppVolume { device: to.clone(), app: name.clone(), volume }));
                SettingRow::new(shown, level(slider, if app.level.muted { t!("Mudo").into() } else { percent(at) })).into_any_element()
            });
            let title = if device.default { t!("Aplicativos").into() } else { tf!("Aplicativos em {}", device.name) };
            groups.push(setting_group(title, rows, cx).into_any_element());
        }
        groups
    }
}
