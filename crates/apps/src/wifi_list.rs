//! The Wi-Fi switch, the networks in range, and connecting to one: in the dock's panel and in the settings.

use futures::{StreamExt, channel::mpsc};
use gpui::{
    AnyElement, AppContext, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div,
};
use kit::{
    Button, ButtonKind, FluentBuilder as _, Icon, IconButton, IconName, InputEvent, InputState, ListRow, Palette, Switch,
    adapt, empty_state, h_flex, password_field,
    tokens::{icon, space, typography},
    v_flex,
};
use rf_win::sysstatus::{
    radio::{self, Power},
    wifi::{self, Listing, Network, WifiSnapshot},
};
use std::time::Duration;

/// Windows says yes before the connection stands. After this long without one, it failed.
const WAIT: Duration = Duration::from_secs(20);

/// What a click on a network does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Show the way to leave it.
    Leave,
    Join,
    Password,
    /// A sign-in or an old kind of protection, which only Windows' own page handles.
    Windows,
}

fn step(n: &Network) -> Step {
    if n.connected {
        Step::Leave
    } else if !n.needs_password() {
        Step::Join
    } else if n.takes_typed_password() {
        Step::Password
    } else {
        Step::Windows
    }
}

/// It follows the radio and the networks for as long as it is there.
pub struct WifiList {
    now: Option<WifiSnapshot>,
    wifi: wifi::Wifi,
    /// The network whose row is unfolded.
    chosen: Option<String>,
    joining: Option<String>,
    /// Which attempt is running, so that an old one does not speak for a new one.
    attempt: usize,
    failed: Option<(String, SharedString)>,
    switching: bool,
    password: Entity<InputState>,
    _typed: Subscription,
}

