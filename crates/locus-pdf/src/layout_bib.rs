//! Pure page-1 visual layout extractor for bibliography metadata.
//!
//! Uses only normalized run bounding boxes (`PageText.runs`) and `page_height_pt`
//! so native PDFs and OCR'd scanned pages share the exact same extraction rules.

use regex::Regex;
use std::sync::LazyLock;

use crate::text::{NormRect, PageText};

/// Fallback height/width aspect ratio (US Letter 792/612) used to translate normalized
/// Y glyph heights into normalized X word-gap thresholds.
const DEFAULT_PAGE_ASPECT: f32 = 792.0 / 612.0;

/// Metadata extracted purely from page-1 (and optional page-2 header) visual layout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutBibliography {
    pub title: Option<String>,
    pub authors: Option<String>,
    pub journal: Option<String>,
    pub date: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunKind {
    Normal,
    Superscript,
}

#[derive(Clone, Debug)]
struct PositionedToken {
    text: String,
    rect: NormRect,
    kind: RunKind,
    /// Explicit whitespace run immediately preceded this token in the source stream.
    preceded_by_space: bool,
}

/// A visually grouped horizontal line on a page.
#[derive(Clone, Debug)]
pub(crate) struct VisualLine {
    pub(crate) y_top: f32,
    pub(crate) y_bottom: f32,
    pub(crate) font_h_pt: f32,
    pub(crate) text: String,
    /// Line text with superscript runs stripped (replacing name-separating markers with spaces).
    pub(crate) text_no_sup: String,
    /// Line text with author-separating superscript blocks converted to commas where needed.
    pub(crate) author_text: String,
}

/// Extract title, authors, journal, and publication date from page-1 visual layout
/// (plus an optional page-2 running header fallback for journal/date).
pub fn extract_layout_bibliography(
    page1: &PageText,
    page2: Option<&PageText>,
    page_height_pt: f32,
) -> LayoutBibliography {
    let page_h = if page_height_pt.is_finite() && page_height_pt > 0.0 {
        page_height_pt
    } else {
        792.0
    };

    let lines = group_visual_lines(page1, page_h);
    if lines.is_empty() {
        return LayoutBibliography::default();
    }

    let body_h_pt = estimate_body_height_pt(&lines);
    let title_match = extract_title(&lines, body_h_pt, page_h);
    let authors = title_match
        .as_ref()
        .and_then(|t| extract_authors(&lines, t.end_idx, t.y_bottom));
    let title = title_match.as_ref().map(|t| t.text.clone());

    let page2_lines = page2
        .map(|p| group_visual_lines(p, page_h))
        .unwrap_or_default();
    let (journal, date) = extract_journal_and_date(
        &lines,
        &page2_lines,
        title.as_deref(),
        authors.as_deref(),
    );

    LayoutBibliography {
        title,
        authors,
        journal,
        date,
    }
}

/// Group `PageText` runs into visual lines ordered top-to-bottom, with tokens sorted left-to-right.
pub(crate) fn group_visual_lines(page: &PageText, page_height_pt: f32) -> Vec<VisualLine> {
    let page_h = if page_height_pt.is_finite() && page_height_pt > 0.0 {
        page_height_pt
    } else {
        792.0
    };

    let mut tokens = Vec::with_capacity(page.runs.len());
    let mut saw_space = false;
    for run in &page.runs {
        if !is_valid_rect(run.rect) {
            continue;
        }
        if run.text.chars().all(char::is_whitespace) {
            saw_space = true;
            continue;
        }
        let cleaned = run.text.trim();
        if cleaned.is_empty() {
            saw_space = true;
            continue;
        }
        tokens.push(PositionedToken {
            text: cleaned.to_string(),
            rect: run.rect,
            kind: RunKind::Normal,
            preceded_by_space: saw_space,
        });
        saw_space = false;
    }

    if tokens.is_empty() {
        return Vec::new();
    }

    // Detect whether the stream consists mostly of single glyphs (native PDF) or multi-char words (OCR).
    let single_char_count = tokens.iter().filter(|t| t.text.chars().count() == 1).count();
    let glyph_mode = single_char_count * 2 >= tokens.len();

    // Cluster taller tokens first so ascenders anchor baselines instead of tiny superscripts.
    let mut order: Vec<usize> = (0..tokens.len()).collect();
    order.sort_by(|&a, &b| {
        tokens[b]
            .rect
            .h
            .total_cmp(&tokens[a].rect.h)
            .then_with(|| tokens[a].rect.y.total_cmp(&tokens[b].rect.y))
            .then_with(|| tokens[a].rect.x.total_cmp(&tokens[b].rect.x))
    });

    struct Cluster {
        center_y: f32,
        weight_sum: f32,
        ref_h: f32,
        y_top: f32,
        y_bottom: f32,
        indices: Vec<usize>,
    }

    impl Cluster {
        fn new(idx: usize, r: NormRect) -> Self {
            let weight = r.h.max(0.002);
            Self {
                center_y: r.center_y(),
                weight_sum: weight,
                ref_h: weight,
                y_top: r.y,
                y_bottom: r.bottom(),
                indices: vec![idx],
            }
        }

        fn add(&mut self, idx: usize, r: NormRect) {
            let weight = r.h.max(0.002);
            if weight >= self.ref_h * 0.65 {
                let new_sum = self.weight_sum + weight;
                self.center_y =
                    (self.center_y * self.weight_sum + r.center_y() * weight) / new_sum;
                self.weight_sum = new_sum;
                self.y_top = self.y_top.min(r.y);
                self.y_bottom = self.y_bottom.max(r.bottom());
            }
            self.ref_h = self.ref_h.max(weight);
            self.indices.push(idx);
        }
    }

    let mut clusters: Vec<Cluster> = Vec::new();
    for idx in order {
        let r = tokens[idx].rect;
        let is_sup_glyph = is_superscript_candidate(&tokens[idx].text);

        let mut best: Option<(usize, f32)> = None;
        for (ci, cluster) in clusters.iter().enumerate() {
            let line_h = cluster.ref_h.max(r.h).max(0.004);
            let dy = (r.center_y() - cluster.center_y).abs();

            let matches_baseline = dy <= line_h * 0.55;
            let matches_superscript = is_sup_glyph
                && r.h < cluster.ref_h * 0.78
                && r.center_y() <= cluster.center_y
                && r.center_y() >= cluster.y_top - cluster.ref_h * 0.35
                && r.bottom() >= cluster.y_top - cluster.ref_h * 0.15;

            if (matches_baseline || matches_superscript)
                && best.is_none_or(|(_, prev_dy)| dy < prev_dy)
            {
                best = Some((ci, dy));
            }
        }

        if let Some((ci, _)) = best {
            clusters[ci].add(idx, r);
        } else {
            clusters.push(Cluster::new(idx, r));
        }
    }

    // Sort clusters top-to-bottom.
    clusters.sort_by(|a, b| a.center_y.total_cmp(&b.center_y));

    let mut lines = Vec::with_capacity(clusters.len());
    for mut cluster in clusters {
        cluster.indices.sort_by(|&a, &b| {
            tokens[a]
                .rect
                .x
                .total_cmp(&tokens[b].rect.x)
                .then_with(|| tokens[a].rect.y.total_cmp(&tokens[b].rect.y))
        });

        // Compute raw line height statistics ignoring zero-height tokens.
        let mut heights_pt: Vec<f32> = cluster
            .indices
            .iter()
            .map(|&i| tokens[i].rect.h * page_h)
            .filter(|&h| h.is_finite() && h > 0.0)
            .collect();
        heights_pt.sort_by(f32::total_cmp);

        let raw_median_pt = percentile_sorted(&heights_pt, 0.50);
        // Filter tiny superscripts/punctuation when computing representative line height.
        let body_heights_pt: Vec<f32> = heights_pt
            .iter()
            .copied()
            .filter(|&h| h >= raw_median_pt * 0.65)
            .collect();
        let font_h_pt = if body_heights_pt.is_empty() {
            raw_median_pt
        } else {
            percentile_sorted(&body_heights_pt, 0.75)
        };
        let font_h_norm = (font_h_pt / page_h).max(0.004);

        // Classify superscript tokens inside this line.
        let mut main_center_y_vals: Vec<f32> = cluster
            .indices
            .iter()
            .filter(|&&i| tokens[i].rect.h * page_h >= font_h_pt * 0.70)
            .map(|&i| tokens[i].rect.center_y())
            .collect();
        main_center_y_vals.sort_by(f32::total_cmp);
        let main_center_y = if main_center_y_vals.is_empty() {
            cluster.center_y
        } else {
            percentile_sorted(&main_center_y_vals, 0.50)
        };

        for &i in &cluster.indices {
            let tok = &mut tokens[i];
            let tok_h_pt = tok.rect.h * page_h;
            let raised = tok.rect.center_y() < main_center_y - font_h_norm * 0.14;
            let smaller = font_h_pt > 0.0 && tok_h_pt > 0.0 && tok_h_pt < font_h_pt * 0.76;
            if smaller && raised && is_superscript_candidate(&tok.text) {
                tok.kind = RunKind::Superscript;
            } else {
                tok.kind = RunKind::Normal;
            }
        }

        // Compute normalized bounds from main tokens (fallback to all tokens).
        let mut y_top = f32::INFINITY;
        let mut y_bottom = f32::NEG_INFINITY;
        for &i in &cluster.indices {
            let tok = &tokens[i];
            if tok.kind == RunKind::Normal {
                y_top = y_top.min(tok.rect.y);
                y_bottom = y_bottom.max(tok.rect.bottom());
            }
        }
        if !y_top.is_finite() || !y_bottom.is_finite() {
            y_top = cluster.y_top;
            y_bottom = cluster.y_bottom;
        }

        let gap_threshold = font_h_norm * DEFAULT_PAGE_ASPECT * if glyph_mode { 0.24 } else { 0.08 };
        let (text, text_no_sup, author_text) =
            build_line_texts(&cluster.indices, &tokens, gap_threshold, glyph_mode);

        if text.trim().is_empty() {
            continue;
        }

        lines.push(VisualLine {
            y_top: y_top.clamp(0.0, 1.0),
            y_bottom: y_bottom.clamp(0.0, 1.0),
            font_h_pt,
            text,
            text_no_sup,
            author_text,
        });
    }

    lines
}

