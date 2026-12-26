//! Batch screening cost estimation for API-billed screeners.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use locus_ai::{ModelPrice, ProviderBilling, ProviderKind};

const DEFAULT_PAGE_COUNT: u32 = 10;
const MIN_HISTORY_SAMPLES: usize = 3;
/// Low and high multipliers around the median cost-per-page from past runs.
const HISTORY_LOW_FACTOR: f64 = 0.75;
const HISTORY_HIGH_FACTOR: f64 = 1.25;
/// Conservative per-paper token estimate when falling back to published model pricing.
const INPUT_TOKENS_PER_PAGE_LOW: u64 = 1_200;
const INPUT_TOKENS_PER_PAGE_HIGH: u64 = 2_400;
const PROMPT_OVERHEAD_TOKENS_LOW: u64 = 2_000;
const PROMPT_OVERHEAD_TOKENS_HIGH: u64 = 4_000;
const OUTPUT_TOKENS_PER_PAPER_LOW: u64 = 600;
const OUTPUT_TOKENS_PER_PAPER_HIGH: u64 = 1_500;
/// `ModelPrice` stores micro-USD per million tokens (`1e-6 / 1e6 = 1e-12` USD per token).
const MICROUSD_PER_MTOK_DIVISOR: f64 = 1_000_000_000_000.0;

#[derive(Clone, Debug, PartialEq)]
pub struct BatchCostEstimate {
    pub paper_count: usize,
    pub api_providers: Vec<ProviderKind>,
    pub low_usd: Option<f64>,
    pub high_usd: Option<f64>,
    pub price_unknown: bool,
    pub fingerprint: u64,
}

impl BatchCostEstimate {
    pub fn summary(&self) -> String {
        let papers = if self.paper_count == 1 {
            "paper"
        } else {
            "papers"
        };
        match (self.low_usd, self.high_usd, self.price_unknown) {
            (Some(low), Some(high), false) => format!(
                "Est. {} – {} for {} {papers}",
                format_usd(low),
                format_usd(high),
                self.paper_count
            ),
            (Some(low), Some(high), true) => format!(
                "Est. {} – {}+ for {} {papers}",
                format_usd(low),
                format_usd(high),
                self.paper_count
            ),
            _ => format!("Price unknown for {} {papers}", self.paper_count),
        }
    }

    pub fn compact_label(&self) -> String {
        match (self.low_usd, self.high_usd, self.price_unknown) {
            (Some(low), Some(high), false) => {
                format!("Est. {} – {}", format_usd(low), format_usd(high))
            }
            (Some(low), Some(high), true) => {
                format!("Est. {} – {}+", format_usd(low), format_usd(high))
            }
            _ => "Price unknown".to_string(),
        }
    }
}

pub struct ScreenerEstimateInput<'a> {
    pub kind: ProviderKind,
    pub billing: ProviderBilling,
    pub model: &'a str,
    pub price: Option<ModelPrice>,
    /// Past `(page_count, cost_usd)` runs for this provider and model.
    pub past_samples: Vec<(u32, f64)>,
}

pub fn batch_fingerprint(
    project_id: &str,
    paper_ids: &[String],
    screeners: &[(ProviderKind, &str)],
) -> u64 {
    let mut hasher = DefaultHasher::new();
    project_id.hash(&mut hasher);
    let mut sorted_papers: Vec<&str> = paper_ids.iter().map(String::as_str).collect();
    sorted_papers.sort_unstable();
    sorted_papers.hash(&mut hasher);
    for (kind, model) in screeners {
        std::mem::discriminant(kind).hash(&mut hasher);
        model.hash(&mut hasher);
    }
    hasher.finish()
}

