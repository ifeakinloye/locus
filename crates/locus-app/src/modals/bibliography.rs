//! Paper details live in the library. Formatting runs offline unless the reviewer opts into
//! online metadata lookup (Crossref, PubMed, and OpenAlex).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDate;
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use locus_ai::{BuiltInEngine, ExtractedBib, Orchestrator, ProviderKind, ProviderTarget};
use locus_core::{AutoFormatMode, Paper, import_covidence::author_label};
use locus_pdf::{PdfDocument, bibliography::Bibliography, ovid_filename_year};
use reqwest::StatusCode;
use serde_json::Value;

use super::{
    ActiveModal,
    share::{checkbox_row, export_stem},
};
use crate::{
    app::{FormatItem, FormatProgress, LocusApp},
    theme::Palette,
    ui::{ButtonKind, button, text_field},
};

const TITLE_MIN_CHARS: usize = 20;
const TITLE_MIN_TOKENS: usize = 4;
const TITLE_JACCARD_MIN: f64 = 0.85;
const TITLE_TIE_MARGIN: f64 = 0.05;
const ONLINE_TIMEOUT: Duration = Duration::from_secs(8);
const ONLINE_PACING: Duration = Duration::from_millis(250);
const FORMAT_CONCURRENCY: usize = 4;

const TITLE_STOPWORDS: &[&str] = &[
    "a", "an", "the", "of", "in", "on", "for", "and", "or", "to", "with", "by",
];

/// Result of running the 4-step metadata waterfall on one PDF.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ResolvedBibliography {
    pub bibliography: Option<Bibliography>,
    pub online_missed: bool,
    pub rate_limited: bool,
}

/// Shared polite HTTP session for opt-in Step-2 and Step-3 lookups.
/// Never constructed when `online == false`.
pub(crate) struct OnlineSession {
    client: reqwest::Client,
    disabled: bool,
    last_request: Option<tokio::time::Instant>,
}

impl OnlineSession {
    pub(crate) fn new() -> Option<Self> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("Locus/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(ONLINE_TIMEOUT)
            .build()
            .ok()?;
        Some(Self {
            client,
            disabled: false,
            last_request: None,
        })
    }

    pub(crate) fn is_disabled(&self) -> bool {
        self.disabled
    }

    async fn get_json_shared(
        session: &Arc<tokio::sync::Mutex<Self>>,
        url: reqwest::Url,
    ) -> Option<Value> {
        // Lock only around the paced HTTP request so PDF extraction/OCR/AI stay parallel.
        let mut guard = session.lock().await;
        guard.get_json(url).await
    }

    async fn get_json(&mut self, url: reqwest::Url) -> Option<Value> {
        if self.disabled {
            return None;
        }
        if let Some(prev) = self.last_request {
            let elapsed = prev.elapsed();
            if elapsed < ONLINE_PACING {
                tokio::time::sleep(ONLINE_PACING - elapsed).await;
            }
        }
        self.last_request = Some(tokio::time::Instant::now());
        let response = self.client.get(url).send().await.ok()?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            self.disabled = true;
            return None;
        }
        response.error_for_status().ok()?.json().await.ok()
    }
}

pub struct DetailsForm {
    id: String,
    fields: [Entity<InputState>; 6],
    abstract_preview: Option<String>,
    invalid_date: bool,
    _subscriptions: Vec<Subscription>,
}

fn date_value(value: &str) -> Option<String> {
    let value = value.split('T').next()?.trim();
    let full = match value.len() {
        4 => format!("{value}-01-01"),
        7 => format!("{value}-01"),
        10 => value.to_owned(),
        _ => return None,
    };
    let parsed = NaiveDate::parse_from_str(&full, "%Y-%m-%d").ok()?;
    (parsed.to_string() == full).then(|| value.to_string())
}

fn year_from_date(value: &str) -> Option<i32> {
    let prefix = value.trim().get(..4)?;
    if !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i32 = prefix.parse().ok()?;
    (1800..=2100).contains(&year).then_some(year)
}

fn month_number(token: &str) -> Option<&'static str> {
    let prefix = token.trim_end_matches('.').to_ascii_lowercase();
    match prefix.get(..3)? {
        "jan" => Some("01"),
        "feb" => Some("02"),
        "mar" => Some("03"),
        "apr" => Some("04"),
        "may" => Some("05"),
        "jun" => Some("06"),
        "jul" => Some("07"),
        "aug" => Some("08"),
        "sep" => Some("09"),
        "oct" => Some("10"),
        "nov" => Some("11"),
        "dec" => Some("12"),
        _ => None,
    }
}

/// Parse PubMed `esummary` `pubdate` strings (`"2016 Feb"`, `"2016 Feb 14"`,
/// `"1993 Jan-Feb"`, `"2016"`, etc.) into `YYYY`, `YYYY-MM`, or `YYYY-MM-DD`.
fn pubmed_date_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some(iso) = date_value(trimmed) {
        return Some(iso);
    }
    let mut parts = trimmed.split_whitespace();
    let year = parts.next()?;
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let Some(month_token) = parts.next() else {
        return date_value(year);
    };
    let first_month = month_token.split(['-', '/']).next().unwrap_or(month_token);
    let Some(month) = month_number(first_month) else {
        return date_value(year);
    };
    if let Some(day_token) = parts.next() {
        let first_day = day_token
            .trim_end_matches([',', '.'])
            .split(['-', '/'])
            .next()
            .unwrap_or("");
        if !first_day.is_empty()
            && first_day.len() <= 2
            && first_day.bytes().all(|b| b.is_ascii_digit())
            && let Ok(day) = first_day.parse::<u32>()
        {
            let candidate = format!("{year}-{month}-{day:02}");
            if let Some(valid) = date_value(&candidate) {
                return Some(valid);
            }
        }
    }
    date_value(&format!("{year}-{month}"))
}

fn decode_xml_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        s if s.starts_with("#x") || s.starts_with("#X") => {
            u32::from_str_radix(&s[2..], 16).ok().and_then(char::from_u32)
        }
        s if s.starts_with('#') => s[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

/// Remove HTML/JATS tags (`<i>`, `<sub>`, `<sup>`, `<jats:italic>`, etc.) while preserving
/// math inequalities like `p < 0.05`, and decode common XML/numeric entities.
fn strip_markup_and_decode_entities(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut chars = raw.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '<' {
            let rest = &raw[idx + 1..];
            let starts_like_tag = rest
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/')
                && rest
                    .strip_prefix('/')
                    .unwrap_or(rest)
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphabetic);
            if starts_like_tag && let Some(close_rel) = rest.find('>') {
                let tag_end = idx + 1 + close_rel;
                while let Some(&(next_idx, _)) = chars.peek() {
                    if next_idx <= tag_end {
                        chars.next();
                    } else {
                        break;
                    }
                }
                continue;
            }
        }
        no_tags.push(ch);
    }

    let mut decoded = String::with_capacity(no_tags.len());
    let mut iter = no_tags.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if ch == '&' {
            let rest = &no_tags[idx + 1..];
            if let Some(semi_rel) = rest.find(';').filter(|&pos| pos > 0 && pos <= 10) {
                let entity = &rest[..semi_rel];
                if let Some(replacement) = decode_xml_entity(entity) {
                    decoded.push(replacement);
                    let end = idx + 1 + semi_rel;
                    while let Some(&(next_idx, _)) = iter.peek() {
                        if next_idx <= end {
                            iter.next();
                        } else {
                            break;
                        }
                    }
                    continue;
                }
            }
        }
        decoded.push(ch);
    }
    decoded
}

