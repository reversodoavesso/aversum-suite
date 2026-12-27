//! Pedidos, problemas e contas: as telas e os formulários.

use axum::http::Method;
use kit::{IconName, Tone};
use reelix_api_types::Permissions;
use reelix_api_types::library::MediaKind;
use reelix_api_types::requests::{
    ContentRequestDto, ContentRequestKind, ExternalUserDto, ImportServerDto, IssueDto, IssueStatus, IssueType, RequestDto,
    RequestStatus, UserDetailDto,
};
use serde_json::{Value, json};

use crate::api::{Api, ApiError, ApiResult};
use crate::form::{Choice, Field, Form, Kind, choice, field};
use crate::format::{join, moment, wire};
use crate::forms::{MIN_AVAILABILITY, SERIES_TYPES, edit, none_first, profiles, select, video_folders};
use crate::model::{Action, Ask, Call, Content, Head, Page, Row};
use crate::pages::{all, count, year};

const ISSUES: [(&str, &str); 4] = [("video", "Imagem"), ("audio", "Som"), ("subtitles", "Legendas"), ("other", "Outro")];

/// As permissões na ordem em que aparecem. O servidor só as descreve em inglês.
const RIGHTS: [(Permissions, &str); 22] = [
    (Permissions::ADMIN, "Administrar tudo"),
    (Permissions::MANAGE_USERS, "Gerenciar contas"),
    (Permissions::MANAGE_REQUESTS, "Aprovar pedidos"),
    (Permissions::MANAGE_LIBRARY, "Gerenciar a biblioteca"),
    (Permissions::MANAGE_ISSUES, "Resolver problemas"),
    (Permissions::REQUEST_MOVIE, "Pedir filmes"),
    (Permissions::REQUEST_TV, "Pedir séries"),
    (Permissions::REQUEST_4K, "Pedir em 4K"),
    (Permissions::REQUEST_BOOK, "Pedir livros"),
    (Permissions::REQUEST_MUSIC, "Pedir música"),
    (Permissions::REQUEST_RADIO, "Pedir podcasts"),
    (Permissions::REQUEST_ADVANCED, "Escolher perfil e pasta no pedido"),
    (Permissions::AUTO_APPROVE_MOVIE, "Filmes sem aprovação"),
    (Permissions::AUTO_APPROVE_TV, "Séries sem aprovação"),
    (Permissions::AUTO_APPROVE_4K, "4K sem aprovação"),
    (Permissions::AUTO_APPROVE_BOOK, "Livros sem aprovação"),
    (Permissions::AUTO_APPROVE_MUSIC, "Música sem aprovação"),
    (Permissions::AUTO_APPROVE_RADIO, "Podcasts sem aprovação"),
    (Permissions::VIEW_REQUESTS, "Ver os pedidos dos outros"),
    (Permissions::CREATE_ISSUES, "Relatar problemas"),
    (Permissions::VIEW_CALENDAR, "Ver o calendário"),
    (Permissions::VIEW_QUEUE, "Ver a fila"),
];

fn rights(key: &str, label: &str) -> Field {
    field(key, label, Kind::Flags(RIGHTS.iter().map(|(p, name)| choice(p.bits(), *name)).collect()))
}

// ---------- Pedidos ----------

/// O que dá para fazer com um pedido no estado em que ele está.
fn decide(mut row: Row, path: &str, status: RequestStatus, title: &str) -> Row {
    use RequestStatus::{Declined, Failed, Pending};
    if matches!(status, Pending | Declined) {
        row = row.tool(IconName::Check, "Aprovar", Action::Call(Call::post(format!("{path}/approve"), "Pedido aprovado.")));
    }
    if status == Failed {
        row = row.tool(IconName::RotateCw, "Tentar de novo", Action::Call(Call::post(format!("{path}/retry"), "Tentando de novo.")));
    }
    if matches!(status, Pending | Failed) {
        row = row.tool(IconName::X, "Recusar", Action::Ask(Ask::Decline(path.into(), title.into())));
    }
    row
}

fn remove(row: Row, path: String, title: &str) -> Row {
    let question = format!("Excluir o pedido de \"{title}\"? O título continua na biblioteca.");
    row.tool(IconName::Trash, "Excluir pedido", Action::Call(Call::delete(path, question, "Pedido excluído.")))
}

