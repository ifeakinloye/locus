//! Gemini `streamGenerateContent` API wire implementation.
//!
//! Uses `x-goog-api-key` header authentication (never `?key=`), `parametersJsonSchema`
//! on function declarations, and preserves every received model part verbatim and in
//! order so mandatory `thoughtSignature` values survive multi-round tool turns.

use std::collections::HashSet;
use std::time::Duration;

use base64::Engine as _;
use locus_core::ChatRole;
use reqwest::header::HeaderValue;
use serde_json::{Value, json};

use crate::api_catalog;
use crate::api_loop::{self, ApiOutput, ApiTurn, Reply, SseEvent, Stop, Tokens, ToolCall, Wire};
use crate::auth::{ApiKeyError, validate_api_key};
use crate::models::ModelInfo;
use crate::orchestrator::RoleMessage;
use crate::tools::ScreeningToolSession;
use crate::{AiError, ProviderKind, StreamEvent, normalize_effort};

pub(crate) const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com";
const API_KEY_HEADER: &str = "x-goog-api-key";
const MAX_OUTPUT_TOKENS: u32 = 65_536;
const MAX_ERROR_DETAIL_CHARS: usize = 300;
const AUTH_REJECTED_MSG: &str = "The API key was rejected.";
const VERIFY_TIMEOUT: Duration = Duration::from_secs(15);

fn validate_model_id(model: &str) -> Result<&str, AiError> {
    let trimmed = model.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(AiError::Protocol(
            "Gemini model id contains invalid characters.".into(),
        ));
    }
    Ok(trimmed)
}

fn stream_url(base_url: &str, model: &str) -> Result<String, AiError> {
    let model = validate_model_id(model)?;
    Ok(format!(
        "{}/v1beta/models/{model}:streamGenerateContent?alt=sse",
        base_url.trim_end_matches('/')
    ))
}

fn models_url(base_url: &str) -> String {
    format!(
        "{}/v1beta/models?pageSize=1000",
        base_url.trim_end_matches('/')
    )
}

fn build_auth_header(api_key: &str) -> Result<HeaderValue, AiError> {
    let trimmed = validate_api_key(api_key)?;
    let mut header = HeaderValue::from_str(&trimmed)
        .map_err(|_| AiError::Protocol("API key contains invalid characters.".into()))?;
    header.set_sensitive(true);
    Ok(header)
}

fn thinking_level(model: &str, effort: Option<&str>) -> Option<&'static str> {
    let max_is_xhigh = api_catalog::model_spec(ProviderKind::GeminiApi, model)
        .is_some_and(|spec| spec.max_is_xhigh);
    match normalize_effort(effort)? {
        "low" => Some("LOW"),
        "medium" => Some("MEDIUM"),
        "high" => Some("HIGH"),
        "max" if max_is_xhigh => Some("XHIGH"),
        "max" => Some("HIGH"),
        _ => None,
    }
}

fn build_tools(session: &ScreeningToolSession) -> Value {
    let declarations: Vec<Value> = session
        .tool_specs()
        .into_iter()
        .map(|(name, description, schema)| {
            json!({
                "name": name,
                "description": description,
                "parametersJsonSchema": schema,
            })
        })
        .collect();
    json!([{ "functionDeclarations": declarations }])
}

