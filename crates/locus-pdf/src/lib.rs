//! Unified PDF rendering, text extraction with glyph positions, chunking, and strict quote location.
//!
//! All consumers (AI prompts, quote verification, flag scanning, GPUI and Rune viewers)
//! share this single extractor so every verified quote is guaranteed to be highlightable.

pub mod bibliography;
pub mod chunk;
pub mod layout_bib;
pub mod ocr;
pub mod text;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use image::{ImageFormat, RgbaImage};
use thiserror::Error;

pub use bibliography::{Bibliography, elsevier_pii_from_filename, ovid_filename_year};
pub use chunk::{ExtractedDocument, PdfChunk, QuoteRejection, ScanCheck, SearchHit, VerifiedQuote};
pub use layout_bib::{LayoutBibliography, extract_layout_bibliography};
pub use ocr::{OcrBackend, detect_ocr_backend, ocr_document, ocr_page_bitmap, ocr_page_zero};
pub use text::{
    FlagHitLocation, NormPoint, NormRect, OcrWord, PageText, QuoteMatch, Selection,
    extract_page_text, normalize_for_matching,
};

#[derive(Debug, Error)]
pub enum PdfError {
    #[error("failed to read PDF file: {0}")]
    Io(#[from] std::io::Error),
    #[error("This PDF is password-protected and cannot be read.")]
    PasswordProtected,
    #[error("failed to parse PDF: {0}")]
    Parse(String),
    #[error("page index {index} out of bounds (document has {page_count} pages)")]
    PageOutOfBounds { index: usize, page_count: usize },
    #[error("failed to render page {0}")]
    Render(usize),
    #[error("failed to encode PNG: {0}")]
    ImageEncode(String),
    #[error("OCR failed: {0}")]
    Ocr(String),
}

/// Rendered page bitmap in straight RGBA8 format, composited onto an opaque white page.
#[derive(Clone, Debug)]
pub struct PageBitmap {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA8 pixels (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

impl PageBitmap {
    /// Convert to BGRA8 (expected by GPUI `RenderImage`).
    pub fn to_bgra(&self) -> Vec<u8> {
        let mut bgra = self.rgba.clone();
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        bgra
    }

    /// Alpha-blend a list of normalized highlight rectangles directly onto this bitmap.
    pub fn draw_highlights(&mut self, overlays: &[HighlightOverlay]) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;

        for overlay in overlays {
            let r = overlay.rect;
            // Expand slightly by 1-2px padding for clean visual highlight margins.
            let pad_x = (self.width as f32 * 0.002).max(1.0);
            let pad_y = (self.height as f32 * 0.0015).max(1.0);
            let x0 = ((r.x * self.width as f32 - pad_x).floor() as i32).clamp(0, w);
            let y0 = ((r.y * self.height as f32 - pad_y).floor() as i32).clamp(0, h);
            let x1 = (((r.x + r.w) * self.width as f32 + pad_x).ceil() as i32).clamp(0, w);
            let y1 = (((r.y + r.h) * self.height as f32 + pad_y).ceil() as i32).clamp(0, h);

            let [sr, sg, sb, sa] = overlay.rgba;
            let alpha = sa as f32 / 255.0;
            let inv = 1.0 - alpha;

            for py in y0..y1 {
                let row_offset = (py as usize) * (self.width as usize) * 4;
                for px in x0..x1 {
                    let idx = row_offset + (px as usize) * 4;
                    let dr = self.rgba[idx] as f32;
                    let dg = self.rgba[idx + 1] as f32;
                    let db = self.rgba[idx + 2] as f32;

                    // Multiply-tinted blend keeps dark PDF text crisp beneath translucent highlights.
                    let blended_r = dr * inv + (dr * (sr as f32 / 255.0)) * alpha;
                    let blended_g = dg * inv + (dg * (sg as f32 / 255.0)) * alpha;
                    let blended_b = db * inv + (db * (sb as f32 / 255.0)) * alpha;

                    self.rgba[idx] = blended_r.round().clamp(0.0, 255.0) as u8;
                    self.rgba[idx + 1] = blended_g.round().clamp(0.0, 255.0) as u8;
                    self.rgba[idx + 2] = blended_b.round().clamp(0.0, 255.0) as u8;
                    self.rgba[idx + 3] = 255;
                }
            }
        }
    }

    /// Encode this bitmap as PNG bytes.
    pub fn encode_png(&self) -> Result<Vec<u8>, PdfError> {
        let img = RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or_else(|| PdfError::ImageEncode("invalid RGBA buffer dimensions".into()))?;
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)
            .map_err(|e| PdfError::ImageEncode(e.to_string()))?;
        Ok(out.into_inner())
    }

