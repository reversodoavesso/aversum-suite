//! Plain timed subtitles. Keep text lines intact and reject invalid timestamps and empty cues.
use super::*;

fn time(value: &str, web: bool) -> Option<u64> {
    let (clock, fraction) = value.split_once(if web { '.' } else { ',' })?;
    let fields: Vec<_> = clock.split(':').collect();
    let (h, m, s) = match fields.as_slice() {
        [m, s] if web => ("00", *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    if h.len() < 2 || m.len() != 2 || s.len() != 2 || fraction.len() != 3
        || ![h, m, s, fraction].iter().all(|f| f.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let m = m.parse::<u64>().ok()?;
    let s = s.parse::<u64>().ok()?;
    if m >= 60 || s >= 60 { return None; }
    h.parse::<u64>().ok()?.checked_mul(3_600_000)?
        .checked_add(m * 60_000 + s * 1000 + fraction.parse::<u64>().ok()?)
}

pub fn decode(data: &[u8], web: bool) -> anyhow::Result<MotionDoc> {
    let invalid = || anyhow::anyhow!("{}", t!("Formato de legenda inválido."));
    let text = std::str::from_utf8(data)?.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut blocks = text.split("\n\n").filter(|b| !b.trim().is_empty());
    if web && blocks.next().and_then(|b| b.split_whitespace().next()) != Some("WEBVTT") {
        return Err(invalid());
    }
    let mut doc = MotionDoc::default();
    for block in blocks {
        let mut lines = block.trim_start_matches('\n').lines();
        let first = lines.next().ok_or_else(invalid)?;
        if web && first.split_whitespace().next() == Some("NOTE") { continue; }
        let timing = if first.contains("-->") { first } else { lines.next().ok_or_else(invalid)? };
        let (a, b) = timing.split_once("-->").ok_or_else(invalid)?;
        let start_ms = time(a.trim(), web).ok_or_else(invalid)?;
        let end_ms = time(b.trim(), web).ok_or_else(invalid)?;
        let text = lines.collect::<Vec<_>>().join("\n");
        if text.trim().is_empty() || end_ms <= start_ms || text.contains("-->") { return Err(invalid()); }
        doc.captions.push(CaptionCue { start_ms, end_ms, text });
    }
    if doc.captions.is_empty() { return Err(invalid()); }
    Ok(doc)
}

pub fn encode(doc: &MotionDoc, web: bool) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(!doc.captions.is_empty(), "{}", t!("Nenhuma legenda disponível."));
    let mut text = if web { String::from("WEBVTT\n\n") } else { String::new() };
    for line in export_srt(doc).lines() {
        if web && line.contains(" --> ") {
            text.push_str(&line.replace(',', "."));
        } else {
            text.push_str(line);
        }
        text.push('\n');
    }
    let bytes = text.into_bytes();
    anyhow::ensure!(decode(&bytes, web)?.captions == doc.captions, "{}", t!("Formato de legenda inválido."));
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_subtitles_round_trip() {
        let mut doc = MotionDoc::default();
        doc.captions.push(CaptionCue { start_ms: 123, end_ms: 12_345, text: "One, two\nthree".into() });
        for web in [true, false] {
            let bytes = encode(&doc, web).unwrap();
            assert_eq!(decode(&bytes, web).unwrap(), doc);
            assert!(decode(b"unrelated", web).is_err());
        }
        assert!(decode(b"1\n00:00:60,000 --> 00:01:01,000\nbad", false).is_err());
    }
}
