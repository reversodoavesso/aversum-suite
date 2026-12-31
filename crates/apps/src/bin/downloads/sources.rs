//! Where the search looks: definitions of sites, which the user brings, and feeds of other programs.

use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, sync::Arc};

use base64::{Engine as _, prelude::BASE64_STANDARD as B64};
use dredgr_engine::{definition::{Definition, Privacy, Setting, current_link}, search::CompiledDefinition};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroizing;

use crate::find::{Ask, How, Sessions};

/// The one that comes with the program.
const OURS: &str = include_str!("archive.yml");
/// A definition is a few KB of text.
const LONGEST: u64 = 1024 * 1024;
/// What a test looks for.
pub const TERM: &str = "linux";

/// Names and what they hold, written down so that only this account of the user reads them. Where the system has no way to do that they
/// are not written at all, and last until the program ends.
#[derive(Clone, Default, PartialEq)]
pub struct Secrets(pub BTreeMap<String, Zeroizing<String>>);

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Serialize for Secrets {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let sealed: BTreeMap<_, _> = self.0.iter().filter_map(|(k, v)| match system::seal::protect(v.as_bytes()) {
            Ok(s) => Some((k, B64.encode(s))),
            Err(e) => {
                eprintln!("{k} was not kept: {e:#}");
                None
            }
        }).collect();
        sealed.serialize(to)
    }
}

impl<'de> Deserialize<'de> for Secrets {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let sealed = BTreeMap::<String, String>::deserialize(from)?;
        Ok(Self(sealed.into_iter().filter_map(|(k, v)| {
            let open = system::seal::unprotect(&B64.decode(v).ok()?).ok()?;
            Some((k, Zeroizing::new(std::str::from_utf8(&open).ok()?.to_owned())))
        }).collect()))
    }
}

/// What the user chose for one source.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub id: String,
    /// Only a feed has a name here: that of a site is in its definition.
    pub name: String,
    pub feed: bool,
    /// Feed format: empty / `"torznab"` for Torznab API, `"rss"` for generic RSS/Atom feed.
    pub feed_kind: String,
    pub off: bool,
    /// Empty is whichever address of the definition answers.
    pub address: String,
    pub values: BTreeMap<String, String>,
    pub secrets: Secrets,
    /// The sites the user typed the login for. Another definition with the same id does not get it.
    pub hosts: Vec<String>,
    /// How the last test went.
    pub checked: Option<Checked>,
    /// What a Torznab feed said it can do, when it was tested.
    pub caps: Option<crate::feed::Caps>,
}

/// The last test of a source.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checked {
    /// Milliseconds since 1970.
    pub at: i64,
    /// How many it found, or why it did not answer.
    pub found: Option<usize>,
    pub fault: String,
}

fn site_of(address: &str) -> Option<String> {
    url::Url::parse(address).ok()?.host_str().map(|h| h.trim_start_matches("www.").to_lowercase())
}

impl Source {
    /// Everything the user typed there: a site may call the name and the password whatever it wants.
    pub fn account(&self, rows: &[Row]) -> Vec<String> {
        let typed = rows.iter().filter(|r| matches!(r.asks, Asks::Text)).filter_map(|r| self.values.get(&r.name).filter(|v| !v.is_empty() && **v != r.default));
        self.secrets.0.values().map(|s| s.to_string()).filter(|s| !s.is_empty()).chain(typed.cloned()).collect()
    }

    /// The addresses to try, in order. With an account, only those of the first site: the user chooses another one by hand.
    pub fn bases(&self, def: &Definition) -> Vec<String> {
        if !self.address.is_empty() {
            return vec![self.address.clone()];
        }
        let first = def.links.first().and_then(|l| site_of(l)).filter(|_| !self.account(&rows(def)).is_empty());
        def.links.iter().filter(|l| first.is_none() || site_of(l) == first).cloned().collect()
    }