fn clean_api_field(v: &Value) -> Option<String> {
    let raw = v.as_str()?;
    if raw.len() >= 8192 {
        return None;
    }
    let cleaned = strip_markup_and_decode_entities(raw);
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() || collapsed.len() >= 8192 || collapsed.chars().any(char::is_control) {
        return None;
    }
    Some(collapsed)
}

fn details(p: &Paper) -> [Option<String>; 4] {
    let mut author = p.authors.clone().or_else(|| p.authors_year.clone());
    let mut date = p.published_date.clone();
    if let Some((name, year)) = p.authors_year.as_deref().and_then(|s| s.rsplit_once(", "))
        && year.len() == 4
        && date_value(year).is_some()
    {
        if p.authors.is_none() {
            author = Some(name.into());
        }
        date.get_or_insert_with(|| year.into());
    }
    [p.full_title.clone(), author, p.journal.clone(), date]
}

fn apply(p: &mut Paper, [title, authors, journal, date]: [Option<String>; 4]) {
    let label = if details(p)[1] == authors && p.authors.is_none() {
        details(p)[1].clone()
    } else {
        p.authors = authors.clone();
        authors.as_deref().and_then(author_label)
    };
    p.authors_year = label.map(|name| match &date {
        Some(d) => format!("{name}, {}", d.get(..4).unwrap_or(d)),
        None => name,
    });
    p.full_title = title;
    p.journal = journal;
    p.published_date = date;
}

fn details_complete(p: &Paper) -> bool {
    details(p).iter().all(Option::is_some)
}

fn file_name_hint(p: &Paper) -> Option<String> {
    p.original_file_name.clone().or_else(|| {
        Path::new(&p.file_path)
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
    })
}

fn fill_missing(p: &mut Paper, b: Bibliography) {
    let [title, authors, journal, date] = details(p);
    apply(
        p,
        [
            title.or(b.title),
            authors.or(b.authors),
            journal.or(b.journal),
            date.or_else(|| b.date.as_deref().and_then(date_value)),
        ],
    );
}

/// Prefer verified authoritative API metadata over noisy Step-1 PDF/OCR fields,
/// keeping local values only where the API response omitted a field.
fn merge_verified_api(base: &mut Bibliography, remote: Bibliography) {
    if remote.title.is_some() {
        base.title = remote.title;
    }
    if remote.authors.is_some() {
        base.authors = remote.authors;
    }
    if remote.journal.is_some() {
        base.journal = remote.journal;
    }
    if remote.date.is_some() {
        base.date = remote.date;
    }
    if remote.doi.is_some() {
        base.doi = remote.doi;
    }
    if remote.pmid.is_some() {
        base.pmid = remote.pmid;
    }
    if remote.pmcid.is_some() {
        base.pmcid = remote.pmcid;
    }
    if remote.pii.is_some() {
        base.pii = remote.pii;
    }
}

fn strip_doi_prefix(raw: &str) -> Option<String> {
    let s = raw.trim();
    let id = s
        .strip_prefix("https://doi.org/")
        .or_else(|| s.strip_prefix("http://doi.org/"))
        .or_else(|| s.strip_prefix("https://dx.doi.org/"))
        .or_else(|| s.strip_prefix("http://dx.doi.org/"))
        .or_else(|| s.strip_prefix("doi:"))
        .or_else(|| s.strip_prefix("DOI:"))
        .unwrap_or(s)
        .trim()
        .to_ascii_lowercase();
    (!id.is_empty() && id.starts_with("10.")).then_some(id)
}

fn crossref_work_record(m: &Value, expected_doi: Option<&str>) -> Option<Bibliography> {
    let raw_doi = m["DOI"].as_str().map(str::trim);
    if let Some(expected) = expected_doi
        && !raw_doi.is_some_and(|d| d.eq_ignore_ascii_case(expected))
    {
        return None;
    }
    let authors = m["author"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|person| {
                    let Some(family) = clean_api_field(&person["family"]) else {
                        return clean_api_field(&person["name"]);
                    };
                    Some(match clean_api_field(&person["given"]) {
                        Some(first) => format!("{family}, {first}"),
                        None => family,
                    })
                })
                .collect::<Vec<_>>()
                .join("; ")
        })
        .filter(|s| !s.is_empty());
    let date = ["published", "published-print", "published-online"]
        .into_iter()
        .find_map(|key| {
            let parts = m[key]["date-parts"][0].as_array()?;
            let parts = parts
                .iter()
                .take(3)
                .map(|v| Some(format!("{:02}", v.as_u64()?)))
                .collect::<Option<Vec<_>>>()?;
            date_value(&parts.join("-"))
        });
    let title = clean_api_field(&m["title"][0]);
    let journal = clean_api_field(&m["container-title"][0]);
    let doi = raw_doi.and_then(strip_doi_prefix);
    if title.is_none() && authors.is_none() && journal.is_none() && date.is_none() {
        return None;
    }
    Some(Bibliography {
        authors,
        title,
        journal,
        date,
        doi,
        ..Default::default()
    })
}

fn crossref_record(json: &Value, doi: &str) -> Option<Bibliography> {
    crossref_work_record(&json["message"], Some(doi))
}

fn pubmed_esummary_record(json: &Value, pmid: &str) -> Option<Bibliography> {
    let item = &json["result"][pmid];
    if !item.is_object() || item.get("error").is_some() {
        return None;
    }
    let title = clean_api_field(&item["title"])
        .map(|t| t.trim_end_matches('.').trim().to_string())
        .filter(|t| !t.is_empty());
    let authors = item["authors"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|a| clean_api_field(&a["name"]))
                .collect::<Vec<_>>()
                .join("; ")
        })
        .filter(|s| !s.is_empty());
    let journal = clean_api_field(&item["fulljournalname"])
        .or_else(|| clean_api_field(&item["source"]));
    let date = item["pubdate"].as_str().and_then(pubmed_date_value);
    let doi = item["articleids"].as_array().and_then(|ids| {
        ids.iter().find_map(|entry| {
            entry["idtype"]
                .as_str()
                .is_some_and(|t| t.eq_ignore_ascii_case("doi"))
                .then(|| entry["value"].as_str())
                .flatten()
                .and_then(strip_doi_prefix)
        })
    });
    if title.is_none() && authors.is_none() && journal.is_none() && date.is_none() {
        return None;
    }
    Some(Bibliography {
        authors,
        title,
        journal,
        date,
        doi,
        pmid: Some(pmid.to_string()),
        ..Default::default()
    })
}

fn openalex_record(json: &Value) -> Option<Bibliography> {
    if !json.is_object() {
        return None;
    }
    let title = clean_api_field(&json["title"]).or_else(|| clean_api_field(&json["display_name"]));
    let authors = json["authorships"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|a| clean_api_field(&a["author"]["display_name"]))
                .collect::<Vec<_>>()
                .join("; ")
        })
        .filter(|s| !s.is_empty());
    let journal = clean_api_field(&json["primary_location"]["source"]["display_name"]);
    let date = json["publication_date"]
        .as_str()
        .and_then(date_value)
        .or_else(|| {
            json["publication_year"]
                .as_u64()
                .and_then(|y| date_value(&y.to_string()))
        });
    let doi = json["doi"].as_str().and_then(strip_doi_prefix);
    let pmid = json["ids"]["pmid"].as_str().and_then(|s| {
        let digits = s
            .trim()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("");
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.to_string())
    });
    if title.is_none() && authors.is_none() && journal.is_none() && date.is_none() {
        return None;
    }
    Some(Bibliography {
        authors,
        title,
        journal,
        date,
        doi,
        pmid,
        ..Default::default()
    })
}