    /// Save this bitmap as a PNG file on disk.
    pub fn save_png(&self, path: &Path) -> Result<(), PdfError> {
        let bytes = self.encode_png()?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

/// A normalized rectangle and RGBA color to draw over a rendered PDF page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightOverlay {
    pub rect: NormRect,
    /// `[r, g, b, a]` where `a` controls highlight tint strength (e.g. `110` for amber/yellow).
    pub rgba: [u8; 4],
}

impl HighlightOverlay {
    pub fn amber(rect: NormRect) -> Self {
        Self {
            rect,
            rgba: [255, 212, 59, 130],
        }
    }

    pub fn positive(rect: NormRect) -> Self {
        Self {
            rect,
            rgba: [74, 222, 128, 120],
        }
    }

    pub fn neutral(rect: NormRect) -> Self {
        Self {
            rect,
            rgba: [96, 165, 250, 120],
        }
    }

    pub fn negative(rect: NormRect) -> Self {
        Self {
            rect,
            rgba: [248, 113, 113, 120],
        }
    }
}

/// Maximum output dimension (pixels) per side when rasterizing a page.
/// Stays safely below `vello_common`'s `u16::MAX` tile-coordinate limit.
const MAX_RENDER_DIM: f32 = 16_384.0;
/// Maximum total pixels (`64M` = ~256 MiB RGBA8) allowed for a single rasterized page.
const MAX_RENDER_PIXELS: f64 = 64.0 * 1024.0 * 1024.0;

fn map_load_error(err: LoadPdfError) -> PdfError {
    match err {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => PdfError::PasswordProtected,
        LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => {
            PdfError::Parse("This PDF uses an unsupported encryption method.".into())
        }
        LoadPdfError::Decryption(DecryptionError::InvalidEncryption) => {
            PdfError::Parse("This PDF has invalid or corrupted encryption data.".into())
        }
        LoadPdfError::Invalid => {
            PdfError::Parse("The file is empty, corrupted, or not a valid PDF.".into())
        }
    }
}

/// A parsed PDF document backed by `hayro`. Cheaply cloneable (`Arc` inside) and `Send + Sync`.
#[derive(Clone)]
pub struct PdfDocument {
    inner: Arc<Pdf>,
    dims: Arc<Vec<(f32, f32)>>,
}

impl PdfDocument {
    /// Load and parse a PDF from disk.
    pub fn open(path: &Path) -> Result<Self, PdfError> {
        let bytes = std::fs::read(path)?;
        Self::from_bytes(Arc::new(bytes))
    }

    /// Parse a PDF from raw bytes.
    pub fn from_bytes(bytes: Arc<Vec<u8>>) -> Result<Self, PdfError> {
        Self::from_bytes_with_password(bytes, "")
    }

    /// Parse a PDF from raw bytes using an optional decryption password.
    pub fn from_bytes_with_password(bytes: Arc<Vec<u8>>, password: &str) -> Result<Self, PdfError> {
        let parsed = catch_unwind(AssertUnwindSafe(|| {
            let pdf = Pdf::new_with_password(bytes, password).map_err(map_load_error)?;
            let dims: Vec<(f32, f32)> = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
            Ok::<_, PdfError>((pdf, dims))
        }));
        let (pdf, dims) = match parsed {
            Ok(res) => res?,
            Err(_) => {
                return Err(PdfError::Parse(
                    "The PDF could not be parsed due to an internal parser error.".into(),
                ));
            }
        };
        Ok(Self {
            inner: Arc::new(pdf),
            dims: Arc::new(dims),
        })
    }

    /// Access the underlying `hayro` `Pdf`.
    pub fn raw(&self) -> &Pdf {
        &self.inner
    }

    /// Number of pages in the document.
    pub fn page_count(&self) -> usize {
        self.dims.len()
    }

    /// Page dimensions `(width, height)` in PDF points for every page.
    pub fn all_page_dimensions(&self) -> &[(f32, f32)] {
        &self.dims
    }

