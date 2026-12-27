//! A file too large to be edited, to read: only the lines on screen are laid out.

use std::{ops::Range, sync::Arc};

use gpui::{AnyElement, App, Entity, InteractiveElement, IntoElement, ParentElement, Styled, UniformListScrollHandle, div, px};
use kit::{Palette, h_flex, tokens::{space, typography}};

/// What is made off the interface thread: it takes a moment.
#[derive(Clone)]
pub struct Lines {
    text: Arc<str>,
    /// Where each one starts.
    starts: Arc<Vec<usize>>,
}

#[derive(Clone)]
pub struct Large {
    lines: Lines,
    pub scroll: UniformListScrollHandle,
    /// The line that was found.
    pub at: Option<usize>,
}

/// A line longer than this is cut on screen, not in what is searched.
const WIDEST: usize = 2000;

impl Lines {
    pub fn new(text: String) -> Self {
        let starts = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
        Self { text: text.into(), starts: Arc::new(starts) }
    }
}

impl Large {
    pub fn new(lines: Lines) -> Self {
        Self { lines, scroll: UniformListScrollHandle::new(), at: None }
    }

    pub fn text(&self) -> Arc<str> {
        self.lines.text.clone()
    }

    pub fn count(&self) -> usize {
        self.lines.starts.len()
    }

    fn line(&self, i: usize) -> &str {
        let end = self.lines.starts.get(i + 1).map_or(self.lines.text.len(), |n| n - 1);
        let line = &self.lines.text[self.lines.starts[i]..end];
        line.char_indices().nth(WIDEST).map_or(line, |(cut, _)| &line[..cut])
    }

    /// Which line a place in the text is on.
    pub fn line_of(&self, at: usize) -> usize {
        self.lines.starts.partition_point(|&s| s <= at).saturating_sub(1)
    }

    pub fn show(&mut self, line: usize) {
        self.at = Some(line);
        self.scroll.scroll_to_item(line, gpui::ScrollStrategy::Center);
    }

    pub fn draw<T: 'static>(&self, _: &Entity<T>, cx: &App) -> AnyElement {
        let this = self.clone();
        let p = Palette::get(cx);
        let digits = this.count().to_string().len() as f32;
        gpui::uniform_list("lines", self.count(), move |range: Range<usize>, _, _| {
            range.map(|i| {
                h_flex().id(i).w_full().h(px(22.)).gap(space::MD).px(space::SM)
                    .bg(if this.at == Some(i) { p.selected } else { gpui::transparent_black() })
                    .child(typography::CAPTION.apply(div()).w(px(10. + 8. * digits)).flex_shrink_0().text_right().text_color(p.text_faint).child((i + 1).to_string()))
                    .child(typography::BODY.apply(div()).whitespace_nowrap().text_color(p.text).child(this.line(i).to_owned()))
            }).collect::<Vec<_>>()
        }).track_scroll(&self.scroll).size_full().into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_by_place() {
        let l = Large::new(Lines::new("um\ndois\n\ntrês".into()));
        assert_eq!((l.count(), l.line(0), l.line(1), l.line(2), l.line(3)), (4, "um", "dois", "", "três"));
        assert_eq!([0, 2, 3, 8, 9].map(|i| l.line_of(i)), [0, 0, 1, 2, 3]);
        assert_eq!(Large::new(Lines::new("é".repeat(WIDEST + 5))).line(0).chars().count(), WIDEST);
    }
}
