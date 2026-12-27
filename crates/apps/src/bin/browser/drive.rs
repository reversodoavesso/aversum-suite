//! The user's Google Drive, where one sealed file (`seal.rs`) holds the bookmarks.
//!
//! The program asks only for `drive.appdata`: a hidden folder of its own, with no access to the user's files. Signing
//! in follows Google's flow for desktop programs: the user's browser, an answer on 127.0.0.1, and PKCE. Google does
//! not let an embedded page show its sign-in. The OAuth client is the user's own.
//!
//! `BROWSER_GOOGLE_URL` puts another server in the place of Google's, for tests. It must be on 127.0.0.1.

use crate::{
    bookmarks::{self, Bookmark},
    seal::{self, Key, Sealed, Unsealed},
    vault::Secret,
};
use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD as B64URL};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use url::Url;
use zeroize::Zeroizing;

const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
const FILE: &str = "bookmarks.sealed";
/// How long the user has to sign in.
const SIGN_IN: Duration = Duration::from_secs(5 * 60);
/// Tens of thousands of bookmarks.
const LARGEST: u64 = 16 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub enum Trouble {
    Offline,
    Cancelled,
    /// The user said no, or left the box for the hidden folder unticked.
    Denied,
    TooLate,
    /// Google no longer takes our sign-in.
    Lapsed,
    WrongClient,
    ApiOff,
    Full,
    Busy,
    WrongPhrase,
    /// The copy in the cloud was sealed with another phrase than the one we know.
    OtherPhrase,
    Newer,
    Other(String),
}

impl Trouble {
    pub fn words(&self) -> String {
        match self {
            Self::Offline => t!("Sem conexão com o Google. O Rumo tenta de novo sozinho."),
            Self::Cancelled => t!("Conexão cancelada"),
            Self::Denied => t!("O Google não liberou o acesso. Conecte de novo e aceite a permissão pedida."),
            Self::TooLate => t!("O tempo para entrar acabou. Tente de novo."),
            Self::Lapsed => t!("A conexão com o Google venceu ou foi retirada. Conecte de novo."),
            Self::WrongClient => t!("O Google não reconheceu a credencial. Confira o ID e a chave do cliente."),
            Self::ApiOff => t!("Ative a API do Google Drive no seu projeto do Google Cloud e tente de novo."),
            Self::Full => t!("O seu Google Drive está cheio"),
            Self::Busy => t!("O Google está ocupado. O Rumo tenta de novo sozinho."),
            Self::WrongPhrase => t!("Esta não é a frase usada nos outros computadores"),
            Self::OtherPhrase => t!("A frase foi trocada em outro computador. Digite a nova."),
            Self::Newer => t!("Os favoritos vêm de uma versão mais nova do Rumo. Atualize este computador."),
            Self::Other(what) => return tf!("A sincronização falhou: {what}"),
        }
        .into()
    }
}

impl From<ureq::Error> for Trouble {
    fn from(e: ureq::Error) -> Self {
        eprintln!("google was not reached: {e}");
        match e {
            ureq::Error::BodyExceedsLimit(_) => Self::Other(t!("a resposta do Google é grande demais").into()),
            _ => Self::Offline,
        }
    }
}

impl From<anyhow::Error> for Trouble {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(format!("{e:#}"))
    }
}

type Result<T> = std::result::Result<T, Trouble>;

/// The OAuth client the user made for this program.
#[derive(Clone, Serialize, Deserialize)]
pub struct Client {
    pub id: String,
    pub secret: Secret,
}

#[derive(Clone)]
struct Google {
    sign_in: String,
    token: String,
    revoke: String,
    api: String,
    real: bool,
}

impl Google {
    fn new() -> Self {
        match std::env::var("BROWSER_GOOGLE_URL").ok().and_then(|u| local(&u)) {
            Some(base) => Self::at(&base),
            None => Self {
                sign_in: "https://accounts.google.com/o/oauth2/v2/auth".into(),
                token: "https://oauth2.googleapis.com/token".into(),
                revoke: "https://oauth2.googleapis.com/revoke".into(),
                api: "https://www.googleapis.com".into(),
                real: true,
            },
        }
    }

    fn at(base: &str) -> Self {
        Self { sign_in: format!("{base}/auth"), token: format!("{base}/token"), revoke: format!("{base}/revoke"), api: base.into(), real: false }
    }
}

