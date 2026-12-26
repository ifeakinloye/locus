//! Log of AI provider calls, used for spend display and limits.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::store::LocusStore;

/// One provider call. Records outlive the project and paper they name, so deleting a project
/// does not lower the day's spend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRecord {
    pub id: String,
    pub project_id: Option<String>,
    pub paper_id: Option<String>,
    pub provider: String,
    pub model: String,
    /// What the call was for, such as "screening" or "chat".
    pub operation: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// `None` when the provider reports no price, as subscription plans do.
    pub cost_usd: Option<f64>,
    pub duration_ms: u64,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub call_count: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Sum of the known costs. See `unpriced_call_count` for calls it leaves out.
    pub cost_usd: f64,
    pub unpriced_call_count: u64,
    pub duration_ms: u64,
}

impl UsageTotals {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsage {
    pub provider: String,
    pub totals: UsageTotals,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    pub totals: UsageTotals,
    /// Sorted by provider name.
    pub by_provider: Vec<ProviderUsage>,
}

impl LocusStore {
    /// Recording the same `id` twice counts it once.
    pub fn record_usage(&self, record: &UsageRecord) -> Result<()> {
        self.lock_conn()?.execute(
            "INSERT INTO usage_records (
                id, project_id, paper_id, provider, model, operation,
                input_tokens, output_tokens, cost_usd, duration_ms, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO NOTHING",
            params![
                record.id,
                record.project_id,
                record.paper_id,
                record.provider,
                record.model,
                record.operation,
                record.input_tokens,
                record.output_tokens,
                record.cost_usd,
                record.duration_ms,
                record.created_at,
            ],
        )?;
        Ok(())
    }

    /// Totals for calls made at or after `since_epoch_ms`, or for all calls when `None`.
    pub fn summarize_usage(&self, since_epoch_ms: Option<i64>) -> Result<UsageSummary> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT provider, COUNT(*), SUM(input_tokens), SUM(output_tokens),
                    TOTAL(cost_usd), COUNT(*) - COUNT(cost_usd), SUM(duration_ms)
             FROM usage_records WHERE created_at >= ?1
             GROUP BY provider ORDER BY provider ASC",
        )?;
        let rows = stmt.query_map(params![since_epoch_ms.unwrap_or(i64::MIN)], |r| {
            Ok(ProviderUsage {
                provider: r.get(0)?,
                totals: UsageTotals {
                    call_count: r.get(1)?,
                    input_tokens: r.get(2)?,
                    output_tokens: r.get(3)?,
                    cost_usd: r.get(4)?,
                    unpriced_call_count: r.get(5)?,
                    duration_ms: r.get(6)?,
                },
            })
        })?;

        let mut summary = UsageSummary::default();
        for row in rows {
            let provider = row?;
            summary.totals.call_count += provider.totals.call_count;
            summary.totals.input_tokens += provider.totals.input_tokens;
            summary.totals.output_tokens += provider.totals.output_tokens;
            summary.totals.cost_usd += provider.totals.cost_usd;
            summary.totals.unpriced_call_count += provider.totals.unpriced_call_count;
            summary.totals.duration_ms += provider.totals.duration_ms;
            summary.by_provider.push(provider);
        }
        Ok(summary)
    }
}
