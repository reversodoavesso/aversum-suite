//! The trackers that a torrent brings along. Whoever made it chose them, and the engine asks whatever address is there: what leads into
//! the user's own network goes. A tracker outside that sends the engine on to an address in there is not caught.

use std::{
    net::{SocketAddr, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::webseed::{past, text};

/// More than this no torrent needs.
const MOST: usize = 60;
/// Maximum number of saved trackers accepted via UI/MCP.
pub const MAX_TRACKERS: usize = 100;
/// Maximum number of trackers accepted in a single set/merge batch.
pub const MAX_BATCH: usize = 60;
/// Maximum number of trackers probed in a single test call.
pub const MAX_TEST_BATCH: usize = 40;
/// BEP-15 UDP tracker protocol magic constant.
const UDP_PROTOCOL_ID: u64 = 0x417_2710_1980;
/// Maximum size of a fetched curated tracker list (512 KiB).
const MAX_LIST_BYTES: u64 = 512 * 1024;

/// A curated public tracker list hosted on a known public repository.
#[derive(Clone, Copy, Debug)]
pub struct CuratedList {
    pub id: &'static str,
    pub label: &'static str,
    pub url: &'static str,
}

pub const CURATED_LISTS: &[CuratedList] = &[
    CuratedList {
        id: "ngosang-best",
        label: "ngosang/trackerslist (best)",
        url: "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_best.txt",
    },
    CuratedList {
        id: "xiu2-best",
        label: "XIU2/TrackersListCollection (best)",
        url: "https://raw.githubusercontent.com/XIU2/TrackersListCollection/master/best.txt",
    },
    CuratedList {
        id: "ngosang-udp",
        label: "ngosang/trackerslist (all UDP)",
        url: "https://raw.githubusercontent.com/ngosang/trackerslist/master/trackers_all_udp.txt",
    },
];

/// Health probe result for a single tracker URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerProbe {
    pub url: String,
    pub protocol: String,
    pub alive: bool,
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Result of fetching one or more curated public tracker lists.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CuratedFetchResult {
    pub lists: Vec<String>,
    pub trackers: Vec<String>,
    pub errors: Vec<String>,
}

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

/// Whether `tracker` is a valid public tracker URL (`udp`, `http`, or `https`, outside the local network).
#[allow(dead_code)]
pub fn is_valid_public(tracker: &str, look: bool) -> bool {
    may(tracker, look)
}

/// Validates and deduplicates a list of public tracker URLs, rejecting local/private or malformed entries.
pub fn validate_public_list(input: &[String], max: usize) -> Result<Vec<String>, String> {
    if input.len() > max {
        return Err(format!("too many trackers: {} exceeds limit of {max}", input.len()));
    }
    let mut out = Vec::with_capacity(input.len());
    for raw in input {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !may(trimmed, false) {
            return Err(format!("invalid or local tracker address: {}", suite::door::redact_text(trimmed)));
        }
        if !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    Ok(out)
}

/// Parses plain-text tracker lists (one URL per line, ignoring blank lines and `#` comments) keeping only public entries.
pub fn parse_public_lines(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if may(line, false) && !out.iter().any(|existing: &String| existing == line) {
            out.push(line.to_owned());
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

/// Merges `incoming` trackers into `existing` without duplicates, capped at `max`. Returns `(merged, added_count)`.
pub fn merge_trackers(existing: &[String], incoming: &[String], max: usize) -> (Vec<String>, usize) {
    let mut merged = existing.to_vec();
    let mut added = 0usize;
    for t in incoming {
        if merged.len() >= max {
            break;
        }
        if !merged.iter().any(|e| e == t) {
            merged.push(t.clone());
            added += 1;
        }
    }
    (merged, added)
}

/// Selects extra public trackers to attach to a magnet/torrent according to the user's policy.
/// Private torrents never receive extra trackers.
pub fn extra_for_policy(policy: crate::sources::TrackerPolicy, has_existing: bool, saved: &[String], private: bool) -> Vec<String> {
    if private {
        return Vec::new();
    }
    match policy {
        crate::sources::TrackerPolicy::Always => saved.to_vec(),
        crate::sources::TrackerPolicy::WhenMissing => if has_existing { Vec::new() } else { saved.to_vec() },
        crate::sources::TrackerPolicy::Never => Vec::new(),
    }
}

/// Whether a magnet link already carries at least one `tr=` tracker parameter.
pub fn magnet_has_trackers(link: &str) -> bool {
    Url::parse(link).is_ok_and(|u| u.query_pairs().any(|(k, v)| k == "tr" && !v.trim().is_empty()))
}

/// Fetches curated public tracker lists by id (empty slice defaults to `["ngosang-best"]`).
pub fn fetch_curated(list_ids: &[String], alone: bool) -> Result<CuratedFetchResult, String> {
    let selected: Vec<&CuratedList> = if list_ids.is_empty() {
        vec![&CURATED_LISTS[0]]
    } else {
        let mut out = Vec::new();
        for id in list_ids {
            let found = CURATED_LISTS.iter().find(|c| c.id == id).ok_or_else(|| {
                let valid = CURATED_LISTS.iter().map(|c| c.id).collect::<Vec<_>>().join(", ");
                format!("unknown curated tracker list '{id}'. Available: {valid}")
            })?;
            if !out.iter().any(|c: &&CuratedList| c.id == found.id) {
                out.push(found);
            }
        }
        out
    };
    if alone {
        return Err("offline test mode (DOWNLOADS_ALONE) blocks external tracker list fetches".into());
    }
    let (agent, _) = crate::net::outside();
    fetch_with_agent(&agent, &selected.iter().map(|c| (c.id.to_owned(), c.url.to_owned())).collect::<Vec<_>>())
}

fn fetch_with_agent(agent: &ureq::Agent, sources: &[(String, String)]) -> Result<CuratedFetchResult, String> {
    let mut result = CuratedFetchResult::default();
    for (id, url) in sources {
        match agent.get(url).call() {
            Ok(mut resp) if (200..300).contains(&resp.status().as_u16()) => {
                match resp.body_mut().with_config().limit(MAX_LIST_BYTES).read_to_string() {
                    Ok(body) => {
                        let parsed = parse_public_lines(&body, MAX_TRACKERS);
                        let (merged, _) = merge_trackers(&result.trackers, &parsed, MAX_TRACKERS);
                        result.trackers = merged;
                        result.lists.push(id.clone());
                    }
                    Err(e) => result.errors.push(format!("{id}: failed to read response ({e})")),
                }
            }
            Ok(resp) => result.errors.push(format!("{id}: HTTP {}", resp.status().as_u16())),
            Err(e) => result.errors.push(format!("{id}: {e}")),
        }
    }
    if result.lists.is_empty() && !result.errors.is_empty() {
        return Err(result.errors.join("; "));
    }
    Ok(result)
}

/// Probes a UDP tracker using BEP-15 connect handshake against a pre-validated socket address.
fn probe_udp_addr(addr: SocketAddr, timeout: Duration) -> Result<u64, String> {
    let bind_addr = if addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let socket = UdpSocket::bind(bind_addr).map_err(|e| format!("udp bind failed: {e}"))?;
    socket.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    socket.set_write_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    let mut tx_bytes = [0u8; 4];
    let _ = getrandom::fill(&mut tx_bytes);
    let tx_id = u32::from_be_bytes(tx_bytes);
    let mut req = [0u8; 16];
    req[0..8].copy_from_slice(&UDP_PROTOCOL_ID.to_be_bytes());
    req[8..12].copy_from_slice(&0u32.to_be_bytes());
    req[12..16].copy_from_slice(&tx_id.to_be_bytes());
    let started = Instant::now();
    socket.send_to(&req, addr).map_err(|e| format!("udp send failed: {e}"))?;
    let mut buf = [0u8; 64];
    let (n, _) = socket.recv_from(&mut buf).map_err(|e| format!("udp timeout/recv: {e}"))?;
    if n < 16 {
        return Err("udp response too short".into());
    }
    let action = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]);
    let resp_tx = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if action != 0 || resp_tx != tx_id {
        return Err(format!("unexpected udp reply (action={action})"));
    }
    Ok(started.elapsed().as_millis() as u64)
}

/// Probes an HTTP(S) tracker endpoint with a lightweight reachability check.
fn probe_http_with_agent(agent: &ureq::Agent, url: &str, timeout: Duration) -> Result<u64, String> {
    let started = Instant::now();
    let req = agent.get(url).config().timeout_global(Some(timeout)).build();
    match req.call() {
        Ok(resp) => {
            let status = resp.status().as_u16();
            // Trackers commonly reply 200 or 400 (missing info_hash) when alive; 404/410/5xx indicate dead/broken.
            if matches!(status, 200..=299 | 400 | 403) {
                Ok(started.elapsed().as_millis() as u64)
            } else {
                Err(format!("HTTP {status}"))
            }
        }
        Err(e) => Err(format!("http error: {e}")),
    }
}

fn probe_one_public(tracker: &str, timeout: Duration, alone: bool) -> TrackerProbe {
    let protocol = Url::parse(tracker).map(|u| u.scheme().to_owned()).unwrap_or_else(|_| "unknown".into());
    let clean_url = suite::door::redact_text(tracker);
    if !may(tracker, false) {
        return TrackerProbe {
            url: clean_url,
            protocol,
            alive: false,
            latency_ms: None,
            error: Some("blocked: invalid or local network tracker address".into()),
        };
    }
    if alone {
        return TrackerProbe {
            url: clean_url,
            protocol,
            alive: false,
            latency_ms: None,
            error: Some("offline mode (DOWNLOADS_ALONE)".into()),
        };
    }
    let Ok(parsed) = Url::parse(tracker) else {
        return TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some("invalid URL".into()) };
    };
    match parsed.scheme() {
        "udp" => {
            let Some(host) = parsed.host_str() else {
                return TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some("missing host".into()) };
            };
            let port = parsed.port().unwrap_or(80);
            let addrs: Vec<SocketAddr> = match (host, port).to_socket_addrs() {
                Ok(it) => it.collect(),
                Err(e) => return TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some(format!("dns error: {e}")) },
            };
            if addrs.is_empty() || addrs.iter().any(|a| !crate::net::public(a.ip())) {
                return TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some("blocked: resolves to non-public address".into()) };
            }
            match probe_udp_addr(addrs[0], timeout) {
                Ok(ms) => TrackerProbe { url: clean_url, protocol, alive: true, latency_ms: Some(ms), error: None },
                Err(e) => TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some(e) },
            }
        }
        "http" | "https" => {
            let (agent, proxied) = crate::net::outside();
            if proxied && leads_home(&parsed) {
                return TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some("blocked: resolves to non-public address".into()) };
            }
            match probe_http_with_agent(&agent, tracker, timeout) {
                Ok(ms) => TrackerProbe { url: clean_url, protocol, alive: true, latency_ms: Some(ms), error: None },
                Err(e) => TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some(e) },
            }
        }
        _ => TrackerProbe { url: clean_url, protocol, alive: false, latency_ms: None, error: Some("unsupported protocol".into()) },
    }
}