/// Sign-ins must not be sent off this PC by a variable.
fn local(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    (url.scheme() == "http" && url.host_str() == Some("127.0.0.1")).then(|| format!("http://127.0.0.1:{}", url.port().unwrap_or(80)))
}

/// A sign-in under way: `url` is open in a browser and the answer comes to `listener`.
pub struct SignIn {
    pub url: String,
    /// Whether `url` is Google's own page.
    pub real: bool,
    listener: TcpListener,
    back: String,
    state: String,
    verifier: Secret,
    client: Client,
    google: Google,
}

impl SignIn {
    pub fn new(client: Client) -> Result<Self> {
        Self::with(client, Google::new())
    }

    fn with(client: Client, google: Google) -> Result<Self> {
        let failed = |e: std::io::Error| Trouble::Other(tf!("nenhuma porta local livre ({e})"));
        let listener = TcpListener::bind("127.0.0.1:0").map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let back = format!("http://127.0.0.1:{}", listener.local_addr().map_err(failed)?.port());
        let verifier = Zeroizing::new(B64URL.encode(seal::random::<32>()?));
        let state = B64URL.encode(seal::random::<16>()?);
        let url = Url::parse_with_params(&google.sign_in, [
            ("client_id", client.id.as_str()),
            ("redirect_uri", &back),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("code_challenge", &B64URL.encode(Sha256::digest(verifier.as_bytes()))),
            ("code_challenge_method", "S256"),
            ("state", &state),
            // Asked every time, so that a new refresh token always comes.
            ("access_type", "offline"),
            ("prompt", "consent"),
        ])
        .map_err(|e| Trouble::Other(e.to_string()))?;
        Ok(Self { url: url.into(), real: google.real, listener, back, state, verifier, client, google })
    }

    /// Wait for the user, who may take minutes.
    pub fn finish(self, cancel: &AtomicBool) -> Result<Drive> {
        let end = Instant::now() + SIGN_IN;
        let code = loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Trouble::Cancelled);
            }
            if Instant::now() > end {
                return Err(Trouble::TooLate);
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = self.answer(stream) {
                        break answer?;
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let drive = Drive::with(self.client, Zeroizing::default(), self.google);
        let got = drive.token(&[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &self.back), ("code_verifier", &self.verifier)])?;
        if got.scope.as_ref().is_some_and(|s| !s.split(' ').any(|s| s == SCOPE)) {
            return Err(Trouble::Denied);
        }
        let refresh = got.refresh_token.clone().ok_or_else(|| Trouble::Other(t!("o Google não enviou uma conexão duradoura").into()))?;
        drive.keep(got);
        Ok(Drive { refresh, ..drive })
    }

    /// None for a request that is not the answer: browsers also ask for an icon, and other programs may knock.
    fn answer(&self, mut stream: TcpStream) -> Option<Result<Secret>> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        stream.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut line = Zeroizing::new(String::new());
        BufReader::new((&stream).take(8 * 1024)).read_line(&mut line).ok()?;
        let asked = line.strip_prefix("GET ")?.split(' ').next()?;
        let url = Url::parse(&self.back).ok()?.join(asked).ok()?;
        let value = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
        let ours = value("state").as_deref() == Some(&self.state);
        let answer = match (ours, value("code"), value("error")) {
            (true, Some(code), _) => Some(Ok(Zeroizing::new(code))),
            (true, None, Some(error)) => Some(Err(if error == "access_denied" { Trouble::Denied } else { Trouble::Other(error) })),
            _ => None,
        };
        let (status, say) = match &answer {
            Some(Ok(_)) => ("200 OK", t!("Pronto. Você já pode fechar esta página e voltar ao Rumo.")),
            Some(Err(_)) => ("200 OK", t!("O acesso não foi liberado. Volte ao Rumo para tentar de novo.")),
            None => ("404 Not Found", ""),
        };
        let page = format!("<!doctype html><meta charset=utf-8><title>Rumo</title><body style=\"font:18px system-ui;margin:15vh auto;max-width:30em\">{say}");
        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        answer
    }
}

#[derive(Deserialize)]
struct Token {
    access_token: Secret,
    #[serde(default)]
    expires_in: u64,
    refresh_token: Option<Secret>,
    scope: Option<String>,
}

pub struct Drive {
    client: Client,
    refresh: Secret,
    /// The short-lived key and when to stop using it.
    access: Mutex<Option<(Secret, Instant)>>,
    google: Google,
    agent: ureq::Agent,
}

