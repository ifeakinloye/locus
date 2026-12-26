//! OpenAI Responses API wire implementation (`POST /v1/responses`).
//!
//! Uses `store: false`, `strict: false` on function tools, and preserves every item in
//! `response.output` verbatim (including reasoning items with `encrypted_content` and
//! message `phase`) across tool-call rounds.

use std::collections::HashSet;
use std::time::Duration;

use base64::Engine as _;
use locus_core::ChatRole;
use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde_json::{Value, json};

use crate::api_catalog;
use crate::api_loop::{self, ApiOutput, ApiTurn, Reply, SseEvent, Stop, Tokens, ToolCall, Wire};
use crate::auth::{ApiKeyError, validate_api_key};
use crate::models::ModelInfo;
use crate::orchestrator::RoleMessage;
use crate::tools::ScreeningToolSession;
use crate::{AiError, ProviderKind, StreamEvent, normalize_effort};

pub(crate) const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com";
const MAX_ERROR_DETAIL_CHARS: usize = 300;
const AUTH_REJECTED_MSG: &str = "The API key was rejected.";
const VERIFY_TIMEOUT: Duration = Duration::from_secs(15);

fn responses_url(base_url: &str) -> String {
    format!("{}/v1/responses", base_url.trim_end_matches('/'))
}

fn models_url(base_url: &str) -> String {
    format!("{}/v1/models", base_url.trim_end_matches('/'))
}

fn build_auth_header(api_key: &str) -> Result<HeaderValue, AiError> {
    let trimmed = validate_api_key(api_key)?;
    let mut header = HeaderValue::from_str(&format!("Bearer {trimmed}"))
        .map_err(|_| AiError::Protocol("API key contains invalid characters.".into()))?;
    header.set_sensitive(true);
    Ok(header)
}

fn build_tools(session: &ScreeningToolSession) -> Value {
    let defs: Vec<Value> = session
        .tool_specs()
        .into_iter()
        .map(|(name, description, schema)| {
            json!({
                "type": "function",
                "name": name,
                "description": description,
                "parameters": schema,
                "strict": false,
            })
        })
        .collect();
    Value::Array(defs)
}

