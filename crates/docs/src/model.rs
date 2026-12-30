//! Unified cross-platform document model for Aversum Documentos and the file manager preview.

use std::{collections::HashMap, path::PathBuf};

/// Supported document formats handled by `docs` (plus `Pdf`, which is rendered natively by the app host).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Pdf,
    Markdown,
    Notebook,
    Docx,
    Epub,
    Odt,
    Pptx,
    Odp,
    Spreadsheet,
    Csv,
    Rtf,
    Html,
    Comic,
    Svg,
    Code,
}

impl Format {
    /// Short human-readable badge label for toolbars and empty states.
    pub fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Markdown => "Markdown",
            Self::Notebook => "Jupyter",
            Self::Docx => "Word",
            Self::Epub => "EPUB",
            Self::Odt => "ODT",
            Self::Pptx => "PowerPoint",
            Self::Odp => "ODP",
            Self::Spreadsheet => "Planilha",
            Self::Csv => "CSV",
            Self::Rtf => "RTF",
            Self::Html => "HTML",
            Self::Comic => "CBZ",
            Self::Svg => "SVG",
            Self::Code => "Texto",
        }
    }

    pub fn is_text_source(self) -> bool {
        matches!(self, Self::Markdown | Self::Html | Self::Svg | Self::Code)
    }

    pub fn is_editable_text(self) -> bool {
        matches!(self, Self::Markdown | Self::Html | Self::Svg | Self::Code | Self::Csv)
    }
}

/// Top-level parsed document returned by `docs::load_document`.
#[derive(Clone, Debug)]
pub enum LoadedDocument {
    Rich(RichDocument),
    Slides(SlideDeck),
    Sheet(Spreadsheet),
    Comic(ComicBook),
    Svg(SvgDocument),
}

/// A reflowable rich document (Markdown, Jupyter Notebook, DOCX, EPUB, ODT, RTF, HTML, or highlighted text/code).
#[derive(Clone, Debug, Default)]
pub struct RichDocument {
    pub title: Option<String>,
    /// Original raw text source when available (for the View Source toggle).
    pub source_text: Option<String>,
    /// Parsed YAML/TOML frontmatter key-value pairs.
    pub frontmatter: Vec<(String, String)>,
    /// Automatically extracted heading/chapter outline.
    pub outline: Vec<OutlineItem>,
    pub blocks: Vec<DocBlock>,
    /// Embedded binary assets (images from DOCX, EPUB, ODT, IPYNB) keyed by logical src path.
    pub assets: HashMap<String, Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub anchor: String,
    /// Top-level block index for instant jump-to-section.
    pub block_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl AlertKind {
    pub fn from_marker(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "NOTE" => Some(Self::Note),
            "TIP" => Some(Self::Tip),
            "IMPORTANT" => Some(Self::Important),
            "WARNING" => Some(Self::Warning),
            "CAUTION" => Some(Self::Caution),
            _ => None,
        }
    }

