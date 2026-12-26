//! End-to-end loopback tests for the direct Anthropic Messages API transport,
//! shared retry/SSE/tool-dispatch loop, secret redaction, and per-round billing.

mod common;

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use locus_ai::{AiError, ChatRequest, Orchestrator, ProviderKind, ProviderTarget, StreamEvent};
use locus_core::Decision;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc::{self, UnboundedReceiver};

const ANTHROPIC_VERSION: &str = "2026-10-21";
const TEST_KEY: &str = "sk-ant-SECRET-KEY-999";

#[derive(Clone, Debug)]
struct CapturedRequest {
    headers: HeaderMap,
    body: Value,
}

type Responder = Arc<dyn Fn(usize, &Value) -> Response + Send + Sync>;

#[derive(Clone)]
struct MockServer {
    requests: Arc<Mutex<Vec<CapturedRequest>>>,
    responder: Responder,
}

async fn serve_anthropic(
    responder: impl Fn(usize, &Value) -> Response + Send + Sync + 'static,
) -> (Orchestrator, Arc<Mutex<Vec<CapturedRequest>>>) {
    let state = MockServer {
        requests: Arc::default(),
        responder: Arc::new(responder),
    };
    let requests = Arc::clone(&state.requests);
    let app = Router::new()
        .route(
            "/v1/messages",
            post(
                |State(mock): State<MockServer>, headers: HeaderMap, Json(body): Json<Value>| async move {
                    let index = {
                        let mut guard = mock.requests.lock().unwrap();
                        let idx = guard.len();
                        guard.push(CapturedRequest { headers, body });
                        idx
                    };
                    let body_ref = mock.requests.lock().unwrap()[index].body.clone();
                    (mock.responder)(index, &body_ref)
                },
            ),
        )
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });

    let orchestrator = Orchestrator {
        anthropic_base_url: base_url,
        ..Default::default()
    };
    (orchestrator, requests)
}

fn anthropic_target(model: &str, key: &str) -> ProviderTarget {
    ProviderTarget {
        kind: ProviderKind::AnthropicApi,
        model: Some(model.into()),
        api_key: Some(key.into()),
        local: None,
    }
}

fn sse_frame(event: &str, data: Value) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

fn sse_response(frames: String) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/event-stream")],
        frames,
    )
        .into_response()
}

fn record_tool_input(criterion_id: &str, quote: &str) -> Value {
    json!({
        "criterion_id": criterion_id,
        "verdict": "met",
        "citations": [{ "chunk_id": "p1_c1", "quote": quote }],
        "note": "Verified in text"
    })
}

fn message_start(model: &str, input: u64, cache_write: u64, cache_read: u64, output: u64) -> String {
    sse_frame(
        "message_start",
        json!({
            "type": "message_start",
            "message": {
                "id": "msg_1",
                "type": "message",
                "role": "assistant",
                "model": model,
                "usage": {
                    "input_tokens": input,
                    "cache_creation_input_tokens": cache_write,
                    "cache_read_input_tokens": cache_read,
                    "output_tokens": output
                }
            }
        }),
    )
}

fn message_end(stop_reason: &str, output_tokens: u64) -> String {
    let mut out = sse_frame(
        "message_delta",
        json!({
            "type": "message_delta",
            "delta": { "stop_reason": stop_reason, "stop_sequence": null },
            "usage": { "output_tokens": output_tokens }
        }),
    );
    out.push_str(&sse_frame("message_stop", json!({ "type": "message_stop" })));
    out
}

fn text_block(index: usize, text: &str) -> String {
    let mut out = sse_frame(
        "content_block_start",
        json!({
            "type": "content_block_start",
            "index": index,
            "content_block": { "type": "text", "text": "" }
        }),
    );
    out.push_str(&sse_frame(
        "content_block_delta",
        json!({
            "type": "content_block_delta",
            "index": index,
            "delta": { "type": "text_delta", "text": text }
        }),
    ));
    out.push_str(&sse_frame(
        "content_block_stop",
        json!({ "type": "content_block_stop", "index": index }),
    ));
    out
}