fn build_input(messages: &[RoleMessage]) -> Vec<Value> {
    messages
        .iter()
        .map(|msg| match msg.role {
            ChatRole::User => {
                if msg.images_png.is_empty() {
                    json!({ "role": "user", "content": msg.text })
                } else {
                    let mut content = vec![json!({ "type": "input_text", "text": msg.text })];
                    for png in &msg.images_png {
                        let b64 = base64::engine::general_purpose::STANDARD.encode(png);
                        content.push(json!({
                            "type": "input_image",
                            "image_url": format!("data:image/png;base64,{b64}"),
                        }));
                    }
                    json!({ "role": "user", "content": content })
                }
            }
            ChatRole::Assistant => json!({ "role": "assistant", "content": msg.text }),
        })
        .collect()
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

fn format_error_detail(value: &Value) -> String {
    if let Some(obj) = value.as_object() {
        let code = obj.get("code").and_then(Value::as_str);
        let msg = obj.get("message").and_then(Value::as_str);
        match (code, msg) {
            (Some(c), Some(m)) if !c.is_empty() && !m.is_empty() => {
                truncate_chars(&format!("{c}: {m}"), MAX_ERROR_DETAIL_CHARS)
            }
            (_, Some(m)) if !m.is_empty() => truncate_chars(m, MAX_ERROR_DETAIL_CHARS),
            (Some(c), _) if !c.is_empty() => truncate_chars(c, MAX_ERROR_DETAIL_CHARS),
            _ => truncate_chars(&value.to_string(), MAX_ERROR_DETAIL_CHARS),
        }
    } else if let Some(s) = value.as_str() {
        truncate_chars(s, MAX_ERROR_DETAIL_CHARS)
    } else {
        truncate_chars(&value.to_string(), MAX_ERROR_DETAIL_CHARS)
    }
}

fn parse_usage(usage: &Value) -> Tokens {
    Tokens {
        input: usage["input_tokens"].as_u64().unwrap_or(0),
        cache_read: usage
            .pointer("/input_tokens_details/cached_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cache_write: usage
            .pointer("/input_tokens_details/cache_write_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        output: usage["output_tokens"].as_u64().unwrap_or(0),
    }
}

fn parse_function_call(item: &Value) -> ToolCall {
    let id = item
        .get("call_id")
        .or_else(|| item.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let args = match item.get("arguments") {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).map_err(|e| e.to_string()),
        Some(other) => Ok(other.clone()),
        None => Err("function_call missing arguments field".into()),
    };
    ToolCall { id, name, args }
}

fn extract_output_text_and_refusal(output: &[Value]) -> (String, String) {
    let mut text = String::new();
    let mut refusal = String::new();
    for item in output {
        if item.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        let Some(content) = item.get("content").and_then(Value::as_array) else {
            continue;
        };
        for part in content {
            match part.get("type").and_then(Value::as_str) {
                Some("output_text") => {
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        text.push_str(t);
                    }
                }
                Some("refusal") => {
                    if let Some(r) = part.get("refusal").and_then(Value::as_str) {
                        refusal.push_str(r);
                    }
                }
                _ => {}
            }
        }
    }
    (text, refusal)
}

fn is_reasoning_summary_400(err: &AiError) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("400") && msg.contains("reasoning.summary")
}

pub(crate) struct OpenAiWire {
    url: String,
    api_key: String,
    auth: HeaderValue,
    model: String,
    system: String,
    effort: Option<&'static str>,
    include_reasoning_summary: bool,
    tools: Option<Value>,
    input: Vec<Value>,
    // Per-round streaming state:
    text: String,
    refusal_text: String,
    terminal: Option<Reply>,
}

impl OpenAiWire {
    pub(crate) fn new(
        base_url: &str,
        api_key: &str,
        model: &str,
        effort: Option<&str>,
        system: &str,
        messages: &[RoleMessage],
        session: Option<&ScreeningToolSession>,
    ) -> Result<Self, AiError> {
        let trimmed_key = validate_api_key(api_key)?;
        let auth = build_auth_header(&trimmed_key)?;
        Ok(Self {
            url: responses_url(base_url),
            api_key: trimmed_key,
            auth,
            model: model.to_string(),
            system: system.to_string(),
            effort: normalize_effort(effort),
            include_reasoning_summary: true,
            tools: session.map(build_tools),
            input: build_input(messages),
            text: String::new(),
            refusal_text: String::new(),
            terminal: None,
        })
    }

    fn reset_round_state(&mut self) {
        self.text.clear();
        self.refusal_text.clear();
        self.terminal = None;
    }

    fn disable_reasoning_summary(&mut self) {
        self.include_reasoning_summary = false;
        self.reset_round_state();
    }

    fn request_body(&self) -> Value {
        let mut body = json!({
            "model": self.model,
            "instructions": self.system,
            "input": self.input,
            "store": false,
            "stream": true,
        });
        if let Some(ref tools) = self.tools {
            body["tools"] = tools.clone();
        }
        let mut reasoning = serde_json::Map::new();
        if let Some(effort) = self.effort {
            reasoning.insert("effort".into(), json!(effort));
        }
        if self.include_reasoning_summary {
            reasoning.insert("summary".into(), json!("auto"));
        }
        if !reasoning.is_empty() {
            body["reasoning"] = Value::Object(reasoning);
        }
        body
    }

    fn build_terminal_reply(&self, response: &Value, incomplete: bool) -> Reply {
        let raw = response
            .get("output")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let output_items = raw.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let (fallback_text, fallback_refusal) = extract_output_text_and_refusal(output_items);

        let text = if self.text.is_empty() {
            fallback_text
        } else {
            self.text.clone()
        };
        let refusal = if self.refusal_text.is_empty() {
            fallback_refusal
        } else {
            self.refusal_text.clone()
        };

        let calls: Vec<ToolCall> = output_items
            .iter()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some("function_call"))
            .map(parse_function_call)
            .collect();

        let tokens = parse_usage(&response["usage"]);

        let stop = if incomplete {
            match response
                .pointer("/incomplete_details/reason")
                .and_then(Value::as_str)
            {
                Some("content_filter") => {
                    Stop::Refused(Some("Response stopped by content filter.".into()))
                }
                _ => Stop::Truncated,
            }
        } else if !calls.is_empty() {
            Stop::ToolCalls
        } else if !refusal.is_empty() {
            Stop::Refused(Some(truncate_chars(&refusal, MAX_ERROR_DETAIL_CHARS)))
        } else {
            Stop::Done
        };

        Reply {
            text,
            calls,
            tokens,
            stop,
            raw,
        }
    }
}

impl Wire for OpenAiWire {
    fn request(&self, http: &reqwest::Client, _tools: Option<&Value>) -> reqwest::RequestBuilder {
        http.post(&self.url)
            .header(AUTHORIZATION, self.auth.clone())
            .json(&self.request_body())
    }