fn seasons(list: &[u32]) -> String {
    let names: Vec<_> = list.iter().map(u32::to_string).collect();
    match names.len() {
        0 => String::new(),
        1 => format!("temporada {}", names[0]),
        _ => format!("temporadas {}", names.join(", ")),
    }
}

fn request_row(r: RequestDto) -> Row {
    let path = format!("/requests/{}", r.id);
    let movie = r.kind == MediaKind::Movie;
    let mut row = Row::new(if movie { IconName::Video } else { IconName::Monitor }, r.title.clone())
        .detail(join([
            year(r.year),
            seasons(&r.seasons),
            format!("pedido por {}", r.requested_by.display_name),
            moment(r.created_at),
            r.decline_reason.or(r.failure_reason).unwrap_or_default(),
        ]))
        .cover(r.poster)
        .state(&wire(&r.status));
    if r.is_4k {
        row = row.badge("4K", Tone::Neutral);
    }
    row = match (r.movie_id, r.series_id) {
        (Some(id), _) => row.open(Page::Movie(id)),
        (_, Some(id)) => row.open(Page::Show(id)),
        _ => row.on_open(Action::Ask(Ask::EditRequest(r.id))),
    };
    row = decide(row, &path, r.status, &r.title);
    if r.status != RequestStatus::Available {
        row = row.tool(IconName::Pencil, "Editar pedido", Action::Ask(Ask::EditRequest(r.id)));
    }
    remove(row, path, &r.title)
}

fn content_row(r: ContentRequestDto) -> Row {
    let path = format!("/requests/media/{}", r.id);
    let icon = match r.kind {
        ContentRequestKind::Book => IconName::Library,
        ContentRequestKind::Music => IconName::Music,
        ContentRequestKind::Radio => IconName::Mic,
    };
    let mut row = Row::new(icon, r.title.clone())
        .detail(join([
            r.subtitle.unwrap_or_default(),
            year(r.year),
            format!("pedido por {}", r.requested_by.display_name),
            moment(r.created_at),
            r.decline_reason.or(r.failure_reason).unwrap_or_default(),
        ]))
        .cover(r.poster)
        .state(&wire(&r.status));
    let page = match r.kind {
        ContentRequestKind::Book => r.author_id.map(Page::Author),
        ContentRequestKind::Music => r.album_id.map(Page::Album),
        ContentRequestKind::Radio => r.radio_show_id.map(Page::RadioShow),
    };
    if let Some(page) = page {
        row = row.open(page);
    }
    remove(decide(row, &path, r.status, &r.title), path, &r.title)
}

pub async fn requests(api: &Api) -> ApiResult<Content> {
    let (video, other) =
        tokio::join!(all::<RequestDto>(api, "/requests"), all::<ContentRequestDto>(api, "/requests/media"));
    let (video, other) = (video?, other?);
    let waiting = video.iter().map(|r| r.status).chain(other.iter().map(|r| r.status));
    let waiting = waiting.filter(|s| *s == RequestStatus::Pending).count();
    let total = video.len() + other.len();
    let mut open: Vec<(bool, i64, Row)> =
        video.into_iter().map(|r| (r.status == RequestStatus::Pending, r.created_at.timestamp(), request_row(r))).collect();
    open.extend(other.into_iter().map(|r| (r.status == RequestStatus::Pending, r.created_at.timestamp(), content_row(r))));
    open.sort_by_key(|(_, at, _)| std::cmp::Reverse(*at));
    let (first, rest): (Vec<_>, Vec<_>) = open.into_iter().partition(|(pending, ..)| *pending);
    let mut rows = Vec::new();
    for (title, group) in [("Esperando sua resposta", first), ("Respondidos", rest)] {
        if !group.is_empty() {
            rows.push(Row::heading(title));
            rows.extend(group.into_iter().map(|(.., row)| row));
        }
    }
    let note = match (total, waiting) {
        (0, _) => String::new(),
        (_, 0) => count(total, "pedido", "pedidos"),
        _ => format!("{}, {waiting} esperando", count(total, "pedido", "pedidos")),
    };
    Ok(Content::rows(rows)
        .note(note)
        .tool(IconName::Plus, "Pedir um título", Action::Go(Page::Add(crate::model::Media::Movie)))
        .empty(IconName::Inbox, "Nenhum pedido", "Os pedidos das contas deste servidor aparecem aqui para você aprovar."))
}

