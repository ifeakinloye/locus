//! Publisher-supplied metadata and offline Step-1 layout/ID extraction.
//! Never infer publication from PDF creation or modification time.

use std::collections::HashMap;
use std::sync::LazyLock;

use hayro::hayro_syntax::object::{Dict, Stream};
use regex::Regex;

use crate::PdfDocument;
use crate::layout_bib::{extract_layout_bibliography, group_visual_lines, is_non_author_label};
use crate::text::PageText;

/// Minimum extracted characters on page 0 before `extract_bibliography_with_options`
/// treats a PDF as scanned and attempts page-0 OCR.
const SCANNED_PAGE_CHAR_THRESHOLD: usize = 40;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Bibliography {
    pub authors: Option<String>,
    pub title: Option<String>,
    pub journal: Option<String>,
    pub date: Option<String>,
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub pmcid: Option<String>,
    pub pii: Option<String>,
}

impl Bibliography {
    /// True when the four core bibliographic fields are populated.
    pub fn is_complete(&self) -> bool {
        self.title.is_some()
            && self.authors.is_some()
            && self.journal.is_some()
            && self.date.is_some()
    }

    /// Fill only currently missing (`None`) fields from `other`.
    pub fn merge_missing(&mut self, other: Bibliography) {
        if self.authors.is_none() {
            self.authors = other.authors;
        }
        if self.title.is_none() {
            self.title = other.title;
        }
        if self.journal.is_none() {
            self.journal = other.journal;
        }
        if self.date.is_none() {
            self.date = other.date;
        }
        if self.doi.is_none() {
            self.doi = other.doi;
        }
        if self.pmid.is_none() {
            self.pmid = other.pmid;
        }
        if self.pmcid.is_none() {
            self.pmcid = other.pmcid;
        }
        if self.pii.is_none() {
            self.pii = other.pii;
        }
    }
}

fn clean(text: &str) -> Option<String> {
    let value = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.is_empty() || value.len() > 8192 || value.chars().any(char::is_control) {
        return None;
    }
    let key = value.to_lowercase();
    let is_boilerplate = matches!(
        key.as_str(),
        "unknown" | "untitled" | "untitled document" | "anonymous" | "author" | "user" | "admin" | "layout 1"
    ) || key.starts_with("microsoft word")
        || key.starts_with("adobe acrobat")
        || key.starts_with("layout 1")
        || key.starts_with("pii:")
        || key.starts_with("pii ")
        || key.starts_with("untitled ")
        || key.starts_with("untitled-")
        || key.ends_with(".pdf");

    if is_boilerplate {
        return None;
    }

    // Reject single-token typesetting/source filename artifacts like "paper.dvi" or "fig1.indd".
    if !value.contains(' ') {
        const ARTIFACT_EXTS: &[&str] = &[".dvi", ".ps", ".indd", ".eps", ".doc", ".docx", ".tex", ".qxd", ".fm"];
        if ARTIFACT_EXTS.iter().any(|ext| key.ends_with(ext)) {
            return None;
        }
    }

    Some(value)
}

fn clean_author(text: &str) -> Option<String> {
    let cleaned = clean(text)?;
    if is_non_author_label(&cleaned) {
        return None;
    }
    let kept: Vec<&str> = cleaned
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty() && !is_non_author_label(part))
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join("; "))
    }
}