    fn secret(&self) -> Option<&str> {
        Some(&self.api_key)
    }

    fn on_event(
        &mut self,
        event: SseEvent,
        out: &mut dyn FnMut(StreamEvent),
    ) -> Result<(), AiError> {
        let data = event.data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(());
        }
        let payload: Value = serde_json::from_str(data)
            .map_err(|e| AiError::Protocol(format!("parse OpenAI SSE event: {e}")))?;

        let kind = event
            .event
            .as_deref()
            .or_else(|| payload.get("type").and_then(Value::as_str))
            .unwrap_or("");

        match kind {
            "response.output_text.delta" => {
                if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.text.push_str(delta);
                    out(StreamEvent::TextDelta {
                        text: delta.to_string(),
                    });
                }
            }
            "response.reasoning_summary_text.delta" => {
                if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    out(StreamEvent::ThinkingDelta {
                        text: delta.to_string(),
                    });
                }
            }
            "response.refusal.delta" => {
                if let Some(delta) = payload.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.refusal_text.push_str(delta);
                }
            }
            "response.completed" => {
                let response = payload.get("response").unwrap_or(&payload);
                self.terminal = Some(self.build_terminal_reply(response, false));
            }
            "response.incomplete" => {
                let response = payload.get("response").unwrap_or(&payload);
                self.terminal = Some(self.build_terminal_reply(response, true));
            }
            "response.failed" => {
                let err_val = payload
                    .pointer("/response/error")
                    .or_else(|| payload.get("error"))
                    .unwrap_or(&Value::Null);
                let detail = format_error_detail(err_val);
                return Err(AiError::Http(format!("OpenAI response failed: {detail}")));
            }
            "error" => {
                let err_val = payload
                    .get("error")
                    .or_else(|| payload.get("message"))
                    .unwrap_or(&payload);
                let detail = format_error_detail(err_val);
                return Err(AiError::Http(format!("OpenAI stream error: {detail}")));
            }
            _ => {}
        }

        Ok(())
    }

    fn finish(&mut self) -> Result<Reply, AiError> {
        let terminal = self.terminal.take();
        self.reset_round_state();
        terminal.ok_or_else(|| {
            AiError::Protocol("OpenAI response stream ended without a terminal event.".into())
        })
    }

    fn append(&mut self, reply: &Reply, results: &[(ToolCall, Value)]) {
        if let Some(items) = reply.raw.as_array() {
            for item in items {
                self.input.push(item.clone());
            }
        }
        for (call, payload) in results {
            self.input.push(json!({
                "type": "function_call_output",
                "call_id": call.id,
                "output": payload.to_string(),
            }));
        }
    }
}

pub(crate) async fn run(
    api_key: &str,
    effort: Option<&str>,
    system: &str,
    messages: &[RoleMessage],
    turn: ApiTurn<'_>,
) -> Result<ApiOutput, AiError> {
    let mut wire = OpenAiWire::new(
        turn.base_url,
        api_key,
        turn.model,
        effort,
        system,
        messages,
        turn.session,
    )?;
    let retry_turn = ApiTurn {
        kind: turn.kind,
        model: turn.model,
        base_url: turn.base_url,
        session: turn.session,
        events: turn.events,
        stream: turn.stream,
        max_tool_rounds: turn.max_tool_rounds,
    };
    match api_loop::run(&mut wire, turn).await {
        Ok(out) => Ok(out),
        Err(err) if wire.include_reasoning_summary && is_reasoning_summary_400(&err) => {
            wire.disable_reasoning_summary();
            api_loop::run(&mut wire, retry_turn).await
        }
        Err(err) => Err(err),
    }
}

pub(crate) async fn verify_key(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<(), ApiKeyError> {
    let auth = build_auth_header(api_key).map_err(|_| ApiKeyError::InvalidKey)?;
    let resp = http
        .get(models_url(base_url))
        .header(AUTHORIZATION, auth)
        .timeout(VERIFY_TIMEOUT)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                ApiKeyError::Timeout
            } else {
                ApiKeyError::Network(e.without_url().to_string())
            }
        })?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    match status.as_u16() {
        401 => Err(ApiKeyError::InvalidKey),
        403 => Err(ApiKeyError::NoPermission),
        code => Err(ApiKeyError::Network(format!("HTTP {code}"))),
    }
}

