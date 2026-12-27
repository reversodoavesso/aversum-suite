//! The requests of a source. What a definition asks for is not trusted: it may come from anybody. A source reaches its own site with
//! the user's login, any other site without it, and never a computer of the user's own network, unless the user typed that address.

use std::{collections::HashMap, net::IpAddr, sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::{Duration, Instant}};

use dredgr_engine::search::{Method, Request, Response};
use ureq::{Proxy, config::Config, http, unversioned::{resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver}, transport::{DefaultConnector, NextTimeout}}};
use url::{Host, Url};

/// The longest answer. A page of results has some hundred KB and a torrent file seldom more than a few MB.
const LONGEST: u64 = 24 * 1024 * 1024;
/// Requests of one search or one download.
const MOST: usize = 24;
const ONE: Duration = Duration::from_secs(12);

/// Why a request got no answer. The engine sees a status 599 and we keep the reason.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Time,
    /// It wanted to go where it may not.
    Unsafe(String),
    Network(String),
    TooLong,
}

pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.is_multicast() || v.is_broadcast() || v.is_documentation()
                || o[0] == 0 || o[0] >= 240 || (o[0] == 100 && (64..128).contains(&o[1])) || (o[0] == 198 && (18..20).contains(&o[1])) || (o[0] == 192 && o[1] == 0 && o[2] == 0))
        }
        IpAddr::V6(v) => {
            // An address of the old kind in one of the new: mapped, 6to4 and NAT64.
            let s = v.segments();
            let inner = v.to_ipv4_mapped().or_else(|| match s[0] {
                0x2002 => Some([(s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8].into()),
                0x64 if s[1] == 0xff9b => Some([(s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8].into()),
                _ => None,
            });
            inner.map_or(s[0] & 0xe000 == 0x2000 && !(s[0] == 0x2001 && s[1] == 0xdb8), |v4| public(v4.into()))
        }
    }
}

/// Whether a name can only be of this computer or of the network around it.
fn near(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(v) => !public((*v).into()),
        Host::Ipv6(v) => !public((*v).into()),
        Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            !name.contains('.') || [".localhost", ".local", ".internal", ".lan", ".home", ".home.arpa"].iter().any(|end| name.to_ascii_lowercase().ends_with(end))
        }
    }
}

/// Gives no address of the user's own network, whatever name leads there.
#[derive(Debug)]
struct Outside {
    /// The host and the port the user typed.
    but: Option<(String, u16)>,
}

impl Resolver for Outside {
    fn resolve(&self, uri: &http::Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = DefaultResolver::default().resolve(uri, config, timeout)?;
        let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("https") { 443 } else { 80 });
        let is = |host: &str, p: u16| p == port && uri.host().is_some_and(|h| h.trim_matches(['[', ']']).eq_ignore_ascii_case(host.trim_matches(['[', ']'])));
        // The proxy that Windows is set to is often on this computer.
        if self.but.as_ref().is_some_and(|b| is(&b.0, b.1)) || config.proxy().is_some_and(|p| is(p.host(), p.port())) {
            return Ok(all);
        }
        let mut good = self.empty();
        all.iter().filter(|a| public(a.ip())).for_each(|a| good.push(*a));
        if good.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(good) }
    }
}

/// For what is brought without a login: it goes nowhere near, and says where it was led to. Also whether a proxy looks up the names: then
/// nobody here sees where they lead.
pub fn outside() -> (ureq::Agent, bool) {
    let proxy = Proxy::try_from_env();
    let proxied = proxy.is_some();
    let config = ureq::Agent::config_builder()
        .proxy(proxy)
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_recv_response(Some(Duration::from_secs(8)))
        .timeout_global(Some(Duration::from_secs(60)))
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent("Mozilla/5.0 (compatible; Downloads)")
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build();
    (ureq::Agent::with_parts(config, DefaultConnector::default(), Outside { but: None }), proxied)
}

