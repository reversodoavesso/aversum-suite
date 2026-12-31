//! Cross-platform document engine for Aversum Documentos and the file manager preview.
//!
//! Parses and renders Markdown (GFM, Mermaid diagrams, LaTeX math, GitHub alerts, YAML frontmatter,
//! footnotes, syntax highlighting), Jupyter notebooks, DOCX, EPUB, ODT, PPTX, ODP, XLSX/ODS/CSV
//! spreadsheets, RTF, HTML, CBZ comics, standalone SVGs, and source/text files without WebViews or JS.

pub mod highlight;
pub mod markdown;
pub mod math;
pub mod mermaid;
pub mod model;
pub mod office;
pub mod svg_render;

use std::{
    fs::File,
    io::Read,
    path::Path,
};

use anyhow::{Context, Result};
pub use model::*;

const MAX_TEXT_BYTES: u64 = 16 << 20;

/// Detects the supported document format from file extension and magic bytes.
pub fn detect_format(path: &Path, head: &[u8]) -> Option<Format> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let is_zip = head.starts_with(b"PK\x03\x04");
    match ext.as_str() {
        "pdf" => Some(Format::Pdf),
        "md" | "markdown" | "mdx" | "mdown" | "mkd" | "mkdn" | "rmd" | "qmd" => Some(Format::Markdown),
        "ipynb" => Some(Format::Notebook),
        "docx" | "docm" | "dotx" if is_zip => Some(Format::Docx),
        "epub" if is_zip => Some(Format::Epub),
        "odt" | "ott" if is_zip => Some(Format::Odt),
        "pptx" | "pptm" | "ppsx" | "potx" if is_zip => Some(Format::Pptx),
        "odp" if is_zip => Some(Format::Odp),
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => Some(Format::Spreadsheet),
        "csv" | "tsv" | "tab" | "psv" => Some(Format::Csv),
        "rtf" => Some(Format::Rtf),
        "html" | "htm" | "xhtml" => Some(Format::Html),
        "cbz" if is_zip => Some(Format::Comic),
        "svg" => Some(Format::Svg),
        "txt" | "log" | "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "cfg" | "conf" | "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "css" | "sql" | "sh" | "ps1" | "c" | "h" | "cpp" | "go" | "java" | "cs" | "rb" | "php" => {
            Some(Format::Code)
        }
        _ if head.starts_with(b"%PDF-") => Some(Format::Pdf),
        _ if head.starts_with(b"{\\rtf") => Some(Format::Rtf),
        _ => None,
    }
}

fn read_head(path: &Path) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; 64];
    let n = File::open(path)?.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    File::open(path).with_context(|| format!("open {}", path.display()))?.take(MAX_TEXT_BYTES).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Loads and parses any supported non-PDF document off the UI thread.
pub fn load_document(path: &Path) -> Result<(Format, LoadedDocument)> {
    let head = read_head(path)?;
    let format = detect_format(path, &head).unwrap_or(Format::Code);
    let loaded = match format {
        Format::Pdf => anyhow::bail!("PDF is handled by the native paged renderer"),
        Format::Markdown => {
            let text = String::from_utf8_lossy(&read_bytes(path)?).into_owned();
            LoadedDocument::Rich(markdown::parse_markdown(&text))
        }
        Format::Notebook => LoadedDocument::Rich(markdown::parse_notebook(&read_bytes(path)?)?),
        Format::Docx => LoadedDocument::Rich(office::parse_docx(path)?),
        Format::Epub => LoadedDocument::Rich(office::parse_epub(path)?),
        Format::Odt => LoadedDocument::Rich(office::parse_odt(path)?),
        Format::Pptx => LoadedDocument::Slides(office::parse_pptx(path)?),
        Format::Odp => LoadedDocument::Slides(office::parse_odp(path)?),
        Format::Spreadsheet => LoadedDocument::Sheet(office::parse_spreadsheet(path)?),
        Format::Csv => {
            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "CSV".into());
            LoadedDocument::Sheet(office::parse_csv(&read_bytes(path)?, &name))
        }
        Format::Rtf => LoadedDocument::Rich(office::parse_rtf(&read_bytes(path)?)),
        Format::Html => LoadedDocument::Rich(office::parse_html(&read_bytes(path)?)),
        Format::Comic => LoadedDocument::Comic(office::open_comic(path)?),
        Format::Svg => {
            let source = String::from_utf8_lossy(&read_bytes(path)?).into_owned();
            let (width, height) = svg_render::svg_size(&source).unwrap_or((800., 600.));
            LoadedDocument::Svg(SvgDocument { source, width, height })
        }
        Format::Code => {
            let text = String::from_utf8_lossy(&read_bytes(path)?).into_owned();
            LoadedDocument::Rich(office::parse_code_file(path, &text))
        }
    };
    Ok((format, loaded))
}

