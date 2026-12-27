//! The trackers that a torrent brings along. Whoever made it chose them, and the engine asks whatever address is there: what leads into
//! the user's own network goes. A tracker outside that sends the engine on to an address in there is not caught.

use std::net::ToSocketAddrs;

use url::{Host, Url};

use crate::webseed::{past, text};

/// More than this no torrent needs.
const MOST: usize = 60;

/// Whether a name leads into the user's own network. One that leads nowhere does not. Blocks.
pub fn leads_home(to: &Url) -> bool {
    match to.host() {
        Some(Host::Domain(name)) => (name, to.port_or_known_default().unwrap_or(80)).to_socket_addrs().is_ok_and(|mut all| all.any(|a| !crate::net::public(a.ip()))),
        // Of another scheme an address is only text.
        Some(_) | None => false,
    }
}

fn may(tracker: &str, look: bool) -> bool {
    let Ok(to) = Url::parse(tracker) else { return false };
    // Only of a web address is the number read out of every way to write it.
    let Some(web) = to.host_str().and_then(|h| Url::parse(&format!("http://{h}{}/", to.port().map(|p| format!(":{p}")).unwrap_or_default())).ok()) else { return false };
    matches!(to.scheme(), "http" | "https" | "udp") && crate::net::is_outside(&web) && !(look && leads_home(&web))
}

/// Those that may be asked. With `look` the names are looked up.
fn good(all: Vec<String>, look: bool) -> Vec<String> {
    let all: Vec<_> = all.into_iter().take(MOST).collect();
    let may: Vec<bool> = std::thread::scope(|s| {
        let asked: Vec<_> = all.iter().map(|t| s.spawn(move || may(t, look))).collect();
        asked.into_iter().map(|a| a.join().unwrap_or(false)).collect()
    });
    all.into_iter().zip(may).filter(|(_, may)| *may).map(|(t, _)| t).collect()
}

/// A magnet link without the others, written anew from what the engine would read in it.
pub fn of_magnet(link: &str, look: bool) -> String {
    let Ok(read) = Url::parse(link) else { return link.to_owned() };
    let coded = |t: &str| url::form_urlencoded::byte_serialize(t.as_bytes()).collect::<String>().replace('+', "%20").replace("%3A", ":");
    let (mut parts, mut trackers) = (Vec::new(), Vec::new());
    for (key, value) in read.query_pairs() {
        match &*key {
            "xt" | "dn" | "so" => parts.push(format!("{key}={}", coded(&value))),
            "tr" => trackers.push(value.into_owned()),
            _ => {}
        }
    }
    parts.extend(good(trackers, look).iter().map(|t| format!("tr={}", url::form_urlencoded::byte_serialize(t.as_bytes()).collect::<String>())));
    format!("magnet:?{}", parts.join("&"))
}

/// A torrent file without the others. What its number is made of stays as it is, byte for byte. `None` when it cannot be read: then
/// nobody knows what the engine would find in it.
pub fn of_file(b: Vec<u8>, look: bool) -> Option<Vec<u8>> {
    let read = || {
        let (mut at, mut rest, mut all) = (1, Vec::<u8>::new(), Vec::<Vec<u8>>::new());
        while *b.get(at)? != b'e' {
            let (key, value) = text(&b, at)?;
            let end = past(&b, value, 0)?;
            match key {
                b"announce" => all.extend(text(&b, value).map(|t| t.0.to_vec())),
                b"announce-list" => {
                    // Lists in a list.
                    let mut in_it = value;
                    while in_it < end {
                        match b[in_it] {
                            b'0'..=b'9' => {
                                let (one, next) = text(&b, in_it)?;
                                all.push(one.to_vec());
                                in_it = next;
                            }
                            _ => in_it += 1,
                        }
                    }
                }
                _ => rest.extend(&b[at..end]),
            }
            at = end;
        }
        Some((rest, all))
    };
    let (rest, all) = if b.first() == Some(&b'd') { read()? } else { return None };
    let mut names: Vec<String> = Vec::new();
    for name in all.iter().filter_map(|t| String::from_utf8(t.clone()).ok()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let asked = good(names, look);
    let mut out = vec![b'd'];
    let mut say = |t: &str| out.extend(format!("{}:{t}", t.len()).bytes());
    if let Some(first) = asked.first() {
        say("announce");
        say(first);
        say("announce-list");
    }
    if !asked.is_empty() {
        out.push(b'l');
        for t in &asked {
            out.extend(format!("l{}:{t}e", t.len()).bytes());
        }
        out.push(b'e');
    }
    out.extend(rest);
    out.push(b'e');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_torrent_does_not_reach_into_the_users_network() {
        for near in ["http://192.168.0.1/apply?x=1", "udp://127.0.0.1:80", "http://localhost/", "http://[::1]/", "udp://10.0.0.1:1", "http://2130706433/", "udp://2130706433:1", "file:///c:/x", "wss://a.example/", "x"] {
            assert!(!may(near, false), "{near}");
        }
        assert!(may("udp://t.example:1337/announce", false) && may("https://t.example/a?key=1", false));
        let link = "magnet:?xt=urn:btih:abc&dn=a%20b&tr=http%3A%2F%2F192.168.0.1%2Fx&tr=udp%3A%2F%2Ft.example%3A1%2Fannounce&tr.1=http://router/&t%72=http://10.0.0.1/";
        assert_eq!(of_magnet(link, false), "magnet:?xt=urn:btih:abc&dn=a%20b&tr=udp%3A%2F%2Ft.example%3A1%2Fannounce");
        assert_eq!(of_magnet("magnet:?xt=urn:btih:abc&t\tr=http%3A%2F%2F192.168.0.1%2F&x.pe=192.168.0.1:80", false), "magnet:?xt=urn:btih:abc");
    }

    #[test]
    fn a_file_keeps_all_but_the_trackers() {
        let file = b"d8:announce19:http://192.168.0.1/13:announce-listll19:http://192.168.0.1/el18:https://t.example/ee7:comment2:hi4:infod4:name1:aee".to_vec();
        assert_eq!(String::from_utf8(of_file(file, false).unwrap()).unwrap(), "d8:announce18:https://t.example/13:announce-listll18:https://t.example/ee7:comment2:hi4:infod4:name1:aee");
        let bad = b"d8:announce19:http://192.168.0.1/4:infod4:name1:aee".to_vec();
        assert_eq!(of_file(bad, false).unwrap(), b"d4:infod4:name1:aee");
        assert_eq!(of_file(b"d4:infod4:name1:aee".to_vec(), false).unwrap(), b"d4:infod4:name1:aee");
        // What the engine reads and this does not would get past.
        let odd = b"d000000000000008:announce19:http://192.168.0.1/4:infod4:name1:ae1:x".iter().copied().chain([b'l'; 40]).chain([b'e'; 41]).collect();
        assert_eq!(of_file(odd, false).unwrap(), b"d4:infod4:name1:ae1:x".iter().copied().chain([b'l'; 40]).chain([b'e'; 41]).collect::<Vec<_>>());
        for bad in [&b""[..], b"d", b"d8:announce", b"d8:announce99:x", b"le"] {
            assert_eq!(of_file(bad.to_vec(), false), None);
        }
    }
}
