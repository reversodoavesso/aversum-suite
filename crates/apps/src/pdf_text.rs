//! What a PDF says and where: its words, links and table of contents. Windows draws the pages and tells none of this.
//!
//! Everything here is in points, 72 to an inch, from the upper left corner of the page as it is shown.

use std::{collections::HashMap, path::Path};

use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
    font::{Glyph, GlyphRun},
    hayro_cmap::BfString,
    hayro_syntax::{
        Pdf,
        object::{Array, Dict, MaybeRef, Name, Object, Rect as PdfRect},
    },
    interpret_page,
    kurbo::{Affine, BezPath, Point, Rect, Vec2},
};
use rf_win::ocr::{At, Text, Word};

/// Deeper or longer than this is a file that turns in circles.
const DEEP: usize = 32;
const LONG: usize = 10_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Counted from 0.
    Page(usize),
    Address(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// Left, top, width, height.
    pub at: [f32; 4],
    pub to: Target,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub title: String,
    pub depth: usize,
    pub page: Option<usize>,
}

pub struct Document {
    pdf: Pdf,
    /// The number of a page's object, and which page it is.
    pages: HashMap<(u32, i32), usize>,
}

impl Document {
    /// Reads the whole file.
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        Self::from_bytes(bytes, password)
    }

    fn from_bytes(bytes: Vec<u8>, password: Option<&str>) -> Result<Self, String> {
        guarded(|| {
            let pdf = Pdf::new_with_password(bytes, password.unwrap_or_default()).map_err(|e| format!("{e:?}"))?;
            let pages = pdf.pages().iter().enumerate().filter_map(|(i, p)| p.raw().obj_id().map(|id| ((id.obj_number, id.gen_number), i))).collect();
            Ok(Self { pdf, pages })
        })
        .unwrap_or_else(|| Err("the file broke the reader".into()))
    }

    pub fn len(&self) -> usize {
        self.pdf.pages().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Nothing for a page that is a picture, or that cannot be read.
    pub fn words(&self, page: usize) -> Text {
        guarded(|| {
            let page = self.pdf.pages().get(page)?;
            let cache = InterpreterCache::new();
            let size = page.render_dimensions();
            let start = page.initial_transform(true).to_kurbo();
            let mut context = Context::new(start, Rect::new(0., 0., size.0 as f64, size.1 as f64), &cache, self.pdf.xref(), InterpreterSettings::default());
            let mut writer = Writer::default();
            interpret_page(page, &mut context, &mut writer);
            Some(writer.finish())
        })
        .flatten()
        .unwrap_or_default()
    }

    pub fn links(&self, page: usize) -> Vec<Link> {
        guarded(|| {
            let page = self.pdf.pages().get(page)?;
            let turn = page.initial_transform(true).to_kurbo();
            let all = page.raw().get::<Array<'_>>("Annots")?;
            let links = all.filter_iter::<Dict<'_>>().take(LONG).filter(|a| a.get::<Name<'_>>("Subtype").is_some_and(|n| *n == *b"Link")).filter_map(|a| {
                let r = a.get::<PdfRect>("Rect")?;
                let r = turn.transform_rect_bbox(Rect::from_points((r.x0, r.y0), (r.x1, r.y1)));
                Some(Link { at: [r.x0, r.y0, r.width(), r.height()].map(|n| n as f32), to: self.target(&a)? })
            });
            Some(links.collect())
        })
        .flatten()
        .unwrap_or_default()
    }

    /// The table of contents, from the top down.
    pub fn headings(&self) -> Vec<Heading> {
        guarded(|| {
            let mut out = Vec::new();
            if let Some(first) = self.catalog().and_then(|c| c.get::<Dict<'_>>("Outlines")).and_then(|o| o.get::<Dict<'_>>("First")) {
                self.heading(first, 0, &mut out);
            }
            out
        })
        .unwrap_or_default()
    }

    /// Whether it has fields to fill in.
    pub fn has_form(&self) -> bool {
        guarded(|| self.catalog()?.get::<Dict<'_>>("AcroForm")?.get::<Array<'_>>("Fields").map(|f| f.raw_iter().next().is_some())).flatten().unwrap_or(false)
    }

    fn heading<'a>(&'a self, first: Dict<'a>, depth: usize, out: &mut Vec<Heading>) {
        let mut next = Some(first);
        while let Some(item) = next.take_if(|_| out.len() < LONG) {
            let page = match self.target(&item) {
                Some(Target::Page(n)) => Some(n),
                _ => None,
            };
            let title = item.get::<Object<'_>>("Title").and_then(|t| string(&t)).unwrap_or_default();
            out.push(Heading { title: title.split_whitespace().collect::<Vec<_>>().join(" "), depth, page });
            if depth < DEEP && let Some(child) = item.get::<Dict<'_>>("First") {
                self.heading(child, depth + 1, out);
            }
            next = item.get::<Dict<'_>>("Next");
        }
    }

    fn catalog(&self) -> Option<Dict<'_>> {
        self.pdf.xref().get::<Dict<'_>>(self.pdf.xref().root_id())
    }

    /// Where a link or a heading leads: `Dest`, or what its action says.
    fn target(&self, from: &Dict<'_>) -> Option<Target> {
        if let Some(to) = from.get::<Object<'_>>("Dest") {
            return self.place(&to, 0);
        }
        let action = from.get::<Dict<'_>>("A")?;
        let kind = action.get::<Name<'_>>("S")?;
        if *kind == *b"URI" {
            // Only what a browser or a mail program opens: a PDF does not get to start programs.
            let address = string(&action.get::<Object<'_>>("URI")?)?;
            return ["http://", "https://", "mailto:"].iter().any(|s| address.to_lowercase().starts_with(s)).then_some(Target::Address(address));
        }
        (*kind == *b"GoTo").then(|| self.place(&action.get::<Object<'_>>("D")?, 0)).flatten()
    }

    /// `[page /Fit]`, or a name for one.
    fn place(&self, to: &Object<'_>, depth: usize) -> Option<Target> {
        if depth > 4 {
            return None;
        }
        match to {
            Object::Array(a) => match a.raw_iter().next()? {
                MaybeRef::Ref(r) => self.pages.get(&(r.obj_number, r.gen_number)).map(|p| Target::Page(*p)),
                MaybeRef::NotRef(_) => None,
            },
            Object::Dict(d) => self.place(&d.get::<Object<'_>>("D")?, depth + 1),
            Object::Name(n) => {
                let found = self.catalog()?.get::<Dict<'_>>("Dests")?.get::<Object<'_>>(&**n)?;
                self.place(&found, depth + 1)
            }
            Object::String(s) => {
                let tree = self.catalog()?.get::<Dict<'_>>("Names")?.get::<Dict<'_>>("Dests")?;
                self.place(&named(&tree, s.as_ref(), 0)?, depth + 1)
            }
            _ => None,
        }
    }
}

/// Looks a name up in a tree of them.
fn named<'a>(tree: &Dict<'a>, name: &[u8], depth: usize) -> Option<Object<'a>> {
    if let Some(names) = tree.get::<Array<'a>>("Names") {
        let mut all = names.iter::<Object<'a>>();
        while let (Some(key), Some(value)) = (all.next(), all.next()) {
            if matches!(&key, Object::String(k) if k.as_ref() as &[u8] == name) {
                return Some(value);
            }
        }
    }
    if depth > DEEP {
        return None;
    }
    let kids = tree.get::<Array<'a>>("Kids")?;
    kids.filter_iter::<Dict<'a>>().take(LONG).find_map(|kid| {
        let limits: Vec<Object<'a>> = kid.get::<Array<'a>>("Limits").map(|l| l.iter().collect()).unwrap_or_default();
        if let [Object::String(least), Object::String(most)] = limits.as_slice()
            && !(least.as_ref() as &[u8] <= name && name <= most.as_ref() as &[u8])
        {
            return None;
        }
        named(&kid, name, depth + 1)
    })
}