fn tool_use_block(index: usize, id: &str, name: &str, partial_json: &str) -> String {
    let mut out = sse_frame(
        "content_block_start",
        json!({
            "type": "content_block_start",
            "index": index,
            "content_block": { "type": "tool_use", "id": id, "name": name, "input": {} }
        }),
    );
    out.push_str(&sse_frame(
        "content_block_delta",
        json!({
            "type": "content_block_delta",
            "index": index,
            "delta": { "type": "input_json_delta", "partial_json": partial_json }
        }),
    ));
    out.push_str(&sse_frame(
        "content_block_stop",
        json!({ "type": "content_block_stop", "index": index }),
    ));
    out
}

fn thinking_block(index: usize, thinking: &str, signature: &str) -> String {
    let mut out = sse_frame(
        "content_block_start",
        json!({
            "type": "content_block_start",
            "index": index,
            "content_block": { "type": "thinking", "thinking": "" }
        }),
    );
    out.push_str(&sse_frame(
        "content_block_delta",
        json!({
            "type": "content_block_delta",
            "index": index,
            "delta": { "type": "thinking_delta", "thinking": thinking }
        }),
    ));
    out.push_str(&sse_frame(
        "content_block_delta",
        json!({
            "type": "content_block_delta",
            "index": index,
            "delta": { "type": "signature_delta", "signature": signature }
        }),
    ));
    out.push_str(&sse_frame(
        "content_block_stop",
        json!({ "type": "content_block_stop", "index": index }),
    ));
    out
}

fn drain(rx: &mut UnboundedReceiver<StreamEvent>) -> Vec<StreamEvent> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn chat_request() -> ChatRequest {
    let screening = common::request();
    ChatRequest {
        doc: screening.doc,
        criteria: screening.criteria,
        history: Vec::new(),
        message: "Summarize the sample.".into(),
        assessments: Vec::new(),
        current_decision: None,
        suggestion: None,
        other: None,
    }
}

