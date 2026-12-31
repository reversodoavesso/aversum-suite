//! A search in many sources at once: what each one found, or why it did not answer.

use std::{collections::HashMap, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};

use dredgr_engine::{date::{Clock, Timestamp, UTC}, login::{LoginError, Session}, search::{CompiledDefinition, Config, Grabbed, Method, Query, Request, SearchError, is_torrent, run_blocking}};
use futures::channel::mpsc::UnboundedSender;
use url::Url;

use crate::{feed, net::{Net, Trouble}, sources::Source};

/// Sources asked at the same time.
const ASKED: usize = 20;
const TIME: Duration = Duration::from_secs(35);
/// Pages of a feed that one search reads.
const PAGES: usize = 3;

/// The Torznab categories of each kind, for a search that asks only for one.
pub fn cats_of(kind: Kind) -> Vec<u32> {
    match kind {
        Kind::Video => vec![2000, 5000],
        Kind::Music => vec![3000],
        Kind::Program => vec![4000],
        Kind::Game => vec![1000, 4050],
        Kind::Book => vec![7000, 3030],
        Kind::Other => Vec::new(),
    }
}

/// A short name of a licence, from its address: "CC BY 4.0", "Domínio público".
pub fn licence(address: &str) -> Option<String> {
    let a = address.trim().to_lowercase();
    if a.contains("publicdomain") {
        return Some(t!("Domínio público").into());
    }
    let rest = a.split("creativecommons.org/licenses/").nth(1)?;
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let kind = parts.next()?.to_uppercase();
    let version = parts.next().filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'));
    Some(match version {
        Some(v) => format!("CC {kind} {v}"),
        None => format!("CC {kind}"),
    })
}

/// Something that was found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    pub title: String,
    pub size: Option<u64>,
    /// How many have it whole, and how many still take it.
    pub seeds: Option<u64>,
    pub peers: Option<u64>,
    /// Seconds since 1970. 0 is not known.
    pub at: i64,
    /// Numbers of the categories that every source shares.
    pub kinds: Vec<u32>,
    pub hash: Option<String>,
    pub magnet: Option<String>,
    pub link: Option<String>,
    pub page: Option<String>,
    /// The id and the name of its source.
    pub source: String,
    pub from: String,
    /// The address of the source that answered.
    pub base: String,
    /// Only for those with an account there: nobody else is told of it.
    pub private: bool,
    /// Other sources that have the same: their ids and names.
    pub also: Vec<(String, String)>,
    /// The licence it says it has, from a source that tells it.
    pub rights: Option<String>,
    /// From a source that comes with the program, not one the user added.
    pub verified: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Music,
    Program,
    Game,
    Book,
    Other,
}

impl Kind {
    pub const ALL: [(Self, &'static str); 6] = [
        (Self::Video, m!("Vídeos")), (Self::Music, m!("Músicas")), (Self::Program, m!("Programas")), (Self::Game, m!("Jogos")), (Self::Book, m!("Livros")), (Self::Other, m!("Outros")),
    ];

    fn of(numbers: &[u32]) -> Self {
        numbers.iter().find_map(|n| Some(match n {
            4050..=4059 | 1000..=1999 => Self::Game,
            2000..=2999 | 5000..=5999 => Self::Video,
            3030 => Self::Book,
            3000..=3999 => Self::Music,
            4000..=4999 => Self::Program,
            7000..=7999 => Self::Book,
            _ => return None,
        })).unwrap_or(Self::Other)
    }
}

impl Hit {
    pub fn kind(&self) -> Kind {
        Kind::of(&self.kinds)
    }

