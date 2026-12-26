//! Two independent AI screeners per paper: their stored runs and where they disagree.

use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};

use crate::error::{LocusError, Result};
use crate::models::{Criterion, CriterionAssessment, CriterionVerdict, Decision};
use crate::store::{LocusStore, invalid_column};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DualViewLens {
    #[default]
    Both,
    Primary,
    Secondary,
}

impl DualViewLens {
    pub fn index(&self) -> usize {
        match self {
            Self::Both => 0,
            Self::Primary => 1,
            Self::Secondary => 2,
        }
    }

    pub fn step(self, dir: i8) -> Option<Self> {
        let next = match dir.cmp(&0) {
            std::cmp::Ordering::Less => self.index().checked_sub(1)?,
            std::cmp::Ordering::Greater => self.index().checked_add(1)?,
            std::cmp::Ordering::Equal => return None,
        };
        match next {
            0 => Some(Self::Both),
            1 => Some(Self::Primary),
            2 => Some(Self::Secondary),
            _ => None,
        }
    }

    pub fn slot(self) -> Option<ScreenerSlot> {
        match self {
            Self::Both => None,
            Self::Primary => Some(ScreenerSlot::Primary),
            Self::Secondary => Some(ScreenerSlot::Secondary),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenerSlot {
    Primary,
    Secondary,
}

impl ScreenerSlot {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
        }
    }

    pub fn from_db(s: &str) -> Option<Self> {
        match s {
            "primary" => Some(Self::Primary),
            "secondary" => Some(Self::Secondary),
            _ => None,
        }
    }
}

/// One screener's complete result for one paper. A paper holds at most one run per slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreeningRun {
    pub id: String,
    pub paper_id: String,
    pub screener_slot: ScreenerSlot,
    pub provider: String,
    pub model: String,
    pub suggested_decision: Decision,
    pub reason: String,
    pub primary_criterion_id: Option<String>,
    pub assessments: Vec<CriterionAssessment>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// `None` when the provider reports no price, as subscription plans do.
    pub cost_usd: Option<f64>,
    pub duration_ms: u64,
    pub created_at: i64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DualAgreementStatus {
    /// Neither screener has finished.
    NoDualRun,
    /// Exactly one screener has finished, in either slot.
    PendingSecond,
    Agreed(Decision),
    Disagreed {
        primary: Decision,
        secondary: Decision,
    },
}

/// A criterion on which the two runs differ. `None` means that run did not assess it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriterionDiff {
    pub criterion_id: String,
    pub criterion_title: String,
    pub primary: Option<CriterionVerdict>,
    pub secondary: Option<CriterionVerdict>,
}

pub fn compute_dual_agreement(
    primary: Option<&ScreeningRun>,
    secondary: Option<&ScreeningRun>,
) -> DualAgreementStatus {
    match (primary, secondary) {
        (None, None) => DualAgreementStatus::NoDualRun,
        (Some(_), None) | (None, Some(_)) => DualAgreementStatus::PendingSecond,
        (Some(p), Some(s)) if p.suggested_decision == s.suggested_decision => {
            DualAgreementStatus::Agreed(p.suggested_decision)
        }
        (Some(p), Some(s)) => DualAgreementStatus::Disagreed {
            primary: p.suggested_decision,
            secondary: s.suggested_decision,
        },
    }
}

/// One criterion side-by-side from two independent screening runs, in protocol order.
#[derive(Clone, Debug, PartialEq)]
pub struct DualComparisonRow {
    pub criterion_id: String,
    pub criterion_title: String,
    pub criterion: Criterion,
    pub primary: Option<CriterionAssessment>,
    pub secondary: Option<CriterionAssessment>,
    /// True when the two runs disagree on verdict, matched option, or presence.
    pub differs: bool,
}

fn normalized_option(assessment: Option<&CriterionAssessment>) -> Option<&str> {
    assessment
        .and_then(|a| a.matched_option.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Whether two assessments for the same criterion disagree on presence, verdict,
/// or trimmed `matched_option`.
pub fn assessment_differs(
    primary: Option<&CriterionAssessment>,
    secondary: Option<&CriterionAssessment>,
) -> bool {
    match (primary, secondary) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(p), Some(s)) => {
            p.verdict != s.verdict || normalized_option(Some(p)) != normalized_option(Some(s))
        }
    }
}