    /// Page dimensions `(width, height)` in PDF points for 0-based `page_idx`.
    pub fn page_dimensions(&self, page_idx: usize) -> Option<(f32, f32)> {
        self.dims.get(page_idx).copied()
    }

    /// Rasterize a single 0-based page at `scale` (e.g. `1.5` or `2.0` for Retina) to an opaque white-backed RGBA8 bitmap.
    pub fn render_page(&self, page_idx: usize, scale: f32) -> Result<PageBitmap, PdfError> {
        let page_count = self.page_count();
        let page = self
            .inner
            .pages()
            .get(page_idx)
            .ok_or(PdfError::PageOutOfBounds {
                index: page_idx,
                page_count,
            })?;

        if !scale.is_finite() || scale <= 0.0 {
            return Err(PdfError::Render(page_idx));
        }
        let (page_w, page_h) = self.dims.get(page_idx).copied().unwrap_or((0.0, 0.0));
        if !page_w.is_finite() || !page_h.is_finite() || page_w <= 0.0 || page_h <= 0.0 {
            return Err(PdfError::Render(page_idx));
        }
        let out_w = (page_w * scale).ceil();
        let out_h = (page_h * scale).ceil();
        if !out_w.is_finite()
            || !out_h.is_finite()
            || out_w <= 0.0
            || out_h <= 0.0
            || out_w > MAX_RENDER_DIM
            || out_h > MAX_RENDER_DIM
            || f64::from(out_w) * f64::from(out_h) > MAX_RENDER_PIXELS
        {
            return Err(PdfError::Render(page_idx));
        }

        let pixmap = catch_unwind(AssertUnwindSafe(|| {
            let cache = hayro::RenderCache::new();
            let pixmap_settings = hayro::PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            };
            hayro::render(
                page,
                &cache,
                &InterpreterSettings::default(),
                &hayro::RenderSettings::default(),
                &pixmap_settings,
            )
        }))
        .map_err(|_| PdfError::Render(page_idx))?;

        let width = u32::from(pixmap.width());
        let height = u32::from(pixmap.height());
        if width == 0 || height == 0 {
            return Err(PdfError::Render(page_idx));
        }
        let src = pixmap.data_as_u8_slice();
        let mut rgba = vec![0u8; src.len()];

        // Composite premultiplied RGBA over opaque white to produce straight RGBA8.
        for (out, p) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
            let inv_a = 255u8.saturating_sub(p[3]);
            out[0] = p[0].saturating_add(inv_a);
            out[1] = p[1].saturating_add(inv_a);
            out[2] = p[2].saturating_add(inv_a);
            out[3] = 255;
        }

        Ok(PageBitmap {
            width,
            height,
            rgba,
        })
    }

    /// Rasterize a 0-based page and draw highlight overlays directly on the bitmap.
    pub fn render_page_with_highlights(
        &self,
        page_idx: usize,
        scale: f32,
        highlights: &[HighlightOverlay],
    ) -> Result<PageBitmap, PdfError> {
        let mut bmp = self.render_page(page_idx, scale)?;
        bmp.draw_highlights(highlights);
        Ok(bmp)
    }

    /// Extract the positioned text layer for a single 0-based page.
    pub fn extract_page_text(&self, page_idx: usize) -> Option<PageText> {
        extract_page_text(&self.inner, page_idx)
    }

