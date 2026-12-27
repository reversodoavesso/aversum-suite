//! A text of several lines as one line, for a socket that carries lines.

/// Starts a line that was folded. One without it is what it says.
const FOLDED: char = '\u{1e}';

pub fn fold(text: &str) -> String {
    if !text.contains(['\n', '\r']) && !text.starts_with(FOLDED) {
        return text.to_owned();
    }
    format!("{FOLDED}{}", text.replace('\\', r"\\").replace('\n', r"\n").replace('\r', r"\r"))
}

pub fn unfold(line: &str) -> String {
    let Some(folded) = line.strip_prefix(FOLDED) else { return line.to_owned() };
    let mut text = String::with_capacity(folded.len());
    let mut letters = folded.chars();
    while let Some(c) = letters.next() {
        text.push(match c {
            '\\' => match letters.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some(other) => other,
                None => '\\',
            },
            c => c,
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_comes_back_as_it_was() {
        for text in ["", "/a b/c", "/a\n/b", "a\r\nb\n", "C:\\new\nC:\\\\r\\", "\u{1e}a", "\\n", "\n"] {
            let line = fold(text);
            assert!(!line.contains(['\n', '\r']), "{text:?}");
            assert_eq!(unfold(&line), text);
        }
    }

    #[test]
    fn a_plain_line_is_sent_and_read_as_it_is() {
        assert_eq!(fold(r"/a\nb"), r"/a\nb");
        assert_eq!(unfold(r"/a\nb"), r"/a\nb");
    }
}
