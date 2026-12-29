//! Busca no servidor o que cada tela mostra. Nada aqui conhece a janela.

use axum::http::Method;
use std::time::Duration;

use chrono::{Days, Local, NaiveDate};
use kit::{IconName, Tone};
use reelix_api_types::books::{AuthorDto, AuthorLookupDto, BookDto, BookLookupDto};
use reelix_api_types::content::{BookFormat, ContentRootFolderDto};
use reelix_api_types::direct::{DirectDownload, DirectHealth};
use reelix_api_types::library::{
    CalendarEntryDto, CalendarKind, CollectionDto, EpisodeDto, ImportCandidateDto, LibraryStats, LookupResult, MediaKind,
    MovieDto, MovieFileDto, Paged, RootFolderDto, SeriesDto, WantedItemDto,
};
use reelix_api_types::migrate::MigrateRunDto;
use reelix_api_types::music::{AlbumDto, AlbumLookupDto, ArtistDto, ArtistLookupDto, TrackDto};
use reelix_api_types::pipeline::{BlocklistDto, GrabRequest, HistoryDto, PendingReleaseDto, QueueItemDto, ReleaseDto};
use reelix_api_types::profiles::{CustomFormat, DelayProfile, QualityProfile, ReleaseProfile};
use reelix_api_types::providers::{
    IndexerSearchResponse, ProviderDto, ProviderKind, ProviderSchemaDto, RemotePathMappingDto, TagDto,
};
use reelix_api_types::radio::{RadioShowDto, RadioShowEpisodesDto, RadioShowHitDto};
use reelix_api_types::system::{BackupsOverview, LogLevel, LogsDto};
use reelix_api_types::{HealthLevel, HealthReport, SystemStatus, TaskDto};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::api::{Api, ApiResult, encode};
use crate::format::{date, duration, join, moment, size, wire};
use crate::model::{Action, Ask, Call, Card, Content, Head, Media, Page, Row, Tool, Wanted, kind_name, tool};
use crate::{custom, manual, people};

/// Quantos dias o calendário mostra antes e depois de hoje.
const CALENDAR: (u64, u64) = (7, 60);

pub async fn load(api: &Api, page: &Page, query: &str) -> ApiResult<Content> {
    match page {
        Page::Dashboard => dashboard(api).await,
        Page::Movies => movies(api).await,
        Page::Movie(id) => movie(api, *id).await,
        Page::Series => series(api).await,
        Page::Show(id) => show(api, *id).await,
        Page::Season(id, number) => season(api, *id, *number).await,
        Page::Authors => authors(api).await,
        Page::Author(id) => author(api, *id).await,
        Page::Artists => artists(api).await,
        Page::Artist(id) => artist(api, *id).await,
        Page::Album(id) => album(api, *id).await,
        Page::Radio => radio(api).await,
        Page::RadioShow(id) => radio_show(api, *id).await,
        Page::Collections => collections(api).await,
        Page::Calendar => calendar(api).await,
        Page::Wanted(kind, cutoff) => wanted(api, *kind, *cutoff).await,
        Page::Add(media) => add(api, *media, query.trim()).await,
        Page::Search => search(api, query.trim()).await,
        Page::Releases(path, title) => releases(api, path, title).await,
        Page::Queue => queue(api).await,
        Page::History => history(api).await,
        Page::Blocklist => blocklist(api).await,
        Page::Direct => direct(api).await,
        Page::Providers(kind) => providers(api, *kind).await,
        Page::Catalog(kind) => catalog(api, *kind).await,
        Page::Folders => folders(api).await,
        Page::Import(root) => import(api, *root).await,
        Page::Profiles => profiles(api).await,
        Page::Rules => rules(api).await,
        Page::Format(id) => custom::format(api, *id).await,
        Page::Condition(id) => Ok(custom::kinds(*id)),
        Page::Manual(query) => manual::files(api, query).await,
        Page::Pick(item, media) => manual::pick(api, item, *media).await,
        Page::PickSeason(item, id) => manual::seasons(api, item, *id).await,
        Page::Requests => people::requests(api).await,
        Page::Issues => people::issues(api).await,
        Page::Issue(id) => people::issue(api, *id).await,
        Page::Users => people::users(api).await,
        // A aparência é do app, não do servidor: a janela desenha o painel do kit.
        Page::Settings(crate::model::Settings::Look) => Ok(Content::default()),
        Page::Settings(which) => {
            Ok(Content { form: Some(crate::forms::settings(api, *which).await?), ..Content::default() })
        }
        Page::Tasks => tasks(api).await,
        Page::Backups => backups(api).await,
        Page::Logs => logs(api).await,
        Page::About => about(api).await,
    }
}

