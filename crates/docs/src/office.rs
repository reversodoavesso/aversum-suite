//! Pure-Rust parsers for DOCX, EPUB, ODT, PPTX, ODP, XLSX/ODS spreadsheets, CSV/TSV, RTF, HTML, CBZ comics, and code files.

use std::{
    collections::HashMap,
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow};
use calamine::{Data, Reader, open_workbook_auto};
use roxmltree::{Document as XmlDoc, Node};
use zip::ZipArchive;

use crate::model::{
    Alignment, ComicBook, DocBlock, Inline, ListItem, OutlineItem, RichDocument, Sheet, Slide, SlideDeck, Spreadsheet, natural_cmp, plain_inlines, slugify,
};

const MAX_SHEET_ROWS: usize = 5000;
const MAX_ASSET_BYTES: usize = 16 << 20;

fn read_zip_string(zip: &mut ZipArchive<File>, name: &str) -> Option<String> {
    let mut entry = zip.by_name(name).ok()?;
    let mut out = String::new();
    entry.read_to_string(&mut out).ok()?;
    Some(out)
}

fn read_zip_bytes(zip: &mut ZipArchive<File>, name: &str) -> Option<Vec<u8>> {
    let entry = zip.by_name(name).ok()?;
    if entry.size() as usize > MAX_ASSET_BYTES {
        return None;
    }
    let mut out = Vec::new();
    entry.take(MAX_ASSET_BYTES as u64).read_to_end(&mut out).ok()?;
    Some(out)
}

fn resolve_zip_path(base_file: &str, rel: &str) -> String {
    let clean = rel.split('#').next().unwrap_or(rel).replace('\\', "/");
    if let Some(abs) = clean.strip_prefix('/') {
        return abs.to_owned();
    }
    let mut parts: Vec<&str> = base_file.rsplit_once('/').map_or("", |(d, _)| d).split('/').filter(|s| !s.is_empty()).collect();
    for seg in clean.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn push_heading(doc: &mut RichDocument, slugs: &mut HashMap<String, usize>, level: u8, inlines: Vec<Inline>) {
    let title = plain_inlines(&inlines);
    if title.trim().is_empty() {
        return;
    }
    let base = slugify(&title);
    let n = slugs.entry(base.clone()).or_insert(0);
    let anchor = if *n == 0 { base } else { format!("{base}-{n}") };
    *n += 1;
    let level = level.clamp(1, 6);
    if doc.title.is_none() && level == 1 {
        doc.title = Some(title.clone());
    }
    let block_index = doc.blocks.len();
    doc.outline.push(OutlineItem { level, title, anchor: anchor.clone(), block_index });
    doc.blocks.push(DocBlock::Heading { level, anchor, inlines });
}

fn attr_local<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

// ---------------------------------------------------------------------------
// DOCX
// ---------------------------------------------------------------------------

pub fn parse_docx(path: &Path) -> Result<RichDocument> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip = ZipArchive::new(file).context("invalid DOCX zip archive")?;

    let mut rels: HashMap<String, String> = HashMap::new();
    if let Some(rels_xml) = read_zip_string(&mut zip, "word/_rels/document.xml.rels")
        && let Ok(xml) = XmlDoc::parse(&rels_xml)
    {
        for node in xml.descendants().filter(|n| n.tag_name().name() == "Relationship") {
            if let (Some(id), Some(target)) = (attr_local(node, "Id"), attr_local(node, "Target")) {
                rels.insert(id.to_owned(), target.to_owned());
            }
        }
    }

    let doc_xml = read_zip_string(&mut zip, "word/document.xml").ok_or_else(|| anyhow!("missing word/document.xml"))?;
    let xml = XmlDoc::parse(&doc_xml).context("invalid word/document.xml")?;

    let mut doc = RichDocument::default();
    let mut slugs: HashMap<String, usize> = HashMap::new();
    let mut pending_list: Vec<ListItem> = Vec::new();
    let mut pending_ordered = false;

    let flush_list = |doc: &mut RichDocument, items: &mut Vec<ListItem>, ordered: bool| {
        if !items.is_empty() {
            doc.blocks.push(DocBlock::List { ordered, start: 1, items: std::mem::take(items) });
        }
    };

    let body = xml.descendants().find(|n| n.tag_name().name() == "body").unwrap_or(xml.root_element());
    for child in body.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "p" => {
                let (style, is_list, ordered) = docx_paragraph_props(child);
                let (inlines, images) = docx_inlines(child, &rels, &mut zip, &mut doc.assets);
                if is_list {
                    if !pending_list.is_empty() && pending_ordered != ordered {
                        flush_list(&mut doc, &mut pending_list, pending_ordered);
                    }
                    pending_ordered = ordered;
                    let mut blocks = Vec::new();
                    if !inlines.is_empty() {
                        blocks.push(DocBlock::Paragraph(inlines));
                    }
                    for src in images {
                        blocks.push(DocBlock::Image { alt: String::new(), src, title: String::new() });
                    }
                    if !blocks.is_empty() {
                        pending_list.push(ListItem { checked: None, blocks });
                    }
                } else {
                    flush_list(&mut doc, &mut pending_list, pending_ordered);
                    if let Some(level) = docx_heading_level(style.as_deref()) {
                        push_heading(&mut doc, &mut slugs, level, inlines);
                    } else if !inlines.is_empty() {
                        doc.blocks.push(DocBlock::Paragraph(inlines));
                    }
                    for src in images {
                        doc.blocks.push(DocBlock::Image { alt: String::new(), src, title: String::new() });
                    }
                }
            }
            "tbl" => {
                flush_list(&mut doc, &mut pending_list, pending_ordered);
                if let Some(tbl) = docx_table(child, &rels, &mut zip, &mut doc.assets) {
                    doc.blocks.push(tbl);
                }
            }
            _ => {}
        }
    }
    flush_list(&mut doc, &mut pending_list, pending_ordered);

    // Optional footnotes
    if let Some(fn_xml) = read_zip_string(&mut zip, "word/footnotes.xml")
        && let Ok(xml) = XmlDoc::parse(&fn_xml)
    {
        for note in xml.descendants().filter(|n| n.tag_name().name() == "footnote") {
            let id = attr_local(note, "id").unwrap_or("");
            if matches!(id, "-1" | "0" | "") {
                continue;
            }
            let mut text = String::new();
            for t in note.descendants().filter(|n| n.tag_name().name() == "t") {
                if let Some(s) = t.text() {
                    text.push_str(s);
                }
            }
            if !text.trim().is_empty() {
                doc.blocks.push(DocBlock::Footnote { id: id.to_owned(), blocks: vec![DocBlock::Paragraph(vec![Inline::Text(text.trim().to_owned())])] });
            }
        }
    }
    Ok(doc)
}

