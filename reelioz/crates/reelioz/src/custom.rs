//! Editor de formatos personalizados: um formato é um nome e uma lista de condições.

use axum::http::Method;
use kit::{IconName, Tone};
use reelix_api_types::profiles::{Condition, CustomFormat, Language};
use serde_json::{Value, json};

use crate::api::{Api, ApiError, ApiResult};
use crate::form::{Choice, Field, Form, Kind, choice, field, lookup};
use crate::format::{join, wire};
use crate::forms::select;
use crate::model::{Action, Ask, Call, Content, Head, Page, Row};
use crate::pages::count;

/// Tipo, nome e o que ele olha.
const KINDS: [(&str, &str, &str); 11] = [
    ("release_title", "Título do release", "Um texto ou expressão regular no nome."),
    ("release_group", "Grupo", "Quem lançou."),
    ("edition", "Edição", "Versão do diretor, estendida, IMAX."),
    ("source", "Origem", "Blu-ray, web, TV."),
    ("resolution", "Resolução", "720p, 1080p, 2160p."),
    ("quality_modifier", "Variação da qualidade", "Remux, disco inteiro, HD sem compressão."),
    ("language", "Idioma", "O idioma do áudio."),
    ("indexer_flag", "Marca do indexer", "Freeleech, interno, cena."),
    ("size", "Tamanho", "Entre dois valores, em GB."),
    ("release_type", "Tipo de release", "Um episódio, vários ou a temporada."),
    ("year", "Ano", "Entre dois anos."),
];
const SOURCES: [(&str, &str); 15] = [
    ("bluray", "Blu-ray"),
    ("remux", "Remux"),
    ("br_disk", "Disco Blu-ray"),
    ("web_dl", "WEB-DL"),
    ("web_rip", "WEBRip"),
    ("tv", "TV"),
    ("raw_hd", "HD sem compressão"),
    ("dvd", "DVD"),
    ("dvdscr", "DVD de divulgação"),
    ("regional", "Regional"),
    ("telecine", "Telecine"),
    ("telesync", "Telesync"),
    ("cam", "Câmera"),
    ("workprint", "Cópia de trabalho"),
    ("unknown", "Desconhecida"),
];
const RESOLUTIONS: [(&str, &str); 8] = [
    ("2160p", "2160p (4K)"),
    ("1080p", "1080p"),
    ("720p", "720p"),
    ("576p", "576p"),
    ("540p", "540p"),
    ("480p", "480p"),
    ("360p", "360p"),
    ("Unknown", "Desconhecida"),
];
const MODIFIERS: [(&str, &str); 6] = [
    ("remux", "Remux"),
    ("br_disk", "Disco inteiro"),
    ("raw_hd", "HD sem compressão"),
    ("screener", "Divulgação"),
    ("regional", "Regional"),
    ("none", "Nenhuma"),
];
const FLAGS: [(&str, &str); 11] = [
    ("freeleech", "Freeleech"),
    ("halfleech", "Meio freeleech"),
    ("freeleech75", "Freeleech 75%"),
    ("freeleech25", "Freeleech 25%"),
    ("double_upload", "Envio em dobro"),
    ("internal", "Interno"),
    ("scene", "Cena"),
    ("golden", "Dourado"),
    ("approved", "Aprovado"),
    ("nuked", "Reprovado"),
    ("free_upload_slot", "Vaga livre (Soulseek)"),
];
const RELEASES: [(&str, &str); 3] =
    [("single_episode", "Um episódio"), ("multi_episode", "Vários episódios"), ("season_pack", "Temporada inteira")];

fn language(l: Language) -> &'static str {
    use Language as L;
    match l {
        L::Unknown => "Desconhecido",
        L::English => "Inglês",
        L::French => "Francês",
        L::Spanish => "Espanhol",
        L::German => "Alemão",
        L::Italian => "Italiano",
        L::Danish => "Dinamarquês",
        L::Dutch => "Holandês",
        L::Japanese => "Japonês",
        L::Icelandic => "Islandês",
        L::Chinese => "Chinês",
        L::Russian => "Russo",
        L::Polish => "Polonês",
        L::Vietnamese => "Vietnamita",
        L::Swedish => "Sueco",
        L::Norwegian => "Norueguês",
        L::Finnish => "Finlandês",
        L::Turkish => "Turco",
        L::Portuguese => "Português",
        L::Flemish => "Flamengo",
        L::Greek => "Grego",
        L::Korean => "Coreano",
        L::Hungarian => "Húngaro",
        L::Hebrew => "Hebraico",
        L::Lithuanian => "Lituano",
        L::Czech => "Tcheco",
        L::Hindi => "Hindi",
        L::Romanian => "Romeno",
        L::Thai => "Tailandês",
        L::Bulgarian => "Búlgaro",
        L::PortugueseBr => "Português do Brasil",
        L::Arabic => "Árabe",
        L::Ukrainian => "Ucraniano",
        L::Persian => "Persa",
        L::Bengali => "Bengali",
        L::Slovak => "Eslovaco",
        L::Latvian => "Letão",
        L::SpanishLatino => "Espanhol latino",
        L::Catalan => "Catalão",
        L::Croatian => "Croata",
        L::Serbian => "Sérvio",
        L::Indonesian => "Indonésio",
        L::Tamil => "Tâmil",
        L::Telugu => "Telugu",
        L::Malay => "Malaio",
        L::Original => "O original do título",
    }
}

