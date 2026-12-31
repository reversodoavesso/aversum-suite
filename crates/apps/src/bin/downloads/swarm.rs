//! How the torrents meet others: through a proxy, bound to one network device, away from blocked addresses; for how long each one is
//! sent on; and which version of BitTorrent a torrent is of.
//!
//! What the engine (librqbit 9.1) can and cannot do, said plainly in the window too:
//! - A SOCKS5 proxy carries the connections to people and the HTTP(S) trackers. The DHT, UDP trackers and the files that also come
//!   from the web cannot go through it, so with a proxy they are all off: nothing leaves outside it. A proxy that does not answer stops
//!   the torrents rather than letting them go around it.
//! - Binding to a network device is done by the engine on Linux and macOS. Windows has no way for it, and the engine refuses to start
//!   with it, so it is not offered there.
//! - A blocklist is read when the torrents start: a change counts from the next start of the program.

use std::{net::{Ipv4Addr, Ipv6Addr}, path::PathBuf, str::FromStr, sync::Mutex};

use serde::{Deserialize, Serialize};
use sha2::Digest;

/// What the engine is started with. Set when the program starts; a change counts from the next start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub proxy: Option<String>,
    pub device: Option<String>,
    pub blocklist: Option<PathBuf>,
}

static NET: Mutex<Net> = Mutex::new(Net { proxy: None, device: None, blocklist: None });

pub fn set(net: Net) {
    *NET.lock().unwrap_or_else(|e| e.into_inner()) = net;
}

pub fn get() -> Net {
    NET.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Whether this system lets the engine bind to a device.
pub const DEVICES: bool = cfg!(any(target_os = "linux", target_os = "macos"));

/// The file of the blocklist that was imported.
pub fn blocklist_file() -> PathBuf {
    apps::data_dir().join("blocklist.p2p")
}

/// A proxy as the engine takes it: `socks5://[user:password@]host:port`.
pub fn proxy_said(text: &str) -> Result<String, String> {
    let text = text.trim();
    let url = url::Url::parse(text).map_err(|_| t!("Escreva o proxy como socks5://endereço:porta.").to_owned())?;
    if !matches!(url.scheme(), "socks5" | "socks5h") {
        return Err(t!("Só um proxy SOCKS5 serve aqui.").into());
    }
    if url.host_str().is_none_or(str::is_empty) || url.port().is_none() {
        return Err(t!("Escreva o proxy como socks5://endereço:porta.").into());
    }
    Ok(text.replacen("socks5h://", "socks5://", 1))
}

/// A proxy to show: without its password.
pub fn proxy_shown(proxy: &str) -> String {
    match url::Url::parse(proxy) {
        Ok(mut url) if url.password().is_some() => {
            let _ = url.set_password(Some("•••"));
            url.to_string()
        }
        _ => proxy.to_owned(),
    }
}

/// Whether a tracker can be reached through a SOCKS5 proxy by the engine.
pub fn through_proxy(tracker: &str) -> bool {
    let t = tracker.trim().to_ascii_lowercase();
    t.starts_with("http://") || t.starts_with("https://")
}

/// A blocklist as the engine reads it, from the lines of one in the P2P form (`name:first-last`), of ranges (`first - last`) or of
/// networks (`1.2.3.0/24`). Gives the text to write and how many ranges it has.
pub fn blocklist(text: &str) -> (String, usize) {
    let mut out = String::new();
    let mut count = 0;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some((first, last)) = range(line) else { continue };
        out.push_str(&format!("imported:{first}-{last}\n"));
        count += 1;
    }
    (out, count)
}

