//! Tamanhos, durações, datas e nomes de estado em português.

use chrono::{DateTime, Local, NaiveDate, Utc};
use kit::Tone;
use serde::Serialize;

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", UNITS[i]).replace('.', ",") }
}

pub fn duration(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60, secs % 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{s} s"),
        (0, 0, _) => format!("{m} min"),
        (0, _, 0) => format!("{h} h"),
        (0, _, _) => format!("{h} h {m} min"),
        (_, 0, _) => format!("{d} d"),
        _ => format!("{d} d {h} h"),
    }
}

/// Nome de uma tarefa agendada. O servidor só o tem em inglês; um nome desconhecido fica como veio.
pub fn task_name(name: &str) -> &str {
    match name {
        "Refresh authors" => "Atualizar autores",
        "Housekeeping" => "Limpeza interna",
        "Refresh movies" => "Atualizar filmes",
        "Refresh series" => "Atualizar séries",
        "Sync collections" => "Sincronizar coleções",
        "Refresh artists" => "Atualizar artistas",
        "Monitor downloads" => "Acompanhar downloads",
        "Prune finished downloads" => "Limpar downloads concluídos",
        "RSS sync" => "Ler os feeds RSS",
        "Process delayed releases" => "Processar releases adiadas",
        "Search for missing radio episodes" => "Buscar episódios de rádio que faltam",
        "Indexer health check" => "Verificar indexers",
        "Download client health check" => "Verificar clientes de download",
        "Indexer definitions update" => "Atualizar definições de indexers",
        "Refresh radio shows" => "Atualizar programas de rádio",
        "Sync podcast feeds" => "Sincronizar feeds de podcast",
        "Sync radio library" => "Sincronizar biblioteca de rádio",
        "Request status sync" => "Atualizar estado dos pedidos",
        "Watchlist sync" => "Sincronizar lista de interesse",
        "Import list sync" => "Sincronizar listas",
        "Health notifications" => "Avisar sobre problemas",
        "Media server availability sync" => "Verificar servidores de mídia",
        "Scheduled backup" => "Backup agendado",
        "Check for updates" => "Procurar atualizações",
        other => other,
    }
}

/// Nome e explicação de um programa auxiliar ausente. O servidor só os tem em inglês.
pub fn helper(tool: &str, detail: &str) -> (String, String) {
    let (name, detail) = match tool {
        "Spotify session" => ("Conta do Spotify", "Informe o arquivo de credenciais em Ajustes, Downloads. Só faz falta para links do Spotify."),
        "yt-dlp" => ("yt-dlp", "Lista e baixa vídeos do YouTube. Confira o caminho em Ajustes, Downloads."),
        "FFmpeg" => ("FFmpeg", "Converte e junta áudio e vídeo. Confira o caminho em Ajustes, Downloads."),
        _ => (tool, detail),
    };
    (name.to_owned(), detail.to_owned())
}

/// Os avisos de saúde mais comuns, em português. Os outros ficam como o servidor os escreveu.
pub fn health(message: &str) -> String {
    if message.starts_with("No indexers are enabled") {
        return "Nenhum indexer ativo: o app não encontra releases".to_owned();
    }
    if message.starts_with("No download clients are enabled") {
        return "Nenhum cliente de download ativo: as releases não podem ser baixadas".to_owned();
    }
    if message.starts_with("TMDB is not configured") {
        return "TMDB sem chave: coloque a sua em Ajustes, Metadados".to_owned();
    }
    match message.split_once(" downloaded indexer definitions failed to load") {
        Some(("1", _)) => "1 definição de indexer não pôde ser lida".to_owned(),
        Some((n, _)) => format!("{n} definições de indexer não puderam ser lidas"),
        None => message.to_owned(),
    }
}

pub fn date(d: NaiveDate) -> String {
    d.format("%d/%m/%Y").to_string()
}

pub fn moment(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string()
}

/// Junta as partes não vazias: "2024 · 1080p · 4,2 GB".
pub fn join(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|p| !p.trim().is_empty()).collect::<Vec<_>>().join(" · ")
}

/// O nome de um enum como a API o escreve (`in_cinemas`).
pub fn wire(v: &impl Serialize) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

