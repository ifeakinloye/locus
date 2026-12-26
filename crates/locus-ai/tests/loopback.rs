//! End to end through the public API against a local OpenAI-compatible server.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use locus_ai::{ChatRequest, Orchestrator, ProviderKind, ProviderTarget, StreamEvent};
use locus_core::{ChatMessage, ChatRole, Decision, ProposalStatus};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::{self, UnboundedReceiver};

type Reply = Arc<dyn Fn(&Value) -> (StatusCode, Value) + Send + Sync>;

#[derive(Clone)]
struct Mock {
    requests: Arc<Mutex<Vec<Value>>>,
    reply: Reply,
}

fn local(base_url: String) -> Orchestrator {
    Orchestrator {
        openrouter_base_url: base_url,
        ..Default::default()
    }
}

async fn serve(
    reply: impl Fn(&Value) -> (StatusCode, Value) + Send + Sync + 'static,
) -> (Orchestrator, Arc<Mutex<Vec<Value>>>) {
    let mock = Mock {
        requests: Arc::default(),
        reply: Arc::new(reply),
    };
    let requests = Arc::clone(&mock.requests);
    let app = Router::new()
        .route(
            "/chat",
            post(
                |State(mock): State<Mock>, Json(body): Json<Value>| async move {
                    let (status, reply) = (mock.reply)(&body);
                    mock.requests.lock().unwrap().push(body);
                    (status, Json(reply))
                },
            ),
        )
        .with_state(mock);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/chat", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (local(url), requests)
}

fn target(model: &str) -> ProviderTarget {
    ProviderTarget {
        kind: ProviderKind::OpenRouter,
        model: Some(model.into()),
        api_key: Some("test-key".into()),
        local: None,
    }
}

fn call(id: usize, name: &str, arguments: Value) -> Value {
    json!({
        "id": format!("call_{id}"),
        "type": "function",
        "function": { "name": name, "arguments": arguments.to_string() }
    })
}

fn assistant(content: Option<&str>, tool_calls: Vec<Value>) -> (StatusCode, Value) {
    let mut message = json!({ "role": "assistant", "content": content });
    if !tool_calls.is_empty() {
        message["tool_calls"] = json!(tool_calls);
    }
    (
        StatusCode::OK,
        json!({
            "model": "served-model",
            "choices": [{ "message": message, "finish_reason": "stop" }],
            "usage": { "prompt_tokens": 100, "completion_tokens": 10, "cost": 0.25 }
        }),
    )
}

fn tool_results(request: &Value) -> Vec<Value> {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).unwrap())
        .collect()
}

fn record(id: usize, criterion: &str, chunk: &str, quote: &str) -> Value {
    call(
        id,
        "record_criterion",
        json!({
            "criterion_id": criterion,
            "verdict": "met",
            "citations": [{ "chunk_id": chunk, "quote": quote }],
            "note": "seen"
        }),
    )
}

/// A scripted screener: it tries to recommend too early, then does the job.
fn screener(request: &Value) -> (StatusCode, Value) {
    match tool_results(request).len() {
        0 => assistant(
            Some("Checking."),
            vec![call(
                1,
                "recommend_decision",
                json!({ "decision": "include", "reason": "early" }),
            )],
        ),
        1 => assistant(
            None,
            vec![
                record(2, "c-age", "p1_c1", "enrolled 118 adolescents"),
                record(3, "c-design", "p1_c1", "randomized to video therapy"),
            ],
        ),
        3 => assistant(
            None,
            vec![call(
                4,
                "recommend_decision",
                json!({ "decision": "include", "reason": "Both criteria met" }),
            )],
        ),
        _ => assistant(Some("Done."), vec![]),
    }
}

