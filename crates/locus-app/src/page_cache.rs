//! Rendered page bitmaps, held within a memory budget.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use gpui::RenderImage;

/// About 25 pages at 100% zoom on a Retina display.
const BUDGET_BYTES: usize = 220 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PageKey {
    pub paper_id: String,
    pub page_idx: usize,
    pub zoom_pct: u32,
}

#[derive(Default)]
pub struct PageCache {
    images: HashMap<PageKey, (Arc<RenderImage>, usize)>,
    /// Oldest first.
    order: VecDeque<PageKey>,
    in_flight: HashSet<PageKey>,
    bytes: usize,
    /// Evicted images still hold GPU memory until the window drops them.
    evicted: Vec<Arc<RenderImage>>,
}

impl PageCache {
    /// Reserve `key` for rendering. False if it is already drawn or being drawn.
    pub fn begin(&mut self, key: &PageKey) -> bool {
        !self.images.contains_key(key) && self.in_flight.insert(key.clone())
    }

    /// Finish what `begin` started. `None` means the page could not be drawn.
    pub fn finish(&mut self, key: PageKey, image: Option<(Arc<RenderImage>, usize)>) {
        self.in_flight.remove(&key);
        let Some((image, bytes)) = image else {
            return;
        };
        self.bytes += bytes;
        self.order.push_back(key.clone());
        if let Some((old, old_bytes)) = self.images.insert(key, (image, bytes)) {
            self.bytes -= old_bytes;
            self.evicted.push(old);
        }
        while self.bytes > BUDGET_BYTES && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((old, old_bytes)) = self.images.remove(&oldest) {
                self.bytes -= old_bytes;
                self.evicted.push(old);
            }
        }
    }

    /// Keep a page drawn ahead of time, unless that page is already here.
    pub fn seed(&mut self, key: PageKey, image: (Arc<RenderImage>, usize)) {
        if !self.images.contains_key(&key) {
            self.finish(key, Some(image));
        }
    }

    /// The page at this zoom, or at any other zoom so that zooming never flashes blank.
    pub fn get(&self, key: &PageKey) -> Option<Arc<RenderImage>> {
        let any_zoom = || {
            self.images
                .iter()
                .filter(|(k, _)| k.paper_id == key.paper_id && k.page_idx == key.page_idx)
                .min_by_key(|(k, _)| k.zoom_pct.abs_diff(key.zoom_pct))
                .map(|(_, v)| v)
        };
        self.images
            .get(key)
            .or_else(any_zoom)
            .map(|(image, _)| image.clone())
    }

    pub fn take_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }
}

#[cfg(test)]
mod tests {
    use gpui::RenderImage;

    use super::*;

    fn key(page_idx: usize, zoom_pct: u32) -> PageKey {
        PageKey {
            paper_id: "p".into(),
            page_idx,
            zoom_pct,
        }
    }

    fn image() -> Arc<RenderImage> {
        Arc::new(RenderImage::new(Vec::new()))
    }

    #[test]
    fn renders_each_page_once_and_reuses_other_zoom_levels() {
        let mut cache = PageCache::default();
        assert!(cache.begin(&key(0, 100)));
        assert!(!cache.begin(&key(0, 100)), "already being drawn");
        let drawn = image();
        cache.finish(key(0, 100), Some((drawn.clone(), 10)));
        assert!(!cache.begin(&key(0, 100)));
        assert!(Arc::ptr_eq(&cache.get(&key(0, 150)).unwrap(), &drawn));
        assert!(cache.get(&key(1, 100)).is_none());

        assert!(cache.begin(&key(1, 100)));
        cache.finish(key(1, 100), None);
        assert!(cache.begin(&key(1, 100)), "a failed page can be retried");
    }

    #[test]
    fn evicts_the_oldest_pages_over_budget() {
        let mut cache = PageCache::default();
        for page in 0..3 {
            cache.finish(key(page, 100), Some((image(), BUDGET_BYTES / 2)));
        }
        assert!(cache.get(&key(0, 100)).is_none());
        assert!(cache.get(&key(2, 100)).is_some());
        assert_eq!(cache.take_evicted().len(), 1);
    }
}
