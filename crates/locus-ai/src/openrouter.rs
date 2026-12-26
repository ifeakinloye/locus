//! OpenRouter Chat Completions client using the exact same Rust screening tool definitions
//! (`ScreeningToolSession::openai_tool_definitions`) as function calls, with optional multimodal page images.

use std::collections::BTreeMap;
use std::sync::Arc;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::auth::OpenRouterKeyStore;
use crate::tools::{ScreeningToolSession, tool_result_payload};
use crate::{AiError, EventSink, StreamEvent, UsageMetrics, emit, normalize_effort};

pub const DEFAULT_OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1/chat/completions";
pub const DEFAULT_OPENROUTER_MODEL: &str = "openai/gpt-4o-mini";

#[derive(Clone, Debug)]
pub struct OpenRouterRunConfig {
    pub base_url: String,
    pub model: String,
    pub system_prompt: String,
    pub max_tool_rounds: usize,
    /// Optional rendered page PNGs attached when a criterion depends on a table or figure.
    pub page_images_png: Vec<Vec<u8>>,
    /// `low`, `medium`, `high` or `max` (mapped to `high`). `None` or anything else leaves
    /// reasoning to the model.
    pub effort: Option<String>,
}

impl Default for OpenRouterRunConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_OPENROUTER_BASE_URL.to_string(),
            model: DEFAULT_OPENROUTER_MODEL.to_string(),
            system_prompt: String::new(),
            max_tool_rounds: 12,
            page_images_png: Vec::new(),
            effort: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct OpenRouterTurnOutput {
    pub text: String,
    pub tool_calls: Vec<String>,
    pub model: Option<String>,
    pub stop_reason: String,
    pub usage: UsageMetrics,
}

/// One tool loop: the opening messages plus where tool calls and progress go.
pub(crate) struct Conversation<'a> {
    pub messages: Vec<Value>,
    pub session: Option<&'a ScreeningToolSession>,
    pub events: Option<&'a EventSink>,
    /// Stream the response over SSE so text arrives live.
    pub stream: bool,
}

struct Reply {
    message: Value,
    finish_reason: Option<String>,
    model: Option<String>,
    usage: Value,
}

pub struct OpenRouterClient {
    http: reqwest::Client,
    api_key_override: Option<String>,
}

impl Default for OpenRouterClient {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenRouterClient {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::new(),
            api_key_override: None,
        }
    }

    pub fn with_api_key(api_key: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::new(),
            api_key_override: Some(api_key.into()),
        }
    }

    fn resolve_api_key(&self) -> Result<String, AiError> {
        if let Some(ref k) = self.api_key_override {
            if !k.trim().is_empty() {
                return Ok(k.trim().to_string());
            }
        }
        OpenRouterKeyStore::load_api_key()?.ok_or_else(|| {
            AiError::AuthRequired(
                "OpenRouter".into(),
                "No API key configured in keyring or OPENROUTER_API_KEY".into(),
            )
        })
    }

    /// Run a complete tool-calling loop against OpenRouter using `session`.
    pub async fn run_with_tools(
        &self,
        prompt: &str,
        session: Arc<ScreeningToolSession>,
        config: &OpenRouterRunConfig,
    ) -> Result<OpenRouterTurnOutput, AiError> {
        let mut messages: Vec<Value> = Vec::new();
        if !config.system_prompt.trim().is_empty() {
            messages.push(json!({ "role": "system", "content": config.system_prompt }));
        }
        messages.push(user_message(prompt, &config.page_images_png));
        self.converse(
            Conversation {
                messages,
                session: Some(&session),
                events: None,
                stream: false,
            },
            config,
        )
        .await
    }

    pub(crate) async fn converse(
        &self,
        conversation: Conversation<'_>,
        config: &OpenRouterRunConfig,
    ) -> Result<OpenRouterTurnOutput, AiError> {
        let Conversation {
            mut messages,
            session,
            events,
            stream,
        } = conversation;
        let api_key = self.resolve_api_key()?;
        let mut out = OpenRouterTurnOutput {
            text: String::new(),
            tool_calls: Vec::new(),
            model: None,
            stop_reason: "max_tool_rounds".to_string(),
            usage: UsageMetrics::default(),
        };

        for _round in 0..config.max_tool_rounds.max(1) {
            let body = request_body(config, &messages, session, stream);
            let resp = self
                .http
                .post(&config.base_url)
                .bearer_auth(&api_key)
                .header("HTTP-Referer", "https://github.com/ifeakinloye/locus")
                .header("X-Title", "Locus")
                .json(&body)
                .send()
                .await
                .map_err(|e| AiError::Http(e.to_string()))?;

            let status = resp.status();
            if !status.is_success() {
                let detail = resp.text().await.unwrap_or_default();
                return Err(AiError::Http(format!("OpenRouter HTTP {status}: {detail}")));
            }

            let separator = if out.text.is_empty() { "" } else { "\n\n" };
            let reply = if stream {
                read_stream(resp, separator, events).await?
            } else {
                read_json(resp).await?
            };

            if let Some(content) = reply.message.get("content").and_then(Value::as_str) {
                if !content.trim().is_empty() {
                    let delta = format!("{separator}{content}");
                    out.text.push_str(&delta);
                    if !stream {
                        emit(events, StreamEvent::TextDelta { text: delta });
                    }
                }
            }
            out.usage.input_tokens += reply.usage["prompt_tokens"].as_u64().unwrap_or(0);
            out.usage.output_tokens += reply.usage["completion_tokens"].as_u64().unwrap_or(0);
            out.usage.cost_usd += reply.usage["cost"].as_f64().unwrap_or(0.0);
            out.model = reply.model.or(out.model);

            let tool_calls = reply
                .message
                .get("tool_calls")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            messages.push(reply.message);

            if tool_calls.is_empty() {
                out.stop_reason = reply.finish_reason.unwrap_or_else(|| "stop".into());
                break;
            }

            for tc in tool_calls {
                let call_id = tc.get("id").and_then(Value::as_str).unwrap_or("call_0");
                let fn_name = tc
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let raw_args = tc
                    .pointer("/function/arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                let parsed_args: Value =
                    serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));

                out.tool_calls.push(fn_name.to_string());

                let dispatched = match session {
                    Some(session) => session.dispatch(fn_name, parsed_args),
                    None => Err(format!("Unknown tool: {fn_name}")),
                };
                let result = tool_result_payload(dispatched);

                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "content": result.to_string()
                }));
            }
        }

        Ok(out)
    }
}

