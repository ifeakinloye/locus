//! Import studies from a Covidence CSV export or a RIS file, and pair them with PDFs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::error::{LocusError, Result};
use crate::models::Paper;
use crate::store::{LocusStore, new_paper, next_position, now_ts, read_papers, write_paper};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CovidenceRecord {
    pub title: String,
    /// Full authors string preserved as imported (semicolon-joined for RIS).
    pub authors: Option<String>,
    /// The short citation, such as "Smith et al., 2021".
    pub authors_year: Option<String>,
    pub journal: Option<String>,
    pub year: Option<String>,
    pub doi: Option<String>,
    pub covidence_id: Option<String>,
    pub abstract_text: Option<String>,
    pub notes: Option<String>,
    pub exclusion_reason: Option<String>,
    pub matched_pdf: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CovidenceImportSummary {
    pub added_paper_ids: Vec<String>,
    /// How many of the added papers have no PDF. Their `file_path` is empty.
    pub added_without_pdf: usize,
    /// Papers already in the project without a PDF that now have one.
    pub linked_pdfs: usize,
    pub skipped_duplicates: usize,
}

/// Read a Covidence or Rayyan CSV export. Columns are found by name, in any order and case.
/// Tags are appended to the notes. Rows without a title are left out.
pub fn parse_covidence_csv(content: &str) -> Result<Vec<CovidenceRecord>> {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(content.trim_start_matches('\u{feff}').as_bytes());
    let headers: Vec<String> = reader
        .headers()?
        .iter()
        .map(|h| h.trim().to_lowercase())
        .collect();
    let column = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| headers.iter().position(|h| h == name))
    };
    let Some(title_column) = column(&["title"]) else {
        return Err(LocusError::Invalid("this CSV has no Title column".into()));
    };
    let authors_column = column(&["authors", "author"]);
    let year_column = column(&["published year", "year", "publication year"]);
    let journal_column = column(&["journal", "source", "publication title", "secondary title"]);
    let abstract_column = column(&["abstract"]);
    let study_column = column(&["study"]);
    let doi_column = column(&["doi"]);
    let id_column = column(&["covidence #", "covidence number", "covidence id", "key"]);
    let notes_column = column(&["notes", "note"]);
    let tags_column = column(&["tags"]);
    let reason_column = column(&["exclusion reason", "exclusion reasons"]);

    let mut records = Vec::new();
    for row in reader.records() {
        let row = row?;
        let field = |column: Option<usize>| {
            column
                .and_then(|i| row.get(i))
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let Some(title) = field(Some(title_column)) else {
            continue;
        };
        let authors = field(authors_column);
        let raw_year = field(year_column);
        let parsed_year = raw_year.as_deref().and_then(year_in).map(str::to_string);
        records.push(CovidenceRecord {
            title,
            authors_year: field(study_column).or_else(|| {
                let raw = authors.as_deref().unwrap_or_default();
                short_citation(&split_authors(raw), parsed_year.as_deref())
            }),
            authors,
            journal: field(journal_column),
            year: parsed_year.or(raw_year),
            doi: field(doi_column).and_then(|doi| bare_doi(&doi)),
            covidence_id: field(id_column).map(|id| id.trim_start_matches('#').to_string()),
            abstract_text: field(abstract_column),
            notes: join_lines([
                field(notes_column),
                field(tags_column).map(|tags| format!("Tags: {tags}")),
            ]),
            exclusion_reason: field(reason_column),
            matched_pdf: None,
        });
    }
    Ok(records)
}

/// Read a RIS file. Notes come from `N1`; abstracts from `AB` are stored in `abstract_text`.
/// Records without a title are left out.
pub fn parse_ris(content: &str) -> Vec<CovidenceRecord> {
    let mut records = Vec::new();
    let mut fields: Vec<(&str, String)> = Vec::new();
    for line in content.trim_start_matches('\u{feff}').lines() {
        match ris_tag(line) {
            Some(("TY" | "ER", _)) => {
                records.extend(ris_record(&fields));
                fields.clear();
            }
            Some((tag, value)) => fields.push((tag, value.to_string())),
            None => {
                if let Some((_, value)) = fields.last_mut()
                    && !line.trim().is_empty()
                {
                    value.push(' ');
                    value.push_str(line.trim());
                }
            }
        }
    }
    records.extend(ris_record(&fields));
    records
}