    /// Takes in the same found elsewhere: the one that more people have stays in front.
    fn join(&mut self, mut other: Self) {
        if other.seeds > self.seeds {
            std::mem::swap(self, &mut other);
        }
        for one in std::iter::once((other.source, other.from)).chain(other.also) {
            if one.0 != self.source && !self.also.contains(&one) {
                self.also.push(one);
            }
        }
        let source = &self.source;
        self.also.retain(|a| a.0 != *source);
        self.size = self.size.or(other.size);
        self.page = self.page.take().or(other.page);
        if self.at == 0 {
            self.at = other.at;
        }
    }
}

/// The number of a torrent, always written the same way: forty digits, also when the link has the short form.
pub fn hash_of(text: &str) -> Option<String> {
    let text = match text.find("urn:btih:") {
        Some(at) => text[at + 9..].split('&').next()?,
        None => text,
    }.trim();
    match text.len() {
        40 if text.bytes().all(|b| b.is_ascii_hexdigit()) => Some(text.to_ascii_lowercase()),
        32 => {
            let mut bits = 0u64;
            let (mut held, mut out) = (0, String::with_capacity(40));
            for b in text.bytes() {
                let v = match b.to_ascii_lowercase() {
                    c @ b'a'..=b'z' => c - b'a',
                    c @ b'2'..=b'7' => c - b'2' + 26,
                    _ => return None,
                };
                (bits, held) = ((bits << 5 | u64::from(v)) & 0xfff, held + 5);
                while held >= 4 {
                    held -= 4;
                    out.push(char::from_digit((bits >> held & 15) as u32, 16)?);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

/// Adds what a source found to what is there, the same torrent only once.
pub fn gather(all: &mut Vec<Hit>, places: &mut HashMap<String, usize>, found: Vec<Hit>) {
    for hit in found {
        // What a private site has stays its own: the link is of the user's account.
        let key = hit.hash.clone().filter(|_| !hit.private);
        match key.as_ref().and_then(|k| places.get(k)) {
            Some(&at) => all[at].join(hit),
            None => {
                if let Some(key) = key {
                    places.insert(key, all.len());
                }
                all.push(hit);
            }
        }
    }
}

/// Why a source did not answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    Time,
    Network,
    /// It asks for a proof that a person is there. The address to open.
    Robots(String),
    Status(u16),
    Login(String),
    Captcha,
    Limit,
    /// What it asked for is not allowed: the place it wanted to reach.
    Unsafe(String),
    /// The site is not as the definition says.
    Changed,
    Says(String),
    NoFile,
}

impl Fault {
    pub fn text(&self) -> String {
        match self {
            Self::Time => t!("Demorou demais para responder").into(),
            Self::Network => t!("Não foi possível chegar ao site").into(),
            Self::Robots(_) => t!("O site pede verificação contra robôs").into(),
            Self::Status(s) => tf!("O site recusou o pedido ({s})"),
            Self::Login(why) if why.is_empty() => t!("O site não aceitou o login").into(),
            Self::Login(why) => tf!("O site não aceitou o login: {why}"),
            Self::Captcha => t!("O site pede o texto de uma imagem para entrar").into(),
            Self::Limit => t!("O limite de buscas neste site acabou por enquanto").into(),
            Self::Unsafe(to) => tf!("Impedido de acessar {to}"),
            Self::Changed => t!("O site mudou e a definição desta fonte não serve mais").into(),
            Self::Says(what) => tf!("O site respondeu: {what}"),
            Self::NoFile => t!("O site não entregou o arquivo").into(),
        }
    }

    /// Whether another address of the same source may do better.
    fn may_pass(&self) -> bool {
        !matches!(self, Self::Login(_) | Self::Captcha | Self::Limit)
    }
}

pub type Sessions = Arc<Mutex<HashMap<String, Session>>>;

/// How a source is asked.
#[derive(Clone)]
pub enum How {
    Site(Arc<CompiledDefinition>),
    Feed,
}

/// A source with all that is needed to ask it.
#[derive(Clone)]
pub struct Ask {
    pub source: Source,
    pub how: How,
    pub name: String,
    pub sessions: Sessions,
    /// Torznab categories this search asks for. Empty is all.
    pub cats: Vec<u32>,
}

pub enum Got {
    Magnet(String),
    File(Vec<u8>),
}

fn clock() -> Clock<'static> {
    Clock { now: Timestamp(jiff::Timestamp::now().as_second()), zone: &UTC }
}

fn short(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    words.chars().take(160).collect()
}

fn fault(e: SearchError, net: &Net, base: &str) -> Fault {
    if net.robots {
        return Fault::Robots(base.into());
    }
    if let Some(t) = &net.trouble {
        return trouble(t);
    }
    match e {
        SearchError::Status(s) | SearchError::LoggedOut(s) if s == 429 => Fault::Limit,
        SearchError::RequestLimit(_) => Fault::Limit,
        SearchError::Status(s) => Fault::Status(s),
        SearchError::LoggedOut(_) => Fault::Login(String::new()),
        SearchError::Login(LoginError::Captcha) => Fault::Captcha,
        SearchError::Login(LoginError::Rejected(why)) => Fault::Login(short(&why)),
        SearchError::Login(LoginError::Status(s)) => Fault::Status(s),
        SearchError::SiteSays(what) => Fault::Says(short(&what)),
        SearchError::NoLink(_) => Fault::NoFile,
        _ => Fault::Changed,
    }
}

fn trouble(t: &Trouble) -> Fault {
    match t {
        Trouble::Time => Fault::Time,
        Trouble::Unsafe(to) => Fault::Unsafe(to.clone()),
        Trouble::Network(_) => Fault::Network,
        Trouble::TooLong => Fault::NoFile,
    }
}

impl Ask {
    fn net<'a>(&self, base: &str, stop: &'a AtomicBool) -> Result<Net<'a>, Fault> {
        let pace = match &self.how {
            How::Site(d) => d.definition.request_delay.unwrap_or(1.).clamp(0., 5.),
            How::Feed => 0.,
        };
        let typed = match &self.how {
            How::Site(d) => base == self.source.address && !d.definition.links.iter().any(|l| l == base),
            How::Feed => true,
        };
        Net::new(base, typed, self.source.account(&self.rows()), Duration::from_secs_f64(pace), TIME, stop).map_err(|t| trouble(&t))
    }

    /// The addresses to try, in order.
    fn bases(&self) -> Vec<String> {
        match &self.how {
            _ if !self.source.address.is_empty() => vec![self.source.address.clone()],
            How::Site(d) => d.definition.links.clone(),
            How::Feed => Vec::new(),
        }
    }

    fn config(&self, def: &CompiledDefinition, base: &str) -> Config {
        let mut config = Config::new(&def.definition, &format!("{}/", base.trim_end_matches('/')));
        self.source.values.iter().for_each(|(k, v)| config.set(k, v));
        self.source.secrets.0.iter().for_each(|(k, v)| config.set(k, v));
        config
    }

    fn session(&self) -> Session {
        self.sessions.lock().ok().and_then(|mut s| s.remove(&self.source.id)).unwrap_or_default()
    }

    fn keep(&self, session: Session) {
        if let Ok(mut all) = self.sessions.lock() {
            all.insert(self.source.id.clone(), session);
        }
    }

    pub fn search(&self, term: &str, stop: &AtomicBool) -> Result<Vec<Hit>, Fault> {
        let mut last = Fault::Network;
        for base in self.bases() {
            match self.search_at(&base, term, stop) {
                Ok(mut hits) => {
                    let private = matches!(&self.how, How::Site(d) if d.definition.privacy.is_some_and(|p| p != dredgr_engine::definition::Privacy::Public));
                    for h in &mut hits {
                        (h.source, h.from, h.base, h.private) = (self.source.id.clone(), self.name.clone(), base.clone(), private);
                        h.verified = crate::sources::verified(&self.source.id);
                        h.rights.take_if(|_| !h.verified);
                        h.title = short_title(&h.title);
                        h.hash = h.hash.as_deref().or(h.magnet.as_deref()).and_then(hash_of);
                        h.page.take_if(|p| !web(p));
                    }
                    hits.retain(|h| !h.title.is_empty() && (h.hash.is_some() || h.link.is_some()));
                    return Ok(hits);
                }
                Err(why) => {
                    let on = why.may_pass();
                    // The first address says best what is wrong.
                    if matches!(last, Fault::Network) {
                        last = why;
                    }
                    if !on || stop.load(Relaxed) {
                        break;
                    }
                }
            }
        }
        Err(last)
    }

    fn search_at(&self, base: &str, term: &str, stop: &AtomicBool) -> Result<Vec<Hit>, Fault> {
        let mut net = self.net(base, stop)?;
        let def = match &self.how {
            How::Site(def) => def,
            How::Feed => return self.search_feed(net, base, term),
        };
        let (config, mut session) = (self.config(def, base), self.session());
        let query = Query { q: Some(term.to_owned()), ..Query::default() };
        let out = run_blocking(def.search(&config, &mut session, &query, clock()), |r| net.send(r));
        self.keep(session);
        let out = out.map_err(|e| {
            eprintln!("{}: {e}; {:?}", self.source.id, net.trouble);
            fault(e, &net, base)
        })?;
        Ok(out.releases.to_vec().into_iter().map(|r| {
            let (magnet, link) = match r.download {
                Some(l) if l.starts_with("magnet:") => (Some(l), None),
                l => (r.magnet, l),
            };
            // What the site did not say itself may have the login of the user in it.
            let good = |a: &String| net.given(a);
            // Twenty bytes hold a password too, and the number of a torrent is told to everybody.
            let hash = r.infohash.or_else(|| magnet.as_deref().and_then(hash_of)).filter(|h| good(h) || good(&h.to_lowercase()) || good(&h.to_uppercase()));
            let (magnet, link) = (magnet.filter(good), link.filter(good));
            Hit {
                title: r.title, size: r.size.and_then(|s| u64::try_from(s).ok()).filter(|s| *s > 0), seeds: r.seeders, peers: r.leechers, at: r.published.0.max(0), kinds: r.categories,
                hash, magnet, link, page: r.details.filter(good), rights: r.description.as_deref().and_then(licence), ..Hit::default()
            }
        }).collect())
    }

    fn search_feed(&self, mut net: Net, base: &str, term: &str) -> Result<Vec<Hit>, Fault> {
        let read = |net: &mut Net, url: String| -> Result<Vec<Hit>, Fault> {
            let r = self.follow(net, url)?.map_err(|_| Fault::Changed)?;
            feed::read(&String::from_utf8_lossy(&r), clock().now.0).map_err(|why| if net.robots { Fault::Robots(base.into()) } else { why.map_or(Fault::Changed, Fault::Says) })
        };
        // A plain feed is read as it is, and only what has the words stays.
        if self.source.feed_kind == "rss" {
            let all = read(&mut net, base.to_owned())?;
            return Ok(if term.trim().is_empty() || term == crate::sources::TERM { all } else { crate::rules::of_term(term, all) });
        }
        let key = self.source.secrets.0.get("apikey").map(|k| k.as_str()).unwrap_or_default();
        // As many pages as the feed said it gives, up to a few.
        let limit = self.source.caps.as_ref().map_or(0, |c| c.max.min(100));
        let mut page = feed::Page { cats: self.cats.clone(), offset: 0, limit };
        let mut all = Vec::new();
        for _ in 0..PAGES {
            let url = feed::address_of(base, key, term, &page).ok_or_else(|| Fault::Unsafe(base.into()))?;
            let hits = match read(&mut net, url) {
                Ok(h) => h,
                // What came on the first pages stays.
                Err(_) if !all.is_empty() => break,
                Err(why) => return Err(why),
            };
            let full = limit > 0 && hits.len() as u32 >= limit;
            all.extend(hits);
            if !full {
                break;
            }
            page.offset += limit;
        }
        Ok(all)
    }

    /// What a Torznab feed says it can do.
    pub fn caps(&self) -> Result<feed::Caps, Fault> {
        let stop = AtomicBool::new(false);
        let base = self.bases().into_iter().next().ok_or(Fault::Changed)?;
        let mut net = self.net(&base, &stop)?;
        let key = self.source.secrets.0.get("apikey").map(|k| k.as_str()).unwrap_or_default();
        let url = feed::caps_address(&base, key).ok_or_else(|| Fault::Unsafe(base.clone()))?;
        let r = self.follow(&mut net, url)?.map_err(|_| Fault::Changed)?;
        feed::caps(&String::from_utf8_lossy(&r)).map_err(|why| why.map_or(Fault::Changed, Fault::Says))
    }

    /// The body behind an address, or in `Err` the magnet link it leads to.
    fn follow(&self, net: &mut Net, mut url: String) -> Result<Result<Vec<u8>, String>, Fault> {
        for _ in 0..6 {
            let r = net.send(&Request { method: Method::Get, url: url.clone(), headers: Vec::new(), body: None });
            if let Some(t) = &net.trouble {
                return Err(trouble(t));
            }
            match r.status {
                200..=299 => return Ok(Ok(r.body)),
                300..=399 => {
                    let to = r.header("location").ok_or(Fault::NoFile)?;
                    if to.starts_with("magnet:") {
                        return Ok(Err(to.into()));
                    }
                    url = Url::parse(&url).and_then(|u| u.join(to)).map_err(|_| Fault::NoFile)?.into();
                }
                _ if net.robots => return Err(Fault::Robots(url)),
                401 => return Err(Fault::Login(String::new())),
                429 => return Err(Fault::Limit),
                s => return Err(Fault::Status(s)),
            }
        }
        Err(Fault::NoFile)
    }

    /// The torrent of something that was found.
    pub fn fetch(&self, hit: &Hit) -> Result<Got, Fault> {
        let stop = AtomicBool::new(false);
        let made = hit.magnet.clone().or_else(|| Some(magnet(hit.hash.as_deref()?, &hit.title)));
        // A private site counts what its members take, by the file it gives them.
        let Some(link) = hit.link.clone().filter(|_| hit.magnet.is_none() || hit.private) else { return made.map(Got::Magnet).ok_or(Fault::NoFile) };
        let file = (|| {
            let mut net = self.net(&hit.base, &stop)?;
            net.trust(&link);
            match &self.how {
                How::Feed => Ok(match self.follow(&mut net, link)? {
                    Ok(bytes) if is_torrent(&bytes) => Got::File(bytes),
                    Ok(_) => return Err(Fault::NoFile),
                    Err(m) => Got::Magnet(m),
                }),
                How::Site(def) => {
                    let (config, mut session) = (self.config(def, &hit.base), self.session());
                    let out = run_blocking(def.grab(&config, &mut session, &link, clock()), |r| net.send(r));
                    self.keep(session);
                    match out.map_err(|e| fault(e, &net, &hit.base))?.grabbed {
                        Some(Grabbed::Magnet(m)) if net.given(&m) => Ok(Got::Magnet(m)),
                        Some(Grabbed::File(r)) if is_torrent(&r.body) => Ok(Got::File(r.body)),
                        _ => Err(Fault::NoFile),
                    }
                }
            }
        })();
        match file {
            // The number of the torrent is enough for others to give it.
            Err(why) => made.map(Got::Magnet).ok_or(why),
            file => file,
        }
    }

    /// The picture whose text the site asks for, and its type. `None` when it asks for none.
    pub fn picture(&self) -> Result<Option<(String, Vec<u8>)>, Fault> {
        let How::Site(def) = &self.how else { return Ok(None) };
        let (stop, base) = (AtomicBool::new(false), self.bases().into_iter().next().ok_or(Fault::Changed)?);
        let mut net = self.net(&base, &stop)?;
        let (config, mut session) = (self.config(def, &base), self.session());
        let out = run_blocking(def.captcha(&config, &mut session, clock()), |r| net.send(r)).map(drop);
        let picture = session.captcha().map(|c| (c.content_type.clone(), c.data.clone()));
        self.keep(session);
        out.map_err(|e| fault(e, &net, &base))?;
        Ok(picture)
    }

    pub fn answer(&self, text: &str) {
        let mut session = self.session();
        session.answer_captcha(text);
        self.keep(session);
    }

}

pub fn web(address: &str) -> bool {
    Url::parse(address).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
}

/// One line, with nothing in it that turns the text around.
fn short_title(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{feff}')).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect()
}

fn coded(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>().replace('+', "%20")
}

pub fn magnet(hash: &str, name: &str) -> String {
    format!("magnet:?xt=urn:btih:{hash}&dn={}", coded(name))
}

pub fn with_trackers(mut magnet: String, trackers: &[String]) -> String {
    for t in trackers {
        let t = coded(t);
        if !magnet.contains(&t) {
            magnet.push_str(&format!("&tr={t}"));
        }
    }
    magnet
}

/// What a source had to say, by its id.
pub type Answer = (String, Result<Vec<Hit>, Fault>);

/// Asks every source, and gives each answer as it comes. Ends early when `stop` is set.
pub fn start(asks: Vec<Ask>, term: String, stop: Arc<AtomicBool>, to: UnboundedSender<Answer>) {
    let (many, left) = (asks.len().min(ASKED), Arc::new(Mutex::new(asks.into_iter())));
    for _ in 0..many {
        let (left, term, stop, to) = (left.clone(), term.clone(), stop.clone(), to.clone());
        std::thread::spawn(move || while !stop.load(Relaxed) {
            let Some(ask) = left.lock().ok().and_then(|mut l| l.next()) else { return };
            let found = ask.search(&term, &stop);
            if to.unbounded_send((ask.source.id.clone(), found)).is_err() {
                return;
            }
        });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Seeds,
    Newest,
    Largest,
    Smallest,
    Name,
}

impl Order {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::Seeds, m!("Mais gente enviando")), (Self::Newest, m!("Mais recentes")), (Self::Largest, m!("Maiores")), (Self::Smallest, m!("Menores")), (Self::Name, m!("Nome")),
    ];
}

const GB: u64 = 1024 * 1024 * 1024;
/// Sizes to choose from: from and up to.
pub const SIZES: [(u64, u64); 6] = [(0, u64::MAX), (0, GB / 10), (GB / 10, GB), (GB, 5 * GB), (5 * GB, 20 * GB), (20 * GB, u64::MAX)];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub kind: Option<Kind>,
    /// Which of [`SIZES`].
    pub size: usize,
    pub source: Option<String>,
    /// Only what somebody has whole.
    pub alive: bool,
    pub order: Order,
}

