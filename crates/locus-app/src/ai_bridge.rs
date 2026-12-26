//! Runs `locus-ai` on a Tokio runtime and brings its results back to the UI thread.
//!
//! Screening uses two queues with the same job type. The batch queue works through "Analyze
//! all". The direct queue takes papers the reviewer asked for by name, so they start at once
//! even when a batch is long or paused.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

// `locus-app` has no JSON dependency of its own, so this borrows the one `gpui` ships.
use gpui::{AnyWindowHandle, AppContext, Context, Entity, SharedString, Window};
use gpui_component::input::InputState;
use locus_ai::builtin::BuiltInEngine;
use locus_ai::openrouter::DEFAULT_OPENROUTER_MODEL;
use locus_ai::{
    AiError, AntigravityAuthStatus, ApiKeyError, ApiKeySource, ApiKeyStore, ChatOutput,
    ChatRequest, ChatTurn, ClaudeAuthStatus, CodexAccountStatus, DEFAULT_ANTIGRAVITY_MODEL,
    DraftCriterion, LocalServerState, ModelInfo, OpenRouterCredit, OpenRouterKeyError,
    OpenRouterKeyInfo, OpenRouterKeySource, OpenRouterKeyStore, Orchestrator, OtherScreener,
    ProviderBilling, ProviderKind, ProviderModels, ProviderQuota, ProviderTarget, QueueEvent,
    QuotaState, REASONING_EFFORTS, RecordedAssessment, ScreeningOutput, ScreeningQueue,
    ScreeningRecommendation, ScreeningRequest, StreamEvent, UsageMetrics, fallback_models,
    verify_api_key,
};
use locus_core::{
    AppSettings, ChatMessage, ChatRole, Criterion, CriterionAssessment, DualViewLens, LoadedPaper,
    LocusStore, PaperStatus, ProposalStatus, ScreenerSlot, ScreeningRun, ai_exclusion_criterion,
    scan_document_flags, scripted_chat_reply,
};
use locus_pdf::{ExtractedDocument, PdfDocument};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::task::AbortHandle;

use crate::app::{ChatContext, LocusApp, NoticeAction};
use crate::batch_cost::{BatchCostEstimate, ScreenerEstimateInput, estimate_batch_cost};
use crate::pdf_loader::{OcrPages, describe_pdf_error, read_text, recognize_pages};
use crate::provider_limits::{
    format_rate_limit_pause, is_rate_limit_error, now_epoch_secs, simulated_limits_active,
};
use crate::session::{
    UsageOf, billable_cost_usd, limit_reached, load_failed_screens, new_uuid, now_ms,
    save_failed_screens, usage_record,
};
use crate::thinking::{StepUpdate, ThinkingReader, apply_step, reading};
use crate::workspace::{PaperEntry, PaperJob, PdfState, ThinkingStep};

#[cfg(target_os = "macos")]
pub const PROVIDERS: [ProviderKind; 8] = [
    ProviderKind::Local,
    ProviderKind::Claude,
    ProviderKind::Codex,
    ProviderKind::Antigravity,
    ProviderKind::OpenRouter,
    ProviderKind::AnthropicApi,
    ProviderKind::OpenAiApi,
    ProviderKind::GeminiApi,
];

#[cfg(not(target_os = "macos"))]
pub const PROVIDERS: [ProviderKind; 7] = [
    ProviderKind::Local,
    ProviderKind::Claude,
    ProviderKind::Codex,
    ProviderKind::OpenRouter,
    ProviderKind::AnthropicApi,
    ProviderKind::OpenAiApi,
    ProviderKind::GeminiApi,
];

/// Direct API key providers (BYOK without OAuth).
pub const DIRECT_API_PROVIDERS: [ProviderKind; 3] = [
    ProviderKind::AnthropicApi,
    ProviderKind::OpenAiApi,
    ProviderKind::GeminiApi,
];

/// All API-key providers shown inside the `API keys` sub-list in the Provider Card.
pub const API_KEY_PROVIDERS: [ProviderKind; 4] = [
    ProviderKind::AnthropicApi,
    ProviderKind::OpenAiApi,
    ProviderKind::GeminiApi,
    ProviderKind::OpenRouter,
];

/// Display order inside the shared Provider Card (API keys, then Subscriptions, then Local).
#[cfg(target_os = "macos")]
pub const CARD_PROVIDERS: [ProviderKind; 5] = [
    ProviderKind::OpenRouter,
    ProviderKind::Claude,
    ProviderKind::Codex,
    ProviderKind::Antigravity,
    ProviderKind::Local,
];

#[cfg(not(target_os = "macos"))]
pub const CARD_PROVIDERS: [ProviderKind; 4] = [
    ProviderKind::OpenRouter,
    ProviderKind::Claude,
    ProviderKind::Codex,
    ProviderKind::Local,
];

/// The spelling saved in settings, runs and usage records.
pub fn provider_id(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Local => "local",
        ProviderKind::Claude => "claude",
        ProviderKind::Codex => "codex",
        ProviderKind::Antigravity => "antigravity",
        ProviderKind::OpenRouter => "openrouter",
        ProviderKind::AnthropicApi => "anthropic_api",
        ProviderKind::OpenAiApi => "openai_api",
        ProviderKind::GeminiApi => "gemini_api",
    }
}

pub fn provider_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Local => "Local",
        ProviderKind::Claude => "Claude",
        ProviderKind::Codex => "Codex",
        ProviderKind::Antigravity => "Antigravity",
        ProviderKind::OpenRouter => "OpenRouter",
        ProviderKind::AnthropicApi => "Anthropic API",
        ProviderKind::OpenAiApi => "OpenAI API",
        ProviderKind::GeminiApi => "Gemini API",
    }
}

pub fn provider_display_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Local => "Local",
        ProviderKind::Claude => "Claude",
        ProviderKind::Codex => "Codex (ChatGPT)",
        ProviderKind::Antigravity => "Antigravity (Gemini)",
        ProviderKind::OpenRouter => "OpenRouter",
        ProviderKind::AnthropicApi => "Anthropic API",
        ProviderKind::OpenAiApi => "OpenAI API",
        ProviderKind::GeminiApi => "Gemini API",
    }
}

pub fn parse_provider(id: &str) -> Option<ProviderKind> {
    match id {
        "local" => Some(ProviderKind::Local),
        "claude" => Some(ProviderKind::Claude),
        "codex" => Some(ProviderKind::Codex),
        "antigravity" => Some(ProviderKind::Antigravity),
        "openrouter" => Some(ProviderKind::OpenRouter),
        "anthropic_api" => Some(ProviderKind::AnthropicApi),
        "openai_api" => Some(ProviderKind::OpenAiApi),
        "gemini_api" => Some(ProviderKind::GeminiApi),
        _ => None,
    }
}

/// Prefer these families when available. Respect explicit selections and fall back
/// to the advertised default if an account doesn't offer the preferred model.
fn preferred_model(catalog: &ProviderModels, kind: ProviderKind) -> Option<&str> {
    let models = listed(catalog, kind);
    let preferred = match kind {
        ProviderKind::Claude => "sonnet",
        ProviderKind::Codex => "gpt-6-luna",
        ProviderKind::Antigravity => "gemini-helium",
        ProviderKind::AnthropicApi
        | ProviderKind::OpenAiApi
        | ProviderKind::GeminiApi => return locus_ai::api_catalog::default_model(kind),
        ProviderKind::Local => return models.iter().find(|m| m.is_default).map(|m| m.id.as_str()),
        ProviderKind::OpenRouter => return None,
    };
    if models.is_empty() {
        return Some(preferred);
    }
    models
        .iter()
        .find(|m| {
            !m.older
                && (m.id == preferred
                    || (kind == ProviderKind::Claude && m.id.starts_with("claude-sonnet-")))
        })
        .or_else(|| models.iter().find(|m| m.is_default))
        .map(|m| m.id.as_str())
}

fn target(
    kind: ProviderKind,
    model: Option<&String>,
    settings: &AppSettings,
    catalog: &ProviderModels,
) -> ProviderTarget {
    ProviderTarget {
        kind,
        model: model
            .or(settings
                .openrouter_model
                .as_ref()
                .filter(|_| kind == ProviderKind::OpenRouter))
            .cloned()
            .or_else(|| preferred_model(catalog, kind).map(str::to_owned)),
        // `locus-ai` reads `ApiKeyStore` on its own thread, so the key never passes here.
        api_key: None,
        local: (kind == ProviderKind::Local).then(|| settings.local_endpoint.clone()),
    }
}

pub fn primary_target(settings: &AppSettings, catalog: &ProviderModels) -> ProviderTarget {
    let kind = parse_provider(&settings.primary_provider).unwrap_or(ProviderKind::Claude);
    target(kind, settings.primary_model.as_ref(), settings, catalog)
}

pub(crate) fn secondary_target(
    settings: &AppSettings,
    catalog: &ProviderModels,
) -> Option<ProviderTarget> {
    let kind = parse_provider(settings.secondary_provider.as_deref()?)?;
    Some(target(
        kind,
        settings.secondary_model.as_ref(),
        settings,
        catalog,
    ))
}

/// Why dual screening cannot run with the current settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DualConflict {
    SameModel,
    TwoBuiltIn,
}

/// Display identity for a screener, derived from its provider and model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenerIdentity {
    pub mark: Option<&'static str>,
    pub name: SharedString,
    pub full: SharedString,
}

/// The resolved model ID for a `ProviderTarget`, filling in provider defaults where applicable.
pub fn effective_model(catalog: &ProviderModels, t: &ProviderTarget) -> Option<String> {
    t.model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .or_else(|| preferred_model(catalog, t.kind).map(str::to_owned))
        .or_else(|| match t.kind {
            ProviderKind::OpenRouter => Some(DEFAULT_OPENROUTER_MODEL.to_string()),
            ProviderKind::Antigravity => Some(DEFAULT_ANTIGRAVITY_MODEL.to_string()),
            _ => None,
        })
}

fn strip_effort_suffix(id: &str) -> Option<&str> {
    for suffix in ["-low", "-medium", "-high", "-xhigh", "-max"] {
        if let Some(stem) = id.strip_suffix(suffix)
            && !stem.is_empty()
        {
            return Some(stem);
        }
    }
    None
}

fn strip_date_suffix(id: &str) -> Option<&str> {
    let (stem, tail) = id.rsplit_once('-')?;
    if !stem.is_empty() && tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) {
        Some(stem)
    } else {
        None
    }
}

fn lookup_model_label(catalog: &ProviderModels, kind: ProviderKind, slug: &str) -> Option<String> {
    if slug == "gpt-6-luna" && kind == ProviderKind::Codex {
        return Some("GPT-6-Luna".into());
    }
    listed(catalog, kind)
        .iter()
        .find(|m| m.id == slug)
        .map(|m| m.label.clone())
        .or_else(|| {
            (kind == ProviderKind::Local)
                .then(|| locus_ai::builtin::find_model(slug).map(|m| m.name.to_string()))
                .flatten()
        })
        .or_else(|| {
            fallback_models(kind)
                .into_iter()
                .find(|m| m.id == slug)
                .map(|m| m.label)
        })
}

fn lookup_label_with_fallbacks(
    catalog: &ProviderModels,
    kind: ProviderKind,
    slug: &str,
) -> Option<String> {
    if let Some(label) = lookup_model_label(catalog, kind, slug) {
        return Some(label);
    }
    let without_effort = strip_effort_suffix(slug);
    if let Some(stem) = without_effort
        && let Some(label) = lookup_model_label(catalog, kind, stem)
    {
        return Some(label);
    }
    let base = without_effort.unwrap_or(slug);
    if let Some(undated) = strip_date_suffix(base)
        && let Some(label) = lookup_model_label(catalog, kind, undated)
    {
        return Some(label);
    }
    None
}

fn capitalize_word(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Format a raw `claude-*` model ID like `claude-haiku-5-5` as `Haiku 5.5`.
fn humanize_claude_id(id: &str) -> Option<String> {
    let rest = id.strip_prefix("claude-")?;
    let parts: Vec<&str> = rest.split('-').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    let mut words = Vec::new();
    let mut version = Vec::new();
    for part in parts {
        if part.chars().all(|c| c.is_ascii_digit()) {
            version.push(part);
        } else {
            words.push(capitalize_word(part));
        }
    }
    let mut out = words.join(" ");
    if !version.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&version.join("."));
    }
    (!out.is_empty()).then_some(out)
}

fn identity_for_model(
    catalog: &ProviderModels,
    kind: ProviderKind,
    model: Option<&str>,
) -> ScreenerIdentity {
    let mark = Some(provider_id(kind));
    let Some(raw) = model.map(str::trim).filter(|m| !m.is_empty()) else {
        let label: SharedString = provider_name(kind).into();
        return ScreenerIdentity {
            mark,
            name: label.clone(),
            full: label,
        };
    };
    let resolved = lookup_label_with_fallbacks(catalog, kind, raw).unwrap_or_else(|| {
        let base = strip_effort_suffix(raw).unwrap_or(raw);
        let base = strip_date_suffix(base).unwrap_or(base);
        if let Some(short) = humanize_claude_id(base) {
            if kind == ProviderKind::Claude {
                short
            } else {
                format!("Claude {short}")
            }
        } else {
            raw.rsplit('/').next().unwrap_or(raw).to_string()
        }
    });
    let (name, full) = match kind {
        ProviderKind::Claude => {
            let short = resolved
                .strip_prefix("Claude ")
                .unwrap_or(&resolved)
                .to_string();
            let full = if resolved.starts_with("Claude ") {
                resolved
            } else {
                format!("Claude {short}")
            };
            (short, full)
        }
        ProviderKind::OpenRouter => {
            let short = resolved
                .split_once(": ")
                .map_or(resolved.as_str(), |(_, n)| n)
                .to_string();
            (short, resolved)
        }
        _ => (resolved.clone(), resolved),
    };
    ScreenerIdentity {
        mark,
        name: name.into(),
        full: full.into(),
    }
}

/// Identity for a saved run or chat message. Missing or `"default"` models show the provider name.
pub fn saved_identity(
    catalog: &ProviderModels,
    provider: &str,
    model: Option<&str>,
) -> ScreenerIdentity {
    let Some(kind) = parse_provider(provider) else {
        let label: SharedString = provider.to_string().into();
        return ScreenerIdentity {
            mark: None,
            name: label.clone(),
            full: label,
        };
    };
    let cleaned = model
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "default");
    identity_for_model(catalog, kind, cleaned)
}

/// Identity for what Settings will run in `slot`. Uses `effective_model`, never bare `"Antigravity"`.
pub fn slot_identity(
    s: &AppSettings,
    catalog: &ProviderModels,
    slot: ScreenerSlot,
) -> Option<ScreenerIdentity> {
    let target = match slot {
        ScreenerSlot::Primary => primary_target(s, catalog),
        ScreenerSlot::Secondary => secondary_target(s, catalog)?,
    };
    let model = effective_model(catalog, &target);
    Some(identity_for_model(catalog, target.kind, model.as_deref()))
}

/// Names for a pair shown together; distinguishes matching names by provider, or falls back to
/// `"Screener 1"` / `"Screener 2"` when both provider and name match.
pub fn pair_identities(
    mut first: ScreenerIdentity,
    mut second: ScreenerIdentity,
) -> [ScreenerIdentity; 2] {
    if first.name == second.name {
        if first.mark == second.mark {
            first.name = "Screener 1".into();
            second.name = "Screener 2".into();
        } else {
            let p1 = first.mark.and_then(parse_provider).map(provider_name);
            let p2 = second.mark.and_then(parse_provider).map(provider_name);
            match (p1, p2) {
                (Some(p1), Some(p2)) if p1 != p2 => {
                    first.name = format!("{} ({p1})", first.name).into();
                    second.name = format!("{} ({p2})", second.name).into();
                }
                _ => {
                    first.name = "Screener 1".into();
                    second.name = "Screener 2".into();
                }
            }
        }
    }
    [first, second]
}

fn canonical_provider_group(kind: ProviderKind) -> ProviderKind {
    match kind {
        ProviderKind::AnthropicApi => ProviderKind::Claude,
        ProviderKind::OpenAiApi => ProviderKind::Codex,
        ProviderKind::GeminiApi => ProviderKind::Antigravity,
        other => other,
    }
}

fn same_model_pair(
    a_kind: ProviderKind,
    a_model: &Option<String>,
    b_kind: ProviderKind,
    b_model: &Option<String>,
) -> bool {
    canonical_provider_group(a_kind) == canonical_provider_group(b_kind) && a_model == b_model
}

/// Whether dual screening is configured and free of conflicts.
pub fn dual_ready(settings: &AppSettings, catalog: &ProviderModels) -> bool {
    settings.secondary_provider.is_some() && dual_conflict(settings, catalog).is_none()
}

/// Detect whether the primary and secondary screeners conflict (two built-in local models
/// or the same model via the same provider or matching CLI/API pair).
pub fn dual_conflict(settings: &AppSettings, catalog: &ProviderModels) -> Option<DualConflict> {
    let primary = primary_target(settings, catalog);
    let secondary = secondary_target(settings, catalog)?;
    if primary.kind == ProviderKind::Local
        && secondary.kind == ProviderKind::Local
        && settings.local_endpoint == locus_core::LocalEndpointConfig::BuiltIn
    {
        return Some(DualConflict::TwoBuiltIn);
    }
    let p_eff = effective_model(catalog, &primary);
    let s_eff = effective_model(catalog, &secondary);
    same_model_pair(primary.kind, &p_eff, secondary.kind, &s_eff).then_some(DualConflict::SameModel)
}

pub fn dual_conflict_message(conflict: DualConflict) -> &'static str {
    match conflict {
        DualConflict::TwoBuiltIn => {
            "Only one model on this Mac can screen at a time. Choose another provider for the second screener."
        }
        DualConflict::SameModel => {
            "Choose a different provider or model for the second screener so each paper isn't screened twice by the same model."
        }
    }
}

/// Suggest a conflict-free secondary `(provider, model)` given connected providers.
pub fn suggest_secondary(
    s: &AppSettings,
    catalog: &ProviderModels,
    connected: &[ProviderKind],
) -> Option<(ProviderKind, Option<String>)> {
    let primary = primary_target(s, catalog);
    let primary_is_builtin = primary.kind == ProviderKind::Local
        && s.local_endpoint == locus_core::LocalEndpointConfig::BuiltIn;
    let primary_eff = effective_model(catalog, &primary);

    // First: a connected provider other than Screener 1's whose default model does not conflict.
    if let Some(&other) = connected.iter().find(|&&k| {
        if k == primary.kind || (primary_is_builtin && k == ProviderKind::Local) {
            return false;
        }
        let candidate = ProviderTarget {
            kind: k,
            model: None,
            api_key: None,
            local: (k == ProviderKind::Local).then(|| s.local_endpoint.clone()),
        };
        !same_model_pair(
            primary.kind,
            &primary_eff,
            k,
            &effective_model(catalog, &candidate),
        )
    }) {
        return Some((other, None));
    }

    // Second: any listed model of another connected provider that doesn't conflict.
    for &other in connected {
        if other == primary.kind || (primary_is_builtin && other == ProviderKind::Local) {
            continue;
        }
        for m in models_for_provider(catalog, other, false) {
            let candidate = ProviderTarget {
                kind: other,
                model: Some(m.id.clone()),
                api_key: None,
                local: (other == ProviderKind::Local).then(|| s.local_endpoint.clone()),
            };
            if !same_model_pair(
                primary.kind,
                &primary_eff,
                other,
                &effective_model(catalog, &candidate),
            ) {
                return Some((other, Some(m.id)));
            }
        }
    }

    // Never suggest a second built-in local model.
    if primary_is_builtin || !connected.contains(&primary.kind) {
        return None;
    }

    // Else: the first listed model of the same provider whose effective ID differs.
    let kind = primary.kind;
    for m in models_for_provider(catalog, kind, false) {
        let candidate = ProviderTarget {
            kind,
            model: Some(m.id.clone()),
            api_key: None,
            local: (kind == ProviderKind::Local).then(|| s.local_endpoint.clone()),
        };
        if !same_model_pair(
            primary.kind,
            &primary_eff,
            kind,
            &effective_model(catalog, &candidate),
        ) {
            return Some((kind, Some(m.id)));
        }
    }
    None
}