fn range(line: &str) -> Option<(String, String)> {
    if let Some((net, bits)) = line.split_once('/') {
        let bits: u32 = bits.trim().parse().ok()?;
        return match std::net::IpAddr::from_str(net.trim()).ok()? {
            std::net::IpAddr::V4(a) if bits <= 32 => {
                let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
                let first = u32::from(a) & mask;
                Some((Ipv4Addr::from(first).to_string(), Ipv4Addr::from(first | !mask).to_string()))
            }
            std::net::IpAddr::V6(a) if bits <= 128 => {
                let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
                let first = u128::from(a) & mask;
                Some((Ipv6Addr::from(first).to_string(), Ipv6Addr::from(first | !mask).to_string()))
            }
            _ => None,
        };
    }
    // A name may have colons; the addresses are after the last one, or for IPv6 after the first.
    let ips = if line.matches(':').count() > 2 { line.split_once(':').map_or(line, |(_, r)| r) } else { line.rsplit_once(':').map_or(line, |(_, r)| r) };
    let (first, last) = ips.split_once('-')?;
    let (first, last) = (std::net::IpAddr::from_str(first.trim()).ok()?, std::net::IpAddr::from_str(last.trim()).ok()?);
    (first.is_ipv4() == last.is_ipv4() && first <= last).then(|| (first.to_string(), last.to_string()))
}

/// For how long one torrent is sent on, when it is not as the preferences say.
pub const SEEDS: [&str; 7] = [
    m!("Como nas preferências"),
    m!("Não enviar"),
    m!("Até enviar o mesmo tanto"),
    m!("Até enviar o dobro"),
    m!("Por 1 hora depois de pronto"),
    m!("Por 1 dia depois de pronto"),
    m!("Sempre"),
];

/// Whether a torrent was sent on enough by its own rule, one of [`SEEDS`]. None follows the preferences.
pub fn sent_enough(rule: usize, sent: u64, total: u64, ended: i64, now: i64) -> Option<bool> {
    let hours = |h: i64| ended > 0 && now - ended >= h * 3_600_000;
    match rule {
        1 => Some(true),
        2 => Some(sent >= total),
        3 => Some(sent >= total.saturating_mul(2)),
        4 => Some(hours(1)),
        5 => Some(hours(24)),
        6 => Some(false),
        _ => None,
    }
}

/// The version of BitTorrent of a torrent file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Version {
    #[default]
    V1,
    /// Both: what has the first version can take it.
    Hybrid,
    /// Only the second, which the engine does not take yet.
    V2,
}

/// The kind of a torrent and its numbers: the SHA-1 of version 1 and the SHA-256 of version 2, from its file.
pub fn version(torrent: &[u8]) -> Option<(Version, Option<String>, Option<String>)> {
    let info = value_of(torrent, b"info")?;
    let keys = keys(info)?;
    let (v1, v2) = (keys.iter().any(|k| *k == b"pieces"), keys.iter().any(|k| *k == b"file tree"));
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let sha1 = v1.then(|| hex(&sha1_of(info)));
    let sha256 = v2.then(|| hex(&sha2::Sha256::digest(info)));
    let kind = match (v1, v2) {
        (true, true) => Version::Hybrid,
        (false, true) => Version::V2,
        _ => Version::V1,
    };
    Some((kind, sha1, sha256))
}

/// The kind of a magnet link, by the numbers it gives.
pub fn magnet_version(link: &str) -> Version {
    let pairs: Vec<String> = url::Url::parse(link).map(|u| u.query_pairs().filter(|(k, _)| k == "xt").map(|(_, v)| v.to_ascii_lowercase()).collect()).unwrap_or_default();
    match (pairs.iter().any(|x| x.starts_with("urn:btih:")), pairs.iter().any(|x| x.starts_with("urn:btmh:1220"))) {
        (true, true) => Version::Hybrid,
        (false, true) => Version::V2,
        _ => Version::V1,
    }
}

fn sha1_of(data: &[u8]) -> [u8; 20] {
    use sha1::Digest as _;
    sha1::Sha1::digest(data).into()
}

