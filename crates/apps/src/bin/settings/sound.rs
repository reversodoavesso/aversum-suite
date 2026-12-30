//! Where sound plays, the microphone, communications defaults, system sounds shortcut, and the volume of each app.

use super::*;
use gpui::AppContext;
use kit::Select;
use rf_win::{appvolume, sysstatus::audio};
use std::os::windows::process::CommandExt;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

impl Settings {
    pub(super) fn enter_sound(&mut self, cx: &mut Context<Self>) {
        self.follow(cx, audio::subscribe, |this, now: AudioSnapshot| this.output = Some(now));
        self.follow(cx, audio::subscribe_input, |this, now: AudioSnapshot| this.microphone = Some(now));
        self.read_comm_defaults(cx);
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

    fn read_comm_defaults(&mut self, cx: &mut Context<Self>) {
        job(
            cx,
            || (audio::default_communications_output(), audio::default_communications_input()),
            |this, (out_id, in_id), _| {
                this.comm_output = out_id;
                this.comm_input = in_id;
            },
        );
    }

    pub(super) fn sound_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::CommOutput { id } | Act::CommInput { id } => {
                job(
                    cx,
                    move || audio::set_default_communications(&id),
                    |this, res, cx| {
                        if let Err(e) = res {
                            eprintln!("comm device failed: {e}");
                            cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into())));
                        }
                        this.read_comm_defaults(cx);
                    },
                );
            }
            Act::OpenSoundScheme => {
                cx.background_spawn(async move {
                    let _ = std::process::Command::new("rundll32.exe")
                        .args(["shell32.dll,Control_RunDLL", "mmsys.cpl,,2"])
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn();
                })
                .detach();
            }
            // The snapshot that follows says what the sound really is.
            other => {
                cx.background_spawn(async move {
                    match other {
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
        }
    }

    pub(super) fn sound_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = Vec::new();
        let end = |id: &'static str, now: &AudioSnapshot, comm_now: Option<&str>, choose: fn(String) -> Act, choose_comm: fn(String) -> Act, loud: fn(f32) -> Act, mute: fn(bool) -> Act| {
            let ids: Vec<String> = now.devices.iter().map(|d| d.id.clone()).collect();
            let comm_ids = ids.clone();
            let names: Vec<String> = now.devices.iter().map(|d| d.name.clone()).collect();
            let at = audio::volume_to_slider(now.volume);
            let comm_at = comm_now.and_then(|c| ids.iter().position(|i| i == c));
            let mut rows = vec![
                SettingRow::new(t!("Aparelho"), Select::new(id, t!("Aparelho"), names.clone(), now.devices.iter().position(|d| d.default))
                    .on_select(pick(cx, move |to: usize| choose(ids[to].clone())))).into_any_element(),
            ];
            if !now.devices.is_empty() {
                rows.push(
                    SettingRow::new(
                        t!("Comunicação"),
                        Select::new(format!("{id}-comm"), t!("Comunicação"), names, comm_at)
                            .on_select(pick(cx, move |to: usize| choose_comm(comm_ids[to].clone()))),
                    )
                    .about(t!("Dispositivo padrão para chamadas"))
                    .into_any_element(),
                );
            }
            rows.push(SettingRow::new(t!("Volume"), level(Slider::new((id, 1usize), t!("Volume"), at).on_change(pick(cx, loud)), percent(at))).into_any_element());
            rows.push(SettingRow::new(t!("Silenciar"), Switch::new((id, 2usize), t!("Silenciar"), now.muted).bare().on_change(pick(cx, mute))).into_any_element());
            rows
        };
        match &self.output {
            Some(now) if now.available => groups.push(setting_group(t!("Saída"), end("output", now, self.comm_output.as_deref(), |id| Act::Output { id }, |id| Act::CommOutput { id }, Act::Volume, Act::Mute), cx).into_any_element()),
            Some(_) => groups.push(setting_group(t!("Saída"), [fact(t!("Nenhum aparelho de som"), "", cx)], cx).into_any_element()),
            None => {}
        }
        match &self.microphone {
            Some(now) if now.available => groups.push(setting_group(t!("Entrada"), end("input", now, self.comm_input.as_deref(), |id| Act::Input { id }, |id| Act::CommInput { id }, Act::InputVolume, Act::InputMute), cx).into_any_element()),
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
        groups.push(
            setting_group(
                t!("Sons do sistema"),
                [SettingRow::new(
                    t!("Esquema de sons do Windows"),
                    Button::new("sound-scheme", t!("Abrir sons do sistema"))
                        .icon(IconName::Volume2)
                        .on_click(press(cx, Act::OpenSoundScheme)),
                )
                .into_any_element()],
                cx,
            )
            .into_any_element(),
        );
        groups
    }
}
