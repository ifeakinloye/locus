//! Deterministic document chunking and strict quote verification backed by `PageText`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::text::{NormRect, OcrWord, PageText, normalize_for_matching};

/// Target maximum characters per chunk before splitting at a line boundary.
const TARGET_CHUNK_CHARS: usize = 2200;

/// A contiguous slice of a page's positioned runs exposed to the AI prompt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfChunk {
    /// Stable identifier such as `"p1_c1"`.
    pub id: String,
    /// 1-based page number.
    pub page: u32,
    /// Readable text extracted from `run_start..run_end`.
    pub text: String,
    /// Start run index (inclusive) inside `PageText`.
    pub run_start: usize,
    /// End run index (exclusive) inside `PageText`.
    pub run_end: usize,
}

/// A quote that passed strict verification against a specific chunk and carries its exact highlight boxes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifiedQuote {
    pub chunk_id: String,
    pub page: u32,
    pub quote: String,
    pub rects: Vec<NormRect>,
}

/// A full-document search match with page coordinates and a centered context snippet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub page: u32,
    pub page_index: usize,
    pub rects: Vec<NormRect>,
    pub snippet: String,
    pub match_index: usize,
}

/// Summary of whether an extracted PDF appears to be scanned or image-only.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScanCheck {
    pub is_likely_scanned: bool,
    pub avg_chars_per_page: f32,
    pub empty_pages: usize,
}

/// Why a quote citation was rejected (returned to the model so it can retry accurately).
#[derive(Clone, Debug, PartialEq, Eq, Error, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum QuoteRejection {
    #[error("unknown chunk_id '{chunk_id}'; valid chunk IDs look like 'p1_c1' (document has {chunk_count} chunks)")]
    InvalidChunk {
        chunk_id: String,
        chunk_count: usize,
    },
    #[error("quote is too short to verify unambiguously (provide at least 2 words or 8 characters)")]
    QuoteTooShort,
    #[error("quote was not found in '{cited_chunk_id}' (page {cited_page}), but it appears in '{found_chunk_id}' (page {found_page}); retry with chunk_id '{found_chunk_id}'")]
    WrongChunk {
        cited_chunk_id: String,
        cited_page: u32,
        found_chunk_id: String,
        found_page: u32,
    },
    #[error("verbatim quote not found in chunk '{chunk_id}' (page {page}); copy an exact contiguous span from the chunk without paraphrasing or ellipsis")]
    NotFoundInChunk { chunk_id: String, page: u32 },
}

/// Full extracted document: positioned `PageText` for every page plus deterministic chunks.
#[derive(Clone, Debug, Default)]
pub struct ExtractedDocument {
    pub pages: Vec<PageText>,
    pub chunks: Vec<PdfChunk>,
}

impl ExtractedDocument {
    /// Build an `ExtractedDocument` from per-page `PageText` layers.
    pub fn from_pages(pages: Vec<PageText>) -> Self {
        let chunks = build_chunks(&pages);
        Self { pages, chunks }
    }

    /// Replace a page's text layer with OCR word boxes (for scanned pages) and rebuild chunks.
    pub fn set_ocr_page(&mut self, page_idx: usize, words: Vec<OcrWord>) {
        if page_idx >= self.pages.len() {
            self.pages.resize_with(page_idx + 1, PageText::default);
        }
        self.pages[page_idx] = PageText::from_ocr_words(words);
        self.chunks = build_chunks(&self.pages);
    }

    /// Total number of pages.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Total number of non-whitespace characters across all pages.
    pub fn total_chars(&self) -> usize {
        self.chunks.iter().map(|c| c.text.len()).sum()
    }

