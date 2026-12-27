//! Monta os formulários: busca no servidor os valores atuais e as opções de cada campo.

use axum::http::Method;
use reelix_api_types::content::ContentRootFolderDto;
use reelix_api_types::library::{ImportCandidateDto, MediaKind, RootFolderDto};
use reelix_api_types::profiles::{CustomFormat, QualityProfile};
use reelix_api_types::providers::{ProviderDto, ProviderKind, ProviderSchemaDto, TagDto};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{Api, ApiError, ApiResult};
use crate::form::{Choice, Field, Form, Kind, choice, field, lookup};
use crate::format::wire;
use crate::model::{Ask, Media, Page, Settings, kind_name};
use crate::{custom, manual, people};

pub const MIN_AVAILABILITY: [(&str, &str); 3] =
    [("announced", "Quando for anunciado"), ("in_cinemas", "Quando estiver nos cinemas"), ("released", "Quando for lançado")];
pub const SERIES_TYPES: [(&str, &str); 3] = [("standard", "Padrão"), ("daily", "Diária"), ("anime", "Anime")];
const SERIES_MONITOR: [(&str, &str); 8] = [
    ("all", "Todos os episódios"),
    ("future", "Só os que ainda vão ao ar"),
    ("missing", "Os que faltam e os futuros"),
    ("existing", "Os que já tenho e os futuros"),
    ("first_season", "Primeira temporada"),
    ("latest_season", "Última temporada"),
    ("pilot", "Só o piloto"),
    ("none", "Nenhum"),
];
const NEW_ITEMS: [(&str, &str); 2] = [("all", "Monitorar"), ("none", "Não monitorar")];
const FOLLOW: [(&str, &str); 3] = [("all", "Todos os episódios"), ("from_now_on", "Só os próximos"), ("none", "Nenhum")];

pub fn select(options: &[(&str, &str)]) -> Kind {
    Kind::Select(options.iter().map(|(v, l)| choice(*v, *l)).collect())
}

pub fn none_first(mut options: Vec<Choice>) -> Vec<Choice> {
    options.insert(0, choice(Value::Null, "Nenhum"));
    options
}

pub async fn profiles(api: &Api, family: &str) -> ApiResult<Vec<Choice>> {
    let list: Vec<QualityProfile> = api.get(&format!("/qualityprofiles?kind={family}")).await?;
    Ok(list.into_iter().map(|p| choice(p.id, p.name)).collect())
}

pub async fn video_folders(api: &Api, media: MediaKind) -> ApiResult<Vec<Choice>> {
    let list: Vec<RootFolderDto> = api.get("/rootfolders").await?;
    Ok(list.into_iter().filter(|f| f.media_kind == media).map(|f| choice(f.id, f.path)).collect())
}

/// Pastas de livros, música ou podcasts. `kind` separa e-books de audiolivros.
async fn folders(api: &Api, path: &str, kind: &str) -> ApiResult<Vec<Choice>> {
    let list: Vec<ContentRootFolderDto> = api.get(path).await?;
    Ok(list.into_iter().filter(|f| wire(&f.kind) == kind).map(|f| choice(f.id, f.path)).collect())
}

async fn metadata_profiles(api: &Api) -> ApiResult<Vec<Choice>> {
    #[derive(Deserialize)]
    struct Named {
        id: i64,
        name: String,
    }
    let list: Vec<Named> = api.get("/metadataprofiles").await?;
    Ok(list.into_iter().map(|p| choice(p.id, p.name)).collect())
}

/// O campo de etiquetas, só quando existe alguma.
async fn tags(api: &Api) -> ApiResult<Option<Field>> {
    let list: Vec<TagDto> = api.get("/tags").await?;
    let options: Vec<_> = list.into_iter().map(|t| choice(t.id, t.label)).collect();
    Ok((!options.is_empty()).then(|| field("tags", "Etiquetas", Kind::Multi(options)).advanced()))
}

/// Escolha obrigatória que já vem com a primeira opção.
fn first(key: &str, label: &str, options: Vec<Choice>) -> Field {
    let value = options.first().map_or(Value::Null, |c| c.value.clone());
    field(key, label, Kind::Select(options)).value(value).required()
}

fn need_folder(options: Vec<Choice>, what: &str) -> ApiResult<Vec<Choice>> {
    if options.is_empty() {
        return Err(ApiError::local(format!("Antes, escolha uma pasta de {what} em Pastas.")));
    }
    Ok(options)
}

/// Só os campos do formulário vão no pedido, com os valores atuais de `item`.
pub fn edit(title: String, path: String, item: &Value, fields: Vec<Field>) -> Form {
    let mut form = Form::new(title, Method::PUT, path);
    form.fields = fields;
    for f in &mut form.fields {
        if let Some(v) = lookup(item, &f.key) {
            f.value = v.clone();
        }
    }
    form
}

fn title_of(item: &Value) -> String {
    let name = item.get("title").or_else(|| item.get("name")).and_then(Value::as_str);
    name.unwrap_or("item").to_owned()
}

