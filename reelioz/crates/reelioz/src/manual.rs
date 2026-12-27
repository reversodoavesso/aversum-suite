//! Importação manual: arquivos de uma pasta, ou de um download, ligados a mão ao título certo.

use axum::http::Method;
use kit::{IconName, Tone};
use reelix_api_types::library::{EpisodeDto, MovieDto, SeriesDto};
use reelix_api_types::pipeline::ManualImportItemDto;
use reelix_api_types::profiles::Quality;
use serde_json::{Value, json};

use crate::api::{Api, ApiError, ApiResult};
use crate::form::{Form, Kind, choice, field};
use crate::format::{join, refusal, size};
use crate::forms::select;
use crate::model::{Action, Ask, Call, Content, Head, Media, Page, Row};
use crate::pages::{all, count, year};

/// Um arquivo e o título a que ele vai ser ligado.
fn file(item: &ManualImportItemDto, media: Media, id: i64, episodes: &[i64]) -> Value {
    let movie = media == Media::Movie;
    json!({
        "path": item.path,
        "movie_id": movie.then_some(id),
        "series_id": (!movie).then_some(id),
        "episode_ids": episodes,
        "quality": item.quality,
        "languages": item.languages,
        "release_group": item.release_group,
        "download_id": item.download_id,
    })
}

/// O título que o servidor reconheceu sozinho. Uma série sem episódio ainda precisa de ajuda.
fn known(item: &ManualImportItemDto) -> Option<(Media, i64, Vec<i64>)> {
    let media = item.media.as_ref()?;
    match media.kind.as_str() {
        "movie" => Some((Media::Movie, media.id, Vec::new())),
        "series" if !item.episodes.is_empty() => {
            Some((Media::Series, media.id, item.episodes.iter().map(|e| e.id).collect()))
        }
        _ => None,
    }
}

fn codes(item: &ManualImportItemDto) -> String {
    let list = item.episodes.iter().map(|e| format!("S{:02}E{:02}", e.season_number, e.episode_number));
    list.collect::<Vec<_>>().join(", ")
}

pub async fn files(api: &Api, query: &str) -> ApiResult<Content> {
    let list = api.get::<Vec<ManualImportItemDto>>(&format!("/manualimport?{query}")).await;
    let list = list.map_err(|e| if e.status == 400 && query.starts_with("folder=") {
        ApiError::local("Escolha uma pasta que fique dentro de uma das suas Pastas, ou da pasta de um cliente de download.")
    } else {
        e
    })?;
    let mut ready = Vec::new();
    let rows: Vec<Row> = list
        .iter()
        .map(|item| {
            let whole = serde_json::to_value(item).unwrap_or_default();
            let mut row = Row::new(IconName::FileVideoCamera, item.relative_path.clone()).detail(join([
                item.media.as_ref().map(|m| m.title.clone()).unwrap_or_default(),
                codes(item),
                item.quality.quality.name().to_owned(),
                size(item.size),
                item.rejections.iter().map(|r| refusal(r)).collect::<Vec<_>>().join("; "),
            ]));
            row = match known(item) {
                Some((media, id, episodes)) => {
                    if item.rejections.is_empty() {
                        ready.push(file(item, media, id, &episodes));
                        row = row.badge("Reconhecido", Tone::Success);
                    } else {
                        row = row.badge("Com avisos", Tone::Warning);
                    }
                    let season = item.season_number;
                    let ask = Action::Ask(Ask::Manual { item: whole.clone(), media, id, season });
                    row.on_open(ask.clone()).tool(IconName::FolderInput, "Importar", ask)
                }
                None => row.badge("Sem título", Tone::Neutral),
            };
            for (icon, label, media) in
                [(IconName::Video, "É um filme", Media::Movie), (IconName::Monitor, "É uma série", Media::Series)]
            {
                row = row.tool(icon, label, Action::Go(Page::Pick(whole.clone(), media)));
            }
            row
        })
        .collect();
    let mut content = Content::rows(rows).note(count(list.len(), "arquivo", "arquivos"));
    if !ready.is_empty() {
        let label = format!("Importar {}", count(ready.len(), "reconhecido", "reconhecidos"));
        let mut call = Call::post("/manualimport", "Importação na fila.")
            .body(json!({"files": ready, "import_mode": "auto"}))
            .then(Page::Queue);
        call.confirm = Some(format!(
            "{label}? Os arquivos vão para a biblioteca do jeito escolhido em Ajustes, Arquivos.",
        ));
        content = content.tool(IconName::FolderInput, label, Action::Call(call));
    }
    content = content.tool(IconName::FolderOpen, "Outra pasta", Action::PickFolder).empty(
        IconName::Folder,
        "Nenhum vídeo nesta pasta",
        "Escolha outra pasta, ou confira se os arquivos terminaram de baixar.",
    );
    content.head = Some(Head {
        title: "Importar arquivos".into(),
        detail: "Confira o título de cada arquivo antes de levar para a biblioteca.".into(),
        ..Head::default()
    });
    Ok(content)
}