// ---------- Problemas ----------

fn issue_name(kind: IssueType) -> &'static str {
    let id = kind.as_str();
    ISSUES.iter().find(|(v, _)| *v == id).map_or("Outro", |(_, name)| name)
}

fn place(i: &IssueDto) -> String {
    match (i.season, i.episode) {
        (Some(s), Some(e)) => format!("S{s:02}E{e:02}"),
        (Some(s), None) => format!("temporada {s}"),
        _ => String::new(),
    }
}

fn settle(i: &IssueDto) -> (IconName, &'static str, Action) {
    if i.status == IssueStatus::Open {
        let call = Call::post(format!("/issues/{}/resolve", i.id), "Problema resolvido.");
        (IconName::Check, "Marcar como resolvido", Action::Call(call))
    } else {
        let call = Call::post(format!("/issues/{}/reopen", i.id), "Problema reaberto.");
        (IconName::RotateCcw, "Reabrir", Action::Call(call))
    }
}

pub async fn issues(api: &Api) -> ApiResult<Content> {
    let list: Vec<IssueDto> = all(api, "/issues").await?;
    let open = list.iter().filter(|i| i.status == IssueStatus::Open).count();
    let rows = list
        .into_iter()
        .map(|i| {
            let (icon, label, action) = settle(&i);
            Row::new(IconName::TriangleAlert, i.title.clone())
                .detail(join([
                    place(&i),
                    i.message.clone(),
                    i.reported_by.display_name.clone(),
                    if i.comment_count > 0 { count(i.comment_count as usize, "resposta", "respostas") } else { String::new() },
                ]))
                .cover(i.poster.clone())
                .badge(issue_name(i.issue_type), Tone::Neutral)
                .state(i.status.as_str())
                .open(Page::Issue(i.id))
                .tool(icon, label, action)
        })
        .collect();
    Ok(Content::rows(rows).note(if open > 0 { count(open, "aberto", "abertos") } else { String::new() }).empty(
        IconName::CircleCheck,
        "Nenhum problema relatado",
        "Relate um problema de imagem, som ou legenda na tela do filme ou da série.",
    ))
}

pub async fn issue(api: &Api, id: i64) -> ApiResult<Content> {
    let i: IssueDto = api.get(&format!("/issues/{id}")).await?;
    let (icon, label, action) = settle(&i);
    let (status, tone) = crate::format::state(i.status.as_str());
    let rows = i
        .comments
        .iter()
        .map(|c| Row::new(IconName::MessageSquare, c.message.clone()).detail(join([c.user.display_name.clone(), moment(c.created_at)])))
        .collect();
    let mut content = Content::rows(rows)
        .tool(IconName::MessageSquare, "Responder", Action::Ask(Ask::Comment(id)))
        .tool(icon, label, action)
        .tool(
            IconName::Trash,
            "Excluir",
            Action::Call(
                Call::delete(format!("/issues/{id}"), "Excluir este problema e as respostas?", "Problema excluído.")
                    .then(Page::Issues),
            ),
        )
        .empty(IconName::MessageSquare, "Nenhuma resposta", "Use Responder para contar o que foi feito.");
    content.head = Some(Head {
        detail: join([year(i.year), place(&i), format!("relatado por {}", i.reported_by.display_name), moment(i.created_at)]),
        title: i.title,
        cover: i.poster,
        overview: i.message,
        badges: vec![(issue_name(i.issue_type).into(), Tone::Neutral), (status, tone)],
    });
    Ok(content)
}

// ---------- Contas ----------

fn origin(source: &str) -> &str {
    match source {
        "jellyfin" => "Jellyfin",
        "emby" => "Emby",
        "plex" => "Plex",
        "oidc" => "Login único",
        _ => "",
    }
}

