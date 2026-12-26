//! Opens, reads, recognizes and draws PDFs, always off the main thread.
//!
//! The selected paper loads first and shows page 1 as soon as the file is parsed. When its text
//! is ready, nearby papers are read one at a time.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui::{Context, RenderImage};
use image::{Frame, RgbaImage};
use locus_core::{LocusStore, StoredOcrWord, scan_document_flags};
use locus_pdf::{ExtractedDocument, PageText, PdfDocument, PdfError, ocr_page_bitmap};

use crate::app::LocusApp;
use crate::page_cache::PageKey;
use crate::page_layout::PageLayout;
use crate::workspace::{OcrProgress, PdfState};

/// How many papers on each side of the selection stay in memory.
const WARM_RADIUS: usize = 20;
/// Pages with less text than this are treated as images, as `locus_pdf::ocr_document` does.
const MIN_NATIVE_CHARS: usize = 40;
const OCR_SCALE: f32 = 2.0;

/// The words recognized on each scanned page, by page index.
pub type OcrPages = Vec<(usize, Vec<StoredOcrWord>)>;

impl LocusApp {
    /// Load the selected paper, then its neighbors.
    pub fn load_papers(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &mut self.workspace else {
            return;
        };
        ws.release_distant(WARM_RADIUS);
        match ws.current().map(|e| (&e.pdf, e.paper.id.clone())) {
            Some((PdfState::Unloaded, id)) => self.open_pdf(id, cx),
            Some((PdfState::Opening | PdfState::Extracting { .. }, _)) => {}
            Some((
                PdfState::Ready { .. } | PdfState::Error(_) | PdfState::Unlinked | PdfState::Missing,
                _,
            ))
            | None => {
                self.warm_next(cx);
            }
        }
    }

