//! Markdown, rendered (headings, lists, code, links, tables) instead of the raw text the text
//! viewer would show. Very large files: the first 2 MB.

use std::sync::Arc;
use gpui::*;
use rf_ui::text::Markdown;

use crate::look::viewer::{Prepared, Probe, Viewer};
use crate::t;

const EXTENSIONS: &[&str] = &["md", "markdown", "mdx", "mdown", "mkd", "mkdn", "rmd", "qmd", "ipynb"];
const READ_MAX: usize = 2 << 20;

#[derive(Default)]
pub struct MarkdownViewer {
    view: Option<AnyView>,
}

/// Checks whether a parsed `docs::RichDocument` contains Mermaid diagrams or LaTeX math that
/// benefit from `docs`'s native SVG rasterizer.
fn has_rich_visuals(doc: &docs::RichDocument) -> bool {
    doc.blocks.iter().any(|b| match b {
        docs::DocBlock::Mermaid { .. } | docs::DocBlock::MathBlock { .. } => true,
        docs::DocBlock::Paragraph(ins) | docs::DocBlock::Heading { inlines: ins, .. } => ins.iter().any(|i| matches!(i, docs::Inline::Math(_))),
        _ => false,
    })
}

/// DirectLook Markdown pane: reads, parses, and rasterizes Mermaid/LaTeX visuals entirely off the UI thread.
enum MarkdownState {
    Loading,
    Failed(String),
    Plain(Markdown),
    Rich {
        doc: docs::RichDocument,
        rendered: std::collections::HashMap<usize, Result<(Arc<RenderImage>, f32, f32), String>>,
    },
}

struct MarkdownPane {
    state: MarkdownState,
    dark: bool,
}

impl MarkdownPane {
    fn new(path: std::path::PathBuf, is_notebook: bool, dark: bool, cx: &mut Context<Self>) -> Self {
        let task = cx.background_spawn(async move {
            let source = if is_notebook {
                notebook(&std::fs::read(&path).map_err(|e| e.to_string())?)?
            } else {
                read(&path).map_err(|e| e.to_string())?
            };
            let rich = docs::markdown::parse_markdown(&source);
            if has_rich_visuals(&rich) {
                let m_theme = docs::mermaid::MermaidTheme::for_mode(dark);
                let fg = if dark { "#ECEFF4" } else { "#18191D" };
                let mut visuals = Vec::new();
                for (idx, block) in rich.blocks.iter().enumerate() {
                    let svg = match block {
                        docs::DocBlock::Mermaid { code } => Some(docs::mermaid::render_svg(code, &m_theme)),
                        docs::DocBlock::MathBlock { tex } => Some(docs::math::render_math_svg(tex, true, fg, 16.)),
                        _ => None,
                    };
                    if let Some(svg_res) = svg {
                        let raster = svg_res.and_then(|s| docs::svg_render::render_svg_bgra(&s, 1.5, Some(1600)));
                        visuals.push((idx, raster));
                    }
                }
                Ok(Ok((rich, visuals)))
            } else {
                Ok(Err(parse(&source)))
            }
        });
        cx.spawn(async move |this, cx| {
            let outcome: Result<Result<(docs::RichDocument, Vec<(usize, Result<docs::RasterImage, String>)>), Markdown>, String> = task.await;
            let _ = this.update(cx, |this, cx| {
                this.state = match outcome {
                    Err(e) => MarkdownState::Failed(e),
                    Ok(Err(plain)) => MarkdownState::Plain(plain),
                    Ok(Ok((doc, visuals))) => {
                        let mut rendered = std::collections::HashMap::with_capacity(visuals.len());
                        for (idx, res) in visuals {
                            let converted = res.and_then(|r| {
                                let (w, h) = (r.width as f32 / 1.5, r.height as f32 / 1.5);
                                let rgba = image::RgbaImage::from_raw(r.width, r.height, r.bgra).ok_or_else(|| "image conversion failed".to_owned())?;
                                let image = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
                                Ok((image, w, h))
                            });
                            rendered.insert(idx, converted);
                        }
                        MarkdownState::Rich { doc, rendered }
                    }
                };
                cx.notify();
            });
        })
        .detach();
        Self { state: MarkdownState::Loading, dark }
    }
}