/// `"TI  - A title"` as `("TI", "A title")`.
fn ris_tag(line: &str) -> Option<(&str, &str)> {
    let (tag, value) = line.split_once("  -")?;
    let is_tag = tag.len() == 2
        && tag.starts_with(|c: char| c.is_ascii_uppercase())
        && tag
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    is_tag.then(|| (tag, value.trim()))
}

fn ris_record(fields: &[(&str, String)]) -> Option<CovidenceRecord> {
    let all = |tags: &[&str]| -> Vec<&str> {
        fields
            .iter()
            .filter(|(tag, value)| tags.contains(tag) && !value.is_empty())
            .map(|(_, value)| value.as_str())
            .collect()
    };
    let first = |tags: &[&str]| all(tags).first().copied();
    let authors = all(&["AU", "A1"]);
    let year = first(&["PY", "Y1", "DA"]).and_then(year_in);
    let journal = first(&["JO", "JF", "T2", "JA"]).map(str::to_string);
    let abstract_text = first(&["AB"]).map(str::to_string);
    let notes = all(&["N1"]).join("\n");
    Some(CovidenceRecord {
        title: first(&["TI", "T1"])?.to_string(),
        authors: (!authors.is_empty()).then(|| authors.join("; ")),
        authors_year: short_citation(&authors, year),
        journal,
        year: year.map(str::to_string),
        doi: first(&["DO"]).and_then(bare_doi),
        covidence_id: None,
        abstract_text,
        notes: (!notes.is_empty()).then_some(notes),
        exclusion_reason: None,
        matched_pdf: None,
    })
}

fn join_lines<const N: usize>(lines: [Option<String>; N]) -> Option<String> {
    let joined = lines.into_iter().flatten().collect::<Vec<_>>().join("\n");
    (!joined.is_empty()).then_some(joined)
}

fn bare_doi(raw: &str) -> Option<String> {
    let mut doi = raw.trim();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ] {
        if doi
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        {
            doi = doi[prefix.len()..].trim();
        }
    }
    (!doi.is_empty()).then(|| doi.to_string())
}

fn year_in(text: &str) -> Option<&str> {
    text.split(|c: char| !c.is_ascii_digit())
        .find(|run| run.len() == 4 && (run.starts_with("19") || run.starts_with("20")))
}

/// Covidence separates authors with semicolons. A single part with several commas is a
/// comma-separated list such as "Smith J, Doe A, Roe B".
fn split_authors(field: &str) -> Vec<&str> {
    let split = |text, separator| {
        str::split(text, separator)
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .collect::<Vec<_>>()
    };
    let parts = split(field, ';');
    match parts[..] {
        [only] if only.matches(',').count() >= 2 => split(only, ','),
        _ => parts,
    }
}

/// The family name in "Smith, John", "John Smith" or "Smith JA".
fn surname(author: &str) -> String {
    let (name, family_first) = match author.split_once(',') {
        Some((family, _)) => (family, true),
        None => (author, false),
    };
    let mut words: Vec<&str> = name.split_whitespace().collect();
    let initials = |word: &str| {
        let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
        (1..=3).contains(&letters.len()) && letters.iter().all(|c| c.is_uppercase())
    };
    if words.len() > 1 && words.last().is_some_and(|w| initials(w)) {
        words.pop();
    } else if !family_first {
        return words.last().copied().unwrap_or_default().to_string();
    }
    words.join(" ")
}

pub fn author_label(authors: &str) -> Option<String> {
    short_citation(&split_authors(authors), None)
}

fn short_citation(authors: &[&str], year: Option<&str>) -> Option<String> {
    let names = match authors {
        [] => return None,
        [one] => surname(one),
        [one, two] => format!("{} & {}", surname(one), surname(two)),
        [first, ..] => format!("{} et al.", surname(first)),
    };
    Some(match year {
        Some(year) => format!("{names}, {year}"),
        None => names,
    })
}