    /// Format the entire paper text with chunk markers for the AI prompt.
    pub fn prompt_text(&self) -> String {
        let mut out = String::new();
        for chunk in &self.chunks {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!("[CHUNK {} | Page {}]\n", chunk.id, chunk.page));
            out.push_str(&chunk.text);
        }
        out
    }

    /// Look up a chunk by ID.
    pub fn chunk(&self, chunk_id: &str) -> Option<&PdfChunk> {
        self.chunks.iter().find(|c| c.id == chunk_id)
    }

    /// Search every page case-insensitively with whitespace and hyphenation normalization.
    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let mut hits = Vec::new();
        for (page_index, page_text) in self.pages.iter().enumerate() {
            let page = (page_index + 1) as u32;
            for (rects, snippet) in page_text.search(query) {
                let match_index = hits.len();
                hits.push(SearchHit {
                    page,
                    page_index,
                    rects,
                    snippet,
                    match_index,
                });
            }
        }
        hits
    }

    /// Check whether this document is likely scanned or image-only based on extracted character density.
    pub fn check_if_scanned(&self) -> ScanCheck {
        let page_count = self.pages.len();
        if page_count == 0 {
            return ScanCheck {
                is_likely_scanned: false,
                avg_chars_per_page: 0.0,
                empty_pages: 0,
            };
        }

        let mut total_chars = 0usize;
        let mut empty_pages = 0usize;
        for page in &self.pages {
            let count = page.char_count();
            total_chars += count;
            if count < 20 {
                empty_pages += 1;
            }
        }

        let avg_chars_per_page = total_chars as f32 / page_count as f32;
        let is_likely_scanned = avg_chars_per_page < 80.0 || empty_pages * 2 > page_count;
        ScanCheck {
            is_likely_scanned,
            avg_chars_per_page,
            empty_pages,
        }
    }

    /// Strictly verify that `quote` occurs verbatim (modulo extraction normalization:
    /// whitespace, cross-line hyphenation, ligatures, quote marks, and dashes) inside `chunk_id`.
    /// No partial-match pass is performed.
    pub fn verify_quote(&self, chunk_id: &str, quote: &str) -> Result<VerifiedQuote, QuoteRejection> {
        let trimmed_id = chunk_id.trim();
        let Some(chunk) = self.chunk(trimmed_id) else {
            return Err(QuoteRejection::InvalidChunk {
                chunk_id: trimmed_id.to_string(),
                chunk_count: self.chunks.len(),
            });
        };

        let trimmed_quote = quote.trim();
        let word_count = trimmed_quote.split_whitespace().count();
        let norm_key = normalize_for_matching(trimmed_quote);
        if norm_key.chars().count() < 8 && word_count < 2 {
            return Err(QuoteRejection::QuoteTooShort);
        }

        let page_idx = (chunk.page as usize).saturating_sub(1);
        if let Some(page_text) = self.pages.get(page_idx) {
            if let Some(matched) =
                page_text.locate_in_runs(trimmed_quote, chunk.run_start..chunk.run_end)
            {
                if !matched.rects.is_empty() {
                    return Ok(VerifiedQuote {
                        chunk_id: chunk.id.clone(),
                        page: chunk.page,
                        quote: trimmed_quote.to_string(),
                        rects: matched.rects,
                    });
                }
            }
        }

        // Check if the quote exists verbatim in a different chunk so we can give an actionable retry hint.
        for other in &self.chunks {
            if other.id == chunk.id {
                continue;
            }
            let other_page_idx = (other.page as usize).saturating_sub(1);
            if let Some(other_pt) = self.pages.get(other_page_idx) {
                if other_pt
                    .locate_in_runs(trimmed_quote, other.run_start..other.run_end)
                    .is_some()
                {
                    return Err(QuoteRejection::WrongChunk {
                        cited_chunk_id: chunk.id.clone(),
                        cited_page: chunk.page,
                        found_chunk_id: other.id.clone(),
                        found_page: other.page,
                    });
                }
            }
        }

        Err(QuoteRejection::NotFoundInChunk {
            chunk_id: chunk.id.clone(),
            page: chunk.page,
        })
    }
}

