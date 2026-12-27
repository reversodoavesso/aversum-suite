//! Cliente da API `/api/v1`.
//!
//! No uso normal a chamada vai direto ao roteador do servidor embutido, na memória: não há
//! porta aberta nem HTTP na rede. `--server-url` troca isso por um servidor Reelix remoto.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, header};
use reelix_api_types::{ApiErrorBody, CSRF_HEADER, SESSION_COOKIE};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tower::ServiceExt;

use crate::session::SessionFile;

/// Maior resposta aceita (listas grandes da biblioteca ficam bem abaixo disso).
const MAX_BODY: usize = 256 * 1024 * 1024;
/// Buscas em muitos indexers são a chamada mais demorada.
const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Clone)]
pub enum Stage {
    Starting,
    Ready(Router),
    Failed(String),
}

pub enum Transport {
    Embedded(watch::Receiver<Stage>),
    Remote(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl ApiError {
    pub fn local(message: impl Into<String>) -> Self {
        Self { status: 0, message: message.into() }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// Estado HTTP, cookies recebidos e corpo.
type Reply = (u16, Vec<String>, String);

struct Inner {
    runtime: Handle,
    transport: Transport,
    http: reqwest::Client,
    cookie: Mutex<Option<String>>,
    session: Option<SessionFile>,
}

#[derive(Clone)]
pub struct Api(Arc<Inner>);

impl Api {
    pub fn new(runtime: Handle, transport: Transport, secret_key: Option<PathBuf>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .user_agent("reelioz")
            .build()
            .expect("cliente HTTP");
        Self(Arc::new(Inner {
            runtime,
            transport,
            http,
            cookie: Mutex::new(None),
            session: secret_key.map(SessionFile::beside),
        }))
    }

    /// Roda `work` no runtime do servidor. O resultado pode ser aguardado pela interface.
    pub fn run<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
        self.0.runtime.spawn(work)
    }

    /// Cliente para as imagens de capa (TMDB, TheTVDB, Open Library...).
    pub fn http(&self) -> &reqwest::Client {
        &self.0.http
    }

    pub fn describe(&self) -> String {
        match &self.0.transport {
            Transport::Embedded(_) => "embutido neste programa, sem porta de rede".into(),
            Transport::Remote(url) => url.clone(),
        }
    }

    /// Espera o servidor embutido abrir o banco e recupera a sessão salva.
    pub async fn ready(&self) -> ApiResult<()> {
        if matches!(self.0.transport, Transport::Embedded(_)) {
            drop(self.router().await?);
        }
        if let Some(saved) = self.0.session.as_ref().and_then(SessionFile::load) {
            self.set_cookie(Some(saved));
        }
        Ok(())
    }

    /// Guarda a sessão atual (cifrada) para a próxima abertura, ou apaga a guardada.
    pub fn remember(&self, keep: bool) {
        let Some(file) = &self.0.session else { return };
        match (keep, self.cookie()) {
            (true, Some(cookie)) => file.save(&cookie),
            _ => file.clear(),
        }
    }

    pub fn forget(&self) {
        self.set_cookie(None);
        self.remember(false);
    }

    fn cookie(&self) -> Option<String> {
        self.0.cookie.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set_cookie(&self, value: Option<String>) {
        *self.0.cookie.lock().unwrap_or_else(PoisonError::into_inner) = value;
    }

    async fn router(&self) -> ApiResult<Router> {
        let Transport::Embedded(stage) = &self.0.transport else {
            return Err(ApiError::local("servidor remoto"));
        };
        let mut stage = stage.clone();
        let stage = stage
            .wait_for(|s| !matches!(s, Stage::Starting))
            .await
            .map_err(|_| ApiError::local("O servidor embutido parou."))?;
        match &*stage {
            Stage::Ready(router) => Ok(router.clone()),
            Stage::Failed(e) => Err(ApiError::local(format!("O servidor embutido não iniciou: {e}"))),
            Stage::Starting => Err(ApiError::local("O servidor embutido ainda está iniciando.")),
        }
    }

    pub async fn call(&self, method: Method, path: &str, body: Option<&Value>) -> ApiResult<Value> {
        let path = format!("/api/v1{path}");
        let body = body.map(|b| b.to_string());
        let (status, cookies, text) = match &self.0.transport {
            Transport::Embedded(_) => self.call_embedded(method, &path, body).await?,
            Transport::Remote(base) => self.call_remote(base, method, &path, body).await?,
        };
        for value in cookies.iter().filter_map(|c| session_cookie(c)) {
            self.set_cookie(value);
        }
        parse(status, &text)
    }

    async fn call_embedded(&self, method: Method, path: &str, body: Option<String>) -> ApiResult<Reply> {
        let router = self.router().await?;
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "localhost")
            .header(header::USER_AGENT, "reelioz")
            .header(CSRF_HEADER, "1")
            .extension(ConnectInfo(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))));
        if let Some(cookie) = self.cookie() {
            req = req.header(header::COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        if body.is_some() {
            req = req.header(header::CONTENT_TYPE, "application/json");
        }
        let req = req
            .body(body.map_or_else(Body::empty, Body::from))
            .map_err(|e| ApiError::local(format!("Pedido inválido: {e}")))?;
        let response = match tokio::time::timeout(TIMEOUT, router.oneshot(req)).await {
            Ok(Ok(response)) => response,
            Ok(Err(never)) => match never {},
            Err(_) => return Err(ApiError::local("A operação demorou demais e foi interrompida.")),
        };
        let status = response.status().as_u16();
        let cookies = set_cookies(response.headers());
        let bytes = axum::body::to_bytes(response.into_body(), MAX_BODY)
            .await
            .map_err(|e| ApiError::local(format!("Resposta incompleta: {e}")))?;
        Ok((status, cookies, String::from_utf8_lossy(&bytes).into_owned()))
    }

    async fn call_remote(&self, base: &str, method: Method, path: &str, body: Option<String>) -> ApiResult<Reply> {
        let mut req = self.0.http.request(method, format!("{base}{path}")).header(CSRF_HEADER, "1");
        if let Some(cookie) = self.cookie() {
            req = req.header(header::COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        if let Some(body) = body {
            req = req.header(header::CONTENT_TYPE, "application/json").body(body);
        }
        let response =
            req.send().await.map_err(|e| ApiError::local(format!("Sem conexão com o servidor ({e})")))?;
        let status = response.status().as_u16();
        let cookies = set_cookies(response.headers());
        let text = response.text().await.map_err(|e| ApiError::local(format!("Resposta incompleta: {e}")))?;
        Ok((status, cookies, text))
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> ApiResult<T> {
        decode(self.call(Method::GET, path, None).await?)
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> ApiResult<T> {
        let body = serde_json::to_value(body).map_err(|e| ApiError::local(e.to_string()))?;
        decode(self.call(Method::POST, path, Some(&body)).await?)
    }
}

fn set_cookies(headers: &HeaderMap) -> Vec<String> {
    let values = headers.get_all(header::SET_COOKIE).iter();
    values.filter_map(|v| v.to_str().ok().map(str::to_owned)).collect()
}

/// `Some(None)` quando o servidor apaga a sessão; `None` para outros cookies.
fn session_cookie(set_cookie: &str) -> Option<Option<String>> {
    let (name, value) = set_cookie.split(';').next()?.split_once('=')?;
    (name.trim() == SESSION_COOKIE).then(|| (!value.is_empty()).then(|| value.to_owned()))
}

fn parse(status: u16, text: &str) -> ApiResult<Value> {
    if (200..300).contains(&status) {
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        return serde_json::from_str(text)
            .map_err(|e| ApiError { status, message: format!("Resposta inválida do servidor: {e}") });
    }
    // O relatório de saúde vem com 503 quando há um erro grave. É esse relatório que a tela mostra.
    if status == 503
        && let Ok(report) = serde_json::from_str::<Value>(text)
        && report.get("checks").is_some()
    {
        return Ok(report);
    }
    let message = match serde_json::from_str::<ApiErrorBody>(text) {
        Ok(body) => body.message,
        Err(_) => format!("Erro {status}: {}", text.chars().take(240).collect::<String>()),
    };
    Err(ApiError { status, message })
}

fn decode<T: DeserializeOwned>(value: Value) -> ApiResult<T> {
    serde_json::from_value(value).map_err(|e| ApiError::local(format!("Resposta inesperada do servidor: {e}")))
}

/// Codifica um valor de query string.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_session_cookie_is_kept() {
        assert_eq!(session_cookie("reelix_session=abc; Path=/; HttpOnly"), Some(Some("abc".into())));
        assert_eq!(session_cookie("reelix_session=; Max-Age=0"), Some(None));
        assert_eq!(session_cookie("other=abc; Path=/"), None);
    }

    #[test]
    fn errors_show_the_servers_message() {
        let e = parse(409, r#"{"error":"conflict","message":"já existe"}"#).unwrap_err();
        assert_eq!((e.status, e.message.as_str()), (409, "já existe"));
        assert_eq!(parse(204, "").unwrap(), Value::Null);
    }

    #[test]
    fn a_bad_health_report_is_still_a_report() {
        assert!(parse(503, r#"{"status":"error","checks":[]}"#).is_ok());
        assert!(parse(503, r#"{"error":"unavailable","message":"parado"}"#).is_err());
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("Amélie & cia"), "Am%C3%A9lie%20%26%20cia");
    }
}
