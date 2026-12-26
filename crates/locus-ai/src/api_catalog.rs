//! Curated catalog, pricing, and cost calculation for direct API providers
//! (Anthropic API, OpenAI API, Gemini API).
//!
//! All rates are stored as micro-USD per 1M tokens so integer math stays exact
//! and every selectable model produces a non-zero cost for spending limits.

use crate::api_loop::Tokens;
use crate::models::{ModelInfo, ModelPrice};
use crate::{ProviderKind, REASONING_EFFORTS};

const UP_TO_HIGH: &[&str] = &["low", "medium", "high"];
const ALL_EFFORTS: &[&str] = &REASONING_EFFORTS;

const ANTHROPIC_CONTEXT_TOKENS: u32 = 1_000_000;
const OPENAI_CONTEXT_TOKENS: u32 = 1_050_000;
const GEMINI_CONTEXT_TOKENS: u32 = 1_048_576;

const HAIKU_LONG_CONTEXT_THRESHOLD: u64 = 100_000;
const OPENAI_LONG_CONTEXT_THRESHOLD: u64 = 272_000;

pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-sonnet-5-6";
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-6-luna";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-helium";

/// Per-token rates in micro-USD per 1M tokens.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TokenRates {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ModelSpec {
    pub kind: ProviderKind,
    pub id: &'static str,
    pub label: &'static str,
    pub context_tokens: u32,
    pub supports_vision: bool,
    pub efforts: &'static [&'static str],
    pub is_default: bool,
    pub older: bool,
    pub base_rates: TokenRates,
    /// Optional alternate rate table when a single request's total input exceeds `threshold`.
    pub long_context: Option<(u64, TokenRates)>,
    /// Whether `max` effort maps to `XHIGH` (Gemini 4 models).
    pub max_is_xhigh: bool,
}

impl ModelSpec {
    pub fn to_model_info(self) -> ModelInfo {
        ModelInfo {
            id: self.id.to_string(),
            label: self.label.to_string(),
            efforts: self.efforts.iter().map(|e| (*e).to_string()).collect(),
            is_default: self.is_default,
            older: self.older,
            context_tokens: Some(self.context_tokens),
            price: Some(ModelPrice {
                input_microusd_per_mtok: self.base_rates.input,
                output_microusd_per_mtok: self.base_rates.output,
            }),
            supports_vision: self.supports_vision,
        }
    }

    pub fn rates_for_input(self, total_input_tokens: u64) -> TokenRates {
        match self.long_context {
            Some((threshold, rates)) if total_input_tokens > threshold => rates,
            _ => self.base_rates,
        }
    }
}

const fn double_input_one_half_output(base: TokenRates) -> TokenRates {
    TokenRates {
        input: base.input * 2,
        cache_read: base.cache_read * 2,
        cache_write: base.cache_write * 2,
        output: base.output * 3 / 2,
    }
}

const ANTHROPIC_MODELS: &[ModelSpec] = &[
    ModelSpec {
        kind: ProviderKind::AnthropicApi,
        id: DEFAULT_ANTHROPIC_MODEL,
        label: "Claude Sonnet 5.6",
        context_tokens: ANTHROPIC_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: true,
        older: false,
        base_rates: TokenRates {
            input: 2_000_000,
            cache_read: 100_000,
            cache_write: 2_500_000,
            output: 10_000_000,
        },
        long_context: None,
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::AnthropicApi,
        id: "claude-opus-5-6",
        label: "Claude Opus 5.6",
        context_tokens: ANTHROPIC_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: TokenRates {
            input: 4_000_000,
            cache_read: 200_000,
            cache_write: 5_000_000,
            output: 20_000_000,
        },
        long_context: None,
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::AnthropicApi,
        id: "claude-fable-5-2",
        label: "Claude Fable 5.2",
        context_tokens: ANTHROPIC_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: TokenRates {
            input: 8_000_000,
            cache_read: 200_000,
            cache_write: 10_000_000,
            output: 40_000_000,
        },
        long_context: None,
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::AnthropicApi,
        id: "claude-haiku-5-5",
        label: "Claude Haiku 5.5",
        context_tokens: ANTHROPIC_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: TokenRates {
            input: 100_000,
            cache_read: 10_000,
            cache_write: 125_000,
            output: 500_000,
        },
        long_context: Some((
            HAIKU_LONG_CONTEXT_THRESHOLD,
            TokenRates {
                input: 500_000,
                cache_read: 50_000,
                cache_write: 625_000,
                output: 2_500_000,
            },
        )),
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::AnthropicApi,
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5",
        context_tokens: ANTHROPIC_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: true,
        base_rates: TokenRates {
            input: 4_000_000,
            cache_read: 200_000,
            cache_write: 5_000_000,
            output: 20_000_000,
        },
        long_context: None,
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::AnthropicApi,
        id: "claude-sonnet-5-5",
        label: "Claude Sonnet 5.5",
        context_tokens: ANTHROPIC_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: true,
        base_rates: TokenRates {
            input: 2_000_000,
            cache_read: 100_000,
            cache_write: 2_500_000,
            output: 10_000_000,
        },
        long_context: None,
        max_is_xhigh: false,
    },
];