/// Case-insensitive full-text search across any loaded document.
pub fn search_document(doc: &LoadedDocument, query: &str) -> Vec<SearchHit> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    match doc {
        LoadedDocument::Rich(rich) => {
            for (idx, block) in rich.blocks.iter().enumerate() {
                let mut text = String::new();
                block.plain_into(&mut text);
                if let Some(pos) = text.to_lowercase().find(&needle) {
                    let snippet = snippet_around(&text, pos, needle.len());
                    hits.push(SearchHit { location: idx, row: None, snippet });
                }
            }
        }
        LoadedDocument::Slides(deck) => {
            for (idx, slide) in deck.slides.iter().enumerate() {
                let mut text = slide.title.clone();
                for b in &slide.blocks {
                    text.push(' ');
                    b.plain_into(&mut text);
                }
                if !slide.notes.is_empty() {
                    text.push(' ');
                    text.push_str(&slide.notes);
                }
                if let Some(pos) = text.to_lowercase().find(&needle) {
                    hits.push(SearchHit { location: idx, row: None, snippet: snippet_around(&text, pos, needle.len()) });
                }
            }
        }
        LoadedDocument::Sheet(sheet_doc) => {
            for (si, sheet) in sheet_doc.sheets.iter().enumerate() {
                for (ri, row) in sheet.rows.iter().enumerate() {
                    if let Some(cell) = row.iter().find(|c| c.to_lowercase().contains(&needle)) {
                        hits.push(SearchHit { location: si, row: Some(ri), snippet: cell.chars().take(80).collect() });
                        if hits.len() >= 500 {
                            return hits;
                        }
                    }
                }
            }
        }
        LoadedDocument::Comic(comic) => {
            for (idx, name) in comic.pages.iter().enumerate() {
                if name.to_lowercase().contains(&needle) {
                    hits.push(SearchHit { location: idx, row: None, snippet: name.clone() });
                }
            }
        }
        LoadedDocument::Svg(svg) => {
            if let Some(pos) = svg.source.to_lowercase().find(&needle) {
                hits.push(SearchHit { location: 0, row: None, snippet: snippet_around(&svg.source, pos, needle.len()) });
            }
        }
    }
    hits
}

fn snippet_around(text: &str, byte_pos: usize, match_len: usize) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let idx = chars.iter().position(|(b, _)| *b >= byte_pos).unwrap_or(0);
    let end_idx = chars.iter().position(|(b, _)| *b >= byte_pos + match_len).unwrap_or(chars.len());
    let start = idx.saturating_sub(24);
    let end = (end_idx + 36).min(chars.len());
    let mut s = String::new();
    if start > 0 {
        s.push('…');
    }
    for &(_, ch) in &chars[start..end] {
        s.push(if ch == '\n' { ' ' } else { ch });
    }
    if end < chars.len() {
        s.push('…');
    }
    s
}

