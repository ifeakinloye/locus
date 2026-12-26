//! Where each page sits in the scrolling PDF column. Pure geometry, in unscrolled pixels.

use std::ops::RangeInclusive;

use locus_pdf::NormPoint;

pub const PAGE_GAP: f32 = 16.0;
pub const PAGE_PAD_Y: f32 = 20.0;
/// Leaves room to scroll the last lines clear of the decision island.
pub const PAGE_PAD_BOTTOM: f32 = 88.0;
/// US Letter, used until a page's real size is known.
const FALLBACK_ASPECT: f32 = 792.0 / 612.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageBox {
    pub top: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageLayout {
    pub page_w: f32,
    pub pages: Vec<PageBox>,
}

impl PageLayout {
    pub fn new(dims: &[(f32, f32)], page_w: f32) -> Self {
        let mut top = PAGE_PAD_Y;
        let pages = dims
            .iter()
            .map(|&(w, h)| {
                let aspect = if w > 0.0 { h / w } else { FALLBACK_ASPECT };
                let page = PageBox {
                    top,
                    height: page_w * aspect,
                };
                top += page.height + PAGE_GAP;
                page
            })
            .collect();
        Self { page_w, pages }
    }

    /// The page at `y`. A `y` in the gap below a page belongs to the next page.
    pub fn page_at(&self, y: f32) -> usize {
        self.pages
            .partition_point(|p| p.top + p.height < y)
            .min(self.pages.len().saturating_sub(1))
    }

    /// Pages to draw for a viewport, plus one on each side so scrolling never shows a blank page.
    pub fn near(&self, top: f32, bottom: f32) -> RangeInclusive<usize> {
        let last = self.pages.len().saturating_sub(1);
        self.page_at(top).saturating_sub(1)..=(self.page_at(bottom) + 1).min(last)
    }

    /// The page and position under a point, where `x` counts from the page's left edge.
    pub fn locate(&self, x: f32, y: f32) -> Option<(usize, NormPoint)> {
        let idx = self.page_at(y);
        let page = self.pages.get(idx)?;
        let inside =
            (0.0..=self.page_w).contains(&x) && (page.top..=page.top + page.height).contains(&y);
        inside.then(|| (idx, self.normalize(page, x, y)))
    }

    /// Like `locate`, but pulls points outside the page onto its nearest edge. A drag that
    /// leaves the page still selects to the end of the line.
    pub fn locate_on(&self, idx: usize, x: f32, y: f32) -> Option<NormPoint> {
        Some(self.normalize(self.pages.get(idx)?, x, y))
    }

    fn normalize(&self, page: &PageBox, x: f32, y: f32) -> NormPoint {
        NormPoint {
            x: (x / self.page_w).clamp(0.0, 1.0),
            y: ((y - page.top) / page.height).clamp(0.0, 1.0),
        }
    }

    /// The unscrolled `y` of a spot `fraction` of the way down page `idx`.
    pub fn y_of(&self, idx: usize, fraction: f32) -> f32 {
        self.pages
            .get(idx)
            .map_or(0.0, |p| p.top + p.height * fraction)
    }

    /// The inverse of `y_of`, used to keep the same line in place while zooming.
    pub fn anchor_at(&self, y: f32) -> (usize, f32) {
        let idx = self.page_at(y);
        let fraction = self
            .pages
            .get(idx)
            .map_or(0.0, |p| ((y - p.top) / p.height).clamp(0.0, 1.0));
        (idx, fraction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three square pages, 100 px wide: tops at 20, 136 and 252.
    fn layout() -> PageLayout {
        PageLayout::new(&[(50.0, 50.0); 3], 100.0)
    }

    #[test]
    fn finds_the_page_at_a_scroll_position() {
        let l = layout();
        assert_eq!(l.page_at(0.0), 0);
        assert_eq!(l.page_at(120.0), 0);
        assert_eq!(l.page_at(124.0), 1);
        assert_eq!(l.page_at(9_999.0), 2);
        assert_eq!(l.near(0.0, 90.0), 0..=1);
        assert_eq!(l.near(140.0, 200.0), 0..=2);
    }

    #[test]
    fn maps_points_to_normalized_page_positions() {
        let l = layout();
        let (page, p) = l.locate(25.0, 186.0).unwrap();
        assert_eq!((page, p.x, p.y), (1, 0.25, 0.5));
        assert!(l.locate(25.0, 128.0).is_none(), "the gap is not on a page");
        assert!(l.locate(-1.0, 186.0).is_none());
        let p = l.locate_on(1, 500.0, 9_999.0).unwrap();
        assert_eq!((p.x, p.y), (1.0, 1.0));
    }

    #[test]
    fn anchors_survive_a_zoom() {
        let before = layout();
        let after = PageLayout::new(&[(50.0, 50.0); 3], 200.0);
        let (idx, fraction) = before.anchor_at(161.0);
        assert_eq!((idx, fraction), (1, 0.25));
        assert_eq!(after.y_of(idx, fraction), 20.0 + 200.0 + 16.0 + 50.0);
    }

    #[test]
    fn a_document_without_pages_is_harmless() {
        let l = PageLayout::new(&[], 100.0);
        assert_eq!(l.page_at(50.0), 0);
        assert!(l.locate(1.0, 1.0).is_none());
        assert_eq!(l.y_of(0, 0.5), 0.0);
    }
}
