//! Local per-project keyword flag scanning over `locus-pdf`'s `ExtractedDocument`.
//! Works instantly without any AI call.

use std::collections::HashSet;

use locus_pdf::ExtractedDocument;

use crate::models::{Flag, FlagHit};

/// Split typed input into flag keywords. Spaces, commas, semicolons and newlines separate
/// them, except inside double quotes, straight or curly. An unclosed quote runs to the end.
/// Repeats are dropped ignoring case, keeping the first spelling and the typed order.
pub fn parse_flag_keywords(input: &str) -> Vec<String> {
    let mut keywords = Vec::new();
    let mut seen = HashSet::new();
    let mut keep = |token: &str| {
        let keyword = token.split_whitespace().collect::<Vec<_>>().join(" ");
        if !keyword.is_empty() && seen.insert(keyword.to_lowercase()) {
            keywords.push(keyword);
        }
    };
    let mut token = String::new();
    let mut quoted = false;
    for c in input.chars() {
        let quote = matches!(c, '"' | '\u{201C}' | '\u{201D}');
        let separator = !quoted && (c.is_whitespace() || matches!(c, ',' | ';'));
        if quote || separator {
            keep(&token);
            token.clear();
            quoted ^= quote;
        } else {
            token.push(c);
        }
    }
    keep(&token);
    keywords
}

/// Scan an extracted PDF document for all enabled project flags and return positioned highlight hits.
pub fn scan_document_flags(doc: &ExtractedDocument, flags: &[Flag]) -> Vec<FlagHit> {
    let mut hits = Vec::new();

    for flag in flags.iter().filter(|f| f.enabled) {
        let terms: Vec<&str> = if flag.terms.is_empty() {
            vec![flag.name.as_str()]
        } else {
            flag.terms.iter().map(String::as_str).collect()
        };

        for (page_idx, page_text) in doc.pages.iter().enumerate() {
            if page_text.is_empty() {
                continue;
            }
            let page_num = (page_idx + 1) as u32;
            for term in &terms {
                let trimmed = term.trim();
                if trimmed.is_empty() {
                    continue;
                }
                for loc in page_text.find_flag_matches(trimmed) {
                    hits.push(FlagHit {
                        flag_id: flag.id.clone(),
                        flag_name: flag.name.clone(),
                        polarity: flag.polarity,
                        page: page_num,
                        matched_text: loc.matched_text,
                        snippet: loc.snippet,
                        rects: loc.rects,
                    });
                }
            }
        }
    }

    hits.sort_by(|a, b| a.page.cmp(&b.page).then_with(|| a.flag_name.cmp(&b.flag_name)));
    hits
}