fn move_files() -> Field {
    field("move_files", "Mover os arquivos se a pasta mudar", Kind::Bool).value(true)
}

pub async fn build(api: &Api, ask: Ask) -> ApiResult<Form> {
    match ask {
        Ask::Add(media, item) => add(api, media, item).await,
        Ask::EditMovie(id) => {
            let item: Value = api.get(&format!("/movies/{id}")).await?;
            let mut fields = vec![
                field("monitored", "Monitorado", Kind::Bool),
                field("quality_profile_id", "Perfil de qualidade", Kind::Select(profiles(api, "video").await?)).required(),
                field("minimum_availability", "Baixar", select(&MIN_AVAILABILITY)),
                field("root_folder_id", "Pasta raiz", Kind::Select(video_folders(api, MediaKind::Movie).await?)).required(),
                move_files(),
            ];
            fields.extend(tags(api).await?);
            Ok(edit(format!("Editar {}", title_of(&item)), format!("/movies/{id}"), &item, fields))
        }
        Ask::EditSeries(id) => {
            let item: Value = api.get(&format!("/series/{id}")).await?;
            let mut fields = vec![
                field("monitored", "Monitorada", Kind::Bool),
                field("quality_profile_id", "Perfil de qualidade", Kind::Select(profiles(api, "video").await?)).required(),
                field("series_type", "Tipo", select(&SERIES_TYPES)),
                field("monitor_new_items", "Temporadas novas", select(&NEW_ITEMS)),
                field("season_folder", "Uma pasta por temporada", Kind::Bool),
                field("root_folder_id", "Pasta raiz", Kind::Select(video_folders(api, MediaKind::Series).await?)).required(),
                move_files(),
            ];
            fields.extend(tags(api).await?);
            Ok(edit(format!("Editar {}", title_of(&item)), format!("/series/{id}"), &item, fields))
        }
        Ask::EditAuthor(id) => {
            let item: Value = api.get(&format!("/authors/{id}")).await?;
            let mut fields = vec![field("monitored", "Monitorado", Kind::Bool)];
            fields.push(field("monitor_new_items", "Livros novos", select(&NEW_ITEMS)));
            fields.extend(book_places(api, false).await?);
            fields.push(move_files());
            fields.extend(tags(api).await?);
            Ok(edit(format!("Editar {}", title_of(&item)), format!("/authors/{id}"), &item, fields))
        }
        Ask::EditArtist(id) => {
            let item: Value = api.get(&format!("/artists/{id}")).await?;
            let mut fields = vec![
                field("monitored", "Monitorado", Kind::Bool),
                field(
                    "monitor_new_items",
                    "Álbuns novos",
                    select(&[("all", "Monitorar"), ("new", "Só lançamentos futuros"), ("none", "Não monitorar")]),
                ),
                field("quality_profile_id", "Perfil de qualidade", Kind::Select(profiles(api, "music").await?)).required(),
                field("metadata_profile_id", "Tipos de álbum", Kind::Select(metadata_profiles(api).await?)).required(),
                field("root_folder_id", "Pasta raiz", Kind::Select(folders(api, "/musicrootfolders", "music").await?)).required(),
                move_files(),
            ];
            fields.extend(tags(api).await?);
            Ok(edit(format!("Editar {}", title_of(&item)), format!("/artists/{id}"), &item, fields))
        }
        Ask::EditRadio(id) => {
            let item: Value = api.get(&format!("/radio/shows/{id}")).await?;
            let roots = none_first(folders(api, "/radio/rootfolders", "radio").await?);
            let mut fields = vec![
                field("monitored", "Monitorado", Kind::Bool),
                field("follow", "Baixar", select(&FOLLOW)),
                field("root_folder_id", "Pasta raiz", Kind::Select(roots)),
            ];
            fields.extend(tags(api).await?);
            Ok(edit(format!("Editar {}", title_of(&item)), format!("/radio/shows/{id}"), &item, fields))
        }
        Ask::Delete(what, path, then) => Ok(Form::delete(&what, path, then)),
        Ask::Provider(kind, implementation, id) => provider(api, kind, &implementation, id).await,
        Ask::Folder(media) => Ok(folder(media)),
        Ask::ImportFolder { root, path, media } => import_folder(api, root, path, media).await,
        Ask::Profile(id) => profile(api, id).await,
        Ask::ImportFormats => {
            let mut json = field("", "JSON", Kind::Json).required();
            json.help = "Cole o JSON exportado do Radarr, do Sonarr ou do TRaSH Guides.".into();
            Ok(Form::new("Importar formatos personalizados", Method::POST, "/customformats/import")
                .fields([json])
                .submit("Importar", "Formatos importados."))
        }
        Ask::ReleaseRule(id) => release_rule(api, id).await,
        Ask::DelayRule(id) => {
            let base: Value = api.get(&format!("/delayprofiles/{id}")).await?;
            Ok(Form::new("Espera antes de baixar", Method::PUT, format!("/delayprofiles/{id}"))
                .intro("Dá tempo para um release melhor aparecer antes de baixar o primeiro.")
                .fields([
                    field(
                        "preferred_protocol",
                        "Protocolo preferido",
                        select(&[("torrent", "Torrent"), ("usenet", "Usenet"), ("soulseek", "Soulseek")]),
                    ),
                    field("enable_torrent", "Usar torrent", Kind::Bool),
                    field("torrent_delay", "Espera para torrent (minutos)", Kind::Number),
                    field("enable_usenet", "Usar Usenet", Kind::Bool),
                    field("usenet_delay", "Espera para Usenet (minutos)", Kind::Number),
                    field("enable_soulseek", "Usar Soulseek", Kind::Bool),
                    field("soulseek_delay", "Espera para Soulseek (minutos)", Kind::Number),
                    field("bypass_if_highest_quality", "Não esperar pela melhor qualidade", Kind::Bool),
                ])
                .base(base))
        }
        Ask::PathMapping(id) => {
            let (method, path, base) = match id {
                Some(id) => {
                    let list: Vec<Value> = api.get("/remotepathmappings").await?;
                    let base = list.into_iter().find(|m| m["id"] == id);
                    let base = base.ok_or_else(|| ApiError::local("Este mapeamento não existe mais."))?;
                    (Method::PUT, format!("/remotepathmappings/{id}"), base)
                }
                None => (Method::POST, "/remotepathmappings".into(), json!({})),
            };
            Ok(Form::new("Pasta remota", method, path)
                .intro("Use quando o cliente de download roda em outro computador e vê a pasta com outro caminho.")
                .fields([
                    field("host", "Endereço do cliente", Kind::Text).help("Igual ao da conexão, sem a porta.").required(),
                    field("remote_path", "Pasta no cliente", Kind::Text).required(),
                    field("local_path", "A mesma pasta neste computador", Kind::Folder).required(),
                ])
                .base(base)
                .submit("Salvar", "Mapeamento salvo."))
        }
        Ask::Download => Ok(download()),
        Ask::BackupSettings => {
            let overview: Value = api.get("/system/backups").await?;
            let base = overview.get("settings").cloned().unwrap_or_else(|| json!({}));
            Ok(Form::new("Agenda de backups", Method::PUT, "/system/backups/settings")
                .fields([
                    field("interval_days", "Intervalo em dias", Kind::Number).help("0 desliga os backups automáticos."),
                    field("retention", "Quantos backups automáticos guardar", Kind::Number),
                ])
                .base(base))
        }
        Ask::Migrate => Ok(migrate()),
        Ask::Request(item) => people::request(api, item).await,
        Ask::EditRequest(id) => people::edit_request(api, id).await,
        Ask::Decline(path, title) => Ok(people::decline(&path, &title)),
        Ask::Report(kind, tmdb_id, title) => Ok(people::report(kind, tmdb_id, &title)),
        Ask::Comment(id) => Ok(people::comment(id)),
        Ask::User(id) => people::user(api, id).await,
        Ask::ImportUsers(id, name) => people::import_users(api, id, &name).await,
        Ask::Format(id) => custom::form(api, id).await,
        Ask::Condition { format, kind, at } => custom::condition(api, format, &kind, at).await,
        Ask::Manual { item, media, id, season } => manual::form(api, item, media, id, season).await,
        Ask::QueueRemove(id) => {
            let mut form = Form::new("Remover da fila?", Method::DELETE, format!("/queue/{id}"))
                .fields([
                    field("remove_from_client", "Remover também do cliente de download", Kind::Bool).value(true),
                    field("blocklist", "Bloquear este release", Kind::Bool),
                    field("skip_redownload", "Não procurar outro no lugar", Kind::Bool),
                ])
                .submit("Remover", "Removido da fila.");
            form.danger = true;
            form.in_query = true;
            Ok(form)
        }
    }
}