/// A que filme ou série da biblioteca o arquivo pertence.
pub async fn pick(api: &Api, item: &Value, media: Media) -> ApiResult<Content> {
    let mut rows = Vec::new();
    if media == Media::Movie {
        let list: Vec<MovieDto> = all(api, "/movies?sort=title&dir=asc").await?;
        rows.extend(list.into_iter().map(|m| {
            let ask = Ask::Manual { item: item.clone(), media, id: m.id, season: None };
            Row::new(IconName::Video, m.title).detail(year(m.year)).cover(m.images.poster).on_open(Action::Ask(ask))
        }));
    } else {
        let list: Vec<SeriesDto> = all(api, "/series?sort=title&dir=asc").await?;
        rows.extend(list.into_iter().map(|s| {
            let row = Row::new(IconName::Monitor, s.title).detail(year(s.year)).cover(s.images.poster);
            // O nome do arquivo já costuma dizer a temporada.
            match item["season_number"].as_u64().and_then(|n| u32::try_from(n).ok()) {
                Some(season) if s.seasons.iter().any(|x| x.season_number == season) => row.on_open(Action::Ask(
                    Ask::Manual { item: item.clone(), media, id: s.id, season: Some(season) },
                )),
                _ => row.open(Page::PickSeason(item.clone(), s.id)),
            }
        }));
    }
    let mut content = Content::rows(rows).empty(
        IconName::SearchX,
        "A biblioteca está vazia",
        "Adicione o título em Adicionar e volte aqui.",
    );
    content.head = Some(Head {
        title: if media == Media::Movie { "De que filme é?" } else { "De que série é?" }.into(),
        detail: item["relative_path"].as_str().unwrap_or_default().into(),
        ..Head::default()
    });
    Ok(content)
}

pub async fn seasons(api: &Api, item: &Value, id: i64) -> ApiResult<Content> {
    let s: SeriesDto = api.get(&format!("/series/{id}")).await?;
    let rows = s
        .seasons
        .iter()
        .map(|x| {
            let n = x.season_number;
            let ask = Ask::Manual { item: item.clone(), media: Media::Series, id, season: Some(n) };
            Row::new(IconName::Layers, if n == 0 { "Especiais".to_owned() } else { format!("Temporada {n}") })
                .on_open(Action::Ask(ask))
        })
        .collect();
    let mut content = Content::rows(rows).empty(IconName::Layers, "Nenhuma temporada", "Atualize a série e tente de novo.");
    content.head = Some(Head {
        title: s.title,
        detail: item["relative_path"].as_str().unwrap_or_default().into(),
        ..Head::default()
    });
    Ok(content)
}

pub async fn form(api: &Api, item: Value, media: Media, id: i64, season: Option<u32>) -> ApiResult<Form> {
    let item: ManualImportItemDto = serde_json::from_value(item).map_err(|e| ApiError::local(e.to_string()))?;
    let mut episodes = Vec::new();
    let mut fields = Vec::new();
    if media == Media::Series {
        let filter = season.map(|n| format!("?season={n}")).unwrap_or_default();
        let list: Vec<EpisodeDto> = api.get(&format!("/series/{id}/episodes{filter}")).await?;
        // O que o servidor reconheceu vem marcado, se for mesmo desta série.
        episodes = item.episodes.iter().map(|e| e.id).filter(|e| list.iter().any(|x| x.id == *e)).collect();
        let options = list
            .into_iter()
            .map(|e| choice(e.id, format!("S{:02}E{:02} {}", e.season_number, e.episode_number, e.title.unwrap_or_default())))
            .collect();
        fields.push(field("files.0.episode_ids", "Episódios neste arquivo", Kind::Multi(options)).required());
    }
    let qualities = Quality::ALL.iter().rev().map(|q| choice(q.name(), q.name())).collect();
    fields.push(field("files.0.quality.quality", "Qualidade", Kind::Select(qualities)).required());
    fields.push(
        field(
            "import_mode",
            "O que fazer com o arquivo",
            select(&[("auto", "Decidir sozinho"), ("move", "Mover"), ("copy", "Copiar"), ("hardlink", "Link, sem ocupar mais espaço")]),
        )
        .help("Decidir sozinho segue o que está em Ajustes, Arquivos."),
    );
    Ok(Form::new("Importar arquivo", Method::POST, "/manualimport")
        .intro(join([item.relative_path.clone(), size(item.size)]))
        .fields(fields)
        .base(json!({"files": [file(&item, media, id, &episodes)], "import_mode": "auto"}))
        .submit("Importar", "Importação na fila.")
        .then(Page::Queue))
}