#[tokio::test]
async fn anthropic_two_round_tool_turn_preserves_thinking_and_signature_verbatim() {
    let (orchestrator, requests) = serve_anthropic(|round, _body| {
        let mut s = String::new();
        match round {
            0 => {
                s.push_str(&message_start("claude-sonnet-5-6", 1000, 0, 0, 1));
                s.push_str(&thinking_block(0, "Checking age criterion.", "sig_abc_123"));
                s.push_str(&text_block(1, "Checking."));
                s.push_str(&tool_use_block(
                    2,
                    "toolu_1",
                    "record_criterion",
                    &record_tool_input("c-age", "enrolled 118 adolescents").to_string(),
                ));
                s.push_str(&message_end("tool_use", 50));
            }
            1 => {
                s.push_str(&message_start("claude-sonnet-5-6", 200, 0, 1000, 1));
                s.push_str(&tool_use_block(
                    0,
                    "toolu_2",
                    "record_criterion",
                    &record_tool_input("c-design", "randomized to video therapy").to_string(),
                ));
                s.push_str(&tool_use_block(
                    1,
                    "toolu_3",
                    "recommend_decision",
                    &json!({ "decision": "include", "reason": "All criteria met" }).to_string(),
                ));
                s.push_str(&message_end("tool_use", 40));
            }
            _ => {
                s.push_str(&message_start("claude-sonnet-5-6", 100, 0, 1200, 1));
                s.push_str(&text_block(0, "Done."));
                s.push_str(&message_end("end_turn", 10));
            }
        }
        sse_response(s)
    })
    .await;

    let orchestrator = orchestrator.with_reasoning_effort(Some("high".into()));
    let out = orchestrator
        .screen_paper(
            &common::request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap();

    assert_eq!(out.model, "claude-sonnet-5-6");
    assert_eq!(out.assessments.len(), 2);
    assert_eq!(out.recommendation.unwrap().decision, Decision::Include);
    assert_eq!(out.raw_text, "Checking.\n\nDone.");

    let captured = requests.lock().unwrap();
    assert_eq!(captured.len(), 3);

    // Headers: sensitive key, current version, no Referer / X-Title.
    for req in captured.iter() {
        assert_eq!(
            req.headers.get("x-api-key").and_then(|v| v.to_str().ok()),
            Some(TEST_KEY)
        );
        assert_eq!(
            req.headers
                .get("anthropic-version")
                .and_then(|v| v.to_str().ok()),
            Some(ANTHROPIC_VERSION)
        );
        assert!(!req.headers.contains_key("referer"));
        assert!(!req.headers.contains_key("x-title"));
    }

    // Round 1 body shape: caching, adaptive thinking, effort, image before text.
    let first = &captured[0].body;
    assert_eq!(first["max_tokens"], 64_000);
    assert_eq!(first["stream"], true);
    assert_eq!(first["cache_control"], json!({ "type": "ephemeral" }));
    assert_eq!(
        first["thinking"],
        json!({ "type": "adaptive", "display": "summarized" })
    );
    assert_eq!(first["output_config"], json!({ "effort": "high" }));
    let first_content = first["messages"][0]["content"].as_array().unwrap();
    assert_eq!(first_content[0]["type"], "image");
    assert_eq!(first_content[0]["source"]["media_type"], "image/png");
    assert_eq!(first_content[1]["type"], "text");

    // Round 2 replays assistant thinking block + signature and tool_use verbatim.
    let second_msgs = captured[1].body["messages"].as_array().unwrap();
    assert_eq!(second_msgs[1]["role"], "assistant");
    let assistant_blocks = second_msgs[1]["content"].as_array().unwrap();
    assert_eq!(
        assistant_blocks[0],
        json!({
            "type": "thinking",
            "thinking": "Checking age criterion.",
            "signature": "sig_abc_123"
        })
    );
    assert_eq!(assistant_blocks[2]["type"], "tool_use");
    assert_eq!(assistant_blocks[2]["id"], "toolu_1");
    assert_eq!(second_msgs[2]["role"], "user");
    let results = second_msgs[2]["content"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["type"], "tool_result");
    assert_eq!(results[0]["tool_use_id"], "toolu_1");
    assert_eq!(results[0]["is_error"], false);
}

#[tokio::test]
async fn anthropic_parallel_tool_calls_return_one_user_tool_result_message() {
    let (orchestrator, requests) = serve_anthropic(|round, _body| {
        let mut s = String::new();
        match round {
            0 => {
                s.push_str(&message_start("claude-sonnet-5-6", 500, 0, 0, 1));
                s.push_str(&tool_use_block(
                    0,
                    "call_a",
                    "record_criterion",
                    &record_tool_input("c-age", "enrolled 118 adolescents").to_string(),
                ));
                s.push_str(&tool_use_block(
                    1,
                    "call_b",
                    "record_criterion",
                    &record_tool_input("c-design", "randomized to video therapy").to_string(),
                ));
                s.push_str(&message_end("tool_use", 80));
            }
            _ => {
                s.push_str(&message_start("claude-sonnet-5-6", 100, 0, 500, 1));
                s.push_str(&text_block(0, "Both recorded."));
                s.push_str(&message_end("end_turn", 12));
            }
        }
        sse_response(s)
    })
    .await;

    let out = orchestrator
        .screen_paper(
            &common::request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap();
    assert_eq!(out.assessments.len(), 2);

    let captured = requests.lock().unwrap();
    let msgs = captured[1].body["messages"].as_array().unwrap();
    // Initial user prompt + assistant message + ONE combined user tool_result message.
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[2]["role"], "user");
    let results = msgs[2]["content"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["tool_use_id"], "call_a");
    assert_eq!(results[1]["tool_use_id"], "call_b");
}

#[tokio::test]
async fn anthropic_handles_missing_stop_truncated_refusal_and_malformed_tool_args() {
    // 1. Stream ends without `message_stop` -> Protocol error.
    let (orch, _) = serve_anthropic(|_, _| {
        let mut s = message_start("claude-sonnet-5-6", 100, 0, 0, 1);
        s.push_str(&text_block(0, "Halfway"));
        sse_response(s)
    })
    .await;
    let err = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AiError::Protocol(_)), "{err:?}");

    // 2. Truncated (`stop_reason: max_tokens`) does NOT dispatch tool_use blocks.
    let (orch, _) = serve_anthropic(|_, _| {
        let mut s = message_start("claude-sonnet-5-6", 100, 0, 0, 1);
        s.push_str(&text_block(0, "Cut off"));
        s.push_str(&tool_use_block(
            1,
            "call_cut",
            "cite",
            &json!({ "chunk_id": "p1_c1", "quote": "enrolled 118 adolescents" }).to_string(),
        ));
        s.push_str(&message_end("max_tokens", 100));
        sse_response(s)
    })
    .await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            Some(tx),
        )
        .await
        .unwrap();
    assert_eq!(out.content, "Cut off");
    assert!(out.citations.is_empty());
    assert!(
        !drain(&mut rx)
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolStart { .. }))
    );

    // 3. Refusal returns a clear Protocol error.
    let (orch, _) = serve_anthropic(|_, _| {
        let mut s = message_start("claude-sonnet-5-6", 100, 0, 0, 1);
        s.push_str(&message_end("refusal", 5));
        sse_response(s)
    })
    .await;
    let err = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AiError::Protocol(ref m) if m.contains("refused")), "{err:?}");

    // 4. Malformed JSON tool arguments are NOT dispatched and return `is_error: true`.
    let (orch, requests) = serve_anthropic(|round, _| {
        let mut s = String::new();
        if round == 0 {
            s.push_str(&message_start("claude-sonnet-5-6", 100, 0, 0, 1));
            s.push_str(&tool_use_block(0, "call_bad", "cite", "{not valid json"));
            s.push_str(&message_end("tool_use", 20));
        } else {
            s.push_str(&message_start("claude-sonnet-5-6", 100, 0, 100, 1));
            s.push_str(&text_block(0, "Recovered."));
            s.push_str(&message_end("end_turn", 10));
        }
        sse_response(s)
    })
    .await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            Some(tx),
        )
        .await
        .unwrap();
    assert_eq!(out.content, "Recovered.");
    assert!(
        !drain(&mut rx)
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolStart { .. } | StreamEvent::ToolEnd { .. }))
    );
    let captured = requests.lock().unwrap();
    let tool_result = &captured[1].body["messages"][2]["content"][0];
    assert_eq!(tool_result["tool_use_id"], "call_bad");
    assert_eq!(tool_result["is_error"], true);
    let payload: Value = serde_json::from_str(tool_result["content"].as_str().unwrap()).unwrap();
    assert_eq!(payload["ok"], false);
}