const GPT_6_LUNA_BASE: TokenRates = TokenRates {
    input: 100_000,
    cache_read: 10_000,
    cache_write: 125_000,
    output: 500_000,
};
const GPT_6_1_TERRA_BASE: TokenRates = TokenRates {
    input: 1_000_000,
    cache_read: 50_000,
    cache_write: 1_250_000,
    output: 5_000_000,
};
const GPT_6_2_SOL_BASE: TokenRates = TokenRates {
    input: 2_000_000,
    cache_read: 100_000,
    cache_write: 2_500_000,
    output: 10_000_000,
};
const GPT_6_3_ASTRA_BASE: TokenRates = TokenRates {
    input: 8_000_000,
    cache_read: 400_000,
    cache_write: 10_000_000,
    output: 40_000_000,
};

const OPENAI_MODELS: &[ModelSpec] = &[
    ModelSpec {
        kind: ProviderKind::OpenAiApi,
        id: DEFAULT_OPENAI_MODEL,
        label: "GPT-6 Luna",
        context_tokens: OPENAI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: true,
        older: false,
        base_rates: GPT_6_LUNA_BASE,
        long_context: Some((
            OPENAI_LONG_CONTEXT_THRESHOLD,
            double_input_one_half_output(GPT_6_LUNA_BASE),
        )),
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::OpenAiApi,
        id: "gpt-6.1-terra",
        label: "GPT-6.1 Terra",
        context_tokens: OPENAI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: GPT_6_1_TERRA_BASE,
        long_context: Some((
            OPENAI_LONG_CONTEXT_THRESHOLD,
            double_input_one_half_output(GPT_6_1_TERRA_BASE),
        )),
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::OpenAiApi,
        id: "gpt-6.2-sol",
        label: "GPT-6.2 Sol",
        context_tokens: OPENAI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: GPT_6_2_SOL_BASE,
        long_context: Some((
            OPENAI_LONG_CONTEXT_THRESHOLD,
            double_input_one_half_output(GPT_6_2_SOL_BASE),
        )),
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::OpenAiApi,
        id: "gpt-6.3-astra",
        label: "GPT-6.3 Astra",
        context_tokens: OPENAI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: GPT_6_3_ASTRA_BASE,
        long_context: Some((
            OPENAI_LONG_CONTEXT_THRESHOLD,
            double_input_one_half_output(GPT_6_3_ASTRA_BASE),
        )),
        max_is_xhigh: false,
    },
];

const GEMINI_MODELS: &[ModelSpec] = &[
    ModelSpec {
        kind: ProviderKind::GeminiApi,
        id: DEFAULT_GEMINI_MODEL,
        label: "Gemini Helium",
        context_tokens: GEMINI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: true,
        older: false,
        base_rates: TokenRates {
            input: 1_500_000,
            cache_read: 75_000,
            cache_write: 0,
            output: 7_500_000,
        },
        long_context: None,
        max_is_xhigh: true,
    },
    ModelSpec {
        kind: ProviderKind::GeminiApi,
        id: "gemini-4-hydrogen",
        label: "Gemini 4 Hydrogen",
        context_tokens: GEMINI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: TokenRates {
            input: 1_500_000,
            cache_read: 75_000,
            cache_write: 0,
            output: 7_500_000,
        },
        long_context: None,
        max_is_xhigh: true,
    },
    ModelSpec {
        kind: ProviderKind::GeminiApi,
        id: "gemini-4-neon",
        label: "Gemini 4 Neon",
        context_tokens: GEMINI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: ALL_EFFORTS,
        is_default: false,
        older: false,
        base_rates: TokenRates {
            input: 3_000_000,
            cache_read: 150_000,
            cache_write: 0,
            output: 15_000_000,
        },
        long_context: None,
        max_is_xhigh: true,
    },
    ModelSpec {
        kind: ProviderKind::GeminiApi,
        id: "gemini-4-carbon",
        label: "Gemini 4 Carbon",
        context_tokens: GEMINI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: UP_TO_HIGH,
        is_default: false,
        older: false,
        base_rates: TokenRates {
            input: 4_000_000,
            cache_read: 200_000,
            cache_write: 0,
            output: 20_000_000,
        },
        long_context: None,
        max_is_xhigh: false,
    },
    ModelSpec {
        kind: ProviderKind::GeminiApi,
        id: "gemini-3.5-flash-lite",
        label: "Gemini 3.5 Flash Lite",
        context_tokens: GEMINI_CONTEXT_TOKENS,
        supports_vision: true,
        efforts: UP_TO_HIGH,
        is_default: false,
        older: false,
        base_rates: TokenRates {
            input: 300_000,
            cache_read: 30_000,
            cache_write: 0,
            output: 2_500_000,
        },
        long_context: None,
        max_is_xhigh: false,
    },
];

