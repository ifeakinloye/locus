//! Loopback mock acceptance tests for OpenAI Responses API and Gemini API wires
//! driven end-to-end through `Orchestrator`.

mod common;

use std::sync::{Arc, Mutex};

use axum::Json;
use axum::Router;
use axum::extract::{OriginalUri, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use locus_ai::{ApiKeyError, Orchestrator, ProviderKind, ProviderTarget, StreamEvent, verify_api_key};
use locus_core::Decision;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

type Handler = Arc<dyn Fn(usize, &HeaderMap, &str, &Value) -> Response + Send + Sync>;

#[derive(Clone)]
struct Capture {
    requests: Arc<Mutex<Vec<(String, HeaderMap, Value)>>>,
    handler: Handler,
}

fn sse_response(chunks: Vec<String>) -> Response {
    let body = chunks.join("");
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/event-stream")],
        body,
    )
        .into_response()
}

fn openai_sse_event(event: &str, data: Value) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

fn gemini_sse_data(data: Value) -> String {
    format!("data: {data}\n\n")
}

async fn serve_post(
    path: &'static str,
    handler: impl Fn(usize, &HeaderMap, &str, &Value) -> Response + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<(String, HeaderMap, Value)>>>) {
    let state = Capture {
        requests: Arc::default(),
        handler: Arc::new(handler),
    };
    let requests = Arc::clone(&state.requests);
    let app = Router::new()
        .route(
            path,
            post(
                |State(state): State<Capture>,
                 headers: HeaderMap,
                 uri: OriginalUri,
                 Json(body): Json<Value>| async move {
                    let uri_str = uri.to_string();
                    let round = {
                        let mut guard = state.requests.lock().unwrap();
                        let idx = guard.len();
                        guard.push((uri_str.clone(), headers.clone(), body.clone()));
                        idx
                    };
                    (state.handler)(round, &headers, &uri_str, &body)
                },
            ),
        )
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}"), requests)
}