pub(crate) async fn discover_models(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<Vec<ModelInfo>, AiError> {
    let auth = build_auth_header(api_key)?;
    let resp = http
        .get(models_url(base_url))
        .header(AUTHORIZATION, auth)
        .send()
        .await
        .map_err(|e| AiError::Http(e.without_url().to_string()))?;
    let status = resp.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(AiError::AuthRequired(
            "OpenAI API".into(),
            AUTH_REJECTED_MSG.into(),
        ));
    }
    if !status.is_success() {
        return Err(AiError::Http(format!(
            "OpenAI models request failed: HTTP {}",
            status.as_u16()
        )));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| AiError::Protocol(format!("parse OpenAI models response: {e}")))?;
    Ok(intersect_curated_models(&body))
}

fn intersect_curated_models(body: &Value) -> Vec<ModelInfo> {
    let live_ids: HashSet<&str> = body
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("id").and_then(Value::as_str))
        .collect();
    api_catalog::model_specs(ProviderKind::OpenAiApi)
        .iter()
        .copied()
        .filter(|spec| live_ids.contains(spec.id))
        .map(api_catalog::ModelSpec::to_model_info)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::get;
    use axum::Json;
    use tokio::net::TcpListener;

    use super::*;

    async fn serve_models(
        status: StatusCode,
        body: Value,
        expected_key: &'static str,
    ) -> String {
        let state = Arc::new((status, body, expected_key));
        let app = Router::new()
            .route(
                "/v1/models",
                get(
                    |State(state): State<Arc<(StatusCode, Value, &'static str)>>,
                     headers: HeaderMap| async move {
                        let auth = headers
                            .get(AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        assert_eq!(auth, format!("Bearer {}", state.2));
                        (state.0, Json(state.1.clone()))
                    },
                ),
            )
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn verify_key_maps_statuses_without_leaking_body() {
        let http = reqwest::Client::new();
        let secret = "sk-super-secret-12345";

        let ok_url = serve_models(StatusCode::OK, json!({ "data": [] }), secret).await;
        assert_eq!(verify_key(&http, &ok_url, secret).await, Ok(()));

        let bad_url = serve_models(
            StatusCode::UNAUTHORIZED,
            json!({ "error": { "message": format!("Incorrect API key provided: {secret}") } }),
            secret,
        )
        .await;
        let err = verify_key(&http, &bad_url, secret).await.unwrap_err();
        assert_eq!(err, ApiKeyError::InvalidKey);
        assert!(!err.to_string().contains(secret));

        let forbidden_url = serve_models(StatusCode::FORBIDDEN, json!({}), secret).await;
        assert_eq!(
            verify_key(&http, &forbidden_url, secret).await,
            Err(ApiKeyError::NoPermission)
        );

        let limited_url = serve_models(StatusCode::TOO_MANY_REQUESTS, json!({}), secret).await;
        assert!(matches!(
            verify_key(&http, &limited_url, secret).await,
            Err(ApiKeyError::Network(msg)) if msg.contains("429")
        ));

        let err_url = serve_models(StatusCode::INTERNAL_SERVER_ERROR, json!({}), secret).await;
        assert!(matches!(
            verify_key(&http, &err_url, secret).await,
            Err(ApiKeyError::Network(msg)) if msg.contains("500")
        ));
    }

    #[tokio::test]
    async fn discover_models_intersects_curated_catalog() {
        let http = reqwest::Client::new();
        let url = serve_models(
            StatusCode::OK,
            json!({
                "data": [
                    { "id": "gpt-unknown-preview" },
                    { "id": "gpt-6.2-sol" },
                    { "id": "gpt-6-luna" }
                ]
            }),
            "sk-test",
        )
        .await;
        let models = discover_models(&http, &url, "sk-test").await.unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["gpt-6-luna", "gpt-6.2-sol"]);
        assert!(models.iter().all(|m| m.price.is_some()));
    }

    #[test]
    fn wire_preserves_raw_output_and_appends_function_call_outputs() {
        let msgs = vec![RoleMessage {
            role: ChatRole::User,
            text: "Hello".into(),
            images_png: vec![vec![1, 2, 3]],
        }];
        let mut wire = OpenAiWire::new(
            "http://127.0.0.1:1234",
            "sk-secret",
            "gpt-6.2-sol",
            Some("high"),
            "sys",
            &msgs,
            None,
        )
        .unwrap();

        let body = wire.request_body();
        assert_eq!(body["store"], false);
        assert_eq!(body["stream"], true);
        assert_eq!(body["instructions"], "sys");
        assert_eq!(body["reasoning"], json!({ "effort": "high", "summary": "auto" }));
        assert_eq!(
            body["input"][0]["content"][1]["image_url"],
            "data:image/png;base64,AQID"
        );

        let mut events = Vec::new();
        wire.on_event(
            SseEvent {
                event: Some("response.reasoning_summary_text.delta".into()),
                data: json!({ "delta": "thinking..." }).to_string(),
            },
            &mut |e| events.push(e),
        )
        .unwrap();
        wire.on_event(
            SseEvent {
                event: Some("response.output_text.delta".into()),
                data: json!({ "delta": "Working." }).to_string(),
            },
            &mut |e| events.push(e),
        )
        .unwrap();
        let raw_output = json!([
            { "type": "reasoning", "id": "rs_1", "encrypted_content": "ENC_BLOB", "summary": [] },
            { "type": "message", "id": "msg_1", "role": "assistant", "phase": "commentary", "content": [{ "type": "output_text", "text": "Working." }] },
            { "type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "cite", "arguments": "{\"chunk_id\":\"p1_c1\",\"quote\":\"hi\"}" }
        ]);
        wire.on_event(
            SseEvent {
                event: Some("response.completed".into()),
                data: json!({
                    "response": {
                        "output": raw_output,
                        "usage": {
                            "input_tokens": 300_000,
                            "input_tokens_details": {
                                "cached_tokens": 50_000,
                                "cache_write_tokens": 10_000
                            },
                            "output_tokens": 200
                        }
                    }
                })
                .to_string(),
            },
            &mut |e| events.push(e),
        )
        .unwrap();

        let reply = wire.finish().unwrap();
        assert_eq!(reply.stop, Stop::ToolCalls);
        assert_eq!(reply.text, "Working.");
        assert_eq!(reply.raw, raw_output);
        assert_eq!(
            reply.tokens,
            Tokens {
                input: 300_000,
                cache_read: 50_000,
                cache_write: 10_000,
                output: 200,
            }
        );
        assert_eq!(reply.calls.len(), 1);
        assert_eq!(reply.calls[0].id, "call_1");
        assert!(reply.calls[0].args.is_ok());
        assert!(matches!(events[0], StreamEvent::ThinkingDelta { .. }));
        assert!(matches!(events[1], StreamEvent::TextDelta { .. }));

        wire.append(&reply, &[(reply.calls[0].clone(), json!({ "ok": true }))]);
        assert_eq!(wire.input[1], raw_output[0]);
        assert_eq!(wire.input[2], raw_output[1]);
        assert_eq!(wire.input[3], raw_output[2]);
        assert_eq!(
            wire.input[4],
            json!({
                "type": "function_call_output",
                "call_id": "call_1",
                "output": "{\"ok\":true}"
            })
        );
    }

    #[test]
    fn malformed_args_stay_error_and_missing_terminal_fails() {
        let mut wire = OpenAiWire::new(
            "http://127.0.0.1:1234",
            "sk-secret",
            "gpt-6-luna",
            None,
            "sys",
            &[],
            None,
        )
        .unwrap();
        assert!(wire.finish().is_err());

        wire.on_event(
            SseEvent {
                event: Some("response.completed".into()),
                data: json!({
                    "response": {
                        "output": [
                            { "type": "function_call", "call_id": "c1", "name": "cite", "arguments": "{not json" }
                        ],
                        "usage": {}
                    }
                })
                .to_string(),
            },
            &mut |_| {},
        )
        .unwrap();
        let reply = wire.finish().unwrap();
        assert_eq!(reply.stop, Stop::ToolCalls);
        assert!(reply.calls[0].args.is_err());
    }

    #[test]
    fn incomplete_and_refusal_map_properly() {
        let mut wire = OpenAiWire::new(
            "http://127.0.0.1:1234",
            "sk-secret",
            "gpt-6-luna",
            None,
            "sys",
            &[],
            None,
        )
        .unwrap();
        wire.on_event(
            SseEvent {
                event: Some("response.incomplete".into()),
                data: json!({
                    "response": {
                        "incomplete_details": { "reason": "max_output_tokens" },
                        "output": [],
                        "usage": { "input_tokens": 10, "output_tokens": 20 }
                    }
                })
                .to_string(),
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(wire.finish().unwrap().stop, Stop::Truncated);

        wire.on_event(
            SseEvent {
                event: Some("response.refusal.delta".into()),
                data: json!({ "delta": "Cannot comply." }).to_string(),
            },
            &mut |_| {},
        )
        .unwrap();
        wire.on_event(
            SseEvent {
                event: Some("response.completed".into()),
                data: json!({ "response": { "output": [], "usage": {} } }).to_string(),
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(
            wire.finish().unwrap().stop,
            Stop::Refused(Some("Cannot comply.".into()))
        );
    }
}