fn fold_latin_char(ch: char) -> &'static str {
    match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å'
        | 'Ā' | 'Ă' | 'Ą' => "a",
        'æ' | 'Æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "c",
        'ď' | 'đ' | 'Ď' | 'Đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ'
        | 'Ė' | 'Ę' | 'Ě' => "e",
        'ğ' | 'ĝ' | 'ġ' | 'ģ' | 'Ğ' | 'Ĝ' | 'Ġ' | 'Ģ' => "g",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī'
        | 'Ĭ' | 'Į' | 'İ' => "i",
        'ł' | 'Ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'Ñ' | 'Ń' | 'Ņ' | 'Ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø'
        | 'Ō' | 'Ŏ' | 'Ő' => "o",
        'œ' | 'Œ' => "oe",
        'ř' | 'ŕ' | 'ŗ' | 'Ř' | 'Ŕ' | 'Ŗ' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'Ś' | 'Ŝ' | 'Ş' | 'Š' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'Ţ' | 'Ť' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ'
        | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => "u",
        'ý' | 'ÿ' | 'ŷ' | 'Ý' | 'Ÿ' | 'Ŷ' => "y",
        'ź' | 'ż' | 'ž' | 'Ź' | 'Ż' | 'Ž' => "z",
        _ => "",
    }
}

fn fold_latin_accents(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let folded = fold_latin_char(ch);
        if !folded.is_empty() {
            out.push_str(folded);
        } else {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}

fn normalized_title_tokens(title: &str) -> BTreeSet<String> {
    let stripped = strip_markup_and_decode_entities(title);
    let folded = fold_latin_accents(&stripped);
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| !tok.is_empty() && !TITLE_STOPWORDS.contains(tok))
        .map(str::to_owned)
        .collect()
}

fn title_jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let intersection = a.intersection(b).count();
    let union = a.len() + b.len() - intersection;
    intersection as f64 / union as f64
}

fn is_title_eligible_for_search(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.chars().count() >= TITLE_MIN_CHARS
        && normalized_title_tokens(trimmed).len() >= TITLE_MIN_TOKENS
}

fn work_identity(bib: &Bibliography, fallback_tokens: &BTreeSet<String>) -> String {
    if let Some(doi) = &bib.doi {
        return format!("doi:{}", doi.to_ascii_lowercase());
    }
    if let Some(pmid) = &bib.pmid {
        return format!("pmid:{pmid}");
    }
    let joined = fallback_tokens.iter().cloned().collect::<Vec<_>>().join(" ");
    format!("title:{joined}")
}

/// Strict zero-mislabeling acceptance gate for Step-3 title+year search candidates.
fn select_title_match(
    query_title: &str,
    query_year: Option<i32>,
    candidates: Vec<Bibliography>,
) -> Option<Bibliography> {
    let query_tokens = normalized_title_tokens(query_title);
    if query_tokens.len() < 3 {
        return None;
    }

    let mut scored: Vec<(f64, usize, String, bool)> = Vec::new();
    for (idx, cand) in candidates.iter().enumerate() {
        let Some(cand_title) = cand.title.as_deref() else {
            continue;
        };
        let cand_tokens = normalized_title_tokens(cand_title);
        if cand_tokens.is_empty() {
            continue;
        }
        let score = title_jaccard(&query_tokens, &cand_tokens);
        let inter = query_tokens.intersection(&cand_tokens).count();
        let cand_year = cand.date.as_deref().and_then(year_from_date);
        let year_ok = match (query_year, cand_year) {
            (Some(q), Some(c)) => (q - c).abs() <= 1,
            _ => true,
        };
        let token_ok = inter >= TITLE_MIN_TOKENS
            || (query_tokens.len() == 3 && cand_tokens.len() == 3 && inter == 3);
        let qualifies = year_ok && token_ok && score >= TITLE_JACCARD_MIN;
        let key = work_identity(cand, &cand_tokens);
        scored.push((score, idx, key, qualifies));
    }

    let best = scored
        .iter()
        .filter(|(_, _, _, qualifies)| *qualifies)
        .max_by(|a, b| a.0.total_cmp(&b.0))?;

    let (best_score, best_idx, best_key, _) = best;
    // Reject ambiguous ties where another distinct work scores within 0.05 Jaccard.
    let ambiguous = scored.iter().any(|(score, _, key, _)| {
        key != best_key && *score >= best_score - TITLE_TIE_MARGIN
    });
    if ambiguous {
        return None;
    }
    candidates.into_iter().nth(*best_idx)
}

async fn online_is_disabled(
    session: Option<&Arc<tokio::sync::Mutex<OnlineSession>>>,
) -> bool {
    match session {
        Some(s) => s.lock().await.is_disabled(),
        None => false,
    }
}

async fn lookup_crossref_doi(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    doi: &str,
) -> Option<Bibliography> {
    let mut url = reqwest::Url::parse("https://api.crossref.org/works/").ok()?;
    url.path_segments_mut().ok()?.pop_if_empty().push(doi);
    let json = OnlineSession::get_json_shared(session, url).await?;
    crossref_record(&json, doi)
}

async fn lookup_openalex_doi(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    doi: &str,
) -> Option<Bibliography> {
    let url = reqwest::Url::parse(&format!(
        "https://api.openalex.org/works/https://doi.org/{doi}"
    ))
    .ok()?;
    let json = OnlineSession::get_json_shared(session, url).await?;
    openalex_record(&json)
}

async fn resolve_pmcid_to_pmid(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    pmcid: &str,
) -> Option<String> {
    let mut idconv = reqwest::Url::parse(
        "https://pmc.ncbi.nlm.nih.gov/tools/idconv/api/v1/articles/",
    )
    .ok()?;
    idconv
        .query_pairs_mut()
        .append_pair("ids", pmcid)
        .append_pair("format", "json");
    if let Some(json) = OnlineSession::get_json_shared(session, idconv).await
        && let Some(pmid) = json["records"][0]["pmid"].as_str()
    {
        let digits = pmid.trim();
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return Some(digits.to_string());
        }
    }
    let numeric = pmcid.strip_prefix("PMC").unwrap_or(pmcid);
    let mut esummary = reqwest::Url::parse(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi",
    )
    .ok()?;
    esummary
        .query_pairs_mut()
        .append_pair("db", "pmc")
        .append_pair("id", numeric)
        .append_pair("retmode", "json");
    let json = OnlineSession::get_json_shared(session, esummary).await?;
    json["result"][numeric]["articleids"]
        .as_array()?
        .iter()
        .find_map(|entry| {
            entry["idtype"]
                .as_str()
                .is_some_and(|t| t.eq_ignore_ascii_case("pmid"))
                .then(|| entry["value"].as_str())
                .flatten()
                .map(str::trim)
                .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
                .map(str::to_owned)
        })
}

async fn lookup_pubmed_pmid(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    pmid: &str,
) -> Option<Bibliography> {
    let mut url = reqwest::Url::parse(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi",
    )
    .ok()?;
    url.query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("id", pmid)
        .append_pair("retmode", "json");
    let json = OnlineSession::get_json_shared(session, url).await?;
    pubmed_esummary_record(&json, pmid)
}