impl Filter {
    /// Places in `all` of what passes, in order.
    pub fn of(&self, all: &[Hit]) -> Vec<usize> {
        let (from, to) = SIZES.get(self.size).copied().unwrap_or(SIZES[0]);
        let mut good: Vec<usize> = all.iter().enumerate().filter(|(_, h)| {
            self.kind.is_none_or(|k| h.kind() == k)
                && (self.size == 0 || h.size.is_some_and(|s| s >= from && s < to))
                && self.source.as_ref().is_none_or(|s| h.source == *s || h.also.iter().any(|a| a.0 == *s))
                // One whose source does not say may have somebody.
                && (!self.alive || h.seeds != Some(0))
        }).map(|(i, _)| i).collect();
        good.sort_by(|a, b| {
            let (a, b) = (&all[*a], &all[*b]);
            match self.order {
                Order::Seeds => b.seeds.cmp(&a.seeds),
                Order::Newest => b.at.cmp(&a.at),
                Order::Largest => b.size.cmp(&a.size),
                Order::Smallest => (a.size.is_none(), a.size).cmp(&(b.size.is_none(), b.size)),
                Order::Name => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            }
        });
        good
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_licence_is_named_by_its_address() {
        assert_eq!(licence("http://creativecommons.org/licenses/by-sa/4.0/").as_deref(), Some("CC BY-SA 4.0"));
        assert_eq!(licence("https://creativecommons.org/licenses/by-nc/").as_deref(), Some("CC BY-NC"));
        assert_eq!(licence("http://creativecommons.org/publicdomain/mark/1.0/").as_deref(), Some("Domínio público"));
        assert!(licence("https://example.org/terms").is_none());
    }

    fn hit(title: &str, hash: &str, seeds: Option<u64>, from: &str) -> Hit {
        Hit { title: title.into(), hash: hash_of(hash), seeds, from: from.into(), source: from.into(), ..Hit::default() }
    }

    const HASH: &str = "89af5ea5f72865186e15e36ab5e717abce4310cc";

    #[test]
    fn a_torrent_has_one_number_however_it_is_written() {
        assert_eq!(hash_of(&HASH.to_uppercase()).as_deref(), Some(HASH));
        assert_eq!(hash_of(&format!("magnet:?dn=x&xt=urn:btih:{HASH}&tr=y")).as_deref(), Some(HASH));
        assert_eq!(hash_of("magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB7").as_deref(), Some("000000000000000000000000000000000000003f"));
        for bad in ["", "abc", "magnet:?xt=urn:btih:&x", &"g".repeat(40), &"1".repeat(32)] {
            assert_eq!(hash_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_same_in_two_sources_is_one_line() {
        let (mut all, mut places) = (Vec::new(), HashMap::new());
        gather(&mut all, &mut places, vec![hit("a", HASH, Some(2), "um"), hit("sem número", "", None, "um")]);
        gather(&mut all, &mut places, vec![hit("b", &HASH.to_uppercase(), Some(9), "dois"), hit("sem número", "", None, "dois")]);
        gather(&mut all, &mut places, vec![Hit { private: true, ..hit("p", HASH, Some(1), "três") }]);
        assert_eq!(all.len(), 4);
        assert_eq!((all[0].title.as_str(), all[0].from.as_str(), all[0].also.as_slice()), ("b", "dois", &[("um".to_owned(), "um".to_owned())][..]));
    }

    #[test]
    fn what_is_shown_is_what_was_chosen() {
        let mut all = vec![hit("b", "", None, "um"), hit("a", "", Some(0), "um"), hit("c", "", Some(7), "dois")];
        (all[0].size, all[0].kinds, all[2].size, all[2].at) = (Some(2 * GB), vec![4050], Some(10), 5);
        let of = |f: Filter| f.of(&all);
        assert_eq!(of(Filter::default()), [2, 1, 0]);
        assert_eq!(of(Filter { alive: true, order: Order::Name, ..Filter::default() }), [0, 2]);
        assert_eq!(of(Filter { kind: Some(Kind::Game), ..Filter::default() }), [0]);
        assert_eq!(of(Filter { size: 3, ..Filter::default() }), [0]);
        assert_eq!(of(Filter { source: Some("dois".into()), ..Filter::default() }), [2]);
        assert_eq!(of(Filter { order: Order::Smallest, ..Filter::default() }), [2, 0, 1]);
    }

    #[test]
    fn trackers_are_added_once() {
        let m = with_trackers(magnet(HASH, "um & dois"), &["udp://a.example:1/announce".into()]);
        assert_eq!(m, format!("magnet:?xt=urn:btih:{HASH}&dn=um%20%26%20dois&tr=udp%3A%2F%2Fa.example%3A1%2Fannounce"));
        assert_eq!(with_trackers(m.clone(), &["udp://a.example:1/announce".into()]), m);
    }

    #[test]
    fn a_title_cannot_turn_the_text_around() {
        assert_eq!(short_title(" a\n\u{202e}gpj.exe  b "), "a gpj.exe b");
    }
}
