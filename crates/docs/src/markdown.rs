//! Full GFM + math + frontmatter + alerts + Mermaid Markdown parser and Jupyter `.ipynb` parser.

use std::collections::HashMap;

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use markdown::{Constructs, ParseOptions, mdast as md};

use crate::model::{AlertKind, Alignment, DocBlock, Inline, ListItem, OutlineItem, RichDocument, plain_inlines, slugify};

fn markdown_options() -> ParseOptions {
    ParseOptions {
        constructs: Constructs {
            gfm_autolink_literal: true,
            gfm_footnote_definition: true,
            gfm_label_start_footnote: true,
            gfm_strikethrough: true,
            gfm_table: true,
            gfm_task_list_item: true,
            frontmatter: true,
            math_flow: true,
            math_text: true,
            ..Constructs::default()
        },
        ..ParseOptions::default()
    }
}

/// Parses a Markdown document into our unified `RichDocument` AST with Mermaid blocks, LaTeX math,
/// YAML/TOML frontmatter, GitHub Alerts, task lists, tables, footnotes, and heading outline.
pub fn parse_markdown(source: &str) -> RichDocument {
    let cleaned = source.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let opts = markdown_options();
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| markdown::to_mdast(&cleaned, &opts)));
    let mut doc = RichDocument {
        source_text: Some(source.to_owned()),
        ..Default::default()
    };
    let ast = match parsed {
        Ok(Ok(node)) => node,
        _ => {
            doc.blocks.push(DocBlock::CodeBlock { lang: "markdown".into(), code: cleaned });
            return doc;
        }
    };
    if let md::Node::Root(root) = ast {
        let mut slug_counts: HashMap<String, usize> = HashMap::new();
        for child in root.children {
            match child {
                md::Node::Yaml(y) => doc.frontmatter.extend(parse_frontmatter(&y.value, ':')),
                md::Node::Toml(t) => doc.frontmatter.extend(parse_frontmatter(&t.value, '=')),
                other => {
                    if let Some(block) = convert_block(other, &mut slug_counts, &mut doc.outline, doc.blocks.len()) {
                        if doc.title.is_none()
                            && let DocBlock::Heading { level: 1, inlines, .. } = &block
                        {
                            doc.title = Some(plain_inlines(inlines));
                        }
                        doc.blocks.push(block);
                    }
                }
            }
        }
    }
    if doc.title.is_none() {
        doc.title = doc
            .frontmatter
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("title"))
            .map(|(_, v)| v.clone());
    }
    doc
}

fn parse_frontmatter(raw: &str, sep: char) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(sep) {
            let key = k.trim().to_owned();
            let val = v.trim().trim_matches(&['"', '\''][..]).to_owned();
            if !key.is_empty() {
                out.push((key, val));
            }
        }
    }
    out
}

fn unique_anchor(title: &str, counts: &mut HashMap<String, usize>) -> String {
    let base = slugify(title);
    let n = counts.entry(base.clone()).or_insert(0);
    let out = if *n == 0 { base } else { format!("{base}-{n}") };
    *n += 1;
    out
}