async fn lookup_openalex_pmid(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    pmid: &str,
) -> Option<Bibliography> {
    let url = reqwest::Url::parse(&format!("https://api.openalex.org/works/pmid:{pmid}")).ok()?;
    let json = OnlineSession::get_json_shared(session, url).await?;
    openalex_record(&json)
}

fn crossref_item_matches_pii(item: &Value, pii: &str) -> bool {
    let compact_pii: String = pii
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if let Some(alt_ids) = item["alternative-id"].as_array() {
        for alt in alt_ids {
            if let Some(s) = alt.as_str() {
                let compact: String = s
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_uppercase())
                    .collect();
                if compact == compact_pii {
                    return true;
                }
            }
        }
    }
    if let Some(url) = item["URL"].as_str()
        && url.to_ascii_uppercase().contains(&compact_pii)
    {
        return true;
    }
    false
}

async fn lookup_elsevier_pii(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    pii: &str,
    local_title: Option<&str>,
    year_hint: Option<i32>,
) -> Option<Bibliography> {
    let mut url = reqwest::Url::parse("https://api.crossref.org/works").ok()?;
    url.query_pairs_mut()
        .append_pair("filter", &format!("alternative-id:{pii}"))
        .append_pair("rows", "3");
    if let Some(json) = OnlineSession::get_json_shared(session, url).await
        && let Some(items) = json["message"]["items"].as_array()
    {
        for item in items {
            if crossref_item_matches_pii(item, pii)
                && let Some(record) = crossref_work_record(item, None)
            {
                return Some(record);
            }
        }
        if items.len() == 1
            && let Some(title) = local_title
            && let Some(record) = crossref_work_record(&items[0], None)
            && let Some(matched) = select_title_match(title, year_hint, vec![record])
        {
            return Some(matched);
        }
    }

    // Fallback: PubMed E-search by PII ([AID]). Accept only a single unambiguous PMID.
    let mut esearch = reqwest::Url::parse(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi",
    )
    .ok()?;
    esearch
        .query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("term", &format!("{pii}[AID]"))
        .append_pair("retmode", "json");
    if let Some(json) = OnlineSession::get_json_shared(session, esearch).await
        && let Some(ids) = json["esearchresult"]["idlist"].as_array()
        && ids.len() == 1
        && let Some(pmid) = ids[0].as_str()
    {
        return lookup_pubmed_pmid(session, pmid).await;
    }
    None
}

async fn search_by_title_crossref(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    title: &str,
    year_hint: Option<i32>,
) -> Option<Bibliography> {
    let mut url = reqwest::Url::parse("https://api.crossref.org/works").ok()?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("query.bibliographic", title)
            .append_pair("rows", "5");
        if let Some(y) = year_hint {
            q.append_pair(
                "filter",
                &format!("from-pub-date:{},until-pub-date:{}", y - 1, y + 1),
            );
        }
    }
    let json = OnlineSession::get_json_shared(session, url).await?;
    let candidates: Vec<Bibliography> = json["message"]["items"]
        .as_array()?
        .iter()
        .filter_map(|item| crossref_work_record(item, None))
        .collect();
    select_title_match(title, year_hint, candidates)
}

async fn search_by_title_openalex(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    title: &str,
    year_hint: Option<i32>,
) -> Option<Bibliography> {
    let mut url = reqwest::Url::parse("https://api.openalex.org/works").ok()?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("search", title).append_pair("per-page", "5");
        if let Some(y) = year_hint {
            q.append_pair("filter", &format!("publication_year:{}-{}", y - 1, y + 1));
        }
    }
    let json = OnlineSession::get_json_shared(session, url).await?;
    let candidates: Vec<Bibliography> = json["results"]
        .as_array()?
        .iter()
        .filter_map(openalex_record)
        .collect();
    select_title_match(title, year_hint, candidates)
}

async fn search_by_title_pubmed(
    session: &Arc<tokio::sync::Mutex<OnlineSession>>,
    title: &str,
    year_hint: Option<i32>,
) -> Option<Bibliography> {
    let term = match year_hint {
        Some(y) => format!("{title}[Title] AND ({}:{}[DP])", y - 1, y + 1),
        None => format!("{title}[Title]"),
    };
    let mut esearch = reqwest::Url::parse(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi",
    )
    .ok()?;
    esearch
        .query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("term", &term)
        .append_pair("retmax", "5")
        .append_pair("retmode", "json");
    let json = OnlineSession::get_json_shared(session, esearch).await?;
    let ids: Vec<String> = json["esearchresult"]["idlist"]
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    if ids.is_empty() {
        return None;
    }
    let joined = ids.join(",");
    let mut esummary = reqwest::Url::parse(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi",
    )
    .ok()?;
    esummary
        .query_pairs_mut()
        .append_pair("db", "pubmed")
        .append_pair("id", &joined)
        .append_pair("retmode", "json");
    let summary_json = OnlineSession::get_json_shared(session, esummary).await?;
    let candidates: Vec<Bibliography> = ids
        .iter()
        .filter_map(|pmid| pubmed_esummary_record(&summary_json, pmid))
        .collect();
    select_title_match(title, year_hint, candidates)
}

fn extracted_bib_to_bibliography(ext: ExtractedBib) -> Bibliography {
    Bibliography {
        title: ext.title,
        authors: ext.authors,
        journal: ext.journal,
        date: ext.date.as_deref().and_then(date_value),
        ..Default::default()
    }
}

