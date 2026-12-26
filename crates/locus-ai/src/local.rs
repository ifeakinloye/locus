//! Privacy-enforced local model engine for Ollama, LM Studio, and custom localhost
//! OpenAI-compatible servers.
//!
//! Guarantees:
//! - Strictly loopback HTTP only (`localhost` rewritten to `127.0.0.1`, `127.0.0.0/8`, `[::1]`).
//! - Rejects URLs containing credentials, non-`http` schemes, or non-loopback hosts.
//! - Uses a dedicated `reqwest::Client` with `.no_proxy()` and `redirect::Policy::none()`,
//!   never sending OpenRouter headers.
//! - Hides Ollama models with `remote_host`, `remote_model`, or `:cloud` tags during discovery
//!   and rechecks the selected model before every run.
//! - Structured JSON-only screening, chat, criteria drafting, and flag drafting (no native
//!   tool-calling required).
//! - Conservative context-window check; never silently truncates papers.
//! - Process-wide single-run semaphore acquired outside the per-turn timeout.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use locus_core::{ChatMessage, LocalEndpointConfig, strip_citation_markers};
use reqwest::Url;
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tracing::{debug, warn};

use crate::builtin::{self, BuiltInEngine, EngineLease, RedactedKey};
use crate::models::ModelInfo;
use crate::prompt;
use crate::tools::ScreeningToolSession;
use crate::{AiError, EventSink, StreamEvent, UsageMetrics, emit};

pub const DEFAULT_OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";
pub const DEFAULT_LM_STUDIO_BASE_URL: &str = "http://127.0.0.1:1234";
pub const DEFAULT_LOCAL_CONTEXT_TOKENS: u32 = 8_192;

const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const SHOW_TIMEOUT: Duration = Duration::from_secs(2);
const CHARS_PER_TOKEN_ESTIMATE: f64 = 3.5;
const RESPONSE_OVERHEAD_TOKENS: u64 = 1_024;
const BUILTIN_RESPONSE_OVERHEAD_TOKENS: u64 = 4_096;
const BUILTIN_MAX_TOKENS: u32 = 4_096;
const TOKENS_PER_IMAGE: u64 = 1_024;
const MIN_OLLAMA_NUM_CTX: u32 = 2_048;

static LOCAL_RUN_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

/// Process-wide single-run permit for local inference. Acquire BEFORE starting the turn timeout
/// so a queued second local screener never times out while waiting.
pub(crate) fn local_run_semaphore() -> Arc<Semaphore> {
    LOCAL_RUN_SEMAPHORE
        .get_or_init(|| Arc::new(Semaphore::new(1)))
        .clone()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LocalServerState {
    #[default]
    Unchecked,
    Checking,
    NotRunning,
    NoModels,
    Ready {
        models: Vec<ModelInfo>,
    },
    Failed(String),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum EndpointKind {
    Ollama,
    LmStudio,
    Custom,
    BuiltIn,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedLocalModel {
    kind: EndpointKind,
    base_url: String,
    pub(crate) model: String,
    pub(crate) context_tokens: u32,
    pub(crate) supports_vision: bool,
    pub(crate) api_key: Option<RedactedKey>,
    pub(crate) is_builtin: bool,
    pub(crate) builtin_engine: Option<BuiltInEngine>,
}

/// Build a resolved target from an active built-in `EngineLease`.
pub(crate) fn resolved_from_builtin_lease(
    lease: &EngineLease,
    engine: BuiltInEngine,
) -> ResolvedLocalModel {
    ResolvedLocalModel {
        kind: EndpointKind::BuiltIn,
        base_url: lease.base_url.clone(),
        model: lease.model.to_string(),
        context_tokens: lease.context_tokens,
        supports_vision: false,
        api_key: Some(lease.api_key.clone()),
        is_builtin: true,
        builtin_engine: Some(engine),
    }
}

pub(crate) fn default_builtin_models_dir() -> Option<std::path::PathBuf> {
    locus_core::LocusStore::default_db_path()
        .parent()
        .map(std::path::Path::to_path_buf)
}

fn builtin_model_display_name(model_id: &str) -> String {
    builtin::find_model(model_id)
        .map(|m| m.name.to_string())
        .unwrap_or_else(|| model_id.to_string())
}

/// Validate that `raw` is a plain `http://` loopback URL with no userinfo/credentials,
/// rewriting `localhost` to `127.0.0.1` so DNS cannot escape loopback.
pub fn validate_loopback_url(raw: &str) -> Result<String, AiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AiError::LocalServerUnavailable(
            "Local server URL is empty.".into(),
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| AiError::LocalServerUnavailable(format!("Invalid local server URL: {e}")))?;
    if parsed.scheme() != "http" {
        return Err(AiError::LocalServerUnavailable(
            "Local server URL must use http://.".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AiError::LocalServerUnavailable(
            "Local server URL must not contain credentials.".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AiError::LocalServerUnavailable(
            "Local server URL must not contain a query string or fragment.".into(),
        ));
    }

    let host_str = match parsed.host_str() {
        Some(h) if h.eq_ignore_ascii_case("localhost") => "127.0.0.1".to_string(),
        Some(h) => {
            let unbracketed = h
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or(h);
            if let Ok(ip) = unbracketed.parse::<Ipv4Addr>()
                && ip.is_loopback()
            {
                ip.to_string()
            } else if let Ok(ip) = unbracketed.parse::<Ipv6Addr>()
                && ip.is_loopback()
            {
                format!("[{ip}]")
            } else {
                return Err(AiError::LocalServerUnavailable(format!(
                    "Local server host '{h}' is not allowed; use localhost, 127.0.0.1, or [::1]."
                )));
            }
        }
        None => {
            return Err(AiError::LocalServerUnavailable(
                "Local server URL has no host.".into(),
            ));
        }
    };

    let port = parsed
        .port()
        .map(|p| format!(":{p}"))
        .unwrap_or_default();
    let path = parsed.path().trim_end_matches('/');
    Ok(format!("http://{host_str}{port}{path}"))
}

fn openai_api_url(base_url: &str, suffix: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    let root = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    format!("{root}/v1{suffix}")
}

fn local_http_client(timeout: Duration) -> Result<reqwest::Client, AiError> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|e| AiError::Http(format!("build local HTTP client: {e}")))
}

fn endpoint_kind_and_url(
    config: &LocalEndpointConfig,
    base_override: Option<&str>,
) -> Result<(EndpointKind, String, Option<u32>), AiError> {
    match config {
        LocalEndpointConfig::BuiltIn => Ok((EndpointKind::BuiltIn, String::new(), None)),
        LocalEndpointConfig::Ollama => {
            let url = validate_loopback_url(base_override.unwrap_or(DEFAULT_OLLAMA_BASE_URL))?;
            Ok((EndpointKind::Ollama, url, None))
        }
        LocalEndpointConfig::LmStudio => {
            let url = validate_loopback_url(base_override.unwrap_or(DEFAULT_LM_STUDIO_BASE_URL))?;
            Ok((EndpointKind::LmStudio, url, None))
        }
        LocalEndpointConfig::Custom {
            base_url,
            context_tokens,
        } => {
            let url = validate_loopback_url(base_override.unwrap_or(base_url))?;
            Ok((EndpointKind::Custom, url, *context_tokens))
        }
    }
}

/// Probe a configured local inference server and return its available models.
pub async fn probe_local_server(config: &LocalEndpointConfig) -> LocalServerState {
    probe_local_server_with_override(config, None, PROBE_TIMEOUT).await
}

pub(crate) async fn probe_local_server_with_override(
    config: &LocalEndpointConfig,
    base_override: Option<&str>,
    timeout: Duration,
) -> LocalServerState {
    let (kind, base_url, configured_ctx) = match endpoint_kind_and_url(config, base_override) {
        Ok(tuple) => tuple,
        Err(err) => return LocalServerState::Failed(err.to_string()),
    };
    match kind {
        EndpointKind::BuiltIn => probe_builtin_metadata(),
        EndpointKind::Ollama => probe_ollama_at(&base_url, timeout).await,
        EndpointKind::LmStudio => probe_lm_studio_at(&base_url, timeout).await,
        EndpointKind::Custom => probe_openai_compat_at(&base_url, configured_ctx, timeout).await,
    }
}

/// Metadata-only scan of installed built-in catalog entries (never starts `llama-server`).
fn probe_builtin_metadata() -> LocalServerState {
    let Some(base_dir) = default_builtin_models_dir() else {
        return LocalServerState::NoModels;
    };
    let models: Vec<ModelInfo> = builtin::catalog()
        .iter()
        .filter(|m| builtin::store::is_installed(&base_dir, m))
        .enumerate()
        .map(|(idx, m)| ModelInfo {
            id: m.id.to_string(),
            label: m.name.to_string(),
            efforts: Vec::new(),
            is_default: idx == 0,
            older: false,
            context_tokens: Some(16_384),
            price: None,
            supports_vision: false,
        })
        .collect();
    if models.is_empty() {
        LocalServerState::NoModels
    } else {
        LocalServerState::Ready { models }
    }
}

/// True when an Ollama `/api/tags` or `/api/show` entry points to a remote/cloud model.
pub(crate) fn is_ollama_remote_model(entry: &Value) -> bool {
    let has_non_empty = |key: &str| {
        entry.get(key).is_some_and(|v| match v {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            _ => true,
        })
    };
    if has_non_empty("remote_host") || has_non_empty("remote_model") {
        return true;
    }
    for key in ["name", "model"] {
        if let Some(tag) = entry.get(key).and_then(Value::as_str)
            && is_cloud_model_tag(tag)
        {
            return true;
        }
    }
    false
}

fn is_cloud_model_tag(name: &str) -> bool {
    name.to_ascii_lowercase().contains(":cloud")
}

fn ollama_names_match(candidate: &str, requested: &str) -> bool {
    if candidate.eq_ignore_ascii_case(requested) {
        return true;
    }
    if !requested.contains(':') {
        let with_latest = format!("{requested}:latest");
        if candidate.eq_ignore_ascii_case(&with_latest) {
            return true;
        }
    }
    false
}

fn parse_ollama_show_metadata(show: &Value) -> (u32, bool) {
    let mut context_tokens = None;
    let mut supports_vision = false;

    if let Some(caps) = show.get("capabilities").and_then(Value::as_array) {
        if caps.iter().any(|c| {
            c.as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("vision"))
        }) {
            supports_vision = true;
        }
    }

    if let Some(proj) = show.get("projector_info")
        && proj.is_object()
    {
        supports_vision = true;
    }

    if let Some(info) = show.get("model_info").and_then(Value::as_object) {
        for (key, value) in info {
            let lower = key.to_ascii_lowercase();
            if lower.ends_with(".context_length")
                && let Some(n) = value
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| *n > 0)
            {
                context_tokens = Some(n);
            }
            if lower.contains("vision")
                || lower.contains("projector")
                || lower.contains(".mmproj")
            {
                supports_vision = true;
            }
        }
    }

    if context_tokens.is_none()
        && let Some(params) = show.get("parameters").and_then(Value::as_str)
    {
        for line in params.lines() {
            let mut parts = line.split_whitespace();
            if parts.next() == Some("num_ctx")
                && let Some(val) = parts.next().and_then(|s| s.parse::<u32>().ok())
                && val > 0
            {
                context_tokens = Some(val);
                break;
            }
        }
    }

    if !supports_vision
        && let Some(families) = show
            .pointer("/details/families")
            .and_then(Value::as_array)
    {
        supports_vision = families.iter().any(|f| {
            f.as_str().is_some_and(|s| {
                let lower = s.to_ascii_lowercase();
                lower == "clip" || lower == "mllama" || lower.contains("vl")
            })
        });
    }

    (
        context_tokens.unwrap_or(DEFAULT_LOCAL_CONTEXT_TOKENS),
        supports_vision,
    )
}

async fn fetch_ollama_show(client: &reqwest::Client, base_url: &str, model: &str) -> Option<Value> {
    let resp = client
        .post(format!("{base_url}/api/show"))
        .json(&json!({ "model": model }))
        .timeout(SHOW_TIMEOUT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().await.ok()
}

pub(crate) async fn probe_ollama_at(base_url: &str, timeout: Duration) -> LocalServerState {
    let client = match local_http_client(timeout) {
        Ok(c) => c,
        Err(e) => return LocalServerState::Failed(e.to_string()),
    };
    let resp = match client.get(format!("{base_url}/api/tags")).send().await {
        Ok(r) => r,
        Err(e) if e.is_connect() || e.is_timeout() => return LocalServerState::NotRunning,
        Err(e) => return LocalServerState::Failed(format!("Ollama probe failed: {e}")),
    };
    if !resp.status().is_success() {
        return LocalServerState::Failed(format!("Ollama returned HTTP {}", resp.status().as_u16()));
    }
    let body: Value = match resp.json().await {
        Ok(b) => b,
        Err(e) => return LocalServerState::Failed(format!("Invalid Ollama response: {e}")),
    };
    let Some(rows) = body.get("models").and_then(Value::as_array) else {
        return LocalServerState::Failed("Ollama /api/tags missing models list.".into());
    };

    let mut models = Vec::new();
    for entry in rows {
        if is_ollama_remote_model(entry) {
            continue;
        }
        let Some(name) = entry
            .get("name")
            .or_else(|| entry.get("model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        let show = fetch_ollama_show(&client, base_url, name).await;
        if let Some(ref s) = show
            && is_ollama_remote_model(s)
        {
            continue;
        }
        let (context_tokens, supports_vision) = show
            .as_ref()
            .map_or((DEFAULT_LOCAL_CONTEXT_TOKENS, false), parse_ollama_show_metadata);

        models.push(ModelInfo {
            id: name.to_string(),
            label: name.to_string(),
            efforts: Vec::new(),
            is_default: models.is_empty(),
            older: false,
            context_tokens: Some(context_tokens),
            price: None,
            supports_vision,
        });
    }

    if models.is_empty() {
        LocalServerState::NoModels
    } else {
        LocalServerState::Ready { models }
    }
}

pub(crate) async fn probe_lm_studio_at(base_url: &str, timeout: Duration) -> LocalServerState {
    let client = match local_http_client(timeout) {
        Ok(c) => c,
        Err(e) => return LocalServerState::Failed(e.to_string()),
    };
    let v0_url = format!("{}/api/v0/models", base_url.trim_end_matches('/'));
    match client.get(&v0_url).send().await {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(body) = resp.json::<Value>().await
                && let Some(rows) = body.get("data").and_then(Value::as_array)
            {
                let models = parse_lm_studio_v0_models(rows);
                return if models.is_empty() {
                    LocalServerState::NoModels
                } else {
                    LocalServerState::Ready { models }
                };
            }
        }
        Ok(_) => {
            // Fall back to /v1/models when /api/v0/models is unavailable.
        }
        Err(e) if e.is_connect() || e.is_timeout() => return LocalServerState::NotRunning,
        Err(e) => return LocalServerState::Failed(format!("LM Studio probe failed: {e}")),
    }

    probe_openai_compat_at(base_url, None, timeout).await
}

fn parse_lm_studio_v0_models(rows: &[Value]) -> Vec<ModelInfo> {
    let mut models = Vec::new();
    for row in rows {
        let Some(id) = row
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let loaded_ctx = row
            .get("loaded_context_length")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0);
        let max_ctx = row
            .get("max_context_length")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0);
        let context_tokens = loaded_ctx.or(max_ctx);
        let supports_vision = row
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t.eq_ignore_ascii_case("vlm"))
            || row
                .get("capabilities")
                .and_then(Value::as_array)
                .is_some_and(|caps| {
                    caps.iter()
                        .any(|c| c.as_str().is_some_and(|s| s.eq_ignore_ascii_case("vision")))
                });
        models.push(ModelInfo {
            id: id.to_string(),
            label: id.to_string(),
            efforts: Vec::new(),
            is_default: models.is_empty(),
            older: false,
            context_tokens,
            price: None,
            supports_vision,
        });
    }
    models
}