#[tokio::test]
async fn anthropic_retries_429_reports_http_429_and_never_retries_mid_stream() {
    // 429 -> 200 succeeds.
    let (orch, requests) = serve_anthropic(|attempt, _| {
        if attempt == 0 {
            let mut headers = HeaderMap::new();
            headers.insert(header::RETRY_AFTER, HeaderValue::from_static("0"));
            return (StatusCode::TOO_MANY_REQUESTS, headers, "rate limited").into_response();
        }
        let mut s = message_start("claude-sonnet-5-6", 100, 0, 0, 1);
        s.push_str(&text_block(0, "Succeeded after retry."));
        s.push_str(&message_end("end_turn", 8));
        sse_response(s)
    })
    .await;
    let out = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap();
    assert_eq!(out.content, "Succeeded after retry.");
    assert_eq!(requests.lock().unwrap().len(), 2);

    // Repeated 429 retries at most twice (3 total attempts) and contains "HTTP 429".
    let (orch, requests) = serve_anthropic(|_, _| {
        let mut headers = HeaderMap::new();
        headers.insert(header::RETRY_AFTER, HeaderValue::from_static("0"));
        (StatusCode::TOO_MANY_REQUESTS, headers, "rate limited").into_response()
    })
    .await;
    let err = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(requests.lock().unwrap().len(), 3);
    assert!(err.to_string().contains("HTTP 429"), "{err}");

    // Mid-stream error after HTTP 200 is NOT retried.
    let (orch, requests) = serve_anthropic(|_, _| {
        let mut s = message_start("claude-sonnet-5-6", 100, 0, 0, 1);
        s.push_str(&text_block(0, "Partial"));
        s.push_str(&sse_frame(
            "error",
            json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } }),
        ));
        sse_response(s)
    })
    .await;
    let err = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert!(matches!(err, AiError::Http(_)), "{err:?}");
}