/// Perfil e pasta de e-books e de audiolivros. Cada formato pode ficar sem nenhum.
async fn book_places(api: &Api, adding: bool) -> ApiResult<Vec<Field>> {
    let ebook = folders(api, "/bookrootfolders", "ebook").await?;
    let audio = folders(api, "/bookrootfolders", "audiobook").await?;
    if adding && ebook.is_empty() && audio.is_empty() {
        need_folder(Vec::new(), "livros")?;
    }
    let mut fields = Vec::new();
    for (profile, root, label, family, places) in [
        ("quality_profile_id", "root_folder_id", "e-books", "ebook", ebook),
        ("audio_quality_profile_id", "audio_root_folder_id", "audiolivros", "audiobook", audio),
    ] {
        let list = profiles(api, family).await?;
        // Sem pasta para o formato, ele começa desligado.
        let start = |options: &[Choice]| {
            if adding && !places.is_empty() { options.first().map_or(Value::Null, |c| c.value.clone()) } else { Value::Null }
        };
        let (p, r) = (start(&list), start(&places));
        fields.push(field(profile, &format!("Perfil de {label}"), Kind::Select(none_first(list))).value(p));
        fields.push(field(root, &format!("Pasta de {label}"), Kind::Select(none_first(places))).value(r));
    }
    Ok(fields)
}