fn drain(events: &mut UnboundedReceiver<StreamEvent>) -> Vec<StreamEvent> {
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

#[tokio::test]
async fn screening_verifies_quotes_against_the_pdf_and_reports_progress() {
    let (orchestrator, requests) = serve(screener).await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = orchestrator
        .screen_paper(&common::request(), &target("asked-model"), Some(tx))
        .await
        .unwrap();

    assert_eq!(out.model, "served-model");
    assert_eq!(out.attached_page_images, [1]);
    let ids: Vec<_> = out
        .assessments
        .iter()
        .map(|a| a.criterion_id.as_str())
        .collect();
    assert_eq!(ids, ["c-age", "c-design"]);
    for assessment in &out.assessments {
        assert!(assessment.verified && !assessment.unverified);
        assert!(!assessment.citations[0].rects.is_empty());
    }
    assert_eq!(out.recommendation.unwrap().decision, Decision::Include);
    assert_eq!(out.raw_text, "Checking.\n\nDone.");
    assert_eq!((out.usage.input_tokens, out.usage.output_tokens), (400, 40));
    assert!((out.usage.cost_usd - 1.0).abs() < 1e-9);

    let requests = requests.lock().unwrap();
    let parts = &requests[0]["messages"][1]["content"];
    let prompt = parts[0]["text"].as_str().unwrap();
    assert!(prompt.contains("[p1_c1] Table 1"));
    assert!(prompt.find("c-age").unwrap() < prompt.find("c-design").unwrap());
    assert!(!prompt.contains("c-draft"));
    assert!(
        parts[1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,iVBOR")
    );
    assert_eq!(
        tool_results(&requests[1])[0]["data"]["error"],
        "missing_criteria"
    );

    let events = drain(&mut rx);
    let tools: Vec<(&str, bool)> = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ToolEnd { name, ok } => Some((name.as_str(), *ok)),
            _ => None,
        })
        .collect();
    assert_eq!(
        tools,
        [
            ("recommend_decision", false),
            ("record_criterion", true),
            ("record_criterion", true),
            ("recommend_decision", true)
        ]
    );
    assert!(matches!(
        events.last(),
        Some(StreamEvent::TurnComplete { .. })
    ));
}

#[tokio::test]
async fn a_model_that_records_nothing_is_an_error() {
    let (orchestrator, _) = serve(|_| assistant(Some("Looks fine to me."), vec![])).await;
    let error = orchestrator
        .screen_paper(&common::request(), &target("m"), None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Looks fine to me."));
}

#[tokio::test]
async fn dual_screeners_run_concurrently_and_fail_independently() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/chat", listener.local_addr().unwrap());
    // Each screener's first request waits for the other's, so a sequential runner would hang.
    let both = Arc::new(tokio::sync::Barrier::new(2));
    let app = Router::new().route(
        "/chat",
        post(move |Json(body): Json<Value>| {
            let both = Arc::clone(&both);
            async move {
                if tool_results(&body).is_empty() {
                    both.wait().await;
                }
                let (status, reply) = if body["model"] == "broken" {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        json!({ "error": "boom" }),
                    )
                } else {
                    screener(&body)
                };
                (status, Json(reply))
            }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await });

    let out = tokio::time::timeout(
        Duration::from_secs(10),
        local(url).run_dual_screening(
            &target("good"),
            &target("broken"),
            &common::request(),
            None,
            None,
        ),
    )
    .await
    .expect("screeners did not overlap");

    assert_eq!(out.primary.unwrap().assessments.len(), 2);
    assert!(out.secondary.unwrap_err().to_string().contains("500"));
}

#[tokio::test]
async fn a_silent_provider_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut orchestrator = local(format!("http://{}/chat", listener.local_addr().unwrap()));
    orchestrator.turn_timeout = Duration::from_millis(100);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let error = orchestrator
        .screen_paper(&common::request(), &target("m"), Some(tx))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("did not finish"));
    assert!(matches!(
        drain(&mut rx).last(),
        Some(StreamEvent::Error { .. })
    ));
}

