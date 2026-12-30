//! Shared `syntect` syntax highlighter with cached grammar and theme sets.

use std::sync::OnceLock;

use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, Theme, ThemeSet},
    parsing::SyntaxSet,
    util::LinesWithEndings,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeSpan {
    pub text: String,
    pub rgb: u32,
    pub bold: bool,
    pub italic: bool,
}

fn syntax_set() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme(dark: bool) -> &'static Theme {
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let set = THEMES.get_or_init(ThemeSet::load_defaults);
    if dark {
        &set.themes["base16-ocean.dark"]
    } else {
        &set.themes["base16-ocean.light"]
    }
}

/// Maps common short/alias names to `syntect` grammar tokens.
fn normalize_lang(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "rs" | "rust" => "rs".into(),
        "ts" | "tsx" | "typescript" => "js".into(),
        "js" | "jsx" | "mjs" | "cjs" | "javascript" => "js".into(),
        "py" | "python" | "python3" => "py".into(),
        "sh" | "bash" | "zsh" | "shell" | "console" => "sh".into(),
        "ps1" | "powershell" | "pwsh" => "sh".into(),
        "toml" | "ini" | "cfg" | "conf" => "ini".into(),
        "yml" | "yaml" => "yaml".into(),
        "md" | "markdown" | "mdx" => "md".into(),
        "cs" | "csharp" => "cs".into(),
        "cpp" | "cc" | "cxx" | "c++" | "hpp" => "cpp".into(),
        "c" | "h" => "c".into(),
        "kt" | "kotlin" => "java".into(),
        "htm" | "html" | "xhtml" | "svg" => "html".into(),
        "xml" | "plist" | "csproj" => "xml".into(),
        "json" | "jsonc" | "jsonl" => "json".into(),
        "sql" => "sql".into(),
        "css" | "scss" => "css".into(),
        "go" | "golang" => "go".into(),
        "rb" | "ruby" => "rb".into(),
        "php" => "php".into(),
        "java" => "java".into(),
        other => other.to_owned(),
    }
}

/// Highlights `code` line-by-line into colored spans. Never fails: unknown languages fall back to plain text.
pub fn highlight_code(code: &str, lang: &str, dark: bool) -> Vec<Vec<CodeSpan>> {
    let ss = syntax_set();
    let th = theme(dark);
    let default_fg = if dark { 0xD8DEE9 } else { 0x2B303B };
    let token = normalize_lang(lang);
    let syntax = ss
        .find_syntax_by_token(&token)
        .or_else(|| ss.find_syntax_by_extension(&token))
        .unwrap_or_else(|| ss.find_syntax_plain_text());
    let mut highlighter = HighlightLines::new(syntax, th);
    let mut lines = Vec::new();
    for line in LinesWithEndings::from(code) {
        let stripped = line.trim_end_matches(&['\r', '\n'][..]);
        let mut out = Vec::new();
        match highlighter.highlight_line(line, ss) {
            Ok(ranges) => {
                for (style, text) in ranges {
                    let clean = text.trim_end_matches(&['\r', '\n'][..]);
                    if clean.is_empty() {
                        continue;
                    }
                    let fg = style.foreground;
                    let rgb = ((fg.r as u32) << 16) | ((fg.g as u32) << 8) | (fg.b as u32);
                    out.push(CodeSpan {
                        text: clean.to_owned(),
                        rgb,
                        bold: style.font_style.contains(FontStyle::BOLD),
                        italic: style.font_style.contains(FontStyle::ITALIC),
                    });
                }
            }
            Err(_) => {
                if !stripped.is_empty() {
                    out.push(CodeSpan { text: stripped.to_owned(), rgb: default_fg, bold: false, italic: false });
                }
            }
        }
        lines.push(out);
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}