async fn add(api: &Api, media: Media, mut item: Value) -> ApiResult<Form> {
    let title = item.as_object_mut().and_then(|o| o.remove("title"));
    let title = format!("Adicionar {}", title.as_ref().and_then(Value::as_str).unwrap_or("item"));
    let search = || field("search_on_add", "Procurar um release agora", Kind::Bool).value(true);
    let (path, mut fields) = match media {
        Media::Movie => (
            "/movies",
            vec![
                first("root_folder_id", "Pasta", need_folder(video_folders(api, MediaKind::Movie).await?, "filmes")?),
                first("quality_profile_id", "Perfil de qualidade", profiles(api, "video").await?),
                field(
                    "monitor",
                    "Monitorar",
                    select(&[("movie_only", "Só o filme"), ("movie_and_collection", "O filme e a coleção"), ("none", "Nada")]),
                )
                .value("movie_only"),
                field("minimum_availability", "Baixar", select(&MIN_AVAILABILITY)).value("released"),
                search(),
            ],
        ),
        Media::Series => (
            "/series",
            vec![
                first("root_folder_id", "Pasta", need_folder(video_folders(api, MediaKind::Series).await?, "séries")?),
                first("quality_profile_id", "Perfil de qualidade", profiles(api, "video").await?),
                field("monitor", "Monitorar", select(&SERIES_MONITOR)).value("all"),
                field("series_type", "Tipo", select(&SERIES_TYPES)).value("standard"),
                field("season_folder", "Uma pasta por temporada", Kind::Bool).value(true),
                field("monitor_new_items", "Temporadas novas", select(&NEW_ITEMS)).value("all").advanced(),
                search(),
            ],
        ),
        Media::Author => {
            let mut fields = book_places(api, true).await?;
            fields.push(
                field(
                    "monitor",
                    "Monitorar",
                    select(&[("all", "Todos os livros"), ("future", "Só os próximos"), ("missing", "Os que faltam"), ("none", "Nenhum")]),
                )
                .value("all"),
            );
            fields.push(field("monitor_new_items", "Livros novos", select(&NEW_ITEMS)).value("all").advanced());
            fields.push(search());
            ("/authors", fields)
        }
        Media::Book => {
            let formats = vec![choice("ebook", "E-book"), choice("audiobook", "Audiolivro")];
            let mut fields = vec![field("formats", "Formatos", Kind::Multi(formats)).value(json!(["ebook"]))];
            fields.extend(book_places(api, true).await?);
            fields.push(search());
            ("/books", fields)
        }
        Media::Artist | Media::Album => {
            let roots = need_folder(folders(api, "/musicrootfolders", "music").await?, "música")?;
            let mut fields = vec![
                first("root_folder_id", "Pasta", roots),
                first("quality_profile_id", "Perfil de qualidade", profiles(api, "music").await?),
                first("metadata_profile_id", "Tipos de álbum", metadata_profiles(api).await?),
            ];
            if media == Media::Artist {
                fields.push(
                    field(
                        "monitor",
                        "Monitorar",
                        select(&[
                            ("all", "Todos os álbuns"),
                            ("future", "Só os próximos"),
                            ("missing", "Os que faltam"),
                            ("latest", "O mais recente"),
                            ("first", "O primeiro"),
                            ("none", "Nenhum"),
                        ]),
                    )
                    .value("all"),
                );
            }
            fields.push(search());
            (if media == Media::Artist { "/artists" } else { "/albums" }, fields)
        }
        Media::Radio => {
            let roots = folders(api, "/radio/rootfolders", "radio").await?;
            let start = roots.first().map_or(Value::Null, |c| c.value.clone());
            let fields = vec![
                field("root_folder_id", "Pasta", Kind::Select(none_first(roots))).value(start),
                field("follow", "Baixar", select(&FOLLOW)).value("from_now_on"),
            ];
            ("/radio/shows", fields)
        }
    };
    fields.extend(tags(api).await?.map(|t| t.value(json!([]))));
    Ok(Form::new(title, Method::POST, path).fields(fields).base(item).submit("Adicionar", "Adicionado à biblioteca."))
}