// --- Model catalog --------------------------------------------------------------------------

/// Where the last discovered catalog is kept between launches.
const MODELS_PREF: &str = "provider_models_cache";

fn listed(catalog: &ProviderModels, kind: ProviderKind) -> &[ModelInfo] {
    catalog.get(kind)
}

/// Take the lists that arrived. A provider that failed keeps what it had.
fn merge_models(known: &mut ProviderModels, found: ProviderModels) {
    for (known, found) in [
        (&mut known.claude, found.claude),
        (&mut known.codex, found.codex),
        (&mut known.antigravity, found.antigravity),
        (&mut known.openrouter, found.openrouter),
        (&mut known.anthropic_api, found.anthropic_api),
        (&mut known.openai_api, found.openai_api),
        (&mut known.gemini_api, found.gemini_api),
        (&mut known.local, found.local),
    ] {
        if !found.is_empty() {
            *known = found;
        }
    }
}

/// The models to offer for a provider: the discovered ones, or the fallbacks before discovery.
pub fn models_for_provider(
    catalog: &ProviderModels,
    kind: ProviderKind,
    include_older: bool,
) -> Vec<ModelInfo> {
    let listed = listed(catalog, kind);
    if listed.is_empty() {
        return fallback_models(kind);
    }
    listed
        .iter()
        .filter(|m| include_older || !m.older)
        .cloned()
        .collect()
}

/// Show the effective default even before the first model discovery.
pub fn model_display_label(
    catalog: &ProviderModels,
    kind: ProviderKind,
    slug: Option<&str>,
) -> String {
    let listed = listed(catalog, kind);
    let Some(slug) = slug else {
        return preferred_model(catalog, kind).map_or_else(
            || "Default".into(),
            |id| format!("Default ({})", model_display_label(catalog, kind, Some(id))),
        );
    };
    if slug == "gpt-6-luna" && kind == ProviderKind::Codex {
        return "GPT-6-Luna".into();
    }
    listed
        .iter()
        .find(|m| m.id == slug)
        .map(|m| m.label.clone())
        .or_else(|| {
            (kind == ProviderKind::Local)
                .then(|| locus_ai::builtin::find_model(slug).map(|m| m.name.to_string()))
                .flatten()
        })
        .or_else(|| {
            fallback_models(kind)
                .into_iter()
                .find(|m| m.id == slug)
                .map(|m| m.label)
        })
        .unwrap_or_else(|| slug.to_string())
}

/// The thinking levels a model takes, lowest first. Empty means it has no thinking control.
pub fn supported_efforts_for(
    catalog: &ProviderModels,
    kind: ProviderKind,
    slug: Option<&str>,
) -> Vec<&'static str> {
    if kind == ProviderKind::Local {
        return Vec::new();
    }
    let slug = slug
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| preferred_model(catalog, kind));
    let found = listed(catalog, kind).iter().find(|m| match slug {
        Some(slug) => m.id == slug,
        None => m.is_default,
    });
    match found {
        Some(model) => REASONING_EFFORTS
            .into_iter()
            .filter(|level| model.efforts.iter().any(|e| e.eq_ignore_ascii_case(level)))
            .collect(),
        None if slug.is_some_and(|s| s.contains("haiku-4")) => Vec::new(),
        None => vec!["low", "medium", "high"],
    }
}

/// Active stop index in `stops`. `None` rests on `"medium"`, and `"max"` on a 3-stop model
/// clamps cleanly to `"high"`.
pub fn effective_stop_index(stops: &[&str], effort: Option<&str>) -> usize {
    if stops.is_empty() {
        return 0;
    }
    let Some(raw) = effort.map(str::trim).filter(|s| !s.is_empty()) else {
        return stops.iter().position(|&s| s == "medium").unwrap_or(0);
    };
    if let Some(idx) = stops.iter().position(|&s| s.eq_ignore_ascii_case(raw)) {
        return idx;
    }
    if raw.eq_ignore_ascii_case("max") {
        return stops.len() - 1;
    }
    stops.iter().position(|&s| s == "medium").unwrap_or(0)
}

fn target_effort(
    catalog: &ProviderModels,
    target: &ProviderTarget,
    requested: Option<&str>,
) -> Option<String> {
    let stops = supported_efforts_for(catalog, target.kind, target.model.as_deref());
    stops
        .get(effective_stop_index(&stops, requested))
        .map(|s| s.to_string())
}