impl Render for MarkdownPane {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::Palette::for_window(window);
        match &self.state {
            MarkdownState::Loading => div().size_full().p_6().text_sm().text_color(p.text_secondary).child(t!("Açılıyor…")).into_any_element(),
            MarkdownState::Failed(e) => div().size_full().p_4().text_color(p.danger).child(crate::i18n::td(e)).into_any_element(),
            MarkdownState::Plain(doc) => {
                let page = div().id("dl-doc-scroll").size_full().overflow_y_scroll().bg(p.content_bg).text_color(p.text).px_8().py_6();
                doc.in_pane(page, window).into_any_element()
            }
            MarkdownState::Rich { doc, rendered } => {
                let mut col = div().flex().flex_col().w_full().gap_3().px_8().py_6().text_color(p.text);
                for (idx, block) in doc.blocks.iter().enumerate() {
                    match block {
                        docs::DocBlock::Heading { level, inlines, .. } => {
                            let sz = match level { 1 => 24., 2 => 20., 3 => 17., _ => 15. };
                            col = col.child(div().text_size(px(sz)).font_weight(FontWeight::SEMIBOLD).child(docs::model::plain_inlines(inlines)));
                        }
                        docs::DocBlock::Paragraph(inlines) => {
                            col = col.child(div().text_sm().child(docs::model::plain_inlines(inlines)));
                        }
                        docs::DocBlock::Mermaid { code } | docs::DocBlock::MathBlock { tex: code } => {
                            let card = match rendered.get(&idx) {
                                Some(Ok((image, w, h))) => div().p_3().rounded_md().border_1().border_color(p.border).bg(p.sidebar_bg).flex().justify_center().overflow_x_hidden().child(img(image.clone()).w(px(w.min(780.))).h(px(h * (w.min(780.) / w.max(1.))))),
                                Some(Err(err)) => div().p_3().rounded_md().border_1().border_color(p.border).bg(p.sidebar_bg).text_xs().text_color(p.danger).child(format!("{err}\n{code}")),
                                None => div().p_3().rounded_md().border_1().border_color(p.border).bg(p.sidebar_bg).text_xs().text_color(p.text_secondary).child(t!("Açılıyor…")),
                            };
                            col = col.child(card);
                        }
                        docs::DocBlock::CodeBlock { lang, code } => {
                            let mut pre = div().flex().flex_col().p_3().rounded_md().border_1().border_color(p.border).bg(p.sidebar_bg).font_family("Consolas").text_xs();
                            for line in docs::highlight::highlight_code(code, lang, self.dark).into_iter().take(200) {
                                let mut r = div().flex().flex_row();
                                for span in line {
                                    r = r.child(div().text_color(rgb(span.rgb)).child(span.text));
                                }
                                pre = pre.child(r);
                            }
                            col = col.child(pre);
                        }
                        docs::DocBlock::Callout { title, blocks, .. } => {
                            let mut txt = String::new();
                            for b in blocks {
                                b.plain_into(&mut txt);
                            }
                            col = col.child(div().p_3().rounded_md().border_l_4().border_color(p.accent).bg(p.accent.opacity(0.08)).child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title.clone())).child(div().text_sm().child(txt)));
                        }
                        other => {
                            let mut txt = String::new();
                            other.plain_into(&mut txt);
                            if !txt.trim().is_empty() {
                                col = col.child(div().text_sm().text_color(p.text_secondary).child(txt));
                            }
                        }
                    }
                }
                div().id("dl-rich-md-scroll").size_full().overflow_y_scroll().bg(p.content_bg).child(col).into_any_element()
            }
        }
    }
}