fn languages() -> Vec<Choice> {
    let mut list: Vec<Choice> = Language::ALL.iter().map(|l| choice(wire(l), language(*l))).collect();
    list.sort_by_key(|c| c.label.to_lowercase());
    list.insert(0, choice(Value::Null, "Qualquer um"));
    list
}

fn kind_label(kind: &str) -> &'static str {
    KINDS.iter().find(|(k, ..)| *k == kind).map_or("Condição", |(_, label, _)| label)
}

fn named(options: &[(&'static str, &'static str)], value: String) -> String {
    options.iter().find(|(v, _)| *v == value).map_or(value, |(_, label)| (*label).to_owned())
}

/// O que a condição procura, em palavras.
fn says(c: &Condition) -> String {
    match c {
        Condition::ReleaseTitle { value } | Condition::ReleaseGroup { value } | Condition::Edition { value } => {
            value.as_str().to_owned()
        }
        Condition::Source { value } => named(&SOURCES, wire(value)),
        Condition::Resolution { value } => named(&RESOLUTIONS, wire(value)),
        Condition::QualityModifier { value } => named(&MODIFIERS, wire(value)),
        Condition::Language { value, except } => {
            let name = value.map_or("Qualquer um", language);
            if *except { format!("outro além de {name}") } else { name.to_owned() }
        }
        Condition::IndexerFlag { value } => named(&FLAGS, wire(value)),
        Condition::Size { min_gb, max_gb } => format!("de {min_gb} a {max_gb} GB"),
        Condition::ReleaseType { value } => named(&RELEASES, wire(value)),
        Condition::Year { min, max } => format!("de {min} a {max}"),
    }
}

pub fn row(f: &CustomFormat) -> Row {
    Row::new(IconName::Type, f.name.clone())
        .detail(count(f.specifications.len(), "condição", "condições"))
        .open(Page::Format(f.id))
        .tool(IconName::Pencil, "Editar", Action::Go(Page::Format(f.id)))
}

pub async fn format(api: &Api, id: i64) -> ApiResult<Content> {
    let path = format!("/customformats/{id}");
    let f: CustomFormat = api.get(&path).await?;
    let whole = serde_json::to_value(&f).map_err(|e| ApiError::local(e.to_string()))?;
    let rows = f
        .specifications
        .iter()
        .enumerate()
        .map(|(at, s)| {
            let edit = Action::Ask(Ask::Condition { format: id, kind: s.condition.kind().into(), at: Some(at) });
            let mut rest = whole.clone();
            if let Some(list) = rest["specifications"].as_array_mut() {
                list.remove(at);
            }
            let mut drop = Call::put(path.clone(), rest, "Condição excluída.");
            drop.confirm = Some(format!("Excluir a condição \"{}\"?", s.name));
            let mut row = Row::new(IconName::ListFilter, s.name.clone())
                .detail(join([kind_label(s.condition.kind()).into(), says(&s.condition)]))
                .on_open(edit.clone())
                .tool(IconName::Pencil, "Editar", edit)
                .tool(IconName::Trash, "Excluir", Action::Call(drop));
            if s.required {
                row = row.badge("Obrigatória", Tone::Accent);
            }
            if s.negate {
                row = row.badge("Não pode ter", Tone::Warning);
            }
            row
        })
        .collect();
    let mut content = Content::rows(rows)
        .tool(IconName::Plus, "Nova condição", Action::Go(Page::Condition(id)))
        .tool(IconName::Pencil, "Nome e opções", Action::Ask(Ask::Format(Some(id))))
        .tool(
            IconName::Trash,
            "Excluir formato",
            Action::Call(
                Call::delete(path, format!("Excluir \"{}\"?", f.name), "Formato excluído.").then(Page::Rules),
            ),
        )
        .empty(IconName::ListFilter, "Nenhuma condição", "Um formato sem condições não vale para nenhum release.");
    content.head = Some(Head {
        title: f.name,
        detail: "Do mesmo tipo, basta uma condição valer. As obrigatórias precisam valer sempre.".into(),
        badges: if f.include_in_rename { vec![("Entra no nome do arquivo".into(), Tone::Neutral)] } else { Vec::new() },
        ..Head::default()
    });
    Ok(content)
}

/// Os tipos de condição para adicionar a um formato.
pub fn kinds(format: i64) -> Content {
    let rows = KINDS
        .iter()
        .map(|(kind, label, about)| {
            Row::new(IconName::ListFilter, *label)
                .detail(*about)
                .on_open(Action::Ask(Ask::Condition { format, kind: (*kind).into(), at: None }))
        })
        .collect();
    let mut content = Content::rows(rows);
    content.head = Some(Head { title: "Nova condição".into(), detail: "Escolha o que ela olha no release.".into(), ..Head::default() });
    content
}

