//! Anthropic Messages API wire implementation (`POST /v1/messages`).

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use base64::Engine as _;
use locus_core::ChatRole;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::api_catalog;
use crate::api_loop::{
    self, ApiOutput, ApiTurn, Reply, SseEvent, Stop, Tokens, ToolCall, Wire, redact_secret,
    sensitive_header_value, truncate_error_detail,
};
use crate::auth::ApiKeyError;
use crate::models::ModelInfo;
use crate::orchestrator::RoleMessage;
use crate::tools::ScreeningToolSession;
use crate::{AiError, ProviderKind, StreamEvent, normalize_effort};

pub(crate) const DEFAULT_ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com";
pub(crate) const ANTHROPIC_API_VERSION: &str = "2026-10-21";
const ANTHROPIC_MAX_TOKENS: u64 = 64_000;
const VERIFY_TIMEOUT: Duration = Duration::from_secs(15);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(6);
const ERROR_DETAIL_MAX_CHARS: usize = 300;

#[derive(Clone, Debug)]
struct BlockAccumulator {
    raw: Value,
    text_buf: String,
    thinking_buf: String,
    signature_buf: String,
    has_signature_delta: bool,
    json_buf: String,
    has_json_delta: bool,
}

impl BlockAccumulator {
    fn from_start(raw: Value) -> Self {
        Self {
            raw,
            text_buf: String::new(),
            thinking_buf: String::new(),
            signature_buf: String::new(),
            has_signature_delta: false,
            json_buf: String::new(),
            has_json_delta: false,
        }
    }

    fn finalize(mut self) -> (Value, Option<ToolCall>) {
        match self.raw["type"].as_str() {
            Some("text") => {
                if !self.text_buf.is_empty() {
                    let prefix = self.raw["text"].as_str().unwrap_or("");
                    self.raw["text"] = json!(format!("{prefix}{}", self.text_buf));
                }
                (self.raw, None)
            }
            Some("thinking") => {
                if !self.thinking_buf.is_empty() {
                    let prefix = self.raw["thinking"].as_str().unwrap_or("");
                    self.raw["thinking"] = json!(format!("{prefix}{}", self.thinking_buf));
                }
                if self.has_signature_delta {
                    let prefix = self.raw["signature"].as_str().unwrap_or("");
                    self.raw["signature"] = json!(format!("{prefix}{}", self.signature_buf));
                }
                (self.raw, None)
            }
            Some("tool_use") => {
                let id = self.raw["id"].as_str().unwrap_or("").to_string();
                let name = self.raw["name"].as_str().unwrap_or("").to_string();
                let args = if self.has_json_delta {
                    if self.json_buf.trim().is_empty() {
                        Ok(json!({}))
                    } else {
                        serde_json::from_str::<Value>(&self.json_buf)
                            .map_err(|err| format!("malformed JSON arguments: {err}"))
                    }
                } else {
                    Ok(self
                        .raw
                        .get("input")
                        .cloned()
                        .unwrap_or_else(|| json!({})))
                };
                match &args {
                    Ok(parsed) => {
                        self.raw["input"] = parsed.clone();
                    }
                    Err(_) => {
                        // Keep the replayed tool_use block structurally valid for Anthropic while
                        // returning `Err(...)` in `ToolCall.args` so the loop never dispatches `{}`.
                        if !self.raw.get("input").is_some_and(Value::is_object) {
                            self.raw["input"] = json!({});
                        }
                    }
                }
                let call = ToolCall { id, name, args };
                (self.raw, Some(call))
            }
            // Preserve `redacted_thinking` and any future block types completely verbatim.
            _ => (self.raw, None),
        }
    }
}

#[derive(Default)]
struct RoundState {
    blocks: BTreeMap<usize, BlockAccumulator>,
    reply_text: String,
    uncached_input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
    stop_reason: Option<String>,
    stop_detail: Option<String>,
    saw_message_stop: bool,
}

impl RoundState {
    fn tokens(&self) -> Tokens {
        Tokens {
            input: self
                .uncached_input
                .saturating_add(self.cache_write)
                .saturating_add(self.cache_read),
            cache_read: self.cache_read,
            cache_write: self.cache_write,
            output: self.output,
        }
    }
}

pub(crate) struct AnthropicWire {
    api_key: String,
    model: String,
    base_url: String,
    effort: Option<&'static str>,
    system: String,
    messages: Vec<Value>,
    tools: Option<Value>,
    served_model: Option<String>,
    round: RoundState,
}