#[tokio::test]
async fn drafting_parses_a_fenced_reply_without_offering_tools() {
    let (orchestrator, requests) = serve(|_| {
        assistant(
            Some(
                "```json\n[{\"title\":\"Adults only\",\"description\":\"Exclude adult samples.\",\"is_inclusion\":false},{\"title\":\"RCT\",\"description\":\"Randomized.\",\"is_inclusion\":true},{\"title\":\"Outcome\",\"description\":\"Reports anxiety.\",\"is_inclusion\":true}]\n```",
            ),
            vec![],
        )
    })
    .await;

    let drafts = orchestrator
        .draft_criteria_from_protocol("Include RCTs in adolescents.", &target("m"))
        .await
        .unwrap();

    let titles: Vec<_> = drafts.iter().map(|d| d.title.as_str()).collect();
    assert_eq!(titles, ["Adults only", "RCT", "Outcome"]);
    assert!(!drafts[0].is_inclusion);
    let requests = requests.lock().unwrap();
    assert!(requests[0].get("tools").is_none());
    assert!(
        requests[0]["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("Include RCTs in adolescents.")
    );
}

#[tokio::test]
async fn drafting_with_usage_returns_criteria_and_usage_metrics() {
    let (orchestrator, _) = serve(|_| {
        assistant(
            Some(
                "[{\"title\":\"RCT\",\"description\":\"Randomized.\",\"is_inclusion\":true},{\"title\":\"Adolescents\",\"description\":\"Ages 12 to 17.\",\"is_inclusion\":true},{\"title\":\"Outcome\",\"description\":\"Anxiety score.\",\"is_inclusion\":true}]",
            ),
            vec![],
        )
    })
    .await;

    let (drafts, usage) = orchestrator
        .draft_criteria_with_usage("Include RCTs in adolescents.", &target("m"))
        .await
        .unwrap();

    assert_eq!(drafts.len(), 3);
    assert_eq!((usage.input_tokens, usage.output_tokens), (100, 10));
    assert!((usage.cost_usd - 0.25).abs() < 1e-9);
}

/// Serves one SSE body per connection in 7-byte writes, splitting lines and UTF-8 characters.
async fn serve_sse(rounds: Vec<Vec<Value>>) -> (Orchestrator, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/chat", listener.local_addr().unwrap());
    let requests: Arc<Mutex<Vec<Value>>> = Arc::default();
    let seen = Arc::clone(&requests);
    tokio::spawn(async move {
        for events in rounds {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let body = loop {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap();
                raw.extend_from_slice(&buf[..n]);
                if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    && let Ok(body) = serde_json::from_slice::<Value>(&raw[end + 4..])
                {
                    break body;
                }
                assert!(n > 0, "request ended early");
            };
            seen.lock().unwrap().push(body);

            let mut reply = String::from(": OPENROUTER PROCESSING\n\n");
            for event in events {
                reply.push_str(&format!("data: {event}\n\n"));
            }
            reply.push_str("data: [DONE]\n\n");
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            for piece in reply.as_bytes().chunks(7) {
                socket.write_all(piece).await.unwrap();
                socket.flush().await.unwrap();
                tokio::task::yield_now().await;
            }
            socket.shutdown().await.unwrap();
        }
    });
    (local(url), requests)
}

fn delta(delta: Value) -> Value {
    json!({ "model": "served-model", "choices": [{ "delta": delta }] })
}

fn fragment(index: u64, id: Option<&str>, name: Option<&str>, arguments: &str) -> Value {
    delta(json!({ "tool_calls": [{
        "index": index,
        "id": id,
        "function": { "name": name, "arguments": arguments }
    }] }))
}

#[tokio::test]
async fn chat_streams_text_and_returns_citations_and_a_pending_proposal() {
    let end = |reason: &str| {
        json!({
            "choices": [{ "delta": {}, "finish_reason": reason }],
            "usage": { "prompt_tokens": 50, "completion_tokens": 5, "cost": 0.5 }
        })
    };
    let (orchestrator, requests) = serve_sse(vec![
        vec![
            delta(json!({ "reasoning_details": [
                { "type": "reasoning.text", "index": 0, "text": "Check the ", "signature": null }
            ] })),
            delta(json!({ "reasoning_details": [
                { "type": "reasoning.text", "index": 0, "text": "ages.", "signature": "sig" }
            ] })),
            delta(json!({ "content": "Checking the paper\u{2026}" })),
            fragment(0, Some("a"), Some("cite"), "{\"chunk_id\":\"p1_c1\","),
            fragment(0, None, None, "\"quote\":\"aged 12 to 17 years\"}"),
            fragment(
                1,
                Some("b"),
                Some("propose_decision_change"),
                "{\"suggested_decision\":",
            ),
            fragment(
                1,
                None,
                None,
                "\"include\",\"reason\":\"Adolescents enrolled\"}",
            ),
            end("tool_calls"),
        ],
        vec![
            delta(json!({ "content": "They were " })),
            delta(json!({ "content": "12\u{2013}17 [cit_1]." })),
            end("stop"),
        ],
    ])
    .await;

    let paper = common::request();
    let request = ChatRequest {
        doc: paper.doc,
        criteria: paper.criteria,
        history: vec![ChatMessage {
            id: "m1".into(),
            paper_id: "paper".into(),
            role: ChatRole::Assistant,
            content: "Earlier answer.".into(),
            citations: vec![],
            decision_proposal: None,
            provider: None,
            model: None,
            created_at: 0,
        }.into()],
        message: "How old were they?".into(),
        assessments: vec![],
        current_decision: Some(Decision::Exclude),
        suggestion: None,
        other: None,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = orchestrator
        .stream_paper_chat(&request, &target("m"), Some(tx))
        .await
        .unwrap();

    assert_eq!(
        out.content,
        "Checking the paper\u{2026}\n\nThey were 12\u{2013}17 [cit_1]."
    );
    let streamed: String = drain(&mut rx)
        .into_iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, out.content);
    assert_eq!(out.citations.len(), 1);
    assert_eq!(out.citations[0].quote, "aged 12 to 17 years");
    let proposal = out.decision_proposal.unwrap();
    assert_eq!(proposal.status, ProposalStatus::Pending);
    assert_eq!(proposal.suggested_decision, Decision::Include);
    assert_eq!(out.usage.input_tokens, 100);

    let requests = requests.lock().unwrap();
    let messages = requests[0]["messages"].as_array().unwrap();
    assert_eq!(messages[1]["content"], "Earlier answer.");
    assert_eq!(messages[2]["content"], "How old were they?");
    assert_eq!(requests[0]["stream"], true);
    assert_eq!(tool_results(&requests[1]).len(), 2);
    let replayed = requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m.get("tool_calls").is_some())
        .unwrap();
    assert_eq!(
        replayed["reasoning_details"],
        json!([{ "type": "reasoning.text", "index": 0, "text": "Check the ages.", "signature": "sig" }])
    );
}