pub(crate) fn parse(source: &str) -> Markdown {
    Markdown::parse(&html_blocks_as_text(&github_alerts(source)), open_link)
}

/// Opens a link clicked in a previewed document (Markdown, a notebook, a web page, a Word file, an email). A web or mail link
/// opens at once; anything else (a program's path, a `file:` URL, a share on another computer, another program's own scheme)
/// is asked about first, with the whole target shown: the text of a link need not match where it goes, and opening it through
/// the shell would start a program, or send the user's sign-in to the share's host (reported privately).
pub(super) fn open_link(url: &str, window: &mut Window, cx: &mut App) {
    if is_web_link(url) {
        cx.open_url(url);
        return;
    }
    let target = url.to_string();
    crate::prompt::show(
        crate::t!("Bu bağlantı açılsın mı?"),
        Some(format!("{}\n\n{url}", crate::t!("Bu bağlantı bir web sayfası değil. Açılınca bir program başlayabilir ya da başka bir bilgisayardaki bir klasöre bağlanılabilir:"))),
        None,
        vec![
            crate::prompt::Button::new(crate::t!("Aç"), crate::prompt::Kind::Danger, move |_, _, cx| {
                cx.open_url(&target);
                Ok(())
            }),
            crate::prompt::Button::cancel(),
        ],
        window,
        cx,
    );
}

/// Whether a link only shows a web page or starts a mail: `http:`, `https:` or `mailto:`.
fn is_web_link(url: &str) -> bool {
    let url = url.trim_start();
    url.split_once(':').is_some_and(|(scheme, _)| ["http", "https", "mailto"].iter().any(|s| scheme.eq_ignore_ascii_case(s)))
}

fn read(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)?.take(READ_MAX as u64).read_to_end(&mut buf)?;
    // UTF-8 (with or without BOM); anything else shows as best it can
    let s = String::from_utf8_lossy(&buf).into_owned();
    Ok(s.trim_start_matches('\u{feff}').to_string())
}

