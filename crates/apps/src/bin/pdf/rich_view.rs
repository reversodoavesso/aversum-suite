//! Native GPUI renderer for `docs::RichDocument` (Markdown, Mermaid, LaTeX math,
//! GitHub alerts, YAML frontmatter, syntax-highlighted code blocks, embedded/local images,
//! tables, task lists, and footnotes).

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use docs::{
    AlertKind, Alignment, DocBlock, Inline, RichDocument, SearchHit,
    highlight::highlight_code,
    math::render_math_svg,
    mermaid::{MermaidTheme, render_svg},
    model::{RasterImage, plain_inlines},
    svg_render::{decode_image_bgra, render_svg_bgra},
};
use gpui::{
    AnyElement, AppContext, ClipboardItem, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, RenderImage, ScrollHandle,
    StatefulInteractiveElement, Styled, Window, div, img, px, rgb,
};
use kit::{Badge, Button, Icon, IconName, Palette, ScrollArea, Spinner, Tone, h_flex, tokens::{radius, space, typography}, v_flex};
use suite::prelude::*;

/// Converts `docs::RasterImage` (straight BGRA) into a GPUI `RenderImage`.
pub fn to_render_image(raster: RasterImage) -> Option<Arc<RenderImage>> {
    apps::icons::to_image(rf_win::thumbs::Bgra {
        width: raster.width,
        height: raster.height,
        data: raster.bgra,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadWidth {
    Narrow,
    #[default]
    Normal,
    Wide,
}

impl ReadWidth {
    pub fn max_px(self) -> f32 {
        match self {
            Self::Narrow => 680.,
            Self::Normal => 880.,
            Self::Wide => 1240.,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Narrow => Self::Normal,
            Self::Normal => Self::Wide,
            Self::Wide => Self::Narrow,
        }
    }
}

/// Cached rasterized output for a Mermaid diagram, LaTeX equation, or image.
#[derive(Clone)]
pub enum RenderedAsset {
    Ready {
        image: Arc<RenderImage>,
        width: f32,
        height: f32,
        svg: Option<String>,
    },
    Failed(String),
}

/// Lightbox modal payload for zooming diagrams, equations, or images.
#[derive(Clone)]
pub struct Lightbox {
    pub title: String,
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    pub svg: Option<String>,
    pub source: Option<String>,
    pub zoom: f32,
}

/// Per-tab state for any reflowable `RichDocument`.
pub struct RichState {
    pub doc: Arc<RichDocument>,
    pub base_dir: Option<PathBuf>,
    pub show_source: bool,
    pub frontmatter_open: bool,
    pub width: ReadWidth,
    pub font_scale: f32,
    pub scroll: ScrollHandle,
    pub hits: Vec<SearchHit>,
    pub hit: Option<usize>,
    pub assets: HashMap<String, RenderedAsset>,
    pub pending: HashSet<String>,
    pub dark_seen: bool,
}

impl RichState {
    pub fn new(doc: RichDocument, base_dir: Option<PathBuf>, dark: bool) -> Self {
        Self {
            doc: Arc::new(doc),
            base_dir,
            show_source: false,
            frontmatter_open: false,
            width: ReadWidth::Normal,
            font_scale: 1.0,
            scroll: ScrollHandle::new(),
            hits: Vec::new(),
            hit: None,
            assets: HashMap::new(),
            pending: HashSet::new(),
            dark_seen: dark,
        }
    }

    pub fn clear_theme_assets(&mut self, dark: bool) {
        if self.dark_seen != dark {
            self.dark_seen = dark;
            self.assets.retain(|k, _| k.starts_with("img:"));
            self.pending.retain(|k| k.starts_with("img:"));
        }
    }

    pub fn apply_asset(&mut self, key: String, val: RenderedAsset) {
        self.pending.remove(&key);
        self.assets.insert(key, val);
    }

    /// Ensures a Mermaid diagram is queued for background rendering and returns its current state.
    pub fn request_mermaid(
        &mut self,
        id: usize,
        code: &str,
        dark: bool,
        scale: f32,
        on_done: impl FnOnce(String, RenderedAsset) + Send + 'static,
        cx: &mut gpui::App,
    ) -> Option<RenderedAsset> {
        let key = format!("m:{id}:{dark}");
        if let Some(found) = self.assets.get(&key) {
            return Some(found.clone());
        }
        if self.pending.insert(key.clone()) {
            let src = code.to_owned();
            let dpr = scale.clamp(1.0, 2.5);
            cx.background_spawn(async move {
                let theme = MermaidTheme::for_mode(dark);
                let result = match render_svg(&src, &theme) {
                    Ok(svg) => match render_svg_bgra(&svg, dpr, Some(2200)) {
                        Ok(raster) => match to_render_image(raster.clone()) {
                            Some(image) => RenderedAsset::Ready {
                                image,
                                width: raster.width as f32 / dpr,
                                height: raster.height as f32 / dpr,
                                svg: Some(svg),
                            },
                            None => RenderedAsset::Failed("Failed to create GPU image.".into()),
                        },
                        Err(e) => RenderedAsset::Failed(e),
                    },
                    Err(e) => RenderedAsset::Failed(e),
                };
                on_done(key, result);
            })
            .detach();
        }
        None
    }

    /// Ensures a LaTeX math expression is queued for background rendering.
    pub fn request_math(
        &mut self,
        key: String,
        tex: &str,
        display: bool,
        color_hex: String,
        font_px: f32,
        scale: f32,
        on_done: impl FnOnce(String, RenderedAsset) + Send + 'static,
        cx: &mut gpui::App,
    ) -> Option<RenderedAsset> {
        if let Some(found) = self.assets.get(&key) {
            return Some(found.clone());
        }
        if self.pending.insert(key.clone()) {
            let src = tex.to_owned();
            let dpr = scale.clamp(1.0, 2.5);
            cx.background_spawn(async move {
                let result = match render_math_svg(&src, display, &color_hex, font_px) {
                    Ok(svg) => match render_svg_bgra(&svg, dpr, Some(1800)) {
                        Ok(raster) => match to_render_image(raster.clone()) {
                            Some(image) => RenderedAsset::Ready {
                                image,
                                width: raster.width as f32 / dpr,
                                height: raster.height as f32 / dpr,
                                svg: Some(svg),
                            },
                            None => RenderedAsset::Failed("Failed to create math image.".into()),
                        },
                        Err(e) => RenderedAsset::Failed(e),
                    },
                    Err(e) => RenderedAsset::Failed(e),
                };
                on_done(key, result);
            })
            .detach();
        }
        None
    }

    /// Ensures an embedded or relative local image is decoded on the background executor.
    pub fn request_image(
        &mut self,
        src: &str,
        on_done: impl FnOnce(String, RenderedAsset) + Send + 'static,
        cx: &mut gpui::App,
    ) -> Option<RenderedAsset> {
        let key = format!("img:{src}");
        if let Some(found) = self.assets.get(&key) {
            return Some(found.clone());
        }
        if self.pending.insert(key.clone()) {
            let embedded = self.doc.assets.get(src).cloned();
            let local = self.base_dir.as_ref().map(|d| d.join(src));
            let src_owned = src.to_owned();
            cx.background_spawn(async move {
                let bytes = if let Some(b) = embedded {
                    Ok(b)
                } else if let Some(path) = local.filter(|_| !src_owned.starts_with("http")) {
                    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
                } else {
                    Err(t!("Imagem externa não carregada offline.").into())
                };
                let result = match bytes.and_then(|b| decode_image_bgra(&b, Some(1800))) {
                    Ok(raster) => match to_render_image(raster.clone()) {
                        Some(image) => RenderedAsset::Ready {
                            image,
                            width: raster.width as f32,
                            height: raster.height as f32,
                            svg: None,
                        },
                        None => RenderedAsset::Failed("Image conversion failed.".into()),
                    },
                    Err(e) => RenderedAsset::Failed(e),
                };
                on_done(key, result);
            })
            .detach();
        }
        None
    }
}

fn color_hex(color: Hsla) -> String {
    let rgba = color.to_rgb();
    let r = (rgba.r * 255.).round().clamp(0., 255.) as u8;
    let g = (rgba.g * 255.).round().clamp(0., 255.) as u8;
    let b = (rgba.b * 255.).round().clamp(0., 255.) as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Renders the entire `RichDocument` (or raw source view when toggled) into a scrollable column.
pub fn render_rich(
    state: &mut RichState,
    dark: bool,
    scale: f32,
    on_asset: impl Fn(String, RenderedAsset) + Send + Sync + 'static,
    on_link: std::rc::Rc<dyn Fn(String, &mut Window, &mut gpui::App)>,
    on_lightbox: std::rc::Rc<dyn Fn(Lightbox, &mut gpui::App)>,
    on_toggle_frontmatter: std::rc::Rc<dyn Fn(&mut gpui::App)>,
    on_export_svg: std::rc::Rc<dyn Fn(String, &mut gpui::App)>,
    cx: &mut gpui::App,
) -> AnyElement {
    let p = Palette::get(cx).clone();
    state.clear_theme_assets(dark);
    let fg_hex = color_hex(p.text);
    let max_w = state.width.max_px();
    let font_scale = state.font_scale.clamp(0.7, 2.0);
    let base_px = (15. * font_scale).round();
    let on_asset: Arc<dyn Fn(String, RenderedAsset) + Send + Sync + 'static> = Arc::new(on_asset);
    let active_hit_block = state.hit.and_then(|i| state.hits.get(i)).map(|h| h.location);

    let mut content = v_flex().w_full().max_w(px(max_w)).gap(space::MD).pb(px(64.));

    if state.show_source
        && let Some(src) = state.doc.source_text.clone()
    {
        content = content.child(render_code_block("rich-source", "markdown", &src, dark, base_px * 0.9, &p));
        return ScrollArea::new("rich-scroll", h_flex().w_full().justify_center().px(space::LG).py(space::LG).child(content))
            .track(&state.scroll)
            .into_any_element();
    }

    // Collapsible YAML/TOML Frontmatter card
    if !state.doc.frontmatter.is_empty() {
        let open = state.frontmatter_open;
        let toggle = on_toggle_frontmatter.clone();
        let mut card = v_flex().w_full().rounded(radius::MEDIUM).border_1().border_color(p.border).bg(p.pane).overflow_hidden();
        card = card.child(
            h_flex()
                .id("fm-toggle")
                .px(space::MD)
                .py(space::XS)
                .gap(space::XS)
                .cursor_pointer()
                .hover(|s| s.bg(p.hover))
                .on_click(move |_, _, cx| toggle(cx))
                .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(14.)).text_color(p.text_muted))
                .child(typography::CAPTION.apply(div()).font_weight(FontWeight::SEMIBOLD).text_color(p.text_muted).child(t!("Propriedades do documento")))
                .child(Badge::new(state.doc.frontmatter.len().to_string(), Tone::Neutral)),
        );
        if open {
            let mut rows = v_flex().px(space::MD).pb(space::SM).gap(space::XXS);
            for (k, v) in &state.doc.frontmatter {
                rows = rows.child(
                    h_flex().gap(space::MD)
                        .child(typography::CAPTION.apply(div()).w(px(140.)).text_color(p.text_muted).font_weight(FontWeight::MEDIUM).truncate().child(k.clone()))
                        .child(typography::BODY.apply(div()).flex_1().min_w_0().child(v.clone())),
                );
            }
            card = card.child(rows);
        }
        content = content.child(card);
    }

    let blocks = state.doc.blocks.clone();
    for (idx, block) in blocks.iter().enumerate() {
        let is_hit = active_hit_block == Some(idx);
        let elem = render_block(
            block,
            idx,
            state,
            dark,
            scale,
            &fg_hex,
            base_px,
            &p,
            &on_asset,
            &on_link,
            &on_lightbox,
            &on_export_svg,
            cx,
        );
        let wrapped = if is_hit {
            div().w_full().rounded(radius::SMALL).border_l_2().border_color(p.warning).bg(p.warning.opacity(0.08)).pl(space::SM).child(elem).into_any_element()
        } else {
            elem
        };
        content = content.child(wrapped);
    }

    ScrollArea::new(
        "rich-scroll",
        h_flex().w_full().justify_center().px(space::LG).py(space::LG).child(content),
    )
    .track(&state.scroll)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_block(
    block: &DocBlock,
    id: usize,
    state: &mut RichState,
    dark: bool,
    scale: f32,
    fg_hex: &str,
    base_px: f32,
    p: &Palette,
    on_asset: &Arc<dyn Fn(String, RenderedAsset) + Send + Sync + 'static>,
    on_link: &std::rc::Rc<dyn Fn(String, &mut Window, &mut gpui::App)>,
    on_lightbox: &std::rc::Rc<dyn Fn(Lightbox, &mut gpui::App)>,
    on_export_svg: &std::rc::Rc<dyn Fn(String, &mut gpui::App)>,
    cx: &mut gpui::App,
) -> AnyElement {
    match block {
        DocBlock::Heading { level, inlines, .. } => {
            let sz = match level {
                1 => base_px * 1.85,
                2 => base_px * 1.48,
                3 => base_px * 1.24,
                4 => base_px * 1.08,
                _ => base_px,
            };
            let text = plain_inlines(inlines);
            let mut h = div()
                .w_full()
                .pt(if *level <= 2 { space::MD } else { space::XS })
                .text_size(px(sz))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(text);
            if *level <= 2 {
                h = h.pb(space::XS).border_b_1().border_color(p.border.opacity(0.6));
            }
            h.into_any_element()
        }
        DocBlock::Paragraph(inlines) => render_inlines(inlines, id, state, dark, scale, fg_hex, base_px, p, on_asset, on_link, on_lightbox, cx),
        DocBlock::CodeBlock { lang, code } => render_code_block(&format!("cb-{id}"), lang, code, dark, base_px * 0.88, p),
        DocBlock::Mermaid { code } => {
            let cb = on_asset.clone();
            let status = state.request_mermaid(id, code, dark, scale, move |k, v| cb(k, v), cx);
            let code_copy = code.clone();
            let mut card = v_flex().w_full().rounded(radius::MEDIUM).border_1().border_color(p.border).bg(p.pane).overflow_hidden();
            let mut head = h_flex().px(space::MD).py(space::XS).gap(space::SM).bg(p.hover.opacity(0.5)).border_b_1().border_color(p.border.opacity(0.6))
                .child(Icon::new(IconName::GitBranch).size(px(14.)).text_color(p.accent))
                .child(typography::CAPTION.apply(div()).font_weight(FontWeight::MEDIUM).text_color(p.text_muted).child("Mermaid"))
                .child(div().flex_1())
                .child(Button::new(("m-copy", id), t!("Copiar código")).compact().icon(IconName::Copy).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code_copy.clone()));
                }));
            let body = match status {
                None => h_flex().p(space::LG).justify_center().child(Spinner::new(t!("Renderizando diagrama"))).into_any_element(),
                Some(RenderedAsset::Failed(err)) => v_flex().p(space::MD).gap(space::SM)
                    .child(h_flex().gap(space::XS).child(Icon::new(IconName::TriangleAlert).size(px(14.)).text_color(p.warning))
                        .child(typography::CAPTION.apply(div()).text_color(p.warning).child(err)))
                    .child(render_code_block(&format!("m-err-{id}"), "mermaid", code, dark, base_px * 0.85, p))
                    .into_any_element(),
                Some(RenderedAsset::Ready { image, width, height, svg }) => {
                    if let Some(svg_src) = svg.clone() {
                        let export = on_export_svg.clone();
                        head = head.child(Button::new(("m-svg", id), "SVG").compact().icon(IconName::Download).on_click(move |_, _, cx| {
                            export(svg_src.clone(), cx);
                        }));
                    }
                    let lb_cb = on_lightbox.clone();
                    let lb_img = image.clone();
                    let lb_svg = svg;
                    let lb_code = code.clone();
                    head = head.child(Button::new(("m-zoom", id), t!("Ampliar")).compact().icon(IconName::Maximize2).on_click(move |_, _, cx| {
                        lb_cb(Lightbox { title: "Mermaid".into(), image: lb_img.clone(), width, height, svg: lb_svg.clone(), source: Some(lb_code.clone()), zoom: 1.0 }, cx);
                    }));
                    h_flex().p(space::MD).justify_center().overflow_x_hidden().child(img(image).w(px(width.min(1100.))).h(px(height * (width.min(1100.) / width.max(1.))))).into_any_element()
                }
            };
            card = card.child(head).child(body);
            card.into_any_element()
        }
        DocBlock::MathBlock { tex } => {
            let cb = on_asset.clone();
            let key = format!("tex:{id}:{dark}:{}", base_px as u32);
            let status = state.request_math(key, tex, true, fg_hex.to_owned(), base_px, scale, move |k, v| cb(k, v), cx);
            let mut box_div = h_flex().w_full().py(space::SM).px(space::MD).justify_center().rounded(radius::MEDIUM).bg(p.pane.opacity(0.6)).border_1().border_color(p.border.opacity(0.5));
            box_div = match status {
                None => box_div.child(Spinner::new(t!("Renderizando fórmula"))),
                Some(RenderedAsset::Failed(_)) => box_div.child(div().font_family("Consolas").text_size(px(base_px * 0.9)).text_color(p.text_muted).child(tex.clone())),
                Some(RenderedAsset::Ready { image, width, height, svg }) => {
                    let lb_cb = on_lightbox.clone();
                    let lb_img = image.clone();
                    let lb_tex = tex.clone();
                    return box_div.id(("math-lb", id)).cursor_pointer().on_click(move |_, _, cx| {
                        lb_cb(Lightbox { title: "LaTeX".into(), image: lb_img.clone(), width, height, svg: svg.clone(), source: Some(lb_tex.clone()), zoom: 1.5 }, cx);
                    }).child(img(image).w(px(width)).h(px(height))).into_any_element();
                }
            };
            box_div.into_any_element()
        }
        DocBlock::Callout { kind, title, blocks } => {
            let (tone_color, icon) = match kind {
                AlertKind::Note => (p.accent, IconName::Info),
                AlertKind::Tip => (p.success, IconName::Lightbulb),
                AlertKind::Important => (p.accent, IconName::MessageSquare),
                AlertKind::Warning => (p.warning, IconName::TriangleAlert),
                AlertKind::Caution => (p.danger, IconName::CircleAlert),
            };
            let mut inner = v_flex().w_full().gap(space::XS).rounded(radius::MEDIUM).border_1().border_l_4().border_color(tone_color.opacity(0.6)).bg(tone_color.opacity(0.08)).p(space::MD);
            inner = inner.child(
                h_flex().gap(space::XS).child(Icon::new(icon).size(px(15.)).text_color(tone_color))
                    .child(div().text_size(px(base_px * 0.95)).font_weight(FontWeight::SEMIBOLD).text_color(tone_color).child(title.clone())),
            );
            for (bi, b) in blocks.iter().enumerate() {
                inner = inner.child(render_block(b, id * 100 + bi + 1, state, dark, scale, fg_hex, base_px, p, on_asset, on_link, on_lightbox, on_export_svg, cx));
            }
            inner.into_any_element()
        }
        DocBlock::BlockQuote(blocks) => {
            let mut inner = v_flex().w_full().gap(space::XS).pl(space::MD).border_l_2().border_color(p.border).text_color(p.text_muted);
            for (bi, b) in blocks.iter().enumerate() {
                inner = inner.child(render_block(b, id * 100 + bi + 1, state, dark, scale, fg_hex, base_px, p, on_asset, on_link, on_lightbox, on_export_svg, cx));
            }
            inner.into_any_element()
        }
        DocBlock::List { ordered, start, items } => {
            let mut list = v_flex().w_full().gap(space::XS).pl(space::MD);
            for (ii, item) in items.iter().enumerate() {
                let marker = if let Some(done) = item.checked {
                    h_flex().flex_shrink_0().pt(px(2.)).child(
                        Icon::new(if done { IconName::SquareCheck } else { IconName::Square }).size(px(15.)).text_color(if done { p.accent } else { p.text_muted }),
                    )
                } else if *ordered {
                    h_flex().flex_shrink_0().w(px(22.)).child(div().text_size(px(base_px)).text_color(p.text_muted).child(format!("{}.", start + ii as u64)))
                } else {
                    h_flex().flex_shrink_0().w(px(16.)).child(div().text_size(px(base_px)).text_color(p.text_muted).child("•"))
                };
                let mut body = v_flex().flex_1().min_w_0().gap(space::XXS);
                for (bi, b) in item.blocks.iter().enumerate() {
                    body = body.child(render_block(b, id * 1000 + ii * 10 + bi + 1, state, dark, scale, fg_hex, base_px, p, on_asset, on_link, on_lightbox, on_export_svg, cx));
                }
                list = list.child(h_flex().items_start().gap(space::XS).child(marker).child(body));
            }
            list.into_any_element()
        }
        DocBlock::Table { headers, alignments, rows } => {
            let align_of = |ci: usize| alignments.get(ci).copied().unwrap_or(Alignment::Left);
            let mut table = v_flex().w_full().rounded(radius::MEDIUM).border_1().border_color(p.border).overflow_hidden();
            let mut hrow = h_flex().w_full().bg(p.hover.opacity(0.6)).border_b_1().border_color(p.border);
            for (ci, cell) in headers.iter().enumerate() {
                let a = align_of(ci);
                hrow = hrow.child(
                    div().flex_1().min_w(px(90.)).px(space::SM).py(space::XS).text_size(px(base_px * 0.92)).font_weight(FontWeight::SEMIBOLD)
                        .when(a == Alignment::Center, |d| d.text_center())
                        .when(a == Alignment::Right, |d| d.text_right())
                        .child(plain_inlines(cell)),
                );
            }
            table = table.child(hrow);
            for (ri, row) in rows.iter().enumerate() {
                let mut drow = h_flex().w_full().when(ri % 2 == 1, |d| d.bg(p.pane.opacity(0.45))).border_b_1().border_color(p.border.opacity(0.4));
                for (ci, cell) in row.iter().enumerate() {
                    let a = align_of(ci);
                    drow = drow.child(
                        div().flex_1().min_w(px(90.)).px(space::SM).py(space::XS).text_size(px(base_px * 0.92))
                            .when(a == Alignment::Center, |d| d.text_center())
                            .when(a == Alignment::Right, |d| d.text_right())
                            .child(plain_inlines(cell)),
                    );
                }
                table = table.child(drow);
            }
            ScrollArea::new(("tbl", id), table).both().into_any_element()
        }
        DocBlock::Image { alt, src, title } => {
            let cb = on_asset.clone();
            let status = state.request_image(src, move |k, v| cb(k, v), cx);
            let mut wrap = v_flex().w_full().items_center().gap(space::XXS).py(space::XS);
            match status {
                None => wrap = wrap.child(Spinner::new(t!("Carregando imagem"))),
                Some(RenderedAsset::Failed(err)) => wrap = wrap.child(muted(if alt.is_empty() { err } else { format!("{alt} — {err}") }, cx)),
                Some(RenderedAsset::Ready { image, width, height, svg }) => {
                    let max_img_w = state.width.max_px().min(960.);
                    let ratio = if width > max_img_w { max_img_w / width } else { 1.0 };
                    let (dw, dh) = (width * ratio, height * ratio);
                    let lb_cb = on_lightbox.clone();
                    let lb_img = image.clone();
                    let lb_title = if !alt.is_empty() { alt.clone() } else { title.clone() };
                    wrap = wrap.child(
                        div().id(("img-lb", id)).cursor_pointer().rounded(radius::MEDIUM).overflow_hidden().border_1().border_color(p.border.opacity(0.5))
                            .on_click(move |_, _, cx| {
                                lb_cb(Lightbox { title: lb_title.clone(), image: lb_img.clone(), width, height, svg: svg.clone(), source: None, zoom: 1.0 }, cx);
                            })
                            .child(img(image).w(px(dw)).h(px(dh))),
                    );
                }
            }
            if !alt.is_empty() {
                wrap = wrap.child(typography::CAPTION.apply(div()).text_color(p.text_muted).child(alt.clone()));
            }
            wrap.into_any_element()
        }
        DocBlock::Rule => div().w_full().h(px(1.)).my(space::XS).bg(p.border).into_any_element(),
        DocBlock::Footnote { id: fid, blocks } => {
            let mut fn_div = h_flex().w_full().gap(space::SM).pt(space::XS).border_t_1().border_color(p.border.opacity(0.4))
                .child(typography::CAPTION.apply(div()).text_color(p.accent).font_weight(FontWeight::SEMIBOLD).child(format!("[{fid}]")));
            let mut inner = v_flex().flex_1().min_w_0().gap(space::XXS);
            for (bi, b) in blocks.iter().enumerate() {
                inner = inner.child(render_block(b, id * 100 + bi + 1, state, dark, scale, fg_hex, base_px * 0.88, p, on_asset, on_link, on_lightbox, on_export_svg, cx));
            }
            fn_div = fn_div.child(inner);
            fn_div.into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inlines(
    inlines: &[Inline],
    block_id: usize,
    state: &mut RichState,
    dark: bool,
    scale: f32,
    fg_hex: &str,
    base_px: f32,
    p: &Palette,
    on_asset: &Arc<dyn Fn(String, RenderedAsset) + Send + Sync + 'static>,
    on_link: &std::rc::Rc<dyn Fn(String, &mut Window, &mut gpui::App)>,
    on_lightbox: &std::rc::Rc<dyn Fn(Lightbox, &mut gpui::App)>,
    cx: &mut gpui::App,
) -> AnyElement {
    let mut row = h_flex().w_full().flex_wrap().items_baseline().gap(px(0.));
    let mut plain_buf = String::new();
    let flush_plain = |buf: &mut String, row: gpui::Div| {
        if buf.is_empty() {
            return row;
        }
        let s = std::mem::take(buf);
        row.child(div().text_size(px(base_px)).text_color(p.text).child(s))
    };

    for (ii, inline) in inlines.iter().enumerate() {
        match inline {
            Inline::Text(s) => plain_buf.push_str(s),
            Inline::Break => {
                row = flush_plain(&mut plain_buf, row);
                row = row.child(div().w_full().h(px(2.)));
            }
            Inline::Bold(v) => {
                row = flush_plain(&mut plain_buf, row);
                row = row.child(div().text_size(px(base_px)).font_weight(FontWeight::BOLD).text_color(p.text).child(plain_inlines(v)));
            }
            Inline::Italic(v) => {
                row = flush_plain(&mut plain_buf, row);
                row = row.child(div().text_size(px(base_px)).italic().text_color(p.text).child(plain_inlines(v)));
            }
            Inline::Strike(v) => {
                row = flush_plain(&mut plain_buf, row);
                row = row.child(div().text_size(px(base_px)).line_through().text_color(p.text_muted).child(plain_inlines(v)));
            }
            Inline::Code(c) => {
                row = flush_plain(&mut plain_buf, row);
                row = row.child(div().px(px(4.)).py(px(1.)).rounded(radius::SMALL).bg(p.hover).font_family("Consolas").text_size(px(base_px * 0.88)).text_color(p.text).child(c.clone()));
            }
            Inline::Link { text, url } => {
                row = flush_plain(&mut plain_buf, row);
                let link_cb = on_link.clone();
                let target = url.clone();
                row = row.child(
                    div().id(("lnk", block_id * 1000 + ii)).text_size(px(base_px)).text_color(p.accent).underline().cursor_pointer()
                        .on_click(move |_, window, cx| link_cb(target.clone(), window, cx))
                        .child(plain_inlines(text)),
                );
            }
            Inline::FootnoteRef(fid) => {
                row = flush_plain(&mut plain_buf, row);
                row = row.child(div().text_size(px(base_px * 0.72)).text_color(p.accent).child(format!("[{fid}]")));
            }
            Inline::Math(tex) => {
                row = flush_plain(&mut plain_buf, row);
                let cb = on_asset.clone();
                let key = format!("itex:{block_id}:{ii}:{dark}:{}", base_px as u32);
                let status = state.request_math(key, tex, false, fg_hex.to_owned(), base_px, scale, move |k, v| cb(k, v), cx);
                match status {
                    Some(RenderedAsset::Ready { image, width, height, svg }) => {
                        let lb_cb = on_lightbox.clone();
                        let lb_img = image.clone();
                        let lb_tex = tex.clone();
                        row = row.child(
                            div().id(("itex-lb", block_id * 1000 + ii)).cursor_pointer().px(px(2.)).on_click(move |_, _, cx| {
                                lb_cb(Lightbox { title: "LaTeX".into(), image: lb_img.clone(), width, height, svg: svg.clone(), source: Some(lb_tex.clone()), zoom: 2.0 }, cx);
                            }).child(img(image).w(px(width)).h(px(height))),
                        );
                    }
                    _ => row = row.child(div().px(px(3.)).rounded(radius::SMALL).bg(p.hover).font_family("Consolas").text_size(px(base_px * 0.88)).child(tex.clone())),
                }
            }
            Inline::Image { alt, src } => {
                row = flush_plain(&mut plain_buf, row);
                row = row.child(Badge::new(if alt.is_empty() { src.clone() } else { alt.clone() }, Tone::Neutral));
            }
        }
    }
    row = flush_plain(&mut plain_buf, row);
    row.into_any_element()
}

pub fn render_code_block(id: &str, lang: &str, code: &str, dark: bool, font_px: f32, p: &Palette) -> AnyElement {
    let lines = highlight_code(code, lang, dark);
    let label = if lang.trim().is_empty() { "text".to_owned() } else { lang.to_owned() };
    let code_copy = code.to_owned();
    let head = h_flex().px(space::MD).py(space::XS).bg(p.hover.opacity(0.5)).border_b_1().border_color(p.border.opacity(0.6))
        .child(typography::CAPTION.apply(div()).text_color(p.text_muted).font_weight(FontWeight::MEDIUM).child(label))
        .child(div().flex_1())
        .child(Button::new(gpui::ElementId::Name(format!("copy-{id}").into()), t!("Copiar")).compact().icon(IconName::Copy).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(code_copy.clone()));
        }));

    let mut body = v_flex().p(space::MD).gap(px(2.)).font_family("Consolas").text_size(px(font_px));
    for spans in lines.into_iter().take(400) {
        if spans.is_empty() {
            body = body.child(div().h(px(font_px * 1.35)));
            continue;
        }
        let mut line_div = h_flex().flex_shrink_0();
        for span in spans {
            let mut el = div().flex_shrink_0().text_color(rgb(span.rgb)).child(span.text);
            if span.bold {
                el = el.font_weight(FontWeight::BOLD);
            }
            if span.italic {
                el = el.italic();
            }
            line_div = line_div.child(el);
        }
        body = body.child(line_div);
    }

    v_flex().w_full().rounded(radius::MEDIUM).border_1().border_color(p.border).bg(p.pane).overflow_hidden()
        .child(head)
        .child(ScrollArea::new(gpui::ElementId::Name(format!("cb-scroll-{id}").into()), body).both())
        .into_any_element()
}