fn convert_block(
    node: md::Node,
    slugs: &mut HashMap<String, usize>,
    outline: &mut Vec<OutlineItem>,
    block_index: usize,
) -> Option<DocBlock> {
    match node {
        md::Node::Heading(h) => {
            let inlines = convert_inlines(h.children);
            let title = plain_inlines(&inlines);
            let anchor = unique_anchor(&title, slugs);
            let level = h.depth.clamp(1, 6);
            outline.push(OutlineItem { level, title, anchor: anchor.clone(), block_index });
            Some(DocBlock::Heading { level, anchor, inlines })
        }
        md::Node::Paragraph(p) => {
            // Standalone single image paragraph becomes a block image for crisp layout & lightbox.
            if p.children.len() == 1
                && let md::Node::Image(img) = &p.children[0]
            {
                return Some(DocBlock::Image {
                    alt: img.alt.clone(),
                    src: img.url.clone(),
                    title: img.title.clone().unwrap_or_default(),
                });
            }
            Some(DocBlock::Paragraph(convert_inlines(p.children)))
        }
        md::Node::Code(c) => {
            let lang = c.lang.unwrap_or_default().trim().to_owned();
            if lang.eq_ignore_ascii_case("mermaid") {
                Some(DocBlock::Mermaid { code: c.value })
            } else if matches!(lang.to_ascii_lowercase().as_str(), "math" | "latex" | "tex") {
                Some(DocBlock::MathBlock { tex: c.value })
            } else {
                Some(DocBlock::CodeBlock { lang, code: c.value })
            }
        }
        md::Node::Math(m) => Some(DocBlock::MathBlock { tex: m.value }),
        md::Node::Blockquote(bq) => {
            let mut inner: Vec<DocBlock> = bq
                .children
                .into_iter()
                .filter_map(|c| convert_block(c, slugs, &mut Vec::new(), block_index))
                .collect();
            if let Some(callout) = extract_github_alert(&mut inner) {
                Some(callout)
            } else {
                Some(DocBlock::BlockQuote(inner))
            }
        }
        md::Node::List(list) => {
            let items = list
                .children
                .into_iter()
                .filter_map(|c| match c {
                    md::Node::ListItem(item) => {
                        let blocks = item
                            .children
                            .into_iter()
                            .filter_map(|b| convert_block(b, slugs, &mut Vec::new(), block_index))
                            .collect();
                        Some(ListItem { checked: item.checked, blocks })
                    }
                    _ => None,
                })
                .collect();
            Some(DocBlock::List {
                ordered: list.ordered,
                start: list.start.unwrap_or(1) as u64,
                items,
            })
        }
        md::Node::Table(table) => {
            let alignments = table
                .align
                .into_iter()
                .map(|a| match a {
                    md::AlignKind::Center => Alignment::Center,
                    md::AlignKind::Right => Alignment::Right,
                    _ => Alignment::Left,
                })
                .collect();
            let mut rows_iter = table.children.into_iter().filter_map(|r| match r {
                md::Node::TableRow(row) => Some(
                    row.children
                        .into_iter()
                        .filter_map(|cell| match cell {
                            md::Node::TableCell(tc) => Some(convert_inlines(tc.children)),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            });
            let headers = rows_iter.next().unwrap_or_default();
            let rows = rows_iter.collect();
            Some(DocBlock::Table { headers, alignments, rows })
        }
        md::Node::ThematicBreak(_) => Some(DocBlock::Rule),
        md::Node::FootnoteDefinition(fd) => {
            let blocks = fd
                .children
                .into_iter()
                .filter_map(|b| convert_block(b, slugs, &mut Vec::new(), block_index))
                .collect();
            Some(DocBlock::Footnote { id: fd.identifier, blocks })
        }
        md::Node::Html(h) => {
            let text = h.value.trim();
            if text.is_empty() {
                None
            } else {
                Some(DocBlock::CodeBlock { lang: "html".into(), code: text.to_owned() })
            }
        }
        _ => None,
    }
}

/// Detects GitHub alert syntax (`[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`)
/// at the start of a blockquote's first paragraph.
fn extract_github_alert(blocks: &mut Vec<DocBlock>) -> Option<DocBlock> {
    let Some(DocBlock::Paragraph(inlines)) = blocks.first_mut() else { return None };
    let Some(Inline::Text(first)) = inlines.first().cloned() else { return None };
    let rest = first.trim_start().strip_prefix("[!")?;
    let (marker, after) = rest.split_once(']')?;
    let kind = AlertKind::from_marker(marker)?;
    let title = kind.default_title().to_owned();
    let after = after.trim_start_matches(&[' ', '\t', '\n'][..]);
    if after.is_empty() {
        inlines.remove(0);
        if matches!(inlines.first(), Some(Inline::Break)) {
            inlines.remove(0);
        }
        if inlines.is_empty() {
            blocks.remove(0);
        }
    } else if let Some(Inline::Text(t)) = inlines.first_mut() {
        *t = after.to_owned();
    }
    Some(DocBlock::Callout { kind, title, blocks: std::mem::take(blocks) })
}

fn convert_inlines(nodes: Vec<md::Node>) -> Vec<Inline> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            md::Node::Text(t) => out.push(Inline::Text(t.value)),
            md::Node::Strong(s) => out.push(Inline::Bold(convert_inlines(s.children))),
            md::Node::Emphasis(e) => out.push(Inline::Italic(convert_inlines(e.children))),
            md::Node::Delete(d) => out.push(Inline::Strike(convert_inlines(d.children))),
            md::Node::InlineCode(c) => out.push(Inline::Code(c.value)),
            md::Node::InlineMath(m) => out.push(Inline::Math(m.value)),
            md::Node::Link(l) => out.push(Inline::Link { text: convert_inlines(l.children), url: l.url }),
            md::Node::FootnoteReference(fr) => out.push(Inline::FootnoteRef(fr.identifier)),
            md::Node::Image(img) => out.push(Inline::Image { alt: img.alt, src: img.url }),
            md::Node::Break(_) => out.push(Inline::Break),
            md::Node::Html(h) => out.push(Inline::Text(h.value)),
            _ => {}
        }
    }
    out
}

