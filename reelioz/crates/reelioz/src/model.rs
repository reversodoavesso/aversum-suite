//! O que uma tela mostra, sem saber como é desenhada.

use axum::http::Method;
use kit::{IconName, Tone};
use reelix_api_types::library::MediaKind;
use reelix_api_types::providers::ProviderKind;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Movie,
    Series,
    Author,
    Book,
    Artist,
    Album,
    Radio,
}

impl Media {
    pub const ALL: [(Self, &str); 7] = [
        (Self::Movie, "Filmes"),
        (Self::Series, "Séries"),
        (Self::Author, "Autores"),
        (Self::Book, "Livros"),
        (Self::Artist, "Artistas"),
        (Self::Album, "Álbuns"),
        (Self::Radio, "Podcasts"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Movies,
    Episodes,
    Books,
    Albums,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settings {
    Metadata,
    Indexers,
    Definitions,
    Naming,
    Files,
    Books,
    Music,
    Radio,
    Direct,
    Requests,
    /// A aparência é uma só para todos os apps do Aversum Kit neste PC.
    Look,
}

impl Settings {
    pub const ALL: [(Self, &str); 11] = [
        (Self::Metadata, "Metadados"),
        (Self::Indexers, "Indexers"),
        (Self::Definitions, "Definições"),
        (Self::Naming, "Nomes"),
        (Self::Files, "Arquivos"),
        (Self::Books, "Livros"),
        (Self::Music, "Música"),
        (Self::Radio, "Podcasts"),
        (Self::Direct, "Downloads"),
        (Self::Requests, "Pedidos"),
        (Self::Look, "Aparência"),
    ];
}

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Dashboard,
    Movies,
    Movie(i64),
    Series,
    Show(i64),
    Season(i64, u32),
    Authors,
    Author(i64),
    Artists,
    Artist(i64),
    Album(i64),
    Radio,
    RadioShow(i64),
    Collections,
    Calendar,
    Wanted(Wanted, bool),
    Add(Media),
    Search,
    /// Releases para um item: a query da API e o título mostrado.
    Releases(String, String),
    Queue,
    History,
    Blocklist,
    Direct,
    Providers(ProviderKind),
    /// Tipos disponíveis para adicionar.
    Catalog(ProviderKind),
    Folders,
    /// Pastas ainda fora da biblioteca, numa pasta raiz.
    Import(i64),
    /// Arquivos para ligar a mão a um título: a query da API, com a pasta ou o download.
    Manual(String),
    /// De que filme ou série é o arquivo.
    Pick(Value, Media),
    PickSeason(Value, i64),
    Requests,
    Issues,
    Issue(i64),
    Profiles,
    Rules,
    Format(i64),
    /// Tipos de condição para adicionar a um formato personalizado.
    Condition(i64),
    Users,
    Settings(Settings),
    Tasks,
    Backups,
    Logs,
    About,
}

/// Como o campo de busca do topo age numa tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup {
    None,
    /// Filtra o que já está na tela, a cada tecla.
    Filter,
    /// Pergunta ao servidor quando se aperta Enter.
    Ask(&'static str),
}

impl Page {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Dashboard => "Painel",
            Self::Movies | Self::Movie(_) => "Filmes",
            Self::Series | Self::Show(_) | Self::Season(..) => "Séries",
            Self::Authors | Self::Author(_) => "Livros",
            Self::Artists | Self::Artist(_) | Self::Album(_) => "Música",
            Self::Radio | Self::RadioShow(_) => "Podcasts",
            Self::Collections => "Coleções",
            Self::Calendar => "Calendário",
            Self::Wanted(..) => "Faltando",
            Self::Add(_) => "Adicionar",
            Self::Search => "Buscar releases",
            Self::Releases(..) => "Releases",
            Self::Queue | Self::Manual(_) | Self::Pick(..) | Self::PickSeason(..) => "Fila",
            Self::Requests | Self::Issues | Self::Issue(_) => "Pedidos",
            Self::History => "Histórico",
            Self::Blocklist => "Bloqueados",
            Self::Direct => "Downloads diretos",
            Self::Providers(_) | Self::Catalog(_) => "Conexões",
            Self::Folders | Self::Import(_) => "Pastas",
            Self::Profiles | Self::Format(_) | Self::Condition(_) => "Perfis de qualidade",
            Self::Rules => "Regras",
            Self::Settings(_) => "Ajustes",
            Self::Tasks | Self::Users | Self::Backups | Self::Logs | Self::About => "Sistema",
        }
    }