#[tokio::test]
async fn openrouter_sends_the_reasoning_effort_only_when_chosen() {
    for effort in [Some("low"), Some("medium"), Some("high"), None] {
        let (orchestrator, requests) = serve(|_| {
            assistant(
                Some("[{\"title\":\"RCT\",\"description\":\"R.\",\"is_inclusion\":true}]"),
                vec![],
            )
        })
        .await;
        // The draft itself is not under test, only the request.
        let _ = orchestrator
            .with_reasoning_effort(effort.map(String::from))
            .draft_criteria_from_protocol("Include RCTs.", &target("m"))
            .await;
        let sent = requests.lock().unwrap()[0]["reasoning"]["effort"].clone();
        assert_eq!(sent, effort.map_or(Value::Null, |e| json!(e)));
    }
}

/// Stand-in CLIs that log what they were given, to check the effort reaches each process.
#[cfg(unix)]
#[tokio::test]
async fn cli_providers_receive_the_reasoning_effort() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, body: String| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    };
    let claude_log = dir.path().join("claude.log");
    let codex_log = dir.path().join("codex.log");
    let claude = script(
        "claude",
        format!(
            "printf '%s\\n' \"$@\" > '{}'\ncat >/dev/null\necho '{{\"type\":\"result\"}}'\n",
            claude_log.display()
        ),
    );
    let codex = script(
        "codex",
        format!(
            r#"case "$*" in *"mcp list"*) echo '[]'; exit 0;; esac
while read -r line; do
  printf '%s\n' "$line" >> '{}'
  case "$line" in
    *'"method":"initialize"'*) echo '{{"id":1,"result":{{}}}}';;
    *thread/start*) echo '{{"id":2,"result":{{"thread":{{"id":"t"}}}}}}';;
    *turn/start*) echo '{{"method":"turn/completed","params":{{}}}}';;
  esac