/// Todas as páginas de uma lista.
pub async fn all<T: DeserializeOwned>(api: &Api, path: &str) -> ApiResult<Vec<T>> {
    let sep = if path.contains('?') { '&' } else { '?' };
    let mut items = Vec::new();
    for page in 1.. {
        let part: Paged<T> = api.get(&format!("{path}{sep}page={page}&page_size=500")).await?;
        let empty = part.items.is_empty();
        items.extend(part.items);
        if empty || items.len() as u64 >= part.total {
            break;
        }
    }
    Ok(items)
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn year(y: Option<i32>) -> String {
    y.map(|y| y.to_string()).unwrap_or_default()
}

fn monitor(on: bool, path: String, body: impl Fn(bool) -> Value) -> Tool {
    let (icon, label, done) = if on {
        (IconName::Bookmark, "Parar de monitorar", "Não será mais monitorado.")
    } else {
        (IconName::EyeOff, "Monitorar", "Agora está monitorado.")
    };
    tool(icon, label, Action::Call(Call::put(path, body(!on), done)))
}

fn report(kind: MediaKind, tmdb_id: u32, title: &str) -> Tool {
    tool(IconName::TriangleAlert, "Relatar problema", Action::Ask(Ask::Report(kind, tmdb_id, title.into())))
}

fn search_call(body: Value) -> Action {
    Action::Call(Call::post("/search", "Busca automática iniciada.").body(body))
}

fn missing(row: Row, monitored: bool, has_file: bool) -> Row {
    row.state(match (has_file, monitored) {
        (true, _) => "downloaded",
        (false, true) => "missing",
        (false, false) => "unmonitored",
    })
}

// ---------- Painel ----------

async fn dashboard(api: &Api) -> ApiResult<Content> {
    let (status, health, stats, queue) = tokio::join!(
        api.get::<SystemStatus>("/system/status"),
        api.get::<HealthReport>("/system/health"),
        api.get::<LibraryStats>("/library/stats"),
        api.get::<Paged<QueueItemDto>>("/queue?page_size=5"),
    );
    let (status, health, stats, queue) = (status?, health?, stats?, queue?);
    let level = |l: HealthLevel| match l {
        HealthLevel::Ok => ("Tudo certo".to_owned(), Tone::Success),
        HealthLevel::Warning => ("Avisos".to_owned(), Tone::Warning),
        HealthLevel::Error => ("Erros".to_owned(), Tone::Danger),
    };
    let line = |a: &str, b: String| (a.to_owned(), b);
    let cards = vec![
        Card {
            title: "Filmes".into(),
            badge: None,
            lines: vec![
                line("Total", stats.movies.total.to_string()),
                line("Na biblioteca", stats.movies.with_file.to_string()),
                line("Faltando", stats.movies.missing.to_string()),
                line("Em disco", size(stats.movies.size_on_disk)),
            ],
        },
        Card {
            title: "Séries".into(),
            badge: None,
            lines: vec![
                line("Total", stats.series.total.to_string()),
                line("Episódios na biblioteca", stats.series.episodes_with_file.to_string()),
                line("Episódios faltando", stats.series.missing_episodes.to_string()),
                line("Em disco", size(stats.series.size_on_disk)),
            ],
        },
        Card {
            title: "Servidor".into(),
            badge: Some(level(health.status)),
            lines: vec![
                line("Versão", status.version),
                line("Ativo há", duration(status.uptime_secs)),
                line("Banco", status.database),
                line("Fila", queue.total.to_string()),
            ],
        },
    ];

    let mut rows = Vec::new();
    let problems: Vec<_> = health.checks.iter().filter(|c| c.level != HealthLevel::Ok).collect();
    if !problems.is_empty() {
        rows.push(Row::heading("Precisa de atenção"));
        rows.extend(problems.into_iter().map(|c| {
            let (label, tone) = level(c.level);
            Row::new(IconName::TriangleAlert, crate::format::health(&c.message)).badge(label, tone)
        }));
    }
    if !queue.items.is_empty() {
        rows.push(Row::heading("Baixando agora"));
        rows.extend(queue.items.iter().map(|q| queue_row(q).open(Page::Queue)));
    }
    if !stats.recently_added.is_empty() {
        rows.push(Row::heading("Adicionados há pouco"));
        rows.extend(stats.recently_added.into_iter().map(|r| {
            let page = if r.kind == MediaKind::Movie { Page::Movie(r.id) } else { Page::Show(r.id) };
            Row::new(IconName::Video, r.title)
                .detail(join([year(r.year), moment(r.added)]))
                .cover(r.poster)
                .open(page)
        }));
    }
    if !stats.root_folders.is_empty() {
        rows.push(Row::heading("Armazenamento"));
        rows.extend(stats.root_folders.into_iter().map(|f| space(&f.path, f.free_space, f.total_space).open(Page::Folders)));
    }
    Ok(Content { cards, ..Content::rows(rows) })
}

fn space(path: &str, free: Option<u64>, total: Option<u64>) -> Row {
    let mut row = Row::new(IconName::HardDrive, path);
    if let (Some(free), Some(total)) = (free, total) {
        row.detail = format!("{} livres de {}", size(free), size(total));
        if total > 0 {
            row.progress = Some(1. - free as f32 / total as f32);
        }
    }
    row
}

// ---------- Filmes e séries ----------

async fn movies(api: &Api) -> ApiResult<Content> {
    let list: Vec<MovieDto> = all(api, "/movies?sort=title&dir=asc").await?;
    let note = count(list.len(), "filme", "filmes");
    let rows = list
        .into_iter()
        .map(|m| {
            let on_disk = if m.has_file { size(m.size_on_disk) } else { String::new() };
            let row = Row::new(IconName::Video, m.title)
                .detail(join([year(m.year), m.studio.unwrap_or_default(), on_disk]))
                .cover(m.images.poster)
                .open(Page::Movie(m.id));
            missing(row, m.monitored, m.has_file)
        })
        .collect();
    let mut content = Content::rows(rows)
        .note(note)
        .tool(IconName::Plus, "Adicionar filme", Action::Go(Page::Add(Media::Movie)))
        .empty(IconName::Video, "Nenhum filme ainda", "Use Adicionar para procurar um filme pelo nome.");
    content.covers = true;
    Ok(content)
}

async fn movie(api: &Api, id: i64) -> ApiResult<Content> {
    let m: MovieDto = api.get(&format!("/movies/{id}")).await?;
    let files: Vec<MovieFileDto> = api.get(&format!("/movies/{id}/files")).await?;
    let mut badges = vec![crate::format::state(&wire(&m.status))];
    badges.push(crate::format::state(if m.has_file {
        "downloaded"
    } else if m.monitored {
        "missing"
    } else {
        "unmonitored"
    }));
    let head = Head {
        detail: join([
            year(m.year),
            m.runtime_minutes.map(|r| duration(u64::from(r) * 60)).unwrap_or_default(),
            m.certification.unwrap_or_default(),
            m.genres.join(", "),
            if m.ratings.vote_count > 0 { format!("{:.1}/10", m.ratings.vote_average) } else { String::new() },
        ]),
        cover: m.images.poster,
        overview: m.overview.unwrap_or_default(),
        badges,
        title: m.title.clone(),
    };
    let mut rows = vec![Row::heading("Arquivos")];
    rows.extend(files.into_iter().map(|f| {
        let f = f.file;
        Row::new(IconName::FileVideoCamera, f.relative_path)
            .detail(join([f.quality_name, size(f.size), f.release_group.unwrap_or_default(), f.custom_formats.join(", ")]))
            .tool(
                IconName::Trash,
                "Apagar arquivo",
                Action::Call(Call::delete(
                    format!("/moviefiles/{}", f.id),
                    "Apagar este arquivo do disco?",
                    "Arquivo apagado.",
                )),
            )
    }));
    if rows.len() == 1 {
        rows.push(Row::new(IconName::File, "Nenhum arquivo na biblioteca").detail(&m.path));
    }
    if !m.cast.is_empty() {
        rows.push(Row::heading("Elenco"));
        rows.extend(m.cast.into_iter().map(|c| {
            Row::new(IconName::User, c.name).detail(c.character.unwrap_or_default()).cover(c.profile_url)
        }));
    }
    let mut content = Content::rows(rows)
        .tool(IconName::Search, "Buscar automaticamente", search_call(json!({"kind": "movie", "ids": [id]})))
        .tool(
            IconName::ListFilter,
            "Escolher release",
            Action::Go(Page::Releases(format!("movie_id={id}"), m.title.clone())),
        );
    content.tools.push(monitor(m.monitored, format!("/movies/{id}"), |on| json!({"monitored": on})));
    content = item_tools(content, "movies", id, Ask::EditMovie(id));
    content.tools.push(rename("movie", id));
    content.tools.push(report(MediaKind::Movie, m.tmdb_id, &m.title));
    content.tools.push(tool(
        IconName::Trash,
        "Excluir",
        Action::Ask(Ask::Delete(m.title, format!("/movies/{id}"), Page::Movies)),
    ));
    content.head = Some(head);
    Ok(content)
}

fn item_tools(content: Content, kind: &str, id: i64, edit: Ask) -> Content {
    content
        .tool(
            IconName::RefreshCw,
            "Atualizar dados",
            Action::Call(Call::post(format!("/{kind}/{id}/refresh"), "Atualização na fila.")),
        )
        .tool(
            IconName::FolderSync,
            "Reler a pasta",
            Action::Call(Call::post(format!("/{kind}/{id}/rescan"), "Leitura da pasta na fila.")),
        )
        .tool(IconName::Pencil, "Editar", Action::Ask(edit))
}

fn rename(kind: &str, id: i64) -> Tool {
    let mut call = Call::post("/rename", "Renomeação na fila.").body(json!({"kind": kind, "ids": [id]}));
    call.confirm = Some("Renomear os arquivos no disco conforme os modelos de nome dos Ajustes?".into());
    tool(IconName::FilePen, "Renomear arquivos", Action::Call(call))
}

async fn series(api: &Api) -> ApiResult<Content> {
    let list: Vec<SeriesDto> = all(api, "/series?sort=title&dir=asc").await?;
    let note = count(list.len(), "série", "séries");
    let rows = list
        .into_iter()
        .map(|s| {
            let st = &s.statistics;
            let mut row = Row::new(IconName::Monitor, s.title)
                .detail(join([
                    year(s.year),
                    s.network.unwrap_or_default(),
                    format!("{}/{} episódios", st.episode_file_count, st.episode_count),
                    if st.size_on_disk > 0 { size(st.size_on_disk) } else { String::new() },
                ]))
                .cover(s.images.poster)
                .state(&wire(&s.status))
                .open(Page::Show(s.id));
            if st.episode_count > 0 {
                row.progress = Some(st.episode_file_count as f32 / st.episode_count as f32);
            }
            row
        })
        .collect();
    let mut content = Content::rows(rows)
        .note(note)
        .tool(IconName::Plus, "Adicionar série", Action::Go(Page::Add(Media::Series)))
        .empty(IconName::Monitor, "Nenhuma série ainda", "Use Adicionar para procurar uma série pelo nome.");
    content.covers = true;
    Ok(content)
}

fn season_name(number: u32) -> String {
    if number == 0 { "Especiais".into() } else { format!("Temporada {number}") }
}

async fn show(api: &Api, id: i64) -> ApiResult<Content> {
    let s: SeriesDto = api.get(&format!("/series/{id}")).await?;
    let mut rows = vec![Row::heading("Temporadas")];
    let mut seasons = s.seasons;
    seasons.sort_by_key(|x| std::cmp::Reverse(x.season_number));
    rows.extend(seasons.into_iter().map(|x| {
        let (n, st) = (x.season_number, &x.statistics);
        let mut row = Row::new(IconName::Layers, season_name(n))
            .detail(join([
                format!("{}/{} episódios", st.episode_file_count, st.episode_count),
                if st.size_on_disk > 0 { size(st.size_on_disk) } else { String::new() },
                st.next_airing.map(|d| format!("próximo em {}", date(d))).unwrap_or_default(),
            ]))
            .cover(x.poster)
            .open(Page::Season(id, n))
            .tool(
                IconName::Search,
                "Buscar temporada",
                search_call(json!({"kind": "season", "ids": [id], "season": n})),
            )
            .tool(
                IconName::ListFilter,
                "Escolher release",
                Action::Go(Page::Releases(
                    format!("series_id={id}&season={n}"),
                    format!("{}, {}", s.title, season_name(n).to_lowercase()),
                )),
            );
        row.tools.push(monitor(x.monitored, "/seasons/monitor".into(), |on| {
            json!({"series_id": id, "season_number": n, "monitored": on, "include_episodes": true})
        }));
        if st.episode_count > 0 {
            row.progress = Some(st.episode_file_count as f32 / st.episode_count as f32);
        }
        row
    }));
    let mut content = Content::rows(rows)
        .tool(IconName::Search, "Buscar o que falta", search_call(json!({"kind": "series", "ids": [id]})));
    content.tools.push(monitor(s.monitored, format!("/series/{id}"), |on| json!({"monitored": on})));
    content = item_tools(content, "series", id, Ask::EditSeries(id));
    content.tools.push(rename("series", id));
    if let Some(tmdb) = s.tmdb_id {
        content.tools.push(report(MediaKind::Series, tmdb, &s.title));
    }
    content.tools.push(tool(
        IconName::Trash,
        "Excluir",
        Action::Ask(Ask::Delete(s.title.clone(), format!("/series/{id}"), Page::Series)),
    ));
    content.head = Some(Head {
        title: s.title,
        detail: join([
            year(s.year),
            s.network.unwrap_or_default(),
            s.certification.unwrap_or_default(),
            s.genres.join(", "),
            s.next_airing.map(|d| format!("próximo episódio em {}", date(d))).unwrap_or_default(),
        ]),
        cover: s.images.poster,
        overview: s.overview.unwrap_or_default(),
        badges: vec![crate::format::state(&wire(&s.status))],
    });
    Ok(content)
}

async fn season(api: &Api, id: i64, number: u32) -> ApiResult<Content> {
    let (of_series, of_episodes) = (format!("/series/{id}"), format!("/series/{id}/episodes?season={number}"));
    let (s, episodes) =
        tokio::join!(api.get::<SeriesDto>(&of_series), api.get::<Vec<EpisodeDto>>(&of_episodes));
    let (s, episodes) = (s?, episodes?);
    let today = Local::now().date_naive();
    let rows = episodes
        .into_iter()
        .map(|e| {
            let title = e.title.unwrap_or_else(|| "Sem título".into());
            let code = format!("S{:02}E{:02}", e.season_number, e.episode_number);
            let mut row = Row::new(IconName::Play, format!("{}. {title}", e.episode_number)).detail(join([
                e.air_date.map(date).unwrap_or_else(|| "Sem data".into()),
                e.episode_file.as_ref().map(|f| join([f.file.quality_name.clone(), size(f.file.size)])).unwrap_or_default(),
            ]));
            row = if !e.has_file && e.air_date.is_none_or(|d| d > today) {
                row.state("upcoming")
            } else {
                missing(row, e.monitored, e.has_file)
            };
            row = row
                .tool(IconName::Search, "Buscar episódio", search_call(json!({"kind": "episode", "ids": [e.id]})))
                .tool(
                    IconName::ListFilter,
                    "Escolher release",
                    Action::Go(Page::Releases(format!("episode_id={}", e.id), format!("{} {code}", s.title))),
                );
            row.tools.push(monitor(e.monitored, "/episodes/monitor".into(), |on| {
                json!({"episode_ids": [e.id], "monitored": on})
            }));
            if let Some(file) = e.episode_file_id {
                row = row.tool(
                    IconName::Trash,
                    "Apagar arquivo",
                    Action::Call(Call::delete(
                        format!("/episodefiles/{file}"),
                        "Apagar este arquivo do disco?",
                        "Arquivo apagado.",
                    )),
                );
            }
            row
        })
        .collect();
    let mut content = Content::rows(rows).empty(IconName::Layers, "Sem episódios", "Atualize os dados da série.");
    content.head = Some(Head { title: s.title, detail: season_name(number), ..Head::default() });
    Ok(content)
}

async fn collections(api: &Api) -> ApiResult<Content> {
    let list: Vec<CollectionDto> = api.get("/collections").await?;
    let mut rows = Vec::new();
    for c in list {
        rows.push(Row::heading(format!("{} ({} faltando)", c.title, c.missing_movies)));
        rows.extend(c.movies.into_iter().map(|m| {
            let row = Row::new(IconName::Video, m.title.clone()).detail(year(m.year)).cover(m.poster);
            match m.movie_id {
                Some(id) => missing(row.open(Page::Movie(id)), m.monitored, m.has_file),
                None => row.state("not_requested").tool(
                    IconName::Plus,
                    "Adicionar",
                    Action::Ask(Ask::Add(Media::Movie, json!({"tmdb_id": m.tmdb_id, "title": m.title}))),
                ),
            }
        }));
    }
    Ok(Content::rows(rows).empty(
        IconName::Layers,
        "Nenhuma coleção",
        "Coleções aparecem quando um filme da biblioteca faz parte de uma.",
    ))
}

// ---------- Livros ----------

async fn authors(api: &Api) -> ApiResult<Content> {
    let list: Vec<AuthorDto> = all(api, "/authors?sort=name").await?;
    let note = count(list.len(), "autor", "autores");
    let rows = list
        .into_iter()
        .map(|a| {
            let st = &a.statistics;
            Row::new(IconName::User, a.name)
                .detail(join([
                    count(st.book_count as usize, "livro", "livros"),
                    format!("{} e-books, {} audiolivros", st.ebook_file_count, st.audiobook_file_count),
                    if st.size_on_disk > 0 { size(st.size_on_disk) } else { String::new() },
                ]))
                .cover(a.images.poster)
                .open(Page::Author(a.id))
        })
        .collect();
    let mut content = Content::rows(rows)
        .note(note)
        .tool(IconName::Plus, "Adicionar autor", Action::Go(Page::Add(Media::Author)))
        .tool(IconName::FilePlus, "Adicionar livro", Action::Go(Page::Add(Media::Book)))
        .empty(IconName::Library, "Nenhum autor ainda", "Use Adicionar para procurar um autor ou um livro.");
    content.covers = true;
    Ok(content)
}

fn book_row(b: BookDto) -> Row {
    let title = b.title.clone();
    let mut row = Row::new(IconName::Library, b.title)
        .detail(join([
            b.author_name,
            year(b.year),
            b.series.first().map(|s| join([s.title.clone(), s.position.clone().unwrap_or_default()])).unwrap_or_default(),
        ]))
        .cover(b.images.poster);
    let formats = [
        (BookFormat::Ebook, "E-book", b.monitored_ebook, b.ebook_file.is_some(), IconName::FileText),
        (BookFormat::Audiobook, "Audiolivro", b.monitored_audiobook, b.audiobook_file.is_some(), IconName::Headphones),
    ];
    for (format, label, monitored, has_file, icon) in formats {
        let wire = wire(&format);
        if has_file {
            row = row.badge(label, Tone::Success);
        } else if monitored {
            row = row.badge(format!("{label} faltando"), Tone::Warning);
            row = row.tool(
                icon,
                format!("Escolher release ({})", label.to_lowercase()),
                Action::Go(Page::Releases(format!("book_id={}&book_format={wire}", b.id), title.clone())),
            );
        }
        let (text, done) = if monitored {
            (format!("Parar de monitorar {}", label.to_lowercase()), "Não será mais monitorado.")
        } else {
            (format!("Monitorar {}", label.to_lowercase()), "Agora está monitorado.")
        };
        row = row.tool(
            if monitored { IconName::Bookmark } else { IconName::EyeOff },
            text,
            Action::Call(Call::put(
                "/books/monitor",
                json!({"book_ids": [b.id], "format": wire, "monitored": !monitored}),
                done,
            )),
        );
    }
    row.tool(
        IconName::Search,
        "Buscar automaticamente",
        Action::Call(Call::post("/books/search", "Busca automática iniciada.").body(json!({"kind": "item", "ids": [b.id]}))),
    )
}

async fn author(api: &Api, id: i64) -> ApiResult<Content> {
    let a: AuthorDto = api.get(&format!("/authors/{id}")).await?;
    let books: Vec<BookDto> = all(api, &format!("/books?author_id={id}")).await?;
    let mut content = Content::rows(books.into_iter().map(book_row).collect())
        .tool(
            IconName::Search,
            "Buscar o que falta",
            Action::Call(
                Call::post("/books/search", "Busca automática iniciada.").body(json!({"kind": "parent", "ids": [id]})),
            ),
        )
        .empty(IconName::Library, "Nenhum livro", "Atualize os dados do autor.");
    content.tools.push(monitor(a.monitored, format!("/authors/{id}"), |on| json!({"monitored": on})));
    content = item_tools(content, "authors", id, Ask::EditAuthor(id));
    content.tools.push(tool(
        IconName::Trash,
        "Excluir",
        Action::Ask(Ask::Delete(a.name.clone(), format!("/authors/{id}"), Page::Authors)),
    ));
    content.head = Some(Head {
        title: a.name,
        detail: join([a.birth_date.unwrap_or_default(), count(a.statistics.book_count as usize, "livro", "livros")]),
        cover: a.images.poster,
        overview: a.overview.unwrap_or_default(),
        badges: Vec::new(),
    });
    Ok(content)
}

// ---------- Música ----------

async fn artists(api: &Api) -> ApiResult<Content> {
    let list: Vec<ArtistDto> = all(api, "/artists?sort=name").await?;
    let note = count(list.len(), "artista", "artistas");
    let rows = list
        .into_iter()
        .map(|a| {
            let st = &a.statistics;
            let mut row = Row::new(IconName::Mic, a.name)
                .detail(join([
                    count(st.album_count as usize, "álbum", "álbuns"),
                    format!("{}/{} faixas", st.track_file_count, st.track_count),
                    a.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", "),
                ]))
                .cover(a.images.poster)
                .open(Page::Artist(a.id));
            if st.track_count > 0 {
                row.progress = Some(st.track_file_count as f32 / st.track_count as f32);
            }
            row
        })
        .collect();
    let mut content = Content::rows(rows)
        .note(note)
        .tool(IconName::Plus, "Adicionar artista", Action::Go(Page::Add(Media::Artist)))
        .tool(IconName::Disc3, "Adicionar álbum", Action::Go(Page::Add(Media::Album)))
        .empty(IconName::Music, "Nenhum artista ainda", "Use Adicionar para procurar um artista ou um álbum.");
    content.covers = true;
    Ok(content)
}