    /// As telas que dividem um mesmo item do menu.
    pub fn tabs(&self) -> Vec<(&'static str, Page)> {
        match self {
            Self::Add(_) => Media::ALL.iter().map(|(m, name)| (*name, Self::Add(*m))).collect(),
            Self::Wanted(_, cutoff) => vec![
                ("Filmes", Self::Wanted(Wanted::Movies, *cutoff)),
                ("Episódios", Self::Wanted(Wanted::Episodes, *cutoff)),
                ("Livros", Self::Wanted(Wanted::Books, *cutoff)),
                ("Álbuns", Self::Wanted(Wanted::Albums, *cutoff)),
            ],
            Self::Queue | Self::History | Self::Blocklist => {
                vec![("Fila", Self::Queue), ("Histórico", Self::History), ("Bloqueados", Self::Blocklist)]
            }
            Self::Providers(_) => ProviderKind::ALL.iter().map(|k| (kind_name(*k), Self::Providers(*k))).collect(),
            Self::Settings(_) => Settings::ALL.iter().map(|(s, name)| (*name, Self::Settings(*s))).collect(),
            Self::Requests | Self::Issues => vec![("Pedidos", Self::Requests), ("Problemas", Self::Issues)],
            Self::Profiles | Self::Rules => vec![("Perfis", Self::Profiles), ("Regras", Self::Rules)],
            Self::Tasks | Self::Users | Self::Backups | Self::Logs | Self::About => vec![
                ("Tarefas", Self::Tasks),
                ("Contas", Self::Users),
                ("Backups", Self::Backups),
                ("Registro", Self::Logs),
                ("Sobre", Self::About),
            ],
            _ => Vec::new(),
        }
    }

    pub fn lookup(&self) -> Lookup {
        match self {
            Self::Add(_) => Lookup::Ask("Título, nome ou link, e Enter"),
            Self::Search => Lookup::Ask("Nome do release, e Enter"),
            Self::Movies
            | Self::Series
            | Self::Authors
            | Self::Artists
            | Self::Radio
            | Self::Collections
            | Self::Wanted(..)
            | Self::Releases(..)
            | Self::History
            | Self::Blocklist
            | Self::Catalog(_)
            | Self::Import(_)
            | Self::Manual(_)
            | Self::Pick(..)
            | Self::Requests
            | Self::Issues
            | Self::Logs => Lookup::Filter,
            _ => Lookup::None,
        }
    }

    /// Telas com trabalho em andamento se atualizam sozinhas.
    pub fn live(&self) -> bool {
        matches!(self, Self::Queue | Self::Requests | Self::Direct | Self::Tasks | Self::Dashboard)
    }
}

pub fn kind_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Indexer => "Indexers",
        ProviderKind::DownloadClient => "Clientes",
        ProviderKind::Notification => "Notificações",
        ProviderKind::MediaServer => "Servidores de mídia",
        ProviderKind::ImportList => "Listas",
    }
}

/// Um pedido que altera algo no servidor.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: Method,
    pub path: String,
    pub body: Option<Value>,
    pub done: String,
    /// Pergunta feita antes, quando não dá para desfazer.
    pub confirm: Option<String>,
    pub then: Option<Page>,
}

impl Call {
    pub fn new(method: Method, path: impl Into<String>, done: impl Into<String>) -> Self {
        Self { method, path: path.into(), body: None, done: done.into(), confirm: None, then: None }
    }

    pub fn post(path: impl Into<String>, done: impl Into<String>) -> Self {
        Self::new(Method::POST, path, done)
    }

    pub fn put(path: impl Into<String>, body: Value, done: impl Into<String>) -> Self {
        Self::new(Method::PUT, path, done).body(body)
    }

    pub fn delete(path: impl Into<String>, question: impl Into<String>, done: impl Into<String>) -> Self {
        Self { confirm: Some(question.into()), ..Self::new(Method::DELETE, path, done) }
    }

    pub fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }

    pub fn then(mut self, page: Page) -> Self {
        self.then = Some(page);
        self
    }
}

/// Um formulário a abrir. Alguns buscam opções no servidor antes.
#[derive(Clone, Debug)]
pub enum Ask {
    Add(Media, Value),
    EditMovie(i64),
    EditSeries(i64),
    EditAuthor(i64),
    EditArtist(i64),
    EditRadio(i64),
    Delete(String, String, Page),
    Provider(ProviderKind, String, Option<i64>),
    Folder(Media),
    ImportFolder { root: i64, path: String, media: Media },
    Profile(i64),
    ImportFormats,
    ReleaseRule(Option<i64>),
    DelayRule(i64),
    PathMapping(Option<i64>),
    Download,
    BackupSettings,
    Migrate,
    QueueRemove(i64),
    /// Pedir um filme ou uma série achados na busca.
    Request(Value),
    EditRequest(i64),
    /// O caminho do pedido e o título.
    Decline(String, String),
    Report(MediaKind, u32, String),
    Comment(i64),
    User(Option<i64>),
    /// O servidor de mídia e o nome dele.
    ImportUsers(i64, String),
    Format(Option<i64>),
    Condition { format: i64, kind: String, at: Option<usize> },
    Manual { item: Value, media: Media, id: i64, season: Option<u32> },
}