impl Drive {
    fn with(client: Client, refresh: Secret, google: Google) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .https_only(google.real)
            // As Windows trusts them: antivirus programs and companies add their own.
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
            .build()
            .into();
        Self { client, refresh, access: Mutex::new(None), google, agent }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    fn token(&self, ask: &[(&str, &str)]) -> Result<Token> {
        let who = [("client_id", self.client.id.as_str()), ("client_secret", self.client.secret.as_str())];
        let form = ask.iter().chain(&who).filter(|(_, v)| !v.is_empty()).copied();
        let mut res = self.agent.post(&self.google.token).send_form(form)?;
        let status = res.status().as_u16();
        let text = Zeroizing::new(res.body_mut().read_to_string()?);
        if status == 200 {
            return serde_json::from_str(&text).map_err(|_| Trouble::Other(t!("resposta desconhecida do Google").into()));
        }
        #[derive(Deserialize, Default)]
        struct Refusal {
            #[serde(default)]
            error: String,
            #[serde(default)]
            error_description: String,
        }
        let no: Refusal = serde_json::from_str(&text).unwrap_or_default();
        eprintln!("google refused a token: {status} {} {}", no.error, no.error_description);
        Err(match no.error.as_str() {
            "invalid_grant" => Trouble::Lapsed,
            "invalid_client" | "unauthorized_client" | "deleted_client" => Trouble::WrongClient,
            // This is how a missing secret is told.
            "invalid_request" if no.error_description.contains("client_secret") => Trouble::WrongClient,
            _ if status == 429 || status >= 500 => Trouble::Busy,
            other => Trouble::Other(format!("{status} {other}")),
        })
    }

    fn keep(&self, token: Token) -> Secret {
        let until = Instant::now() + Duration::from_secs(token.expires_in.saturating_sub(60));
        *self.access.lock().unwrap() = Some((token.access_token.clone(), until));
        token.access_token
    }

    fn access(&self) -> Result<Secret> {
        if let Some((key, until)) = &*self.access.lock().unwrap()
            && Instant::now() < *until
        {
            return Ok(key.clone());
        }
        Ok(self.keep(self.token(&[("grant_type", "refresh_token"), ("refresh_token", &self.refresh)])?))
    }

    /// One call to Drive. `body` is its type and text.
    fn call(&self, method: &str, path: &str, body: Option<(&str, &str)>) -> Result<String> {
        let mut again = true;
        loop {
            let request = ureq::http::Request::builder()
                .method(method)
                .uri(format!("{}{path}", self.google.api))
                .header("Authorization", format!("Bearer {}", *self.access()?));
            let wrong = |e: ureq::http::Error| Trouble::Other(e.to_string());
            let mut res = match body {
                Some((kind, text)) => self.agent.run(request.header("Content-Type", kind).body(text).map_err(wrong)?)?,
                None => self.agent.run(request.body(()).map_err(wrong)?)?,
            };
            let status = res.status().as_u16();
            let text = res.body_mut().with_config().limit(LARGEST).read_to_string()?;
            if (200..300).contains(&status) {
                return Ok(text);
            }
            if status == 401 && std::mem::take(&mut again) {
                *self.access.lock().unwrap() = None;
                continue;
            }
            eprintln!("google drive refused {method}: {status} {text}");
            return Err(refused(status, &text));
        }
    }