pub(crate) async fn probe_openai_compat_at(
    base_url: &str,
    configured_ctx: Option<u32>,
    timeout: Duration,
) -> LocalServerState {
    let client = match local_http_client(timeout) {
        Ok(c) => c,
        Err(e) => return LocalServerState::Failed(e.to_string()),
    };
    let url = openai_api_url(base_url, "/models");
    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(e) if e.is_connect() || e.is_timeout() => return LocalServerState::NotRunning,
        Err(e) => return LocalServerState::Failed(format!("Local server probe failed: {e}")),
    };
    if !resp.status().is_success() {
        return LocalServerState::Failed(format!(
            "Local server returned HTTP {}",
            resp.status().as_u16()
        ));
    }
    let body: Value = match resp.json().await {
        Ok(b) => b,
        Err(e) => return LocalServerState::Failed(format!("Invalid /v1/models response: {e}")),
    };
    let Some(rows) = body.get("data").and_then(Value::as_array) else {
        return LocalServerState::Failed("Local /v1/models response missing data list.".into());
    };
    let models: Vec<ModelInfo> = rows
        .iter()
        .filter_map(|row| {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?;
            Some(ModelInfo {
                id: id.to_string(),
                label: id.to_string(),
                efforts: Vec::new(),
                is_default: false,
                older: false,
                context_tokens: configured_ctx,
                price: None,
                supports_vision: false,
            })
        })
        .collect();
    if models.is_empty() {
        LocalServerState::NoModels
    } else {
        let mut models = models;
        models[0].is_default = true;
        LocalServerState::Ready { models }
    }
}

/// Validate loopback URL, recheck Ollama's remote/cloud filter for the selected model, and
/// fetch fresh `context_tokens` and `supports_vision` before every run.
pub(crate) async fn resolve_and_verify_local_model(
    config: &LocalEndpointConfig,
    requested_model: Option<&str>,
    base_override: Option<&str>,
    timeout: Duration,
) -> Result<ResolvedLocalModel, AiError> {
    let (kind, base_url, configured_ctx) = endpoint_kind_and_url(config, base_override)?;
    let requested = requested_model
        .map(str::trim)
        .filter(|m| !m.is_empty());

    match kind {
        EndpointKind::BuiltIn => {
            // Metadata-only validation: never start `llama-server` inside resolve_and_verify_local_model.
            let model_entry = match requested {
                Some(req) => builtin::find_model(req).ok_or_else(|| {
                    AiError::LocalServerUnavailable(format!(
                        "Built-in model '{req}' is not in the catalog."
                    ))
                })?,
                None => builtin::catalog().first().ok_or_else(|| {
                    AiError::LocalServerUnavailable("No built-in models are configured.".into())
                })?,
            };
            let base_dir = default_builtin_models_dir().ok_or_else(|| {
                AiError::LocalServerUnavailable("Could not locate the built-in models folder.".into())
            })?;
            if !builtin::store::is_installed(&base_dir, model_entry) {
                return Err(AiError::LocalServerUnavailable(format!(
                    "Built-in model '{}' is not installed.",
                    model_entry.name
                )));
            }
            let ctx = builtin::engine::shared_builtin_engine().context_tokens_for_launch();
            Ok(ResolvedLocalModel {
                kind,
                base_url: String::new(),
                model: model_entry.id.to_string(),
                context_tokens: ctx,
                supports_vision: false,
                api_key: None,
                is_builtin: true,
                builtin_engine: None,
            })
        }
        EndpointKind::Ollama => {
            if let Some(m) = requested
                && is_cloud_model_tag(m)
            {
                return Err(AiError::LocalServerUnavailable(format!(
                    "Ollama model '{m}' is a cloud model and cannot run locally."
                )));
            }
            let client = local_http_client(timeout.min(PROBE_TIMEOUT))?;
            let resp = client
                .get(format!("{base_url}/api/tags"))
                .send()
                .await
                .map_err(|e| {
                    AiError::LocalServerUnavailable(format!("Ollama is not reachable: {e}"))
                })?;
            if !resp.status().is_success() {
                return Err(AiError::LocalServerUnavailable(format!(
                    "Ollama returned HTTP {}",
                    resp.status().as_u16()
                )));
            }
            let body: Value = resp
                .json()
                .await
                .map_err(|e| AiError::Protocol(format!("Invalid Ollama /api/tags JSON: {e}")))?;
            let rows = body
                .get("models")
                .and_then(Value::as_array)
                .ok_or_else(|| AiError::Protocol("Ollama /api/tags missing models list.".into()))?;

            let mut matched_entry: Option<(String, &Value)> = None;
            for entry in rows {
                let Some(name) = entry
                    .get("name")
                    .or_else(|| entry.get("model"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let matches = match requested {
                    Some(req) => ollama_names_match(name, req),
                    None => !is_ollama_remote_model(entry),
                };
                if matches {
                    if is_ollama_remote_model(entry) {
                        return Err(AiError::LocalServerUnavailable(format!(
                            "Ollama model '{name}' is remote/cloud and is blocked for privacy."
                        )));
                    }
                    matched_entry = Some((name.to_string(), entry));
                    break;
                }
            }
            let (model_name, _) = matched_entry.ok_or_else(|| match requested {
                Some(req) => AiError::LocalServerUnavailable(format!(
                    "Ollama model '{req}' is not available locally."
                )),
                None => AiError::LocalServerUnavailable("No local Ollama models found.".into()),
            })?;

            let show = fetch_ollama_show(&client, &base_url, &model_name).await;
            if let Some(ref s) = show
                && is_ollama_remote_model(s)
            {
                return Err(AiError::LocalServerUnavailable(format!(
                    "Ollama model '{model_name}' reports remote metadata and is blocked for privacy."
                )));
            }
            let (context_tokens, supports_vision) = show
                .as_ref()
                .map_or((DEFAULT_LOCAL_CONTEXT_TOKENS, false), parse_ollama_show_metadata);
            Ok(ResolvedLocalModel {
                kind,
                base_url,
                model: model_name,
                context_tokens,
                supports_vision,
                api_key: None,
                is_builtin: false,
                builtin_engine: None,
            })
        }
        EndpointKind::LmStudio => {
            let state = probe_lm_studio_at(&base_url, timeout.min(PROBE_TIMEOUT)).await;
            match state {
                LocalServerState::Ready { models } => {
                    let chosen = match requested {
                        Some(req) => models
                            .iter()
                            .find(|m| m.id == req)
                            .ok_or_else(|| {
                                AiError::LocalServerUnavailable(format!(
                                    "LM Studio model '{req}' is not loaded or listed."
                                ))
                            })?,
                        None => &models[0],
                    };
                    Ok(ResolvedLocalModel {
                        kind,
                        base_url,
                        model: chosen.id.clone(),
                        context_tokens: chosen
                            .context_tokens
                            .unwrap_or(DEFAULT_LOCAL_CONTEXT_TOKENS),
                        supports_vision: chosen.supports_vision,
                        api_key: None,
                        is_builtin: false,
                        builtin_engine: None,
                    })
                }
                LocalServerState::NoModels => Err(AiError::LocalServerUnavailable(
                    "No models loaded in LM Studio.".into(),
                )),
                LocalServerState::NotRunning => Err(AiError::LocalServerUnavailable(
                    "LM Studio server is not running.".into(),
                )),
                LocalServerState::Failed(msg) => Err(AiError::LocalServerUnavailable(msg)),
                LocalServerState::Unchecked | LocalServerState::Checking => Err(
                    AiError::LocalServerUnavailable("LM Studio server not checked.".into()),
                ),
            }
        }
        EndpointKind::Custom => {
            let model = match requested {
                Some(req) => req.to_string(),
                None => match probe_openai_compat_at(
                    &base_url,
                    configured_ctx,
                    timeout.min(PROBE_TIMEOUT),
                )
                .await
                {
                    LocalServerState::Ready { models } => models[0].id.clone(),
                    LocalServerState::NoModels => {
                        return Err(AiError::LocalServerUnavailable(
                            "No models reported by custom local server.".into(),
                        ));
                    }
                    LocalServerState::NotRunning => {
                        return Err(AiError::LocalServerUnavailable(
                            "Custom local server is not running.".into(),
                        ));
                    }
                    LocalServerState::Failed(msg) => return Err(AiError::LocalServerUnavailable(msg)),
                    LocalServerState::Unchecked | LocalServerState::Checking => {
                        return Err(AiError::LocalServerUnavailable(
                            "Custom local server not checked.".into(),
                        ));
                    }
                },
            };
            Ok(ResolvedLocalModel {
                kind,
                base_url,
                model,
                context_tokens: configured_ctx.unwrap_or(DEFAULT_LOCAL_CONTEXT_TOKENS),
                supports_vision: false,
                api_key: None,
                is_builtin: false,
                builtin_engine: None,
            })
        }
    }
}


fn estimate_required_tokens_with_overhead(
    system: &str,
    user_text: &str,
    history: &[ChatMessage],
    image_count: usize,
    response_overhead: u64,
) -> u64 {
    let history_chars: usize = history.iter().map(|m| m.content.len()).sum();
    let total_chars = system.len() + user_text.len() + history_chars;
    let text_tokens = (total_chars as f64 / CHARS_PER_TOKEN_ESTIMATE).ceil() as u64;
    text_tokens + response_overhead + (image_count as u64 * TOKENS_PER_IMAGE)
}

fn ensure_context_fits(
    resolved: &ResolvedLocalModel,
    needed_tokens: u64,
) -> Result<u32, AiError> {
    if needed_tokens > resolved.context_tokens as u64 {
        return Err(AiError::PaperTooLong {
            model: resolved.model.clone(),
        });
    }
    Ok(needed_tokens
        .max(MIN_OLLAMA_NUM_CTX as u64)
        .min(resolved.context_tokens as u64) as u32)
}

#[derive(Debug)]
pub(crate) struct LocalTurnOutput {
    pub(crate) text: String,
    pub(crate) usage: UsageMetrics,
}

#[derive(Default)]
pub(crate) struct LocalChatExtras<'a> {
    pub(crate) history: &'a [ChatMessage],
    pub(crate) message: Option<&'a str>,
    pub(crate) images_png: &'a [Vec<u8>],
}

pub(crate) async fn call_local_json(
    resolved: &ResolvedLocalModel,
    system: &str,
    user_text: &str,
    schema_name: &str,
    schema: &Value,
    extras: LocalChatExtras<'_>,
    timeout: Duration,
) -> Result<LocalTurnOutput, AiError> {
    call_local_json_streaming(
        resolved,
        system,
        user_text,
        schema_name,
        schema,
        extras,
        timeout,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn call_local_json_streaming(
    resolved: &ResolvedLocalModel,
    system: &str,
    user_text: &str,
    schema_name: &str,
    schema: &Value,
    extras: LocalChatExtras<'_>,
    timeout: Duration,
    on_delta: Option<&mut (dyn FnMut(&str) + Send)>,
) -> Result<LocalTurnOutput, AiError> {
    let images = if resolved.supports_vision {
        extras.images_png
    } else {
        &[]
    };
    let mut combined_user = user_text.to_string();
    if let Some(msg) = extras.message {
        combined_user = format!("{user_text}\n\n{msg}");
    }
    let reserve = if resolved.is_builtin {
        BUILTIN_RESPONSE_OVERHEAD_TOKENS
    } else {
        RESPONSE_OVERHEAD_TOKENS
    };
    let needed = estimate_required_tokens_with_overhead(
        system,
        &combined_user,
        extras.history,
        images.len(),
        reserve,
    );
    let num_ctx = ensure_context_fits(resolved, needed)?;
    let client = local_http_client(timeout)?;

    match resolved.kind {
        EndpointKind::Ollama => {
            call_ollama_chat(
                &client,
                resolved,
                system,
                user_text,
                schema,
                num_ctx,
                extras,
                images,
            )
            .await
        }
        EndpointKind::LmStudio | EndpointKind::Custom | EndpointKind::BuiltIn => {
            call_openai_local_chat(
                &client,
                resolved,
                system,
                user_text,
                schema_name,
                schema,
                extras,
                images,
                on_delta,
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn call_ollama_chat(
    client: &reqwest::Client,
    resolved: &ResolvedLocalModel,
    system: &str,
    user_text: &str,
    schema: &Value,
    num_ctx: u32,
    extras: LocalChatExtras<'_>,
    images: &[Vec<u8>],
) -> Result<LocalTurnOutput, AiError> {
    let mut messages = Vec::new();
    if let Some(msg) = extras.message {
        messages.push(json!({
            "role": "system",
            "content": format!("{system}\n\n{user_text}")
        }));
        for turn in extras.history {
            let content = match turn.role {
                locus_core::ChatRole::User => turn.content.clone(),
                locus_core::ChatRole::Assistant => strip_citation_markers(&turn.content),
            };
            messages.push(json!({ "role": turn.role.as_str(), "content": content }));
        }
        messages.push(ollama_user_message(msg, images));
    } else {
        messages.push(json!({ "role": "system", "content": system }));
        messages.push(ollama_user_message(user_text, images));
    }

    let body = json!({
        "model": resolved.model,
        "stream": false,
        "format": schema,
        "options": { "num_ctx": num_ctx },
        "messages": messages
    });
    let resp = client
        .post(format!("{}/api/chat", resolved.base_url))
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() {
                AiError::LocalServerUnavailable(format!("Ollama is not reachable: {e}"))
            } else {
                AiError::Http(format!("Ollama /api/chat failed: {e}"))
            }
        })?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        return Err(AiError::Http(format!(
            "Ollama /api/chat returned HTTP {status}: {}",
            detail.chars().take(300).collect::<String>()
        )));
    }
    let payload: Value = resp
        .json()
        .await
        .map_err(|e| AiError::Protocol(format!("Invalid Ollama /api/chat response: {e}")))?;
    let text = payload
        .pointer("/message/content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let usage = UsageMetrics {
        input_tokens: payload
            .get("prompt_eval_count")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output_tokens: payload
            .get("eval_count")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cost_usd: 0.0,
        duration_ms: 0,
    };
    Ok(LocalTurnOutput { text, usage })
}

fn ollama_user_message(text: &str, images: &[Vec<u8>]) -> Value {
    if images.is_empty() {
        json!({ "role": "user", "content": text })
    } else {
        let encoded: Vec<String> = images
            .iter()
            .map(|png| base64::engine::general_purpose::STANDARD.encode(png))
            .collect();
        json!({ "role": "user", "content": text, "images": encoded })
    }
}

fn openai_local_user_message(text: &str, images: &[Vec<u8>]) -> Value {
    if images.is_empty() {
        return json!({ "role": "user", "content": text });
    }
    let mut parts = vec![json!({ "type": "text", "text": text })];
    for png in images {
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        parts.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:image/png;base64,{b64}") }
        }));
    }
    json!({ "role": "user", "content": parts })
}

#[allow(clippy::too_many_arguments)]
async fn call_openai_local_chat(
    client: &reqwest::Client,
    resolved: &ResolvedLocalModel,
    system: &str,
    user_text: &str,
    schema_name: &str,
    schema: &Value,
    extras: LocalChatExtras<'_>,
    images: &[Vec<u8>],
    on_delta: Option<&mut (dyn FnMut(&str) + Send)>,
) -> Result<LocalTurnOutput, AiError> {
    let streaming = on_delta.is_some();
    let url = openai_api_url(&resolved.base_url, "/chat/completions");
    let build_messages = |sys: &str| {
        let mut messages = Vec::new();
        if let Some(msg) = extras.message {
            messages.push(json!({
                "role": "system",
                "content": format!("{sys}\n\n{user_text}")
            }));
            for turn in extras.history {
                let content = match turn.role {
                    locus_core::ChatRole::User => turn.content.clone(),
                    locus_core::ChatRole::Assistant => strip_citation_markers(&turn.content),
                };
                messages.push(json!({ "role": turn.role.as_str(), "content": content }));
            }
            messages.push(openai_local_user_message(msg, images));
        } else {
            messages.push(json!({ "role": "system", "content": sys }));
            messages.push(openai_local_user_message(user_text, images));
        }
        messages
    };

    let mut body = json!({
        "model": resolved.model,
        "stream": streaming,
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": schema_name,
                "strict": true,
                "schema": schema
            }
        },
        "messages": build_messages(system)
    });
    if streaming {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if resolved.is_builtin {
        body["max_tokens"] = json!(BUILTIN_MAX_TOKENS);
    }

    let mut req = client.post(&url).json(&body);
    if let Some(ref key) = resolved.api_key {
        req = req.bearer_auth(key.expose());
    }
    let resp = req.send().await.map_err(|e| {
        if e.is_connect() {
            AiError::LocalServerUnavailable(format!("Local server is not reachable: {e}"))
        } else {
            AiError::Http(format!("Local /v1/chat/completions failed: {e}"))
        }
    })?;

    let resp = if resp.status() == reqwest::StatusCode::BAD_REQUEST {
        if resolved.is_builtin {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            if is_exceed_context_size_error(&detail) {
                return Err(AiError::PaperTooLong {
                    model: builtin_model_display_name(&resolved.model),
                });
            }
            debug!(
                target: "locus_ai::local",
                "built-in server rejected response_format with HTTP {}; retrying with schema in prompt",
                status.as_u16()
            );
        } else {
            debug!(
                target: "locus_ai::local",
                "local server rejected response_format with HTTP 400; retrying with schema in prompt"
            );
        }
        let fallback_system = format!(
            "{system}\n\nRespond ONLY with a single valid JSON object matching this JSON Schema:\n{schema}"
        );
        let mut fallback_body = json!({
            "model": resolved.model,
            "stream": streaming,
            "messages": build_messages(&fallback_system)
        });
        if streaming {
            fallback_body["stream_options"] = json!({ "include_usage": true });
        }
        if resolved.is_builtin {
            fallback_body["max_tokens"] = json!(BUILTIN_MAX_TOKENS);
        }
        let mut retry_req = client.post(&url).json(&fallback_body);
        if let Some(ref key) = resolved.api_key {
            retry_req = retry_req.bearer_auth(key.expose());
        }
        retry_req
            .send()
            .await
            .map_err(|e| AiError::Http(format!("Local retry /v1/chat/completions failed: {e}")))?
    } else {
        resp
    };

    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let detail = resp.text().await.unwrap_or_default();
        if resolved.is_builtin
            && status == reqwest::StatusCode::INTERNAL_SERVER_ERROR
            && let Some(ref engine) = resolved.builtin_engine
        {
            return Err(engine.report_compute_error_settled(status, &detail).await);
        }
        return Err(AiError::Http(format!(
            "Local /v1/chat/completions returned HTTP {status}: {}",
            detail.chars().take(300).collect::<String>()
        )));
    }

    if let Some(callback) = on_delta {
        return read_openai_streaming_or_json(resp, callback).await;
    }

    let payload: Value = resp.json().await.map_err(|e| {
        AiError::Protocol(format!("Invalid local /v1/chat/completions response: {e}"))
    })?;
    Ok(parse_openai_non_streaming_payload(&payload))
}