fn build_chunks(pages: &[PageText]) -> Vec<PdfChunk> {
    let mut chunks = Vec::new();

    for (page_idx, page) in pages.iter().enumerate() {
        let page_num = (page_idx + 1) as u32;
        if page.is_empty() {
            continue;
        }

        let total_runs = page.run_count();
        let full_text = page.text();
        if full_text.len() <= TARGET_CHUNK_CHARS {
            chunks.push(PdfChunk {
                id: format!("p{page_num}_c1"),
                page: page_num,
                text: full_text,
                run_start: 0,
                run_end: total_runs,
            });
            continue;
        }

        // Split long pages cleanly at line breaks so no word is cut across chunks.
        let mut chunk_num = 1u32;
        let mut start = 0usize;
        let mut approx_chars = 0usize;

        for i in 0..total_runs {
            approx_chars += page.runs[i].text.len();
            let is_last = i + 1 == total_runs;
            let at_line_end = !is_last
                && page.runs[i].text != " "
                && page.runs[i + 1].text != " "
                && (page.runs[i + 1].rect.center_y() - page.runs[i].rect.center_y()).abs()
                    > page.runs[i].rect.h.max(page.runs[i + 1].rect.h).max(0.001) * 0.6;

            if is_last || (approx_chars >= TARGET_CHUNK_CHARS && at_line_end) {
                let end = i + 1;
                let text = page.text_for_runs(start..end);
                if !text.trim().is_empty() {
                    chunks.push(PdfChunk {
                        id: format!("p{page_num}_c{chunk_num}"),
                        page: page_num,
                        text,
                        run_start: start,
                        run_end: end,
                    });
                    chunk_num += 1;
                }
                start = end;
                approx_chars = 0;
            }
        }
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::NormRect;

    #[test]
    fn verifies_quote_and_hints_wrong_chunk() {
        let p1 = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Children".into(),
                rect: NormRect { x: 0.1, y: 0.1, w: 0.1, h: 0.02 },
            },
            OcrWord {
                text: "under".into(),
                rect: NormRect { x: 0.22, y: 0.1, w: 0.08, h: 0.02 },
            },
            OcrWord {
                text: "18".into(),
                rect: NormRect { x: 0.32, y: 0.1, w: 0.04, h: 0.02 },
            },
            OcrWord {
                text: "years".into(),
                rect: NormRect { x: 0.38, y: 0.1, w: 0.08, h: 0.02 },
            },
        ]);
        let p2 = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Adult".into(),
                rect: NormRect { x: 0.1, y: 0.1, w: 0.08, h: 0.02 },
            },
            OcrWord {
                text: "patients".into(),
                rect: NormRect { x: 0.2, y: 0.1, w: 0.1, h: 0.02 },
            },
            OcrWord {
                text: "excluded".into(),
                rect: NormRect { x: 0.32, y: 0.1, w: 0.12, h: 0.02 },
            },
        ]);

        let doc = ExtractedDocument::from_pages(vec![p1, p2]);
        let verified = doc.verify_quote("p1_c1", "Children under 18 years").unwrap();
        assert_eq!(verified.page, 1);
        assert_eq!(verified.rects.len(), 1);

        let wrong = doc.verify_quote("p1_c1", "Adult patients excluded").unwrap_err();
        assert_eq!(
            wrong,
            QuoteRejection::WrongChunk {
                cited_chunk_id: "p1_c1".into(),
                cited_page: 1,
                found_chunk_id: "p2_c1".into(),
                found_page: 2,
            }
        );

        let missing = doc.verify_quote("p1_c1", "Children under 18 years in Canada").unwrap_err();
        assert!(matches!(missing, QuoteRejection::NotFoundInChunk { .. }));
    }

    #[test]
    fn document_search_returns_indexed_hits_across_pages() {
        let p1 = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Randomized".into(),
                rect: NormRect { x: 0.1, y: 0.1, w: 0.14, h: 0.02 },
            },
            OcrWord {
                text: "trial".into(),
                rect: NormRect { x: 0.26, y: 0.1, w: 0.08, h: 0.02 },
            },
            OcrWord {
                text: "with".into(),
                rect: NormRect { x: 0.36, y: 0.1, w: 0.06, h: 0.02 },
            },
            OcrWord {
                text: "placebo".into(),
                rect: NormRect { x: 0.44, y: 0.1, w: 0.10, h: 0.02 },
            },
            OcrWord {
                text: "trial".into(),
                rect: NormRect { x: 0.56, y: 0.1, w: 0.08, h: 0.02 },
            },
        ]);
        let p2 = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Follow-up".into(),
                rect: NormRect { x: 0.1, y: 0.2, w: 0.12, h: 0.02 },
            },
            OcrWord {
                text: "TRIAL".into(),
                rect: NormRect { x: 0.24, y: 0.2, w: 0.08, h: 0.02 },
            },
            OcrWord {
                text: "outcomes".into(),
                rect: NormRect { x: 0.34, y: 0.2, w: 0.12, h: 0.02 },
            },
        ]);

        let doc = ExtractedDocument::from_pages(vec![p1, p2]);
        let hits = doc.search("trial");
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].page, 1);
        assert_eq!(hits[0].page_index, 0);
        assert_eq!(hits[0].match_index, 0);
        assert!(!hits[0].rects.is_empty());
        assert!(hits[0].snippet.contains("trial"));

        assert_eq!(hits[1].page, 1);
        assert_eq!(hits[1].match_index, 1);

        assert_eq!(hits[2].page, 2);
        assert_eq!(hits[2].page_index, 1);
        assert_eq!(hits[2].match_index, 2);
        assert!(hits[2].snippet.contains("TRIAL"));
    }

    #[test]
    fn check_if_scanned_detects_low_density_and_mostly_empty_docs() {
        let empty_doc = ExtractedDocument::from_pages(vec![]);
        let empty_check = empty_doc.check_if_scanned();
        assert!(!empty_check.is_likely_scanned);
        assert_eq!(empty_check.empty_pages, 0);

        let long_page = PageText::from_ocr_words(vec![OcrWord {
            text: "a".repeat(200),
            rect: NormRect { x: 0.1, y: 0.1, w: 0.8, h: 0.02 },
        }]);
        let short_page = PageText::from_ocr_words(vec![OcrWord {
            text: "Page 2".into(),
            rect: NormRect { x: 0.1, y: 0.9, w: 0.1, h: 0.02 },
        }]);
        let medium_page = PageText::from_ocr_words(vec![OcrWord {
            text: "a".repeat(45),
            rect: NormRect { x: 0.1, y: 0.1, w: 0.5, h: 0.02 },
        }]);

        let native_doc = ExtractedDocument::from_pages(vec![long_page.clone(), long_page.clone()]);
        let native_check = native_doc.check_if_scanned();
        assert!(!native_check.is_likely_scanned);
        assert_eq!(native_check.empty_pages, 0);
        assert!((native_check.avg_chars_per_page - 200.0).abs() < 1e-3);

        let half_empty_doc = ExtractedDocument::from_pages(vec![long_page.clone(), short_page.clone()]);
        let half_check = half_empty_doc.check_if_scanned();
        assert!(!half_check.is_likely_scanned);
        assert_eq!(half_check.empty_pages, 1);

        let mostly_empty_doc = ExtractedDocument::from_pages(vec![
            long_page,
            short_page.clone(),
            PageText::default(),
        ]);
        let mostly_empty_check = mostly_empty_doc.check_if_scanned();
        assert!(mostly_empty_check.is_likely_scanned);
        assert_eq!(mostly_empty_check.empty_pages, 2);

        let low_avg_doc = ExtractedDocument::from_pages(vec![medium_page.clone(), medium_page]);
        let low_avg_check = low_avg_doc.check_if_scanned();
        assert!(low_avg_check.is_likely_scanned);
        assert_eq!(low_avg_check.empty_pages, 0);
        assert!((low_avg_check.avg_chars_per_page - 45.0).abs() < 1e-3);
    }
}