fn album_row(a: AlbumDto) -> Row {
    let st = &a.statistics;
    let complete = st.track_count > 0 && st.track_file_count >= st.track_count;
    let mut row = Row::new(IconName::Disc3, a.title.clone())
        .detail(join([
            a.artist_name.clone(),
            a.release_date.map(date).unwrap_or_default(),
            wire(&a.album_type),
            format!("{}/{} faixas", st.track_file_count, st.track_count),
        ]))
        .cover(a.images.poster)
        .open(Page::Album(a.id));
    row = missing(row, a.monitored, complete);
    row = album_tools(row, a.id, &format!("{} - {}", a.artist_name, a.title));
    row.tools.push(monitor(a.monitored, format!("/albums/{}", a.id), |on| json!({"monitored": on})));
    row
}

fn album_tools(row: Row, id: i64, title: &str) -> Row {
    row.tool(
        IconName::Search,
        "Buscar automaticamente",
        Action::Call(Call::post(format!("/albums/{id}/search"), "Busca automática iniciada.")),
    )
    .tool(
        IconName::ListFilter,
        "Escolher release",
        Action::Go(Page::Releases(format!("album_id={id}"), title.to_owned())),
    )
}

async fn artist(api: &Api, id: i64) -> ApiResult<Content> {
    let a: ArtistDto = api.get(&format!("/artists/{id}")).await?;
    let albums: Vec<AlbumDto> = all(api, &format!("/albums?artist_id={id}")).await?;
    let mut content = Content::rows(albums.into_iter().map(album_row).collect())
        .tool(
            IconName::Search,
            "Buscar o que falta",
            Action::Call(
                Call::post("/music/search", "Busca automática iniciada.").body(json!({"kind": "parent", "ids": [id]})),
            ),
        )
        .empty(IconName::Disc3, "Nenhum álbum", "Atualize os dados do artista.");
    content.tools.push(monitor(a.monitored, format!("/artists/{id}"), |on| json!({"monitored": on})));
    content = item_tools(content, "artists", id, Ask::EditArtist(id));
    content.tools.push(tool(
        IconName::Trash,
        "Excluir",
        Action::Ask(Ask::Delete(a.name.clone(), format!("/artists/{id}"), Page::Artists)),
    ));
    content.head = Some(Head {
        title: a.name,
        detail: join([a.country.unwrap_or_default(), a.genres.join(", ")]),
        cover: a.images.poster,
        overview: a.overview.unwrap_or_default(),
        badges: Vec::new(),
    });
    Ok(content)
}