/// Decode PDFDocEncoding (ISO 32000-1 Annex D.2) for non-UTF-8 Info dictionary strings.
fn decode_pdf_doc_encoding(bytes: &[u8]) -> Option<String> {
    const TABLE_80_A0: [Option<char>; 33] = [
        Some('\u{2022}'), // 0x80 bullet
        Some('\u{2020}'), // 0x81 dagger
        Some('\u{2021}'), // 0x82 daggerdbl
        Some('\u{2026}'), // 0x83 ellipsis
        Some('\u{2014}'), // 0x84 emdash
        Some('\u{2013}'), // 0x85 endash
        Some('\u{0192}'), // 0x86 florin
        Some('\u{2044}'), // 0x87 fraction
        Some('\u{2039}'), // 0x88 guilsinglleft
        Some('\u{203A}'), // 0x89 guilsinglright
        Some('\u{2212}'), // 0x8A minus
        Some('\u{2030}'), // 0x8B perthousand
        Some('\u{201E}'), // 0x8C quotedblbase
        Some('\u{201C}'), // 0x8D quotedblleft
        Some('\u{201D}'), // 0x8E quotedblright
        Some('\u{2018}'), // 0x8F quoteleft
        Some('\u{2019}'), // 0x90 quoteright
        Some('\u{201A}'), // 0x91 quotesinglbase
        Some('\u{2122}'), // 0x92 trademark
        Some('\u{FB01}'), // 0x93 fi
        Some('\u{FB02}'), // 0x94 fl
        Some('\u{0141}'), // 0x95 Lslash
        Some('\u{0152}'), // 0x96 OE
        Some('\u{0160}'), // 0x97 Scaron
        Some('\u{0178}'), // 0x98 Ydieresis
        Some('\u{017D}'), // 0x99 Zcaron
        Some('\u{0131}'), // 0x9A dotlessi
        Some('\u{0142}'), // 0x9B lslash
        Some('\u{0153}'), // 0x9C oe
        Some('\u{0161}'), // 0x9D scaron
        Some('\u{017E}'), // 0x9E zcaron
        None,             // 0x9F undefined
        Some('\u{20AC}'), // 0xA0 Euro
    ];
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            0x80..=0xA0 => {
                out.push(TABLE_80_A0[(b - 0x80) as usize]?);
            }
            0xAD => continue,
            _ => out.push(char::from(b)),
        }
    }
    Some(out)
}

fn info(bytes: &[u8]) -> Option<String> {
    if let Some(data) = bytes.strip_prefix(&[0xfe, 0xff]) {
        if data.len() % 2 != 0 {
            return None;
        }
        let units = data
            .chunks_exact(2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
            .collect::<Vec<_>>();
        clean(&String::from_utf16(&units).ok()?)
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        clean(s.trim_start_matches('\u{feff}'))
    } else {
        clean(&decode_pdf_doc_encoding(bytes)?)
    }
}

/// Trim trailing punctuation from a captured DOI while keeping balanced parentheses.
fn normalize_doi_token(raw: &str) -> Option<String> {
    let mut s = raw.trim_end_matches(['.', ',', ';', ']', '>', '"', '\'']);
    while s.ends_with(')') {
        let opens = s.chars().filter(|&c| c == '(').count();
        let closes = s.chars().filter(|&c| c == ')').count();
        if closes > opens {
            s = &s[..s.len() - 1];
            s = s.trim_end_matches(['.', ',', ';', ']', '>', '"', '\'']);
        } else {
            break;
        }
    }
    let id = s.to_ascii_lowercase();
    if id.is_empty() || id.len() > 180 || id.contains("/../") {
        return None;
    }
    Some(id)
}

fn doi_regex() -> &'static Regex {
    static DOI: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(https?://(?:dx\.)?doi\.org/|doi(?:\.org/|\s*:\s*))?(10\.[0-9]{4,9}/[-._;()/:a-z0-9]+)")
            .unwrap()
    });
    &DOI
}

// Do not send arbitrary document strings to a lookup service. Ignore ambiguous text.
fn doi(text: &str, labeled: bool) -> Option<String> {
    let mut found = None;
    for hit in doi_regex().captures_iter(text) {
        if labeled && hit.get(1).is_none() {
            continue;
        }
        let Some(id) = normalize_doi_token(&hit[2]) else {
            return None;
        };
        if found.as_ref().is_some_and(|old| old != &id) {
            return None;
        }
        found = Some(id);
    }
    found
}

