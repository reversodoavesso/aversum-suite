//! Quick settings: switches, volume, brightness, what is playing and power.

use crate::{self as dock, bar, bar::Bar, close_panel, close_when_left, look, toggle_panel, wifi};
use futures::{StreamExt, channel::mpsc};
use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use kit::{
    FluentBuilder as _, Icon, IconButton, IconName, ListRow, Palette, Segmented, Slider, adapt, divider, h_flex, plate,
    tokens::{icon, radius, space, typography},
    v_flex,
};
use std::time::Instant;
use rf_win::{
    dock::power::{Action, display_name, perform, yes_counts},
    sysstatus::{
        audio, brightness, media,
        radio::{self, Kind, Power},
        toggles,
    },
};

pub const WIDTH: f32 = 348.;
pub const HEIGHT: f32 = 640.;
const TILE: f32 = 60.;

enum News {
    Media(media::MediaSnapshot),
    Brightness(brightness::BrightnessSnapshot),
}

pub fn toggle(bar: Entity<Bar>, x: f32, cx: &mut gpui::App) {
    toggle_panel(dock::Kind::Quick, x, WIDTH, HEIGHT, cx, |window, cx| cx.new(|cx| Quick::new(bar, x, window, cx)));
}

pub struct Quick {
    bar: Entity<Bar>,
    x: f32,
    wifi: Option<Power>,
    bluetooth: Option<Power>,
    dark: bool,
    awake: bool,
    playing: Option<media::MediaSession>,
    light: Option<brightness::BrightnessSnapshot>,
    /// The first press of restart or shut down only asks. Since when, for two quick presses are one press that slipped.
    asking: Option<(Action, Instant)>,
    user: SharedString,
    media: media::Media,
    screens: brightness::Screens,
    weather_card: Entity<dock::weather::WeatherCard>,
    update: Option<suite::updates::Notice>,
    focus: FocusHandle,
    _bar: Subscription,
}

