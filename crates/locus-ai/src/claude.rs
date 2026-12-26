//! Hardened Claude Code CLI adapter.
//!
//! Safety guarantees for untrusted PDFs:
//! - Runs in a fresh empty temporary directory (`TempDir`).
//! - Passes `--tools ""` to disable all built-in tools (Bash, Read, Edit, WebFetch, etc.).
//! - Passes `--strict-mcp-config` and `--mcp-config <ephemeral>` so ONLY Locus's MCP server is loaded.
//! - Passes `--allowedTools mcp__locus__*` so ONLY Locus's MCP tools are allowed.
//! - Passes `--setting-sources ""` and `--disable-slash-commands` so user/project settings and skills are not loaded.
//! - Does NOT pass `--bare`, preserving the user's Claude.ai subscription sign-in.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use base64::Engine as _;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tracing::debug;
use uuid::Uuid;

use crate::binary_lookup::find_claude_binary;
use crate::limits::{ProviderQuota, parse_claude_rate_limit_event};
use crate::{AiError, EventSink, StreamEvent, UsageMetrics, emit};

const VALID_CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Debug, Default)]
pub struct ClaudeRunConfig {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub system_prompt: Option<String>,
    pub mcp_url: Option<String>,
    pub mcp_bearer_token: Option<String>,
    pub persist_session: bool,
}

#[derive(Clone, Debug)]
pub struct ClaudeTurnOutput {
    pub text: String,
    pub tool_calls: Vec<String>,
    pub stop_reason: String,
    pub model: Option<String>,
    pub usage: UsageMetrics,
}

/// Extras that the public `ClaudeRunConfig` has no field for.
#[derive(Default)]
pub(crate) struct ClaudeTurnExtras {
    pub images_png: Vec<Vec<u8>>,
    pub events: Option<EventSink>,
    pub quota_sink: Option<tokio::sync::mpsc::UnboundedSender<ProviderQuota>>,
}

struct TempFileGuard {
    path: PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Construct hardened `claude` CLI arguments. Never includes `--bare`.
pub fn build_safe_claude_args(
    config: &ClaudeRunConfig,
    mcp_config_path: Option<&Path>,
) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        "--output-format".to_string(),
        "stream-json".to_string(),
        "--verbose".to_string(),
        "--include-partial-messages".to_string(),
        "--tools".to_string(),
        String::new(),
        "--strict-mcp-config".to_string(),
        "--setting-sources".to_string(),
        String::new(),
        "--disable-slash-commands".to_string(),
    ];

    if !config.persist_session {
        args.push("--no-session-persistence".to_string());
    }

    if let Some(model) = config
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        args.push("--model".to_string());
        args.push(model.to_string());
    }

    if let Some(effort) = config
        .effort
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .filter(|e| VALID_CLAUDE_EFFORTS.contains(&e.as_str()))
    {
        args.push("--effort".to_string());
        args.push(effort);
    }

    if let Some(sys) = config
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\n') && s.len() <= 2048)
    {
        args.push("--system-prompt".to_string());
        args.push(sys.to_string());
    }

    if let Some(path) = mcp_config_path {
        args.push("--mcp-config".to_string());
        args.push(path.display().to_string());
        args.push("--allowedTools".to_string());
        args.push("mcp__locus__*".to_string());
    }

    args
}

pub struct ClaudeClient {
    binary_override: Option<PathBuf>,
}

impl Default for ClaudeClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeClient {
    pub fn new() -> Self {
        Self {
            binary_override: None,
        }
    }

    pub fn with_binary_path(path: PathBuf) -> Self {
        Self {
            binary_override: Some(path),
        }
    }

    fn resolve_binary(&self) -> Result<PathBuf, AiError> {
        if let Some(ref p) = self.binary_override {
            if p.exists() {
                return Ok(p.clone());
            }
            return Err(AiError::MissingBinary(p.display().to_string()));
        }
        find_claude_binary().ok_or_else(|| AiError::MissingBinary("claude".into()))
    }

    /// Execute one isolated turn against `claude` with the prompt piped via stdin.
    pub async fn run_turn(
        &self,
        prompt: &str,
        config: &ClaudeRunConfig,
    ) -> Result<ClaudeTurnOutput, AiError> {
        self.run_turn_with(prompt, config, ClaudeTurnExtras::default())
            .await
    }

    pub(crate) async fn run_turn_with(
        &self,
        prompt: &str,
        config: &ClaudeRunConfig,
        extras: ClaudeTurnExtras,
    ) -> Result<ClaudeTurnOutput, AiError> {
        let bin = self.resolve_binary()?;
        let sandbox_dir = tempfile::tempdir()
            .map_err(|e| AiError::Process(format!("failed to create isolated cwd: {e}")))?;

        let mcp_guard = match (&config.mcp_url, &config.mcp_bearer_token) {
            (Some(url), token) => Some(write_ephemeral_mcp_config(url, token.as_deref()).await?),
            _ => None,
        };

        let mut combined_prompt = prompt.to_string();
        if let Some(sys) = config
            .system_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && (s.contains('\n') || s.len() > 2048))
        {
            combined_prompt = format!("{sys}\n\n{combined_prompt}");
        }