fn docx_paragraph_props(p: Node<'_, '_>) -> (Option<String>, bool, bool) {
    let mut style = None;
    let mut is_list = false;
    let mut ordered = false;
    if let Some(ppr) = p.children().find(|n| n.tag_name().name() == "pPr") {
        if let Some(st) = ppr.children().find(|n| n.tag_name().name() == "pStyle") {
            style = attr_local(st, "val").map(str::to_owned);
        }
        if let Some(num) = ppr.children().find(|n| n.tag_name().name() == "numPr") {
            is_list = true;
            if let Some(nid) = num.children().find(|n| n.tag_name().name() == "numId") {
                ordered = attr_local(nid, "val").is_some_and(|v| v != "1" && v != "0");
            }
        }
    }
    (style, is_list, ordered)
}

fn docx_heading_level(style: Option<&str>) -> Option<u8> {
    let s = style?.to_ascii_lowercase();
    if s == "title" || s == "titulo" || s == "título" {
        return Some(1);
    }
    if s == "subtitle" || s == "subtitulo" || s == "subtítulo" {
        return Some(2);
    }
    for prefix in ["heading", "ttulo", "titulo", "título"] {
        if let Some(num) = s.strip_prefix(prefix)
            && let Ok(n) = num.trim().parse::<u8>()
        {
            return Some(n.clamp(1, 6));
        }
    }
    None
}