fn extract_pmid(text: &str) -> Option<String> {
    static PMID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bPMID\s*[:#]?\s*([1-9][0-9]{4,8})\b").unwrap());
    let mut found: Option<String> = None;
    for hit in PMID.captures_iter(text) {
        let id = hit[1].to_string();
        if found.as_ref().is_some_and(|old| old != &id) {
            return None;
        }
        found = Some(id);
    }
    found
}

fn extract_pmcid(text: &str) -> Option<String> {
    static PMCID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(PMC[1-9][0-9]{4,8})\b").unwrap());
    let mut found: Option<String> = None;
    for hit in PMCID.captures_iter(text) {
        let id = hit[1].to_ascii_uppercase();
        if found.as_ref().is_some_and(|old| old != &id) {
            return None;
        }
        found = Some(id);
    }
    found
}

/// Extract an Elsevier PII identifier from a filename like `1-s2.0-S0140673616300010-main.pdf`.
pub fn elsevier_pii_from_filename(file_name: &str) -> Option<String> {
    static PII_FILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)1-s2\.0-([SB][0-9A-Z]{16,17})(?:-main)?\.pdf$").unwrap());
    PII_FILE
        .captures(file_name)
        .map(|c| c[1].to_ascii_uppercase())
}

fn normalize_pii(raw: &str) -> Option<String> {
    static PII_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[SB][0-9A-Z]{16,17}$").unwrap());
    let stripped = raw
        .trim()
        .strip_prefix("PII:")
        .or_else(|| raw.trim().strip_prefix("pii:"))
        .unwrap_or(raw)
        .trim();
    if let Some(from_s2) = stripped.strip_prefix("1-s2.0-") {
        let token = from_s2.split(['-', '.', '/', ' ']).next().unwrap_or("");
        let upper = token.to_ascii_uppercase();
        return PII_RE.is_match(&upper).then_some(upper);
    }
    let compact: String = stripped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    PII_RE.is_match(&compact).then_some(compact)
}

/// Pure helper returning the 4-digit year encoded in an Ovid filename such as
/// `00006454-201602000-00004.pdf`. Never use as an unverified final publication date;
/// intended only as a Step-3 query hint.
pub fn ovid_filename_year(file_name: &str) -> Option<u16> {
    static OVID_FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[/\\])\d{8}-(19[6-9]\d|20[0-3]\d)(?:0[0-9]|1[0-2])\d{3}-\d{5}\.pdf$")
            .unwrap()
    });
    OVID_FILE
        .captures(file_name)
        .and_then(|c| c[1].parse::<u16>().ok())
}

fn is_references_heading(line: &str) -> bool {
    let lower = line.trim().to_lowercase();
    let trimmed = lower
        .trim_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace())
        .trim();
    matches!(
        trimmed,
        "references" | "bibliography" | "literature cited" | "reference list" | "works cited"
    )
}

struct ScannedLine {
    text: String,
    is_margin: bool,
}

/// Collect lines from a page up to (and excluding) any `"References"` heading.
fn pre_reference_lines(page: &PageText, page_height_pt: f32) -> Vec<ScannedLine> {
    let visual = group_visual_lines(page, page_height_pt);
    let mut out = Vec::with_capacity(visual.len());
    for line in visual {
        if is_references_heading(&line.text) {
            break;
        }
        let is_margin = line.y_top < 0.15 || line.y_bottom > 0.85;
        out.push(ScannedLine {
            text: line.text,
            is_margin,
        });
    }
    out
}