async fn provider(api: &Api, kind: ProviderKind, implementation: &str, id: Option<i64>) -> ApiResult<Form> {
    let root = format!("/{}", kind.path());
    let schemas: Vec<ProviderSchemaDto> = api.get(&format!("{root}/schema")).await?;
    let schema = schemas
        .into_iter()
        .map(|s| s.schema)
        .find(|s| s.implementation == implementation)
        .ok_or_else(|| ApiError::local(format!("O tipo \"{implementation}\" não existe mais neste servidor.")))?;
    let saved: Option<ProviderDto> = match id {
        Some(id) => {
            let list: Vec<ProviderDto> = api.get(&root).await?;
            Some(list.into_iter().find(|p| p.id == id).ok_or_else(|| ApiError::local("Esta conexão não existe mais."))?)
        }
        None => None,
    };
    let base = match &saved {
        Some(p) => json!({"id": p.id, "implementation": p.implementation, "name": p.name, "enabled": p.enabled,
            "priority": p.priority, "tags": p.tags, "settings": p.settings}),
        None => json!({"implementation": implementation, "name": schema.name, "enabled": true, "priority": 25,
            "tags": [], "settings": {}}),
    };
    let mut fields = vec![field("name", "Nome", Kind::Text).required(), field("enabled", "Ativo", Kind::Bool)];
    let settings = saved.as_ref().map(|p| &p.settings);
    fields.extend(schema.fields.iter().map(|f| Field::from_schema(f, settings.and_then(|s| s.get(&f.name)))));
    fields.push(field("priority", "Prioridade", Kind::Number).help("De 1 a 50. O menor número vem primeiro.").advanced());
    fields.extend(tags(api).await?);
    let (method, path) = match id {
        Some(id) => (Method::PUT, format!("{root}/{id}")),
        None => (Method::POST, root.clone()),
    };
    Ok(Form::new(format!("{}: {}", kind_name(kind), schema.name), method, path)
        .intro(schema.description.unwrap_or_default())
        .fields(fields)
        .base(base)
        .test(format!("{root}/test"))
        .submit("Salvar", "Conexão salva.")
        .then(Page::Providers(kind)))
}

fn folder(media: Media) -> Form {
    let place = field("path", "Pasta", Kind::Folder).required();
    let (title, path, key, kind) = match media {
        Media::Movie => ("Pasta de filmes", "/rootfolders", "media_kind", Some("movie")),
        Media::Series => ("Pasta de séries", "/rootfolders", "media_kind", Some("series")),
        Media::Author | Media::Book => ("Pasta de livros", "/bookrootfolders", "kind", None),
        Media::Artist | Media::Album => ("Pasta de música", "/musicrootfolders", "kind", Some("music")),
        Media::Radio => ("Pasta de podcasts", "/radio/rootfolders", "kind", Some("radio")),
    };
    let form = Form::new(title, Method::POST, path)
        .intro("O Reelioz guarda aqui os arquivos importados, uma pasta por item.")
        .fields([place])
        .submit("Adicionar", "Pasta adicionada.");
    match kind {
        Some(kind) => form.base(json!({key: kind})),
        None => form.fields([field(key, "Para", select(&[("ebook", "E-books"), ("audiobook", "Audiolivros")])).value("ebook")]),
    }
}

async fn import_folder(api: &Api, root: i64, path: String, media: Media) -> ApiResult<Form> {
    let found: Vec<ImportCandidateDto> =
        api.post("/libraryimport/match", &json!({"root_folder_id": root, "paths": [path]})).await?;
    let Some(folder) = found.into_iter().next() else {
        return Err(ApiError::local("Esta pasta não está mais disponível para importar."));
    };
    let options: Vec<Choice> = folder
        .suggestions
        .iter()
        .filter_map(|s| {
            let year = s.year.map(|y| format!(" ({y})")).unwrap_or_default();
            Some(choice(s.tmdb_id?, format!("{}{year}", s.title)))
        })
        .collect();
    if options.is_empty() {
        let why = folder.lookup_error.unwrap_or_else(|| "nenhum título parecido no TMDB".into());
        return Err(ApiError::local(format!("Não deu para identificar \"{}\": {why}.", folder.folder.name)));
    }
    let mut fields = vec![
        first("items.0.tmdb_id", "Título", options),
        first("items.0.quality_profile_id", "Perfil de qualidade", profiles(api, "video").await?),
        field("items.0.monitored", "Monitorar", Kind::Bool).value(true),
    ];
    if media == Media::Movie {
        fields.push(field("items.0.minimum_availability", "Baixar", select(&MIN_AVAILABILITY)).value("released"));
    } else {
        fields.push(field("items.0.monitor", "Episódios monitorados", select(&SERIES_MONITOR)).value("all"));
        fields.push(field("items.0.series_type", "Tipo", select(&SERIES_TYPES)).value("standard"));
        fields.push(field("items.0.season_folder", "Uma pasta por temporada", Kind::Bool).value(true));
    }
    fields.push(field("search_on_add", "Procurar o que falta agora", Kind::Bool).value(false));
    Ok(Form::new(format!("Importar {}", folder.folder.name), Method::POST, "/libraryimport")
        .fields(fields)
        .base(json!({"root_folder_id": root, "items": [{"path": path, "tags": []}], "search_on_add": false}))
        .submit("Importar", "Pasta importada."))
}