#[derive(Clone, Debug)]
pub enum Action {
    Go(Page),
    Call(Call),
    Ask(Ask),
    /// Escolhe uma pasta do computador e mostra os arquivos dela para importar.
    PickFolder,
    Logout,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub icon: IconName,
    pub label: String,
    pub action: Action,
}

pub fn tool(icon: IconName, label: impl Into<String>, action: Action) -> Tool {
    Tool { icon, label: label.into(), action }
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub title: String,
    pub detail: String,
    pub cover: Option<String>,
    pub icon: Option<IconName>,
    pub badges: Vec<(String, Tone)>,
    pub progress: Option<f32>,
    pub open: Option<Action>,
    pub tools: Vec<Tool>,
    /// Título de um grupo de linhas.
    pub heading: bool,
}

impl Row {
    pub fn new(icon: IconName, title: impl Into<String>) -> Self {
        Self { title: title.into(), icon: Some(icon), ..Self::default() }
    }

    pub fn heading(title: impl Into<String>) -> Self {
        Self { title: title.into(), heading: true, ..Self::default() }
    }

    pub fn detail(mut self, text: impl Into<String>) -> Self {
        self.detail = text.into();
        self
    }

    pub fn cover(mut self, url: Option<String>) -> Self {
        self.cover = url;
        self
    }

    pub fn badge(mut self, label: impl Into<String>, tone: Tone) -> Self {
        self.badges.push((label.into(), tone));
        self
    }

    /// Selo com o nome em português de um estado da API.
    pub fn state(self, name: &str) -> Self {
        let (label, tone) = crate::format::state(name);
        self.badge(label, tone)
    }

    pub fn open(mut self, page: Page) -> Self {
        self.open = Some(Action::Go(page));
        self
    }

    pub fn on_open(mut self, action: Action) -> Self {
        self.open = Some(action);
        self
    }

    pub fn tool(mut self, icon: IconName, label: impl Into<String>, action: Action) -> Self {
        self.tools.push(tool(icon, label, action));
        self
    }

    pub fn matches(&self, needle: &str) -> bool {
        needle.is_empty()
            || self.title.to_lowercase().contains(needle)
            || self.detail.to_lowercase().contains(needle)
            || self.badges.iter().any(|(b, _)| b.to_lowercase().contains(needle))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Card {
    pub title: String,
    pub badge: Option<(String, Tone)>,
    pub lines: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Head {
    pub title: String,
    pub detail: String,
    pub cover: Option<String>,
    pub overview: String,
    pub badges: Vec<(String, Tone)>,
}

#[derive(Clone, Debug, Default)]
pub struct Content {
    pub head: Option<Head>,
    pub note: String,
    pub cards: Vec<Card>,
    pub tools: Vec<Tool>,
    pub rows: Vec<Row>,
    /// Pode ser vista como capas lado a lado.
    pub covers: bool,
    pub form: Option<crate::form::Form>,
    /// Ícone, título e próximo passo quando não há linhas.
    pub empty: Option<(IconName, String, String)>,
}

impl Content {
    pub fn rows(rows: Vec<Row>) -> Self {
        Self { rows, ..Self::default() }
    }

    pub fn note(mut self, text: impl Into<String>) -> Self {
        self.note = text.into();
        self
    }

    pub fn tool(mut self, icon: IconName, label: impl Into<String>, action: Action) -> Self {
        self.tools.push(tool(icon, label, action));
        self
    }

    pub fn empty(mut self, icon: IconName, title: &str, next: &str) -> Self {
        self.empty = Some((icon, title.into(), next.into()));
        self
    }
}

/// Índices das linhas que combinam com o filtro. Um título de grupo só fica se sobrar algo nele.
pub fn filter(rows: &[Row], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    let mut out = Vec::with_capacity(rows.len());
    let mut heading = None;
    for (i, row) in rows.iter().enumerate() {
        if row.heading {
            heading = Some(i);
        } else if row.matches(&needle) {
            out.extend(heading.take());
            out.push(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering_keeps_only_groups_with_results() {
        let rows = vec![
            Row::heading("Hoje"),
            Row::new(IconName::File, "Duna"),
            Row::heading("Amanhã"),
            Row::new(IconName::File, "Tubarão").state("missing"),
        ];
        assert_eq!(filter(&rows, ""), [0, 1, 2, 3]);
        assert_eq!(filter(&rows, "TUBARÃO"), [2, 3]);
        assert_eq!(filter(&rows, "faltando"), [2, 3]);
        assert!(filter(&rows, "nada").is_empty());
    }

    #[test]
    fn every_tab_leads_back_to_the_same_tabs() {
        for page in [Page::Queue, Page::Tasks, Page::Profiles, Page::Add(Media::Movie), Page::Wanted(Wanted::Books, true)] {
            let tabs = page.tabs();
            assert!(tabs.iter().any(|(_, p)| *p == page));
            assert!(tabs.iter().all(|(_, p)| p.tabs() == tabs));
        }
    }
}
