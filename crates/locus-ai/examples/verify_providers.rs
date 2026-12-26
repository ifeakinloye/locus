//! Groundwork verification harness for `locus-ai`.
//! Exercises a real `cite` tool call through Claude CLI (MCP), Codex app-server (MCP),
//! and OpenRouter (live if API key configured, else local mock server exercising the exact HTTP + function-call loop).

use std::sync::Arc;

use axum::routing::post;
use axum::{Json, Router};
use locus_ai::{
    ClaudeClient, ClaudeRunConfig, CodexClient, CodexRunConfig, LocusMcpServer, OpenRouterClient,
    OpenRouterKeyStore, OpenRouterRunConfig, ScreeningToolSession, check_claude_auth,
    check_codex_auth,
};
use locus_core::{Criterion, CriterionKind};
use locus_pdf::{ExtractedDocument, NormRect, OcrWord, PageText};
use serde_json::{Value, json};
use tokio::net::TcpListener;

fn sample_doc_and_criteria() -> (Arc<ExtractedDocument>, Vec<Criterion>) {
    let words = [
        ("This", 0.10),
        ("multicenter", 0.16),
        ("randomized", 0.28),
        ("controlled", 0.40),
        ("trial", 0.51),
        ("enrolled", 0.57),
        ("420", 0.66),
        ("pediatric", 0.71),
        ("inpatients", 0.81),
    ]
    .into_iter()
    .map(|(text, x)| OcrWord {
        text: text.into(),
        rect: NormRect {
            x,
            y: 0.15,
            w: 0.08,
            h: 0.025,
        },
    })
    .collect();
    let doc = Arc::new(ExtractedDocument::from_pages(vec![PageText::from_ocr_words(
        words,
    )]));
    let criteria = vec![Criterion {
        id: "c1".into(),
        project_id: "proj1".into(),
        position: 0,
        title: "Pediatric randomized trial".into(),
        description: "Must be an RCT enrolling pediatric inpatients.".into(),
        kind: CriterionKind::Inclusion,
        options: vec![],
        approved: true,
    }];
    (doc, criteria)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (doc, criteria) = sample_doc_and_criteria();
    let prompt = format!(
        "Paper text:\n{}\n\nCall the `cite` tool ONCE with chunk_id \"p1_c1\" and an exact verbatim quote from the paper proving it enrolled pediatric inpatients. Then reply with a one-sentence confirmation.",
        doc.prompt_text()
    );

    // 1. Claude CLI via local MCP server (hardened flags)
    println!("=== 1. Claude CLI ===");
    let claude_auth = check_claude_auth().await;
    println!("Auth: {claude_auth:?}");
    if claude_auth.logged_in {
        let session = Arc::new(ScreeningToolSession::new(Arc::clone(&doc), criteria.clone()));
        let mcp = Arc::new(LocusMcpServer::new(Arc::clone(&session)))
            .start()
            .await?;
        let client = ClaudeClient::new();
        let cfg = ClaudeRunConfig {
            model: Some("haiku".into()),
            effort: Some("low".into()),
            system_prompt: Some("You are a systematic review screener. Use the provided locus MCP tools only.".into()),
            mcp_url: Some(mcp.url.clone()),
            mcp_bearer_token: Some(mcp.bearer_token.clone()),
            persist_session: false,
        };
        match client.run_turn(&prompt, &cfg).await {
            Ok(out) => {
                let cits = session.citations();
                println!(
                    "Claude OK: tool_calls={:?}, verified_citations={}, text={:?}",
                    out.tool_calls,
                    cits.len(),
                    out.text.trim()
                );
                assert!(!cits.is_empty(), "expected Claude to call cite and produce a verified citation");
            }
            Err(e) => {
                println!("Claude FAILED: {e}");
                return Err(e.into());
            }
        }
        mcp.shutdown();
    } else {
        println!("Claude skipped (not logged in)");
    }

    // 2. Codex app-server via local MCP server (read-only + --disable shell_tool)
    println!("\n=== 2. Codex app-server ===");
    let codex_auth = check_codex_auth().await;
    println!("Auth: {codex_auth:?}");
    if codex_auth.logged_in {
        let session = Arc::new(ScreeningToolSession::new(Arc::clone(&doc), criteria.clone()));
        let mcp = Arc::new(LocusMcpServer::new(Arc::clone(&session)))
            .start()
            .await?;
        let client = CodexClient::new();
        let cfg = CodexRunConfig {
            model: None,
            effort: Some("low".into()),
            system_prompt: Some("You are a systematic review screener. Use the provided locus MCP tools only.".into()),
            mcp_url: Some(mcp.url.clone()),
            mcp_bearer_token: Some(mcp.bearer_token.clone()),
        };
        match client.run_turn(&prompt, &cfg).await {
            Ok(out) => {
                let cits = session.citations();
                println!(
                    "Codex OK: tool_calls={:?}, verified_citations={}, text={:?}",
                    out.tool_calls,
                    cits.len(),
                    out.text.trim()
                );
                assert!(!cits.is_empty(), "expected Codex to call cite and produce a verified citation");
            }
            Err(e) => {
                println!("Codex FAILED: {e}");
                return Err(e.into());
            }
        }
        mcp.shutdown();
    } else {
        println!("Codex skipped (not logged in)");
    }

    // 3. OpenRouter function calling
    println!("\n=== 3. OpenRouter ===");
    match OpenRouterKeyStore::load_api_key() {
        Ok(Some(_)) => {
            let session = Arc::new(ScreeningToolSession::new(Arc::clone(&doc), criteria.clone()));
            let client = OpenRouterClient::new();
            let cfg = OpenRouterRunConfig {
                system_prompt: "You are a systematic review screener. Call the cite tool.".into(),
                ..Default::default()
            };
            let out = client.run_with_tools(&prompt, Arc::clone(&session), &cfg).await?;
            let cits = session.citations();
            println!(
                "OpenRouter LIVE OK: tool_calls={:?}, verified_citations={}, text={:?}",
                out.tool_calls,
                cits.len(),
                out.text.trim()
            );
            assert!(!cits.is_empty());
        }
        _ => {
            println!("No OpenRouter API key in keyring/env; running full HTTP + function-call loop against local loopback server...");
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let addr = listener.local_addr()?;
            let app = Router::new().route(
                "/chat/completions",
                post(|Json(body): Json<Value>| async move {
                    let msgs = body
                        .get("messages")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let has_tool_result = msgs
                        .iter()
                        .any(|m| m.get("role").and_then(Value::as_str) == Some("tool"));
                    if !has_tool_result {
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": null,
                                    "tool_calls": [{
                                        "id": "call_or_1",
                                        "type": "function",
                                        "function": {
                                            "name": "cite",
                                            "arguments": "{\"chunk_id\":\"p1_c1\",\"quote\":\"enrolled 420 pediatric inpatients\"}"
                                        }
                                    }]
                                }
                            }]
                        }))
                    } else {
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": "Verified pediatric inpatient enrollment via cite tool."
                                }
                            }]
                        }))
                    }
                }),
            );
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });

            let session = Arc::new(ScreeningToolSession::new(Arc::clone(&doc), criteria.clone()));
            let client = OpenRouterClient::with_api_key("test-key-local");
            let cfg = OpenRouterRunConfig {
                base_url: format!("http://{addr}/chat/completions"),
                model: "test-model".into(),
                system_prompt: "Screen paper.".into(),
                ..Default::default()
            };
            let out = client.run_with_tools(&prompt, Arc::clone(&session), &cfg).await?;
            let cits = session.citations();
            println!(
                "OpenRouter LOOPBACK OK: tool_calls={:?}, verified_citations={}, text={:?}",
                out.tool_calls,
                cits.len(),
                out.text.trim()
            );
            assert_eq!(cits.len(), 1);
            server.abort();
        }
    }

    Ok(())
}