impl Quick {
    pub fn new(bar: Entity<Bar>, x: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        close_when_left(window, cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let (tx, mut rx) = mpsc::unbounded();
        let to = tx.clone();
        let media = media::subscribe(move |m| {
            let _ = to.unbounded_send(News::Media(m.clone()));
        });
        // The laptop's own screen only. Other displays answer over a slow line, and a request under way there keeps the
        // process from ending.
        let screens = brightness::open_all(false, move |all| {
            if let Some(b) = all.first() {
                let _ = tx.unbounded_send(News::Brightness(b.clone()));
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some(news) = rx.next().await {
                let kept = this.update(cx, |this, cx| {
                    match news {
                        News::Media(m) => this.playing = m.session,
                        News::Brightness(b) => this.light = b.available.then_some(b),
                    }
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        })
        .detach();
        let _bar = cx.observe(&bar, |_, _, cx| cx.notify());
        let weather_card = cx.new(|cx| dock::weather::WeatherCard::new(window, cx));
        let this = Self {
            bar, x, wifi: None, bluetooth: None, dark: toggles::is_dark(), awake: toggles::is_awake(), playing: None,
            light: None, asking: None, user: display_name().into(), media, screens, weather_card, update: None, focus, _bar,
        };
        this.read_radios(cx);
        cx.spawn(async move |this, cx| {
            let notice = cx.background_spawn(async {
                let started = suite::updates::started_version();
                suite::updates::current_notice(started)
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.update = notice;
                cx.notify();
            });
        })
        .detach();
        this
    }

    fn read_radios(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let (wifi, bluetooth) =
                cx.background_spawn(async { (radio::read_once(Kind::WiFi), radio::read_once(Kind::Bluetooth)) }).await;
            let _ = this.update(cx, |this, cx| {
                (this.wifi, this.bluetooth) = (wifi, bluetooth);
                cx.notify();
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn tile(
        &self, id: &'static str, name: IconName, label: &'static str, state: SharedString, on: bool, able: bool, cx: &mut Context<Self>,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = Palette::get(cx);
        let this = cx.entity();
        plate(id, format!("{label}: {state}"), cx, move |_, cx| if able { this.update(cx, &press) })
            .flex_1()
            .min_w_0()
            .h(px(TILE))
            .px(space::MD)
            .gap(space::MD)
            .rounded(radius::LARGE)
            .bg(if on { p.primary } else { p.pane })
            .when(!able, |d| d.opacity(0.5))
            .when(!able, |d| d.hover(|s| s.bg(p.pane)).active(|s| s.bg(p.pane)))
            .child(Icon::new(name).size(icon::XL).text_color(if on { p.text } else { p.text_muted }))
            .child(
                v_flex().flex_1().min_w_0()
                    .child(typography::BODY.apply(div()).child(label))
                    .child(typography::CAPTION.apply(div()).truncate().text_color(p.text_muted).child(state)),
            )
    }

    fn power(&mut self, action: Action, cx: &mut Context<Self>) {
        let ask = matches!(action, Action::Restart | Action::Shutdown | Action::SignOut);
        if ask {
            match self.asking {
                Some((a, since)) if a == action => if !yes_counts(since.elapsed().as_millis() as u64) { return },
                _ => {
                    self.asking = Some((action, Instant::now()));
                    return cx.notify();
                }
            }
        }
        close_panel(cx);
        cx.background_spawn(async move {
            if let Err(e) = perform(action) {
                eprintln!("{action:?} failed: {e:#}");
            }
        })
        .detach();
    }
}

fn radio_text(state: Option<Power>) -> (SharedString, bool, bool) {
    match state {
        Some(Power::On) => (t!("Ligado").into(), true, true),
        Some(Power::Off) => (t!("Desligado").into(), false, true),
        Some(Power::Disabled) => (t!("Desativado").into(), false, false),
        None => (t!("Indisponível").into(), false, false),
    }
}

impl Render for Quick {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let status = self.bar.read(cx).status.clone();
        let (wifi, wifi_on, _) = radio_text(self.wifi);
        let (networks, x) = (self.bar.clone(), self.x);
        let devices = self.bar.clone();
        let wifi = match status.network.as_ref().map(|n| &n.link) {
            Some(rf_win::sysstatus::network::Link::WiFi { name, .. }) if wifi_on => name.clone().into(),
            _ => wifi,
        };
        let (blue, blue_on, blue_able) = radio_text(self.bluetooth);
        let (dark, awake) = (self.dark, self.awake);
        let on = |v: bool| SharedString::from(if v { t!("Ligado") } else { t!("Desligado") });

        let switches = v_flex()
            .gap(space::SM)
            .child(
                h_flex().gap(space::SM)
                    .child(self.tile("wifi", if wifi_on { IconName::Wifi } else { IconName::WifiOff }, "Wi-Fi", wifi, wifi_on, true, cx, move |_, cx| {
                            let bar = networks.clone();
                            cx.defer(move |cx| wifi::toggle(bar, x, cx));
                        })
                        .child(Icon::new(IconName::ChevronRight).size(icon::MD).text_color(p.text_muted)))
                    .child(self.tile("bluetooth", if blue_on { IconName::Bluetooth } else { IconName::BluetoothOff }, "Bluetooth", blue, blue_on, blue_able || self.bluetooth.is_some(), cx, move |_, cx| {
                            let bar = devices.clone();
                            cx.defer(move |cx| crate::blue::toggle(bar, x, cx));
                        })
                        .child(Icon::new(IconName::ChevronRight).size(icon::MD).text_color(p.text_muted))),
            )
            .child(
                h_flex().gap(space::SM)
                    .child(self.tile("dark", IconName::Moon, t!("Modo escuro"), on(dark), dark, true, cx, |this, cx| {
                        this.dark = !this.dark;
                        let on = this.dark;
                        cx.background_spawn(async move { toggles::set_dark(on) }).detach();
                        cx.notify();
                    }))
                    .child(self.tile("awake", IconName::Coffee, t!("Não suspender"), on(awake), awake, true, cx, |this, cx| {
                        toggles::set_awake(!this.awake);
                        this.awake = toggles::is_awake();
                        cx.notify();
                    })),
            );

        let percent = |v: f32| typography::CAPTION.apply(div()).w(px(36.)).flex_shrink_0().text_right().text_color(p.text_muted).child(format!("{:.0}%", v * 100.));
        let mixer = self.bar.clone();
        let sound = status.audio.clone().filter(|a| a.available).map(|a| {
            let at = audio::volume_to_slider(a.volume);
            let muted = a.muted;
            h_flex().gap(space::SM)
                .child(IconButton::new("mute", bar::volume_icon(Some(&a)), if muted { t!("Ativar o som") } else { t!("Silenciar") })
                    .on_click(move |_, _, cx| cx.background_spawn(async move { audio::set_muted(!muted) }).detach()))
                .child(Slider::new("volume", t!("Volume"), at).on_change(move |v, _, cx| {
                    cx.background_spawn(async move {
                        apps::set_volume(v);
                    })
                    .detach();
                }))
                .child(percent(at))
                .child(IconButton::new("sound", IconName::ChevronRight, t!("Aparelhos e aplicativos")).on_click(move |_, _, cx| {
                    let bar = mixer.clone();
                    cx.defer(move |cx| crate::sound::toggle(bar, x, cx));
                }))
        });
        let light = self.light.clone().map(|b| {
            let at = b.fraction();
            h_flex().gap(space::SM)
                .child(IconButton::new("light", IconName::Sun, t!("Brilho")))
                .child(Slider::new("brightness", t!("Brilho"), at).on_change(adapt(cx.listener(move |this: &mut Self, v: &f32, _, cx| {
                    // Never fully dark: the user would not see the way back.
                    let value = b.value_at(v.max(0.05));
                    this.screens.set(0, value);
                    if let Some(l) = &mut this.light {
                        l.value = value;
                    }
                    cx.notify();
                }))))
                .child(percent(at))
                // As wide as the button beside the volume.
                .child(div().w(px(32.)).flex_shrink_0())
        });

        let bar = self.bar.clone();
        let windows = h_flex().justify_between()
            .child(typography::BODY.apply(div()).child(t!("Janelas")))
            .child(Segmented::new("windows", [t!("Livres"), t!("Mosaico")], usize::from(self.bar.read(cx).settings.tiling))
                .on_select(move |i, _, cx| bar.update(cx, |bar, cx| bar.set_tiling(i == 1, cx))));

        let bar = self.bar.clone();
        let update_row = self.update.as_ref().map(|notice| {
            let (label, icon) = if notice.ready {
                (tf!("Reiniciar para o {} {}", apps::SUITE, notice.version), IconName::RotateCw)
            } else {
                (tf!("Atualização {} disponível", notice.version), IconName::Download)
            };
            let ready = notice.ready;
            ListRow::new("suite-update", label).icon(icon)
                .trailing(Icon::new(IconName::ChevronRight).size(icon::MD).text_color(p.accent))
                .on_click(move |_, _, cx| {
                    close_panel(cx);
                    if ready {
                        apps::updates::open(&["updates"]);
                    } else {
                        apps::updates::open(&["updates", "--apply"]);
                    }
                })
        });

        let style = ListRow::new("look", t!("Aparência")).icon(IconName::Palette)
            .trailing(Icon::new(IconName::ChevronRight).size(icon::MD).text_color(p.text_muted))
            .on_click(move |_, _, cx| {
                let bar = bar.clone();
                cx.defer(move |cx| toggle_panel(dock::Kind::Look, x, WIDTH, look::HEIGHT, cx, |window, cx| cx.new(|cx| look::Look::new(bar, x, window, cx))));
            });

        let playing = self.playing.clone().map(|m| {
            let button = |id: &'static str, name, label: &'static str, able, transport: media::Transport| {
                IconButton::new(id, name, label).disabled(!able).on_click(cx.listener(move |this, _, _, _| this.media.transport(transport)))
            };
            h_flex().h(px(TILE)).px(space::MD).gap(space::MD).rounded(radius::LARGE).bg(p.pane)
                .child(Icon::new(IconName::Music).size(icon::XL).text_color(p.text_muted))
                .child(
                    v_flex().flex_1().min_w_0()
                        .child(typography::BODY.apply(div()).truncate().child(m.title.clone()))
                        .child(typography::CAPTION.apply(div()).truncate().text_color(p.text_muted).child(m.artist.clone())),
                )
                .child(
                    h_flex()
                        .child(button("previous", IconName::SkipBack, t!("Anterior"), m.can_previous, media::Transport::Previous))
                        .child(button("play", if m.playing { IconName::Pause } else { IconName::Play }, if m.playing { t!("Pausar") } else { t!("Tocar") }, m.can_toggle, media::Transport::PlayPause))
                        .child(button("next", IconName::SkipForward, t!("Próxima"), m.can_next, media::Transport::Next)),
                )
        });

        let asking = self.asking.map(|a| a.0);
        let press = |id: &'static str, name, label: &'static str, action| {
            IconButton::new(id, name, label).selected(asking == Some(action)).on_click(cx.listener(move |this, _, _, cx| this.power(action, cx)))
        };
        let buttons = h_flex().gap(space::XXS)
            .child(IconButton::new("settings", IconName::Settings, t!("Ajustes do PC")).on_click(|_, _, cx| crate::open_settings("display", cx)))
            .child(press("lock", IconName::Lock, t!("Bloquear"), Action::Lock))
            .child(press("sleep", IconName::Moon, t!("Suspender"), Action::Sleep))
            .child(press("out", IconName::LogOut, t!("Sair da conta"), Action::SignOut))
            .child(press("restart", IconName::RotateCw, t!("Reiniciar"), Action::Restart))
            .child(press("off", IconName::Power, t!("Desligar"), Action::Shutdown));
        let foot = match asking {
            Some(Action::Restart) => t!("Clique de novo para reiniciar").into(),
            Some(Action::Shutdown) => t!("Clique de novo para desligar").into(),
            Some(Action::SignOut) => t!("Clique de novo para sair").into(),
            _ => match status.battery.filter(|b| b.present).and_then(|b| Some((b.percent?, b.charging))) {
                Some((n, true)) => tf!("{n}%, carregando").into(),
                Some((n, false)) => tf!("{n}% de bateria").into(),
                None => self.user.clone(),
            },
        };

        let tools = h_flex().gap(space::XS).justify_between()
            .child(IconButton::new("tool-capture", IconName::Scissors, t!("Captura")).on_click(|_, _, cx| {
                close_panel(cx);
                if let Some(exe) = apps::beside("capture.exe", "Capture.exe") {
                    cx.background_executor().spawn(async move { let _ = std::process::Command::new(exe).spawn(); }).detach();
                }
            }))
            .child(IconButton::new("tool-clips", IconName::ClipboardPaste, t!("Área de transferência")).on_click(move |_, _, cx| {
                cx.defer(move |cx| crate::clips::toggle(x, cx));
            }))
            .child(IconButton::new("tool-emoji", IconName::Sparkles, t!("Emoji e símbolos")).on_click(move |_, _, cx| {
                cx.defer(move |cx| crate::emoji::toggle(x, cx));
            }))
            .child(IconButton::new("tool-displays", IconName::Monitor, t!("Projetar")).on_click(move |_, _, cx| {
                cx.defer(move |cx| crate::displays::toggle(x, cx));
            }))
            .child(IconButton::new("tool-commands", IconName::Wrench, t!("Ferramentas do sistema")).on_click(move |_, _, cx| {
                cx.defer(move |cx| crate::commands::toggle(x, cx));
            }));

        v_flex()
            .size_full()
            .p(space::LG)
            .gap(space::LG)
            .bg(p.window)
            .text_color(p.text)
            .track_focus(&self.focus)
            .on_key_down(|e, _, cx| {
                if e.keystroke.key == "escape" {
                    close_panel(cx);
                }
            })
            .child(switches)
            .child(v_flex().gap(space::SM).children(sound).children(light))
            .child(windows)
            .children(update_row)
            .child(style)
            .children(playing)
            .child(self.weather_card.clone())
            .child(div().flex_1())
            .child(tools)
            .child(divider(cx))
            .child(
                h_flex().justify_between()
                    .child(typography::CAPTION.apply(div()).truncate().text_color(if asking.is_some() { p.text } else { p.text_muted }).child(foot))
                    .child(buttons),
            )
    }
}
