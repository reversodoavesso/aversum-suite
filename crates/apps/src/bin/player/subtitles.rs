//! Subtitles from a file beside the film, SubRip or WebVTT.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    from: f64,
    to: f64,
    text: String,
}

/// "01:02:03,450", "02:03.450"
fn seconds(stamp: &str) -> Option<f64> {
    let stamp = stamp.trim().replace(',', ".");
    stamp.split(':').try_fold(0., |all, part| part.parse::<f64>().ok().filter(|n| *n >= 0.).map(|n| all * 60. + n))
}

/// Without `<i>` and `{\an8}`.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut until = None;
    for (i, c) in line.char_indices() {
        match (until, c) {
            (Some(end), c) => {
                if c == end {
                    until = None;
                }
            }
            (None, '<') if line[i..].contains('>') => until = Some('>'),
            (None, '{') if line[i..].starts_with("{\\") && line[i..].contains('}') => until = Some('}'),
            (None, c) => out.push(c),
        }
    }
    out.trim().to_owned()
}

pub fn parse(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((from, rest)) = line.split_once("-->") else { continue };
        // WebVTT puts where the text goes after the second time.
        let (Some(from), Some(to)) = (seconds(from), rest.split_whitespace().next().and_then(seconds)) else { continue };
        let said: Vec<String> = lines.by_ref().take_while(|l| !l.trim().is_empty()).map(plain).filter(|l| !l.is_empty()).collect();
        if !said.is_empty() && to > from {
            cues.push(Cue { from, to, text: said.join("\n") });
        }
    }
    cues.sort_by(|a, b| a.from.total_cmp(&b.from));
    cues
}

pub fn at(cues: &[Cue], t: f64) -> Option<&str> {
    let next = cues.partition_point(|c| c.from <= t);
    // Two can overlap: the last that started and still shows.
    cues[next.saturating_sub(4)..next].iter().rev().find(|c| t < c.to).map(|c| c.text.as_str())
}

pub fn is_one(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("srt") || e.eq_ignore_ascii_case("vtt"))
}

pub fn read(path: &Path) -> std::io::Result<Vec<Cue>> {
    Ok(parse(&rf_core::textload::detect_and_decode(&std::fs::read(path)?).0))
}

/// "praia.srt" or "praia.pt-BR.srt" beside "praia.mp4", the shortest name first.
pub fn beside(film: &Path) -> Option<PathBuf> {
    let stem = film.file_stem()?.to_string_lossy().to_lowercase();
    let mut found: Vec<PathBuf> = std::fs::read_dir(film.parent()?).ok()?.flatten().map(|e| e.path())
        .filter(|p| is_one(p) && p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().strip_prefix(&stem).is_some_and(|rest| rest.starts_with('.'))))
        .collect();
    found.sort_by_key(|p| (p.as_os_str().len(), p.clone()));
    found.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_are_read() {
        let srt = "1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Olá</i>\r\n{\\an8}mundo\r\n\r\n2\r\n01:00:00,000 --> 01:00:02,000\r\n5 < 6\r\n";
        let cues = parse(srt);
        assert_eq!(cues, [Cue { from: 1.5, to: 3., text: "Olá\nmundo".into() }, Cue { from: 3600., to: 3602., text: "5 < 6".into() }]);
        assert_eq!([1., 1.5, 2.9, 3., 3601.].map(|t| at(&cues, t)), [None, Some("Olá\nmundo"), Some("Olá\nmundo"), None, Some("5 < 6")]);
        let vtt = parse("WEBVTT\n\n00:01.000 --> 00:02.000 line:0\nOi\n");
        assert_eq!(at(&vtt, 1.5), Some("Oi"));
        assert!(parse("x --> y\nz").is_empty() && at(&[], 1.).is_none());
    }
}