#[tokio::test]
async fn openai_two_round_preserves_encrypted_reasoning_phase_parallel_calls_and_long_cost() {
    let reasoning_item = json!({
        "type": "reasoning",
        "id": "rs_round1",
        "encrypted_content": "ENCRYPTED_REASONING_PAYLOAD_XYZ",
        "summary": [{ "type": "summary_text", "text": "Checking criteria." }]
    });
    let message_item = json!({
        "type": "message",
        "id": "msg_round1",
        "role": "assistant",
        "phase": "commentary",
        "content": [{ "type": "output_text", "text": "Assessing now." }]
    });
    let fc_age = json!({
        "type": "function_call",
        "id": "fc_age",
        "call_id": "call_age",
        "name": "record_criterion",
        "arguments": json!({
            "criterion_id": "c-age",
            "verdict": "met",
            "citations": [{ "chunk_id": "p1_c1", "quote": "enrolled 118 adolescents" }],
            "note": "Adolescents enrolled"
        }).to_string()
    });
    let fc_design = json!({
        "type": "function_call",
        "id": "fc_design",
        "call_id": "call_design",
        "name": "record_criterion",
        "arguments": json!({
            "criterion_id": "c-design",
            "verdict": "met",
            "citations": [{ "chunk_id": "p1_c1", "quote": "randomized to video therapy" }],
            "note": "Randomized"
        }).to_string()
    });
    let round1_output = json!([reasoning_item, message_item, fc_age, fc_design]);
    let round1_output_clone = round1_output.clone();

    let (base_url, requests) = serve_post("/v1/responses", move |round, headers, _uri, _body| {
        assert_eq!(
            headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()),
            Some("Bearer sk-openai-test")
        );
        match round {
            0 => sse_response(vec![
                openai_sse_event(
                    "response.reasoning_summary_text.delta",
                    json!({ "delta": "Checking criteria." }),
                ),
                openai_sse_event(
                    "response.output_text.delta",
                    json!({ "delta": "Assessing now." }),
                ),
                openai_sse_event(
                    "response.completed",
                    json!({
                        "response": {
                            "output": round1_output_clone,
                            // gpt-6.2-sol >272K input: $4 input, $0.20 cache_read, $5 cache_write, $15 output / Mtok
                            // uncached=150K*$4=$0.60, cache_read=100K*$0.20=$0.02, cache_write=50K*$5=$0.25, output=100K*$15=$1.50 => $2.37
                            "usage": {
                                "input_tokens": 300_000,
                                "input_tokens_details": {
                                    "cached_tokens": 100_000,
                                    "cache_write_tokens": 50_000
                                },
                                "output_tokens": 100_000
                            }
                        }
                    }),
                ),
            ]),
            1 => sse_response(vec![openai_sse_event(
                "response.completed",
                json!({
                    "response": {
                        "output": [{
                            "type": "function_call",
                            "id": "fc_rec",
                            "call_id": "call_rec",
                            "name": "recommend_decision",
                            "arguments": json!({
                                "decision": "include",
                                "reason": "Both criteria met"
                            }).to_string()
                        }],
                        "usage": {
                            "input_tokens": 100_000,
                            "input_tokens_details": { "cached_tokens": 0 },
                            "output_tokens": 10_000
                        }
                    }
                }),
            )]),
            _ => sse_response(vec![
                openai_sse_event("response.output_text.delta", json!({ "delta": "Done." })),
                openai_sse_event(
                    "response.completed",
                    json!({
                        "response": {
                            "output": [{
                                "type": "message",
                                "id": "msg_done",
                                "role": "assistant",
                                "content": [{ "type": "output_text", "text": "Done." }]
                            }],
                            "usage": { "input_tokens": 0, "output_tokens": 0 }
                        }
                    }),
                ),
            ]),
        }
    })
    .await;

    let orch = Orchestrator {
        openai_base_url: base_url,
        reasoning_effort: Some("high".into()),
        ..Default::default()
    };
    let target = ProviderTarget {
        kind: ProviderKind::OpenAiApi,
        model: Some("gpt-6.2-sol".into()),
        api_key: Some("sk-openai-test".into()),
        local: None,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = orch
        .screen_paper(&common::request(), &target, Some(tx))
        .await
        .unwrap();

    assert_eq!(out.assessments.len(), 2);
    assert_eq!(out.recommendation.unwrap().decision, Decision::Include);
    assert!((out.usage.cost_usd - (2.37 + 0.30)).abs() < 1e-6, "cost={}", out.usage.cost_usd);

    let events: Vec<StreamEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(events.iter().any(|e| matches!(e, StreamEvent::ThinkingDelta { .. })));

    let captured = requests.lock().unwrap();
    assert!(captured.len() >= 2);

    let req1 = &captured[0].2;
    assert_eq!(req1["store"], false);
    assert_eq!(req1["stream"], true);
    assert_eq!(req1["reasoning"], json!({ "effort": "high", "summary": "auto" }));
    let tools = req1["tools"].as_array().unwrap();
    assert!(!tools.is_empty());
    for tool in tools {
        assert_eq!(tool["type"], "function");
        assert_eq!(tool["strict"], false);
    }

    let req2_input = captured[1].2["input"].as_array().unwrap();
    // Initial user message + 4 verbatim round-1 output items + 2 function_call_output items.
    assert_eq!(req2_input[1], round1_output[0]);
    assert_eq!(req2_input[2], round1_output[1]);
    assert_eq!(req2_input[3], round1_output[2]);
    assert_eq!(req2_input[4], round1_output[3]);
    assert_eq!(req2_input[5]["type"], "function_call_output");
    assert_eq!(req2_input[5]["call_id"], "call_age");
    assert_eq!(req2_input[6]["type"], "function_call_output");
    assert_eq!(req2_input[6]["call_id"], "call_design");
}

