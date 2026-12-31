//! A video of HLS (`.m3u8`): the playlist of its pieces, which are taken one after the other into one file. Only what anyone may
//! play: a video that is encrypted (any `#EXT-X-KEY` other than NONE) or that is still being broadcast is refused, never opened.

use std::{fs::{self, OpenOptions}, io::{Seek, SeekFrom}, path::Path, sync::atomic::Ordering::Relaxed, time::Duration};

use url::Url;

use crate::link::{self, Fail, Limit, Run};

/// Tries of one piece before the download stops.
const PIECE_TRIES: u32 = 4;
/// The most a playlist may be.
const LONGEST_LIST: u64 = 4 * 1024 * 1024;

/// Whether an address is of a playlist of HLS.
pub fn is(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        let path = u.path().to_ascii_lowercase();
        path.ends_with(".m3u8") || path.ends_with(".m3u")
    })
}

#[derive(Debug, PartialEq)]
pub enum Playlist {
    /// The same video in several qualities: their bits a second and their playlists.
    Master(Vec<(u64, String)>),
    Media(Media),
}

#[derive(Debug, Default, PartialEq)]
pub struct Media {
    /// What every piece needs before it, in fragmented MP4.
    pub init: Option<String>,
    pub pieces: Vec<String>,
}

/// The value of `key` in the attributes of a tag: `KEY=value` or `KEY="value"`.
fn attribute(line: &str, key: &str) -> Option<String> {
    let rest = line.split_once(':')?.1;
    let mut at = 0;
    while at < rest.len() {
        let part = &rest[at..];
        let (name, after) = part.split_once('=')?;
        let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
            let end = quoted.find('"')?;
            (&quoted[..end], at + name.len() + 1 + end + 2)
        } else {
            let end = after.find(',').unwrap_or(after.len());
            (&after[..end], at + name.len() + 1 + end)
        };
        if name.trim().eq_ignore_ascii_case(key) {
            return Some(value.to_owned());
        }
        at = next + usize::from(rest[next.min(rest.len())..].starts_with(','));
    }
    None
}

/// Reads a playlist, whose addresses are of `base`.
pub fn read(text: &str, base: &Url) -> Result<Playlist, String> {
    let text = text.trim_start_matches('\u{feff}');
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err(t!("Este endereço não dá uma lista de vídeo HLS.").into());
    }
    let join = |u: &str| base.join(u.trim()).map(String::from).map_err(|_| t!("A lista de vídeo tem um endereço com defeito.").to_owned());
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut variants = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("#EXT-X-STREAM-INF") && let Some(next) = lines.get(i + 1).filter(|n| !n.starts_with('#')) {
            let bits = attribute(line, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
            variants.push((bits, join(next)?));
        }
    }
    if !variants.is_empty() {
        return Ok(Playlist::Master(variants));
    }
    let mut media = Media::default();
    let mut ended = false;
    for line in &lines {
        if line.starts_with("#EXT-X-KEY") || line.starts_with("#EXT-X-SESSION-KEY") {
            if attribute(line, "METHOD").is_some_and(|m| !m.eq_ignore_ascii_case("NONE")) {
                return Err(t!("Este vídeo é criptografado ou protegido, e o Downloads não abre isso.").into());
            }
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            return Err(t!("Este vídeo HLS é dividido de um jeito que o Downloads ainda não lê.").into());
        } else if line.starts_with("#EXT-X-MAP") {
            media.init = attribute(line, "URI").map(|u| join(&u)).transpose()?;
        } else if line.starts_with("#EXT-X-ENDLIST") {
            ended = true;
        } else if !line.starts_with('#') {
            media.pieces.push(join(line)?);
        }
    }
    if !ended {
        return Err(t!("Este vídeo é uma transmissão ao vivo, que não tem fim para baixar.").into());
    }
    if media.pieces.is_empty() {
        return Err(t!("A lista de vídeo está vazia.").into());
    }
    Ok(Playlist::Media(media))
}