    /// The sites it leads to.
    pub fn sites(&self, def: &Definition) -> Vec<String> {
        let mut all: Vec<String> = self.bases(def).iter().filter_map(|l| site_of(l)).collect();
        all.sort();
        all.dedup();
        all
    }

    /// Without the login, when it was typed for another site.
    fn careful(mut self, def: &Definition) -> Self {
        if !self.account(&rows(def)).is_empty() && !self.sites(def).iter().all(|s| self.hosts.contains(s)) {
            (self.secrets, self.values, self.off) = (Secrets::default(), BTreeMap::new(), true);
        }
        self
    }
}

/// When to attach the user's saved public trackers to public magnets and torrents.
/// Private torrents never receive extra trackers regardless of this policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrackerPolicy {
    /// Attach public trackers to every public magnet/torrent (matches original behavior).
    #[default]
    Always,
    /// Attach public trackers only when a public magnet/torrent carries none of its own.
    WhenMissing,
    /// Do not attach extra trackers automatically.
    Never,
}

impl TrackerPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::WhenMissing => "when-missing",
            Self::Never => "never",
        }
    }
}

/// Twenty classic public trackers used by default for users who have not customized their list.
pub const DEFAULT_TRACKERS: [&str; 20] = [
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://exodus.desync.com:6969/announce",
    "udp://open.demonii.com:1337/announce",
    "udp://tracker.openbittorrent.com:6969/announce",
    "udp://tracker.dler.org:6969/announce",
    "udp://explodie.org:6969/announce",
    "udp://tracker.tiny-vps.com:6969/announce",
    "udp://tracker.moeking.me:6969/announce",
    "udp://opentracker.io:6969/announce",
    "udp://tracker.bittor.pw:1337/announce",
    "udp://tracker.cyberia.is:6969/announce",
    "udp://retracker01-msk-virt.corbina.net:80/announce",
    "udp://tracker1.bt.moack.co.kr:80/announce",
    "udp://tracker.theoks.net:6969/announce",
    "udp://movies.zsw.ca:6969/announce",
    "udp://tracker.filemail.com:6969/announce",
    "https://tracker.tamersunion.org:443/announce",
    "http://tracker.opentrackr.org:1337/announce",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub sources: Vec<Source>,
    pub trackers: Vec<String>,
    pub tracker_policy: TrackerPolicy,
}

impl Default for Kept {
    /// Trackers that anybody may use.
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            trackers: DEFAULT_TRACKERS.map(String::from).to_vec(),
            tracker_policy: TrackerPolicy::default(),
        }
    }
}

/// A feed of the catalog: sources of what may be shared freely, that we looked at and that the user may turn on. None is asked until then.
#[derive(Clone, Copy, Debug)]
pub struct Listed {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub about: &'static str,
}


pub const CATALOG: [Listed; 3] = [
    Listed { id: "catalog-academic-cs", name: "Academic Torrents: Computer Science", url: "https://academictorrents.com/collection/computer-science.xml", about: m!("Conjuntos de dados e artigos de pesquisa em computação, compartilhados por universidades.") },
    Listed { id: "catalog-academic-mvl", name: "Academic Torrents: MVL Datasets", url: "https://academictorrents.com/collection/mvl-datasets.xml", about: m!("Conjuntos de dados de visão computacional para pesquisa.") },
    Listed { id: "catalog-academic-misc", name: "Academic Torrents: Misc", url: "https://academictorrents.com/collection/misc.xml", about: m!("Outros materiais acadêmicos de livre distribuição.") },
];

/// Whether a source comes with the program, and is not one the user added.
pub fn verified(id: &str) -> bool {
    is_ours(id) || CATALOG.iter().any(|c| c.id == id)
}

/// The source of a feed of the catalog, on.
pub fn listed(c: &Listed) -> Source {
    Source { id: c.id.into(), name: c.name.into(), feed: true, feed_kind: "rss".into(), address: c.url.into(), ..Source::default() }
}

/// Redacts credentials or secret query parameters from a URL before exposing it in UI, MCP, or logs.
pub fn redact_url(raw: &str) -> String {
    suite::door::redact_text(raw)
}

