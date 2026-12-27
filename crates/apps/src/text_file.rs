//! Text files as they are on the disk: which encoding, which line endings, and back again without a byte of difference.

use system::encoding;

/// The line endings of the system, for a text that has none yet.
pub const CRLF: bool = cfg!(windows);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Encoding {
    Utf8,
    /// UTF-8 with its mark at the start.
    Utf8Mark,
    Utf16Le,
    Utf16Be,
    /// The old one of this Windows' language.
    Ansi,
}

impl Encoding {
    pub const ALL: [Encoding; 5] = [Self::Utf8, Self::Utf8Mark, Self::Utf16Le, Self::Utf16Be, Self::Ansi];

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Mark => t!("UTF-8 com marca"),
            Self::Utf16Le => t!("UTF-16 LE"),
            Self::Utf16Be => t!("UTF-16 BE"),
            Self::Ansi => "ANSI",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    /// With plain line feeds, whatever the file has.
    pub text: String,
    pub encoding: Encoding,
    pub crlf: bool,
    /// It has both kinds of line ending: written again, all become the first kind.
    pub mixed: bool,
    /// Writing it back would lose something: it is not text, or not whole.
    pub lossy: bool,
}

fn wide(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Option<String> {
    (bytes.len() % 2 == 0).then(|| String::from_utf16(&bytes.chunks_exact(2).map(|b| unit([b[0], b[1]])).collect::<Vec<_>>()).ok()).flatten()
}

fn text_of(raw: &[u8]) -> (Encoding, Option<String>) {
    match raw {
        [0xEF, 0xBB, 0xBF, rest @ ..] => (Encoding::Utf8Mark, std::str::from_utf8(rest).ok().map(str::to_owned)),
        [0xFF, 0xFE, rest @ ..] => (Encoding::Utf16Le, wide(rest, u16::from_le_bytes)),
        [0xFE, 0xFF, rest @ ..] => (Encoding::Utf16Be, wide(rest, u16::from_be_bytes)),
        _ => match std::str::from_utf8(raw) {
            Ok(t) => (Encoding::Utf8, Some(t.to_owned())),
            Err(_) => (Encoding::Ansi, encoding::decode_ansi(raw)),
        },
    }
}

fn bytes_of(text: &str, encoding: Encoding) -> Option<Vec<u8>> {
    let units = |mark: [u8; 2], unit: fn(u16) -> [u8; 2]| Some(mark.into_iter().chain(text.encode_utf16().flat_map(unit)).collect());
    match encoding {
        Encoding::Utf8 => Some(text.as_bytes().to_vec()),
        Encoding::Utf8Mark => Some([b"\xEF\xBB\xBF", text.as_bytes()].concat()),
        Encoding::Utf16Le => units([0xFF, 0xFE], u16::to_le_bytes),
        Encoding::Utf16Be => units([0xFE, 0xFF], u16::to_be_bytes),
        Encoding::Ansi => encoding::encode_ansi(text),
    }
}

pub fn decode(raw: &[u8]) -> Decoded {
    let (encoding, whole) = text_of(raw);
    // What could not be read is shown as well as it can be.
    let lossy = whole.as_ref().is_none_or(|t| t.contains('\0') || bytes_of(t, encoding).as_deref() != Some(raw));
    let whole = whole.unwrap_or_else(|| encoding::decode_text(raw));
    let pairs = whole.matches("\r\n").count();
    let breaks = whole.matches('\n').count();
    let alone = whole.matches('\r').count() - pairs;
    let mixed = alone > 0 || (pairs > 0 && pairs < breaks);
    let crlf = pairs > 0 || (breaks == 0 && CRLF);
    let text = if pairs + alone > 0 { whole.replace("\r\n", "\n").replace('\r', "\n") } else { whole };
    Decoded { text, encoding, crlf, mixed, lossy }
}

/// `None` when the encoding has no way to write a letter of the text.
pub fn encode(text: &str, encoding: Encoding, crlf: bool) -> Option<Vec<u8>> {
    if crlf { bytes_of(&text.replace('\n', "\r\n"), encoding) } else { bytes_of(text, encoding) }
}

/// Where `wanted` is, one after the other. Without `exact`, large and small letters are the same.
pub fn find_all(text: &str, wanted: &str, exact: bool) -> Vec<std::ops::Range<usize>> {
    if wanted.is_empty() {
        return Vec::new();
    }
    if exact {
        return text.match_indices(wanted).map(|(i, m)| i..i + m.len()).collect();
    }
    let wanted: Vec<char> = wanted.chars().flat_map(char::to_lowercase).collect();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        match held(&text[at..], &wanted) {
            Some(len) => {
                found.push(at..at + len);
                at += len;
            }
            None => at += first.len_utf8(),
        }
    }
    found
}

/// How long the start of `text` is that says `wanted`, already in small letters. A letter can become two: İ.
fn held(text: &str, wanted: &[char]) -> Option<usize> {
    let mut left = wanted;
    for (i, c) in text.char_indices() {
        if left.is_empty() {
            return Some(i);
        }
        for small in c.to_lowercase() {
            left = left.strip_prefix(&[small])?;
        }
    }
    left.is_empty().then_some(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_goes_back_as_it_came() {
        for encoding in Encoding::ALL {
            for text in ["", "olá\nação €\n", "uma linha"] {
                for crlf in [true, false] {
                    let raw = encode(text, encoding, crlf).unwrap();
                    let d = decode(&raw);
                    assert_eq!((d.text.as_str(), d.lossy, d.mixed), (text, false, false), "{encoding:?} {text:?}");
                    assert_eq!(encode(&d.text, d.encoding, d.crlf).unwrap(), raw, "{encoding:?} {text:?}");
                }
            }
        }
    }

    #[test]
    fn a_text_with_no_line_break_gets_those_of_the_system() {
        assert_eq!([&b""[..], b"a", b"a\n", b"a\r\n"].map(|raw| decode(raw).crlf), [CRLF, CRLF, false, true]);
    }

    #[test]
    fn what_cannot_go_back_says_so() {
        assert!(decode(b"MZ\x90\0\x03\0\0").lossy);
        assert!(decode(b"\xFF\xFEa").lossy, "half a letter");
        assert!(encode("日本", Encoding::Ansi, true).is_none(), "letters the old encoding does not have");
        let mixed = decode(b"a\r\nb\nc\rd");
        assert_eq!((mixed.text.as_str(), mixed.mixed, mixed.lossy, mixed.crlf), ("a\nb\nc\nd", true, false, true));
    }

    #[test]
    fn finds_whatever_the_size_of_the_letters() {
        assert_eq!(find_all("Ação ação AÇÃO", "ação", false).len(), 3);
        assert_eq!(find_all("Ação ação AÇÃO", "ação", true), [7..13]);
        assert_eq!(find_all("aaaa", "aa", false), [0..2, 2..4]);
        assert_eq!(find_all("İx", "x", false), [2..3]);
        assert!(find_all("abc", "", false).is_empty() && find_all("ab", "abc", false).is_empty());
    }
}