/// Whether [`outside`] may ask there.
pub fn is_outside(to: &Url) -> bool {
    matches!(to.scheme(), "http" | "https") && to.host().is_some_and(|h| !near(&h))
}

pub struct Net<'a> {
    agent: ureq::Agent,
    home: Url,
    /// The address of the source is one the user typed.
    typed: bool,
    /// What may only reach `home`.
    secrets: Vec<String>,
    /// The user has an account there. A definition can hide a password in an address so that nobody knows it again. So with an account,
    /// another site is only asked for an address that stood in an answer as it is.
    guarded: bool,
    /// The answers so far, and the addresses they led to.
    said: Vec<String>,
    /// What the site itself was asked. It may only repeat what a definition wrote there, so that is no address of its own.
    told: Vec<String>,
    proxied: bool,
    /// Between two requests to the site.
    pace: Duration,
    end: Instant,
    sent: usize,
    stop: &'a AtomicBool,
    pub trouble: Option<Trouble>,
    /// The site asks whether a person is there.
    pub robots: bool,
}

fn plain(host: &str) -> &str {
    host.strip_prefix("www.").unwrap_or(host)
}

/// `host` is that of `home` or under it.
fn under(host: &str, home: &str) -> bool {
    let (host, home) = (plain(host).to_ascii_lowercase(), plain(home).to_ascii_lowercase());
    host == home || (home.parse::<IpAddr>().is_err() && host.strip_suffix(home.as_str()).is_some_and(|rest| rest.ends_with('.')))
}

/// Text of a page or of data as it is read: addresses have their signs in code there, each program in its own way.
fn bare(text: &str) -> String {
    clear(&text.replace("&amp;", "&").replace("&#38;", "&").replace("&#038;", "&").replace("\\/", "/").replace("\\u0026", "&"))
}

fn clear(text: &str) -> String {
    percent_encoding::percent_decode_str(text).decode_utf8_lossy().into_owned()
}

/// Pages that ask for a proof that nobody can give but a person in a browser.
fn asks_for_a_person(r: &Response) -> bool {
    if r.header("cf-mitigated").is_some() {
        return true;
    }
    let head = String::from_utf8_lossy(&r.body[..r.body.len().min(60_000)]).to_lowercase();
    !(200..300).contains(&r.status) && ["just a moment", "cf-challenge", "challenge-platform", "ddos-guard", "cf-turnstile"].iter().any(|w| head.contains(w))
        || head.contains("<title>just a moment...</title>")
}

