//! Accuracy check of AI suggestions against papers the reviewer already decided.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::export::ai_exclusion_criterion;
use crate::models::{Criterion, CriterionAssessment, CriterionVerdict, Decision, Paper};

/// Compares papers that have both a reviewer decision and an AI suggestion.
///
/// `evaluated_count` covers papers where both sides chose Include or Exclude, and always
/// equals `agreement_count + missed_includes.len() + false_includes.len()`. Papers where
/// either side said Unsure are in `unsure_count` instead.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalibrationReport {
    pub evaluated_count: usize,
    pub agreement_count: usize,
    /// Fraction from 0.0 to 1.0, or `None` when no paper could be evaluated.
    pub agreement_rate: Option<f64>,
    pub missed_includes: Vec<MissedInclude>,
    /// IDs of papers the reviewer excluded and the AI suggested including.
    pub false_includes: Vec<String>,
    pub unsure_count: usize,
    /// The part of `unsure_count` where only one side said Unsure.
    pub unsure_disagreements: usize,
    /// Criteria with at least one conflict, in protocol order.
    pub criterion_drifts: Vec<CriterionDrift>,
    /// 2x2 confusion counts over `evaluated_count` (where both reviewer and AI chose Include or Exclude).
    #[serde(default)]
    pub human_include_ai_include: usize,
    #[serde(default)]
    pub human_include_ai_exclude: usize,
    #[serde(default)]
    pub human_exclude_ai_include: usize,
    #[serde(default)]
    pub human_exclude_ai_exclude: usize,
    /// Number of human-included papers (among `evaluated_count`) that the AI also suggested including.
    #[serde(default)]
    pub ai_included_of_human_included: usize,
    /// Total human-included papers (among `evaluated_count`).
    #[serde(default)]
    pub human_included_total: usize,
    /// Sensitivity / recall on human-included papers, or `None` when `human_included_total == 0`.
    #[serde(default)]
    pub sensitivity: Option<f64>,
}

impl CalibrationReport {
    /// Headline sensitivity summary for the Calibration view.
    pub fn recall_summary(&self) -> Option<String> {
        (self.human_included_total > 0).then(|| {
            format!(
                "AI flagged {} of {} papers you included",
                self.ai_included_of_human_included, self.human_included_total
            )
        })
    }
}

/// A paper the reviewer included and the AI would have excluded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissedInclude {
    pub paper_id: String,
    pub paper_title: String,
    pub ai_reason: Option<String>,
    /// The criterion the AI excluded on, if it named or failed one that still exists.
    pub failed_criterion: Option<Criterion>,
}

/// How often the AI's verdict on one criterion conflicts with the reviewer's decision,
/// counted over the evaluated papers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriterionDrift {
    pub criterion_id: String,
    pub criterion_title: String,
    /// The AI failed this criterion on papers the reviewer included.
    pub too_strict_count: usize,
    /// The AI passed this criterion on papers the reviewer excluded because of it.
    pub too_lenient_count: usize,
}

