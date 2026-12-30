//! Resolution, refresh rate, scale and brightness.

use super::*;
use kit::{Answer, Dialog, Select};
use rf_win::{
    control::display::{self, Mode},
    sysstatus::brightness,
};
use std::time::Duration;

/// How long a new mode stays when nobody says that it can be seen.
const TRIAL: u32 = 15;

/// A mode on show and not kept yet.
pub struct Trial {
    pub device: String,
    mode: Mode,
    left: u32,
}

impl Settings {
    pub(super) fn enter_screen(&mut self, cx: &mut Context<Self>) {
        self.read_monitors(cx);
        let (tx, mut rx) = mpsc::unbounded();
        let screens = brightness::open_all(true, move |all| {
            let _ = tx.unbounded_send(all.first().cloned());
        });
        self.light = Some((screens, None));
        cx.spawn(async move |this, cx| {
            while let Some(now) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    if let Some(light) = &mut this.light {
                        light.1 = now.filter(|b| b.available);
                    }
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn read_monitors(&mut self, cx: &mut Context<Self>) {
        job(cx, display::monitors, |this, all, _| this.monitors = Feed::Ready(all));
        job(cx, display::installed_color_profiles, |this, all, _| this.color_profiles = all);
    }

    pub(super) fn screen_act(&mut self, act: Act, cx: &mut Context<Self>) -> Outcome {
        match act {
            Act::TryMode { device, width, height, hertz } => {
                if self.trial.is_some() {
                    return Err(Refusal::Failed(t!("Responda antes sobre a resolução que está na tela.").into()));
                }
                let mode = Mode { width, height, hertz };
                let to = device.clone();
                job(cx, move || display::try_mode(&to, mode), move |this, tried, cx| match tried {
                    Ok(()) => this.count_down(Trial { device, mode, left: TRIAL }, cx),
                    Err(e) => {
                        eprintln!("{e}");
                        cx.emit(Note::Refused(Refusal::Failed(t!("O monitor não aceitou esse modo.").into())));
                    }
                });
            }
            Act::KeepMode(keep) => {
                if let Some(Trial { device, mode, .. }) = self.trial.take() {
                    let work = move || {
                        if keep {
                            return display::keep(&device, mode);
                        }
                        display::put_back(&device);
                        Ok(())
                    };
                    self.change(cx, work, Self::read_monitors);
                }
            }
            Act::Scale { device, percent } => {
                let to = self.monitors.get().and_then(|all| all.iter().find(|m| m.device == device)).and_then(|m| m.scale.as_ref()).and_then(|s| s.choices.iter().position(|c| *c == percent));
                let Some(to) = to else { return Err(Refusal::Wrong(format!("{percent}%"))) };
                self.change(cx, move || display::set_scale(&device, to), Self::read_monitors);
            }
            Act::Brightness(v) => {
                let Some((screens, Some(b))) = &mut self.light else {
                    return failed(t!("O brilho da tela não foi lido. Abra a página Tela e tente de novo."));
                };
                // Never fully dark: the user would not see the way back.
                b.value = b.value_at(v.clamp(0.05, 1.));
                screens.set(0, b.value);
            }
            Act::OpenColorCpl => launch(cx, || rf_win::shell::open(Path::new("colorcpl.exe"))),
            _ => {}
        }
        done()
    }

    fn count_down(&mut self, trial: Trial, cx: &mut Context<Self>) {
        self.trial = Some(trial);
        self.read_monitors(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let over = this.update(cx, |this, cx| {
                    let Some(trial) = &mut this.trial else { return true };
                    trial.left = trial.left.saturating_sub(1);
                    let over = trial.left == 0;
                    if over {
                        let _ = this.screen_act(Act::KeepMode(false), cx);
                    }
                    cx.notify();
                    over
                });
                if over.unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The question whether the mode can be seen.
    pub(super) fn question(&self, cx: &mut Context<Self>) -> Option<Dialog> {
        let left = self.trial.as_ref()?.left;
        let answer = pick(cx, |a: Answer| Act::KeepMode(a == Answer::Confirm));
        Some(Dialog::new("keep-mode", t!("Manter esta resolução?"), t!("Manter")).text(tf!("A anterior volta em {left} s.")).cancel(t!("Voltar")).on_answer(answer))
    }

    pub(super) fn screen_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all = match self.monitors.get() {
            Some(all) if !all.is_empty() => all,
            Some(_) => return vec![empty_state(IconName::Monitor, t!("Nenhum monitor"), t!("O Windows não informou nenhuma tela."), cx).into_any_element()],
            None => return Vec::new(),
        };
        let light = self.light.as_ref().and_then(|l| l.1.clone()).map(|b| {
            let at = b.fraction();
            SettingRow::new(t!("Brilho"), level(Slider::new("brightness", t!("Brilho"), at).on_change(pick(cx, Act::Brightness)), percent(at))).icon(IconName::Sun).into_any_element()
        });
        let mut light = light;
        let mut groups: Vec<AnyElement> = all.iter().enumerate().map(|(i, m)| {
            let name = match (m.name.is_empty(), m.primary && all.len() > 1) {
                (true, _) => tf!("Monitor {}", i + 1),
                (_, true) => tf!("{} (principal)", m.name),
                _ => m.name.clone(),
            };
            let sizes = m.sizes();
            let size = (m.mode.width, m.mode.height);
            let to_size: Vec<Option<Mode>> = sizes.iter().map(|s| m.at_size(*s)).collect();
            let rates = m.rates(size);
            let act = |device: &str, mode: Mode| Act::TryMode { device: device.into(), width: mode.width, height: mode.height, hertz: mode.hertz };
            let (d1, d2, d3) = (m.device.clone(), m.device.clone(), m.device.clone());
            let (now, rates_too) = (m.mode, rates.clone());
            let mut rows = vec![
                SettingRow::new(t!("Resolução"), Select::new(("size", i), t!("Resolução"), sizes.iter().map(|(w, h)| format!("{w} × {h}")), sizes.iter().position(|s| *s == size))
                    .on_select(pick(cx, move |to: usize| act(&d1, to_size[to].unwrap_or(now))))).into_any_element(),
                SettingRow::new(t!("Taxa de atualização"), Select::new(("rate", i), t!("Taxa de atualização"), rates.iter().map(|r| format!("{r} Hz")), rates.iter().position(|r| *r == m.mode.hertz))
                    .on_select(pick(cx, move |to: usize| act(&d2, Mode { hertz: rates_too[to], ..now })))).into_any_element(),
            ];
            if let Some(s) = &m.scale {
                let choices = s.choices.clone();
                rows.push(SettingRow::new(t!("Escala"), Select::new(("scale", i), t!("Escala"), s.choices.iter().enumerate().map(|(i, c)| format!("{c}%{}", if i == s.recommended { t!(" (recomendada)") } else { "" })), Some(s.now))
                    .on_select(pick(cx, move |to: usize| Act::Scale { device: d3.clone(), percent: choices[to] }))).about(t!("Tamanho do texto e dos controles")).into_any_element());
            }
            // Windows tells the brightness of the first screen first.
            rows.extend(light.take());
            setting_group(name, rows, cx).into_any_element()
        }).collect();
        let sample = if self.color_profiles.is_empty() {
            t!("Nenhum perfil ICC encontrado").into()
        } else {
            let preview = self.color_profiles.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            tf!("{} perfis instalados: {preview}", self.color_profiles.len())
        };
        groups.push(
            setting_group(
                t!("Gerenciamento de cores"),
                [SettingRow::new(
                    t!("Perfis de cor ICC"),
                    Button::new("open-color-cpl", t!("Abrir perfis de cor"))
                        .icon(IconName::Palette)
                        .on_click(press(cx, Act::OpenColorCpl)),
                )
                .about(sample)
                .into_any_element()],
                cx,
            )
            .into_any_element(),
        );
        groups
    }
}