fn build_line_texts(
    indices: &[usize],
    tokens: &[PositionedToken],
    gap_threshold: f32,
    glyph_mode: bool,
) -> (String, String, String) {
    let mut text = String::new();
    let mut text_no_sup = String::new();
    let mut author_text = String::new();

    let mut prev_rect: Option<NormRect> = None;
    let mut prev_normal_rect: Option<NormRect> = None;
    let mut prev_was_sup = false;

    for (pos, &idx) in indices.iter().enumerate() {
        let tok = &tokens[idx];
        let gap_all = prev_rect
            .map(|pr| tok.rect.x - pr.right())
            .unwrap_or(0.0);
        let need_space_all = prev_rect.is_some()
            && (gap_all > gap_threshold
                || (!glyph_mode && (tok.preceded_by_space || gap_all > 0.001))
                || (glyph_mode && tok.preceded_by_space && gap_all > gap_threshold * 0.45));

        if need_space_all && !text.ends_with(' ') {
            text.push(' ');
        }
        text.push_str(&tok.text);
        prev_rect = Some(tok.rect);

        if tok.kind == RunKind::Superscript {
            prev_was_sup = true;
            continue;
        }

        let gap_normal = prev_normal_rect
            .map(|pr| tok.rect.x - pr.right())
            .unwrap_or(0.0);
        let need_space_normal = prev_normal_rect.is_some()
            && (gap_normal > gap_threshold
                || (!glyph_mode && (tok.preceded_by_space || gap_normal > 0.001))
                || (glyph_mode && tok.preceded_by_space && gap_normal > gap_threshold * 0.45));

        if need_space_normal && !text_no_sup.is_empty() && !text_no_sup.ends_with(' ') {
            text_no_sup.push(' ');
        }
        text_no_sup.push_str(&tok.text);

        if prev_was_sup && !author_text.is_empty() {
            let trimmed_end = author_text.trim_end();
            let starts_upper = tok.text.chars().next().is_some_and(char::is_uppercase);
            let ends_punct = trimmed_end.ends_with([',', ';']);
            if starts_upper && !ends_punct && pos > 0 {
                // Superscript affiliation marker directly separated two author names without a comma.
                author_text.push_str(", ");
            } else if need_space_normal && !author_text.ends_with(' ') {
                author_text.push(' ');
            }
        } else if need_space_normal && !author_text.is_empty() && !author_text.ends_with(' ') {
            author_text.push(' ');
        }
        author_text.push_str(&tok.text);

        prev_normal_rect = Some(tok.rect);
        prev_was_sup = false;
    }

    (
        collapse_ws(&text),
        collapse_ws(&text_no_sup),
        collapse_ws(&author_text),
    )
}

fn is_valid_rect(r: NormRect) -> bool {
    r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite() && r.w >= 0.0 && r.h >= 0.0
}

fn is_superscript_candidate(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            c.is_ascii_digit()
                || matches!(
                    c,
                    '*' | '†'
                        | '‡'
                        | '§'
                        | '¶'
                        | '‖'
                        | '#'
                        | ','
                        | ';'
                        | '-'
                        | '–'
                        | '−'
                        | 'ᵃ'..='ᵍ'
                        | '¹'
                        | '²'
                        | '³'
                        | '⁰'
                        | '⁴'..='⁹'
                        | '⁺'
                        | '⁻'
                )
        })
}

fn percentile_sorted(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Estimate body text height in PDF points using character-weighted mode (0.5 pt buckets),
/// falling back to the median line height for sparse pages.
fn estimate_body_height_pt(lines: &[VisualLine]) -> f32 {
    use std::collections::HashMap;

    let mut bucket_weight: HashMap<i32, usize> = HashMap::new();
    let mut fallback: Vec<f32> = Vec::new();
    for line in lines {
        if !line.font_h_pt.is_finite() || line.font_h_pt <= 0.0 {
            continue;
        }
        let chars = line.text.chars().filter(|c| !c.is_whitespace()).count();
        if chars == 0 {
            continue;
        }
        fallback.push(line.font_h_pt);
        if chars >= 10 {
            let bucket = (line.font_h_pt * 2.0).round() as i32;
            *bucket_weight.entry(bucket).or_insert(0) += chars;
        }
    }

    if let Some((&best_bucket, _)) = bucket_weight
        .iter()
        .max_by_key(|&(bucket, weight)| (*weight, -*bucket))
    {
        return best_bucket as f32 / 2.0;
    }

    fallback.sort_by(f32::total_cmp);
    percentile_sorted(&fallback, 0.50)
}

/// Join wrapped lines carefully, dehyphenating lowercase word-break hyphens.
pub(crate) fn join_lines_dehyphenated(lines: &[&str]) -> String {
    let mut out = String::new();
    for raw in lines {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if out.is_empty() {
            out.push_str(line);
            continue;
        }

        let ends_hyphen = out.ends_with(['-', '\u{2010}', '\u{2011}', '\u{00AD}']);
        if ends_hyphen {
            let prev_char = out.chars().rev().nth(1);
            let next_char = line.chars().next();
            if let (Some(prev), Some(next)) = (prev_char, next_char) {
                if prev.is_alphabetic() && next.is_lowercase() {
                    out.pop();
                    out.push_str(line);
                    continue;
                }
                if prev.is_alphanumeric() && next.is_alphanumeric() {
                    // Keep compound/acronym hyphen (e.g. "SARS-" + "CoV-2") without inserting a space.
                    out.push_str(line);
                    continue;
                }
            }
        }

        out.push(' ');
        out.push_str(line);
    }
    collapse_ws(&out)
}

struct TitleMatch {
    text: String,
    end_idx: usize,
    y_bottom: f32,
}

fn is_article_type_banner(lower: &str) -> bool {
    let trimmed = lower
        .trim_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace())
        .trim();
    matches!(
        trimmed,
        "regular article"
            | "regular articles"
            | "regular paper"
            | "original article"
            | "original articles"
            | "original research"
            | "original investigation"
            | "original paper"
            | "original contribution"
            | "feature article"
            | "full article"
            | "full paper"
            | "invited article"
            | "invited review"
            | "invited commentary"
            | "brief report"
            | "brief reports"
            | "brief communication"
            | "short report"
            | "short communication"
            | "research article"
            | "research letter"
            | "research report"
            | "research paper"
            | "case report"
            | "case series"
            | "case study"
            | "case vignette"
            | "review article"
            | "systematic review"
            | "meta-analysis"
            | "meta analysis"
            | "narrative review"
            | "clinical review"
            | "mini-review"
            | "review"
            | "clinical report"
            | "clinical trial"
            | "clinical study"
            | "clinical practice"
            | "clinical investigation"
            | "clinical observation"
            | "clinical note"
            | "technical note"
            | "scientific report"
            | "preliminary report"
            | "preliminary communication"
            | "rapid communication"
            | "special article"
            | "special report"
            | "editorial"
            | "editorial comment"
            | "comment"
            | "comments"
            | "commentary"
            | "perspective"
            | "viewpoint"
            | "opinion"
            | "debate"
            | "reply"
            | "correspondence"
            | "letter to the editor"
            | "guideline"
            | "guidelines"
            | "consensus statement"
            | "practice guideline"
            | "practice update"
            | "journal club"
            | "front matter"
            | "cover page"
            | "table of contents"
            | "erratum"
            | "errata"
            | "corrigendum"
            | "correction"
            | "addendum"
            | "retraction"
            | "withdrawal"
            | "expression of concern"
            | "supplement"
            | "open access"
            | "peer reviewed"
            | "accepted manuscript"
            | "author manuscript"
            | "article in press"
            | "preprint"
            | "major article"
            | "concise communication"
    )
}

