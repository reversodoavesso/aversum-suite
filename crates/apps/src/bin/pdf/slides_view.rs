//! Slide presentation viewer for PPTX / ODP files inside Aversum Documentos.

use std::sync::Arc;

use docs::{DocBlock, Slide, SlideDeck, model::plain_inlines};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use kit::{Badge, Button, IconName, Palette, ScrollArea, Tone, h_flex, tokens::{radius, space, typography}, v_flex};
use suite::prelude::*;

pub struct SlidesState {
    pub deck: Arc<SlideDeck>,
    pub current: usize,
    pub show_notes: bool,
    pub continuous: bool,
}

impl SlidesState {
    pub fn new(deck: SlideDeck) -> Self {
        Self { deck: Arc::new(deck), current: 0, show_notes: true, continuous: false }
    }
}

fn render_slide_card(slide: &Slide, p: &Palette) -> AnyElement {
    let mut card = v_flex()
        .w_full()
        .max_w(px(920.))
        .min_h(px(440.))
        .p(space::LG)
        .gap(space::MD)
        .rounded(radius::LARGE)
        .border_1()
        .border_color(p.border)
        .bg(p.window)
        .child(
            h_flex().justify_between().items_center().pb(space::SM).border_b_1().border_color(p.border.opacity(0.6))
                .child(typography::TITLE.apply(div()).text_color(p.text).child(slide.title.clone()))
                .child(Badge::new(format!("#{}", slide.number), Tone::Neutral)),
        );
    for block in &slide.blocks {
        let text = match block {
            DocBlock::Paragraph(ins) | DocBlock::Heading { inlines: ins, .. } => plain_inlines(ins),
            _ => {
                let mut s = String::new();
                block.plain_into(&mut s);
                s
            }
        };
        if !text.trim().is_empty() {
            card = card.child(typography::BODY.apply(div()).text_size(px(16.)).text_color(p.text).child(text));
        }
    }
    card.into_any_element()
}

pub fn render_slides(
    state: &SlidesState,
    on_nav: impl Fn(usize, &mut gpui::App) + 'static + Clone,
    on_toggle_notes: impl Fn(&mut gpui::App) + 'static,
    on_toggle_continuous: impl Fn(&mut gpui::App) + 'static,
    cx: &gpui::App,
) -> AnyElement {
    let p = Palette::get(cx);
    let total = state.deck.slides.len();
    if total == 0 {
        return kit::empty_state(IconName::Monitor, t!("Apresentação vazia"), t!("Nenhum slide foi encontrado neste arquivo."), cx).into_any_element();
    }
    let cur = state.current.min(total - 1);
    let prev = on_nav.clone();
    let next = on_nav;
    let controls = h_flex().flex_shrink_0().px(space::LG).py(space::SM).gap(space::SM).border_b_1().border_color(p.border.opacity(0.5))
        .child(Button::new("slide-prev", t!("Anterior")).compact().icon(IconName::ChevronLeft).disabled(cur == 0 || state.continuous).on_click(move |_, _, cx| prev(cur.saturating_sub(1), cx)))
        .child(muted(format!("{} / {total}", cur + 1), cx))
        .child(Button::new("slide-next", t!("Próximo")).compact().icon(IconName::ChevronRight).disabled(cur + 1 >= total || state.continuous).on_click(move |_, _, cx| next((cur + 1).min(total - 1), cx)))
        .child(div().flex_1())
        .child(Button::new("slide-notes", t!("Notas")).compact().icon(IconName::FileText).on_click(move |_, _, cx| on_toggle_notes(cx)))
        .child(Button::new("slide-cont", if state.continuous { t!("Um por vez") } else { t!("Contínuo") }).compact().icon(IconName::Layers).on_click(move |_, _, cx| on_toggle_continuous(cx)));

    let body = if state.continuous {
        let mut stack = v_flex().w_full().items_center().gap(space::LG).p(space::LG);
        for slide in &state.deck.slides {
            stack = stack.child(render_slide_card(slide, &p));
        }
        ScrollArea::new("slides-all", stack).into_any_element()
    } else {
        let slide = &state.deck.slides[cur];
        let mut area = v_flex().w_full().items_center().gap(space::MD).p(space::LG).child(render_slide_card(slide, &p));
        if state.show_notes && !slide.notes.trim().is_empty() {
            area = area.child(
                v_flex().w_full().max_w(px(920.)).p(space::MD).gap(space::XXS).rounded(radius::MEDIUM).border_1().border_color(p.border).bg(p.pane)
                    .child(typography::CAPTION.apply(div()).font_weight(FontWeight::SEMIBOLD).text_color(p.text_muted).child(t!("Notas do apresentador")))
                    .child(typography::BODY.apply(div()).text_color(p.text_muted).child(slide.notes.clone())),
            );
        }
        ScrollArea::new("slides-one", area).into_any_element()
    };

    v_flex().size_full().min_h_0().child(controls).child(div().flex_1().min_h_0().child(body)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_state_handles_empty_single_and_clamped_indices() {
        let empty = SlidesState::new(SlideDeck::default());
        assert_eq!(empty.deck.slides.len(), 0);
        let one = SlidesState::new(SlideDeck {
            title: Some("Demo".into()),
            slides: vec![Slide { number: 1, title: "Intro".into(), blocks: Vec::new(), images: Vec::new(), notes: String::new() }],
            assets: Default::default(),
        });
        assert_eq!(one.current.min(one.deck.slides.len().saturating_sub(1)), 0);
        let mut many = SlidesState::new(SlideDeck {
            title: None,
            slides: (1..=3).map(|n| Slide { number: n, title: format!("S{n}"), blocks: Vec::new(), images: Vec::new(), notes: String::new() }).collect(),
            assets: Default::default(),
        });
        many.current = 99;
        assert_eq!(many.current.min(many.deck.slides.len() - 1), 2);
    }
}
