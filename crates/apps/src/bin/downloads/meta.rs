//! What open catalogs know of a release: a film or a series in Wikidata, a book in Open Library, music in MusicBrainz. Only when the user
//! turned it on, and only for the one the user asks about. Answers are kept on this PC, every catalog is asked at most once a second,
//! and each answer names where it came from.

use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant}};

use serde::{Deserialize, Serialize};

use crate::{find::Kind, release::Release};

/// Where the answers are kept.
const CACHE: &str = "metadata-cache.json";
const MOST_KEPT: usize = 500;
const PACE: Duration = Duration::from_millis(1100);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub title: String,
    pub year: Option<u32>,
    pub about: String,
    /// The page of the catalog about it.
    pub page: String,
    /// The catalog and its licence, to be shown with it.
    pub credit: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Catalog {
    Wikidata,
    OpenLibrary,
    MusicBrainz,
}

impl Catalog {
    pub fn of(kind: Kind) -> Self {
        match kind {
            Kind::Book => Self::OpenLibrary,
            Kind::Music => Self::MusicBrainz,
            _ => Self::Wikidata,
        }
    }

    pub fn host(self) -> &'static str {
        match self {
            Self::Wikidata => "https://www.wikidata.org",
            Self::OpenLibrary => "https://openlibrary.org",
            Self::MusicBrainz => "https://musicbrainz.org",
        }
    }

    fn credit(self) -> &'static str {
        match self {
            Self::Wikidata => "Wikidata (CC0)",
            Self::OpenLibrary => "Open Library (Internet Archive)",
            Self::MusicBrainz => "MusicBrainz (CC0)",
        }
    }

    fn address(self, base: &str, words: &str) -> String {
        let q: String = url::form_urlencoded::byte_serialize(words.as_bytes()).collect();
        match self {
            Self::Wikidata => format!("{base}/w/api.php?action=wbsearchentities&format=json&language=en&limit=1&type=item&search={q}"),
            Self::OpenLibrary => format!("{base}/search.json?limit=1&fields=key,title,first_publish_year,author_name&q={q}"),
            Self::MusicBrainz => format!("{base}/ws/2/release-group/?fmt=json&limit=1&query={q}"),
        }
    }

    /// The first answer, read.
    fn read(self, base: &str, body: &serde_json::Value) -> Option<Meta> {
        let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
        let mut meta = match self {
            Self::Wikidata => {
                let one = body["search"].get(0)?;
                Meta { title: s(&one["label"]), about: s(&one["description"]), page: format!("{base}/wiki/{}", s(&one["id"])), ..Meta::default() }
            }
            Self::OpenLibrary => {
                let one = body["docs"].get(0)?;
                let authors: Vec<String> = one["author_name"].as_array().map(|a| a.iter().map(s).collect()).unwrap_or_default();
                Meta { title: s(&one["title"]), year: one["first_publish_year"].as_u64().map(|y| y as u32), about: authors.join(", "), page: format!("{base}{}", s(&one["key"])), ..Meta::default() }
            }
            Self::MusicBrainz => {
                let one = body["release-groups"].get(0)?;
                let artist = one["artist-credit"].get(0).map(|a| s(&a["name"])).unwrap_or_default();
                let year = s(&one["first-release-date"]).get(..4).and_then(|y| y.parse().ok());
                Meta { title: s(&one["title"]), year, about: artist, page: format!("{base}/release-group/{}", s(&one["id"])), ..Meta::default() }
            }
        };
        meta.credit = self.credit().into();
        (!meta.title.is_empty()).then_some(meta)
    }
}

/// The words that are asked: the work, and its year for a film.
pub fn words(title: &str) -> String {
    let r = Release::parse(title);
    match r.year {
        Some(y) if r.season.is_none() => format!("{} {y}", r.title),
        _ => r.title,
    }
}

/// Answers kept on this PC, and when each catalog was asked last.
pub struct Book {
    path: PathBuf,
    kept: Mutex<BTreeMap<String, Option<Meta>>>,
    last: Mutex<BTreeMap<&'static str, Instant>>,
}