/// Returns true when `raw` is a journal section rubric, article type, or placeholder label
/// rather than a real author name or author group.
pub(crate) fn is_non_author_label(raw: &str) -> bool {
    let collapsed = collapse_ws(raw);
    let trimmed = collapsed
        .trim_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace() && c != '-')
        .trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();
    if is_article_type_banner(&lower) {
        return true;
    }
    if matches!(
        lower.as_str(),
        "an author"
            | "the author"
            | "author"
            | "authors"
            | "author name"
            | "author names"
            | "no author"
            | "no authors"
            | "unknown"
            | "unknown author"
            | "unknown authors"
            | "anonymous"
            | "anon"
            | "n/a"
            | "na"
            | "none"
            | "null"
            | "nil"
            | "tbd"
            | "tba"
            | "not available"
            | "not specified"
            | "not listed"
            | "not provided"
            | "not found"
            | "unlisted"
            | "unspecified"
            | "various"
            | "various authors"
            | "multiple authors"
            | "staff"
            | "editorial staff"
            | "editorial board"
            | "editor"
            | "editors"
            | "the editor"
            | "publisher"
            | "admin"
            | "administrator"
            | "user"
            | "guest"
            | "default"
            | "owner"
            | "reviewer"
            | "corresponding author"
            | "state of the art"
            | "et al"
            | "et al."
            | "letters"
            | "letter"
            | "news"
            | "notice"
    ) {
        return true;
    }

    // Reject 2-3 word title/section rubrics such as "Regular Article" or "Invited Commentary"
    // without blocking real surnames like "Short" or "Long".
    let words: Vec<&str> = lower.split_whitespace().collect();
    if (2..=3).contains(&words.len()) {
        const RUBRIC_HEADS: &[&str] = &[
            "regular",
            "original",
            "research",
            "brief",
            "short",
            "rapid",
            "case",
            "review",
            "special",
            "clinical",
            "major",
            "concise",
            "feature",
            "invited",
            "full",
            "preliminary",
            "scientific",
            "technical",
            "systematic",
            "narrative",
            "editorial",
            "mini",
            "mini-review",
            "peer",
            "open",
            "accepted",
            "author",
            "practice",
            "annual",
            "state-of-the-art",
        ];
        const RUBRIC_TAILS: &[&str] = &[
            "article",
            "articles",
            "paper",
            "papers",
            "report",
            "reports",
            "review",
            "reviews",
            "communication",
            "communications",
            "commentary",
            "comment",
            "comments",
            "editorial",
            "note",
            "notes",
            "letter",
            "letters",
            "study",
            "studies",
            "trial",
            "trials",
            "investigation",
            "contribution",
            "manuscript",
            "vignette",
            "series",
            "update",
            "updates",
            "guideline",
            "guidelines",
            "observation",
            "observations",
            "correspondence",
            "perspective",
            "overview",
            "summary",
            "author",
            "authors",
        ];
        if RUBRIC_HEADS.contains(&words[0]) && RUBRIC_TAILS.contains(&words[words.len() - 1]) {
            return true;
        }
    }

    false
}

fn is_chrome_or_banner(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();
    if is_article_type_banner(&lower) {
        return true;
    }

    const NOISE_SUBSTRINGS: &[&str] = &[
        "downloaded from",
        "www.",
        "http://",
        "https://",
        "copyright",
        "©",
        "all rights reserved",
        "elsevier",
        "lippincott",
        "wolters kluwer",
        "ovid",
        "springer",
        "wiley",
        "issn",
        "doi:",
        "doi.org",
        "pmid:",
        "pmcid:",
        "all rights",
        "unauthorized reproduction",
        "printed in ",
        "available online",
        "article history",
        "journal homepage",
        "crossmark",
        "check for updates",
    ];
    if NOISE_SUBSTRINGS.iter().any(|p| lower.contains(p)) {
        return true;
    }

    const NOISE_PREFIXES: &[&str] = &[
        "regular article",
        "original article",
        "brief report",
        "short communication",
        "research article",
        "case report",
        "review article",
        "special article",
        "clinical report",
        "rapid communication",
        "received ",
        "received:",
        "accepted ",
        "accepted:",
        "revised ",
        "revised:",
        "published ",
        "published:",
        "corresponding author",
        "correspondence:",
        "address reprint",
        "volume ",
        "vol. ",
        "page ",
    ];
    if NOISE_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }

    let alpha_count = trimmed.chars().filter(|c| c.is_alphabetic()).count();
    if alpha_count < 3 || alpha_count * 5 < trimmed.chars().count() * 2 {
        return true;
    }

    // Standalone date or volume/citation header line.
    if is_standalone_header_meta(trimmed) {
        return true;
    }

    false
}

fn is_standalone_header_meta(text: &str) -> bool {
    static ONLY_DATE_OR_PAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:",
            r"(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+(?:\d{1,2},?\s+)?(?:19[6-9]\d|20[0-3]\d)",
            r"|\d{1,2}\s+(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+(?:19[6-9]\d|20[0-3]\d)",
            r"|(?:19[6-9]\d|20[0-3]\d)-(?:0[1-9]|1[0-2])(?:-(?:0[1-9]|[12]\d|3[01]))?",
            r"|(?:pp?\.?\s*)?\d+(?:\s*[-–]\s*\d+)?",
            r"|vol(?:ume)?\.?\s*\d+(?:[,\s]+(?:no|number|issue)\.?\s*\d+)?(?:[,\s]+(?:jan|feb|mar|apr|may|jun|jul|aug|sep|sept|oct|nov|dec)[a-z]*\.?\s+(?:19[6-9]\d|20[0-3]\d))?",
            r")$"
        ))
        .unwrap()
    });
    static OVID_CITATION_LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:19[6-9]\d|20[0-3]\d)\s*;\s*\d+(?:\s*\(\s*\d+(?:-\d+)?\s*\))?\s*:\s*\d+")
            .unwrap()
    });
    ONLY_DATE_OR_PAGE.is_match(text.trim()) || OVID_CITATION_LINE.is_match(text.trim())
}