async fn profile(api: &Api, id: i64) -> ApiResult<Form> {
    let path = format!("/qualityprofiles/{id}");
    let mut p: QualityProfile = api.get(&path).await?;
    let formats: Vec<CustomFormat> = api.get("/customformats").await?;
    for f in &formats {
        if !p.format_items.iter().any(|i| i.format_id == f.id) {
            p.format_items.push(reelix_api_types::profiles::FormatItem { format_id: f.id, score: 0 });
        }
    }
    let name = |i: &reelix_api_types::profiles::ProfileItem| {
        i.name.clone().or_else(|| i.quality.map(|q| q.name().to_owned())).unwrap_or_default()
    };
    let cutoffs = p
        .items
        .iter()
        .rev()
        .filter_map(|i| Some(choice(i.id.or_else(|| i.quality.map(|q| u32::from(q.id())))?, name(i))))
        .collect();
    let mut fields = vec![
        field("name", "Nome", Kind::Text).required(),
        field("upgrade_allowed", "Trocar por versões melhores", Kind::Bool),
        field("cutoff", "Parar de melhorar em", Kind::Select(cutoffs)),
        field("min_format_score", "Pontuação mínima", Kind::Number).advanced(),
        field("cutoff_format_score", "Parar de melhorar na pontuação", Kind::Number).advanced(),
    ];
    // As melhores qualidades estão no fim da lista do servidor.
    fields.extend(p.items.iter().enumerate().rev().map(|(i, item)| field(&format!("items.{i}.allowed"), &name(item), Kind::Bool)));
    fields.extend(p.format_items.iter().enumerate().map(|(i, item)| {
        let label = formats.iter().find(|f| f.id == item.format_id).map_or("Formato", |f| f.name.as_str());
        field(&format!("format_items.{i}.score"), &format!("Pontos: {label}"), Kind::Number).advanced()
    }));
    let base = serde_json::to_value(&p).map_err(|e| ApiError::local(e.to_string()))?;
    Ok(Form::new(format!("Perfil {}", p.name), Method::PUT, path)
        .intro("Marque as qualidades aceitas. As de cima são as preferidas.")
        .fields(fields)
        .base(base))
}

async fn release_rule(api: &Api, id: Option<i64>) -> ApiResult<Form> {
    let indexers: Vec<ProviderDto> = api.get("/indexers").await?;
    let mut options = vec![choice(Value::Null, "Todos")];
    options.extend(indexers.into_iter().map(|i| choice(i.id, i.name)));
    let (method, path, base) = match id {
        Some(id) => {
            let path = format!("/releaseprofiles/{id}");
            let base = api.get(&path).await?;
            (Method::PUT, path, base)
        }
        None => {
            let base = json!({"id": 0, "name": "", "enabled": true, "required": [], "ignored": [], "indexer_id": null, "tags": []});
            (Method::POST, "/releaseprofiles".into(), base)
        }
    };
    let mut fields = vec![
        field("name", "Nome", Kind::Text).required(),
        field("enabled", "Ativa", Kind::Bool),
        field("required", "Precisa ter uma destas palavras", Kind::List).help("Separe por vírgula."),
        field("ignored", "Não pode ter nenhuma destas", Kind::List).help("Separe por vírgula."),
        field("indexer_id", "Vale para o indexer", Kind::Select(options)),
    ];
    fields.extend(tags(api).await?);
    Ok(Form::new("Palavras exigidas e ignoradas", method, path).fields(fields).base(base).submit("Salvar", "Regra salva."))
}

fn download() -> Form {
    Form::new("Novo download direto", Method::POST, "/downloads")
        .intro("Baixe só conteúdo seu, livre ou que você tem permissão para copiar.")
        .fields([
            field("url", "Link", Kind::Text).required(),
            field("source", "Origem", select(&[("youtube", "YouTube"), ("spotify", "Spotify")])).value("youtube"),
            field("mode", "Baixar", select(&[("audio", "Só o áudio"), ("video", "Vídeo")])).value("audio"),
            field(
                "format",
                "Formato",
                select(&[
                    ("original", "Original (áudio)"),
                    ("mp3", "MP3"),
                    ("m4a", "M4A"),
                    ("opus", "Opus"),
                    ("flac", "FLAC"),
                    ("ogg", "Ogg (Spotify)"),
                    ("mkv", "MKV (vídeo)"),
                    ("mp4", "MP4 (vídeo)"),
                ]),
            )
            .value("original"),
            field(
                "max_height",
                "Resolução máxima",
                Kind::Select(vec![
                    choice(Value::Null, "Sem limite"),
                    choice(720, "720p"),
                    choice(1080, "1080p"),
                    choice(2160, "2160p"),
                ]),
            )
            .help("Só para vídeo."),
            field(
                "spotify_quality",
                "Qualidade no Spotify",
                Kind::Select(vec![
                    choice(Value::Null, "Automática"),
                    choice("normal", "Normal"),
                    choice("high", "Alta"),
                    choice("very_high", "Muito alta"),
                ]),
            )
            .advanced(),
            field("playlist", "Baixar a playlist inteira", Kind::Bool),
        ])
        .submit("Baixar", "Download na fila.")
}