        let mut args = build_safe_claude_args(config, mcp_guard.as_ref().map(|g| g.path.as_path()));
        // Images go inline on stdin, so the model needs no file-reading tool.
        let input = if extras.images_png.is_empty() {
            combined_prompt
        } else {
            args.extend(["--input-format".to_string(), "stream-json".to_string()]);
            image_message(&combined_prompt, &extras.images_png)
        };

        let mut cmd = Command::new(&bin);
        cmd.args(&args)
            .current_dir(sandbox_dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = cmd
            .spawn()
            .map_err(|e| AiError::Process(format!("failed to spawn {}: {e}", bin.display())))?;

        if let Some(mut stdin) = child.stdin.take() {
            let bytes = input.into_bytes();
            tokio::spawn(async move {
                let _ = stdin.write_all(&bytes).await;
                let _ = stdin.shutdown().await;
            });
        }

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AiError::Protocol("failed to capture claude stdout".into()))?;
        let stderr = child.stderr.take();

        let stderr_task = stderr.map(|pipe| {
            tokio::spawn(async move {
                let mut buf = String::new();
                let mut lines = BufReader::new(pipe).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!(target: "locus_ai::claude::stderr", "{line}");
                    if buf.len() < 16_384 {
                        if !buf.is_empty() {
                            buf.push('\n');
                        }
                        buf.push_str(&line);
                    }
                }
                buf
            })
        });

        let mut lines = BufReader::new(stdout).lines();
        let mut full_text = String::new();
        let mut tool_calls = Vec::new();
        let mut stop_reason = "end_turn".to_string();
        let mut streamed_text = false;
        let mut error_msg: Option<String> = None;
        let mut model = None;
        let mut usage = UsageMetrics::default();
        let events = extras.events.as_ref();
        let push_text = |full: &mut String, text: &str, new_message: bool| {
            let delta = if new_message && !full.is_empty() {
                format!("\n\n{text}")
            } else {
                text.to_string()
            };
            full.push_str(&delta);
            emit(events, StreamEvent::TextDelta { text: delta });
        };

        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            match val.get("type").and_then(Value::as_str).unwrap_or("") {
                "stream_event" => {
                    let inner = val.get("event").unwrap_or(&val);
                    if inner.get("type").and_then(Value::as_str) == Some("message_start") {
                        streamed_text = false;
                    }
                    if let Some(delta) = inner.get("delta") {
                        match delta.get("type").and_then(Value::as_str) {
                            Some("text_delta") => {
                                if let Some(t) = delta.get("text").and_then(Value::as_str) {
                                    push_text(&mut full_text, t, !streamed_text);
                                    streamed_text = true;
                                }
                            }
                            Some("thinking_delta") => {
                                if let Some(t) = delta.get("thinking").and_then(Value::as_str) {
                                    emit(events, StreamEvent::ThinkingDelta { text: t.into() });
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "system" => {
                    if let Some(m) = val.get("model").and_then(Value::as_str) {
                        model = Some(m.to_string());
                    }
                }
                "assistant" => {
                    if let Some(blocks) = val
                        .pointer("/message/content")
                        .or_else(|| val.get("content"))
                        .and_then(Value::as_array)
                    {
                        for block in blocks {
                            match block.get("type").and_then(Value::as_str).unwrap_or("") {
                                "text" if !streamed_text => {
                                    if let Some(t) = block.get("text").and_then(Value::as_str) {
                                        push_text(&mut full_text, t, true);
                                    }
                                }
                                "tool_use" => {
                                    if let Some(name) = block.get("name").and_then(Value::as_str) {
                                        tool_calls.push(name.to_string());
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                "user" => {
                    streamed_text = false;
                }
                "rate_limit_event" => {
                    if let Some(sink) = &extras.quota_sink
                        && let Some(quota) =
                            parse_claude_rate_limit_event(&val, chrono::Utc::now().timestamp())
                    {
                        let _ = sink.send(quota);
                    }
                }
                "result" => {
                    usage = result_usage(&val);
                    let is_err = val
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if is_err {
                        error_msg = val
                            .get("result")
                            .and_then(Value::as_str)
                            .map(String::from)
                            .or_else(|| Some("claude turn returned error".into()));
                    } else if let Some(sr) = val
                        .get("stop_reason")
                        .or_else(|| val.get("subtype"))
                        .and_then(Value::as_str)
                    {
                        stop_reason = sr.to_string();
                    }
                }
                _ => {}
            }
        }

        let status = child
            .wait()
            .await
            .map_err(|e| AiError::Process(format!("failed waiting on claude: {e}")))?;
        let stderr_text = match stderr_task {
            Some(h) => h.await.unwrap_or_default(),
            None => String::new(),
        };
        drop(mcp_guard);
        drop(sandbox_dir);

        if let Some(err) = error_msg {
            return Err(AiError::Process(err));
        }
        if !status.success() {
            let detail = if stderr_text.trim().is_empty() {
                format!("claude exited with status {status}")
            } else {
                stderr_text
            };
            return Err(AiError::Process(detail));
        }

        Ok(ClaudeTurnOutput {
            text: full_text,
            tool_calls,
            stop_reason,
            model,
            usage,
        })
    }
}

fn result_usage(result: &Value) -> UsageMetrics {
    let count = |key: &str| {
        result
            .pointer(&format!("/usage/{key}"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    UsageMetrics {
        input_tokens: count("input_tokens")
            + count("cache_creation_input_tokens")
            + count("cache_read_input_tokens"),
        output_tokens: count("output_tokens"),
        cost_usd: result
            .get("total_cost_usd")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        duration_ms: 0,
    }
}

fn image_message(prompt: &str, images_png: &[Vec<u8>]) -> String {
    let mut content = vec![json!({ "type": "text", "text": prompt })];
    for png in images_png {
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": "image/png",
                "data": base64::engine::general_purpose::STANDARD.encode(png)
            }
        }));
    }
    let line = json!({ "type": "user", "message": { "role": "user", "content": content } });
    format!("{line}\n")
}

async fn write_ephemeral_mcp_config(
    url: &str,
    bearer_token: Option<&str>,
) -> Result<TempFileGuard, AiError> {
    let mut entry = Map::new();
    entry.insert("type".to_string(), json!("http"));
    entry.insert("url".to_string(), json!(url));
    if let Some(tok) = bearer_token.filter(|t| !t.trim().is_empty()) {
        entry.insert(
            "headers".to_string(),
            json!({ "Authorization": format!("Bearer {tok}") }),
        );
    }
    let config = json!({ "mcpServers": { "locus": Value::Object(entry) } });
    let bytes = serde_json::to_vec_pretty(&config)
        .map_err(|e| AiError::Protocol(format!("serialize mcp config: {e}")))?;

    let path = std::env::temp_dir().join(format!("locus-claude-mcp-{}.json", Uuid::new_v4()));
    let std_file = {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(&path)
            .map_err(|e| AiError::Process(format!("create mcp config: {e}")))?
    };
    let guard = TempFileGuard { path };

    let mut file = tokio::fs::File::from_std(std_file);
    file.write_all(&bytes)
        .await
        .map_err(|e| AiError::Process(format!("write mcp config: {e}")))?;
    file.flush()
        .await
        .map_err(|e| AiError::Process(format!("flush mcp config: {e}")))?;
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_claude_args_enforce_lockdown_and_omit_bare() {
        let cfg = ClaudeRunConfig {
            model: Some("claude-sonnet-4-6".into()),
            effort: Some("low".into()),
            system_prompt: Some("Screen strictly.".into()),
            mcp_url: Some("http://127.0.0.1:1234/mcp".into()),
            mcp_bearer_token: Some("tok".into()),
            persist_session: false,
        };
        let args = build_safe_claude_args(&cfg, Some(Path::new("/tmp/mcp.json")));
        assert!(!args.iter().any(|a| a == "--bare"));
        assert!(args.windows(2).any(|w| w == ["--tools", ""]));
        assert!(args.iter().any(|a| a == "--strict-mcp-config"));
        assert!(args.windows(2).any(|w| w == ["--setting-sources", ""]));
        assert!(args.iter().any(|a| a == "--disable-slash-commands"));
        assert!(
            args.windows(2)
                .any(|w| w == ["--allowedTools", "mcp__locus__*"])
        );
    }

    #[test]
    fn claude_args_carry_the_reasoning_effort_only_when_set() {
        for (effort, sent) in [
            ("low", "low"),
            ("medium", "medium"),
            ("high", "high"),
            ("max", "max"),
            ("MAX", "max"),
        ] {
            let cfg = ClaudeRunConfig {
                effort: Some(effort.into()),
                ..Default::default()
            };
            let args = build_safe_claude_args(&cfg, None);
            assert!(args.windows(2).any(|w| w == ["--effort", sent]));
        }
        let args = build_safe_claude_args(&ClaudeRunConfig::default(), None);
        assert!(!args.iter().any(|a| a == "--effort"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rate_limit_event_is_emitted_even_when_turn_fails() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-claude");
        std::fs::write(
            &bin,
            r#"#!/bin/sh
cat >/dev/null
printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.64,"resetsAt":1800000000}}'
printf '%s\n' '{"type":"result","is_error":true,"result":"hit rate limit"}'
exit 1
"#,
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let client = ClaudeClient::with_binary_path(bin);
        let err = client
            .run_turn_with(
                "hi",
                &ClaudeRunConfig::default(),
                ClaudeTurnExtras {
                    quota_sink: Some(tx),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("hit rate limit"), "{err}");

        let quota = rx.try_recv().expect("expected quota update on failed turn");
        assert_eq!(quota.provider, crate::ProviderKind::Claude);
        assert_eq!(quota.windows.len(), 1);
        assert!((quota.windows[0].used_percent - 64.0).abs() < 0.01);
    }
}