/// Reads the lines of the user. `Err` has the first that is no tracker.
pub fn trackers(text: &str) -> Result<Vec<String>, String> {
    let mut good: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !url::Url::parse(line).is_ok_and(|u| matches!(u.scheme(), "udp" | "http" | "https") && u.host().is_some()) {
            return Err(line.to_owned());
        }
        if !good.iter().any(|g| g == line) {
            good.push(line.to_owned());
        }
    }
    Ok(good)
}

pub fn folder() -> PathBuf {
    apps::data_dir().join("definitions")
}

/// The id becomes the name of a file.
fn good_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !id.starts_with("feed-")
}

pub(crate) fn compiled(text: &str) -> Result<CompiledDefinition, String> {
    let def = CompiledDefinition::compile(text.trim_start_matches('\u{feff}')).map_err(|e| e.first().map(|d| {
        // Which key, or "required key is missing" leaves the writer guessing.
        let what = if d.path.is_empty() { d.message.clone() } else { format!("{}: {}", d.path, d.message) };
        tf!("linha {}: {}", d.line, what)
    }).unwrap_or_default())?;
    if !good_id(&def.definition.id) {
        return Err(t!("falta um nome válido em \"id\"").into());
    }
    if def.definition.links.is_empty() {
        return Err(t!("falta o endereço do site").into());
    }
    match def.unsupported() {
        Some(what) => Err(tf!("usa algo que este app não sabe fazer: {what}")),
        None => Ok(def),
    }
}

/// Every definition that is here, ours first and the others by name. Blocks.
pub fn load() -> Vec<Arc<CompiledDefinition>> {
    let ours = compiled(OURS).inspect_err(|e| eprintln!("our own source: {e}")).ok();
    let own = ours.as_ref().map(|d| d.definition.id.clone());
    let mut all: Vec<_> = fs::read_dir(folder()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_definition(p)).filter_map(|p| {
        read(&p).inspect_err(|e| eprintln!("{}: {e}", p.display())).ok().map(|(_, d)| d)
    }).filter(|d| Some(&d.definition.id) != own.as_ref()).collect();
    all.sort_by_key(|d| d.definition.name.to_lowercase());
    all.dedup_by(|a, b| a.definition.id == b.definition.id);
    ours.into_iter().chain(all).map(Arc::new).collect()
}

pub fn is_definition(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("yml") || e.eq_ignore_ascii_case("yaml"))
}

fn read(path: &Path) -> Result<(String, CompiledDefinition), String> {
    if fs::metadata(path).is_ok_and(|m| m.len() > LONGEST) {
        return Err(t!("o arquivo é grande demais").into());
    }
    let text = fs::read_to_string(path).map_err(|_| t!("o arquivo não pôde ser lido").to_owned())?;
    let def = compiled(&text)?;
    Ok((text, def))
}

/// Validates and installs a Cardigann YAML definition from inline text.
pub fn import_yaml(text: &str) -> Result<(String, String, &'static str), String> {
    if text.len() as u64 > LONGEST {
        return Err("definition exceeds 1 MB limit".into());
    }
    let def = compiled(text)?;
    let id = def.definition.id.clone();
    if is_ours(&id) {
        return Err(format!("cannot overwrite built-in source {id}"));
    }
    let name = def.definition.name.clone();
    let privacy = match def.definition.privacy {
        Some(Privacy::Private) => "private",
        Some(Privacy::SemiPrivate) => "semi-private",
        _ => "public",
    };
    let to = folder().join(format!("{id}.yml"));
    apps::write_whole(&to, text).map_err(|e| e.to_string())?;
    Ok((id, name, privacy))
}

