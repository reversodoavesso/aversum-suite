//! A Metalink (RFC 5854, `.meta4`, and the older `.metalink`): the addresses of one file in several places, with its size and hash.
//! The first file of it is taken; its other addresses are the mirrors that a download moves to when one fails.

use dredgr_engine::html::{Document, NodeId};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub name: String,
    pub size: u64,
    /// As `sha256:hex` or `sha512:hex`, or empty.
    pub sum: String,
    /// Best first.
    pub urls: Vec<String>,
}

/// Whether an address or a path names a Metalink.
pub fn is(text: &str) -> bool {
    let path = url::Url::parse(text).map(|u| u.path().to_owned()).unwrap_or_else(|_| text.to_owned()).to_ascii_lowercase();
    path.ends_with(".meta4") || path.ends_with(".metalink")
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// The first file that has an address of the web. None when it is no Metalink.
pub fn read(text: &str) -> Option<File> {
    let doc = Document::parse_xml_qualified(text).ok()?;
    let root = doc.root_element()?;
    if local(doc.name(root)) != "metalink" {
        return None;
    }
    let doc = &doc;
    let named = |at: NodeId, name: &'static str| doc.descendants(at).filter(move |n| local(doc.name(*n)) == name).collect::<Vec<_>>().into_iter();
    named(root, "file").find_map(|file| {
        let size = named(file, "size").next().and_then(|n| doc.text(n).trim().parse().ok()).unwrap_or(0);
        // The strongest hash that is said, of those that can be checked here.
        let sum = ["sha-512", "sha512", "sha-256", "sha256"].iter().find_map(|kind| {
            named(file, "hash").find(|n| doc.attr(*n, "type").is_some_and(|t| t.eq_ignore_ascii_case(kind))).map(|n| (kind.replace('-', ""), doc.text(n).trim().to_ascii_lowercase()))
        });
        let sum = sum.map(|(k, h)| format!("{k}:{h}")).filter(|s| crate::link::sum_said(s).is_some()).unwrap_or_default();
        // Version 4 says priority, the lower first; version 3 preference, the higher first.
        let mut urls: Vec<(i64, String)> = named(file, "url").filter_map(|n| {
            let address = doc.text(n).trim().to_owned();
            let web = address.starts_with("https://") || address.starts_with("http://");
            let rank = doc.attr(n, "priority").and_then(|p| p.parse().ok()).or_else(|| doc.attr(n, "preference").and_then(|p| p.parse::<i64>().ok()).map(|p| -p)).unwrap_or(999_999);
            web.then_some((rank, address))
        }).collect();
        urls.sort_by_key(|u| u.0);
        let urls: Vec<String> = urls.into_iter().map(|u| u.1).collect();
        (!urls.is_empty()).then(|| File { name: crate::link::safe_name(doc.attr(file, "name").unwrap_or_default()), size, sum, urls })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_metalink_gives_mirrors_and_a_hash() {
        let four = r#"<?xml version="1.0" encoding="UTF-8"?>
<metalink xmlns="urn:ietf:params:xml:ns:metalink">
  <file name="../imagem.iso">
    <size>14471447</size>
    <hash type="sha-256">F0AD929CD259957E160EA442EB80986B5F01A3A7F5B2C6A4D3E5F7A8B9C0D1E2</hash>
    <url priority="2">https://b.example/imagem.iso</url>
    <url priority="1">https://a.example/imagem.iso</url>
    <url priority="3">ftp://c.example/imagem.iso</url>
    <metaurl mediatype="torrent">https://a.example/imagem.torrent</metaurl>
  </file>
</metalink>"#;
        let file = read(four).unwrap();
        assert_eq!(file.name, "imagem.iso");
        assert_eq!(file.size, 14_471_447);
        assert_eq!(file.sum, "sha256:f0ad929cd259957e160ea442eb80986b5f01a3a7f5b2c6a4d3e5f7a8b9c0d1e2");
        assert_eq!(file.urls, ["https://a.example/imagem.iso", "https://b.example/imagem.iso"]);

        let three = r#"<metalink version="3.0" xmlns="http://www.metalinker.org/"><files><file name="a.zip"><verification>
<hash type="md5">00</hash></verification><resources><url type="http" preference="10">http://x.example/a.zip</url>
<url type="http" preference="90">http://y.example/a.zip</url></resources></file></files></metalink>"#;
        let file = read(three).unwrap();
        assert_eq!((file.sum.as_str(), file.urls[0].as_str()), ("", "http://y.example/a.zip"));
        assert!(read("<rss/>").is_none() && read("nada").is_none());
        assert!(is("https://a.example/x.meta4?y=1") && is(r"C:\a\b.METALINK") && !is("https://a.example/x.iso"));
    }
}