/// Per-criterion comparison rows from both saved screening runs, in protocol order.
/// Rows differ when either `verdict` or `matched_option` differs.
pub fn compare_screening_runs(
    criteria: &[Criterion],
    primary: &ScreeningRun,
    secondary: &ScreeningRun,
) -> Vec<DualComparisonRow> {
    let find = |run: &ScreeningRun, criterion: &Criterion| {
        run.assessments
            .iter()
            .find(|a| a.criterion_id == criterion.id)
            .cloned()
    };
    let mut ordered: Vec<&Criterion> = criteria.iter().collect();
    ordered.sort_by_key(|c| c.position);
    ordered
        .into_iter()
        .map(|c| {
            let p = find(primary, c);
            let s = find(secondary, c);
            let differs = assessment_differs(p.as_ref(), s.as_ref());
            DualComparisonRow {
                criterion_id: c.id.clone(),
                criterion_title: c.title.clone(),
                criterion: c.clone(),
                primary: p,
                secondary: s,
                differs,
            }
        })
        .collect()
}

/// The criteria on which two runs reached different verdicts, in protocol order.
/// Criteria with equal verdicts are omitted.
pub fn paper_criterion_diffs(
    criteria: &[Criterion],
    primary: &ScreeningRun,
    secondary: &ScreeningRun,
) -> Vec<CriterionDiff> {
    let verdict = |run: &ScreeningRun, criterion: &Criterion| {
        run.assessments
            .iter()
            .find(|a| a.criterion_id == criterion.id)
            .map(|a| a.verdict)
    };
    let mut ordered: Vec<&Criterion> = criteria.iter().collect();
    ordered.sort_by_key(|c| c.position);
    ordered
        .into_iter()
        .map(|c| CriterionDiff {
            criterion_id: c.id.clone(),
            criterion_title: c.title.clone(),
            primary: verdict(primary, c),
            secondary: verdict(secondary, c),
        })
        .filter(|d| d.primary != d.secondary)
        .collect()
}

impl LocusStore {
    /// Store a run, replacing any earlier run in the same slot of the same paper.
    pub fn save_screening_run(&self, run: &ScreeningRun) -> Result<()> {
        write_screening_run(&*self.lock_conn()?, run)
    }

    /// The paper's stored runs, primary first.
    pub fn list_screening_runs(&self, paper_id: &str) -> Result<Vec<ScreeningRun>> {
        read_screening_runs(&*self.lock_conn()?, paper_id)
    }

    /// Delete both slots and return how many runs were removed.
    pub fn delete_screening_runs(&self, paper_id: &str) -> Result<usize> {
        Ok(self.lock_conn()?.execute(
            "DELETE FROM screening_runs WHERE paper_id = ?1",
            params![paper_id],
        )?)
    }
}