impl AnthropicWire {
    pub(crate) fn new(
        api_key: &str,
        model: &str,
        base_url: &str,
        effort: Option<&str>,
        system: &str,
        messages: &[RoleMessage],
        session: Option<&ScreeningToolSession>,
    ) -> Self {
        let converted = messages.iter().map(role_message_to_anthropic).collect();
        let tools = session.map(build_anthropic_tools);
        Self {
            api_key: api_key.trim().to_string(),
            model: model.to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            effort: normalize_effort(effort),
            system: system.to_string(),
            messages: converted,
            tools,
            served_model: None,
            round: RoundState::default(),
        }
    }

    fn request_body(&self, override_tools: Option<&Value>) -> Value {
        let mut body = json!({
            "model": self.model,
            "max_tokens": ANTHROPIC_MAX_TOKENS,
            "stream": true,
            "messages": self.messages,
            "cache_control": { "type": "ephemeral" },
            "thinking": { "type": "adaptive", "display": "summarized" },
        });
        if !self.system.trim().is_empty() {
            body["system"] = json!(self.system);
        }
        if let Some(effort) = self.effort {
            body["output_config"] = json!({ "effort": effort });
        }
        if let Some(tools) = self.tools.as_ref().or(override_tools) {
            body["tools"] = tools.clone();
        }
        body
    }
}

fn role_message_to_anthropic(msg: &RoleMessage) -> Value {
    let role = match msg.role {
        ChatRole::User => "user",
        ChatRole::Assistant => "assistant",
    };
    if msg.images_png.is_empty() {
        return json!({
            "role": role,
            "content": msg.text,
        });
    }
    // Anthropic recommends placing image blocks before the text prompt.
    let mut parts = Vec::with_capacity(msg.images_png.len() + 1);
    for png in &msg.images_png {
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        parts.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": "image/png",
                "data": b64,
            }
        }));
    }
    if !msg.text.is_empty() {
        parts.push(json!({
            "type": "text",
            "text": msg.text,
        }));
    }
    json!({
        "role": role,
        "content": parts,
    })
}

fn build_anthropic_tools(session: &ScreeningToolSession) -> Value {
    Value::Array(
        session
            .tool_specs()
            .into_iter()
            .map(|(name, description, input_schema)| {
                json!({
                    "name": name,
                    "description": description,
                    "input_schema": input_schema,
                })
            })
            .collect(),
    )
}

impl Wire for AnthropicWire {
    fn request(&self, http: &reqwest::Client, tools: Option<&Value>) -> reqwest::RequestBuilder {
        let url = format!("{}/v1/messages", self.base_url);
        let mut builder = http
            .post(url)
            .header("anthropic-version", ANTHROPIC_API_VERSION);
        if let Ok(key_header) = sensitive_header_value(&self.api_key) {
            builder = builder.header("x-api-key", key_header);
        }
        builder.json(&self.request_body(tools))
    }

    fn secret(&self) -> Option<&str> {
        Some(&self.api_key)
    }

    fn served_model(&self) -> Option<&str> {
        self.served_model.as_deref()
    }