    /// Extract positioned text and deterministic chunks for the entire document.
    pub fn extract_document(&self) -> ExtractedDocument {
        let pages: Vec<PageText> = (0..self.page_count())
            .map(|idx| extract_page_text(&self.inner, idx).unwrap_or_default())
            .collect();
        ExtractedDocument::from_pages(pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_pdf(objects: &[&[u8]], trailer_extra: &str) -> Vec<u8> {
        let mut buf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in objects {
            offsets.push(buf.len());
            buf.extend_from_slice(obj);
        }
        let xref = buf.len();
        buf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        buf.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets {
            buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        buf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R {trailer_extra}>>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        buf
    }

    #[test]
    fn rejects_empty_and_garbage_pdfs_with_readable_errors() {
        for raw in [Vec::new(), b"not a pdf at all".to_vec(), b"%PDF-1.7\nbroken\n%%EOF".to_vec()] {
            let err = match PdfDocument::from_bytes(Arc::new(raw)) {
                Err(e) => e,
                Ok(_) => panic!("expected parse error"),
            };
            assert!(matches!(err, PdfError::Parse(_)));
            let msg = err.to_string();
            assert!(!msg.contains("Invalid"), "should not leak raw enum name: {msg}");
            assert!(msg.contains("not a valid PDF"), "unexpected error: {msg}");
        }
    }

    #[test]
    fn reports_clear_error_for_unsupported_encryption() {
        let bytes = build_pdf(
            &[
                b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
                b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
                b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
                b"4 0 obj\n<< /Filter /Adobe.PubSec /V 4 /R 4 >>\nendobj\n",
            ],
            "/Encrypt 4 0 R ",
        );
        let err = match PdfDocument::from_bytes(Arc::new(bytes)) {
            Err(e) => e,
            Ok(_) => panic!("expected unsupported encryption error"),
        };
        let msg = err.to_string();
        assert!(!msg.contains("Decryption("), "should not leak raw debug format: {msg}");
        assert!(msg.to_lowercase().contains("unsupported encryption"));
    }

    #[test]
    fn reports_clear_error_for_password_protected_pdf() {
        let o = "AA".repeat(48);
        let u = "BB".repeat(48);
        let oe = "CC".repeat(32);
        let ue = "DD".repeat(32);
        let enc_obj = format!(
            "4 0 obj\n<< /Filter /Standard /V 5 /R 6 /Length 256 /O <{o}> /U <{u}> /OE <{oe}> /UE <{ue}> /P -4 >>\nendobj\n"
        );
        let id = "11".repeat(16);
        let bytes = build_pdf(
            &[
                b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
                b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
                b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
                enc_obj.as_bytes(),
            ],
            &format!("/Encrypt 4 0 R /ID [<{id}> <{id}>] "),
        );
        let err = match PdfDocument::from_bytes(Arc::new(bytes)) {
            Err(e) => e,
            Ok(_) => panic!("expected password-protected error"),
        };
        assert!(matches!(err, PdfError::PasswordProtected));
        assert_eq!(
            err.to_string(),
            "This PDF is password-protected and cannot be read."
        );
    }

    #[test]
    fn rejects_huge_mediabox_and_invalid_scales_without_panicking() {
        let huge = build_pdf(
            &[
                b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
                b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
                b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100000 100000] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n",
                b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
                b"5 0 obj\n<< /Length 38 >>\nstream\nBT /F1 12 Tf 10 10 Td (huge) Tj ET\nendstream\nendobj\n",
            ],
            "",
        );
        let huge_doc = PdfDocument::from_bytes(Arc::new(huge)).unwrap();
        assert!(matches!(huge_doc.render_page(0, 1.5), Err(PdfError::Render(0))));
        assert_eq!(huge_doc.extract_document().chunks.len(), 1);

        let normal = build_pdf(
            &[
                b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
                b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
                b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
            ],
            "",
        );
        let doc = PdfDocument::from_bytes(Arc::new(normal)).unwrap();
        for bad_scale in [0.0f32, -1.5, f32::NAN, f32::INFINITY, 100.0] {
            assert!(
                matches!(doc.render_page(0, bad_scale), Err(PdfError::Render(0))),
                "scale {bad_scale} must return Render error"
            );
        }
        assert!(doc.render_page(0, 1.0).is_ok());
    }

    #[test]
    fn handles_zero_page_and_truncated_pdfs_without_panicking() {
        let zero = build_pdf(
            &[
                b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
                b"2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n",
            ],
            "",
        );
        let doc = PdfDocument::from_bytes(Arc::new(zero)).unwrap();
        assert_eq!(doc.page_count(), 0);
        assert!(matches!(
            doc.render_page(0, 1.0),
            Err(PdfError::PageOutOfBounds { index: 0, page_count: 0 })
        ));
        assert!(doc.extract_document().chunks.is_empty());

        let valid = build_pdf(
            &[
                b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
                b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
                b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n",
                b"4 0 obj\n<< /Length 48 >>\nstream\nBT /F1 12 Tf 40 700 Td (Truncated text!) Tj ET\nendstream\nendobj\n",
            ],
            "",
        );
        let half = valid[..valid.len() / 2].to_vec();
        if let Ok(trunc_doc) = PdfDocument::from_bytes(Arc::new(half)) {
            let _ = trunc_doc.extract_document();
            let _ = trunc_doc.bibliography(true);
            if trunc_doc.page_count() > 0 {
                let _ = trunc_doc.render_page(0, 1.0);
            }
        }
    }
}