    pub fn default_title(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    /// `Some(true)` checked task item, `Some(false)` unchecked, `None` regular list item.
    pub checked: Option<bool>,
    pub blocks: Vec<DocBlock>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DocBlock {
    Heading {
        level: u8,
        anchor: String,
        inlines: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    CodeBlock {
        lang: String,
        code: String,
    },
    Mermaid {
        code: String,
    },
    MathBlock {
        tex: String,
    },
    Callout {
        kind: AlertKind,
        title: String,
        blocks: Vec<DocBlock>,
    },
    BlockQuote(Vec<DocBlock>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<ListItem>,
    },
    Table {
        headers: Vec<Vec<Inline>>,
        alignments: Vec<Alignment>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Image {
        alt: String,
        src: String,
        title: String,
    },
    Rule,
    Footnote {
        id: String,
        blocks: Vec<DocBlock>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String),
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Strike(Vec<Inline>),
    Code(String),
    Link {
        text: Vec<Inline>,
        url: String,
    },
    Math(String),
    FootnoteRef(String),
    Image {
        alt: String,
        src: String,
    },
    Break,
}

impl Inline {
    /// Flattens inline formatting into plain searchable text.
    pub fn plain_into(&self, out: &mut String) {
        match self {
            Self::Text(s) | Self::Code(s) | Self::Math(s) => out.push_str(s),
            Self::Bold(v) | Self::Italic(v) | Self::Strike(v) => {
                for child in v {
                    child.plain_into(out);
                }
            }
            Self::Link { text, .. } => {
                for child in text {
                    child.plain_into(out);
                }
            }
            Self::FootnoteRef(id) => {
                out.push('[');
                out.push_str(id);
                out.push(']');
            }
            Self::Image { alt, .. } => out.push_str(alt),
            Self::Break => out.push(' '),
        }
    }
}

pub fn plain_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        inline.plain_into(&mut out);
    }
    out
}

impl DocBlock {
    pub fn plain_into(&self, out: &mut String) {
        match self {
            Self::Heading { inlines, .. } | Self::Paragraph(inlines) => {
                for i in inlines {
                    i.plain_into(out);
                }
            }
            Self::CodeBlock { code, .. } | Self::Mermaid { code } => out.push_str(code),
            Self::MathBlock { tex } => out.push_str(tex),
            Self::Callout { title, blocks, .. } => {
                out.push_str(title);
                out.push(' ');
                for b in blocks {
                    b.plain_into(out);
                    out.push(' ');
                }
            }
            Self::BlockQuote(blocks) | Self::Footnote { blocks, .. } => {
                for b in blocks {
                    b.plain_into(out);
                    out.push(' ');
                }
            }
            Self::List { items, .. } => {
                for item in items {
                    for b in &item.blocks {
                        b.plain_into(out);
                        out.push(' ');
                    }
                }
            }
            Self::Table { headers, rows, .. } => {
                for cell in headers {
                    for i in cell {
                        i.plain_into(out);
                    }
                    out.push(' ');
                }
                for row in rows {
                    for cell in row {
                        for i in cell {
                            i.plain_into(out);
                        }
                        out.push(' ');
                    }
                }
            }
            Self::Image { alt, title, .. } => {
                out.push_str(alt);
                if !title.is_empty() {
                    out.push(' ');
                    out.push_str(title);
                }
            }
            Self::Rule => {}
        }
    }
}

/// Slide presentation (PPTX / ODP).
#[derive(Clone, Debug, Default)]
pub struct SlideDeck {
    pub title: Option<String>,
    pub slides: Vec<Slide>,
    pub assets: HashMap<String, Vec<u8>>,
}

#[derive(Clone, Debug, Default)]
pub struct Slide {
    pub number: usize,
    pub title: String,
    pub blocks: Vec<DocBlock>,
    pub images: Vec<String>,
    pub notes: String,
}

/// Tabular workbook or CSV/TSV file.
#[derive(Clone, Debug, Default)]
pub struct Spreadsheet {
    pub title: Option<String>,
    pub sheets: Vec<Sheet>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Comic/archive book (`.cbz` / image `.zip`) with lazy page extraction.
#[derive(Clone, Debug)]
pub struct ComicBook {
    pub path: PathBuf,
    pub pages: Vec<String>,
}

/// Standalone SVG document.
#[derive(Clone, Debug)]
pub struct SvgDocument {
    pub source: String,
    pub width: f32,
    pub height: f32,
}

/// Single search match across any loaded document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    /// Block index (Rich), slide index (Slides), sheet index (Sheet), or page index (Comic).
    pub location: usize,
    /// Optional row index for spreadsheet hits.
    pub row: Option<usize>,
    pub snippet: String,
}

/// Rasterized RGBA image buffer (straight or premultiplied depending on producer, converted cleanly for GPUI).
#[derive(Clone, Debug)]
pub struct RasterImage {
    pub width: u32,
    pub height: u32,
    /// BGRA bytes matching GPUI's `RenderImage` / `image::Frame` expectation.
    pub bgra: Vec<u8>,
}

/// Turns a heading title into a deterministic URL-safe anchor slug.
pub fn slugify(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut last_dash = false;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() { "section".into() } else { out }
}

/// Escapes XML/HTML special characters.
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Natural numeric-aware comparator for comic page names (`page2.jpg` before `page10.jpg`).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut ia, mut ib) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ia.peek().copied(), ib.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut sa = String::new();
                while let Some(c) = ia.peek().copied().filter(|c| c.is_ascii_digit()) {
                    sa.push(c);
                    ia.next();
                }
                let mut sb = String::new();
                while let Some(c) = ib.peek().copied().filter(|c| c.is_ascii_digit()) {
                    sb.push(c);
                    ib.next();
                }
                let na = sa.trim_start_matches('0');
                let nb = sb.trim_start_matches('0');
                let cmp = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb)).then_with(|| sa.len().cmp(&sb.len()));
                if cmp != std::cmp::Ordering::Equal {
                    return cmp;
                }
            }
            (Some(ca), Some(cb)) => {
                let cmp = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if cmp != std::cmp::Ordering::Equal {
                    return cmp;
                }
                ia.next();
                ib.next();
            }
        }
    }
}