/// All curated specs for a direct API provider (empty for CLI, OpenRouter, or local providers).
pub fn model_specs(kind: ProviderKind) -> &'static [ModelSpec] {
    match kind {
        ProviderKind::AnthropicApi => ANTHROPIC_MODELS,
        ProviderKind::OpenAiApi => OPENAI_MODELS,
        ProviderKind::GeminiApi => GEMINI_MODELS,
        ProviderKind::Claude
        | ProviderKind::Codex
        | ProviderKind::OpenRouter
        | ProviderKind::Antigravity
        | ProviderKind::Local => &[],
    }
}

/// Default model ID for a direct API provider.
pub fn default_model(kind: ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::AnthropicApi => Some(DEFAULT_ANTHROPIC_MODEL),
        ProviderKind::OpenAiApi => Some(DEFAULT_OPENAI_MODEL),
        ProviderKind::GeminiApi => Some(DEFAULT_GEMINI_MODEL),
        ProviderKind::Claude
        | ProviderKind::Codex
        | ProviderKind::OpenRouter
        | ProviderKind::Antigravity
        | ProviderKind::Local => None,
    }
}

/// Curated fallback list for a direct API provider.
pub fn fallback_models(kind: ProviderKind) -> Vec<ModelInfo> {
    model_specs(kind)
        .iter()
        .copied()
        .map(ModelSpec::to_model_info)
        .collect()
}

/// Look up a curated model spec by provider and model ID.
pub fn model_spec(kind: ProviderKind, id: &str) -> Option<&'static ModelSpec> {
    let trimmed = id.trim();
    model_specs(kind).iter().find(|spec| spec.id == trimmed)
}

