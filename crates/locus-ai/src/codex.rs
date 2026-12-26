//! Hardened Codex `app-server` JSON-RPC 2.0 adapter.
//!
//! Safety guarantees for untrusted PDFs:
//! - Runs in a fresh empty temporary directory (`TempDir`).
//! - Passes `--disable` for shell, plugins, apps, browser, computer-use and image tools.
//! - Turns off every MCP server from the user's own Codex config, because Codex would
//!   otherwise load them into the session that reads the PDF.
//! - Disables web search.
//! - Sets `sandbox: "read-only"` and `approvalPolicy: "never"`.
//! - Automatically declines every server-initiated approval request.
//! - Connects only Locus's loopback HTTP MCP server via `-c mcp_servers.locus.*`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tracing::debug;

use crate::binary_lookup::find_codex_binary;
use crate::{AiError, EventSink, StreamEvent, UsageMetrics, emit};

const RPC_TIMEOUT: Duration = Duration::from_secs(90);

const DISABLED_FEATURES: &[&str] = &[
    "shell_tool",
    "plugins",
    "apps",
    "computer_use",
    "browser_use",
    "browser_use_external",
    "in_app_browser",
    "image_generation",
    "view_image",
    "multi_agent",
];

#[derive(Clone, Debug, Default)]
pub struct CodexRunConfig {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub system_prompt: Option<String>,
    pub mcp_url: Option<String>,
    pub mcp_bearer_token: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CodexTurnOutput {
    pub text: String,
    pub tool_calls: Vec<String>,
    pub stop_reason: String,
    pub model: Option<String>,
    pub usage: UsageMetrics,
}

/// Extras that the public `CodexRunConfig` has no field for.
pub(crate) struct CodexTurnExtras {
    pub output_schema: Option<Value>,
    pub images_png: Vec<Vec<u8>>,
    pub events: Option<EventSink>,
    pub timeout: Duration,
}

impl Default for CodexTurnExtras {
    fn default() -> Self {
        Self {
            output_schema: None,
            images_png: Vec::new(),
            events: None,
            timeout: RPC_TIMEOUT,
        }
    }
}

pub(crate) fn feature_lockdown_args() -> Vec<String> {
    DISABLED_FEATURES
        .iter()
        .flat_map(|f| ["--disable".to_string(), (*f).to_string()])
        .collect()
}

pub(crate) async fn list_disabled_user_mcp_args(
    bin: &Path,
    cwd: &Path,
    timeout: Duration,
) -> Result<Vec<String>, AiError> {
    let mut cmd = Command::new(bin);
    cmd.args(feature_lockdown_args())
        .args(["mcp", "list", "--json"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let listing = tokio::time::timeout(timeout, cmd.output())
    .await
    .map_err(|_| AiError::Process("`codex mcp list` timed out".into()))?
    .map_err(|e| AiError::Process(format!("failed to run `codex mcp list`: {e}")))?;
    if !listing.status.success() {
        return Err(AiError::Process(format!(
            "cannot isolate Codex, `codex mcp list` failed: {}",
            String::from_utf8_lossy(&listing.stderr)
        )));
    }
    disable_user_mcp_args(&String::from_utf8_lossy(&listing.stdout))
}

/// `-c` overrides turning off each server named in `codex mcp list --json` output.
fn disable_user_mcp_args(listing: &str) -> Result<Vec<String>, AiError> {
    let servers: Vec<Value> = serde_json::from_str(listing.trim())
        .map_err(|e| AiError::Protocol(format!("parse `codex mcp list --json`: {e}")))?;
    let mut args = Vec::new();
    for server in &servers {
        let name = server
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| {
                !n.is_empty()
                    && n.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
            .ok_or_else(|| {
                AiError::Protocol(format!(
                    "cannot isolate Codex: unsupported MCP server entry {server}"
                ))
            })?;
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{name}.enabled=false"));
    }
    Ok(args)
}

/// Build `-c` TOML override flags and secret env vars for forwarding Locus's HTTP MCP server to `codex app-server`.
pub fn build_codex_mcp_overrides(
    mcp_url: Option<&str>,
    bearer_token: Option<&str>,
) -> (Vec<String>, Vec<(String, String)>) {
    let mut args = Vec::new();
    let mut envs = Vec::new();
    let Some(url) = mcp_url.map(str::trim).filter(|u| !u.is_empty()) else {
        return (args, envs);
    };

    let encoded_url = serde_json::to_string(url).unwrap_or_else(|_| format!("\"{url}\""));
    args.push("-c".to_string());
    args.push(format!("mcp_servers.locus.url={encoded_url}"));

    if let Some(tok) = bearer_token.map(str::trim).filter(|t| !t.is_empty()) {
        args.push("-c".to_string());
        args.push("mcp_servers.locus.bearer_token_env_var=\"LOCUS_MCP_TOKEN\"".to_string());
        envs.push(("LOCUS_MCP_TOKEN".to_string(), tok.to_string()));
    }
    (args, envs)
}

/// Params for `turn/start`. Unlike the other providers, Codex defaults to `low` effort.
/// `"max"` is passed through: it is its own level, above `"xhigh"`, on current Codex models.
fn turn_start_params(
    config: &CodexRunConfig,
    thread_id: &str,
    input: Vec<Value>,
    output_schema: Option<Value>,
) -> Value {
    let effort = match config
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(e) if e.eq_ignore_ascii_case("max") => "max",
        Some(e) if e.eq_ignore_ascii_case("low") => "low",
        Some(e) if e.eq_ignore_ascii_case("medium") => "medium",
        Some(e) if e.eq_ignore_ascii_case("high") => "high",
        Some(e) if e.eq_ignore_ascii_case("xhigh") => "xhigh",
        Some(other) => other,
        None => "low",
    };
    let mut params = json!({
        "threadId": thread_id,
        "approvalPolicy": "never",
        "sandbox": "read-only",
        "effort": effort,
        "summary": "auto",
        "input": input
    });
    if let Some(ref model) = config.model
        && !model.trim().is_empty()
    {
        params["model"] = json!(model.trim());
    }
    if let Some(schema) = output_schema {
        params["outputSchema"] = schema;
    }
    params
}

/// A locked-down `codex app-server` that has completed the `initialize` handshake, for
/// short account and model queries that never start a thread. Dropping it kills the process.
pub(crate) struct CodexProbe {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    next_id: u64,
    // Declared last so the process is killed before its folder is removed.
    _cwd: tempfile::TempDir,
}

impl CodexProbe {
    /// Callers bound the whole exchange with their own timeout.
    pub(crate) async fn start(bin: &Path) -> Result<Self, AiError> {
        let cwd = tempfile::tempdir()
            .map_err(|e| AiError::Process(format!("failed to create isolated cwd: {e}")))?;
        // Disable user-configured MCP servers when listing succeeds so a probe does not
        // boot personal MCP servers; keep feature lockdown and empty cwd either way.
        let disable_user_mcp = list_disabled_user_mcp_args(bin, cwd.path(), Duration::from_secs(3))
            .await
            .unwrap_or_default();

        let mut cmd = Command::new(bin);
        cmd.arg("app-server")
            .args(feature_lockdown_args())
            .args(&disable_user_mcp)
            .args(["-c", "web_search=\"disabled\""])
            .current_dir(cwd.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = cmd
            .spawn()
            .map_err(|e| AiError::Process(format!("failed to spawn {}: {e}", bin.display())))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AiError::Protocol("missing codex stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AiError::Protocol("missing codex stdout".into()))?;

        let mut probe = Self {
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            next_id: 1,
            _cwd: cwd,
        };
        probe
            .request(
                "initialize",
                json!({
                    "clientInfo": {
                        "name": "locus",
                        "title": "Locus",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "capabilities": {}
                }),
            )
            .await?;
        write_frame(
            &mut probe.stdin,
            json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        )
        .await?;
        Ok(probe)
    }

    /// Send one request and return the whole reply, including any `error`.
    pub(crate) async fn request(&mut self, method: &str, params: Value) -> Result<Value, AiError> {
        let id = self.next_id;
        self.next_id += 1;
        write_frame(
            &mut self.stdin,
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        )
        .await?;
        read_response(&mut self.lines, &mut self.stdin, id).await
    }

    pub(crate) async fn shutdown(mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

pub struct CodexClient {
    binary_override: Option<PathBuf>,
}

impl Default for CodexClient {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexClient {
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
        find_codex_binary().ok_or_else(|| AiError::MissingBinary("codex".into()))
    }

    /// Execute one isolated turn via `codex app-server` in an empty folder with `shell_tool` disabled.
    pub async fn run_turn(
        &self,
        prompt: &str,
        config: &CodexRunConfig,
    ) -> Result<CodexTurnOutput, AiError> {
        self.run_turn_with(prompt, config, CodexTurnExtras::default())
            .await
    }

    pub(crate) async fn run_turn_with(
        &self,
        prompt: &str,
        config: &CodexRunConfig,
        extras: CodexTurnExtras,
    ) -> Result<CodexTurnOutput, AiError> {
        let bin = self.resolve_binary()?;
        let sandbox_dir = tempfile::tempdir()
            .map_err(|e| AiError::Process(format!("failed to create isolated cwd: {e}")))?;

        let (mcp_args, mcp_envs) = build_codex_mcp_overrides(
            config.mcp_url.as_deref(),
            config.mcp_bearer_token.as_deref(),
        );

        let disable_user_mcp =
            list_disabled_user_mcp_args(&bin, sandbox_dir.path(), Duration::from_secs(20)).await?;

        let image_dir = tempfile::tempdir()
            .map_err(|e| AiError::Process(format!("failed to create image folder: {e}")))?;
        let mut input = vec![json!({ "type": "text", "text": prompt })];
        for (idx, png) in extras.images_png.iter().enumerate() {
            let path = image_dir.path().join(format!("page-{idx}.png"));
            tokio::fs::write(&path, png)
                .await
                .map_err(|e| AiError::Process(format!("write page image: {e}")))?;
            input.push(json!({ "type": "localImage", "path": path }));
        }

        let mut cmd = Command::new(&bin);
        cmd.arg("app-server")
            .args(feature_lockdown_args())
            .args(&disable_user_mcp)
            .args(["-c", "web_search=\"disabled\""])
            .args(&mcp_args)
            .current_dir(sandbox_dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        for (k, v) in mcp_envs {
            cmd.env(k, v);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| AiError::Process(format!("failed to spawn {}: {e}", bin.display())))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| AiError::Protocol("missing codex stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AiError::Protocol("missing codex stdout".into()))?;
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!(target: "locus_ai::codex::stderr", "{line}");
                }
            });
        }

        let mut lines = BufReader::new(stdout).lines();

        let events = extras.events.as_ref();

        let result = tokio::time::timeout(extras.timeout, async {
            // 1. initialize
            write_frame(
                &mut stdin,
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "clientInfo": {
                            "name": "locus",
                            "title": "Locus",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "capabilities": {}
                    }
                }),
            )
            .await?;

            wait_for_id(&mut lines, &mut stdin, 1).await?;

            // 2. initialized notification
            write_frame(
                &mut stdin,
                json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
            )
            .await?;

            // 3. thread/start (read-only, approvalPolicy: never, isolated empty cwd)
            let mut thread_params = json!({
                "cwd": sandbox_dir.path().display().to_string(),
                "approvalPolicy": "never",
                "sandbox": "read-only"
            });
            if let Some(ref model) = config.model {
                if !model.trim().is_empty() {
                    thread_params["model"] = json!(model.trim());
                }
            }
            if let Some(ref sys) = config.system_prompt {
                if !sys.trim().is_empty() {
                    thread_params["developerInstructions"] = json!(sys.trim());
                }
            }
            write_frame(
                &mut stdin,
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "thread/start",
                    "params": thread_params
                }),
            )
            .await?;

            let thread_resp = wait_for_id(&mut lines, &mut stdin, 2).await?;
            let thread_id = thread_resp
                .pointer("/result/thread/id")
                .or_else(|| thread_resp.pointer("/result/threadId"))
                .or_else(|| thread_resp.pointer("/result/id"))
                .and_then(Value::as_str)
                .ok_or_else(|| AiError::Protocol(format!("missing thread id in {thread_resp}")))?
                .to_string();
            let model = thread_resp
                .pointer("/result/model")
                .and_then(Value::as_str)
                .map(String::from);

            // 4. turn/start
            let turn_params = turn_start_params(config, &thread_id, input, extras.output_schema);

            write_frame(
                &mut stdin,
                json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "turn/start",
                    "params": turn_params
                }),
            )
            .await?;

            let mut full_text = String::new();
            let mut saw_delta = false;
            let mut tool_calls = Vec::new();
            let mut stop_reason = "completed".to_string();
            let mut usage = UsageMetrics::default();
            let mut delta_item = String::new();

            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };

                // Check error on turn/start response
                if val.get("id") == Some(&json!(3)) {
                    if let Some(err) = val.get("error") {
                        return Err(AiError::Process(format!("codex turn/start failed: {err}")));
                    }
                    continue;
                }

                if let Some(reply) = refusal_for(&val) {
                    write_frame(&mut stdin, reply).await?;
                    continue;
                }

                let Some(method) = val.get("method").and_then(Value::as_str) else {
                    continue;
                };
                let params = val.get("params").unwrap_or(&Value::Null);

                match method {
                    "item/agentMessage/delta" => {
                        if let Some(t) = params
                            .get("delta")
                            .or_else(|| params.get("text"))
                            .and_then(Value::as_str)
                        {
                            saw_delta = true;
                            let item = params.get("itemId").and_then(Value::as_str).unwrap_or("");
                            let new_message = item != delta_item && !full_text.is_empty();
                            delta_item = item.to_string();
                            let delta = if new_message {
                                format!("\n\n{t}")
                            } else {
                                t.to_string()
                            };
                            full_text.push_str(&delta);
                            emit(events, StreamEvent::TextDelta { text: delta });
                        }
                    }
                    "item/reasoning/summaryTextDelta" => {
                        if let Some(t) = params.get("delta").and_then(Value::as_str) {
                            emit(events, StreamEvent::ThinkingDelta { text: t.into() });
                        }
                    }
                    "thread/tokenUsage/updated" => {
                        let count = |key: &str| {
                            params
                                .pointer(&format!("/tokenUsage/total/{key}"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                        };
                        usage.input_tokens = count("inputTokens");
                        usage.output_tokens = count("outputTokens");
                    }
                    "item/started" => {
                        if let Some(item) = params.get("item") {
                            let ty = item.get("type").and_then(Value::as_str).unwrap_or("");
                            if matches!(
                                ty,
                                "mcpToolCall" | "mcp_tool_call" | "toolCall" | "tool_call"
                            ) {
                                let name = item
                                    .get("tool")
                                    .or_else(|| item.get("name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("tool");
                                tool_calls.push(name.to_string());
                            }
                        }
                    }
                    "item/completed" => {
                        if let Some(item) = params.get("item") {
                            let ty = item.get("type").and_then(Value::as_str).unwrap_or("");
                            if !saw_delta
                                && matches!(ty, "agentMessage" | "agent_message" | "message")
                            {
                                if let Some(t) = item.get("text").and_then(Value::as_str) {
                                    full_text.push_str(t);
                                    emit(events, StreamEvent::TextDelta { text: t.into() });
                                }
                            }
                        }
                    }
                    "turn/completed" => {
                        let status = params
                            .pointer("/turn/status")
                            .or_else(|| params.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or("completed");
                        if status.eq_ignore_ascii_case("failed")
                            || status.eq_ignore_ascii_case("error")
                        {
                            let msg = params
                                .pointer("/turn/error/message")
                                .or_else(|| params.pointer("/error/message"))
                                .and_then(Value::as_str)
                                .unwrap_or("codex turn failed");
                            return Err(AiError::Process(msg.to_string()));
                        }
                        stop_reason = status.to_string();
                        break;
                    }
                    "turn/failed" | "error" => {
                        let msg = params
                            .pointer("/error/message")
                            .or_else(|| params.get("message"))
                            .and_then(Value::as_str)
                            .unwrap_or("codex error");
                        return Err(AiError::Process(msg.to_string()));
                    }
                    _ => {}
                }
            }

            Ok(CodexTurnOutput {
                text: full_text,
                tool_calls,
                stop_reason,
                model,
                usage,
            })
        })
        .await;

        let _ = child.kill().await;
        let _ = child.wait().await;
        drop(sandbox_dir);

        match result {
            Ok(inner) => inner,
            Err(_) => Err(AiError::Process("codex turn timed out".into())),
        }
    }
}

async fn write_frame(stdin: &mut tokio::process::ChildStdin, val: Value) -> Result<(), AiError> {
    let mut s = serde_json::to_string(&val)
        .map_err(|e| AiError::Protocol(format!("serialize jsonrpc: {e}")))?;
    s.push('\n');
    stdin
        .write_all(s.as_bytes())
        .await
        .map_err(|e| AiError::Process(format!("write codex stdin: {e}")))?;
    stdin
        .flush()
        .await
        .map_err(|e| AiError::Process(format!("flush codex stdin: {e}")))?;
    Ok(())
}

async fn wait_for_id(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    stdin: &mut tokio::process::ChildStdin,
    expected_id: u64,
) -> Result<Value, AiError> {
    let val = read_response(lines, stdin, expected_id).await?;
    match val.get("error") {
        Some(err) => Err(AiError::Protocol(format!("codex RPC error: {err}"))),
        None => Ok(val),
    }
}

/// The reply to `expected_id`, which may carry an `error`. Server requests are refused.
async fn read_response(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    stdin: &mut tokio::process::ChildStdin,
    expected_id: u64,
) -> Result<Value, AiError> {
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if let Some(reply) = refusal_for(&val) {
            write_frame(stdin, reply).await?;
            continue;
        }
        if val.get("id") == Some(&json!(expected_id)) {
            return Ok(val);
        }
    }
    Err(AiError::Process(format!(
        "codex stdout closed before responding to id {expected_id}"
    )))
}

/// Every server-initiated request gets a refusal, so none can hang the turn or gain access.
pub(crate) fn refusal_for(val: &Value) -> Option<Value> {
    let id = val.get("id")?;
    let method = val.get("method")?.as_str()?.to_ascii_lowercase();
    Some(if method.contains("approval") {
        json!({ "jsonrpc": "2.0", "id": id, "result": { "decision": "decline" } })
    } else if method.contains("elicitation") {
        json!({ "jsonrpc": "2.0", "id": id, "result": { "action": "decline" } })
    } else {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": "Locus does not serve this request" }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_start_carries_the_reasoning_effort() {
        for (effort, sent) in [
            (Some("low"), "low"),
            (Some("medium"), "medium"),
            (Some("high"), "high"),
            (Some("max"), "max"),
            (Some("MAX"), "max"),
            (Some("xhigh"), "xhigh"),
            (None, "low"),
        ] {
            let config = CodexRunConfig {
                effort: effort.map(String::from),
                ..Default::default()
            };
            let params = turn_start_params(&config, "t1", Vec::new(), None);
            assert!(params.get("outputSchema").is_none());
            assert_eq!(params["effort"], sent);
            assert_eq!(params["threadId"], "t1");
        }
    }

    #[test]
    fn keyword_turn_constrains_codex_to_three_lists() {
        let params = turn_start_params(
            &CodexRunConfig::default(),
            "t",
            vec![],
            Some(crate::flag_draft::schema()),
        );
        let schema = &params["outputSchema"];
        assert_eq!(schema["required"], json!(["include", "exclude", "neutral"]));
        assert_eq!(schema["additionalProperties"], false);
        for bucket in ["include", "exclude", "neutral"] {
            assert_eq!(
                schema["properties"][bucket],
                json!({"type":"array","items":{"type":"string"}})
            );
        }
    }

    #[test]
    fn every_listed_user_mcp_server_is_disabled() {
        let args = disable_user_mcp_args(
            r#"[{"name":"minimal_mail","enabled":true},{"name":"node_repl","enabled":true}]"#,
        )
        .unwrap();
        assert_eq!(
            args,
            [
                "-c",
                "mcp_servers.minimal_mail.enabled=false",
                "-c",
                "mcp_servers.node_repl.enabled=false"
            ]
        );
        assert!(disable_user_mcp_args(r#"[{"name":"a.b"}]"#).is_err());
        assert!(disable_user_mcp_args("Error: nope").is_err());
    }

    #[test]
    fn server_requests_are_refused_and_notifications_ignored() {
        let approval = json!({ "id": 7, "method": "item/commandExecution/requestApproval" });
        assert_eq!(
            refusal_for(&approval).unwrap()["result"]["decision"],
            "decline"
        );
        let elicit = json!({ "id": 8, "method": "mcpServer/elicitation/request" });
        assert_eq!(refusal_for(&elicit).unwrap()["result"]["action"], "decline");
        assert!(refusal_for(&json!({ "method": "turn/completed" })).is_none());
        assert!(refusal_for(&json!({ "id": 3, "result": {} })).is_none());
    }
}
