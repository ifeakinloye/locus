//! CSV, Covidence note, PRISMA 2020 summary, RIS, and BibTeX export.
//! Primary exclusion reason is the first failed criterion in the project's ordered list
//! (unless the reviewer chose one, or chose to give none).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::DateTime;
use serde::{Deserialize, Serialize};

use crate::dual_screening::{DualAgreementStatus, ScreenerSlot, ScreeningRun, compute_dual_agreement};
use crate::error::Result;
use crate::models::{
    Criterion, CriterionAssessment, CriterionKind, CriterionVerdict, Decision, Paper, Project,
};

/// Count of excluded papers attributed to a single primary exclusion reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExclusionReasonCount {
    pub reason: String,
    pub count: usize,
}

/// PRISMA 2020 screening totals and sorted exclusion-reason breakdown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrismaSummary {
    /// Total records / reports sought for retrieval.
    pub reports_sought: usize,
    /// Reports with no PDF linked and no decision recorded yet.
    pub reports_not_retrieved: usize,
    /// Reports assessed for eligibility (have a human decision).
    pub reports_assessed: usize,
    /// Alias for `reports_sought`.
    pub total_papers: usize,
    /// Alias for `reports_assessed`.
    pub assessed: usize,
    pub included: usize,
    pub excluded: usize,
    pub unsure: usize,
    /// Retrieved reports (PDF linked) that are still undecided.
    pub pending: usize,
    pub exclusion_reasons: Vec<ExclusionReasonCount>,
}

impl PrismaSummary {
    /// Format a copy-paste-ready PRISMA 2020 screening summary block.
    pub fn to_plain_text(&self, project_name: &str) -> String {
        let name = project_name.trim();
        let header = if name.is_empty() {
            "PRISMA 2020 Screening Summary".to_string()
        } else {
            format!("PRISMA 2020 Screening Summary: {name}")
        };
        let mut lines = vec![
            header,
            format!("Reports sought for retrieval: {}", self.reports_sought),
            format!("Reports not retrieved: {}", self.reports_not_retrieved),
            format!("Reports assessed for eligibility: {}", self.reports_assessed),
            format!("Included: {}", self.included),
            format!("Excluded: {}", self.excluded),
            format!("Unsure: {}", self.unsure),
            format!("Pending: {}", self.pending),
        ];
        if self.exclusion_reasons.is_empty() {
            lines.push(String::new());
            lines.push("Exclusion reasons: none".to_string());
        } else {
            lines.push(String::new());
            lines.push(format!("Exclusion reasons (n = {}):", self.excluded));
            for item in &self.exclusion_reasons {
                lines.push(format!("- {}: {}", item.reason, item.count));
            }
        }
        lines.join("\n")
    }
}

/// Select which papers are written to a bibliography export.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ExportPaperFilter {
    IncludedOnly,
    All,
}

/// Compute exact PRISMA 2020 counts and sorted exclusion reasons for a project's papers.
/// Only human-excluded papers contribute to `exclusion_reasons`.
pub fn compute_prisma_summary(
    criteria: &[Criterion],
    papers: &[Paper],
    assessments_by_paper: &HashMap<String, Vec<CriterionAssessment>>,
) -> PrismaSummary {
    let mut reports_not_retrieved = 0usize;
    let mut included = 0usize;
    let mut excluded = 0usize;
    let mut unsure = 0usize;
    let mut pending = 0usize;
    let mut reason_counts: HashMap<String, usize> = HashMap::new();

    for paper in papers {
        match paper.user_decision {
            Some(Decision::Include) => included += 1,
            Some(Decision::Exclude) => {
                excluded += 1;
                let assessments = assessments_by_paper
                    .get(&paper.id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let reason = primary_exclusion_reason(criteria, assessments, paper)
                    .map(|c| c.title.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Unspecified reason")
                    .to_string();
                *reason_counts.entry(reason).or_default() += 1;
            }
            Some(Decision::Unsure) => unsure += 1,
            None => {
                if paper.file_path.trim().is_empty() {
                    reports_not_retrieved += 1;
                } else {
                    pending += 1;
                }
            }
        }
    }

    let mut exclusion_reasons: Vec<ExclusionReasonCount> = reason_counts
        .into_iter()
        .map(|(reason, count)| ExclusionReasonCount { reason, count })
        .collect();
    exclusion_reasons.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.reason.cmp(&b.reason)));

    let reports_sought = papers.len();
    let reports_assessed = included + excluded + unsure;

    PrismaSummary {
        reports_sought,
        reports_not_retrieved,
        reports_assessed,
        total_papers: reports_sought,
        assessed: reports_assessed,
        included,
        excluded,
        unsure,
        pending,
        exclusion_reasons,
    }
}

/// Resolve the authoritative human primary exclusion reason for a paper.
///
/// - Returns `None` unless `paper.user_decision == Some(Decision::Exclude)`.
/// - Returns `None` if `paper.exclusion_reason_cleared` is set, or if
///   `paper.user_exclusion_criterion_id` is `None` or references a deleted criterion.
/// - **Never** silently falls back to an AI failed criterion for a human decision.
pub fn primary_exclusion_reason<'a>(
    criteria: &'a [Criterion],
    _assessments: &[CriterionAssessment],
    paper: &Paper,
) -> Option<&'a Criterion> {
    if paper.user_decision != Some(Decision::Exclude) || paper.exclusion_reason_cleared {
        return None;
    }
    let cid = paper.user_exclusion_criterion_id.as_ref()?;
    criteria.iter().find(|c| &c.id == cid)
}

/// The criterion the AI excluded on, ignoring any reviewer override.
pub fn ai_exclusion_criterion<'a>(
    criteria: &'a [Criterion],
    assessments: &[CriterionAssessment],
    paper: &Paper,
) -> Option<&'a Criterion> {
    let mut ordered: Vec<&Criterion> = criteria.iter().collect();
    ordered.sort_by_key(|c| c.position);

    for criterion in ordered {
        if assessments
            .iter()
            .any(|a| a.criterion_id == criterion.id && a.verdict == CriterionVerdict::NotMet)
        {
            return Some(criterion);
        }
    }

    if let Some(ref cid) = paper.ai_primary_criterion_id {
        return criteria.iter().find(|c| &c.id == cid);
    }

    None
}