fn migrate() -> Form {
    let categories = [
        ("tag", "Etiquetas"),
        ("root_folder", "Pastas raiz"),
        ("quality_profile", "Perfis de qualidade"),
        ("indexer", "Indexers"),
        ("download_client", "Clientes de download"),
        ("remote_path_mapping", "Pastas remotas"),
        ("movie", "Filmes"),
        ("series", "Séries"),
        ("author", "Autores"),
        ("artist", "Artistas"),
        ("user", "Usuários"),
        ("request", "Pedidos"),
    ];
    let options = categories.iter().map(|(v, l)| choice(*v, *l)).collect();
    Form::new("Migrar de outro programa", Method::POST, "/system/migrate/run")
        .intro("Copia a configuração e a biblioteca. O programa de origem não é alterado.")
        .fields([
            field(
                "source",
                "Programa",
                select(&[
                    ("sonarr", "Sonarr"),
                    ("radarr", "Radarr"),
                    ("prowlarr", "Prowlarr"),
                    ("readarr", "Readarr"),
                    ("lidarr", "Lidarr"),
                    ("jellyseerr", "Jellyseerr"),
                ]),
            )
            .value("sonarr"),
            field("url", "Endereço", Kind::Text).help("Exemplo: http://192.168.1.10:8989").required(),
            field("api_key", "Chave da API", Kind::Secret).help("Fica em Settings, General no programa de origem.").required(),
            field("categories", "O que trazer", Kind::Multi(options)).help("Nada marcado traz tudo."),
            field("search_missing", "Procurar o que falta depois", Kind::Bool),
            field("path_rewrites.0.from", "Pasta como a origem a vê", Kind::Text)
                .help("Só quando os caminhos são diferentes, como no Docker.")
                .advanced(),
            field("path_rewrites.0.to", "A mesma pasta neste computador", Kind::Text).advanced(),
        ])
        .base(json!({"path_rewrites": [{"from": "", "to": ""}]}))
        .test("/system/migrate/test")
        .submit("Migrar", "Migração iniciada.")
        .then(Page::Tasks)
}