/// UTF-16 or UTF-8 with a mark, or an alphabet close to Windows'.
fn string(object: &Object<'_>) -> Option<String> {
    let Object::String(s) = object else { return None };
    let bytes: &[u8] = s.as_ref();
    Some(match bytes {
        [0xfe, 0xff, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|b| *b as char).collect(),
    })
}

/// A broken file is expected, and one page of it must not end the program.
fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok()
}

/// Puts letters together into words and lines, in the order the file writes them.
#[derive(Default)]
struct Writer {
    lines: Vec<Vec<Word>>,
    word: Option<(String, Rect)>,
    /// Where the last letter ended, the way it went and its height.
    last: Option<(Point, Vec2, f64)>,
}

impl Writer {
    fn letter(&mut self, text: &str, to_page: Affine, advance: f64) {
        let start = to_page * Point::ZERO;
        let end = to_page * Point::new(advance, 0.);
        let up = to_page * Point::new(0., 1000.) - start;
        let size = up.hypot();
        let along = end - start;
        if !(size > 0.1 && size.is_finite() && along.hypot().is_finite()) {
            return;
        }
        let way = if along.hypot() > 1e-6 { along.normalize() } else { Vec2::new(up.y, -up.x) / size };
        let mut gap = 0.;
        if let Some((from, old, height)) = self.last {
            let step = start - from;
            let (ahead, aside) = (step.dot(old), step.cross(old).abs());
            let high = size.max(height);
            // A small one that is raised is a power or a note, and stays in its line.
            if aside > 0.6 * high || ahead < -high || ahead > 4. * high || way.dot(old) < 0.9 {
                self.line();
            } else {
                gap = ahead / high;
            }
        }
        self.last = Some((end, way, size));
        if text.chars().all(char::is_whitespace) {
            return self.space();
        }
        if gap > 0.18 {
            self.space();
        }
        // The usual part of a letter above and below the line it stands on.
        let (top, foot) = (up * 0.8, up * -0.22);
        let r = Rect::from_points(start + top, end + foot).union(Rect::from_points(end + top, start + foot));
        match &mut self.word {
            Some((word, at)) => {
                word.push_str(text);
                *at = at.union(r);
            }
            None => self.word = Some((text.to_owned(), r)),
        }
    }

