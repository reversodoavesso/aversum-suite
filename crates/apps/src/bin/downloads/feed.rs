//! Feeds: Torznab, which is RSS with a few attributes of its own and what programs that search many sites answer in, and the plain RSS
//! and Atom feeds of torrents that sites and projects publish.

use dredgr_engine::{date::{Clock, Timestamp, UTC, parse_loose}, html::{Document, NodeId}};
use url::Url;

use crate::find::Hit;

/// A page of a search, and the categories asked for. Empty is every category.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub cats: Vec<u32>,
    pub offset: u32,
    /// 0 leaves it to the feed.
    pub limit: u32,
}

/// The address of a search, with no page or category.
#[cfg(test)]
pub fn address(base: &str, key: &str, term: &str) -> Option<String> {
    address_of(base, key, term, &Page::default())
}

fn with_key(mut to: Url, key: &str) -> Url {
    if !key.is_empty() {
        to.query_pairs_mut().append_pair("apikey", key);
    }
    to
}

fn bare(base: &str) -> Option<(Url, Vec<(String, String)>)> {
    let to = Url::parse(base.trim()).ok()?;
    let rest = to.query_pairs().filter(|(k, _)| !matches!(&**k, "t" | "q" | "apikey" | "cat" | "offset" | "limit")).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    Some((to, rest))
}

/// The address of one page of a search.
pub fn address_of(base: &str, key: &str, term: &str, page: &Page) -> Option<String> {
    let (mut to, rest) = bare(base)?;
    to.query_pairs_mut().clear().extend_pairs(rest).append_pair("t", "search").append_pair("q", term);
    if !page.cats.is_empty() {
        to.query_pairs_mut().append_pair("cat", &page.cats.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    }
    if page.offset > 0 {
        to.query_pairs_mut().append_pair("offset", &page.offset.to_string());
    }
    if page.limit > 0 {
        to.query_pairs_mut().append_pair("limit", &page.limit.to_string());
    }
    Some(with_key(to, key).into())
}

/// The address that asks a Torznab feed what it can do.
pub fn caps_address(base: &str, key: &str) -> Option<String> {
    let (mut to, rest) = bare(base)?;
    to.query_pairs_mut().clear().extend_pairs(rest).append_pair("t", "caps");
    Some(with_key(to, key).into())
}

/// What a Torznab feed says it can do.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Caps {
    /// The most results of one page, and how many it gives when nobody says.
    pub max: u32,
    pub default: u32,
    /// Which searches it takes: search, tv-search, movie-search, music-search, book-search.
    pub searches: Vec<String>,
    /// Its categories: number and name, the sub categories too.
    pub categories: Vec<(u32, String)>,
}