fn parse_openai_non_streaming_payload(payload: &Value) -> LocalTurnOutput {
    let text = payload
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let usage = UsageMetrics {
        input_tokens: payload
            .pointer("/usage/prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output_tokens: payload
            .pointer("/usage/completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cost_usd: 0.0,
        duration_ms: 0,
    };
    LocalTurnOutput { text, usage }
}

/// Incremental SSE parser for OpenAI-compatible `/v1/chat/completions` streams that also
/// transparently falls back to a plain JSON response when a server ignores `"stream": true`.
#[derive(Default)]
struct OpenAiSseAccumulator {
    raw_buf: Vec<u8>,
    saw_sse: bool,
    done: bool,
    text: String,
    usage: UsageMetrics,
    error: Option<String>,
    raw_fallback: Vec<u8>,
}

impl OpenAiSseAccumulator {
    fn feed(&mut self, bytes: &[u8], on_delta: &mut (dyn FnMut(&str) + Send)) {
        if self.done {
            return;
        }
        if !self.saw_sse {
            self.raw_fallback.extend_from_slice(bytes);
        }
        self.raw_buf.extend_from_slice(bytes);
        while let Some(pos) = self.raw_buf.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = self.raw_buf.drain(..=pos).collect();
            while line_bytes.last().is_some_and(|&b| b == b'\n' || b == b'\r') {
                line_bytes.pop();
            }
            let line = String::from_utf8_lossy(&line_bytes);
            self.process_line(&line, on_delta);
            if self.done {
                break;
            }
        }
    }

    fn process_line(&mut self, line: &str, on_delta: &mut (dyn FnMut(&str) + Send)) {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return;
        };
        if !self.saw_sse {
            self.saw_sse = true;
            self.raw_fallback.clear();
        }
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            return;
        }
        if data.is_empty() {
            return;
        }
        let Ok(payload) = serde_json::from_str::<Value>(data) else {
            return;
        };
        if let Some(err) = payload
            .pointer("/error/message")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.error = Some(err.to_string());
            return;
        }
        if let Some(prompt_tok) = payload
            .pointer("/usage/prompt_tokens")
            .and_then(Value::as_u64)
        {
            self.usage.input_tokens = prompt_tok;
        }
        if let Some(comp_tok) = payload
            .pointer("/usage/completion_tokens")
            .and_then(Value::as_u64)
        {
            self.usage.output_tokens = comp_tok;
        }
        if let Some(delta) = payload
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.text.push_str(delta);
            on_delta(delta);
        } else if let Some(full) = payload
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.text.push_str(full);
            on_delta(full);
        }
    }

    fn finish(mut self, on_delta: &mut (dyn FnMut(&str) + Send)) -> Result<LocalTurnOutput, AiError> {
        if !self.done && !self.raw_buf.is_empty() {
            let mut line_bytes = std::mem::take(&mut self.raw_buf);
            while line_bytes.last().is_some_and(|&b| b == b'\n' || b == b'\r') {
                line_bytes.pop();
            }
            let line = String::from_utf8_lossy(&line_bytes);
            self.process_line(&line, on_delta);
        }
        if let Some(err) = self.error {
            return Err(AiError::Protocol(err));
        }
        if self.saw_sse {
            return Ok(LocalTurnOutput {
                text: self.text,
                usage: self.usage,
            });
        }
        // Server ignored `"stream": true` and returned a single JSON object.
        let payload: Value = serde_json::from_slice(&self.raw_fallback).map_err(|e| {
            AiError::Protocol(format!("Invalid local /v1/chat/completions response: {e}"))
        })?;
        let out = parse_openai_non_streaming_payload(&payload);
        if !out.text.is_empty() {
            on_delta(&out.text);
        }
        Ok(out)
    }
}

async fn read_openai_streaming_or_json(
    mut resp: reqwest::Response,
    on_delta: &mut (dyn FnMut(&str) + Send),
) -> Result<LocalTurnOutput, AiError> {
    let mut acc = OpenAiSseAccumulator::default();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AiError::Http(format!("Local streaming /v1/chat/completions failed: {e}")))?
    {
        acc.feed(&chunk, on_delta);
        if acc.done {
            break;
        }
    }
    acc.finish(on_delta)
}

fn is_exceed_context_size_error(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/type")
                .and_then(Value::as_str)
                .map(|t| t == "exceed_context_size_error")
        })
        .unwrap_or(false)
}

fn add_usage(acc: &mut UsageMetrics, next: UsageMetrics) {
    acc.input_tokens = acc.input_tokens.saturating_add(next.input_tokens);
    acc.output_tokens = acc.output_tokens.saturating_add(next.output_tokens);
}

fn parse_local_json<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, AiError> {
    let trimmed = raw.trim();
    if let Ok(parsed) = serde_json::from_str::<T>(trimmed) {
        return Ok(parsed);
    }
    if let Some(stripped) = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .map(str::trim)
        && let Ok(parsed) = serde_json::from_str::<T>(stripped)
    {
        return Ok(parsed);
    }
    for (at, _) in trimmed.match_indices('{') {
        let mut iter = serde_json::Deserializer::from_str(&trimmed[at..]).into_iter::<T>();
        if let Some(Ok(parsed)) = iter.next() {
            return Ok(parsed);
        }
    }
    Err(AiError::Protocol(format!(
        "Local model returned invalid JSON: {}",
        trimmed.chars().take(200).collect::<String>()
    )))
}

const MIN_EXACT_QUOTE_CHARS: usize = 12;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct LocalQuote {
    #[serde(default)]
    sentence_ids: Vec<u32>,
    #[serde(default)]
    chunk_id: Option<String>,
    #[serde(default)]
    quote: String,
}

/// Resolve structured local quotes into `(chunk_id, verbatim_quote)` pairs for verification.
///
/// Order of preference per quote:
/// 1. Exact word-bounded substring (>= 12 chars) inside the target chunk for the tightest highlight.
/// 2. Valid `sentence_ids` resolved via `SentenceIndex` (contiguous same-chunk IDs merged into
///    one exact verbatim slice; non-contiguous or cross-chunk IDs emitted separately).
/// 3. Legacy fallback `(chunk_id, quote)` so invalid/missing IDs still hit normal repair logic.
fn resolve_local_quotes(
    quotes: &[LocalQuote],
    index: &prompt::SentenceIndex,
    doc: &locus_pdf::ExtractedDocument,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for q in quotes {
        resolve_one_local_quote(q, index, Some(doc), &mut out);
    }
    out
}