/// Execute the 4-step metadata waterfall for a single PDF:
/// 1. Local offline extraction (XMP/Info + page-1 layout + optional page-0 OCR + IDs).
/// 2. Opt-in ID resolution (DOI, PMID/PMCID, Elsevier PII via Crossref, PubMed, OpenAlex).
/// 3. Opt-in strict title + year search (Jaccard >= 0.85, year +/-1, ambiguity guard).
/// 4. Offline local AI page-1 fallback (never cloud, never cold-loads/downloads).
pub(crate) async fn resolve_paper_bibliography(
    file_path: PathBuf,
    file_name_hint: Option<String>,
    auto_ocr_scanned: bool,
    online: Option<&Arc<tokio::sync::Mutex<OnlineSession>>>,
    local_target: Option<ProviderTarget>,
    builtin_engine: Arc<BuiltInEngine>,
) -> ResolvedBibliography {
    let hint_for_step1 = file_name_hint.clone();
    let step1 = tokio::task::spawn_blocking(move || {
        PdfDocument::open(&file_path)
            .ok()
            .map(|pdf| pdf.extract_bibliography_with_options(hint_for_step1.as_deref(), auto_ocr_scanned))
    })
    .await
    .ok()
    .flatten();

    let Some((mut bib, page1_text)) = step1 else {
        return ResolvedBibliography {
            bibliography: None,
            online_missed: false,
            rate_limited: online_is_disabled(online).await,
        };
    };

    if bib.is_complete() {
        return ResolvedBibliography {
            bibliography: Some(bib),
            online_missed: false,
            rate_limited: false,
        };
    }

    let mut online_attempted = false;
    let mut online_matched = false;

    // Step 2: Verified ID resolvers (opt-in online only).
    if let Some(session) = online
        && !online_is_disabled(Some(session)).await
    {
        if let Some(doi) = bib.doi.clone() {
            online_attempted = true;
            let mut found = lookup_crossref_doi(session, &doi).await;
            if found
                .as_ref()
                .is_none_or(|b| b.authors.is_none() || b.journal.is_none() || b.title.is_none())
                && !online_is_disabled(Some(session)).await
                && let Some(oa) = lookup_openalex_doi(session, &doi).await
            {
                match &mut found {
                    Some(existing) => existing.merge_missing(oa),
                    None => found = Some(oa),
                }
            }
            if let Some(remote) = found {
                online_matched = true;
                merge_verified_api(&mut bib, remote);
            }
        }

        if !bib.is_complete() && !online_is_disabled(Some(session)).await {
            if bib.pmid.is_none()
                && let Some(pmcid) = bib.pmcid.clone()
            {
                online_attempted = true;
                if let Some(pmid) = resolve_pmcid_to_pmid(session, &pmcid).await {
                    bib.pmid = Some(pmid);
                }
            }
            if let Some(pmid) = bib.pmid.clone() {
                online_attempted = true;
                let mut found = lookup_pubmed_pmid(session, &pmid).await;
                if found
                    .as_ref()
                    .is_none_or(|b| b.authors.is_none() || b.journal.is_none() || b.title.is_none())
                    && !online_is_disabled(Some(session)).await
                    && let Some(oa) = lookup_openalex_pmid(session, &pmid).await
                {
                    match &mut found {
                        Some(existing) => existing.merge_missing(oa),
                        None => found = Some(oa),
                    }
                }
                if let Some(remote) = found {
                    online_matched = true;
                    merge_verified_api(&mut bib, remote);
                }
            }
        }

        let year_hint = bib
            .date
            .as_deref()
            .and_then(year_from_date)
            .or_else(|| {
                file_name_hint
                    .as_deref()
                    .and_then(ovid_filename_year)
                    .map(i32::from)
            });

        if !bib.is_complete()
            && !online_is_disabled(Some(session)).await
            && !online_matched
            && let Some(pii) = bib.pii.clone()
        {
            online_attempted = true;
            if let Some(remote) =
                lookup_elsevier_pii(session, &pii, bib.title.as_deref(), year_hint).await
            {
                online_matched = true;
                merge_verified_api(&mut bib, remote);
            }
        }

        // Step 3: High-confidence title + year search (opt-in online only).
        if !bib.is_complete()
            && !online_is_disabled(Some(session)).await
            && let Some(title) = bib.title.clone()
            && is_title_eligible_for_search(&title)
        {
            online_attempted = true;
            let mut matched = search_by_title_crossref(session, &title, year_hint).await;
            if matched.is_none() && !online_is_disabled(Some(session)).await {
                matched = search_by_title_openalex(session, &title, year_hint).await;
            }
            if matched.is_none() && !online_is_disabled(Some(session)).await {
                matched = search_by_title_pubmed(session, &title, year_hint).await;
            }
            if let Some(remote) = matched {
                online_matched = true;
                merge_verified_api(&mut bib, remote);
            }
        }
    }

    // Step 4: Offline local AI page-1 fallback (never cloud).
    if (bib.title.is_none() || bib.authors.is_none())
        && let Some(target) = local_target
        && target.kind == ProviderKind::Local
        && let Some(text) = page1_text
    {
        let ai = Orchestrator::default().with_builtin_engine(builtin_engine);
        if let Ok(extracted) = ai
            .extract_bibliography(&target, &text, file_name_hint.as_deref())
            .await
        {
            bib.merge_missing(extracted_bib_to_bibliography(extracted));
        }
    }

    ResolvedBibliography {
        bibliography: Some(bib),
        online_missed: online_attempted && !online_matched,
        rate_limited: online_is_disabled(online).await,
    }
}

