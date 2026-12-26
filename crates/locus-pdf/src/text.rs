//! Positioned text extraction and strict normalized quote matching.
//!
//! Glyph extraction architecture adapted from `gpui-pdf` (MIT license,
//! https://github.com/packetThrower/gpui-pdf) and extended with:
//! - ligature, smart-quote, dash, soft-hyphen, and cross-line hyphenation handling
//! - OCR word-box ingestion (`PageText::from_ocr_words`)
//! - chunk-scoped verification (`locate_in_runs`)
//! - word-boundary-aware keyword flag search (`find_flag_matches`)

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use kurbo::{BezPath, Point, Rect, Shape};
use serde::{Deserialize, Serialize};

/// A rectangle in normalized page coordinates: each component is a fraction `0.0..=1.0`
/// of the page's width/height, origin at the top-left.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormRect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.h / 2.0
    }
}

/// A point in normalized page coordinates (`0.0..=1.0`, top-left origin).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormPoint {
    pub x: f32,
    pub y: f32,
}

/// An OCR-extracted word with its normalized page bounding box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    pub rect: NormRect,
}

/// Result of an interactive drag text selection on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub quote: String,
    pub occurrence: usize,
    pub rects: Vec<NormRect>,
}

/// A verified quote match on a page with line-merged highlight rectangles and run range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuoteMatch {
    pub rects: Vec<NormRect>,
    pub run_start: usize,
    pub run_end: usize,
}

/// A local keyword flag match on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlagHitLocation {
    pub matched_text: String,
    pub snippet: String,
    pub rects: Vec<NormRect>,
}

fn dist2(p: NormPoint, r: NormRect) -> f32 {
    let dx = (r.x - p.x).max(p.x - r.right()).max(0.0);
    let dy = (r.y - p.y).max(p.y - r.bottom()).max(0.0);
    dx * dx + dy * dy
}

#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub(crate) text: String,
    pub(crate) rect: NormRect,
}

struct Collector {
    runs: Vec<Run>,
    page_w: f32,
    page_h: f32,
}

impl<'a> Device<'a> for Collector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(
        &mut self,
        run: &GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        _draw_mode: &DrawMode,
    ) {
        for glyph in run.glyphs() {
            self.glyph(glyph, props.transform * glyph.transform());
        }
    }
}

impl Collector {
    fn glyph(&mut self, glyph: &Glyph<'_>, m: kurbo::Affine) {
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(s)) => s,
            None => return,
        };

        let (text, bbox) = if text.chars().all(char::is_whitespace) {
            let p = m.translation();
            (" ".to_string(), Rect::new(p.x, p.y, p.x + 1.0, p.y + 1.0))
        } else {
            let bbox = match glyph {
                Glyph::Outline(o) => {
                    let gb = o.outline().bounding_box();
                    let corners = [
                        m * Point::new(gb.x0, gb.y0),
                        m * Point::new(gb.x1, gb.y0),
                        m * Point::new(gb.x1, gb.y1),
                        m * Point::new(gb.x0, gb.y1),
                    ];
                    let mut min = corners[0];
                    let mut max = corners[0];
                    for c in &corners[1..] {
                        min.x = min.x.min(c.x);
                        min.y = min.y.min(c.y);
                        max.x = max.x.max(c.x);
                        max.y = max.y.max(c.y);
                    }
                    Rect::new(min.x, min.y, max.x, max.y)
                }
                Glyph::Type3(_) => {
                    let p = m.translation();
                    Rect::new(p.x, p.y - 1.0, p.x + 1.0, p.y)
                }
            };
            (text, bbox)
        };

        if !self.page_w.is_finite()
            || !self.page_h.is_finite()
            || self.page_w <= 0.0
            || self.page_h <= 0.0
            || !bbox.x0.is_finite()
            || !bbox.y0.is_finite()
            || !bbox.x1.is_finite()
            || !bbox.y1.is_finite()
        {
            return;
        }
        let rect = NormRect {
            x: (bbox.x0 as f32 / self.page_w).clamp(0.0, 1.0),
            y: (bbox.y0 as f32 / self.page_h).clamp(0.0, 1.0),
            w: ((bbox.x1 - bbox.x0) as f32 / self.page_w).clamp(0.0, 1.0),
            h: ((bbox.y1 - bbox.y0) as f32 / self.page_h).clamp(0.0, 1.0),
        };
        self.runs.push(Run { text, rect });
    }
}

/// Extract the positioned text layer for 0-based `index` from a `hayro` `Pdf`.
pub fn extract_page_text(doc: &Pdf, index: usize) -> Option<PageText> {
    let page = doc.pages().get(index)?;
    let (page_w, page_h) = page.render_dimensions();
    if !page_w.is_finite() || !page_h.is_finite() || page_w <= 0.0 || page_h <= 0.0 {
        return None;
    }
    let collector = catch_unwind(AssertUnwindSafe(|| {
        let initial = page.initial_transform(true).to_kurbo();
        let cache = InterpreterCache::new();
        let mut ctx = Context::new(
            initial,
            Rect::new(0.0, 0.0, page_w as f64, page_h as f64),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut collector = Collector {
            runs: Vec::new(),
            page_w,
            page_h,
        };
        interpret_page(page, &mut ctx, &mut collector);
        collector
    }))
    .ok()?;
    let aspect = page_h / page_w;
    Some(PageText::from_runs_with_aspect(collector.runs, aspect))
}

fn is_hyphen_or_dash(ch: char) -> bool {
    matches!(
        ch,
        '-' | '\u{00AD}'
            | '\u{2010}'
            | '\u{2011}'
            | '\u{2012}'
            | '\u{2013}'
            | '\u{2014}'
            | '\u{2015}'
            | '\u{2212}'
    )
}

fn is_ignorable_format_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}'
    )
}

/// Normalize a single Unicode character for extraction-tolerant matching:
/// ligatures, smart quote marks, dashes, and lowercase folding.
/// Returns `None` for whitespace and ignorable formatting characters.
fn push_normalized_char(ch: char, out: &mut String) {
    if ch.is_whitespace() || is_ignorable_format_char(ch) {
        return;
    }
    match ch {
        '\u{FB00}' => out.push_str("ff"),
        '\u{FB01}' => out.push_str("fi"),
        '\u{FB02}' => out.push_str("fl"),
        '\u{FB03}' => out.push_str("ffi"),
        '\u{FB04}' => out.push_str("ffl"),
        '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{02BC}' | '\u{2032}' => {
            out.push('\'')
        }
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => out.push('"'),
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => {
            out.push('-')
        }
        _ => {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        }
    }
}

/// Normalize an arbitrary query/quote string into the canonical whitespace-free search key.
/// Strips explicit cross-line hyphens (`-\s*\n\s*`), expands ligatures, normalizes smart quotes
/// and dashes, removes whitespace, and lowercases.
pub fn normalize_for_matching(s: &str) -> String {
    // First remove explicit cross-line hyphens if the quote itself contains newlines.
    let dehyphenated = strip_explicit_linebreak_hyphens(s);
    let mut out = String::with_capacity(dehyphenated.len());
    for ch in dehyphenated.chars() {
        push_normalized_char(ch, &mut out);
    }
    out
}