async fn album(api: &Api, id: i64) -> ApiResult<Content> {
    let a: AlbumDto = api.get(&format!("/albums/{id}")).await?;
    let tracks: Vec<TrackDto> = api.get(&format!("/tracks?album_id={id}")).await?;
    let rows = tracks
        .into_iter()
        .map(|t| {
            let row = Row::new(IconName::Music, format!("{}-{:02}. {}", t.disc_number, t.track_number, t.title)).detail(join([
                t.duration_ms.map(|d| duration(d / 1000)).unwrap_or_default(),
                t.track_file.as_ref().map(|f| join([f.quality_name.clone(), size(f.size)])).unwrap_or_default(),
            ]));
            missing(row, a.monitored, t.track_file_id.is_some())
        })
        .collect();
    let tools = album_tools(Row::default(), id, &format!("{} - {}", a.artist_name, a.title)).tools;
    let mut content = Content::rows(rows).empty(IconName::Music, "Sem faixas", "Atualize os dados do artista.");
    content.tools = tools;
    content.tools.push(monitor(a.monitored, format!("/albums/{id}"), |on| json!({"monitored": on})));
    content.tools.push(tool(
        IconName::Trash,
        "Excluir",
        Action::Ask(Ask::Delete(a.title.clone(), format!("/albums/{id}"), Page::Artist(a.artist_id))),
    ));
    content.head = Some(Head {
        title: a.title,
        detail: join([a.artist_name, a.release_date.map(date).unwrap_or_default(), a.genres.join(", ")]),
        cover: a.images.poster,
        ..Head::default()
    });
    Ok(content)
}

// ---------- Podcasts ----------

async fn radio(api: &Api) -> ApiResult<Content> {
    let list: Vec<RadioShowDto> = all(api, "/radio/shows").await?;
    let note = count(list.len(), "programa", "programas");
    let rows = list
        .into_iter()
        .map(|s| {
            let st = &s.statistics;
            Row::new(IconName::Mic, s.title)
                .detail(join([
                    s.station_name.or(s.author).unwrap_or_default(),
                    format!("{}/{} episódios", st.in_library_count, st.episode_count),
                ]))
                .cover(s.artwork_url)
                .badge(format!("{} faltando", st.wanted_count), if st.wanted_count > 0 { Tone::Warning } else { Tone::Neutral })
                .open(Page::RadioShow(s.id))
        })
        .collect();
    let mut content = Content::rows(rows)
        .note(note)
        .tool(IconName::Plus, "Adicionar programa", Action::Go(Page::Add(Media::Radio)))
        .empty(IconName::Mic, "Nenhum podcast ainda", "Use Adicionar para procurar um programa ou colar o link do feed.");
    content.covers = true;
    Ok(content)
}

async fn radio_show(api: &Api, id: i64) -> ApiResult<Content> {
    let (of_show, of_episodes) = (format!("/radio/shows/{id}"), format!("/radio/shows/{id}/episodes"));
    let (s, list) =
        tokio::join!(api.get::<RadioShowDto>(&of_show), api.get::<RadioShowEpisodesDto>(&of_episodes));
    let (s, list) = (s?, list?);
    let mut rows = Vec::new();
    for group in list.series {
        rows.push(Row::heading(group.title.unwrap_or_else(|| season_name(group.number.unwrap_or(0)))));
        rows.extend(list.episodes.iter().filter(|e| e.series_id == group.id).map(|e| {
            let mut row = Row::new(IconName::Mic, &e.title)
                .detail(join([
                    e.first_broadcast.map(moment).unwrap_or_default(),
                    e.duration_secs.map(|d| duration(u64::from(d))).unwrap_or_default(),
                ]))
                .state(&wire(&e.status))
                .tool(
                    IconName::Search,
                    "Buscar episódio",
                    Action::Call(Call::post(format!("/radio/episodes/{}/search", e.id), "Busca automática iniciada.")),
                );
            row.tools.push(monitor(e.monitored, format!("/radio/episodes/{}", e.id), |on| json!({"monitored": on})));
            row
        }));
    }
    let mut content = Content::rows(rows)
        .tool(
            IconName::Search,
            "Buscar o que falta",
            Action::Call(Call::post(format!("/radio/shows/{id}/search"), "Busca automática iniciada.")),
        )
        .tool(
            IconName::RefreshCw,
            "Atualizar dados",
            Action::Call(Call::post(format!("/radio/shows/{id}/refresh"), "Atualização na fila.")),
        )
        .tool(IconName::Pencil, "Editar", Action::Ask(Ask::EditRadio(id)))
        .tool(
            IconName::Trash,
            "Excluir",
            Action::Call(
                Call::delete(format!("/radio/shows/{id}"), format!("Tirar \"{}\" da biblioteca?", s.title), "Programa excluído.")
                    .then(Page::Radio),
            ),
        )
        .empty(IconName::Mic, "Sem episódios", "Atualize os dados do programa.");
    content.head = Some(Head {
        title: s.title,
        detail: join([s.station_name.unwrap_or_default(), s.author.unwrap_or_default()]),
        cover: s.artwork_url,
        overview: s.synopsis.unwrap_or_default(),
        badges: Vec::new(),
    });
    Ok(content)
}

// ---------- Calendário e faltando ----------

fn day_name(day: NaiveDate, today: NaiveDate) -> String {
    match (day - today).num_days() {
        -1 => "Ontem".into(),
        0 => "Hoje".into(),
        1 => "Amanhã".into(),
        _ => {
            use chrono::Datelike;
            const DAYS: [&str; 7] = ["Segunda", "Terça", "Quarta", "Quinta", "Sexta", "Sábado", "Domingo"];
            format!("{}, {}", DAYS[day.weekday().num_days_from_monday() as usize], date(day))
        }
    }
}

async fn calendar(api: &Api) -> ApiResult<Content> {
    let today = Local::now().date_naive();
    let start = today.checked_sub_days(Days::new(CALENDAR.0)).unwrap_or(today);
    let end = today.checked_add_days(Days::new(CALENDAR.1)).unwrap_or(today);
    let mut list: Vec<CalendarEntryDto> = api.get(&format!("/calendar?start={start}&end={end}&unmonitored=true")).await?;
    list.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.title.cmp(&b.title)));
    let mut rows = Vec::new();
    let mut day = None;
    for e in list {
        if day != Some(e.date) {
            day = Some(e.date);
            rows.push(Row::heading(day_name(e.date, today)));
        }
        let episode = match (e.season_number, e.episode_number) {
            (Some(s), Some(n)) => format!("S{s:02}E{n:02}"),
            _ => String::new(),
        };
        let kind = if e.kind == CalendarKind::Movie { crate::format::state(&wire(&e.release_kind)).0 } else { String::new() };
        let mut row = Row::new(if e.kind == CalendarKind::Movie { IconName::Video } else { IconName::Monitor }, e.title)
            .detail(join([episode, e.episode_title.unwrap_or_default(), kind, e.network.unwrap_or_default()]))
            .cover(e.poster)
            .state(&wire(&e.status));
        if let Some(id) = e.movie_id {
            row = row.open(Page::Movie(id));
        } else if let (Some(id), Some(season)) = (e.series_id, e.season_number) {
            row = row.open(Page::Season(id, season));
        }
        rows.push(row);
    }
    Ok(Content::rows(rows).note(format!("De {} a {}", date(start), date(end))).empty(
        IconName::Calendar,
        "Nada no calendário",
        "Estreias e episódios dos itens da biblioteca aparecem aqui.",
    ))
}