impl LocusApp {
    pub fn edit_paper_details(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_note(cx);
        let Some(entry) = self.workspace.as_ref().and_then(|w| w.paper(id)) else {
            return;
        };
        let bib = details(&entry.paper);
        let values = [
            bib[0].clone(),
            bib[1].clone(),
            bib[2].clone(),
            bib[3].clone(),
            entry.paper.doi.clone(),
            entry.paper.covidence_id.clone(),
        ];
        let hints = [
            entry.paper.title.as_str(),
            "Separate authors with semicolons",
            "Journal name",
            "YYYY, YYYY-MM or YYYY-MM-DD",
            "10.xxxx/...",
            "Covidence or study ID",
        ];
        let fields = std::array::from_fn(|i| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hints[i].to_owned())
                    .default_value(values[i].clone().unwrap_or_default())
            })
        });
        let abstract_preview = entry
            .paper
            .abstract_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        fields[0].update(cx, |input, cx| input.focus(window, cx));
        let subscriptions = fields
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_paper_details(window, cx);
                    }
                })
            })
            .collect();
        self.modal = ActiveModal::Details(DetailsForm {
            id: id.into(),
            fields,
            abstract_preview,
            invalid_date: false,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn save_paper_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveModal::Details(form) = &mut self.modal else {
            return;
        };
        let values = form.fields.each_ref().map(|input| {
            let s = input.read(cx).value().trim().to_string();
            (!s.is_empty()).then_some(s)
        });
        if values[3]
            .as_deref()
            .is_some_and(|s| date_value(s).as_deref() != Some(s))
        {
            form.invalid_date = true;
            cx.notify();
            return;
        }
        let id = form.id.clone();
        let Some(mut paper) = self.paper_mut(&id).map(|e| e.paper.clone()) else {
            return;
        };
        let [title, authors, journal, date, doi, covidence_id] = values;
        apply(&mut paper, [title, authors, journal, date]);
        paper.doi = doi;
        paper.covidence_id = covidence_id;
        if self.persist_details(paper, cx).is_some() {
            self.close_modal(window, cx);
        }
    }

    pub(super) fn render_details(
        &self,
        form: &DetailsForm,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = [
            "Title",
            "Authors",
            "Journal",
            "Published",
            "DOI",
            "Covidence / Study ID",
        ]
        .into_iter()
        .zip(&form.fields)
        .map(|(label, input)| {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(label)
                .child(text_field(input, t))
        });
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(12.5))
            .text_color(t.text)
            .children(rows);
        if let Some(abstract_text) = &form.abstract_preview {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child("Abstract")
                    .child(
                        div()
                            .id("details-abstract-preview")
                            .max_h(px(110.))
                            .overflow_y_scroll()
                            .p(px(9.))
                            .rounded(px(8.))
                            .bg(t.hover_fill)
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(t.text_secondary)
                            .child(abstract_text.clone()),
                    ),
            );
        }
        if form.invalid_date {
            body = body.child(
                div()
                    .text_color(t.red)
                    .child("Enter a year or a date like 2024-03-15."),
            );
        }
        if self.settings.rename_managed_pdfs {
            body = body.child(
                div()
                    .text_color(t.text_secondary)
                    .child("Saving also renames PDFs in the project folder."),
            );
        }
        body.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    button("details-cancel", "Cancel", ButtonKind::Quiet, t)
                        .on_click(cx.listener(|app, _, w, cx| app.close_modal(w, cx))),
                )
                .child(
                    button("details-save", "Save", ButtonKind::Primary, t).on_click(
                        cx.listener(|app, _, w, cx| {
                            app.save_paper_details(w, cx);
                        }),
                    ),
                ),
        )
        .into_any_element()
    }

    pub fn open_format_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list_menu = None;
        self.commit_note(cx);
        self.focus_handle.focus(window, cx);
        let online = self.settings.auto_format_pdfs == AutoFormatMode::Online;
        self.modal = ActiveModal::FormatNames { online };
        cx.notify();
    }

    pub(super) fn render_format_names(
        &self,
        online: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(12.5))
            .text_color(t.text_secondary);
        if let Some(progress) = &self.format_progress {
            return body
                .child(format!("Checked {} of {} PDFs", progress.done, progress.total))
                .child(
                    div().flex().justify_end().child(
                        button("cancel-scan", "Stop formatting", ButtonKind::Secondary, t)
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.stop_formatting(cx);
                                app.close_modal(w, cx);
                            })),
                    ),
                )
                .into_any_element();
        }
        body = body
            .child("Fill missing titles, authors, journals and dates from every PDF in this project. Right-click a paper to edit its details.")
            .child(div().text_color(t.text).child(if self.settings.rename_managed_pdfs {
                "PDFs in this project folder will be renamed on disk."
            } else {
                "Original filenames stay unchanged."
            }))
            .child(checkbox_row(
                "crossref",
                "Look up missing details online",
                Some("Sends detected IDs or title & year to Crossref, PubMed, and OpenAlex. PDFs stay on this device.".into()),
                online,
                t,
                cx.listener(|app, _, _, cx| {
                    if let ActiveModal::FormatNames { online } = &mut app.modal {
                        *online = !*online;
                        cx.notify();
                    }
                }),
            ));
        body.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    button("format-cancel", "Cancel", ButtonKind::Quiet, t)
                        .on_click(cx.listener(|app, _, w, cx| app.close_modal(w, cx))),
                )
                .child(
                    button("format-run", "Format names", ButtonKind::Primary, t).on_click(
                        cx.listener(move |app, _, w, cx| {
                            app.close_modal(w, cx);
                            app.format_names(online, cx);
                        }),
                    ),
                ),
        )
        .into_any_element()
    }

    fn persist_details(&mut self, paper: Paper, cx: &mut Context<Self>) -> Option<bool> {
        let ws = self.workspace.as_ref()?;
        let old = &ws.paper(&paper.id)?.paper;
        let changed = details(old) != details(&paper)
            || old.doi != paper.doi
            || old.covidence_id != paper.covidence_id;
        let folder = ws.project.folder_path.clone();
        if changed {
            self.saved(self.store.save_bibliography(&paper), cx)?;
        }
        let paper_id = paper.id.clone();
        let should_rename = self.settings.rename_managed_pdfs
            && folder.is_some()
            && details(&paper).iter().any(Option::is_some);
        let entry = self.paper_mut(&paper_id)?;
        entry.paper = paper.clone();
        if changed {
            entry.renamed_at = Some(cx.background_executor().now());
            self.list_state.remeasure();
        }
        cx.notify();

        if should_rename && let Some(folder) = folder {
            let store = self.store.clone();
            let lock = self.folder_lock.clone();
            let stem = export_stem(&paper, true);
            let expected_path = paper.file_path.clone();
            let mut rename_paper = paper;
            cx.spawn(async move |this, cx| {
                let outcome = cx
                    .background_executor()
                    .spawn(async move {
                        let _guard = lock.lock().ok()?;
                        Some(store.rename_managed_pdf(&mut rename_paper, Path::new(&folder), &stem).map(|done| (done, rename_paper)))
                    })
                    .await;
                let Some(result) = outcome else {
                    return;
                };
                let _ = this.update(cx, |app, cx| match result {
                    Ok((true, renamed)) => {
                        if let Some(entry) = app
                            .paper_mut(&paper_id)
                            .filter(|e| e.paper.file_path == expected_path)
                        {
                            entry.paper = renamed;
                            entry.renamed_at = Some(cx.background_executor().now());
                            app.list_state.remeasure();
                            cx.notify();
                        }
                    }
                    Ok((false, _)) => {}
                    Err(e) => {
                        app.notice(format!("Details saved. Couldn't rename PDF. {e}"), cx);
                    }
                });
            })
            .detach();
        }
        Some(changed)
    }

    pub(crate) fn stop_formatting(&mut self, cx: &mut Context<Self>) {
        self.format_generation = self.format_generation.wrapping_add(1);
        self.format_progress = None;
        cx.notify();
    }

    pub(crate) fn enqueue_auto_format(&mut self, paper_ids: Vec<String>, cx: &mut Context<Self>) {
        let online = match self.settings.auto_format_pdfs {
            AutoFormatMode::Off => return,
            AutoFormatMode::Offline => false,
            AutoFormatMode::Online => true,
        };
        let Some(ws) = &self.workspace else {
            return;
        };
        let project_id = ws.project.id.clone();
        let folder = ws.project.folder_path.clone();
        let items: Vec<FormatItem> = paper_ids
            .into_iter()
            .filter_map(|id| {
                let entry = ws.paper(&id)?;
                if entry.paper.file_path.is_empty() || details_complete(&entry.paper) {
                    return None;
                }
                Some(FormatItem {
                    paper_id: entry.paper.id.clone(),
                    project_id: project_id.clone(),
                    file_path: entry.paper.file_path.clone(),
                    file_name_hint: file_name_hint(&entry.paper),
                    folder: folder.clone(),
                })
            })
            .collect();
        if items.is_empty() {
            return;
        }
        // Append to an active run with the same privacy mode so concurrent imports don't drop work.
        if let Some(progress) = self.format_progress.as_mut().filter(|p| p.online == online) {
            let mut added = 0usize;
            for item in items {
                let already_active = progress.active_paper_ids.contains(&item.paper_id);
                let already_queued = progress
                    .queue
                    .iter()
                    .any(|q| q.paper_id == item.paper_id);
                if !already_active && !already_queued {
                    progress.queue.push_back(item);
                    added += 1;
                }
            }
            if added > 0 {
                progress.total += added;
                cx.notify();
            }
            return;
        }
        self.start_format_queue(items, online, true, cx);
    }

    fn format_names(&mut self, online: bool, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let project_id = ws.project.id.clone();
        let folder = ws.project.folder_path.clone();
        let items: Vec<FormatItem> = ws
            .papers
            .iter()
            .filter(|e| !e.paper.file_path.is_empty())
            .map(|e| FormatItem {
                paper_id: e.paper.id.clone(),
                project_id: project_id.clone(),
                file_path: e.paper.file_path.clone(),
                file_name_hint: file_name_hint(&e.paper),
                folder: folder.clone(),
            })
            .collect();
        if items.is_empty() {
            self.notice("No linked PDFs in this project", cx);
            return;
        }
        self.start_format_queue(items, online, false, cx);
    }

    fn start_format_queue(
        &mut self,
        items: Vec<FormatItem>,
        online: bool,
        automatic: bool,
        cx: &mut Context<Self>,
    ) {
        let total = items.len();
        self.format_generation = self.format_generation.wrapping_add(1);
        let generation = self.format_generation;
        self.format_progress = Some(FormatProgress {
            done: 0,
            total,
            active_paper_ids: BTreeSet::new(),
            updated: 0,
            failed: 0,
            lookups_missed: 0,
            generation,
            online,
            automatic,
            queue: items.into(),
        });
        cx.notify();

        let rename_managed = self.settings.rename_managed_pdfs;
        let auto_ocr = self.settings.auto_ocr_scanned;
        let local_target = self.local_extractor_ready();
        let builtin_engine = Arc::clone(&self.builtin.engine);
        let runtime = self.runtime.clone();
        let store = self.store.clone();
        let folder_lock = self.folder_lock.clone();

        struct FormatOutcome {
            item: FormatItem,
            online_missed: bool,
            rate_limited: bool,
            persisted: Result<Option<(Paper, bool, bool)>, String>,
        }

        cx.spawn(async move |this, cx| {
            let online_session: Option<Arc<tokio::sync::Mutex<OnlineSession>>> = if online {
                OnlineSession::new().map(|s| Arc::new(tokio::sync::Mutex::new(s)))
            } else {
                None
            };
            let mut workers: tokio::task::JoinSet<FormatOutcome> = tokio::task::JoinSet::new();
            let mut in_flight_items: std::collections::HashMap<tokio::task::Id, FormatItem> =
                std::collections::HashMap::new();
            let mut rate_limited = false;
            let mut stopped = false;

            loop {
                if !stopped {
                    let slots = FORMAT_CONCURRENCY.saturating_sub(workers.len());
                    let next_batch = this.update(cx, |app, cx| {
                        let Some(progress) = app
                            .format_progress
                            .as_mut()
                            .filter(|p| p.generation == generation)
                        else {
                            return None;
                        };
                        let mut popped = Vec::with_capacity(slots);
                        for _ in 0..slots {
                            let Some(item) = progress.queue.pop_front() else {
                                break;
                            };
                            progress.active_paper_ids.insert(item.paper_id.clone());
                            popped.push(item);
                        }
                        if !popped.is_empty() {
                            cx.notify();
                            return Some(popped);
                        }
                        if workers.is_empty() && progress.queue.is_empty() {
                            let summary = (!progress.automatic).then(|| {
                                let mut text = format!(
                                    "Updated {} of {} PDFs",
                                    progress.updated, progress.total
                                );
                                if progress.failed > 0 {
                                    text.push_str(&format!(", {} failed", progress.failed));
                                }
                                if progress.lookups_missed > 0 {
                                    text.push_str(&format!(
                                        ", {} online lookups missed",
                                        progress.lookups_missed
                                    ));
                                }
                                if rate_limited {
                                    text.push_str(", paused online lookups after rate limit");
                                }
                                text
                            });
                            app.format_progress = None;
                            cx.notify();
                            if let Some(text) = summary {
                                app.notice(text, cx);
                            }
                            return None;
                        }
                        Some(Vec::new())
                    });
                    match next_batch {
                        Ok(Some(batch)) => {
                            for item in batch {
                                let target_clone = local_target.clone();
                                let engine_clone = Arc::clone(&builtin_engine);
                                let online_clone = online_session.clone();
                                let store = store.clone();
                                let lock = folder_lock.clone();
                                let item_for_task = item.clone();
                                let abort = workers.spawn_on(
                                    async move {
                                        let path_buf = PathBuf::from(&item_for_task.file_path);
                                        let hint = item_for_task.file_name_hint.clone();
                                        let resolved = resolve_paper_bibliography(
                                            path_buf,
                                            hint,
                                            auto_ocr,
                                            online_clone.as_ref(),
                                            target_clone,
                                            engine_clone,
                                        )
                                        .await;
                                        let online_missed = resolved.online_missed;
                                        let rate_limited = resolved.rate_limited;
                                        // Persist bibliography and rename managed PDF off the UI thread under `folder_lock`.
                                        let persisted = match resolved.bibliography {
                                            Some(bib) => {
                                                let folder = item_for_task.folder.clone();
                                                let id_for_db = item_for_task.paper_id.clone();
                                                let expected_path = item_for_task.file_path.clone();
                                                tokio::task::spawn_blocking(move || {
                                                    let _guard = lock.lock().map_err(|_| {
                                                        "Library lock poisoned".to_string()
                                                    })?;
                                                    let Some(mut paper) = store
                                                        .get_paper(&id_for_db)
                                                        .map_err(|e| e.to_string())?
                                                        .filter(|p| p.file_path == expected_path)
                                                    else {
                                                        return Ok::<
                                                            Option<(Paper, bool, bool)>,
                                                            String,
                                                        >(
                                                            None
                                                        );
                                                    };
                                                    let before = details(&paper);
                                                    fill_missing(&mut paper, bib);
                                                    let changed = details(&paper) != before;
                                                    if changed {
                                                        store
                                                            .save_bibliography(&paper)
                                                            .map_err(|e| e.to_string())?;
                                                    }
                                                    let mut renamed = false;
                                                    let mut rename_error = None;
                                                    if rename_managed
                                                        && let Some(folder) = folder.as_deref()
                                                        && details(&paper)
                                                            .iter()
                                                            .any(Option::is_some)
                                                    {
                                                        let stem = export_stem(&paper, true);
                                                        match store.rename_managed_pdf(
                                                            &mut paper,
                                                            Path::new(folder),
                                                            &stem,
                                                        ) {
                                                            Ok(done) => renamed = done,
                                                            Err(e) => {
                                                                rename_error = Some(e.to_string())
                                                            }
                                                        }
                                                    }
                                                    if let Some(err) = rename_error {
                                                        return Err(err);
                                                    }
                                                    Ok(Some((paper, changed, renamed)))
                                                })
                                                .await
                                                .unwrap_or_else(|e| Err(e.to_string()))
                                            }
                                            None => Err("Couldn't open PDF".to_string()),
                                        };
                                        FormatOutcome {
                                            item: item_for_task,
                                            online_missed,
                                            rate_limited,
                                            persisted,
                                        }
                                    },
                                    runtime.handle(),
                                );
                                in_flight_items.insert(abort.id(), item);
                            }
                        }
                        _ => {
                            stopped = true;
                        }
                    }
                }

                if workers.is_empty() {
                    return;
                }

                let outcome = match workers.join_next_with_id().await {
                    Some(Ok((id, outcome))) => {
                        in_flight_items.remove(&id);
                        outcome
                    }
                    Some(Err(join_err)) => {
                        let Some(item) = in_flight_items.remove(&join_err.id()) else {
                            continue;
                        };
                        FormatOutcome {
                            item,
                            online_missed: false,
                            rate_limited: false,
                            persisted: Err(join_err.to_string()),
                        }
                    }
                    None => return,
                };
                if outcome.rate_limited {
                    rate_limited = true;
                }

                let still_running = this.update(cx, |app, cx| {
                    let mut touched_paper = false;
                    if let Ok(Some((paper, changed, renamed))) = &outcome.persisted
                        && (*changed || *renamed)
                    {
                        let is_open_project = app
                            .workspace
                            .as_ref()
                            .is_some_and(|ws| ws.project.id == outcome.item.project_id);
                        if is_open_project
                            && let Some(entry) = app
                                .paper_mut(&outcome.item.paper_id)
                                .filter(|e| e.paper.file_path == outcome.item.file_path)
                        {
                            entry.paper = paper.clone();
                            entry.renamed_at = Some(cx.background_executor().now());
                            app.list_state.remeasure();
                            touched_paper = true;
                        }
                    }

                    let Some(progress) = app
                        .format_progress
                        .as_mut()
                        .filter(|p| p.generation == generation)
                    else {
                        if touched_paper {
                            cx.notify();
                        }
                        return false;
                    };
                    progress.done += 1;
                    progress.active_paper_ids.remove(&outcome.item.paper_id);
                    if outcome.online_missed {
                        progress.lookups_missed += 1;
                    }
                    match outcome.persisted {
                        Ok(Some((_, changed, renamed))) => {
                            if changed || renamed {
                                progress.updated += 1;
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            progress.failed += 1;
                        }
                    }
                    cx.notify();
                    true
                });
                if !matches!(still_running, Ok(true)) {
                    stopped = true;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn crossref_record_strips_html_jats_and_decodes_entities() {
        let payload = json!({
            "message": {
                "DOI": "10.1000/HP.2024",
                "title": ["<i>Helicobacter pylori</i> &amp; CO<sub>2</sub> levels (p &lt; 0.05)"],
                "author": [
                    { "family": "Urbańska", "given": "Anna" },
                    { "name": "Pediatric Study Group" }
                ],
                "container-title": ["<jats:italic>Lancet</jats:italic> Infect&#x20;Dis"],
                "published": { "date-parts": [[2024, 3, 15]] }
            }
        });
        let bib = crossref_record(&payload, "10.1000/hp.2024").unwrap();
        assert_eq!(
            bib.title.as_deref(),
            Some("Helicobacter pylori & CO2 levels (p < 0.05)")
        );
        assert_eq!(
            bib.authors.as_deref(),
            Some("Urbańska, Anna; Pediatric Study Group")
        );
        assert_eq!(bib.journal.as_deref(), Some("Lancet Infect Dis"));
        assert_eq!(bib.date.as_deref(), Some("2024-03-15"));
        assert_eq!(bib.doi.as_deref(), Some("10.1000/hp.2024"));

        // Preserves raw inequalities that are not tags.
        assert_eq!(
            strip_markup_and_decode_entities("Effect when p < 0.05 and n > 10"),
            "Effect when p < 0.05 and n > 10"
        );
    }

    #[test]
    fn pubmed_esummary_record_parses_dates_and_articleids_doi() {
        let cases = [
            ("2016 Feb", Some("2016-02")),
            ("2016 Feb 14", Some("2016-02-14")),
            ("1993 Jan-Feb", Some("1993-01")),
            ("2016", Some("2016")),
            ("2020 Spring", Some("2020")),
        ];
        for (raw_date, expected) in cases {
            let json = json!({
                "result": {
                    "32145678": {
                        "title": "Acute <i>otitis media</i> in children.",
                        "authors": [
                            { "name": "Smith J" },
                            { "name": "Lee A" }
                        ],
                        "fulljournalname": "The Pediatric infectious disease journal",
                        "source": "Pediatr Infect Dis J",
                        "pubdate": raw_date,
                        "articleids": [
                            { "idtype": "pubmed", "value": "32145678" },
                            { "idtype": "doi", "value": "10.1097/INF.0000000000001234" }
                        ]
                    }
                }
            });
            let bib = pubmed_esummary_record(&json, "32145678").unwrap();
            assert_eq!(bib.date.as_deref(), expected, "raw_date={raw_date}");
            assert_eq!(
                bib.title.as_deref(),
                Some("Acute otitis media in children")
            );
            assert_eq!(bib.authors.as_deref(), Some("Smith J; Lee A"));
            assert_eq!(
                bib.journal.as_deref(),
                Some("The Pediatric infectious disease journal")
            );
            assert_eq!(
                bib.doi.as_deref(),
                Some("10.1097/inf.0000000000001234")
            );
            assert_eq!(bib.pmid.as_deref(), Some("32145678"));
        }
    }

    #[test]
    fn openalex_record_parses_authorship_source_and_publication_date() {
        let json = json!({
            "title": "Early antibiotic exposure &amp; asthma risk",
            "doi": "https://doi.org/10.1001/JAMA.2021.0001",
            "ids": {
                "pmid": "https://pubmed.ncbi.nlm.nih.gov/33445566/"
            },
            "publication_date": "2021-07-08",
            "publication_year": 2021,
            "authorships": [
                { "author": { "display_name": "Anna Urbańska" } },
                { "author": { "display_name": "Brian Li" } }
            ],
            "primary_location": {
                "source": {
                    "display_name": "JAMA Pediatrics"
                }
            }
        });
        let bib = openalex_record(&json).unwrap();
        assert_eq!(
            bib.title.as_deref(),
            Some("Early antibiotic exposure & asthma risk")
        );
        assert_eq!(bib.authors.as_deref(), Some("Anna Urbańska; Brian Li"));
        assert_eq!(bib.journal.as_deref(), Some("JAMA Pediatrics"));
        assert_eq!(bib.date.as_deref(), Some("2021-07-08"));
        assert_eq!(bib.doi.as_deref(), Some("10.1001/jama.2021.0001"));
        assert_eq!(bib.pmid.as_deref(), Some("33445566"));
    }

    #[test]
    fn title_similarity_gate_enforces_jaccard_year_accents_length_and_ties() {
        // Accepts >= 0.85 with +/-1 year and accent folding.
        let query = "Urbańska vaccine effectiveness against invasive pneumococcal disease";
        let match_cand = Bibliography {
            title: Some(
                "Urbanska vaccine effectiveness against invasive pneumococcal disease.".into(),
            ),
            date: Some("2016-02".into()),
            doi: Some("10.1000/ok".into()),
            ..Default::default()
        };
        assert!(select_title_match(query, Some(2015), vec![match_cand.clone()]).is_some());

        // Rejects year off by 3.
        let wrong_year = Bibliography {
            date: Some("2019-01".into()),
            ..match_cand.clone()
        };
        assert!(select_title_match(query, Some(2016), vec![wrong_year]).is_none());

        // Rejects < 0.85 Jaccard.
        let low_sim = Bibliography {
            title: Some("Urbanska vaccine safety in healthy adult populations".into()),
            date: Some("2016".into()),
            doi: Some("10.1000/low".into()),
            ..Default::default()
        };
        assert!(select_title_match(query, Some(2016), vec![low_sim]).is_none());

        // Rejects generic short titles from eligibility check.
        assert!(!is_title_eligible_for_search("Editorial"));
        assert!(!is_title_eligible_for_search("Letters to editor"));
        assert!(is_title_eligible_for_search(query));

        // Rejects ambiguous ties within 0.05 Jaccard between two distinct works.
        let near_tie_a = Bibliography {
            title: Some(
                "Urbanska vaccine effectiveness against invasive pneumococcal disease".into(),
            ),
            date: Some("2016".into()),
            doi: Some("10.1000/work-a".into()),
            ..Default::default()
        };
        let near_tie_b = Bibliography {
            title: Some(
                "Urbanska vaccine effectiveness against invasive pneumococcal disease?".into(),
            ),
            date: Some("2016".into()),
            doi: Some("10.1000/work-b".into()),
            ..Default::default()
        };
        assert!(select_title_match(query, Some(2016), vec![near_tie_a, near_tie_b]).is_none());

        // Duplicate entries representing the same DOI do not self-conflict.
        let dup_a = Bibliography {
            title: Some(
                "Urbanska vaccine effectiveness against invasive pneumococcal disease".into(),
            ),
            date: Some("2016".into()),
            doi: Some("10.1000/same".into()),
            ..Default::default()
        };
        let dup_b = Bibliography {
            doi: Some("10.1000/SAME".into()),
            ..dup_a.clone()
        };
        assert!(select_title_match(query, Some(2016), vec![dup_a, dup_b]).is_some());
    }
}
