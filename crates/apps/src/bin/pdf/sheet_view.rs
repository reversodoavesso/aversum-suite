//! Multi-sheet table viewer for XLSX, XLS, ODS, CSV, and TSV files inside Aversum Documentos.

use std::sync::Arc;

use docs::{SearchHit, Spreadsheet};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use kit::{Banner, IconName, Palette, ScrollArea, Tabs, Tone, h_flex, tokens::{radius, space}, v_flex};

pub struct SheetState {
    pub doc: Arc<Spreadsheet>,
    pub active: usize,
    pub hits: Vec<SearchHit>,
    pub hit: Option<usize>,
}

impl SheetState {
    pub fn new(doc: Spreadsheet) -> Self {
        Self { doc: Arc::new(doc), active: 0, hits: Vec::new(), hit: None }
    }
}

pub fn render_sheet(state: &SheetState, on_tab: impl Fn(usize, &mut gpui::App) + 'static, cx: &gpui::App) -> AnyElement {
    let p = Palette::get(cx);
    if state.doc.sheets.is_empty() {
        return kit::empty_state(IconName::LayoutGrid, t!("Planilha vazia"), t!("Nenhuma aba encontrada neste arquivo."), cx).into_any_element();
    }
    let idx = state.active.min(state.doc.sheets.len() - 1);
    let sheet = &state.doc.sheets[idx];
    let hit_row = state.hit.and_then(|i| state.hits.get(i)).filter(|h| h.location == idx).and_then(|h| h.row);

    let tabs = (state.doc.sheets.len() > 1).then(|| {
        let mut t = Tabs::new("sheet-tabs", idx);
        for s in &state.doc.sheets {
            t = t.tab(s.name.clone());
        }
        div().flex_shrink_0().px(space::MD).pt(space::XS).child(t.on_select(move |i, _, cx| on_tab(i, cx)))
    });

    let cols = sheet.headers.len().max(sheet.rows.iter().map(Vec::len).max().unwrap_or(0));
    let mut table = v_flex().min_w_full().border_1().border_color(p.border).rounded(radius::SMALL).overflow_hidden();

    let mut header = h_flex().bg(p.hover).border_b_1().border_color(p.border);
    header = header.child(div().w(px(52.)).flex_shrink_0().px(space::XS).py(space::XS).text_size(px(12.)).text_color(p.text_muted).child("#"));
    for ci in 0..cols {
        let text = sheet.headers.get(ci).cloned().unwrap_or_default();
        header = header.child(div().w(px(150.)).flex_shrink_0().px(space::SM).py(space::XS).border_l_1().border_color(p.border.opacity(0.5)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).truncate().child(text));
    }
    table = table.child(header);

    for (ri, row) in sheet.rows.iter().take(1000).enumerate() {
        let active = hit_row == Some(ri);
        let mut r = h_flex()
            .bg(if active { p.warning.opacity(0.2) } else if ri % 2 == 1 { p.pane.opacity(0.55) } else { p.window })
            .border_b_1()
            .border_color(p.border.opacity(0.35));
        r = r.child(div().w(px(52.)).flex_shrink_0().px(space::XS).py(px(5.)).text_size(px(11.5)).text_color(p.text_muted).child((ri + 1).to_string()));
        for ci in 0..cols {
            let text = row.get(ci).cloned().unwrap_or_default();
            r = r.child(div().w(px(150.)).flex_shrink_0().px(space::SM).py(px(5.)).border_l_1().border_color(p.border.opacity(0.3)).text_size(px(12.5)).truncate().child(text));
        }
        table = table.child(r);
    }

    let truncated_banner = (state.doc.truncated || sheet.rows.len() > 1000).then(|| {
        div().px(space::MD).pt(space::XS).child(Banner::new("sheet-trunc", t!("Mostrando as primeiras linhas para manter a leitura rápida."), Tone::Neutral))
    });

    v_flex()
        .size_full()
        .min_h_0()
        .children(tabs)
        .children(truncated_banner)
        .child(div().flex_1().min_h_0().p(space::MD).child(ScrollArea::new("sheet-scroll", table).both()))
        .into_any_element()
}