/// Tradução e tom dos estados da API. Um estado desconhecido aparece como veio.
pub fn state(name: &str) -> (String, Tone) {
    let (label, tone) = match name {
        "ok" | "completed" | "finished" => ("Concluído", Tone::Success),
        "warning" => ("Aviso", Tone::Warning),
        "error" | "failed" | "download_failed" => ("Falhou", Tone::Danger),
        "queued" => ("Na fila", Tone::Neutral),
        "running" => ("Em execução", Tone::Accent),
        "downloading" => ("Baixando", Tone::Accent),
        "post_processing" => ("Processando", Tone::Accent),
        "failed_pending" => ("Tentando outro", Tone::Warning),
        "paused" => ("Pausado", Tone::Warning),
        "stalled" => ("Parado", Tone::Warning),
        "cancelled" | "canceled" => ("Cancelado", Tone::Neutral),
        "importing" => ("Importando", Tone::Accent),
        "imported" => ("Importado", Tone::Success),
        "import_pending" => ("Aguardando importação", Tone::Neutral),
        "import_blocked" => ("Importação bloqueada", Tone::Warning),
        "import_failed" => ("Importação falhou", Tone::Danger),
        "ignored" => ("Ignorado", Tone::Neutral),
        "seeding" => ("Semeando", Tone::Success),
        "grabbed" => ("Enviado", Tone::Accent),
        "upgraded" => ("Melhorado", Tone::Success),
        "renamed" => ("Renomeado", Tone::Neutral),
        "deleted" | "file_deleted" | "removed" => ("Excluído", Tone::Neutral),
        "tba" => ("Sem data", Tone::Neutral),
        "announced" => ("Anunciado", Tone::Neutral),
        "in_cinemas" => ("Nos cinemas", Tone::Accent),
        "released" => ("Lançado", Tone::Neutral),
        "continuing" => ("Em exibição", Tone::Accent),
        "ended" => ("Encerrada", Tone::Neutral),
        "downloaded" | "in_library" => ("Na biblioteca", Tone::Success),
        "missing" | "wanted" => ("Faltando", Tone::Warning),
        "upcoming" | "not_released" => ("Em breve", Tone::Neutral),
        "unmonitored" | "not_requested" => ("Não monitorado", Tone::Neutral),
        "cinema" => ("Cinema", Tone::Neutral),
        "digital" => ("Digital", Tone::Neutral),
        "physical" => ("Mídia física", Tone::Neutral),
        "airing" => ("Episódio", Tone::Neutral),
        "pending" => ("Esperando", Tone::Warning),
        "approved" => ("Aprovado", Tone::Accent),
        "declined" => ("Recusado", Tone::Neutral),
        "processing" => ("Baixando", Tone::Accent),
        "partially_available" => ("Em parte", Tone::Warning),
        "available" => ("Disponível", Tone::Success),
        "open" => ("Aberto", Tone::Warning),
        "resolved" => ("Resolvido", Tone::Success),
        other => return (other.replace('_', " "), Tone::Neutral),
    };
    (label.into(), tone)
}

/// Por que o servidor não importou um arquivo sozinho. O que ele disser de novo aparece como veio.
pub fn refusal(said: &str) -> String {
    let (what, about) = said.split_once(": ").map_or((said, None), |(a, b)| (a, Some(b)));
    let ours = match what {
        "Already imported" => "Já importado",
        "Download is still being unpacked" => "O download ainda está sendo extraído",
        "Episodes are not part of the series" => "Os episódios não são desta série",
        "No episodes matched the file name" => "Nenhum episódio combina com o nome do arquivo",
        "Not the main movie file (a larger video is in the download)" => "Não é o arquivo principal: há um vídeo maior no download",
        "Sample" => "Parece uma amostra",
        "Unable to match episodes" => "Não achei os episódios",
        "Unable to parse the file name" => "Não entendi o nome do arquivo",
        "Unknown movie or series" => "Título fora da biblioteca",
        "Unknown movie" => "Filme fora da biblioteca",
        "Unknown series" => "Série fora da biblioteca",
        "Not enough free space" => "Falta espaço no disco",
        _ if what.starts_with("Not an upgrade for the existing file") => return "O arquivo que já existe é igual ou melhor".into(),
        _ => return said.into(),
    };
    match about.filter(|_| what != "Not enough free space") {
        Some(about) => format!("{ours}: {about}"),
        None => ours.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_are_told_in_portuguese() {
        assert_eq!(refusal("Unknown movie: Tropa de Elite"), "Filme fora da biblioteca: Tropa de Elite");
        assert_eq!(refusal("Not enough free space: 10 MiB available, 20 MiB needed"), "Falta espaço no disco");
        assert_eq!(refusal("algo novo: x"), "algo novo: x");
    }

    #[test]
    fn sizes_and_durations_read_well() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(4_509_715_661), "4,2 GB");
        assert_eq!(duration(42), "42 s");
        assert_eq!(duration(3_900), "1 h 5 min");
        assert_eq!(duration(90_000), "1 d 1 h");
        assert_eq!(duration(43_200), "12 h");
        assert_eq!(duration(86_400), "1 d");
        assert_eq!(task_name("RSS sync"), "Ler os feeds RSS");
        assert_eq!(helper("Spotify session", "x").0, "Conta do Spotify");
        assert_eq!(helper("New tool", "why"), ("New tool".to_owned(), "why".to_owned()));
        assert_eq!(task_name("Something new"), "Something new");
        assert_eq!(health("3 downloaded indexer definitions failed to load (see Settings)"), "3 definições de indexer não puderam ser lidas");
        assert_eq!(join(["2024".into(), String::new(), "4K".into()]), "2024 · 4K");
    }

    #[test]
    fn unknown_states_are_shown_as_they_came() {
        assert_eq!(state("brand_new").0, "brand new");
        assert_eq!(state("import_failed").1, Tone::Danger);
    }
}