pub(crate) fn write_screening_run(conn: &Connection, run: &ScreeningRun) -> Result<()> {
    conn.execute(
        "INSERT INTO screening_runs (
            id, paper_id, screener_slot, provider, model, suggested_decision, reason,
            primary_criterion_id, assessments_json, input_tokens, output_tokens,
            cost_usd, duration_ms, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(paper_id, screener_slot) DO UPDATE SET
            id = excluded.id,
            provider = excluded.provider,
            model = excluded.model,
            suggested_decision = excluded.suggested_decision,
            reason = excluded.reason,
            primary_criterion_id = excluded.primary_criterion_id,
            assessments_json = excluded.assessments_json,
            input_tokens = excluded.input_tokens,
            output_tokens = excluded.output_tokens,
            cost_usd = excluded.cost_usd,
            duration_ms = excluded.duration_ms,
            created_at = excluded.created_at",
        params![
            run.id,
            run.paper_id,
            run.screener_slot.as_str(),
            run.provider,
            run.model,
            run.suggested_decision.as_str(),
            run.reason,
            run.primary_criterion_id,
            serde_json::to_string(&run.assessments)?,
            run.input_tokens,
            run.output_tokens,
            run.cost_usd,
            run.duration_ms,
            run.created_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn read_screening_runs(conn: &Connection, paper_id: &str) -> Result<Vec<ScreeningRun>> {
    let mut stmt = conn.prepare(
        "SELECT id, paper_id, screener_slot, provider, model, suggested_decision, reason,
                primary_criterion_id, assessments_json, input_tokens, output_tokens,
                cost_usd, duration_ms, created_at
         FROM screening_runs WHERE paper_id = ?1 ORDER BY screener_slot ASC",
    )?;
    let rows = stmt.query_map(params![paper_id], map_screening_run)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(LocusError::from)
}

fn map_screening_run(row: &Row<'_>) -> rusqlite::Result<ScreeningRun> {
    let slot: String = row.get(2)?;
    let decision: String = row.get(5)?;
    let assessments_json: String = row.get(8)?;
    Ok(ScreeningRun {
        id: row.get(0)?,
        paper_id: row.get(1)?,
        screener_slot: ScreenerSlot::from_db(&slot)
            .ok_or_else(|| invalid_column(2, format!("unknown screener slot '{slot}'")))?,
        provider: row.get(3)?,
        model: row.get(4)?,
        suggested_decision: Decision::from_db(&decision)
            .ok_or_else(|| invalid_column(5, format!("unknown decision '{decision}'")))?,
        reason: row.get(6)?,
        primary_criterion_id: row.get(7)?,
        assessments: serde_json::from_str(&assessments_json).map_err(|e| invalid_column(8, e))?,
        input_tokens: row.get(9)?,
        output_tokens: row.get(10)?,
        cost_usd: row.get(11)?,
        duration_ms: row.get(12)?,
        created_at: row.get(13)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::CriterionKind;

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

    fn run(
        slot: ScreenerSlot,
        decision: Decision,
        verdicts: &[(&str, CriterionVerdict)],
    ) -> ScreeningRun {
        ScreeningRun {
            id: slot.as_str().into(),
            paper_id: "paper".into(),
            screener_slot: slot,
            provider: "claude".into(),
            model: "m".into(),
            suggested_decision: decision,
            reason: String::new(),
            primary_criterion_id: None,
            assessments: verdicts
                .iter()
                .map(|(c, v)| CriterionAssessment::new("paper", c, *v, "", vec![], None))
                .collect(),
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: None,
            duration_ms: 0,
            created_at: 0,
        }
    }

    #[test]
    fn agreement_covers_every_combination_of_finished_runs() {
        use ScreenerSlot::{Primary, Secondary};
        let include = run(Primary, Decision::Include, &[]);
        let also_include = run(Secondary, Decision::Include, &[]);
        let exclude = run(Secondary, Decision::Exclude, &[]);

        assert_eq!(
            compute_dual_agreement(None, None),
            DualAgreementStatus::NoDualRun
        );
        assert_eq!(
            compute_dual_agreement(Some(&include), None),
            DualAgreementStatus::PendingSecond
        );
        assert_eq!(
            compute_dual_agreement(None, Some(&exclude)),
            DualAgreementStatus::PendingSecond
        );
        assert_eq!(
            compute_dual_agreement(Some(&include), Some(&also_include)),
            DualAgreementStatus::Agreed(Decision::Include)
        );
        assert_eq!(
            compute_dual_agreement(Some(&include), Some(&exclude)),
            DualAgreementStatus::Disagreed {
                primary: Decision::Include,
                secondary: Decision::Exclude,
            }
        );
    }

    #[test]
    fn criterion_diffs_list_only_differences_in_protocol_order() {
        use CriterionVerdict::{Met, NotMet, Unclear};
        let criteria = [criterion("c3", 2), criterion("c1", 0), criterion("c2", 1)];
        let primary = run(
            ScreenerSlot::Primary,
            Decision::Exclude,
            &[("c1", NotMet), ("c2", Met), ("c3", Unclear)],
        );
        let secondary = run(
            ScreenerSlot::Secondary,
            Decision::Include,
            &[("c1", Met), ("c2", Met)],
        );

        let diffs: Vec<_> = paper_criterion_diffs(&criteria, &primary, &secondary)
            .into_iter()
            .map(|d| (d.criterion_id, d.primary, d.secondary))
            .collect();
        assert_eq!(
            diffs,
            [
                ("c1".to_string(), Some(NotMet), Some(Met)),
                ("c3".to_string(), Some(Unclear), None),
            ]
        );
    }

    #[test]
    fn compare_screening_runs_flags_matched_option_and_verdict_differences() {
        use CriterionVerdict::{Met, NotMet};
        let mut one_of = criterion("c1", 0);
        one_of.kind = CriterionKind::OneOf;
        one_of.options = vec!["Diarrhea".into(), "Malaria".into()];
        let same = criterion("c2", 1);
        let verdict_diff = criterion("c3", 2);
        let criteria = [verdict_diff, one_of, same];

        let mut primary = run(
            ScreenerSlot::Primary,
            Decision::Include,
            &[("c1", Met), ("c2", Met), ("c3", Met)],
        );
        primary.assessments[0].matched_option = Some("Diarrhea".into());
        primary.assessments[1].matched_option = Some("  ".into());

        let mut secondary = run(
            ScreenerSlot::Secondary,
            Decision::Exclude,
            &[("c1", Met), ("c2", Met), ("c3", NotMet)],
        );
        secondary.assessments[0].matched_option = Some("Malaria".into());
        secondary.assessments[1].matched_option = None;

        let rows = compare_screening_runs(&criteria, &primary, &secondary);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].criterion_id, "c1");
        assert!(rows[0].differs, "matched_option mismatch must differ");
        assert_eq!(rows[1].criterion_id, "c2");
        assert!(!rows[1].differs, "blank option equals None");
        assert_eq!(rows[2].criterion_id, "c3");
        assert!(rows[2].differs, "verdict mismatch must differ");
    }
}