#[tokio::test]
async fn openai_retries_once_without_reasoning_summary_on_400() {
    let (base_url, requests) = serve_post("/v1/responses", |round, _headers, _uri, _body| {
        match round {
            0 => (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": {
                        "message": "Your organization must be verified to use reasoning.summary.",
                        "type": "invalid_request_error",
                        "param": "reasoning.summary"
                    }
                })),
            )
                .into_response(),
            1 => sse_response(vec![openai_sse_event(
                "response.completed",
                json!({
                    "response": {
                        "output": [{
                            "type": "function_call",
                            "id": "fc_1",
                            "call_id": "call_1",
                            "name": "record_criterion",
                            "arguments": json!({
                                "criterion_id": "c-age",
                                "verdict": "met",
                                "citations": [{ "chunk_id": "p1_c1", "quote": "enrolled 118 adolescents" }],
                                "note": "ok"
                            }).to_string()
                        }],
                        "usage": { "input_tokens": 100, "output_tokens": 50 }
                    }
                }),
            )]),
            _ => sse_response(vec![
                openai_sse_event("response.output_text.delta", json!({ "delta": "Done." })),
                openai_sse_event(
                    "response.completed",
                    json!({
                        "response": {
                            "output": [{
                                "type": "message",
                                "id": "msg_done",
                                "role": "assistant",
                                "content": [{ "type": "output_text", "text": "Done." }]
                            }],
                            "usage": { "input_tokens": 50, "output_tokens": 10 }
                        }
                    }),
                ),
            ]),
        }
    })
    .await;

    let orch = Orchestrator {
        openai_base_url: base_url,
        reasoning_effort: Some("medium".into()),
        ..Default::default()
    };
    let target = ProviderTarget {
        kind: ProviderKind::OpenAiApi,
        model: Some("gpt-6-luna".into()),
        api_key: Some("sk-openai-test".into()),
        local: None,
    };
    let out = orch
        .screen_paper(&common::request(), &target, None)
        .await
        .unwrap();
    assert_eq!(out.assessments.len(), 1);

    let captured = requests.lock().unwrap();
    assert!(captured.len() >= 2);
    assert_eq!(captured[0].2["reasoning"]["summary"], "auto");
    assert!(captured[1].2["reasoning"].get("summary").is_none());
    assert_eq!(captured[1].2["reasoning"]["effort"], "medium");
}