/// Exports a rich document to a clean, self-contained HTML file with inline Mermaid and LaTeX SVGs.
pub fn export_html(doc: &RichDocument, dark: bool) -> String {
    let title = doc.title.as_deref().unwrap_or("Document");
    let (bg, fg, border, code_bg) = if dark {
        ("#141518", "#ECEFF4", "#2E323C", "#1E2026")
    } else {
        ("#FFFFFF", "#18191D", "#E2E5EB", "#F5F7FA")
    };
    let mut out = format!(
        r#"<!DOCTYPE html>
<html lang="pt-BR"><head><meta charset="utf-8"><title>{}</title>
<style>
body{{max-width:860px;margin:40px auto;padding:0 24px;font:15px/1.6 "Segoe UI",Inter,system-ui,sans-serif;background:{bg};color:{fg};}}
pre,code{{font-family:Consolas,"Cascadia Code",monospace;background:{code_bg};border-radius:6px;}}
pre{{padding:14px;overflow:auto;border:1px solid {border};}}
code{{padding:2px 5px;}}
table{{border-collapse:collapse;width:100%;margin:16px 0;}}
th,td{{border:1px solid {border};padding:8px 12px;text-align:left;}}
blockquote{{border-left:3px solid {border};margin:14px 0;padding:4px 16px;opacity:.9;}}
.callout{{border-left:4px solid #3B82F6;background:{code_bg};padding:12px 16px;border-radius:6px;margin:14px 0;}}
.diagram,.math-block{{margin:18px 0;text-align:center;overflow:auto;}}
</style></head><body>
"#,
        xml_escape(title)
    );
    let m_theme = mermaid::MermaidTheme::for_mode(dark);
    for block in &doc.blocks {
        render_html_block(block, &mut out, &m_theme, fg);
    }
    out.push_str("</body></html>\n");
    out
}

fn render_html_block(block: &DocBlock, out: &mut String, m_theme: &mermaid::MermaidTheme, fg: &str) {
    match block {
        DocBlock::Heading { level, anchor, inlines } => {
            out.push_str(&format!("<h{level} id=\"{}\">", xml_escape(anchor)));
            render_html_inlines(inlines, out, fg);
            out.push_str(&format!("</h{level}>\n"));
        }
        DocBlock::Paragraph(inlines) => {
            out.push_str("<p>");
            render_html_inlines(inlines, out, fg);
            out.push_str("</p>\n");
        }
        DocBlock::CodeBlock { lang, code } => {
            out.push_str(&format!("<pre><code class=\"language-{}\">{}</code></pre>\n", xml_escape(lang), xml_escape(code)));
        }
        DocBlock::Mermaid { code } => match mermaid::render_svg(code, m_theme) {
            Ok(svg) => out.push_str(&format!("<div class=\"diagram\">{svg}</div>\n")),
            Err(_) => out.push_str(&format!("<pre><code>{}</code></pre>\n", xml_escape(code))),
        },
        DocBlock::MathBlock { tex } => match math::render_math_svg(tex, true, fg, 18.) {
            Ok(svg) => out.push_str(&format!("<div class=\"math-block\">{svg}</div>\n")),
            Err(_) => out.push_str(&format!("<pre><code>{}</code></pre>\n", xml_escape(tex))),
        },
        DocBlock::Callout { title, blocks, .. } => {
            out.push_str(&format!("<div class=\"callout\"><strong>{}</strong>", xml_escape(title)));
            for b in blocks {
                render_html_block(b, out, m_theme, fg);
            }
            out.push_str("</div>\n");
        }
        DocBlock::BlockQuote(blocks) => {
            out.push_str("<blockquote>");
            for b in blocks {
                render_html_block(b, out, m_theme, fg);
            }
            out.push_str("</blockquote>\n");
        }
        DocBlock::List { ordered, items, .. } => {
            let tag = if *ordered { "ol" } else { "ul" };
            out.push_str(&format!("<{tag}>\n"));
            for item in items {
                out.push_str("<li>");
                if let Some(done) = item.checked {
                    out.push_str(if done { "☑ " } else { "☐ " });
                }
                for b in &item.blocks {
                    render_html_block(b, out, m_theme, fg);
                }
                out.push_str("</li>\n");
            }
            out.push_str(&format!("</{tag}>\n"));
        }
        DocBlock::Table { headers, rows, .. } => {
            out.push_str("<table><thead><tr>");
            for h in headers {
                out.push_str("<th>");
                render_html_inlines(h, out, fg);
                out.push_str("</th>");
            }
            out.push_str("</tr></thead><tbody>");
            for row in rows {
                out.push_str("<tr>");
                for cell in row {
                    out.push_str("<td>");
                    render_html_inlines(cell, out, fg);
                    out.push_str("</td>");
                }
                out.push_str("</tr>");
            }
            out.push_str("</tbody></table>\n");
        }
        DocBlock::Image { alt, src, title } => {
            out.push_str(&format!("<p><img alt=\"{}\" src=\"{}\" title=\"{}\" style=\"max-width:100%;\"></p>\n", xml_escape(alt), xml_escape(src), xml_escape(title)));
        }
        DocBlock::Rule => out.push_str("<hr>\n"),
        DocBlock::Footnote { id, blocks } => {
            out.push_str(&format!("<div id=\"fn-{}\"><small>[{}] ", xml_escape(id), xml_escape(id)));
            for b in blocks {
                render_html_block(b, out, m_theme, fg);
            }
            out.push_str("</small></div>\n");
        }
    }
}

fn render_html_inlines(inlines: &[Inline], out: &mut String, fg: &str) {
    for inline in inlines {
        match inline {
            Inline::Text(s) => out.push_str(&xml_escape(s)),
            Inline::Bold(v) => {
                out.push_str("<strong>");
                render_html_inlines(v, out, fg);
                out.push_str("</strong>");
            }
            Inline::Italic(v) => {
                out.push_str("<em>");
                render_html_inlines(v, out, fg);
                out.push_str("</em>");
            }
            Inline::Strike(v) => {
                out.push_str("<del>");
                render_html_inlines(v, out, fg);
                out.push_str("</del>");
            }
            Inline::Code(c) => out.push_str(&format!("<code>{}</code>", xml_escape(c))),
            Inline::Link { text, url } => {
                out.push_str(&format!("<a href=\"{}\">", xml_escape(url)));
                render_html_inlines(text, out, fg);
                out.push_str("</a>");
            }
            Inline::Math(tex) => match math::render_math_svg(tex, false, fg, 15.) {
                Ok(svg) => out.push_str(&svg),
                Err(_) => out.push_str(&format!("<code>{}</code>", xml_escape(tex))),
            },
            Inline::FootnoteRef(id) => out.push_str(&format!("<sup><a href=\"#fn-{}\">[{}]</a></sup>", xml_escape(id), xml_escape(id))),
            Inline::Image { alt, src } => out.push_str(&format!("<img alt=\"{}\" src=\"{}\">", xml_escape(alt), xml_escape(src))),
            Inline::Break => out.push_str("<br>"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn renders_all_mermaid_diagram_types_to_valid_svg() {
        let theme = mermaid::MermaidTheme::dark();
        let samples = [
            "flowchart TD\nA[Start] --> B{OK?}\nB -->|Yes| C((Done))\nB -.-> D[(DB)]",
            "sequenceDiagram\nAlice->>Bob: Hello\nBob-->>Alice: Hi\nNote right of Bob: Logged",
            "stateDiagram-v2\n[*] --> Idle\nIdle --> Running: start\nRunning --> [*]",
            "classDiagram\nclass Doc {\n+title: String\n+render()\n}\nDoc <|-- Pdf",
            "erDiagram\nUSER {\nint id\n}\nUSER ||--o{ DOC : owns",
            "pie\ntitle Formats\n\"PDF\": 45\n\"Markdown\": 35\n\"EPUB\": 20",
            "gantt\ntitle Roadmap\nsection Core\nParser :a1, 2026-01-01, 5d\nUI :a2, after a1, 5d",
            "gitGraph\ncommit id: \"init\"\nbranch feat\ncheckout feat\ncommit id: \"docs\"\ncheckout main\nmerge feat",
            "mindmap\n  root((Docs))\n    Markdown\n      Mermaid\n      LaTeX\n    Office\n      DOCX",
        ];
        for src in samples {
            let svg = mermaid::render_svg(src, &theme).unwrap_or_else(|e| panic!("failed on {src}: {e}"));
            assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"), "{svg}");
        }
        assert!(mermaid::render_svg("unknownDiagram\na -> b", &theme).is_err());
    }

    #[test]
    fn renders_latex_math_to_svg() {
        let samples = [
            r"E = mc^2",
            r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
            r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
            r"\int_0^\infty e^{-x^2} dx = \frac{\sqrt{\pi}}{2}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\forall x \in \mathbb{R}, x^2 \geq 0",
        ];
        for tex in samples {
            let svg = math::render_math_svg(tex, true, "#FFFFFF", 18.).unwrap();
            assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"));
        }
    }

    #[test]
    fn parses_rich_markdown_with_frontmatter_alerts_mermaid_and_math() {
        let md = "---\ntitle: Spec\nauthor: Aversum\n---\n\n# Heading One\n\n> [!TIP]\n> Fast native reader.\n\n```mermaid\nflowchart LR\nA --> B\n```\n\nInline $x^2$ and block:\n\n$$\n\\frac{a}{b}\n$$\n\n- [x] Done\n- [ ] Todo\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nFootnote[^1]\n\n[^1]: Note text.\n";
        let doc = markdown::parse_markdown(md);
        assert_eq!(doc.title.as_deref(), Some("Heading One"));
        assert_eq!(doc.frontmatter.len(), 2);
        assert!(doc.blocks.iter().any(|b| matches!(b, DocBlock::Callout { kind: AlertKind::Tip, .. })));
        assert!(doc.blocks.iter().any(|b| matches!(b, DocBlock::Mermaid { .. })));
        assert!(doc.blocks.iter().any(|b| matches!(b, DocBlock::MathBlock { .. })));
        assert!(doc.blocks.iter().any(|b| matches!(b, DocBlock::Table { .. })));
        assert!(doc.blocks.iter().any(|b| matches!(b, DocBlock::Footnote { .. })));
        let html = export_html(&doc, false);
        assert!(html.contains("<svg") && html.contains("Heading One"));
        let hits = search_document(&LoadedDocument::Rich(doc), "Fast native");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn parses_jupyter_notebook_and_csv() {
        let nb = r##"{"metadata":{"kernelspec":{"language":"python"}},"cells":[{"cell_type":"markdown","source":["# Demo"]},{"cell_type":"code","source":["print(1)"],"outputs":[{"output_type":"stream","text":["1\n"]}]}]}"##;
        let doc = markdown::parse_notebook(nb.as_bytes()).unwrap();
        assert_eq!(doc.title.as_deref(), Some("Demo"));
        assert_eq!(doc.blocks.len(), 3);

        let csv = office::parse_csv(b"name;score\nAlice;10\nBob;20\n", "scores");
        assert_eq!(csv.sheets[0].headers, ["name", "score"]);
        assert_eq!(csv.sheets[0].rows.len(), 2);
    }

    #[test]
    fn parses_minimal_docx_and_sorts_comic_pages() {
        let dir = std::env::temp_dir().join(format!("aversum-docs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let docx_path = dir.join("sample.docx");
        {
            let file = File::create(&docx_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("word/document.xml", opts).unwrap();
            zip.write_all(br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Hello Word</w:t></w:r></w:p><w:p><w:r><w:t>Body text</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
            zip.finish().unwrap();
        }
        let doc = office::parse_docx(&docx_path).unwrap();
        assert_eq!(doc.title.as_deref(), Some("Hello Word"));
        assert_eq!(doc.blocks.len(), 2);

        let mut names = vec!["page10.png", "page2.png", "page1.png"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["page1.png", "page2.png", "page10.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn highlights_rust_code_and_rasterizes_svg() {
        let spans = highlight::highlight_code("fn main() { let x = 1; }", "rs", true);
        assert!(!spans.is_empty() && !spans[0].is_empty());
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="#3b82f6"/></svg>"##;
        let raster = svg_render::render_svg_bgra(svg, 1.0, None).unwrap();
        assert_eq!((raster.width, raster.height), (80, 40));
        assert_eq!(raster.bgra.len(), 80 * 40 * 4);
    }

    #[test]
    fn malformed_and_corrupt_inputs_fail_gracefully_without_panicking() {
        let dir = std::env::temp_dir().join(format!("aversum-docs-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let corrupt_zip = [0x50u8, 0x4b, 0x03, 0x04, 0x00, 0x00, 0xff];
        for name in ["bad.docx", "bad.epub", "bad.odt", "bad.pptx", "bad.odp", "bad.xlsx", "bad.cbz"] {
            let p = dir.join(name);
            std::fs::write(&p, corrupt_zip).unwrap();
            assert!(load_document(&p).is_err(), "{name} should return Err");
        }
        assert!(markdown::parse_notebook(b"{not-json").is_err());
        assert!(markdown::parse_notebook(b"").is_err());
        let weird_md = markdown::parse_markdown("```mermaid\n$$$\n\n|a|b\n|---\n![x](missing.png)\n$unclosed");
        assert!(!weird_md.blocks.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn large_spreadsheet_loads_cleanly_and_stays_bounded() {
        let mut csv = String::with_capacity(5000 * 64);
        let headers: Vec<String> = (0..20).map(|c| format!("col{c}")).collect();
        csv.push_str(&headers.join(","));
        csv.push('\n');
        for r in 0..5000 {
            let row: Vec<String> = (0..20).map(|c| format!("r{r}c{c}")).collect();
            csv.push_str(&row.join(","));
            csv.push('\n');
        }
        let sheet = office::parse_csv(csv.as_bytes(), "large");
        assert_eq!(sheet.sheets.len(), 1);
        assert_eq!(sheet.sheets[0].headers.len(), 20);
        assert!(sheet.truncated, "expected MAX_SHEET_ROWS truncation flag");
        assert_eq!(sheet.sheets[0].rows.len(), 4999);
        let hits = search_document(&LoadedDocument::Sheet(sheet), "r4998c19");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].row, Some(4998));
    }
}