fn resolve_one_local_quote(
    q: &LocalQuote,
    index: &prompt::SentenceIndex,
    doc: Option<&locus_pdf::ExtractedDocument>,
    out: &mut Vec<(String, String)>,
) {
    let raw_quote = q.quote.trim();

    if !raw_quote.is_empty() && raw_quote.chars().count() >= MIN_EXACT_QUOTE_CHARS {
        let mut candidates: Vec<&str> = Vec::with_capacity(2);
        if let Some(cid) = q.chunk_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            candidates.push(cid);
        }
        if let Some(first_id) = q.sentence_ids.first().copied()
            && let Some(span) = index.get(first_id)
            && !candidates.contains(&span.chunk_id.as_str())
        {
            candidates.push(&span.chunk_id);
        }
        for cid in candidates {
            let matched = match doc {
                Some(doc) => doc
                    .chunk(cid)
                    .is_some_and(|chunk| prompt::contains_on_word_boundaries(&chunk.text, raw_quote)),
                None => index.chunk_contains_sentence_substring(cid, raw_quote),
            };
            if matched {
                out.push((cid.to_string(), raw_quote.to_string()));
                return;
            }
        }
    }

    if !q.sentence_ids.is_empty() {
        let resolved = index.resolve_ids(&q.sentence_ids, doc);
        if !resolved.is_empty() {
            out.extend(resolved);
            return;
        }
    }

    if let Some(cid) = q.chunk_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        out.push((cid.to_string(), raw_quote.to_string()));
    } else if !raw_quote.is_empty() {
        out.push((String::new(), raw_quote.to_string()));
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct LocalCriterionReply {
    criterion_id: String,
    verdict: String,
    #[serde(default)]
    matched_option: Option<String>,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    quotes: Vec<LocalQuote>,
}

#[derive(Clone, Debug, Deserialize)]
struct LocalRecommendationReply {
    decision: String,
    #[serde(default)]
    primary_criterion_id: Option<String>,
    #[serde(default)]
    rationale: String,
}

#[derive(Clone, Debug, Deserialize)]
struct LocalScreeningReply {
    #[serde(default)]
    criteria: Vec<LocalCriterionReply>,
    #[serde(default)]
    recommendation: Option<LocalRecommendationReply>,
}

#[derive(Clone, Debug, Deserialize)]
struct LocalRepairReply {
    #[serde(default)]
    criteria: Vec<LocalCriterionReply>,
}

#[derive(Clone, Debug, Deserialize)]
struct LocalChatReply {
    answer: String,
    #[serde(default)]
    citations: Vec<LocalQuote>,
}

fn is_nullish_sentinel(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "" | "null" | "none" | "n/a" | "na"
    )
}

/// Resolve a criterion identifier returned by a local model back to the canonical `Criterion`.
/// Accepts short IDs (`C1`, `C2`, ..., case-insensitive, optionally bracketed), exact or
/// case-insensitive real UUIDs, case-insensitive titles, or 1-based numeric indices (`"1"`).
fn resolve_criterion<'a>(
    raw: &str,
    criteria: &'a [locus_core::Criterion],
) -> Option<&'a locus_core::Criterion> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['[', '#'])
        .trim_end_matches(']')
        .trim();
    if is_nullish_sentinel(trimmed) {
        return None;
    }

    // 1. Exact real ID match (takes precedence if a caller uses literal IDs like "c2").
    if let Some(crit) = criteria.iter().find(|c| c.id == trimmed) {
        return Some(crit);
    }

    // 2. Short ID (`C1`, `c1`, ...).
    if let Some(rest) = trimmed.strip_prefix(['C', 'c'])
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
        && let Ok(num) = rest.parse::<usize>()
        && let Some(idx) = num.checked_sub(1)
        && let Some(crit) = criteria.get(idx)
    {
        return Some(crit);
    }

    // 3. Case-insensitive ID match.
    if let Some(crit) = criteria.iter().find(|c| c.id.eq_ignore_ascii_case(trimmed)) {
        return Some(crit);
    }

    // 3. Case-insensitive title match.
    if let Some(crit) = criteria
        .iter()
        .find(|c| c.title.trim().eq_ignore_ascii_case(trimmed))
    {
        return Some(crit);
    }

    // 4. Bare 1-based index (`"1"`, `"2"`, ...).
    if trimmed.bytes().all(|b| b.is_ascii_digit())
        && let Ok(num) = trimmed.parse::<usize>()
        && let Some(idx) = num.checked_sub(1)
        && let Some(crit) = criteria.get(idx)
    {
        return Some(crit);
    }

    None
}

fn canonical_option_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim_end().to_string()
}

/// Normalize a candidate `matched_option` against a `one_of` criterion's allowed options.
/// Tries exact trimmed case-insensitive match, punctuation-normalized exact match, unambiguous
/// prefix match, and unambiguous substring match.
fn normalize_matched_option(
    criterion: &locus_core::Criterion,
    raw: Option<&str>,
) -> Option<String> {
    if criterion.kind != locus_core::CriterionKind::OneOf {
        return None;
    }
    let candidate = raw?.trim();
    if is_nullish_sentinel(candidate) {
        return None;
    }
    if let Some(exact) = criterion.match_option(candidate) {
        return Some(exact.to_string());
    }

    let cand_key = canonical_option_key(candidate);
    if cand_key.is_empty() {
        return None;
    }
    let keyed: Vec<(&str, String)> = criterion
        .options
        .iter()
        .map(|opt| (opt.as_str(), canonical_option_key(opt)))
        .collect();

    // Normalized exact match (handles e.g. "self injury" vs "Self-injury").
    let norm_exact: Vec<&str> = keyed
        .iter()
        .filter(|(_, k)| !k.is_empty() && k == &cand_key)
        .map(|(opt, _)| *opt)
        .collect();
    if norm_exact.len() == 1 {
        return Some(norm_exact[0].to_string());
    }

    // Unambiguous prefix match.
    let prefix: Vec<&str> = keyed
        .iter()
        .filter(|(_, k)| {
            !k.is_empty()
                && ((cand_key.len() >= 4 && k.starts_with(&cand_key))
                    || (k.len() >= 4 && cand_key.starts_with(k.as_str())))
        })
        .map(|(opt, _)| *opt)
        .collect();
    if prefix.len() == 1 {
        return Some(prefix[0].to_string());
    }

    // Unambiguous substring match (either option contains candidate or candidate contains option).
    let substr: Vec<&str> = keyed
        .iter()
        .filter(|(_, k)| {
            !k.is_empty()
                && ((cand_key.len() >= 4 && k.contains(&cand_key))
                    || (k.len() >= 4 && cand_key.contains(k.as_str())))
        })
        .map(|(opt, _)| *opt)
        .collect();
    if substr.len() == 1 {
        return Some(substr[0].to_string());
    }

    None
}

fn criterion_record_args(
    item: &LocalCriterionReply,
    criteria: &[locus_core::Criterion],
    index: &prompt::SentenceIndex,
    doc: &locus_pdf::ExtractedDocument,
) -> Value {
    let resolved_crit = resolve_criterion(&item.criterion_id, criteria);
    let target_id = resolved_crit
        .map(|c| c.id.clone())
        .unwrap_or_else(|| item.criterion_id.trim().to_string());
    let verdict = item.verdict.trim().to_ascii_lowercase();
    let matched_option = match resolved_crit {
        Some(c) if c.kind == locus_core::CriterionKind::OneOf && verdict == "met" => {
            normalize_matched_option(c, item.matched_option.as_deref())
                .or_else(|| item.matched_option.clone())
        }
        Some(_) => None,
        None => item.matched_option.clone(),
    };
    let citations: Vec<Value> = resolve_local_quotes(&item.quotes, index, doc)
        .into_iter()
        .map(|(chunk_id, quote)| json!({ "chunk_id": chunk_id, "quote": quote }))
        .collect();
    json!({
        "criterion_id": target_id,
        "verdict": verdict,
        "matched_option": matched_option,
        "citations": citations,
        "note": item.rationale
    })
}

fn short_id_for_criterion(criteria: &[locus_core::Criterion], criterion_id: &str) -> String {
    criteria
        .iter()
        .position(|c| c.id == criterion_id)
        .map(prompt::criterion_short_id)
        .unwrap_or_else(|| criterion_id.to_string())
}

fn emit_local_step_start(events: Option<&EventSink>, label: &str) {
    emit(
        events,
        StreamEvent::ToolStart {
            name: label.to_string(),
            summary: label.to_string(),
        },
    );
}

fn emit_local_step_end(events: Option<&EventSink>, label: &str, ok: bool) {
    emit(
        events,
        StreamEvent::ToolEnd {
            name: label.to_string(),
            ok,
        },
    );
}

/// Watches streamed screening JSON deltas and emits concise step-by-step progress events
/// (`"Reading paper"` -> `"Checking <Criterion Title>"` -> `"Preparing recommendation"`).
struct ScreeningStreamTracker<'a> {
    criteria: &'a [locus_core::Criterion],
    events: Option<&'a EventSink>,
    buf: String,
    active_step: Option<String>,
    emitted_criteria: HashSet<String>,
    saw_recommendation: bool,
    // Minimal JSON scanner state so string contents inside quotes/rationales never trigger steps.
    cursor: usize,
    in_string: bool,
    escaped: bool,
    string_start: Option<usize>,
    after_colon: bool,
    brace_depth: usize,
    bracket_depth: usize,
    criteria_array_bracket_depth: Option<usize>,
    pending_root_key: Option<String>,
    expecting_root_value: bool,
    pending_criterion_id_value: bool,
    expecting_criterion_id_string: bool,
    criterion_id_object_depth: Option<usize>,
}

impl<'a> ScreeningStreamTracker<'a> {
    fn new(criteria: &'a [locus_core::Criterion], events: Option<&'a EventSink>) -> Self {
        let initial = "Reading paper";
        emit_local_step_start(events, initial);
        Self {
            criteria,
            events,
            buf: String::new(),
            active_step: Some(initial.to_string()),
            emitted_criteria: HashSet::new(),
            saw_recommendation: false,
            cursor: 0,
            in_string: false,
            escaped: false,
            string_start: None,
            after_colon: false,
            brace_depth: 0,
            bracket_depth: 0,
            criteria_array_bracket_depth: None,
            pending_root_key: None,
            expecting_root_value: false,
            pending_criterion_id_value: false,
            expecting_criterion_id_string: false,
            criterion_id_object_depth: None,
        }
    }

    fn transition(&mut self, next_label: String) {
        if self.active_step.as_deref() == Some(next_label.as_str()) {
            return;
        }
        if let Some(prev) = self.active_step.take() {
            emit_local_step_end(self.events, &prev, true);
        }
        emit_local_step_start(self.events, &next_label);
        self.active_step = Some(next_label);
    }

    fn push(&mut self, delta: &str) {
        self.buf.push_str(delta);
        while self.cursor < self.buf.len() {
            let ch = self.buf[self.cursor..].chars().next().unwrap();
            let next_cursor = self.cursor + ch.len_utf8();

            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if ch == '\\' {
                    self.escaped = true;
                } else if ch == '"' {
                    self.in_string = false;
                    if let Some(start) = self.string_start.take() {
                        let raw_json_str = &self.buf[start - 1..next_cursor];
                        let decoded = serde_json::from_str::<String>(raw_json_str)
                            .unwrap_or_else(|_| self.buf[start..self.cursor].to_string());
                        self.handle_string_token(&decoded);
                    }
                }
                self.cursor = next_cursor;
                continue;
            }

            match ch {
                '"' => {
                    self.in_string = true;
                    self.string_start = Some(next_cursor);
                }
                '{' => {
                    self.after_colon = false;
                    self.brace_depth += 1;
                    if self.expecting_root_value
                        && self.brace_depth == 2
                        && self.pending_root_key.as_deref() == Some("recommendation")
                    {
                        self.pending_root_key = None;
                        self.expecting_root_value = false;
                        if !self.saw_recommendation {
                            self.saw_recommendation = true;
                            self.transition("Preparing recommendation".to_string());
                        }
                    } else if self.expecting_root_value && self.brace_depth == 2 {
                        self.pending_root_key = None;
                        self.expecting_root_value = false;
                    }
                }
                '}' => {
                    self.after_colon = false;
                    if self.brace_depth > 0 {
                        if self.criterion_id_object_depth == Some(self.brace_depth) {
                            self.criterion_id_object_depth = None;
                            self.pending_criterion_id_value = false;
                            self.expecting_criterion_id_string = false;
                        }
                        self.brace_depth -= 1;
                    }
                }
                '[' => {
                    self.after_colon = false;
                    self.bracket_depth += 1;
                    if self.expecting_root_value
                        && self.brace_depth == 1
                        && self.pending_root_key.as_deref() == Some("criteria")
                    {
                        self.criteria_array_bracket_depth = Some(self.bracket_depth);
                        self.pending_root_key = None;
                        self.expecting_root_value = false;
                    } else if self.expecting_root_value && self.brace_depth == 1 {
                        self.pending_root_key = None;
                        self.expecting_root_value = false;
                    }
                }
                ']' => {
                    self.after_colon = false;
                    if self.criteria_array_bracket_depth == Some(self.bracket_depth) {
                        self.criteria_array_bracket_depth = None;
                    }
                    self.bracket_depth = self.bracket_depth.saturating_sub(1);
                }
                ':' => {
                    self.after_colon = true;
                    if self.brace_depth == 1 && self.pending_root_key.is_some() {
                        self.expecting_root_value = true;
                    } else if self.pending_criterion_id_value {
                        self.pending_criterion_id_value = false;
                        self.expecting_criterion_id_string = true;
                    }
                }
                ',' => {
                    self.after_colon = false;
                    if self.brace_depth == 1 && self.expecting_root_value {
                        self.pending_root_key = None;
                        self.expecting_root_value = false;
                    }
                    if self.expecting_criterion_id_string {
                        self.expecting_criterion_id_string = false;
                        self.criterion_id_object_depth = None;
                    }
                }
                ws if ws.is_whitespace() => {}
                _ => {
                    if self.expecting_criterion_id_string {
                        self.expecting_criterion_id_string = false;
                        self.criterion_id_object_depth = None;
                    }
                }
            }

            self.cursor = next_cursor;
        }
    }

    fn handle_string_token(&mut self, value: &str) {
        let is_value = self.after_colon;
        if self.brace_depth == 1 && !self.expecting_root_value && !is_value {
            if value == "criteria" || value == "recommendation" {
                self.pending_root_key = Some(value.to_string());
            } else {
                self.pending_root_key = None;
            }
            return;
        }
        if self.brace_depth == 1 && self.expecting_root_value {
            self.pending_root_key = None;
            self.expecting_root_value = false;
            self.after_colon = false;
            return;
        }
        if self.expecting_criterion_id_string
            && self.criterion_id_object_depth == Some(self.brace_depth)
        {
            self.expecting_criterion_id_string = false;
            self.criterion_id_object_depth = None;
            self.after_colon = false;
            if let Some(crit) = resolve_criterion(value, self.criteria)
                && self.emitted_criteria.insert(crit.id.clone())
            {
                self.transition(format!("Checking {}", crit.title));
            }
            return;
        }
        if !is_value
            && let Some(arr_depth) = self.criteria_array_bracket_depth
            && self.bracket_depth == arr_depth
            && self.brace_depth == 2
            && value == "criterion_id"
        {
            self.pending_criterion_id_value = true;
            self.criterion_id_object_depth = Some(self.brace_depth);
        }
    }

    fn finish(&mut self, ok: bool) {
        if let Some(prev) = self.active_step.take() {
            emit_local_step_end(self.events, &prev, ok);
        }
    }
}