pub fn compute_calibration_report(
    criteria: &[Criterion],
    papers: &[Paper],
    assessments_by_paper: &HashMap<String, Vec<CriterionAssessment>>,
) -> CalibrationReport {
    let assessments_of = |paper: &Paper| {
        assessments_by_paper
            .get(&paper.id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    };

    let mut ordered: Vec<&Criterion> = criteria.iter().collect();
    ordered.sort_by_key(|c| c.position);
    let mut drifts: Vec<CriterionDrift> = ordered
        .into_iter()
        .map(|c| CriterionDrift {
            criterion_id: c.id.clone(),
            criterion_title: c.title.clone(),
            too_strict_count: 0,
            too_lenient_count: 0,
        })
        .collect();

    let mut agreement_count = 0;
    let mut human_include_ai_include = 0;
    let mut human_exclude_ai_exclude = 0;
    let mut missed_includes = Vec::new();
    let mut false_includes = Vec::new();
    let mut unsure_count = 0;
    let mut unsure_disagreements = 0;

    for paper in papers {
        let (Some(reviewer), Some(ai)) = (paper.user_decision, paper.ai_suggestion) else {
            continue;
        };
        match (reviewer, ai) {
            (Decision::Unsure, _) | (_, Decision::Unsure) => {
                unsure_count += 1;
                unsure_disagreements += usize::from(reviewer != ai);
                continue;
            }
            (Decision::Include, Decision::Include) => {
                agreement_count += 1;
                human_include_ai_include += 1;
            }
            (Decision::Exclude, Decision::Exclude) => {
                agreement_count += 1;
                human_exclude_ai_exclude += 1;
            }
            (Decision::Include, Decision::Exclude) => missed_includes.push(MissedInclude {
                paper_id: paper.id.clone(),
                paper_title: paper.title.clone(),
                ai_reason: paper.ai_reason.clone(),
                failed_criterion: ai_exclusion_criterion(criteria, assessments_of(paper), paper)
                    .cloned(),
            }),
            (Decision::Exclude, Decision::Include) => false_includes.push(paper.id.clone()),
        }

        for assessment in assessments_of(paper) {
            let Some(drift) = drifts
                .iter_mut()
                .find(|d| d.criterion_id == assessment.criterion_id)
            else {
                continue;
            };
            let ai_failed = assessment.verdict == CriterionVerdict::NotMet;
            let ai_passed = matches!(
                assessment.verdict,
                CriterionVerdict::Met | CriterionVerdict::NotApplicable
            );
            let reviewer_failed = reviewer == Decision::Exclude
                && paper.user_exclusion_criterion_id.as_ref() == Some(&assessment.criterion_id);
            drift.too_strict_count += usize::from(ai_failed && reviewer == Decision::Include);
            drift.too_lenient_count += usize::from(ai_passed && reviewer_failed);
        }
    }

    drifts.retain(|d| d.too_strict_count + d.too_lenient_count > 0);
    let human_include_ai_exclude = missed_includes.len();
    let human_exclude_ai_include = false_includes.len();
    let human_included_total = human_include_ai_include + human_include_ai_exclude;
    let ai_included_of_human_included = human_include_ai_include;
    let evaluated_count = agreement_count + human_include_ai_exclude + human_exclude_ai_include;
    CalibrationReport {
        evaluated_count,
        agreement_count,
        agreement_rate: (evaluated_count > 0)
            .then(|| agreement_count as f64 / evaluated_count as f64),
        missed_includes,
        false_includes,
        unsure_count,
        unsure_disagreements,
        criterion_drifts: drifts,
        human_include_ai_include,
        human_include_ai_exclude,
        human_exclude_ai_include,
        human_exclude_ai_exclude,
        ai_included_of_human_included,
        human_included_total,
        sensitivity: (human_included_total > 0)
            .then(|| ai_included_of_human_included as f64 / human_included_total as f64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CriterionKind, PaperStatus};

    fn criterion(id: &str, position: i32) -> Criterion {
        Criterion {
            id: id.into(),
            project_id: "p".into(),
            position,
            title: format!("Title {id}"),
            description: String::new(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        }
    }

    fn paper(id: &str, reviewer: Option<Decision>, ai: Option<Decision>) -> Paper {
        Paper {
            id: id.into(),
            project_id: "p".into(),
            title: format!("Paper {id}"),
            file_path: String::new(),
            page_count: 1,
            status: PaperStatus::Ready,
            ai_suggestion: ai,
            ai_reason: Some(format!("Reason {id}")),
            ai_primary_criterion_id: None,
            user_decision: reviewer,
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
        }
    }

    #[test]
    fn reports_missed_includes_and_keeps_unsure_out_of_the_rate() {
        use CriterionVerdict::{Met, NotMet};
        use Decision::{Exclude, Include, Unsure};
        let criteria = [criterion("c2", 1), criterion("c1", 0), criterion("c3", 2)];

        let mut missed = paper("missed", Some(Include), Some(Exclude));
        missed.ai_primary_criterion_id = Some("c3".into());
        // A criterion left over from an earlier Exclude must not be blamed on the AI.
        missed.user_exclusion_criterion_id = Some("c1".into());
        let mut false_include = paper("false", Some(Exclude), Some(Include));
        false_include.user_exclusion_criterion_id = Some("c1".into());

        let papers = [
            missed,
            false_include,
            paper("both-in", Some(Include), Some(Include)),
            paper("both-out", Some(Exclude), Some(Exclude)),
            paper("ai-unsure", Some(Include), Some(Unsure)),
            paper("user-unsure", Some(Unsure), Some(Exclude)),
            paper("both-unsure", Some(Unsure), Some(Unsure)),
            paper("no-ai", Some(Include), None),
            paper("no-reviewer", None, Some(Exclude)),
        ];
        let assess = |p: &str, verdicts: &[(&str, CriterionVerdict)]| {
            let list = verdicts
                .iter()
                .map(|(c, v)| CriterionAssessment::new(p, c, *v, "", vec![], None))
                .collect::<Vec<_>>();
            (p.to_string(), list)
        };
        let assessments = HashMap::from([
            assess("missed", &[("c1", Met), ("c3", NotMet), ("c2", NotMet)]),
            assess("false", &[("c1", Met), ("c2", Met), ("c3", Met)]),
            assess("both-out", &[("c1", NotMet)]),
            assess("ai-unsure", &[("c1", NotMet)]),
        ]);

        let report = compute_calibration_report(&criteria, &papers, &assessments);

        assert_eq!(report.evaluated_count, 4);
        assert_eq!(report.agreement_count, 2);
        assert_eq!(report.agreement_rate, Some(0.5));
        assert_eq!(report.human_include_ai_include, 1);
        assert_eq!(report.human_include_ai_exclude, 1);
        assert_eq!(report.human_exclude_ai_include, 1);
        assert_eq!(report.human_exclude_ai_exclude, 1);
        assert_eq!(report.ai_included_of_human_included, 1);
        assert_eq!(report.human_included_total, 2);
        assert_eq!(report.sensitivity, Some(0.5));
        assert_eq!(
            report.recall_summary().as_deref(),
            Some("AI flagged 1 of 2 papers you included")
        );
        assert_eq!(
            report.missed_includes,
            [MissedInclude {
                paper_id: "missed".into(),
                paper_title: "Paper missed".into(),
                ai_reason: Some("Reason missed".into()),
                failed_criterion: Some(criterion("c2", 1)),
            }]
        );
        assert_eq!(report.false_includes, ["false"]);
        assert_eq!(report.unsure_count, 3);
        assert_eq!(report.unsure_disagreements, 2);
        let drifts: Vec<_> = report
            .criterion_drifts
            .iter()
            .map(|d| {
                (
                    d.criterion_id.as_str(),
                    d.too_strict_count,
                    d.too_lenient_count,
                )
            })
            .collect();
        assert_eq!(drifts, [("c1", 0, 1), ("c2", 1, 0), ("c3", 1, 0)]);
    }

    #[test]
    fn has_no_agreement_rate_without_evaluated_papers() {
        let papers = [paper("a", Some(Decision::Unsure), Some(Decision::Include))];
        let report = compute_calibration_report(&[], &papers, &HashMap::new());
        assert_eq!(report.evaluated_count, 0);
        assert_eq!(report.agreement_rate, None);
        assert_eq!(report.human_included_total, 0);
        assert_eq!(report.ai_included_of_human_included, 0);
        assert_eq!(report.sensitivity, None);
        assert_eq!(report.recall_summary(), None);
    }
}