/// Where the bencoded value that starts at `at` ends.
fn past(b: &[u8], at: usize) -> Option<usize> {
    match *b.get(at)? {
        b'i' => Some(at + b[at..].iter().position(|c| *c == b'e')? + 1),
        b'l' | b'd' => {
            let mut next = at + 1;
            while *b.get(next)? != b'e' {
                next = past(b, next)?;
            }
            Some(next + 1)
        }
        b'0'..=b'9' => {
            let colon = at + b[at..].iter().position(|c| *c == b':')?;
            let long: usize = std::str::from_utf8(&b[at..colon]).ok()?.parse().ok()?;
            let end = colon + 1 + long;
            (end <= b.len()).then_some(end)
        }
        _ => None,
    }
}

/// The bytes of a string that starts at `at`.
fn string(b: &[u8], at: usize) -> Option<&[u8]> {
    let colon = at + b.get(at..)?.iter().position(|c| *c == b':')?;
    Some(&b[colon + 1..past(b, at)?])
}

/// The keys of a dictionary.
fn keys(dict: &[u8]) -> Option<Vec<&[u8]>> {
    let (mut at, mut all) = (1, Vec::new());
    (dict.first() == Some(&b'd')).then_some(())?;
    while *dict.get(at)? != b'e' {
        all.push(string(dict, at)?);
        at = past(dict, past(dict, at)?)?;
    }
    Some(all)
}

/// The bytes of the value of `key` in the dictionary that `b` is.
fn value_of<'a>(b: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut at = 1;
    (b.first() == Some(&b'd')).then_some(())?;
    while *b.get(at)? != b'e' {
        let value = past(b, at)?;
        let end = past(b, value)?;
        if string(b, at)? == key {
            return Some(&b[value..end]);
        }
        at = end;
    }
    None
}

/// The part of the window about how the torrents meet others, and the videos of yt-dlp.
mod window {
    use gpui::{AnyElement, ClipboardItem, PathPromptOptions};
    use kit::{MenuItem, text_input};

    use super::*;
    use crate::*;

    impl Downloads {
        /// What the engine is started with, from the preferences.
        pub(crate) fn net(&self) -> Net {
            Net {
                proxy: (!self.kept.proxy.is_empty()).then(|| self.kept.proxy.clone()),
                device: (!self.kept.device.is_empty()).then(|| self.kept.device.clone()),
                blocklist: self.kept.blocklist.then(blocklist_file),
            }
        }