impl WifiList {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = mpsc::unbounded();
        let wifi = wifi::subscribe(move |s| {
            let _ = tx.unbounded_send(s.clone());
        });
        cx.spawn(async move |this, cx| {
            while let Some(now) = rx.next().await {
                if this.update(cx, |this, cx| this.take(now, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        let password = cx.new(|cx| InputState::new(window, cx).placeholder(t!("Senha da rede")).masked(true));
        password.update(cx, |s, _| s.set_context_menu_enabled(false));
        let _typed = cx.subscribe_in(&password, window, |this, _, event: &InputEvent, window, cx| {
            if let (InputEvent::PressEnter { .. }, Some(name)) = (event, this.chosen.clone()) {
                this.join_with_password(name, window, cx);
            }
        });
        Self {
            now: None, wifi, chosen: None, joining: None, attempt: 0, failed: None, switching: false, password, _typed,
        }
    }

    fn take(&mut self, now: WifiSnapshot, cx: &mut Context<Self>) {
        let connected = now.connected().map(|n| n.ssid.clone());
        if connected.is_some() && connected == self.joining {
            (self.joining, self.chosen, self.failed) = (None, None, None);
        }
        self.now = Some(now);
        cx.notify();
    }

    fn press(&mut self, network: &Network, window: &mut Window, cx: &mut Context<Self>) {
        if self.joining.is_some() {
            return;
        }
        self.failed = None;
        let same = self.chosen.as_ref() == Some(&network.ssid);
        self.password.update(cx, |s, cx| s.set_value("", window, cx));
        match step(network) {
            Step::Join => self.join(network.ssid.clone(), None, cx),
            Step::Windows => cx.open_url("ms-settings:network-wifi"),
            Step::Leave => self.chosen = (!same).then(|| network.ssid.clone()),
            Step::Password => {
                self.chosen = (!same).then(|| network.ssid.clone());
                if !same {
                    self.password.update(cx, |s, cx| s.focus(window, cx));
                }
            }
        }
        cx.notify();
    }

    fn join_with_password(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.password.read(cx).value().to_string();
        if self.joining.is_some() {
            return;
        }
        if !wifi::valid_password(&typed) {
            self.failed = Some((name, t!("A senha tem de 8 a 63 caracteres").into()));
            return cx.notify();
        }
        self.password.update(cx, |s, cx| s.set_value("", window, cx));
        self.join(name, Some(typed), cx);
    }

    fn join(&mut self, name: String, password: Option<String>, cx: &mut Context<Self>) {
        self.attempt += 1;
        let attempt = self.attempt;
        self.failed = None;
        self.joining = Some(name.clone());
        cx.notify();
        let protected = password.is_some();
        cx.spawn(async move |this, cx| {
            let ssid = name.clone();
            let done = cx.background_spawn(async move { wifi::join(&ssid, password.as_deref()) }).await;
            match &done {
                Ok(()) => cx.background_executor().timer(WAIT).await,
                Err(e) => eprintln!("not connected: {e}"),
            }
            let _ = this.update(cx, |this, cx| {
                if this.attempt == attempt && this.joining.is_some() {
                    this.joining = None;
                    let why = if protected { t!("Não conectou. Confira a senha") } else { t!("Não conectou. Tente de novo") };
                    this.failed = Some((name, why.into()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn switch(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.switching {
            return;
        }
        (self.switching, self.chosen, self.joining, self.failed) = (true, None, None, None);
        cx.notify();
        cx.spawn(async move |this, cx| {
            if let Err(e) = cx.background_spawn(async move { radio::set_blocking(radio::Kind::WiFi, on) }).await {
                eprintln!("the radio did not change: {e}");
            }
            // The list that follows says what the radio really is.
            let _ = this.update(cx, |this, cx| {
                this.switching = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn about(&self, n: &Network) -> SharedString {
        if self.joining.as_ref() == Some(&n.ssid) {
            return t!("Conectando\u{2026}").into();
        }
        if let Some((_, why)) = self.failed.as_ref().filter(|(name, _)| *name == n.ssid) {
            return why.clone();
        }
        match (n.connected, n.known(), n.secured) {
            (true, ..) => t!("Conectada"),
            (_, true, _) => t!("Salva"),
            (.., true) => t!("Protegida"),
            _ => t!("Aberta, sem proteção"),
        }
        .into()
    }

    fn network(&self, i: usize, n: &Network, cx: &mut Context<Self>) -> Div {
        let p = Palette::get(cx);
        let (pressed, name) = (n.clone(), n.ssid.clone());
        let open = self.chosen.as_ref() == Some(&n.ssid);
        let row = ListRow::new(("network", i), n.ssid.clone())
            .subtitle(self.about(n))
            .leading(Icon::new(signal(n.bars)).size(icon::XL).text_color(if n.connected { p.accent } else { p.text_muted }))
            .when(n.secured, |r| r.trailing(Icon::new(IconName::Lock).size(icon::SM).text_color(p.text_muted)))
            .selected(open || n.connected)
            .on_click(cx.listener(move |this, _, window, cx| this.press(&pressed, window, cx)));
        let more = match step(n) {
            Step::Leave => h_flex().justify_end().child(Button::new("leave", t!("Desconectar")).on_click(cx.listener(|this, _, _, cx| {
                this.chosen = None;
                wifi::disconnect();
                cx.notify();
            }))),
            Step::Password => h_flex().gap(space::SM)
                .child(div().flex_1().min_w_0().child(password_field(&self.password, cx)))
                .child(Button::new("join", t!("Conectar")).kind(ButtonKind::Primary).disabled(self.joining.is_some())
                    .on_click(cx.listener(move |this, _, window, cx| this.join_with_password(name.clone(), window, cx)))),
            Step::Join | Step::Windows => div(),
        };
        v_flex().flex_shrink_0().child(row).when(open, |d| d.child(more.px(space::SM).py(space::SM)))
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(now) = &self.now else {
            return empty_state(IconName::Wifi, t!("Procurando redes"), t!("Leva só um instante"), cx).into_any_element();
        };
        if !now.available {
            return empty_state(IconName::WifiOff, t!("Sem Wi-Fi"), t!("Este computador não tem um adaptador ativo"), cx).into_any_element();
        }
        match now.power {
            Power::On => {}
            Power::Off => return empty_state(IconName::WifiOff, t!("Wi-Fi desligado"), t!("Ligue para ver as redes por perto"), cx).into_any_element(),
            Power::Disabled => return empty_state(IconName::WifiOff, t!("Wi-Fi desativado"), t!("O Windows não deixa ligar por aqui"), cx).into_any_element(),
        }
        if now.listing == Listing::Denied {
            return v_flex().size_full()
                .child(empty_state(IconName::MapPin, t!("O Windows escondeu as redes"), t!("Permita a localização para apps da área de trabalho"), cx))
                .child(h_flex().justify_center().child(Button::new("location", t!("Abrir as configurações")).on_click(|_, _, cx| cx.open_url("ms-settings:privacy-location"))))
                .into_any_element();
        }
        if now.networks.is_empty() {
            return empty_state(IconName::Wifi, t!("Nenhuma rede por perto"), t!("Chegue mais perto do roteador ou procure de novo"), cx).into_any_element();
        }
        let rows: Vec<_> = now.networks.iter().enumerate().map(|(i, n)| self.network(i, n, cx)).collect();
        v_flex().id("networks").size_full().gap(space::XXS).overflow_y_scroll().children(rows).into_any_element()
    }
}

fn signal(bars: u8) -> IconName {
    match bars {
        0 => IconName::WifiZero,
        1 | 2 => IconName::WifiLow,
        3 => IconName::WifiHigh,
        _ => IconName::Wifi,
    }
}

impl Render for WifiList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let power = self.now.as_ref().filter(|n| n.available).map(|n| n.power);
        let head = h_flex().gap(space::SM)
            .child(div().flex_1().child(match power {
                Some(Power::On | Power::Off) => Switch::new("radio", "Wi-Fi", power == Some(Power::On))
                    .on_change(adapt(cx.listener(|this: &mut Self, on: &bool, _, cx| this.switch(*on, cx))))
                    .into_any_element(),
                _ => typography::LABEL.apply(div()).child("Wi-Fi").into_any_element(),
            }))
            .child(IconButton::new("scan", IconName::RefreshCw, t!("Procurar redes")).disabled(power != Some(Power::On))
                .on_click(cx.listener(|this, _, _, _| this.wifi.scan())));
        let body = self.body(cx);
        v_flex().size_full().gap(space::MD).child(head).child(div().flex_1().min_h_0().w_full().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_win::sysstatus::wifi::Auth;

    #[test]
    fn a_click_asks_only_for_what_windows_does_not_have() {
        let net = Network { ssid: "Casa".into(), bars: 4, secured: true, profile: None, connected: false, auth: Auth::Wpa2 };
        assert_eq!(step(&net), Step::Password);
        assert_eq!(step(&Network { profile: Some("Casa".into()), ..net.clone() }), Step::Join);
        assert_eq!(step(&Network { secured: false, auth: Auth::Other, ..net.clone() }), Step::Join);
        assert_eq!(step(&Network { auth: Auth::Other, ..net.clone() }), Step::Windows);
        assert_eq!(step(&Network { connected: true, ..net }), Step::Leave);
    }
}