fn docx_inlines(
    node: Node<'_, '_>,
    rels: &HashMap<String, String>,
    zip: &mut ZipArchive<File>,
    assets: &mut HashMap<String, Vec<u8>>,
) -> (Vec<Inline>, Vec<String>) {
    let mut out = Vec::new();
    let mut images = Vec::new();
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "r" => {
                let rpr = child.children().find(|n| n.tag_name().name() == "rPr");
                let bold = rpr.is_some_and(|r| r.children().any(|c| c.tag_name().name() == "b"));
                let italic = rpr.is_some_and(|r| r.children().any(|c| c.tag_name().name() == "i"));
                let strike = rpr.is_some_and(|r| r.children().any(|c| c.tag_name().name() == "strike"));
                let mut text = String::new();
                for rc in child.children().filter(Node::is_element) {
                    match rc.tag_name().name() {
                        "t" => {
                            if let Some(t) = rc.text() {
                                text.push_str(t);
                            }
                        }
                        "tab" => text.push('\t'),
                        "br" => out.push(Inline::Break),
                        "drawing" | "pict" => {
                            for blip in rc.descendants().filter(|n| matches!(n.tag_name().name(), "blip" | "imagedata")) {
                                if let Some(rid) = attr_local(blip, "embed").or_else(|| attr_local(blip, "id"))
                                    && let Some(target) = rels.get(rid)
                                {
                                    let zip_path = resolve_zip_path("word/document.xml", target);
                                    let key = format!("docx://{zip_path}");
                                    if !assets.contains_key(&key)
                                        && let Some(bytes) = read_zip_bytes(zip, &zip_path)
                                    {
                                        assets.insert(key.clone(), bytes);
                                    }
                                    if assets.contains_key(&key) {
                                        images.push(key);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if !text.is_empty() {
                    let mut inline = Inline::Text(text);
                    if strike {
                        inline = Inline::Strike(vec![inline]);
                    }
                    if italic {
                        inline = Inline::Italic(vec![inline]);
                    }
                    if bold {
                        inline = Inline::Bold(vec![inline]);
                    }
                    out.push(inline);
                }
            }
            "hyperlink" => {
                let (inner, sub_imgs) = docx_inlines(child, rels, zip, assets);
                images.extend(sub_imgs);
                if let Some(url) = attr_local(child, "id").and_then(|id| rels.get(id)) {
                    out.push(Inline::Link { text: inner, url: url.clone() });
                } else {
                    out.extend(inner);
                }
            }
            _ => {}
        }
    }
    (out, images)
}

fn docx_table(
    tbl: Node<'_, '_>,
    rels: &HashMap<String, String>,
    zip: &mut ZipArchive<File>,
    assets: &mut HashMap<String, Vec<u8>>,
) -> Option<DocBlock> {
    let mut rows = Vec::new();
    for tr in tbl.children().filter(|n| n.tag_name().name() == "tr") {
        let mut cells = Vec::new();
        for tc in tr.children().filter(|n| n.tag_name().name() == "tc") {
            let mut cell_inlines = Vec::new();
            for p in tc.children().filter(|n| n.tag_name().name() == "p") {
                if !cell_inlines.is_empty() {
                    cell_inlines.push(Inline::Break);
                }
                let (ins, _) = docx_inlines(p, rels, zip, assets);
                cell_inlines.extend(ins);
            }
            cells.push(cell_inlines);
        }
        if !cells.is_empty() {
            rows.push(cells);
        }
    }
    if rows.is_empty() {
        return None;
    }
    let headers = rows.remove(0);
    let alignments = vec![Alignment::Left; headers.len()];
    Some(DocBlock::Table { headers, alignments, rows })
}

// ---------------------------------------------------------------------------
// EPUB
// ---------------------------------------------------------------------------

pub fn parse_epub(path: &Path) -> Result<RichDocument> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip = ZipArchive::new(file).context("invalid EPUB archive")?;

    let container = read_zip_string(&mut zip, "META-INF/container.xml").ok_or_else(|| anyhow!("missing META-INF/container.xml"))?;
    let cxml = XmlDoc::parse(&container).context("invalid container.xml")?;
    let opf_path = cxml
        .descendants()
        .find(|n| n.tag_name().name() == "rootfile")
        .and_then(|n| attr_local(n, "full-path"))
        .ok_or_else(|| anyhow!("missing OPF rootfile path"))?
        .to_owned();

    let opf_text = read_zip_string(&mut zip, &opf_path).ok_or_else(|| anyhow!("missing OPF {opf_path}"))?;
    let opf = XmlDoc::parse(&opf_text).context("invalid OPF xml")?;

    let mut doc = RichDocument::default();
    let mut slugs: HashMap<String, usize> = HashMap::new();
    doc.title = opf.descendants().find(|n| n.tag_name().name() == "title").and_then(|n| n.text()).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());

    let mut manifest: HashMap<String, (String, String)> = HashMap::new();
    for item in opf.descendants().filter(|n| n.tag_name().name() == "item") {
        if let (Some(id), Some(href)) = (attr_local(item, "id"), attr_local(item, "href")) {
            let media = attr_local(item, "media-type").unwrap_or("").to_owned();
            manifest.insert(id.to_owned(), (resolve_zip_path(&opf_path, href), media));
        }
    }

    let spine_ids: Vec<String> = opf
        .descendants()
        .filter(|n| n.tag_name().name() == "itemref")
        .filter_map(|n| attr_local(n, "idref").map(str::to_owned))
        .collect();

    for (idx, idref) in spine_ids.iter().enumerate() {
        let Some((chapter_path, _)) = manifest.get(idref) else { continue };
        let Some(xhtml) = read_zip_string(&mut zip, chapter_path) else { continue };
        let ch_doc = parse_html_with_assets(&xhtml, Some((chapter_path.as_str(), &mut zip)));
        let ch_title = ch_doc.title.clone().unwrap_or_else(|| format!("Capítulo {}", idx + 1));
        if idx > 0 {
            doc.blocks.push(DocBlock::Rule);
        }
        let anchor = format!("chapter-{}", idx + 1);
        let block_index = doc.blocks.len();
        doc.outline.push(OutlineItem { level: 1, title: ch_title.clone(), anchor: anchor.clone(), block_index });
        if ch_doc.blocks.iter().all(|b| !matches!(b, DocBlock::Heading { .. })) {
            doc.blocks.push(DocBlock::Heading { level: 1, anchor, inlines: vec![Inline::Text(ch_title)] });
        }
        let base = doc.blocks.len();
        for mut item in ch_doc.outline {
            item.block_index += base;
            item.level = (item.level + 1).min(6);
            doc.outline.push(item);
        }
        doc.assets.extend(ch_doc.assets);
        doc.blocks.extend(ch_doc.blocks);
        let _ = &mut slugs;
    }
    Ok(doc)
}

// ---------------------------------------------------------------------------
// ODT
// ---------------------------------------------------------------------------

pub fn parse_odt(path: &Path) -> Result<RichDocument> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip = ZipArchive::new(file).context("invalid ODT archive")?;
    let content = read_zip_string(&mut zip, "content.xml").ok_or_else(|| anyhow!("missing content.xml"))?;
    let xml = XmlDoc::parse(&content).context("invalid ODT content.xml")?;
    let mut doc = RichDocument::default();
    let mut slugs: HashMap<String, usize> = HashMap::new();
    if let Some(body) = xml.descendants().find(|n| n.tag_name().name() == "text") {
        odt_walk(body, &mut doc, &mut slugs, &mut zip);
    }
    Ok(doc)
}

fn odt_walk(node: Node<'_, '_>, doc: &mut RichDocument, slugs: &mut HashMap<String, usize>, zip: &mut ZipArchive<File>) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "h" => {
                let level = attr_local(child, "outline-level").and_then(|v| v.parse::<u8>().ok()).unwrap_or(1);
                let inlines = odt_inlines(child);
                push_heading(doc, slugs, level, inlines);
            }
            "p" => {
                let inlines = odt_inlines(child);
                if !inlines.is_empty() {
                    doc.blocks.push(DocBlock::Paragraph(inlines));
                }
                for img in child.descendants().filter(|n| n.tag_name().name() == "image") {
                    if let Some(href) = attr_local(img, "href") {
                        let key = format!("odt://{href}");
                        if !doc.assets.contains_key(&key)
                            && let Some(bytes) = read_zip_bytes(zip, href)
                        {
                            doc.assets.insert(key.clone(), bytes);
                        }
                        if doc.assets.contains_key(&key) {
                            doc.blocks.push(DocBlock::Image { alt: String::new(), src: key, title: String::new() });
                        }
                    }
                }
            }
            "list" => {
                let mut items = Vec::new();
                for li in child.children().filter(|n| n.tag_name().name() == "list-item") {
                    let mut text = Vec::new();
                    for p in li.children().filter(|n| n.tag_name().name() == "p") {
                        if !text.is_empty() {
                            text.push(Inline::Break);
                        }
                        text.extend(odt_inlines(p));
                    }
                    if !text.is_empty() {
                        items.push(ListItem { checked: None, blocks: vec![DocBlock::Paragraph(text)] });
                    }
                }
                if !items.is_empty() {
                    doc.blocks.push(DocBlock::List { ordered: false, start: 1, items });
                }
            }
            "table" => {
                let mut rows = Vec::new();
                for tr in child.children().filter(|n| n.tag_name().name() == "table-row") {
                    let cells: Vec<Vec<Inline>> = tr
                        .children()
                        .filter(|n| n.tag_name().name() == "table-cell")
                        .map(|tc| {
                            let mut text = String::new();
                            for t in tc.descendants().filter(|n| n.is_text()) {
                                if let Some(s) = t.text() {
                                    text.push_str(s);
                                }
                            }
                            vec![Inline::Text(text.trim().to_owned())]
                        })
                        .collect();
                    if !cells.is_empty() {
                        rows.push(cells);
                    }
                }
                if !rows.is_empty() {
                    let headers = rows.remove(0);
                    let alignments = vec![Alignment::Left; headers.len()];
                    doc.blocks.push(DocBlock::Table { headers, alignments, rows });
                }
            }
            _ => odt_walk(child, doc, slugs, zip),
        }
    }
}