struct RepairTarget {
    criterion_id: String,
    short_id: String,
    original: Option<LocalCriterionReply>,
    reason: String,
}

fn fallback_note_for_failed_repair(
    criterion: &locus_core::Criterion,
    candidate: &LocalCriterionReply,
    error_code: &str,
) -> String {
    let base = candidate.rationale.trim();
    let suffix = match error_code {
        "missing_matched_option" => format!(
            "Recorded as unclear because no matching option was provided for {}.",
            criterion.title
        ),
        "invalid_matched_option" => {
            let raw_opt = candidate.matched_option.as_deref().unwrap_or("").trim();
            format!(
                "Recorded as unclear because option '{raw_opt}' is not one of the allowed options for {}.",
                criterion.title
            )
        }
        "invalid_verdict" => format!(
            "Recorded as unclear because verdict '{}' was invalid.",
            candidate.verdict.trim()
        ),
        other => format!("Recorded as unclear after local validation failed ({other})."),
    };
    if base.is_empty() {
        suffix
    } else {
        format!("{base} {suffix}")
    }
}

/// Execute structured JSON-only screening against a resolved local model, replaying every
/// criterion through `ScreeningToolSession` with short local IDs (`C1`, `C2`, ...), one repair
/// turn for any rejected or omitted criterion, and live progress events.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_local_screening(
    resolved: &ResolvedLocalModel,
    doc: &locus_pdf::ExtractedDocument,
    criteria: &[locus_core::Criterion],
    image_pages: &[u32],
    images_png: &[Vec<u8>],
    session: &ScreeningToolSession,
    events: Option<&EventSink>,
    timeout: Duration,
) -> Result<LocalTurnOutput, AiError> {
    let (user_prompt, sentence_index) = prompt::local_screening_prompt(doc, criteria, image_pages);
    let schema = prompt::local_screening_schema(criteria);

    let mut tracker = ScreeningStreamTracker::new(criteria, events);
    let first_res = call_local_json_streaming(
        resolved,
        prompt::LOCAL_SCREEN_SYSTEM,
        &user_prompt,
        "locus_screening",
        &schema,
        LocalChatExtras {
            images_png,
            ..Default::default()
        },
        timeout,
        Some(&mut |delta| tracker.push(delta)),
    )
    .await;
    tracker.finish(first_res.is_ok());
    let first = first_res?;

    let mut total_usage = first.usage;
    let reply: LocalScreeningReply = parse_local_json(&first.text)?;

    let mut recorded_ids: HashSet<String> = HashSet::new();
    let mut repair_map: HashMap<String, RepairTarget> = HashMap::new();

    for item in reply.criteria {
        let Some(crit) = resolve_criterion(&item.criterion_id, criteria) else {
            warn!(
                target: "locus_ai::local",
                raw_id = %item.criterion_id,
                "local screening returned unknown criterion_id; omitted-criterion pass will repair"
            );
            continue;
        };
        if recorded_ids.contains(&crit.id) {
            continue;
        }
        let outcome = session
            .dispatch(
                "record_criterion",
                criterion_record_args(&item, criteria, &sentence_index, doc),
            )
            .map_err(AiError::Protocol)?;
        if outcome.ok {
            recorded_ids.insert(crit.id.clone());
            repair_map.remove(&crit.id);
        } else {
            let short_id = short_id_for_criterion(criteria, &crit.id);
            repair_map.insert(
                crit.id.clone(),
                RepairTarget {
                    criterion_id: crit.id.clone(),
                    short_id,
                    original: Some(item),
                    reason: outcome.text,
                },
            );
        }
    }

    // Collect any criteria omitted entirely from the initial response in protocol order.
    let mut repair_targets: Vec<RepairTarget> = Vec::new();
    for (idx, crit) in criteria.iter().enumerate() {
        if recorded_ids.contains(&crit.id) {
            continue;
        }
        if let Some(target) = repair_map.remove(&crit.id) {
            repair_targets.push(target);
        } else {
            repair_targets.push(RepairTarget {
                criterion_id: crit.id.clone(),
                short_id: prompt::criterion_short_id(idx),
                original: None,
                reason: "This criterion was omitted from your previous response; please assess it now.".into(),
            });
        }
    }

    if !repair_targets.is_empty() {
        let failures: Vec<prompt::LocalRepairFailure> = repair_targets
            .iter()
            .map(|t| {
                let previous_detail = match &t.original {
                    Some(item) => {
                        let quotes_json =
                            serde_json::to_string(&item.quotes).unwrap_or_else(|_| "[]".into());
                        let opt = item.matched_option.as_deref().unwrap_or("null");
                        format!(
                            "verdict={:?}, matched_option={opt}, quotes={quotes_json}",
                            item.verdict
                        )
                    }
                    None => "(omitted)".into(),
                };
                prompt::LocalRepairFailure {
                    short_id: t.short_id.clone(),
                    reason: t.reason.clone(),
                    previous_detail,
                }
            })
            .collect();
        let repair_prompt = prompt::local_repair_prompt(doc, criteria, &failures);
        let repair_schema = prompt::local_repair_schema(criteria);

        let repair_step = if repair_targets.len() == 1 {
            "Repairing 1 criterion".to_string()
        } else {
            format!("Repairing {} criteria", repair_targets.len())
        };
        emit_local_step_start(events, &repair_step);
        let repair_res = call_local_json(
            resolved,
            prompt::LOCAL_SCREEN_SYSTEM,
            &repair_prompt,
            "locus_screening_repair",
            &repair_schema,
            LocalChatExtras::default(),
            timeout,
        )
        .await;
        let repaired_items = match repair_res {
            Ok(out) => {
                add_usage(&mut total_usage, out.usage);
                match parse_local_json::<LocalRepairReply>(&out.text) {
                    Ok(parsed) => {
                        emit_local_step_end(events, &repair_step, true);
                        parsed.criteria
                    }
                    Err(err) => {
                        warn!(
                            target: "locus_ai::local",
                            error = %err,
                            "local screening repair returned invalid JSON"
                        );
                        emit_local_step_end(events, &repair_step, false);
                        Vec::new()
                    }
                }
            }
            Err(err) => {
                warn!(
                    target: "locus_ai::local",
                    error = %err,
                    "local screening repair call failed"
                );
                emit_local_step_end(events, &repair_step, false);
                Vec::new()
            }
        };

        for target in repair_targets {
            let Some(crit) = criteria.iter().find(|c| c.id == target.criterion_id) else {
                continue;
            };
            let candidate = repaired_items
                .iter()
                .find(|r| {
                    resolve_criterion(&r.criterion_id, criteria)
                        .is_some_and(|c| c.id == target.criterion_id)
                })
                .cloned()
                .or(target.original);

            let Some(candidate) = candidate else {
                let outcome = session
                    .dispatch(
                        "record_criterion",
                        json!({
                            "criterion_id": crit.id,
                            "verdict": "unclear",
                            "matched_option": null,
                            "citations": [],
                            "note": "Not assessed by the local model."
                        }),
                    )
                    .map_err(AiError::Protocol)?;
                if outcome.ok {
                    recorded_ids.insert(crit.id.clone());
                }
                continue;
            };

            let args = criterion_record_args(&candidate, criteria, &sentence_index, doc);
            let mut outcome = session
                .dispatch("record_criterion", args.clone())
                .map_err(AiError::Protocol)?;
            // `ScreeningToolSession` allows MAX_VERIFICATION_RETRIES (2) rejections before
            // recording an unverified assessment with the rejected quote preserved on call 3.
            let mut attempts = 0;
            while !outcome.ok
                && outcome.structured.get("retry_count").is_some()
                && attempts < crate::tools::MAX_VERIFICATION_RETRIES
            {
                attempts += 1;
                outcome = session
                    .dispatch("record_criterion", args.clone())
                    .map_err(AiError::Protocol)?;
            }

            if outcome.ok {
                recorded_ids.insert(crit.id.clone());
            } else {
                let error_code = outcome
                    .structured
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("validation_error");
                warn!(
                    target: "locus_ai::local",
                    criterion_id = %crit.id,
                    error_code = %error_code,
                    detail = %outcome.text,
                    "local screening criterion still invalid after repair; falling back to unclear"
                );
                let fallback_note = fallback_note_for_failed_repair(crit, &candidate, error_code);
                let fb_outcome = session
                    .dispatch(
                        "record_criterion",
                        json!({
                            "criterion_id": crit.id,
                            "verdict": "unclear",
                            "matched_option": null,
                            "citations": [],
                            "note": fallback_note
                        }),
                    )
                    .map_err(AiError::Protocol)?;
                if fb_outcome.ok {
                    recorded_ids.insert(crit.id.clone());
                }
            }
        }
    }

    match reply.recommendation {
        Some(rec) => {
            let decision = rec.decision.trim().to_ascii_lowercase();
            let primary_id = match rec.primary_criterion_id.as_deref() {
                Some(raw) if !is_nullish_sentinel(raw) => {
                    match resolve_criterion(raw, criteria) {
                        Some(c) => Some(c.id.clone()),
                        None => {
                            warn!(
                                target: "locus_ai::local",
                                raw_primary = %raw,
                                "local screening primary_criterion_id did not match any criterion; treating as null"
                            );
                            None
                        }
                    }
                }
                _ => None,
            };
            let outcome = session
                .dispatch(
                    "recommend_decision",
                    json!({
                        "decision": decision,
                        "reason": rec.rationale,
                        "criterion_id": primary_id
                    }),
                )
                .map_err(AiError::Protocol)?;
            if !outcome.ok {
                warn!(
                    target: "locus_ai::local",
                    error = %outcome.text,
                    "local recommend_decision rejected"
                );
                return Err(AiError::Protocol(format!(
                    "Could not record local recommendation: {}",
                    outcome.text
                )));
            }
        }
        None => {
            warn!(
                target: "locus_ai::local",
                "local screening response omitted recommendation; synthesizing conservative unsure fallback"
            );
            let outcome = session
                .dispatch(
                    "recommend_decision",
                    json!({
                        "decision": "unsure",
                        "reason": "The local model did not include an overall recommendation. Review the recorded criteria.",
                        "criterion_id": null
                    }),
                )
                .map_err(AiError::Protocol)?;
            if !outcome.ok {
                warn!(
                    target: "locus_ai::local",
                    error = %outcome.text,
                    "synthesized recommend_decision rejected"
                );
                return Err(AiError::Protocol(format!(
                    "Could not record local recommendation: {}",
                    outcome.text
                )));
            }
        }
    }

    Ok(LocalTurnOutput {
        text: first.text,
        usage: total_usage,
    })
}