fn criterion_csv_header(criterion: &Criterion) -> String {
    match criterion.kind {
        CriterionKind::Exclusion => format!("{} (Exclusion)", criterion.title),
        CriterionKind::Inclusion | CriterionKind::OneOf => criterion.title.clone(),
    }
}

fn format_ts_iso(millis: i64) -> String {
    DateTime::from_timestamp_millis(millis)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default()
}

fn slot_label(slot: ScreenerSlot) -> &'static str {
    match slot {
        ScreenerSlot::Primary => "AI 1",
        ScreenerSlot::Secondary => "AI 2",
    }
}

fn agreement_label(status: DualAgreementStatus) -> String {
    match status {
        DualAgreementStatus::NoDualRun => String::new(),
        DualAgreementStatus::PendingSecond => "Pending".to_string(),
        DualAgreementStatus::Agreed(d) => format!("Agree ({})", d.label()),
        DualAgreementStatus::Disagreed { .. } => "Disagree".to_string(),
    }
}

/// Export manuscript-ready screening decisions CSV including dual-AI run details, metadata,
/// human decisions, decision timestamps, and context-aware criterion verdicts.
pub fn export_decisions_csv(
    criteria: &[Criterion],
    papers: &[Paper],
    assessments_by_paper: &HashMap<String, Vec<CriterionAssessment>>,
    runs_by_paper: &HashMap<String, Vec<ScreeningRun>>,
    include_notes: bool,
) -> Result<String> {
    let mut ordered_criteria: Vec<&Criterion> = criteria.iter().collect();
    ordered_criteria.sort_by_key(|c| c.position);

    let mut wtr = csv::Writer::from_writer(Vec::new());

    let mut header = vec![
        "Covidence ID".to_string(),
        "Title".to_string(),
        "Authors".to_string(),
        "Year".to_string(),
        "Journal".to_string(),
        "DOI".to_string(),
        "File Path".to_string(),
        "Human Decision".to_string(),
        "Primary Exclusion Reason".to_string(),
        "Decision Timestamp".to_string(),
        "AI 1 Provider".to_string(),
        "AI 1 Model".to_string(),
        "AI 1 Suggestion".to_string(),
        "AI 1 Rationale".to_string(),
        "AI 1 Run Date".to_string(),
        "AI 2 Provider".to_string(),
        "AI 2 Model".to_string(),
        "AI 2 Suggestion".to_string(),
        "AI 2 Rationale".to_string(),
        "AI 2 Run Date".to_string(),
        "AI Agreement".to_string(),
        "Reviewer Note".to_string(),
    ];
    for c in &ordered_criteria {
        header.push(criterion_csv_header(c));
    }
    wtr.write_record(&header)?;

    for paper in papers {
        let assessments = assessments_by_paper
            .get(&paper.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let runs = runs_by_paper
            .get(&paper.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let primary_run = runs.iter().find(|r| r.screener_slot == ScreenerSlot::Primary);
        let secondary_run = runs
            .iter()
            .find(|r| r.screener_slot == ScreenerSlot::Secondary);

        let decision_str = paper
            .user_decision
            .map(|d| d.label())
            .unwrap_or("Undecided");
        let exclusion_str = if paper.user_decision == Some(Decision::Exclude) {
            primary_exclusion_reason(criteria, assessments, paper)
                .map(|c| c.title.as_str())
                .unwrap_or("")
        } else {
            ""
        };

        let ai1_provider = primary_run.map(|r| r.provider.as_str()).unwrap_or("");
        let ai1_model = primary_run.map(|r| r.model.as_str()).unwrap_or("");
        let ai1_suggestion = primary_run
            .map(|r| r.suggested_decision.label())
            .or_else(|| paper.ai_suggestion.map(|d| d.label()))
            .unwrap_or("");
        let ai1_rationale = primary_run
            .map(|r| r.reason.as_str())
            .or(paper.ai_reason.as_deref())
            .unwrap_or("");
        let ai1_run_date = primary_run
            .map(|r| format_ts_iso(r.created_at))
            .or_else(|| paper.last_analyzed_at.map(format_ts_iso))
            .unwrap_or_default();

        let ai2_provider = secondary_run.map(|r| r.provider.as_str()).unwrap_or("");
        let ai2_model = secondary_run.map(|r| r.model.as_str()).unwrap_or("");
        let ai2_suggestion = secondary_run
            .map(|r| r.suggested_decision.label())
            .unwrap_or("");
        let ai2_rationale = secondary_run.map(|r| r.reason.as_str()).unwrap_or("");
        let ai2_run_date = secondary_run
            .map(|r| format_ts_iso(r.created_at))
            .unwrap_or_default();

        let agreement = agreement_label(compute_dual_agreement(primary_run, secondary_run));
        let note_str = if include_notes {
            paper.user_note.as_deref().unwrap_or("")
        } else {
            ""
        };

        let mut row = vec![
            paper.covidence_id.as_deref().unwrap_or("").to_string(),
            paper.title.clone(),
            paper.authors.as_deref().unwrap_or("").to_string(),
            paper_export_year(paper).unwrap_or_default(),
            paper.journal.as_deref().unwrap_or("").to_string(),
            paper.doi.as_deref().unwrap_or("").to_string(),
            paper.file_path.clone(),
            decision_str.to_string(),
            exclusion_str.to_string(),
            paper.decision_updated_at.as_deref().unwrap_or("").to_string(),
            ai1_provider.to_string(),
            ai1_model.to_string(),
            ai1_suggestion.to_string(),
            ai1_rationale.to_string(),
            ai1_run_date,
            ai2_provider.to_string(),
            ai2_model.to_string(),
            ai2_suggestion.to_string(),
            ai2_rationale.to_string(),
            ai2_run_date,
            agreement,
            note_str.to_string(),
        ];

        for c in &ordered_criteria {
            let cell = assessments
                .iter()
                .find(|a| a.criterion_id == c.id)
                .map(|a| match c.kind {
                    CriterionKind::OneOf => a.matched_option.as_deref().unwrap_or(""),
                    CriterionKind::Inclusion | CriterionKind::Exclusion => {
                        a.verdict.display_for_kind(c.kind)
                    }
                })
                .unwrap_or("");
            row.push(cell.to_string());
        }
        wtr.write_record(&row)?;
    }

    let bytes = wtr
        .into_inner()
        .map_err(|e| crate::error::LocusError::Io(e.into_error()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Export all project papers using the rich decisions CSV format without separate dual-run rows.
pub fn export_project_csv(
    criteria: &[Criterion],
    papers: &[Paper],
    assessments_by_paper: &HashMap<String, Vec<CriterionAssessment>>,
    include_notes: bool,
) -> Result<String> {
    export_decisions_csv(
        criteria,
        papers,
        assessments_by_paper,
        &HashMap::new(),
        include_notes,
    )
}

/// Export one row per `(paper × screening_run × criterion_assessment)` for manuscript audit trails.
pub fn export_evidence_csv(
    criteria: &[Criterion],
    papers: &[Paper],
    runs_by_paper: &HashMap<String, Vec<ScreeningRun>>,
) -> Result<String> {
    let mut ordered_criteria: Vec<&Criterion> = criteria.iter().collect();
    ordered_criteria.sort_by_key(|c| c.position);
    let criteria_by_id: HashMap<&str, &Criterion> =
        ordered_criteria.iter().map(|c| (c.id.as_str(), *c)).collect();

    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record([
        "Covidence ID",
        "Title",
        "DOI",
        "Screener Slot",
        "Provider",
        "Model",
        "Run Date",
        "Criterion",
        "Criterion Kind",
        "Verdict",
        "Matched Option",
        "Quote",
        "Page",
        "Quote Verified",
        "Assessment Note",
    ])?;

    for paper in papers {
        let Some(runs) = runs_by_paper.get(&paper.id) else {
            continue;
        };
        let mut sorted_runs: Vec<&ScreeningRun> = runs.iter().collect();
        sorted_runs.sort_by_key(|r| match r.screener_slot {
            ScreenerSlot::Primary => 0,
            ScreenerSlot::Secondary => 1,
        });

        for run in sorted_runs {
            let run_date = format_ts_iso(run.created_at);
            let mut ordered_assessments: Vec<&CriterionAssessment> =
                run.assessments.iter().collect();
            ordered_assessments.sort_by_key(|a| {
                criteria_by_id
                    .get(a.criterion_id.as_str())
                    .map(|c| c.position)
                    .unwrap_or(i32::MAX)
            });

            for assessment in ordered_assessments {
                let crit = criteria_by_id.get(assessment.criterion_id.as_str()).copied();
                let (crit_title, crit_kind, verdict_str) = match crit {
                    Some(c) => (
                        c.title.as_str(),
                        c.kind.label(),
                        assessment.verdict.display_for_kind(c.kind),
                    ),
                    None => (
                        assessment.criterion_id.as_str(),
                        "Unknown",
                        assessment.verdict.label(),
                    ),
                };
                let quote = assessment
                    .citations
                    .iter()
                    .map(|c| single_line(&c.quote))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" | ");
                let page = assessment
                    .citations
                    .iter()
                    .map(|c| c.page.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let verified = if assessment.unverified
                    || !assessment.verified
                    || assessment.citations.iter().any(|c| !c.verified)
                {
                    "No"
                } else if assessment.citations.is_empty() {
                    "N/A"
                } else {
                    "Yes"
                };

                wtr.write_record([
                    paper.covidence_id.as_deref().unwrap_or(""),
                    paper.title.as_str(),
                    paper.doi.as_deref().unwrap_or(""),
                    slot_label(run.screener_slot),
                    run.provider.as_str(),
                    run.model.as_str(),
                    run_date.as_str(),
                    crit_title,
                    crit_kind,
                    verdict_str,
                    assessment.matched_option.as_deref().unwrap_or(""),
                    quote.as_str(),
                    page.as_str(),
                    verified,
                    assessment.note.as_str(),
                ])?;
            }
        }
    }

    let bytes = wtr
        .into_inner()
        .map_err(|e| crate::error::LocusError::Io(e.into_error()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Format a paste-ready Covidence screening note for a single paper.
pub fn export_covidence_note(
    project: &Project,
    criteria: &[Criterion],
    paper: &Paper,
    assessments: &[CriterionAssessment],
) -> String {
    let mut ordered_criteria: Vec<&Criterion> = criteria.iter().collect();
    ordered_criteria.sort_by_key(|c| c.position);

    let decision = paper
        .user_decision
        .map(|d| d.label())
        .unwrap_or("Undecided");
    let mut lines = Vec::new();
    lines.push(format!("Decision: {decision}"));

    if paper.user_decision == Some(Decision::Exclude)
        && let Some(primary) = primary_exclusion_reason(criteria, assessments, paper) {
            lines.push(format!("Primary exclusion reason: {}", primary.title));
        }

    if let Some(ref note) = paper.user_note {
        let trimmed = note.trim();
        if !trimmed.is_empty() {
            lines.push(format!("Reviewer note: {trimmed}"));
        }
    }

    lines.push(format!("Protocol: {}", project.name));
    lines.push(String::new());
    lines.push("Criteria:".to_string());

    for c in ordered_criteria {
        if let Some(a) = assessments.iter().find(|a| a.criterion_id == c.id) {
            let unverified_tag = if a.verified { "" } else { " [unverified]" };
            let verdict_label = match (c.kind, a.verdict, a.matched_option.as_deref()) {
                (CriterionKind::OneOf, CriterionVerdict::Met, Some(opt)) => {
                    format!("{} ({opt})", a.verdict.display_for_kind(c.kind))
                }
                _ => a.verdict.display_for_kind(c.kind).to_string(),
            };
            let mut entry = format!("- {}: {}{}", c.title, verdict_label, unverified_tag);
            if !a.note.trim().is_empty() {
                entry.push_str(&format!(" — {}", a.note.trim()));
            }
            lines.push(entry);
            for cit in &a.citations {
                lines.push(format!("  (p. {}) \"{}\"", cit.page, cit.quote));
            }
        } else {
            lines.push(format!("- {}: Not assessed", c.title));
        }
    }

    lines.join("\n")
}

/// Export selected papers as valid RIS records for Zotero, EndNote, and Rayyan.
pub fn export_project_ris(
    papers: &[Paper],
    filter: ExportPaperFilter,
    include_notes: bool,
) -> String {
    let selected = filter_papers(papers, filter);
    if selected.is_empty() {
        return String::new();
    }

    let mut records = Vec::with_capacity(selected.len());
    for paper in selected {
        let mut lines = Vec::new();
        lines.push("TY  - JOUR".to_string());
        lines.push(format!("TI  - {}", single_line(&paper_export_title(paper))));
        for author in paper_export_authors(paper) {
            lines.push(format!("AU  - {}", single_line(&author)));
        }
        if let Some(journal) = non_empty(paper.journal.as_deref()) {
            lines.push(format!("JO  - {}", single_line(journal)));
        }
        if let Some(year) = paper_export_year(paper) {
            lines.push(format!("PY  - {year}"));
        }
        if let Some(date) = paper_export_ris_date(paper) {
            lines.push(format!("DA  - {date}"));
        }
        if let Some(doi) = detect_paper_doi(paper, include_notes) {
            lines.push(format!("DO  - {doi}"));
        }
        if let Some(abs) = non_empty(paper.abstract_text.as_deref()) {
            lines.push(format!("AB  - {}", single_line(abs)));
        }
        if include_notes
            && let Some(note) = paper_export_note(paper) {
                lines.push(format!("N1  - {note}"));
            }
        lines.push("ER  - ".to_string());
        records.push(lines.join("\n"));
    }

    let mut out = records.join("\n\n");
    out.push('\n');
    out
}

/// Export selected papers as BibTeX `@article` entries with unique ASCII citekeys and LaTeX escaping.
pub fn export_project_bibtex(
    papers: &[Paper],
    filter: ExportPaperFilter,
    include_notes: bool,
) -> String {
    let selected = filter_papers(papers, filter);
    if selected.is_empty() {
        return String::new();
    }

    let mut used_keys: HashSet<String> = HashSet::new();
    let mut entries = Vec::with_capacity(selected.len());

    for paper in selected {
        let year = paper_export_year(paper);
        let authors = paper_export_authors(paper);
        let title = paper_export_title(paper);
        let citekey = unique_bibtex_key(paper, &authors, year.as_deref(), &title, &mut used_keys);

        let mut fields = Vec::new();
        if !authors.is_empty() {
            let joined = authors
                .iter()
                .map(|a| escape_latex(&single_line(a)))
                .collect::<Vec<_>>()
                .join(" and ");
            fields.push(format!("  author = {{{joined}}}"));
        }
        fields.push(format!("  title = {{{}}}", escape_latex(&single_line(&title))));
        if let Some(journal) = non_empty(paper.journal.as_deref()) {
            fields.push(format!(
                "  journal = {{{}}}",
                escape_latex(&single_line(journal))
            ));
        }
        if let Some(ref y) = year {
            fields.push(format!("  year = {{{y}}}"));
        }
        if let Some(doi) = detect_paper_doi(paper, include_notes) {
            fields.push(format!("  doi = {{{}}}", escape_latex(&doi)));
        }
        if include_notes
            && let Some(note) = paper_export_note(paper) {
                fields.push(format!("  note = {{{}}}", escape_latex(&note)));
            }

        entries.push(format!("@article{{{citekey},\n{}\n}}", fields.join(",\n")));
    }

    let mut out = entries.join("\n\n");
    out.push('\n');
    out
}

fn filter_papers(papers: &[Paper], filter: ExportPaperFilter) -> Vec<&Paper> {
    papers
        .iter()
        .filter(|p| match filter {
            ExportPaperFilter::IncludedOnly => p.user_decision == Some(Decision::Include),
            ExportPaperFilter::All => true,
        })
        .collect()
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn single_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn file_stem_str(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    Path::new(trimmed)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn paper_export_title(paper: &Paper) -> String {
    non_empty(paper.full_title.as_deref())
        .or_else(|| non_empty(Some(paper.title.as_str())))
        .map(str::to_string)
        .or_else(|| file_stem_str(&paper.file_path))
        .or_else(|| paper.original_file_name.as_deref().and_then(file_stem_str))
        .unwrap_or_else(|| "Untitled".to_string())
}

fn paper_export_authors(paper: &Paper) -> Vec<String> {
    let Some(raw) = non_empty(paper.authors.as_deref()) else {
        return Vec::new();
    };
    let split_by = |sep: char| -> Vec<String> {
        raw.split(sep)
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(str::to_string)
            .collect()
    };
    let parts = split_by(';');
    match parts.as_slice() {
        [only] if only.matches(',').count() >= 2 => split_by(','),
        _ => parts,
    }
}

fn extract_year(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_digit())
        .find(|run| run.len() == 4 && (run.starts_with("19") || run.starts_with("20")))
        .map(str::to_string)
}

fn paper_export_year(paper: &Paper) -> Option<String> {
    paper
        .published_date
        .as_deref()
        .and_then(extract_year)
        .or_else(|| paper.authors_year.as_deref().and_then(extract_year))
}

fn paper_export_ris_date(paper: &Paper) -> Option<String> {
    let raw = non_empty(paper.published_date.as_deref())?;
    let parts: Vec<&str> = raw
        .split(['-', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let year = parts.first()?;
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let month = parts.get(1).copied().unwrap_or("");
    let day = parts.get(2).copied().unwrap_or("");
    if !month.is_empty() && !day.is_empty() {
        Some(format!("{year}/{month}/{day}/"))
    } else if !month.is_empty() {
        Some(format!("{year}/{month}//"))
    } else {
        Some(format!("{year}///"))
    }
}

fn detect_paper_doi(paper: &Paper, include_notes: bool) -> Option<String> {
    if let Some(raw) = non_empty(paper.doi.as_deref()) {
        let mut doi = raw;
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
        if !doi.is_empty() {
            return Some(doi.to_string());
        }
    }
    let note = include_notes.then_some(paper.user_note.as_deref()).flatten();
    for candidate in [note, paper.full_title.as_deref(), Some(paper.title.as_str())]
        .into_iter()
        .flatten()
    {
        if let Some(doi) = find_doi(candidate) {
            return Some(doi);
        }
    }
    None
}

fn find_doi(text: &str) -> Option<String> {
    let mut start = 0;
    while let Some(offset) = text[start..].find("10.") {
        let abs = start + offset;
        let preceded_by_boundary = abs == 0
            || text[..abs].ends_with(|c: char| {
                c.is_whitespace() || matches!(c, '/' | ':' | '(' | '[' | '"' | '\'')
            });
        if preceded_by_boundary {
            let candidate = &text[abs..];
            let end = candidate
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '>' | ']' | '"' | '\''))
                .unwrap_or(candidate.len());
            let cleaned = candidate[..end].trim_end_matches(['.', ')']);
            if let Some((prefix, suffix)) = cleaned.split_once('/') {
                let registrant = prefix.strip_prefix("10.").unwrap_or("");
                if (4..=9).contains(&registrant.len())
                    && registrant.bytes().all(|b| b.is_ascii_digit())
                    && !suffix.is_empty()
                {
                    return Some(cleaned.to_string());
                }
            }
        }
        start = abs + 3;
    }
    None
}

fn paper_export_note(paper: &Paper) -> Option<String> {
    let decision = paper
        .user_decision
        .map(|d| format!("Decision: {}", d.label()));
    let note = non_empty(paper.user_note.as_deref()).map(single_line);
    match (decision, note) {
        (Some(d), Some(n)) => Some(format!("{d} | {n}")),
        (Some(d), None) => Some(d),
        (None, Some(n)) => Some(n),
        (None, None) => None,
    }
}

fn surname_token(author: &str) -> String {
    let (head, family_first) = match author.split_once(',') {
        Some((family, _)) => (family, true),
        None => (author, false),
    };
    let mut words: Vec<&str> = head.split_whitespace().collect();
    let is_initials = |word: &str| {
        let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
        (1..=3).contains(&letters.len()) && letters.iter().all(|c| c.is_uppercase())
    };
    let chosen = if words.len() > 1 && words.last().is_some_and(|w| is_initials(w)) {
        words.pop();
        words.join("")
    } else if family_first {
        words.join("")
    } else {
        words.last().copied().unwrap_or_default().to_string()
    };
    ascii_slug(&chosen)
}

fn ascii_slug(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn unique_bibtex_key(
    paper: &Paper,
    authors: &[String],
    year: Option<&str>,
    title: &str,
    used: &mut HashSet<String>,
) -> String {
    let author_part = authors
        .first()
        .map(|a| surname_token(a))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            paper
                .authors_year
                .as_deref()
                .and_then(|s| s.split(|c: char| !c.is_ascii_alphabetic()).find(|w| !w.is_empty()))
                .map(ascii_slug)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            title
                .split_whitespace()
                .map(ascii_slug)
                .find(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "paper".to_string());

    let base = match year {
        Some(y) => format!("{author_part}{y}"),
        None => author_part,
    };

    if used.insert(base.clone()) {
        return base;
    }
    for letter in b'b'..=b'z' {
        let candidate = format!("{base}{}", letter as char);
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    let mut n = 27usize;
    loop {
        let candidate = format!("{base}{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

fn escape_latex(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\textbackslash{}"),
            '&' => out.push_str("\\&"),
            '%' => out.push_str("\\%"),
            '$' => out.push_str("\\$"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CriterionKind, PaperStatus, VerifiedCitation};

    #[test]
    fn primary_exclusion_uses_first_failed_criterion_in_order() {
        let c1 = Criterion {
            id: "c1".into(),
            project_id: "p".into(),
            position: 0,
            title: "Population".into(),
            description: String::new(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        };
        let c2 = Criterion {
            id: "c2".into(),
            project_id: "p".into(),
            position: 1,
            title: "Study design".into(),
            description: String::new(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        };
        let c3 = Criterion {
            id: "c3".into(),
            project_id: "p".into(),
            position: 2,
            title: "Setting".into(),
            description: String::new(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        };
        let paper = Paper {
            id: "paper1".into(),
            project_id: "p".into(),
            title: "Study A".into(),
            file_path: "/tmp/a.pdf".into(),
            page_count: 5,
            status: PaperStatus::Ready,
            ai_suggestion: Some(Decision::Exclude),
            ai_reason: Some("Fails design and setting".into()),
            ai_primary_criterion_id: Some("c3".into()),
            user_decision: Some(Decision::Exclude),
            user_exclusion_criterion_id: Some("c2".into()),
            user_note: None,
            error_message: None,
            last_analyzed_at: None,
            created_at: 0,
            updated_at: 0,
            settled: false,
            pinned: false,
            authors_year: None,
            original_file_name: None,
            doi: None,
            covidence_id: None,
            abstract_text: None,
            decision_updated_at: None,
            authors: None,
            journal: None,
            published_date: None,
            full_title: None,
            exclusion_reason_cleared: false,
            position: 0,
        };
        let assessments = vec![
            CriterionAssessment {
                id: "a1".into(),
                paper_id: "paper1".into(),
                criterion_id: "c1".into(),
                verdict: CriterionVerdict::Met,
                matched_option: None,
                note: "Pediatric".into(),
                citations: vec![],
                verified: true,
                unverified_reason: None,
                unverified: false,
                verification_note: None,
                updated_at: 0,
            },
            CriterionAssessment {
                id: "a2".into(),
                paper_id: "paper1".into(),
                criterion_id: "c2".into(),
                verdict: CriterionVerdict::NotMet,
                matched_option: None,
                note: "Case report".into(),
                citations: vec![VerifiedCitation {
                    id: "cit1".into(),
                    chunk_id: "p1_c1".into(),
                    page: 1,
                    quote: "We present a case report".into(),
                    rects: vec![],
                    verified: true,
                }],
                verified: true,
                unverified_reason: None,
                unverified: false,
                verification_note: None,
                updated_at: 0,
            },
            CriterionAssessment {
                id: "a3".into(),
                paper_id: "paper1".into(),
                criterion_id: "c3".into(),
                verdict: CriterionVerdict::NotMet,
                matched_option: None,
                note: "Outpatient".into(),
                citations: vec![],
                verified: true,
                unverified_reason: None,
                unverified: false,
                verification_note: None,
                updated_at: 0,
            },
        ];

        // Human exclusion reason follows the reviewer's explicit criterion;
        // AI exclusion criterion remains separate and returns c2 (first failed in order).
        let unsorted = [c3.clone(), c1.clone(), c2.clone()];
        let ai_primary = ai_exclusion_criterion(&unsorted, &assessments, &paper).unwrap();
        assert_eq!(ai_primary.id, "c2");
        let primary = primary_exclusion_reason(&unsorted, &assessments, &paper).unwrap();
        assert_eq!(primary.id, "c2");

        // Undecided paper MUST return None for human primary exclusion reason.
        let mut undecided = paper.clone();
        undecided.user_decision = None;
        assert_eq!(primary_exclusion_reason(&unsorted, &assessments, &undecided), None);

        // Excluded paper whose criterion was deleted/missing MUST return None (no AI fallback!).
        let mut deleted_crit = paper.clone();
        deleted_crit.user_exclusion_criterion_id = Some("deleted".into());
        assert_eq!(primary_exclusion_reason(&unsorted, &assessments, &deleted_crit), None);

        let proj = Project {
            id: "p".into(),
            name: "Pediatric Review".into(),
            protocol_text: String::new(),
            created_at: 0,
            updated_at: 0,
            symbol: None,
            covidence_url: None,
            folder_path: None,
            hide_ai_until_decided: false,
        };
        let note = export_covidence_note(
            &proj,
            &[c1.clone(), c2.clone(), c3.clone()],
            &paper,
            &assessments,
        );
        assert!(note.contains("Primary exclusion reason: Study design"));
        assert!(note.contains("(p. 1) \"We present a case report\""));

        let mut map = HashMap::new();
        map.insert(paper.id.clone(), assessments);
        let csv = export_project_csv(&[c1, c2, c3], &[paper], &map, true).unwrap();
        assert!(csv.contains(
            ",Study A,,,,,/tmp/a.pdf,Exclude,Study design,,,,Exclude,Fails design and setting,,,,,,,,,Met,Not met,Not met"
        ));
    }

    #[test]
    fn csv_export_writes_matched_option_for_one_of_criteria() {
        let income = Criterion {
            id: "c_income".into(),
            project_id: "p".into(),
            position: 0,
            title: "Country income".into(),
            description: "World Bank income classification.".into(),
            kind: CriterionKind::OneOf,
            options: vec!["LMIC".into(), "HIC".into()],
            approved: true,
        };
        let disease = Criterion {
            id: "c_disease".into(),
            project_id: "p".into(),
            position: 1,
            title: "Disease".into(),
            description: "Diarrhea includes inflamed bowels.".into(),
            kind: CriterionKind::OneOf,
            options: vec!["Diarrhea".into(), "Pneumonia".into()],
            approved: true,
        };
        let rct = Criterion {
            id: "c_rct".into(),
            project_id: "p".into(),
            position: 2,
            title: "RCT".into(),
            description: String::new(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        };

        let make_paper = |id: &str, title: &str, decision: Option<Decision>| Paper {
            id: id.into(),
            project_id: "p".into(),
            title: title.into(),
            file_path: format!("/tmp/{id}.pdf"),
            page_count: 4,
            status: PaperStatus::Ready,
            ai_suggestion: decision,
            ai_reason: None,
            ai_primary_criterion_id: None,
            user_decision: decision,
            user_exclusion_criterion_id: None,
            user_note: None,
            error_message: None,
            last_analyzed_at: None,
            created_at: 0,
            updated_at: 0,
            settled: false,
            pinned: false,
            authors_year: None,
            original_file_name: None,
            doi: None,
            covidence_id: None,
            abstract_text: None,
            decision_updated_at: None,
            authors: None,
            journal: None,
            published_date: None,
            full_title: None,
            exclusion_reason_cleared: false,
            position: 0,
        };
        let p1 = make_paper("p1", "Included Study", Some(Decision::Include));
        let mut p2 = make_paper("p2", "Asthma Study", Some(Decision::Exclude));
        p2.user_exclusion_criterion_id = Some("c_disease".into());
        let p3 = make_paper("p3", "Unscreened Study", None);

        let mut map = HashMap::new();
        map.insert(
            p1.id.clone(),
            vec![
                CriterionAssessment::new("p1", "c_income", CriterionVerdict::Met, "Kenya", vec![], None)
                    .with_matched_option(Some("LMIC".into())),
                CriterionAssessment::new("p1", "c_disease", CriterionVerdict::Met, "Diarrhea", vec![], None)
                    .with_matched_option(Some("Diarrhea".into())),
                CriterionAssessment::new("p1", "c_rct", CriterionVerdict::Met, "RCT", vec![], None),
            ],
        );
        map.insert(
            p2.id.clone(),
            vec![
                CriterionAssessment::new("p2", "c_income", CriterionVerdict::Met, "USA", vec![], None)
                    .with_matched_option(Some("HIC".into())),
                CriterionAssessment::new("p2", "c_disease", CriterionVerdict::NotMet, "Asthma", vec![], None),
                CriterionAssessment::new("p2", "c_rct", CriterionVerdict::Met, "RCT", vec![], None),
            ],
        );

        let csv = export_project_csv(&[income.clone(), disease.clone(), rct.clone()], &[p1.clone(), p2, p3], &map, true).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "Covidence ID,Title,Authors,Year,Journal,DOI,File Path,Human Decision,Primary Exclusion Reason,Decision Timestamp,AI 1 Provider,AI 1 Model,AI 1 Suggestion,AI 1 Rationale,AI 1 Run Date,AI 2 Provider,AI 2 Model,AI 2 Suggestion,AI 2 Rationale,AI 2 Run Date,AI Agreement,Reviewer Note,Country income,Disease,RCT"
        );
        assert_eq!(
            lines[1],
            ",Included Study,,,,,/tmp/p1.pdf,Include,,,,,Include,,,,,,,,,,LMIC,Diarrhea,Met"
        );
        assert_eq!(
            lines[2],
            ",Asthma Study,,,,,/tmp/p2.pdf,Exclude,Disease,,,,Exclude,,,,,,,,,,HIC,,Met"
        );
        assert_eq!(
            lines[3],
            ",Unscreened Study,,,,,/tmp/p3.pdf,Undecided,,,,,,,,,,,,,,,,,",
        );

        let proj = Project {
            id: "p".into(),
            name: "Global Child Health".into(),
            protocol_text: String::new(),
            created_at: 0,
            updated_at: 0,
            symbol: None,
            covidence_url: None,
            folder_path: None,
            hide_ai_until_decided: false,
        };
        let note = export_covidence_note(&proj, &[income, disease, rct], &p1, &map["p1"]);
        assert!(note.contains("- Country income: Met (LMIC) — Kenya"));
        assert!(note.contains("- Disease: Met (Diarrhea) — Diarrhea"));
    }

    fn test_paper(id: &str, title: &str, decision: Option<Decision>) -> Paper {
        Paper {
            id: id.into(),
            project_id: "p".into(),
            title: title.into(),
            file_path: format!("/tmp/{id}.pdf"),
            page_count: 5,
            status: PaperStatus::Ready,
            ai_suggestion: decision,
            ai_reason: None,
            ai_primary_criterion_id: None,
            user_decision: decision,
            user_exclusion_criterion_id: None,
            user_note: None,
            error_message: None,
            last_analyzed_at: None,
            created_at: 0,
            updated_at: 0,
            settled: false,
            pinned: false,
            authors_year: None,
            full_title: None,
            authors: None,
            journal: None,
            published_date: None,
            original_file_name: None,
            doi: None,
            covidence_id: None,
            abstract_text: None,
            decision_updated_at: None,
            exclusion_reason_cleared: false,
            position: 0,
        }
    }

    #[test]
    fn prisma_summary_counts_sorts_ties_and_falls_back_to_unspecified() {
        let make_c = |id: &str, pos: i32, title: &str| Criterion {
            id: id.into(),
            project_id: "p".into(),
            position: pos,
            title: title.into(),
            description: String::new(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        };
        let c_pop = make_c("c_pop", 0, "Wrong population");
        let c_design = make_c("c_design", 1, "Wrong design");
        let c_out = make_c("c_out", 2, "Wrong outcome");
        let criteria = vec![c_pop, c_design, c_out];

        let p_inc = test_paper("p1", "Inc", Some(Decision::Include));
        let mut p_ex1 = test_paper("p2", "Ex1", Some(Decision::Exclude));
        p_ex1.user_exclusion_criterion_id = Some("c_out".into());
        let mut p_ex2 = test_paper("p3", "Ex2", Some(Decision::Exclude));
        p_ex2.user_exclusion_criterion_id = Some("c_design".into());
        let mut p_ex3 = test_paper("p4", "Ex3", Some(Decision::Exclude));
        p_ex3.user_exclusion_criterion_id = Some("c_out".into());
        let mut p_ex4 = test_paper("p5", "Ex4", Some(Decision::Exclude));
        p_ex4.user_exclusion_criterion_id = Some("c_pop".into());
        let p_ex_unspec = test_paper("p6", "Ex5", Some(Decision::Exclude));
        let p_unsure = test_paper("p7", "Uns", Some(Decision::Unsure));
        let p_pend = test_paper("p8", "Pen", None);

        let papers = vec![p_inc, p_ex1, p_ex2, p_ex3, p_ex4, p_ex_unspec, p_unsure, p_pend];
        let mut assessments = HashMap::new();
        assessments.insert(
            "p4".to_string(),
            vec![CriterionAssessment::new(
                "p4",
                "c_pop",
                CriterionVerdict::NotMet,
                "",
                vec![],
                None,
            )],
        );

        let summary = compute_prisma_summary(&criteria, &papers, &assessments);
        assert_eq!(summary.total_papers, 8);
        assert_eq!(summary.assessed, 7);
        assert_eq!(summary.included, 1);
        assert_eq!(summary.excluded, 5);
        assert_eq!(summary.unsure, 1);
        assert_eq!(summary.pending, 1);
        assert_eq!(
            summary.exclusion_reasons,
            vec![
                ExclusionReasonCount {
                    reason: "Wrong outcome".into(),
                    count: 2,
                },
                ExclusionReasonCount {
                    reason: "Unspecified reason".into(),
                    count: 1,
                },
                ExclusionReasonCount {
                    reason: "Wrong design".into(),
                    count: 1,
                },
                ExclusionReasonCount {
                    reason: "Wrong population".into(),
                    count: 1,
                },
            ]
        );

        let text = summary.to_plain_text("Pediatric Sepsis");
        assert!(text.contains("PRISMA 2020 Screening Summary: Pediatric Sepsis"));
        assert!(text.contains("Reports sought for retrieval: 8"));
        assert!(text.contains("Reports not retrieved: 0"));
        assert!(text.contains("Reports assessed for eligibility: 7"));
        assert!(text.contains("Included: 1"));
        assert!(text.contains("Excluded: 5"));
        assert!(text.contains("Unsure: 1"));
        assert!(text.contains("Pending: 1"));
        assert!(text.contains("- Wrong outcome: 2"));
        assert!(text.contains("- Unspecified reason: 1"));
    }

    #[test]
    fn ris_export_filters_formats_and_round_trips_through_parse_ris() {
        let mut inc = test_paper("p1", "Short", Some(Decision::Include));
        inc.full_title = Some("Randomized trial of zinc".into());
        inc.authors = Some("Lindholm, Erik; Okafor, Ada; Patel, Dev".into());
        inc.journal = Some("Lancet".into());
        inc.published_date = Some("2024-03-15".into());
        inc.doi = Some("10.1016/S0140-6736(24)00001-2".into());
        inc.abstract_text = Some("Zinc reduced duration.".into());
        inc.user_note = Some("Strong RCT.".into());

        let mut exc = test_paper("p2", "", Some(Decision::Exclude));
        exc.file_path = "/tmp/fallback_study.pdf".into();
        exc.authors = Some("Smith, John".into());
        exc.authors_year = Some("Smith, 2023".into());

        let ris_included = export_project_ris(&[inc.clone(), exc.clone()], ExportPaperFilter::IncludedOnly, true);
        assert!(ris_included.contains("TY  - JOUR"));
        assert!(ris_included.contains("TI  - Randomized trial of zinc"));
        assert!(ris_included.contains("AU  - Lindholm, Erik"));
        assert!(ris_included.contains("AU  - Okafor, Ada"));
        assert!(ris_included.contains("AU  - Patel, Dev"));
        assert!(ris_included.contains("JO  - Lancet"));
        assert!(ris_included.contains("PY  - 2024"));
        assert!(ris_included.contains("DA  - 2024/03/15/"));
        assert!(ris_included.contains("DO  - 10.1016/S0140-6736(24)00001-2"));
        assert!(ris_included.contains("AB  - Zinc reduced duration."));
        assert!(ris_included.contains("N1  - Decision: Include | Strong RCT."));
        assert!(ris_included.contains("ER  - "));
        assert!(!ris_included.contains("fallback_study"));

        let parsed = crate::import_covidence::parse_ris(&ris_included);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, "Randomized trial of zinc");
        assert_eq!(parsed[0].doi.as_deref(), Some("10.1016/S0140-6736(24)00001-2"));
        assert_eq!(parsed[0].authors_year.as_deref(), Some("Lindholm et al., 2024"));
        assert_eq!(parsed[0].abstract_text.as_deref(), Some("Zinc reduced duration."));

        let ris_no_notes = export_project_ris(&[inc.clone()], ExportPaperFilter::All, false);
        assert!(!ris_no_notes.contains("N1  -"));
        assert!(!ris_no_notes.contains("Strong RCT"));

        let ris_all = export_project_ris(&[inc, exc], ExportPaperFilter::All, true);
        let parsed_all = crate::import_covidence::parse_ris(&ris_all);
        assert_eq!(parsed_all.len(), 2);
        assert_eq!(parsed_all[1].title, "fallback_study");
        assert_eq!(parsed_all[1].authors_year.as_deref(), Some("Smith, 2023"));
    }

    #[test]
    fn bibtex_export_disambiguates_citekeys_and_escapes_latex() {
        let mut p1 = test_paper("p1", "Air & Water: 50% $100 #1 _raw {x}", Some(Decision::Include));
        p1.authors = Some("Lindholm, Erik; Okafor, Ada".into());
        p1.journal = Some("Health & Environment".into());
        p1.published_date = Some("2024".into());
        p1.user_note = Some("PRIVATE_NOTE".into());

        let mut p2 = test_paper("p2", "Second Study", Some(Decision::Include));
        p2.authors = Some("Lindholm, Erik".into());
        p2.published_date = Some("2024-06".into());

        let mut p3 = test_paper("p3", "Third Study", Some(Decision::Exclude));
        p3.authors = Some("Lindholm, Erik".into());
        p3.published_date = Some("2024".into());

        let bib_inc = export_project_bibtex(&[p1.clone(), p2.clone(), p3.clone()], ExportPaperFilter::IncludedOnly, true);
        assert!(bib_inc.contains("@article{lindholm2024,"));
        assert!(bib_inc.contains("@article{lindholm2024b,"));
        assert!(!bib_inc.contains("lindholm2024c"));
        assert!(bib_inc.contains("author = {Lindholm, Erik and Okafor, Ada}"));
        assert!(bib_inc.contains("title = {Air \\& Water: 50\\% \\$100 \\#1 \\_raw \\{x\\}}"));
        assert!(bib_inc.contains("journal = {Health \\& Environment}"));
        assert!(bib_inc.contains("year = {2024}"));
        assert!(bib_inc.contains("PRIVATE\\_NOTE"));
        assert!(!bib_inc.contains("Third Study"));

        let bib_no_notes = export_project_bibtex(&[p1.clone()], ExportPaperFilter::All, false);
        assert!(!bib_no_notes.contains("note ="));
        assert!(!bib_no_notes.contains("PRIVATE"));

        let bib_all = export_project_bibtex(&[p1, p2, p3], ExportPaperFilter::All, true);
        assert!(bib_all.contains("@article{lindholm2024c,"));
    }

    #[test]
    fn exclusion_criterion_verdicts_never_read_backwards_in_exports() {
        let animal = Criterion {
            id: "c_excl".into(),
            project_id: "p".into(),
            position: 0,
            title: "Animal study".into(),
            description: String::new(),
            kind: CriterionKind::Exclusion,
            options: vec![],
            approved: true,
        };
        let p_pass = test_paper("p1", "Human trial", Some(Decision::Include));
        let mut p_fail = test_paper("p2", "Mouse trial", Some(Decision::Exclude));
        p_fail.user_exclusion_criterion_id = Some("c_excl".into());
        let p_unclear = test_paper("p3", "Unclear trial", None);

        let a_pass = CriterionAssessment::new("p1", "c_excl", CriterionVerdict::Met, "Humans", vec![], None);
        let a_fail = CriterionAssessment::new("p2", "c_excl", CriterionVerdict::NotMet, "Mice", vec![], None);
        let a_unclear = CriterionAssessment::new("p3", "c_excl", CriterionVerdict::Unclear, "?", vec![], None);

        let map = HashMap::from([
            ("p1".into(), vec![a_pass.clone()]),
            ("p2".into(), vec![a_fail.clone()]),
            ("p3".into(), vec![a_unclear.clone()]),
        ]);
        let run1 = ScreeningRun {
            id: "r1".into(),
            paper_id: "p2".into(),
            screener_slot: ScreenerSlot::Primary,
            provider: "claude".into(),
            model: "sonnet".into(),
            suggested_decision: Decision::Exclude,
            reason: "Mouse study".into(),
            primary_criterion_id: Some("c_excl".into()),
            assessments: vec![a_fail.clone()],
            input_tokens: 100,
            output_tokens: 20,
            cost_usd: None,
            duration_ms: 500,
            created_at: 1_760_000_000_000,
        };
        let runs = HashMap::from([("p2".into(), vec![run1])]);

        let csv = export_decisions_csv(std::slice::from_ref(&animal), &[p_pass.clone(), p_fail, p_unclear], &map, &runs, true).unwrap();
        let mut rdr = csv::Reader::from_reader(csv.as_bytes());
        let headers = rdr.headers().unwrap().clone();
        assert_eq!(headers.iter().next_back(), Some("Animal study (Exclusion)"));
        let rows: Vec<_> = rdr.records().map(|r| r.unwrap()).collect();
        assert_eq!(rows[0].iter().next_back(), Some("Does not apply"));
        assert_eq!(rows[1].iter().next_back(), Some("Applies"));
        assert_eq!(rows[2].iter().next_back(), Some("Unclear"));
        assert_eq!(rows[2].get(8), Some("")); // Undecided has blank Primary Exclusion Reason

        let ev = export_evidence_csv(std::slice::from_ref(&animal), std::slice::from_ref(&p_pass), &HashMap::new()).unwrap();
        assert_eq!(ev.lines().count(), 1);
        let ev2 = export_evidence_csv(std::slice::from_ref(&animal), &[test_paper("p2", "Mouse trial", Some(Decision::Exclude))], &runs).unwrap();
        assert!(ev2.contains("AI 1,claude,sonnet"));
        assert!(ev2.contains("Animal study,Exclusion,Applies"));

        let proj = Project {
            id: "p".into(),
            name: "Review".into(),
            protocol_text: String::new(),
            created_at: 0,
            updated_at: 0,
            symbol: None,
            covidence_url: None,
            folder_path: None,
            hide_ai_until_decided: false,
        };
        let note = export_covidence_note(&proj, &[animal], &p_pass, &[a_pass]);
        assert!(note.contains("- Animal study: Does not apply — Humans"));
    }
}