        pub(crate) fn swarm_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
            match act {
                Act::SeedRule { id, which } => {
                    let rule = which.min(SEEDS.len() - 1);
                    self.kept.torrents.entry(id.clone()).or_default().seed = rule;
                    self.keep();
                    // One that stopped being sent goes on when its new rule asks for more.
                    if let Some(i) = self.items.iter().find(|i| i.id == id && i.torrent && i.state == State::Whole)
                        && super::sent_enough(rule, i.sent, i.total, i.ended, now_ms()) == Some(false) {
                        self.torrent(&id.clone(), cx, move |e| e.pause(&id, false));
                    }
                }
                Act::ProxySave => {
                    let text = self.proxy_field.read(cx).value().to_string();
                    match proxy_said(&text) {
                        Ok(proxy) => {
                            self.kept.proxy = proxy;
                            self.proxy_field.update(cx, |f, cx| f.set_value("", window, cx));
                            self.keep();
                            cx.emit(Note::Done(t!("Proxy guardado. Vale a partir da próxima vez que o Downloads abrir.").into()));
                        }
                        Err(why) => return failed(why),
                    }
                }
                Act::ProxyOff => {
                    self.kept.proxy.clear();
                    self.keep();
                }
                Act::DeviceSave => {
                    self.kept.device = self.device_field.read(cx).value().trim().to_owned();
                    self.keep();
                    cx.emit(Note::Done(t!("Vale a partir da próxima vez que o Downloads abrir.").into()));
                }
                Act::BlocklistImport => {
                    let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Importar").into()) });
                    cx.spawn(async move |this, cx| if let Ok(Ok(Some(paths))) = asked.await && let Some(path) = paths.into_iter().next() {
                        let _ = this.update(cx, |_, cx| job(cx, move || {
                            let bytes = std::fs::read(&path).map_err(|e| tf!("A lista não pôde ser lida: {e}"))?;
                            if bytes.starts_with(&[0x1f, 0x8b]) {
                                return Err(t!("Descompacte a lista antes de importar.").to_owned());
                            }
                            let (text, count) = blocklist(&String::from_utf8_lossy(&bytes));
                            if count == 0 {
                                return Err(t!("Nenhuma faixa de endereços foi achada nesta lista.").to_owned());
                            }
                            std::fs::write(blocklist_file(), text).map_err(|e| e.to_string())?;
                            Ok(count)
                        }, |this, read, cx| match read {
                            Ok(count) => {
                                this.kept.blocklist = true;
                                this.keep();
                                cx.emit(Note::Done(tn!(count, "1 faixa bloqueada a partir da próxima vez que o Downloads abrir.", "{} faixas bloqueadas a partir da próxima vez que o Downloads abrir.", count).into()));
                            }
                            Err(why) => cx.emit(Note::Refused(Refusal::Failed(why))),
                        }));
                    }).detach();
                }
                Act::BlocklistOff => {
                    self.kept.blocklist = false;
                    self.keep();
                }
                Act::YtdlpChoose => {
                    let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("Escolher").into()) });
                    cx.spawn(async move |this, cx| if let Ok(Ok(Some(paths))) = asked.await && let Some(path) = paths.into_iter().next() {
                        let _ = this.update(cx, |this, cx| {
                            this.kept.ytdlp = path;
                            this.keep();
                            cx.notify();
                        });
                    }).detach();
                }
                Act::YtdlpForget => {
                    self.kept.ytdlp = PathBuf::new();
                    self.keep();
                }
                Act::Grab => {
                    let url = self.field.read(cx).value().trim().to_owned();
                    self.grab(url, cx)?;
                    self.field.update(cx, |f, cx| f.set_value("", window, cx));
                }
                Act::CopyHash { id } => {
                    let Some(engine) = self.engine.clone() else { return done() };
                    job(cx, move || {
                        let (v1, _, _) = engine.tracked(&id)?;
                        let v2 = engine.bytes(&id).and_then(|b| version(&b)).and_then(|v| v.2);
                        Some((v1, v2))
                    }, |_, hashes, cx| if let Some((v1, v2)) = hashes {
                        let text = match v2 {
                            Some(v2) => format!("v1 {v1}\nv2 {v2}"),
                            None => v1,
                        };
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        cx.emit(Note::Done(t!("Info hash copiado").into()));
                    });
                }
                _ => {}
            }
            done()
        }

        /// For how long a torrent that is ready is sent on, and its numbers.
        pub(crate) fn torrent_menu(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuItem> {
            if !item.torrent || item.mine {
                return Vec::new();
            }
            let rule = self.kept.torrents.get(&item.id).map_or(0, |t| t.seed);
            let mut menu = vec![MenuItem::separator(), MenuItem::new(t!("Copiar o info hash")).icon(IconName::Hash).on_click(press(cx, Act::CopyHash { id: item.id.clone() })), MenuItem::separator()];
            menu.extend(SEEDS.iter().enumerate().map(|(which, label)| {
                MenuItem::new(tf!("Enviar: {}", lang::say(label))).checked(rule == which).on_click(press(cx, Act::SeedRule { id: item.id.clone(), which }))
            }));
            menu
        }

        /// The preferences of the network of the torrents, and of yt-dlp.
        pub(crate) fn swarm_prefs(&self, cx: &mut Context<Self>) -> AnyElement {
            let proxy = if self.kept.proxy.is_empty() { t!("Nenhum: as conexões saem direto.").to_owned() } else { proxy_shown(&self.kept.proxy) };
            let mut rows = vec![
                SettingRow::new(t!("Proxy SOCKS5"), row().gap(space::XS)
                    .child(div().w(px(220.)).child(text_input(&self.proxy_field, cx)))
                    .children((!self.kept.proxy.is_empty()).then(|| IconButton::new("proxy-off", IconName::X, t!("Tirar o proxy")).on_click(press(cx, Act::ProxyOff))))
                    .child(Button::new("proxy-save", t!("Usar")).on_click(press(cx, Act::ProxySave))))
                    .about(tf!("{proxy} Com um proxy, as pessoas e os rastreadores HTTP são alcançados por ele; a DHT, os rastreadores UDP e os arquivos que também vêm da web ficam desligados, porque o motor não os passa pelo proxy. Se o proxy não responder, os torrents param. Vale a partir da próxima vez que o Downloads abrir.")).into_any_element(),
            ];
            rows.push(if DEVICES {
                SettingRow::new(t!("Usar só uma interface de rede"), row().gap(space::XS)
                    .child(div().w(px(160.)).child(text_input(&self.device_field, cx)))
                    .child(Button::new("device-save", t!("Usar")).on_click(press(cx, Act::DeviceSave))))
                    .about(t!("O nome da interface, como wg0 ou tun0. Se ela não existir, os torrents não começam. Vazio usa qualquer uma.")).into_any_element()
            } else {
                SettingRow::new(t!("Usar só uma interface de rede"), muted(t!("Não disponível no Windows"), cx))
                    .about(t!("O motor de torrents só sabe se prender a uma interface no Linux e no macOS. No Windows, use um proxy ou a VPN para todo o PC.")).into_any_element()
            });
            let blocked = if self.kept.blocklist { t!("Uma lista importada está em uso.") } else { t!("Nenhuma.") };
            rows.push(SettingRow::new(t!("Lista de endereços bloqueados"), row().gap(space::XS)
                .children(self.kept.blocklist.then(|| IconButton::new("blocklist-off", IconName::X, t!("Parar de usar a lista")).on_click(press(cx, Act::BlocklistOff))))
                .child(Button::new("blocklist-import", t!("Importar")).on_click(press(cx, Act::BlocklistImport))))
                .about(tf!("{blocked} Um arquivo de texto no formato P2P (nome:primeiro-último), de faixas ou de redes (1.2.3.0/24). Nada é baixado daqui: você escolhe a lista. Vale a partir da próxima vez que o Downloads abrir.")).into_any_element());
            let found = self.ytdlp();
            let about = match &found {
                Some(p) => tf!("Em uso: {}. O Downloads não baixa nem atualiza o yt-dlp; ele é seu.", p.display()),
                None => t!("Não encontrado. Instale o yt-dlp, ou escolha onde ele está, para baixar vídeos de páginas.").to_owned(),
            };
            rows.push(SettingRow::new(t!("yt-dlp"), row().gap(space::XS)
                .children((!self.kept.ytdlp.as_os_str().is_empty()).then(|| IconButton::new("ytdlp-forget", IconName::X, t!("Procurar no PATH")).on_click(press(cx, Act::YtdlpForget))))
                .child(Button::new("ytdlp-choose", t!("Escolher")).on_click(press(cx, Act::YtdlpChoose))))
                .about(about).into_any_element());
            kit::setting_group(t!("Rede"), rows, cx).into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proxy_is_read_and_its_password_hidden() {
        assert_eq!(proxy_said(" socks5://a:b@127.0.0.1:9050 ").unwrap(), "socks5://a:b@127.0.0.1:9050");
        assert_eq!(proxy_said("socks5h://proxy.example:1080").unwrap(), "socks5://proxy.example:1080");
        for bad in ["http://a.example:8080", "socks5://a.example", "proxy", "socks4://a:1"] {
            assert!(proxy_said(bad).is_err(), "{bad}");
        }
        assert_eq!(proxy_shown("socks5://eu:segredo@a.example:1080"), "socks5://eu:%E2%80%A2%E2%80%A2%E2%80%A2@a.example:1080");
        assert!(!proxy_shown("socks5://eu:segredo@a.example:1080").contains("segredo"));
        assert!(through_proxy("https://t.example/announce") && !through_proxy("udp://t.example:1/announce") && !through_proxy("wss://t.example"));
    }

    #[test]
    fn a_blocklist_of_any_form_is_read() {
        let text = "# comentário\nRede ruim:1.2.3.0-1.2.3.255\n10.0.0.0/8\n5.6.7.8 - 5.6.7.9\n2001:db8::/32\nnada\n9.9.9.9-1.1.1.1\n";
        let (out, count) = blocklist(text);
        assert_eq!(count, 4);
        assert_eq!(out.lines().collect::<Vec<_>>(), [
            "imported:1.2.3.0-1.2.3.255", "imported:10.0.0.0-10.255.255.255", "imported:5.6.7.8-5.6.7.9", "imported:2001:db8::-2001:db8:ffff:ffff:ffff:ffff:ffff:ffff",
        ]);
    }

    #[test]
    fn each_torrent_may_be_sent_on_by_its_own_rule() {
        let hour = 3_600_000;
        assert_eq!(sent_enough(0, 0, 10, 0, 0), None);
        assert_eq!(sent_enough(1, 0, 10, 0, 0), Some(true));
        assert_eq!((sent_enough(2, 9, 10, 0, 0), sent_enough(2, 10, 10, 0, 0)), (Some(false), Some(true)));
        assert_eq!((sent_enough(3, 19, 10, 0, 0), sent_enough(3, 20, 10, 0, 0)), (Some(false), Some(true)));
        assert_eq!((sent_enough(4, 0, 10, hour, 2 * hour - 1), sent_enough(4, 0, 10, hour, 2 * hour)), (Some(false), Some(true)));
        assert_eq!(sent_enough(5, 0, 10, 0, 100 * hour), Some(false), "it is not known when it ended");
        assert_eq!(sent_enough(6, 99, 1, 1, 100 * hour), Some(false));
    }

    #[test]
    fn the_version_of_a_torrent_is_known() {
        let v1 = b"d8:announce3:abc4:infod6:lengthi3e4:name1:a12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        let (kind, sha1, sha256) = version(v1).unwrap();
        assert_eq!((kind, sha256), (Version::V1, None));
        let at = v1.windows(6).position(|w| w == b"4:info").unwrap() + 6;
        let info = &v1[at..v1.len() - 1];
        assert_eq!(sha1.unwrap(), sha1_of(info).iter().map(|b| format!("{b:02x}")).collect::<String>());
        let v2 = b"d4:infod9:file treed1:ad0:d6:lengthi3e11:pieces root32:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbeee12:meta versioni2e4:name1:a12:piece lengthi16384eee";
        assert_eq!(version(v2).unwrap().0, Version::V2);
        let both = b"d4:infod9:file treed1:ad0:d6:lengthi3e11:pieces root32:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbeee6:lengthi3e12:meta versioni2e4:name1:a12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        let (kind, sha1, sha256) = version(both).unwrap();
        assert!(kind == Version::Hybrid && sha1.is_some() && sha256.unwrap().len() == 64);
        assert!(version(b"nada").is_none());
        assert_eq!(magnet_version("magnet:?xt=urn:btmh:1220abcd"), Version::V2);
        assert_eq!(magnet_version("magnet:?xt=urn:btih:00&xt=urn:btmh:1220ab"), Version::Hybrid);
        assert_eq!(magnet_version("magnet:?xt=urn:btih:00"), Version::V1);
    }
}