fn request_body(
    config: &OpenRouterRunConfig,
    messages: &[Value],
    session: Option<&ScreeningToolSession>,
    stream: bool,
) -> Value {
    let mut body = json!({ "model": config.model, "messages": messages });
    if let Some(session) = session {
        body["tools"] = session.openai_tools();
        body["tool_choice"] = json!("auto");
    }
    if stream {
        body["stream"] = json!(true);
    }
    if let Some(effort) = openrouter_effort(config.effort.as_deref()) {
        body["reasoning"] = json!({ "effort": effort });
    }
    body
}

/// Map Locus's normalized effort levels to OpenRouter's `reasoning.effort` values.
/// `"max"` maps to `"high"` for broad upstream compatibility across OpenRouter models.
fn openrouter_effort(effort: Option<&str>) -> Option<&'static str> {
    match normalize_effort(effort)? {
        "max" => Some("high"),
        other => Some(other),
    }
}

pub(crate) fn user_message(text: &str, images_png: &[Vec<u8>]) -> Value {
    if images_png.is_empty() {
        return json!({ "role": "user", "content": text });
    }
    let mut parts = vec![json!({ "type": "text", "text": text })];
    for png in images_png {
        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
        parts.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:image/png;base64,{b64}") }
        }));
    }
    json!({ "role": "user", "content": parts })
}

fn api_error(body: &Value) -> Option<AiError> {
    let error = body.get("error").filter(|e| !e.is_null())?;
    Some(AiError::Http(format!("OpenRouter error: {error}")))
}

async fn read_json(resp: reqwest::Response) -> Result<Reply, AiError> {
    let parsed: Value = resp
        .json()
        .await
        .map_err(|e| AiError::Protocol(format!("parse OpenRouter response: {e}")))?;
    if let Some(err) = api_error(&parsed) {
        return Err(err);
    }
    let message = parsed
        .pointer("/choices/0/message")
        .cloned()
        .ok_or_else(|| {
            AiError::Protocol("OpenRouter response missing choices[0].message".into())
        })?;
    Ok(Reply {
        message,
        finish_reason: parsed
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
            .map(String::from),
        model: parsed["model"].as_str().map(String::from),
        usage: parsed["usage"].clone(),
    })
}

#[derive(Default)]
struct ToolCallParts {
    id: String,
    name: String,
    arguments: String,
}

