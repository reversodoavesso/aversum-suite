//! Network adapters (`ncpa.cpl` parity), system proxy settings, and DNS cache flushing.

use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinInet::{
    INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, InternetSetOptionW,
};
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows_registry::CURRENT_USER;

use crate::sysstatus::network::ip_of;

const INTERNET_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_PROP_VIRTUAL: u32 = 53;
const IF_TYPE_IEEE80211: u32 = 71;
const IF_TYPE_TUNNEL: u32 = 131;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterKind {
    Ethernet,
    WiFi,
    Virtual,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub description: String,
    pub kind: AdapterKind,
    pub up: bool,
    pub ipv4: Option<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub mac: Option<String>,
    pub speed_mbps: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proxy {
    pub enabled: bool,
    pub server: String,
    pub bypass_local: bool,
}

fn kind_of(if_type: u32, description: &str) -> AdapterKind {
    if if_type == IF_TYPE_IEEE80211 {
        return AdapterKind::WiFi;
    }
    let lower = description.to_ascii_lowercase();
    let virtual_name = [
        "virtual",
        "hyper-v",
        "vmware",
        "virtualbox",
        "tap-",
        "tun",
        "wireguard",
        "tailscale",
        "zerotier",
        "wintun",
        "loopback",
        "npcap",
        "vpn",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    if virtual_name || if_type == IF_TYPE_TUNNEL || if_type == IF_TYPE_PROP_VIRTUAL {
        AdapterKind::Virtual
    } else if if_type == IF_TYPE_ETHERNET_CSMACD {
        AdapterKind::Ethernet
    } else {
        AdapterKind::Other
    }
}

pub(crate) fn format_mac(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.iter().all(|&b| b == 0) {
        return None;
    }
    let parts: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    Some(parts.join("-"))
}

/// Lists non-loopback network adapters sorted connected-first, Ethernet/Wi-Fi before Virtual/Other, then by name.
pub fn adapters() -> Vec<Adapter> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size = 16 * 1024u32;
    let mut table: Vec<u64> = Vec::new();
    for _ in 0..4 {
        table = vec![0u64; (size as usize).div_ceil(8)];
        let code = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                flags,
                None,
                Some(table.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            )
        };
        match code {
            0 => break,
            111 => continue,
            _ => return Vec::new(),
        }
    }

    let mut list = Vec::new();
    // SAFETY: Windows filled `table` with a valid linked list of IP_ADAPTER_ADDRESSES_LH within `table`.
    unsafe {
        let mut at = table.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while let Some(a) = at.as_ref() {
            at = a.Next;
            if a.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            let name = a.FriendlyName.to_string().unwrap_or_default();
            let description = a.Description.to_string().unwrap_or_default();
            let kind = kind_of(a.IfType, &description);
            let up = a.OperStatus == IfOperStatusUp;

            let mut ipv4 = None;
            let mut u = a.FirstUnicastAddress;
            while let Some(uni) = u.as_ref() {
                if let Some(std::net::IpAddr::V4(v4)) = ip_of(&uni.Address) {
                    ipv4 = Some(v4.to_string());
                    break;
                }
                u = uni.Next;
            }

            let mut gateways = Vec::new();
            let mut g = a.FirstGatewayAddress;
            while let Some(gw) = g.as_ref() {
                gateways.extend(ip_of(&gw.Address));
                g = gw.Next;
            }
            let gateway = gateways
                .iter()
                .find(|ip| ip.is_ipv4())
                .or(gateways.first())
                .map(|ip| ip.to_string());

            let mut dns = Vec::new();
            let mut d = a.FirstDnsServerAddress;
            while let Some(server) = d.as_ref() {
                if let Some(ip) = ip_of(&server.Address).map(|ip| ip.to_string())
                    && !dns.contains(&ip)
                {
                    dns.push(ip);
                }
                d = server.Next;
            }

            let mac_len = (a.PhysicalAddressLength as usize).min(a.PhysicalAddress.len());
            let mac = format_mac(&a.PhysicalAddress[..mac_len]);
            let speed_mbps = (a.TransmitLinkSpeed != u64::MAX && a.TransmitLinkSpeed >= 1_000_000)
                .then(|| a.TransmitLinkSpeed / 1_000_000);

            list.push(Adapter {
                name,
                description,
                kind,
                up,
                ipv4,
                gateway,
                dns,
                mac,
                speed_mbps,
            });
        }
    }

    list.sort_by(|a, b| {
        let rank = |k: AdapterKind| match k {
            AdapterKind::Ethernet => 0u8,
            AdapterKind::WiFi => 1,
            AdapterKind::Virtual => 2,
            AdapterKind::Other => 3,
        };
        (!a.up)
            .cmp(&(!b.up))
            .then_with(|| rank(a.kind).cmp(&rank(b.kind)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

pub(crate) fn split_proxy_override(raw: &str) -> (bool, Vec<String>) {
    let mut bypass_local = false;
    let mut extras = Vec::new();
    for part in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if part.eq_ignore_ascii_case("<local>") {
            bypass_local = true;
        } else {
            extras.push(part.to_owned());
        }
    }
    (bypass_local, extras)
}

pub(crate) fn join_proxy_override(bypass_local: bool, extras: &[String]) -> String {
    let mut parts: Vec<&str> = extras.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if bypass_local {
        parts.push("<local>");
    }
    parts.join(";")
}

pub fn read_proxy() -> Proxy {
    let Ok(key) = CURRENT_USER.open(INTERNET_SETTINGS) else {
        return Proxy::default();
    };
    let enabled = key.get_u32("ProxyEnable").ok().unwrap_or(0) != 0;
    let server = key.get_string("ProxyServer").ok().unwrap_or_default();
    let override_raw = key.get_string("ProxyOverride").ok().unwrap_or_default();
    let (bypass_local, _) = split_proxy_override(&override_raw);
    Proxy { enabled, server, bypass_local }
}

pub fn write_proxy(proxy: &Proxy) -> Result<(), String> {
    let key = CURRENT_USER.create(INTERNET_SETTINGS).map_err(|e| e.to_string())?;
    let existing = key.get_string("ProxyOverride").ok().unwrap_or_default();
    let (_, extras) = split_proxy_override(&existing);
    let override_val = join_proxy_override(proxy.bypass_local, &extras);

    key.set_u32("ProxyEnable", u32::from(proxy.enabled)).map_err(|e| e.to_string())?;
    key.set_string("ProxyServer", proxy.server.trim()).map_err(|e| e.to_string())?;
    key.set_string("ProxyOverride", &override_val).map_err(|e| e.to_string())?;

    // SAFETY: notification-only options pass null buffer and zero length.
    unsafe {
        let _ = InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0);
        let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
    }
    Ok(())
}

/// Enables or disables a network adapter via a single elevated `netsh.exe` call.
pub fn set_adapter_enabled(name: &str, enabled: bool) -> Result<(), String> {
    if name.is_empty() || name.ends_with('\\') || name.chars().any(|c| c == '"' || c.is_control()) {
        return Err(format!("invalid adapter name: {name}"));
    }
    let state = if enabled { "enabled" } else { "disabled" };
    match crate::admin::elevated_cmd("netsh.exe", &["interface", "set", "interface", name, state], &[0]) {
        crate::admin::Outcome::Done => Ok(()),
        crate::admin::Outcome::Declined => Err("declined".into()),
        crate::admin::Outcome::Failed => Err("netsh failed".into()),
    }
}

/// Lists saved Wi-Fi profile names.
pub fn saved_wifi_profiles() -> Vec<String> {
    crate::sysstatus::wifi::saved_profiles()
}

/// Removes a saved Wi-Fi profile by name.
pub fn forget_wifi_profile(name: &str) -> Result<(), String> {
    crate::sysstatus::wifi::forget_profile(name)
}

/// Runs `ipconfig /flushdns` without flashing a console window.
pub fn flush_dns() -> Result<(), String> {
    let out = Command::new("ipconfig")
        .arg("/flushdns")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("ipconfig /flushdns exited with {:?}", out.status.code()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_formatting_and_proxy_bypass_roundtrip() {
        assert_eq!(format_mac(&[0x00, 0x1a, 0x2b, 0x3c, 0x4d, 0xff]).as_deref(), Some("00-1A-2B-3C-4D-FF"));
        assert_eq!(format_mac(&[0, 0, 0, 0, 0, 0]), None);
        assert_eq!(format_mac(&[]), None);

        let (bypass, extras) = split_proxy_override("localhost;10.*;<local>;*.corp.local");
        assert!(bypass);
        assert_eq!(extras, vec!["localhost", "10.*", "*.corp.local"]);
        assert_eq!(join_proxy_override(true, &extras), "localhost;10.*;*.corp.local;<local>");
        assert_eq!(join_proxy_override(false, &extras), "localhost;10.*;*.corp.local");
        assert_eq!(join_proxy_override(true, &[]), "<local>");
    }

    #[test]
    fn adapters_can_be_listed() {
        let list = adapters();
        for a in &list {
            assert!(!a.name.is_empty() || !a.description.is_empty());
        }
        let _ = (read_proxy(), saved_wifi_profiles());
        assert!(set_adapter_enabled("", true).is_err());
        assert!(set_adapter_enabled("bad\"name", false).is_err());
        assert!(set_adapter_enabled("bad\\", false).is_err());
    }
}