/// What one tracker says of one torrent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scrape {
    pub url: String,
    pub seeders: Option<u32>,
    pub leechers: Option<u32>,
    pub completed: Option<u32>,
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Scrape {
    /// Somebody there has it whole.
    pub fn good(&self) -> bool {
        self.error.is_none() && self.seeders.is_some_and(|s| s > 0)
    }
}

/// The 20 bytes of a hash written in 40 hex digits.
pub fn hash_bytes(hex: &str) -> Option<[u8; 20]> {
    let hex = hex.trim();
    if hex.len() != 40 {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

fn udp_connect(socket: &UdpSocket, addr: SocketAddr) -> Result<u64, String> {
    let mut tx = [0u8; 4];
    let _ = getrandom::fill(&mut tx);
    let mut req = [0u8; 16];
    req[0..8].copy_from_slice(&UDP_PROTOCOL_ID.to_be_bytes());
    req[12..16].copy_from_slice(&tx);
    socket.send_to(&req, addr).map_err(|e| format!("udp send failed: {e}"))?;
    let mut buf = [0u8; 64];
    let (n, _) = socket.recv_from(&mut buf).map_err(|e| format!("udp timeout/recv: {e}"))?;
    if n < 16 || buf[0..4] != [0, 0, 0, 0] || buf[4..8] != tx {
        return Err("unexpected udp reply".into());
    }
    Ok(u64::from_be_bytes(buf[8..16].try_into().unwrap_or_default()))
}

/// BEP-15 scrape: connect, then ask for one hash.
fn scrape_udp_addr(addr: SocketAddr, hash: &[u8; 20], timeout: Duration) -> Result<(u32, u32, u32), String> {
    let socket = UdpSocket::bind(if addr.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" }).map_err(|e| format!("udp bind failed: {e}"))?;
    socket.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    let connection = udp_connect(&socket, addr)?;
    let mut tx = [0u8; 4];
    let _ = getrandom::fill(&mut tx);
    let mut req = Vec::with_capacity(36);
    req.extend_from_slice(&connection.to_be_bytes());
    req.extend_from_slice(&2u32.to_be_bytes());
    req.extend_from_slice(&tx);
    req.extend_from_slice(hash);
    socket.send_to(&req, addr).map_err(|e| format!("udp send failed: {e}"))?;
    let mut buf = [0u8; 64];
    let (n, _) = socket.recv_from(&mut buf).map_err(|e| format!("udp timeout/recv: {e}"))?;
    let word = |at: usize| u32::from_be_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]);
    if n >= 8 && word(0) == 3 {
        return Err(format!("tracker error: {}", String::from_utf8_lossy(&buf[8..n]).chars().take(80).collect::<String>()));
    }
    if n < 20 || word(0) != 2 || buf[4..8] != tx {
        return Err("unexpected udp reply".into());
    }
    Ok((word(8), word(16), word(12)))
}

/// The scrape address of an announce address, when the tracker follows the convention.
pub fn scrape_url(announce: &str) -> Option<String> {
    let mut url = Url::parse(announce).ok()?;
    let last = url.path_segments()?.next_back()?.to_owned();
    let rest = last.strip_prefix("announce")?;
    let path = url.path();
    let path = format!("{}scrape{rest}", &path[..path.len() - last.len()]);
    url.set_path(&path);
    Some(url.into())
}

/// The number after `key` in a bencoded dictionary, as in `8:completei5e`.
fn bencoded_number(b: &[u8], key: &str) -> Option<u32> {
    let mark = format!("{}:{key}i", key.len());
    let at = b.windows(mark.len()).position(|w| w == mark.as_bytes())? + mark.len();
    let end = b[at..].iter().position(|c| *c == b'e')? + at;
    std::str::from_utf8(&b[at..end]).ok()?.parse().ok()
}

fn scrape_http_with_agent(agent: &ureq::Agent, announce: &str, hash: &[u8; 20], timeout: Duration) -> Result<(u32, u32, u32), String> {
    let url = scrape_url(announce).ok_or("this tracker has no scrape address")?;
    let coded: String = percent_encoding::percent_encode(hash, percent_encoding::NON_ALPHANUMERIC).collect();
    let sep = if url.contains('?') { '&' } else { '?' };
    let mut resp = agent.get(&format!("{url}{sep}info_hash={coded}")).config().timeout_global(Some(timeout)).build().call().map_err(|e| format!("http error: {e}"))?;
    if !(200..300).contains(&resp.status().as_u16()) {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let body = resp.body_mut().with_config().limit(64 * 1024).read_to_vec().map_err(|e| e.to_string())?;
    if let Some(at) = body.windows(14).position(|w| w == b"failure reason") {
        return Err(format!("tracker error: {}", String::from_utf8_lossy(&body[at + 14..]).chars().take(80).collect::<String>()));
    }
    match (bencoded_number(&body, "complete"), bencoded_number(&body, "incomplete"), bencoded_number(&body, "downloaded")) {
        (Some(s), Some(l), d) => Ok((s, l, d.unwrap_or(0))),
        _ => Err("the tracker does not know this torrent".into()),
    }
}

fn scrape_one(tracker: &str, hash: &[u8; 20], timeout: Duration, alone: bool) -> Scrape {
    let mut out = Scrape { url: suite::door::redact_text(tracker), ..Scrape::default() };
    let fail = |mut out: Scrape, why: String| {
        out.error = Some(why);
        out
    };
    if !may(tracker, false) {
        return fail(out, "blocked: invalid or local network tracker address".into());
    }
    if alone {
        return fail(out, "offline mode (DOWNLOADS_ALONE)".into());
    }
    let Ok(parsed) = Url::parse(tracker) else { return fail(out, "invalid URL".into()) };
    let started = Instant::now();
    let got = match parsed.scheme() {
        "udp" => {
            let addrs: Vec<SocketAddr> = parsed.host_str().and_then(|h| (h, parsed.port().unwrap_or(80)).to_socket_addrs().ok()).map(Iterator::collect).unwrap_or_default();
            if addrs.is_empty() || addrs.iter().any(|a| !crate::net::public(a.ip())) {
                return fail(out, "blocked: resolves to non-public address".into());
            }
            scrape_udp_addr(addrs[0], hash, timeout)
        }
        _ => {
            let (agent, proxied) = crate::net::outside();
            if proxied && leads_home(&parsed) {
                return fail(out, "blocked: resolves to non-public address".into());
            }
            scrape_http_with_agent(&agent, tracker, hash, timeout)
        }
    };
    match got {
        Ok((s, l, c)) => {
            (out.seeders, out.leechers, out.completed, out.latency_ms) = (Some(s), Some(l), Some(c), Some(started.elapsed().as_millis() as u64));
            out
        }
        Err(e) => fail(out, e),
    }
}

/// Asks every tracker, at the same time, how many have and take one torrent. The best come first.
pub fn scrape(trackers: &[String], hash_hex: &str, timeout_ms: u64, alone: bool) -> Result<Vec<Scrape>, String> {
    let hash = hash_bytes(hash_hex).ok_or("the number of this torrent is not valid")?;
    let timeout = Duration::from_millis(timeout_ms.clamp(500, 5000));
    let capped: Vec<String> = trackers.iter().take(MAX_TEST_BATCH).cloned().collect();
    let mut all: Vec<Scrape> = std::thread::scope(|s| {
        let handles: Vec<_> = capped.iter().map(|t| s.spawn(move || scrape_one(t, &hash, timeout, alone))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    all.sort_by(|a, b| b.good().cmp(&a.good()).then(b.seeders.cmp(&a.seeders)).then(a.latency_ms.cmp(&b.latency_ms)));
    Ok(all)
}

/// Probes tracker health and latency concurrently without modifying saved settings.
pub fn probe_trackers(trackers: &[String], timeout_ms: u64, alone: bool) -> Vec<TrackerProbe> {
    let timeout = Duration::from_millis(timeout_ms.clamp(500, 5000));
    let capped: Vec<String> = trackers.iter().take(MAX_TEST_BATCH).cloned().collect();
    std::thread::scope(|s| {
        let handles: Vec<_> = capped.iter().map(|t| s.spawn(move || probe_one_public(t, timeout, alone))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| TrackerProbe {
            url: String::new(),
            protocol: "unknown".into(),
            alive: false,
            latency_ms: None,
            error: Some("probe panicked".into()),
        })).collect()
    })
}

/// Those that may be asked. With `look` the names are looked up.
fn good(all: Vec<String>, look: bool) -> Vec<String> {
    // Behind a proxy only what goes through it is asked: UDP would go around it.
    let proxied = crate::swarm::get().proxy.is_some();
    let all: Vec<_> = all.into_iter().filter(|t| !proxied || crate::swarm::through_proxy(t)).take(MOST).collect();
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

    #[test]
    fn tracker_policy_and_validation_enforce_safety() {
        assert!(validate_public_list(&["http://127.0.0.1:80/announce".into()], 10).is_err());
        assert!(validate_public_list(&["udp://192.168.1.1:6969/announce".into()], 10).is_err());
        let valid = validate_public_list(&[
            "udp://tracker.opentrackr.org:1337/announce".into(),
            "udp://tracker.opentrackr.org:1337/announce".into(),
            "https://tracker.tamersunion.org:443/announce".into(),
        ], 10).unwrap();
        assert_eq!(valid.len(), 2);

        let (merged, added) = merge_trackers(&valid, &["udp://open.stealth.si:80/announce".into(), valid[0].clone()], 10);
        assert_eq!((merged.len(), added), (3, 1));

        // Private torrents NEVER get extra public trackers under any policy.
        for policy in [crate::sources::TrackerPolicy::Always, crate::sources::TrackerPolicy::WhenMissing, crate::sources::TrackerPolicy::Never] {
            assert!(extra_for_policy(policy, false, &merged, true).is_empty());
        }
        assert_eq!(extra_for_policy(crate::sources::TrackerPolicy::Always, true, &merged, false).len(), 3);
        assert!(extra_for_policy(crate::sources::TrackerPolicy::WhenMissing, true, &merged, false).is_empty());
        assert_eq!(extra_for_policy(crate::sources::TrackerPolicy::WhenMissing, false, &merged, false).len(), 3);
        assert!(extra_for_policy(crate::sources::TrackerPolicy::Never, false, &merged, false).is_empty());
    }

    #[test]
    fn udp_and_http_probes_work_against_local_mock_servers() {
        // Local UDP BEP-15 mock tracker
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let udp_addr = udp.local_addr().unwrap();
        let udp_server = std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            let (n, peer) = udp.recv_from(&mut buf).unwrap();
            assert_eq!(n, 16);
            let mut reply = [0u8; 16];
            reply[0..4].copy_from_slice(&0u32.to_be_bytes());
            reply[4..8].copy_from_slice(&buf[12..16]);
            reply[8..16].copy_from_slice(&0x1122_3344_5566_7788u64.to_be_bytes());
            udp.send_to(&reply, peer).unwrap();
        });
        assert!(probe_udp_addr(udp_addr, Duration::from_secs(2)).is_ok());
        udp_server.join().unwrap();

        // Local HTTP mock server for curated tracker list fetch and HTTP tracker probe
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let http_addr = tcp.local_addr().unwrap();
        let http_server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let list_body = "# comment\nudp://tracker.opentrackr.org:1337/announce\nhttp://127.0.0.1/bad\nhttps://tracker.tamersunion.org:443/announce\n";
            let resp1 = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{list_body}", list_body.len());
            let resp2 = "HTTP/1.1 400 Bad Request\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_owned();
            for resp in [resp1, resp2] {
                let (mut s, _) = tcp.accept().unwrap();
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let plain_agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let fetched = fetch_with_agent(&plain_agent, &[("mock".into(), format!("http://{http_addr}/list.txt"))]).unwrap();
        assert_eq!(fetched.trackers, vec!["udp://tracker.opentrackr.org:1337/announce", "https://tracker.tamersunion.org:443/announce"]);
        assert!(probe_http_with_agent(&plain_agent, &format!("http://{http_addr}/announce"), Duration::from_secs(2)).is_ok());
        http_server.join().unwrap();

        // Public probe_trackers strictly rejects local/private addresses without contacting them.
        let results = probe_trackers(&["udp://127.0.0.1:6969/announce".into(), "http://192.168.0.1/announce".into()], 1000, false);
        assert!(results.iter().all(|r| !r.alive && r.error.as_deref().is_some_and(|e| e.contains("blocked"))));
    }

    const HASH: &str = "89af5ea5f72865186e15e36ab5e717abce4310cc";

    #[test]
    fn a_tracker_says_how_many_have_a_torrent() {
        let hash = hash_bytes(HASH).unwrap();
        assert_eq!(hash[0], 0x89);
        assert!(hash_bytes("xyz").is_none());
        assert_eq!(scrape_url("http://t.example/announce").as_deref(), Some("http://t.example/scrape"));
        assert_eq!(scrape_url("https://t.example/x/announce.php?k=1").as_deref(), Some("https://t.example/x/scrape.php?k=1"));
        assert_eq!(scrape_url("http://t.example/a"), None);

        // UDP: connect, then scrape.
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            let (_, peer) = udp.recv_from(&mut buf).unwrap();
            let mut reply = [0u8; 16];
            reply[4..8].copy_from_slice(&buf[12..16]);
            reply[8..16].copy_from_slice(&7u64.to_be_bytes());
            udp.send_to(&reply, peer).unwrap();
            let (n, peer) = udp.recv_from(&mut buf).unwrap();
            assert_eq!((n, &buf[0..8], &buf[8..12]), (36, &7u64.to_be_bytes()[..], &2u32.to_be_bytes()[..]));
            assert_eq!(buf[16..36], hash);
            let mut reply = Vec::new();
            reply.extend_from_slice(&2u32.to_be_bytes());
            reply.extend_from_slice(&buf[12..16]);
            for n in [12u32, 340, 5] {
                reply.extend_from_slice(&n.to_be_bytes());
            }
            udp.send_to(&reply, peer).unwrap();
        });
        assert_eq!(scrape_udp_addr(addr, &hash, Duration::from_secs(2)), Ok((12, 5, 340)));
        server.join().unwrap();

        // HTTP: the scrape address, with the hash in it.
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = tcp.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = tcp.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap();
            let body = b"d5:filesd20:aaaaaaaaaaaaaaaaaaaad8:completei9e10:downloadedi70e10:incompletei4eeee";
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(body);
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        assert_eq!(scrape_http_with_agent(&agent, &format!("http://{at}/announce"), &hash, Duration::from_secs(2)), Ok((9, 4, 70)));
        assert!(server.join().unwrap().starts_with("GET /scrape?info_hash=%89%AF"));

        // A tracker of the user's own network is never asked.
        let all = scrape(&["udp://127.0.0.1:1/announce".into()], HASH, 1000, false).unwrap();
        assert!(all[0].error.as_deref().is_some_and(|e| e.contains("blocked")) && !all[0].good());
        assert!(scrape(&[], "bad", 1000, false).is_err());
    }
}