/// Estimates cost for API-billed screeners only. Returns `None` when no active screener
/// is `ProviderBilling::Api` (subscriptions and local models never show a dollar preview).
pub fn estimate_batch_cost(
    project_id: &str,
    paper_ids: &[String],
    page_counts: &[u32],
    screeners: &[ScreenerEstimateInput<'_>],
) -> Option<BatchCostEstimate> {
    if paper_ids.is_empty() {
        return None;
    }
    let api_screeners: Vec<&ScreenerEstimateInput<'_>> = screeners
        .iter()
        .filter(|s| s.billing == ProviderBilling::Api)
        .collect();
    if api_screeners.is_empty() {
        return None;
    }

    let fp_screeners: Vec<(ProviderKind, &str)> =
        screeners.iter().map(|s| (s.kind, s.model)).collect();
    let fingerprint = batch_fingerprint(project_id, paper_ids, &fp_screeners);

    let total_pages: u64 = page_counts
        .iter()
        .map(|&p| if p > 0 { p } else { DEFAULT_PAGE_COUNT } as u64)
        .sum();
    let paper_count = paper_ids.len() as u64;

    let mut api_providers = Vec::with_capacity(api_screeners.len());
    let mut total_low = 0.0_f64;
    let mut total_high = 0.0_f64;
    let mut any_priced = false;
    let mut price_unknown = false;

    for screener in api_screeners {
        api_providers.push(screener.kind);
        if let Some(median_per_page) = median_cost_per_page(&screener.past_samples) {
            total_low += median_per_page * total_pages as f64 * HISTORY_LOW_FACTOR;
            total_high += median_per_page * total_pages as f64 * HISTORY_HIGH_FACTOR;
            any_priced = true;
        } else if let Some(price) = screener.price {
            let input_low =
                total_pages * INPUT_TOKENS_PER_PAGE_LOW + paper_count * PROMPT_OVERHEAD_TOKENS_LOW;
            let input_high = total_pages * INPUT_TOKENS_PER_PAGE_HIGH
                + paper_count * PROMPT_OVERHEAD_TOKENS_HIGH;
            let output_low = paper_count * OUTPUT_TOKENS_PER_PAPER_LOW;
            let output_high = paper_count * OUTPUT_TOKENS_PER_PAPER_HIGH;

            let low = (input_low.saturating_mul(price.input_microusd_per_mtok)
                + output_low.saturating_mul(price.output_microusd_per_mtok)) as f64
                / MICROUSD_PER_MTOK_DIVISOR;
            let high = (input_high.saturating_mul(price.input_microusd_per_mtok)
                + output_high.saturating_mul(price.output_microusd_per_mtok)) as f64
                / MICROUSD_PER_MTOK_DIVISOR;
            total_low += low;
            total_high += high;
            any_priced = true;
        } else {
            price_unknown = true;
        }
    }

    let (low_usd, high_usd) = if any_priced {
        (Some(total_low), Some(total_high.max(total_low)))
    } else {
        (None, None)
    };

    Some(BatchCostEstimate {
        paper_count: paper_ids.len(),
        api_providers,
        low_usd,
        high_usd,
        price_unknown,
        fingerprint,
    })
}

fn median_cost_per_page(samples: &[(u32, f64)]) -> Option<f64> {
    let mut per_page: Vec<f64> = samples
        .iter()
        .filter(|&&(pages, cost)| pages > 0 && cost.is_finite() && cost > 0.0)
        .map(|&(pages, cost)| cost / pages as f64)
        .collect();
    if per_page.len() < MIN_HISTORY_SAMPLES {
        return None;
    }
    per_page.sort_by(|a, b| a.total_cmp(b));
    let mid = per_page.len() / 2;
    let median = if per_page.len().is_multiple_of(2) {
        (per_page[mid - 1] + per_page[mid]) * 0.5
    } else {
        per_page[mid]
    };
    Some(median)
}

fn format_usd(amount: f64) -> String {
    if amount > 0.0 && amount < 0.01 {
        "<$0.01".to_string()
    } else {
        format!("${amount:.2}")
    }
}