pub async fn form(api: &Api, id: Option<i64>) -> ApiResult<Form> {
    let fields = [
        field("name", "Nome", Kind::Text).required(),
        field("include_in_rename", "Colocar no nome dos arquivos", Kind::Bool),
    ];
    Ok(match id {
        Some(id) => {
            let path = format!("/customformats/{id}");
            let base = api.get(&path).await?;
            Form::new("Formato personalizado", Method::PUT, path).fields(fields).base(base).submit("Salvar", "Formato salvo.")
        }
        None => Form::new("Novo formato personalizado", Method::POST, "/customformats")
            .intro("Depois de criar, abra o formato para adicionar as condições.")
            .fields(fields)
            .base(json!({"specifications": []}))
            .submit("Criar", "Formato criado."),
    })
}

/// Os campos do tipo e os valores de uma condição nova.
fn inputs(kind: &str) -> Option<(Vec<Field>, Value)> {
    let pattern = || {
        let help = "Um texto ou expressão regular. Maiúsculas e minúsculas são iguais. Exemplo: \\bIMAX\\b";
        (vec![field("value", "Procurar", Kind::Text).help(help).required()], json!({}))
    };
    let pick = |label: &str, options: &[(&str, &str)]| {
        (vec![field("value", label, select(options)).required()], json!({"value": options[0].0}))
    };
    Some(match kind {
        "release_title" | "release_group" | "edition" => pattern(),
        "source" => pick("Origem", &SOURCES),
        "resolution" => pick("Resolução", &RESOLUTIONS),
        "quality_modifier" => pick("Variação", &MODIFIERS),
        "indexer_flag" => pick("Marca", &FLAGS),
        "release_type" => pick("Tipo", &RELEASES),
        "language" => (
            vec![
                field("value", "Idioma", Kind::Select(languages())),
                field("except", "Vale para qualquer idioma menos este", Kind::Bool),
            ],
            json!({"value": "Portuguese (Brazil)", "except": false}),
        ),
        "size" => (
            vec![
                field("min_gb", "Maior que (GB)", Kind::Number).required(),
                field("max_gb", "Até (GB)", Kind::Number).required(),
            ],
            json!({"min_gb": 0, "max_gb": 10}),
        ),
        "year" => (
            vec![field("min", "A partir de", Kind::Number).required(), field("max", "Até", Kind::Number).required()],
            json!({"min": 1900, "max": 2100}),
        ),
        _ => return None,
    })
}

pub async fn condition(api: &Api, format: i64, kind: &str, at: Option<usize>) -> ApiResult<Form> {
    let path = format!("/customformats/{format}");
    let mut base: Value = api.get(&path).await?;
    let (mut own, start) = inputs(kind).ok_or_else(|| ApiError::local("Este tipo de condição não é conhecido."))?;
    let list = base["specifications"].as_array_mut().ok_or_else(|| ApiError::local("O formato veio sem condições."))?;
    let at = match at {
        Some(at) if at < list.len() => at,
        Some(_) => return Err(ApiError::local("Esta condição não existe mais.")),
        None => {
            let mut new = json!({"name": kind_label(kind), "negate": false, "required": false, "type": kind});
            for (k, v) in start.as_object().into_iter().flatten() {
                new[k] = v.clone();
            }
            list.push(new);
            list.len() - 1
        }
    };
    let mut fields = vec![field("name", "Nome", Kind::Text).required()];
    fields.append(&mut own);
    fields.push(field("required", "Obrigatória", Kind::Bool).help("Precisa valer junto com as outras."));
    fields.push(field("negate", "Ao contrário", Kind::Bool).help("Vale quando o release não tem isto."));
    for f in &mut fields {
        f.key = format!("specifications.{at}.{}", f.key);
        f.value = lookup(&base, &f.key).cloned().unwrap_or(Value::Null);
    }
    Ok(Form::new(kind_label(kind), Method::PUT, path)
        .fields(fields)
        .base(base)
        .submit("Salvar", "Condição salva.")
        .then(Page::Format(format)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form::Answer;

    /// Cada tipo oferecido produz uma condição que o servidor entende.
    #[test]
    fn every_kind_makes_a_valid_condition() {
        for (kind, label, _) in KINDS {
            let (fields, start) = inputs(kind).expect(kind);
            let mut new = json!({"name": label, "type": kind});
            for (k, v) in start.as_object().expect("objeto") {
                new[k] = v.clone();
            }
            if kind == "release_title" || kind == "release_group" || kind == "edition" {
                new["value"] = json!("x");
            }
            let read: Condition = serde_json::from_value(new.clone()).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert_eq!(read.kind(), kind);
            assert!(!says(&read).is_empty());
            for f in fields {
                let Kind::Select(options) = &f.kind else { continue };
                for o in options {
                    new[&f.key] = o.value.clone();
                    let read = serde_json::from_value::<Condition>(new.clone());
                    assert!(read.is_ok(), "{kind}: {}", o.label);
                }
                let saved = new[&f.key].clone();
                assert_ne!(f.value(saved).answer(), Answer::One(None), "{kind}");
            }
        }
    }
}