fn strip_explicit_linebreak_hyphens(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if is_hyphen_or_dash(ch) {
            let mut j = i + 1;
            let mut saw_newline = false;
            while j < chars.len() && chars[j].is_whitespace() {
                if chars[j] == '\n' || chars[j] == '\r' {
                    saw_newline = true;
                }
                j += 1;
            }
            if saw_newline && j < chars.len() && chars[j].is_alphanumeric() {
                // Skip hyphen and following line-break whitespace.
                i = j;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// Determine whether a baseline jump occurs between two non-whitespace runs.
fn is_line_break(prev: &Run, next: &Run) -> bool {
    let line_h = prev.rect.h.max(next.rect.h).max(0.001);
    (next.rect.center_y() - prev.rect.center_y()).abs() > line_h * 0.55
}

/// A page's extracted text with per-run normalized bounding boxes and search indices.
#[derive(Clone, Debug)]
pub struct PageText {
    pub(crate) runs: Vec<Run>,
    /// `page_h / page_w` so normalized Y heights convert accurately into normalized X units.
    page_aspect: f32,
    /// Normalized characters with line-break hyphens kept as `-`.
    exact_letters: String,
    /// Byte-aligned run owner for `exact_letters`.
    exact_owner: Vec<usize>,
    /// True at byte index `b` of `exact_letters` iff byte `b` is a hyphen immediately
    /// followed by a line break into an alphanumeric run (making it optional during matching).
    exact_is_lb_hyphen: Vec<bool>,
    /// Normalized characters with line-break hyphens removed.
    dehyphenated_letters: String,
    /// Byte-aligned run owner for `dehyphenated_letters`.
    dehyphenated_owner: Vec<usize>,
}

impl Default for PageText {
    fn default() -> Self {
        Self {
            runs: Vec::new(),
            page_aspect: 1.0,
            exact_letters: String::new(),
            exact_owner: Vec::new(),
            exact_is_lb_hyphen: Vec::new(),
            dehyphenated_letters: String::new(),
            dehyphenated_owner: Vec::new(),
        }
    }
}

impl PageText {
    pub(crate) fn from_runs(runs: Vec<Run>) -> Self {
        Self::from_runs_with_aspect(runs, 1.0)
    }

    pub(crate) fn from_runs_with_aspect(runs: Vec<Run>, page_aspect: f32) -> Self {
        // Identify runs whose trailing non-whitespace char is a line-break hyphen.
        let mut next_non_ws: Vec<Option<usize>> = vec![None; runs.len()];
        let mut last_seen: Option<usize> = None;
        for i in (0..runs.len()).rev() {
            next_non_ws[i] = last_seen;
            if !runs[i].text.chars().all(char::is_whitespace) {
                last_seen = Some(i);
            }
        }

        let mut exact_letters = String::new();
        let mut exact_owner = Vec::new();
        let mut exact_is_lb_hyphen = Vec::new();
        let mut dehyphenated_letters = String::new();
        let mut dehyphenated_owner = Vec::new();

        for (ri, run) in runs.iter().enumerate() {
            let non_ws_chars: Vec<char> = run
                .text
                .chars()
                .filter(|c| !c.is_whitespace() && !is_ignorable_format_char(*c))
                .collect();

            let next_starts_word_on_new_line = next_non_ws[ri].is_some_and(|ni| {
                let next_run = &runs[ni];
                is_line_break(run, next_run)
                    && next_run
                        .text
                        .chars()
                        .find(|c| !c.is_whitespace() && !is_ignorable_format_char(*c))
                        .is_some_and(char::is_alphanumeric)
            });

            let last_idx = non_ws_chars.len().saturating_sub(1);
            for (ci, &ch) in non_ws_chars.iter().enumerate() {
                let is_lb_hyphen =
                    ci == last_idx && next_starts_word_on_new_line && is_hyphen_or_dash(ch);

                let before_exact = exact_letters.len();
                push_normalized_char(ch, &mut exact_letters);
                for _ in before_exact..exact_letters.len() {
                    exact_owner.push(ri);
                    exact_is_lb_hyphen.push(is_lb_hyphen);
                }

                if !is_lb_hyphen {
                    let before_dehyph = dehyphenated_letters.len();
                    push_normalized_char(ch, &mut dehyphenated_letters);
                    for _ in before_dehyph..dehyphenated_letters.len() {
                        dehyphenated_owner.push(ri);
                    }
                }
            }
        }

        Self {
            runs,
            page_aspect: if page_aspect > 0.0 { page_aspect } else { 1.0 },
            exact_letters,
            exact_owner,
            exact_is_lb_hyphen,
            dehyphenated_letters,
            dehyphenated_owner,
        }
    }

    /// Construct a `PageText` from OCR word boxes (e.g. Apple Vision or Tesseract),
    /// enabling scanned PDFs to use the exact same chunking, quote verification, and highlighting.
    pub fn from_ocr_words(words: Vec<OcrWord>) -> Self {
        let mut runs = Vec::with_capacity(words.len() * 2);
        for word in words {
            let trimmed = word.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !runs.is_empty() {
                let prev_rect = runs.last().map(|r: &Run| r.rect).unwrap_or(word.rect);
                let space_rect = NormRect {
                    x: prev_rect.right().min(1.0),
                    y: prev_rect.y,
                    w: 0.001,
                    h: prev_rect.h,
                };
                runs.push(Run {
                    text: " ".to_string(),
                    rect: space_rect,
                });
            }
            runs.push(Run {
                text: trimmed.to_string(),
                rect: word.rect,
            });
        }
        Self::from_runs(runs)
    }

    /// Whether the page has any extractable non-whitespace text.
    pub fn is_empty(&self) -> bool {
        self.exact_letters.is_empty()
    }

    /// Number of trimmed readable characters on this page.
    pub fn char_count(&self) -> usize {
        self.text().trim().chars().count()
    }

    /// Number of raw positioned text runs on this page.
    pub fn run_count(&self) -> usize {
        self.runs.len()
    }

    /// Readable reconstruction of the entire page text.
    pub fn text(&self) -> String {
        Self::join_runs(&self.runs, self.page_aspect, true)
    }

    /// Readable reconstruction of a contiguous slice of runs (`run_range`).
    pub(crate) fn text_for_runs(&self, run_range: Range<usize>) -> String {
        let end = run_range.end.min(self.runs.len());
        let start = run_range.start.min(end);
        Self::join_runs(&self.runs[start..end], self.page_aspect, true)
    }

    fn gap_factor_for(runs: &[Run]) -> f32 {
        let explicit_spaces = runs
            .iter()
            .filter(|r| r.text.chars().all(char::is_whitespace))
            .count();
        if explicit_spaces * 20 >= runs.len() {
            0.48
        } else {
            0.27
        }
    }

    fn cap_heights_for(runs: &[Run]) -> Vec<f32> {
        let mut cap_h: Vec<f32> = vec![0.0; runs.len()];
        for i in 0..runs.len() {
            let r = &runs[i];
            if r.text.chars().all(char::is_whitespace) {
                continue;
            }
            let mut max_h = r.rect.h;
            let lo = i.saturating_sub(6);
            let hi = (i + 6).min(runs.len().saturating_sub(1));
            for other in &runs[lo..=hi] {
                if other.text.chars().all(char::is_whitespace) {
                    continue;
                }
                let ref_h = max_h.max(other.rect.h).max(0.001);
                if (other.rect.center_y() - r.rect.center_y()).abs() <= ref_h * 0.7 {
                    max_h = max_h.max(other.rect.h);
                }
            }
            cap_h[i] = max_h.max(0.001);
        }
        cap_h
    }

    pub(crate) fn join_runs(runs: &[Run], page_aspect: f32, newlines: bool) -> String {
        let gap_factor = Self::gap_factor_for(runs);
        let cap_h = Self::cap_heights_for(runs);

        let mut out = String::new();
        let mut prev_idx: Option<usize> = None;
        for (i, run) in runs.iter().enumerate() {
            if let Some(pi) = prev_idx {
                let p = &runs[pi];
                if run.text != " " && p.text != " " {
                    let line_h = cap_h[i].max(cap_h[pi]).max(0.001);
                    let cap_x = line_h * page_aspect;
                    let new_line = (run.rect.center_y() - p.rect.center_y()).abs() > line_h * 0.6;
                    let gap = run.rect.x - p.rect.right() > cap_x * gap_factor;
                    if newlines {
                        if new_line {
                            out.push('\n');
                        } else if gap && !out.ends_with(|c: char| c.is_whitespace()) {
                            out.push(' ');
                        }
                    } else if new_line || gap {
                        out.push(' ');
                    }
                }
            }
            out.push_str(&run.text);
            prev_idx = Some(i);
        }
        out
    }

    /// Locate the `occurrence`-th (0-based) extraction-normalized match of `needle` on the page.
    pub fn locate(&self, needle: &str, occurrence: usize) -> Vec<NormRect> {
        let matches = self.find_matches_in_range(needle, 0..self.runs.len(), Some(occurrence + 1));
        matches
            .into_iter()
            .nth(occurrence)
            .map(|m| m.rects)
            .unwrap_or_default()
    }

    /// Locate the first match of `needle` constrained to runs within `run_range`.
    pub fn locate_in_runs(&self, needle: &str, run_range: Range<usize>) -> Option<QuoteMatch> {
        self.find_matches_in_range(needle, run_range, Some(1))
            .into_iter()
            .next()
    }

    /// Find all non-overlapping extraction-normalized matches of `needle` on this page.
    pub fn find_all(&self, needle: &str) -> Vec<QuoteMatch> {
        self.find_matches_in_range(needle, 0..self.runs.len(), None)
    }

    /// Search this page case-insensitively with whitespace and hyphenation normalization,
    /// returning highlight rectangles and a concise ~90-character snippet centered around each hit.
    pub fn search(&self, query: &str) -> Vec<(Vec<NormRect>, String)> {
        self.find_all(query)
            .into_iter()
            .filter(|m| !m.rects.is_empty())
            .map(|m| {
                let snippet = self.snippet_around_runs(m.run_start, m.run_end, 90);
                (m.rects, snippet)
            })
            .collect()
    }

    fn snippet_around_runs(&self, run_start: usize, run_end: usize, max_chars: usize) -> String {
        if self.runs.is_empty() || run_start >= run_end || run_start >= self.runs.len() {
            return String::new();
        }
        let run_end = run_end.min(self.runs.len());

        let mut ctx_lo = run_start;
        let mut before_raw_len = 0usize;
        while ctx_lo > 0 && before_raw_len < max_chars + 40 {
            ctx_lo -= 1;
            before_raw_len += self.runs[ctx_lo].text.chars().count().max(1);
        }

        let mut ctx_hi = run_end;
        let mut after_raw_len = 0usize;
        while ctx_hi < self.runs.len() && after_raw_len < max_chars + 40 {
            after_raw_len += self.runs[ctx_hi].text.chars().count().max(1);
            ctx_hi += 1;
        }

        let slice = &self.runs[ctx_lo..ctx_hi];
        let gap_factor = Self::gap_factor_for(slice);
        let cap_h = Self::cap_heights_for(slice);

        let mut joined = String::new();
        let mut prev_idx: Option<usize> = None;
        let mut match_start_byte: Option<usize> = None;
        let mut match_end_byte: usize = 0;

        for (local_i, run) in slice.iter().enumerate() {
            let global_i = ctx_lo + local_i;
            if let Some(pi) = prev_idx {
                let p = &slice[pi];
                if run.text != " " && p.text != " " {
                    let line_h = cap_h[local_i].max(cap_h[pi]).max(0.001);
                    let cap_x = line_h * self.page_aspect;
                    let new_line = (run.rect.center_y() - p.rect.center_y()).abs() > line_h * 0.6;
                    let gap = run.rect.x - p.rect.right() > cap_x * gap_factor;
                    if (new_line || gap) && !joined.is_empty() && !joined.ends_with(' ') {
                        joined.push(' ');
                    }
                }
            }

            for ch in run.text.chars() {
                if ch.is_whitespace() {
                    if !joined.is_empty() && !joined.ends_with(' ') {
                        joined.push(' ');
                    }
                } else {
                    if global_i >= run_start && global_i < run_end && match_start_byte.is_none() {
                        match_start_byte = Some(joined.len());
                    }
                    joined.push(ch);
                    if global_i >= run_start && global_i < run_end {
                        match_end_byte = joined.len();
                    }
                }
            }
            prev_idx = Some(local_i);
        }

        while joined.ends_with(' ') {
            joined.pop();
        }
        if joined.is_empty() {
            return String::new();
        }

        let match_start_byte = match_start_byte.unwrap_or(0).min(joined.len());
        let match_end_byte = match_end_byte.max(match_start_byte).min(joined.len());
        let match_start_ch = joined[..match_start_byte].chars().count();
        let match_end_ch = joined[..match_end_byte].chars().count();
        let chars: Vec<char> = joined.chars().collect();
        let total_chars = chars.len();

        let (mut win_start, mut win_end) = if total_chars <= max_chars {
            (0, total_chars)
        } else {
            let match_len = match_end_ch.saturating_sub(match_start_ch);
            if match_len >= max_chars {
                (match_start_ch, (match_start_ch + max_chars).min(total_chars))
            } else {
                let before = (max_chars - match_len) / 2;
                let mut s = match_start_ch.saturating_sub(before);
                let e = (s + max_chars).min(total_chars);
                if e - s < max_chars {
                    s = e.saturating_sub(max_chars);
                }
                (s, e)
            }
        };

        if win_start > 0 && chars[win_start] != ' ' && chars[win_start - 1] != ' ' {
            let mut snapped = win_start;
            while snapped < match_start_ch && chars[snapped] != ' ' {
                snapped += 1;
            }
            while snapped < match_start_ch && chars[snapped] == ' ' {
                snapped += 1;
            }
            if snapped <= match_start_ch {
                win_start = snapped;
            }
        }
        while win_start < match_start_ch && chars[win_start] == ' ' {
            win_start += 1;
        }

        if win_end < total_chars && chars[win_end] != ' ' && chars[win_end - 1] != ' ' {
            let mut snapped = win_end;
            while snapped > match_end_ch && chars[snapped - 1] != ' ' {
                snapped -= 1;
            }
            while snapped > match_end_ch && chars[snapped - 1] == ' ' {
                snapped -= 1;
            }
            if snapped >= match_end_ch {
                win_end = snapped;
            }
        }
        while win_end > match_end_ch && chars[win_end - 1] == ' ' {
            win_end -= 1;
        }

        let body: String = chars[win_start..win_end].iter().collect();
        let trimmed_body = body.trim();
        let prefix_ellipsis = win_start > 0 || ctx_lo > 0;
        let suffix_ellipsis = win_end < total_chars || ctx_hi < self.runs.len();

        let mut out = String::with_capacity(trimmed_body.len() + 6);
        if prefix_ellipsis {
            out.push_str("...");
        }
        out.push_str(trimmed_body);
        if suffix_ellipsis {
            out.push_str("...");
        }
        out
    }

    /// Find all word-boundary-aware matches of a flag keyword or phrase on this page.
    pub fn find_flag_matches(&self, term: &str) -> Vec<FlagHitLocation> {
        let key = normalize_for_matching(term);
        if key.is_empty() {
            return Vec::new();
        }
        let mut results = Vec::new();
        let bytes_len = self.dehyphenated_letters.len();
        let mut from = 0;

        while from < bytes_len {
            let Some(rel) = self.dehyphenated_letters[from..].find(&key) else {
                break;
            };
            let start = from + rel;
            let end = start + key.len();

            if self.has_word_boundaries(&self.dehyphenated_letters, &self.dehyphenated_owner, start, end)
            {
                let mut run_ids: Vec<usize> = self.dehyphenated_owner[start..end].to_vec();
                run_ids.dedup();
                if let (Some(&lo), Some(&hi)) = (run_ids.first(), run_ids.last()) {
                    let rects = self.group_lines(&run_ids);
                    let matched_text = self.runs_text(lo, hi);
                    let snip_lo = lo.saturating_sub(40);
                    let snip_hi = (hi + 40).min(self.runs.len().saturating_sub(1));
                    let snippet = self.runs_text(snip_lo, snip_hi);
                    results.push(FlagHitLocation {
                        matched_text,
                        snippet,
                        rects,
                    });
                }
                from = end;
            } else {
                // Advance by one UTF-8 character.
                let next_char_len = self.dehyphenated_letters[start..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(1);
                from = start + next_char_len;
            }
        }
        results
    }

    fn has_word_boundaries(&self, letters: &str, owner: &[usize], start: usize, end: usize) -> bool {
        let start_ok = if start == 0 {
            true
        } else {
            let prev_char = letters[..start].chars().next_back();
            let first_char = letters[start..].chars().next();
            let separated_by_space = self.has_whitespace_or_gap_between(owner[start - 1], owner[start]);
            separated_by_space
                || prev_char.is_none_or(|c| !c.is_alphanumeric())
                || first_char.is_none_or(|c| !c.is_alphanumeric())
        };

        let end_ok = if end >= letters.len() {
            true
        } else {
            let last_char = letters[..end].chars().next_back();
            let next_char = letters[end..].chars().next();
            let separated_by_space = self.has_whitespace_or_gap_between(owner[end - 1], owner[end]);
            separated_by_space
                || last_char.is_none_or(|c| !c.is_alphanumeric())
                || next_char.is_none_or(|c| !c.is_alphanumeric())
        };

        start_ok && end_ok
    }

    fn has_whitespace_or_gap_between(&self, left_run: usize, right_run: usize) -> bool {
        if left_run == right_run {
            return false;
        }
        if right_run > left_run + 1 {
            // Check if any intervening run is whitespace.
            let between = &self.runs[left_run + 1..right_run];
            if between
                .iter()
                .any(|run| run.text.chars().all(char::is_whitespace))
            {
                return true;
            }
        }
        let a = &self.runs[left_run];
        let b = &self.runs[right_run];
        let line_h = a.rect.h.max(b.rect.h).max(0.001);
        let new_line = (b.rect.center_y() - a.rect.center_y()).abs() > line_h * 0.55;
        let gap = b.rect.x - a.rect.right() > line_h * 0.45;
        new_line || gap
    }

    fn find_matches_in_range(
        &self,
        needle: &str,
        run_range: Range<usize>,
        limit: Option<usize>,
    ) -> Vec<QuoteMatch> {
        let key = normalize_for_matching(needle);
        if key.is_empty() || run_range.start >= run_range.end {
            return Vec::new();
        }

        // Queries with explicit hyphens check exact_letters first so both same-line and
        // line-break hyphens match in a single pass.
        if key.contains('-') {
            let matches = self.scan_index(
                &self.exact_letters,
                &self.exact_owner,
                &key,
                &run_range,
                limit,
            );
            if !matches.is_empty() {
                return matches;
            }
        }

        let matches = self.scan_index(
            &self.dehyphenated_letters,
            &self.dehyphenated_owner,
            &key,
            &run_range,
            limit,
        );
        if !matches.is_empty() {
            return matches;
        }

        if !key.contains('-') {
            let matches = self.scan_index(
                &self.exact_letters,
                &self.exact_owner,
                &key,
                &run_range,
                limit,
            );
            if !matches.is_empty() {
                return matches;
            }
        }

        // Mixed quote containing both a kept compound line-break hyphen and a dropped
        // wrapped-word hyphen. Only bytes marked `exact_is_lb_hyphen` are optional.
        if key.contains('-') && self.exact_is_lb_hyphen.iter().any(|&b| b) {
            return self.scan_optional_lb_hyphens(&key, &run_range, limit);
        }

        Vec::new()
    }

    fn scan_index(
        &self,
        letters: &str,
        owner: &[usize],
        key: &str,
        run_range: &Range<usize>,
        limit: Option<usize>,
    ) -> Vec<QuoteMatch> {
        let mut out = Vec::new();
        let mut from = 0;

        while from < letters.len() {
            let Some(rel) = letters[from..].find(key) else {
                break;
            };
            let start = from + rel;
            let end = start + key.len();
            let first_run = owner[start];
            let last_run = owner[end - 1];

            if first_run >= run_range.start && last_run < run_range.end {
                let mut run_ids: Vec<usize> = owner[start..end].to_vec();
                run_ids.dedup();
                let rects = self.group_lines(&run_ids);
                out.push(QuoteMatch {
                    rects,
                    run_start: first_run,
                    run_end: last_run + 1,
                });
                if limit.is_some_and(|max| out.len() >= max) {
                    break;
                }
                from = end;
            } else {
                let step = letters[start..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(1);
                from = start + step;
            }
        }

        out
    }

    fn scan_optional_lb_hyphens(
        &self,
        key: &str,
        run_range: &Range<usize>,
        limit: Option<usize>,
    ) -> Vec<QuoteMatch> {
        let hay = self.exact_letters.as_bytes();
        let pat = key.as_bytes();
        if pat.is_empty() || hay.is_empty() {
            return Vec::new();
        }

        let mut out = Vec::new();
        let mut i = 0;
        while i < hay.len() {
            if self.exact_owner[i] < run_range.start {
                i += 1;
                continue;
            }
            if self.exact_owner[i] >= run_range.end {
                break;
            }
            if hay[i] == pat[0] {
                let mut hi = i;
                let mut pi = 0;
                while pi < pat.len() && hi < hay.len() {
                    if self.exact_owner[hi] >= run_range.end {
                        break;
                    }
                    if hay[hi] == pat[pi] {
                        hi += 1;
                        pi += 1;
                    } else if self.exact_is_lb_hyphen[hi] {
                        // Only optional at genuine PDF line-break hyphens.
                        hi += 1;
                    } else {
                        break;
                    }
                }
                if pi == pat.len() && hi > i {
                    let first_run = self.exact_owner[i];
                    let last_run = self.exact_owner[hi - 1];
                    let mut run_ids: Vec<usize> = self.exact_owner[i..hi].to_vec();
                    run_ids.dedup();
                    let rects = self.group_lines(&run_ids);
                    out.push(QuoteMatch {
                        rects,
                        run_start: first_run,
                        run_end: last_run + 1,
                    });
                    if limit.is_some_and(|max| out.len() >= max) {
                        break;
                    }
                    i = hi;
                    continue;
                }
            }
            i += 1;
        }
        out
    }

    fn group_lines(&self, run_ids: &[usize]) -> Vec<NormRect> {
        let mut rects: Vec<NormRect> = run_ids
            .iter()
            .filter_map(|&i| self.runs.get(i))
            .filter(|r| !r.text.chars().all(char::is_whitespace))
            .map(|r| r.rect)
            .collect();

        if rects.is_empty() {
            return Vec::new();
        }

        // Process taller glyphs first so ascenders and regular characters anchor each visual
        // line before tiny punctuation, superscripts, or subscripts are assigned.
        rects.sort_by(|a, b| {
            b.h.partial_cmp(&a.h)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal))
                .then(a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
        });

        struct VisualLine {
            center_y: f32,
            weight_sum: f32,
            ref_h: f32,
            rects: Vec<NormRect>,
        }

        impl VisualLine {
            fn new(rect: NormRect) -> Self {
                let weight = rect.h.max(0.001);
                Self {
                    center_y: rect.center_y(),
                    weight_sum: weight,
                    ref_h: weight,
                    rects: vec![rect],
                }
            }

            fn add(&mut self, rect: NormRect) {
                let weight = rect.h.max(0.001);
                if weight >= self.ref_h * 0.5 {
                    let new_sum = self.weight_sum + weight;
                    self.center_y =
                        (self.center_y * self.weight_sum + rect.center_y() * weight) / new_sum;
                    self.weight_sum = new_sum;
                }
                self.ref_h = self.ref_h.max(weight);
                self.rects.push(rect);
            }

            fn min_horizontal_gap(&self, rect: NormRect) -> f32 {
                self.rects
                    .iter()
                    .map(|other| (rect.x - other.right()).max(other.x - rect.right()).max(0.0))
                    .fold(f32::INFINITY, f32::min)
            }
        }

        let mut bands: Vec<VisualLine> = Vec::new();
        for r in rects {
            let primary = bands
                .iter()
                .enumerate()
                .filter_map(|(idx, band)| {
                    let line_h = band.ref_h.max(r.h).max(0.001);
                    let dy = (r.center_y() - band.center_y).abs();
                    (dy <= line_h * 0.65).then_some((idx, dy))
                })
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(idx, _)| idx);

            let target = primary.or_else(|| {
                bands
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, band)| {
                        let dy = (r.center_y() - band.center_y).abs();
                        let small_glyph = r.h <= band.ref_h * 0.75;
                        let near_line = dy <= band.ref_h * 1.05;
                        let near_x = band.min_horizontal_gap(r) <= band.ref_h * 3.5;
                        (small_glyph && near_line && near_x).then_some((idx, dy))
                    })
                    .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .map(|(idx, _)| idx)
            });

            if let Some(idx) = target {
                bands[idx].add(r);
            } else {
                bands.push(VisualLine::new(r));
            }
        }

        bands.sort_by(|a, b| {
            a.center_y
                .partial_cmp(&b.center_y)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut lines: Vec<NormRect> = Vec::with_capacity(bands.len());
        for mut band in bands {
            // Sort strictly left-to-right within each visual line so adjacent or overhanging
            // glyphs merge into one non-overlapping rect while wide column gutters split cleanly.
            band.rects.sort_by(|a, b| {
                a.x.partial_cmp(&b.x)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal))
            });

            let mut iter = band.rects.into_iter();
            let Some(mut cur) = iter.next() else {
                continue;
            };
            for r in iter {
                let line_h = band.ref_h.max(cur.h).max(r.h).max(0.001);
                let horizontal_gap = r.x - cur.right();
                if horizontal_gap <= line_h * 3.5 {
                    let x = cur.x.min(r.x);
                    let y = cur.y.min(r.y);
                    let right = cur.right().max(r.right());
                    let bottom = cur.bottom().max(r.bottom());
                    cur = NormRect {
                        x,
                        y,
                        w: right - x,
                        h: bottom - y,
                    };
                } else {
                    lines.push(cur);
                    cur = r;
                }
            }
            lines.push(cur);
        }
        lines
    }

    fn nearest_run(&self, p: NormPoint) -> Option<usize> {
        self.runs
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.text.chars().all(char::is_whitespace))
            .min_by(|(_, a), (_, b)| {
                dist2(p, a.rect)
                    .partial_cmp(&dist2(p, b.rect))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
    }

    fn runs_text(&self, lo: usize, hi: usize) -> String {
        let out = Self::join_runs(&self.runs[lo..=hi], self.page_aspect, false);
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn occurrence_at(&self, lo: usize, quote: &str) -> usize {
        let key = normalize_for_matching(quote);
        if key.is_empty() {
            return 0;
        }
        let start = self
            .dehyphenated_owner
            .iter()
            .position(|&r| r == lo)
            .unwrap_or(0);
        self.dehyphenated_letters
            .get(..start)
            .map_or(0, |s| s.matches(&key).count())
    }

    /// Copy-friendly text for a drag from `from` to `to` (preserving line breaks).
    pub fn selected_text(&self, from: NormPoint, to: NormPoint) -> Option<String> {
        let i0 = self.nearest_run(from)?;
        let i1 = self.nearest_run(to)?;
        let raw = Self::join_runs(&self.runs[i0.min(i1)..=i0.max(i1)], self.page_aspect, true);
        let text = raw
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n");
        (!text.trim().is_empty()).then_some(text)
    }

    /// Resolve a drag from `from` to `to` into a [`Selection`].
    pub fn select(&self, from: NormPoint, to: NormPoint) -> Option<Selection> {
        let i0 = self.nearest_run(from)?;
        let i1 = self.nearest_run(to)?;
        let (lo, hi) = (i0.min(i1), i0.max(i1));
        let quote = self.runs_text(lo, hi);
        if quote.trim().is_empty() {
            return None;
        }
        let occurrence = self.occurrence_at(lo, &quote);
        let ids: Vec<usize> = (lo..=hi).collect();
        let rects = self.group_lines(&ids);
        Some(Selection {
            quote,
            occurrence,
            rects,
        })
    }

    /// Return `true` when `point` lies over selectable PDF text (for I-beam cursor feedback).
    pub fn has_text_at(&self, point: NormPoint) -> bool {
        if self.runs.is_empty() {
            return false;
        }
        let cap_h = Self::cap_heights_for(&self.runs);
        let mut prev_non_ws: Option<usize> = None;

        for (i, run) in self.runs.iter().enumerate() {
            if run.text.chars().all(char::is_whitespace) {
                continue;
            }
            let line_h = cap_h[i].max(run.rect.h).max(0.001);
            let pad_x = (line_h * self.page_aspect * 0.35).max(0.003);
            let pad_y = (line_h * 0.25).max(0.003);
            if point.x >= run.rect.x - pad_x
                && point.x <= run.rect.right() + pad_x
                && point.y >= run.rect.y - pad_y
                && point.y <= run.rect.bottom() + pad_y
            {
                return true;
            }

            if let Some(pi) = prev_non_ws {
                let prev = &self.runs[pi];
                let pair_h = cap_h[pi].max(line_h).max(0.001);
                let same_baseline = (run.rect.center_y() - prev.rect.center_y()).abs() <= pair_h * 0.6;
                let gap = run.rect.x - prev.rect.right();
                if same_baseline && gap >= 0.0 && gap <= pair_h * self.page_aspect * 1.5 {
                    let pair_pad_y = (pair_h * 0.25).max(0.003);
                    let top = prev.rect.y.min(run.rect.y) - pair_pad_y;
                    let bottom = prev.rect.bottom().max(run.rect.bottom()) + pair_pad_y;
                    if point.x >= prev.rect.right()
                        && point.x <= run.rect.x
                        && point.y >= top
                        && point.y <= bottom
                    {
                        return true;
                    }
                }
            }
            prev_non_ws = Some(i);
        }

        false
    }

    fn run_at(&self, point: NormPoint) -> Option<usize> {
        if self.runs.is_empty() {
            return None;
        }
        let cap_h = Self::cap_heights_for(&self.runs);

        let mut direct_hit: Option<(usize, f32)> = None;
        let mut nearest_hit: Option<(usize, f32)> = None;

        for (i, run) in self.runs.iter().enumerate() {
            if run.text.chars().all(char::is_whitespace) {
                continue;
            }
            let r = run.rect;
            if point.x >= r.x && point.x <= r.right() && point.y >= r.y && point.y <= r.bottom() {
                let cx = r.x + r.w * 0.5;
                let cy = r.center_y();
                let d2 = (point.x - cx) * (point.x - cx) + (point.y - cy) * (point.y - cy);
                if direct_hit.is_none_or(|(_, best)| d2 < best) {
                    direct_hit = Some((i, d2));
                }
                continue;
            }

            let line_h = cap_h[i].max(r.h).max(0.001);
            let tol_x = (line_h * self.page_aspect * 0.85).max(0.012);
            let tol_y = (line_h * 0.6).max(0.008);
            let dx = (r.x - point.x).max(point.x - r.right()).max(0.0);
            let dy = (r.y - point.y).max(point.y - r.bottom()).max(0.0);
            if dx <= tol_x && dy <= tol_y {
                let d2 = dx * dx + dy * dy;
                if nearest_hit.is_none_or(|(_, best)| d2 < best) {
                    nearest_hit = Some((i, d2));
                }
            }
        }

        direct_hit.or(nearest_hit).map(|(i, _)| i)
    }

    /// Select the word at `point` (for double-click PDF selection).
    pub fn select_word_at(&self, point: NormPoint) -> Option<Selection> {
        let idx = self.run_at(point)?;
        let cap_h = Self::cap_heights_for(&self.runs);
        let gap_factor = Self::gap_factor_for(&self.runs);

        let is_word_run = |run: &Run| run.text.chars().any(char::is_alphanumeric);
        let is_connector_run = |run: &Run| {
            let mut chars = run.text.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('-' | '\'' | '\u{2019}' | '_'), None)
            )
        };
        let adjacent_same_word = |left: usize, right: usize| -> bool {
            let a = &self.runs[left];
            let b = &self.runs[right];
            if a.text.chars().all(char::is_whitespace) || b.text.chars().all(char::is_whitespace) {
                return false;
            }
            let line_h = cap_h[left].max(cap_h[right]).max(0.001);
            let cap_x = line_h * self.page_aspect;
            let same_baseline = (b.rect.center_y() - a.rect.center_y()).abs() <= line_h * 0.6;
            let no_gap = b.rect.x - a.rect.right() <= cap_x * gap_factor;
            let forward = b.rect.x >= a.rect.x - cap_x * 0.5;
            same_baseline && no_gap && forward
        };

        let mut lo = idx;
        let mut hi = idx;

        if is_word_run(&self.runs[idx]) {
            while lo > 0 {
                if adjacent_same_word(lo - 1, lo) && is_word_run(&self.runs[lo - 1]) {
                    lo -= 1;
                } else if lo >= 2
                    && adjacent_same_word(lo - 1, lo)
                    && is_connector_run(&self.runs[lo - 1])
                    && adjacent_same_word(lo - 2, lo - 1)
                    && is_word_run(&self.runs[lo - 2])
                {
                    lo -= 2;
                } else {
                    break;
                }
            }

            while hi + 1 < self.runs.len() {
                if adjacent_same_word(hi, hi + 1) && is_word_run(&self.runs[hi + 1]) {
                    hi += 1;
                } else if hi + 2 < self.runs.len()
                    && adjacent_same_word(hi, hi + 1)
                    && is_connector_run(&self.runs[hi + 1])
                    && adjacent_same_word(hi + 1, hi + 2)
                    && is_word_run(&self.runs[hi + 2])
                {
                    hi += 2;
                } else {
                    break;
                }
            }
        }

        let mut quote = self.runs_text(lo, hi);
        if lo == hi && is_word_run(&self.runs[lo]) {
            let trimmed = quote.trim_matches(|c: char| !c.is_alphanumeric());
            if !trimmed.is_empty() {
                quote = trimmed.to_string();
            }
        }
        if quote.trim().is_empty() {
            return None;
        }
        let occurrence = self.occurrence_at(lo, &quote);
        let ids: Vec<usize> = (lo..=hi).collect();
        let rects = self.group_lines(&ids);
        Some(Selection {
            quote,
            occurrence,
            rects,
        })
    }

    /// Select the visual line at `point` within the same column (for triple-click PDF selection).
    pub fn select_line_at(&self, point: NormPoint) -> Option<Selection> {
        let idx = self.run_at(point)?;
        let cap_h = Self::cap_heights_for(&self.runs);

        let mut lo = idx;
        let mut left_anchor = idx;
        let mut cur = idx;
        while cur > 0 {
            cur -= 1;
            if self.runs[cur].text.chars().all(char::is_whitespace) {
                continue;
            }
            let a = &self.runs[cur];
            let b = &self.runs[left_anchor];
            let line_h = cap_h[cur].max(cap_h[left_anchor]).max(0.001);
            let same_baseline = (a.rect.center_y() - b.rect.center_y()).abs() <= line_h * 0.6;
            let gap = b.rect.x - a.rect.right();
            let same_column = gap <= line_h * 3.5 && a.rect.x <= b.rect.x + line_h * 0.5;
            if same_baseline && same_column {
                lo = cur;
                left_anchor = cur;
            } else {
                break;
            }
        }

        let mut hi = idx;
        let mut right_anchor = idx;
        let mut cur = idx;
        while cur + 1 < self.runs.len() {
            cur += 1;
            if self.runs[cur].text.chars().all(char::is_whitespace) {
                continue;
            }
            let a = &self.runs[right_anchor];
            let b = &self.runs[cur];
            let line_h = cap_h[right_anchor].max(cap_h[cur]).max(0.001);
            let same_baseline = (b.rect.center_y() - a.rect.center_y()).abs() <= line_h * 0.6;
            let gap = b.rect.x - a.rect.right();
            let same_column = gap <= line_h * 3.5 && b.rect.right() >= a.rect.right() - line_h * 0.5;
            if same_baseline && same_column {
                hi = cur;
                right_anchor = cur;
            } else {
                break;
            }
        }

        let quote = self.runs_text(lo, hi);
        if quote.trim().is_empty() {
            return None;
        }
        let occurrence = self.occurrence_at(lo, &quote);
        let ids: Vec<usize> = (lo..=hi).collect();
        let rects = self.group_lines(&ids);
        Some(Selection {
            quote,
            occurrence,
            rects,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, x: f32, y: f32, w: f32, h: f32) -> Run {
        Run {
            text: text.to_string(),
            rect: NormRect { x, y, w, h },
        }
    }

    #[test]
    fn handles_ligatures_quotes_and_dashes() {
        let pt = PageText::from_runs(vec![
            run("e\u{FB03}cacy", 0.10, 0.10, 0.10, 0.02),
            run(" ", 0.20, 0.10, 0.01, 0.02),
            run("\u{201C}high\u{2013}risk\u{201D}", 0.22, 0.10, 0.14, 0.02),
        ]);
        let rects = pt.locate("efficacy \"high-risk\"", 0);
        assert_eq!(rects.len(), 1);
    }

    #[test]
    fn handles_cross_line_hyphenation_both_ways() {
        let pt = PageText::from_runs(vec![
            run("inter-", 0.10, 0.10, 0.10, 0.02),
            run("vention", 0.10, 0.14, 0.12, 0.02),
            run(" ", 0.22, 0.14, 0.01, 0.02),
            run("full-", 0.24, 0.14, 0.08, 0.02),
            run("text", 0.10, 0.18, 0.08, 0.02),
        ]);
        // Wrapped word without hyphen in quote
        assert_eq!(pt.locate("intervention", 0).len(), 2);
        // Compound word with hyphen in quote
        assert_eq!(pt.locate("full-text", 0).len(), 2);
        // Mixed quote containing BOTH dropped wrapped hyphen and kept compound hyphen
        assert_eq!(pt.locate("intervention full-text", 0).len(), 3);
    }

    #[test]
    fn does_not_accept_partial_match() {
        let pt = PageText::from_runs(vec![
            run("randomized", 0.10, 0.10, 0.15, 0.02),
            run(" ", 0.25, 0.10, 0.01, 0.02),
            run("controlled", 0.26, 0.10, 0.15, 0.02),
            run(" ", 0.41, 0.10, 0.01, 0.02),
            run("trial", 0.42, 0.10, 0.08, 0.02),
        ]);
        // Hallucinated word at end must NOT partially match
        assert!(pt.locate("randomized controlled trial in adults", 0).is_empty());
        assert_eq!(pt.locate("randomized controlled trial", 0).len(), 1);
    }

    #[test]
    fn ingests_ocr_word_boxes() {
        let pt = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Pediatric".into(),
                rect: NormRect {
                    x: 0.10,
                    y: 0.10,
                    w: 0.12,
                    h: 0.025,
                },
            },
            OcrWord {
                text: "inpatients".into(),
                rect: NormRect {
                    x: 0.24,
                    y: 0.10,
                    w: 0.14,
                    h: 0.025,
                },
            },
        ]);
        assert_eq!(pt.text(), "Pediatric inpatients");
        let rects = pt.locate("pediatric inpatients", 0);
        assert_eq!(rects.len(), 1);
        assert!((rects[0].x - 0.10).abs() < 1e-4);
        assert!((rects[0].right() - 0.38).abs() < 1e-4);
    }

    #[test]
    fn flag_search_respects_word_boundaries() {
        let pt = PageText::from_runs(vec![
            run("ratio", 0.10, 0.10, 0.08, 0.02),
            run(" ", 0.18, 0.10, 0.01, 0.02),
            run("rat", 0.20, 0.10, 0.05, 0.02),
            run(" ", 0.25, 0.10, 0.01, 0.02),
            run("model", 0.27, 0.10, 0.09, 0.02),
        ]);
        let hits = pt.find_flag_matches("rat");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].matched_text, "rat");
    }

    #[test]
    fn group_lines_splits_two_column_gutter() {
        let pt = PageText::from_runs(vec![
            run("left", 0.10, 0.20, 0.08, 0.02),
            run("right", 0.55, 0.20, 0.08, 0.02),
        ]);
        let rects = pt.group_lines(&[0, 1]);
        assert_eq!(rects.len(), 2);
    }

    #[test]
    fn page_search_handles_case_hyphenation_and_snippet_window() {
        let mut words = Vec::new();
        for i in 0..12 {
            words.push(OcrWord {
                text: format!("prefix{i}"),
                rect: NormRect {
                    x: 0.05 + (i % 6) as f32 * 0.14,
                    y: 0.05 + (i / 6) as f32 * 0.04,
                    w: 0.11,
                    h: 0.02,
                },
            });
        }
        words.push(OcrWord {
            text: "inter-".into(),
            rect: NormRect {
                x: 0.05,
                y: 0.14,
                w: 0.09,
                h: 0.02,
            },
        });
        words.push(OcrWord {
            text: "vention".into(),
            rect: NormRect {
                x: 0.05,
                y: 0.18,
                w: 0.10,
                h: 0.02,
            },
        });
        for i in 0..12 {
            words.push(OcrWord {
                text: format!("suffix{i}"),
                rect: NormRect {
                    x: 0.05 + (i % 6) as f32 * 0.14,
                    y: 0.24 + (i / 6) as f32 * 0.04,
                    w: 0.11,
                    h: 0.02,
                },
            });
        }

        let pt = PageText::from_ocr_words(words);
        assert!(pt.search("   ").is_empty());

        let hits = pt.search("INTERVENTION");
        assert_eq!(hits.len(), 1);
        let (rects, snippet) = &hits[0];
        assert_eq!(rects.len(), 2);
        assert!(
            snippet.contains("inter-") && snippet.contains("vention"),
            "snippet should include matched span: {snippet:?}"
        );
        assert!(
            snippet.chars().count() <= 100,
            "snippet should stay concise around 90 chars, got {}: {snippet:?}",
            snippet.chars().count()
        );
        assert!(snippet.starts_with("..."));
        assert!(snippet.ends_with("..."));
    }

    #[test]
    fn select_word_at_handles_glyph_runs_punctuation_and_ocr_words() {
        let chars: Vec<&str> = vec![
            "(", "a", "d", "u", "l", "t", "s", ")", " ", "C", "O", "V", "I", "D", "-", "1", "9",
            ".",
        ];
        let mut runs = Vec::new();
        for (i, ch) in chars.iter().enumerate() {
            runs.push(run(ch, 0.10 + i as f32 * 0.015, 0.10, 0.014, 0.02));
        }
        let pt = PageText::from_runs(runs);

        let sel = pt.select_word_at(NormPoint { x: 0.145, y: 0.11 }).unwrap();
        assert_eq!(sel.quote, "adults");
        assert_eq!(sel.rects.len(), 1);

        let hyphen_sel = pt.select_word_at(NormPoint { x: 0.27, y: 0.11 }).unwrap();
        assert_eq!(hyphen_sel.quote, "COVID-19");

        assert!(pt.select_word_at(NormPoint { x: 0.90, y: 0.90 }).is_none());

        let ocr_pt = PageText::from_ocr_words(vec![
            OcrWord {
                text: "clinics.".into(),
                rect: NormRect {
                    x: 0.10,
                    y: 0.20,
                    w: 0.12,
                    h: 0.025,
                },
            },
        ]);
        let ocr_sel = ocr_pt
            .select_word_at(NormPoint { x: 0.15, y: 0.21 })
            .unwrap();
        assert_eq!(ocr_sel.quote, "clinics");
    }

    #[test]
    fn select_line_at_respects_lines_and_two_column_gutters() {
        let pt = PageText::from_runs(vec![
            run("Patients", 0.08, 0.10, 0.10, 0.02),
            run(" ", 0.18, 0.10, 0.01, 0.02),
            run("enrolled", 0.20, 0.10, 0.10, 0.02),
            run("Controls", 0.55, 0.10, 0.10, 0.02),
            run(" ", 0.65, 0.10, 0.01, 0.02),
            run("matched", 0.67, 0.10, 0.10, 0.02),
            run("Second", 0.08, 0.15, 0.09, 0.02),
            run(" ", 0.17, 0.15, 0.01, 0.02),
            run("line", 0.19, 0.15, 0.06, 0.02),
        ]);

        let left_line = pt.select_line_at(NormPoint { x: 0.12, y: 0.11 }).unwrap();
        assert_eq!(left_line.quote, "Patients enrolled");
        assert_eq!(left_line.rects.len(), 1);

        let right_line = pt.select_line_at(NormPoint { x: 0.60, y: 0.11 }).unwrap();
        assert_eq!(right_line.quote, "Controls matched");
        assert_eq!(right_line.rects.len(), 1);

        let second_line = pt.select_line_at(NormPoint { x: 0.21, y: 0.16 }).unwrap();
        assert_eq!(second_line.quote, "Second line");

        assert!(pt.select_line_at(NormPoint { x: 0.42, y: 0.11 }).is_none());
    }

    #[test]
    fn has_text_at_distinguishes_text_spaces_margins_and_gutters() {
        let empty = PageText::default();
        assert!(!empty.has_text_at(NormPoint { x: 0.5, y: 0.5 }));

        let pt = PageText::from_runs(vec![
            run("Alpha", 0.10, 0.20, 0.08, 0.02),
            run(" ", 0.18, 0.20, 0.01, 0.02),
            run("Beta", 0.195, 0.20, 0.07, 0.02),
            run("Column2", 0.60, 0.20, 0.10, 0.02),
        ]);

        assert!(pt.has_text_at(NormPoint { x: 0.14, y: 0.21 }));
        assert!(pt.has_text_at(NormPoint { x: 0.188, y: 0.21 }));
        assert!(!pt.has_text_at(NormPoint { x: 0.42, y: 0.21 }));
        assert!(!pt.has_text_at(NormPoint { x: 0.14, y: 0.80 }));
        assert!(!pt.has_text_at(NormPoint { x: 0.01, y: 0.01 }));
    }

    #[test]
    fn merges_same_line_glyphs_with_baseline_jitter_and_scripts_without_overlap() {
        // Five words on one visual line with slight vertical baseline jitter.
        let jittered = PageText::from_runs(vec![
            run("Randomized", 0.10, 0.200, 0.08, 0.020),
            run(" ", 0.18, 0.200, 0.01, 0.020),
            run("trial", 0.20, 0.202, 0.08, 0.020),
            run(" ", 0.28, 0.202, 0.01, 0.020),
            run("in", 0.30, 0.199, 0.08, 0.020),
            run(" ", 0.38, 0.199, 0.01, 0.020),
            run("adult", 0.40, 0.201, 0.08, 0.020),
            run(" ", 0.48, 0.201, 0.01, 0.020),
            run("patients", 0.50, 0.200, 0.08, 0.020),
        ]);

        let located = jittered.locate("Randomized trial in adult patients", 0);
        assert_eq!(located.len(), 1, "jittered line should merge into one rect: {located:?}");
        assert!((located[0].x - 0.10).abs() < 1e-4);
        assert!((located[0].right() - 0.58).abs() < 1e-4);
        assert!((located[0].y - 0.199).abs() < 1e-4);
        assert!((located[0].bottom() - 0.222).abs() < 1e-4);

        let hits = jittered.search("Randomized trial in adult patients");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0.len(), 1);

        let sel = jittered
            .select(NormPoint { x: 0.11, y: 0.21 }, NormPoint { x: 0.57, y: 0.21 })
            .unwrap();
        assert_eq!(sel.rects.len(), 1);

        // Per-glyph runs mixing ascenders, x-height, descender, italic overhang, superscript,
        // subscript, and punctuation on a single visual line.
        let glyphs = PageText::from_runs(vec![
            run("H", 0.100, 0.100, 0.014, 0.020),
            run("2", 0.115, 0.117, 0.008, 0.008),
            run("O", 0.124, 0.100, 0.014, 0.020),
            run(" ", 0.139, 0.108, 0.006, 0.012),
            run("g", 0.146, 0.108, 0.011, 0.017),
            run("a", 0.156, 0.108, 0.010, 0.012),
            run("s", 0.165, 0.109, 0.009, 0.012),
            run("1", 0.175, 0.095, 0.007, 0.008),
            run(".", 0.183, 0.118, 0.004, 0.002),
        ]);
        let glyph_rects = glyphs.locate("H2O gas1.", 0);
        assert_eq!(
            glyph_rects.len(),
            1,
            "mixed glyph heights and scripts on one line should merge into one rect: {glyph_rects:?}"
        );
        assert!((glyph_rects[0].x - 0.100).abs() < 1e-4);
        assert!((glyph_rects[0].right() - 0.187).abs() < 1e-4);

        // Two-column lines with vertical jitter must still split at the gutter without overlap.
        let two_col = PageText::from_runs(vec![
            run("Col1A", 0.08, 0.201, 0.09, 0.020),
            run("Col1B", 0.19, 0.199, 0.09, 0.020),
            run("Col2A", 0.55, 0.202, 0.09, 0.020),
            run("Col2B", 0.66, 0.200, 0.09, 0.020),
        ]);
        let col_rects = two_col.group_lines(&[0, 1, 2, 3]);
        assert_eq!(col_rects.len(), 2, "two-column gutter must stay split: {col_rects:?}");
        assert!(col_rects[0].right() < col_rects[1].x);
        assert!((col_rects[0].x - 0.08).abs() < 1e-4);
        assert!((col_rects[0].right() - 0.28).abs() < 1e-4);
        assert!((col_rects[1].x - 0.55).abs() < 1e-4);
        assert!((col_rects[1].right() - 0.75).abs() < 1e-4);
    }
}
