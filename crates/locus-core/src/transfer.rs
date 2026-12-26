//! Portable project sections. Local IDs and assessment history stay on the originating machine.
use crate::{Criterion, CriterionKind, Flag, FlagPolarity};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedCriterion {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub kind: CriterionKind,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub approved: bool,
}

impl From<&Criterion> for SharedCriterion {
    fn from(c: &Criterion) -> Self {
        Self {
            title: c.title.clone(),
            description: c.description.clone(),
            kind: c.kind,
            options: c.options.clone(),
            approved: c.approved,
        }
    }
}

/// Simple flags are strings, the same shape as the draft prompt. Keep grouped synonyms
/// and disabled flags intact when exchanging projects that have them.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum SharedFlag {
    Keyword(String),
    Group {
        name: String,
        terms: Vec<String>,
        enabled: bool,
    },
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlagSet {
    pub include: Vec<SharedFlag>,
    pub exclude: Vec<SharedFlag>,
    pub neutral: Vec<SharedFlag>,
}

impl FlagSet {
    pub fn from_flags(flags: &[Flag]) -> Self {
        let mut set = Self::default();
        for f in flags {
            let bucket = match f.polarity {
                FlagPolarity::Positive => &mut set.include,
                FlagPolarity::Negative => &mut set.exclude,
                FlagPolarity::Neutral => &mut set.neutral,
            };
            bucket.push(if f.enabled && f.terms.as_slice() == [f.name.as_str()] {
                SharedFlag::Keyword(f.name.clone())
            } else {
                SharedFlag::Group {
                    name: f.name.clone(),
                    terms: f.terms.clone(),
                    enabled: f.enabled,
                }
            });
        }
        set
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedCalibration {
    pub project: String,
    pub agreements: u32,
    pub unsure: u32,
    pub missed_includes: Vec<String>,
    pub false_includes: Vec<String>,
    pub drifts: Vec<SharedDrift>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedDrift {
    pub criterion: String,
    pub too_strict: u32,
    pub too_lenient: u32,
}

impl crate::LocusStore {
    pub fn save_shared_calibration(
        &self,
        project_id: &str,
        report: Option<&SharedCalibration>,
    ) -> crate::Result<()> {
        if let Some(report) = report {
            self.lock_conn()?.execute(
                "INSERT OR REPLACE INTO shared_calibration(project_id, report) VALUES (?1, ?2)",
                rusqlite::params![project_id, serde_json::to_string(report)?],
            )?;
        } else {
            self.lock_conn()?.execute(
                "DELETE FROM shared_calibration WHERE project_id=?1",
                [project_id],
            )?;
        }
        Ok(())
    }
    pub fn shared_calibration(&self, project_id: &str) -> crate::Result<Option<SharedCalibration>> {
        use rusqlite::OptionalExtension;
        let json: Option<String> = self
            .lock_conn()?
            .query_row(
                "SELECT report FROM shared_calibration WHERE project_id=?1",
                [project_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(json.map(|s| serde_json::from_str(&s)).transpose()?)
    }
}
