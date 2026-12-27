//! The connection in use and the Wi-Fi networks.

use super::*;
use rf_win::sysstatus::network::{self, DnsOwner, Link as Net, Reach};

impl Settings {
    pub(super) fn enter_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(cx, network::subscribe, |this, now: NetworkSnapshot| this.net = Some(now));
        self.wifi = Some(gpui::AppContext::new(cx, |cx| WifiList::new(window, cx)));
    }

    pub(super) fn network_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let facts = self.net.as_ref().map(|n| {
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
            setting_group(t!("Conexão"), rows, cx).into_any_element()
        });
        let list = self.wifi.clone().map(|w| div().flex_1().min_h_0().w_full().px(space::MD).child(w).into_any_element());
        facts.into_iter().chain(list).collect()
    }
}
