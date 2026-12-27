//! Where the sound goes, the microphone, and the volume of each program that plays.

use crate::{Kind, bar::Bar, close_panel, close_when_left, quick, toggle_panel};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, px};
use kit::{
    Button, ButtonKind, IconButton, IconName, Palette, ScrollArea, Select, Slider, adapt, divider, empty_state, h_flex, section_label,
    tokens::{space, typography},
    v_flex,
};
use rf_win::{
    appvolume::{self, MixerDevice},
    sysstatus::{Subscription, audio::{self, AudioSnapshot}},
};
use std::time::Duration;

const HEIGHT: f32 = 516.;
/// Windows does not tell when a program starts to play.
const AGAIN: Duration = Duration::from_secs(1);

pub struct Sound {
    bar: Entity<Bar>,
    x: f32,
    output: Option<AudioSnapshot>,
    input: Option<AudioSnapshot>,
    mixer: Vec<MixerDevice>,
    focus: FocusHandle,
    _follow: [Subscription; 2],
}

pub fn toggle(bar: Entity<Bar>, x: f32, cx: &mut App) {
    toggle_panel(Kind::Sound, x, quick::WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Sound::new(bar, x, window, cx)));
}

fn percent(v: f32, cx: &App) -> impl IntoElement + use<> {
    typography::CAPTION.apply(div()).w(px(36.)).flex_shrink_0().text_right().text_color(Palette::get(cx).text_muted).child(format!("{:.0}%", v * 100.))
}

impl Sound {
    fn new(bar: Entity<Bar>, x: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let (tx, mut rx) = mpsc::unbounded();
        let to = tx.clone();
        let _follow = [
            audio::subscribe(move |s| drop(to.unbounded_send((true, s.clone())))),
            audio::subscribe_input(move |s| drop(tx.unbounded_send((false, s.clone())))),
        ];
        cx.spawn(async move |this, cx| {
            while let Some((out, now)) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    *(if out { &mut this.output } else { &mut this.input }) = Some(now);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        }).detach();
        cx.spawn(async move |this, cx| loop {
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
            cx.background_executor().timer(AGAIN).await;
        }).detach();
        Self { bar, x, output: None, input: None, mixer: Vec::new(), focus, _follow }
    }

    /// The devices of one direction, with the level of the one in use.
    fn end(&self, out: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = (if out { &self.output } else { &self.input }).as_ref().filter(|n| n.available)?;
        let ids: Vec<String> = now.devices.iter().map(|d| d.id.clone()).collect();
        let (title, id, level_id, mute_id) = if out { (t!("Saída"), "output", "output-level", "output-mute") } else { (t!("Microfone"), "input", "input-level", "input-mute") };
        let (at, muted) = (audio::volume_to_slider(now.volume), now.muted);
        let icon = match (out, muted) {
            (true, _) => crate::bar::volume_icon(Some(now)),
            (false, true) => IconName::MicOff,
            (false, false) => IconName::Mic,
        };
        Some(v_flex().gap(space::SM)
            .child(section_label(title, cx).px(px(0.)))
            .child(Select::new(id, title, now.devices.iter().map(|d| d.name.clone()), now.devices.iter().position(|d| d.default)).on_select(move |i, _, cx| {
                let id = ids[i].clone();
                cx.background_spawn(async move { if out { audio::set_default_output(&id) } else { audio::set_default_input(&id) } }).detach();
            }))
            .child(h_flex().gap(space::SM)
                .child(IconButton::new(mute_id, icon, if muted { t!("Ativar") } else { t!("Silenciar") })
                    .on_click(move |_, _, cx| cx.background_spawn(async move { if out { audio::set_muted(!muted) } else { audio::set_input_muted(!muted) } }).detach()))
                .child(Slider::new(level_id, title, at).on_change(move |v, _, cx| cx.background_spawn(async move {
                    if out { apps::set_volume(v) } else { audio::set_input_volume(v) }
                }).detach()))
                .child(percent(at, cx)))
            .into_any_element())
    }

    fn apps(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.mixer.iter().enumerate().filter(|(_, d)| !d.apps.is_empty()).flat_map(|(d, device)| {
            let title = if device.default { t!("Aplicativos").into() } else { tf!("Aplicativos em {}", device.name) };
            let rows = device.apps.iter().enumerate().map(|(i, app)| {
                let name: SharedString = if app.system { t!("Sons do sistema").into() } else { app.name.clone().into() };
                let at = if app.level.muted { 0. } else { app.level.volume };
                let slider = Slider::new(("app", d * 1000 + i), name.clone(), at).on_change(adapt(cx.listener(move |this, v: &f32, _, cx| {
                    let Some(device) = this.mixer.get_mut(d) else { return };
                    let Some(app) = device.apps.get_mut(i) else { return };
                    (app.level.volume, app.level.muted) = (*v, false);
                    appvolume::set_mixer_level(&device.id, &app.name, *v);
                    cx.notify();
                })));
                v_flex().child(typography::BODY.apply(div()).truncate().child(name)).child(h_flex().gap(space::SM).child(slider).child(percent(at, cx))).into_any_element()
            }).collect::<Vec<_>>();
            std::iter::once(section_label(title, cx).px(px(0.)).truncate().into_any_element()).chain(rows).collect::<Vec<_>>()
        }).collect()
    }
}

impl Render for Sound {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let (bar, x) = (self.bar.clone(), self.x);
        let none = self.output.as_ref().is_some_and(|o| !o.available) && self.input.as_ref().is_some_and(|i| !i.available);
        let body = if none {
            empty_state(IconName::VolumeX, t!("Nenhum aparelho de som"), t!("Ligue uma caixa ou um fone ao PC."), cx).into_any_element()
        } else {
            ScrollArea::new("sound", v_flex().pr(space::MD).gap(space::MD).children(self.end(true, cx)).children(self.apps(cx)).children(self.end(false, cx))).into_any_element()
        };
        v_flex()
            .size_full()
            .p(space::LG)
            .gap(space::MD)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(div().flex_1().min_h_0().w_full().child(body))
            .child(divider(cx))
            .child(
                h_flex().justify_between()
                    .child(IconButton::new("back", IconName::ChevronLeft, t!("Voltar")).on_click(move |_, _, cx| {
                        let bar = bar.clone();
                        cx.defer(move |cx| quick::toggle(bar, x, cx));
                    }))
                    .child(Button::new("more", t!("Configurações de som")).kind(ButtonKind::Ghost).on_click(|_, _, cx| crate::open_settings("sound", cx))),
            )
    }
}