async fn wanted(api: &Api, kind: Wanted, cutoff: bool) -> ApiResult<Content> {
    let list = if cutoff { "cutoff" } else { "missing" };
    let (rows, path, body) = match kind {
        Wanted::Movies | Wanted::Episodes => {
            let media = if kind == Wanted::Movies { "movie" } else { "episode" };
            let items: Vec<WantedItemDto> = all(api, &format!("/wanted/{list}?kind={media}")).await?;
            let rows = items.into_iter().map(wanted_row).collect();
            (rows, "/search", json!({"kind": list, "ids": [], "media": media}))
        }
        Wanted::Books => {
            let items: Vec<BookDto> = all(api, &format!("/books/wanted?kind={list}")).await?;
            (items.into_iter().map(book_row).collect(), "/books/search", json!({"kind": list, "ids": []}))
        }
        Wanted::Albums => {
            let items: Vec<AlbumDto> = all(api, &format!("/albums/wanted?kind={list}")).await?;
            (items.into_iter().map(album_row).collect(), "/music/search", json!({"kind": list, "ids": []}))
        }
    };
    let rows: Vec<Row> = rows;
    let note = count(rows.len(), "item", "itens");
    let mut all_of_them = Call::post(path, "Busca automática iniciada.").body(body);
    all_of_them.confirm = Some(format!("Buscar {note} em todos os indexers? Pode levar um tempo."));
    let other = if cutoff { "Ver o que falta" } else { "Ver o que pode melhorar" };
    let mut content = Content::rows(rows)
        .note(if cutoff { format!("{note} abaixo da qualidade desejada") } else { format!("{note} sem arquivo") })
        .tool(IconName::ListChecks, other, Action::Go(Page::Wanted(kind, !cutoff)))
        .empty(IconName::CircleCheck, "Nada por aqui", "Tudo o que é monitorado já está na biblioteca.");
    if !content.rows.is_empty() {
        content.tools.push(tool(IconName::Search, "Buscar todos", Action::Call(all_of_them)));
    }
    Ok(content)
}

fn wanted_row(w: WantedItemDto) -> Row {
    let movie = w.kind == CalendarKind::Movie;
    let code = match (w.season_number, w.episode_number) {
        (Some(s), Some(e)) => format!("S{s:02}E{e:02}"),
        _ => String::new(),
    };
    let releases = if movie { format!("movie_id={}", w.id) } else { format!("episode_id={}", w.id) };
    let kind = if movie { "movie" } else { "episode" };
    let mut row = Row::new(if movie { IconName::Video } else { IconName::Monitor }, w.title.clone())
        .detail(join([
            code.clone(),
            w.episode_title.unwrap_or_default(),
            year(w.year),
            w.date.map(date).unwrap_or_default(),
            w.quality.unwrap_or_default(),
        ]))
        .cover(w.poster)
        .tool(IconName::Search, "Buscar automaticamente", search_call(json!({"kind": kind, "ids": [w.id]})))
        .tool(IconName::ListFilter, "Escolher release", Action::Go(Page::Releases(releases, format!("{} {code}", w.title))));
    if let Some(id) = w.movie_id {
        row = row.open(Page::Movie(id));
    } else if let (Some(id), Some(season)) = (w.series_id, w.season_number) {
        row = row.open(Page::Season(id, season));
    }
    row
}

// ---------- Adicionar e buscar ----------

fn found(row: Row, known: Option<Page>, ask: Ask) -> Row {
    match known {
        Some(page) => row.badge("Na biblioteca", Tone::Success).open(page),
        None => {
            let add = Action::Ask(ask);
            row.tool(IconName::Plus, "Adicionar", add.clone()).on_open(add)
        }
    }
}

async fn add(api: &Api, media: Media, term: &str) -> ApiResult<Content> {
    if term.is_empty() {
        return Ok(Content::default().empty(
            IconName::Search,
            "O que você quer adicionar?",
            "Digite o nome no campo acima e aperte Enter.",
        ));
    }
    let q = encode(term);
    let rows: Vec<Row> = match media {
        Media::Movie | Media::Series => {
            let movie = media == Media::Movie;
            let path = if movie { "movies" } else { "series" };
            let list: Vec<LookupResult> = api.get(&format!("/{path}/lookup?term={q}")).await?;
            list.into_iter()
                .map(|r| {
                    let known = r.library_id.map(|id| if movie { Page::Movie(id) } else { Page::Show(id) });
                    let row = Row::new(if movie { IconName::Video } else { IconName::Monitor }, r.title.clone())
                        .detail(join([year(r.year), r.overview.unwrap_or_default()]))
                        .cover(r.poster);
                    // Um pedido fica no nome de quem pediu e segue os ajustes de pedidos.
                    let wish = r.tmdb_id.filter(|_| known.is_none()).map(|id| {
                        Ask::Request(json!({"kind": if movie { "movie" } else { "series" }, "tmdb_id": id, "title": r.title}))
                    });
                    let row = found(row, known, Ask::Add(media, json!({"tmdb_id": r.tmdb_id, "tvdb_id": r.tvdb_id, "title": r.title})));
                    match wish {
                        Some(ask) => row.tool(IconName::User, "Pedir para uma conta", Action::Ask(ask)),
                        None => row,
                    }
                })
                .collect()
        }
        Media::Author => {
            let list: Vec<AuthorLookupDto> = api.get(&format!("/authors/lookup?term={q}")).await?;
            list.into_iter()
                .map(|r| {
                    let row = Row::new(IconName::User, r.name.clone())
                        .detail(join([r.top_work.unwrap_or_default(), count(r.work_count as usize, "obra", "obras")]))
                        .cover(r.image);
                    found(row, r.author_id.map(Page::Author), Ask::Add(media, json!({"openlibrary_id": r.openlibrary_id, "title": r.name})))
                })
                .collect()
        }
        Media::Book => {
            let list: Vec<BookLookupDto> = api.get(&format!("/books/lookup?term={q}")).await?;
            list.into_iter()
                .map(|r| {
                    let row = Row::new(IconName::Library, r.title.clone())
                        .detail(join([r.author_name.unwrap_or_default(), year(r.year)]))
                        .cover(r.cover);
                    let ask = Ask::Add(media, json!({"openlibrary_work_id": r.openlibrary_work_id, "title": r.title}));
                    found(row, r.book_id.map(|_| Page::Authors), ask)
                })
                .collect()
        }
        Media::Artist => {
            let list: Vec<ArtistLookupDto> = api.get(&format!("/artists/lookup?term={q}")).await?;
            list.into_iter()
                .map(|r| {
                    let row = Row::new(IconName::Mic, r.name.clone())
                        .detail(join([r.disambiguation.unwrap_or_default(), r.country.unwrap_or_default()]))
                        .cover(r.image);
                    found(row, r.artist_id.map(Page::Artist), Ask::Add(media, json!({"musicbrainz_id": r.musicbrainz_id, "title": r.name})))
                })
                .collect()
        }
        Media::Album => {
            let list: Vec<AlbumLookupDto> = api.get(&format!("/albums/lookup?term={q}")).await?;
            list.into_iter()
                .map(|r| {
                    let row = Row::new(IconName::Disc3, r.title.clone())
                        .detail(join([r.artist_name, year(r.year), wire(&r.album_type)]))
                        .cover(r.cover);
                    let ask = json!({"musicbrainz_release_group_id": r.musicbrainz_release_group_id, "title": r.title});
                    found(row, r.album_id.map(Page::Album), Ask::Add(media, ask))
                })
                .collect()
        }
        Media::Radio if term.starts_with("http://") || term.starts_with("https://") => {
            let ask = Ask::Add(media, json!({"link": term, "title": term}));
            vec![found(Row::new(IconName::Link, term).detail("Adicionar por este link"), None, ask)]
        }
        Media::Radio => {
            let list: Vec<RadioShowHitDto> = api.get(&format!("/radio/search?q={q}")).await?;
            list.into_iter()
                .map(|r| {
                    let row = Row::new(IconName::Mic, r.title.clone())
                        .detail(join([r.station_name.or(r.author).unwrap_or_default(), r.synopsis.unwrap_or_default()]))
                        .cover(r.artwork_url);
                    let ask = json!({"provider": r.provider, "external_id": r.external_id, "title": r.title});
                    found(row, r.show_id.map(Page::RadioShow), Ask::Add(media, ask))
                })
                .collect()
        }
    };
    Ok(Content::rows(rows).empty(IconName::SearchX, "Nada encontrado", "Confira o nome ou tente um título mais curto."))
}

fn grab(request: GrabRequest, refused: Option<String>) -> Action {
    let body = serde_json::to_value(request).unwrap_or_default();
    let mut call = Call::post("/releases/grab", "Enviado ao cliente de download.").body(body);
    call.confirm = refused;
    Action::Call(call)
}

async fn search(api: &Api, term: &str) -> ApiResult<Content> {
    if term.is_empty() {
        return Ok(Content::default().empty(
            IconName::Search,
            "Busca direta nos indexers",
            "Digite o nome de um release no campo acima e aperte Enter.",
        ));
    }
    let found: IndexerSearchResponse = api.get(&format!("/indexers/search?q={}", encode(term))).await?;
    let mut rows: Vec<Row> = found
        .indexers
        .iter()
        .filter_map(|i| {
            let error = i.error.as_ref()?;
            Some(Row::new(IconName::TriangleAlert, &i.name).detail(error).badge("Falhou", Tone::Danger))
        })
        .collect();
    let total = found.releases.len();
    rows.extend(found.releases.into_iter().map(|r| {
        let request = GrabRequest {
            guid: r.guid,
            indexer_id: r.indexer_id,
            force: true,
            movie_id: None,
            episode_ids: None,
            download_client_id: None,
            download_url: r.download_url.or(r.magnet_url),
            title: Some(r.title.clone()),
        };
        Row::new(IconName::Magnet, r.title)
            .detail(join([
                r.indexer,
                r.size.map(size).unwrap_or_default(),
                r.publish_date.map(moment).unwrap_or_default(),
                peers(r.seeders, r.peers),
            ]))
            .tool(IconName::Download, "Baixar", grab(request, None))
    }));
    let note = join([
        count(total, "resultado", "resultados"),
        found.indexers.iter().map(|i| format!("{}: {}", i.name, i.count)).collect::<Vec<_>>().join(", "),
    ]);
    Ok(Content::rows(rows).note(note).empty(
        IconName::SearchX,
        "Nenhum resultado",
        "Confira se há indexers ativos em Conexões, ou tente outro termo.",
    ))
}