impl<'a> Net<'a> {
    pub fn new(home: &str, typed: bool, secrets: Vec<String>, pace: Duration, time: Duration, stop: &'a AtomicBool) -> Result<Self, Trouble> {
        let home = Url::parse(home).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some()).ok_or_else(|| Trouble::Unsafe(home.to_owned()))?;
        // What is near is not asked by way of a proxy.
        let proxy = Proxy::try_from_env().filter(|_| !(typed && (home.host().is_some_and(|h| near(&h)) || crate::trackers::leads_home(&home))));
        let proxied = proxy.is_some();
        let config = ureq::Agent::config_builder()
            .proxy(proxy)
            .timeout_connect(Some(Duration::from_secs(8)))
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("Mozilla/5.0 (compatible; Downloads)")
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build();
        let but = typed.then(|| (home.host_str().unwrap_or_default().to_owned(), home.port_or_known_default().unwrap_or(80)));
        let guarded = secrets.iter().any(|s| !s.is_empty());
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Outside { but });
        let secrets = secrets.into_iter().filter(|s| s.len() > 2).flat_map(|s| {
            let coded = url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
            let spaced = coded.replace('+', "%20");
            [s, coded, spaced]
        }).collect();
        Ok(Self { agent, home, typed, secrets, guarded, said: Vec::new(), told: Vec::new(), proxied, pace, end: Instant::now() + time, sent: 0, stop, trouble: None, robots: false })
    }

    pub fn over(&self) -> bool {
        self.stop.load(Relaxed) || Instant::now() >= self.end || self.sent >= MOST
    }

    /// Whether the user's login may go there.
    fn ours(&self, to: &Url) -> bool {
        let same = to.host_str().zip(self.home.host_str()).is_some_and(|(to, home)| under(to, home));
        // Another port of a typed address is another program.
        same && (to.scheme() == "https" || self.home.scheme() == "http") && (!self.typed || to.port_or_known_default() == self.home.port_or_known_default())
    }

    /// An address the user pressed on, that was looked at when it was found.
    pub fn trust(&mut self, link: &str) {
        self.said.push(bare(link));
    }

    /// Whether an address may be asked, opened or handed on: the source's own, or one that an answer had in it.
    pub fn given(&self, address: &str) -> bool {
        if !self.guarded || Url::parse(address).is_ok_and(|u| self.ours(&u)) {
            return true;
        }
        let host = Url::parse(address).ok().and_then(|u| u.host_str().map(str::to_lowercase));
        if host.is_some_and(|h| self.told.iter().any(|t| t.contains(&h))) {
            return false;
        }
        let address = bare(address);
        // A page may leave out the scheme.
        let short = address.strip_prefix("https:").or_else(|| address.strip_prefix("http:")).filter(|s| s.len() > 12).unwrap_or(&address);
        address.len() > 12 && self.said.iter().any(|s| s.contains(short))
    }

    /// What is sent for `req`, or why nothing is.
    fn checked(&self, req: &Request) -> Result<(Url, Vec<(String, String)>), Trouble> {
        let no = |to: &str| Trouble::Unsafe(to.to_owned());
        let mut to = Url::parse(&req.url).map_err(|_| no(&req.url))?;
        let host = to.host_str().unwrap_or_default().to_owned();
        if !matches!(to.scheme(), "http" | "https") || host.is_empty() {
            return Err(no(&host));
        }
        let ours = self.ours(&to);
        if to.host().is_some_and(|h| near(&h)) && !(self.typed && ours) {
            return Err(no(&host));
        }
        if ours {
            return Ok((to, req.headers.clone()));
        }
        // An address with a name and password in it carries them along.
        let _ = (to.set_username(""), to.set_password(None));
        let leaks = |text: &str| self.secrets.iter().any(|s| text.contains(s.as_str()));
        if leaks(to.as_str()) || leaks(&req.url) || req.body.as_deref().is_some_and(leaks) || (self.guarded && (req.body.is_some() || !self.given(&req.url))) {
            return Err(no(&host));
        }
        let harmless = ["accept", "accept-language", "content-type"];
        Ok((to, req.headers.iter().filter(|(k, v)| harmless.contains(&k.to_ascii_lowercase().as_str()) && !leaks(v)).cloned().collect()))
    }

    pub fn send(&mut self, req: &Request) -> Response {
        match self.answer(req) {
            Ok(r) => {
                self.robots |= asks_for_a_person(&r);
                r
            }
            Err(why) => {
                self.trouble = Some(why);
                Response { status: 599, ..Response::default() }
            }
        }
    }

    fn answer(&mut self, req: &Request) -> Result<Response, Trouble> {
        let (to, headers) = self.checked(req)?;
        if self.proxied && crate::trackers::leads_home(&to) {
            return Err(Trouble::Unsafe(to.host_str().unwrap_or_default().to_owned()));
        }
        self.wait(to.host_str().unwrap_or_default());
        if self.over() {
            return Err(Trouble::Time);
        }
        self.sent += 1;
        let left = self.end.saturating_duration_since(Instant::now()).min(ONE);
        let mut made = http::Request::builder().method(if req.method == Method::Get { "GET" } else { "POST" }).uri(to.as_str());
        for (k, v) in &headers {
            made = made.header(k, v);
        }
        if req.body.is_some() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
            made = made.header("Content-Type", "application/x-www-form-urlencoded");
        }
        if self.guarded && self.ours(&to) {
            let mut text = [to.as_str(), req.url.as_str(), req.body.as_deref().unwrap_or_default()].into_iter().chain(headers.iter().map(|(_, v)| v.as_str())).collect::<Vec<_>>().join(" ").to_lowercase();
            // Written in code more than once, it is read more than once.
            for _ in 0..4 {
                let next = clear(&text).to_lowercase();
                if next == text {
                    break;
                }
                self.told.push(std::mem::replace(&mut text, next));
            }
            self.told.push(text);
        }
        let made = made.body(req.body.clone().unwrap_or_default().into_bytes()).map_err(|e| Trouble::Network(e.to_string()))?;
        let made = self.agent.configure_request(made).timeout_global(Some(left)).build();
        let why = |e: ureq::Error| match e {
            ureq::Error::Timeout(_) => Trouble::Time,
            ureq::Error::BodyExceedsLimit(_) => Trouble::TooLong,
            e => Trouble::Network(e.to_string()),
        };
        let mut r = self.agent.run(made).map_err(why)?;
        let headers: Vec<(String, String)> = r.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
        let body = r.body_mut().with_config().limit(LONGEST).read_to_vec().map_err(why)?;
        if self.guarded {
            self.said.extend(headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| bare(to.join(v).as_ref().map_or(v.as_str(), Url::as_str))));
            // A torrent file has nothing to go on to.
            if !body.starts_with(b"d") {
                self.said.push(bare(&String::from_utf8_lossy(&body)));
            }
        }
        Ok(Response { status: r.status().as_u16(), headers, body })
    }

    /// A site that is asked too fast shuts the user out.
    fn wait(&self, host: &str) {
        static LAST: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
        let turn = {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            let last = last.get_or_insert_default();
            let now = Instant::now();
            last.retain(|_, at| *at + Duration::from_secs(60) > now);
            let turn = last.get(host).map_or(now, |at| (*at + self.pace).max(now));
            last.insert(host.to_owned(), turn);
            turn
        };
        while Instant::now() < turn && !self.over() {
            std::thread::sleep(turn.saturating_duration_since(Instant::now()).min(Duration::from_millis(100)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    static GO: AtomicBool = AtomicBool::new(false);

    fn net(home: &str, typed: bool) -> Net<'static> {
        Net::new(home, typed, vec!["s3gredo &".into()], Duration::ZERO, Duration::from_secs(5), &GO).unwrap()
    }

    fn get(url: &str) -> Request {
        let headers = [("Cookie", "id=1"), ("Authorization", "x"), ("X-Key", "y"), ("Accept", "text/html"), ("Referer", "https://a.example/?k=1")];
        Request { method: Method::Get, url: url.into(), headers: headers.map(|(k, v)| (k.into(), v.into())).to_vec(), body: None }
    }

    #[test]
    fn the_login_goes_to_the_site_alone() {
        let mut n = net("https://www.a.example/", false);
        for ours in ["https://a.example/x", "https://api.a.example/x"] {
            assert_eq!(n.checked(&get(ours)).unwrap().1.len(), 5, "{ours}");
        }
        for other in ["https://b.example/x", "https://nota.example/", "https://a.example.b.example/", "http://a.example/x"] {
            n.trust(other);
            assert_eq!(n.checked(&get(other)).unwrap().1, [("Accept".to_owned(), "text/html".to_owned())], "{other}");
        }
        // A password can be written in ways that are not known again: with an account, only an address that the site gave is asked.
        assert!(n.checked(&get("https://b.example/?k=czNncmVkbw==")).is_err() && !n.given("https://b.example/?k=czNncmVkbw=="));
        n.said.push(bare(r#"<a href="//b.example/down?id=7&amp;t=1">"#));
        assert!(n.given("https://b.example/down?id=7&t=1") && n.checked(&get("https://b.example/down?id=7&t=1")).is_ok());
        // However each side writes the same address.
        n.said.push(bare("https://cdn.example/S\u{e9}rie 1/?sig=ab%2fcd%3d"));
        assert!(n.given("https://cdn.example/S%C3%A9rie%201/?sig=ab%2Fcd%3D"));
        // The site repeats what it was asked.
        n.said.push(bare("https://c.example/s-3-g-r-e-d-o"));
        assert!(n.given("https://c.example/s-3-g-r-e-d-o"));
        n.told.push("https://www.a.example/search?q=https://c.example/s-3-g-r-e-d-o".into());
        assert!(!n.given("https://c.example/s-3-g-r-e-d-o"));
        assert!(n.checked(&Request { method: Method::Post, body: Some("a=1".into()), ..get("https://b.example/down?id=7&t=1") }).is_err());
        for leak in ["https://b.example/?k=s3gredo%20%26", "https://b.example/?k=s3gredo+%26"] {
            assert!(n.checked(&get(leak)).is_err(), "{leak}");
            assert!(n.checked(&get(&leak.replace("b.", "a."))).is_ok());
        }
        let body = Request { method: Method::Post, body: Some("p=s3gredo+%26".into()), ..get("https://b.example/") };
        assert!(n.checked(&body).is_err());
    }

    #[test]
    fn a_source_does_not_reach_into_the_users_network() {
        let n = net("https://a.example/", false);
        for near in ["http://localhost/", "http://127.0.0.1:9696/", "http://192.168.0.1/", "http://[::1]/", "http://[::ffff:10.0.0.1]/", "http://router/", "http://nas.local/", "http://2130706433/", "http://0x7f.1/", "http://169.254.169.254/", "file:///c:/x", "ftp://a.example/"] {
            assert!(n.checked(&get(near)).is_err(), "{near}");
        }
        // An address the user typed, and only that one.
        let n = net("http://127.0.0.1:9696/1/api", true);
        assert!(n.checked(&get("http://127.0.0.1:9696/x")).is_ok());
        for other in ["http://127.0.0.1:80/", "http://127.0.0.2:9696/"] {
            assert!(n.checked(&get(other)).is_err(), "{other}");
        }
        // Its name may lead near, and at another port it is another program.
        let outside = Outside { but: Some(("localhost".into(), 9696)) };
        let config = ureq::Agent::config_builder().proxy(None).build();
        let look = |to: &str| outside.resolve(&to.parse().unwrap(), &config, NextTimeout { after: ureq::unversioned::transport::time::Duration::NotHappening, reason: ureq::Timeout::Resolve, per_read: None, per_write: None }).is_ok();
        assert!(look("http://localhost:9696/") && !look("http://localhost/") && !look("http://localhost:9697/"));
        assert!(public([1, 1, 1, 1].into()) && public("2606:4700::1111".parse().unwrap()));
        for ip in ["100.64.0.1", "0.1.2.3", "fd00::1", "fe80::1", "64:ff9b::a00:1", "2002:a00:1::", "198.18.0.1"] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
    }

    /// A name that leads home is caught when it is looked up.
    #[test]
    fn a_name_cannot_hide_where_it_leads() {
        let look = |but: Option<&str>| {
            let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = door.local_addr().unwrap().port();
            let agent = ureq::Agent::with_parts(ureq::Agent::config_builder().proxy(None).build(), DefaultConnector::default(), Outside { but: but.map(|b| (b.to_owned(), port)) });
            std::thread::spawn(move || if let Ok((mut s, _)) = door.accept() {
                let _ = s.read(&mut [0; 2048]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok");
            });
            agent.get(format!("http://127.0.0.1:{port}/")).call().is_ok()
        };
        assert!(!look(None));
        assert!(look(Some("127.0.0.1")));
    }

    #[test]
    fn a_question_for_a_person_is_told_from_a_page() {
        let page = |status, body: &str| Response { status, headers: Vec::new(), body: body.into() };
        assert!(asks_for_a_person(&page(403, "<title>Just a moment...</title>")));
        assert!(!asks_for_a_person(&page(200, "<title>ddos-guard explained</title>")));
        assert!(!asks_for_a_person(&page(404, "nothing")));
    }
}
