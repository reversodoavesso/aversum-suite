//! A file of a torrent for the player, while it is still coming: a server for this PC alone that waits for the parts it is asked
//! for. Each address holds a secret, so that no page in a browser can guess it.

use std::{io::SeekFrom, sync::Arc, time::Duration};

use librqbit::{Session, api::TorrentIdOrHash};
use tokio::{io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt}, net::{TcpListener, TcpStream}};

/// The most of a request that is read.
const ASKED: usize = 8 * 1024;

pub struct Door {
    port: u16,
    secret: String,
}

impl Door {
    pub async fn open(session: Arc<Session>) -> std::io::Result<Self> {
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).map_err(std::io::Error::other)?;
        let secret: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let known = secret.clone();
        // It ends with the engine's runtime.
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (session, secret) = (session.clone(), known.clone());
                tokio::spawn(async move {
                    if let Err(e) = answer(stream, &session, &secret).await {
                        eprintln!("a part of the film was not sent: {e:#}");
                    }
                });
            }
        });
        Ok(Self { port, secret })
    }

    /// The name goes at the end, for the kind of the file.
    pub fn address(&self, torrent: usize, file: usize, name: &str) -> String {
        let mut url = url::Url::parse(&format!("http://127.0.0.1:{}/{}/{torrent}/{file}/", self.port, self.secret)).expect("the address is ours");
        if let Ok(mut parts) = url.path_segments_mut() {
            parts.pop_if_empty().push(name);
        }
        url.into()
    }
}

/// Which file, and which of its bytes, both ends included. Only for who knows the secret.
fn asked(head: &str, secret: &str) -> Option<(usize, usize, Option<(u64, Option<u64>)>)> {
    let mut lines = head.lines();
    let path = lines.next()?.strip_prefix("GET /")?.split(' ').next()?;
    let mut parts = path.split('/');
    if parts.next()? != secret {
        return None;
    }
    let (torrent, file) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let range = lines.find_map(|l| {
        let (key, value) = l.split_once(':')?;
        let (from, to) = value.trim().strip_prefix("bytes=").filter(|_| key.eq_ignore_ascii_case("range"))?.split_once('-')?;
        Some((from.parse().ok()?, to.parse().ok()))
    });
    Some((torrent, file, range))
}

async fn answer(mut to: TcpStream, session: &Arc<Session>, secret: &str) -> anyhow::Result<()> {
    let (mut head, mut some) = (Vec::new(), [0u8; 1024]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = tokio::time::timeout(Duration::from_secs(10), to.read(&mut some)).await??;
        if n == 0 || head.len() + n > ASKED {
            return Ok(());
        }
        head.extend_from_slice(&some[..n]);
    }
    let found = asked(&String::from_utf8_lossy(&head), secret).and_then(|(t, file, range)| Some((session.get(TorrentIdOrHash::Id(t))?, file, range)));
    let known = found.filter(|(t, file, _)| t.with_metadata(|m| *file < m.file_infos.len()).unwrap_or(false));
    let Some((torrent, file, range)) = known else {
        return Ok(to.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await?);
    };
    let mut from = torrent.stream(file).await?;
    let length = from.len();
    let (first, last) = range.map_or((0, length.saturating_sub(1)), |(a, b)| (a, b.unwrap_or(u64::MAX).min(length.saturating_sub(1))));
    if first > last || length == 0 {
        return Ok(to.write_all(format!("HTTP/1.1 416 Range Not Satisfiable\r\ncontent-range: bytes */{length}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").as_bytes()).await?);
    }
    let status = if range.is_some() { format!("206 Partial Content\r\ncontent-range: bytes {first}-{last}/{length}") } else { "200 OK".into() };
    let count = last - first + 1;
    to.write_all(format!("HTTP/1.1 {status}\r\naccept-ranges: bytes\r\ncontent-type: application/octet-stream\r\ncontent-length: {count}\r\nconnection: close\r\n\r\n").as_bytes()).await?;
    from.seek(SeekFrom::Start(first)).await?;
    let mut from = from.take(count);
    // Whoever closed the player hung up: nothing more is asked of the others for it.
    let (mut hears, mut to) = to.split();
    let gone = async { while hears.read(&mut some).await.is_ok_and(|n| n > 0) {} };
    tokio::select! {
        sent = tokio::io::copy(&mut from, &mut to) => { let _ = sent; }
        () = gone => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_who_knows_the_secret_is_answered() {
        let ask = |path: &str, more: &str| asked(&format!("GET {path} HTTP/1.1\r\nHost: x\r\n{more}\r\n"), "abc");
        assert_eq!(ask("/abc/2/1/Filme%20bom.mkv", ""), Some((2, 1, None)));
        assert_eq!(ask("/abc/2/1/a", "Range: bytes=5-9\r\n"), Some((2, 1, Some((5, Some(9))))));
        assert_eq!(ask("/abc/2/1/a", "range: bytes=5-\r\n"), Some((2, 1, Some((5, None)))));
        for bad in ["/", "/abd/2/1/a", "/2/1/a", "/abc/x/1/a", "/abc/2"] {
            assert_eq!(ask(bad, ""), None, "{bad}");
        }
        assert_eq!(asked("POST /abc/2/1/a HTTP/1.1\r\n\r\n", "abc"), None);
    }

    #[test]
    fn an_address_keeps_the_kind_of_the_file() {
        let door = Door { port: 80, secret: "abc".into() };
        assert_eq!(door.address(2, 1, "Meu filme #1.mkv"), "http://127.0.0.1/abc/2/1/Meu%20filme%20%231.mkv");
    }
}