    /// Our files, oldest first. Two PCs that start at the same moment make two; everyone then uses the oldest.
    fn files(&self) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct File {
            id: String,
        }
        #[derive(Deserialize)]
        struct Found {
            files: Vec<File>,
        }
        let text = self.call("GET", &format!("/drive/v3/files?spaces=appDataFolder&orderBy=createdTime&fields=files(id)&q=name%3D%27{FILE}%27"), None)?;
        let found: Found = serde_json::from_str(&text).map_err(|_| Trouble::Other(t!("resposta desconhecida do Google Drive").into()))?;
        Ok(found.files.into_iter().map(|f| f.id).collect())
    }

    fn read(&self) -> Result<Option<(String, Sealed)>> {
        let Some(id) = self.files()?.into_iter().next() else { return Ok(None) };
        let text = self.call("GET", &format!("/drive/v3/files/{id}?alt=media"), None)?;
        let sealed = Sealed::read(&text)?.ok_or(Trouble::Newer)?;
        Ok(Some((id, sealed)))
    }

    fn write(&self, id: Option<&str>, sealed: &Sealed) -> Result<()> {
        let text = serde_json::to_string(sealed).map_err(|e| Trouble::Other(e.to_string()))?;
        const JSON: &str = "application/json";
        match id {
            Some(id) => self.call("PATCH", &format!("/upload/drive/v3/files/{id}?uploadType=media"), Some((JSON, &text))),
            None => {
                let about = serde_json::json!({ "name": FILE, "parents": ["appDataFolder"] });
                // The text is base64 in JSON, so the boundary cannot be in it.
                let body = format!("--part-of-it\r\nContent-Type: {JSON}; charset=UTF-8\r\n\r\n{about}\r\n--part-of-it\r\nContent-Type: {JSON}\r\n\r\n{text}\r\n--part-of-it--");
                self.call("POST", "/upload/drive/v3/files?uploadType=multipart", Some(("multipart/related; boundary=part-of-it", &body)))
            }
        }
        .map(drop)
    }

    /// Whether another PC has left bookmarks there.
    pub fn has_copy(&self) -> Result<bool> {
        Ok(!self.files()?.is_empty())
    }

    /// The key for `phrase`: the one that opens the copy there, or a new one when there is none.
    pub fn key(&self, phrase: &str) -> Result<Key> {
        let Some((_, sealed)) = self.read()? else { return Ok(Key::from_phrase(phrase, seal::random()?)?) };
        let key = Key::from_phrase(phrase, sealed.salt()?)?;
        match key.open(&sealed)? {
            Unsealed::Open(_) => Ok(key),
            Unsealed::Closed => Err(Trouble::WrongPhrase),
        }
    }

    /// Join `mine` with the copy there and bring that up to date. Gives back the joined list.
    ///
    /// Drive has no way to refuse a write when the file changed since it was read. A PC whose write is lost this way
    /// still has its own bookmarks, so its next sync puts them back.
    pub fn sync(&self, key: &Key, mine: &[Bookmark]) -> Result<Vec<Bookmark>> {
        let there = self.read()?;
        let theirs: Vec<Bookmark> = match &there {
            None => Vec::new(),
            Some((_, sealed)) => match key.open(sealed)? {
                Unsealed::Open(text) => serde_json::from_slice(&text).map_err(|_| Trouble::Other(t!("os favoritos vieram em um formato desconhecido").into()))?,
                Unsealed::Closed => return Err(Trouble::OtherPhrase),
            },
        };
        let merged = bookmarks::merge(mine, &theirs, bookmarks::now());
        if there.is_none() || merged != theirs {
            let text = Zeroizing::new(serde_json::to_vec(&merged).map_err(|e| Trouble::Other(e.to_string()))?);
            self.write(there.as_ref().map(|(id, _)| id.as_str()), &key.seal(&text)?)?;
        }
        Ok(merged)
    }

    /// Delete the copy there, for a user who lost the phrase.
    pub fn erase(&self) -> Result<()> {
        for id in self.files()? {
            self.call("DELETE", &format!("/drive/v3/files/{id}"), None)?;
        }
        Ok(())
    }

    /// Tell Google to forget our sign-in.
    pub fn revoke(&self) -> Result<()> {
        self.agent.post(&self.google.revoke).send_form([("token", self.refresh.as_str())])?;
        Ok(())
    }
}

fn refused(status: u16, text: &str) -> Trouble {
    let says = |word: &str| text.contains(word);
    match status {
        401 => Trouble::Lapsed,
        403 if says("accessNotConfigured") || says("SERVICE_DISABLED") => Trouble::ApiOff,
        403 if says("storageQuotaExceeded") => Trouble::Full,
        403 if says("ateLimitExceeded") => Trouble::Busy,
        403 if says("insufficientPermissions") || says("ACCESS_TOKEN_SCOPE_INSUFFICIENT") => Trouble::Denied,
        429 | 500.. => Trouble::Busy,
        _ => Trouble::Other(tf!("o Google Drive respondeu {status}")),
    }
}

/// What stays on this PC between runs, readable by this Windows account only.
#[derive(Serialize, Deserialize)]
struct Kept {
    client: Client,
    refresh: Secret,
    key: Secret,
}

fn kept_file(dir: &Path) -> std::path::PathBuf {
    dir.join("drive.dat")
}