fn text_of(agent: &ureq::Agent, url: &str) -> Result<String, Fail> {
    let mut answer = agent.get(url).call().map_err(|e| Fail::Again(tf!("O servidor não respondeu: {e}"), None))?;
    if answer.status().as_u16() != 200 {
        return Err(link::refused(&answer));
    }
    answer.body_mut().with_config().limit(LONGEST_LIST).read_to_string().map_err(|e| Fail::Again(tf!("A conexão caiu: {e}. Continue para baixar o resto."), None))
}

/// Takes the video into one file, from the piece where it stopped. Called by [`link`] for an address of HLS.
pub(crate) fn take(folder: &Path, limit: Limit, run: &Run) -> Result<(), Fail> {
    let mut kept = run.now.lock().map_err(|e| e.to_string())?.0.clone();
    let agent = link::agent();
    let mut address = kept.url.clone();
    let base = |a: &str| Url::parse(a).map_err(|_| Fail::Final(t!("A lista de vídeo tem um endereço com defeito.").into()));
    let mut list = read(&text_of(&agent, &address)?, &base(&address)?).map_err(Fail::Final)?;
    if let Playlist::Master(variants) = &list {
        // The best quality there is.
        address = variants.iter().max_by_key(|v| v.0).map(|v| v.1.clone()).unwrap_or_default();
        list = read(&text_of(&agent, &address)?, &base(&address)?).map_err(Fail::Final)?;
    }
    let Playlist::Media(media) = list else { return Err(Fail::Final(t!("Este endereço não dá uma lista de vídeo HLS.").into())) };
    if kept.path.as_os_str().is_empty() || !kept.path.exists() {
        let name = if kept.named.is_empty() { link::name_in(&kept.url) } else { link::safe_name(&kept.named) };
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s).to_owned();
        let name = format!("{stem}.{}", if media.init.is_some() { "mp4" } else { "ts" });
        let mut into = folder.to_owned();
        if let Some(places) = &run.places {
            let (sort, place) = places.of(&name, &kept.sort);
            kept.sort = sort;
            if kept.folder.as_os_str().is_empty() {
                into = place;
            }
        }
        fs::create_dir_all(&into).map_err(|e| tf!("A pasta não pôde ser criada: {e}"))?;
        kept.path = link::part_of(&link::free(&into, &name, |p| p.exists() || link::part_of(p).exists()));
        (kept.segment, kept.mark) = (0, 0);
    }
    let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(&kept.path).map_err(|e| tf!("O arquivo não pôde ser aberto: {e}"))?;
    let count = media.pieces.len();
    let all: Vec<&String> = media.init.iter().chain(&media.pieces).collect();
    // The init is piece 0 when there is one.
    let first = usize::from(media.init.is_some());
    while kept.segment < all.len() {
        if run.stop.load(Relaxed) {
            return Ok(());
        }
        let mut tried = 0;
        loop {
            // What a broken try wrote is taken off.
            file.set_len(kept.mark).and_then(|()| file.seek(SeekFrom::Start(kept.mark))).map_err(|e| e.to_string())?;
            run.done.store(kept.mark, Relaxed);
            let got = agent.get(all[kept.segment].as_str()).call().map_err(|e| Fail::Again(tf!("O servidor não respondeu: {e}"), None))
                .and_then(|a| if a.status().as_u16() == 200 { Ok(a) } else { Err(link::refused(&a)) })
                .and_then(|a| link::copy(a.into_body().into_reader(), &mut file, limit, run));
            match got {
                Ok(()) if run.stop.load(Relaxed) => return Ok(()),
                Ok(()) => break,
                Err(Fail::Again(why, after)) => {
                    tried += 1;
                    if tried >= PIECE_TRIES {
                        return Err(Fail::Again(why, after));
                    }
                    std::thread::sleep(after.unwrap_or(Duration::from_millis(500 << tried)));
                }
                Err(e) => return Err(e),
            }
        }
        kept.mark = file.stream_position().map_err(|e| e.to_string())?;
        kept.segment += 1;
        let pieces = kept.segment.saturating_sub(first);
        // How long it will be, by the pieces that came.
        kept.total = if pieces > 0 { kept.mark / pieces as u64 * count as u64 } else { 0 };
        link::tell(run, &kept);
    }
    drop(file);
    kept.total = kept.mark;
    link::tell(run, &kept);
    link::finish(folder, run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpListener, sync::{Arc, Mutex}};

    #[test]
    fn a_playlist_is_read() {
        let base = Url::parse("https://v.example/a/master.m3u8").unwrap();
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"\nlow/index.m3u8\n#EXT-X-STREAM-INF:CODECS=\"a,b\",BANDWIDTH=2400000\nhttps://w.example/high.m3u8\n";
        assert_eq!(read(master, &base).unwrap(), Playlist::Master(vec![(800_000, "https://v.example/a/low/index.m3u8".into()), (2_400_000, "https://w.example/high.m3u8".into())]));
        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:6.0,\n1.m4s\n#EXTINF:6.0,\n/b/2.m4s\n#EXT-X-ENDLIST\n";
        assert_eq!(read(media, &base).unwrap(), Playlist::Media(Media { init: Some("https://v.example/a/init.mp4".into()), pieces: vec!["https://v.example/a/1.m4s".into(), "https://v.example/b/2.m4s".into()] }));
    }

    #[test]
    fn an_encrypted_or_live_video_is_refused() {
        let base = Url::parse("https://v.example/a.m3u8").unwrap();
        let locked = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://k.example/key\"\n#EXTINF:6,\n1.ts\n#EXT-X-ENDLIST\n";
        assert!(read(locked, &base).unwrap_err().contains("criptografado"));
        let drm = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT=\"com.apple.streamingkeydelivery\"\n#EXTINF:6,\n1.ts\n#EXT-X-ENDLIST\n";
        assert!(read(drm, &base).is_err());
        assert!(read("#EXTM3U\n#EXTINF:6,\n1.ts\n", &base).unwrap_err().contains("ao vivo"));
        assert!(read("<html>", &base).is_err());
        assert!(is("https://v.example/x/Index.M3U8?token=1") && !is("https://v.example/x.mp4"));
    }

    #[test]
    fn the_pieces_of_a_video_become_one_file() {
        let folder = std::env::temp_dir().join(format!("lioz-hls-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let paths = Arc::new(Mutex::new(Vec::new()));
        let asked = paths.clone();
        std::thread::spawn(move || for s in listener.incoming() {
            let Ok(mut s) = s else { continue };
            let (mut head, mut byte) = (Vec::new(), [0u8]);
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let path = String::from_utf8_lossy(&head).split_whitespace().nth(1).unwrap_or_default().to_owned();
            asked.lock().unwrap().push(path.clone());
            let body: &[u8] = match path.as_str() {
                "/filme/master.m3u8" => b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=9\nhigh.m3u8\n",
                "/filme/high.m3u8" => b"#EXTM3U\n#EXTINF:1,\np1.ts\n#EXTINF:1,\np2.ts\n#EXTINF:1,\np3.ts\n#EXT-X-ENDLIST\n",
                "/filme/p1.ts" => b"um-",
                "/filme/p2.ts" => b"dois-",
                "/filme/p3.ts" => b"tres",
                _ => b"",
            };
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(body);
        });
        let kept = link::Kept { id: 1, url: format!("{at}/filme/master.m3u8"), ..Default::default() };
        let run = Run { now: Mutex::new((kept, None)), ..Run::default() };
        link::fetch(&folder, || 0, &run);
        let (kept, end) = run.now.lock().unwrap().clone();
        assert_eq!(end, Some(Ok(())));
        assert!(kept.whole && kept.name() == "master.ts", "{}", kept.name());
        assert_eq!(fs::read(&kept.path).unwrap(), b"um-dois-tres");
        assert!(!paths.lock().unwrap().iter().any(|p| p.contains("low")), "only the best quality");
        fs::remove_dir_all(&folder).unwrap();
    }
}