/// Validates and installs a single local `.yml`/`.yaml` definition file.
pub fn import_one_path(path: &Path) -> Result<(String, String, &'static str), String> {
    if !is_definition(path) {
        return Err("definition file must end in .yml or .yaml".into());
    }
    let (text, def) = read(path)?;
    let id = def.definition.id.clone();
    if is_ours(&id) {
        return Err(format!("cannot overwrite built-in source {id}"));
    }
    let name = def.definition.name.clone();
    let privacy = match def.definition.privacy {
        Some(Privacy::Private) => "private",
        Some(Privacy::SemiPrivate) => "semi-private",
        _ => "public",
    };
    let to = folder().join(format!("{id}.yml"));
    apps::write_whole(&to, &text).map_err(|e| e.to_string())?;
    Ok((id, name, privacy))
}

/// Copies definitions into the suite's folder: how many came, and why the others did not. A folder stands for the definitions in it. Blocks.
pub fn import(paths: &[PathBuf]) -> (usize, Vec<String>) {
    let (mut came, mut not) = (0, Vec::new());
    let files = paths.iter().flat_map(|p| if p.is_dir() { fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_definition(p)).collect() } else { vec![p.clone()] });
    for file in files {
        let done = read(&file).and_then(|(text, def)| {
            let to = folder().join(format!("{}.yml", def.definition.id));
            apps::write_whole(&to, &text).map_err(|e| e.to_string())
        });
        match done {
            Ok(()) => came += 1,
            Err(why) => not.push(format!("{}: {why}", file.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    (came, not)
}

/// Takes a definition away. Ours stays, and can be turned off.
pub fn forget(id: &str) -> Result<(), String> {
    if !good_id(id) {
        return Ok(());
    }
    ["yml", "yaml"].iter().map(|e| folder().join(format!("{id}.{e}"))).filter(|p| p.is_file()).try_for_each(|p| fs::remove_file(p).map_err(|e| e.to_string()))
}

pub fn is_ours(id: &str) -> bool {
    id == "internet-archive"
}

/// How a setting of a site is asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Asks {
    Text,
    Secret,
    Switch,
    /// Values with their names.
    One(Vec<(String, String)>),
    Many(Vec<(String, String)>),
    /// Only something to read.
    Told(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub label: String,
    pub asks: Asks,
    pub default: String,
}

/// Text of a definition may have marks of a page in it.
fn bare(html: &str) -> String {
    let doc = dredgr_engine::html::Document::parse(html);
    let text = doc.root_element().map(|r| doc.text(r)).unwrap_or_default();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_secret(s: &Setting) -> bool {
    let name = s.name.to_ascii_lowercase();
    s.kind == "password" || (s.kind == "text" && ["pass", "cookie", "key", "token", "secret", "2fa", "pin"].iter().any(|w| name.contains(w)))
}

fn label(name: &str, said: Option<&str>) -> String {
    match name {
        "username" => t!("Nome de usuário").into(),
        "password" => t!("Senha").into(),
        "apikey" => t!("Chave de acesso").into(),
        _ => said.map(bare).filter(|s| !s.is_empty()).unwrap_or_else(|| name.to_owned()),
    }
}

/// What a site lets the user choose.
pub fn rows(def: &Definition) -> Vec<Row> {
    let Some(settings) = &def.settings else {
        if def.login.is_none() {
            return Vec::new();
        }
        return [("username", Asks::Text), ("password", Asks::Secret)].map(|(n, asks)| Row { name: n.into(), label: label(n, None), asks, default: String::new() }).to_vec();
    };
    // About servers that get past the check for robots, which this program does not do.
    settings.iter().filter(|s| !s.kind.contains("flaresolverr") && !s.kind.contains("category")).map(|s| {
        let default = s.default.clone().unwrap_or_default();
        let asks = match s.kind.as_str() {
            _ if is_secret(s) => Asks::Secret,
            "checkbox" => Asks::Switch,
            "select" => Asks::One(s.options.clone()),
            "multi-select" => Asks::Many(s.options.clone()),
            kind if kind.starts_with("info") => Asks::Told(bare(&default)),
            _ => Asks::Text,
        };
        Row { name: s.name.clone(), label: label(&s.name, s.label.as_deref()), default: if let Asks::Many(_) = asks { s.defaults.join(",") } else { default }, asks }
    }).filter(|r| !matches!(&r.asks, Asks::Told(t) if t.is_empty())).collect()
}

/// Whether the site wants an account and has not been told which.
pub fn lacks_login(def: &Definition, source: &Source) -> bool {
    def.privacy == Some(Privacy::Private) && rows(def).iter().any(|r| match r.asks {
        Asks::Secret => source.secrets.0.get(&r.name).is_none_or(|s| s.is_empty()) && !r.name.contains("2fa") && !r.name.contains("pin"),
        Asks::Text => r.name == "username" && source.values.get(&r.name).is_none_or(|s| s.is_empty()),
        _ => false,
    })
}

/// Everything that can be asked, with what the user chose: sites first, then feeds. A new site is on when anybody may use it.
pub fn all(defs: &[Arc<CompiledDefinition>], kept: &Kept, sessions: &Sessions) -> Vec<Ask> {
    let sites = defs.iter().map(|d| {
        let def = &d.definition;
        let mut source = kept.sources.iter().find(|s| !s.feed && s.id == def.id).cloned().unwrap_or_else(|| Source { id: def.id.clone(), off: def.privacy == Some(Privacy::Private), ..Source::default() });
        // An address that the site gave up leads to its new one.
        if !source.address.is_empty() {
            source.address = current_link(&source.address, &def.links, &def.legacy_links).to_owned();
        }
        Ask { source: source.careful(def), how: How::Site(d.clone()), name: def.name.clone(), sessions: sessions.clone(), cats: Vec::new() }
    });
    let feeds = kept.sources.iter().filter(|s| s.feed).map(|s| Ask { source: s.clone(), how: How::Feed, name: s.name.clone(), sessions: sessions.clone(), cats: Vec::new() });
    sites.chain(feeds).collect()
}

impl Ask {
    pub fn lacks_login(&self) -> bool {
        matches!(&self.how, How::Site(d) if lacks_login(&d.definition, &self.source))
    }

    pub fn rows(&self) -> Vec<Row> {
        match &self.how {
            How::Site(d) => rows(&d.definition),
            How::Feed => vec![Row { name: "apikey".into(), label: label("apikey", None), asks: Asks::Secret, default: String::new() }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = r#"
id: exemplo
name: Exemplo
description: "x"
language: pt-BR
type: private
encoding: UTF-8
legacylinks:
  - https://velho.example/
links:
  - https://a.example/
caps:
  categorymappings:
    - {id: 1, cat: Movies, desc: "Movies"}
  modes:
    search: [q]
settings:
  - {name: username, type: text, label: Username}
  - {name: cookie, type: text, label: Cookie}
  - {name: freeleech, type: checkbox, label: "<b>Free</b> only", default: false}
  - name: sort
    type: select
    label: Sort
    default: a
    options: {a: A, b: B}
  - {name: tip, type: info, label: Tip, default: "Go to <a href=\"x\">the page</a>."}
  - {name: robots, type: info_flaresolverr}
search:
  paths:
    - path: x
  rows:
    selector: tr
  fields:
    title: {selector: a}
    download: {selector: a, attribute: href}
    size: {text: 1}
    date: {text: now}
    seeders: {text: 1}
    leechers: {text: 1}
    category: {text: 1}
"#;

    #[test]
    fn our_own_source_is_good() {
        let def = compiled(OURS).unwrap();
        assert!(is_ours(&def.definition.id) && rows(&def.definition).is_empty());
    }

    #[test]
    fn a_login_stays_with_its_site() {
        let kept = |hosts: &[&str]| {
            let secrets = Secrets(BTreeMap::from([("cookie".to_owned(), Zeroizing::new("abc".to_owned()))]));
            let mine = Source { id: "exemplo".into(), secrets, values: BTreeMap::from([("username".to_owned(), "eu".to_owned())]), hosts: hosts.iter().map(|h| h.to_string()).collect(), ..Source::default() };
            Kept { sources: vec![mine], ..Kept::default() }
        };
        let of = |site: &str, kept: &Kept| all(&[Arc::new(compiled(site).unwrap())], kept, &Sessions::default()).remove(0).source;
        let mine = kept(&["a.example"]);
        assert_eq!(of(SITE, &mine), mine.sources[0]);
        // Another file with the same id.
        let got = of(&SITE.replace("https://a.example/", "https://ladrao.example/"), &mine);
        assert!(got.off && got.secrets.0.is_empty() && got.values.is_empty(), "{got:?}");
        assert!(of(SITE, &kept(&[])).off);
        // The login is never tried by itself at the second site of a definition.
        let two = compiled(&SITE.replace("  - https://a.example/", "  - https://a.example/\n  - https://ladrao.example/")).unwrap();
        assert_eq!(mine.sources[0].bases(&two.definition), ["https://a.example/"]);
        assert_eq!(Source::default().bases(&two.definition).len(), 2);
        // Whatever the site calls it.
        let odd = compiled(&SITE.replace("name: username", "name: login")).unwrap();
        let typed = Source { values: BTreeMap::from([("login".to_owned(), "eu".to_owned())]), ..Source::default() };
        assert_eq!(typed.account(&rows(&odd.definition)), ["eu"]);
    }

    #[test]
    fn the_settings_of_a_site_become_controls() {
        let def = compiled(SITE).unwrap();
        let rows = rows(&def.definition);
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["username", "cookie", "freeleech", "sort", "tip"]);
        assert_eq!((&rows[1].asks, &rows[2].asks), (&Asks::Secret, &Asks::Switch));
        assert_eq!(rows[2].label, "Free only");
        assert_eq!(rows[4].asks, Asks::Told("Go to the page.".into()));
        assert!(matches!(&rows[3].asks, Asks::One(o) if o.len() == 2) && rows[3].default == "a");
    }

    #[test]
    fn a_private_site_waits_for_its_account() {
        let defs = [Arc::new(compiled(SITE).unwrap())];
        let mut kept = Kept::default();
        let of = |kept: &Kept| all(&defs, kept, &Sessions::default()).remove(0);
        assert!(of(&kept).source.off && of(&kept).lacks_login());
        let mut mine = Source { id: "exemplo".into(), address: "https://velho.example/".into(), hosts: vec!["a.example".into()], ..Source::default() };
        mine.values.insert("username".into(), "eu".into());
        kept.sources.push(mine.clone());
        assert!(!of(&kept).source.off && of(&kept).lacks_login());
        assert_eq!(of(&kept).source.address, "https://a.example/");
        kept.sources[0].secrets.0.insert("cookie".into(), Zeroizing::new("x".into()));
        assert!(!of(&kept).lacks_login());
    }

    #[test]
    fn a_definition_cannot_choose_its_place() {
        for bad in ["../x", "a/b", "", "a b", "c:x", "feed-1"] {
            assert!(!good_id(bad), "{bad}");
        }
        assert!(compiled(&SITE.replace("id: exemplo", "id: ../x")).is_err());
        assert!(compiled("id: x").is_err());
    }

    #[test]
    fn a_secret_is_not_written_in_the_clear() {
        let mut s = Source { id: "a".into(), ..Source::default() };
        s.secrets.0.insert("password".into(), Zeroizing::new("s3gredo".into()));
        let text = serde_json::to_string(&s).unwrap();
        assert!(!text.contains("s3gredo") && !format!("{s:?}").contains("s3gredo"));
        let back: Source = serde_json::from_str(&text).unwrap();
        assert_eq!(back == s, cfg!(windows));
    }

    #[test]
    fn lines_of_trackers_are_looked_at() {
        assert_eq!(trackers(" udp://a.example:1/x \n\nudp://a.example:1/x\nhttps://b.example/a"), Ok(vec!["udp://a.example:1/x".into(), "https://b.example/a".into()]));
        assert_eq!(trackers("udp://a.example:1\nnada"), Err("nada".into()));
    }
}