impl Book {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join(CACHE);
        let kept = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { path, kept: Mutex::new(kept), last: Mutex::default() }
    }

    /// What `catalog` at `base` says of `title`. Blocks: never on the thread of the window.
    pub fn look(&self, agent: &ureq::Agent, catalog: Catalog, base: &str, title: &str) -> Result<Option<Meta>, String> {
        let words = words(title);
        if words.trim().is_empty() {
            return Ok(None);
        }
        let key = format!("{catalog:?}:{}", words.to_lowercase());
        if let Some(known) = self.kept.lock().map_err(|e| e.to_string())?.get(&key) {
            return Ok(known.clone());
        }
        // Once a second at the most, for each catalog.
        let wait = self.last.lock().map_err(|e| e.to_string())?.get(catalog.host()).map(|at| PACE.saturating_sub(at.elapsed())).unwrap_or_default();
        std::thread::sleep(wait);
        self.last.lock().map_err(|e| e.to_string())?.insert(catalog.host(), Instant::now());
        let mut answer = agent.get(&catalog.address(base, &words)).header("user-agent", "AversumDownloads/1.0 (local app; no account)").call().map_err(|e| e.to_string())?;
        if !(200..300).contains(&answer.status().as_u16()) {
            return Err(format!("HTTP {}", answer.status().as_u16()));
        }
        let bytes = answer.body_mut().with_config().limit(1024 * 1024).read_to_vec().map_err(|e| e.to_string())?;
        let body: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let meta = catalog.read(base, &body);
        let mut kept = self.kept.lock().map_err(|e| e.to_string())?;
        kept.insert(key, meta.clone());
        while kept.len() > MOST_KEPT {
            let first = kept.keys().next().cloned().unwrap_or_default();
            kept.remove(&first);
        }
        if let Ok(text) = serde_json::to_vec(&*kept) {
            let _ = std::fs::write(&self.path, text);
        }
        Ok(meta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpListener};

    #[test]
    fn the_words_asked_are_the_work_and_its_year() {
        assert_eq!(words("The.Big.Film.2019.1080p.BluRay.x264-GRP"), "The Big Film 2019");
        assert_eq!(words("Some.Show.S02E05.720p.WEB-DL-X"), "Some Show");
    }

    #[test]
    fn each_catalog_is_read_and_credited() {
        let wd = serde_json::json!({"search": [{"id": "Q1", "label": "The Big Film", "description": "2019 film"}]});
        let m = Catalog::Wikidata.read("https://w.example", &wd).unwrap();
        assert_eq!((m.title.as_str(), m.about.as_str(), m.page.as_str(), m.credit.as_str()), ("The Big Film", "2019 film", "https://w.example/wiki/Q1", "Wikidata (CC0)"));
        let ol = serde_json::json!({"docs": [{"key": "/works/OL1W", "title": "A Book", "first_publish_year": 1950, "author_name": ["A", "B"]}]});
        let m = Catalog::OpenLibrary.read("https://o.example", &ol).unwrap();
        assert_eq!((m.year, m.about.as_str(), m.page.as_str()), (Some(1950), "A, B", "https://o.example/works/OL1W"));
        let mb = serde_json::json!({"release-groups": [{"id": "x", "title": "An Album", "first-release-date": "1999-01-01", "artist-credit": [{"name": "Band"}]}]});
        assert_eq!(Catalog::MusicBrainz.read("https://m.example", &mb).unwrap().year, Some(1999));
        assert!(Catalog::Wikidata.read("x", &serde_json::json!({"search": []})).is_none());
    }

    #[test]
    fn an_answer_is_asked_once_and_kept() {
        let folder = std::env::temp_dir().join(format!("lioz-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap();
            let body = r#"{"docs":[{"key":"/works/OL9W","title":"Dom Casmurro","first_publish_year":1899}]}"#;
            s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let book = Book::open(&folder);
        let m = book.look(&agent, Catalog::OpenLibrary, &base, "Dom Casmurro (Machado de Assis).epub").unwrap().unwrap();
        assert_eq!((m.title.as_str(), m.year), ("Dom Casmurro", Some(1899)));
        let asked = server.join().unwrap();
        assert!(asked.contains("/search.json?") && asked.to_lowercase().contains("user-agent: aversumdownloads"), "{asked}");
        // The second time nobody is asked: the server is gone, and the answer is the same.
        assert_eq!(Book::open(&folder).look(&agent, Catalog::OpenLibrary, &base, "Dom Casmurro (Machado de Assis).epub").unwrap(), Some(m));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
