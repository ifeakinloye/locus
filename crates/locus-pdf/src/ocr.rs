//! Scanned-PDF OCR integration with cached macOS Apple Vision and cross-platform Tesseract fallback.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

pub use crate::chunk::ScanCheck;
use crate::chunk::ExtractedDocument;
use crate::text::{NormRect, OcrWord, PageText};
use crate::{PageBitmap, PdfDocument, PdfError};

/// Minimum extracted characters on a page before `ocr_document` skips OCR and preserves native text.
const NATIVE_TEXT_CHAR_THRESHOLD: usize = 40;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Available local OCR engine for scanned pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OcrBackend {
    AppleVision,
    Tesseract,
    Unavailable,
}

/// Detect the best OCR backend available on this machine.
pub fn detect_ocr_backend() -> OcrBackend {
    #[cfg(target_os = "macos")]
    {
        if bundled_helper_path().is_some()
            || vision_binary_path().is_file()
            || command_available("swiftc", &["--version"])
        {
            return OcrBackend::AppleVision;
        }
    }

    if command_available("tesseract", &["--version"]) {
        return OcrBackend::Tesseract;
    }

    OcrBackend::Unavailable
}

fn command_available(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

struct TempFileGuard {
    path: PathBuf,
}

impl TempFileGuard {
    fn new(prefix: &str, ext: &str) -> Self {
        let pid = std::process::id();
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{prefix}-{pid}-{seq}.{ext}"));
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Run local OCR on a rendered page bitmap and return normalized `[0, 1]` top-left word boxes.
pub fn ocr_page_bitmap(bitmap: &PageBitmap) -> Result<Vec<OcrWord>, PdfError> {
    if bitmap.width == 0 || bitmap.height == 0 {
        return Ok(Vec::new());
    }

    match detect_ocr_backend() {
        OcrBackend::AppleVision => {
            #[cfg(target_os = "macos")]
            {
                let png = TempFileGuard::new("locus-ocr-page", "png");
                bitmap.save_png(png.path())?;
                run_apple_vision(png.path())
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(PdfError::Ocr(
                    "Apple Vision OCR is only supported on macOS".into(),
                ))
            }
        }
        OcrBackend::Tesseract => {
            let png = TempFileGuard::new("locus-ocr-page", "png");
            bitmap.save_png(png.path())?;
            run_tesseract(png.path(), bitmap.width, bitmap.height)
        }
        OcrBackend::Unavailable => Err(PdfError::Ocr(
            "no OCR backend available (requires Apple Vision on macOS or tesseract in PATH)".into(),
        )),
    }
}

/// OCR only page 0 of `pdf` when a local OCR backend is available.
/// Returns `Ok(None)` when the document has no pages or no OCR backend is available.
pub fn ocr_page_zero(pdf: &PdfDocument, scale: f32) -> Result<Option<PageText>, PdfError> {
    if pdf.page_count() == 0 || detect_ocr_backend() == OcrBackend::Unavailable {
        return Ok(None);
    }
    let render_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        2.0
    };
    let bitmap = pdf.render_page(0, render_scale)?;
    let words = ocr_page_bitmap(&bitmap)?;
    Ok(Some(PageText::from_ocr_words(words)))
}

/// OCR every page with fewer than 40 extracted characters while preserving native text pages.
/// Returns the updated `ExtractedDocument` and the number of pages that were OCR'd.
pub fn ocr_document(
    pdf: &PdfDocument,
    existing: &ExtractedDocument,
    scale: f32,
) -> Result<(ExtractedDocument, usize), PdfError> {
    let page_count = pdf.page_count();
    let render_scale = if scale > 0.0 { scale } else { 2.0 };

    let mut updated_pages = existing.pages.clone();
    if updated_pages.len() < page_count {
        updated_pages.resize_with(page_count, PageText::default);
    }

    let mut ocr_pages = 0usize;
    for (page_idx, page_slot) in updated_pages.iter_mut().enumerate().take(page_count) {
        if page_slot.char_count() >= NATIVE_TEXT_CHAR_THRESHOLD {
            continue;
        }
        let bitmap = pdf.render_page(page_idx, render_scale)?;
        let words = ocr_page_bitmap(&bitmap)?;
        *page_slot = PageText::from_ocr_words(words);
        ocr_pages += 1;
    }

    Ok((ExtractedDocument::from_pages(updated_pages), ocr_pages))
}

#[cfg(target_os = "macos")]
mod apple_vision {
    use super::*;
    use std::sync::Mutex;

    static COMPILE_LOCK: Mutex<()> = Mutex::new(());

    const BUNDLED_HELPER_NAME: &str = "locus-vision-ocr";
    const VISION_SWIFT_SOURCE: &str =
        include_str!("../../../scripts/helpers/locus-vision-ocr.swift");

    pub(super) fn bundled_helper_for_exe(exe: &Path, name: &str) -> Option<PathBuf> {
        use std::os::unix::fs::PermissionsExt;

        let candidate = exe.parent()?.parent()?.join("Helpers").join(name);
        let metadata = std::fs::metadata(&candidate).ok()?;
        (metadata.is_file() && metadata.permissions().mode() & 0o111 != 0).then_some(candidate)
    }

    pub(super) fn bundled_helper_path() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        bundled_helper_for_exe(&exe, BUNDLED_HELPER_NAME)
    }

    pub(super) fn vision_binary_path() -> PathBuf {
        std::env::temp_dir().join("locus-vision-ocr-v1")
    }

    fn ensure_vision_binary() -> Result<PathBuf, PdfError> {
        if let Some(bundled) = bundled_helper_path() {
            return Ok(bundled);
        }

        let bin_path = vision_binary_path();
        if bin_path.is_file() {
            return Ok(bin_path);
        }

        let _guard = COMPILE_LOCK
            .lock()
            .map_err(|_| PdfError::Ocr("Vision compiler lock poisoned".into()))?;

        if bin_path.is_file() {
            return Ok(bin_path);
        }

        let src_guard = TempFileGuard::new("locus-vision-ocr-src", "swift");
        let tmp_bin = TempFileGuard::new("locus-vision-ocr-bin", "tmp");

        std::fs::write(src_guard.path(), VISION_SWIFT_SOURCE)?;

        let output = Command::new("swiftc")
            .arg("-O")
            .arg(src_guard.path())
            .arg("-o")
            .arg(tmp_bin.path())
            .stdin(Stdio::null())
            .output()
            .map_err(|e| PdfError::Ocr(format!("failed to invoke swiftc: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(PdfError::Ocr(format!(
                "swiftc failed compiling Vision OCR helper: {}",
                stderr.trim()
            )));
        }

        // Rename atomically so concurrent processes never observe a partially written binary.
        std::fs::rename(tmp_bin.path(), &bin_path)?;
        Ok(bin_path)
    }

    pub(super) fn run_apple_vision(png_path: &Path) -> Result<Vec<OcrWord>, PdfError> {
        let bin = ensure_vision_binary()?;
        let output = Command::new(&bin)
            .arg(png_path)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| PdfError::Ocr(format!("failed to run Apple Vision helper: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(PdfError::Ocr(format!(
                "Apple Vision OCR exited with {}: {}",
                output.status,
                stderr.trim()
            )));
        }

        let stdout = String::from_utf8(output.stdout)
            .map_err(|e| PdfError::Ocr(format!("Apple Vision output was not valid UTF-8: {e}")))?;
        parse_vision_json(&stdout)
    }
}

