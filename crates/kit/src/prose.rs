//! Text of more than one line.

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    ParentElement, Pixels, ShapedLine, SharedString, Style, Styled, TextAlign, TextStyle, Window, div, point, px, relative, size,
};

/// A text that may take several lines, in any language.
///
/// The text engine draws a paragraph as one long line and cuts it from the left, which puts the end of a text that runs from right to
/// left on its first line. So for those languages the lines are divided here, and each is drawn by itself.
pub fn prose(text: impl Into<SharedString>) -> AnyElement {
    let text = text.into();
    if !gpui::layout_rtl() {
        return text.into_any_element();
    }
    div().w_full().child(Prose(text)).into_any_element()
}

struct Prose(SharedString);

/// Where a text divides so that no line is wider than `room`. A word wider than it has a line of its own.
fn divide(text: &str, room: f32, width: impl Fn(&str) -> f32) -> Vec<&str> {
    let mut lines = Vec::new();
    for part in text.split('\n') {
        let (mut start, mut end) = (0, 0);
        for (at, _) in part.match_indices(' ').chain([(part.len(), "")]) {
            if end > start && width(&part[start..at]) > room {
                lines.push(&part[start..end]);
                start = end + 1;
            }
            end = at;
        }
        lines.push(part.get(start..).unwrap_or(""));
    }
    lines
}

/// Ends a line with "…", within `room`.
fn cut(line: &mut String, room: f32, width: impl Fn(&str) -> f32) {
    line.push('…');
    while width(line) > room && line.chars().count() > 1 {
        line.pop();
        line.pop();
        line.push('…');
    }
}

impl Prose {
    fn lines(&self, room: Pixels, style: &TextStyle, window: &Window) -> Vec<ShapedLine> {
        let size = style.font_size.to_pixels(window.rem_size());
        let shape = |line: &str| {
            // Each line runs the way the whole does, whatever it starts with.
            let line: SharedString = format!("\u{200f}{line}").into();
            let run = style.to_run(line.len());
            window.text_system().shape_line(line, size, &[run], None)
        };
        let wide = |line: &str| f32::from(shape(line).width());
        let mut lines: Vec<String> = divide(&self.0, f32::from(room), wide).into_iter().map(String::from).collect();
        if let Some(most) = style.line_clamp && lines.len() > most {
            lines.truncate(most);
            if let Some(last) = lines.last_mut() {
                cut(last, f32::from(room), wide);
            }
        }
        lines.iter().map(|l| shape(l)).collect()
    }
}


impl Element for Prose {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let text = Prose(self.0.clone());
        // The style of the text is the one of this moment: the measure comes later.
        let (style, tall) = (window.text_style(), window.line_height());
        let id = window.request_measured_layout(Style { max_size: size(relative(1.).into(), gpui::Length::Auto), ..Style::default() }, move |known, space, window, _| {
            let room = known.width.unwrap_or(match space.width {
                AvailableSpace::Definite(w) => w,
                AvailableSpace::MinContent => px(0.),
                AvailableSpace::MaxContent => Pixels::MAX,
            });
            let lines = text.lines(room, &style, window);
            let width = lines.iter().map(|l| l.width()).fold(px(0.), Pixels::max);
            size(known.width.unwrap_or(width.ceil()), tall * lines.len() as f32)
        });
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let style = window.text_style();
        let (tall, align) = (window.line_height(), gpui::mirrored_text_align(style.text_align));
        for (at, line) in self.lines(bounds.size.width + px(1.), &style, window).into_iter().enumerate() {
            let spare = bounds.size.width - line.width();
            let left = match align {
                TextAlign::Left => px(0.),
                TextAlign::Center => spare / 2.,
                TextAlign::Right => spare,
            };
            let _ = line.paint(point(bounds.left() + left, bounds.top() + tall * at as f32), tall, TextAlign::Left, None, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cut, divide};

    #[test]
    fn a_line_is_cut_to_its_room() {
        let mut line = "muitas letras".to_string();
        cut(&mut line, 7., |l| l.chars().count() as f32);
        assert_eq!(line, "muitas…");
    }

    #[test]
    fn a_text_divides_where_its_words_do() {
        let wide = |line: &str| line.chars().count() as f32;
        assert_eq!(divide("um dois tres", 7., wide), ["um dois", "tres"]);
        assert_eq!(divide("um dois tres", 99., wide), ["um dois tres"]);
        assert_eq!(divide("extraordinario e so", 5., wide), ["extraordinario", "e so"]);
        assert_eq!(divide("a\n\nb", 5., wide), ["a", "", "b"]);
        assert_eq!(divide("", 5., wide), [""]);
    }
}
