//! The connection in use, Wi-Fi networks, adapters (`ncpa.cpl`), DNS flush, and system proxy.

use super::*;
use rf_win::{
    control::network::{self as ctl, AdapterKind},
    sysstatus::network::{self, DnsOwner, Link as Net, Reach},
};

impl Settings {
    pub(super) fn enter_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(cx, network::subscribe, |this, now: NetworkSnapshot| this.net = Some(now));
        self.wifi = Some(gpui::AppContext::new(cx, |cx| WifiList::new(window, cx)));
        cx.spawn_in(window, async move |this, cx| {
            let (adapters, proxy, saved_wifi) = cx
                .background_executor()
                .spawn(async { (ctl::adapters(), ctl::read_proxy(), ctl::saved_wifi_profiles()) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.adapters = adapters;
                this.saved_wifi = saved_wifi;
                let server = proxy.server.clone();
                this.proxy = proxy;
                this.proxy_field.update(cx, |s, cx| s.set_value(server, window, cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn read_network_extras(&mut self, cx: &mut Context<Self>) {
        job(
            cx,
            || (ctl::adapters(), ctl::read_proxy(), ctl::saved_wifi_profiles()),
            |this, (adapters, proxy, saved_wifi), _| {
                this.adapters = adapters;
                this.proxy = proxy;
                this.saved_wifi = saved_wifi;
            },
        );
    }

    pub(super) fn network_act(&mut self, act: Act, cx: &mut Context<Self>) {
        match act {
            Act::ProxyEnabled(on) => {
                self.proxy.enabled = on;
                self.proxy.server = self.proxy_field.read(cx).value().trim().to_owned();
                let next = self.proxy.clone();
                self.change(cx, move || ctl::write_proxy(&next), Self::read_network_extras);
            }
            Act::ProxyBypass(on) => {
                self.proxy.bypass_local = on;
                self.proxy.server = self.proxy_field.read(cx).value().trim().to_owned();
                let next = self.proxy.clone();
                self.change(cx, move || ctl::write_proxy(&next), Self::read_network_extras);
            }
            Act::ProxySave => {
                self.proxy.server = self.proxy_field.read(cx).value().trim().to_owned();
                let next = self.proxy.clone();
                job(
                    cx,
                    move || ctl::write_proxy(&next),
                    |this, res, cx| {
                        match res {
                            Ok(()) => cx.emit(Note::Done(t!("Proxy salvo").into())),
                            Err(e) => {
                                eprintln!("proxy not saved: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("O Windows não aceitou a mudança.").into())));
                            }
                        }
                        this.read_network_extras(cx);
                    },
                );
            }
            Act::FlushDns => {
                job(
                    cx,
                    ctl::flush_dns,
                    |_, res, cx| match res {
                        Ok(()) => cx.emit(Note::Done(t!("Cache DNS limpo").into())),
                        Err(e) => {
                            eprintln!("flush dns failed: {e}");
                            cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível limpar o cache DNS.").into())));
                        }
                    },
                );
            }
            Act::ToggleAdapter { name, enable } => {
                job(
                    cx,
                    move || ctl::set_adapter_enabled(&name, enable),
                    move |this, res, cx| {
                        match res {
                            Ok(()) => cx.emit(Note::Done(if enable { t!("Adaptador ativado") } else { t!("Adaptador desativado") }.into())),
                            Err(e) if e == "declined" => cx.emit(Note::Refused(Refusal::Failed(t!("Ação cancelada pelo usuário.").into()))),
                            Err(e) => {
                                eprintln!("adapter toggle failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível alterar o adaptador.").into())));
                            }
                        }
                        this.read_network_extras(cx);
                    },
                );
            }
            Act::ForgetWifi { profile } => {
                let shown = profile.clone();
                job(
                    cx,
                    move || ctl::forget_wifi_profile(&profile),
                    move |this, res, cx| {
                        match res {
                            Ok(()) => cx.emit(Note::Done(tf!("Rede {shown} esquecida").into())),
                            Err(e) => {
                                eprintln!("forget wifi failed: {e}");
                                cx.emit(Note::Refused(Refusal::Failed(t!("Não foi possível esquecer a rede Wi-Fi.").into())));
                            }
                        }
                        this.read_network_extras(cx);
                    },
                );
            }
            _ => {}
        }
    }

    pub(super) fn network_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut groups = Vec::new();
        if let Some(n) = self.net.as_ref() {
            let link = match &n.link {
                Net::Disconnected => t!("Sem conexão").into(),
                Net::Ethernet => t!("Cabo").into(),
                Net::WiFi { name, .. } => tf!("Wi-Fi, {name}"),
                Net::Cellular => t!("Rede móvel").into(),
                Net::Other => t!("Outra").into(),
            };
            let reach = match n.reach {
                Reach::Internet => t!("Com internet"),
                Reach::SignIn => t!("Pede login na página da rede"),
                Reach::Local => t!("Sem internet"),
                Reach::None => "",
            };
            let speed = n.speed_mbps.map(|s| format!("{s} Mb/s"));
            let mut rows = vec![SettingRow::new(link, muted(speed.unwrap_or_default(), cx)).about(reach).into_any_element()];
            if let Some(address) = &n.address {
                let gateway = n.gateway.clone().unwrap_or_default();
                rows.push(fact(t!("Endereço e roteador"), format!("{address}, {gateway}").trim_end_matches(", ").to_owned(), cx));
            }
            if !n.dns.is_empty() {
                let named = n.dns.iter().map(|d| match network::dns_owner(d, n.gateway.as_deref()) {
                    DnsOwner::Known(who) => format!("{d} ({who})"),
                    DnsOwner::Router => tf!("{d} (roteador)"),
                    _ => d.clone(),
                });
                rows.push(fact("DNS", named.take(2).collect::<Vec<_>>().join(", "), cx));
            }
            groups.push(setting_group(t!("Conexão"), rows, cx).into_any_element());
        }
        if let Some(w) = self.wifi.clone() {
            groups.push(div().w_full().h(px(280.)).px(space::MD).child(w).into_any_element());
        }
        if !self.adapters.is_empty() {
            let mut rows: Vec<AnyElement> = self
                .adapters
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let icon = match a.kind {
                        AdapterKind::WiFi => IconName::Wifi,
                        AdapterKind::Ethernet => IconName::Network,
                        AdapterKind::Virtual => IconName::Globe,
                        AdapterKind::Other => IconName::Network,
                    };
                    let mut details = Vec::new();
                    if let Some(ip) = &a.ipv4 {
                        details.push(format!("IPv4: {ip}"));
                    }
                    if let Some(mac) = &a.mac {
                        details.push(format!("MAC: {mac}"));
                    }
                    if let Some(speed) = a.speed_mbps {
                        details.push(format!("{speed} Mb/s"));
                    }
                    if !a.dns.is_empty() {
                        details.push(format!("DNS: {}", a.dns.iter().take(2).cloned().collect::<Vec<_>>().join(", ")));
                    }
                    let about = if details.is_empty() { a.description.clone() } else { details.join(" · ") };
                    let badge = if a.up {
                        Badge::new(t!("Conectado"), Tone::Success)
                    } else {
                        Badge::new(t!("Desconectado"), Tone::Neutral)
                    };
                    let title = if a.name.is_empty() { a.description.clone() } else { a.name.clone() };
                    let trailing = h_flex().gap(space::SM).items_center()
                        .child(badge)
                        .when(!a.name.is_empty(), |d| d.child(
                            Button::new(("adapter-toggle", i), if a.up { t!("Desativar") } else { t!("Ativar") })
                                .on_click(press(cx, Act::ToggleAdapter { name: a.name.clone(), enable: !a.up })),
                        ));
                    SettingRow::new(title, trailing).about(about).icon(icon).into_any_element()
                })
                .collect();
            rows.push(
                SettingRow::new(
                    t!("Cache DNS"),
                    Button::new("flush-dns", t!("Limpar cache DNS")).icon(IconName::RefreshCw).on_click(press(cx, Act::FlushDns)),
                )
                .into_any_element(),
            );
            groups.push(setting_group(t!("Adaptadores de rede"), rows, cx).into_any_element());
        }
        if !self.saved_wifi.is_empty() {
            let wifi_rows: Vec<AnyElement> = self
                .saved_wifi
                .iter()
                .enumerate()
                .map(|(i, profile)| {
                    SettingRow::new(
                        profile.clone(),
                        Button::new(("forget-wifi", i), t!("Esquecer"))
                            .icon(IconName::Trash)
                            .on_click(press(cx, Act::ForgetWifi { profile: profile.clone() })),
                    )
                    .icon(IconName::Wifi)
                    .into_any_element()
                })
                .collect();
            groups.push(setting_group(t!("Redes Wi-Fi salvas"), wifi_rows, cx).into_any_element());
        }
        let proxy_rows = vec![
            SettingRow::new(
                t!("Usar servidor proxy"),
                Switch::new("proxy-enabled", t!("Usar servidor proxy"), self.proxy.enabled)
                    .bare()
                    .on_change(pick(cx, Act::ProxyEnabled)),
            )
            .into_any_element(),
            SettingRow::new(
                t!("Endereço do proxy"),
                h_flex()
                    .gap(space::SM)
                    .child(div().w(px(210.)).child(kit::text_input(&self.proxy_field, cx)))
                    .child(Button::new("proxy-save", t!("Salvar proxy")).on_click(press(cx, Act::ProxySave))),
            )
            .into_any_element(),
            SettingRow::new(
                t!("Ignorar proxy para endereços locais"),
                Switch::new("proxy-bypass", t!("Ignorar proxy para endereços locais"), self.proxy.bypass_local)
                    .bare()
                    .on_change(pick(cx, Act::ProxyBypass)),
            )
            .into_any_element(),
        ];
        groups.push(setting_group(t!("Proxy do sistema"), proxy_rows, cx).into_any_element());
        groups
    }
}