/// GitHub's alerts (`> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]` on a quote's first line) as a quote under its
/// title in bold, the way GitHub shows them; the Markdown parser knows nothing of the marker and showed it as text in a plain quote
/// (Discord, 2026-12-09). The titles stay in English, as on GitHub. Fenced code blocks are left alone.
pub(crate) fn github_alerts(md: &str) -> String {
    const KINDS: [(&str, &str); 5] = [("NOTE", "Note"), ("TIP", "Tip"), ("IMPORTANT", "Important"), ("WARNING", "Warning"), ("CAUTION", "Caution")];
    let mut out = String::with_capacity(md.len() + 64);
    let mut fence: Option<&str> = None;
    for line in md.lines() {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
        } else if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
        } else if let Some(rest) = t.strip_prefix('>')
            && let Some(inner) = rest.trim_start().strip_prefix("[!")
            && let Some((kind, after)) = inner.split_once(']')
            && let Some((_, title)) = KINDS.iter().find(|(k, _)| k.eq_ignore_ascii_case(kind))
        {
            let indent = &line[..line.len() - t.len()];
            let after = after.trim();
            out.push_str(indent);
            out.push_str("> **");
            out.push_str(title);
            out.push_str("**");
            if !after.is_empty() {
                out.push(' ');
                out.push_str(after);
            }
            // (a line of its own, so the text under the title starts a new line in the quote)
            out.push_str("
");
            out.push_str(indent);
            out.push_str(">
");
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The HTML blocks of a Markdown text (a README's `<p align="center">` with its links and badges) as plain Markdown (issue 955).
///
/// The preview renders Markdown, so convert centred README headers and badges before parsing.
/// Links stay links (`[text](url)`), `<b>` / `<i>` stay bold / italic, `<h1>`..`<h6>` stay headings,
/// a picture leaves its alt text, every other tag and every comment goes. Leave inline HTML and fenced code blocks alone.
pub(crate) fn html_blocks_as_text(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let (mut fence, mut in_block, mut in_comment, mut prev_blank) = (None::<&str>, false, false, true);
    for line in md.lines() {
        let t = line.trim_start();
        let lead = line.len() - t.len();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
        } else if !in_block && !in_comment && lead < 4 && (t.starts_with("```") || t.starts_with("~~~")) {
            fence = Some(&t[..3]);
        } else if t.is_empty() && !in_comment {
            in_block = false;
        } else if in_block || in_comment || (lead < 4 && starts_html_block(t, prev_blank)) {
            in_block = true;
            let text = strip_tags(line, &mut in_comment);
            let text = text.trim();
            if !text.is_empty() {
                out.push_str(text);
                out.push('\n');
            }
            prev_blank = false;
            continue;
        }
        prev_blank = t.is_empty();
        out.push_str(line);
        out.push('\n');
    }
    if !md.ends_with('\n') {
        out.pop();
    }
    out
}

/// A whole HTML page as Markdown text, for DirectLook's document view.
///
/// WHY (issue 802: DirectLook closed on a saved web page, its crash.log `inline_flow.rs:498:32: index out of bounds`). It is the
/// panic of issue 955: the toolkit's HTML parser gives every paragraph the same element id. 955's way round it covered Markdown
/// only, and an .html file still went to that parser whole. Here the page goes the same way as a README's HTML blocks: every
/// block-level tag starts a line of its own, each line loses its tags (links, bold, italic and headings stay, pictures leave their
/// alt text), and the result is drawn as Markdown. Tables and layout are lost; the text and its links are kept, and nothing can
/// close the app.
pub(crate) fn html_page_as_text(html: &str) -> String {
    // a line break before each block-level tag, so that a heading or a paragraph is a line of its own
    const BREAK_BEFORE: &[&str] = &[
        "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "tr", "br", "table", "ul", "ol", "blockquote", "section", "article", "pre",
        "hr", "header", "footer", "nav", "main", "aside", "figure", "figcaption", "dt", "dd", "details", "summary",
    ];
    let mut spaced = String::with_capacity(html.len() + html.len() / 16);
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        spaced.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let after = after.strip_prefix('/').unwrap_or(after);
        let name: String = after.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        if BREAK_BEFORE.contains(&name.as_str()) {
            spaced.push_str("\n\n");
        }
        spaced.push('<');
        rest = &rest[i + 1..];
    }
    spaced.push_str(rest);
    let mut out = String::with_capacity(spaced.len());
    let mut in_comment = false;
    let mut blank = true;
    for line in spaced.lines() {
        let text = strip_tags(line, &mut in_comment);
        // (a line indented by the page's source would read as a Markdown code block: the indentation goes)
        let text = text.trim();
        if text.is_empty() {
            if !blank {
                out.push('\n');
                blank = true;
            }
            continue;
        }
        out.push_str(text);
        out.push('\n');
        blank = false;
    }
    out
}

/// Whether a line opens an HTML block: a comment, or a tag at the start of a line. A tag of the block kind (`<p>`, `<div>`, a
/// heading, a table…) opens one even right under a paragraph's line; any other (`<a>`, `<img>`, `<b>`) only after a blank line, as
/// CommonMark has it.
fn starts_html_block(t: &str, prev_blank: bool) -> bool {
    if t.starts_with("<!--") {
        return true;
    }
    let Some(rest) = t.strip_prefix('<') else { return false };
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return false;
    }
    const BLOCK: &[&str] = &[
        "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tr", "td", "th", "ul", "ol", "li", "details", "summary",
        "center", "blockquote", "section", "header", "footer", "nav", "hr", "pre", "dl", "dt", "dd", "figure", "figcaption",
    ];
    BLOCK.contains(&name.as_str()) || prev_blank
}

/// A line of an HTML block as Markdown text (see [`html_blocks_as_text`]). `in_comment`: a `<!--` not yet closed, carried from line
/// to line.
fn strip_tags(line: &str, in_comment: &mut bool) -> String {
    let mut out = String::new();
    let mut link: Option<(usize, String)> = None;
    let mut s = line;
    loop {
        if *in_comment {
            match s.find("-->") {
                Some(i) => {
                    *in_comment = false;
                    s = &s[i + 3..];
                }
                None => break,
            }
        }
        let Some(i) = s.find('<') else {
            out.push_str(s);
            break;
        };
        out.push_str(&s[..i]);
        s = &s[i..];
        if s.starts_with("<!--") {
            *in_comment = true;
            s = &s[4..];
            continue;
        }
        let Some(end) = s.find('>') else {
            // a lone "<" is text
            out.push_str(s);
            break;
        };
        let tag = &s[1..end];
        s = &s[end + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        match (name.as_str(), closing) {
            ("a", false) => link = attr(tag, "href").map(|h| (out.len(), h)),
            ("a", true) => {
                // (a link whose start is gone, a heading's marker having replaced it, stays plain text)
                if let Some((at, href)) = link.take()
                    && let Some(text) = out.get(at..).map(|t| t.trim().to_string())
                {
                    out.truncate(at);
                    if !text.is_empty() {
                        out.push_str(&format!("[{text}]({href})"));
                    }
                }
            }
            ("b" | "strong", _) => out.push_str("**"),
            ("i" | "em", _) => out.push('*'),
            ("img", _) => out.push_str(&attr(tag, "alt").unwrap_or_default()),
            (h, false) if h.len() == 2 && h.starts_with('h') && h.as_bytes()[1].is_ascii_digit() && out.trim().is_empty() => {
                out.clear();
                // (a link opened before the heading began has lost its start: its text stays plain)
                link = None;
                out.push_str(&"#".repeat(usize::from(h.as_bytes()[1] - b'0')));
                out.push(' ');
            }
            _ => out.push(' '),
        }
    }
    // (spaces left by dropped tags: one is enough)
    let mut tidy = String::with_capacity(out.len());
    for c in out.chars() {
        if !(c == ' ' && tidy.ends_with(' ')) {
            tidy.push(c);
        }
    }
    tidy
}

/// The value of attribute `name` in a tag's text (`a href="x"`), quoted with `"` or `'`.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name).map(|i| i + from) {
        let before_ok = i == 0 || lower.as_bytes()[i - 1].is_ascii_whitespace();
        let rest = tag[i + name.len()..].trim_start();
        if before_ok && let Some(rest) = rest.strip_prefix('=') {
            let rest = rest.trim_start();
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                return rest[1..].find(q).map(|e| rest[1..1 + e].to_string());
            }
            return Some(rest.split_whitespace().next().unwrap_or("").to_string());
        }
        from = i + name.len();
    }
    None
}