/// Uma tela de ajustes. O que ela não mostra volta ao servidor como veio.
pub async fn settings(api: &Api, which: Settings) -> ApiResult<Form> {
    let text = |key: &str, label: &str| field(key, label, Kind::Text);
    let maybe = |key: &str, label: &str| field(key, label, Kind::Text).nullable();
    let on = |key: &str, label: &str| field(key, label, Kind::Bool);
    let number = |key: &str, label: &str| field(key, label, Kind::Number);
    let secret = |key: &str, label: &str| field(key, label, Kind::Secret).nullable();
    let (path, intro, fields) = match which {
        Settings::Requests => return people::settings(api).await,
        Settings::Look => return Err(ApiError::local("A aparência não tem ajustes no servidor.")),
        Settings::Metadata => (
            "/settings/metadata",
            "De onde vêm títulos, sinopses e capas. As chaves do TMDB e do TheTVDB são gratuitas.",
            vec![
                secret("tmdb_api_key", "Chave da API do TMDB"),
                secret("tmdb_read_token", "Token de leitura do TMDB").help("Pode ser usado no lugar da chave."),
                secret("tvdb_api_key", "Chave da API do TheTVDB"),
                secret("tvdb_pin", "PIN do TheTVDB"),
                text("language", "Idioma").help("Exemplo: pt-BR"),
                maybe("region", "Região").help("Exemplo: BR"),
            ],
        ),
        Settings::Indexers => (
            "/settings/indexers",
            "",
            vec![
                number("rss_interval_minutes", "Procurar novidades a cada (minutos)").help("De 10 a 120. 0 desliga."),
                on("allow_private_addresses", "Permitir endereços da rede local"),
                maybe("flaresolverr_url", "Endereço do FlareSolverr"),
            ],
        ),
        Settings::Definitions => (
            "/settings/definitions",
            "O catálogo de indexers vem de um repositório público e pode se atualizar sozinho.",
            vec![
                on("enabled", "Atualizar automaticamente"),
                number("auto_update_hours", "Intervalo em horas"),
                text("source_url", "Endereço do catálogo"),
                text("schema_version", "Versão do esquema").advanced(),
            ],
        ),
        Settings::Naming => (
            "/settings/naming",
            "Modelos de nome para as pastas e os arquivos importados.",
            vec![
                on("rename_files", "Renomear ao importar"),
                on("replace_illegal_characters", "Trocar caracteres inválidos"),
                field(
                    "colon_replacement",
                    "Dois-pontos viram",
                    select(&[
                        ("delete", "Nada"),
                        ("dash", "Hífen"),
                        ("space_dash", "Espaço e hífen"),
                        ("space_dash_space", "Hífen entre espaços"),
                        ("smart", "Conforme o caso"),
                    ]),
                ),
                text("movie_folder_format", "Pasta do filme"),
                text("movie_file_format", "Arquivo do filme"),
                text("series_folder_format", "Pasta da série"),
                text("season_folder_format", "Pasta da temporada"),
                text("specials_folder_format", "Pasta dos especiais"),
                text("standard_episode_format", "Episódio"),
                text("daily_episode_format", "Episódio diário"),
                text("anime_episode_format", "Episódio de anime"),
                field(
                    "multi_episode_style",
                    "Vários episódios num arquivo",
                    select(&[
                        ("extend", "S01E01-02-03"),
                        ("duplicate", "S01E01 - S01E02"),
                        ("repeat", "S01E01E02E03"),
                        ("scene", "S01E01-E02-E03"),
                        ("range", "S01E01-03"),
                        ("prefixed_range", "S01E01-E03"),
                    ]),
                ),
            ],
        ),
        Settings::Files => (
            "/settings/mediamanagement",
            "",
            vec![
                field(
                    "import_mode",
                    "Ao importar",
                    select(&[
                        ("hardlink_or_copy", "Hardlink, ou copiar se não der"),
                        ("copy", "Sempre copiar"),
                        ("move", "Mover"),
                    ]),
                ),
                field("recycle_bin_path", "Pasta da lixeira", Kind::Folder)
                    .nullable()
                    .help("Vazio apaga os arquivos de vez."),
                number("recycle_bin_retention_days", "Dias na lixeira").help("0 guarda para sempre."),
                number("minimum_free_space_mb", "Espaço livre mínimo (MB)"),
                on("delete_empty_folders", "Apagar pastas vazias"),
                on("create_empty_folders", "Criar a pasta ao adicionar um item"),
                on("unmonitor_deleted", "Parar de monitorar o que foi apagado fora do Reelioz"),
                on("import_extra_files", "Importar legendas e outros arquivos junto"),
                field("extra_file_extensions", "Extensões importadas junto", Kind::List).help("Exemplo: srt, nfo"),
                field(
                    "rescan_after_refresh",
                    "Reler a pasta após atualizar os dados",
                    select(&[("always", "Sempre"), ("after_manual", "Só se eu pedir"), ("never", "Nunca")]),
                ),
                on("analyze_video_files", "Ler dados técnicos dos vídeos com ffprobe"),
                text("ffprobe_path", "Programa ffprobe").advanced(),
            ],
        ),
        Settings::Books => (
            "/settings/books",
            "",
            vec![
                on("naming.rename", "Renomear ao importar"),
                text("naming.author_folder", "Pasta do autor"),
                text("naming.ebook_file", "Arquivo do e-book"),
                text("naming.audiobook_folder", "Pasta do audiolivro"),
                text("naming.audiobook_file", "Arquivo do audiolivro"),
                text("naming.audiobook_part_file", "Partes do audiolivro"),
                on("write_metadata", "Gravar os dados nos arquivos"),
                on("write_covers", "Gravar as capas"),
                maybe("metadata_language", "Idioma dos dados"),
                on("calibre.enabled", "Enviar para o Calibre"),
                field("calibre.library_path", "Biblioteca do Calibre", Kind::Folder).nullable(),
                text("calibre.calibredb_path", "Programa calibredb").advanced(),
            ],
        ),
        Settings::Music => (
            "/settings/music",
            "",
            vec![
                on("naming.rename", "Renomear ao importar"),
                text("naming.artist_folder", "Pasta do artista"),
                text("naming.album_folder", "Pasta do álbum"),
                text("naming.track_file", "Arquivo da faixa"),
                text("naming.multi_disc_track_file", "Faixa em álbum de vários discos"),
                maybe("naming.multi_disc_folder", "Pasta de cada disco"),
                on("write_tags", "Gravar os dados nos arquivos"),
                on("embed_cover", "Incluir a capa nas faixas"),
                on("save_cover_file", "Salvar a capa na pasta"),
                field("preferred_release_countries", "Países preferidos", Kind::List).help("Exemplo: BR, US"),
                field("preferred_formats", "Mídias preferidas", Kind::List),
            ],
        ),
        Settings::Radio => (
            "/radio/settings",
            "",
            vec![
                field("default_follow", "Ao adicionar um programa, baixar", select(&FOLLOW)),
                maybe("country", "País das buscas").help("Exemplo: BR"),
                maybe("language", "Idioma das buscas").help("Exemplo: pt"),
                number("max_lookups_per_refresh", "Consultas por atualização").advanced(),
                secret("podcastindex_api_key", "Chave do Podcast Index"),
                secret("podcastindex_api_secret", "Segredo do Podcast Index"),
                maybe("abs_library_id", "Biblioteca no Audiobookshelf").advanced(),
                maybe("abs_library_folder", "Pasta como o Audiobookshelf a vê").advanced(),
                field("library_folder", "A mesma pasta neste computador", Kind::Folder).nullable().advanced(),
            ],
        ),
        Settings::Direct => (
            "/downloads/settings",
            "Áudio do YouTube funciona sem programas extras. Os outros formatos precisam do FFmpeg.",
            vec![
                on("enabled", "Permitir downloads diretos"),
                field("output_dir", "Salvar em", Kind::Folder),
                text("ffmpeg", "Programa FFmpeg"),
                text("yt_dlp", "Programa yt-dlp").help("Vazio usa o extrator embutido."),
                field("spotify_credentials", "Credenciais do Spotify", Kind::Text)
                    .help("Caminho do arquivo credentials.json."),
            ],
        ),
    };
    let base: Value = api.get(path).await?;
    let mut form = Form::new("", Method::PUT, path).intro(intro).fields(fields).base(base);
    if which == Settings::Metadata {
        form = form.test("/settings/metadata/test");
    }
    Ok(form)
}