#[cfg(target_os = "macos")]
use apple_vision::{bundled_helper_path, run_apple_vision, vision_binary_path};

fn run_tesseract(png_path: &Path, img_width: u32, img_height: u32) -> Result<Vec<OcrWord>, PdfError> {
    let output = Command::new("tesseract")
        .arg(png_path)
        .arg("stdout")
        .arg("tsv")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| PdfError::Ocr(format!("failed to invoke tesseract: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PdfError::Ocr(format!(
            "tesseract exited with {}: {}",
            output.status,
            stderr.trim()
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_tesseract_tsv(&stdout, img_width, img_height))
}

/// Parse Tesseract `tsv` output into normalized `[0, 1]` top-left `OcrWord` entries.
pub(crate) fn parse_tesseract_tsv(tsv: &str, img_width: u32, img_height: u32) -> Vec<OcrWord> {
    if img_width == 0 || img_height == 0 {
        return Vec::new();
    }
    let img_w = img_width as f32;
    let img_h = img_height as f32;
    let mut words = Vec::new();

    for (line_idx, raw_line) in tsv.lines().enumerate() {
        let line = raw_line.trim_end_matches('\r');
        if line_idx == 0 && line.starts_with("level\t") {
            continue;
        }
        let cols: Vec<&str> = line.splitn(12, '\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let Ok(level) = cols[0].trim().parse::<u32>() else {
            continue;
        };
        // Level 5 corresponds to individual words in Tesseract TSV output.
        if level != 5 {
            continue;
        }
        let Ok(conf) = cols[10].trim().parse::<f32>() else {
            continue;
        };
        if conf < 0.0 {
            continue;
        }
        let text = cols[11].trim();
        if text.is_empty() {
            continue;
        }
        let (Ok(left), Ok(top), Ok(width), Ok(height)) = (
            cols[6].trim().parse::<f32>(),
            cols[7].trim().parse::<f32>(),
            cols[8].trim().parse::<f32>(),
            cols[9].trim().parse::<f32>(),
        ) else {
            continue;
        };
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        let x = (left / img_w).clamp(0.0, 1.0);
        let y = (top / img_h).clamp(0.0, 1.0);
        let w = (width / img_w).clamp(0.0, 1.0 - x);
        let h = (height / img_h).clamp(0.0, 1.0 - y);
        words.push(OcrWord {
            text: text.to_string(),
            rect: NormRect { x, y, w, h },
        });
    }

    words
}

#[cfg(any(target_os = "macos", test))]
/// Parse Apple Vision CLI JSON output `[{"text": "...", "x": ..., "y": ..., "w": ..., "h": ...}]`
/// without requiring an external JSON crate.
pub(crate) fn parse_vision_json(raw: &str) -> Result<Vec<OcrWord>, PdfError> {
    let mut parser = JsonParser::new(raw);
    parser.parse_word_array()
}

#[cfg(any(target_os = "macos", test))]
struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

#[cfg(any(target_os = "macos", test))]
impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn err(&self, msg: &str) -> PdfError {
        PdfError::Ocr(format!("invalid Vision JSON at byte {}: {msg}", self.pos))
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), PdfError> {
        self.skip_ws();
        match self.bytes.get(self.pos) {
            Some(&b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            _ => Err(self.err(&format!("expected '{}'", expected as char))),
        }
    }

    fn parse_word_array(&mut self) -> Result<Vec<OcrWord>, PdfError> {
        self.expect_byte(b'[')?;
        let mut words = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(words);
        }

        loop {
            words.push(self.parse_word_object()?);
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }

        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(self.err("trailing characters after JSON array"));
        }
        Ok(words)
    }

    fn parse_word_object(&mut self) -> Result<OcrWord, PdfError> {
        self.expect_byte(b'{')?;
        let mut text: Option<String> = None;
        let mut x: Option<f32> = None;
        let mut y: Option<f32> = None;
        let mut w: Option<f32> = None;
        let mut h: Option<f32> = None;

        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Err(self.err("empty word object"));
        }

        loop {
            let key = self.parse_string()?;
            self.expect_byte(b':')?;
            match key.as_str() {
                "text" => text = Some(self.parse_string()?),
                "x" => x = Some(self.parse_f32()?),
                "y" => y = Some(self.parse_f32()?),
                "w" => w = Some(self.parse_f32()?),
                "h" => h = Some(self.parse_f32()?),
                _ => self.skip_value()?,
            }

            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }

        let text = text.ok_or_else(|| self.err("missing 'text' field"))?;
        let x = x.ok_or_else(|| self.err("missing 'x' field"))?.clamp(0.0, 1.0);
        let y = y.ok_or_else(|| self.err("missing 'y' field"))?.clamp(0.0, 1.0);
        let w = w
            .ok_or_else(|| self.err("missing 'w' field"))?
            .clamp(0.0, 1.0 - x);
        let h = h
            .ok_or_else(|| self.err("missing 'h' field"))?
            .clamp(0.0, 1.0 - y);

        Ok(OcrWord {
            text,
            rect: NormRect { x, y, w, h },
        })
    }

    fn parse_string(&mut self) -> Result<String, PdfError> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| self.err("unterminated escape sequence"))?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err(self.err("missing low surrogate escape"));
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(self.err("invalid low surrogate"));
                            }
                            let cp =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(cp)
                                .ok_or_else(|| self.err("invalid surrogate code point"))?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(code as u32)
                                .ok_or_else(|| self.err("invalid unicode scalar"))?;
                            out.push(ch);
                        }
                    }
                    _ => return Err(self.err("unknown escape character")),
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|_| self.err("invalid UTF-8 in string"))?;
                let ch = rest
                    .chars()
                    .next()
                    .ok_or_else(|| self.err("unterminated string"))?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(self.err("unterminated string"))
    }

    fn parse_hex4(&mut self) -> Result<u16, PdfError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| self.err("truncated \\u escape"))?;
        let hex = std::str::from_utf8(slice).map_err(|_| self.err("invalid hex in \\u escape"))?;
        let val = u16::from_str_radix(hex, 16).map_err(|_| self.err("invalid hex digits"))?;
        self.pos += 4;
        Ok(val)
    }

    fn parse_f32(&mut self) -> Result<f32, PdfError> {
        self.skip_ws();
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.err("expected number"));
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.err("invalid number"))?;
        raw.parse::<f32>()
            .map_err(|_| self.err(&format!("invalid float '{raw}'")))
    }

    fn skip_value(&mut self) -> Result<(), PdfError> {
        match self.peek() {
            Some(b'"') => {
                let _ = self.parse_string()?;
                Ok(())
            }
            Some(b'{') => {
                self.pos += 1;
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    let _ = self.parse_string()?;
                    self.expect_byte(b':')?;
                    self.skip_value()?;
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err(self.err("expected ',' or '}' while skipping object")),
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err(self.err("expected ',' or ']' while skipping array")),
                    }
                }
            }
            Some(b't') if self.bytes.get(self.pos..self.pos + 4) == Some(b"true") => {
                self.pos += 4;
                Ok(())
            }
            Some(b'f') if self.bytes.get(self.pos..self.pos + 5) == Some(b"false") => {
                self.pos += 5;
                Ok(())
            }
            Some(b'n') if self.bytes.get(self.pos..self.pos + 4) == Some(b"null") => {
                self.pos += 4;
                Ok(())
            }
            Some(_) => {
                let _ = self.parse_f32()?;
                Ok(())
            }
            None => Err(self.err("unexpected end of input")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vision_json_with_escapes_and_floats() {
        let json = r#"[
            {"text":"\"High\u2013risk\"","x":0.1,"y":0.25,"w":0.15,"h":0.03},
            {"y":0.25,"h":2.5e-2,"text":"trial\\1","w":0.08,"x":0.27,"extra":{"nested":[1,true,null]}}
        ]"#;
        let words = parse_vision_json(json).unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "\"High\u{2013}risk\"");
        assert!((words[0].rect.x - 0.1).abs() < 1e-5);
        assert!((words[0].rect.y - 0.25).abs() < 1e-5);
        assert_eq!(words[1].text, "trial\\1");
        assert!((words[1].rect.h - 0.025).abs() < 1e-5);
    }

    #[test]
    fn parses_empty_and_rejects_malformed_vision_json() {
        assert!(parse_vision_json("[]").unwrap().is_empty());
        assert!(parse_vision_json("not json").is_err());
        assert!(parse_vision_json(r#"[{"text":"only"}]"#).is_err());
    }

    #[test]
    fn parses_tesseract_tsv_words_to_normalized_rects() {
        let tsv = concat!(
            "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\r\n",
            "1\t1\t0\t0\t0\t0\t0\t0\t1000\t2000\t-1\t\r\n",
            "5\t1\t1\t1\t1\t1\t100\t200\t150\t40\t96.5\tParticipants\r\n",
            "5\t1\t1\t1\t1\t2\t270\t200\t80\t40\t94.0\taged\r\n",
            "5\t1\t1\t1\t1\t3\t360\t200\t40\t40\t-1\tignored\r\n"
        );
        let words = parse_tesseract_tsv(tsv, 1000, 2000);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Participants");
        assert!((words[0].rect.x - 0.10).abs() < 1e-5);
        assert!((words[0].rect.y - 0.10).abs() < 1e-5);
        assert!((words[0].rect.w - 0.15).abs() < 1e-5);
        assert!((words[0].rect.h - 0.02).abs() < 1e-5);
        assert_eq!(words[1].text, "aged");
    }

    #[cfg(target_os = "macos")]
    fn build_minimal_text_pdf(lines: &[&str]) -> Vec<u8> {
        let mut content = String::from("BT\n/F1 18 Tf\n40 160 Td\n");
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                content.push_str("0 -28 Td\n");
            }
            let escaped = line
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            content.push_str(&format!("({escaped}) Tj\n"));
        }
        content.push_str("ET\n");

        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 240] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_string(),
            "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
            format!(
                "5 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
                content.len(),
                content
            ),
        ];

        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in &objects {
            offsets.push(pdf.len());
            pdf.extend_from_slice(obj.as_bytes());
        }
        let xref_offset = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        pdf.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    #[test]
    fn ocr_page_zero_returns_none_for_zero_page_pdf() {
        let zero = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n\
xref\n0 3\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
0000000058 00000 n \n\
trailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n111\n%%EOF\n";
        let doc = PdfDocument::from_bytes(std::sync::Arc::new(zero.to_vec())).unwrap();
        assert!(ocr_page_zero(&doc, 2.0).unwrap().is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ocr_page_zero_extracts_scanned_first_page_only() {
        if detect_ocr_backend() == OcrBackend::Unavailable {
            return;
        }
        let pdf_bytes = build_minimal_text_pdf(&[
            "Pediatric Sepsis Cohort Study",
            "Jane Smith, MD, and John Doe, PhD",
        ]);
        let doc = PdfDocument::from_bytes(std::sync::Arc::new(pdf_bytes)).unwrap();
        let page0 = ocr_page_zero(&doc, 2.0)
            .unwrap()
            .expect("expected OCR page 0");
        let text = page0.text().to_lowercase();
        assert!(
            text.contains("pediatric sepsis"),
            "expected OCR text to contain title, got: {text:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn end_to_end_apple_vision_ocr_and_locate() {
        assert_eq!(detect_ocr_backend(), OcrBackend::AppleVision);

        let pdf_bytes = build_minimal_text_pdf(&[
            "Participants aged 18 to 64 years were",
            "randomized across six clinics.",
        ]);
        let doc = PdfDocument::from_bytes(std::sync::Arc::new(pdf_bytes)).unwrap();
        let bmp = doc.render_page(0, 2.0).unwrap();

        let words = ocr_page_bitmap(&bmp).unwrap();
        assert!(!words.is_empty(), "Apple Vision must return recognized words");

        let page_text = PageText::from_ocr_words(words);
        let extracted_text = page_text.text();
        assert!(
            extracted_text
                .to_lowercase()
                .contains("participants aged 18 to 64"),
            "expected OCR text to contain target phrase, got: {extracted_text:?}"
        );

        let rects = page_text.locate("Participants aged 18 to 64", 0);
        assert!(
            !rects.is_empty(),
            "PageText::locate must return highlight rects for OCR phrase"
        );
        for r in &rects {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.w > 0.0 && r.h > 0.0);
            assert!(r.right() <= 1.001 && r.bottom() <= 1.001);
        }

        let simulated_scanned = ExtractedDocument::from_pages(vec![PageText::default()]);
        let (ocr_doc, count) = ocr_document(&doc, &simulated_scanned, 2.0).unwrap();
        assert_eq!(count, 1);
        let hits = ocr_doc.search("randomized across six clinics");
        assert!(!hits.is_empty(), "search over OCR document must find phrase");
        assert!(!hits[0].rects.is_empty());

        let (preserved, count2) = ocr_document(&doc, &ocr_doc, 2.0).unwrap();
        assert_eq!(count2, 0);
        assert_eq!(preserved.search("randomized across six clinics").len(), hits.len());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bundled_helper_requires_existing_executable_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let contents = dir.path().join("Locus.app").join("Contents");
        let exe = contents.join("MacOS").join("Locus");
        let helpers = contents.join("Helpers");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&helpers).unwrap();

        let helper = helpers.join("locus-vision-ocr");
        assert_eq!(
            apple_vision::bundled_helper_for_exe(&exe, "locus-vision-ocr"),
            None,
            "missing helper returns None"
        );

        std::fs::write(&helper, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            apple_vision::bundled_helper_for_exe(&exe, "locus-vision-ocr"),
            None,
            "non-executable helper returns None"
        );

        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            apple_vision::bundled_helper_for_exe(&exe, "locus-vision-ocr"),
            Some(helper),
            "executable helper returns Some(path)"
        );
    }
}