// -----------------------------------------------------------------------------
// Pairing records with PDFs
// -----------------------------------------------------------------------------

/// Text as lowercase words with a space on both sides, so `contains` only matches whole words.
/// Letters and digits are separate words: "Smith2021" reads like "smith 2021".
fn words(text: &str) -> String {
    let mut out = String::from(" ");
    let mut in_digits = None;
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if in_digits.is_some_and(|digits| digits != c.is_numeric()) {
                out.push(' ');
            }
            out.push(c);
            in_digits = Some(c.is_numeric());
        } else if in_digits.take().is_some() {
            out.push(' ');
        }
    }
    if in_digits.is_some() {
        out.push(' ');
    }
    out
}

fn word_count(words: &str) -> usize {
    words.split_whitespace().count()
}

type PdfMatcher = fn(&CovidenceRecord, &str, &str) -> bool;

fn has_digit_boundary(haystack: &str, start: usize, end: usize) -> bool {
    let before_ok = haystack[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_digit());
    let after_ok = haystack[end..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_ascii_digit());
    before_ok && after_ok
}

fn contains_token_after_prefix(raw: &str, prefix: &str, id: &str) -> bool {
    let needle = format!("{prefix}{id}");
    let mut from = 0;
    while let Some(offset) = raw[from..].find(&needle) {
        let start = from + offset;
        let end = start + needle.len();
        let before_ok = raw[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let after_ok = raw[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_digit());
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

fn normalized_covidence_id(record: &CovidenceRecord) -> Option<String> {
    let raw_id = record.covidence_id.as_deref()?;
    let id = raw_id.trim().trim_start_matches('#').to_ascii_lowercase();
    if id.is_empty() || id.chars().any(char::is_whitespace) {
        None
    } else {
        Some(id)
    }
}

fn is_likely_year(id: &str) -> bool {
    id.len() == 4
        && id.bytes().all(|b| b.is_ascii_digit())
        && id.parse::<u16>().is_ok_and(|y| (1900..=2099).contains(&y))
}

fn has_bare_leading_id(id: &str, raw_stem_lower: &str) -> bool {
    raw_stem_lower
        .strip_prefix(id)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['_', '-', ' ', '.']))
}

/// Tier 0: explicit prefixed Covidence markers only (`#1234`, `study_1234`, `covidence-1234`, ...).
fn same_explicit_covidence_id(record: &CovidenceRecord, raw_stem_lower: &str, _file: &str) -> bool {
    let Some(id) = normalized_covidence_id(record) else {
        return false;
    };
    // "#1234" anywhere with a digit boundary.
    let hash_needle = format!("#{id}");
    let mut from = 0;
    while let Some(offset) = raw_stem_lower[from..].find(&hash_needle) {
        let start = from + offset;
        let end = start + hash_needle.len();
        if has_digit_boundary(raw_stem_lower, start + 1, end) {
            return true;
        }
        from = start + 1;
    }
    // Common export prefixes like "study_1234", "covidence-1234", "cov 1234".
    for prefix in [
        "study_",
        "study-",
        "study ",
        "covidence_",
        "covidence-",
        "covidence ",
        "cov_",
        "cov-",
        "cov ",
    ] {
        if contains_token_after_prefix(raw_stem_lower, prefix, &id) {
            return true;
        }
    }
    false
}

/// Bare leading-number prefix (e.g. `1234_Smith.pdf`) excluding 4-digit years (`1900..=2099`).
fn same_bare_covidence_id_non_year(
    record: &CovidenceRecord,
    raw_stem_lower: &str,
    _file: &str,
) -> bool {
    normalized_covidence_id(record)
        .filter(|id| !is_likely_year(id))
        .is_some_and(|id| has_bare_leading_id(&id, raw_stem_lower))
}

/// Fallback for bare leading 4-digit numbers in `1900..=2099`, only after DOI, title, and author+year.
fn same_bare_covidence_id_year(
    record: &CovidenceRecord,
    raw_stem_lower: &str,
    _file: &str,
) -> bool {
    normalized_covidence_id(record)
        .filter(|id| is_likely_year(id))
        .is_some_and(|id| has_bare_leading_id(&id, raw_stem_lower))
}

fn same_doi(record: &CovidenceRecord, _raw_stem_lower: &str, file: &str) -> bool {
    record
        .doi
        .as_deref()
        .map(words)
        .is_some_and(|doi| word_count(&doi) > 1 && file.contains(&doi))
}

fn same_title(record: &CovidenceRecord, _raw_stem_lower: &str, file: &str) -> bool {
    words(&record.title) == file
}

/// The file name holds the whole title, or is the title cut short.
fn partial_title(record: &CovidenceRecord, _raw_stem_lower: &str, file: &str) -> bool {
    let title = words(&record.title);
    let holds_title = word_count(&title) >= 3 && title.len() >= 14 && file.contains(&title);
    let cut_short = word_count(file) >= 4 && file.len() >= 22 && title.starts_with(file.trim_end());
    holds_title || cut_short
}

fn same_author_and_year(record: &CovidenceRecord, _raw_stem_lower: &str, file: &str) -> bool {
    let Some(citation) = record.authors_year.as_deref() else {
        return false;
    };
    let Some(year) = year_in(citation) else {
        return false;
    };
    let end = [" et al", " & ", ",", year]
        .iter()
        .filter_map(|mark| citation.find(mark))
        .min()
        .unwrap_or(citation.len());
    let family = words(&citation[..end]);
    word_count(&family) > 0 && file.contains(&family) && file.contains(&words(year))
}

const MATCH_TIERS: [PdfMatcher; 7] = [
    same_explicit_covidence_id,
    same_doi,
    same_title,
    same_bare_covidence_id_non_year,
    partial_title,
    same_author_and_year,
    same_bare_covidence_id_year,
];

fn paper_as_record(paper: &Paper) -> CovidenceRecord {
    CovidenceRecord {
        title: paper
            .full_title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&paper.title)
            .to_string(),
        authors: paper.authors.clone(),
        authors_year: paper.authors_year.clone(),
        journal: paper.journal.clone(),
        year: paper.published_date.clone(),
        doi: paper.doi.clone(),
        covidence_id: paper.covidence_id.clone(),
        abstract_text: paper.abstract_text.clone(),
        notes: None,
        exclusion_reason: None,
        matched_pdf: None,
    }
}

