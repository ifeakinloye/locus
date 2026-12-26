//! Shared HTTP client, SSE streaming, retries, and tool loop for direct API providers
//! (Anthropic Messages, OpenAI Responses, Gemini `streamGenerateContent`).
//!
//! Step 0 froze the trait contract and shared types; Track 4A1 implements the loop,
//! HTTP safety rules, incremental SSE parser, and retry/error mapping.

use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::{StatusCode, Url};
use serde_json::{Value, json};

use crate::api_catalog;
use crate::tools::{ScreeningToolSession, tool_result_payload};
use crate::{AiError, EventSink, ProviderKind, StreamEvent, UsageMetrics, emit};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_PRE_STREAM_RETRIES: usize = 2;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(20);
const ERROR_DETAIL_MAX_CHARS: usize = 300;
const BASE_RETRY_BACKOFF_MS: u64 = 250;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tokens {
    /// Total input tokens (including cached reads and cache writes).
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Result<Value, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Done,
    ToolCalls,
    Truncated,
    Refused(Option<String>),
    Other(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reply {
    pub text: String,
    pub calls: Vec<ToolCall>,
    pub tokens: Tokens,
    pub stop: Stop,
    /// Raw provider-specific assistant output payload to replay verbatim in subsequent
    /// rounds (e.g., thinking signatures, encrypted reasoning, `thoughtSignature`).
    pub raw: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

pub(crate) struct ApiTurn<'a> {
    pub kind: ProviderKind,
    pub model: &'a str,
    pub base_url: &'a str,
    pub session: Option<&'a ScreeningToolSession>,
    pub events: Option<&'a EventSink>,
    pub stream: bool,
    pub max_tool_rounds: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ApiOutput {
    pub text: String,
    pub model: String,
    pub stop_reason: String,
    pub usage: UsageMetrics,
}

pub(crate) trait Wire {
    fn request(&self, http: &reqwest::Client, tools: Option<&Value>) -> reqwest::RequestBuilder;
    fn on_event(
        &mut self,
        event: SseEvent,
        out: &mut dyn FnMut(StreamEvent),
    ) -> Result<(), AiError>;
    /// Finalize the stream into a [`Reply`]. Must return an error if no terminal event was seen.
    fn finish(&mut self) -> Result<Reply, AiError>;
    /// Append the raw assistant reply first, then the tool results in order.
    fn append(&mut self, reply: &Reply, results: &[(ToolCall, Value)]);

    /// Optional API key to scrub from non-auth HTTP error bodies before surfacing them.
    fn secret(&self) -> Option<&str> {
        None
    }

    /// Optional server-reported model ID (e.g., from `message_start.message.model`).
    fn served_model(&self) -> Option<&str> {
        None
    }
}

/// Build the shared HTTP client for direct API providers.
///
/// Enforces HTTPS unless `base_url` explicitly targets loopback (`http://127.0.0.1` or
/// `http://localhost`) for mock tests, disables redirects, and sets a 10s connect timeout
/// and 180s read timeout so stalled SSE streams cannot hang indefinitely.
pub(crate) fn build_http_client(base_url: &str) -> Result<reqwest::Client, AiError> {
    let loopback = is_loopback_http(base_url);
    reqwest::Client::builder()
        .https_only(!loopback)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .map_err(|err| AiError::Http(err.without_url().to_string()))
}

fn is_loopback_http(base_url: &str) -> bool {
    let Ok(url) = Url::parse(base_url) else {
        return false;
    };
    url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
}

/// Build an HTTP header value marked sensitive so debug logs and tracing never print it.
pub(crate) fn sensitive_header_value(value: &str) -> Result<HeaderValue, AiError> {
    let mut header = HeaderValue::from_str(value)
        .map_err(|_| AiError::Protocol("API key contains invalid header characters.".into()))?;
    header.set_sensitive(true);
    Ok(header)
}

/// Scrub all occurrences of `secret` from `text`.
pub(crate) fn redact_secret(text: &str, secret: &str) -> String {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return text.to_string();
    }
    text.replace(trimmed, "[REDACTED]")
}

/// Normalize whitespace and cap error detail text to `max_chars` characters.
pub(crate) fn truncate_error_detail(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    let limit = max_chars.saturating_sub(1);
    let cut = normalized
        .char_indices()
        .nth(limit)
        .map_or(normalized.len(), |(idx, _)| idx);
    format!("{}…", normalized[..cut].trim_end())
}

pub(crate) fn provider_display_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::AnthropicApi => "Anthropic API",
        ProviderKind::OpenAiApi => "OpenAI API",
        ProviderKind::GeminiApi => "Gemini API",
        ProviderKind::OpenRouter => "OpenRouter",
        ProviderKind::Claude => "Claude",
        ProviderKind::Codex => "Codex",
        ProviderKind::Antigravity => "Antigravity",
        ProviderKind::Local => "Local",
    }
}

