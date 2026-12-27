//! Where each page stands, one under the other.

pub const GAP: f32 = 12.;
pub const PAD: f32 = 16.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// As wide as the window.
    Width,
    /// A whole page.
    Page,
    Times(f32),
}

pub const LEAST: f32 = 0.25;
pub const MOST: f32 = 5.;
/// A small page is not blown up to fill a large window.
const FILL: f32 = 2.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// How many times its real size a page is shown.
    pub zoom: f32,
    /// Left, top, width, height.
    pub pages: Vec<[f32; 4]>,
    pub width: f32,
    pub height: f32,
}

impl Layout {
    pub fn new(sizes: &[(f32, f32)], zoom: Zoom, room: (f32, f32)) -> Self {
        let widest = sizes.iter().fold(1f32, |w, s| w.max(s.0));
        let tallest = sizes.iter().fold(1f32, |h, s| h.max(s.1));
        let across = (room.0 - 2. * PAD) / widest;
        let k = match zoom {
            Zoom::Width => across.min(FILL),
            Zoom::Page => across.min((room.1 - 2. * PAD) / tallest).min(FILL),
            Zoom::Times(k) => k,
        }
        .clamp(LEAST, MOST);
        let width = room.0.max(widest * k + 2. * PAD);
        let mut top = PAD;
        let pages = sizes.iter().map(|(w, h)| {
            let (w, h) = ((w * k).round(), (h * k).round());
            let at = [((width - w) / 2.).round(), top, w, h];
            top += h + GAP;
            at
        });
        let pages: Vec<_> = pages.collect();
        Self { zoom: k, pages, width, height: top - GAP + PAD }
    }

    /// The page at a height, or the one above it when it is between two.
    pub fn at(&self, y: f32) -> usize {
        self.pages.partition_point(|p| p[1] <= y).saturating_sub(1)
    }

    /// A height as a page and how far down it that is, which holds for any zoom.
    pub fn mark(&self, y: f32) -> (usize, f32) {
        let page = self.at(y);
        self.pages.get(page).map_or((0, 0.), |p| (page, (y - p[1]) / p[3].max(1.)))
    }

    pub fn find(&self, (page, share): (usize, f32)) -> f32 {
        self.pages.get(page).map_or(0., |p| p[1] + share * p[3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_fill_the_width_and_keep_their_place() {
        let sizes = [(100., 200.), (50., 100.), (100., 200.)];
        let l = Layout::new(&sizes, Zoom::Width, (182., 300.));
        assert_eq!((l.zoom, l.width), (1.5, 182.));
        assert_eq!(l.pages, [[16., 16., 150., 300.], [54., 328., 75., 150.], [16., 490., 150., 300.]]);
        assert_eq!(l.height, 806.);
        assert_eq!([0., 16., 320., 328., 5000.].map(|y| l.at(y)), [0, 0, 0, 1, 2]);
        let large = Layout::new(&sizes, Zoom::Times(3.), (182., 300.));
        assert_eq!(large.width, 332.);
        assert_eq!(large.find(l.mark(403.)), large.pages[1][1] + 150.);
        assert_eq!(Layout::new(&sizes, Zoom::Page, (500., 332.)).zoom, 1.5);
        assert_eq!(Layout::new(&[], Zoom::Width, (500., 300.)).at(10.), 0);
    }
}