/// Assemble one streamed assistant message, emitting text as it arrives.
async fn read_stream(
    mut resp: reqwest::Response,
    separator: &str,
    events: Option<&EventSink>,
) -> Result<Reply, AiError> {
    let mut buffer: Vec<u8> = Vec::new();
    let mut content = String::new();
    let mut calls: BTreeMap<u64, ToolCallParts> = BTreeMap::new();
    let mut reasoning_details: Vec<Value> = Vec::new();
    let mut finish_reason = None;
    let mut model = None;
    let mut usage = Value::Null;
    let mut done = false;

    while !done {
        let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?
        else {
            break;
        };
        buffer.extend_from_slice(&chunk);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data == "[DONE]" {
                done = true;
                break;
            }
            let event: Value = serde_json::from_str(data)
                .map_err(|e| AiError::Protocol(format!("parse OpenRouter stream: {e}")))?;
            if let Some(err) = api_error(&event) {
                return Err(err);
            }
            if let Some(m) = event["model"].as_str() {
                model = Some(m.to_string());
            }
            if !event["usage"].is_null() {
                usage = event["usage"].clone();
            }
            let Some(choice) = event.pointer("/choices/0") else {
                continue;
            };
            if let Some(reason) = choice["finish_reason"].as_str() {
                finish_reason = Some(reason.to_string());
            }
            let delta = &choice["delta"];
            if let Some(text) = delta["reasoning"].as_str().filter(|t| !t.is_empty()) {
                emit(events, StreamEvent::ThinkingDelta { text: text.into() });
            }
            for fragment in delta["reasoning_details"].as_array().into_iter().flatten() {
                add_reasoning_fragment(&mut reasoning_details, fragment);
            }
            if let Some(text) = delta["content"].as_str().filter(|t| !t.is_empty()) {
                let prefix = if content.is_empty() { separator } else { "" };
                content.push_str(text);
                emit(
                    events,
                    StreamEvent::TextDelta {
                        text: format!("{prefix}{text}"),
                    },
                );
            }
            for fragment in delta["tool_calls"].as_array().into_iter().flatten() {
                let parts = calls
                    .entry(fragment["index"].as_u64().unwrap_or(0))
                    .or_default();
                if let Some(id) = fragment["id"].as_str() {
                    parts.id = id.to_string();
                }
                // Some upstreams repeat the name in every fragment.
                if let Some(name) = fragment["function"]["name"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                {
                    parts.name = name.to_string();
                }
                if let Some(args) = fragment["function"]["arguments"].as_str() {
                    parts.arguments.push_str(args);
                }
            }
        }
    }

    if !done && finish_reason.is_none() {
        return Err(AiError::Protocol(
            "OpenRouter stream ended before the reply finished".into(),
        ));
    }

    let mut message = json!({ "role": "assistant", "content": content });
    if !calls.is_empty() {
        message["tool_calls"] = calls
            .into_values()
            .map(|c| {
                json!({
                    "id": c.id,
                    "type": "function",
                    "function": { "name": c.name, "arguments": c.arguments }
                })
            })
            .collect();
        // Some models reject a tool result unless the reasoning before the call comes back.
        if !reasoning_details.is_empty() {
            message["reasoning_details"] = Value::Array(reasoning_details);
        }
    }
    Ok(Reply {
        message,
        finish_reason,
        model,
        usage,
    })
}

/// Join one streamed piece of a reasoning block onto the blocks so far, so that they match the
/// shape of a non-streamed reply.
fn add_reasoning_fragment(blocks: &mut Vec<Value>, fragment: &Value) {
    let kind = fragment["type"].as_str();
    let continued = blocks.last_mut().filter(|last| {
        matches!(kind, Some("reasoning.text" | "reasoning.summary"))
            && last["type"] == fragment["type"]
            && last["index"] == fragment["index"]
    });
    let (Some(block), Some(fields)) = (continued, fragment.as_object()) else {
        blocks.push(fragment.clone());
        return;
    };
    for (key, value) in fields {
        match (key.as_str(), value.as_str()) {
            ("text" | "summary", Some(more)) => {
                let joined = format!("{}{more}", block[key].as_str().unwrap_or(""));
                block[key] = json!(joined);
            }
            _ if !value.is_null() => block[key] = value.clone(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_body_carries_the_reasoning_effort_only_when_set() {
        for (effort, sent) in [
            (Some("low"), json!({ "effort": "low" })),
            (Some("medium"), json!({ "effort": "medium" })),
            (Some("High"), json!({ "effort": "high" })),
            (Some("max"), json!({ "effort": "high" })),
            (Some("MAX"), json!({ "effort": "high" })),
            (Some("extreme"), Value::Null),
            (None, Value::Null),
        ] {
            let config = OpenRouterRunConfig {
                effort: effort.map(String::from),
                ..Default::default()
            };
            let body = request_body(&config, &[], None, false);
            assert_eq!(body["reasoning"], sent, "effort {effort:?}");
        }
    }
}