fn peers(seeders: Option<u32>, peers: Option<u32>) -> String {
    match (seeders, peers) {
        (Some(s), Some(p)) => format!("{s} seeds, {p} peers"),
        (Some(s), None) => format!("{s} seeds"),
        _ => String::new(),
    }
}

async fn releases(api: &Api, path: &str, title: &str) -> ApiResult<Content> {
    let list: Vec<ReleaseDto> = api.get(&format!("/releases?{path}")).await?;
    let note = count(list.len(), "release", "releases");
    let rows = list
        .into_iter()
        .map(|r| {
            let reasons = r.rejections.iter().map(|x| x.reason.clone()).collect::<Vec<_>>().join("; ");
            let refused = (!r.accepted).then(|| format!("Este release foi recusado: {reasons}. Baixar assim mesmo?"));
            let request = GrabRequest {
                guid: r.guid,
                indexer_id: r.indexer_id,
                force: !r.accepted,
                movie_id: r.movie_id,
                episode_ids: (!r.episodes.is_empty()).then(|| r.episodes.iter().map(|e| e.id).collect()),
                download_client_id: None,
                download_url: None,
                title: Some(r.title.clone()),
            };
            Row::new(IconName::Magnet, r.title)
                .detail(join([
                    r.indexer,
                    r.quality.quality.name().to_owned(),
                    r.size.map(size).unwrap_or_default(),
                    peers(r.seeders, r.peers),
                    if r.format_score == 0 { String::new() } else { format!("{:+} pontos", r.format_score) },
                    reasons,
                ]))
                .badge(
                    if r.accepted { "Aceito" } else { "Recusado" },
                    if r.accepted { Tone::Success } else { Tone::Warning },
                )
                .tool(IconName::Download, "Baixar", grab(request, refused))
        })
        .collect();
    let mut content = Content::rows(rows).note(note).empty(
        IconName::SearchX,
        "Nenhum release encontrado",
        "Confira se há indexers ativos em Conexões.",
    );
    content.head = Some(Head { title: title.to_owned(), ..Head::default() });
    Ok(content)
}

// ---------- Downloads ----------

fn queue_row(q: &QueueItemDto) -> Row {
    let mut row = Row::new(IconName::Download, &q.title)
        .detail(join([
            q.media.as_ref().map(|m| m.title.clone()).unwrap_or_default(),
            q.download_client.clone(),
            q.size.map(size).unwrap_or_default(),
            q.eta_secs.map(|s| format!("faltam {}", duration(s))).unwrap_or_default(),
            q.messages.join("; "),
        ]))
        .state(&q.state);
    if let Some(state) = q.client_state.as_ref().filter(|s| **s != q.state) {
        row = row.state(state);
    }
    row.progress = Some(q.progress as f32);
    row
}

async fn queue(api: &Api) -> ApiResult<Content> {
    let (items, pending) =
        tokio::join!(all::<QueueItemDto>(api, "/queue"), api.get::<Vec<PendingReleaseDto>>("/pending"));
    let (items, pending) = (items?, pending?);
    let note = count(items.len(), "download", "downloads");
    let mut rows: Vec<Row> = items
        .iter()
        .map(|q| {
            let mut row = queue_row(q);
            if q.can_manual_import {
                let page = Page::Manual(format!("download_id={}", encode(&q.download_id)));
                row = row.tool(IconName::ListChecks, "Escolher o título dos arquivos", Action::Go(page));
            }
            row
                .tool(
                    IconName::FolderInput,
                    "Tentar importar de novo",
                    Action::Call(Call::post(format!("/queue/{}/import", q.id), "Importação na fila.")),
                )
                .tool(
                    IconName::EyeOff,
                    "Ignorar",
                    Action::Call(Call::post(format!("/queue/{}/ignore", q.id), "O download não será importado.")),
                )
                .tool(IconName::Trash, "Remover", Action::Ask(Ask::QueueRemove(q.id)))
        })
        .collect();
    if !pending.is_empty() {
        rows.push(Row::heading("Aguardando o prazo do perfil de espera"));
        rows.extend(pending.into_iter().map(|p| {
            Row::new(IconName::Clock, p.title)
                .detail(join([p.indexer, format!("libera em {}", moment(p.release_at)), p.reason]))
                .tool(
                    IconName::Download,
                    "Baixar agora",
                    Action::Call(Call::post(format!("/pending/{}/grab", p.id), "Enviado ao cliente de download.")),
                )
                .tool(
                    IconName::X,
                    "Descartar",
                    Action::Call(Call::new(Method::DELETE, format!("/pending/{}", p.id), "Release descartado.")),
                )
        }));
    }
    Ok(Content::rows(rows).note(note).tool(IconName::FolderInput, "Importar arquivos", Action::PickFolder).empty(
        IconName::Inbox,
        "A fila está vazia",
        "Os downloads aparecem aqui assim que um release é enviado ao cliente.",
    ))
}

async fn history(api: &Api) -> ApiResult<Content> {
    let page: Paged<HistoryDto> = api.get("/history?page_size=500").await?;
    let note = format!("{} de {} eventos", page.items.len(), page.total);
    let rows = page
        .items
        .into_iter()
        .map(|h| {
            let mut row = Row::new(IconName::Clock, h.source_title)
                .detail(join([
                    moment(h.date),
                    h.media.map(|m| m.title).unwrap_or_default(),
                    h.quality.map(|q| q.quality.name().to_owned()).unwrap_or_default(),
                    h.indexer.unwrap_or_default(),
                    h.download_client.unwrap_or_default(),
                ]))
                .state(&h.event_type);
            if h.event_type == "grabbed" {
                let mut call = Call::post(format!("/history/{}/failed", h.id), "Marcado como falho.");
                call.confirm = Some("Marcar como falho? O release é bloqueado e outro pode ser buscado.".into());
                row = row.tool(IconName::CircleX, "Marcar como falho", Action::Call(call));
            }
            row
        })
        .collect();
    Ok(Content::rows(rows).note(note).empty(IconName::Clock, "Sem histórico", "Downloads e importações ficam registrados aqui."))
}

async fn blocklist(api: &Api) -> ApiResult<Content> {
    let list: Vec<BlocklistDto> = all(api, "/blocklist").await?;
    let rows: Vec<Row> = list
        .into_iter()
        .map(|b| {
            Row::new(IconName::CircleSlash, b.source_title)
                .detail(join([moment(b.date), b.indexer.unwrap_or_default(), b.message.unwrap_or_default()]))
                .tool(
                    IconName::Undo2,
                    "Permitir de novo",
                    Action::Call(Call::new(Method::DELETE, format!("/blocklist/{}", b.id), "Release permitido de novo.")),
                )
        })
        .collect();
    Ok(Content::rows(rows).empty(IconName::ShieldCheck, "Nenhum release bloqueado", "Releases que falharam aparecem aqui."))
}

async fn direct(api: &Api) -> ApiResult<Content> {
    // Perguntar a versão ao yt-dlp leva segundos. A lista não espera: o aviso entra na atualização seguinte.
    let health = tokio::time::timeout(Duration::from_millis(400), api.get::<Vec<DirectHealth>>("/downloads/health"));
    let (list, health) = tokio::join!(api.get::<Vec<DirectDownload>>("/downloads"), health);
    let mut rows: Vec<Row> = list?
        .into_iter()
        .map(|d| {
            let mut row = Row::new(IconName::Download, d.request.url).detail(join([d.message, d.output_dir])).state(&d.state);
            row.progress = d.progress.map(|p| p as f32);
            row.tool(
                IconName::RotateCw,
                "Tentar de novo",
                Action::Call(Call::post(format!("/downloads/{}/retry", d.id), "De volta à fila.")),
            )
            .tool(IconName::X, "Cancelar", Action::Call(Call::post(format!("/downloads/{}/cancel", d.id), "Cancelado.")))
        })
        .collect();
    let tools: Vec<_> = health.ok().and_then(Result::ok).unwrap_or_default().into_iter().filter(|h| !h.available).collect();
    if !tools.is_empty() {
        rows.push(Row::heading("Programas auxiliares"));
        rows.extend(tools.into_iter().map(|h| {
            let (name, detail) = crate::format::helper(&h.tool, &h.detail);
            Row::new(IconName::Wrench, name).detail(detail).badge("Ausente", Tone::Warning)
        }));
    }
    Ok(Content::rows(rows)
        .tool(IconName::Plus, "Novo download", Action::Ask(Ask::Download))
        .tool(IconName::Settings, "Ajustes", Action::Go(Page::Settings(crate::model::Settings::Direct)))
        .empty(IconName::Download, "Nenhum download direto", "Use Novo download para colar um link."))
}

// ---------- Conexões ----------