pub fn save(dir: &Path, drive: &Drive, key: &Key) -> Result<()> {
    let kept = Kept { client: drive.client.clone(), refresh: drive.refresh.clone(), key: key.to_text() };
    let text = Zeroizing::new(serde_json::to_string(&kept).map_err(|e| Trouble::Other(e.to_string()))?);
    apps::write_whole(&kept_file(dir), &seal::protect(&text)?).map_err(|e| Trouble::Other(tf!("a conexão não foi salva ({e})")))
}

/// None when there is no connection, or it was made by another account or PC.
pub fn load(dir: &Path) -> Option<(Drive, Key)> {
    let text = std::fs::read_to_string(kept_file(dir)).ok()?;
    let read = || -> anyhow::Result<(Drive, Key)> {
        let kept: Kept = serde_json::from_str(&seal::unprotect(&text)?)?;
        Ok((Drive::with(kept.client, kept.refresh, Google::new()), Key::from_text(&kept.key)?))
    };
    read().inspect_err(|e| eprintln!("the drive connection could not be read: {e:#}")).ok()
}

pub fn forget(dir: &Path) -> Result<()> {
    match std::fs::remove_file(kept_file(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Trouble::Other(tf!("a conexão não foi apagada ({e})"))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A stand-in for Google, as strict as the real one about what we rely on.
    #[derive(Default)]
    struct Fake {
        files: Mutex<Vec<(String, String)>>,
        challenge: Mutex<String>,
        /// Every request line, with its body.
        heard: Mutex<Vec<String>>,
        lapsed: AtomicBool,
        /// Refuse the next call to Drive as if the access key had expired.
        stale: AtomicBool,
    }

    impl Fake {
        fn start(port: u16) -> (Arc<Self>, String) {
            let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let fake = Arc::new(Self::default());
            let serving = fake.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let _ = serving.serve(stream.unwrap());
                }
            });
            (fake, base)
        }

        fn serve(&self, mut stream: TcpStream) -> std::io::Result<()> {
            let mut reader = BufReader::new(stream.try_clone()?);
            let (mut line, mut head, mut len) = (String::new(), String::new(), 0);
            reader.read_line(&mut line)?;
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h)? <= 2 {
                    break;
                }
                let h = h.to_lowercase();
                if let Some(n) = h.strip_prefix("content-length:") {
                    len = n.trim().parse().unwrap();
                }
                head += &h;
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body)?;
            let body = String::from_utf8(body).unwrap();
            self.heard.lock().unwrap().push(format!("{line}{body}"));
            let mut parts = line.split(' ');
            let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
            let url = Url::parse("http://x").unwrap().join(target).unwrap();
            let (status, extra, text) = self.reply(method, &url, &head, &body);
            write!(stream, "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len())
        }

        fn reply(&self, method: &str, url: &Url, head: &str, body: &str) -> (u16, String, String) {
            let q = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned()).unwrap_or_default();
            let form = |name: &str| url::form_urlencoded::parse(body.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned()).unwrap_or_default();
            let ok = |text: String| (200, String::new(), text);
            let no = |status: u16, text: &str| (status, String::new(), text.to_string());
            let mut files = self.files.lock().unwrap();
            match (method, url.path()) {
                ("GET", "/auth") => {
                    assert_eq!((q("scope").as_str(), q("code_challenge_method").as_str(), q("response_type").as_str()), (SCOPE, "S256", "code"));
                    *self.challenge.lock().unwrap() = q("code_challenge");
                    (302, format!("Location: {}/?state={}&code=the-code\r\n", q("redirect_uri"), q("state")), String::new())
                }
                ("POST", "/token") => {
                    if form("client_secret") != "segredo" {
                        return no(401, r#"{"error":"invalid_client"}"#);
                    }
                    let good = match form("grant_type").as_str() {
                        "authorization_code" => {
                            form("code") == "the-code" && B64URL.encode(Sha256::digest(form("code_verifier"))) == *self.challenge.lock().unwrap()
                        }
                        _ => form("refresh_token") == "long" && !self.lapsed.load(Ordering::Relaxed),
                    };
                    if good {
                        ok(serde_json::json!({"access_token":"short","expires_in":3600,"refresh_token":"long","scope":SCOPE,"token_type":"Bearer"}).to_string())
                    } else {
                        no(400, r#"{"error":"invalid_grant"}"#)
                    }
                }
                ("POST", "/revoke") => ok("{}".into()),
                _ if !head.contains("authorization: bearer short") || self.stale.swap(false, Ordering::Relaxed) => no(401, "{}"),
                ("GET", "/drive/v3/files") => {
                    assert_eq!(q("spaces"), "appDataFolder");
                    ok(serde_json::json!({ "files": files.iter().map(|f| serde_json::json!({"id": f.0})).collect::<Vec<_>>() }).to_string())
                }
                ("POST", "/upload/drive/v3/files") => {
                    assert!(q("uploadType") == "multipart" && body.contains(r#""parents":["appDataFolder"]"#));
                    let text = body.split("\r\n\r\n").nth(2).unwrap().split("\r\n--").next().unwrap();
                    let id = format!("f{}", files.len() + 1);
                    files.push((id.clone(), text.into()));
                    ok(format!(r#"{{"id":"{id}"}}"#))
                }
                (_, path) => {
                    let id = path.rsplit('/').next().unwrap();
                    let Some(at) = files.iter().position(|f| f.0 == id) else { return no(404, "{}") };
                    match method {
                        "GET" => ok(files[at].1.clone()),
                        "PATCH" => {
                            files[at].1 = body.into();
                            ok("{}".into())
                        }
                        "DELETE" => {
                            files.remove(at);
                            (204, String::new(), String::new())
                        }
                        _ => no(405, "{}"),
                    }
                }
            }
        }
    }

    fn client(secret: &str) -> Client {
        Client { id: "meu-id".into(), secret: Zeroizing::new(secret.into()) }
    }

    /// The part of the user's browser: go where the page sends us.
    fn visit(url: String) {
        std::thread::spawn(move || ureq::get(&url).call().unwrap());
    }

    fn connect(base: &str, secret: &str) -> Result<Drive> {
        let sign_in = SignIn::with(client(secret), Google::at(base))?;
        visit(sign_in.url.clone());
        sign_in.finish(&AtomicBool::new(false))
    }

    fn mark(url: &str, at: u64, gone: bool) -> Bookmark {
        Bookmark { title: "T".into(), url: url.into(), at: bookmarks::now() + at, gone }
    }

    #[test]
    fn two_pcs_end_with_the_same_bookmarks() {
        let (fake, base) = Fake::start(0);
        let one = connect(&base, "segredo").unwrap();
        assert!(!one.has_copy().unwrap());
        let key = one.key("uma frase bem comprida").unwrap();
        let (a, b, c) = (mark("https://a.com/", 1, false), mark("https://b.com/", 2, false), mark("https://c.com/", 3, false));
        one.sync(&key, &[a.clone(), b.clone()]).unwrap();

        let two = connect(&base, "segredo").unwrap();
        assert!(two.has_copy().unwrap());
        assert_eq!(two.key("frase errada demais").err(), Some(Trouble::WrongPhrase));
        let same = two.key("uma frase bem comprida").unwrap();
        // It brings one of its own and removes one of the other's.
        let gone = mark("https://a.com/", 1000, true);
        let merged = two.sync(&same, &[c.clone(), gone.clone()]).unwrap();
        assert_eq!(merged, [b, c, gone]);
        assert_eq!(one.sync(&key, &[a]).unwrap(), merged);

        // Nothing new, so nothing is written.
        let writes = || fake.heard.lock().unwrap().iter().filter(|h| h.starts_with("PATCH")).count();
        let before = writes();
        assert_eq!(one.sync(&key, &merged).unwrap(), merged);
        assert_eq!(writes(), before);
        assert_eq!(fake.files.lock().unwrap().len(), 1);
        assert!(fake.heard.lock().unwrap().iter().all(|h| !h.contains("a.com") && !h.contains("bem comprida")), "nothing leaves in the clear");

        // The phrase was lost: start again with another one.
        two.erase().unwrap();
        let new = two.key("uma frase bem diferente").unwrap();
        two.sync(&new, &merged).unwrap();
        assert_eq!(one.sync(&key, &merged), Err(Trouble::OtherPhrase));
    }

    #[test]
    fn an_old_access_key_is_renewed_and_a_lapsed_sign_in_is_told() {
        let (fake, base) = Fake::start(0);
        let drive = connect(&base, "segredo").unwrap();
        fake.stale.store(true, Ordering::Relaxed);
        assert!(!drive.has_copy().unwrap());
        fake.lapsed.store(true, Ordering::Relaxed);
        fake.stale.store(true, Ordering::Relaxed);
        assert_eq!(drive.has_copy(), Err(Trouble::Lapsed));
        assert_eq!(connect(&base, "outro").err(), Some(Trouble::WrongClient));
        let nowhere = Drive::with(client("segredo"), Zeroizing::default(), Google::at("http://127.0.0.1:1"));
        assert_eq!(nowhere.has_copy(), Err(Trouble::Offline));
    }

    #[test]
    fn only_our_own_sign_in_is_answered() {
        let (_, base) = Fake::start(0);
        let sign_in = SignIn::with(client("segredo"), Google::at(&base)).unwrap();
        let (back, state) = (sign_in.back.clone(), sign_in.state.clone());
        let waiting = std::thread::spawn(move || sign_in.finish(&AtomicBool::new(false)).err());
        let ask = |path: &str| ureq::get(format!("{back}{path}")).config().http_status_as_error(false).build().call().unwrap().status().as_u16();
        assert_eq!(ask("/favicon.ico"), 404);
        assert_eq!(ask("/?state=outro&code=roubado"), 404);
        assert_eq!(ask(&format!("/?state={state}&error=access_denied")), 200);
        assert_eq!(waiting.join().unwrap(), Some(Trouble::Denied));

        let sign_in = SignIn::with(client("segredo"), Google::at(&base)).unwrap();
        assert_eq!(sign_in.finish(&AtomicBool::new(true)).err(), Some(Trouble::Cancelled));
    }

    #[test]
    fn the_connection_is_kept_for_the_next_start() {
        let dir = std::env::temp_dir().join(format!("drive-test-{}", std::process::id()));
        assert!(load(&dir).is_none());
        let drive = Drive::with(client("segredo"), Zeroizing::new("long".into()), Google::at("http://127.0.0.1:1"));
        let key = Key::from_phrase("uma frase bem comprida", [1; 16]).unwrap();
        save(&dir, &drive, &key).unwrap();
        assert!(!std::fs::read_to_string(kept_file(&dir)).unwrap().contains("segredo"));
        let (back, again) = load(&dir).unwrap();
        assert_eq!((back.refresh.as_str(), back.client.secret.as_str(), again.salt), ("long", "segredo", key.salt));
        forget(&dir).unwrap();
        forget(&dir).unwrap();
        assert!(load(&dir).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_test_server_can_only_be_on_this_pc() {
        assert_eq!(local("http://127.0.0.1:81/x").as_deref(), Some("http://127.0.0.1:81"));
        for url in ["https://exemplo.com", "http://127.0.0.1.exemplo.com", "http://127.0.0.1@exemplo.com", "x"] {
            assert_eq!(local(url), None, "{url}");
        }
    }

    #[test]
    fn refusals_are_told_apart() {
        assert_eq!(refused(403, r#"{"reason":"accessNotConfigured"}"#), Trouble::ApiOff);
        assert_eq!(refused(403, r#"{"reason":"userRateLimitExceeded"}"#), Trouble::Busy);
        assert_eq!(refused(403, r#"{"reason":"insufficientPermissions"}"#), Trouble::Denied);
        assert_eq!(refused(503, ""), Trouble::Busy);
    }

    /// The real servers, asked with a client that does not exist.
    #[test]
    #[ignore = "needs the internet"]
    fn google_itself_refuses_an_unknown_client() {
        let google = Google { real: true, sign_in: String::new(), token: "https://oauth2.googleapis.com/token".into(), revoke: String::new(), api: "https://www.googleapis.com".into() };
        let drive = Drive::with(client("segredo"), Zeroizing::new("long".into()), google);
        assert_eq!(drive.has_copy(), Err(Trouble::WrongClient));
        *drive.access.lock().unwrap() = Some((Zeroizing::new("short".into()), Instant::now() + SIGN_IN));
        assert!(matches!(drive.call("GET", "/drive/v3/files?spaces=appDataFolder", None), Err(Trouble::WrongClient)));
    }
    /// Not a test: the stand-in on its own, to try the program by hand with
    /// `BROWSER_GOOGLE_URL=http://127.0.0.1:8766`. The client secret is "segredo".
    #[test]
    #[ignore = "serves for three minutes"]
    fn serve_a_stand_in_for_google() {
        let _fake = Fake::start(8766);
        std::thread::sleep(Duration::from_secs(180));
    }
}