    fn space(&mut self) {
        if let Some((text, r)) = self.word.take() {
            if self.lines.is_empty() {
                self.lines.push(Vec::new());
            }
            let [x, y, w, h] = [r.x0, r.y0, r.width(), r.height()].map(|n| n as f32);
            self.lines.last_mut().expect("just made").push(Word { text, x, y, w, h });
        }
    }

    fn line(&mut self) {
        self.space();
        if self.lines.last().is_some_and(|l| !l.is_empty()) {
            self.lines.push(Vec::new());
        }
    }

    fn finish(mut self) -> Text {
        self.space();
        self.lines.retain(|l| !l.is_empty());
        Text { lines: self.lines, spaced: true }
    }
}

impl<'a> Device<'a> for Writer {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let text = match glyph.as_unicode() {
                // Drawn as one, said as more.
                Some(BfString::Char(c @ '\u{fb00}'..='\u{fb06}')) => ["ff", "fi", "fl", "ffi", "ffl", "st", "st"][c as usize - 0xfb00].to_owned(),
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            let advance = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            };
            self.letter(&text, props.transform * glyph.transform(), f64::from(advance.unwrap_or(500.)));
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Some found letters: the first word and how far into it they start, the last and how far into it they end, as shares of its width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub from: At,
    pub to: At,
    pub start: f32,
    pub end: f32,
}

/// Finds `wanted` in a page, also over the end of a line. Capitals and accents do not matter.
pub fn find(text: &Text, wanted: &str) -> Vec<Found> {
    let wanted = crate::fold(&wanted.split_whitespace().collect::<Vec<_>>().join(" "));
    if wanted.is_empty() {
        return Vec::new();
    }
    let (mut all, mut words) = (String::new(), Vec::new());
    for (at, word) in text.words() {
        if text.spaced && !all.is_empty() {
            all.push(' ');
        }
        let from = all.len();
        all.push_str(&crate::fold(&word.text));
        words.push((from, all.len(), at));
    }
    let inside = |byte: usize| {
        let (from, to, at) = words[words.partition_point(|w| w.0 <= byte).saturating_sub(1)];
        (at, (byte.min(to) - from) as f32 / (to - from).max(1) as f32)
    };
    all.match_indices(&wanted)
        .map(|(byte, found)| {
            let (from, start) = inside(byte);
            // The word of the last letter, not the one that starts after it.
            let last = byte + found.char_indices().next_back().map_or(0, |(i, _)| i);
            let (to, _) = inside(last);
            let word = words[words.partition_point(|w| w.0 <= last) - 1];
            let end = (byte + found.len()).min(word.1) - word.0;
            Found { from, to, start, end: end as f32 / (word.1 - word.0).max(1) as f32 }
        })
        .collect()
}