/// Parses a Jupyter Notebook (`.ipynb`) JSON file into a `RichDocument`, preserving markdown cells,
/// syntax-highlighted code cells, text outputs, and embedded base64 PNG/JPEG/SVG outputs.
pub fn parse_notebook(bytes: &[u8]) -> Result<RichDocument> {
    let val: serde_json::Value = serde_json::from_slice(bytes).context("invalid Jupyter notebook JSON")?;
    let lang = val["metadata"]["kernelspec"]["language"]
        .as_str()
        .or_else(|| val["metadata"]["language_info"]["name"].as_str())
        .unwrap_or("python")
        .to_owned();
    let mut doc = RichDocument {
        source_text: String::from_utf8(bytes.to_vec()).ok(),
        ..Default::default()
    };
    let mut img_idx = 0usize;
    let join_source = |v: &serde_json::Value| -> String {
        match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Array(arr) => arr.iter().filter_map(|x| x.as_str()).collect(),
            _ => String::new(),
        }
    };
    if let Some(cells) = val["cells"].as_array() {
        for cell in cells {
            let cell_type = cell["cell_type"].as_str().unwrap_or("");
            let src = join_source(&cell["source"]);
            match cell_type {
                "markdown" => {
                    let sub = parse_markdown(&src);
                    if doc.title.is_none() {
                        doc.title = sub.title;
                    }
                    let base = doc.blocks.len();
                    for mut item in sub.outline {
                        item.block_index += base;
                        doc.outline.push(item);
                    }
                    doc.blocks.extend(sub.blocks);
                }
                "code" => {
                    if !src.trim().is_empty() {
                        doc.blocks.push(DocBlock::CodeBlock { lang: lang.clone(), code: src });
                    }
                    if let Some(outputs) = cell["outputs"].as_array() {
                        for out in outputs {
                            if let Some(text) = out.get("text") {
                                let t = join_source(text);
                                if !t.trim().is_empty() {
                                    doc.blocks.push(DocBlock::CodeBlock { lang: "text".into(), code: t });
                                }
                            }
                            if let Some(data) = out.get("data").and_then(|d| d.as_object()) {
                                if let Some(b64) = data.get("image/png") {
                                    let raw = join_source(b64).replace(['\n', '\r', ' '], "");
                                    if let Ok(decoded) = STANDARD.decode(&raw) {
                                        img_idx += 1;
                                        let key = format!("ipynb://output-{img_idx}.png");
                                        doc.assets.insert(key.clone(), decoded);
                                        doc.blocks.push(DocBlock::Image { alt: format!("Output {img_idx}"), src: key, title: String::new() });
                                    }
                                } else if let Some(b64) = data.get("image/jpeg") {
                                    let raw = join_source(b64).replace(['\n', '\r', ' '], "");
                                    if let Ok(decoded) = STANDARD.decode(&raw) {
                                        img_idx += 1;
                                        let key = format!("ipynb://output-{img_idx}.jpg");
                                        doc.assets.insert(key.clone(), decoded);
                                        doc.blocks.push(DocBlock::Image { alt: format!("Output {img_idx}"), src: key, title: String::new() });
                                    }
                                } else if let Some(svg) = data.get("image/svg+xml") {
                                    let raw = join_source(svg);
                                    img_idx += 1;
                                    let key = format!("ipynb://output-{img_idx}.svg");
                                    doc.assets.insert(key.clone(), raw.into_bytes());
                                    doc.blocks.push(DocBlock::Image { alt: format!("Output {img_idx}"), src: key, title: String::new() });
                                } else if let Some(plain) = data.get("text/plain") {
                                    let t = join_source(plain);
                                    if !t.trim().is_empty() {
                                        doc.blocks.push(DocBlock::CodeBlock { lang: "text".into(), code: t });
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {
                    if !src.trim().is_empty() {
                        doc.blocks.push(DocBlock::CodeBlock { lang: "text".into(), code: src });
                    }
                }
            }
        }
    }
    Ok(doc)
}