/// Pair a list of PDF paths against existing unlinked papers in a project using the unique
/// tiered matcher (explicit Covidence ID -> DOI -> exact title -> non-year bare ID -> partial
/// title -> author + year -> year-shaped bare ID fallback).
pub fn match_pdfs_to_unlinked_papers(
    pdf_paths: &[PathBuf],
    unlinked_papers: &[Paper],
) -> Vec<(PathBuf, String)> {
    let eligible: Vec<&Paper> = unlinked_papers
        .iter()
        .filter(|p| p.file_path.trim().is_empty())
        .collect();
    if eligible.is_empty() || pdf_paths.is_empty() {
        return Vec::new();
    }
    let mut records: Vec<CovidenceRecord> = eligible.iter().map(|p| paper_as_record(p)).collect();
    let pdfs: Vec<(PathBuf, String, String)> = pdf_paths
        .iter()
        .filter_map(|path| {
            let stem = path.file_stem()?.to_string_lossy();
            Some((path.clone(), stem.to_ascii_lowercase(), words(&stem)))
        })
        .collect();
    match_records_to_pdf_list(&mut records, &pdfs);
    records
        .into_iter()
        .enumerate()
        .filter_map(|(idx, r)| r.matched_pdf.map(|path| (path, eligible[idx].id.clone())))
        .collect()
}

/// Try to uniquely pair a single PDF path against unlinked papers in a project.
/// Returns the matched `paper.id`, or `None` when there is no unique match.
pub fn match_pdf_to_unlinked_papers(
    pdf_path: &Path,
    unlinked_papers: &[Paper],
) -> Option<String> {
    let matches = match_pdfs_to_unlinked_papers(&[pdf_path.to_path_buf()], unlinked_papers);
    match matches.as_slice() {
        [(_, paper_id)] => Some(paper_id.clone()),
        _ => None,
    }
}