fn build_contents(messages: &[RoleMessage]) -> Vec<Value> {
    messages
        .iter()
        .map(|msg| {
            let role = match msg.role {
                ChatRole::User => "user",
                ChatRole::Assistant => "model",
            };
            let mut parts = Vec::new();
            if !msg.text.is_empty() {
                parts.push(json!({ "text": msg.text }));
            }
            for png in &msg.images_png {
                let b64 = base64::engine::general_purpose::STANDARD.encode(png);
                parts.push(json!({
                    "inlineData": {
                        "mimeType": "image/png",
                        "data": b64,
                    }
                }));
            }
            if parts.is_empty() {
                parts.push(json!({ "text": "" }));
            }
            json!({ "role": role, "parts": parts })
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
        let status = obj.get("status").and_then(Value::as_str);
        let msg = obj.get("message").and_then(Value::as_str);
        match (status, msg) {
            (Some(s), Some(m)) if !s.is_empty() && !m.is_empty() => {
                truncate_chars(&format!("{s}: {m}"), MAX_ERROR_DETAIL_CHARS)
            }
            (_, Some(m)) if !m.is_empty() => truncate_chars(m, MAX_ERROR_DETAIL_CHARS),
            (Some(s), _) if !s.is_empty() => truncate_chars(s, MAX_ERROR_DETAIL_CHARS),
            _ => truncate_chars(&value.to_string(), MAX_ERROR_DETAIL_CHARS),
        }
    } else if let Some(s) = value.as_str() {
        truncate_chars(s, MAX_ERROR_DETAIL_CHARS)
    } else {
        truncate_chars(&value.to_string(), MAX_ERROR_DETAIL_CHARS)
    }
}

fn body_has_api_key_invalid(body: &str) -> bool {
    if let Ok(parsed) = serde_json::from_str::<Value>(body) {
        if parsed
            .pointer("/error/details")
            .and_then(Value::as_array)
            .is_some_and(|details| {
                details.iter().any(|d| {
                    d.get("reason").and_then(Value::as_str) == Some("API_KEY_INVALID")
                })
            })
        {
            return true;
        }
    }
    body.contains("API_KEY_INVALID")
}

fn parse_usage(usage: &Value) -> Tokens {
    let input = usage["promptTokenCount"].as_u64().unwrap_or(0);
    let cache_read = usage["cachedContentTokenCount"].as_u64().unwrap_or(0);
    let candidates = usage["candidatesTokenCount"].as_u64().unwrap_or(0);
    let thoughts = usage["thoughtsTokenCount"].as_u64().unwrap_or(0);
    Tokens {
        input,
        cache_read,
        cache_write: 0,
        output: candidates.saturating_add(thoughts),
    }
}

fn parse_function_call(fc: &Value) -> ToolCall {
    let id = fc
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let name = fc
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let args = match fc.get("args") {
        Some(Value::String(raw)) => serde_json::from_str::<Value>(raw).map_err(|e| e.to_string()),
        Some(other) => Ok(other.clone()),
        None => Err("functionCall missing args field".into()),
    };
    ToolCall { id, name, args }
}

pub(crate) struct GeminiWire {
    url: String,
    api_key: String,
    auth: HeaderValue,
    system: String,
    thinking_level: Option<&'static str>,
    tools: Option<Value>,
    contents: Vec<Value>,
    // Per-round streaming state:
    raw_parts: Vec<Value>,
    text: String,
    calls: Vec<ToolCall>,
    tokens: Tokens,
    finish_reason: Option<String>,
    block_reason: Option<String>,
}

impl GeminiWire {
    pub(crate) fn new(
        base_url: &str,
        api_key: &str,
        model: &str,
        effort: Option<&str>,
        system: &str,
        messages: &[RoleMessage],
        session: Option<&ScreeningToolSession>,
    ) -> Result<Self, AiError> {
        let url = stream_url(base_url, model)?;
        let trimmed_key = validate_api_key(api_key)?;
        let auth = build_auth_header(&trimmed_key)?;
        Ok(Self {
            url,
            api_key: trimmed_key,
            auth,
            system: system.to_string(),
            thinking_level: thinking_level(model, effort),
            tools: session.map(build_tools),
            contents: build_contents(messages),
            raw_parts: Vec::new(),
            text: String::new(),
            calls: Vec::new(),
            tokens: Tokens::default(),
            finish_reason: None,
            block_reason: None,
        })
    }

    fn request_body(&self) -> Value {
        let mut thinking_config = json!({ "includeThoughts": true });
        if let Some(level) = self.thinking_level {
            thinking_config["thinkingLevel"] = json!(level);
        }
        let mut body = json!({
            "contents": self.contents,
            "generationConfig": {
                "maxOutputTokens": MAX_OUTPUT_TOKENS,
                "thinkingConfig": thinking_config,
            },
        });
        if !self.system.is_empty() {
            body["systemInstruction"] = json!({
                "parts": [{ "text": self.system }]
            });
        }
        if let Some(ref tools) = self.tools {
            body["tools"] = tools.clone();
        }
        body
    }
}

impl Wire for GeminiWire {
    fn request(&self, http: &reqwest::Client, _tools: Option<&Value>) -> reqwest::RequestBuilder {
        http.post(&self.url)
            .header(API_KEY_HEADER, self.auth.clone())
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
            .map_err(|e| AiError::Protocol(format!("parse Gemini SSE event: {e}")))?;

        if let Some(err) = payload.get("error").filter(|v| !v.is_null()) {
            let detail = format_error_detail(err);
            return Err(AiError::Http(format!("Gemini stream error: {detail}")));
        }

        if let Some(usage) = payload.get("usageMetadata").filter(|v| v.is_object()) {
            self.tokens = parse_usage(usage);
        }

        if let Some(reason) = payload
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
            && !reason.is_empty()
            && reason != "BLOCK_REASON_UNSPECIFIED"
        {
            self.block_reason = Some(reason.to_string());
        }

        if let Some(candidate) = payload.pointer("/candidates/0") {
            if let Some(parts) = candidate.pointer("/content/parts").and_then(Value::as_array) {
                for part in parts {
                    // Preserve every part unmodified and in order (including empty parts with
                    // `thoughtSignature`).
                    self.raw_parts.push(part.clone());

                    if let Some(text) = part.get("text").and_then(Value::as_str)
                        && !text.is_empty()
                    {
                        if part.get("thought").and_then(Value::as_bool).unwrap_or(false) {
                            out(StreamEvent::ThinkingDelta {
                                text: text.to_string(),
                            });
                        } else {
                            self.text.push_str(text);
                            out(StreamEvent::TextDelta {
                                text: text.to_string(),
                            });
                        }
                    }

                    if let Some(fc) = part.get("functionCall").filter(|v| v.is_object()) {
                        self.calls.push(parse_function_call(fc));
                    }
                }
            }

            if let Some(reason) = candidate.get("finishReason").and_then(Value::as_str)
                && !reason.is_empty()
            {
                self.finish_reason = Some(reason.to_string());
            }
        }

        Ok(())
    }

    fn finish(&mut self) -> Result<Reply, AiError> {
        let raw_parts = std::mem::take(&mut self.raw_parts);
        let text = std::mem::take(&mut self.text);
        let calls = std::mem::take(&mut self.calls);
        let tokens = std::mem::take(&mut self.tokens);
        let finish_reason = self.finish_reason.take();
        let block_reason = self.block_reason.take();

        let stop = match finish_reason.as_deref() {
            None => {
                if let Some(block) = block_reason {
                    Stop::Refused(Some(format!("Prompt blocked: {block}")))
                } else {
                    return Err(AiError::Protocol(
                        "Gemini response stream ended without a finishReason.".into(),
                    ));
                }
            }
            Some("STOP") => {
                if !calls.is_empty() {
                    Stop::ToolCalls
                } else if let Some(block) = block_reason {
                    Stop::Refused(Some(format!("Prompt blocked: {block}")))
                } else {
                    Stop::Done
                }
            }
            Some("MAX_TOKENS") => Stop::Truncated,
            Some(
                reason @ ("SAFETY"
                | "RECITATION"
                | "PROHIBITED_CONTENT"
                | "BLOCKLIST"
                | "SPII"
                | "IMAGE_SAFETY"
                | "IMAGE_PROHIBITED_CONTENT"
                | "IMAGE_RECITATION"),
            ) => Stop::Refused(Some(format!("Gemini refused response ({reason})."))),
            Some(
                reason @ ("MALFORMED_FUNCTION_CALL" | "MISSING_THOUGHT_SIGNATURE" | "CONTINUATION"),
            ) => {
                return Err(AiError::Protocol(format!(
                    "Gemini finished with {reason}."
                )));
            }
            Some("FINISH_REASON_UNSPECIFIED") if !calls.is_empty() => Stop::ToolCalls,
            Some(other) => Stop::Other(other.to_string()),
        };

        Ok(Reply {
            text,
            calls,
            tokens,
            stop,
            raw: Value::Array(raw_parts),
        })
    }

    fn append(&mut self, reply: &Reply, results: &[(ToolCall, Value)]) {
        let model_parts = reply.raw.as_array().cloned().unwrap_or_default();
        self.contents.push(json!({
            "role": "model",
            "parts": model_parts,
        }));
        if !results.is_empty() {
            let response_parts: Vec<Value> = results
                .iter()
                .map(|(call, payload)| {
                    let mut fr = serde_json::Map::new();
                    if !call.id.is_empty() {
                        fr.insert("id".into(), json!(call.id));
                    }
                    fr.insert("name".into(), json!(call.name));
                    let response_obj = if payload.is_object() {
                        payload.clone()
                    } else {
                        json!({ "result": payload })
                    };
                    fr.insert("response".into(), response_obj);
                    json!({ "functionResponse": Value::Object(fr) })
                })
                .collect();
            self.contents.push(json!({
                "role": "user",
                "parts": response_parts,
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
    let mut wire = GeminiWire::new(
        turn.base_url,
        api_key,
        turn.model,
        effort,
        system,
        messages,
        turn.session,
    )?;
    api_loop::run(&mut wire, turn).await
}

pub(crate) async fn verify_key(
    http: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<(), ApiKeyError> {
    let auth = build_auth_header(api_key).map_err(|_| ApiKeyError::InvalidKey)?;
    let resp = http
        .get(models_url(base_url))
        .header(API_KEY_HEADER, auth)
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
        400 => {
            let body = resp.text().await.unwrap_or_default();
            if body_has_api_key_invalid(&body) {
                Err(ApiKeyError::InvalidKey)
            } else {
                Err(ApiKeyError::Network("HTTP 400".into()))
            }
        }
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
        .header(API_KEY_HEADER, auth)
        .send()
        .await
        .map_err(|e| AiError::Http(e.without_url().to_string()))?;
    let status = resp.status();
    match status.as_u16() {
        200..=299 => {}
        400 => {
            let body = resp.text().await.unwrap_or_default();
            if body_has_api_key_invalid(&body) {
                return Err(AiError::AuthRequired(
                    "Gemini API".into(),
                    AUTH_REJECTED_MSG.into(),
                ));
            }
            return Err(AiError::Http("Gemini models request failed: HTTP 400".into()));
        }
        401 | 403 => {
            return Err(AiError::AuthRequired(
                "Gemini API".into(),
                AUTH_REJECTED_MSG.into(),
            ));
        }
        code => {
            return Err(AiError::Http(format!(
                "Gemini models request failed: HTTP {code}"
            )));
        }
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| AiError::Protocol(format!("parse Gemini models response: {e}")))?;
    Ok(intersect_curated_models(&body))
}

fn intersect_curated_models(body: &Value) -> Vec<ModelInfo> {
    let live_ids: HashSet<&str> = body
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .map(|name| name.strip_prefix("models/").unwrap_or(name))
        .collect();
    api_catalog::model_specs(ProviderKind::GeminiApi)
        .iter()
        .copied()
        .filter(|spec| live_ids.contains(spec.id))
        .map(api_catalog::ModelSpec::to_model_info)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Json;
    use axum::Router;
    use axum::extract::{OriginalUri, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::get;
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
                "/v1beta/models",
                get(
                    |State(state): State<Arc<(StatusCode, Value, &'static str)>>,
                     headers: HeaderMap,
                     uri: OriginalUri| async move {
                        assert!(!uri.to_string().contains("key="));
                        assert!(!uri.to_string().contains(state.2));
                        let key = headers
                            .get(API_KEY_HEADER)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("");
                        assert_eq!(key, state.2);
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
    async fn verify_key_handles_gemini_400_api_key_invalid_and_headers() {
        let http = reqwest::Client::new();
        let secret = "AIza-fake-test-key";

        let ok_url = serve_models(StatusCode::OK, json!({ "models": [] }), secret).await;
        assert_eq!(verify_key(&http, &ok_url, secret).await, Ok(()));

        let invalid_400 = serve_models(
            StatusCode::BAD_REQUEST,
            json!({
                "error": {
                    "code": 400,
                    "message": format!("API key not valid: {secret}"),
                    "status": "INVALID_ARGUMENT",
                    "details": [{
                        "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                        "reason": "API_KEY_INVALID"
                    }]
                }
            }),
            secret,
        )
        .await;
        let err = verify_key(&http, &invalid_400, secret).await.unwrap_err();
        assert_eq!(err, ApiKeyError::InvalidKey);
        assert!(!err.to_string().contains(secret));

        let other_400 = serve_models(
            StatusCode::BAD_REQUEST,
            json!({ "error": { "code": 400, "message": "Bad pageSize" } }),
            secret,
        )
        .await;
        assert_eq!(
            verify_key(&http, &other_400, secret).await,
            Err(ApiKeyError::Network("HTTP 400".into()))
        );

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
    }

    #[tokio::test]
    async fn discover_models_strips_prefix_and_intersects_catalog() {
        let http = reqwest::Client::new();
        let url = serve_models(
            StatusCode::OK,
            json!({
                "models": [
                    { "name": "models/gemini-unlisted" },
                    { "name": "models/gemini-4-neon" },
                    { "name": "models/gemini-helium" }
                ]
            }),
            "AIza-test",
        )
        .await;
        let models = discover_models(&http, &url, "AIza-test").await.unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["gemini-helium", "gemini-4-neon"]);
        assert!(models.iter().all(|m| m.price.is_some()));
    }

    #[test]
    fn model_id_validation_rejects_path_traversal_and_query_injection() {
        assert!(validate_model_id("gemini-helium").is_ok());
        assert!(validate_model_id("gemini-3.5-flash-lite").is_ok());
        assert!(validate_model_id("gemini_4-test.1").is_ok());
        assert!(validate_model_id("").is_err());
        assert!(validate_model_id("../other").is_err());
        assert!(validate_model_id("gemini?key=abc").is_err());
        assert!(validate_model_id("gemini/evil").is_err());
    }

    #[test]
    fn thinking_level_maps_xhigh_only_for_supported_models() {
        assert_eq!(thinking_level("gemini-helium", Some("low")), Some("LOW"));
        assert_eq!(
            thinking_level("gemini-helium", Some("medium")),
            Some("MEDIUM")
        );
        assert_eq!(thinking_level("gemini-helium", Some("high")), Some("HIGH"));
        assert_eq!(thinking_level("gemini-helium", Some("max")), Some("XHIGH"));
        assert_eq!(thinking_level("gemini-4-neon", Some("max")), Some("XHIGH"));
        assert_eq!(thinking_level("gemini-4-carbon", Some("max")), Some("HIGH"));
        assert_eq!(
            thinking_level("gemini-3.5-flash-lite", Some("max")),
            Some("HIGH")
        );
        assert_eq!(thinking_level("gemini-helium", None), None);
    }

    #[test]
    fn wire_preserves_thought_signatures_and_batches_function_responses() {
        let msgs = vec![RoleMessage {
            role: ChatRole::User,
            text: "Screen this".into(),
            images_png: vec![vec![9, 8, 7]],
        }];
        let mut wire = GeminiWire::new(
            "http://127.0.0.1:1234",
            "AIza-key",
            "gemini-helium",
            Some("max"),
            "system prompt",
            &msgs,
            None,
        )
        .unwrap();

        let body = wire.request_body();
        assert_eq!(body["systemInstruction"]["parts"][0]["text"], "system prompt");
        assert_eq!(body["generationConfig"]["maxOutputTokens"], 65_536);
        assert_eq!(
            body["generationConfig"]["thinkingConfig"],
            json!({ "thinkingLevel": "XHIGH", "includeThoughts": true })
        );
        assert!(
            body["generationConfig"]["thinkingConfig"]
                .get("thinkingBudget")
                .is_none()
        );
        assert_eq!(
            body["contents"][0]["parts"][1],
            json!({ "inlineData": { "mimeType": "image/png", "data": "CQgH" } })
        );

        let part_thought = json!({ "text": "Reasoning step", "thought": true });
        let part_empty_sig = json!({ "text": "", "thoughtSignature": "SIG_EMPTY" });
        let part_fc1 = json!({
            "functionCall": { "id": "fc1", "name": "cite", "args": { "chunk_id": "p1_c1", "quote": "a" } },
            "thoughtSignature": "SIG_FC1"
        });
        let part_fc2 = json!({
            "functionCall": { "name": "cite", "args": { "chunk_id": "p1_c1", "quote": "b" } }
        });

        let mut events = Vec::new();
        wire.on_event(
            SseEvent {
                event: None,
                data: json!({
                    "candidates": [{
                        "content": { "parts": [part_thought, part_empty_sig] }
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 100,
                        "cachedContentTokenCount": 20,
                        "candidatesTokenCount": 5,
                        "thoughtsTokenCount": 15
                    }
                })
                .to_string(),
            },
            &mut |e| events.push(e),
        )
        .unwrap();
        wire.on_event(
            SseEvent {
                event: None,
                data: json!({
                    "candidates": [{
                        "content": { "parts": [part_fc1, part_fc2] },
                        "finishReason": "STOP"
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 120,
                        "cachedContentTokenCount": 30,
                        "candidatesTokenCount": 10,
                        "thoughtsTokenCount": 25
                    }
                })
                .to_string(),
            },
            &mut |e| events.push(e),
        )
        .unwrap();

        let reply = wire.finish().unwrap();
        assert_eq!(reply.stop, Stop::ToolCalls);
        assert_eq!(
            reply.tokens,
            Tokens {
                input: 120,
                cache_read: 30,
                cache_write: 0,
                output: 35,
            }
        );
        assert_eq!(
            reply.raw,
            json!([part_thought, part_empty_sig, part_fc1, part_fc2])
        );
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], StreamEvent::ThinkingDelta { .. }));

        wire.append(
            &reply,
            &[
                (reply.calls[0].clone(), json!({ "ok": true, "idx": 1 })),
                (reply.calls[1].clone(), json!({ "ok": true, "idx": 2 })),
            ],
        );
        assert_eq!(wire.contents[1]["role"], "model");
        assert_eq!(
            wire.contents[1]["parts"],
            json!([part_thought, part_empty_sig, part_fc1, part_fc2])
        );
        assert_eq!(wire.contents[2]["role"], "user");
        assert_eq!(
            wire.contents[2]["parts"],
            json!([
                { "functionResponse": { "id": "fc1", "name": "cite", "response": { "ok": true, "idx": 1 } } },
                { "functionResponse": { "name": "cite", "response": { "ok": true, "idx": 2 } } }
            ])
        );
    }

    #[test]
    fn finish_reasons_and_block_reasons_map_properly() {
        let mut wire = GeminiWire::new(
            "http://127.0.0.1:1234",
            "AIza-key",
            "gemini-helium",
            None,
            "sys",
            &[],
            None,
        )
        .unwrap();
        assert!(wire.finish().is_err());

        wire.on_event(
            SseEvent {
                event: None,
                data: json!({ "candidates": [{ "finishReason": "MAX_TOKENS" }] }).to_string(),
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(wire.finish().unwrap().stop, Stop::Truncated);

        wire.on_event(
            SseEvent {
                event: None,
                data: json!({ "promptFeedback": { "blockReason": "SAFETY" } }).to_string(),
            },
            &mut |_| {},
        )
        .unwrap();
        assert!(matches!(wire.finish().unwrap().stop, Stop::Refused(_)));

        for bad in [
            "MALFORMED_FUNCTION_CALL",
            "MISSING_THOUGHT_SIGNATURE",
            "CONTINUATION",
        ] {
            wire.on_event(
                SseEvent {
                    event: None,
                    data: json!({ "candidates": [{ "finishReason": bad }] }).to_string(),
                },
                &mut |_| {},
            )
            .unwrap();
            assert!(wire.finish().is_err(), "{bad} should error");
        }
    }
}