/// A Jupyter notebook as Markdown: Markdown cells as they are, code cells fenced in the
/// notebook's language, their text outputs fenced after them. Pictures are left out.
fn notebook(bytes: &[u8]) -> Result<String, String> {
    let nb: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| t!("Jupyter defteri okunamadı").to_string())?;
    // `source` / `text` are a string or a list of lines
    let text = |v: &serde_json::Value| match v {
        serde_json::Value::Array(a) => a.iter().filter_map(|l| l.as_str()).collect::<String>(),
        v => v.as_str().unwrap_or_default().to_string(),
    };
    let fence = |out: &mut String, lang: &str, body: &str| {
        // a fence longer than any backtick run inside
        let ticks = "`".repeat(body.split(|c| c != '`').map(str::len).max().unwrap_or(0).max(2) + 1);
        out.push_str(&format!("{ticks}{lang}\n{}\n{ticks}\n\n", body.trim_end_matches('\n')));
    };
    let meta = &nb["metadata"];
    let lang = meta["kernelspec"]["language"].as_str().or(meta["language_info"]["name"].as_str()).unwrap_or("");
    let Some(cells) = nb["cells"].as_array() else { return Err(t!("Jupyter defteri okunamadı").to_string()) };
    let mut out = String::new();
    for cell in cells {
        let src = text(&cell["source"]);
        match cell["cell_type"].as_str() {
            Some("markdown") => out.push_str(&format!("{}\n\n", src.trim_end())),
            Some("code") => {
                fence(&mut out, lang, &src);
                for o in cell["outputs"].as_array().into_iter().flatten() {
                    let t = if o["output_type"] == "stream" { text(&o["text"]) } else { text(&o["data"]["text/plain"]) };
                    if !t.trim().is_empty() {
                        fence(&mut out, "", &t);
                    }
                }
            }
            _ => fence(&mut out, "", &src),
        }
    }
    Ok(out)
}