fn is_title_stop_line(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    lower.contains('@')
        || is_author_stop_heading(&lower)
        || is_chrome_or_banner(text)
}

fn extract_title(lines: &[VisualLine], body_h_pt: f32, page_h: f32) -> Option<TitleMatch> {
    let upper_indices: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.y_top >= 0.04 && l.y_top <= 0.52)
        .map(|(i, _)| i)
        .collect();
    if upper_indices.is_empty() {
        return None;
    }

    // Check whether an article-type banner appears near the top; if so, prefer candidates below it.
    let banner_idx = upper_indices
        .iter()
        .copied()
        .find(|&i| lines[i].y_top <= 0.35 && is_article_type_banner(&lines[i].text.to_lowercase()));

    let eligible: Vec<usize> = upper_indices
        .iter()
        .copied()
        .filter(|&i| !is_title_stop_line(&lines[i].text))
        .collect();
    if eligible.is_empty() {
        return None;
    }

    let preferred: Vec<usize> = if let Some(bi) = banner_idx {
        let below: Vec<usize> = eligible.iter().copied().filter(|&i| i > bi).collect();
        if !below.is_empty() { below } else { eligible }
    } else {
        eligible
    };

    let peak_h = preferred
        .iter()
        .map(|&i| lines[i].font_h_pt)
        .fold(0.0f32, f32::max);

    let has_prominent_heading = body_h_pt > 0.0 && peak_h >= body_h_pt * 1.20;

    if has_prominent_heading {
        // Choose the highest-font-height contiguous block (up to 4 wrapped lines).
        let mut best: Option<(f32, usize, Vec<usize>)> = None;
        for &seed in &preferred {
            let seed_h = lines[seed].font_h_pt;
            if seed_h < body_h_pt * 1.20 {
                continue;
            }
            let h_tol = (body_h_pt * 0.15).max(seed_h * 0.14);
            let mut block = vec![seed];
            let mut last_idx = seed;

            for cand in (seed + 1)..lines.len() {
                if block.len() >= 4 {
                    break;
                }
                let prev = &lines[last_idx];
                let next = &lines[cand];
                let line_h_norm = (seed_h / page_h).max(0.012);
                let gap = next.y_top - prev.y_bottom;
                if gap > line_h_norm * 2.2 || next.y_top > 0.62 {
                    break;
                }
                if is_title_stop_line(&next.text) {
                    break;
                }
                if (next.font_h_pt - seed_h).abs() > h_tol {
                    break;
                }
                block.push(cand);
                last_idx = cand;
            }

            let joined = clean_title_block(&block, lines);
            if joined.is_none() {
                continue;
            }
            let score = (seed_h * 10.0).round();
            let replace = match &best {
                None => true,
                Some((best_score, _, best_block)) => {
                    score > *best_score + 0.5
                        || ((score - *best_score).abs() <= 0.5 && block.len() > best_block.len())
                }
            };
            if replace {
                best = Some((score, *block.last().unwrap(), block));
            }
        }

        if let Some((_, end_idx, block)) = best {
            let text = clean_title_block(&block, lines)?;
            return Some(TitleMatch {
                text,
                end_idx,
                y_bottom: lines[end_idx].y_bottom,
            });
        }
    }

    // Uniform-height OCR fallback: pick the largest clean upper block starting past the top running header.
    let ocr_candidates: Vec<usize> = preferred
        .iter()
        .copied()
        .filter(|&i| lines[i].y_top >= 0.08 && parse_author_list(&lines[i].author_text).is_none())
        .collect();
    let pool = if ocr_candidates.is_empty() {
        &preferred
    } else {
        &ocr_candidates
    };
    let &seed = pool.first()?;
    let mut block = vec![seed];
    let mut last_idx = seed;
    let seed_h_norm = (lines[seed].font_h_pt / page_h).max(0.014);
    for cand in (seed + 1)..lines.len() {
        if block.len() >= 4 {
            break;
        }
        let prev = &lines[last_idx];
        let next = &lines[cand];
        if next.y_top - prev.y_bottom > seed_h_norm * 1.8 || next.y_top > 0.55 {
            break;
        }
        if is_title_stop_line(&next.text) || parse_author_list(&next.author_text).is_some() {
            break;
        }
        block.push(cand);
        last_idx = cand;
    }
    let text = clean_title_block(&block, lines)?;
    Some(TitleMatch {
        text,
        end_idx: last_idx,
        y_bottom: lines[last_idx].y_bottom,
    })
}

fn clean_title_block(block: &[usize], lines: &[VisualLine]) -> Option<String> {
    let raw_lines: Vec<&str> = block
        .iter()
        .map(|&i| lines[i].text_no_sup.as_str())
        .collect();
    let joined = join_lines_dehyphenated(&raw_lines);
    let cleaned = joined
        .trim_end_matches(|c: char| {
            matches!(
                c,
                '*' | '†'
                    | '‡'
                    | '§'
                    | '¶'
                    | '‖'
                    | '¹'
                    | '²'
                    | '³'
                    | '⁰'
                    | '⁴'..='⁹'
                    | ' '
                    | '.'
                    | ','
                    | ';'
                    | ':'
            )
        })
        .trim()
        .to_string();

    let word_count = cleaned
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphabetic))
        .count();
    if cleaned.len() < 6 || cleaned.len() > 500 || word_count < 2 {
        return None;
    }
    Some(cleaned)
}

fn is_author_stop_heading(lower: &str) -> bool {
    let trimmed = lower.trim();
    const EXACT_OR_PREFIX: &[&str] = &[
        "abstract",
        "introduction",
        "background",
        "keywords",
        "key words",
        "objective",
        "objectives",
        "purpose",
        "methods",
        "materials and methods",
        "patients and methods",
        "summary",
        "significance",
        "highlights",
        "key points",
        "corresponding",
        "correspondence",
        "received",
        "accepted",
        "revised",
        "published online",
        "epub",
        "funding",
        "disclosure",
        "conflict of interest",
        "conflicts of interest",
        "e-mail",
        "email",
        "address reprint",
        "reprint request",
    ];
    if EXACT_OR_PREFIX.iter().any(|p| {
        trimmed == *p
            || trimmed
                .strip_prefix(p)
                .is_some_and(|rest| rest.starts_with([' ', ':', '.', ',', '-', '—']))
    }) {
        return true;
    }

    const CONTAINS_STOP: &[&str] = &[
        "department",
        "dept.",
        "university",
        "division",
        "hospital",
        "institute",
        "school of",
        "college of",
        "faculty of",
        "center for",
        "centre for",
        "medical center",
        "medical centre",
        "corresponding author",
        "©",
        "copyright",
        "@",
        "http://",
        "https://",
        "www.",
        "doi:",
        "doi.org",
    ];
    CONTAINS_STOP.iter().any(|p| trimmed.contains(p))
}

fn extract_authors(lines: &[VisualLine], title_end_idx: usize, title_y_bottom: f32) -> Option<String> {
    let mut author_lines: Vec<&str> = Vec::new();
    let mut prev_y_bottom = title_y_bottom;

    for line in lines.iter().skip(title_end_idx + 1).take(10) {
        let gap = line.y_top - prev_y_bottom;
        if author_lines.is_empty() && gap > 0.10 {
            break;
        }
        if !author_lines.is_empty() && gap > 0.038 {
            break;
        }

        let lower = line.text.to_lowercase();
        if is_author_stop_heading(&lower) {
            break;
        }

        // Skip obvious affiliation footnote lines if we already collected author names.
        if !author_lines.is_empty() && looks_like_affiliation(&line.text) {
            break;
        }
        if looks_like_affiliation(&line.text) {
            prev_y_bottom = line.y_bottom;
            continue;
        }

        let candidate = line.author_text.trim();
        if candidate.is_empty() {
            prev_y_bottom = line.y_bottom;
            continue;
        }

        if parse_author_list(candidate).is_some()
            || (!author_lines.is_empty() && looks_like_author_continuation(candidate))
        {
            author_lines.push(candidate);
            prev_y_bottom = line.y_bottom;
        } else if !author_lines.is_empty() {
            break;
        } else {
            // Allow skipping one short non-author subtitle/byline line only? Stop on clear headings.
            if line.text.len() > 80 {
                break;
            }
            prev_y_bottom = line.y_bottom;
        }
    }

    if author_lines.is_empty() {
        return None;
    }

    let combined = join_lines_dehyphenated(&author_lines);
    parse_author_list(&combined)
}