/// Reads the answer to `t=caps`. `Err` as in [`read`].
pub fn caps(text: &str) -> Result<Caps, Option<String>> {
    let doc = Document::parse_xml_qualified(text).map_err(|_| None)?;
    let root = doc.root_element().ok_or(None)?;
    if doc.name(root) == "error" {
        return Err(Some(doc.attr(root, "description").unwrap_or_default().chars().take(200).collect()));
    }
    if doc.name(root) != "caps" {
        return Err(None);
    }
    let mut caps = Caps::default();
    for n in doc.descendants(root) {
        match doc.name(n) {
            "limits" => {
                caps.max = doc.attr(n, "max").and_then(|v| v.parse().ok()).unwrap_or(0);
                caps.default = doc.attr(n, "default").and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "category" | "subcat" => {
                if let (Some(id), Some(name)) = (doc.attr(n, "id").and_then(|v| v.parse().ok()), doc.attr(n, "name")) {
                    caps.categories.push((id, name.to_owned()));
                }
            }
            "searching" => {
                for s in doc.element_children(n).filter(|s| doc.attr(*s, "available").is_some_and(|a| a.eq_ignore_ascii_case("yes"))) {
                    caps.searches.push(doc.name(s).to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(caps)
}

/// The name without its namespace: `torznab:attr` is `attr`.
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn first(doc: &Document, at: NodeId, name: &str) -> Option<String> {
    doc.element_children(at).find(|n| local(doc.name(*n)).eq_ignore_ascii_case(name)).map(|n| doc.text(n).trim().to_owned()).filter(|t| !t.is_empty())
}

/// What the answer holds. `Err` has what the feed says is wrong, or nothing when it is no feed.
pub fn read(text: &str, now: i64) -> Result<Vec<Hit>, Option<String>> {
    let doc = Document::parse_xml_qualified(text).map_err(|_| None)?;
    let root = doc.root_element().ok_or(None)?;
    if doc.name(root) == "error" {
        return Err(Some(doc.attr(root, "description").unwrap_or_default().chars().take(200).collect()));
    }
    if !matches!(doc.name(root), "rss" | "feed" | "rdf:RDF") {
        return Err(None);
    }
    let clock = Clock { now: Timestamp(now), zone: &UTC };
    let when = |item: NodeId| ["pubDate", "published", "updated", "date"].iter().find_map(|k| first(&doc, item, k)).and_then(|d| parse_loose(&d, &clock).ok()).map_or(0, |t| t.0);
    Ok(doc.descendants(root).filter(|n| matches!(local(doc.name(*n)), "item" | "entry")).filter_map(|item| {
        let own = |name: &str| doc.element_children(item).filter(|n| local(doc.name(*n)) == "attr").filter(|n| doc.attr(*n, "name").is_some_and(|k| k.eq_ignore_ascii_case(name)))
            .filter_map(|n| doc.attr(n, "value").map(str::to_owned)).collect::<Vec<_>>();
        let one = |name: &str| own(name).into_iter().next().or_else(|| first(&doc, item, name));
        let number = |name: &str| one(name).and_then(|v| v.trim().parse::<u64>().ok());
        // RSS has an enclosure; Atom a link with rel="enclosure" or of the type of torrents.
        let links: Vec<NodeId> = doc.element_children(item).filter(|n| local(doc.name(*n)) == "link" && doc.attr(*n, "href").is_some()).collect();
        let atom = links.iter().copied().find(|n| doc.attr(*n, "rel") == Some("enclosure") || doc.attr(*n, "type").is_some_and(|t| t.contains("bittorrent")));
        let inside = doc.element_children(item).find(|n| doc.name(*n) == "enclosure").or(atom);
        let kind = inside.and_then(|n| doc.attr(n, "type")).unwrap_or_default();
        // Of another network, that this program does not speak.
        if kind.contains("nzb") {
            return None;
        }
        let place = inside.and_then(|n| doc.attr(n, "url").or_else(|| doc.attr(n, "href"))).map(str::to_owned)
            .or_else(|| first(&doc, item, "link"))
            .or_else(|| links.first().and_then(|n| doc.attr(*n, "href")).map(str::to_owned));
        let (magnet, link) = match place {
            Some(p) if p.starts_with("magnet:") => (Some(p), None),
            p => (one("magneturl").or_else(|| one("magnetURI")).filter(|m| m.starts_with("magnet:")), p),
        };
        let seeds = number("seeders").or_else(|| number("seeds"));
        let page = first(&doc, item, "comments").or_else(|| links.iter().find(|n| doc.attr(**n, "rel") == Some("alternate")).and_then(|n| doc.attr(*n, "href")).map(str::to_owned));
        Some(Hit {
            title: first(&doc, item, "title")?,
            size: number("size").or_else(|| number("contentLength")).or_else(|| doc.attr(inside?, "length")?.parse().ok()).filter(|s| *s > 0),
            seeds,
            peers: number("peers").map(|p| p.saturating_sub(seeds.unwrap_or(0))),
            at: when(item),
            kinds: own("category").iter().filter_map(|c| c.parse().ok()).collect(),
            hash: one("infohash"), magnet, link, page,
            ..Hit::default()
        })
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_keeps_what_it_had() {
        assert_eq!(address("http://localhost:9696/1/api?x=1&t=caps", "k&", "a b").unwrap(), "http://localhost:9696/1/api?x=1&t=search&q=a+b&apikey=k%26");
        assert_eq!(address("https://a.example/api", "", "a").unwrap(), "https://a.example/api?t=search&q=a");
        assert!(address("nada", "", "a").is_none());
    }

    #[test]
    fn a_page_of_a_search_asks_for_its_categories() {
        let page = Page { cats: vec![2000, 5000], offset: 100, limit: 100 };
        assert_eq!(address_of("https://a.example/api?cat=1&offset=9", "k", "x", &page).unwrap(), "https://a.example/api?t=search&q=x&cat=2000%2C5000&offset=100&limit=100&apikey=k");
        assert_eq!(caps_address("https://a.example/api?t=search&q=x", "").unwrap(), "https://a.example/api?t=caps");
    }

    #[test]
    fn what_a_feed_can_do_is_read() {
        let text = r#"<?xml version="1.0" encoding="UTF-8"?><caps><server title="x"/><limits max="100" default="50"/>
            <searching><search available="yes" supportedParams="q"/><tv-search available="no"/><movie-search available="yes" supportedParams="q,imdbid"/></searching>
            <categories><category id="2000" name="Movies"><subcat id="2040" name="Movies/HD"/></category><category id="5000" name="TV"/></categories></caps>"#;
        let caps = caps(text).unwrap();
        assert_eq!((caps.max, caps.default), (100, 50));
        assert_eq!(caps.searches, ["search", "movie-search"]);
        assert_eq!(caps.categories, [(2000, "Movies".into()), (2040, "Movies/HD".into()), (5000, "TV".into())]);
        assert_eq!(super::caps(r#"<error code="100" description="Invalid API Key"/>"#), Err(Some("Invalid API Key".into())));
        assert_eq!(super::caps("<rss/>"), Err(None));
    }

    #[test]
    fn a_feed_is_read() {
        let text = r#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>x</title>
            <item><title>Um &amp; dois</title><link>https://a.example/1.torrent</link><pubDate>Tue, 03 Jun 2025 10:00:00 +0000</pubDate><comments>https://a.example/1</comments>
              <enclosure url="https://a.example/1.torrent" length="0" type="application/x-bittorrent"/>
              <torznab:attr name="category" value="2000"/><torznab:attr name="category" value="100001"/><torznab:attr name="size" value="1024"/>
              <torznab:attr name="seeders" value="5"/><torznab:attr name="peers" value="8"/><torznab:attr name="infohash" value="ABC"/></item>
            <item><title>nzb</title><enclosure url="https://a.example/2" type="application/x-nzb"/></item>
            <item><title>m</title><link>magnet:?xt=urn:btih:00</link></item></channel></rss>"#;
        let hits = read(text, 0).unwrap();
        assert_eq!(hits.len(), 2);
        let h = &hits[0];
        assert_eq!((h.title.as_str(), h.size, h.seeds, h.peers, h.at, h.hash.as_deref()), ("Um & dois", Some(1024), Some(5), Some(3), 1_748_944_800, Some("ABC")));
        assert_eq!((h.kinds.as_slice(), h.link.as_deref(), h.page.as_deref()), (&[2000, 100_001][..], Some("https://a.example/1.torrent"), Some("https://a.example/1")));
        assert_eq!((hits[1].magnet.as_deref(), hits[1].link.as_deref()), (Some("magnet:?xt=urn:btih:00"), None));
        assert_eq!(read(r#"<error code="100" description="Invalid API Key"/>"#, 0), Err(Some("Invalid API Key".into())));
        assert_eq!(read("<html><body>oi</body></html>", 0), Err(None));
    }

    #[test]
    fn plain_rss_and_atom_feeds_of_torrents_are_read() {
        // As sites publish torrents: the torrent namespace of ezRSS.
        let rss = r#"<rss version="2.0" xmlns:torrent="http://xmlns.ezrss.it/0.1/"><channel><item><title>Distro 24.04</title>
            <link>https://b.example/distro.torrent</link><pubDate>Tue, 03 Jun 2025 10:00:00 +0000</pubDate>
            <torrent:contentLength>4000</torrent:contentLength><torrent:infoHash>89af5ea5f72865186e15e36ab5e717abce4310cc</torrent:infoHash>
            <torrent:magnetURI>magnet:?xt=urn:btih:89af5ea5f72865186e15e36ab5e717abce4310cc</torrent:magnetURI><torrent:seeds>12</torrent:seeds></item></channel></rss>"#;
        let h = &read(rss, 0).unwrap()[0];
        assert_eq!((h.size, h.seeds, h.hash.as_deref(), h.link.as_deref()), (Some(4000), Some(12), Some("89af5ea5f72865186e15e36ab5e717abce4310cc"), Some("https://b.example/distro.torrent")));
        assert!(h.magnet.as_deref().is_some_and(|m| m.starts_with("magnet:?xt=urn:btih:89af")));

        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Data</title><entry><title>Dataset A</title><updated>2025-06-03T10:00:00Z</updated>
            <link rel="alternate" href="https://c.example/a"/><link rel="enclosure" type="application/x-bittorrent" length="777" href="https://c.example/a.torrent"/></entry></feed>"#;
        let h = &read(atom, 0).unwrap()[0];
        assert_eq!((h.title.as_str(), h.size, h.link.as_deref(), h.page.as_deref(), h.at), ("Dataset A", Some(777), Some("https://c.example/a.torrent"), Some("https://c.example/a"), 1_748_944_800));
    }
}