pub async fn users(api: &Api) -> ApiResult<Content> {
    let (list, me, servers) = tokio::join!(
        api.get::<Vec<UserDetailDto>>("/users"),
        api.get::<Value>("/auth/me"),
        api.get::<Vec<ImportServerDto>>("/users/import/servers"),
    );
    let (list, me) = (list?, me?["id"].as_i64());
    let note = count(list.len(), "conta", "contas");
    let rows = list
        .into_iter()
        .map(|u| {
            let ask = Action::Ask(Ask::User(Some(u.id)));
            let mut row = Row::new(IconName::User, u.display_name.clone())
                .detail(join([
                    if u.username == u.display_name { String::new() } else { u.username.clone() },
                    u.email.clone().unwrap_or_default(),
                    origin(&u.auth_source).into(),
                    count(u.request_count as usize, "pedido", "pedidos"),
                ]))
                .on_open(ask.clone())
                .tool(IconName::Pencil, "Editar", ask);
            if u.permissions.is_admin() {
                row = row.badge("Administra", Tone::Accent);
            }
            if Some(u.id) == me {
                return row.badge("Você", Tone::Neutral);
            }
            let question = format!("Excluir a conta \"{}\" e os pedidos dela?", u.display_name);
            row.tool(
                IconName::Trash,
                "Excluir",
                Action::Call(Call::delete(format!("/users/{}", u.id), question, "Conta excluída.")),
            )
        })
        .collect();
    let mut content =
        Content::rows(rows).note(note).tool(IconName::Plus, "Nova conta", Action::Ask(Ask::User(None)));
    // Sem servidor de mídia não há de onde trazer contas.
    for s in servers.unwrap_or_default() {
        content = content.tool(IconName::Users, format!("Trazer de {}", s.name), Action::Ask(Ask::ImportUsers(s.id, s.name)));
    }
    Ok(content)
}

// ---------- Formulários ----------

fn quotas(prefix: &str) -> [Field; 8] {
    let limit = |key: &str, label: &str| {
        field(&format!("{prefix}{key}"), label, Kind::Number).help("Vazio não limita.").nullable().advanced()
    };
    let days = |key: &str, label: &str| field(&format!("{prefix}{key}"), label, Kind::Number).nullable().advanced();
    [
        limit("movie_quota_limit", "Limite de filmes"),
        days("movie_quota_days", "Filmes: a cada quantos dias"),
        limit("tv_quota_limit", "Limite de temporadas"),
        days("tv_quota_days", "Temporadas: a cada quantos dias"),
        limit("book_quota_limit", "Limite de livros"),
        days("book_quota_days", "Livros: a cada quantos dias"),
        limit("music_quota_limit", "Limite de álbuns"),
        days("music_quota_days", "Álbuns: a cada quantos dias"),
    ]
}

pub async fn user(api: &Api, id: Option<i64>) -> ApiResult<Form> {
    let Some(id) = id else {
        let defaults: Value = api.get("/settings/requests").await?;
        return Ok(Form::new("Nova conta", Method::POST, "/users")
            .fields([
                field("username", "Usuário", Kind::Text).help("Letras, números, ponto, hífen e sublinhado.").required(),
                field("password", "Senha", Kind::Secret).help("Pelo menos 8 caracteres.").required(),
                field("display_name", "Nome mostrado", Kind::Text).nullable(),
                field("email", "E-mail", Kind::Text).nullable(),
                rights("permissions", "O que pode fazer").value(defaults["default_permissions"].clone()),
            ])
            .fields(quotas(""))
            .submit("Criar conta", "Conta criada."));
    };
    let path = format!("/users/{id}");
    let (item, me) = tokio::join!(api.get::<Value>(&path), api.get::<Value>("/auth/me"));
    let (item, me) = (item?, me?);
    let mut fields = vec![
        field("display_name", "Nome mostrado", Kind::Text).nullable(),
        field("email", "E-mail", Kind::Text).nullable(),
        rights("permissions", "O que pode fazer"),
    ];
    if item["has_password"] == true {
        fields.push(field("password", "Senha nova", Kind::Secret).help("Vazio mantém a atual.").nullable());
        if me["id"] == item["id"] {
            fields.push(field("current_password", "Senha atual", Kind::Secret).help("Só para trocar a senha.").nullable());
        }
    }
    fields.extend(quotas(""));
    let name = item["display_name"].as_str().unwrap_or("conta").to_owned();
    let mut form = edit(format!("Editar {name}"), path, &item, fields);
    // O que não está na tela volta como estava.
    form.base = json!({"avatar": item["avatar"], "locale": item["locale"]});
    Ok(form.submit("Salvar", "Conta salva."))
}