fn looks_like_affiliation(text: &str) -> bool {
    static AFFIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)(?:\b(?:",
            r"department|dept\.?|university|division|hospital|institute|clinic|laboratory|",
            r"street|avenue|usa|u\.s\.a\.?|united states|united kingdom|canada",
            r")\b|from the )"
        ))
        .unwrap()
    });
    AFFIL.is_match(text)
}

fn looks_like_author_continuation(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    lower.starts_with("and ") || lower.starts_with('&') || lower.starts_with("md")
}

/// Parse an author list string into `"First Last; First Last"`, stripping degrees and superscript markers.
pub(crate) fn parse_author_list(raw: &str) -> Option<String> {
    if is_non_author_label(raw) {
        return None;
    }
    static MARKERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[*†‡§¶‖¹²³⁴⁵⁶⁷⁸⁹⁰ᵃᵇᶜᵈᵉᶠᵍ⁺⁻]+").unwrap()
    });
    static TRAILING_DIGITS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([A-Za-zÀ-ÿ\.])[0-9]+(?:\s*,\s*[0-9]+)*").unwrap()
    });
    static DEGREES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)\b(?:",
            r"m\.?d\.?|ph\.?d\.?|m\.?p\.?h\.?|m\.?sc\.?|m\.?s\.?|m\.?a\.?|b\.?sc\.?|b\.?s\.?|b\.?a\.?|",
            r"frcp[cs]?|frcs|mrcp(?:ch)?|mrcgp|fracp|franzcp|fcps|fcp|fesc|facs|faap|facc|facp|fccp|fcap|fidsa|",
            r"r\.?n\.?|bsn|msn|d\.?o\.?|mbbs|mbchb|mbbch|mb|chb|bch|pharmd|dphil|scd|drph|dsc|dvm|dds|bds|jd|",
            r"mhs|mmsc|mphil|mres|mba|mha|dch|cstat|dr\.?|prof\.?|jr\.?|sr\.?|ii|iii|iv",
            r")\.?(?:\s|$|,|;)"
        ))
        .unwrap()
    });
    static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\s*(?:;|,|&|\band\b)\s*").unwrap()
    });

    // Replace footnote symbols and superscript numbers attached to names.
    let mut cleaned = MARKERS.replace_all(raw, " ").to_string();
    cleaned = TRAILING_DIGITS.replace_all(&cleaned, "$1, ").to_string();
    // Strip clinical/academic degrees iteratively because adjacent tokens like "MD, PhD" share separators.
    for _ in 0..4 {
        let next = DEGREES.replace_all(&cleaned, ", ").to_string();
        if next == cleaned {
            break;
        }
        cleaned = next;
    }

    let mut names = Vec::new();
    for chunk in SEPARATORS.split(&cleaned) {
        let trimmed = chunk
            .trim_matches(|c: char| !c.is_alphabetic() && c != '.' && c != '-' && c != '\'')
            .trim();
        if trimmed.is_empty() {
            continue;
        }
        if is_non_author_label(trimmed) || !is_plausible_person_name(trimmed) {
            return None;
        }
        names.push(collapse_ws(trimmed));
    }

    if names.is_empty() {
        return None;
    }
    Some(names.join("; "))
}

fn is_plausible_person_name(s: &str) -> bool {
    if s.chars().any(|c| c.is_ascii_digit() || c == '@' || c == ':') {
        return false;
    }
    let lower = s.to_lowercase();
    if is_non_author_label(&lower) {
        return false;
    }
    const FORBIDDEN_WORDS: &[&str] = &[
        "abstract",
        "introduction",
        "background",
        "keywords",
        "objective",
        "objectives",
        "methods",
        "results",
        "conclusion",
        "conclusions",
        "university",
        "hospital",
        "department",
        "division",
        "institute",
        "center",
        "centre",
        "college",
        "school",
        "clinic",
        "foundation",
        "medical",
        "health",
        "pediatric",
        "children",
        "research",
        "science",
        "group",
        "consortium",
        "investigators",
        "committee",
        "society",
        "association",
        "board",
        "study",
        "trial",
        "received",
        "accepted",
        "published",
        "copyright",
        "article",
        "articles",
        "author",
        "authors",
        "unknown",
        "anonymous",
        "editorial",
        "commentary",
        "correspondence",
        "manuscript",
        "preprint",
        "supplement",
        "erratum",
        "corrigendum",
        "retraction",
        "withdrawal",
        "guideline",
        "guidelines",
        "consensus",
        "protocol",
        "registry",
        "registration",
        "disclosure",
        "disclosures",
        "funding",
        "acknowledgments",
        "acknowledgements",
        "bibliography",
        "references",
        "appendix",
        "supplementary",
        "communication",
        "communications",
        "perspective",
        "viewpoint",
        "investigation",
        "contribution",
        "publisher",
        "editor",
        "editors",
        "staff",
        "administrator",
        "journal",
        "volume",
        "issue",
        "section",
        "reprint",
        "unauthorized",
        "reproduction",
        "reserved",
        "rights",
        "the",
        "for",
        "with",
        "from",
        "that",
        "this",
        "effect",
        "effects",
        "outcomes",
        "outcome",
        "patients",
        "children",
        "adults",
        "analysis",
        "therapy",
        "treatment",
        "risk",
        "factors",
        "syndrome",
        "disease",
        "infection",
        "sepsis",
        "acute",
        "chronic",
    ];
    const PARTICLES: &[&str] = &[
        "van", "von", "de", "del", "della", "di", "da", "der", "den", "la", "le", "el", "al",
        "ben", "bin", "ibn", "dos", "das", "du", "ten", "ter",
    ];

    let words: Vec<&str> = s.split_whitespace().collect();
    if !(2..=5).contains(&words.len()) {
        return false;
    }

    for (i, w) in words.iter().enumerate() {
        let wl = w.trim_matches('.').to_lowercase();
        if wl.is_empty() || FORBIDDEN_WORDS.contains(&wl.as_str()) {
            return false;
        }
        let Some(first) = w.chars().next() else {
            return false;
        };
        let is_edge = i == 0 || i + 1 == words.len();
        if is_edge {
            if !first.is_uppercase() {
                return false;
            }
        } else if !first.is_uppercase() && !PARTICLES.contains(&wl.as_str()) {
            return false;
        }
        if !w
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, '.' | '-' | '\'' | '’'))
        {
            return false;
        }
    }

    true
}

fn strip_watermarks_and_chrome(line: &str) -> String {
    static DOWNLOADED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)downloaded\s+from\b.*$").unwrap()
    });
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:https?://|www\.)\S+").unwrap()
    });
    static COPYRIGHT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:copyright\s*)?(?:©|\(c\))\s*(?:19[6-9]\d|20[0-3]\d).*$").unwrap()
    });
    static ISSN_DOI_IDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:e?issn|doi|pmid|pmcid)\s*[:#]?\s*\S+").unwrap()
    });
    static PUBLISHERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:all rights reserved|unauthorized reproduction|printed in [a-z.\s]+|published by [^|]+|wolters kluwer[^|]*|lippincott williams\s*&\s*wilkins[^|]*|elsevier[^|]*)\b",
        )
        .unwrap()
    });

    let s = DOWNLOADED.replace_all(line, " ");
    let s = URL.replace_all(&s, " ");
    let s = COPYRIGHT.replace_all(&s, " ");
    let s = ISSN_DOI_IDS.replace_all(&s, " ");
    let s = PUBLISHERS.replace_all(&s, " ");
    collapse_ws(&s)
}