/// Make `model` the one that screens and chats in `slot`. `None` uses the Locus default for
/// the provider, except for Screener 2 on OpenRouter where `DEFAULT_OPENROUTER_MODEL` is saved
/// explicitly so it does not follow Screener 1.
pub fn use_model(
    s: &mut AppSettings,
    slot: ScreenerSlot,
    kind: ProviderKind,
    model: Option<&str>,
) {
    let model = model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(String::from);
    match slot {
        ScreenerSlot::Primary => {
            if kind == ProviderKind::OpenRouter {
                // A second screener reading the shared OpenRouter model keeps the one it has, or
                // both screeners would end up the same.
                if s.secondary_provider.as_deref() == Some(provider_id(kind))
                    && s.secondary_model.is_none()
                {
                    let kept = s.openrouter_model.as_deref();
                    s.secondary_model = Some(kept.unwrap_or(DEFAULT_OPENROUTER_MODEL).to_string());
                }
                // A name in `primary_model` would win over the OpenRouter one.
                s.primary_model = None;
                s.openrouter_model = model;
            } else {
                s.primary_model = model;
            }
            s.primary_provider = provider_id(kind).into();
        }
        ScreenerSlot::Secondary => {
            s.secondary_provider = Some(provider_id(kind).into());
            s.secondary_model = if kind == ProviderKind::OpenRouter {
                Some(model.unwrap_or_else(|| DEFAULT_OPENROUTER_MODEL.to_string()))
            } else {
                model
            };
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialSource {
    Cli,
    Keychain,
    Environment,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConnectedAccount {
    pub billing: ProviderBilling,
    pub source: CredentialSource,
    pub credit: OpenRouterCredit,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProviderConnection {
    Checking,
    NeedsInstall,
    Installing,
    NeedsSignIn,
    SigningIn,
    Verifying,
    Connected(ConnectedAccount),
    Failed(String),
}

impl ProviderConnection {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected(_))
    }

    pub fn connected(&self) -> Option<&ConnectedAccount> {
        match self {
            Self::Connected(acct) => Some(acct),
            _ => None,
        }
    }

    pub fn billing(&self) -> ProviderBilling {
        match self {
            Self::Connected(acct) => acct.billing,
            _ => ProviderBilling::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OpenRouterAuthFlow {
    #[default]
    Idle,
    Browser {
        generation: u64,
        url: String,
    },
    #[allow(dead_code)]
    Exchanging {
        generation: u64,
    },
    Verifying {
        generation: u64,
    },
    Failed(OpenRouterKeyError),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ApiKeyFlow {
    #[default]
    Idle,
    Verifying,
    Failed(ApiKeyError),
}

#[derive(Clone, Debug, Default)]
pub struct ApiKeyAccount {
    pub saved: Option<bool>,
    pub env_var: Option<&'static str>,
    pub flow: ApiKeyFlow,
    pub abort: Option<AbortHandle>,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnboardingProviderView {
    #[default]
    List,
    ApiKeys,
    Setup(ProviderKind),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedScreen {
    pub project_id: String,
    pub paper_id: String,
    pub slot: ScreenerSlot,
    pub message: String,
}

/// Sign-in state and models per provider. `None` means not checked yet.
#[derive(Default)]
pub struct Accounts {
    pub claude: Option<ClaudeAuthStatus>,
    pub codex: Option<CodexAccountStatus>,
    pub antigravity: Option<AntigravityAuthStatus>,
    pub local: LocalServerState,
    pub quotas: HashMap<ProviderKind, QuotaState>,
    pub quotas_checking: bool,
    /// Numbers each quota check, so that only the newest one writes its results.
    pub quotas_gen: u64,
    pub quotas_checked_at: Option<Instant>,
    pub openrouter_key: Option<bool>,
    /// The key comes from `OPENROUTER_API_KEY`, so Locus can't change or remove it.
    pub openrouter_env_managed: bool,
    pub openrouter_info: Option<OpenRouterKeyInfo>,
    pub openrouter_flow: OpenRouterAuthFlow,
    pub openrouter_abort: Option<AbortHandle>,
    pub openrouter_gen: u64,
    pub api_keys: HashMap<ProviderKind, ApiKeyAccount>,
    pub checking: bool,
    /// Provider whose browser OAuth login is currently running.
    pub signing_in: Option<ProviderKind>,
    /// Sign-in URL printed by the active login CLI, for the "Copy link" fallback.
    pub login_url: Option<String>,
    pub login_error: Option<(ProviderKind, String)>,
    pub signing_out: Option<ProviderKind>,
    pub login_abort: Option<AbortHandle>,
    pub login_gen: u64,
    /// Provider whose standalone CLI installer is currently running.
    pub installing: Option<ProviderKind>,
    pub install_error: Option<(ProviderKind, String)>,
    pub install_abort: Option<AbortHandle>,
    pub install_gen: u64,
    /// Numbers each check, so that a slower earlier one can't overwrite a newer one.
    pub auth_gen: u64,
    pub models: ProviderModels,
    /// Whether discovery has finished this launch. Cached models don't count.
    pub models_loaded: bool,
    pub models_checking: bool,
    pub models_gen: u64,
}

impl Accounts {
    /// Derived connection state used across Onboarding, Settings, and the Model Selector.
    pub fn connection(&self, kind: ProviderKind) -> ProviderConnection {
        if kind == ProviderKind::Local {
            return match &self.local {
                LocalServerState::Unchecked | LocalServerState::Checking => {
                    ProviderConnection::Checking
                }
                LocalServerState::NotRunning => ProviderConnection::NeedsInstall,
                LocalServerState::NoModels => ProviderConnection::NeedsSignIn,
                LocalServerState::Ready { .. } => ProviderConnection::Connected(ConnectedAccount {
                    billing: ProviderBilling::Local,
                    source: CredentialSource::Cli,
                    credit: OpenRouterCredit::Unreported,
                    detail: None,
                }),
                LocalServerState::Failed(msg) => ProviderConnection::Failed(msg.clone()),
            };
        }
        if kind == ProviderKind::OpenRouter {
            if self.openrouter_env_managed {
                return ProviderConnection::Connected(ConnectedAccount {
                    billing: ProviderBilling::Api,
                    source: CredentialSource::Environment,
                    credit: self
                        .openrouter_info
                        .as_ref()
                        .map_or(OpenRouterCredit::Unreported, |info| info.credit),
                    detail: self
                        .openrouter_info
                        .as_ref()
                        .and_then(|info| info.label.clone()),
                });
            }
            match &self.openrouter_flow {
                OpenRouterAuthFlow::Browser { .. } => return ProviderConnection::SigningIn,
                OpenRouterAuthFlow::Exchanging { .. } | OpenRouterAuthFlow::Verifying { .. } => {
                    return ProviderConnection::Verifying;
                }
                OpenRouterAuthFlow::Failed(err) if self.openrouter_key != Some(true) => {
                    return ProviderConnection::Failed(err.to_string());
                }
                _ => {}
            }
            if self.openrouter_key == Some(true) {
                return ProviderConnection::Connected(ConnectedAccount {
                    billing: ProviderBilling::Api,
                    source: CredentialSource::Keychain,
                    credit: self
                        .openrouter_info
                        .as_ref()
                        .map_or(OpenRouterCredit::Unreported, |info| info.credit),
                    detail: self
                        .openrouter_info
                        .as_ref()
                        .and_then(|info| info.label.clone()),
                });
            }
            if self.openrouter_key.is_none() && self.checking {
                return ProviderConnection::Checking;
            }
            return ProviderConnection::NeedsSignIn;
        }
        if kind.is_direct_api() {
            let Some(acct) = self.api_keys.get(&kind) else {
                return if self.checking {
                    ProviderConnection::Checking
                } else {
                    ProviderConnection::NeedsSignIn
                };
            };
            if let Some(env_var) = acct.env_var {
                return ProviderConnection::Connected(ConnectedAccount {
                    billing: ProviderBilling::Api,
                    source: CredentialSource::Environment,
                    credit: OpenRouterCredit::Unreported,
                    detail: Some(env_var.to_string()),
                });
            }
            match &acct.flow {
                ApiKeyFlow::Verifying => return ProviderConnection::Verifying,
                ApiKeyFlow::Failed(err) if acct.saved != Some(true) => {
                    return ProviderConnection::Failed(err.to_string());
                }
                _ => {}
            }
            if acct.saved == Some(true) {
                return ProviderConnection::Connected(ConnectedAccount {
                    billing: ProviderBilling::Api,
                    source: CredentialSource::Keychain,
                    credit: OpenRouterCredit::Unreported,
                    detail: None,
                });
            }
            if acct.saved.is_none() && self.checking {
                return ProviderConnection::Checking;
            }
            return ProviderConnection::NeedsSignIn;
        }

        if self.installing == Some(kind) {
            return ProviderConnection::Installing;
        }
        if self.signing_in == Some(kind) {
            return ProviderConnection::SigningIn;
        }

        let (installed, logged_in, billing, detail) = match kind {
            ProviderKind::Claude => match &self.claude {
                None => return ProviderConnection::Checking,
                Some(c) => (c.installed, c.logged_in, c.billing(), c.plan_tier.clone()),
            },
            ProviderKind::Codex => match &self.codex {
                None => return ProviderConnection::Checking,
                Some(c) => (c.installed, c.logged_in, c.billing(), c.plan_type.clone()),
            },
            ProviderKind::Antigravity => match &self.antigravity {
                None => return ProviderConnection::Checking,
                Some(c) => (c.installed, c.logged_in, c.billing(), c.email.clone()),
            },
            ProviderKind::OpenRouter
            | ProviderKind::Local
            | ProviderKind::AnthropicApi
            | ProviderKind::OpenAiApi
            | ProviderKind::GeminiApi => unreachable!(),
        };

        if logged_in {
            return ProviderConnection::Connected(ConnectedAccount {
                billing,
                source: CredentialSource::Cli,
                credit: OpenRouterCredit::Unreported,
                detail,
            });
        }
        if !installed {
            if let Some((err_kind, msg)) = &self.install_error
                && *err_kind == kind
            {
                return ProviderConnection::Failed(msg.clone());
            }
            return ProviderConnection::NeedsInstall;
        }
        if let Some((err_kind, msg)) = &self.login_error
            && *err_kind == kind
        {
            return ProviderConnection::Failed(msg.clone());
        }
        ProviderConnection::NeedsSignIn
    }

    pub fn is_connected(&self, kind: ProviderKind) -> bool {
        self.connection(kind).is_connected()
    }

    pub fn any_connected(&self) -> bool {
        PROVIDERS.into_iter().any(|kind| self.is_connected(kind))
    }

    pub fn connected_providers(&self) -> Vec<ProviderKind> {
        PROVIDERS
            .into_iter()
            .filter(|&kind| self.is_connected(kind))
            .collect()
    }

    /// Actual detected billing method for a connected account (`Unknown` when disconnected or unreported).
    pub fn billing(&self, kind: ProviderKind) -> ProviderBilling {
        self.connection(kind).billing()
    }

    /// Billing label for the provider card list: OpenRouter is always API; CLIs show their
    /// detected billing once connected, and `Subscription` as their available setup path before.
    pub fn expected_billing(&self, kind: ProviderKind) -> ProviderBilling {
        if kind == ProviderKind::Local {
            return ProviderBilling::Local;
        }
        if kind.uses_api_key() {
            return ProviderBilling::Api;
        }
        match self.connection(kind) {
            ProviderConnection::Connected(acct) => acct.billing,
            _ => ProviderBilling::Subscription,
        }
    }

    /// Why this provider can't be used. `None` also when that is not known yet.
    pub fn problem(&self, kind: ProviderKind) -> Option<&'static str> {
        match kind {
            ProviderKind::Claude => match self.claude.as_ref()? {
                s if !s.installed => Some("Claude Code isn't installed."),
                s if !s.logged_in => Some("Claude isn't signed in."),
                _ => None,
            },
            ProviderKind::Codex => match self.codex.as_ref()? {
                s if !s.installed => Some("Codex isn't installed."),
                s if !s.logged_in => Some("Codex isn't signed in."),
                _ => None,
            },
            ProviderKind::Antigravity => match self.antigravity.as_ref()? {
                s if !s.installed => Some("Antigravity isn't installed."),
                s if !s.logged_in => Some("Antigravity isn't signed in."),
                _ => None,
            },
            ProviderKind::OpenRouter => {
                (self.openrouter_key == Some(false)).then_some("OpenRouter needs an API key.")
            }
            ProviderKind::AnthropicApi => (!self.is_connected(kind))
                .then_some("Anthropic API needs an API key."),
            ProviderKind::OpenAiApi => (!self.is_connected(kind))
                .then_some("OpenAI API needs an API key."),
            ProviderKind::GeminiApi => (!self.is_connected(kind))
                .then_some("Gemini API needs an API key."),
            ProviderKind::Local => match &self.local {
                LocalServerState::NotRunning => Some("Local model server isn't running."),
                LocalServerState::NoModels => Some("No local models are installed."),
                LocalServerState::Failed(_) => Some("Local model server needs attention."),
                LocalServerState::Unchecked
                | LocalServerState::Checking
                | LocalServerState::Ready { .. } => None,
            },
        }
    }
}

/// Who reads a paper in one run, with each screener's billing captured at launch.
enum Screeners {
    One {
        slot: ScreenerSlot,
        target: ProviderTarget,
        billing: ProviderBilling,
    },
    Both {
        primary: ProviderTarget,
        primary_billing: ProviderBilling,
        secondary: ProviderTarget,
        secondary_billing: ProviderBilling,
    },
}

impl Screeners {
    fn kinds(&self) -> Vec<ProviderKind> {
        match self {
            Self::One { target, .. } => vec![target.kind],
            Self::Both { primary, secondary, .. } => vec![primary.kind, secondary.kind],
        }
    }

    fn billings(&self) -> Vec<ProviderBilling> {
        match self {
            Self::One { billing, .. } => vec![*billing],
            Self::Both {
                primary_billing,
                secondary_billing,
                ..
            } => vec![*primary_billing, *secondary_billing],
        }
    }

    fn slots(&self) -> Vec<ScreenerSlot> {
        match self {
            Self::One { slot, .. } => vec![*slot],
            Self::Both { .. } => vec![ScreenerSlot::Primary, ScreenerSlot::Secondary],
        }
    }
}

/// Everything a screening job needs that is the same for every paper in a run.
struct ScreeningPlan {
    screeners: Screeners,
    primary_name: SharedString,
    secondary_name: Option<SharedString>,
    criteria: Vec<Criterion>,
    send_images: bool,
    auto_ocr: bool,
    reasoning_effort: Option<String>,
    secondary_effort: Option<String>,
    builtin_engine: Arc<BuiltInEngine>,
    quota_sink: Option<UnboundedSender<ProviderQuota>>,
}

struct PaperSource {
    paper_id: String,
    project_id: String,
    path: PathBuf,
    store: Arc<LocusStore>,
    /// The PDF, its text, and whether that text was recognized.
    loaded: Option<(PdfDocument, Arc<ExtractedDocument>, bool)>,
}

pub struct ScreenerResult {
    pub slot: ScreenerSlot,
    pub kind: ProviderKind,
    pub billing: ProviderBilling,
    pub result: Result<ScreeningOutput, AiError>,
}

/// Text a job recognized on a scanned paper, so it can be saved and the viewer can use it.
struct Recognized {
    pdf: PdfDocument,
    text: Arc<ExtractedDocument>,
    words: OcrPages,
}

pub struct PaperOutcome {
    pub paper_id: String,
    pub project_id: String,
    pub attempted_slots: Vec<ScreenerSlot>,
    recognized: Option<Recognized>,
    /// The primary screener's first. `Err` explains why the paper never reached a screener.
    pub results: Result<Vec<ScreenerResult>, String>,
}

struct Step {
    paper_id: String,
    update: StepUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Direct,
    Batch,
}

const CONSECUTIVE_FAILURE_PAUSE: usize = 3;

pub struct Screening {
    direct: ScreeningQueue<PaperOutcome>,
    batch: ScreeningQueue<PaperOutcome>,
    concurrency: usize,
    batch_total: usize,
    /// Batch papers whose outcome has not been handled yet. The queue itself is ahead of this,
    /// because its events wait their turn on the UI thread.
    batch_left: HashSet<String>,
    failed: Vec<String>,
    batch_billings: Vec<ProviderBilling>,
    consecutive_failure: Option<(String, usize)>,
    pub batch_pause_reason: Option<String>,
    pub failed_loaded: bool,
    /// `((paper_id, slot), criterion_ids)` entries revised by chat after the saved run.
    revised_in_chat: HashMap<(String, ScreenerSlot), HashSet<String>>,
    /// Which slots are currently queued or running for each paper.
    pub(crate) running: HashMap<String, Vec<ScreenerSlot>>,
    /// Papers whose work was stopped. A result already on its way is not saved.
    discarded: HashSet<String>,
    steps: UnboundedSender<Step>,
    quota: UnboundedSender<ProviderQuota>,
}

/// The batch as the sidebar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchStatus {
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    pub paused: bool,
}

impl BatchStatus {
    pub fn is_active(&self) -> bool {
        self.done < self.total
    }
}

impl Screening {
    pub fn new(concurrency: usize, cx: &mut Context<LocusApp>) -> Self {
        let (steps, mut incoming) = unbounded_channel::<Step>();
        cx.spawn(async move |this, cx| {
            while let Some(step) = incoming.recv().await {
                let shown = this.update(cx, |this, cx| {
                    if let Some(entry) = this.paper_mut(&step.paper_id)
                        && let Some(PaperJob::Analyzing { steps }) = &mut entry.job
                    {
                        apply_step(steps, step.update);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
        let (quota, mut incoming_quotas) = unbounded_channel::<ProviderQuota>();
        cx.spawn(async move |this, cx| {
            while let Some(quota) = incoming_quotas.recv().await {
                if this
                    .update(cx, |this, cx| this.on_quota(quota, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            direct: open_lane(Lane::Direct, concurrency, cx),
            batch: open_lane(Lane::Batch, concurrency, cx),
            concurrency,
            batch_total: 0,
            batch_left: HashSet::new(),
            failed: Vec::new(),
            batch_billings: Vec::new(),
            consecutive_failure: None,
            batch_pause_reason: None,
            failed_loaded: false,
            revised_in_chat: HashMap::new(),
            running: HashMap::new(),
            discarded: HashSet::new(),
            steps,
            quota,
        }
    }

    pub fn batch_status(&self) -> Option<BatchStatus> {
        (self.batch_total > 0).then(|| BatchStatus {
            total: self.batch_total,
            done: self.batch_total - self.batch_left.len(),
            failed: self.failed.len(),
            paused: self.batch.snapshot().paused,
        })
    }

    /// Drop a paper from both queues.
    pub fn forget(&mut self, paper_id: &str) {
        self.direct.cancel_paper(paper_id);
        self.batch.cancel_paper(paper_id);
        if self.batch_left.remove(paper_id) {
            self.batch_total -= 1;
        }
        self.failed.retain(|id| id != paper_id);
        self.running.remove(paper_id);
        self.discarded.insert(paper_id.to_string());
    }

    pub fn is_idle(&self) -> bool {
        self.batch_left.is_empty()
            && [&self.direct, &self.batch].iter().all(|queue| {
                let snapshot = queue.snapshot();
                snapshot.queued.is_empty() && snapshot.running.is_empty()
            })
    }

    fn clear_batch(&mut self) {
        self.batch_total = 0;
        self.batch_left.clear();
        self.failed.clear();
        self.batch_billings.clear();
        self.consecutive_failure = None;
        self.batch_pause_reason = None;
    }

    pub fn is_revised_in_chat(
        &self,
        paper_id: &str,
        slot: ScreenerSlot,
        criterion_id: &str,
    ) -> bool {
        self.revised_in_chat
            .get(&(paper_id.to_string(), slot))
            .is_some_and(|set| set.contains(criterion_id))
    }

    pub fn running_slots(&self, paper_id: &str) -> &[ScreenerSlot] {
        self.running.get(paper_id).map_or(&[], Vec::as_slice)
    }

    fn note_consecutive_failure(&mut self, message: &str) -> bool {
        let normalized = message.trim();
        if normalized.is_empty() {
            return false;
        }
        let streak = match &mut self.consecutive_failure {
            Some((prev, count)) if prev == normalized => {
                *count += 1;
                *count
            }
            slot => {
                *slot = Some((normalized.to_string(), 1));
                1
            }
        };
        streak >= CONSECUTIVE_FAILURE_PAUSE
    }

    fn clear_consecutive_failure(&mut self) {
        self.consecutive_failure = None;
    }

    #[cfg(test)]
    pub(crate) fn track_batch_for_test(&mut self, ids: &[String]) {
        self.batch_total = ids.len();
        self.batch_left = ids.iter().cloned().collect();
    }

    /// The work under way for each paper, to restore when its project is opened again.
    pub fn jobs(&self) -> HashMap<String, PaperJob> {
        let mut jobs = HashMap::new();
        for queue in [&self.direct, &self.batch] {
            let snapshot = queue.snapshot();
            for id in snapshot.queued {
                jobs.insert(id, PaperJob::Queued);
            }
            for id in snapshot.running {
                jobs.insert(id, analyzing("Analyzing"));
            }
        }
        jobs
    }
}

/// A job whose first step is `title`.
fn analyzing(title: &str) -> PaperJob {
    PaperJob::Analyzing {
        steps: vec![reading(title, None)],
    }
}

/// Must be called inside the Tokio runtime.
fn open_lane(
    lane: Lane,
    concurrency: usize,
    cx: &mut Context<LocusApp>,
) -> ScreeningQueue<PaperOutcome> {
    let (queue, mut events) = ScreeningQueue::new(concurrency);
    cx.spawn(async move |this, cx| {
        while let Some(event) = events.recv().await {
            if this
                .update(cx, |this, cx| this.on_queue_event(lane, event, cx))
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
    queue
}

async fn screen(
    source: PaperSource,
    plan: Arc<ScreeningPlan>,
    steps: UnboundedSender<Step>,
) -> PaperOutcome {
    let PaperSource {
        paper_id,
        project_id,
        path,
        store,
        loaded,
    } = source;
    let mut outcome = PaperOutcome {
        paper_id: paper_id.clone(),
        project_id,
        attempted_slots: plan.screeners.slots(),
        recognized: None,
        results: Err(String::new()),
    };

    let auto_ocr = plan.auto_ocr;
    let ocr_steps = (steps.clone(), paper_id.clone());
    let read = tokio::task::spawn_blocking(move || {
        let (steps, paper_id) = ocr_steps;
        let (pdf, text, from_ocr) = match loaded {
            Some(loaded) => loaded,
            None => {
                let pdf = match PdfDocument::open(&path) {
                    Ok(pdf) => pdf,
                    Err(locus_pdf::PdfError::Io(io))
                        if io.kind() == std::io::ErrorKind::NotFound =>
                    {
                        // Background renaming may have moved the managed PDF while queued unloaded.
                        let latest = store
                            .get_paper(&paper_id)
                            .ok()
                            .flatten()
                            .map(|p| PathBuf::from(p.file_path))
                            .filter(|p| !p.as_os_str().is_empty() && p != &path);
                        match latest {
                            Some(new_path) => {
                                PdfDocument::open(&new_path).map_err(|e| describe_pdf_error(&e))?
                            }
                            None => return Err(describe_pdf_error(&locus_pdf::PdfError::Io(io))),
                        }
                    }
                    Err(e) => return Err(describe_pdf_error(&e)),
                };
                let (text, from_ocr) = read_text(&store, &paper_id, &pdf);
                (pdf, Arc::new(text), from_ocr)
            }
        };
        if from_ocr || !text.check_if_scanned().is_likely_scanned {
            return Ok((pdf, text, None));
        }
        if !auto_ocr {
            return Err("This PDF is scanned. Run OCR first.".to_string());
        }
        let step = |page: Option<usize>| {
            let detail = page.map(|page| format!("Page {page}"));
            let _ = steps.send(Step {
                paper_id: paper_id.clone(),
                update: StepUpdate::Upsert(reading("Recognizing text", detail)),
            });
        };
        step(None);
        let (text, words) = recognize_pages(&pdf, &text, |done| step(Some(done + 1)))
            .map_err(|e| format!("Couldn't recognize the text. {e}"))?;
        Ok((pdf, Arc::new(text), Some(words)))
    })
    .await
    .unwrap_or_else(|_| Err("This PDF couldn't be read.".into()));
    let (pdf, text) = match read {
        Ok((pdf, text, words)) => {
            outcome.recognized = words.map(|words| Recognized {
                pdf: pdf.clone(),
                text: text.clone(),
                words,
            });
            (pdf, text)
        }
        Err(problem) => {
            outcome.results = Err(problem);
            return outcome;
        }
    };

    let request = ScreeningRequest {
        doc: text,
        pdf: Some(pdf),
        criteria: plan.criteria.clone(),
        send_table_figure_images: plan.send_images,
    };
    // Each forwarder ends when its run drops the sender, which also happens on cancel.
    let watch = |name: Option<SharedString>| {
        let (sink, mut events) = unbounded_channel();
        let steps = steps.clone();
        let paper_id = paper_id.clone();
        tokio::spawn(async move {
            let mut reader = ThinkingReader::new(name);
            while let Some(event) = events.recv().await {
                for update in reader.read(&event) {
                    let _ = steps.send(Step {
                        paper_id: paper_id.clone(),
                        update,
                    });
                }
            }
        });
        Some(sink)
    };
    let ai = Orchestrator {
        quota_sink: plan.quota_sink.clone(),
        ..Orchestrator::default()
    }
    .with_builtin_engine(Arc::clone(&plan.builtin_engine))
    .with_reasoning_effort(plan.reasoning_effort.clone());
    outcome.results = Ok(match &plan.screeners {
        Screeners::One {
            slot,
            target,
            billing,
        } => vec![ScreenerResult {
            slot: *slot,
            kind: target.kind,
            billing: *billing,
            result: ai.screen_paper(&request, target, watch(None)).await,
        }],
        Screeners::Both {
            primary,
            primary_billing,
            secondary,
            secondary_billing,
        } => {
            let second = Orchestrator {
                quota_sink: plan.quota_sink.clone(),
                ..Orchestrator::default()
            }
            .with_builtin_engine(Arc::clone(&plan.builtin_engine))
            .with_reasoning_effort(plan.secondary_effort.clone());
            let (first_result, second_result) = tokio::join!(
                ai.screen_paper(&request, primary, watch(Some(plan.primary_name.clone()))),
                second.screen_paper(
                    &request,
                    secondary,
                    watch(plan.secondary_name.clone())
                ),
            );
            vec![
                ScreenerResult {
                    slot: ScreenerSlot::Primary,
                    kind: primary.kind,
                    billing: *primary_billing,
                    result: first_result,
                },
                ScreenerResult {
                    slot: ScreenerSlot::Secondary,
                    kind: secondary.kind,
                    billing: *secondary_billing,
                    result: second_result,
                },
            ]
        }
    });
    outcome
}

/// A finished run in the form it is saved. Fails if the model never recommended a decision.
fn to_run(
    paper_id: &str,
    slot: ScreenerSlot,
    billing: ProviderBilling,
    output: &ScreeningOutput,
    criteria: &[Criterion],
) -> Result<ScreeningRun, String> {
    let Some(recommendation) = &output.recommendation else {
        return Err(format!(
            "{} stopped before recommending a decision.",
            provider_name(output.provider)
        ));
    };
    // The protocol may have changed while the model was reading.
    let known = |id: &String| criteria.iter().any(|c| c.id == *id);
    Ok(ScreeningRun {
        id: new_uuid(),
        paper_id: paper_id.to_string(),
        screener_slot: slot,
        provider: provider_id(output.provider).into(),
        model: output.model.clone(),
        suggested_decision: recommendation.decision,
        reason: recommendation.reason.clone(),
        primary_criterion_id: recommendation.criterion_id.clone().filter(known),
        assessments: output
            .assessments
            .iter()
            .filter(|a| known(&a.criterion_id))
            .map(|a| {
                let unverified = a.unverified.then(|| {
                    a.unverified_reason
                        .clone()
                        .unwrap_or_else(|| "The quotes were not found in the paper.".into())
                });
                CriterionAssessment::new(
                    paper_id,
                    &a.criterion_id,
                    a.verdict,
                    &a.note,
                    a.citations.clone(),
                    unverified,
                )
                .with_matched_option(a.matched_option.clone())
            })
            .collect(),
        input_tokens: output.usage.input_tokens,
        output_tokens: output.usage.output_tokens,
        cost_usd: billable_cost_usd(billing, output.usage.cost_usd),
        duration_ms: output.usage.duration_ms,
        created_at: now_ms(),
    })
}

pub fn describe_ai_error(kind: ProviderKind, error: &AiError) -> String {
    let name = provider_name(kind);
    match error {
        AiError::MissingBinary(_) => format!("{name} isn't installed."),
        AiError::AuthRequired(..) if kind.uses_api_key() => {
            format!("{name} needs a valid API key.")
        }
        AiError::AuthRequired(..) => format!("{name} isn't signed in."),
        AiError::LocalOutOfMemory { model } => format!("Ran out of memory while running {model}."),
        AiError::PaperTooLong { model } => {
            format!("This paper is too long for {model} on this Mac.")
        }
        other => format!("{name} couldn't finish. {other}"),
    }
}

pub fn describe_login_error(kind: ProviderKind, error: &AiError) -> String {
    let name = provider_name(kind);
    match error {
        AiError::MissingBinary(_) => format!("{name} isn't installed."),
        AiError::AuthRequired(_, detail) => format!("Couldn't sign in to {name}. {detail}"),
        AiError::Process(detail) => {
            let detail = detail.trim();
            if detail.is_empty() {
                format!("Couldn't sign in to {name}. Sign-in didn't finish. Try again.")
            } else {
                format!("Couldn't sign in to {name}. {detail}")
            }
        }
        other => format!("Couldn't sign in to {name}. {other}"),
    }
}

impl LocusApp {
    /// Run `work` on the Tokio runtime and hand its result to `done` on the UI thread.
    pub fn run_async<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let task = self.runtime.spawn(work);
        cx.spawn(async move |this, cx| {
            if let Ok(result) = task.await {
                let _ = this.update(cx, |this, cx| done(this, result, cx));
            }
        })
        .detach();
    }

    fn effort_for_slot(&self, slot: ScreenerSlot) -> Option<&str> {
        match slot {
            ScreenerSlot::Primary => self.settings.reasoning_effort.as_deref(),
            ScreenerSlot::Secondary => self
                .settings
                .secondary_reasoning_effort
                .as_deref()
                .or(self.settings.reasoning_effort.as_deref()),
        }
    }

    /// Runs turns with the thinking effort the reviewer chose for `slot`.
    fn orchestrator(&self, target: &ProviderTarget, slot: ScreenerSlot) -> Orchestrator {
        Orchestrator {
            quota_sink: Some(self.screening.quota.clone()),
            ..Orchestrator::default()
        }
        .with_builtin_engine(Arc::clone(&self.builtin.engine))
        .with_reasoning_effort(target_effort(
            &self.accounts.models,
            target,
            self.effort_for_slot(slot),
        ))
    }

    /// Returns a `ProviderTarget` for Step-4 offline bibliography extraction only when a local
    /// model is already loaded/ready. Never cold-loads, downloads, or returns a cloud provider.
    pub(crate) fn local_extractor_ready(&self) -> Option<ProviderTarget> {
        match &self.settings.local_endpoint {
            locus_core::LocalEndpointConfig::BuiltIn => {
                match self.builtin.engine.state() {
                    locus_ai::builtin::EngineState::Ready { model, .. } => Some(ProviderTarget {
                        kind: ProviderKind::Local,
                        model: Some(model.to_string()),
                        api_key: None,
                        local: Some(locus_core::LocalEndpointConfig::BuiltIn),
                    }),
                    _ => None,
                }
            }
            endpoint @ (locus_core::LocalEndpointConfig::Ollama
            | locus_core::LocalEndpointConfig::LmStudio
            | locus_core::LocalEndpointConfig::Custom { .. }) => {
                let LocalServerState::Ready { models } = &self.accounts.local else {
                    return None;
                };
                if models.is_empty() {
                    return None;
                }
                let chosen = [
                    (self.settings.primary_provider == "local")
                        .then_some(self.settings.primary_model.as_deref())
                        .flatten(),
                    (self.settings.secondary_provider.as_deref() == Some("local"))
                        .then_some(self.settings.secondary_model.as_deref())
                        .flatten(),
                ]
                .into_iter()
                .flatten()
                .find(|slug| models.iter().any(|m| m.id == *slug))
                .map(str::to_owned)
                .or_else(|| {
                    models
                        .iter()
                        .find(|m| m.is_default)
                        .or_else(|| models.first())
                        .map(|m| m.id.clone())
                })?;
                Some(ProviderTarget {
                    kind: ProviderKind::Local,
                    model: Some(chosen),
                    api_key: None,
                    local: Some(endpoint.clone()),
                })
            }
        }
    }

    // --- Accounts ---------------------------------------------------------------------------

    /// Check who is signed in. This starts the providers' own programs, which takes seconds.
    /// A newer check supersedes one still running, which may predate a saved or removed key.
    /// Saved primary/secondary provider and model choices are never mutated here.
    pub fn refresh_provider_auth(&mut self, cx: &mut Context<Self>) {
        if simulated_limits_active() {
            return;
        }
        self.accounts.auth_gen += 1;
        let generation = self.accounts.auth_gen;
        self.accounts.checking = true;
        let work = async {
            let openrouter = async {
                let source = tokio::task::spawn_blocking(OpenRouterKeyStore::key_source).await;
                let has_key = matches!(
                    source,
                    Ok(Ok(
                        OpenRouterKeySource::EnvVar | OpenRouterKeySource::Keychain
                    ))
                );
                let verified = if has_key {
                    match tokio::task::spawn_blocking(OpenRouterKeyStore::load_api_key).await {
                        Ok(Ok(Some(key))) => Some(locus_ai::verify_openrouter_key(&key).await),
                        Ok(Ok(None)) => None,
                        Ok(Err(err)) => Some(Err(OpenRouterKeyError::Keychain(err.to_string()))),
                        Err(err) => Some(Err(OpenRouterKeyError::Network(err.to_string()))),
                    }
                } else {
                    None
                };
                (source, verified)
            };
            let direct_api = async {
                let mut results = Vec::with_capacity(DIRECT_API_PROVIDERS.len());
                for kind in DIRECT_API_PROVIDERS {
                    let Some(store) = ApiKeyStore::for_kind(kind) else {
                        continue;
                    };
                    let probed = tokio::task::spawn_blocking(move || {
                        let env_var = store.active_env_var();
                        let source = store.key_source();
                        let key = match &source {
                            Ok(ApiKeySource::EnvVar | ApiKeySource::Keychain) => store.load(),
                            _ => Ok(None),
                        };
                        (env_var, source, key)
                    })
                    .await;
                    let (env_var, has_source, verified) = match probed {
                        Ok((env_var, source, key)) => {
                            let has_source = matches!(
                                source,
                                Ok(ApiKeySource::EnvVar | ApiKeySource::Keychain)
                            );
                            let verified = if has_source {
                                match key {
                                    Ok(Some(k)) => Some(verify_api_key(kind, &k).await),
                                    Ok(None) => None,
                                    Err(err) => Some(Err(ApiKeyError::Storage(err.to_string()))),
                                }
                            } else {
                                None
                            };
                            (env_var, has_source, verified)
                        }
                        Err(err) => (None, false, Some(Err(ApiKeyError::Network(err.to_string())))),
                    };
                    results.push((kind, env_var, has_source, verified));
                }
                results
            };
            tokio::join!(
                locus_ai::check_claude_auth(),
                locus_ai::check_codex_auth(),
                locus_ai::check_antigravity_auth(),
                openrouter,
                direct_api,
            )
        };
        self.run_async(
            work,
            cx,
            move |this, (claude, codex, antigravity, (source, verified), direct_api), cx| {
                let accounts = &mut this.accounts;
                if generation != accounts.auth_gen {
                    return;
                }
                if claude.logged_in
                    && accounts
                        .login_error
                        .as_ref()
                        .is_some_and(|(k, _)| *k == ProviderKind::Claude)
                {
                    accounts.login_error = None;
                }
                if claude.installed
                    && accounts
                        .install_error
                        .as_ref()
                        .is_some_and(|(k, _)| *k == ProviderKind::Claude)
                {
                    accounts.install_error = None;
                }
                if codex.logged_in
                    && accounts
                        .login_error
                        .as_ref()
                        .is_some_and(|(k, _)| *k == ProviderKind::Codex)
                {
                    accounts.login_error = None;
                }
                if codex.installed
                    && accounts
                        .install_error
                        .as_ref()
                        .is_some_and(|(k, _)| *k == ProviderKind::Codex)
                {
                    accounts.install_error = None;
                }
                if antigravity.logged_in
                    && accounts
                        .login_error
                        .as_ref()
                        .is_some_and(|(k, _)| *k == ProviderKind::Antigravity)
                {
                    accounts.login_error = None;
                }
                if antigravity.installed
                    && accounts
                        .install_error
                        .as_ref()
                        .is_some_and(|(k, _)| *k == ProviderKind::Antigravity)
                {
                    accounts.install_error = None;
                }
                accounts.claude = Some(claude);
                accounts.codex = Some(codex);
                accounts.antigravity = Some(antigravity);
                let has_source = matches!(
                    source,
                    Ok(Ok(
                        OpenRouterKeySource::EnvVar | OpenRouterKeySource::Keychain
                    ))
                );
                let env_managed = matches!(source, Ok(Ok(OpenRouterKeySource::EnvVar)));
                accounts.openrouter_env_managed = env_managed;

                let flow_idle_or_failed = matches!(
                    accounts.openrouter_flow,
                    OpenRouterAuthFlow::Idle | OpenRouterAuthFlow::Failed(_)
                );
                if !has_source {
                    accounts.openrouter_key = Some(false);
                    accounts.openrouter_info = None;
                } else {
                    match verified {
                        Some(Ok(info)) => {
                            accounts.openrouter_key = Some(true);
                            accounts.openrouter_info = Some(info);
                            if flow_idle_or_failed {
                                accounts.openrouter_flow = OpenRouterAuthFlow::Idle;
                            }
                        }
                        Some(Err(OpenRouterKeyError::InvalidKey)) if !env_managed => {
                            accounts.openrouter_key = Some(false);
                            accounts.openrouter_info = None;
                            if flow_idle_or_failed {
                                accounts.openrouter_flow =
                                    OpenRouterAuthFlow::Failed(OpenRouterKeyError::InvalidKey);
                            }
                        }
                        // Keep a saved key usable across transient network/timeout/keychain errors.
                        _ => {
                            accounts.openrouter_key = Some(true);
                        }
                    }
                }
                for (kind, env_var, has_source, verified) in direct_api {
                    let acct = accounts.api_keys.entry(kind).or_default();
                    acct.env_var = env_var;
                    let flow_idle_or_failed =
                        matches!(acct.flow, ApiKeyFlow::Idle | ApiKeyFlow::Failed(_));
                    if !has_source {
                        acct.saved = Some(false);
                    } else {
                        match verified {
                            Some(Ok(())) => {
                                acct.saved = Some(true);
                                if flow_idle_or_failed {
                                    acct.flow = ApiKeyFlow::Idle;
                                }
                            }
                            Some(Err(ApiKeyError::InvalidKey)) if env_var.is_none() => {
                                acct.saved = Some(false);
                                if flow_idle_or_failed {
                                    acct.flow = ApiKeyFlow::Failed(ApiKeyError::InvalidKey);
                                }
                            }
                            // Preserve saved keys across transient network, timeout, permission, or storage errors.
                            _ => {
                                acct.saved = Some(true);
                            }
                        }
                    }
                }
                accounts.checking = false;
                this.maybe_auto_adopt_provider(cx);
                if this.limits_popover_open {
                    this.refresh_quotas(cx);
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub fn start_openrouter_oauth(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.accounts.openrouter_abort.take() {
            handle.abort();
        }
        self.accounts.openrouter_gen += 1;
        let generation = self.accounts.openrouter_gen;
        self.accounts.openrouter_flow = OpenRouterAuthFlow::Browser {
            generation,
            url: String::new(),
        };
        let (url_tx, mut url_rx) = tokio::sync::mpsc::unbounded_channel();
        let task = self.runtime.spawn(locus_ai::run_openrouter_oauth(move |url| {
            let _ = url_tx.send(url);
        }));
        self.accounts.openrouter_abort = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            if let Some(url) = url_rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if this.accounts.openrouter_gen == generation
                        && matches!(
                            this.accounts.openrouter_flow,
                            OpenRouterAuthFlow::Browser { .. }
                        )
                    {
                        cx.open_url(&url);
                        this.accounts.openrouter_flow =
                            OpenRouterAuthFlow::Browser { generation, url };
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let Ok(result) = task.await else {
                return;
            };
            let saved = match result {
                Ok((key, info)) => {
                    let save_res =
                        tokio::task::spawn_blocking(move || OpenRouterKeyStore::save_api_key(&key))
                            .await;
                    match save_res {
                        Ok(Ok(())) => Ok(info),
                        Ok(Err(err)) => Err(OpenRouterKeyError::Keychain(err.to_string())),
                        Err(err) => Err(OpenRouterKeyError::Keychain(err.to_string())),
                    }
                }
                Err(err) => Err(err),
            };
            let _ = this.update(cx, |this, cx| {
                if this.accounts.openrouter_gen != generation {
                    return;
                }
                this.accounts.openrouter_abort = None;
                match saved {
                    Ok(info) => {
                        this.accounts.openrouter_key = Some(true);
                        this.accounts.openrouter_info = Some(info);
                        this.accounts.openrouter_env_managed = false;
                        this.accounts.openrouter_flow = OpenRouterAuthFlow::Idle;
                        if let Some(ob) = &mut this.onboarding {
                            ob.error_message = None;
                            ob.confirm_remove_key = false;
                        }
                        this.notice("Signed in to OpenRouter", cx);
                        this.refresh_provider_models(cx);
                    }
                    Err(err) => {
                        this.accounts.openrouter_flow = OpenRouterAuthFlow::Failed(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_openrouter_flow(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.accounts.openrouter_abort.take() {
            handle.abort();
        }
        self.accounts.openrouter_gen += 1;
        self.accounts.openrouter_flow = OpenRouterAuthFlow::Idle;
        if let Some(ob) = &mut self.onboarding {
            ob.error_message = None;
        }
        cx.notify();
    }

    pub fn copy_openrouter_oauth_url(&mut self, cx: &mut Context<Self>) {
        let OpenRouterAuthFlow::Browser { url, .. } = &self.accounts.openrouter_flow else {
            return;
        };
        if url.is_empty() {
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
        self.notice("Sign-in link copied", cx);
    }

    pub fn verify_and_save_openrouter_key(
        &mut self,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = input.read(cx).value().trim().to_string();
        if key.is_empty() {
            return;
        }
        if let Some(handle) = self.accounts.openrouter_abort.take() {
            handle.abort();
        }
        self.accounts.openrouter_gen += 1;
        let generation = self.accounts.openrouter_gen;
        self.accounts.openrouter_flow = OpenRouterAuthFlow::Verifying { generation };
        let window_handle: AnyWindowHandle = window.window_handle();
        let task = self
            .runtime
            .spawn(async move { locus_ai::save_and_verify_openrouter_key(&key).await });
        self.accounts.openrouter_abort = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let Ok(result) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.accounts.openrouter_gen != generation {
                    return;
                }
                this.accounts.openrouter_abort = None;
                match result {
                    Ok(info) => {
                        let _ = cx.update_window(window_handle, |_, window, cx| {
                            input.update(cx, |i, cx| i.set_value("", window, cx));
                        });
                        this.accounts.openrouter_key = Some(true);
                        this.accounts.openrouter_info = Some(info);
                        this.accounts.openrouter_env_managed = false;
                        this.accounts.openrouter_flow = OpenRouterAuthFlow::Idle;
                        if let Some(ob) = &mut this.onboarding {
                            ob.error_message = None;
                            ob.confirm_remove_key = false;
                        }
                        this.notice("OpenRouter key verified and saved", cx);
                        this.refresh_provider_models(cx);
                    }
                    Err(err) => {
                        // Keep the draft in `input` so recoverable errors can be retried easily.
                        this.accounts.openrouter_flow = OpenRouterAuthFlow::Failed(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remove_openrouter_key(&mut self, cx: &mut Context<Self>) {
        self.cancel_openrouter_flow(cx);
        let work = async { tokio::task::spawn_blocking(OpenRouterKeyStore::delete_api_key).await };
        self.run_async(work, cx, |this, result, cx| {
            match result {
                Ok(Ok(())) => {
                    this.accounts.openrouter_key = Some(false);
                    this.accounts.openrouter_info = None;
                    this.accounts.openrouter_flow = OpenRouterAuthFlow::Idle;
                }
                Ok(Err(err)) => {
                    this.accounts.openrouter_flow =
                        OpenRouterAuthFlow::Failed(OpenRouterKeyError::Keychain(err.to_string()));
                }
                Err(err) => {
                    this.accounts.openrouter_flow =
                        OpenRouterAuthFlow::Failed(OpenRouterKeyError::Keychain(err.to_string()));
                }
            }
            this.refresh_provider_auth(cx);
        });
    }

    pub fn verify_and_save_api_key(
        &mut self,
        kind: ProviderKind,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind == ProviderKind::OpenRouter {
            self.verify_and_save_openrouter_key(input, window, cx);
            return;
        }
        let Some(store) = ApiKeyStore::for_kind(kind) else {
            return;
        };
        let key = input.read(cx).value().trim().to_string();
        if key.is_empty() {
            return;
        }
        let acct = self.accounts.api_keys.entry(kind).or_default();
        if let Some(handle) = acct.abort.take() {
            handle.abort();
        }
        acct.generation += 1;
        let generation = acct.generation;
        acct.flow = ApiKeyFlow::Verifying;
        let window_handle: AnyWindowHandle = window.window_handle();
        let task = self.runtime.spawn(async move {
            verify_api_key(kind, &key).await?;
            let key_to_save = key;
            tokio::task::spawn_blocking(move || store.save(&key_to_save))
                .await
                .map_err(|err| ApiKeyError::Storage(err.to_string()))?
                .map_err(|err| ApiKeyError::Storage(err.to_string()))
        });
        acct.abort = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let Ok(result) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let saved_ok = {
                    let Some(acct) = this.accounts.api_keys.get_mut(&kind) else {
                        return;
                    };
                    if acct.generation != generation {
                        return;
                    }
                    acct.abort = None;
                    match result {
                        Ok(()) => {
                            let _ = cx.update_window(window_handle, |_, window, cx| {
                                input.update(cx, |i, cx| i.set_value("", window, cx));
                            });
                            acct.saved = Some(true);
                            acct.env_var = None;
                            acct.flow = ApiKeyFlow::Idle;
                            true
                        }
                        Err(err) => {
                            acct.flow = ApiKeyFlow::Failed(err);
                            false
                        }
                    }
                };
                if saved_ok {
                    if let Some(ob) = &mut this.onboarding {
                        ob.error_message = None;
                        ob.confirm_remove_key = false;
                    }
                    if let crate::modals::ActiveModal::Settings(form) = &mut this.modal {
                        form.confirm_remove_key = false;
                    }
                    this.notice(
                        format!("{} key verified and saved", provider_name(kind)),
                        cx,
                    );
                    this.refresh_provider_models(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_api_key_flow(&mut self, kind: ProviderKind, cx: &mut Context<Self>) {
        if kind == ProviderKind::OpenRouter {
            self.cancel_openrouter_flow(cx);
            return;
        }
        let acct = self.accounts.api_keys.entry(kind).or_default();
        if let Some(handle) = acct.abort.take() {
            handle.abort();
        }
        acct.generation += 1;
        acct.flow = ApiKeyFlow::Idle;
        if let Some(ob) = &mut self.onboarding {
            ob.error_message = None;
        }
        cx.notify();
    }

    pub fn remove_api_key(&mut self, kind: ProviderKind, cx: &mut Context<Self>) {
        if kind == ProviderKind::OpenRouter {
            self.remove_openrouter_key(cx);
            return;
        }
        let Some(store) = ApiKeyStore::for_kind(kind) else {
            return;
        };
        self.cancel_api_key_flow(kind, cx);
        let work = async move { tokio::task::spawn_blocking(move || store.delete()).await };
        self.run_async(work, cx, move |this, result, cx| {
            let acct = this.accounts.api_keys.entry(kind).or_default();
            match result {
                Ok(Ok(())) => {
                    acct.saved = Some(false);
                    acct.flow = ApiKeyFlow::Idle;
                }
                Ok(Err(err)) => {
                    acct.flow = ApiKeyFlow::Failed(ApiKeyError::Storage(err.to_string()));
                }
                Err(err) => {
                    acct.flow = ApiKeyFlow::Failed(ApiKeyError::Storage(err.to_string()));
                }
            }
            this.refresh_provider_auth(cx);
        });
    }

    /// Run a provider CLI's standalone installer. Only invoked by explicit user click.
    pub fn start_provider_install(&mut self, kind: ProviderKind, cx: &mut Context<Self>) {
        if kind.uses_api_key() {
            return;
        }
        if let Some(handle) = self.accounts.install_abort.take() {
            handle.abort();
        }
        self.accounts.install_gen += 1;
        let generation = self.accounts.install_gen;
        self.accounts.installing = Some(kind);
        if self
            .accounts
            .install_error
            .as_ref()
            .is_some_and(|(k, _)| *k == kind)
        {
            self.accounts.install_error = None;
        }
        let task = self.runtime.spawn(locus_ai::run_provider_install(kind));
        self.accounts.install_abort = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let Ok(result) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.accounts.install_gen != generation {
                    return;
                }
                this.accounts.install_abort = None;
                this.accounts.installing = None;
                match result {
                    Ok(()) => {
                        this.accounts.install_error = None;
                        this.notice(format!("Installed {}", provider_name(kind)), cx);
                        this.refresh_provider_auth(cx);
                        this.refresh_provider_models(cx);
                    }
                    Err(msg) => {
                        this.accounts.install_error = Some((kind, msg));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_provider_install(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.accounts.install_abort.take() {
            handle.abort();
        }
        self.accounts.install_gen += 1;
        if self.accounts.installing.take().is_some() {
            cx.notify();
        }
    }

    /// Stop any in-flight CLI browser sign-in so the reviewer can re-check or restart it.
    pub fn cancel_provider_login(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.accounts.login_abort.take() {
            handle.abort();
        }
        self.accounts.login_gen += 1;
        self.accounts.login_url = None;
        if self.accounts.signing_in.take().is_some() {
            if let Some(ob) = &mut self.onboarding {
                ob.error_message = None;
            }
            cx.notify();
        }
    }

    pub fn copy_provider_login_url(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.accounts.login_url.clone() else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(url));
        self.notice("Sign-in link copied", cx);
    }

    pub fn sign_out_provider(&mut self, kind: ProviderKind, cx: &mut Context<Self>) {
        if self.accounts.signing_out.is_some() || self.accounts.signing_in.is_some() {
            return;
        }
        self.accounts.signing_out = Some(kind);
        self.run_async(
            locus_ai::run_provider_logout(kind),
            cx,
            move |this, result, cx| {
                this.accounts.signing_out = None;
                if result.is_err() {
                    this.notice(
                        format!(
                            "Couldn't sign out of {}. Check the provider CLI.",
                            provider_name(kind)
                        ),
                        cx,
                    );
                } else {
                    // The next account must not start with this one's limits.
                    this.clear_provider_quota_on_sign_out(kind);
                }
                this.refresh_provider_auth(cx);
                this.refresh_provider_models(cx);
                cx.notify();
            },
        );
        cx.notify();
    }

    /// Launch a provider's real CLI OAuth browser sign-in flow and refresh status when it finishes.
    /// Calling this while a sign-in is already running cancels the stale attempt and starts fresh.
    pub fn start_provider_login(&mut self, kind: ProviderKind, cx: &mut Context<Self>) {
        if let Some(handle) = self.accounts.login_abort.take() {
            handle.abort();
        }
        self.accounts.login_gen += 1;
        let generation = self.accounts.login_gen;
        self.accounts.signing_in = Some(kind);
        self.accounts.login_url = None;
        if self
            .accounts
            .login_error
            .as_ref()
            .is_some_and(|(k, _)| *k == kind)
        {
            self.accounts.login_error = None;
        }
        if let Some(ob) = &mut self.onboarding {
            ob.error_message = None;
        }
        self.notice(
            format!(
                "Finish signing in to {} in your browser…",
                provider_name(kind)
            ),
            cx,
        );
        let (url_tx, mut url_rx) = tokio::sync::mpsc::unbounded_channel();
        let task = self
            .runtime
            .spawn(locus_ai::run_provider_login_with_url(kind, Some(url_tx)));
        self.accounts.login_abort = Some(task.abort_handle());
        cx.spawn(async move |this, cx| {
            while let Some(url) = url_rx.recv().await {
                let keep = this
                    .update(cx, |this, cx| {
                        if this.accounts.login_gen == generation
                            && this.accounts.signing_in == Some(kind)
                        {
                            this.accounts.login_url = Some(url);
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let Ok(result) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.accounts.login_gen != generation {
                    return;
                }
                this.accounts.login_abort = None;
                this.accounts.login_url = None;
                if this.accounts.signing_in == Some(kind) {
                    this.accounts.signing_in = None;
                }
                match result {
                    Ok(()) => {
                        this.accounts.login_error = None;
                        if let Some(ob) = &mut this.onboarding {
                            ob.error_message = None;
                        }
                        this.notice(format!("Signed in to {}", provider_name(kind)), cx);
                        this.refresh_provider_auth(cx);
                        this.refresh_provider_models(cx);
                    }
                    Err(e) => {
                        let msg = describe_login_error(kind, &e);
                        this.accounts.login_error = Some((kind, msg.clone()));
                        if let Some(ob) = &mut this.onboarding {
                            ob.error_message = Some(msg.clone());
                        }
                        this.notice(msg, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Show the last discovered models until discovery answers.
    pub fn load_cached_provider_models(&mut self) {
        if let Ok(Some(json)) = self.store.get_pref(MODELS_PREF)
            && let Ok(models) = serde_json::from_str(&json)
        {
            self.accounts.models = models;
        }
    }

    /// Ask each provider which models it offers now.
    pub fn refresh_provider_models(&mut self, cx: &mut Context<Self>) {
        self.accounts.models_gen += 1;
        let generation = self.accounts.models_gen;
        self.accounts.models_checking = true;
        let work = locus_ai::discover_all_models();
        self.run_async(work, cx, move |this, found, cx| {
            if generation != this.accounts.models_gen {
                return;
            }
            merge_models(&mut this.accounts.models, found);
            this.accounts.models_loaded = true;
            this.accounts.models_checking = false;
            // Only a cache, so failing to write it is not worth telling the reviewer.
            if let Ok(json) = serde_json::to_string(&this.accounts.models) {
                let _ = this.store.set_pref(MODELS_PREF, &json);
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Whether the AI can be used now. Explains itself in a notice when it can't.
    pub fn ai_is_available(&mut self, targets: &[ProviderKind], cx: &mut Context<Self>) -> bool {
        if self.tutorial_is_open() {
            self.notice("The tutorial has no AI. Create a project to use it.", cx);
            return false;
        }
        let billings: Vec<ProviderBilling> =
            targets.iter().map(|&k| self.accounts.billing(k)).collect();
        let problem = limit_reached(
            &self.store,
            &self.settings,
            self.session_start_ms,
            &billings,
        )
        .or_else(|| targets.iter().find_map(|k| self.accounts.problem(*k)));
        if let Some(problem) = problem {
            self.notice_with(problem, NoticeAction::OpenSettings, cx);
        }
        problem.is_none()
    }

    pub fn load_failed_screens(&mut self) {
        self.failed_screens = load_failed_screens(&self.store);
        self.screening.failed_loaded = true;
    }

    fn ensure_failed_screens_loaded(&mut self) {
        if !self.screening.failed_loaded && self.failed_screens.is_empty() {
            self.load_failed_screens();
        }
    }

    fn persist_failed_screens(&mut self, cx: &mut Context<Self>) {
        let res = save_failed_screens(&self.store, &self.failed_screens);
        self.saved(res, cx);
    }

    pub fn current_project_failed_screens(&self) -> Vec<FailedScreen> {
        let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.as_str()) else {
            return Vec::new();
        };
        if self.screening.failed_loaded || !self.failed_screens.is_empty() {
            self.failed_screens
                .iter()
                .filter(|f| f.project_id == project_id)
                .cloned()
                .collect()
        } else {
            load_failed_screens(&self.store)
                .into_iter()
                .filter(|f| f.project_id == project_id)
                .collect()
        }
    }

    pub(crate) fn upsert_failed_screen(
        &mut self,
        project_id: &str,
        paper_id: &str,
        slot: ScreenerSlot,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        self.ensure_failed_screens_loaded();
        if let Some(existing) = self.failed_screens.iter_mut().find(|f| {
            f.project_id == project_id && f.paper_id == paper_id && f.slot == slot
        }) {
            existing.message = message.to_string();
        } else {
            self.failed_screens.push(FailedScreen {
                project_id: project_id.to_string(),
                paper_id: paper_id.to_string(),
                slot,
                message: message.to_string(),
            });
        }
        self.persist_failed_screens(cx);
    }

    fn clear_failed_screen(
        &mut self,
        project_id: &str,
        paper_id: &str,
        slot: ScreenerSlot,
        cx: &mut Context<Self>,
    ) {
        self.ensure_failed_screens_loaded();
        let before = self.failed_screens.len();
        self.failed_screens
            .retain(|f| !(f.project_id == project_id && f.paper_id == paper_id && f.slot == slot));
        if self.failed_screens.len() != before {
            self.persist_failed_screens(cx);
        }
    }

    // --- Screening --------------------------------------------------------------------------

    pub fn analyze_current_paper(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current().map(|e| e.paper.id.clone()) else {
            return;
        };
        if self.current().is_some_and(|e| e.paper.file_path.is_empty()) {
            self.notice("Link a PDF before analyzing", cx);
            return;
        }
        // Asking by name moves a waiting paper out of the batch and starts it now.
        let waiting = self
            .current()
            .is_some_and(|e| e.job == Some(PaperJob::Queued));
        if waiting {
            self.screening.forget(&id);
        }
        self.analyze(vec![id], Lane::Direct, self.configured_screeners(), cx);
    }

    /// Open a paper and have it read, whether or not it has been before.
    pub fn analyze_paper(&mut self, paper_id: &str, cx: &mut Context<Self>) {
        let Some(idx) = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.papers.iter().position(|e| e.paper.id == paper_id))
        else {
            return;
        };
        self.commit_note(cx);
        self.select_paper(idx, cx);
        self.analyze_current_paper(cx);
    }

    /// Have only one screener slot read the current paper. Running Screener 2 before a primary
    /// run exists runs both, as there is nothing to compare against.
    pub fn analyze_slot(&mut self, slot: ScreenerSlot, cx: &mut Context<Self>) {
        let Some(entry) = self.current() else {
            return;
        };
        if entry.paper.file_path.is_empty() {
            self.notice("Link a PDF before analyzing", cx);
            return;
        }
        let id = entry.paper.id.clone();
        let screeners = match slot {
            ScreenerSlot::Primary => {
                let target = primary_target(&self.settings, &self.accounts.models);
                Screeners::One {
                    slot: ScreenerSlot::Primary,
                    billing: self.accounts.billing(target.kind),
                    target,
                }
            }
            ScreenerSlot::Secondary => {
                if dual_conflict(&self.settings, &self.accounts.models).is_some() {
                    return;
                }
                let Some(target) = secondary_target(&self.settings, &self.accounts.models) else {
                    return;
                };
                if entry.primary_run.is_some() {
                    Screeners::One {
                        slot: ScreenerSlot::Secondary,
                        billing: self.accounts.billing(target.kind),
                        target,
                    }
                } else {
                    self.configured_screeners()
                }
            }
        };
        if entry.job == Some(PaperJob::Queued) {
            self.screening.forget(&id);
        }
        self.analyze(vec![id], Lane::Direct, screeners, cx);
    }

    /// Re-analyze the current paper following the active lens when dual screening is shown.
    pub fn analyze_lens(&mut self, cx: &mut Context<Self>) {
        if self.lens_row_visible_live() && dual_ready(&self.settings, &self.accounts.models) {
            match self.dual_lens {
                DualViewLens::Both => self.analyze_current_paper(cx),
                DualViewLens::Primary => self.analyze_slot(ScreenerSlot::Primary, cx),
                DualViewLens::Secondary => self.analyze_slot(ScreenerSlot::Secondary, cx),
            }
        } else {
            self.analyze_current_paper(cx);
        }
    }

    /// One or two screeners, as set up in Settings. A second that matches the first is dropped.
    fn configured_screeners(&self) -> Screeners {
        let primary = primary_target(&self.settings, &self.accounts.models);
        let primary_billing = self.accounts.billing(primary.kind);
        let secondary = secondary_target(&self.settings, &self.accounts.models)
            .filter(|_| dual_conflict(&self.settings, &self.accounts.models).is_none());
        match secondary {
            Some(secondary) => {
                let secondary_billing = self.accounts.billing(secondary.kind);
                Screeners::Both {
                    primary,
                    primary_billing,
                    secondary,
                    secondary_billing,
                }
            }
            None => Screeners::One {
                slot: ScreenerSlot::Primary,
                target: primary,
                billing: primary_billing,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn configured_screener_slots(&self) -> Vec<ScreenerSlot> {
        self.configured_screeners().slots()
    }

    fn estimate_input_for<'a>(
        &self,
        target: &'a ProviderTarget,
        billing: ProviderBilling,
        model_id: &'a str,
    ) -> ScreenerEstimateInput<'a> {
        let price = models_for_provider(&self.accounts.models, target.kind, true)
            .iter()
            .find(|m| m.id == model_id)
            .and_then(|m| m.price);
        let provider = provider_id(target.kind);
        let past_samples = self
            .workspace
            .as_ref()
            .map(|ws| {
                ws.papers
                    .iter()
                    .flat_map(|entry| {
                        let pages = entry.paper.page_count;
                        [entry.primary_run.as_ref(), entry.secondary_run.as_ref()]
                            .into_iter()
                            .flatten()
                            .filter(move |run| {
                                run.provider == provider
                                    && (run.model == model_id || model_id == "default")
                            })
                            .filter_map(move |run| run.cost_usd.map(|c| (pages, c)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        ScreenerEstimateInput {
            kind: target.kind,
            billing,
            model: model_id,
            price,
            past_samples,
        }
    }

    pub fn estimate_batch_for_ids(
        &self,
        paper_ids: &[String],
        slots: Option<&[ScreenerSlot]>,
    ) -> Option<BatchCostEstimate> {
        let ws = self.workspace.as_ref()?;
        let page_counts: Vec<u32> = paper_ids
            .iter()
            .map(|id| ws.paper(id).map_or(0, |e| e.paper.page_count))
            .collect();
        let primary = primary_target(&self.settings, &self.accounts.models);
        let primary_model = effective_model(&self.accounts.models, &primary)
            .unwrap_or_else(|| "default".to_string());
        let primary_billing = self.accounts.billing(primary.kind);
        let secondary = secondary_target(&self.settings, &self.accounts.models)
            .filter(|_| dual_conflict(&self.settings, &self.accounts.models).is_none());
        let secondary_model = secondary
            .as_ref()
            .and_then(|s| effective_model(&self.accounts.models, s))
            .unwrap_or_else(|| "default".to_string());
        let secondary_billing = secondary
            .as_ref()
            .map(|s| self.accounts.billing(s.kind));
        let include = |slot: ScreenerSlot| slots.is_none_or(|list| list.contains(&slot));
        let mut inputs = Vec::new();
        if include(ScreenerSlot::Primary) {
            inputs.push(self.estimate_input_for(&primary, primary_billing, &primary_model));
        }
        if include(ScreenerSlot::Secondary)
            && let (Some(sec), Some(sec_billing)) = (&secondary, secondary_billing)
        {
            inputs.push(self.estimate_input_for(sec, sec_billing, &secondary_model));
        }
        estimate_batch_cost(&ws.project.id, paper_ids, &page_counts, &inputs)
    }

    pub fn estimate_retry_cost(&self) -> Option<BatchCostEstimate> {
        let failed = self.current_project_failed_screens();
        if failed.is_empty() {
            return None;
        }
        let mut ids: Vec<String> = Vec::new();
        let mut slots: Vec<ScreenerSlot> = Vec::new();
        for f in &failed {
            if !ids.contains(&f.paper_id) {
                ids.push(f.paper_id.clone());
            }
            if !slots.contains(&f.slot) {
                slots.push(f.slot);
            }
        }
        self.estimate_batch_for_ids(&ids, Some(&slots))
    }

    /// Clicking "Analyze all": opens an inline cost preview when any active screener is
    /// API-billed; starts immediately for subscriptions and local models.
    pub fn request_analyze_all(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let ids = ws.waiting_for_ai();
        if ids.is_empty() {
            return;
        }
        let screeners = self.configured_screeners();
        let any_checking = screeners.kinds().into_iter().any(|kind| {
            matches!(
                self.accounts.connection(kind),
                ProviderConnection::Checking
            )
        });
        if self.accounts.checking && any_checking {
            self.notice("Checking accounts… Try again in a moment.", cx);
            return;
        }
        if let Some(estimate) = self.estimate_batch_for_ids(&ids, None) {
            self.pending_batch = Some(estimate);
            cx.notify();
        } else {
            self.pending_batch = None;
            self.analyze_all_unscreened(cx);
        }
    }

    pub fn confirm_pending_batch(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_batch.clone() else {
            return;
        };
        let ids = self
            .workspace
            .as_ref()
            .map(|ws| ws.waiting_for_ai())
            .unwrap_or_default();
        if ids.is_empty() {
            self.pending_batch = None;
            cx.notify();
            return;
        }
        let fresh = self.estimate_batch_for_ids(&ids, None);
        match fresh {
            Some(estimate) if estimate.fingerprint != pending.fingerprint => {
                self.pending_batch = Some(estimate);
                self.notice("Batch changed. Review the updated estimate.", cx);
                cx.notify();
            }
            _ => {
                self.pending_batch = None;
                self.analyze_all_unscreened(cx);
            }
        }
    }

    pub fn cancel_pending_batch(&mut self, cx: &mut Context<Self>) {
        self.pending_batch = None;
        cx.notify();
    }

    pub fn analyze_all_unscreened(&mut self, cx: &mut Context<Self>) {
        let ids = self
            .workspace
            .as_ref()
            .map(|ws| ws.waiting_for_ai())
            .unwrap_or_default();
        self.analyze(ids, Lane::Batch, self.configured_screeners(), cx);
    }

    /// Retry only the failed slots for the currently open project, leaving other projects'
    /// persisted failures untouched.
    pub fn retry_failed(&mut self, cx: &mut Context<Self>) {
        self.ensure_failed_screens_loaded();
        let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            return;
        };
        let mut by_paper: HashMap<String, (bool, bool)> = HashMap::new();
        for f in &self.failed_screens {
            if f.project_id != project_id {
                continue;
            }
            let entry = by_paper.entry(f.paper_id.clone()).or_default();
            match f.slot {
                ScreenerSlot::Primary => entry.0 = true,
                ScreenerSlot::Secondary => entry.1 = true,
            }
        }
        let mut primary_only = Vec::new();
        let mut secondary_only = Vec::new();
        let mut both = Vec::new();
        for (paper_id, (p, s)) in by_paper {
            match (p, s) {
                (true, true) => both.push(paper_id),
                (true, false) => primary_only.push(paper_id),
                (false, true) => secondary_only.push(paper_id),
                (false, false) => {}
            }
        }
        // Fallback for any in-memory failure not yet mirrored in `failed_screens`.
        for id in std::mem::take(&mut self.screening.failed) {
            if !both.contains(&id) && !primary_only.contains(&id) && !secondary_only.contains(&id) {
                primary_only.push(id);
            }
        }

        let primary = primary_target(&self.settings, &self.accounts.models);
        let primary_billing = self.accounts.billing(primary.kind);
        let secondary = secondary_target(&self.settings, &self.accounts.models)
            .filter(|_| dual_conflict(&self.settings, &self.accounts.models).is_none());
        let secondary_billing = secondary.as_ref().map(|s| self.accounts.billing(s.kind));

        if !both.is_empty() {
            self.analyze(both, Lane::Batch, self.configured_screeners(), cx);
        }
        if !primary_only.is_empty() {
            self.analyze(
                primary_only,
                Lane::Batch,
                Screeners::One {
                    slot: ScreenerSlot::Primary,
                    target: primary,
                    billing: primary_billing,
                },
                cx,
            );
        }
        if !secondary_only.is_empty() {
            if let (Some(sec), Some(sec_billing)) = (secondary, secondary_billing) {
                self.analyze(
                    secondary_only,
                    Lane::Batch,
                    Screeners::One {
                        slot: ScreenerSlot::Secondary,
                        target: sec,
                        billing: sec_billing,
                    },
                    cx,
                );
            } else {
                for paper_id in secondary_only {
                    self.clear_failed_screen(&project_id, &paper_id, ScreenerSlot::Secondary, cx);
                }
            }
        }
    }

    pub fn dismiss_batch(&mut self, cx: &mut Context<Self>) {
        self.screening.clear_batch();
        if let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) {
            self.ensure_failed_screens_loaded();
            let before = self.failed_screens.len();
            self.failed_screens.retain(|f| f.project_id != project_id);
            if self.failed_screens.len() != before {
                self.persist_failed_screens(cx);
            }
        }
        cx.notify();
    }

    pub fn set_batch_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        if paused {
            self.screening.batch.pause();
        } else {
            self.screening.consecutive_failure = None;
            self.screening.batch_pause_reason = None;
            self.screening.batch.resume();
        }
        cx.notify();
    }

    pub fn cancel_batch(&mut self, cx: &mut Context<Self>) {
        self.screening.batch.cancel_all();
        self.screening.batch.resume();
        self.dismiss_batch(cx);
    }

    pub fn cancel_current_paper(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current().map(|e| e.paper.id.clone()) else {
            return;
        };
        self.screening.forget(&id);
        cx.notify();
    }

    fn analyze(
        &mut self,
        paper_ids: Vec<String>,
        lane: Lane,
        screeners: Screeners,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = &self.workspace else {
            return;
        };
        if paper_ids.is_empty() {
            return;
        }
        if !ws.has_approved_criteria() {
            self.notice_with(
                "Approve at least one criterion first.",
                NoticeAction::EditProtocol,
                cx,
            );
            return;
        }
        let effort = |slot, target| {
            target_effort(&self.accounts.models, target, self.effort_for_slot(slot))
        };
        let (reasoning_effort, secondary_effort) = match &screeners {
            Screeners::One { slot, target, .. } => (effort(*slot, target), None),
            Screeners::Both {
                primary, secondary, ..
            } => (
                effort(ScreenerSlot::Primary, primary),
                effort(ScreenerSlot::Secondary, secondary),
            ),
        };
        let (primary_name, secondary_name) = match &screeners {
            Screeners::One { target, .. } => {
                let model = effective_model(&self.accounts.models, target);
                (
                    identity_for_model(&self.accounts.models, target.kind, model.as_deref()).name,
                    None,
                )
            }
            Screeners::Both {
                primary, secondary, ..
            } => {
                let p_model = effective_model(&self.accounts.models, primary);
                let s_model = effective_model(&self.accounts.models, secondary);
                let [first, second] = pair_identities(
                    identity_for_model(&self.accounts.models, primary.kind, p_model.as_deref()),
                    identity_for_model(&self.accounts.models, secondary.kind, s_model.as_deref()),
                );
                (first.name, Some(second.name))
            }
        };
        let plan = Arc::new(ScreeningPlan {
            screeners,
            primary_name,
            secondary_name,
            criteria: ws.criteria.clone(),
            send_images: self.settings.send_table_figure_images,
            auto_ocr: self.settings.auto_ocr_scanned,
            reasoning_effort,
            secondary_effort,
            builtin_engine: Arc::clone(&self.builtin.engine),
            quota_sink: Some(self.screening.quota.clone()),
        });
        if !self.ai_is_available(&plan.screeners.kinds(), cx) {
            return;
        }

        let concurrency = self.settings.max_concurrency.max(1) as usize;
        if self.screening.concurrency != concurrency && self.screening.is_idle() {
            let _in_runtime = self.runtime.enter();
            self.screening = Screening::new(concurrency, cx);
        }
        let billings = plan.screeners.billings();
        if lane == Lane::Batch {
            for b in billings {
                if !self.screening.batch_billings.contains(&b) {
                    self.screening.batch_billings.push(b);
                }
            }
        }
        if lane == Lane::Batch
            && !self
                .screening
                .batch_status()
                .is_some_and(|batch| batch.is_active())
        {
            self.screening.clear_batch();
            self.screening.batch_billings = plan.screeners.billings();
        }

        for id in paper_ids {
            let Some(ws) = &mut self.workspace else {
                return;
            };
            let project_id = ws.project.id.clone();
            // A study without its PDF has nothing to read.
            let Some(entry) = ws.paper_mut(&id).filter(|e| !e.paper.file_path.is_empty()) else {
                continue;
            };
            let source = PaperSource {
                paper_id: id.clone(),
                project_id,
                path: PathBuf::from(&entry.paper.file_path),
                store: self.store.clone(),
                loaded: match &entry.pdf {
                    PdfState::Ready {
                        pdf,
                        text,
                        from_ocr,
                        ..
                    } => Some((pdf.clone(), text.clone(), *from_ocr)),
                    _ => None,
                },
            };
            let queue = match lane {
                Lane::Direct => &self.screening.direct,
                Lane::Batch => &self.screening.batch,
            };
            let job = screen(source, plan.clone(), self.screening.steps.clone());
            self.screening.discarded.remove(&id);
            if queue.enqueue(id.clone(), job) {
                self.screening
                    .running
                    .insert(id.clone(), plan.screeners.slots());
                entry.job = Some(PaperJob::Queued);
                if lane == Lane::Batch {
                    self.screening.batch_total += 1;
                    self.screening.batch_left.insert(id);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn on_queue_event(
        &mut self,
        lane: Lane,
        event: QueueEvent<PaperOutcome>,
        cx: &mut Context<Self>,
    ) {
        let settled = match event {
            QueueEvent::Started { paper_id } => {
                if let Some(entry) = self.paper_mut(&paper_id) {
                    entry.job = Some(analyzing("Reading the paper"));
                }
                None
            }
            QueueEvent::Cancelled { paper_id } => {
                // A paper moved to the direct queue is cancelled here and queued again there.
                let still_working = self.screening.jobs().contains_key(&paper_id);
                if !still_working {
                    self.screening.running.remove(&paper_id);
                }
                if let Some(entry) = self.paper_mut(&paper_id)
                    && !still_working
                {
                    entry.job = None;
                }
                None
            }
            QueueEvent::Crashed { paper_id } => {
                let slots = self
                    .screening
                    .running
                    .remove(&paper_id)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| vec![ScreenerSlot::Primary]);
                let message = "The analysis stopped unexpectedly.";
                if slots.contains(&ScreenerSlot::Primary) {
                    self.record_failure(&paper_id, message, cx);
                } else {
                    if let Some(entry) = self.paper_mut(&paper_id) {
                        entry.job = None;
                    }
                    self.notice(message, cx);
                }
                if let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) {
                    for slot in slots {
                        self.upsert_failed_screen(&project_id, &paper_id, slot, message, cx);
                    }
                }
                if lane == Lane::Batch {
                    self.handle_batch_failure(message, cx);
                }
                Some((paper_id, false))
            }
            QueueEvent::Finished { paper_id, output } => {
                let ok = self.finish_screening(output, cx);
                if lane == Lane::Batch && ok {
                    self.screening.clear_consecutive_failure();
                }
                Some((paper_id, ok))
            }
        };
        if lane == Lane::Batch {
            if let Some((paper_id, ok)) = settled
                && self.screening.batch_left.remove(&paper_id)
                && !ok
            {
                self.screening.failed.push(paper_id);
            }
            self.watch_batch(cx);
        }
        cx.notify();
    }

    fn handle_batch_failure(&mut self, message: &str, cx: &mut Context<Self>) {
        if self.screening.note_consecutive_failure(message) {
            let reason = format!(
                "Paused after {CONSECUTIVE_FAILURE_PAUSE} identical failures: {}",
                message.trim()
            );
            self.screening.batch_pause_reason = Some(reason.clone());
            self.screening.batch.pause();
            self.notice_with(reason, NoticeAction::OpenSettings, cx);
        }
    }

    /// Pause a batch that has reached a limit, and clear one that has finished.
    fn watch_batch(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = self.screening.batch_status() else {
            return;
        };
        if !batch.is_active() {
            if batch.failed == 0 {
                self.screening.batch_total = 0;
                self.screening.consecutive_failure = None;
                self.screening.batch_pause_reason = None;
                let papers = if batch.total == 1 { "paper" } else { "papers" };
                self.notice(format!("Analyzed {} {papers}", batch.total), cx);
            }
            self.refresh_quotas(cx);
        } else if !batch.paused {
            let billings = if self.screening.batch_billings.is_empty() {
                self.configured_screeners().billings()
            } else {
                self.screening.batch_billings.clone()
            };
            if let Some(limit) = limit_reached(
                &self.store,
                &self.settings,
                self.session_start_ms,
                &billings,
            ) {
                self.screening.batch.pause();
                self.notice_with(
                    format!("{limit} The rest are paused."),
                    NoticeAction::OpenSettings,
                    cx,
                );
            }
        }
    }

    fn record_failure(&mut self, paper_id: &str, message: &str, cx: &mut Context<Self>) {
        let result = self
            .store
            .set_paper_status(paper_id, PaperStatus::Error, Some(message));
        self.saved(result, cx);
        if let Some(entry) = self.paper_mut(paper_id) {
            entry.job = None;
            entry.paper.status = PaperStatus::Error;
            entry.paper.error_message = Some(message.to_string());
        }
    }

    /// Save a paper's results, whichever project is open by now. Returns whether the paper has
    /// a suggestion to show for it.
    pub fn finish_screening(&mut self, outcome: PaperOutcome, cx: &mut Context<Self>) -> bool {
        let PaperOutcome {
            paper_id,
            project_id,
            attempted_slots,
            recognized,
            results,
        } = outcome;
        // The paper may have been removed, moved or reset while it was being read.
        self.screening.running.remove(&paper_id);
        if self.screening.discarded.contains(&paper_id)
            || matches!(self.store.get_paper(&paper_id), Ok(None))
        {
            return false;
        }
        if let Some(Recognized { pdf, text, words }) = recognized {
            let result = self.store.save_paper_ocr_pages(&paper_id, &words);
            self.saved(result, cx);
            let flags = self.workspace.as_ref().map(|ws| ws.flags.clone());
            if let Some(entry) = self.paper_mut(&paper_id) {
                entry.flag_hits = scan_document_flags(&text, &flags.unwrap_or_default());
                self.set_pdf(&paper_id, PdfState::ready(pdf, text, true), cx);
            }
        }
        let results = match results {
            Ok(results) => results,
            Err(problem) => {
                let slots = if attempted_slots.is_empty() {
                    vec![ScreenerSlot::Primary]
                } else {
                    attempted_slots
                };
                if slots.contains(&ScreenerSlot::Primary) {
                    self.record_failure(&paper_id, &problem, cx);
                } else {
                    if let Some(entry) = self.paper_mut(&paper_id) {
                        entry.job = None;
                    }
                    self.notice(problem.clone(), cx);
                }
                for slot in slots {
                    self.upsert_failed_screen(&project_id, &paper_id, slot, &problem, cx);
                }
                if self.screening.batch_left.contains(&paper_id) {
                    self.handle_batch_failure(&problem, cx);
                }
                return false;
            }
        };

        for screener_result in &results {
            if let Ok(output) = &screener_result.result {
                let of = UsageOf {
                    project_id: &project_id,
                    paper_id: Some(&paper_id),
                    provider: provider_id(output.provider),
                    model: &output.model,
                    operation: "screening",
                    billing: screener_result.billing,
                };
                let result = self.store.record_usage(&usage_record(of, output.usage));
                self.saved(result, cx);
                self.refresh_limits_usage();
            }
        }

        let criteria = self.store.list_criteria(&project_id);
        let Some(criteria) = self.saved(criteria, cx) else {
            return false;
        };
        let mut runs = Vec::new();
        let mut failure = None;
        let mut failed_slots: Vec<(ScreenerSlot, String)> = Vec::new();
        let mut saw_oom = false;
        let mut rate_limit_provider: Option<ProviderKind> = None;
        let mut should_refresh_quota = false;
        for ScreenerResult {
            slot,
            kind,
            billing,
            result,
        } in &results
        {
            if matches!(kind, ProviderKind::Codex | ProviderKind::Antigravity) {
                should_refresh_quota = true;
            }
            if matches!(result, Err(AiError::LocalOutOfMemory { .. })) {
                saw_oom = true;
            }
            let run = match result {
                Ok(output) => to_run(&paper_id, *slot, *billing, output, &criteria),
                Err(e) => {
                    let msg = describe_ai_error(*kind, e);
                    if rate_limit_provider.is_none() && is_rate_limit_error(e, &msg) {
                        rate_limit_provider = Some(*kind);
                    }
                    Err(msg)
                }
            };
            match run {
                Ok(run) => {
                    self.clear_failed_screen(&project_id, &paper_id, *slot, cx);
                    runs.push(run);
                }
                Err(problem) => {
                    self.upsert_failed_screen(&project_id, &paper_id, *slot, &problem, cx);
                    failed_slots.push((*slot, problem.clone()));
                    failure.get_or_insert((*slot, problem));
                }
            }
        }

        let criteria_updated_at = self
            .store
            .list_criterion_updated_times(&project_id)
            .ok()
            .and_then(|times| times.into_values().max());
        let saved = self.save_runs(&paper_id, &runs, criteria_updated_at);
        if self.saved(saved, cx).is_none() {
            if let Some(entry) = self.paper_mut(&paper_id) {
                entry.job = None;
            }
            return false;
        }
        let in_batch = self.screening.batch_left.contains(&paper_id)
            || self.screening.batch_status().is_some_and(|b| b.is_active());
        if saw_oom && in_batch {
            let reason = "Paused. The model ran out of memory.".to_string();
            self.screening.batch_pause_reason = Some(reason.clone());
            self.screening.batch.pause();
            self.notice_with(reason, NoticeAction::OpenSettings, cx);
        } else if let Some(kind) = rate_limit_provider
            && in_batch
        {
            let reason = format_rate_limit_pause(
                kind,
                self.accounts.quotas.get(&kind),
                now_epoch_secs(),
            );
            self.screening.batch_pause_reason = Some(reason.clone());
            self.screening.batch.pause();
            self.notice_with(reason, NoticeAction::OpenSettings, cx);
            self.refresh_quotas(cx);
        } else {
            if let Some((_, first_err)) = failed_slots.first()
                && self.screening.batch_left.contains(&paper_id)
            {
                self.handle_batch_failure(first_err, cx);
            }
            if !in_batch && should_refresh_quota && !self.scripted_chat {
                self.refresh_quotas(cx);
            }
        }
        let mut ok = true;
        match failure {
            Some((ScreenerSlot::Primary, problem)) => {
                self.record_failure(&paper_id, &problem, cx);
                ok = false;
            }
            Some((ScreenerSlot::Secondary, problem)) => {
                self.notice(problem, cx);
                ok = false;
            }
            None => {}
        }
        let ran_slots: Vec<ScreenerSlot> = runs.iter().map(|r| r.screener_slot).collect();
        self.reload_results(&paper_id, &ran_slots, cx);
        ok
    }

    fn save_runs(
        &self,
        paper_id: &str,
        runs: &[ScreeningRun],
        criteria_updated_at: Option<i64>,
    ) -> locus_core::Result<()> {
        for run in runs {
            if run.screener_slot == ScreenerSlot::Primary {
                self.store.update_paper_ai_result(
                    paper_id,
                    run.suggested_decision,
                    &run.reason,
                    run.primary_criterion_id.as_deref(),
                    &run.assessments,
                )?;
                // Preserve an existing secondary run when retrying primary-only unless
                // criteria changed since the secondary run finished.
                let keep_secondary = self
                    .store
                    .list_screening_runs(paper_id)?
                    .into_iter()
                    .any(|existing| {
                        existing.screener_slot == ScreenerSlot::Secondary
                            && criteria_updated_at
                                .is_none_or(|updated| updated <= existing.created_at)
                    });
                if !keep_secondary {
                    self.store.delete_screening_runs(paper_id)?;
                }
            }
            self.store.save_screening_run(run)?;
        }
        Ok(())
    }

    /// Show a paper's saved results, keeping its PDF, undo history and chat as they are.
    fn reload_results(
        &mut self,
        paper_id: &str,
        slots: &[ScreenerSlot],
        cx: &mut Context<Self>,
    ) {
        if self.paper_mut(paper_id).is_none() {
            return;
        }
        let fresh = self.store.get_paper(paper_id).and_then(|paper| {
            paper
                .map(|paper| PaperEntry::load(&self.store, paper))
                .transpose()
        });
        let Some(Some(fresh)) = self.saved(fresh, cx) else {
            return;
        };
        if let Some(entry) = self.paper_mut(paper_id) {
            entry.paper = fresh.paper;
            entry.assessments = fresh.assessments;
            entry.primary_run = fresh.primary_run;
            entry.secondary_run = fresh.secondary_run;
            entry.job = None;
        }
        for slot in slots {
            self.screening
                .revised_in_chat
                .remove(&(paper_id.to_string(), *slot));
        }
        if self.is_current(paper_id) {
            self.expanded_criteria.clear();
            if self.active_highlight.is_none() {
                self.show_opening_citation();
            }
        }
        cx.notify();
    }

    // --- Drafting criteria ------------------------------------------------------------------

    pub fn draft_flags(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        let protocol = ws.project.protocol_text.clone();
        let project_id = ws.project.id.clone();
        let target = primary_target(&self.settings, &self.accounts.models);
        let billing = self.accounts.billing(target.kind);
        if self.drafting_flags.is_some()
            || protocol.trim().is_empty()
            || !self.ai_is_available(&[target.kind], cx)
        {
            return;
        }
        self.drafting_flags = Some(project_id.clone());
        cx.notify();
        let ai = self.orchestrator(&target, ScreenerSlot::Primary);
        let drafter = target.clone();
        let work = async move {
            let result = ai.draft_flags(&protocol, &target).await;
            (protocol, result)
        };
        self.run_async(work, cx, move |this, (source, result), cx| {
            this.drafting_flags = None;
            cx.notify();
            let (keywords, usage) = match result {
                Ok(value) => value,
                Err(e) => {
                    this.notice(describe_ai_error(drafter.kind, &e), cx);
                    return;
                }
            };
            let of = UsageOf {
                project_id: &project_id,
                paper_id: None,
                provider: provider_id(drafter.kind),
                model: drafter.model.as_deref().unwrap_or("default"),
                operation: "draft_flags",
                billing,
            };
            this.saved(this.store.record_usage(&usage_record(of, usage)), cx);
            this.refresh_limits_usage();
            if !this
                .workspace
                .as_ref()
                .is_some_and(|ws| ws.project.id == project_id && ws.project.protocol_text == source)
            {
                this.notice(
                    "Project or protocol changed. Draft again to add keywords.",
                    cx,
                );
                return;
            }
            this.merge_flags(keywords, cx);
        });
    }

    pub fn draft_criteria(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let protocol = ws.project.protocol_text.clone();
        let project_id = ws.project.id.clone();
        let target = primary_target(&self.settings, &self.accounts.models);
        let billing = self.accounts.billing(target.kind);
        if self.drafting || protocol.trim().is_empty() || !self.ai_is_available(&[target.kind], cx)
        {
            return;
        }
        self.drafting = true;
        cx.notify();
        let drafter = target.clone();
        let ai = self.orchestrator(&target, ScreenerSlot::Primary);
        let work = async move { ai.draft_criteria_with_usage(&protocol, &target).await };
        self.run_async(work, cx, move |this, drafted, cx| {
            this.finish_draft_with_billing(&project_id, &drafter, billing, drafted, cx);
        });
    }

    /// Drafts are added to the existing criteria and stay unapproved until reviewed.
    #[cfg(test)]
    pub fn finish_draft(
        &mut self,
        project_id: &str,
        drafter: &ProviderTarget,
        drafted: Result<(Vec<DraftCriterion>, UsageMetrics), AiError>,
        cx: &mut Context<Self>,
    ) {
        let billing = self.accounts.billing(drafter.kind);
        self.finish_draft_with_billing(project_id, drafter, billing, drafted, cx);
    }

    pub fn finish_draft_with_billing(
        &mut self,
        project_id: &str,
        drafter: &ProviderTarget,
        billing: ProviderBilling,
        drafted: Result<(Vec<DraftCriterion>, UsageMetrics), AiError>,
        cx: &mut Context<Self>,
    ) {
        self.drafting = false;
        cx.notify();
        let (drafts, usage) = match drafted {
            Ok(drafted) => drafted,
            Err(e) => {
                self.notice(describe_ai_error(drafter.kind, &e), cx);
                return;
            }
        };
        let of = UsageOf {
            project_id,
            paper_id: None,
            provider: provider_id(drafter.kind),
            model: drafter.model.as_deref().unwrap_or("default"),
            operation: "draft_criteria",
            billing,
        };
        let result = self.store.record_usage(&usage_record(of, usage));
        self.saved(result, cx);
        self.refresh_limits_usage();
        for d in drafts {
            let kind = d.kind();
            let result = self.store.add_criterion_with_options(
                project_id,
                &d.title,
                &d.description,
                kind,
                &d.options,
                false,
            );
            if let Some(criterion) = self.saved(result, cx)
                && let Some(ws) = &mut self.workspace
                && ws.project.id == project_id
            {
                ws.criteria.push(criterion);
            }
        }
        cx.notify();
    }

    // --- Chat -------------------------------------------------------------------------------

    pub fn submit_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.chat_input.read(cx).value().trim().to_string();
        if question.is_empty() || self.current_reply().is_some() {
            return;
        }
        let lesson = self
            .current()
            .and_then(|e| self.tutorial.as_ref()?.record.lesson(&e.paper.id))
            .filter(|_| self.tutorial_is_open());
        let (slot, target) = if lesson == Some(locus_core::Lesson::Compare) {
            (
                self.effective_chat_slot(),
                primary_target(&self.settings, &self.accounts.models),
            )
        } else {
            match self.effective_chat_slot() {
                ScreenerSlot::Secondary => {
                    match secondary_target(&self.settings, &self.accounts.models) {
                        Some(t) if dual_conflict(&self.settings, &self.accounts.models).is_none() => {
                            (ScreenerSlot::Secondary, t)
                        }
                        _ => (
                            ScreenerSlot::Primary,
                            primary_target(&self.settings, &self.accounts.models),
                        ),
                    }
                }
                ScreenerSlot::Primary => (
                    ScreenerSlot::Primary,
                    primary_target(&self.settings, &self.accounts.models),
                ),
            }
        };
        let answering_model = effective_model(&self.accounts.models, &target);
        let billing = self.accounts.billing(target.kind);
        let scripted = lesson.is_some() || self.scripted_chat && !self.tutorial_is_open();
        if !scripted && !self.ai_is_available(&[target.kind], cx) {
            return;
        }
        let Some(entry) = self.current() else {
            return;
        };
        let PdfState::Ready { pdf, text, .. } = &entry.pdf else {
            let why = match &entry.pdf {
                PdfState::Unlinked => "Link a PDF before asking about it",
                PdfState::Missing | PdfState::Error(_) => {
                    "This PDF is missing. Relink or remove the paper to chat about it."
                }
                _ => "Still reading this paper. Try again in a moment.",
            };
            self.notice(why, cx);
            return;
        };
        let question = match &self.chat_context {
            Some(ChatContext::Criterion { title, .. }) => {
                format!("About the criterion \"{title}\": {question}")
            }
            Some(ChatContext::Quote { page, quote }) => {
                format!("About this excerpt from page {page}, \"{quote}\": {question}")
            }
            None => question,
        };

        let paper_id = entry.paper.id.clone();
        let (baseline, assessments, suggestion) = match slot {
            ScreenerSlot::Primary => (
                Baseline::Primary(entry.paper.last_analyzed_at),
                entry.assessments.clone(),
                entry
                    .paper
                    .ai_suggestion
                    .map(|d| (d, entry.paper.ai_reason.clone().unwrap_or_default())),
            ),
            ScreenerSlot::Secondary => match &entry.secondary_run {
                Some(run) => (
                    Baseline::Secondary(run.id.clone()),
                    run.assessments.clone(),
                    Some((run.suggested_decision, run.reason.clone())),
                ),
                None => (Baseline::Secondary(String::new()), Vec::new(), None),
            },
        };
        let criteria = self.criteria().to_vec();
        let (sink, events) = unbounded_channel();
        let work = if scripted {
            let loaded = LoadedPaper {
                paper: entry.paper.clone(),
                pdf: pdf.clone(),
                extracted: text.clone(),
                assessments: assessments.clone(),
                flag_hits: Vec::new(),
                chat: Vec::new(),
            };
            let reply = match lesson {
                Some(lesson) => locus_core::tutorial_answer(
                    lesson,
                    &question,
                    text,
                    &criteria,
                    &assessments,
                    entry.paper.user_decision,
                ),
                None => scripted_chat_reply(&loaded, &question),
            };
            self.runtime.spawn(async move {
                for chunk in &reply.chunks {
                    tokio::time::sleep(std::time::Duration::from_millis(45)).await;
                    let _ = sink.send(StreamEvent::TextDelta {
                        text: chunk.clone(),
                    });
                }
                Ok(ChatOutput {
                    content: reply.chunks.concat(),
                    citations: reply.citations,
                    decision_proposal: reply.decision_proposal,
                    revisions: Vec::new(),
                    recommendation: None,
                    usage: UsageMetrics::default(),
                })
            })
        } else {
            let history = entry
                .chat
                .iter()
                .map(|m| {
                    let other = if m.role == ChatRole::Assistant {
                        let is_other = match m.provider.as_deref() {
                            None => false,
                            Some(p) => {
                                let same_provider = parse_provider(p) == Some(target.kind);
                                let same_model =
                                    match (m.model.as_deref(), answering_model.as_deref()) {
                                        (None, _) | (Some(""), _) | (Some("default"), _) => true,
                                        (Some(a), Some(b)) => a == b,
                                        (Some(_), None) => false,
                                    };
                                !(same_provider && same_model)
                            }
                        };
                        is_other.then(|| {
                            saved_identity(
                                &self.accounts.models,
                                m.provider.as_deref().unwrap_or(""),
                                m.model.as_deref(),
                            )
                            .name
                            .to_string()
                        })
                    } else {
                        None
                    };
                    ChatTurn {
                        message: m.clone(),
                        other,
                    }
                })
                .collect();
            let other_run = match slot {
                ScreenerSlot::Primary => entry.secondary_run.as_ref(),
                ScreenerSlot::Secondary => entry.primary_run.as_ref(),
            };
            let other = other_run.map(|run| OtherScreener {
                name: saved_identity(&self.accounts.models, &run.provider, Some(&run.model))
                    .name
                    .to_string(),
                decision: run.suggested_decision,
                reason: run.reason.clone(),
                assessments: run.assessments.clone(),
            });
            let request = ChatRequest {
                doc: text.clone(),
                criteria: criteria.clone(),
                history,
                message: question.clone(),
                assessments,
                current_decision: entry.paper.user_decision,
                suggestion,
                other,
            };
            let target = target.clone();
            let ai = self.orchestrator(&target, slot);
            self.runtime
                .spawn(async move { ai.stream_paper_chat(&request, &target, Some(sink)).await })
        };

        let compare_provider = (lesson == Some(locus_core::Lesson::Compare)).then(|| {
            match slot {
                ScreenerSlot::Primary => entry
                    .primary_run
                    .as_ref()
                    .map_or_else(|| "Screener 1".to_string(), |r| r.provider.clone()),
                ScreenerSlot::Secondary => entry
                    .secondary_run
                    .as_ref()
                    .map_or_else(|| "Screener 2".to_string(), |r| r.provider.clone()),
            }
        });
        let message = |role, content: String| ChatMessage {
            id: new_uuid(),
            paper_id: paper_id.clone(),
            role,
            content,
            citations: Vec::new(),
            decision_proposal: None,
            provider: if role == ChatRole::Assistant {
                match &compare_provider {
                    Some(name) => Some(name.clone()),
                    None if lesson.is_none() => Some(provider_id(target.kind).into()),
                    None => None,
                }
            } else {
                None
            },
            model: answering_model
                .clone()
                .filter(|_| role == ChatRole::Assistant && lesson.is_none()),
            created_at: now_ms(),
        };
        let asked = message(ChatRole::User, question);
        let reply = message(ChatRole::Assistant, String::new());
        let message_id = reply.id.clone();
        let result = self.store.save_chat_message(&asked);
        if self.saved(result, cx).is_none() {
            work.abort();
            return;
        }
        self.replies.insert(
            paper_id.clone(),
            LiveReply {
                message_id: reply.id.clone(),
                slot,
                steps: Vec::new(),
                reader: ThinkingReader::new(None),
                stop: work.abort_handle(),
                scripted,
                baseline,
                criteria,
            },
        );
        if let Some(entry) = self.paper_mut(&paper_id) {
            entry.chat.push(asked);
            entry.chat.push(reply);
        }
        self.chat_context = None;
        self.discard_dictation(cx);
        self.chat_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.chat_scroll.scroll_to_bottom();
        cx.notify();

        let project_id = self
            .workspace
            .as_ref()
            .map(|ws| ws.project.id.clone())
            .unwrap_or_default();
        let mut events = events;
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                let shown = this.update(cx, |this, cx| this.on_chat_event(&paper_id, event, cx));
                if shown.is_err() {
                    return;
                }
            }
            let outcome = work.await;
            let _ = this.update(cx, |this, cx| {
                // A reply that was dropped must not close the one asked after it.
                let current = this.replies.get(&paper_id);
                if current.is_some_and(|reply| reply.message_id == message_id) {
                    this.finish_chat(&project_id, &paper_id, target.kind, billing, outcome.ok(), cx);
                }
            });
        })
        .detach();
    }

    pub fn on_chat_event(&mut self, paper_id: &str, event: StreamEvent, cx: &mut Context<Self>) {
        let Some(reply) = self.replies.get_mut(paper_id) else {
            return;
        };
        if let StreamEvent::TextDelta { text } = &event {
            // The answer is arriving, so nothing is still being checked.
            for step in &mut reply.steps {
                step.done = true;
            }
            let id = reply.message_id.clone();
            if let Some(entry) = self.paper_mut(paper_id)
                && let Some(message) = entry.chat.iter_mut().find(|m| m.id == id)
            {
                message.content.push_str(text);
            }
        } else {
            let updates = reply.reader.read(&event);
            if updates.is_empty() {
                return;
            }
            for update in updates {
                apply_step(&mut reply.steps, update);
            }
        }
        if self.is_current(paper_id) {
            self.chat_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    /// `outcome` is `None` when the reviewer stopped the reply, which keeps what had arrived.
    fn finish_chat(
        &mut self,
        project_id: &str,
        paper_id: &str,
        kind: ProviderKind,
        billing: ProviderBilling,
        outcome: Option<Result<ChatOutput, AiError>>,
        cx: &mut Context<Self>,
    ) {
        let Some(reply) = self.replies.remove(paper_id) else {
            return;
        };
        let partial = self
            .workspace
            .as_mut()
            .and_then(|ws| ws.paper_mut(paper_id))
            .and_then(|entry| {
                let at = entry.chat.iter().position(|m| m.id == reply.message_id)?;
                Some(entry.chat.remove(at))
            });
        let mut message = partial.unwrap_or_else(|| ChatMessage {
            id: reply.message_id.clone(),
            paper_id: paper_id.to_string(),
            role: ChatRole::Assistant,
            content: String::new(),
            citations: Vec::new(),
            decision_proposal: None,
            provider: Some(provider_id(kind).into()),
            model: None,
            created_at: now_ms(),
        });
        match outcome {
            Some(Ok(output)) => {
                if !reply.scripted {
                    let of = UsageOf {
                        project_id,
                        paper_id: Some(paper_id),
                        provider: provider_id(kind),
                        model: message.model.as_deref().unwrap_or("default"),
                        operation: "chat",
                        billing,
                    };
                    let result = self.store.record_usage(&usage_record(of, output.usage));
                    self.saved(result, cx);
                    self.refresh_limits_usage();
                    if matches!(kind, ProviderKind::Codex | ProviderKind::Antigravity) {
                        self.refresh_quotas(cx);
                    }
                }
                // A newer analysis replaces the findings the model was discussing.
                self.apply_revisions(
                    paper_id,
                    reply.slot,
                    reply.baseline,
                    &reply.criteria,
                    output.revisions,
                    output.recommendation,
                    cx,
                );
                message.content = output.content;
                message.citations = output.citations;
                message.decision_proposal = output.decision_proposal;
                self.keep_known_criterion(paper_id, reply.slot, &mut message);
            }
            Some(Err(e)) => self.notice(describe_ai_error(kind, &e), cx),
            None => {}
        }
        if !message.content.trim().is_empty() || message.decision_proposal.is_some() {
            let result = self.store.save_chat_message(&message);
            self.saved(result, cx);
            if let Some(entry) = self.paper_mut(paper_id) {
                entry.chat.push(message);
            }
        }
        if self.is_current(paper_id) {
            self.chat_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    /// Save what the AI changed about its own screening and show it. The reviewer's
    /// decision is never touched.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_revisions(
        &mut self,
        paper_id: &str,
        slot: ScreenerSlot,
        baseline: Baseline,
        criteria: &[Criterion],
        revisions: Vec<RecordedAssessment>,
        recommendation: Option<ScreeningRecommendation>,
        cx: &mut Context<Self>,
    ) {
        if revisions.is_empty() && recommendation.is_none() {
            return;
        }
        let Some(ws) = &self.workspace else {
            return;
        };
        let Some(entry) = ws.paper(paper_id) else {
            return;
        };
        let matches_baseline = match &baseline {
            Baseline::Primary(analyzed_at) => {
                entry.paper.ai_suggestion.is_some() && entry.paper.last_analyzed_at == *analyzed_at
            }
            Baseline::Secondary(run_id) => {
                !run_id.is_empty()
                    && entry
                        .secondary_run
                        .as_ref()
                        .is_some_and(|run| run.id == *run_id)
            }
        };
        if !matches_baseline {
            return;
        }
        if ws.criteria != criteria
            || revisions.is_empty()
            || revisions
                .iter()
                .any(|a| !a.verified || a.citations.is_empty())
        {
            self.notice(
                "Screening changed or evidence is missing. Ask again to reassess.",
                cx,
            );
            return;
        }
        let known = |id: &str| ws.criteria.iter().any(|c| c.id == id);
        let assessments: Vec<CriterionAssessment> = revisions
            .into_iter()
            .filter(|a| a.verified && known(&a.criterion_id))
            .map(|a| {
                CriterionAssessment::new(
                    paper_id,
                    &a.criterion_id,
                    a.verdict,
                    &a.note,
                    a.citations,
                    None,
                )
                .with_matched_option(a.matched_option)
            })
            .collect();
        let suggestion = recommendation.as_ref().map(|r| {
            let criterion = r.criterion_id.as_deref().filter(|id| known(id));
            (r.decision, r.reason.as_str(), criterion)
        });
        let revised_ids: Vec<String> = assessments.iter().map(|a| a.criterion_id.clone()).collect();
        let result = self
            .store
            .revise_ai_screening(paper_id, slot, &assessments, suggestion);
        if self.saved(result, cx).is_none() {
            return;
        }
        self.screening
            .revised_in_chat
            .entry((paper_id.to_string(), slot))
            .or_default()
            .extend(revised_ids);
        let fresh = self.store.get_paper(paper_id).and_then(|paper| {
            paper
                .map(|paper| PaperEntry::load(&self.store, paper))
                .transpose()
        });
        let Some(Some(fresh)) = self.saved(fresh, cx) else {
            return;
        };
        if let Some(entry) = self.paper_mut(paper_id) {
            entry.paper = fresh.paper;
            entry.assessments = fresh.assessments;
            entry.primary_run = fresh.primary_run;
            entry.secondary_run = fresh.secondary_run;
        }
        let notice = {
            let entry = self.workspace.as_ref().and_then(|ws| ws.paper(paper_id));
            let has_two_runs =
                entry.is_some_and(|e| e.primary_run.is_some() && e.secondary_run.is_some());
            if has_two_runs {
                let run = entry.and_then(|e| match slot {
                    ScreenerSlot::Primary => e.primary_run.as_ref(),
                    ScreenerSlot::Secondary => e.secondary_run.as_ref(),
                });
                let model_name = run
                    .map(|r| {
                        saved_identity(&self.accounts.models, &r.provider, Some(&r.model))
                            .name
                            .to_string()
                    })
                    .unwrap_or_else(|| "the AI".into());
                if suggestion.is_some() {
                    format!("Updated {model_name}'s suggestion and evidence")
                } else {
                    format!("Updated {model_name}'s criterion evidence")
                }
            } else if suggestion.is_some() {
                "Updated the AI suggestion and evidence".to_string()
            } else {
                "Updated the criterion evidence".to_string()
            }
        };
        self.notice(notice, cx);
    }

    /// Replace a criterion the project doesn't have with the one the paper actually failed.
    fn keep_known_criterion(
        &self,
        paper_id: &str,
        slot: ScreenerSlot,
        message: &mut ChatMessage,
    ) {
        let (Some(ws), Some(proposal)) = (&self.workspace, &mut message.decision_proposal) else {
            return;
        };
        let known = |id: &String| ws.criteria.iter().any(|c| c.id == *id);
        if proposal
            .primary_criterion_id
            .as_ref()
            .is_some_and(|id| !known(id))
        {
            proposal.primary_criterion_id = ws
                .paper(paper_id)
                .and_then(|e| {
                    let assessments = match slot {
                        ScreenerSlot::Primary => e.assessments.as_slice(),
                        ScreenerSlot::Secondary => e
                            .secondary_run
                            .as_ref()
                            .map_or(&[][..], |r| r.assessments.as_slice()),
                    };
                    ai_exclusion_criterion(&ws.criteria, assessments, &e.paper)
                })
                .map(|c| c.id.clone());
        }
    }

    pub fn current_reply(&self) -> Option<&LiveReply> {
        self.replies.get(&self.current()?.paper.id)
    }

    /// Stop a reply and forget it, for a paper that no longer exists.
    pub fn drop_reply(&mut self, paper_id: &str) {
        if let Some(reply) = self.replies.remove(paper_id) {
            reply.stop.abort();
        }
    }

    pub fn stop_reply(&mut self, cx: &mut Context<Self>) {
        if let Some(reply) = self.current_reply() {
            reply.stop.abort();
        }
        cx.notify();
    }

    /// The only place an AI suggestion can change the reviewer's decision, and only on accept.
    pub fn respond_to_proposal(&mut self, msg_id: &str, accept: bool, cx: &mut Context<Self>) {
        let Some(entry) = self.current() else {
            return;
        };
        let Some(proposal) = entry
            .chat
            .iter()
            .find(|m| m.id == msg_id)
            .and_then(|m| m.decision_proposal.clone())
        else {
            return;
        };
        let paper_id = entry.paper.id.clone();
        if accept {
            let mut new = entry.reviewer_decision();
            new.decision = Some(proposal.suggested_decision);
            new.exclusion_criterion_id = proposal
                .primary_criterion_id
                .filter(|_| proposal.suggested_decision == locus_core::Decision::Exclude);
            if !self.write_decision(&paper_id, new, cx) {
                return;
            }
        }
        let status = if accept {
            ProposalStatus::Accepted
        } else {
            ProposalStatus::Ignored
        };
        let result = self.store.resolve_chat_proposal(msg_id, status);
        let Some(message) = self.saved(result, cx) else {
            return;
        };
        if let Some(entry) = self.paper_mut(&paper_id)
            && let Some(shown) = entry.chat.iter_mut().find(|m| m.id == msg_id)
        {
            *shown = message;
        }
        if accept {
            self.notice_decision(proposal.suggested_decision, cx);
        }
        cx.notify();
    }
}

/// Snapshot of the analyzed state when a chat message was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Baseline {
    Primary(Option<i64>),
    Secondary(String),
}

/// A chat answer being written.
pub struct LiveReply {
    pub message_id: String,
    pub slot: ScreenerSlot,
    /// What the model has checked on the way, and is checking now.
    pub steps: Vec<ThinkingStep>,
    reader: ThinkingReader,
    stop: AbortHandle,
    /// Written by the app, so there is no usage to record.
    scripted: bool,
    /// Run or analysis version the model was discussing when the question was asked.
    baseline: Baseline,
    criteria: Vec<Criterion>,
}

#[cfg(test)]
pub mod tests {
    use locus_ai::{RecordedAssessment, ScreeningRecommendation};
    use locus_core::{CriterionKind, CriterionVerdict, Decision};

    use super::*;

    pub fn output(
        kind: ProviderKind,
        criterion_id: &str,
        decision: Option<Decision>,
    ) -> ScreeningOutput {
        ScreeningOutput {
            provider: kind,
            model: "test-model".into(),
            assessments: vec![RecordedAssessment {
                criterion_id: criterion_id.into(),
                verdict: CriterionVerdict::NotMet,
                matched_option: None,
                note: "Adults only".into(),
                citations: Vec::new(),
                verified: false,
                unverified_reason: Some("Quote not found".into()),
                unverified: true,
                verification_note: None,
            }],
            recommendation: decision.map(|decision| ScreeningRecommendation {
                decision,
                reason: "Adults only".into(),
                criterion_id: Some(criterion_id.into()),
            }),
            raw_text: String::new(),
            usage: UsageMetrics {
                input_tokens: 100,
                output_tokens: 20,
                cost_usd: 0.0,
                duration_ms: 5,
            },
            attached_page_images: Vec::new(),
        }
    }

    pub fn outcome(
        paper_id: &str,
        project_id: &str,
        primary: Result<ScreeningOutput, AiError>,
        secondary: Option<ScreeningOutput>,
    ) -> PaperOutcome {
        let mut attempted_slots = vec![ScreenerSlot::Primary];
        if secondary.is_some() {
            attempted_slots.push(ScreenerSlot::Secondary);
        }
        PaperOutcome {
            paper_id: paper_id.into(),
            project_id: project_id.into(),
            attempted_slots,
            recognized: None,
            results: Ok(std::iter::once(ScreenerResult {
                slot: ScreenerSlot::Primary,
                kind: ProviderKind::Claude,
                billing: ProviderBilling::Unknown,
                result: primary,
            })
            .chain(secondary.map(|output| ScreenerResult {
                slot: ScreenerSlot::Secondary,
                kind: output.provider,
                billing: ProviderBilling::Unknown,
                result: Ok(output),
            }))
            .collect()),
        }
    }

    pub fn outcome_with_billing(
        paper_id: &str,
        project_id: &str,
        primary_billing: ProviderBilling,
        primary: Result<ScreeningOutput, AiError>,
        secondary: Option<(ProviderBilling, ScreeningOutput)>,
    ) -> PaperOutcome {
        let mut attempted_slots = vec![ScreenerSlot::Primary];
        if secondary.is_some() {
            attempted_slots.push(ScreenerSlot::Secondary);
        }
        PaperOutcome {
            paper_id: paper_id.into(),
            project_id: project_id.into(),
            attempted_slots,
            recognized: None,
            results: Ok(std::iter::once(ScreenerResult {
                slot: ScreenerSlot::Primary,
                kind: ProviderKind::Claude,
                billing: primary_billing,
                result: primary,
            })
            .chain(secondary.map(|(billing, output)| ScreenerResult {
                slot: ScreenerSlot::Secondary,
                kind: output.provider,
                billing,
                result: Ok(output),
            }))
            .collect()),
        }
    }

    fn criterion(id: &str) -> Criterion {
        Criterion {
            id: id.into(),
            project_id: "p".into(),
            position: 0,
            title: id.into(),
            description: String::new(),
            kind: CriterionKind::Inclusion,
            options: Vec::new(),
            approved: true,
        }
    }

    #[test]
    fn a_run_preserves_matched_option_for_one_of_criteria() {
        let mut out = output(ProviderKind::Claude, "c1", Some(Decision::Include));
        out.assessments[0].verdict = CriterionVerdict::Met;
        out.assessments[0].matched_option = Some("Diarrhea".into());
        let mut c = criterion("c1");
        c.kind = CriterionKind::OneOf;
        c.options = vec!["Diarrhea".into(), "Malaria".into()];

        let run = to_run(
            "paper",
            ScreenerSlot::Primary,
            ProviderBilling::Subscription,
            &out,
            &[c],
        )
        .unwrap();
        assert_eq!(run.assessments[0].verdict, CriterionVerdict::Met);
        assert_eq!(
            run.assessments[0].matched_option.as_deref(),
            Some("Diarrhea")
        );
    }

    #[test]
    fn a_run_keeps_unverified_evidence_marked_and_drops_deleted_criteria() {
        let out = output(ProviderKind::Codex, "c1", Some(Decision::Exclude));
        let run = to_run(
            "paper",
            ScreenerSlot::Primary,
            ProviderBilling::Subscription,
            &out,
            &[criterion("c1")],
        )
        .unwrap();
        assert_eq!(run.provider, "codex");
        assert_eq!(run.primary_criterion_id.as_deref(), Some("c1"));
        assert!(run.assessments[0].unverified);
        assert_eq!(
            run.cost_usd, None,
            "no reported price is not a price of zero"
        );

        let run = to_run(
            "paper",
            ScreenerSlot::Primary,
            ProviderBilling::Api,
            &out,
            &[criterion("c2")],
        )
        .unwrap();
        assert!(run.assessments.is_empty());
        assert_eq!(run.primary_criterion_id, None);
    }

    #[test]
    fn a_run_without_a_recommendation_is_not_given_one() {
        let out = output(ProviderKind::Claude, "c1", None);
        let problem = to_run(
            "paper",
            ScreenerSlot::Primary,
            ProviderBilling::Subscription,
            &out,
            &[criterion("c1")],
        )
        .unwrap_err();
        assert!(problem.contains("stopped before recommending"));
    }

    #[test]
    fn choosing_an_openrouter_model_leaves_the_second_screener_alone() {
        let mut settings = AppSettings {
            primary_model: Some("claude-sonnet-4-6".into()),
            secondary_provider: Some("openrouter".into()),
            openrouter_model: Some("vendor/model".into()),
            ..AppSettings::default()
        };
        use_model(
            &mut settings,
            ScreenerSlot::Primary,
            ProviderKind::OpenRouter,
            Some("google/gemini-2.5-pro"),
        );
        assert_eq!(
            primary_target(&settings, &ProviderModels::default())
                .model
                .as_deref(),
            Some("google/gemini-2.5-pro")
        );
        assert_eq!(
            secondary_target(&settings, &ProviderModels::default())
                .unwrap()
                .model
                .as_deref(),
            Some("vendor/model")
        );

        use_model(
            &mut settings,
            ScreenerSlot::Primary,
            ProviderKind::Codex,
            None,
        );
        assert_eq!(
            primary_target(&settings, &ProviderModels::default()).kind,
            ProviderKind::Codex
        );
        assert_eq!(
            primary_target(&settings, &ProviderModels::default())
                .model
                .as_deref(),
            Some("gpt-6-luna")
        );
    }

    fn model(id: &str, efforts: &[&str], is_default: bool, older: bool) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            label: id.to_uppercase(),
            efforts: efforts.iter().map(|e| (*e).to_string()).collect(),
            is_default,
            older,
            context_tokens: None,
            price: None,
            supports_vision: false,
        }
    }

    #[test]
    fn the_catalog_answers_for_labels_and_efforts() {
        let kind = ProviderKind::Claude;
        let mut catalog = ProviderModels::default();
        assert_eq!(
            models_for_provider(&catalog, kind, false),
            fallback_models(kind)
        );
        assert_eq!(
            model_display_label(&catalog, kind, None),
            "Default (Sonnet)"
        );
        assert_eq!(
            supported_efforts_for(&catalog, kind, Some("claude-haiku-4-5")),
            Vec::<&str>::new()
        );

        catalog.claude = vec![
            model("new", &["low", "max"], true, false),
            model("old", &[], false, true),
        ];
        assert_eq!(models_for_provider(&catalog, kind, false).len(), 1);
        assert_eq!(models_for_provider(&catalog, kind, true).len(), 2);
        assert_eq!(model_display_label(&catalog, kind, None), "Default (NEW)");
        assert_eq!(model_display_label(&catalog, kind, Some("typed")), "typed");
        assert_eq!(supported_efforts_for(&catalog, kind, None), ["low", "max"]);
        assert!(supported_efforts_for(&catalog, kind, Some("old")).is_empty());
    }

    #[test]
    fn preferred_models_respect_availability_and_manual_choices() {
        let mut catalog = ProviderModels {
            claude: vec![
                model("opus", &["low"], true, false),
                model("claude-sonnet-5-6", &["medium"], false, false),
            ],
            ..ProviderModels::default()
        };
        let mut settings = AppSettings::default();
        assert_eq!(
            target_effort(&catalog, &primary_target(&settings, &catalog), None).as_deref(),
            Some("medium")
        );
        assert_eq!(
            primary_target(&settings, &catalog).model.as_deref(),
            Some("claude-sonnet-5-6")
        );
        use_model(
            &mut settings,
            ScreenerSlot::Primary,
            ProviderKind::Claude,
            Some("opus"),
        );
        assert_eq!(
            primary_target(&settings, &catalog).model.as_deref(),
            Some("opus")
        );
        use_model(
            &mut settings,
            ScreenerSlot::Primary,
            ProviderKind::Antigravity,
            None,
        );
        assert_eq!(
            primary_target(&settings, &catalog).model.as_deref(),
            Some("gemini-helium")
        );

        catalog.local = vec![
            model("qwen3.5-4b", &[], false, false),
            model("qwen3.5-9b", &[], true, false),
        ];
        use_model(
            &mut settings,
            ScreenerSlot::Primary,
            ProviderKind::Local,
            None,
        );
        assert_eq!(
            primary_target(&settings, &catalog).model.as_deref(),
            Some("qwen3.5-9b")
        );
    }

    #[test]
    fn a_failed_discovery_keeps_the_cached_list() {
        let mut known = ProviderModels {
            claude: vec![model("cached", &[], false, false)],
            ..ProviderModels::default()
        };
        let found = ProviderModels {
            codex: vec![model("fresh", &[], false, false)],
            ..ProviderModels::default()
        };
        merge_models(&mut known, found);
        assert_eq!(known.claude[0].id, "cached");
        assert_eq!(known.codex[0].id, "fresh");
    }

    #[test]
    fn a_second_screener_matching_the_first_is_detected() {
        let mut settings = AppSettings::default();
        assert!(dual_conflict(&settings, &ProviderModels::default()).is_none());
        settings.secondary_provider = Some("claude".into());
        assert_eq!(
            dual_conflict(&settings, &ProviderModels::default()),
            Some(DualConflict::SameModel)
        );
        settings.secondary_model = Some("opus".into());
        assert!(dual_conflict(&settings, &ProviderModels::default()).is_none());

        settings.secondary_model = Some(DEFAULT_OPENROUTER_MODEL.into());
        settings.primary_provider = "openrouter".into();
        settings.secondary_provider = Some("openrouter".into());
        assert_eq!(
            dual_conflict(&settings, &ProviderModels::default()),
            Some(DualConflict::SameModel)
        );
    }

    #[test]
    fn targets_follow_the_settings() {
        let mut settings = AppSettings::default();
        assert_eq!(
            primary_target(&settings, &ProviderModels::default()).kind,
            ProviderKind::Claude
        );
        assert!(secondary_target(&settings, &ProviderModels::default()).is_none());

        settings.openrouter_model = Some("vendor/model".into());
        settings.secondary_provider = Some("openrouter".into());
        assert_eq!(
            primary_target(&settings, &ProviderModels::default())
                .model
                .as_deref(),
            Some("sonnet")
        );
        assert_eq!(
            secondary_target(&settings, &ProviderModels::default())
                .unwrap()
                .model
                .as_deref(),
            Some("vendor/model")
        );
    }

    #[test]
    fn login_errors_do_not_leak_internal_process_prefix() {
        let store = locus_ai::SECRET_STORE_NAME;
        let detail = format!("Couldn't save your login to {store}. Unlock your login keychain and try again.");
        let err = AiError::Process(detail.clone());
        let msg = describe_login_error(ProviderKind::Claude, &err);
        assert_eq!(msg, format!("Couldn't sign in to Claude. {detail}"));
        assert!(!msg.contains("provider process failed"));

        assert_eq!(
            describe_login_error(ProviderKind::Codex, &AiError::MissingBinary("codex".into()),),
            "Codex isn't installed."
        );
        assert_eq!(
            describe_login_error(
                ProviderKind::OpenRouter,
                &AiError::AuthRequired(
                    "openrouter".into(),
                    "Paste an API key from openrouter.ai/keys".into(),
                ),
            ),
            "Couldn't sign in to OpenRouter. Paste an API key from openrouter.ai/keys"
        );
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn screener_identity_follows_all_six_rules_and_tie_breaking() {
        let mut catalog = ProviderModels::default();
        catalog.claude = vec![ModelInfo {
            id: "claude-haiku-5-5".into(),
            label: "Claude Haiku 5.5".into(),
            efforts: vec![],
            is_default: false,
            older: false,
            context_tokens: None,
            price: None,
            supports_vision: false,
        }];
        catalog.antigravity = vec![
            ModelInfo {
                id: "gemini-helium".into(),
                label: "Gemini Helium".into(),
                efforts: vec!["low".into(), "medium".into(), "high".into()],
                is_default: true,
                older: false,
                context_tokens: None,
                price: None,
                supports_vision: false,
            },
            ModelInfo {
                id: "claude-opus-5-6".into(),
                label: "Claude Opus 5.6".into(),
                efforts: vec!["low".into(), "high".into()],
                is_default: false,
                older: false,
                context_tokens: None,
                price: None,
                supports_vision: false,
            },
        ];
        catalog.openrouter = vec![ModelInfo {
            id: "anthropic/claude-sonnet-4-6".into(),
            label: "Anthropic: Claude Sonnet 4.6".into(),
            efforts: vec![],
            is_default: false,
            older: false,
            context_tokens: None,
            price: None,
            supports_vision: false,
        }];

        // Rule 1: unknown provider keeps its text, no mark, never shows "tutorial".
        let tut = saved_identity(&catalog, "Screener 1", Some("tutorial"));
        assert_eq!(tut.mark, None);
        assert_eq!(tut.name, "Screener 1");
        assert_eq!(tut.full, "Screener 1");

        // Rule 2: Settings slot with no model resolves effective model (never bare "Antigravity").
        let mut s = AppSettings {
            primary_provider: "antigravity".into(),
            primary_model: None,
            ..AppSettings::default()
        };
        let slot = slot_identity(&s, &catalog, ScreenerSlot::Primary).unwrap();
        assert_eq!(slot.mark, Some("antigravity"));
        assert_eq!(slot.name, "Gemini Helium");
        assert_ne!(slot.name, "Antigravity");

        // Rule 3: Saved record with missing or "default" model shows the provider name.
        assert_eq!(
            saved_identity(&catalog, "antigravity", None).name,
            "Antigravity"
        );
        assert_eq!(
            saved_identity(&catalog, "antigravity", Some("default")).name,
            "Antigravity"
        );

        // Rule 4: Effort suffix and trailing -YYYYMMDD retry against catalog.
        let dated = saved_identity(&catalog, "claude", Some("claude-haiku-5-5-20251001"));
        assert_eq!(dated.mark, Some("claude"));
        assert_eq!(dated.name, "Haiku 5.5");
        assert_eq!(dated.full, "Claude Haiku 5.5");

        let effort_suffix = saved_identity(&catalog, "antigravity", Some("gemini-helium-high"));
        assert_eq!(effort_suffix.name, "Gemini Helium");

        // Rule 5: Unknown claude-* ID humanizes; unknown non-claude uses part after last '/'.
        let unknown_claude = saved_identity(&catalog, "claude", Some("claude-sonnet-6-1-20260101"));
        assert_eq!(unknown_claude.name, "Sonnet 6.1");
        assert_eq!(unknown_claude.full, "Claude Sonnet 6.1");
        let unknown_or = saved_identity(&catalog, "openrouter", Some("acme/fast-model"));
        assert_eq!(unknown_or.name, "fast-model");

        // Rule 6: Drop "Claude " under Claude and maker under OpenRouter, KEEP "Claude " under Antigravity.
        let claude_under_ag =
            saved_identity(&catalog, "antigravity", Some("claude-opus-5-6-high"));
        assert_eq!(claude_under_ag.mark, Some("antigravity"));
        assert_eq!(claude_under_ag.name, "Claude Opus 5.6");
        assert_eq!(claude_under_ag.full, "Claude Opus 5.6");

        let unknown_claude_under_ag =
            saved_identity(&catalog, "antigravity", Some("claude-sonnet-6-0-medium"));
        assert_eq!(unknown_claude_under_ag.name, "Claude Sonnet 6.0");

        let or_hit = saved_identity(&catalog, "openrouter", Some("anthropic/claude-sonnet-4-6"));
        assert_eq!(or_hit.mark, Some("openrouter"));
        assert_eq!(or_hit.name, "Claude Sonnet 4.6");
        assert_eq!(or_hit.full, "Anthropic: Claude Sonnet 4.6");

        // pair_identities tie-breaking: identical mark + name become "Screener 1" and "Screener 2".
        let a = saved_identity(&catalog, "claude", Some("default"));
        let b = saved_identity(&catalog, "claude", None);
        let [p1, p2] = pair_identities(a, b);
        assert_eq!(p1.mark, Some("claude"));
        assert_eq!(p2.mark, Some("claude"));
        assert_eq!(p1.name, "Screener 1");
        assert_eq!(p2.name, "Screener 2");

        // Non-matching settings stay distinct.
        s.secondary_provider = Some("antigravity".into());
        s.secondary_model = Some("claude-opus-5-6".into());
        let [i1, i2] = pair_identities(
            slot_identity(&s, &catalog, ScreenerSlot::Primary).unwrap(),
            slot_identity(&s, &catalog, ScreenerSlot::Secondary).unwrap(),
        );
        assert_eq!(i1.name, "Gemini Helium");
        assert_eq!(i2.name, "Claude Opus 5.6");
    }

    #[test]
    fn antigravity_twice_without_model_conflicts_and_resolves_model_name() {
        let catalog = ProviderModels {
            antigravity: vec![model("gemini-helium", &["low", "high"], true, false)],
            ..ProviderModels::default()
        };
        let settings = AppSettings {
            primary_provider: "antigravity".into(),
            primary_model: None,
            secondary_provider: Some("antigravity".into()),
            secondary_model: None,
            ..AppSettings::default()
        };
        assert_eq!(dual_conflict(&settings, &catalog), Some(DualConflict::SameModel));
        assert!(!dual_ready(&settings, &catalog));
        let p_ident = slot_identity(&settings, &catalog, ScreenerSlot::Primary).unwrap();
        assert_ne!(p_ident.name, "Antigravity");
        assert_eq!(p_ident.name, "GEMINI-HELIUM");
    }

    #[test]
    fn suggest_secondary_never_returns_a_conflict() {
        let mut catalog = ProviderModels {
            antigravity: vec![
                model("gemini-helium", &["low", "high"], true, false),
                model("gemini-4-neon", &["low", "high"], false, false),
            ],
            claude: vec![
                model("claude-sonnet-5-6", &["medium"], true, false),
                model("claude-opus-5-6", &["high"], false, false),
            ],
            ..ProviderModels::default()
        };
        catalog.openrouter = vec![
            model(DEFAULT_OPENROUTER_MODEL, &["medium"], true, false),
            model("google/gemini-2.5-pro", &["high"], false, false),
        ];

        for primary in [
            ProviderKind::Claude,
            ProviderKind::Codex,
            ProviderKind::Antigravity,
            ProviderKind::OpenRouter,
            ProviderKind::Local,
        ] {
            for connected in [
                vec![primary],
                vec![primary, ProviderKind::Claude, ProviderKind::Codex],
                vec![ProviderKind::Antigravity, ProviderKind::OpenRouter],
            ] {
                let mut s = AppSettings {
                    primary_provider: provider_id(primary).into(),
                    local_endpoint: locus_core::LocalEndpointConfig::BuiltIn,
                    ..AppSettings::default()
                };
                if let Some((sec_kind, sec_model)) = suggest_secondary(&s, &catalog, &connected) {
                    use_model(&mut s, ScreenerSlot::Secondary, sec_kind, sec_model.as_deref());
                    assert_eq!(
                        dual_conflict(&s, &catalog),
                        None,
                        "suggest_secondary conflicted for primary={primary:?}, connected={connected:?}, suggested=({sec_kind:?}, {sec_model:?})"
                    );
                } else if primary == ProviderKind::Local
                    && !connected.iter().any(|&k| k != ProviderKind::Local)
                {
                    // Built-in local with no other provider correctly returns None.
                }
            }
        }
    }

    #[test]
    fn use_model_for_secondary_openrouter_default_saves_explicit_model() {
        let mut s = AppSettings {
            primary_provider: "openrouter".into(),
            openrouter_model: Some("vendor/custom".into()),
            ..AppSettings::default()
        };
        use_model(&mut s, ScreenerSlot::Secondary, ProviderKind::OpenRouter, None);
        assert_eq!(s.secondary_provider.as_deref(), Some("openrouter"));
        assert_eq!(
            s.secondary_model.as_deref(),
            Some(DEFAULT_OPENROUTER_MODEL)
        );
        assert!(dual_conflict(&s, &ProviderModels::default()).is_none());
    }

    #[test]
    fn effective_model_matches_default_row_for_claude_codex_and_antigravity() {
        let catalog = ProviderModels {
            claude: vec![model("claude-sonnet-4-6", &[], true, false)],
            codex: vec![model("gpt-5.4", &[], true, false)],
            antigravity: vec![model("gemini-helium", &[], true, false)],
            ..ProviderModels::default()
        };
        for (kind, expected) in [
            (ProviderKind::Claude, "claude-sonnet-4-6"),
            (ProviderKind::Codex, "gpt-5.4"),
            (ProviderKind::Antigravity, "gemini-helium"),
        ] {
            let default_row = ProviderTarget {
                kind,
                model: None,
                api_key: None,
                local: None,
            };
            let explicit = ProviderTarget {
                kind,
                model: Some(expected.into()),
                api_key: None,
                local: None,
            };
            assert_eq!(
                effective_model(&catalog, &default_row).as_deref(),
                Some(expected),
                "default row mismatch for {kind:?}"
            );
            assert_eq!(
                effective_model(&catalog, &default_row),
                effective_model(&catalog, &explicit),
                "default row and explicit slot model must match for {kind:?}"
            );
        }
    }
}