fn match_records_to_pdf_list(
    records: &mut [CovidenceRecord],
    pdfs: &[(PathBuf, String, String)],
) -> usize {
    let mut claimed: HashSet<PathBuf> = records
        .iter()
        .filter_map(|r| r.matched_pdf.clone())
        .collect();

    let mut matched = 0;
    for matches in MATCH_TIERS {
        let candidates: Vec<(usize, Vec<usize>)> = records
            .iter()
            .enumerate()
            .filter(|(_, record)| record.matched_pdf.is_none())
            .map(|(i, record)| {
                let fits = pdfs
                    .iter()
                    .enumerate()
                    .filter(|(_, (path, raw_stem, name))| {
                        !claimed.contains(path) && matches(record, raw_stem, name)
                    })
                    .map(|(pdf, _)| pdf)
                    .collect();
                (i, fits)
            })
            .collect();
        let mut wanted_by: HashMap<usize, usize> = HashMap::new();
        for pdf in candidates.iter().flat_map(|(_, fits)| fits) {
            *wanted_by.entry(*pdf).or_default() += 1;
        }
        for (record, fits) in candidates {
            if let [pdf] = fits[..]
                && wanted_by[&pdf] == 1
            {
                records[record].matched_pdf = Some(pdfs[pdf].0.clone());
                claimed.insert(pdfs[pdf].0.clone());
                matched += 1;
            }
        }
    }
    matched
}

/// Set `matched_pdf` from the PDFs directly inside `pdf_dir`, and return how many records were
/// newly paired. Explicit Covidence IDs are tried first, then DOI, exact title, non-year bare ID
/// prefixes, part of the title, first author with year, and finally year-shaped bare ID prefixes.
/// A pairing is made only when it is the sole candidate on both sides, because a wrong PDF is
/// worse than none. Records that already have a PDF keep it.
pub fn match_records_to_pdf_folder(
    records: &mut [CovidenceRecord],
    pdf_dir: &Path,
) -> Result<usize> {
    let mut pdfs = Vec::new();
    for entry in std::fs::read_dir(pdf_dir)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            && let Some(stem) = path.file_stem()
        {
            let raw = stem.to_string_lossy();
            let lower = raw.to_ascii_lowercase();
            let normalized = words(&raw);
            pdfs.push((path, lower, normalized));
        }
    }
    pdfs.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(match_records_to_pdf_list(records, &pdfs))
}

// -----------------------------------------------------------------------------
// Saving
// -----------------------------------------------------------------------------

/// Both sides have a value and the values differ.
fn differ(a: Option<&str>, b: Option<&str>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if !a.eq_ignore_ascii_case(b))
}

fn titled(title: &str, other: &str) -> bool {
    let title = words(title);
    word_count(&title) > 0 && title == words(other)
}

fn is_saved_study(paper: &Paper, record: &CovidenceRecord, pdf: &str) -> bool {
    let same_file = !pdf.is_empty() && paper.file_path == pdf;
    let same_covidence = matches!(
        (paper.covidence_id.as_deref(), record.covidence_id.as_deref()),
        (Some(a), Some(b)) if !a.trim().is_empty() && a.eq_ignore_ascii_case(b)
    );
    let same_doi = matches!(
        (paper.doi.as_deref(), record.doi.as_deref()),
        (Some(a), Some(b)) if !a.trim().is_empty() && a.eq_ignore_ascii_case(b)
    );
    let same_title = [Some(&paper.title), paper.full_title.as_ref()]
        .into_iter()
        .flatten()
        .any(|title| titled(title, &record.title));
    same_file
        || same_covidence
        || same_doi
        || (same_title
            && !differ(
                paper.authors_year.as_deref(),
                record.authors_year.as_deref(),
            ))
}