fn month_number(name: &str) -> Option<&'static str> {
    let lower = name.trim_end_matches('.').to_lowercase();
    match lower.as_str() {
        "jan" | "january" => Some("01"),
        "feb" | "february" => Some("02"),
        "mar" | "march" => Some("03"),
        "apr" | "april" => Some("04"),
        "may" => Some("05"),
        "jun" | "june" => Some("06"),
        "jul" | "july" => Some("07"),
        "aug" | "august" => Some("08"),
        "sep" | "sept" | "september" => Some("09"),
        "oct" | "october" => Some("10"),
        "nov" | "november" => Some("11"),
        "dec" | "december" => Some("12"),
        _ => None,
    }
}

fn parse_publication_date(line: &str) -> Option<String> {
    static ISO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(19[6-9]\d|20[0-3]\d)-(0[1-9]|1[0-2])(?:-(0[1-9]|[12]\d|3[01]))?\b").unwrap()
    });
    static MONTH_YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?\s+(?:([0-3]?\d),?\s+)?(19[6-9]\d|20[0-3]\d)\b",
        )
        .unwrap()
    });
    static DAY_MONTH_YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b([0-3]?\d)\s+(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?\s+(19[6-9]\d|20[0-3]\d)\b",
        )
        .unwrap()
    });
    static OVID_YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(19[6-9]\d|20[0-3]\d)\s*;\s*\d+(?:\s*\(\s*\d+(?:\s*[-–]\s*\d+)?\s*\))?\s*:\s*\d+")
            .unwrap()
    });

    if let Some(cap) = ISO.captures(line) {
        return Some(cap[0].to_string());
    }
    if let Some(cap) = MONTH_YEAR.captures(line) {
        let month = month_number(&cap[1])?;
        let year = &cap[3];
        if let Some(day_m) = cap.get(2) {
            if let Ok(day) = day_m.as_str().parse::<u8>() {
                if (1..=31).contains(&day) {
                    return Some(format!("{year}-{month}-{day:02}"));
                }
            }
        }
        return Some(format!("{year}-{month}"));
    }
    if let Some(cap) = DAY_MONTH_YEAR.captures(line) {
        let month = month_number(&cap[2])?;
        let year = &cap[3];
        if let Ok(day) = cap[1].parse::<u8>() {
            if (1..=31).contains(&day) {
                return Some(format!("{year}-{month}-{day:02}"));
            }
        }
        return Some(format!("{year}-{month}"));
    }
    if let Some(cap) = OVID_YEAR.captures(line) {
        return Some(cap[1].to_string());
    }
    None
}

fn parse_copyright_year(line: &str) -> Option<String> {
    static COPY_YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:copyright\s*)?(?:©|\(c\))\s*(19[6-9]\d|20[0-3]\d)\b").unwrap()
    });
    COPY_YEAR.captures(line).map(|c| c[1].to_string())
}

fn extract_journal_from_line(cleaned: &str) -> Option<String> {
    static OVID_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(.+?)\s+(?:19[6-9]\d|20[0-3]\d)\s*;\s*\d+(?:\s*\(\s*\d+(?:\s*[-–]\s*\d+)?\s*\))?\s*:\s*\d+",
        )
        .unwrap()
    });
    static STRIP_CITATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)",
            r"\b(?:19[6-9]\d|20[0-3]\d)\s*;\s*\d+(?:\s*\(\s*\d+(?:\s*[-–]\s*\d+)?\s*\))?\s*:\s*\d+(?:\s*[-–]\s*\d+)?",
            r"|\b\d+\s*\(\s*\d+\s*\)\s*:\s*\d+(?:\s*[-–]\s*\d+)?",
            r"|\bvol(?:ume)?\.?\s*\d+",
            r"|\bno\.?\s*\d+",
            r"|\bnumber\s*\d+",
            r"|\bissue\s*\d+",
            r"|\bpp?\.?\s*\d+(?:\s*[-–]\s*\d+)?",
            r"|\b(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|jun(?:e)?|jul(?:y)?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?\s+(?:\d{1,2},?\s+)?(?:19[6-9]\d|20[0-3]\d)\b",
            r"|\b(?:19[6-9]\d|20[0-3]\d)-(?:0[1-9]|1[0-2])(?:-(?:0[1-9]|[12]\d|3[01]))?\b",
            r"|\b(?:19[6-9]\d|20[0-3]\d)\b",
            r"|\b\d+\s*[-–]\s*\d+\b",
        ))
        .unwrap()
    });

    let candidate_raw = if let Some(cap) = OVID_PREFIX.captures(cleaned) {
        cap[1].to_string()
    } else {
        STRIP_CITATION.replace_all(cleaned, " ").to_string()
    };

    // If pipe/bullet separated (e.g. "The Lancet | February 2016"), keep the first non-empty segment.
    let best_seg = candidate_raw
        .split(['|', '•', '·'])
        .map(clean_journal_segment)
        .find(|s| is_plausible_journal(s))?;
    Some(best_seg)
}

fn clean_journal_segment(seg: &str) -> String {
    let trimmed = seg
        .trim_matches(|c: char| {
            matches!(
                c,
                ' ' | '|' | '•' | '·' | '—' | '–' | '-' | ',' | ';' | ':' | '.' | '(' | ')'
            )
        })
        .trim();
    collapse_ws(trimmed)
}

fn is_plausible_journal(s: &str) -> bool {
    if !(3..=100).contains(&s.len()) {
        return false;
    }
    let alpha = s.chars().filter(|c| c.is_alphabetic()).count();
    if alpha < 3 || alpha * 2 < s.chars().count() {
        return false;
    }
    let lower = s.to_lowercase();
    if is_article_type_banner(&lower) {
        return false;
    }
    static BAD_JOURNAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)(?:downloaded|https?://|www\.|all rights|wolters|lippincott|elsevier|",
            r"springer|wiley|\b(?:doi|issn|pmid|pmcid|ovid|volume|abstract|introduction|correspondence)\b|page\s+\d)"
        ))
        .unwrap()
    });
    !BAD_JOURNAL.is_match(&lower)
}

fn journal_score(name: &str, had_ovid_citation: bool, from_top: bool) -> i32 {
    let lower = name.to_lowercase();
    let mut score = 0;
    if had_ovid_citation {
        score += 10;
    }
    if from_top {
        score += 3;
    }
    const KEYWORDS: &[&str] = &[
        "journal", "pediatr", "med", "lancet", "bmj", "jama", "arch", "clin", "ann", "acta",
        "engl", "infect", "dis", "child", "surg", "cardiol", "neurol", "psychiatr", "radiol",
        "oncol", "gastroenterol", "nephrol", "plos", "nature", "science", "cell", "cochrane",
        "vaccine", "emerg", "circulation", "chest", "gut", "thorax", "blood", "stroke",
        "diabetes", "rheumatol", "ophthalmol", "otolaryngol", "obstet", "gynecol", "urol",
        "dermatol", "anesthesiol", "crit care", "epidemiol", "microbiol", "immunol", "virol",
        "pharmacol", "pathol",
    ];
    if KEYWORDS.iter().any(|k| lower.contains(k)) {
        score += 5;
    }
    if name.len() <= 48 {
        score += 1;
    }
    score
}