async fn providers(api: &Api, kind: ProviderKind) -> ApiResult<Content> {
    let list: Vec<ProviderDto> = api.get(&format!("/{}", kind.path())).await?;
    let rows = list
        .into_iter()
        .map(|p| {
            let failure = p.error.clone().or_else(|| p.status.as_ref().and_then(|s| s.last_failure_reason.clone()));
            let edit = Action::Ask(Ask::Provider(kind, p.implementation.clone(), Some(p.id)));
            let body = json!({"implementation": p.implementation, "name": p.name, "enabled": !p.enabled,
                "priority": p.priority, "tags": p.tags, "settings": p.settings});
            let (icon, label, done) = if p.enabled {
                (IconName::Power, "Desativar", "Conexão desativada.")
            } else {
                (IconName::Play, "Ativar", "Conexão ativada.")
            };
            let path = format!("/{}/{}", kind.path(), p.id);
            let mut row = Row::new(IconName::Server, p.name.clone())
                .detail(join([p.implementation_name, format!("prioridade {}", p.priority), failure.clone().unwrap_or_default()]))
                .badge(if p.enabled { "Ativo" } else { "Inativo" }, if p.enabled { Tone::Success } else { Tone::Neutral });
            if failure.is_some() {
                row = row.badge("Com erro", Tone::Danger);
            }
            row.on_open(edit.clone())
                .tool(IconName::Activity, "Testar", Action::Call(Call::post(format!("{path}/test"), "")))
                .tool(icon, label, Action::Call(Call::put(path.clone(), body, done)))
                .tool(IconName::Pencil, "Editar", edit)
                .tool(
                    IconName::Trash,
                    "Excluir",
                    Action::Call(Call::delete(path, format!("Excluir a conexão \"{}\"?", p.name), "Conexão excluída.")),
                )
        })
        .collect();
    let mut content = Content::rows(rows).tool(IconName::Plus, "Adicionar", Action::Go(Page::Catalog(kind))).empty(
        IconName::Server,
        "Nada configurado ainda",
        "Use Adicionar para escolher um tipo.",
    );
    if kind == ProviderKind::Indexer {
        content = content.tool(
            IconName::CloudDownload,
            "Baixar definições",
            Action::Call(Call::post("/indexers/definitions/sync", "Baixando as definições de indexers.")),
        );
    }
    if kind == ProviderKind::ImportList {
        content = content.tool(
            IconName::RefreshCw,
            "Sincronizar listas",
            Action::Call(Call::post("/importlists/sync", "Sincronização na fila.").body(json!({"list_ids": []}))),
        );
    }
    if kind == ProviderKind::DownloadClient {
        let maps: Vec<RemotePathMappingDto> = api.get("/remotepathmappings").await?;
        content = content.tool(IconName::FolderSync, "Mapear pasta remota", Action::Ask(Ask::PathMapping(None)));
        if !maps.is_empty() {
            content.rows.push(Row::heading("Pastas remotas"));
        }
        content.rows.extend(maps.into_iter().map(|m| {
            let edit = Action::Ask(Ask::PathMapping(Some(m.id)));
            Row::new(IconName::FolderSync, format!("{} → {}", m.remote_path, m.local_path))
                .detail(m.host)
                .on_open(edit.clone())
                .tool(IconName::Pencil, "Editar", edit)
                .tool(
                    IconName::Trash,
                    "Excluir",
                    Action::Call(Call::delete(
                        format!("/remotepathmappings/{}", m.id),
                        "Excluir este mapeamento?",
                        "Mapeamento excluído.",
                    )),
                )
        }));
    }
    Ok(content)
}

async fn catalog(api: &Api, kind: ProviderKind) -> ApiResult<Content> {
    let mut list: Vec<ProviderSchemaDto> = api.get(&format!("/{}/schema", kind.path())).await?;
    list.sort_by_key(|s| s.schema.name.to_lowercase());
    let note = count(list.len(), "tipo disponível", "tipos disponíveis");
    let rows = list
        .into_iter()
        .map(|s| {
            let mut row = Row::new(IconName::Puzzle, s.schema.name)
                .detail(join([s.language.unwrap_or_default(), s.schema.description.unwrap_or_default()]))
                .on_open(Action::Ask(Ask::Provider(kind, s.schema.implementation, None)));
            for label in [s.protocol.map(|p| wire(&p)), s.privacy].into_iter().flatten() {
                row = row.badge(label, Tone::Neutral);
            }
            row
        })
        .collect();
    let mut content = Content::rows(rows).note(note).empty(
        IconName::Puzzle,
        "Nenhum tipo disponível",
        "Baixe as definições de indexers em Conexões.",
    );
    content.head = Some(Head { title: format!("Adicionar em {}", kind_name(kind)), ..Head::default() });
    Ok(content)
}

// ---------- Pastas e importação ----------

fn folder_kind(kind: &str) -> &'static str {
    match kind {
        "movie" => "Filmes",
        "series" => "Séries",
        "ebook" | "book" => "E-books",
        "audiobook" => "Audiolivros",
        "music" => "Música",
        "radio" => "Podcasts",
        _ => "Outros",
    }
}

fn folder_row(row: Row, kind: &str, accessible: bool, path: String) -> Row {
    let mut row = row.badge(folder_kind(kind), Tone::Neutral);
    if !accessible {
        row = row.badge("Inacessível", Tone::Danger);
    }
    row.tool(
        IconName::Trash,
        "Remover",
        Action::Call(Call::delete(path, "Tirar esta pasta do Acervel? Os arquivos continuam no disco.", "Pasta removida.")),
    )
}

async fn folders(api: &Api) -> ApiResult<Content> {
    let video: Vec<RootFolderDto> = api.get("/rootfolders").await?;
    let mut rows: Vec<Row> = video
        .into_iter()
        .map(|f| {
            let mut row = space(&f.path, f.free_space, f.total_space);
            if !f.unmapped_folders.is_empty() {
                let text = format!("{} fora da biblioteca", count(f.unmapped_folders.len(), "pasta", "pastas"));
                row = row
                    .badge(text, Tone::Warning)
                    .tool(IconName::FolderInput, "Importar pastas existentes", Action::Go(Page::Import(f.id)))
                    .open(Page::Import(f.id));
            }
            folder_row(row, &wire(&f.media_kind), f.accessible, format!("/rootfolders/{}", f.id))
        })
        .collect();
    for path in ["/bookrootfolders", "/musicrootfolders", "/radio/rootfolders"] {
        let list: Vec<ContentRootFolderDto> = api.get(path).await?;
        rows.extend(list.into_iter().map(|f| {
            folder_row(space(&f.path, f.free_space, f.total_space), &wire(&f.kind), f.accessible, format!("{path}/{}", f.id))
        }));
    }
    let content = [
        (IconName::Video, "Pasta de filmes", Media::Movie),
        (IconName::Monitor, "Pasta de séries", Media::Series),
        (IconName::Library, "Pasta de livros", Media::Book),
        (IconName::Music, "Pasta de música", Media::Artist),
        (IconName::Mic, "Pasta de podcasts", Media::Radio),
    ]
    .into_iter()
    .fold(Content::rows(rows), |c, (icon, label, media)| c.tool(icon, label, Action::Ask(Ask::Folder(media))));
    Ok(content.empty(
        IconName::FolderPlus,
        "Nenhuma pasta raiz",
        "Escolha acima onde o Acervel guarda cada tipo de mídia.",
    ))
}

async fn import(api: &Api, root: i64) -> ApiResult<Content> {
    let list: Vec<ImportCandidateDto> = api.get(&format!("/libraryimport/scan?root_folder_id={root}&lookup=false")).await?;
    let rows = list
        .into_iter()
        .map(|c| {
            let media = if c.media_kind == MediaKind::Movie { Media::Movie } else { Media::Series };
            let ask = Action::Ask(Ask::ImportFolder { root, path: c.folder.path, media });
            Row::new(IconName::Folder, c.folder.name)
                .detail(join([
                    join([c.parsed_title, year(c.parsed_year)]),
                    count(c.file_count as usize, "arquivo", "arquivos"),
                    size(c.size),
                ]))
                .on_open(ask.clone())
                .tool(IconName::FolderInput, "Importar", ask)
        })
        .collect();
    let mut content = Content::rows(rows).empty(
        IconName::CircleCheck,
        "Todas as pastas já estão na biblioteca",
        "Novas pastas aparecem aqui quando forem criadas.",
    );
    content.head = Some(Head {
        title: "Importar pastas existentes".into(),
        detail: "Escolha uma pasta para ligar ao filme ou à série certa.".into(),
        ..Head::default()
    });
    Ok(content)
}

// ---------- Perfis e regras ----------

async fn profiles(api: &Api) -> ApiResult<Content> {
    let mut rows = Vec::new();
    for (family, title) in [("video", "Vídeo"), ("ebook", "E-books"), ("audiobook", "Audiolivros"), ("music", "Música")] {
        // Uma família que este servidor não conhece não esconde as outras.
        let Ok(list) = api.get::<Vec<QualityProfile>>(&format!("/qualityprofiles?kind={family}")).await else { continue };
        if list.is_empty() {
            continue;
        }
        rows.push(Row::heading(title));
        rows.extend(list.into_iter().map(|p| {
            let allowed = p
                .items
                .iter()
                .filter(|i| i.allowed)
                .filter_map(|i| i.name.clone().or_else(|| i.quality.map(|q| q.name().to_owned())))
                .collect::<Vec<_>>();
            let edit = Action::Ask(Ask::Profile(p.id));
            let mut copy = serde_json::to_value(&p).unwrap_or_default();
            copy["id"] = json!(0);
            copy["name"] = json!(format!("{} (cópia)", p.name));
            Row::new(IconName::SlidersHorizontal, p.name.clone())
                .detail(allowed.join(", "))
                .badge(
                    if p.upgrade_allowed { "Melhora arquivos" } else { "Sem melhorias" },
                    if p.upgrade_allowed { Tone::Success } else { Tone::Neutral },
                )
                .on_open(edit.clone())
                .tool(IconName::Pencil, "Editar", edit)
                .tool(IconName::Copy, "Duplicar", Action::Call(Call::post("/qualityprofiles", "Perfil duplicado.").body(copy)))
                .tool(
                    IconName::Trash,
                    "Excluir",
                    Action::Call(Call::delete(
                        format!("/qualityprofiles/{}", p.id),
                        format!("Excluir o perfil \"{}\"?", p.name),
                        "Perfil excluído.",
                    )),
                )
        }));
    }
    Ok(Content::rows(rows))
}