fn odt_inlines(node: Node<'_, '_>) -> Vec<Inline> {
    let mut out = Vec::new();
    for child in node.children() {
        if child.is_text() {
            if let Some(t) = child.text() {
                out.push(Inline::Text(t.to_owned()));
            }
        } else if child.is_element() {
            match child.tag_name().name() {
                "s" => out.push(Inline::Text(" ".into())),
                "tab" => out.push(Inline::Text("\t".into())),
                "line-break" => out.push(Inline::Break),
                "a" => {
                    let inner = odt_inlines(child);
                    if let Some(href) = attr_local(child, "href") {
                        out.push(Inline::Link { text: inner, url: href.to_owned() });
                    } else {
                        out.extend(inner);
                    }
                }
                _ => out.extend(odt_inlines(child)),
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// PPTX / ODP Slides
// ---------------------------------------------------------------------------

pub fn parse_pptx(path: &Path) -> Result<SlideDeck> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip = ZipArchive::new(file).context("invalid PPTX archive")?;
    let mut slide_paths: Vec<String> = (0..zip.len())
        .filter_map(|i| {
            let name = zip.by_index(i).ok()?.name().ok()?.into_owned();
            (name.starts_with("ppt/slides/slide") && name.ends_with(".xml")).then_some(name)
        })
        .collect();
    slide_paths.sort_by(|a, b| natural_cmp(a, b));

    let mut deck = SlideDeck { title: path.file_stem().map(|s| s.to_string_lossy().into_owned()), ..Default::default() };
    for (idx, spath) in slide_paths.into_iter().enumerate() {
        let Some(xml_text) = read_zip_string(&mut zip, &spath) else { continue };
        let Ok(xml) = XmlDoc::parse(&xml_text) else { continue };
        let mut slide = Slide { number: idx + 1, title: format!("Slide {}", idx + 1), ..Default::default() };
        let mut first_line = true;
        for p in xml.descendants().filter(|n| n.tag_name().name() == "p") {
            let mut text = String::new();
            for t in p.descendants().filter(|n| n.tag_name().name() == "t") {
                if let Some(s) = t.text() {
                    text.push_str(s);
                }
            }
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            if first_line {
                slide.title = text.to_owned();
                first_line = false;
            } else {
                slide.blocks.push(DocBlock::Paragraph(vec![Inline::Text(text.to_owned())]));
            }
        }
        // Slide images via relationships
        let rel_path = spath.replace("ppt/slides/", "ppt/slides/_rels/") + ".rels";
        if let Some(rels_xml) = read_zip_string(&mut zip, &rel_path)
            && let Ok(rxml) = XmlDoc::parse(&rels_xml)
        {
            for r in rxml.descendants().filter(|n| n.tag_name().name() == "Relationship") {
                let kind = attr_local(r, "Type").unwrap_or("");
                if kind.ends_with("/image")
                    && let Some(target) = attr_local(r, "Target")
                {
                    let img_path = resolve_zip_path(&spath, target);
                    let key = format!("pptx://{img_path}");
                    if !deck.assets.contains_key(&key)
                        && let Some(bytes) = read_zip_bytes(&mut zip, &img_path)
                    {
                        deck.assets.insert(key.clone(), bytes);
                    }
                    if deck.assets.contains_key(&key) {
                        slide.images.push(key);
                    }
                } else if kind.ends_with("/notesSlide")
                    && let Some(target) = attr_local(r, "Target")
                {
                    let note_path = resolve_zip_path(&spath, target);
                    if let Some(nxml_text) = read_zip_string(&mut zip, &note_path)
                        && let Ok(nxml) = XmlDoc::parse(&nxml_text)
                    {
                        let notes: Vec<String> = nxml
                            .descendants()
                            .filter(|n| n.tag_name().name() == "t")
                            .filter_map(|n| n.text().map(str::trim))
                            .filter(|s| !s.is_empty() && s.parse::<u32>().is_err())
                            .map(str::to_owned)
                            .collect();
                        slide.notes = notes.join(" ");
                    }
                }
            }
        }
        deck.slides.push(slide);
    }
    Ok(deck)
}

pub fn parse_odp(path: &Path) -> Result<SlideDeck> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip = ZipArchive::new(file).context("invalid ODP archive")?;
    let content = read_zip_string(&mut zip, "content.xml").ok_or_else(|| anyhow!("missing content.xml"))?;
    let xml = XmlDoc::parse(&content).context("invalid ODP content.xml")?;
    let mut deck = SlideDeck { title: path.file_stem().map(|s| s.to_string_lossy().into_owned()), ..Default::default() };
    for (idx, page) in xml.descendants().filter(|n| n.tag_name().name() == "page").enumerate() {
        let mut slide = Slide {
            number: idx + 1,
            title: attr_local(page, "name").map(str::to_owned).unwrap_or_else(|| format!("Slide {}", idx + 1)),
            ..Default::default()
        };
        for p in page.descendants().filter(|n| n.tag_name().name() == "p") {
            let text: String = p.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect();
            let text = text.trim();
            if !text.is_empty() {
                slide.blocks.push(DocBlock::Paragraph(vec![Inline::Text(text.to_owned())]));
            }
        }
        for img in page.descendants().filter(|n| n.tag_name().name() == "image") {
            if let Some(href) = attr_local(img, "href") {
                let key = format!("odp://{href}");
                if !deck.assets.contains_key(&key)
                    && let Some(bytes) = read_zip_bytes(&mut zip, href)
                {
                    deck.assets.insert(key.clone(), bytes);
                }
                if deck.assets.contains_key(&key) {
                    slide.images.push(key);
                }
            }
        }
        deck.slides.push(slide);
    }
    Ok(deck)
}

// ---------------------------------------------------------------------------
// Spreadsheets (XLSX / XLS / ODS) & CSV / TSV
// ---------------------------------------------------------------------------

pub fn parse_spreadsheet(path: &Path) -> Result<Spreadsheet> {
    let mut wb = open_workbook_auto(path).with_context(|| format!("open spreadsheet {}", path.display()))?;
    let names: Vec<String> = wb.sheet_names().to_vec();
    let mut truncated = false;
    let mut sheets = Vec::with_capacity(names.len());
    for name in names {
        let Ok(range) = wb.worksheet_range(&name) else { continue };
        let mut rows: Vec<Vec<String>> = Vec::new();
        for (idx, row) in range.rows().enumerate() {
            if idx >= MAX_SHEET_ROWS {
                truncated = true;
                break;
            }
            rows.push(row.iter().map(format_cell).collect());
        }
        let headers = if !rows.is_empty() { rows.remove(0) } else { Vec::new() };
        sheets.push(Sheet { name, headers, rows });
    }
    Ok(Spreadsheet {
        title: path.file_stem().map(|s| s.to_string_lossy().into_owned()),
        sheets,
        truncated,
    })
}

fn format_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Float(f) => {
            if f.fract() == 0. && f.abs() < 1e15 {
                format!("{:.0}", f)
            } else {
                format!("{f}")
            }
        }
        Data::Int(i) => i.to_string(),
        Data::Bool(b) => if *b { "true" } else { "false" }.into(),
        Data::DateTime(dt) => format!("{dt}"),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("{e:?}"),
    }
}