fn extract_journal_and_date(
    page1_lines: &[VisualLine],
    page2_lines: &[VisualLine],
    title: Option<&str>,
    authors: Option<&str>,
) -> (Option<String>, Option<String>) {
    static OVID_ANY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:19[6-9]\d|20[0-3]\d)\s*;\s*\d+(?:\s*\(\s*\d+(?:\s*[-–]\s*\d+)?\s*\))?\s*:\s*\d+")
            .unwrap()
    });

    let mut band_lines: Vec<(&VisualLine, bool)> = Vec::new();
    for line in page1_lines {
        if line.y_top < 0.15 {
            band_lines.push((line, true));
        } else if line.y_bottom > 0.85 {
            band_lines.push((line, false));
        }
    }
    for line in page2_lines {
        if line.y_top < 0.15 {
            band_lines.push((line, true));
        }
    }

    let title_lower = title.map(|t| t.to_lowercase());
    let authors_lower = authors.map(|a| a.to_lowercase());

    let mut date: Option<String> = None;
    let mut copyright_date: Option<String> = None;
    let mut best_journal: Option<(i32, String)> = None;

    for (line, from_top) in band_lines {
        // Check copyright fallback on the raw line before stripping copyright.
        if copyright_date.is_none() {
            copyright_date = parse_copyright_year(&line.text);
        }

        let cleaned = strip_watermarks_and_chrome(&line.text);
        if cleaned.is_empty() {
            continue;
        }

        if date.is_none() {
            date = parse_publication_date(&cleaned);
        }

        let cleaned_lower = cleaned.to_lowercase();
        let is_title_or_author = title_lower
            .as_deref()
            .is_some_and(|t| t.contains(&cleaned_lower) || cleaned_lower.contains(t))
            || authors_lower
                .as_deref()
                .is_some_and(|a| !cleaned_lower.is_empty() && a.contains(&cleaned_lower));
        if is_title_or_author {
            continue;
        }

        if let Some(j) = extract_journal_from_line(&cleaned) {
            let had_ovid = OVID_ANY.is_match(&cleaned);
            let score = journal_score(&j, had_ovid, from_top);
            if best_journal.as_ref().is_none_or(|(best, _)| score > *best) {
                best_journal = Some((score, j));
            }
        }
    }

    (best_journal.map(|(_, j)| j), date.or(copyright_date))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{NormRect, Run};

    fn make_word_line(words: &[(&str, f32, f32, f32, f32)]) -> Vec<Run> {
        let mut runs = Vec::new();
        for (i, &(text, x, y, w, h)) in words.iter().enumerate() {
            if i > 0 {
                let prev = runs.last().map(|r: &Run| r.rect).unwrap();
                runs.push(Run {
                    text: " ".to_string(),
                    rect: NormRect {
                        x: prev.right(),
                        y,
                        w: (x - prev.right()).max(0.001),
                        h,
                    },
                });
            }
            runs.push(Run {
                text: text.to_string(),
                rect: NormRect { x, y, w, h },
            });
        }
        runs
    }

    fn make_page(line_runs: Vec<Vec<Run>>) -> PageText {
        let mut runs = Vec::new();
        for lr in line_runs {
            runs.extend(lr);
        }
        PageText::from_runs(runs)
    }

    fn place_text(text: &str, x_start: f32, y_top: f32, h_pt: f32, page_h: f32) -> Vec<Run> {
        let h = h_pt / page_h;
        let char_w = (h_pt * 0.52) / 612.0;
        let mut x = x_start;
        let mut words = Vec::new();
        for word in text.split_whitespace() {
            let w = word.chars().count() as f32 * char_w;
            words.push((word, x, y_top, w, h));
            x += w + char_w * 0.85;
        }
        make_word_line(&words)
    }

    #[test]
    fn extracts_modern_publisher_page1_layout() {
        let page_h = 792.0;
        let mut authors_line = place_text("Jane Smith", 0.08, 0.25, 11.0, page_h);
        // Add tiny raised superscript "1,2" right after Jane Smith.
        authors_line.push(Run {
            text: "1,2".to_string(),
            rect: NormRect {
                x: authors_line.last().unwrap().rect.right() + 0.001,
                y: 0.246,
                w: 0.015,
                h: 6.5 / page_h,
            },
        });
        authors_line.extend(place_text(", MD, PhD, and John Doe", 0.20, 0.25, 11.0, page_h));
        authors_line.push(Run {
            text: "3*".to_string(),
            rect: NormRect {
                x: authors_line.last().unwrap().rect.right() + 0.001,
                y: 0.246,
                w: 0.012,
                h: 6.5 / page_h,
            },
        });
        authors_line.extend(place_text(", MPH", 0.44, 0.25, 11.0, page_h));

        let page1 = make_page(vec![
            place_text(
                "Journal of Pediatric Medicine | February 14, 2016",
                0.08,
                0.05,
                9.0,
                page_h,
            ),
            place_text("ORIGINAL ARTICLE", 0.08, 0.11, 9.0, page_h),
            place_text(
                "Early Antimicrobial Stewardship in Neonatal",
                0.08,
                0.15,
                19.0,
                page_h,
            ),
            place_text(
                "Sepsis: A Multicenter Cohort Study",
                0.08,
                0.185,
                19.0,
                page_h,
            ),
            authors_line,
            place_text(
                "1Department of Pediatrics, University Hospital",
                0.08,
                0.30,
                8.5,
                page_h,
            ),
            place_text("Abstract", 0.08, 0.36, 10.0, page_h),
            place_text(
                "Background: We evaluated early antibiotic duration across twelve hospitals.",
                0.08,
                0.39,
                9.5,
                page_h,
            ),
            place_text(
                "Secondary outcomes included length of stay and 30-day readmission rates.",
                0.08,
                0.42,
                9.5,
                page_h,
            ),
            place_text(
                "Copyright © 2015 Some Publisher. All rights reserved.",
                0.08,
                0.92,
                8.0,
                page_h,
            ),
        ]);

        let bib = extract_layout_bibliography(&page1, None, page_h);
        assert_eq!(
            bib.title.as_deref(),
            Some("Early Antimicrobial Stewardship in Neonatal Sepsis: A Multicenter Cohort Study")
        );
        assert_eq!(bib.authors.as_deref(), Some("Jane Smith; John Doe"));
        assert_eq!(bib.journal.as_deref(), Some("Journal of Pediatric Medicine"));
        assert_eq!(bib.date.as_deref(), Some("2016-02-14"));
    }

    #[test]
    fn extracts_pre2000_ovid_journal_and_year_without_doi() {
        let page_h = 792.0;
        let page1 = make_page(vec![
            place_text(
                "Pediatr Infect Dis J 1993;12:123-128",
                0.08,
                0.05,
                9.0,
                page_h,
            ),
            place_text(
                "Empiric Ceftriaxone Therapy in Pediatric Bacterial Meningitis",
                0.08,
                0.14,
                16.0,
                page_h,
            ),
            place_text(
                "Robert A. Miller, MD, and Susan K. Patel, MD",
                0.08,
                0.22,
                10.5,
                page_h,
            ),
            place_text(
                "From the Division of Infectious Diseases, Children's Hospital",
                0.08,
                0.27,
                8.5,
                page_h,
            ),
            place_text(
                "The authors reviewed 142 consecutive admissions over five years.",
                0.08,
                0.35,
                9.5,
                page_h,
            ),
            place_text(
                "All patients received standardized cerebrospinal fluid sampling.",
                0.08,
                0.38,
                9.5,
                page_h,
            ),
        ]);

        let bib = extract_layout_bibliography(&page1, None, page_h);
        assert_eq!(
            bib.title.as_deref(),
            Some("Empiric Ceftriaxone Therapy in Pediatric Bacterial Meningitis")
        );
        assert_eq!(
            bib.authors.as_deref(),
            Some("Robert A. Miller; Susan K. Patel")
        );
        assert_eq!(bib.journal.as_deref(), Some("Pediatr Infect Dis J"));
        assert_eq!(bib.date.as_deref(), Some("1993"));
    }

    #[test]
    fn strips_downloaded_from_watermark_and_ignores_download_date() {
        let page_h = 792.0;
        let page1 = make_page(vec![
            place_text(
                "Downloaded from http://journals.lww.com/pidj by BhDMf5ePH on 04/12/2024",
                0.05,
                0.03,
                7.5,
                page_h,
            ),
            place_text(
                "Randomized Trial of Short-Course Therapy",
                0.08,
                0.15,
                17.0,
                page_h,
            ),
            place_text(
                "Anna Kowalska, MD, PhD; Tomasz Nowak, MSc",
                0.08,
                0.22,
                10.5,
                page_h,
            ),
            place_text(
                "Body text describing the randomized controlled trial methodology in detail.",
                0.08,
                0.35,
                9.5,
                page_h,
            ),
            place_text(
                "Body text continuing with baseline demographic characteristics of enrolled infants.",
                0.08,
                0.38,
                9.5,
                page_h,
            ),
            place_text(
                "Pediatr Infect Dis J 2016;35(2):140-146",
                0.08,
                0.91,
                8.5,
                page_h,
            ),
        ]);

        let bib = extract_layout_bibliography(&page1, None, page_h);
        assert_eq!(
            bib.title.as_deref(),
            Some("Randomized Trial of Short-Course Therapy")
        );
        assert_eq!(bib.authors.as_deref(), Some("Anna Kowalska; Tomasz Nowak"));
        assert_eq!(bib.journal.as_deref(), Some("Pediatr Infect Dis J"));
        assert_eq!(bib.date.as_deref(), Some("2016"));
    }

    #[test]
    fn handles_wrapped_multiline_title_dehyphenation_and_trailing_superscripts() {
        let page_h = 792.0;
        let mut last_title = place_text("CoV-2 Outcomes in Children", 0.08, 0.21, 18.0, page_h);
        last_title.push(Run {
            text: "*".to_string(),
            rect: NormRect {
                x: last_title.last().unwrap().rect.right() + 0.001,
                y: 0.205,
                w: 0.008,
                h: 7.0 / page_h,
            },
        });
        let page1 = make_page(vec![
            place_text("Long-Term Neurodevel-", 0.08, 0.14, 18.0, page_h),
            place_text("opmental and SARS-", 0.08, 0.175, 18.0, page_h),
            last_title,
            place_text(
                "Follow-up data were collected prospectively at six academic centers.",
                0.08,
                0.35,
                9.5,
                page_h,
            ),
            place_text(
                "Standardized developmental assessments occurred at 12 and 24 months of age.",
                0.08,
                0.38,
                9.5,
                page_h,
            ),
        ]);

        let page2 = make_page(vec![place_text(
            "Arch Dis Child | March 2022",
            0.08,
            0.05,
            9.0,
            page_h,
        )]);

        let bib = extract_layout_bibliography(&page1, Some(&page2), page_h);
        assert_eq!(
            bib.title.as_deref(),
            Some("Long-Term Neurodevelopmental and SARS-CoV-2 Outcomes in Children")
        );
        // Journal/date fallback picked from page 2 running header.
        assert_eq!(bib.journal.as_deref(), Some("Arch Dis Child"));
        assert_eq!(bib.date.as_deref(), Some("2022-03"));
    }

    #[test]
    fn never_panics_on_empty_or_degenerate_pages() {
        let empty = PageText::default();
        assert_eq!(
            extract_layout_bibliography(&empty, None, 792.0),
            LayoutBibliography::default()
        );

        let weird = PageText::from_runs(vec![
            Run {
                text: "zero".to_string(),
                rect: NormRect {
                    x: 0.1,
                    y: 0.1,
                    w: 0.0,
                    h: 0.0,
                },
            },
            Run {
                text: "nan".to_string(),
                rect: NormRect {
                    x: f32::NAN,
                    y: 0.2,
                    w: 0.1,
                    h: 0.1,
                },
            },
        ]);
        let _ = extract_layout_bibliography(&weird, None, 0.0);
        let _ = extract_layout_bibliography(&weird, None, f32::NAN);
    }

    #[test]
    fn dehyphenation_preserves_compounds_and_joins_lowercase_breaks() {
        assert_eq!(
            join_lines_dehyphenated(&["infec-", "tions"]),
            "infections"
        );
        assert_eq!(
            join_lines_dehyphenated(&["SARS-", "CoV-2"]),
            "SARS-CoV-2"
        );
        assert_eq!(
            join_lines_dehyphenated(&["Multi-center", "study"]),
            "Multi-center study"
        );
    }

    #[test]
    fn extracts_uniform_height_ocr_title_and_authors() {
        let page_h = 792.0;
        let page1 = make_page(vec![
            place_text("Pediatr Infect Dis J 1994;13:88-92", 0.08, 0.05, 11.0, page_h),
            place_text("Acute Otitis Media Management in Infants", 0.08, 0.14, 11.0, page_h),
            place_text("Mary-Jane O'Connor, MD; Jan van der Berg, PhD", 0.08, 0.18, 11.0, page_h),
            place_text("Abstract", 0.08, 0.25, 11.0, page_h),
            place_text("Methods and results are summarized below.", 0.08, 0.29, 11.0, page_h),
        ]);
        let bib = extract_layout_bibliography(&page1, None, page_h);
        assert_eq!(bib.title.as_deref(), Some("Acute Otitis Media Management in Infants"));
        assert_eq!(bib.authors.as_deref(), Some("Mary-Jane O'Connor; Jan van der Berg"));
        assert_eq!(bib.journal.as_deref(), Some("Pediatr Infect Dis J"));
        assert_eq!(bib.date.as_deref(), Some("1994"));
    }

    #[test]
    fn copyright_year_used_only_when_no_publication_date_found() {
        let page_h = 792.0;
        let page1 = make_page(vec![
            place_text(
                "Simple Title About Pediatric Care",
                0.08,
                0.15,
                18.0,
                page_h,
            ),
            place_text(
                "Body text with enough length to anchor the page body font size cleanly.",
                0.08,
                0.35,
                9.5,
                page_h,
            ),
            place_text(
                "© 1994 Williams & Wilkins",
                0.08,
                0.92,
                8.0,
                page_h,
            ),
        ]);
        let bib = extract_layout_bibliography(&page1, None, page_h);
        assert_eq!(bib.date.as_deref(), Some("1994"));
    }

    #[test]
    fn rejects_article_types_and_placeholders_as_authors() {
        for bad in [
            "Regular Article",
            "Original Article",
            "Original Research",
            "Research Article",
            "Brief Report",
            "Short Communication",
            "Case Report",
            "Review Article",
            "Special Article",
            "Clinical Trial",
            "Clinical Study",
            "Clinical Report",
            "Rapid Communication",
            "Editorial",
            "Commentary",
            "Comment",
            "Letter to the Editor",
            "Correspondence",
            "An Author",
            "Author",
            "Authors",
            "Unknown",
            "Unknown Author",
            "Anonymous",
            "N/A",
            "None",
            "Regular Article:",
        ] {
            assert!(is_non_author_label(bad), "expected {bad:?} to be rejected as non-author");
            assert_eq!(
                parse_author_list(bad),
                None,
                "expected parse_author_list({bad:?}) to return None"
            );
        }

        // Real clinical author lines (including surnames like Short, Long, and given name An) still parse.
        assert_eq!(
            parse_author_list("Sarah S. Long, MD; Robert Short, PhD").as_deref(),
            Some("Sarah S. Long; Robert Short")
        );
        assert_eq!(
            parse_author_list("An Nguyen, MD, and Jane Smith, MPH").as_deref(),
            Some("An Nguyen; Jane Smith")
        );

        // Full page-1 layout with "Regular Article" / "An Author" under the title must not pick them up.
        let page_h = 792.0;
        let page1 = make_page(vec![
            place_text("Empiric Therapy in Pediatric Pneumonia", 0.08, 0.14, 18.0, page_h),
            place_text("Regular Article", 0.08, 0.19, 10.5, page_h),
            place_text("An Author", 0.08, 0.22, 10.5, page_h),
            place_text(
                "Methods and outcomes from a prospective cohort of hospitalized children.",
                0.08,
                0.35,
                9.5,
                page_h,
            ),
        ]);
        let bib = extract_layout_bibliography(&page1, None, page_h);
        assert_eq!(bib.authors, None);
    }
}