async fn rules(api: &Api) -> ApiResult<Content> {
    let (formats, releases, delays, tags) = tokio::join!(
        api.get::<Vec<CustomFormat>>("/customformats"),
        api.get::<Vec<ReleaseProfile>>("/releaseprofiles"),
        api.get::<Vec<DelayProfile>>("/delayprofiles"),
        api.get::<Vec<TagDto>>("/tags"),
    );
    let remove = |path: String, name: &str| {
        Action::Call(Call::delete(path, format!("Excluir \"{name}\"?"), "Excluído."))
    };
    let mut rows = vec![Row::heading("Palavras exigidas e ignoradas")];
    rows.extend(releases?.into_iter().map(|r| {
        let name = if r.name.is_empty() { format!("Regra {}", r.id) } else { r.name.clone() };
        let edit = Action::Ask(Ask::ReleaseRule(Some(r.id)));
        let words = |label: &str, list: &[String]| {
            if list.is_empty() { String::new() } else { format!("{label}: {}", list.join(", ")) }
        };
        Row::new(IconName::ListChecks, name.clone())
            .detail(join([words("exige", &r.required), words("ignora", &r.ignored)]))
            .badge(if r.enabled { "Ativa" } else { "Inativa" }, if r.enabled { Tone::Success } else { Tone::Neutral })
            .on_open(edit.clone())
            .tool(IconName::Pencil, "Editar", edit)
            .tool(IconName::Trash, "Excluir", remove(format!("/releaseprofiles/{}", r.id), &name))
    }));
    rows.push(Row::heading("Espera antes de baixar"));
    rows.extend(delays?.into_iter().map(|d| {
        let edit = Action::Ask(Ask::DelayRule(d.id));
        Row::new(IconName::Timer, format!("Prefere {}", wire(&d.preferred_protocol)))
            .detail(format!(
                "torrent {} min, usenet {} min, soulseek {} min",
                d.torrent_delay, d.usenet_delay, d.soulseek_delay
            ))
            .on_open(edit.clone())
            .tool(IconName::Pencil, "Editar", edit)
    }));
    rows.push(Row::heading("Formatos personalizados"));
    rows.extend(formats?.into_iter().map(|f| {
        custom::row(&f).tool(IconName::Trash, "Excluir", remove(format!("/customformats/{}", f.id), &f.name))
    }));
    rows.push(Row::heading("Etiquetas"));
    rows.extend(tags?.into_iter().map(|t| {
        Row::new(IconName::Tag, t.label.clone()).tool(IconName::Trash, "Excluir", remove(format!("/tags/{}", t.id), &t.label))
    }));
    Ok(Content::rows(rows)
        .tool(IconName::Plus, "Nova regra", Action::Ask(Ask::ReleaseRule(None)))
        .tool(IconName::Type, "Novo formato", Action::Ask(Ask::Format(None)))
        .tool(IconName::FileDown, "Importar formatos", Action::Ask(Ask::ImportFormats)))
}

// ---------- Sistema ----------

async fn tasks(api: &Api) -> ApiResult<Content> {
    let (tasks, migration) =
        tokio::join!(api.get::<Vec<TaskDto>>("/system/tasks"), api.get::<Option<MigrateRunDto>>("/system/migrate"));
    let mut rows = Vec::new();
    // O estado da migração é um extra: sem ele a lista de tarefas continua útil.
    if let Ok(Some(run)) = migration {
        rows.push(Row::heading("Migração"));
        let mut row = Row::new(IconName::FolderInput, run.source.label())
            .detail(join([
                format!("{} de {}", run.done, run.total),
                run.current.unwrap_or_default(),
                run.error.unwrap_or_default(),
            ]))
            .state(&wire(&run.state));
        if run.total > 0 {
            row.progress = Some(run.done as f32 / run.total as f32);
        }
        rows.push(row);
        rows.push(Row::heading("Tarefas agendadas"));
    }
    rows.extend(tasks?.into_iter().map(|t| {
        let mut row = Row::new(IconName::Timer, crate::format::task_name(&t.name))
            .detail(join([
                format!("a cada {}", duration(t.interval_secs.max(0) as u64)),
                t.last_run.map(|d| format!("última em {}", moment(d))).unwrap_or_default(),
                t.last_error.clone().unwrap_or_default(),
            ]))
            .tool(
                IconName::Play,
                "Executar agora",
                Action::Call(Call::post(format!("/system/tasks/{}/run", t.kind), "Tarefa na fila.")),
            );
        if t.running {
            row = row.state("running");
        } else if t.last_error.is_some() {
            row = row.state("failed");
        }
        row
    }));
    Ok(Content::rows(rows).tool(IconName::FolderInput, "Migrar do Sonarr, Radarr...", Action::Ask(Ask::Migrate)))
}

async fn backups(api: &Api) -> ApiResult<Content> {
    let b: BackupsOverview = api.get("/system/backups").await?;
    let mut rows = Vec::new();
    if let Some(p) = b.pending_restore {
        rows.push(
            Row::new(IconName::RotateCcw, format!("Restauração preparada: {}", p.source))
                .detail("Feche e abra o Acervel para concluir.")
                .badge("Pendente", Tone::Warning)
                .tool(
                    IconName::X,
                    "Cancelar restauração",
                    Action::Call(Call::new(Method::DELETE, "/system/backups/restore", "Restauração cancelada.")),
                ),
        );
    }
    rows.extend(b.backups.into_iter().map(|x| {
        let name = encode(&x.name);
        let mut restore = Call::post(format!("/system/backups/{name}/restore"), "Reabra o app para concluir a restauração.");
        restore.confirm =
            Some(format!("Restaurar \"{}\"? O banco atual é substituído na próxima abertura do app.", x.name));
        Row::new(IconName::Archive, x.name.clone())
            .detail(join([moment(x.created_at), size(x.size_bytes), x.version.unwrap_or_default()]))
            .tool(IconName::RotateCcw, "Restaurar", Action::Call(restore))
            .tool(
                IconName::Trash,
                "Excluir",
                Action::Call(Call::delete(
                    format!("/system/backups/{name}"),
                    format!("Excluir o backup \"{}\"? Não dá para desfazer.", x.name),
                    "Backup excluído.",
                )),
            )
    }));
    Ok(Content::rows(rows)
        .note(b.backup_dir)
        .tool(IconName::Plus, "Criar backup", Action::Call(Call::post("/system/backups", "Backup criado.")))
        .tool(IconName::Settings, "Agenda", Action::Ask(Ask::BackupSettings))
        .empty(IconName::Archive, "Nenhum backup", "Use Criar backup para salvar uma cópia do banco."))
}

async fn logs(api: &Api) -> ApiResult<Content> {
    let logs: LogsDto = api.get("/system/logs?limit=1000").await?;
    let rows = logs
        .entries
        .into_iter()
        .map(|e| {
            let (icon, label, tone) = match e.level {
                Some(LogLevel::Error) => (IconName::CircleX, "Erro", Tone::Danger),
                Some(LogLevel::Warn) => (IconName::TriangleAlert, "Aviso", Tone::Warning),
                _ => (IconName::Info, "Info", Tone::Neutral),
            };
            Row::new(icon, e.message)
                .detail(join([e.time.map(moment).unwrap_or_default(), e.target.unwrap_or_default()]))
                .badge(label, tone)
        })
        .collect();
    Ok(Content::rows(rows).note(logs.file.unwrap_or_default()).empty(IconName::ScrollText, "Registro vazio", ""))
}

async fn about(api: &Api) -> ApiResult<Content> {
    let s: SystemStatus = api.get("/system/status").await?;
    let line = |a: &str, b: String| (a.to_owned(), b);
    let card = Card {
        title: "Acervel Mídia".into(),
        badge: None,
        lines: vec![
            line("Versão", s.version),
            line("Interface", "Aversum Kit (GPUI, Direct3D 11)".into()),
            line("Servidor", api.describe()),
            line("Sistema", format!("{} {}", s.os, s.arch)),
            line("Dados", s.data_dir.unwrap_or_default()),
            line("Baseado em", "Reelix, de Mark Van Hare e colaboradores".into()),
            line("Código-fonte", format!("github.com/reversodoavesso/lioz-suite, pasta reelioz, marca v{}", option_env!("SUITE_VERSION").unwrap_or_default())),
            line("Licença", "GPL-3.0-or-later; Aversum Kit e rf-ui sob MIT; ícones Lucide sob ISC".into()),
        ],
    };
    Ok(Content { cards: vec![card], ..Content::default() }.tool(IconName::LogOut, "Sair da conta", Action::Logout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearby_days_have_names() {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        assert_eq!(day_name(day(25), day(25)), "Hoje");
        assert_eq!(day_name(day(26), day(25)), "Amanhã");
        assert_eq!(day_name(day(28), day(25)), "Segunda, 28/12/2026");
    }

    #[test]
    fn a_refused_release_asks_before_downloading() {
        let request = || GrabRequest {
            guid: "g".into(),
            indexer_id: 1,
            force: true,
            movie_id: None,
            episode_ids: None,
            download_client_id: None,
            download_url: None,
            title: None,
        };
        let confirm = |a: Action| match a {
            Action::Call(c) => c.confirm,
            _ => panic!("uma chamada"),
        };
        assert_eq!(confirm(grab(request(), None)), None);
        assert!(confirm(grab(request(), Some("recusado".into()))).is_some());
    }
}