/// Drain all complete SSE frames from `buffer`, handling `\r\n` and `\n` line endings,
/// `event:` fields, and multi-line `data:` fields. Incomplete trailing bytes remain in `buffer`.
pub(crate) fn parse_sse_events(buffer: &mut Vec<u8>) -> Vec<SseEvent> {
    let mut events = Vec::new();
    while let Some((frame_end, next_start)) = find_sse_frame_end(buffer) {
        let frame_bytes = buffer[..frame_end].to_vec();
        buffer.drain(..next_start);
        if let Some(event) = parse_sse_frame(&frame_bytes) {
            events.push(event);
        }
    }
    events
}

fn find_sse_frame_end(buf: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < buf.len() {
        match buf[i] {
            b'\n' => {
                if i + 1 < buf.len() && buf[i + 1] == b'\n' {
                    return Some((i, i + 2));
                }
                if i + 2 < buf.len() && buf[i + 1] == b'\r' && buf[i + 2] == b'\n' {
                    return Some((i, i + 3));
                }
            }
            b'\r' if i + 1 < buf.len() && buf[i + 1] == b'\n' => {
                if i + 2 < buf.len() && buf[i + 2] == b'\n' {
                    return Some((i, i + 3));
                }
                if i + 3 < buf.len() && buf[i + 2] == b'\r' && buf[i + 3] == b'\n' {
                    return Some((i, i + 4));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_sse_frame(frame_bytes: &[u8]) -> Option<SseEvent> {
    let frame = String::from_utf8_lossy(frame_bytes);
    let mut event: Option<String> = None;
    let mut data = String::new();
    let mut has_data = false;

    for raw_line in frame.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        let (field, raw_value) = match line.split_once(':') {
            Some((field, rest)) => (field, rest.strip_prefix(' ').unwrap_or(rest)),
            None => (line, ""),
        };
        match field {
            "event" => event = Some(raw_value.to_string()),
            "data" => {
                if has_data {
                    data.push('\n');
                }
                data.push_str(raw_value);
                has_data = true;
            }
            _ => {}
        }
    }

    has_data.then_some(SseEvent { event, data })
}

fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = raw.parse::<u64>() {
        return Some(Duration::from_secs(seconds).min(MAX_RETRY_AFTER));
    }
    if let Ok(seconds) = raw.parse::<f64>()
        && seconds.is_finite()
        && seconds >= 0.0
    {
        return Some(Duration::from_secs_f64(seconds).min(MAX_RETRY_AFTER));
    }
    if let Ok(date) = DateTime::parse_from_rfc2822(raw) {
        let delta = date.signed_duration_since(Utc::now());
        return Some(delta.to_std().unwrap_or(Duration::ZERO).min(MAX_RETRY_AFTER));
    }
    None
}

fn is_retryable_status(status: StatusCode, body: &str) -> bool {
    // OpenAI returns 429 with `insufficient_quota` when the account is out of credit;
    // retrying cannot succeed.
    if body.contains("insufficient_quota") {
        return false;
    }
    matches!(status.as_u16(), 408 | 409 | 429 | 500..=599)
}

fn map_http_status_error(
    kind: ProviderKind,
    status: StatusCode,
    body: &str,
    secret: &str,
) -> AiError {
    let name = provider_display_name(kind);
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return AiError::AuthRequired(name.into(), "The API key was rejected.".into());
    }
    if kind == ProviderKind::GeminiApi
        && status == StatusCode::BAD_REQUEST
        && body.contains("API_KEY_INVALID")
    {
        return AiError::AuthRequired(name.into(), "The API key was rejected.".into());
    }
    let scrubbed = redact_secret(body, secret);
    let detail = truncate_error_detail(&scrubbed, ERROR_DETAIL_MAX_CHARS);
    if detail.is_empty() {
        AiError::Http(format!("{name} returned HTTP {}", status.as_u16()))
    } else {
        AiError::Http(format!("{name} returned HTTP {}: {detail}", status.as_u16()))
    }
}

fn build_tools_value(session: &ScreeningToolSession) -> Value {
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

async fn send_with_retries(
    wire: &impl Wire,
    http: &reqwest::Client,
    tools: Option<&Value>,
    kind: ProviderKind,
) -> Result<reqwest::Response, AiError> {
    let secret = wire.secret().unwrap_or("");
    let name = provider_display_name(kind);

    for attempt in 0..=MAX_PRE_STREAM_RETRIES {
        let backoff = Duration::from_millis(BASE_RETRY_BACKOFF_MS * (1u64 << attempt));
        let response = wire.request(http, tools).send().await;
        match response {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return Ok(resp);
                }
                let headers = resp.headers().clone();
                let body = resp.text().await.unwrap_or_default();
                if attempt < MAX_PRE_STREAM_RETRIES && is_retryable_status(status, &body) {
                    let delay = parse_retry_after(&headers)
                        .unwrap_or(backoff)
                        .min(MAX_RETRY_AFTER);
                    tokio::time::sleep(delay).await;
                    continue;
                }
                return Err(map_http_status_error(kind, status, &body, secret));
            }
            Err(err) => {
                if attempt < MAX_PRE_STREAM_RETRIES && err.is_connect() {
                    tokio::time::sleep(backoff).await;
                    continue;
                }
                let detail = redact_secret(&err.without_url().to_string(), secret);
                return Err(AiError::Http(format!("{name} request failed: {detail}")));
            }
        }
    }

    Err(AiError::Http(format!(
        "{name} request failed after {MAX_PRE_STREAM_RETRIES} retries."
    )))
}

/// Execute the shared streaming + retry + tool-dispatch loop for a direct API turn.
pub(crate) async fn run(wire: &mut impl Wire, turn: ApiTurn<'_>) -> Result<ApiOutput, AiError> {
    let started = Instant::now();
    let http = build_http_client(turn.base_url)?;
    let tools = turn.session.map(build_tools_value);
    let max_rounds = turn.max_tool_rounds.max(1);

    let mut out = ApiOutput {
        text: String::new(),
        model: turn.model.to_string(),
        stop_reason: "max_tool_rounds".to_string(),
        usage: UsageMetrics::default(),
    };

    for _round in 0..max_rounds {
        let mut resp = send_with_retries(wire, &http, tools.as_ref(), turn.kind).await?;
        let separator = if out.text.is_empty() { "" } else { "\n\n" };
        let mut emitted_text = false;
        let mut sse_buffer = Vec::new();
        let name = provider_display_name(turn.kind);

        // Once streaming has started, never retry on errors.
        loop {
            let chunk = match resp.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(err) => {
                    let secret = wire.secret().unwrap_or("");
                    let detail = redact_secret(&err.without_url().to_string(), secret);
                    return Err(AiError::Http(format!("{name} stream error: {detail}")));
                }
            };
            sse_buffer.extend_from_slice(&chunk);
            for event in parse_sse_events(&mut sse_buffer) {
                let mut sink = |stream_event: StreamEvent| match stream_event {
                    StreamEvent::TextDelta { text } => {
                        if turn.stream && !text.is_empty() {
                            let prefix = if !emitted_text { separator } else { "" };
                            emitted_text = true;
                            emit(
                                turn.events,
                                StreamEvent::TextDelta {
                                    text: format!("{prefix}{text}"),
                                },
                            );
                        }
                    }
                    StreamEvent::ThinkingDelta { text } => {
                        if !text.is_empty() {
                            emit(turn.events, StreamEvent::ThinkingDelta { text });
                        }
                    }
                    other => emit(turn.events, other),
                };
                wire.on_event(event, &mut sink)?;
            }
        }

        let reply = wire.finish()?;
        if let Some(served) = wire.served_model().filter(|m| !m.trim().is_empty()) {
            out.model = served.to_string();
        }

        out.usage.input_tokens = out.usage.input_tokens.saturating_add(reply.tokens.input);
        out.usage.output_tokens = out.usage.output_tokens.saturating_add(reply.tokens.output);
        // Always calculate cost against the requested curated model ID so dated snapshots
        // never fall back to zero.
        out.usage.cost_usd += api_catalog::calculate_cost_usd(turn.kind, turn.model, reply.tokens);

        if !reply.text.trim().is_empty() {
            let delta = format!("{separator}{}", reply.text);
            out.text.push_str(&delta);
            if !turn.stream {
                emit(turn.events, StreamEvent::TextDelta { text: delta });
            }
        }

        match &reply.stop {
            Stop::ToolCalls => {
                let mut results = Vec::with_capacity(reply.calls.len());
                for call in &reply.calls {
                    let payload = match &call.args {
                        Ok(args) => {
                            let dispatched = match turn.session {
                                Some(session) => session.dispatch(&call.name, args.clone()),
                                None => Err(format!("Unknown tool: {}", call.name)),
                            };
                            tool_result_payload(dispatched)
                        }
                        Err(bad_args) => tool_result_payload(Err(format!(
                            "Invalid arguments for {}: {bad_args}",
                            call.name
                        ))),
                    };
                    results.push((call.clone(), payload));
                }
                wire.append(&reply, &results);
            }
            Stop::Done => {
                out.stop_reason = "end_turn".to_string();
                break;
            }
            Stop::Truncated => {
                out.stop_reason = "max_tokens".to_string();
                break;
            }
            Stop::Refused(reason) => {
                let detail = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("The model refused to answer this request.");
                let message = format!("{name}: {detail}");
                emit(
                    turn.events,
                    StreamEvent::Error {
                        message: message.clone(),
                    },
                );
                return Err(AiError::Protocol(message));
            }
            Stop::Other(reason) => {
                out.stop_reason = if reason.trim().is_empty() {
                    "end_turn".to_string()
                } else {
                    reason.clone()
                };
                break;
            }
        }
    }

    out.usage.duration_ms = started.elapsed().as_millis() as u64;
    emit(
        turn.events,
        StreamEvent::TurnComplete {
            stop_reason: out.stop_reason.clone(),
        },
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_check_only_relaxes_https_for_exact_loopback_hosts() {
        assert!(is_loopback_http("http://127.0.0.1:8080/v1/messages"));
        assert!(is_loopback_http("http://localhost:1234"));
        assert!(!is_loopback_http("http://example.com"));
        assert!(!is_loopback_http("http://127.0.0.1.evil.com"));
        assert!(!is_loopback_http("http://127.0.0.1@evil.com"));
        assert!(!is_loopback_http("https://127.0.0.1:8080"));
        assert!(!is_loopback_http("not a url"));
    }

    #[test]
    fn sse_parser_handles_crlf_lf_multiline_data_and_incomplete_trailing_frames() {
        let mut buf = b": keepalive\r\n\r\nevent: message_start\r\ndata: {\"a\":1}\r\n\r\nevent: custom\ndata: line1\ndata: line2\n\ndata: {\"partial\":".to_vec();
        let events = parse_sse_events(&mut buf);
        assert_eq!(
            events,
            vec![
                SseEvent {
                    event: Some("message_start".into()),
                    data: "{\"a\":1}".into(),
                },
                SseEvent {
                    event: Some("custom".into()),
                    data: "line1\nline2".into(),
                },
            ]
        );
        assert_eq!(buf, b"data: {\"partial\":");
    }

    #[test]
    fn redact_secret_and_truncate_error_detail_scrub_keys_before_cutting() {
        let secret = "sk-ant-very-secret-key-123";
        let body = format!("Invalid key {secret} provided. {}", "x".repeat(400));
        let scrubbed = redact_secret(&body, secret);
        assert!(!scrubbed.contains(secret));
        assert!(scrubbed.contains("[REDACTED]"));
        let detail = truncate_error_detail(&scrubbed, ERROR_DETAIL_MAX_CHARS);
        assert!(detail.chars().count() <= ERROR_DETAIL_MAX_CHARS);
        assert!(detail.ends_with('…'));
    }

    #[test]
    fn retryable_status_skips_openai_insufficient_quota_and_maps_auth_without_body() {
        assert!(is_retryable_status(StatusCode::TOO_MANY_REQUESTS, "rate limit"));
        assert!(is_retryable_status(StatusCode::from_u16(529).unwrap(), "overloaded"));
        assert!(is_retryable_status(StatusCode::REQUEST_TIMEOUT, ""));
        assert!(is_retryable_status(StatusCode::CONFLICT, ""));
        assert!(!is_retryable_status(
            StatusCode::TOO_MANY_REQUESTS,
            r#"{"error":{"code":"insufficient_quota"}}"#
        ));

        let secret = "sk-secret-echo";
        let err = map_http_status_error(
            ProviderKind::AnthropicApi,
            StatusCode::UNAUTHORIZED,
            &format!("bad key {secret}"),
            secret,
        );
        let msg = err.to_string();
        assert!(!msg.contains(secret));
        assert!(matches!(err, AiError::AuthRequired(ref name, _) if name == "Anthropic API"));

        let err_429 = map_http_status_error(
            ProviderKind::AnthropicApi,
            StatusCode::TOO_MANY_REQUESTS,
            "slow down",
            secret,
        );
        assert!(err_429.to_string().contains("HTTP 429"));
    }
}
