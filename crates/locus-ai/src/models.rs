//! Asks each provider which models it offers right now, so Locus needs no hardcoded list.
//!
//! Listing models sends no prompt. Claude, Codex and Antigravity answer from their own
//! CLI (Claude and Codex through the same lockdown as a real turn); OpenRouter's catalog
//! is public.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tracing::debug;

use crate::antigravity::{DEFAULT_ANTIGRAVITY_MODEL, split_effort};
use crate::auth::{ApiKeyStore, OpenRouterKeyStore};
use crate::binary_lookup::{find_antigravity_binary, find_claude_binary, find_codex_binary};
use crate::codex::CodexProbe;
use crate::{AiError, ProviderKind, REASONING_EFFORTS};

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(6);
const OPENROUTER_MODELS_URL: &str = "https://openrouter.ai/api/v1/models";
const CLAUDE_REQUEST_ID: &str = "locus-models";
/// Stops a server that keeps handing out cursors.
const MAX_CODEX_PAGES: usize = 20;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPrice {
    pub input_microusd_per_mtok: u64,
    pub output_microusd_per_mtok: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// What to pass as the run's model. Pinned to a version where the provider says which.
    pub id: String,
    pub label: String,
    /// The [`REASONING_EFFORTS`] levels this model lists, lowest first. Empty if it lists none.
    pub efforts: Vec<String>,
    /// The provider's own default for this account.
    pub is_default: bool,
    /// Superseded by a newer model, so worth tucking away in a picker.
    pub older: bool,
    #[serde(default)]
    pub context_tokens: Option<u32>,
    #[serde(default)]
    pub price: Option<ModelPrice>,
    #[serde(default)]
    pub supports_vision: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModels {
    pub claude: Vec<ModelInfo>,
    pub codex: Vec<ModelInfo>,
    pub openrouter: Vec<ModelInfo>,
    /// Absent from catalogs cached by earlier builds.
    #[serde(default)]
    pub antigravity: Vec<ModelInfo>,
    #[serde(default)]
    pub local: Vec<ModelInfo>,
    #[serde(default)]
    pub anthropic_api: Vec<ModelInfo>,
    #[serde(default)]
    pub openai_api: Vec<ModelInfo>,
    #[serde(default)]
    pub gemini_api: Vec<ModelInfo>,
}

impl ProviderModels {
    pub fn get(&self, kind: ProviderKind) -> &[ModelInfo] {
        match kind {
            ProviderKind::Claude => &self.claude,
            ProviderKind::Codex => &self.codex,
            ProviderKind::OpenRouter => &self.openrouter,
            ProviderKind::Antigravity => &self.antigravity,
            ProviderKind::Local => &self.local,
            ProviderKind::AnthropicApi => &self.anthropic_api,
            ProviderKind::OpenAiApi => &self.openai_api,
            ProviderKind::GeminiApi => &self.gemini_api,
        }
    }

    pub fn get_mut(&mut self, kind: ProviderKind) -> &mut Vec<ModelInfo> {
        match kind {
            ProviderKind::Claude => &mut self.claude,
            ProviderKind::Codex => &mut self.codex,
            ProviderKind::OpenRouter => &mut self.openrouter,
            ProviderKind::Antigravity => &mut self.antigravity,
            ProviderKind::Local => &mut self.local,
            ProviderKind::AnthropicApi => &mut self.anthropic_api,
            ProviderKind::OpenAiApi => &mut self.openai_api,
            ProviderKind::GeminiApi => &mut self.gemini_api,
        }
    }
}

/// What to offer besides "Default" when discovery returns nothing.
///
/// Claude's CLI aliases always resolve to its current models, so they cannot go stale.
/// Codex and OpenRouter have no such aliases. Antigravity gets its current Gemini models.
/// Direct API providers use the curated catalog in [`crate::api_catalog`].
pub fn fallback_models(kind: ProviderKind) -> Vec<ModelInfo> {
    if kind.is_direct_api() {
        return crate::api_catalog::fallback_models(kind);
    }
    const UP_TO_HIGH: &[&str] = &["low", "medium", "high"];
    let all: &[&str] = &REASONING_EFFORTS;
    let models: &[(&str, &str, &[&str])] = match kind {
        ProviderKind::Claude => &[
            ("opus", "Opus", all),
            ("sonnet", "Sonnet", all),
            ("haiku", "Haiku", all),
        ],
        ProviderKind::Antigravity => &[
            (DEFAULT_ANTIGRAVITY_MODEL, "Gemini 4 Neon", all),
            ("gemini-4-carbon", "Gemini 4 Carbon", UP_TO_HIGH),
            ("gemini-4-hydrogen", "Gemini 4 Hydrogen", UP_TO_HIGH),
            ("gemini-helium", "Gemini Helium", UP_TO_HIGH),
        ],
        ProviderKind::Codex
        | ProviderKind::OpenRouter
        | ProviderKind::Local
        | ProviderKind::AnthropicApi
        | ProviderKind::OpenAiApi
        | ProviderKind::GeminiApi => &[],
    };
    models
        .iter()
        .map(|(id, label, efforts)| ModelInfo {
            id: (*id).into(),
            label: (*label).into(),
            efforts: efforts.iter().map(|e| (*e).to_string()).collect(),
            is_default: *id == DEFAULT_ANTIGRAVITY_MODEL,
            older: false,
            context_tokens: None,
            price: None,
            supports_vision: false,
        })
        .collect()
}

/// Run all provider discoveries at once. A provider that fails (or has no API key)
/// contributes an empty list so callers fall back to [`fallback_models`].
pub async fn discover_all_models() -> ProviderModels {
    let (claude, codex, openrouter, antigravity, anthropic_api, openai_api, gemini_api) = tokio::join!(
        discover_claude_models(),
        discover_codex_models(),
        discover_openrouter_models(),
        discover_antigravity_models(),
        discover_anthropic_api_models(),
        discover_openai_api_models(),
        discover_gemini_api_models(),
    );
    let or_empty = |provider: &str, result: Result<Vec<ModelInfo>, AiError>| {
        result.unwrap_or_else(|error| {
            debug!(target: "locus_ai::models", "{provider} model discovery failed: {error}");
            Vec::new()
        })
    };
    ProviderModels {
        claude: or_empty("claude", claude),
        codex: or_empty("codex", codex),
        openrouter: or_empty("openrouter", openrouter),
        antigravity: or_empty("antigravity", antigravity),
        local: Vec::new(),
        anthropic_api: or_empty("anthropic_api", anthropic_api),
        openai_api: or_empty("openai_api", openai_api),
        gemini_api: or_empty("gemini_api", gemini_api),
    }
}

async fn load_key_bounded(kind: ProviderKind) -> Option<String> {
    let store = ApiKeyStore::for_kind(kind)?;
    tokio::time::timeout(
        Duration::from_secs(1),
        tokio::task::spawn_blocking(move || store.load()),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .and_then(Result::ok)
    .flatten()
}

/// Live Anthropic API models intersected with the curated catalog. Returns an empty list
/// when no key is configured so callers fall back to [`fallback_models`].
pub async fn discover_anthropic_api_models() -> Result<Vec<ModelInfo>, AiError> {
    let Some(key) = load_key_bounded(ProviderKind::AnthropicApi).await else {
        return Ok(Vec::new());
    };
    let base = crate::anthropic_api::DEFAULT_ANTHROPIC_BASE_URL;
    let http = crate::api_loop::build_http_client(base)?;
    tokio::time::timeout(
        DISCOVERY_TIMEOUT,
        crate::anthropic_api::discover_models(&http, base, &key),
    )
    .await
    .map_err(|_| AiError::Http("Anthropic API model listing timed out".into()))?
}

/// Live OpenAI API models intersected with the curated catalog. Returns an empty list
/// when no key is configured so callers fall back to [`fallback_models`].
pub async fn discover_openai_api_models() -> Result<Vec<ModelInfo>, AiError> {
    let Some(key) = load_key_bounded(ProviderKind::OpenAiApi).await else {
        return Ok(Vec::new());
    };
    let base = crate::openai_api::DEFAULT_OPENAI_BASE_URL;
    let http = crate::api_loop::build_http_client(base)?;
    tokio::time::timeout(
        DISCOVERY_TIMEOUT,
        crate::openai_api::discover_models(&http, base, &key),
    )
    .await
    .map_err(|_| AiError::Http("OpenAI API model listing timed out".into()))?
}

/// Live Gemini API models intersected with the curated catalog. Returns an empty list
/// when no key is configured so callers fall back to [`fallback_models`].
pub async fn discover_gemini_api_models() -> Result<Vec<ModelInfo>, AiError> {
    let Some(key) = load_key_bounded(ProviderKind::GeminiApi).await else {
        return Ok(Vec::new());
    };
    let base = crate::gemini_api::DEFAULT_GEMINI_BASE_URL;
    let http = crate::api_loop::build_http_client(base)?;
    tokio::time::timeout(
        DISCOVERY_TIMEOUT,
        crate::gemini_api::discover_models(&http, base, &key),
    )
    .await
    .map_err(|_| AiError::Http("Gemini API model listing timed out".into()))?
}

/// Models the signed-in Antigravity account offers, from `agy models`.
pub async fn discover_antigravity_models() -> Result<Vec<ModelInfo>, AiError> {
    let bin =
        find_antigravity_binary().ok_or_else(|| AiError::MissingBinary("antigravity".into()))?;
    discover_antigravity_with_binary(&bin, DISCOVERY_TIMEOUT).await
}

async fn discover_antigravity_with_binary(
    bin: &Path,
    timeout: Duration,
) -> Result<Vec<ModelInfo>, AiError> {
    let listing = Command::new(bin)
        .arg("models")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(timeout, listing)
        .await
        .map_err(|_| AiError::Process("antigravity model listing timed out".into()))?
        .map_err(|e| AiError::Process(format!("failed to spawn {}: {e}", bin.display())))?;
    if !out.status.success() {
        return Err(AiError::Process(format!(
            "antigravity models failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(parse_antigravity_models(&String::from_utf8_lossy(
        &out.stdout,
    )))
}

/// Lines of `id<tab>label`. The CLI lists one ID per effort level (`gemini-4-neon-high`,
/// "Gemini Neon (High)"), so levels of one model are folded into a single entry. Lines that
/// do not start with a model ID are skipped.
fn parse_antigravity_models(listing: &str) -> Vec<ModelInfo> {
    let mut models: Vec<(ModelInfo, Vec<&str>)> = Vec::new();
    for line in listing.lines().map(str::trim) {
        let (raw, label) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let is_id = raw.contains('-')
            && raw
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-._".contains(c));
        if !is_id {
            continue;
        }
        let (id, effort) = split_effort(raw);
        let label = match (effort, label.trim().rsplit_once(" (")) {
            (Some(level), Some((name, tag)))
                if tag.trim_end_matches(')').eq_ignore_ascii_case(level) =>
            {
                name
            }
            _ => label.trim(),
        };
        let at = models
            .iter()
            .position(|(m, _)| m.id == id)
            .unwrap_or_else(|| {
                let model = ModelInfo {
                    id: id.into(),
                    label: if label.is_empty() { id } else { label }.into(),
                    efforts: Vec::new(),
                    is_default: id == DEFAULT_ANTIGRAVITY_MODEL,
                    older: false,
                    context_tokens: None,
                    price: None,
                    supports_vision: false,
                };
                models.push((model, Vec::new()));
                models.len() - 1
            });
        // A run asking for `max` gets the model's `xhigh`.
        models[at]
            .1
            .extend(effort.map(|e| if e == "xhigh" { "max" } else { e }));
    }
    models
        .into_iter()
        .map(|(model, efforts)| ModelInfo {
            efforts: locus_efforts(efforts.into_iter()),
            ..model
        })
        .collect()
}

/// Models the signed-in `claude` CLI offers, from its `initialize` control response.
pub async fn discover_claude_models() -> Result<Vec<ModelInfo>, AiError> {
    let bin = find_claude_binary().ok_or_else(|| AiError::MissingBinary("claude".into()))?;
    discover_claude_with_binary(&bin, DISCOVERY_TIMEOUT).await
}

async fn discover_claude_with_binary(
    bin: &Path,
    timeout: Duration,
) -> Result<Vec<ModelInfo>, AiError> {
    let sandbox_dir = tempfile::tempdir()
        .map_err(|e| AiError::Process(format!("failed to create isolated cwd: {e}")))?;

    let exchange = async {
        let mut child = Command::new(bin)
            .args([
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--tools",
                "",
                "--strict-mcp-config",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--no-session-persistence",
            ])
            .current_dir(sandbox_dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| AiError::Process(format!("failed to spawn {}: {e}", bin.display())))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| AiError::Protocol("missing claude stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AiError::Protocol("missing claude stdout".into()))?;

        let request = json!({
            "type": "control_request",
            "request_id": CLAUDE_REQUEST_ID,
            "request": { "subtype": "initialize" }
        });
        stdin
            .write_all(format!("{request}\n").as_bytes())
            .await
            .map_err(|e| AiError::Process(format!("write claude stdin: {e}")))?;

        let mut lines = BufReader::new(stdout).lines();
        let mut response = None;
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if val["type"] == "control_response"
                && val["response"]["request_id"] == CLAUDE_REQUEST_ID
            {
                response = Some(val);
                break;
            }
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
        response.ok_or_else(|| AiError::Process("claude exited without listing models".into()))
    };

    let response = tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| AiError::Process("claude model listing timed out".into()))??;
    parse_claude_models(&response)
}

/// Parse the `control_response` frame. The `default` row only says which model is the
/// default, so it becomes a flag on that model and not an entry of its own.
fn parse_claude_models(frame: &Value) -> Result<Vec<ModelInfo>, AiError> {
    let response = &frame["response"];
    if response["subtype"] == "error" {
        return Err(AiError::Protocol(format!(
            "claude initialize failed: {}",
            response["error"]
        )));
    }
    let rows = response["response"]["models"]
        .as_array()
        .ok_or_else(|| AiError::Protocol("claude sent no model list".into()))?;

    let resolved = |row: &Value| text(row, "resolvedModel").map(str::to_string);
    let is_default_row = |row: &Value| text(row, "value") == Some("default");
    let default_id = rows.iter().find(|r| is_default_row(r)).and_then(resolved);

    let mut models: Vec<ModelInfo> = Vec::new();
    for row in rows {
        let default_row = is_default_row(row);
        let Some(id) = resolved(row).or_else(|| {
            text(row, "value")
                .filter(|_| !default_row)
                .map(String::from)
        }) else {
            continue;
        };
        if default_row
            && rows
                .iter()
                .any(|r| !is_default_row(r) && resolved(r).as_ref() == Some(&id))
        {
            continue;
        }
        if models.iter().any(|m| m.id == id) {
            continue;
        }
        // A lone default row is titled "Default (recommended)"; its description names the model.
        let label = if default_row {
            text(row, "description").and_then(|d| d.split('·').next())
        } else {
            text(row, "displayName")
        };
        let efforts = if row["supportsEffort"].as_bool() == Some(false) {
            Vec::new()
        } else {
            locus_efforts(strings(&row["supportedEffortLevels"]))
        };
        models.push(ModelInfo {
            label: label.map_or_else(|| id.clone(), |l| l.trim().to_string()),
            efforts,
            is_default: default_id.as_ref() == Some(&id),
            older: row["overflow"].as_bool().unwrap_or(false),
            id,
            context_tokens: None,
            price: None,
            supports_vision: false,
        });
    }
    Ok(models)
}

/// Models the signed-in Codex account offers, from `codex app-server` `model/list`.
pub async fn discover_codex_models() -> Result<Vec<ModelInfo>, AiError> {
    let bin = find_codex_binary().ok_or_else(|| AiError::MissingBinary("codex".into()))?;
    discover_codex_with_binary(&bin, DISCOVERY_TIMEOUT).await
}

async fn discover_codex_with_binary(
    bin: &Path,
    timeout: Duration,
) -> Result<Vec<ModelInfo>, AiError> {
    let listing = async {
        let mut server = CodexProbe::start(bin).await?;
        let mut models = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_CODEX_PAGES {
            let params = match &cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => json!({}),
            };
            let reply = server.request("model/list", params).await?;
            if let Some(error) = reply.get("error") {
                return Err(AiError::Protocol(format!(
                    "codex model/list failed: {error}"
                )));
            }
            let (page, next) = parse_codex_page(&reply["result"])?;
            models.extend(page);
            if next.is_none() || next == cursor {
                break;
            }
            cursor = next;
        }
        server.shutdown().await;
        Ok(models)
    };

    tokio::time::timeout(timeout, listing)
        .await
        .map_err(|_| AiError::Process("codex model listing timed out".into()))?
}

/// One `model/list` page and the cursor for the next, leaving out hidden models.
fn parse_codex_page(result: &Value) -> Result<(Vec<ModelInfo>, Option<String>), AiError> {
    let rows = result["data"]
        .as_array()
        .ok_or_else(|| AiError::Protocol("codex sent no model list".into()))?;
    let models = rows
        .iter()
        .filter(|row| !row["hidden"].as_bool().unwrap_or(false))
        .filter_map(|row| {
            let id = text(row, "model").or_else(|| text(row, "id"))?;
            let efforts = row["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| text(e, "reasoningEffort"));
            Some(ModelInfo {
                id: id.into(),
                label: text(row, "displayName").unwrap_or(id).into(),
                efforts: locus_efforts(efforts),
                is_default: row["isDefault"].as_bool().unwrap_or(false),
                older: !row["upgrade"].is_null(),
                context_tokens: None,
                price: None,
                supports_vision: false,
            })
        })
        .collect();
    Ok((models, text(result, "nextCursor").map(String::from)))
}

/// OpenRouter models that can call tools and answer only in text, newest first as listed.
/// Works without a key.
pub async fn discover_openrouter_models() -> Result<Vec<ModelInfo>, AiError> {
    // Bounded separately: a keychain prompt must not hold up a public list.
    let key = tokio::time::timeout(
        Duration::from_secs(1),
        tokio::task::spawn_blocking(OpenRouterKeyStore::load_api_key),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .and_then(Result::ok)
    .flatten();
    fetch_openrouter_models(OPENROUTER_MODELS_URL, key.as_deref(), DISCOVERY_TIMEOUT).await
}

async fn fetch_openrouter_models(
    url: &str,
    api_key: Option<&str>,
    timeout: Duration,
) -> Result<Vec<ModelInfo>, AiError> {
    let http_error = |e: reqwest::Error| AiError::Http(e.to_string());
    let fetch = async {
        let client = reqwest::Client::new();
        let mut request = client.get(url);
        if let Some(key) = api_key {
            request = request.bearer_auth(key);
        }
        let mut response = request.send().await.map_err(http_error)?;
        // A revoked key must not hide a list that needs none.
        if api_key.is_some() && matches!(response.status().as_u16(), 401 | 403) {
            response = client.get(url).send().await.map_err(http_error)?;
        }
        response
            .error_for_status()
            .map_err(http_error)?
            .json::<Value>()
            .await
            .map_err(http_error)
    };

    let body = tokio::time::timeout(timeout, fetch)
        .await
        .map_err(|_| AiError::Http("OpenRouter model listing timed out".into()))??;
    parse_openrouter_models(&body, chrono::Utc::now().date_naive())
}

fn parse_openrouter_models(body: &Value, today: NaiveDate) -> Result<Vec<ModelInfo>, AiError> {
    let rows = body["data"]
        .as_array()
        .ok_or_else(|| AiError::Protocol("OpenRouter sent no model list".into()))?;
    let lists = |value: &Value, wanted: &str| strings(value).any(|s| s == wanted);
    Ok(rows
        .iter()
        .filter(|row| {
            lists(&row["supported_parameters"], "tools")
                && lists(&row["architecture"]["output_modalities"], "text")
        })
        .filter(|row| !makes_media(row))
        .filter(|row| {
            // Expiring today counts as gone; an unreadable date does not.
            text(row, "expiration_date")
                .and_then(|d| d.get(..10))
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                .is_none_or(|expires| expires > today)
        })
        .filter_map(|row| {
            let id = text(row, "id")?;
            if id.ends_with(":batch") || id.ends_with(":free") {
                return None;
            }
            let context_tokens = row
                .get("context_length")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0);
            let price = parse_openrouter_price(&row["pricing"]);
            let supports_vision = lists(&row["architecture"]["input_modalities"], "image");
            Some(ModelInfo {
                id: id.into(),
                label: text(row, "name").unwrap_or(id).into(),
                efforts: locus_efforts(strings(&row["reasoning"]["supported_efforts"])),
                is_default: false,
                older: false,
                context_tokens,
                price,
                supports_vision,
            })
        })
        .collect())
}

fn parse_openrouter_price(pricing: &Value) -> Option<ModelPrice> {
    let parse_per_mtok = |key: &str| -> Option<u64> {
        let val = pricing.get(key)?;
        let per_token = match val {
            Value::String(s) => s.trim().parse::<f64>().ok()?,
            Value::Number(n) => n.as_f64()?,
            _ => return None,
        };
        if !per_token.is_finite() || per_token < 0.0 {
            return None;
        }
        // USD/token * 1e6 tokens/Mtok * 1e6 microUSD/USD.
        let microusd = (per_token * 1_000_000_000_000.0).round();
        if !microusd.is_finite() || microusd < 0.0 || microusd > u64::MAX as f64 {
            return None;
        }
        Some(microusd as u64)
    };
    Some(ModelPrice {
        input_microusd_per_mtok: parse_per_mtok("prompt")?,
        output_microusd_per_mtok: parse_per_mtok("completion")?,
    })
}

/// Image, audio and video generators, which are no use for screening. Some also list
/// text output, or leave their media output out, so names are checked too.
fn makes_media(row: &Value) -> bool {
    let media_output = strings(&row["architecture"]["output_modalities"])
        .any(|m| matches!(m, "image" | "audio" | "video"));
    media_output
        || ["id", "name"]
            .into_iter()
            .filter_map(|key| text(row, key))
            .map(str::to_lowercase)
            .any(|name| {
                // "nano-banana" is covered by "banana".
                ["banana", "imagen", "veo", "lyria"]
                    .iter()
                    .any(|word| name.contains(word))
            })
}

/// A non-blank string field.
fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str().filter(|s| !s.trim().is_empty())
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// The levels Locus offers that are among `reported`. Others (`xhigh`, `ultra`, ...) are
/// left out because a run would drop them.
fn locus_efforts<'a>(reported: impl Iterator<Item = &'a str>) -> Vec<String> {
    let reported: Vec<&str> = reported.collect();
    REASONING_EFFORTS
        .into_iter()
        .filter(|level| reported.iter().any(|r| r.eq_ignore_ascii_case(level)))
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, label: &str, efforts: &[&str], is_default: bool, older: bool) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            label: label.into(),
            efforts: efforts.iter().map(|e| (*e).to_string()).collect(),
            is_default,
            older,
            context_tokens: None,
            price: None,
            supports_vision: false,
        }
    }

    const ALL: &[&str] = &["low", "medium", "high", "max"];

    fn claude_frame(models: Value) -> Value {
        json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": CLAUDE_REQUEST_ID,
                "response": { "commands": [], "models": models, "account": {} }
            }
        })
    }

    #[test]
    fn claude_models_are_pinned_and_the_default_row_becomes_a_flag() {
        let levels = json!(["low", "medium", "high", "xhigh", "max"]);
        let frame = claude_frame(json!([
            { "value": "default", "resolvedModel": "claude-opus-5-6",
              "displayName": "Default (recommended)",
              "description": "Opus 5.6 · For complex work and everyday tasks",
              "supportsEffort": true, "supportedEffortLevels": levels },
            { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6",
              "supportsEffort": true, "supportedEffortLevels": levels },
            { "value": "sonnet", "resolvedModel": "claude-sonnet-5-6", "displayName": "Sonnet 5.6",
              "supportsEffort": true, "supportedEffortLevels": levels },
            { "value": "claude-haiku-4-5-20251001", "resolvedModel": "claude-haiku-4-5-20251001",
              "displayName": "Haiku 4.5", "overflow": true },
            { "description": "no id at all" }
        ]));

        assert_eq!(
            parse_claude_models(&frame).unwrap(),
            [
                model("claude-opus-5-6", "Opus 5.6", ALL, true, false),
                model("claude-sonnet-5-6", "Sonnet 5.6", ALL, false, false),
                model("claude-haiku-4-5-20251001", "Haiku 4.5", &[], false, true),
            ]
        );
    }

    #[test]
    fn claude_default_without_a_row_of_its_own_is_kept() {
        let frame = claude_frame(json!([
            { "value": "default", "resolvedModel": "claude-opus-9",
              "displayName": "Default (recommended)", "description": "Opus 9 · Newest" },
            { "value": "haiku", "displayName": "Haiku" }
        ]));
        assert_eq!(
            parse_claude_models(&frame).unwrap(),
            [
                model("claude-opus-9", "Opus 9", &[], true, false),
                model("haiku", "Haiku", &[], false, false),
            ]
        );
    }

    #[test]
    fn claude_errors_and_unexpected_shapes_are_reported() {
        let failed = json!({
            "type": "control_response",
            "response": { "subtype": "error", "error": "nope" }
        });
        assert!(parse_claude_models(&failed).is_err());
        assert!(parse_claude_models(&claude_frame(Value::Null)).is_err());
    }

    #[test]
    fn codex_page_skips_hidden_models_and_returns_the_cursor() {
        let efforts: Vec<Value> = ["low", "medium", "high", "xhigh", "max", "ultra"]
            .iter()
            .map(|e| json!({ "reasoningEffort": e, "description": "" }))
            .collect();
        let result = json!({
            "data": [
                { "id": "gpt-6.3-astra", "model": "gpt-6.3-astra", "displayName": "GPT-6.3-Astra",
                  "hidden": false, "isDefault": true, "upgrade": null,
                  "supportedReasoningEfforts": efforts },
                { "id": "codex-auto-review", "model": "codex-auto-review", "hidden": true },
                { "id": "gpt-old", "upgrade": "gpt-6.3-astra",
                  "supportedReasoningEfforts": [{ "reasoningEffort": "high" }] }
            ],
            "nextCursor": "3"
        });

        let (models, cursor) = parse_codex_page(&result).unwrap();
        assert_eq!(cursor.as_deref(), Some("3"));
        assert_eq!(
            models,
            [
                model("gpt-6.3-astra", "GPT-6.3-Astra", ALL, true, false),
                model("gpt-old", "gpt-old", &["high"], false, true),
            ]
        );
        assert_eq!(
            parse_codex_page(&json!({ "data": [], "nextCursor": null })).unwrap(),
            (Vec::new(), None)
        );
        assert!(parse_codex_page(&Value::Null).is_err());
    }

    fn openrouter_row(id: &str) -> Value {
        json!({
            "id": id,
            "name": format!("Name of {id}"),
            "architecture": { "output_modalities": ["text"] },
            "supported_parameters": ["max_tokens", "tools"],
            "expiration_date": null
        })
    }

    #[test]
    fn openrouter_keeps_only_usable_models_in_order() {
        let mut reasoning = openrouter_row("z/newest");
        reasoning["reasoning"] =
            json!({ "supported_efforts": ["max", "xhigh", "high", "low", "none"] });
        let mut no_tools = openrouter_row("a/no-tools");
        no_tools["supported_parameters"] = json!(["max_tokens"]);
        let mut image_only = openrouter_row("a/image-only");
        image_only["architecture"]["output_modalities"] = json!(["image"]);
        let expiring = |id: &str, date: &str| {
            let mut row = openrouter_row(id);
            row["expiration_date"] = json!(date);
            row
        };
        let body = json!({ "data": [
            reasoning,
            no_tools,
            image_only,
            openrouter_row("a/model:batch"),
            openrouter_row("a/model:free"),
            openrouter_row("a/model:tee"),
            expiring("a/expired", "2026-01-01"),
            expiring("a/expires-today", "2026-12-23"),
            expiring("a/expires-later", "2027-01-28"),
        ]});

        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let models = parse_openrouter_models(&body, today).unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["z/newest", "a/model:tee", "a/expires-later"]);
        assert_eq!(
            models[0],
            model(
                "z/newest",
                "Name of z/newest",
                &["low", "high", "max"],
                false,
                false
            )
        );
        assert!(parse_openrouter_models(&json!({ "error": {} }), today).is_err());
    }

    async fn serve(app: axum::Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/models", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn openrouter_fetch_survives_a_rejected_key_and_times_out() {
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::get;

        let body = json!({ "data": [openrouter_row("a/model")] });
        let url = serve(axum::Router::new().route(
            "/models",
            get(move |headers: HeaderMap| async move {
                if headers.contains_key("authorization") {
                    Err(StatusCode::UNAUTHORIZED)
                } else {
                    Ok(axum::Json(body))
                }
            }),
        ))
        .await;
        for key in [None, Some("revoked")] {
            let models = fetch_openrouter_models(&url, key, DISCOVERY_TIMEOUT)
                .await
                .unwrap();
            assert_eq!(models.len(), 1);
        }

        let stalled = serve(axum::Router::new().route(
            "/models",
            get(|| async { std::future::pending::<()>().await }),
        ))
        .await;
        let result = fetch_openrouter_models(&stalled, None, Duration::from_millis(200)).await;
        assert!(matches!(result, Err(AiError::Http(_))), "{result:?}");
    }

    #[test]
    fn openrouter_parses_context_length_pricing_and_vision() {
        let mut priced = openrouter_row("anthropic/claude-sonnet-4");
        priced["context_length"] = json!(200_000);
        priced["pricing"] = json!({ "prompt": "0.000003", "completion": "0.000015" });
        priced["architecture"]["input_modalities"] = json!(["text", "image"]);

        let mut dynamic = openrouter_row("openrouter/auto");
        dynamic["context_length"] = json!(128_000);
        dynamic["pricing"] = json!({ "prompt": "-1", "completion": "-1" });

        let mut free_price = openrouter_row("vendor/free-ish");
        free_price["pricing"] = json!({ "prompt": "0", "completion": "0.0000005" });

        let body = json!({ "data": [priced, dynamic, free_price] });
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let models = parse_openrouter_models(&body, today).unwrap();

        assert_eq!(models[0].context_tokens, Some(200_000));
        assert_eq!(
            models[0].price,
            Some(ModelPrice {
                input_microusd_per_mtok: 3_000_000,
                output_microusd_per_mtok: 15_000_000,
            })
        );
        assert!(models[0].supports_vision);

        assert_eq!(models[1].context_tokens, Some(128_000));
        assert_eq!(models[1].price, None);
        assert!(!models[1].supports_vision);

        assert_eq!(models[2].context_tokens, None);
        assert_eq!(
            models[2].price,
            Some(ModelPrice {
                input_microusd_per_mtok: 0,
                output_microusd_per_mtok: 500_000,
            })
        );
    }

    #[test]
    fn openrouter_drops_media_generators_however_they_describe_themselves() {
        let with_output = |id: &str, output: Value| {
            let mut row = openrouter_row(id);
            row["architecture"]["output_modalities"] = output;
            row
        };
        let mut nickname = openrouter_row("google/gemini-flash-preview");
        nickname["name"] = json!("Google: Nano Banana 3");
        let body = json!({ "data": [
            with_output("google/nano-banana-3", json!(["image", "text"])),
            openrouter_row("google/nano-banana-3"),
            openrouter_row("google/Nano-Banana-3-pro"),
            nickname,
            openrouter_row("google/imagen-5"),
            openrouter_row("google/veo-4"),
            openrouter_row("google/lyria-3"),
            with_output("a/draws", json!(["text", "image"])),
            with_output("a/speaks", json!(["text", "audio"])),
            with_output("a/films", json!(["text", "video"])),
            openrouter_row("google/gemini-4-carbon"),
        ]});

        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let ids: Vec<String> = parse_openrouter_models(&body, today)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["google/gemini-4-carbon"]);
    }

    #[test]
    fn catalogs_cached_without_antigravity_or_direct_api_still_load() {
        let cached = r#"{"claude":[],"codex":[],"openrouter":[
            {"id":"a/b","label":"B","efforts":[],"is_default":false,"older":false}]}"#;
        let models: ProviderModels = serde_json::from_str(cached).unwrap();
        assert!(models.antigravity.is_empty());
        assert!(models.local.is_empty());
        assert!(models.anthropic_api.is_empty());
        assert!(models.openai_api.is_empty());
        assert!(models.gemini_api.is_empty());
        assert_eq!(models.openrouter.len(), 1);
    }

    #[test]
    fn provider_models_get_and_get_mut_route_every_kind() {
        let mut catalog = ProviderModels::default();
        for kind in [
            ProviderKind::Claude,
            ProviderKind::Codex,
            ProviderKind::OpenRouter,
            ProviderKind::Antigravity,
            ProviderKind::Local,
            ProviderKind::AnthropicApi,
            ProviderKind::OpenAiApi,
            ProviderKind::GeminiApi,
        ] {
            let label = format!("{kind:?}");
            catalog.get_mut(kind).push(model(&label, &label, &[], false, false));
            assert_eq!(catalog.get(kind).len(), 1);
            assert_eq!(catalog.get(kind)[0].id, label);
        }
    }

    #[test]
    fn direct_api_fallbacks_come_from_api_catalog() {
        assert!(!fallback_models(ProviderKind::AnthropicApi).is_empty());
        assert!(!fallback_models(ProviderKind::OpenAiApi).is_empty());
        assert!(!fallback_models(ProviderKind::GeminiApi).is_empty());
        assert_eq!(
            serde_json::to_string(&ProviderKind::AnthropicApi).unwrap(),
            "\"anthropic_api\""
        );
        assert_eq!(
            serde_json::to_string(&ProviderKind::OpenAiApi).unwrap(),
            "\"openai_api\""
        );
        assert_eq!(
            serde_json::to_string(&ProviderKind::GeminiApi).unwrap(),
            "\"gemini_api\""
        );
        assert_eq!(
            serde_json::from_str::<ProviderKind>("\"openai_api\"").unwrap(),
            ProviderKind::OpenAiApi
        );
        assert!(!ProviderKind::Claude.is_direct_api());
        assert!(!ProviderKind::OpenRouter.is_direct_api());
        assert!(ProviderKind::OpenRouter.uses_api_key());
        assert!(ProviderKind::AnthropicApi.is_direct_api());
        assert!(ProviderKind::AnthropicApi.uses_api_key());
        assert!(ProviderKind::OpenAiApi.is_direct_api());
        assert!(ProviderKind::GeminiApi.is_direct_api());
    }

    #[test]
    fn antigravity_levels_fold_into_one_model_each() {
        let listing = "Fetching available models...\n\
            gemini-4-neon-high\tGemini Neon (High)\n\
            gemini-4-neon-xhigh\tGemini Neon (XHigh)\n\
            gemini-4-neon-low\tGemini Neon (Low)\n\
            gemini-4-carbon-medium\tGemini Carbon (Medium)\n\
            gemini-pro-orchestrator-neon\tOrchestrator (Neon)\n\
            \n\
            some-new-model\n";
        assert_eq!(
            parse_antigravity_models(listing),
            [
                model(
                    "gemini-4-neon",
                    "Gemini Neon",
                    &["low", "high", "max"],
                    true,
                    false
                ),
                model(
                    "gemini-4-carbon",
                    "Gemini Carbon",
                    &["medium"],
                    false,
                    false
                ),
                model(
                    "gemini-pro-orchestrator-neon",
                    "Orchestrator (Neon)",
                    &[],
                    false,
                    false
                ),
                model("some-new-model", "some-new-model", &[], false, false),
            ]
        );
    }

    #[test]
    fn antigravity_fallbacks_default_to_neon() {
        let models = fallback_models(ProviderKind::Antigravity);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-4-hydrogen",
                "gemini-helium"
            ]
        );
        assert_eq!(models[0].efforts, ALL);
        assert!(models[1..].iter().all(|m| m.efforts == ALL[..3]));
        assert_eq!(models.iter().filter(|m| m.is_default).count(), 1);
        assert!(models[0].is_default);
    }

    #[test]
    fn claude_fallbacks_are_unversioned_and_codex_and_openrouter_have_none() {
        let ids: Vec<String> = fallback_models(ProviderKind::Claude)
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["opus", "sonnet", "haiku"]);
        assert!(fallback_models(ProviderKind::Codex).is_empty());
        assert!(fallback_models(ProviderKind::OpenRouter).is_empty());
    }

    #[cfg(unix)]
    mod with_fake_binaries {
        use std::os::unix::fs::PermissionsExt;
        use std::path::PathBuf;
        use std::time::Instant;

        use super::*;

        fn script(dir: &Path, body: &str) -> PathBuf {
            let path = dir.join("fake-cli");
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        #[tokio::test]
        async fn claude_listing_runs_locked_down_in_an_empty_folder() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let frame = claude_frame(json!([
                { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6" }
            ]));
            let bin = script(
                dir.path(),
                &format!(
                    "ls -A | wc -l > '{log}'\nprintf 'ARG=%s\\n' \"$@\" >> '{log}'\n\
                     read -r line\nprintf '%s\\n' 'not json' '{{\"type\":\"system\"}}' '{frame}'\n\
                     read -r line",
                    log = log.display()
                ),
            );

            let models = discover_claude_with_binary(&bin, DISCOVERY_TIMEOUT)
                .await
                .unwrap();
            assert_eq!(models[0].id, "claude-opus-5-6");

            let log = std::fs::read_to_string(&log).unwrap();
            assert_eq!(log.lines().next().map(str::trim), Some("0"), "{log}");
            assert!(log.contains("ARG=--tools\nARG=\n"), "{log}");
            assert!(log.contains("ARG=--strict-mcp-config\n"), "{log}");
            assert!(log.contains("ARG=--no-session-persistence\n"), "{log}");
        }

        #[tokio::test]
        async fn codex_listing_follows_the_cursor_with_user_mcp_servers_off() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let bin = script(
                dir.path(),
                &format!(
                    r#"if [ "$1" != app-server ]; then
  printf '[{{"name":"personal_mail"}}]\n'
  exit 0
fi
printf 'ARG=%s\n' "$@" > '{log}'
while IFS= read -r line; do
  case "$line" in
    *'"cursor":"next"'*) printf '{{"id":3,"result":{{"data":[{{"model":"two"}}],"nextCursor":null}}}}\n' ;;
    *'"id":1'*) printf '{{"id":1,"result":{{}}}}\n' ;;
    *'"id":2'*) printf '{{"id":2,"result":{{"data":[{{"model":"one"}}],"nextCursor":"next"}}}}\n' ;;
  esac
done"#,
                    log = log.display()
                ),
            );

            let models = discover_codex_with_binary(&bin, DISCOVERY_TIMEOUT)
                .await
                .unwrap();
            let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
            assert_eq!(ids, ["one", "two"]);

            let log = std::fs::read_to_string(&log).unwrap();
            assert!(log.contains("ARG=--disable\nARG=shell_tool\n"), "{log}");
            assert!(
                log.contains("ARG=-c\nARG=mcp_servers.personal_mail.enabled=false\n"),
                "{log}"
            );
        }

        #[tokio::test]
        async fn antigravity_listing_needs_a_successful_exit() {
            let dir = tempfile::tempdir().unwrap();
            let bin = script(
                dir.path(),
                "[ \"$*\" = models ] && printf 'gemini-helium-low\\tGemini Helium (Low)\\n'",
            );
            let models = discover_antigravity_with_binary(&bin, DISCOVERY_TIMEOUT)
                .await
                .unwrap();
            assert_eq!(
                models,
                [model(
                    "gemini-helium",
                    "Gemini Helium",
                    &["low"],
                    false,
                    false
                )]
            );

            let signed_out = script(dir.path(), "echo 'Please sign in' >&2; exit 1");
            let result = discover_antigravity_with_binary(&signed_out, DISCOVERY_TIMEOUT).await;
            assert!(result.is_err());

            let stalls = script(dir.path(), "exec sleep 60");
            let short = Duration::from_millis(300);
            assert!(
                discover_antigravity_with_binary(&stalls, short)
                    .await
                    .is_err()
            );
        }

        #[tokio::test]
        async fn invalid_binaries_fail_without_hanging() {
            let dir = tempfile::tempdir().unwrap();
            let started = Instant::now();

            let missing = dir.path().join("absent");
            assert!(
                discover_claude_with_binary(&missing, DISCOVERY_TIMEOUT)
                    .await
                    .is_err()
            );
            assert!(
                discover_codex_with_binary(&missing, DISCOVERY_TIMEOUT)
                    .await
                    .is_err()
            );

            let quits = script(dir.path(), "exit 1");
            assert!(
                discover_claude_with_binary(&quits, DISCOVERY_TIMEOUT)
                    .await
                    .is_err()
            );
            assert!(
                discover_codex_with_binary(&quits, DISCOVERY_TIMEOUT)
                    .await
                    .is_err()
            );

            let stalls = script(dir.path(), "exec sleep 60");
            let short = Duration::from_millis(300);
            assert!(discover_claude_with_binary(&stalls, short).await.is_err());
            assert!(discover_codex_with_binary(&stalls, short).await.is_err());

            assert!(started.elapsed() < Duration::from_secs(20));
        }
    }

    /// Asks the real providers on this machine. No prompt is sent.
    #[tokio::test]
    #[ignore = "needs signed-in CLIs and network"]
    async fn live_discovery() {
        let all = discover_all_models().await;
        println!("{all:#?}");
        assert!(!all.claude.is_empty());
        assert!(!all.codex.is_empty());
        assert!(!all.openrouter.is_empty());
        assert!(!all.antigravity.is_empty());
    }
}