/// Two rows of one file are one study only if nothing about them says otherwise.
fn is_repeated_row(a: &CovidenceRecord, b: &CovidenceRecord) -> bool {
    let same_file = a.matched_pdf.is_some() && a.matched_pdf == b.matched_pdf;
    let same_covidence = matches!(
        (a.covidence_id.as_deref(), b.covidence_id.as_deref()),
        (Some(x), Some(y)) if !x.trim().is_empty() && x.eq_ignore_ascii_case(y)
    );
    let same_doi = matches!(
        (a.doi.as_deref(), b.doi.as_deref()),
        (Some(x), Some(y)) if !x.trim().is_empty() && x.eq_ignore_ascii_case(y)
    );
    same_file
        || same_covidence
        || same_doi
        || (titled(&a.title, &b.title)
            && !differ(a.covidence_id.as_deref(), b.covidence_id.as_deref())
            && !differ(a.doi.as_deref(), b.doi.as_deref())
            && !differ(a.authors_year.as_deref(), b.authors_year.as_deref()))
}

impl LocusStore {
    /// Add the records as unscreened papers. A record whose PDF or title is already in the
    /// project is not added again, though a PDF found for it since is attached. Notes and the
    /// Covidence exclusion reason become the reviewer's note. No decision is set.
    pub fn import_covidence_records(
        &self,
        project_id: &str,
        records: &[CovidenceRecord],
    ) -> Result<CovidenceImportSummary> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let project_exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM projects WHERE id = ?1)",
            params![project_id],
            |r| r.get(0),
        )?;
        if !project_exists {
            return Err(LocusError::NotFound {
                entity: "project",
                id: project_id.to_string(),
            });
        }
        let mut saved = read_papers(&tx, project_id)?;
        let mut added: Vec<&CovidenceRecord> = Vec::new();
        let mut summary = CovidenceImportSummary::default();

        for record in records.iter().filter(|r| !r.title.trim().is_empty()) {
            let pdf = record
                .matched_pdf
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if let Some(at) = saved.iter().position(|p| is_saved_study(p, record, &pdf)) {
                let attach = !pdf.is_empty()
                    && saved[at].file_path.is_empty()
                    && saved.iter().all(|p| p.file_path != pdf);
                if attach {
                    tx.execute(
                        "UPDATE papers
                         SET file_path = ?1,
                             doi = COALESCE(doi, ?2),
                             covidence_id = COALESCE(covidence_id, ?3),
                             abstract_text = COALESCE(abstract_text, ?4),
                             authors = COALESCE(authors, ?5),
                             journal = COALESCE(journal, ?6),
                             published_date = COALESCE(published_date, ?7),
                             updated_at = ?8
                         WHERE id = ?9",
                        params![
                            pdf,
                            record.doi,
                            record.covidence_id,
                            record.abstract_text,
                            record.authors,
                            record.journal,
                            record.year,
                            now_ts(),
                            saved[at].id,
                        ],
                    )?;
                    saved[at].file_path = pdf;
                    summary.linked_pdfs += 1;
                } else {
                    summary.skipped_duplicates += 1;
                }
                continue;
            }
            if added.iter().any(|other| is_repeated_row(other, record)) {
                summary.skipped_duplicates += 1;
                continue;
            }

            let mut paper = new_paper(project_id, &record.title, &pdf, 0);
            paper.position = next_position(&tx, project_id)?;
            paper.full_title = Some(paper.title.clone());
            paper.authors = record.authors.clone();
            paper.authors_year = record.authors_year.clone();
            paper.journal = record.journal.clone();
            paper.published_date = record.year.clone();
            paper.doi = record.doi.clone();
            paper.covidence_id = record.covidence_id.clone();
            paper.abstract_text = record.abstract_text.clone();
            paper.user_note = join_lines([
                record.notes.clone(),
                record
                    .exclusion_reason
                    .as_ref()
                    .map(|reason| format!("Covidence exclusion reason: {reason}")),
            ]);
            write_paper(&tx, &paper)?;
            summary.added_without_pdf += usize::from(pdf.is_empty());
            summary.added_paper_ids.push(paper.id);
            added.push(record);
        }
        tx.commit()?;
        Ok(summary)
    }
}