#[tokio::test]
async fn gemini_two_round_preserves_thought_signatures_and_batches_tool_responses() {
    let part_thought = json!({ "text": "Analyzing paper", "thought": true });
    let part_empty_sig = json!({ "text": "", "thoughtSignature": "SIG_EMPTY_TEXT_PART" });
    let part_fc_age = json!({
        "functionCall": {
            "id": "call_age",
            "name": "record_criterion",
            "args": {
                "criterion_id": "c-age",
                "verdict": "met",
                "citations": [{ "chunk_id": "p1_c1", "quote": "enrolled 118 adolescents" }],
                "note": "Adolescents"
            }
        },
        "thoughtSignature": "SIG_FIRST_PARALLEL_CALL"
    });
    let part_fc_design = json!({
        "functionCall": {
            "name": "record_criterion",
            "args": {
                "criterion_id": "c-design",
                "verdict": "met",
                "citations": [{ "chunk_id": "p1_c1", "quote": "randomized to video therapy" }],
                "note": "Randomized"
            }
        }
    });
    let round1_parts = vec![
        part_thought.clone(),
        part_empty_sig.clone(),
        part_fc_age.clone(),
        part_fc_design.clone(),
    ];
    let round1_parts_clone = round1_parts.clone();

    let (base_url, requests) = serve_post(
        "/v1beta/models/{model_action}",
        move |round, headers, uri, _body| {
            assert!(!uri.contains("key="));
            assert!(!uri.contains("AIza-test-secret"));
            assert_eq!(
                headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()),
                Some("AIza-test-secret")
            );
            match round {
                0 => sse_response(vec![
                    gemini_sse_data(json!({
                        "candidates": [{
                            "content": { "parts": [round1_parts_clone[0], round1_parts_clone[1]] }
                        }],
                        "usageMetadata": {
                            "promptTokenCount": 500,
                            "cachedContentTokenCount": 100,
                            "candidatesTokenCount": 10,
                            "thoughtsTokenCount": 40
                        }
                    })),
                    gemini_sse_data(json!({
                        "candidates": [{
                            "content": { "parts": [round1_parts_clone[2], round1_parts_clone[3]] },
                            "finishReason": "STOP"
                        }],
                        "usageMetadata": {
                            "promptTokenCount": 1000,
                            "cachedContentTokenCount": 200,
                            "candidatesTokenCount": 25,
                            "thoughtsTokenCount": 75
                        }
                    })),
                ]),
                1 => sse_response(vec![gemini_sse_data(json!({
                    "candidates": [{
                        "content": {
                            "parts": [{
                                "functionCall": {
                                    "id": "call_rec",
                                    "name": "recommend_decision",
                                    "args": { "decision": "include", "reason": "All criteria met" }
                                },
                                "thoughtSignature": "SIG_REC"
                            }]
                        },
                        "finishReason": "STOP"
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 1200,
                        "candidatesTokenCount": 15,
                        "thoughtsTokenCount": 5
                    }
                }))]),
                _ => sse_response(vec![gemini_sse_data(json!({
                    "candidates": [{
                        "content": { "parts": [{ "text": "Finished." }] },
                        "finishReason": "STOP"
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 1300,
                        "candidatesTokenCount": 5
                    }
                }))]),
            }
        },
    )
    .await;

    let orch = Orchestrator {
        gemini_base_url: base_url,
        reasoning_effort: Some("max".into()),
        ..Default::default()
    };
    let target = ProviderTarget {
        kind: ProviderKind::GeminiApi,
        model: Some("gemini-helium".into()),
        api_key: Some("AIza-test-secret".into()),
        local: None,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = orch
        .screen_paper(&common::request(), &target, Some(tx))
        .await
        .unwrap();

    assert_eq!(out.assessments.len(), 2);
    assert_eq!(out.recommendation.unwrap().decision, Decision::Include);
    assert!(out.usage.cost_usd > 0.0);

    let events: Vec<StreamEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(events.iter().any(|e| matches!(e, StreamEvent::ThinkingDelta { .. })));

    let captured = requests.lock().unwrap();
    assert!(captured.len() >= 2);
    assert!(captured[0].0.contains("gemini-helium:streamGenerateContent?alt=sse"));
    assert_eq!(
        captured[0].2["generationConfig"]["thinkingConfig"],
        json!({ "thinkingLevel": "XHIGH", "includeThoughts": true })
    );
    assert!(captured[0].2["tools"][0]["functionDeclarations"][0].get("parametersJsonSchema").is_some());
    assert!(captured[0].2["tools"][0]["functionDeclarations"][0].get("parameters").is_none());

    let req2_contents = captured[1].2["contents"].as_array().unwrap();
    assert_eq!(req2_contents[1]["role"], "model");
    assert_eq!(req2_contents[1]["parts"], json!(round1_parts));
    assert_eq!(req2_contents[2]["role"], "user");
    let resp_parts = req2_contents[2]["parts"].as_array().unwrap();
    assert_eq!(resp_parts.len(), 2);
    assert_eq!(resp_parts[0]["functionResponse"]["id"], "call_age");
    assert_eq!(resp_parts[0]["functionResponse"]["name"], "record_criterion");
    assert!(resp_parts[1]["functionResponse"].get("id").is_none());
    assert_eq!(resp_parts[1]["functionResponse"]["name"], "record_criterion");
}

#[tokio::test]
async fn verify_api_key_rejects_empty_and_control_chars() {
    assert_eq!(
        verify_api_key(ProviderKind::OpenAiApi, "   ").await,
        Err(ApiKeyError::InvalidKey)
    );
    assert_eq!(
        verify_api_key(ProviderKind::GeminiApi, "bad\nkey").await,
        Err(ApiKeyError::InvalidKey)
    );
}