impl Viewer for MarkdownViewer {
    fn name(&self) -> &'static str {
        "markdown"
    }
    fn priority(&self) -> i32 {
        // ahead of the plain text viewer
        -4
    }
    fn can_handle(&self, f: &Probe) -> bool {
        f.is_file() && EXTENSIONS.contains(&f.ext.as_str())
    }
    fn prepare(&mut self, f: &Probe, cx: &mut App) -> Prepared {
        let path = f.path.clone();
        let is_notebook = f.ext == "ipynb";
        let dark = rf_ui::theme::dark(cx.window_appearance());
        self.view = Some(cx.new(|cx| MarkdownPane::new(path, is_notebook, dark, cx)).into());
        Prepared::new((920.0, 760.0), super::file_name(&f.path))
    }
    fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
        match &self.view {
            Some(v) => v.clone().into_any_element(),
            None => div().into_any_element(),
        }
    }
    fn cleanup(&mut self) {
        self.view = None;
    }
}

#[cfg(test)]
mod tests {
    use super::html_blocks_as_text as tame;

    #[test]
    fn only_web_and_mail_links_open_without_asking() {
        for url in ["https://rustyfiles.com", "HTTP://x.y/a", "mailto:a@b.c", " https://x"] {
            assert!(super::is_web_link(url), "{url}");
        }
        for url in ["C:\\Windows\\System32\\notepad.exe", "file:///C:/x.exe", "\\\\host\\share\\a", "ms-settings:", "steam://run/1", "javascript:x", "relative/readme.md", ""] {
            assert!(!super::is_web_link(url), "{url}");
        }
    }

    #[test]
    fn github_alerts_become_a_titled_quote() {
        let md = "> [!NOTE]
> Useful.

> [!warning] Mind this
> More.

```
> [!TIP]
```
> plain quote
";
        assert_eq!(
            super::github_alerts(md),
            "> **Note**
>
> Useful.

> **Warning** Mind this
>
> More.

```
> [!TIP]
```
> plain quote
"
        );
        assert_eq!(super::github_alerts("> [!UNKNOWN]
"), "> [!UNKNOWN]
", "only GitHub's five kinds");
    }

    #[test]
    fn a_notebook_becomes_markdown() {
        let nb = r##"{"metadata":{"kernelspec":{"language":"python"}},"nbformat":4,"cells":[
            {"cell_type":"markdown","source":["# Analiz\n","giriş"]},
            {"cell_type":"code","source":"print(1)","outputs":[{"output_type":"stream","text":["1\n"]},{"output_type":"display_data","data":{"image/png":"AAAA"}}]},
            {"cell_type":"code","source":"x = '```'","outputs":[{"output_type":"execute_result","data":{"text/plain":"'```'"}}]}]}"##;
        assert_eq!(
            super::notebook(nb.as_bytes()).unwrap(),
            "# Analiz\ngiriş\n\n```python\nprint(1)\n```\n\n```\n1\n```\n\n````python\nx = '```'\n````\n\n````\n'```'\n````\n\n"
        );
        assert!(super::notebook(b"{}").is_err() && super::notebook(b"not json").is_err());
    }

