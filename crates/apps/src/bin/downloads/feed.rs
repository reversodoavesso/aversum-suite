//! Feeds in the Torznab format: RSS with a few attributes of its own. Programs that search many sites answer in it, as do some sites.

use dredgr_engine::{date::{Clock, Timestamp, UTC, parse_loose}, html::{Document, NodeId}};
use url::Url;

use crate::find::Hit;

/// The address of a search.
pub fn address(base: &str, key: &str, term: &str) -> Option<String> {
    let mut to = Url::parse(base.trim()).ok()?;
    let rest: Vec<(String, String)> = to.query_pairs().filter(|(k, _)| !matches!(&**k, "t" | "q" | "apikey")).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    to.query_pairs_mut().clear().extend_pairs(rest).append_pair("t", "search").append_pair("q", term);
    if !key.is_empty() {
        to.query_pairs_mut().append_pair("apikey", key);
    }
    Some(to.into())
}

fn first<'a>(doc: &'a Document, at: NodeId, name: &'a str) -> Option<String> {
    doc.element_children(at).find(|n| doc.name(*n).eq_ignore_ascii_case(name)).map(|n| doc.text(n).trim().to_owned()).filter(|t| !t.is_empty())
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
    Ok(doc.descendants(root).filter(|n| doc.name(*n) == "item").filter_map(|item| {
        let own = |name: &str| doc.element_children(item).filter(|n| doc.name(*n).ends_with(":attr")).filter(|n| doc.attr(*n, "name").is_some_and(|k| k.eq_ignore_ascii_case(name)))
            .filter_map(|n| doc.attr(n, "value").map(str::to_owned)).collect::<Vec<_>>();
        let one = |name: &str| own(name).into_iter().next();
        let number = |name: &str| one(name).and_then(|v| v.parse::<u64>().ok());
        let inside = doc.element_children(item).find(|n| doc.name(*n) == "enclosure");
        let kind = inside.and_then(|n| doc.attr(n, "type")).unwrap_or_default();
        // Of another network, that this program does not speak.
        if kind.contains("nzb") {
            return None;
        }
        let place = inside.and_then(|n| doc.attr(n, "url")).map(str::to_owned).or_else(|| first(&doc, item, "link"));
        let (magnet, link) = match place {
            Some(p) if p.starts_with("magnet:") => (Some(p), None),
            p => (one("magneturl").filter(|m| m.starts_with("magnet:")), p),
        };
        let seeds = number("seeders");
        Some(Hit {
            title: first(&doc, item, "title")?,
            size: number("size").or_else(|| first(&doc, item, "size")?.parse().ok()).or_else(|| doc.attr(inside?, "length")?.parse().ok()).filter(|s| *s > 0),
            seeds,
            peers: number("peers").map(|p| p.saturating_sub(seeds.unwrap_or(0))),
            at: first(&doc, item, "pubDate").and_then(|d| parse_loose(&d, &clock).ok()).map_or(0, |t| t.0),
            kinds: own("category").iter().filter_map(|c| c.parse().ok()).collect(),
            hash: one("infohash"), magnet, link, page: first(&doc, item, "comments"),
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
}