/// Choose a single unambiguous ID from `(id, is_margin)` occurrences.
/// If multiple distinct IDs exist, accept only when one strictly dominates margin occurrences.
fn select_dominant_doi(hits: &[(String, bool)]) -> Option<String> {
    if hits.is_empty() {
        return None;
    }
    let mut unique: HashMap<&str, (usize, usize)> = HashMap::new();
    for (id, is_margin) in hits {
        let entry = unique.entry(id.as_str()).or_insert((0, 0));
        entry.0 += 1;
        if *is_margin {
            entry.1 += 1;
        }
    }
    if unique.len() == 1 {
        return Some(hits[0].0.clone());
    }
    // Check for a strict margin majority.
    let mut margin_ranked: Vec<(&str, usize)> = unique
        .iter()
        .filter(|(_, (_, m))| *m > 0)
        .map(|(&id, (_, m))| (id, *m))
        .collect();
    margin_ranked.sort_by(|a, b| b.1.cmp(&a.1));
    match margin_ranked.as_slice() {
        [(winner, _)] => Some((*winner).to_string()),
        [(winner, w_count), (_, second_count), ..] if w_count > second_count => {
            Some((*winner).to_string())
        }
        _ => None,
    }
}

fn extract_ids_from_pages(pages: &[(&PageText, f32)]) -> (Option<String>, Option<String>, Option<String>) {
    let mut labeled_dois: Vec<(String, bool)> = Vec::new();
    let mut unlabeled_dois: Vec<(String, bool)> = Vec::new();
    let mut pmids: Vec<String> = Vec::new();
    let mut pmcids: Vec<String> = Vec::new();

    for &(page, page_h) in pages {
        let lines = pre_reference_lines(page, page_h);
        for line in &lines {
            for hit in doi_regex().captures_iter(&line.text) {
                if let Some(id) = normalize_doi_token(&hit[2]) {
                    if hit.get(1).is_some() {
                        labeled_dois.push((id, line.is_margin));
                    } else {
                        unlabeled_dois.push((id, line.is_margin));
                    }
                }
            }
        }
        let combined = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        extract_pmid_all(&combined, &mut pmids);
        extract_pmcid_all(&combined, &mut pmcids);
    }

    let doi_out = if !labeled_dois.is_empty() {
        select_dominant_doi(&labeled_dois)
    } else {
        select_dominant_doi(&unlabeled_dois)
    };

    let pmid_out = unique_single(&pmids);
    let pmcid_out = unique_single(&pmcids);
    (doi_out, pmid_out, pmcid_out)
}

fn extract_pmid_all(text: &str, out: &mut Vec<String>) {
    static PMID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bPMID\s*[:#]?\s*([1-9][0-9]{4,8})\b").unwrap());
    for hit in PMID.captures_iter(text) {
        out.push(hit[1].to_string());
    }
}

fn extract_pmcid_all(text: &str, out: &mut Vec<String>) {
    static PMCID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(PMC[1-9][0-9]{4,8})\b").unwrap());
    for hit in PMCID.captures_iter(text) {
        out.push(hit[1].to_ascii_uppercase());
    }
}

fn unique_single(items: &[String]) -> Option<String> {
    let first = items.first()?;
    if items.iter().all(|x| x == first) {
        Some(first.clone())
    } else {
        None
    }
}

fn xmp(xml: &str) -> Option<Bibliography> {
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            nodes_limit: 30000,
            ..Default::default()
        },
    )
    .ok()?;

    let all_properties = |name: &str| -> Vec<String> {
        let mut out = Vec::new();
        for node in doc.descendants().filter(|n| n.is_element()) {
            if node.tag_name().name() == name {
                for text_node in node.descendants().filter(|n| n.is_text()) {
                    if let Some(val) = text_node.text().and_then(clean) {
                        out.push(val);
                        break;
                    }
                }
            }
            for attr in node.attributes() {
                if attr.name() == name {
                    if let Some(val) = clean(attr.value()) {
                        out.push(val);
                    }
                }
            }
        }
        out
    };

    let property = |name: &str| -> Option<String> { all_properties(name).into_iter().next() };

    let authors = doc
        .descendants()
        .find(|n| n.has_tag_name("creator"))
        .and_then(|node| {
            let names = node
                .descendants()
                .filter(|n| n.has_tag_name("li"))
                .filter_map(|n| clean_author(n.text()?))
                .collect::<Vec<_>>();
            clean_author(&names.join("; "))
        })
        .or_else(|| property("creator").and_then(|s| clean_author(&s)));

    let journal = property("publicationName")
        .or_else(|| property("journalTitle"))
        .or_else(|| {
            all_properties("source").into_iter().find(|s| {
                let lower = s.to_lowercase();
                !lower.starts_with("http")
                    && !lower.starts_with("doi")
                    && !lower.starts_with("urn:")
            })
        });

    let date = property("publicationDate")
        .or_else(|| property("coverDate"))
        .or_else(|| property("coverDisplayDate"))
        .or_else(|| property("date"));

    let doi_val = all_properties("doi")
        .into_iter()
        .chain(all_properties("DOI"))
        .chain(all_properties("identifier"))
        .find_map(|s| doi(&s, false));

    let pii_val = all_properties("pii")
        .into_iter()
        .chain(all_properties("identifier"))
        .find_map(|s| normalize_pii(&s));

    let pmid_val = all_properties("pmid")
        .into_iter()
        .chain(all_properties("identifier"))
        .find_map(|s| extract_pmid(&s));

    let pmcid_val = all_properties("pmcid")
        .into_iter()
        .chain(all_properties("identifier"))
        .find_map(|s| extract_pmcid(&s));

    Some(Bibliography {
        title: property("title"),
        authors,
        journal,
        date,
        doi: doi_val,
        pmid: pmid_val,
        pmcid: pmcid_val,
        pii: pii_val,
    })
}