pub async fn import_users(api: &Api, id: i64, name: &str) -> ApiResult<Form> {
    let list: Vec<ExternalUserDto> = api.get(&format!("/users/import/{id}")).await?;
    let new: Vec<_> = list.into_iter().filter(|u| u.existing_user_id.is_none()).collect();
    if new.is_empty() {
        return Err(ApiError::local(format!("Todas as contas de {name} já estão aqui.")));
    }
    let every: Vec<Value> = new.iter().map(|u| json!(u.external_id)).collect();
    let options = new.into_iter().map(|u| choice(u.external_id, u.username)).collect();
    let defaults: Value = api.get("/settings/requests").await?;
    Ok(Form::new(format!("Trazer contas de {name}"), Method::POST, format!("/users/import/{id}"))
        .intro("Cada pessoa entra com a senha que já usa lá.")
        .fields([
            field("external_ids", "Contas", Kind::Multi(options)).value(every),
            rights("permissions", "O que podem fazer").value(defaults["default_permissions"].clone()),
        ])
        .submit("Trazer", "Contas criadas."))
}

pub async fn request(api: &Api, item: Value) -> ApiResult<Form> {
    let (users, me, settings) = tokio::join!(
        api.get::<Vec<UserDetailDto>>("/users"),
        api.get::<Value>("/auth/me"),
        api.get::<Value>("/settings/requests"),
    );
    let (users, me, settings) = (users?, me?, settings?);
    let people: Vec<Choice> = users.into_iter().map(|u| choice(u.id, u.display_name)).collect();
    let movie = item["kind"] == "movie";
    let mut fields = vec![field("user_id", "Para quem", Kind::Select(people)).value(me["id"].clone()).required()];
    if !movie {
        fields.push(field("seasons", "Temporadas", Kind::Numbers).help("Exemplo: 1, 2. Vazio pede todas.").nullable());
    }
    if settings[if movie { "enable_4k_movie" } else { "enable_4k_series" }] == true {
        fields.push(field("is_4k", "Em 4K", Kind::Bool));
    }
    Ok(Form::new(format!("Pedir {}", item["title"].as_str().unwrap_or("título")), Method::POST, "/requests")
        .intro("O pedido já entra aprovado, porque é você que administra este servidor.")
        .fields(fields)
        .base(json!({"kind": item["kind"], "tmdb_id": item["tmdb_id"]}))
        .submit("Pedir", "Pedido feito.")
        .then(Page::Requests))
}

pub async fn edit_request(api: &Api, id: i64) -> ApiResult<Form> {
    let r: RequestDto = api.get(&format!("/requests/{id}")).await?;
    let item = serde_json::to_value(&r).map_err(|e| ApiError::local(e.to_string()))?;
    let mut fields = Vec::new();
    if r.kind == MediaKind::Series {
        fields.push(field("seasons", "Temporadas", Kind::Numbers).help("Exemplo: 1, 2").required());
    }
    let same = |list: Vec<Choice>| {
        let mut list = none_first(list);
        list[0].label = "O dos ajustes de pedidos".into();
        Kind::Select(list)
    };
    fields.push(field("profile_id", "Perfil de qualidade", same(profiles(api, "video").await?)));
    fields.push(field("root_folder_id", "Pasta raiz", same(video_folders(api, r.kind).await?)));
    Ok(edit(format!("Pedido de {}", r.title), format!("/requests/{id}"), &item, fields).submit("Salvar", "Pedido salvo."))
}

pub fn decline(path: &str, title: &str) -> Form {
    Form::new(format!("Recusar {title}?"), Method::POST, format!("{path}/decline"))
        .fields([field("reason", "Motivo", Kind::Text).help("Quem pediu lê isto. Pode ficar vazio.").nullable()])
        .submit("Recusar", "Pedido recusado.")
}