    fn on_event(
        &mut self,
        event: SseEvent,
        out: &mut dyn FnMut(StreamEvent),
    ) -> Result<(), AiError> {
        let payload: Value = serde_json::from_str(&event.data)
            .map_err(|err| AiError::Protocol(format!("parse Anthropic stream event: {err}")))?;
        let event_type = payload["type"]
            .as_str()
            .or(event.event.as_deref())
            .unwrap_or("");

        match event_type {
            "ping" => {}
            "message_start" => {
                let message = &payload["message"];
                if let Some(model) = message["model"].as_str().filter(|m| !m.is_empty()) {
                    self.served_model = Some(model.to_string());
                }
                let usage = &message["usage"];
                if usage.is_object() {
                    self.round.uncached_input = usage["input_tokens"].as_u64().unwrap_or(0);
                    self.round.cache_write =
                        usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                    self.round.cache_read =
                        usage["cache_read_input_tokens"].as_u64().unwrap_or(0);
                    self.round.output = usage["output_tokens"].as_u64().unwrap_or(0);
                }
            }
            "content_block_start" => {
                let index = payload["index"].as_u64().unwrap_or(0) as usize;
                let block = payload["content_block"].clone();
                if let Some(text) = block["text"].as_str().filter(|t| !t.is_empty()) {
                    self.round.reply_text.push_str(text);
                }
                self.round
                    .blocks
                    .insert(index, BlockAccumulator::from_start(block));
            }
            "content_block_delta" => {
                let index = payload["index"].as_u64().unwrap_or(0) as usize;
                let delta = &payload["delta"];
                let block = self
                    .round
                    .blocks
                    .entry(index)
                    .or_insert_with(|| BlockAccumulator::from_start(json!({})));
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(text) = delta["text"].as_str() {
                            block.text_buf.push_str(text);
                            self.round.reply_text.push_str(text);
                            if !text.is_empty() {
                                out(StreamEvent::TextDelta {
                                    text: text.to_string(),
                                });
                            }
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(thinking) = delta["thinking"].as_str() {
                            block.thinking_buf.push_str(thinking);
                            if !thinking.is_empty() {
                                out(StreamEvent::ThinkingDelta {
                                    text: thinking.to_string(),
                                });
                            }
                        }
                    }
                    Some("signature_delta") => {
                        if let Some(signature) = delta["signature"].as_str() {
                            block.has_signature_delta = true;
                            block.signature_buf.push_str(signature);
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(partial) = delta["partial_json"].as_str() {
                            block.has_json_delta = true;
                            block.json_buf.push_str(partial);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {}
            "message_delta" => {
                let delta = &payload["delta"];
                if let Some(reason) = delta["stop_reason"].as_str() {
                    self.round.stop_reason = Some(reason.to_string());
                }
                if let Some(detail) = delta["stop_details"]["explanation"]
                    .as_str()
                    .or_else(|| delta["stop_details"]["category"].as_str())
                    .or_else(|| delta["refusal_reason"].as_str())
                {
                    self.round.stop_detail = Some(detail.to_string());
                }
                // `message_delta.usage` counts are cumulative, so overwrite rather than add.
                let usage = &payload["usage"];
                if let Some(output) = usage["output_tokens"].as_u64() {
                    self.round.output = output;
                }
                if let Some(input) = usage["input_tokens"].as_u64() {
                    self.round.uncached_input = input;
                }
                if let Some(cache_write) = usage["cache_creation_input_tokens"].as_u64() {
                    self.round.cache_write = cache_write;
                }
                if let Some(cache_read) = usage["cache_read_input_tokens"].as_u64() {
                    self.round.cache_read = cache_read;
                }
            }
            "message_stop" => {
                self.round.saw_message_stop = true;
            }
            "error" => {
                let raw = payload["error"]["message"]
                    .as_str()
                    .or_else(|| payload["error"]["type"].as_str())
                    .unwrap_or("stream error");
                let scrubbed = redact_secret(raw, &self.api_key);
                let detail = truncate_error_detail(&scrubbed, ERROR_DETAIL_MAX_CHARS);
                return Err(AiError::Http(format!("Anthropic API error: {detail}")));
            }
            _ => {}
        }

        Ok(())
    }

    fn finish(&mut self) -> Result<Reply, AiError> {
        if !self.round.saw_message_stop {
            return Err(AiError::Protocol(
                "Anthropic stream ended before message_stop.".into(),
            ));
        }

        let tokens = self.round.tokens();
        let text = std::mem::take(&mut self.round.reply_text);
        let blocks = std::mem::take(&mut self.round.blocks);
        let stop_reason = self.round.stop_reason.take();
        let stop_detail = self.round.stop_detail.take();

        let mut raw_blocks = Vec::with_capacity(blocks.len());
        let mut calls = Vec::new();
        for (_, block) in blocks {
            let (raw, call) = block.finalize();
            raw_blocks.push(raw);
            if let Some(call) = call {
                calls.push(call);
            }
        }

        let stop = match stop_reason.as_deref() {
            Some("tool_use") => Stop::ToolCalls,
            Some("end_turn") | Some("stop_sequence") | None => Stop::Done,
            Some("max_tokens") => Stop::Truncated,
            Some("refusal") => Stop::Refused(stop_detail),
            Some(other) => Stop::Other(other.to_string()),
        };

        Ok(Reply {
            text,
            calls,
            tokens,
            stop,
            raw: Value::Array(raw_blocks),
        })
    }

    fn append(&mut self, reply: &Reply, results: &[(ToolCall, Value)]) {
        self.messages.push(json!({
            "role": "assistant",
            "content": reply.raw,
        }));
        if !results.is_empty() {
            let tool_results: Vec<Value> = results
                .iter()
                .map(|(call, payload)| {
                    let is_error = payload
                        .get("ok")
                        .and_then(Value::as_bool)
                        .is_some_and(|ok| !ok);
                    json!({
                        "type": "tool_result",
                        "tool_use_id": call.id,
                        "content": payload.to_string(),
                        "is_error": is_error,
                    })
                })
                .collect();
            self.messages.push(json!({
                "role": "user",
                "content": tool_results,
            }));
        }
        self.round = RoundState::default();
    }
}

pub(crate) async fn run(
    api_key: &str,
    effort: Option<&str>,
    system: &str,
    messages: &[RoleMessage],
    turn: ApiTurn<'_>,
) -> Result<ApiOutput, AiError> {
    let mut wire = AnthropicWire::new(
        api_key,
        turn.model,
        turn.base_url,
        effort,
        system,
        messages,
        turn.session,
    );
    api_loop::run(&mut wire, turn).await
}

pub(crate) async fn verify_key(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<(), ApiKeyError> {
    let key_header =
        sensitive_header_value(api_key.trim()).map_err(|_| ApiKeyError::InvalidKey)?;
    let url = format!("{}/v1/models?limit=1000", base_url.trim_end_matches('/'));
    let resp = http
        .get(url)
        .header("x-api-key", key_header)
        .header("anthropic-version", ANTHROPIC_API_VERSION)
        .timeout(VERIFY_TIMEOUT)
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                ApiKeyError::Timeout
            } else {
                ApiKeyError::Network(redact_secret(&err.without_url().to_string(), api_key))
            }
        })?;

    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    match status {
        StatusCode::UNAUTHORIZED => Err(ApiKeyError::InvalidKey),
        StatusCode::FORBIDDEN => Err(ApiKeyError::NoPermission),
        _ => Err(ApiKeyError::Network(format!("HTTP {}", status.as_u16()))),
    }
}

pub(crate) async fn discover_models(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<Vec<ModelInfo>, AiError> {
    let key_header = sensitive_header_value(api_key.trim())?;
    let url = format!("{}/v1/models?limit=1000", base_url.trim_end_matches('/'));
    let resp = http
        .get(url)
        .header("x-api-key", key_header)
        .header("anthropic-version", ANTHROPIC_API_VERSION)
        .timeout(DISCOVERY_TIMEOUT)
        .send()
        .await
        .map_err(|err| {
            AiError::Http(format!(
                "Anthropic API model listing failed: {}",
                redact_secret(&err.without_url().to_string(), api_key)
            ))
        })?;

    let status = resp.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(AiError::AuthRequired(
            "Anthropic API".into(),
            "The API key was rejected.".into(),
        ));
    }
    if !status.is_success() {
        return Err(AiError::Http(format!(
            "Anthropic API returned HTTP {}",
            status.as_u16()
        )));
    }
    let body: Value = resp.json().await.map_err(|err| {
        AiError::Protocol(format!(
            "parse Anthropic model list: {}",
            redact_secret(&err.without_url().to_string(), api_key)
        ))
    })?;
    parse_anthropic_model_list(&body)
}

pub(crate) fn parse_anthropic_model_list(body: &Value) -> Result<Vec<ModelInfo>, AiError> {
    let rows = body["data"]
        .as_array()
        .ok_or_else(|| AiError::Protocol("Anthropic sent no model list.".into()))?;
    let live_ids: HashSet<&str> = rows
        .iter()
        .filter_map(|row| row["id"].as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .collect();
    Ok(api_catalog::model_specs(ProviderKind::AnthropicApi)
        .iter()
        .copied()
        .filter(|spec| live_ids.contains(spec.id))
        .map(api_catalog::ModelSpec::to_model_info)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_list_intersects_live_ids_with_curated_catalog() {
        let body = json!({
            "data": [
                { "id": "claude-opus-5-6" },
                { "id": "claude-unknown-future-model" },
                { "id": "claude-sonnet-5-6" }
            ]
        });
        let models = parse_anthropic_model_list(&body).unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["claude-sonnet-5-6", "claude-opus-5-6"]);
        assert!(models.iter().all(|m| m.price.is_some()));
    }

    #[test]
    fn request_places_images_before_text_and_omits_output_config_when_effort_unset() {
        let msgs = vec![RoleMessage {
            role: ChatRole::User,
            text: "Screen this paper.".into(),
            images_png: vec![b"PNGDATA".to_vec()],
        }];
        let wire = AnthropicWire::new(
            "sk-ant-test",
            "claude-sonnet-5-6",
            DEFAULT_ANTHROPIC_BASE_URL,
            None,
            "System prompt",
            &msgs,
            None,
        );
        let body = wire.request_body(None);
        assert_eq!(body["max_tokens"], ANTHROPIC_MAX_TOKENS);
        assert_eq!(body["stream"], true);
        assert_eq!(body["cache_control"], json!({ "type": "ephemeral" }));
        assert_eq!(
            body["thinking"],
            json!({ "type": "adaptive", "display": "summarized" })
        );
        assert!(body.get("output_config").is_none());
        let content = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[1]["type"], "text");
    }
}