    fn warm_next(&mut self, cx: &mut Context<Self>) {
        let busy = self.workspace.as_ref().is_none_or(|ws| {
            ws.papers
                .iter()
                .any(|e| matches!(e.pdf, PdfState::Opening | PdfState::Extracting { .. }))
        });
        let next = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.next_to_warm(WARM_RADIUS))
            .map(String::from);
        if let Some(id) = next.filter(|_| !busy) {
            self.open_pdf(id, cx);
        }
    }

    pub fn retry_pdf(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self.current_mut()
            && !matches!(entry.pdf, PdfState::Unlinked | PdfState::Missing)
        {
            entry.pdf = PdfState::Unloaded;
        }
        self.load_papers(cx);
        cx.notify();
    }

    fn open_pdf(&mut self, paper_id: String, cx: &mut Context<Self>) {
        let Some(entry) = self.paper_mut(&paper_id) else {
            return;
        };
        entry.pdf = PdfState::Opening;
        let path = PathBuf::from(&entry.paper.file_path);

        cx.spawn(async move |this, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move { PdfDocument::open(&path) })
                .await;
            let _ = this.update(cx, |this, cx| match opened {
                Ok(pdf) => this.read_opened_pdf(paper_id, pdf, cx),
                Err(e) => {
                    this.set_pdf(&paper_id, PdfState::Error(describe_pdf_error(&e)), cx);
                    this.load_papers(cx);
                }
            });
        })
        .detach();
    }

    /// Show an opened document's pages, then read its text.
    pub fn read_opened_pdf(&mut self, paper_id: String, pdf: PdfDocument, cx: &mut Context<Self>) {
        self.correct_page_count(&paper_id, pdf.page_count() as u32, cx);
        self.set_pdf(&paper_id, PdfState::Extracting { pdf: pdf.clone() }, cx);
        if self.is_current(&paper_id) {
            self.draw_visible_pages(cx);
        }
        let Some(flags) = self.workspace.as_ref().map(|ws| ws.flags.clone()) else {
            return;
        };
        let store = self.store.clone();

        cx.spawn(async move |this, cx| {
            let source = pdf.clone();
            let scanned_for = flags.clone();
            let id = paper_id.clone();
            let (text, from_ocr, hits) = cx
                .background_executor()
                .spawn(async move {
                    let (text, from_ocr) = read_text(&store, &id, &source);
                    let hits = scan_document_flags(&text, &flags);
                    (Arc::new(text), from_ocr, hits)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let flags_changed = this
                    .workspace
                    .as_ref()
                    .is_some_and(|ws| ws.flags != scanned_for);
                if let Some(entry) = this.paper_mut(&paper_id) {
                    entry.flag_hits = hits;
                }
                this.set_pdf(&paper_id, PdfState::ready(pdf, text, from_ocr), cx);
                if flags_changed {
                    this.rescan_flags(cx);
                }
                this.load_papers(cx);
            });
        })
        .detach();
    }

    fn correct_page_count(&mut self, paper_id: &str, count: u32, cx: &mut Context<Self>) {
        let known = self.paper_mut(paper_id).map(|e| e.paper.page_count);
        if known.is_none_or(|known| known == count) {
            return;
        }
        let result = self
            .store
            .update_paper_metadata(paper_id, None, Some(count));
        self.saved(result, cx);
        if let Some(entry) = self.paper_mut(paper_id) {
            entry.paper.page_count = count;
        }
    }

    pub fn set_pdf(&mut self, paper_id: &str, state: PdfState, cx: &mut Context<Self>) {
        let failed = matches!(state, PdfState::Error(_));
        if let Some(entry) = self.paper_mut(paper_id) {
            entry.pdf = state;
        }
        if self.is_current(paper_id) {
            if failed && self.bench.enabled {
                self.finish_bench(None, cx);
            }
            self.refresh_find(cx);
        }
        cx.notify();
    }

    /// Find the flags again in every paper whose text is in memory. Others are scanned when read.
    pub fn rescan_flags(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        self.flag_scan += 1;
        let scan = self.flag_scan;
        let flags = ws.flags.clone();
        let papers: Vec<(String, Arc<ExtractedDocument>)> = ws
            .papers
            .iter()
            .filter_map(|e| Some((e.paper.id.clone(), e.pdf.text()?.clone())))
            .collect();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    papers
                        .into_iter()
                        .map(|(id, text)| (id, scan_document_flags(&text, &flags)))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.flag_scan != scan {
                    return;
                }
                for (id, hits) in found {
                    if let Some(entry) = this.paper_mut(&id) {
                        entry.flag_hits = hits;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Recognize the text of the selected paper's scanned pages.
    pub fn run_ocr(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.current_mut() else {
            return;
        };
        let PdfState::Ready { pdf, text, .. } = &entry.pdf else {
            return;
        };
        if entry.ocr.is_some() {
            return;
        }
        let (pdf, text) = (pdf.clone(), text.clone());
        let paper_id = entry.paper.id.clone();
        entry.ocr = Some(OcrProgress {
            done: 0,
            total: pages_without_text(&text).len(),
        });
        let flags = self
            .workspace
            .as_ref()
            .map(|ws| ws.flags.clone())
            .unwrap_or_default();
        cx.notify();

        let (progress, mut updates) = tokio::sync::mpsc::unbounded_channel();
        let source = pdf.clone();
        let (store, id) = (self.store.clone(), paper_id.clone());
        let work = cx.background_executor().spawn(async move {
            recognize_pages(&source, &text, |done| {
                let _ = progress.send(done);
            })
            .map(|(text, words)| {
                let hits = scan_document_flags(&text, &flags);
                let saved = store.save_paper_ocr_pages(&id, &words);
                (Arc::new(text), hits, saved)
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(done) = updates.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(entry) = this.paper_mut(&paper_id)
                        && let Some(ocr) = &mut entry.ocr
                    {
                        ocr.done = done;
                        cx.notify();
                    }
                });
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(entry) = this.paper_mut(&paper_id) else {
                    return;
                };
                entry.ocr = None;
                match result {
                    Ok((text, hits, saved)) => {
                        entry.flag_hits = hits;
                        let found = text.pages.iter().any(|page| page.char_count() > 0);
                        this.set_pdf(&paper_id, PdfState::ready(pdf, text, true), cx);
                        let result = if found {
                            "Text recognized"
                        } else {
                            "No readable text found in this scan"
                        };
                        if this.saved(saved, cx).is_some() {
                            this.notice(result, cx);
                        }
                    }
                    Err(e) => this.notice(format!("Couldn't recognize the text. {e}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Page geometry for the selected paper. A paper still opening gets one blank page.
    pub fn page_layout(&self) -> PageLayout {
        let dims = self
            .current()
            .and_then(|e| e.pdf.document())
            .map_or(&[(0.0, 0.0)][..], |pdf| pdf.all_page_dimensions());
        PageLayout::new(dims, self.page_width())
    }

    /// Start drawing the pages in and around the viewport that are not drawn yet.
    pub fn draw_visible_pages(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.current() else {
            return;
        };
        let Some(pdf) = entry.pdf.document().cloned() else {
            return;
        };
        let paper_id = entry.paper.id.clone();
        let layout = self.page_layout();
        let (top, bottom) = self.viewport_y();
        let zoom_pct = self.drawn_zoom_pct;
        let target_w = self.page_width_at(zoom_pct) * self.scale_factor;

        for page_idx in layout.near(top, bottom) {
            let key = PageKey {
                paper_id: paper_id.clone(),
                page_idx,
                zoom_pct,
            };
            let Some((page_w, _)) = pdf.page_dimensions(page_idx) else {
                continue;
            };
            if !self.pages.begin(&key) {
                continue;
            }
            let scale = (target_w / page_w.max(1.0)).clamp(0.5, 4.0);
            let pdf = pdf.clone();
            cx.spawn(async move |this, cx| {
                let image = cx
                    .background_executor()
                    .spawn(async move { draw_page(&pdf, page_idx, scale) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let drawn = image.is_some();
                    this.pages.finish(key.clone(), image);
                    if drawn {
                        this.record_page_drawn(&key, cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Timing for the `LOCUS_GPUI_METRICS` line and `--bench`, which opens one paper, switches
    /// to the next, reports both, and quits.
    fn record_page_drawn(&mut self, key: &PageKey, cx: &mut Context<Self>) {
        if key.page_idx != 0 {
            return;
        }
        if self.bench.first_page_ms.is_none() {
            let first_page_ms = self.bench.process_start.elapsed().as_millis();
            self.bench.first_page_ms = Some(first_page_ms);
            eprintln!(
                "LOCUS_GPUI_METRICS window_up_ms={} first_page_ms={first_page_ms}",
                self.bench.window_up_ms
            );
            if self.bench.enabled {
                let Some(ws) = &self.workspace else {
                    return;
                };
                let next = (ws.selected + 1) % ws.papers.len();
                if next == ws.selected {
                    self.finish_bench(None, cx);
                } else {
                    let id = ws.papers[next].paper.id.clone();
                    self.bench.switch = Some((id, Instant::now()));
                    self.select_paper(next, cx);
                }
            }
            return;
        }
        if let Some((_, started)) = self
            .bench
            .switch
            .take_if(|(paper_id, _)| *paper_id == key.paper_id)
        {
            self.finish_bench(Some(started.elapsed().as_millis()), cx);
        }
    }

    /// Print what was measured and quit. A paper that can't be drawn leaves numbers out.
    pub fn finish_bench(&self, switch_ms: Option<u128>, cx: &mut Context<Self>) {
        let mut line = format!("STARTUP_MS={}", self.bench.window_up_ms);
        if let Some(ms) = self.bench.first_page_ms {
            line += &format!(" FIRST_PAGE_MS={ms}");
        }
        if let Some(ms) = switch_ms {
            line += &format!(" SWITCH_PAPER_MS={ms}");
        }
        eprintln!("{line}");
        cx.quit();
    }
}

pub fn draw_page(pdf: &PdfDocument, idx: usize, scale: f32) -> Option<(Arc<RenderImage>, usize)> {
    let bitmap = pdf.render_page(idx, scale).ok()?;
    let bytes = bitmap.rgba.len();
    let mut bgra = bitmap.to_bgra();
    white_to_transparent(&mut bgra);
    let pixels = RgbaImage::from_raw(bitmap.width, bitmap.height, bgra)?;
    Some((Arc::new(RenderImage::new(vec![Frame::new(pixels)])), bytes))
}

/// Turn an opaque page into its ink alone, which looks the same over white paper. Highlights can
/// then sit between paper and ink, where they never fade the words they mark.
fn white_to_transparent(bgra: &mut [u8]) {
    for pixel in bgra.as_chunks_mut::<4>().0 {
        let [b, g, r, alpha] = pixel;
        let ink = 255 - *b.min(g).min(r);
        *alpha = ink;
        if ink == 0 || ink == 255 {
            continue;
        }
        let paper = u16::from(255 - ink);
        for channel in [b, g, r] {
            *channel = ((u16::from(*channel) - paper) * 255 / u16::from(ink)) as u8;
        }
    }
}

fn pages_without_text(text: &ExtractedDocument) -> Vec<usize> {
    text.pages
        .iter()
        .enumerate()
        .filter(|(_, page)| page.char_count() < MIN_NATIVE_CHARS)
        .map(|(idx, _)| idx)
        .collect()
}

/// The paper's text and whether any of it was recognized before and saved. Saved pages that
/// can't be read are left out, so the paper is offered for recognition again.
pub fn read_text(
    store: &LocusStore,
    paper_id: &str,
    pdf: &PdfDocument,
) -> (ExtractedDocument, bool) {
    let text = pdf.extract_document();
    let recognized = store.load_paper_ocr_pages(paper_id).unwrap_or_default();
    if recognized.is_empty() {
        return (text, false);
    }
    let mut pages = text.pages;
    for (idx, words) in recognized {
        if let Some(page) = pages.get_mut(idx) {
            *page = PageText::from_ocr_words(words.into_iter().map(Into::into).collect());
        }
    }
    (ExtractedDocument::from_pages(pages), true)
}

/// `locus_pdf::ocr_document`, one page at a time so progress can be shown, and with the words to
/// save. `on_page` gets the number of pages finished.
pub fn recognize_pages(
    pdf: &PdfDocument,
    text: &ExtractedDocument,
    mut on_page: impl FnMut(usize),
) -> Result<(ExtractedDocument, OcrPages), PdfError> {
    let mut pages = text.pages.clone();
    let mut recognized = OcrPages::new();
    for (done, idx) in pages_without_text(text).into_iter().enumerate() {
        let bitmap = pdf.render_page(idx, OCR_SCALE)?;
        let words = ocr_page_bitmap(&bitmap)?;
        recognized.push((idx, words.iter().map(StoredOcrWord::from).collect()));
        pages[idx] = PageText::from_ocr_words(words);
        on_page(done + 1);
    }
    Ok((ExtractedDocument::from_pages(pages), recognized))
}

pub fn describe_pdf_error(error: &PdfError) -> String {
    match error {
        PdfError::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "This PDF was moved or deleted.".into()
        }
        PdfError::Io(_) => "This PDF can't be read.".into(),
        PdfError::PasswordProtected => "This PDF needs a password.".into(),
        _ => "This file isn't a readable PDF.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::white_to_transparent;

    #[test]
    fn ink_over_white_paper_looks_like_the_original_page() {
        let page = [
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [128, 128, 128, 255],
            [10, 200, 90, 255],
            [254, 255, 250, 255],
        ];
        let mut ink = page.as_flattened().to_vec();
        white_to_transparent(&mut ink);
        assert_eq!(ink[3], 0, "paper is see-through");
        assert_eq!(ink[7], 255, "black stays solid");
        for (original, drawn) in page.iter().zip(ink.as_chunks::<4>().0) {
            let alpha = f32::from(drawn[3]) / 255.0;
            for c in 0..3 {
                let shown = f32::from(drawn[c]) * alpha + 255.0 * (1.0 - alpha);
                assert!((shown - f32::from(original[c])).abs() <= 1.0);
            }
        }
    }
}