pub fn parse_csv(bytes: &[u8], name: &str) -> Spreadsheet {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().next().unwrap_or("");
    let sep = [',', ';', '\t', '|']
        .into_iter()
        .max_by_key(|&ch| first.matches(ch).count())
        .filter(|&ch| first.contains(ch))
        .unwrap_or(',');
    let mut rows = parse_delimited(text, sep);
    let truncated = rows.len() > MAX_SHEET_ROWS;
    if truncated {
        rows.truncate(MAX_SHEET_ROWS);
    }
    let headers = if !rows.is_empty() { rows.remove(0) } else { Vec::new() };
    Spreadsheet {
        title: Some(name.to_owned()),
        sheets: vec![Sheet { name: name.to_owned(), headers, rows }],
        truncated,
    }
}

fn parse_delimited(text: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            }
            '"' if cell.is_empty() => in_quotes = true,
            c if c == sep && !in_quotes => {
                row.push(std::mem::take(&mut cell));
            }
            '\r' if !in_quotes => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut cell));
                if !row.iter().all(|s| s.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            '\n' if !in_quotes => {
                row.push(std::mem::take(&mut cell));
                if !row.iter().all(|s| s.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            other => cell.push(other),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

// ---------------------------------------------------------------------------
// RTF & HTML
// ---------------------------------------------------------------------------

pub fn parse_rtf(bytes: &[u8]) -> RichDocument {
    let text = String::from_utf8_lossy(bytes);
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    let mut depth = 0usize;
    let mut skip_depth: Option<usize> = None;
    while let Some(ch) = chars.next() {
        match ch {
            '{' => depth += 1,
            '}' => {
                if skip_depth == Some(depth) {
                    skip_depth = None;
                }
                depth = depth.saturating_sub(1);
            }
            '\\' => {
                let Some(next) = chars.next() else { break };
                match next {
                    '\\' | '{' | '}' => {
                        if skip_depth.is_none() {
                            plain.push(next);
                        }
                    }
                    '\'' => {
                        let h1 = chars.next().unwrap_or('0');
                        let h2 = chars.next().unwrap_or('0');
                        if skip_depth.is_none()
                            && let Ok(byte) = u8::from_str_radix(&format!("{h1}{h2}"), 16)
                        {
                            plain.push(byte as char);
                        }
                    }
                    '*' => {
                        if skip_depth.is_none() {
                            skip_depth = Some(depth);
                        }
                    }
                    c if c.is_ascii_alphabetic() => {
                        let mut word = String::from(c);
                        while let Some(&nc) = chars.peek() {
                            if nc.is_ascii_alphabetic() {
                                word.push(chars.next().unwrap());
                            } else {
                                break;
                            }
                        }
                        let mut num = String::new();
                        if chars.peek() == Some(&'-') {
                            num.push(chars.next().unwrap());
                        }
                        while let Some(&nc) = chars.peek() {
                            if nc.is_ascii_digit() {
                                num.push(chars.next().unwrap());
                            } else {
                                break;
                            }
                        }
                        if chars.peek() == Some(&' ') {
                            chars.next();
                        }
                        if matches!(word.as_str(), "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "header" | "footer") {
                            skip_depth = Some(depth);
                        } else if skip_depth.is_none() {
                            match word.as_str() {
                                "par" | "line" => plain.push('\n'),
                                "tab" => plain.push('\t'),
                                "u" => {
                                    if let Ok(code) = num.parse::<i32>()
                                        && let Some(uc) = char::from_u32((code as i64 & 0xffff) as u32)
                                    {
                                        plain.push(uc);
                                    }
                                    if chars.peek() == Some(&'?') {
                                        chars.next();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            '\r' | '\n' => {}
            other => {
                if skip_depth.is_none() {
                    plain.push(other);
                }
            }
        }
    }
    let mut doc = RichDocument::default();
    for para in plain.split('\n').map(str::trim).filter(|p| !p.is_empty()) {
        doc.blocks.push(DocBlock::Paragraph(vec![Inline::Text(para.to_owned())]));
    }
    doc
}

pub fn parse_html(bytes: &[u8]) -> RichDocument {
    let raw = String::from_utf8_lossy(bytes).into_owned();
    let mut doc = parse_html_with_assets(&raw, None);
    doc.source_text = Some(raw);
    doc
}

fn parse_html_with_assets(raw: &str, mut epub_ctx: Option<(&str, &mut ZipArchive<File>)>) -> RichDocument {
    let mut doc = RichDocument::default();
    let mut slugs: HashMap<String, usize> = HashMap::new();
    // Try strict XML first (works for XHTML / EPUB chapters).
    if let Ok(xml) = XmlDoc::parse(raw) {
        doc.title = xml.descendants().find(|n| n.tag_name().name().eq_ignore_ascii_case("title")).and_then(|n| n.text()).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let body = xml.descendants().find(|n| n.tag_name().name().eq_ignore_ascii_case("body")).unwrap_or(xml.root_element());
        html_xml_walk(body, &mut doc, &mut slugs, &mut epub_ctx);
        return doc;
    }
    // Lightweight tolerant HTML tag stripper for real-world HTML5 pages.
    let mut out = String::new();
    let mut skip = false;
    let mut i = 0;
    let lower = raw.to_ascii_lowercase();
    while i < raw.len() {
        if let Some(rel) = raw[i..].find('<') {
            if !skip {
                out.push_str(&raw[i..i + rel]);
            }
            let tag_start = i + rel + 1;
            let Some(rel_end) = raw[tag_start..].find('>') else { break };
            let tag_raw = raw[tag_start..tag_start + rel_end].trim();
            let tag_lower = lower[tag_start..tag_start + rel_end].trim().to_owned();
            let tag_name = tag_lower.trim_start_matches('/').split_whitespace().next().unwrap_or("");
            if tag_lower.starts_with("script") || tag_lower.starts_with("style") {
                skip = true;
            } else if tag_lower.starts_with("/script") || tag_lower.starts_with("/style") {
                skip = false;
            } else if tag_name == "title" {
                if !tag_lower.starts_with('/')
                    && let Some(end_t) = lower[tag_start + rel_end + 1..].find("</title")
                {
                    let t = raw[tag_start + rel_end + 1..tag_start + rel_end + 1 + end_t].trim();
                    if !t.is_empty() && doc.title.is_none() {
                        doc.title = Some(unescape_html(t));
                    }
                }
            } else if matches!(tag_name, "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "blockquote") {
                out.push('\n');
                if !tag_lower.starts_with('/')
                    && let Some(lvl) = tag_name.strip_prefix('h').and_then(|n| n.parse::<u8>().ok())
                {
                    out.push_str(&"#".repeat(lvl as usize));
                    out.push(' ');
                }
            }
            let _ = tag_raw;
            i = tag_start + rel_end + 1;
        } else {
            if !skip {
                out.push_str(&raw[i..]);
            }
            break;
        }
    }
    let decoded = unescape_html(&out);
    for line in decoded.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let hashes = line.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
            push_heading(&mut doc, &mut slugs, hashes as u8, vec![Inline::Text(line[hashes + 1..].trim().to_owned())]);
        } else {
            doc.blocks.push(DocBlock::Paragraph(vec![Inline::Text(line.to_owned())]));
        }
    }
    doc
}

fn html_xml_walk(
    node: Node<'_, '_>,
    doc: &mut RichDocument,
    slugs: &mut HashMap<String, usize>,
    epub_ctx: &mut Option<(&str, &mut ZipArchive<File>)>,
) {
    for child in node.children().filter(Node::is_element) {
        let tag = child.tag_name().name().to_ascii_lowercase();
        match tag.as_str() {
            "script" | "style" | "head" => {}
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag[1..].parse::<u8>().unwrap_or(1);
                let inlines = html_xml_inlines(child, doc, epub_ctx);
                push_heading(doc, slugs, level, inlines);
            }
            "p" => {
                let inlines = html_xml_inlines(child, doc, epub_ctx);
                if !inlines.is_empty() {
                    doc.blocks.push(DocBlock::Paragraph(inlines));
                }
            }
            "pre" => {
                let code: String = child.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect();
                if !code.trim().is_empty() {
                    doc.blocks.push(DocBlock::CodeBlock { lang: String::new(), code });
                }
            }
            "ul" | "ol" => {
                let ordered = tag == "ol";
                let items = child
                    .children()
                    .filter(|n| n.tag_name().name().eq_ignore_ascii_case("li"))
                    .map(|li| ListItem { checked: None, blocks: vec![DocBlock::Paragraph(html_xml_inlines(li, doc, epub_ctx))] })
                    .collect();
                doc.blocks.push(DocBlock::List { ordered, start: 1, items });
            }
            "img" | "image" => {
                if let Some(src) = attr_local(child, "src").or_else(|| attr_local(child, "href")) {
                    let alt = attr_local(child, "alt").unwrap_or("").to_owned();
                    let resolved = if let Some((base, zip)) = epub_ctx.as_mut() {
                        let path = resolve_zip_path(base, src);
                        let key = format!("epub://{path}");
                        if !doc.assets.contains_key(&key)
                            && let Some(bytes) = read_zip_bytes(zip, &path)
                        {
                            doc.assets.insert(key.clone(), bytes);
                        }
                        if doc.assets.contains_key(&key) { key } else { src.to_owned() }
                    } else {
                        src.to_owned()
                    };
                    doc.blocks.push(DocBlock::Image { alt, src: resolved, title: String::new() });
                }
            }
            "hr" => doc.blocks.push(DocBlock::Rule),
            _ => html_xml_walk(child, doc, slugs, epub_ctx),
        }
    }
}

fn html_xml_inlines(
    node: Node<'_, '_>,
    doc: &mut RichDocument,
    epub_ctx: &mut Option<(&str, &mut ZipArchive<File>)>,
) -> Vec<Inline> {
    let mut out = Vec::new();
    for child in node.children() {
        if child.is_text() {
            if let Some(t) = child.text() {
                let norm = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if !norm.is_empty() {
                    if !out.is_empty() && t.starts_with(char::is_whitespace) {
                        out.push(Inline::Text(" ".into()));
                    }
                    out.push(Inline::Text(norm));
                    if t.ends_with(char::is_whitespace) {
                        out.push(Inline::Text(" ".into()));
                    }
                }
            }
        } else if child.is_element() {
            match child.tag_name().name().to_ascii_lowercase().as_str() {
                "b" | "strong" => out.push(Inline::Bold(html_xml_inlines(child, doc, epub_ctx))),
                "i" | "em" => out.push(Inline::Italic(html_xml_inlines(child, doc, epub_ctx))),
                "s" | "del" => out.push(Inline::Strike(html_xml_inlines(child, doc, epub_ctx))),
                "code" => out.push(Inline::Code(child.text().unwrap_or("").to_owned())),
                "a" => {
                    let inner = html_xml_inlines(child, doc, epub_ctx);
                    if let Some(href) = attr_local(child, "href") {
                        out.push(Inline::Link { text: inner, url: href.to_owned() });
                    } else {
                        out.extend(inner);
                    }
                }
                "br" => out.push(Inline::Break),
                "img" | "image" => {
                    if let Some(src) = attr_local(child, "src").or_else(|| attr_local(child, "href")) {
                        let alt = attr_local(child, "alt").unwrap_or("").to_owned();
                        if let Some((base, zip)) = epub_ctx.as_mut() {
                            let path = resolve_zip_path(base, src);
                            let key = format!("epub://{path}");
                            if !doc.assets.contains_key(&key)
                                && let Some(bytes) = read_zip_bytes(zip, &path)
                            {
                                doc.assets.insert(key.clone(), bytes);
                            }
                            if doc.assets.contains_key(&key) {
                                doc.blocks.push(DocBlock::Image { alt, src: key, title: String::new() });
                            }
                        }
                    }
                }
                _ => out.extend(html_xml_inlines(child, doc, epub_ctx)),
            }
        }
    }
    out
}

fn unescape_html(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

// ---------------------------------------------------------------------------
// Comics (.cbz / image .zip)
// ---------------------------------------------------------------------------

pub fn open_comic(path: &Path) -> Result<ComicBook> {
    let file = File::open(path).with_context(|| format!("open comic {}", path.display()))?;
    let mut zip = ZipArchive::new(file).context("invalid CBZ archive")?;
    let mut pages = Vec::new();
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        if entry.is_dir() {
            continue;
        }
        let Ok(name) = entry.name() else { continue };
        let name = name.into_owned();
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "avif" | "tif" | "tiff") {
            pages.push(name);
        }
    }
    pages.sort_by(|a, b| natural_cmp(a, b));
    Ok(ComicBook { path: path.to_path_buf(), pages })
}

/// Extracts a single page's raw image bytes from a CBZ archive on demand.
pub fn load_comic_page(path: &Path, entry_name: &str) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)?;
    read_zip_bytes(&mut zip, entry_name).ok_or_else(|| anyhow!("missing page {entry_name}"))
}

// ---------------------------------------------------------------------------
// Code / Plain text
// ---------------------------------------------------------------------------

pub fn parse_code_file(path: &Path, text: &str) -> RichDocument {
    let lang = path.extension().and_then(|e| e.to_str()).unwrap_or("txt").to_ascii_lowercase();
    let title = path.file_name().map(|s| s.to_string_lossy().into_owned());
    RichDocument {
        title,
        source_text: Some(text.to_owned()),
        blocks: vec![DocBlock::CodeBlock { lang, code: text.to_owned() }],
        ..Default::default()
    }
}

/// Helper used by unit tests to load a CSV from an in-memory buffer via `Cursor` semantics.
#[allow(dead_code)]
pub fn csv_from_reader(mut r: impl Read, name: &str) -> Result<Spreadsheet> {
    let mut buf = Vec::new();
    r.read_to_end(&mut buf)?;
    let _ = Cursor::new(&buf);
    let _ = PathBuf::new();
    Ok(parse_csv(&buf, name))
}