impl PdfDocument {
    /// Extract XMP, PDF Info, Step-1 page-1 layout metadata, and (when `find_doi` is true)
    /// broader identifiers across page 0, page 1, and the last page.
    pub fn bibliography(&self, find_doi: bool) -> Bibliography {
        self.extract_bibliography_internal(None, false, find_doi).0
    }

    /// Extract Step-1 offline bibliography + identifiers (including optional scanned page-0 OCR
    /// and filename-derived Elsevier PII), returning both the `Bibliography` and optional page-1
    /// text for Step-4 local AI fallback when needed.
    pub fn extract_bibliography_with_options(
        &self,
        file_name: Option<&str>,
        auto_ocr_scanned: bool,
    ) -> (Bibliography, Option<String>) {
        self.extract_bibliography_internal(file_name, auto_ocr_scanned, true)
    }

    fn extract_bibliography_internal(
        &self,
        file_name: Option<&str>,
        auto_ocr_scanned: bool,
        scan_ids: bool,
    ) -> (Bibliography, Option<String>) {
        let pdf = self.raw();
        let xref = pdf.xref();
        let mut result = xref
            .get::<Dict<'_>>(xref.root_id())
            .and_then(|root| root.get::<Stream<'_>>(b"Metadata"))
            .and_then(|stream| {
                let bytes = stream.decoded().ok()?;
                if bytes.len() > 2_000_000 {
                    return None;
                }
                xmp(std::str::from_utf8(&bytes).ok()?)
            })
            .unwrap_or_default();

        let meta = pdf.metadata();
        result.title = result.title.or_else(|| info(meta.title.as_deref()?));
        result.authors = result
            .authors
            .and_then(|s| clean_author(&s))
            .or_else(|| info(meta.author.as_deref()?).and_then(|s| clean_author(&s)));

        let page_count = self.page_count();
        let page0_h = self
            .page_dimensions(0)
            .map(|(_, h)| h)
            .unwrap_or(792.0);
        let page1_h = self
            .page_dimensions(1)
            .map(|(_, h)| h)
            .unwrap_or(page0_h);

        let mut page0 = if page_count > 0 {
            self.extract_page_text(0)
        } else {
            None
        };

        if auto_ocr_scanned
            && page_count > 0
            && page0
                .as_ref()
                .map_or(0, PageText::char_count)
                < SCANNED_PAGE_CHAR_THRESHOLD
        {
            if let Ok(Some(ocr_p0)) = crate::ocr::ocr_page_zero(self, 2.0) {
                if !ocr_p0.is_empty() {
                    page0 = Some(ocr_p0);
                }
            }
        }

        let page1 = if page_count > 1 {
            self.extract_page_text(1)
        } else {
            None
        };

        if let Some(p0) = page0.as_ref() {
            let layout = extract_layout_bibliography(p0, page1.as_ref(), page0_h);
            result.merge_missing(Bibliography {
                title: layout.title,
                authors: layout.authors,
                journal: layout.journal,
                date: layout.date,
                ..Default::default()
            });
        }

        if scan_ids {
            let last_page = if page_count > 2 {
                self.extract_page_text(page_count - 1)
            } else {
                None
            };
            let last_h = self
                .page_dimensions(page_count.saturating_sub(1))
                .map(|(_, h)| h)
                .unwrap_or(page0_h);

            let mut scan_pages: Vec<(&PageText, f32)> = Vec::new();
            if let Some(p0) = page0.as_ref() {
                scan_pages.push((p0, page0_h));
            }
            if let Some(p1) = page1.as_ref() {
                scan_pages.push((p1, page1_h));
            }
            if let Some(pl) = last_page.as_ref() {
                scan_pages.push((pl, last_h));
            }

            let subject_info = meta.subject.as_deref().and_then(info);
            if result.doi.is_none() {
                result.doi = subject_info.as_deref().and_then(|s| doi(s, true));
            }
            if result.pmid.is_none() {
                result.pmid = subject_info.as_deref().and_then(extract_pmid);
            }
            if result.pmcid.is_none() {
                result.pmcid = subject_info.as_deref().and_then(extract_pmcid);
            }
            if result.pii.is_none() {
                result.pii = subject_info.as_deref().and_then(normalize_pii);
            }

            let (page_doi, page_pmid, page_pmcid) = extract_ids_from_pages(&scan_pages);
            if result.doi.is_none() {
                result.doi = page_doi;
            }
            if result.pmid.is_none() {
                result.pmid = page_pmid;
            }
            if result.pmcid.is_none() {
                result.pmcid = page_pmcid;
            }
        }

        if result.pii.is_none() {
            result.pii = file_name.and_then(elsevier_pii_from_filename);
        }

        let page0_text = page0
            .as_ref()
            .map(PageText::text)
            .filter(|s| !s.trim().is_empty());

        (result, page0_text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{NormRect, Run};

    fn make_lines_page(lines: &[(&str, f32)]) -> PageText {
        let mut runs = Vec::new();
        for &(text, y) in lines {
            runs.push(Run {
                text: text.to_string(),
                rect: NormRect {
                    x: 0.08,
                    y,
                    w: 0.70,
                    h: 0.012,
                },
            });
        }
        PageText::from_runs(runs)
    }

    #[test]
    fn reads_xmp_lists_and_expanded_attributes() {
        let b = xmp(r#"<x xmlns:dc="dc" xmlns:rdf="rdf" xmlns:prism="prism" xmlns:pdfx="pdfx" xmlns:crossmark="crossmark"
            prism:publicationName="The Journal"
            prism:coverDisplayDate="February 2023"
            prism:pii="S0140-6736(16)30001-0">
          <dc:title><rdf:li>Air &amp; water</rdf:li></dc:title>
          <dc:creator><rdf:li>A Lee</rdf:li><rdf:li>B Chan</rdf:li></dc:creator>
          <dc:identifier>urn:issn:0140-6736</dc:identifier>
          <crossmark:doi>10.1000/AB.12</crossmark:doi></x>"#).unwrap();
        assert_eq!(b.authors.as_deref(), Some("A Lee; B Chan"));
        assert_eq!(b.title.as_deref(), Some("Air & water"));
        assert_eq!(b.journal.as_deref(), Some("The Journal"));
        assert_eq!(b.date.as_deref(), Some("February 2023"));
        assert_eq!(b.doi.as_deref(), Some("10.1000/ab.12"));
        assert_eq!(b.pii.as_deref(), Some("S0140673616300010"));
        assert_eq!(info(&[254, 255, 0, 65, 0, 233]).as_deref(), Some("Aé"));
    }

    #[test]
    fn rejects_boilerplate_info_strings() {
        for bad in [
            "Microsoft Word - paper.docx",
            "Adobe Acrobat 10.0",
            "Layout 1",
            "PII: S0140-6736(16)30001-0",
            "Untitled",
            "paper.dvi",
            "chapter.ps",
            "proof.indd",
            "manuscript.pdf",
        ] {
            assert_eq!(clean(bad), None, "expected {bad:?} to be rejected");
        }
        assert_eq!(
            clean("My study.dvi analysis"),
            Some("My study.dvi analysis".to_string())
        );
        for bad_author in [
            "Regular Article",
            "Original Article",
            "An Author",
            "Brief Report",
            "Unknown Author",
            "Authors",
            "N/A",
            "None",
        ] {
            assert_eq!(clean_author(bad_author), None, "expected author {bad_author:?} rejected");
        }
        assert_eq!(
            clean_author("An Author; Jane Smith; Regular Article").as_deref(),
            Some("Jane Smith")
        );
    }

    #[test]
    fn requires_unambiguous_labeled_page_doi() {
        assert_eq!(doi("10.1000/test", true), None);
        assert_eq!(
            doi("doi:10.1000/test https://doi.org/10.1000/b", true),
            None
        );
        assert_eq!(
            doi("https://doi.org/10.1000/test.", true).as_deref(),
            Some("10.1000/test")
        );
        assert_eq!(
            doi("(doi:10.1016/S0140-6736(16)30001-0)", true).as_deref(),
            Some("10.1016/s0140-6736(16)30001-0")
        );
    }

    #[test]
    fn extracts_ids_from_pages_ignoring_references_and_conflicts() {
        let p0 = make_lines_page(&[
            ("Header doi: 10.1001/jama.2020.1234", 0.05),
            ("Body mentions PMID: 32145678 and PMC7123456.", 0.40),
            ("References", 0.70),
            ("1. Smith J. doi:10.1056/NEJMoa9999999 PMID: 99999999", 0.75),
        ]);
        let (found_doi, found_pmid, found_pmcid) = extract_ids_from_pages(&[(&p0, 792.0)]);
        assert_eq!(found_doi.as_deref(), Some("10.1001/jama.2020.1234"));
        assert_eq!(found_pmid.as_deref(), Some("32145678"));
        assert_eq!(found_pmcid.as_deref(), Some("PMC7123456"));

        // Unlabeled single DOI outside References is accepted.
        let unlabeled = make_lines_page(&[
            ("10.1136/bmj.m1234", 0.90),
            ("References", 0.95),
            ("10.1000/ignored", 0.97),
        ]);
        assert_eq!(
            extract_ids_from_pages(&[(&unlabeled, 792.0)]).0.as_deref(),
            Some("10.1136/bmj.m1234")
        );

        // Conflicting DOIs in body are rejected.
        let conflict = make_lines_page(&[
            ("See 10.1000/alpha and 10.1000/beta.", 0.45),
        ]);
        assert_eq!(extract_ids_from_pages(&[(&conflict, 792.0)]).0, None);

        // Single DOI on last page is picked up.
        let body = make_lines_page(&[("Main article body text.", 0.40)]);
        let last = make_lines_page(&[("DOI: 10.1056/NEJMoa2001282.", 0.92)]);
        assert_eq!(
            extract_ids_from_pages(&[(&body, 792.0), (&last, 792.0)])
                .0
                .as_deref(),
            Some("10.1056/nejmoa2001282")
        );

        // Multiple distinct PMIDs are rejected.
        let multi_pmid = make_lines_page(&[("PMID: 12345678 and PMID: 87654321", 0.40)]);
        assert_eq!(extract_ids_from_pages(&[(&multi_pmid, 792.0)]).1, None);
    }

    #[test]
    fn parses_elsevier_pii_and_ovid_year_from_filename() {
        assert_eq!(
            elsevier_pii_from_filename("1-s2.0-S0140673616300010-main.pdf").as_deref(),
            Some("S0140673616300010")
        );
        assert_eq!(
            elsevier_pii_from_filename("1-s2.0-b97801234567890123.pdf").as_deref(),
            Some("B97801234567890123")
        );
        assert_eq!(elsevier_pii_from_filename("paper.pdf"), None);

        assert_eq!(ovid_filename_year("00006454-201602000-00004.pdf"), Some(2016));
        assert_eq!(
            ovid_filename_year("/tmp/00006454-199305000-00012.pdf"),
            Some(1993)
        );
        assert_eq!(ovid_filename_year("random-2016.pdf"), None);
    }

    #[test]
    fn decodes_pdf_doc_encoding_info_strings_and_rejects_odd_utf16() {
        let authors = "François Müller; José García; Søren Østergaard"
            .chars()
            .map(|c| c as u8)
            .collect::<Vec<_>>();
        assert_eq!(
            info(&authors).as_deref(),
            Some("François Müller; José García; Søren Østergaard")
        );
        let mixed = b"Trial \x8dphase\x8e \x85 \xa050";
        assert_eq!(
            info(mixed).as_deref(),
            Some("Trial \u{201C}phase\u{201D} \u{2013} \u{20AC}50")
        );
        assert_eq!(info(&[0xfe, 0xff, 0x00, b'A', 0x00]), None);
    }

    #[test]
    fn extract_bibliography_with_options_returns_page1_text_and_filename_pii() {
        let content = concat!(
            "BT\n/F1 18 Tf\n48 700 Td\n(Neonatal Sepsis Cohort Trial) Tj\n",
            "/F1 11 Tf\n0 -36 Td\n(Jane Smith, MD, and John Doe, PhD) Tj\n",
            "/F1 9 Tf\n0 -40 Td\n(Abstract: We studied 200 infants. PMID: 34567890) Tj\nET\n",
        );
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_string(),
            "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
            format!(
                "5 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
                content.len(),
                content
            ),
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for obj in &objects {
            offsets.push(pdf.len());
            pdf.extend_from_slice(obj.as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        pdf.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        let doc = PdfDocument::from_bytes(std::sync::Arc::new(pdf)).unwrap();
        let (bib, p1_text) = doc.extract_bibliography_with_options(
            Some("1-s2.0-S0140673616300010-main.pdf"),
            false,
        );
        assert_eq!(bib.title.as_deref(), Some("Neonatal Sepsis Cohort Trial"));
        assert_eq!(bib.authors.as_deref(), Some("Jane Smith; John Doe"));
        assert_eq!(bib.pmid.as_deref(), Some("34567890"));
        assert_eq!(bib.pii.as_deref(), Some("S0140673616300010"));
        assert!(p1_text.is_some_and(|t| t.contains("Neonatal Sepsis Cohort Trial")));
    }

    #[test]
    fn bibliography_is_complete_and_merge_missing() {
        let mut a = Bibliography {
            title: Some("Title".into()),
            ..Default::default()
        };
        assert!(!a.is_complete());
        a.merge_missing(Bibliography {
            title: Some("Ignored".into()),
            authors: Some("Jane Doe".into()),
            journal: Some("BMJ".into()),
            date: Some("2020".into()),
            pmid: Some("12345678".into()),
            ..Default::default()
        });
        assert!(a.is_complete());
        assert_eq!(a.title.as_deref(), Some("Title"));
        assert_eq!(a.authors.as_deref(), Some("Jane Doe"));
        assert_eq!(a.pmid.as_deref(), Some("12345678"));
    }
}