/// The boxes to colour for the words from `from` to `to`, one for each line: left, top, width, height.
pub fn boxes(text: &Text, found: Found) -> Vec<[f32; 4]> {
    let mut out = Vec::new();
    for (l, words) in text.lines.iter().enumerate().take(found.to.0 + 1).skip(found.from.0) {
        let first = if l == found.from.0 { found.from.1 } else { 0 };
        let last = if l == found.to.0 { found.to.1 + 1 } else { words.len() }.min(words.len());
        let Some(part) = words.get(first..last).filter(|p| !p.is_empty()) else { continue };
        let left = |w: &Word, i: usize| if (l, first + i) == found.from { w.x + w.w * found.start } else { w.x };
        let right = |w: &Word, i: usize| if (l, first + i) == found.to { w.x + w.w * found.end } else { w.x + w.w };
        let [mut x0, mut y0, mut x1, mut y1] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (i, w) in part.iter().enumerate() {
            (x0, y0) = (x0.min(left(w, i)), y0.min(w.y));
            (x1, y1) = (x1.max(right(w, i)), y1.max(w.y + w.h));
        }
        out.push([x0, y0, x1 - x0, y1 - y0]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pages, with a table of contents, links, a field and Helvetica.
    pub fn sample() -> Vec<u8> {
        let first = "BT /F 12 Tf 72 700 Td (Prazo de entrega:) Tj 0 -14 Td (trinta) Tj 60 0 Td (dias) Tj ET";
        let second = "BT /F 12 Tf 72 700 Td (Fim) Tj ET";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /Outlines 8 0 R /Names << /Dests << /Names [(fim) [4 0 R /Fit]] >> >> /AcroForm << /Fields [11 0 R] >> >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 595 842] /Resources << /Font << /F 7 0 R >> >> >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Annots [12 0 R 13 0 R 14 0 R] >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>".to_owned(),
            format!("<< /Length {} >>\nstream\n{first}\nendstream", first.len()),
            format!("<< /Length {} >>\nstream\n{second}\nendstream", second.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_owned(),
            "<< /First 9 0 R /Last 9 0 R /Count 2 >>".to_owned(),
            "<< /Title <FEFF0049006E00ED00630069006F> /Parent 8 0 R /Dest [3 0 R /Fit] /First 10 0 R /Last 10 0 R >>".to_owned(),
            "<< /Title (Fim) /Parent 9 0 R /A << /S /GoTo /D (fim) >> >>".to_owned(),
            "<< /FT /Tx /T (nome) >>".to_owned(),
            "<< /Type /Annot /Subtype /Link /Rect [72 690 172 712] /A << /S /URI /URI (https://example.com/) >> >>".to_owned(),
            "<< /Type /Annot /Subtype /Link /Rect [72 600 172 620] /Dest (fim) >>".to_owned(),
            "<< /Type /Annot /Subtype /Link /Rect [72 500 172 520] /A << /S /URI /URI (file:///c:/windows/notepad.exe) >> >>".to_owned(),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut places = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            places.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
        }
        let table = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1).bytes());
        out.extend(places.iter().flat_map(|p| format!("{p:010} 00000 n \n").into_bytes()));
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n", places.len() + 1).bytes());
        out
    }

    #[test]
    fn a_document_tells_its_words_links_and_contents() {
        if let Ok(to) = std::env::var("PDF_SAMPLE") {
            std::fs::write(to, sample()).unwrap();
        }
        let d = Document::from_bytes(sample(), None).unwrap();
        assert_eq!((d.len(), d.has_form()), (2, true));
        let text = d.words(0);
        assert_eq!(text.all(), "Prazo de entrega:\r\ntrinta dias");
        let first = &text.lines[0][0];
        assert!((first.x - 72.).abs() < 0.1 && first.y < 142. && first.y + first.h > 142. && (25.0..40.).contains(&first.w), "{first:?}");
        let heading = |title: &str, depth, page| Heading { title: title.into(), depth, page: Some(page) };
        assert_eq!(d.headings(), [heading("Início", 0, 0), heading("Fim", 1, 1)]);
        assert_eq!(d.links(0), [
            Link { at: [72., 130., 100., 22.], to: Target::Address("https://example.com/".into()) },
            Link { at: [72., 222., 100., 20.], to: Target::Page(1) },
        ]);
        assert!(d.words(9).is_empty() && d.links(9).is_empty());
        assert!(Document::from_bytes(b"nothing".to_vec(), None).is_err());
    }

    #[test]
    fn a_text_is_found_over_the_end_of_a_line() {
        let word = |t: &str, x: f32, y: f32| Word { text: t.into(), x, y, w: 10., h: 5. };
        let text = Text { lines: vec![vec![word("Prazo", 0., 0.), word("de", 12., 0.)], vec![word("Entrega", 0., 9.), word("já", 12., 9.)]], spaced: true };
        let found = find(&text, "DE  entrega");
        assert_eq!(found, [Found { from: (0, 1), to: (1, 0), start: 0., end: 1. }]);
        assert_eq!(boxes(&text, found[0]), [[12., 0., 10., 5.], [0., 9., 10., 5.]]);
        let part = find(&text, "ra");
        assert_eq!(boxes(&text, part[0]), [[2., 0., 4., 5.]]);
        assert_eq!(find(&text, "JA").len(), 1);
        assert_eq!((find(&text, " ").len(), find(&text, "x").len(), find(&Text::default(), "a").len()), (0, 0, 0));
    }
}