pub fn report(kind: MediaKind, tmdb_id: u32, title: &str) -> Form {
    let mut fields = vec![field("issue_type", "O que está errado", select(&ISSUES)).value("video").required()];
    if kind == MediaKind::Series {
        fields.push(field("season", "Temporada", Kind::Number).help("Vazio vale para a série toda.").nullable());
        fields.push(field("episode", "Episódio", Kind::Number).nullable());
    }
    fields.push(field("message", "Descreva o problema", Kind::Text).required());
    Form::new(format!("Problema em {title}"), Method::POST, "/issues")
        .fields(fields)
        .base(json!({"kind": kind, "tmdb_id": tmdb_id}))
        .submit("Relatar", "Problema relatado.")
        .then(Page::Issues)
}

pub fn comment(id: i64) -> Form {
    Form::new("Responder", Method::POST, format!("/issues/{id}/comments"))
        .fields([field("message", "Resposta", Kind::Text).required()])
        .submit("Enviar", "Resposta enviada.")
}

/// Os ajustes de pedidos. O que a tela não mostra volta como veio.
pub async fn settings(api: &Api) -> ApiResult<Form> {
    let base: Value = api.get("/settings/requests").await?;
    let (quality, movies, series) = tokio::join!(
        profiles(api, "video"),
        video_folders(api, MediaKind::Movie),
        video_folders(api, MediaKind::Series),
    );
    let (quality, movies, series) = (none_first(quality?), none_first(movies?), none_first(series?));
    let on = |key: &str, label: &str| field(key, label, Kind::Bool);
    let mut fields = vec![
        on("search_on_approve", "Procurar assim que um pedido for aprovado"),
        on("partial_requests", "Permitir pedir só algumas temporadas"),
        on("auto_approve_movie", "Aprovar filmes sozinho"),
        on("auto_approve_series", "Aprovar séries sozinho"),
        on("auto_approve_book", "Aprovar livros sozinho"),
        on("auto_approve_music", "Aprovar música sozinho"),
        on("auto_approve_radio", "Aprovar podcasts sozinho"),
        field("movie.profile_id", "Perfil dos filmes", Kind::Select(quality.clone())).help("Nenhum usa o primeiro perfil."),
        field("movie.root_folder_id", "Pasta dos filmes", Kind::Select(movies.clone())),
        field("series.profile_id", "Perfil das séries", Kind::Select(quality.clone())),
        field("series.root_folder_id", "Pasta das séries", Kind::Select(series.clone())),
        field("minimum_availability", "Baixar filmes", select(&MIN_AVAILABILITY)),
        field("series_type", "Tipo das séries", select(&SERIES_TYPES)),
        on("season_folder", "Uma pasta por temporada"),
        on("enable_4k_movie", "Aceitar pedidos de filmes em 4K").advanced(),
        field("movie_4k.profile_id", "Perfil dos filmes em 4K", Kind::Select(quality.clone())).advanced(),
        field("movie_4k.root_folder_id", "Pasta dos filmes em 4K", Kind::Select(movies)).advanced(),
        on("enable_4k_series", "Aceitar pedidos de séries em 4K").advanced(),
        field("series_4k.profile_id", "Perfil das séries em 4K", Kind::Select(quality)).advanced(),
        field("series_4k.root_folder_id", "Pasta das séries em 4K", Kind::Select(series)).advanced(),
        rights("default_permissions", "O que uma conta nova pode fazer").advanced(),
    ];
    // Aqui o período é sempre um número; só o limite pode ficar vazio.
    fields.extend(quotas("").into_iter().map(|mut f| {
        f.nullable = f.key.ends_with("limit");
        f
    }));
    Ok(Form::new("", Method::PUT, "/settings/requests").fields(fields).base(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_permission_has_a_name() {
        let named = RIGHTS.iter().fold(Permissions::empty(), |all, (p, _)| all | *p);
        assert_eq!(named, Permissions::all());
    }

    #[test]
    fn only_what_a_request_allows_is_offered() {
        let labels = |s| decide(Row::default(), "/requests/1", s, "x").tools.into_iter().map(|t| t.label).collect::<Vec<_>>();
        assert_eq!(labels(RequestStatus::Pending), ["Aprovar", "Recusar"]);
        assert_eq!(labels(RequestStatus::Declined), ["Aprovar"]);
        assert_eq!(labels(RequestStatus::Failed), ["Tentar de novo", "Recusar"]);
        assert!(labels(RequestStatus::Processing).is_empty());
    }
}