#[tokio::test]
async fn anthropic_redacts_api_key_when_401_or_500_body_echoes_it() {
    let (orch, _) = serve_anthropic(|_, _| {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": {
                    "type": "authentication_error",
                    "message": format!("Invalid x-api-key: {TEST_KEY}")
                }
            })),
        )
            .into_response()
    })
    .await;
    let err = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap_err();
    let rendered = err.to_string();
    assert!(!rendered.contains(TEST_KEY), "{rendered}");
    assert!(
        matches!(err, AiError::AuthRequired(ref name, _) if name == "Anthropic API"),
        "{err:?}"
    );

    // Non-auth error echoing the key also scrubs it and does not retry forever.
    let (orch, _) = serve_anthropic(|_, _| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": {
                    "type": "invalid_request_error",
                    "message": format!("Rejected request carrying {TEST_KEY}")
                }
            })),
        )
            .into_response()
    })
    .await;
    let err = orch
        .stream_paper_chat(
            &chat_request(),
            &anthropic_target("claude-sonnet-5-6", TEST_KEY),
            None,
        )
        .await
        .unwrap_err();
    let rendered = err.to_string();
    assert!(!rendered.contains(TEST_KEY), "{rendered}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
}

#[tokio::test]
async fn anthropic_haiku_bills_cached_and_long_context_rounds_accurately() {
    let (orch, requests) = serve_anthropic(|round, _| {
        let mut s = String::new();
        if round == 0 {
            // Total input = 60K + 50K + 10K = 120K (>100K Haiku long tier).
            // message_start output (5) must be overwritten by message_delta (10_000).
            s.push_str(&message_start("claude-haiku-5-5", 60_000, 50_000, 10_000, 5));
            s.push_str(&tool_use_block(
                0,
                "call_1",
                "record_criterion",
                &record_tool_input("c-age", "enrolled 118 adolescents").to_string(),
            ));
            s.push_str(&message_end("tool_use", 10_000));
        } else {
            // Total input = 20K + 0 + 60K = 80K (<=100K Haiku base tier).
            s.push_str(&message_start("claude-haiku-5-5", 20_000, 0, 60_000, 0));
            s.push_str(&text_block(0, "Done."));
            s.push_str(&message_end("end_turn", 20_000));
        }
        sse_response(s)
    })
    .await;

    let out = orch
        .screen_paper(
            &common::request(),
            &anthropic_target("claude-haiku-5-5", TEST_KEY),
            None,
        )
        .await
        .unwrap();

    // Unset reasoning effort must omit `output_config`.
    assert!(requests.lock().unwrap()[0].body.get("output_config").is_none());

    assert_eq!(out.usage.input_tokens, 200_000);
    assert_eq!(out.usage.output_tokens, 30_000);
    // Round 1 (>100K): 60K*$0.50 + 10K*$0.05 + 50K*$0.625 + 10K*$2.50 = $0.08675
    // Round 2 (<=100K): 20K*$0.10 + 60K*$0.01 + 20K*$0.50 = $0.0126
    // Total = $0.09935
    let expected = 0.08675 + 0.0126;
    assert!(
        (out.usage.cost_usd - expected).abs() < 1e-9,
        "expected {expected}, got {}",
        out.usage.cost_usd
    );
}