done
"#,
            codex_log.display()
        ),
    );
    let orchestrator = Orchestrator {
        claude_binary: Some(claude),
        codex_binary: Some(codex),
        ..Default::default()
    }
    .with_reasoning_effort(Some("high".into()));
    let paper = common::request();
    let request = ChatRequest {
        doc: paper.doc,
        criteria: paper.criteria,
        history: vec![],
        message: "How old were they?".into(),
        assessments: vec![],
        current_decision: None,
        suggestion: None,
        other: None,
    };

    for kind in [ProviderKind::Claude, ProviderKind::Codex] {
        let target = ProviderTarget {
            kind,
            model: None,
            api_key: None,
            local: None,
        };
        orchestrator
            .stream_paper_chat(&request, &target, None)
            .await
            .unwrap();
    }

    let claude_args = std::fs::read_to_string(claude_log).unwrap();
    assert!(claude_args.contains("--effort\nhigh\n"), "{claude_args}");
    let codex_frames = std::fs::read_to_string(codex_log).unwrap();
    let turn = codex_frames
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|frame| frame["method"] == "turn/start")
        .unwrap();
    assert_eq!(turn["params"]["effort"], "high");
}

#[tokio::test]
async fn draft_flags_reasserts_schema_after_protocol_and_returns_usage() {
    let (orchestrator,requests)=serve(|_|assistant(Some(r#"{"include":["RCT","clinical trial"],"exclude":["case report"],"neutral":["rct","recruitment"]}"#),vec![])).await;
    let (flags, usage) = orchestrator
        .draft_flags("Include clinical trials.", &target("m"))
        .await
        .unwrap();
    assert_eq!(usage.input_tokens, 100);
    let json = serde_json::to_value(flags).unwrap();
    assert_eq!(json["include"], json!(["rct", "clinical trial"]));
    assert_eq!(json["neutral"], json!(["recruitment"]));
    let requests = requests.lock().unwrap();
    assert!(requests[0].get("tools").is_none());
    let prompt = requests[0]["messages"][1]["content"].as_str().unwrap();
    let (_, task) = prompt.split_once("Include clinical trials.").unwrap();
    assert!(task.contains(r#"{"include":[],"exclude":[],"neutral":[]}"#));
}

#[tokio::test]
async fn discussion_can_correct_screening_with_verified_quotes() {
    let end = |reason: &str| json!({"choices":[{"delta":{},"finish_reason":reason}]});
    let (orchestrator,_)=serve_sse(vec![
        vec![fragment(0,Some("a"),Some("record_criterion"),r#"{"criterion_id":"c-age","verdict":"met","note":"Adolescents","citations":[{"chunk_id":"p1_c1","quote":"aged 12 to 17 years"}]}"#),end("tool_calls")],
        vec![fragment(0,Some("b"),Some("recommend_decision"),r#"{"decision":"include","reason":"Adolescents enrolled"}"#),end("tool_calls")],
        vec![delta(json!({"content":"They were **12–17** [cit_1]."})),end("stop")]
    ]).await;
    let paper = common::request();
    let request = ChatRequest {
        doc: paper.doc,
        criteria: paper.criteria,
        history: vec![],
        message: "Check the ages again.".into(),
        assessments: vec![],
        current_decision: Some(Decision::Exclude),
        suggestion: Some((Decision::Exclude, "Adults".into())),
        other: None,
    };
    let out = orchestrator
        .stream_paper_chat(&request, &target("m"), None)
        .await
        .unwrap();
    assert_eq!(out.recommendation.unwrap().decision, Decision::Include);
    assert_eq!(out.revisions[0].citations[0], out.citations[0]);
    assert!(out.revisions[0].verified);
    assert!(out.decision_proposal.is_none());
}
