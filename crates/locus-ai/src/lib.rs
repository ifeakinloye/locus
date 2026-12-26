//! AI provider connections (Claude Code CLI, Codex app-server, Antigravity CLI, OpenRouter)
//! and unified screening tools (`cite`, `record_criterion`, `recommend_decision`) exposed
//! over a local MCP server and as OpenAI-compatible function calls.
//!
//! Provider auth patterns follow T3 Code (MIT, https://github.com/pingdotgg/t3code).
//! CLI transport and MCP server scaffolding adapted from the earlier Locus prototype.

pub(crate) mod anthropic_api;
pub mod antigravity;
pub mod api_catalog;
pub(crate) mod api_loop;
pub mod auth;
pub mod binary_lookup;
mod bib_extract;
pub mod builtin;
pub mod claude;
pub mod codex;
mod flag_draft;
pub(crate) mod gemini_api;
pub mod limits;
pub mod local;
pub mod mcp_server;
pub mod models;
pub(crate) mod openai_api;
pub mod openrouter;
pub mod orchestrator;
mod prompt;
pub mod queue;
pub mod tools;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use antigravity::{
    AntigravityClient, AntigravityRunConfig, DEFAULT_ANTIGRAVITY_MODEL, build_safe_antigravity_args,
};
pub use auth::{
    AntigravityAuthStatus, ApiKeyError, ApiKeySource, ApiKeyStore, ClaudeAuthStatus,
    CodexAccountStatus, OpenRouterCredit, OpenRouterKeyError, OpenRouterKeyInfo,
    OpenRouterKeySource, OpenRouterKeyStore, ProviderBilling, SECRET_STORE_NAME,
    check_antigravity_auth, check_claude_auth, check_codex_auth, openrouter_key_source,
    provider_install_command, provider_install_guide_url, run_openrouter_oauth,
    run_provider_install, run_provider_login, run_provider_login_with_url, run_provider_logout,
    save_and_verify_openrouter_key, verify_api_key, verify_openrouter_key,
    verify_saved_openrouter_key,
};
pub use bib_extract::ExtractedBib;
pub use binary_lookup::{
    find_antigravity_binary, find_binary, find_claude_binary, find_codex_binary,
};
pub use builtin::{
    BuiltInBlurSpec, BuiltInCardView, BuiltInEngine, CardInputs, CatalogFile, CatalogModel,
    ChoiceReason, DownloadError, DownloadHandle, DownloadProgress, Effect, EngineEvent,
    EngineFailure, EngineLease, EngineState, ExitInfo, HardwareProfile, InstallState, MemoryUse,
    ModelId, ModelRole, ModelTerms, PowerNote, RedactedKey,
};
pub use claude::{ClaudeClient, ClaudeRunConfig, build_safe_claude_args};
pub use codex::{CodexClient, CodexRunConfig, build_codex_mcp_overrides};
pub use limits::{
    ProviderQuota, QuotaState, UsageWindow, WindowKind, fetch_antigravity_quota,
    fetch_codex_quota,
};
pub use local::{LocalServerState, probe_local_server, validate_loopback_url};
pub use mcp_server::{LocusMcpServer, RunningMcpServer};
pub use models::{
    ModelInfo, ModelPrice, ProviderModels, discover_all_models, discover_antigravity_models,
    discover_claude_models, discover_codex_models, discover_openrouter_models, fallback_models,
};
pub use openrouter::{OpenRouterClient, OpenRouterRunConfig};
pub use orchestrator::{
    ChatOutput, ChatRequest, ChatTurn, DualScreeningOutput, Orchestrator, OtherScreener,
    ProviderTarget, ScreeningOutput, ScreeningRequest, draft_criteria_from_protocol,
    draft_criteria_with_usage, run_dual_screening, screen_paper, stream_paper_chat,
};
pub use prompt::DraftCriterion;
pub use queue::{QueueEvent, QueueSnapshot, ScreeningQueue};
pub use tools::{
    RecordedAssessment, ScreeningRecommendation, ScreeningToolSession, ToolCallOutcome,
};

/// The reasoning levels Locus offers. Providers map or clamp them as needed.
pub const REASONING_EFFORTS: [&str; 4] = ["low", "medium", "high", "max"];

/// The matching level in lowercase, or `None` if `effort` is unset or unknown.
pub(crate) fn normalize_effort(effort: Option<&str>) -> Option<&'static str> {
    let effort = effort?.trim();
    REASONING_EFFORTS
        .into_iter()
        .find(|level| level.eq_ignore_ascii_case(effort))
}

#[derive(Debug, Error)]
pub enum AiError {
    #[error("provider binary not found: {0}")]
    MissingBinary(String),
    #[error("authentication required for {0}: {1}")]
    AuthRequired(String, String),
    #[error("provider process failed: {0}")]
    Process(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("HTTP request failed: {0}")]
    Http(String),
    #[error("keyring error: {0}")]
    Keyring(String),
    #[error("paper exceeds context limit for {model}")]
    PaperTooLong { model: String },
    #[error("local model server unavailable: {0}")]
    LocalServerUnavailable(String),
    #[error("local model ran out of memory: {model}")]
    LocalOutOfMemory { model: String },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Claude,
    Codex,
    OpenRouter,
    Antigravity,
    Local,
    AnthropicApi,
    #[serde(rename = "openai_api")]
    OpenAiApi,
    GeminiApi,
}

impl ProviderKind {
    /// True for direct vendor API providers (Anthropic API, OpenAI API, Gemini API).
    pub fn is_direct_api(self) -> bool {
        matches!(self, Self::AnthropicApi | Self::OpenAiApi | Self::GeminiApi)
    }

    /// True for providers authenticated with a user-supplied API key (direct APIs + OpenRouter).
    pub fn uses_api_key(self) -> bool {
        self.is_direct_api() || self == Self::OpenRouter
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    TextDelta { text: String },
    ThinkingDelta { text: String },
    ToolStart { name: String, summary: String },
    ToolEnd { name: String, ok: bool },
    TurnComplete { stop_reason: String },
    Error { message: String },
}

/// Receiver side gets live progress. Sending never blocks, and a dropped receiver is ignored.
pub type EventSink = tokio::sync::mpsc::UnboundedSender<StreamEvent>;

pub(crate) fn emit(events: Option<&EventSink>, event: StreamEvent) {
    if let Some(events) = events {
        let _ = events.send(event);
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageMetrics {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Provider-reported. Zero when the provider reports none (Codex); notional for
    /// Claude subscription sign-ins.
    pub cost_usd: f64,
    pub duration_ms: u64,
}