/// Calculate USD cost for a single API round from its token counts.
///
/// Must be called per round because long-context pricing tiers (Claude Haiku 5.5 >100K,
/// OpenAI >272K) depend on that single request's total input tokens.
pub(crate) fn calculate_cost_usd(kind: ProviderKind, model: &str, tokens: Tokens) -> f64 {
    let Some(spec) = model_spec(kind, model) else {
        return 0.0;
    };
    let rates = spec.rates_for_input(tokens.input);
    let cached_total = tokens.cache_read.saturating_add(tokens.cache_write);
    let uncached = tokens.input.saturating_sub(cached_total);
    let picousd = u128::from(uncached) * u128::from(rates.input)
        + u128::from(tokens.cache_read) * u128::from(rates.cache_read)
        + u128::from(tokens.cache_write) * u128::from(rates.cache_write)
        + u128::from(tokens.output) * u128::from(rates.output);
    picousd as f64 / 1e12
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(actual: f64, expected: f64) {
        let diff = (actual - expected).abs();
        assert!(
            diff < 1e-12,
            "expected {expected:.12}, got {actual:.12} (diff {diff:.12})"
        );
    }

    #[test]
    fn defaults_and_curated_entries_have_positive_prices_and_vision() {
        for (kind, expected_default, expected_ctx) in [
            (
                ProviderKind::AnthropicApi,
                DEFAULT_ANTHROPIC_MODEL,
                ANTHROPIC_CONTEXT_TOKENS,
            ),
            (
                ProviderKind::OpenAiApi,
                DEFAULT_OPENAI_MODEL,
                OPENAI_CONTEXT_TOKENS,
            ),
            (
                ProviderKind::GeminiApi,
                DEFAULT_GEMINI_MODEL,
                GEMINI_CONTEXT_TOKENS,
            ),
        ] {
            assert_eq!(default_model(kind), Some(expected_default));
            let specs = model_specs(kind);
            assert!(!specs.is_empty());
            assert_eq!(specs.iter().filter(|s| s.is_default).count(), 1);
            for spec in specs {
                assert_eq!(spec.context_tokens, expected_ctx);
                assert!(spec.supports_vision);
                let cost = calculate_cost_usd(
                    kind,
                    spec.id,
                    Tokens {
                        input: 1_000,
                        cache_read: 0,
                        cache_write: 0,
                        output: 500,
                    },
                );
                assert!(cost > 0.0, "{} cost must be > 0", spec.id);
                let info = spec.to_model_info();
                assert!(info.price.is_some());
                assert_eq!(info.context_tokens, Some(expected_ctx));
                assert!(info.supports_vision);
            }
        }
        assert_eq!(default_model(ProviderKind::Claude), None);
        assert!(fallback_models(ProviderKind::OpenRouter).is_empty());
    }

    #[test]
    fn cached_and_cache_write_tokens_are_billed_at_their_own_rates() {
        // claude-sonnet-5-6: input $2, cache_read $0.10, cache_write $2.50, output $10 / Mtok
        let cost = calculate_cost_usd(
            ProviderKind::AnthropicApi,
            "claude-sonnet-5-6",
            Tokens {
                input: 1_000_000,
                cache_read: 500_000,
                cache_write: 200_000,
                output: 100_000,
            },
        );
        // uncached = 300K * $2 = $0.60
        // cache_read = 500K * $0.10 = $0.05
        // cache_write = 200K * $2.50 = $0.50
        // output = 100K * $10 = $1.00
        // total = $2.15
        approx_eq(cost, 2.15);
    }

    #[test]
    fn haiku_switches_to_long_context_tier_above_100k_input() {
        // At exactly 100K input -> base tier ($0.10 / $0.01 / $0.125 / $0.50)
        let at_limit = calculate_cost_usd(
            ProviderKind::AnthropicApi,
            "claude-haiku-5-5",
            Tokens {
                input: 100_000,
                cache_read: 0,
                cache_write: 0,
                output: 100_000,
            },
        );
        approx_eq(at_limit, 0.01 + 0.05);

        // Above 100K input -> long tier ($0.50 / $0.05 / $0.625 / $2.50)
        let above = calculate_cost_usd(
            ProviderKind::AnthropicApi,
            "claude-haiku-5-5",
            Tokens {
                input: 200_000,
                cache_read: 100_000,
                cache_write: 0,
                output: 100_000,
            },
        );
        // uncached = 100K * $0.50 = $0.05
        // cache_read = 100K * $0.05 = $0.005
        // output = 100K * $2.50 = $0.25
        approx_eq(above, 0.305);
    }

    #[test]
    fn openai_doubles_input_and_cache_and_1_5x_output_above_272k_input() {
        // gpt-6.2-sol base: $2 / $0.10 / $2.50 / $10
        let at_limit = calculate_cost_usd(
            ProviderKind::OpenAiApi,
            "gpt-6.2-sol",
            Tokens {
                input: 272_000,
                cache_read: 0,
                cache_write: 0,
                output: 100_000,
            },
        );
        approx_eq(at_limit, 0.544 + 1.0);

        // Above 272K -> $4 / $0.20 / $5 / $15
        let above = calculate_cost_usd(
            ProviderKind::OpenAiApi,
            "gpt-6.2-sol",
            Tokens {
                input: 300_000,
                cache_read: 100_000,
                cache_write: 50_000,
                output: 100_000,
            },
        );
        // uncached = 150K * $4 = $0.60
        // cache_read = 100K * $0.20 = $0.02
        // cache_write = 50K * $5 = $0.25
        // output = 100K * $15 = $1.50
        approx_eq(above, 2.37);
    }

    #[test]
    fn gemini_pricing_and_xhigh_flags_match_spec() {
        let cost = calculate_cost_usd(
            ProviderKind::GeminiApi,
            "gemini-helium",
            Tokens {
                input: 1_000_000,
                cache_read: 400_000,
                cache_write: 0,
                output: 200_000,
            },
        );
        // uncached = 600K * $1.50 = $0.90
        // cache_read = 400K * $0.075 = $0.03
        // output = 200K * $7.50 = $1.50
        approx_eq(cost, 2.43);

        assert!(model_spec(ProviderKind::GeminiApi, "gemini-helium").unwrap().max_is_xhigh);
        assert!(model_spec(ProviderKind::GeminiApi, "gemini-4-hydrogen").unwrap().max_is_xhigh);
        assert!(model_spec(ProviderKind::GeminiApi, "gemini-4-neon").unwrap().max_is_xhigh);
        assert!(!model_spec(ProviderKind::GeminiApi, "gemini-4-carbon").unwrap().max_is_xhigh);
        assert!(
            !model_spec(ProviderKind::GeminiApi, "gemini-3.5-flash-lite")
                .unwrap()
                .max_is_xhigh
        );
    }

    #[test]
    fn unknown_model_returns_zero_and_cached_overflow_saturates() {
        assert_eq!(
            calculate_cost_usd(
                ProviderKind::OpenAiApi,
                "unknown-model",
                Tokens {
                    input: 1000,
                    cache_read: 0,
                    cache_write: 0,
                    output: 1000,
                },
            ),
            0.0
        );
        let cost = calculate_cost_usd(
            ProviderKind::AnthropicApi,
            "claude-sonnet-5-6",
            Tokens {
                input: 100,
                cache_read: 200,
                cache_write: 200,
                output: 0,
            },
        );
        // uncached saturates to 0, cached terms still counted
        approx_eq(cost, (200.0 * 0.10 + 200.0 * 2.50) / 1e6);
    }
}