/// Rewrite 1-based bracket markers (`[1]`, `[2]`, ...) in a local chat answer to the verified
/// Locus citation IDs returned by `cite`. Markers whose quotes failed verification are removed.
pub(crate) fn rewrite_chat_citations(answer: &str, mapped: &[Vec<String>]) -> String {
    let mut out = String::with_capacity(answer.len());
    let chars: Vec<char> = answer.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && j < chars.len() && chars[j] == ']' {
                let digits: String = chars[i + 1..j].iter().collect();
                if let Ok(idx) = digits.parse::<usize>()
                    && idx >= 1
                    && idx <= mapped.len()
                {
                    let ids = &mapped[idx - 1];
                    if ids.is_empty() {
                        if out.ends_with(' ') {
                            out.pop();
                        }
                    } else {
                        out.push('[');
                        out.push_str(&ids.join(", "));
                        out.push(']');
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub(crate) async fn run_local_chat(
    resolved: &ResolvedLocalModel,
    context: &str,
    history: &[ChatMessage],
    message: &str,
    session: &ScreeningToolSession,
    events: Option<&EventSink>,
    timeout: Duration,
) -> Result<LocalTurnOutput, AiError> {
    let sentence_index = prompt::SentenceIndex::from_context(context);
    let schema = prompt::local_chat_schema();
    let out = call_local_json(
        resolved,
        prompt::LOCAL_CHAT_SYSTEM,
        context,
        "locus_chat",
        &schema,
        LocalChatExtras {
            history,
            message: Some(message),
            images_png: &[],
        },
        timeout,
    )
    .await?;

    let reply: LocalChatReply = parse_local_json(&out.text)?;
    let mut mapped: Vec<Vec<String>> = Vec::with_capacity(reply.citations.len());
    for cit in &reply.citations {
        let mut pairs = Vec::new();
        resolve_one_local_quote(cit, &sentence_index, None, &mut pairs);
        let mut ids = Vec::new();
        for (chunk_id, quote) in pairs {
            let outcome = session
                .dispatch("cite", json!({ "chunk_id": chunk_id, "quote": quote }))
                .map_err(AiError::Protocol)?;
            if outcome.ok
                && let Some(id) = outcome.structured.get("citation_id").and_then(Value::as_str)
            {
                ids.push(id.to_string());
            }
        }
        mapped.push(ids);
    }

    let rewritten = rewrite_chat_citations(&reply.answer, &mapped);
    emit(
        events,
        StreamEvent::TextDelta {
            text: rewritten.clone(),
        },
    );
    Ok(LocalTurnOutput {
        text: rewritten,
        usage: out.usage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use locus_core::{Criterion, CriterionKind, CriterionVerdict, Decision};
    use locus_pdf::{ExtractedDocument, NormRect, OcrWord, PageText};
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    fn sample_doc() -> Arc<ExtractedDocument> {
        let page = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Randomized".into(),
                rect: NormRect { x: 0.1, y: 0.1, w: 0.1, h: 0.02 },
            },
            OcrWord {
                text: "trial".into(),
                rect: NormRect { x: 0.21, y: 0.1, w: 0.06, h: 0.02 },
            },
            OcrWord {
                text: "enrolled".into(),
                rect: NormRect { x: 0.28, y: 0.1, w: 0.08, h: 0.02 },
            },
            OcrWord {
                text: "120".into(),
                rect: NormRect { x: 0.37, y: 0.1, w: 0.05, h: 0.02 },
            },
            OcrWord {
                text: "children.".into(),
                rect: NormRect { x: 0.43, y: 0.1, w: 0.09, h: 0.02 },
            },
        ]);
        Arc::new(ExtractedDocument::from_pages(vec![page]))
    }

    fn sample_criteria() -> Vec<Criterion> {
        vec![Criterion {
            id: "c1".into(),
            project_id: "p1".into(),
            position: 0,
            title: "RCT".into(),
            description: "Randomized controlled trial".into(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        }]
    }

    #[test]
    fn loopback_url_validation_allows_loopback_and_rejects_escape() {
        assert_eq!(
            validate_loopback_url("http://localhost:11434").unwrap(),
            "http://127.0.0.1:11434"
        );
        assert_eq!(
            validate_loopback_url("http://127.0.0.1:1234/v1/").unwrap(),
            "http://127.0.0.1:1234/v1"
        );
        assert_eq!(
            validate_loopback_url("http://127.0.0.5:8080").unwrap(),
            "http://127.0.0.5:8080"
        );
        assert_eq!(
            validate_loopback_url("http://[::1]:8000").unwrap(),
            "http://[::1]:8000"
        );

        for rejected in [
            "",
            "https://localhost:11434",
            "http://192.168.1.5:11434",
            "http://10.0.0.2:8080",
            "http://example.com:11434",
            "http://user:pass@127.0.0.1:11434",
            "http://user@localhost:11434",
            "http://127.0.0.1:11434?redirect=https://evil.test",
        ] {
            assert!(
                validate_loopback_url(rejected).is_err(),
                "expected rejection for {rejected}"
            );
        }
    }

    #[tokio::test]
    async fn ollama_discovery_filters_remote_and_cloud_models_and_extracts_metadata() {
        let app = Router::new()
            .route(
                "/api/tags",
                get(|| async {
                    axum::Json(json!({
                        "models": [
                            { "name": "llama3.2:latest" },
                            { "name": "llava:7b" },
                            { "name": "qwen3:cloud" },
                            { "name": "hosted-a:latest", "remote_host": "https://ollama.com" },
                            { "name": "hosted-b:latest", "remote_model": "gpt-oss:120b" }
                        ]
                    }))
                }),
            )
            .route(
                "/api/show",
                post(|axum::Json(body): axum::Json<Value>| async move {
                    match body["model"].as_str().unwrap_or("") {
                        "llama3.2:latest" => axum::Json(json!({
                            "capabilities": ["completion"],
                            "model_info": { "llama.context_length": 32768 }
                        })),
                        "llava:7b" => axum::Json(json!({
                            "capabilities": ["completion", "vision"],
                            "parameters": "num_ctx 16384\ntemperature 0.2"
                        })),
                        _ => axum::Json(json!({})),
                    }
                }),
            );
        let base = serve(app).await;

        let LocalServerState::Ready { models } =
            probe_ollama_at(&base, Duration::from_secs(3)).await
        else {
            panic!("expected ready ollama");
        };
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "llama3.2:latest");
        assert_eq!(models[0].context_tokens, Some(32_768));
        assert!(!models[0].supports_vision);
        assert_eq!(models[1].id, "llava:7b");
        assert_eq!(models[1].context_tokens, Some(16_384));
        assert!(models[1].supports_vision);

        let err = resolve_and_verify_local_model(
            &LocalEndpointConfig::Ollama,
            Some("hosted-a:latest"),
            Some(&base),
            Duration::from_secs(3),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, AiError::LocalServerUnavailable(_)), "{err:?}");

        let cloud_err = resolve_and_verify_local_model(
            &LocalEndpointConfig::Ollama,
            Some("qwen3:cloud"),
            Some(&base),
            Duration::from_secs(3),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(cloud_err, AiError::LocalServerUnavailable(_)),
            "{cloud_err:?}"
        );
    }

    #[tokio::test]
    async fn ollama_screening_replays_repair_turn_and_records_unverified_with_quote() {
        let doc = sample_doc();
        let chunk_id = doc.chunks[0].id.clone();
        let criteria = sample_criteria();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        let chunk_for_srv = chunk_id.clone();

        let app = Router::new().route(
            "/api/chat",
            post(move |axum::Json(body): axum::Json<Value>| {
                let calls = Arc::clone(&calls_ref);
                let chunk_for_srv = chunk_for_srv.clone();
                async move {
                    let n = calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(body["stream"], false);
                    assert!(body["format"].is_object());
                    assert!(body["options"]["num_ctx"].as_u64().unwrap() >= 2048);

                    let content = if n == 0 {
                        json!({
                            "criteria": [{
                                "criterion_id": "c1",
                                "verdict": "met",
                                "matched_option": null,
                                "rationale": "Trial enrolled children",
                                "quotes": [{ "chunk_id": chunk_for_srv, "quote": "nonexistent paraphrase" }]
                            }],
                            "recommendation": {
                                "decision": "include",
                                "primary_criterion_id": null,
                                "rationale": "Meets RCT criterion"
                            }
                        })
                    } else {
                        json!({
                            "criteria": [{
                                "criterion_id": "c1",
                                "verdict": "met",
                                "matched_option": null,
                                "rationale": "Trial enrolled children",
                                "quotes": [{ "chunk_id": chunk_for_srv, "quote": "still wrong quote" }]
                            }]
                        })
                    };
                    axum::Json(json!({
                        "message": { "content": content.to_string() },
                        "prompt_eval_count": 120,
                        "eval_count": 40
                    }))
                }
            }),
        );
        let base = serve(app).await;

        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "llama3.2:latest".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone());
        let out = run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 2, "initial + 1 repair turn");
        assert_eq!(out.usage.input_tokens, 240);
        assert_eq!(out.usage.output_tokens, 80);

        let assessments = session.recorded_assessments();
        assert_eq!(assessments.len(), 1);
        assert_eq!(assessments[0].verdict, CriterionVerdict::Met);
        assert!(assessments[0].unverified);
        assert_eq!(assessments[0].citations[0].quote, "still wrong quote");
        assert!(!assessments[0].citations[0].verified);

        let rec = session.recommendation().unwrap();
        assert_eq!(rec.decision, Decision::Include);
    }

    #[tokio::test]
    async fn lm_studio_retries_without_response_format_on_http_400_and_enforces_loaded_ctx() {
        let doc = sample_doc();
        let chunk_id = doc.chunks[0].id.clone();
        let criteria = sample_criteria();
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_ref = Arc::clone(&attempts);
        let chunk_for_srv = chunk_id.clone();

        let app = Router::new()
            .route(
                "/api/v0/models",
                get(|| async {
                    axum::Json(json!({
                        "data": [
                            { "id": "qwen-local", "type": "llm", "loaded_context_length": 4096, "max_context_length": 32768 }
                        ]
                    }))
                }),
            )
            .route(
                "/v1/chat/completions",
                post(move |axum::Json(body): axum::Json<Value>| {
                    let attempts = Arc::clone(&attempts_ref);
                    let chunk_for_srv = chunk_for_srv.clone();
                    async move {
                        let n = attempts.fetch_add(1, Ordering::SeqCst);
                        if n == 0 {
                            assert!(body.get("response_format").is_some());
                            return (
                                StatusCode::BAD_REQUEST,
                                axum::Json(json!({ "error": "response_format unsupported" })),
                            );
                        }
                        assert!(body.get("response_format").is_none());
                        let sys = body["messages"][0]["content"].as_str().unwrap();
                        assert!(sys.contains("JSON Schema"));
                        let reply = json!({
                            "criteria": [{
                                "criterion_id": "c1",
                                "verdict": "met",
                                "matched_option": null,
                                "rationale": "RCT confirmed",
                                "quotes": [{ "chunk_id": chunk_for_srv, "quote": "Randomized trial" }]
                            }],
                            "recommendation": {
                                "decision": "include",
                                "primary_criterion_id": null,
                                "rationale": "Matches"
                            }
                        });
                        (
                            StatusCode::OK,
                            axum::Json(json!({
                                "choices": [{ "message": { "content": reply.to_string() } }],
                                "usage": { "prompt_tokens": 90, "completion_tokens": 30 }
                            })),
                        )
                    }
                }),
            );
        let base = serve(app).await;

        let LocalServerState::Ready { models } =
            probe_lm_studio_at(&base, Duration::from_secs(3)).await
        else {
            panic!("expected ready lm studio");
        };
        assert_eq!(models[0].context_tokens, Some(4096));

        let resolved = ResolvedLocalModel {
            kind: EndpointKind::LmStudio,
            base_url: base,
            model: "qwen-local".into(),
            context_tokens: 4096,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone());
        let out = run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert_eq!(out.usage.input_tokens, 90);
        assert_eq!(session.recorded_assessments()[0].verified, true);

        // Paper exceeding loaded_context_length returns PaperTooLong without truncating.
        let tiny_resolved = ResolvedLocalModel {
            context_tokens: 512,
            ..resolved
        };
        let err = run_local_screening(
            &tiny_resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await;
        assert!(matches!(err, Err(AiError::PaperTooLong { .. })));
    }

    #[tokio::test]
    async fn local_chat_verifies_citations_and_rewrites_markers() {
        let doc = sample_doc();
        let chunk_id = doc.chunks[0].id.clone();
        let chunk_for_srv = chunk_id.clone();
        let app = Router::new().route(
            "/api/chat",
            post(move || {
                let chunk_for_srv = chunk_for_srv.clone();
                async move {
                    let reply = json!({
                        "answer": "It enrolled 120 children [1] with no placebo [2].",
                        "citations": [
                            { "chunk_id": chunk_for_srv, "quote": "enrolled 120 children" },
                            { "chunk_id": chunk_for_srv, "quote": "absent phrase" }
                        ]
                    });
                    axum::Json(json!({
                        "message": { "content": reply.to_string() },
                        "prompt_eval_count": 50,
                        "eval_count": 20
                    }))
                }
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "llama3.2:latest".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new_chat(Arc::clone(&doc), sample_criteria());
        let out = run_local_chat(
            &resolved,
            "context",
            &[],
            "How many?",
            &session,
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert_eq!(out.text, "It enrolled 120 children [cit_1] with no placebo.");
        assert_eq!(session.citations().len(), 1);
        assert_eq!(session.citations()[0].id, "cit_1");
    }

    #[tokio::test]
    async fn builtin_sends_bearer_auth_max_tokens_4096_and_maps_exceed_context_size_error() {
        let doc = sample_doc();
        let criteria = sample_criteria();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);

        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = Arc::clone(&calls_ref);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(
                        headers.get("authorization").and_then(|v| v.to_str().ok()),
                        Some("Bearer test-secret-key")
                    );
                    assert_eq!(body["max_tokens"], 4096);
                    (
                        StatusCode::BAD_REQUEST,
                        axum::Json(json!({
                            "error": {
                                "type": "exceed_context_size_error",
                                "message": "request exceeds context size",
                                "n_prompt_tokens": 18676,
                                "n_ctx": 16384
                            }
                        })),
                    )
                }
            }),
        );
        let base = serve(app).await;

        let resolved = ResolvedLocalModel {
            kind: EndpointKind::BuiltIn,
            base_url: base,
            model: "qwen3.5-4b".into(),
            context_tokens: 16_384,
            supports_vision: false,
            api_key: Some(RedactedKey::new("test-secret-key".into())),
            is_builtin: true,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone());
        let err = run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await;

        assert!(
            matches!(err, Err(AiError::PaperTooLong { ref model }) if model == "Qwen3.5 4B"),
            "expected PaperTooLong for Qwen3.5 4B, got {err:?}"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "exceed_context_size_error must NOT retry with schema in prompt"
        );
    }

    #[tokio::test]
    async fn builtin_reserves_4096_output_tokens_in_context_check() {
        let doc = sample_doc();
        let criteria = sample_criteria();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|| async { (StatusCode::OK, axum::Json(json!({}))) }),
        );
        let base = serve(app).await;

        // With 4096 reserved, a context window of 4096 cannot fit even a tiny prompt.
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::BuiltIn,
            base_url: base,
            model: "qwen3.5-4b".into(),
            context_tokens: 4_096,
            supports_vision: false,
            api_key: Some(RedactedKey::new("k".into())),
            is_builtin: true,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone());
        let err = run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await;
        assert!(matches!(err, Err(AiError::PaperTooLong { .. })));
    }

    #[tokio::test]
    async fn builtin_resolve_is_metadata_only_and_never_starts_engine() {
        let res = resolve_and_verify_local_model(
            &LocalEndpointConfig::BuiltIn,
            Some("nonexistent-model-id"),
            None,
            Duration::from_secs(2),
        )
        .await;
        assert!(matches!(res, Err(AiError::LocalServerUnavailable(_))));
    }

    fn multi_sentence_doc() -> Arc<ExtractedDocument> {
        let words = [
            "Background", "details", "appear", "here.",
            "Patients", "aged", "18\u{2013}64", "years", "were", "randomized", "to", "treatment.",
            "Follow-up", "lasted", "twelve", "months.",
        ];
        let ocr: Vec<OcrWord> = words
            .iter()
            .enumerate()
            .map(|(i, w)| OcrWord {
                text: (*w).into(),
                rect: NormRect {
                    x: 0.05 + (i % 6) as f32 * 0.14,
                    y: 0.1 + (i / 6) as f32 * 0.05,
                    w: 0.12,
                    h: 0.025,
                },
            })
            .collect();
        Arc::new(ExtractedDocument::from_pages(vec![PageText::from_ocr_words(ocr)]))
    }

    #[test]
    fn resolve_local_quotes_prefers_exact_substring_then_sentence_ids_then_legacy_fallback() {
        let doc = multi_sentence_doc();
        let chunk_id = doc.chunks[0].id.clone();
        let (_, index) = prompt::local_paper_block(&doc);
        assert_eq!(index.spans().len(), 3);

        let quotes = vec![
            // 1. Exact substring >= 12 chars wins over sentence span for tightest highlight.
            LocalQuote {
                sentence_ids: vec![2],
                chunk_id: None,
                quote: "aged 18\u{2013}64 years".into(),
            },
            // 2. Paraphrased quote falls back to exact verbatim sentence [S2].
            LocalQuote {
                sentence_ids: vec![2],
                chunk_id: None,
                quote: "aged 18 to 64 years".into(),
            },
            // 3. Invalid/empty sentence_ids with chunk_id passes through legacy quote.
            LocalQuote {
                sentence_ids: vec![999],
                chunk_id: Some(chunk_id.clone()),
                quote: "unverified legacy quote".into(),
            },
        ];

        let resolved = resolve_local_quotes(&quotes, &index, &doc);
        assert_eq!(
            resolved,
            vec![
                (chunk_id.clone(), "aged 18\u{2013}64 years".into()),
                (
                    chunk_id.clone(),
                    "Patients aged 18\u{2013}64 years were randomized to treatment.".into(),
                ),
                (chunk_id, "unverified legacy quote".into()),
            ]
        );
    }

    #[tokio::test]
    async fn local_screening_resolves_paraphrased_quote_via_sentence_ids_in_one_turn() {
        let doc = multi_sentence_doc();
        let criteria = sample_criteria();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);

        let app = Router::new().route(
            "/api/chat",
            post(move |axum::Json(body): axum::Json<Value>| {
                let calls = Arc::clone(&calls_ref);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let user_msg = body["messages"][1]["content"].as_str().unwrap();
                    assert!(user_msg.contains("[S2] Patients aged 18\u{2013}64 years"));

                    let content = json!({
                        "criteria": [{
                            "criterion_id": "c1",
                            "verdict": "met",
                            "matched_option": null,
                            "rationale": "Adults randomized to treatment",
                            "quotes": [{
                                "sentence_ids": [2],
                                "quote": "Adults 18 to 64 years received randomized therapy"
                            }]
                        }],
                        "recommendation": {
                            "decision": "include",
                            "primary_criterion_id": null,
                            "rationale": "Meets RCT criterion"
                        }
                    });
                    axum::Json(json!({
                        "message": { "content": content.to_string() },
                        "prompt_eval_count": 100,
                        "eval_count": 35
                    }))
                }
            }),
        );
        let base = serve(app).await;

        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "qwen3.5:9b".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone());
        let _ = run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "sentence_ids must resolve paraphrase with zero repair turns"
        );
        let assessments = session.recorded_assessments();
        assert_eq!(assessments.len(), 1);
        assert!(assessments[0].verified);
        assert!(!assessments[0].unverified);
        assert_eq!(assessments[0].citations.len(), 1);
        assert!(assessments[0].citations[0].verified);
        assert!(!assessments[0].citations[0].rects.is_empty());
        assert_eq!(
            assessments[0].citations[0].quote,
            "Patients aged 18\u{2013}64 years were randomized to treatment."
        );
    }

    #[tokio::test]
    async fn local_chat_resolves_paraphrased_quote_and_non_contiguous_sentence_ids() {
        let doc = multi_sentence_doc();
        let criteria = sample_criteria();
        let context = prompt::local_chat_context(&doc, &criteria, &[], None, None);

        let app = Router::new().route(
            "/api/chat",
            post(move || async move {
                let reply = json!({
                    "answer": "Adults 18 to 64 were randomized [1] and followed for a year [2].",
                    "citations": [
                        { "sentence_ids": [2], "quote": "Adults 18 to 64 years received therapy" },
                        { "sentence_ids": [1, 3], "quote": "paraphrased multi span" }
                    ]
                });
                axum::Json(json!({
                    "message": { "content": reply.to_string() },
                    "prompt_eval_count": 60,
                    "eval_count": 25
                }))
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "qwen3.5:9b".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new_chat(Arc::clone(&doc), criteria);
        let out = run_local_chat(
            &resolved,
            &context,
            &[],
            "Who was enrolled?",
            &session,
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert_eq!(
            out.text,
            "Adults 18 to 64 were randomized [cit_1] and followed for a year [cit_2, cit_3]."
        );
        let citations = session.citations();
        assert_eq!(citations.len(), 3);
        assert!(citations.iter().all(|c| c.verified && !c.rects.is_empty()));
        assert_eq!(
            citations[0].quote,
            "Patients aged 18\u{2013}64 years were randomized to treatment."
        );
        assert_eq!(citations[1].quote, "Background details appear here.");
        assert_eq!(citations[2].quote, "Follow-up lasted twelve months.");
    }

    fn synthetic_criteria() -> Vec<Criterion> {
        vec![
            Criterion {
                id: "11111111-1111-4111-8111-111111111111".into(),
                project_id: "proj-test".into(),
                position: 0,
                title: "Randomized trial".into(),
                description: "Must be an RCT.".into(),
                kind: CriterionKind::Inclusion,
                options: vec![],
                approved: true,
            },
            Criterion {
                id: "22222222-2222-4222-8222-222222222222".into(),
                project_id: "proj-test".into(),
                position: 1,
                title: "Target condition".into(),
                description: "Sleep onset insomnia includes chronic difficulty falling asleep."
                    .into(),
                kind: CriterionKind::OneOf,
                options: vec![
                    "Seasonal allergic rhinitis".into(),
                    "Chronic tension headache".into(),
                    "Pediatric asthma".into(),
                    "Atopic dermatitis".into(),
                    "Mild iron deficiency".into(),
                    "Adolescent anxiety".into(),
                    "Functional dyspepsia".into(),
                    "Essential hypertension".into(),
                    "Sleep onset insomnia".into(),
                    "Stress-related migraine".into(),
                ],
                approved: true,
            },
            Criterion {
                id: "33333333-3333-4333-8333-333333333333".into(),
                project_id: "proj-test".into(),
                position: 2,
                title: "Outpatient clinic setting".into(),
                description: "Ambulatory clinic care.".into(),
                kind: CriterionKind::Inclusion,
                options: vec![],
                approved: true,
            },
        ]
    }

    #[test]
    fn resolve_criterion_accepts_short_id_uuid_title_and_index_and_rejects_sentinels() {
        let criteria = synthetic_criteria();
        assert_eq!(resolve_criterion("C1", &criteria).unwrap().id, criteria[0].id);
        assert_eq!(resolve_criterion(" c2 ", &criteria).unwrap().id, criteria[1].id);
        assert_eq!(resolve_criterion("[C3]", &criteria).unwrap().id, criteria[2].id);
        assert_eq!(
            resolve_criterion("22222222-2222-4222-8222-222222222222", &criteria)
                .unwrap()
                .id,
            criteria[1].id
        );
        assert_eq!(
            resolve_criterion("TARGET CONDITION", &criteria).unwrap().id,
            criteria[1].id
        );
        assert_eq!(resolve_criterion("3", &criteria).unwrap().id, criteria[2].id);
        for sentinel in ["", "null", "NONE", "n/a", "C99", "not-a-criterion"] {
            assert!(
                resolve_criterion(sentinel, &criteria).is_none(),
                "expected None for {sentinel:?}"
            );
        }
    }

    #[test]
    fn normalize_matched_option_handles_exact_case_punctuation_prefix_and_substring() {
        let criteria = synthetic_criteria();
        let target = &criteria[1];
        assert_eq!(
            normalize_matched_option(target, Some("Sleep onset insomnia")).as_deref(),
            Some("Sleep onset insomnia")
        );
        assert_eq!(
            normalize_matched_option(target, Some("  sleep onset insomnia ")).as_deref(),
            Some("Sleep onset insomnia")
        );
        assert_eq!(
            normalize_matched_option(target, Some("stress related migraine")).as_deref(),
            Some("Stress-related migraine")
        );
        assert_eq!(
            normalize_matched_option(target, Some("Seasonal")).as_deref(),
            Some("Seasonal allergic rhinitis")
        );
        assert_eq!(
            normalize_matched_option(target, Some("Sleep onset insomnia (chronic difficulty)"))
                .as_deref(),
            Some("Sleep onset insomnia")
        );
        assert_eq!(normalize_matched_option(target, Some("null")), None);
        assert_eq!(normalize_matched_option(target, Some("Diabetes")), None);
        assert_eq!(normalize_matched_option(&criteria[0], Some("Pediatric asthma")), None);
    }

    #[tokio::test]
    async fn local_screening_uses_short_ids_normalizes_one_of_ignores_bad_primary_and_emits_events() {
        let doc = multi_sentence_doc();
        let criteria = synthetic_criteria();

        let app = Router::new().route(
            "/api/chat",
            post(move |axum::Json(body): axum::Json<Value>| async move {
                let user_msg = body["messages"][1]["content"].as_str().unwrap();
                assert!(user_msg.contains("id: C1 "));
                assert!(user_msg.contains("id: C2 "));
                assert!(user_msg.contains("id: C3 "));
                assert!(!user_msg.contains("11111111-1111-4111-8111-111111111111"));

                let item_schema = &body["format"]["properties"]["criteria"]["items"];
                assert_eq!(
                    item_schema["properties"]["criterion_id"]["enum"],
                    json!(["C1", "C2", "C3"])
                );
                let req = item_schema["required"].as_array().unwrap();
                assert!(req.iter().any(|v| v == "matched_option"));

                let rec_req = body["format"]["properties"]["recommendation"]["required"]
                    .as_array()
                    .unwrap();
                assert!(rec_req.iter().any(|v| v == "primary_criterion_id"));

                let reply = json!({
                    "criteria": [
                        {
                            "criterion_id": "C1",
                            "verdict": "met",
                            "matched_option": null,
                            "rationale": "Randomized trial",
                            "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                        },
                        {
                            "criterion_id": "C2",
                            "verdict": "met",
                            "matched_option": "sleep onset insomnia (chronic difficulty)",
                            "rationale": "Matches sleep onset insomnia",
                            "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                        },
                        {
                            "criterion_id": "Outpatient clinic setting",
                            "verdict": "unclear",
                            "matched_option": null,
                            "rationale": "Clinic setting not named",
                            "quotes": []
                        }
                    ],
                    "recommendation": {
                        "decision": " INCLUDE ",
                        "primary_criterion_id": "none",
                        "rationale": "All required criteria passed"
                    }
                });
                axum::Json(json!({
                    "message": { "content": reply.to_string() },
                    "prompt_eval_count": 100,
                    "eval_count": 50
                }))
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "medgemma-2-e4b".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone())
            .with_events(Some(tx.clone()));
        run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            Some(&tx),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        drop(tx);

        let assessments = session.recorded_assessments();
        assert_eq!(assessments.len(), 3);
        assert_eq!(assessments[0].criterion_id, criteria[0].id);
        assert_eq!(assessments[1].criterion_id, criteria[1].id);
        assert_eq!(assessments[1].matched_option.as_deref(), Some("Sleep onset insomnia"));
        assert_eq!(assessments[2].criterion_id, criteria[2].id);

        let rec = session.recommendation().expect("recommendation must succeed");
        assert_eq!(rec.decision, Decision::Include);
        assert_eq!(rec.criterion_id, None);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolStart { name, summary } if name == "Reading paper" && summary == "Reading paper")));
        assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolEnd { name, ok: true } if name == "Reading paper")));
        assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolStart { name, .. } if name == "record_criterion")));
        assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolStart { name, .. } if name == "recommend_decision")));
    }

    #[tokio::test]
    async fn local_screening_repairs_missing_matched_option_and_omitted_criterion() {
        let doc = multi_sentence_doc();
        let criteria = synthetic_criteria();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);

        let app = Router::new().route(
            "/api/chat",
            post(move |axum::Json(body): axum::Json<Value>| {
                let calls = Arc::clone(&calls_ref);
                async move {
                    let n = calls.fetch_add(1, Ordering::SeqCst);
                    let content = if n == 0 {
                        // Omits matched_option on C2 (one_of) AND omits C3 completely.
                        json!({
                            "criteria": [
                                {
                                    "criterion_id": "C1",
                                    "verdict": "met",
                                    "matched_option": null,
                                    "rationale": "RCT",
                                    "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                                },
                                {
                                    "criterion_id": "C2",
                                    "verdict": "met",
                                    "rationale": "Chronic difficulty falling asleep",
                                    "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                                }
                            ],
                            "recommendation": {
                                "decision": "exclude",
                                "primary_criterion_id": "C3",
                                "rationale": "Outpatient setting unclear"
                            }
                        })
                    } else {
                        let prompt = body["messages"][1]["content"].as_str().unwrap();
                        assert!(prompt.contains("criterion_id: C2 (one_of) Target condition"));
                        assert!(prompt.contains("Must be one of: Seasonal allergic rhinitis"));
                        assert!(prompt.contains("criterion_id: C3 (inclusion) Outpatient clinic setting"));
                        json!({
                            "criteria": [
                                {
                                    "criterion_id": "C2",
                                    "verdict": "met",
                                    "matched_option": "Sleep onset insomnia",
                                    "rationale": "Chronic difficulty falling asleep",
                                    "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                                },
                                {
                                    "criterion_id": "C3",
                                    "verdict": "unclear",
                                    "matched_option": null,
                                    "rationale": "Not specified",
                                    "quotes": []
                                }
                            ]
                        })
                    };
                    axum::Json(json!({
                        "message": { "content": content.to_string() },
                        "prompt_eval_count": 80,
                        "eval_count": 40
                    }))
                }
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "medgemma-2-e4b".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone())
            .with_events(Some(tx.clone()));
        run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            Some(&tx),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        drop(tx);

        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let assessments = session.recorded_assessments();
        assert_eq!(assessments.len(), 3);
        assert_eq!(assessments[1].verdict, CriterionVerdict::Met);
        assert_eq!(assessments[1].matched_option.as_deref(), Some("Sleep onset insomnia"));
        assert_eq!(assessments[2].verdict, CriterionVerdict::Unclear);

        let rec = session.recommendation().expect("recommendation must succeed");
        assert_eq!(rec.decision, Decision::Exclude);
        assert_eq!(rec.criterion_id.as_deref(), Some(criteria[2].id.as_str()));

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolStart { name, summary } if name == "Repairing 2 criteria" && summary == "Repairing 2 criteria")));
        assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolEnd { name, ok: true } if name == "Repairing 2 criteria")));
    }

    #[tokio::test]
    async fn local_screening_falls_back_to_unclear_when_one_of_and_omitted_fail_after_repair() {
        let doc = multi_sentence_doc();
        let criteria = synthetic_criteria();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);

        let app = Router::new().route(
            "/api/chat",
            post(move || {
                let calls = Arc::clone(&calls_ref);
                async move {
                    let n = calls.fetch_add(1, Ordering::SeqCst);
                    let content = if n == 0 {
                        json!({
                            "criteria": [
                                {
                                    "criterion_id": "C1",
                                    "verdict": "met",
                                    "matched_option": null,
                                    "rationale": "RCT",
                                    "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                                },
                                {
                                    "criterion_id": "C2",
                                    "verdict": "met",
                                    "matched_option": "Broken option",
                                    "rationale": "Guessed option",
                                    "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                                }
                            ],
                            "recommendation": {
                                "decision": "unsure",
                                "primary_criterion_id": "nonexistent-typo-id",
                                "rationale": "Needs human review"
                            }
                        })
                    } else {
                        // Repair STILL returns invalid option for C2 and omits C3.
                        json!({
                            "criteria": [
                                {
                                    "criterion_id": "C2",
                                    "verdict": "met",
                                    "matched_option": "Still invalid",
                                    "rationale": "Still wrong",
                                    "quotes": []
                                }
                            ]
                        })
                    };
                    axum::Json(json!({
                        "message": { "content": content.to_string() },
                        "prompt_eval_count": 70,
                        "eval_count": 30
                    }))
                }
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "medgemma-2-e4b".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone());
        run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        let assessments = session.recorded_assessments();
        assert_eq!(assessments.len(), 3);
        assert_eq!(assessments[0].verdict, CriterionVerdict::Met);
        assert_eq!(assessments[1].verdict, CriterionVerdict::Unclear);
        assert_eq!(assessments[1].matched_option, None);
        assert!(assessments[1].note.contains("Still invalid"));
        assert_eq!(assessments[2].verdict, CriterionVerdict::Unclear);
        assert_eq!(assessments[2].note, "Not assessed by the local model.");

        let rec = session.recommendation().expect("recommendation must succeed");
        assert_eq!(rec.decision, Decision::Unsure);
        assert_eq!(rec.criterion_id, None);
    }

    #[tokio::test]
    async fn local_screening_synthesizes_unsure_when_recommendation_omitted() {
        let doc = multi_sentence_doc();
        let criteria = sample_criteria();
        let app = Router::new().route(
            "/api/chat",
            post(|| async {
                let content = json!({
                    "criteria": [{
                        "criterion_id": "C1",
                        "verdict": "met",
                        "matched_option": null,
                        "rationale": "RCT confirmed",
                        "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                    }]
                });
                axum::Json(json!({
                    "message": { "content": content.to_string() },
                    "prompt_eval_count": 50,
                    "eval_count": 20
                }))
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Ollama,
            base_url: base,
            model: "medgemma-2-e4b".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria);
        run_local_screening(
            &resolved,
            &doc,
            &sample_criteria(),
            &[],
            &[],
            &session,
            None,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        let rec = session.recommendation().expect("synthesized recommendation");
        assert_eq!(rec.decision, Decision::Unsure);
        assert_eq!(rec.criterion_id, None);
    }

    #[test]
    fn screening_stream_tracker_emits_steps_across_arbitrary_chunks_and_ignores_decoy_strings() {
        let criteria = synthetic_criteria();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut tracker = ScreeningStreamTracker::new(&criteria, Some(&tx));

        let payload = serde_json::json!({
            "criteria": [
                {
                    "criterion_id": "C1",
                    "verdict": "met",
                    "matched_option": null,
                    "rationale": "Quotes mention \"criterion_id\": \"C3\" and \"recommendation\": {} and literal criterion_id",
                    "quotes": [{ "sentence_ids": [1], "quote": "criterion_id C2" }]
                },
                {
                    "verdict": "met",
                    "criterion_id": "C2",
                    "matched_option": "Sleep onset insomnia",
                    "rationale": "Chronic difficulty",
                    "quotes": []
                },
                {
                    "criterion_id": "C3",
                    "verdict": "unclear",
                    "matched_option": null,
                    "rationale": "Not stated",
                    "quotes": []
                }
            ],
            "recommendation": {
                "decision": "include",
                "primary_criterion_id": null,
                "rationale": "Looks good"
            }
        })
        .to_string();

        // Feed in tiny 3-byte chunks (respecting UTF-8 boundaries).
        let chars: Vec<char> = payload.chars().collect();
        for chunk in chars.chunks(3) {
            let s: String = chunk.iter().collect();
            tracker.push(&s);
        }
        tracker.finish(true);
        drop(tx);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(match ev {
                StreamEvent::ToolStart { name, summary } => {
                    assert_eq!(name, summary);
                    format!("START:{name}")
                }
                StreamEvent::ToolEnd { name, ok } => format!("END:{name}:{ok}"),
                other => panic!("unexpected event: {other:?}"),
            });
        }
        assert_eq!(
            events,
            vec![
                "START:Reading paper",
                "END:Reading paper:true",
                "START:Checking Randomized trial",
                "END:Checking Randomized trial:true",
                "START:Checking Target condition",
                "END:Checking Target condition:true",
                "START:Checking Outpatient clinic setting",
                "END:Checking Outpatient clinic setting:true",
                "START:Preparing recommendation",
                "END:Preparing recommendation:true",
            ]
        );
    }

    #[test]
    fn screening_stream_tracker_closes_open_step_on_error() {
        let criteria = synthetic_criteria();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut tracker = ScreeningStreamTracker::new(&criteria, Some(&tx));
        tracker.push(r#"{"criteria":[{"criterion_id":"C1","verdict":"m"#);
        tracker.finish(false);
        drop(tx);

        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(match ev {
                StreamEvent::ToolStart { name, .. } => format!("START:{name}"),
                StreamEvent::ToolEnd { name, ok } => format!("END:{name}:{ok}"),
                other => panic!("unexpected event: {other:?}"),
            });
        }
        assert_eq!(
            events,
            vec![
                "START:Reading paper",
                "END:Reading paper:true",
                "START:Checking Randomized trial",
                "END:Checking Randomized trial:false",
            ]
        );
    }

    #[test]
    fn sse_accumulator_handles_split_utf8_usage_done_and_plain_json_fallback() {
        // 1. SSE stream with multi-byte UTF-8 em-dash split across TCP chunks.
        let line1 = b"data: {\"choices\":[{\"delta\":{\"content\":\"age 18\xe2\x80\x9364\"}}]}\r\n\r\n";
        let line2 = b"data: {\"choices\":[{\"delta\":{\"content\":\" ok\"}}]}\n";
        let line3 = b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":111,\"completion_tokens\":22}}\n";
        let done = b"data: [DONE]";
        let mut full = Vec::new();
        full.extend_from_slice(line1);
        full.extend_from_slice(line2);
        full.extend_from_slice(line3);
        full.extend_from_slice(done);

        let mut deltas = Vec::new();
        let mut acc = OpenAiSseAccumulator::default();
        for piece in full.chunks(7) {
            acc.feed(piece, &mut |d| deltas.push(d.to_string()));
        }
        let out = acc
            .finish(&mut |d| deltas.push(d.to_string()))
            .expect("SSE parse should succeed");
        assert_eq!(out.text, "age 18\u{2013}64 ok");
        assert_eq!(deltas, vec!["age 18\u{2013}64", " ok"]);
        assert_eq!(out.usage.input_tokens, 111);
        assert_eq!(out.usage.output_tokens, 22);

        // 2. Plain JSON fallback when server ignores `"stream": true`.
        let plain = serde_json::json!({
            "choices": [{ "message": { "content": "{\"ok\":true}" } }],
            "usage": { "prompt_tokens": 33, "completion_tokens": 11 }
        })
        .to_string();
        let mut fallback_deltas = Vec::new();
        let mut acc2 = OpenAiSseAccumulator::default();
        acc2.feed(plain.as_bytes(), &mut |d| fallback_deltas.push(d.to_string()));
        let out2 = acc2
            .finish(&mut |d| fallback_deltas.push(d.to_string()))
            .expect("plain JSON fallback should succeed");
        assert_eq!(out2.text, "{\"ok\":true}");
        assert_eq!(fallback_deltas, vec!["{\"ok\":true}"]);
        assert_eq!(out2.usage.input_tokens, 33);
        assert_eq!(out2.usage.output_tokens, 11);
    }

    #[test]
    fn sse_accumulator_propagates_streamed_error_message() {
        let stream = b"data: {\"error\":{\"message\":\"context length exceeded\"}}\n\ndata: [DONE]\n";
        let mut deltas = Vec::new();
        let mut acc = OpenAiSseAccumulator::default();
        acc.feed(stream, &mut |d| deltas.push(d.to_string()));
        let err = acc
            .finish(&mut |d| deltas.push(d.to_string()))
            .expect_err("streamed SSE error must fail");
        assert!(
            err.to_string().contains("context length exceeded"),
            "unexpected error: {err}"
        );
        assert!(deltas.is_empty());
    }

    #[tokio::test]
    async fn openai_streaming_screening_emits_live_criterion_steps_and_captures_usage() {
        let doc = multi_sentence_doc();
        let criteria = synthetic_criteria();
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_ref = Arc::clone(&attempts);

        let app = Router::new().route(
            "/v1/chat/completions",
            post(move |axum::Json(body): axum::Json<Value>| {
                let attempts = Arc::clone(&attempts_ref);
                async move {
                    let n = attempts.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(body["stream"], true);
                    assert_eq!(body["stream_options"]["include_usage"], true);
                    if n == 0 {
                        // Exercise HTTP 400 response_format fallback while streaming.
                        return (
                            StatusCode::BAD_REQUEST,
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            json!({ "error": "response_format unsupported" }).to_string(),
                        );
                    }
                    let reply = json!({
                        "criteria": [
                            {
                                "criterion_id": "C1",
                                "verdict": "met",
                                "matched_option": null,
                                "rationale": "Randomized",
                                "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                            },
                            {
                                "criterion_id": "C2",
                                "verdict": "met",
                                "matched_option": "Sleep onset insomnia",
                                "rationale": "Chronic difficulty",
                                "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                            },
                            {
                                "criterion_id": "C3",
                                "verdict": "unclear",
                                "matched_option": null,
                                "rationale": "Not stated",
                                "quotes": []
                            }
                        ],
                        "recommendation": {
                            "decision": "include",
                            "primary_criterion_id": null,
                            "rationale": "Included"
                        }
                    })
                    .to_string();

                    let mut sse = String::new();
                    for chunk in reply.as_bytes().chunks(24) {
                        let piece = std::str::from_utf8(chunk).unwrap();
                        sse.push_str(&format!(
                            "data: {}\n\n",
                            json!({ "choices": [{ "delta": { "content": piece } }] })
                        ));
                    }
                    sse.push_str(&format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        json!({ "choices": [], "usage": { "prompt_tokens": 250, "completion_tokens": 75 } })
                    ));
                    (
                        StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                        sse,
                    )
                }
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::BuiltIn,
            base_url: base,
            model: "medgemma-2-e4b".into(),
            context_tokens: 16_384,
            supports_vision: false,
            api_key: Some(RedactedKey::new("k".into())),
            is_builtin: true,
            builtin_engine: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone())
            .with_events(Some(tx.clone()));
        let out = run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            Some(&tx),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        drop(tx);

        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert_eq!(out.usage.input_tokens, 250);
        assert_eq!(out.usage.output_tokens, 75);
        assert_eq!(session.recommendation().unwrap().decision, Decision::Include);

        let mut step_events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            match ev {
                StreamEvent::ToolStart { name, .. } if name != "record_criterion" && name != "recommend_decision" => {
                    step_events.push(format!("START:{name}"));
                }
                StreamEvent::ToolEnd { name, ok } if name != "record_criterion" && name != "recommend_decision" => {
                    step_events.push(format!("END:{name}:{ok}"));
                }
                _ => {}
            }
        }
        assert_eq!(
            step_events,
            vec![
                "START:Reading paper",
                "END:Reading paper:true",
                "START:Checking Randomized trial",
                "END:Checking Randomized trial:true",
                "START:Checking Target condition",
                "END:Checking Target condition:true",
                "START:Checking Outpatient clinic setting",
                "END:Checking Outpatient clinic setting:true",
                "START:Preparing recommendation",
                "END:Preparing recommendation:true",
            ]
        );
    }

    #[tokio::test]
    async fn openai_streaming_falls_back_transparently_when_server_returns_plain_json() {
        let doc = multi_sentence_doc();
        let criteria = sample_criteria();
        let app = Router::new().route(
            "/v1/chat/completions",
            post(|axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(body["stream"], true);
                let reply = json!({
                    "criteria": [{
                        "criterion_id": "C1",
                        "verdict": "met",
                        "matched_option": null,
                        "rationale": "RCT",
                        "quotes": [{ "sentence_ids": [2], "quote": "randomized to treatment" }]
                    }],
                    "recommendation": {
                        "decision": "include",
                        "primary_criterion_id": null,
                        "rationale": "Ok"
                    }
                });
                axum::Json(json!({
                    "choices": [{ "message": { "content": reply.to_string() } }],
                    "usage": { "prompt_tokens": 44, "completion_tokens": 22 }
                }))
            }),
        );
        let base = serve(app).await;
        let resolved = ResolvedLocalModel {
            kind: EndpointKind::Custom,
            base_url: base,
            model: "custom-model".into(),
            context_tokens: 8_192,
            supports_vision: false,
            api_key: None,
            is_builtin: false,
            builtin_engine: None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let session = ScreeningToolSession::new(Arc::clone(&doc), criteria.clone())
            .with_events(Some(tx.clone()));
        let out = run_local_screening(
            &resolved,
            &doc,
            &criteria,
            &[],
            &[],
            &session,
            Some(&tx),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        drop(tx);

        assert_eq!(out.usage.input_tokens, 44);
        assert_eq!(out.usage.output_tokens, 22);
        assert_eq!(session.recorded_assessments().len(), 1);
        assert_eq!(session.recommendation().unwrap().decision, Decision::Include);

        let mut saw_start = false;
        let mut saw_end = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, StreamEvent::ToolStart { ref name, .. } if name == "Checking RCT") {
                saw_start = true;
            }
            if matches!(ev, StreamEvent::ToolEnd { ref name, ok: true } if name == "Preparing recommendation") {
                saw_end = true;
            }
        }
        assert!(saw_start && saw_end);
    }
}