    /// Issue 802: a saved web page reaches DirectLook as Markdown with no tag left; headings, links and paragraphs stay.
    #[test]
    fn a_web_page_becomes_markdown_with_no_tag_left() {
        let html = "<html><body>\n<!-- saved by SingleFile -->\n<div class=\"x\"><h2>Title</h2><p>First <b>bold</b> line,\n    with an <a href=\"https://e.com/a\">anchor</a>.</p><p>Second</p>\n<ul><li>one</li><li>two</li></ul>\n<img alt=\"Chart\" src=\"data:image/png;base64,AAAA\"></div></body></html>";
        let got = super::html_page_as_text(html);
        assert!(got.contains("## Title"), "{got}");
        assert!(got.contains("**bold**"), "{got}");
        assert!(got.contains("[anchor](https://e.com/a)"), "{got}");
        assert!(got.contains("Second") && got.contains("one") && got.contains("two") && got.contains("Chart"), "{got}");
        assert!(!got.contains('<') && !got.contains("SingleFile"), "no tag and no comment is left: {got}");
        assert!(!got.lines().any(|l| l.starts_with("    ")), "no line reads as a code block: {got}");
    }

    /// Issue 955: a README's centred header (several HTML blocks) closed the app; it reaches the view as Markdown.
    #[test]
    fn html_blocks_become_markdown_and_the_rest_stays_as_it_is() {
        let md = "<p align=\"center\">\n  <a href=\"README.md\">English</a> ·\n  <b>Русский</b> ·\n</p>\n\n<h1 align=\"center\">suitefiles</h1>\n\n<img alt=\"Cover\" src=\"c.png\" width=\"100%\">\n\n# Title\n\nText with <sub>inline</sub> HTML.\n";
        let got = tame(md);
        assert_eq!(got, "[English](README.md) ·\n**Русский** ·\n\n# suitefiles\n\nCover\n\n# Title\n\nText with <sub>inline</sub> HTML.\n");
        assert!(!got.lines().any(|l| l.trim_start().starts_with('<')), "no HTML block is left");
    }

    #[test]
    fn code_blocks_comments_and_plain_text_are_kept() {
        let md = "```html\n<p>kept</p>\n```\n\n<!-- a\nnote -->\nAfter\n\n    <div>indented: code</div>\n\na < b and c > d";
        assert_eq!(tame(md), "```html\n<p>kept</p>\n```\n\nAfter\n\n    <div>indented: code</div>\n\na < b and c > d");
    }

    #[test]
    fn a_heading_inside_a_link_does_not_cut_a_letter_in_two() {
        // the link's start was at byte 3 of "   "; the heading's "# " is 2 bytes, and "Я" is 2 bytes more
        assert_eq!(tame("<p>   <a href=\"x\"><h1>Я</h1></a></p>
"), "# Я
");
        assert_eq!(tame("<div><a href=\"x\"> <h2>t</h2></a></div>
"), "## t
");
    }

    #[test]
    fn a_tag_under_a_paragraph_line_is_part_of_the_paragraph_unless_it_is_a_block_tag() {
        assert_eq!(tame("line\n<a href=\"x\">y</a>\n"), "line\n<a href=\"x\">y</a>\n");
        assert_eq!(tame("line\n<div>y</div>\n"), "line\ny\n");
    }

    #[test]
    fn reads_with_or_without_bom() {
        let dir = std::env::temp_dir().join(format!("rf-md-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.md");
        std::fs::write(&f, "\u{feff}# Başlık\n\n- bir").unwrap();
        assert_eq!(super::read(&f).unwrap(), "# Başlık\n\n- bir");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
