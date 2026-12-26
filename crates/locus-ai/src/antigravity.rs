//! Antigravity CLI (`agy`) adapter.
//!
//! The CLI has no switch that turns its built-in tools (shell, file, web, subagent) off, and
//! a headless run needs `--dangerously-skip-permissions`. So a turn over an untrusted PDF
//! is locked down in layers, each checked against CLI 1.6.1:
//! - `HOME` is a fresh temporary folder, so the user's `GEMINI.md`, MCP servers, hooks,
//!   plugins and history are not loaded, and nothing from the paper is kept. On macOS only
//!   `Library/Keychains` is linked back in, which is where the CLI finds its sign-in.
//! - That folder's MCP config lists only Locus's server.
//! - `--settings` denies commands, file access and URLs.
//! - A `PreToolUse` hook denies every tool except the MCP call. A broken hook fails open,
//!   which is why the deny rules above do not rely on it.
//! - A turn is stopped if any other tool is reported as having run.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tracing::debug;

use crate::binary_lookup::find_antigravity_binary;
use crate::{AiError, EventSink, StreamEvent, UsageMetrics, emit};

/// Used when no model is chosen. Each run has a fresh `HOME`, so the user's own choice in
/// the CLI does not apply.
pub const DEFAULT_ANTIGRAVITY_MODEL: &str = "gemini-4-neon";

/// The CLI's effort levels, lowest first.
const EFFORT_LEVELS: [&str; 6] = ["none", "low", "medium", "high", "xhigh", "max"];
/// The one built-in tool a run needs: it is how MCP tools are called.
const MCP_CALL_TOOL: &str = "call_mcp_tool";
const DENY_HOOK: &str =
    r#"cat >/dev/null; echo '{"decision":"deny","reason":"Locus allows only its own tools."}'"#;

#[derive(Clone, Debug, Default)]
pub struct AntigravityRunConfig {
    pub model: Option<String>,
    /// `low`, `medium`, `high` or `max`. A level the model lacks becomes the nearest it has.
    pub effort: Option<String>,
    pub system_prompt: Option<String>,
    pub mcp_url: Option<String>,
    pub mcp_bearer_token: Option<String>,
    /// The server's `tools/list` array. It goes in the prompt because the CLI would
    /// otherwise have the model read each schema from a file, which is denied.
    pub tool_definitions: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct AntigravityTurnOutput {
    pub text: String,
    pub tool_calls: Vec<String>,
    pub stop_reason: String,
    pub model: Option<String>,
    pub usage: UsageMetrics,
}

/// Construct the `agy` arguments. The prompt goes on stdin as one `stream-json` message.
pub fn build_safe_antigravity_args(config: &AntigravityRunConfig) -> Vec<String> {
    let mut deny = vec![
        "command(*)",
        "read_file(*)",
        "write_file(*)",
        "read_url(*)",
        "execute_url(*)",
    ];
    if config.mcp_url.is_none() {
        deny.push("mcp(*)");
    }
    let settings = json!({ "permissions": { "deny": deny } }).to_string();
    let mut args: Vec<String> = [
        // `-p` takes its value from the next argument unless one is attached.
        "-p=",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--disable-slash-commands",
        "--no-server",
        "--dangerously-skip-permissions",
        "--settings",
        &settings,
    ]
    .map(String::from)
    .to_vec();

    let effort = config
        .effort
        .as_deref()
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| EFFORT_LEVELS.contains(&e.as_str()));
    if let Some(model) = config
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    {
        // The CLI rejects `--effort` beside an ID that already names a level.
        let model = if effort.is_some() {
            split_effort(model).0
        } else {
            model
        };
        args.extend(["--model".to_string(), model.to_string()]);
    }
    if let Some(effort) = effort {
        args.extend(["--effort".to_string(), effort]);
    }
    args
}

/// `gemini-4-neon-high` into `gemini-4-neon` and `high`.
pub(crate) fn split_effort(model: &str) -> (&str, Option<&'static str>) {
    EFFORT_LEVELS
        .into_iter()
        .find_map(|level| {
            let base = model.strip_suffix(level)?.strip_suffix('-')?;
            Some((base, Some(level)))
        })
        .unwrap_or((model, None))
}

/// The nearest level to `wanted` in the CLI's `(available: low, medium)` list, preferring
/// lower ones.
fn closest_effort(error: &str, wanted: &str) -> Option<String> {
    let rank = |level: &str| {
        EFFORT_LEVELS
            .iter()
            .position(|l| l.eq_ignore_ascii_case(level.trim()))
    };
    let wanted = rank(wanted)?;
    let listed = error.split("(available: ").nth(1)?.split(')').next()?;
    let mut ranks: Vec<usize> = listed.split(',').filter_map(rank).collect();
    ranks.sort_unstable();
    ranks
        .iter()
        .rev()
        .find(|r| **r <= wanted)
        .or_else(|| ranks.first())
        .map(|r| EFFORT_LEVELS[*r].to_string())
}

/// A regular expression matching every name except `allowed`. The CLI's engine (RE2) has
/// no lookahead.
fn all_names_but(allowed: &str) -> String {
    let mut options = Vec::new();
    for (i, c) in allowed.char_indices() {
        let prefix = &allowed[..i];
        if !prefix.is_empty() {
            options.push(prefix.to_string());
        }
        options.push(format!("{prefix}[^{c}].*"));
    }
    options.push(format!("{allowed}.+"));
    format!("^({})$", options.join("|"))
}

/// A temporary `HOME` and an empty working folder, removed on drop.
pub(crate) struct Sandbox {
    root: tempfile::TempDir,
}

impl Sandbox {
    pub(crate) fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    pub(crate) fn work(&self) -> PathBuf {
        self.root.path().join("work")
    }

    /// Empty working dir and temp `HOME` with macOS `Library/Keychains` symlinked.
    pub(crate) fn create_minimal(real_home: Option<&Path>) -> Result<Self, AiError> {
        let failed =
            |e: std::io::Error| AiError::Process(format!("failed to create isolated home: {e}"));
        let sandbox = Self {
            root: tempfile::tempdir().map_err(failed)?,
        };
        std::fs::create_dir_all(sandbox.home()).map_err(failed)?;
        std::fs::create_dir(sandbox.work()).map_err(failed)?;

        // Removing the folder removes this link, never what it points to.
        #[cfg(target_os = "macos")]
        if let Some(keychains) = real_home.map(|h| h.join("Library").join("Keychains")) {
            let library = sandbox.home().join("Library");
            std::fs::create_dir(&library).map_err(failed)?;
            std::os::unix::fs::symlink(keychains, library.join("Keychains")).map_err(failed)?;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = real_home;

        Ok(sandbox)
    }

    fn create(config: &AntigravityRunConfig, real_home: Option<&Path>) -> Result<Self, AiError> {
        let failed =
            |e: std::io::Error| AiError::Process(format!("failed to create isolated home: {e}"));
        let sandbox = Self::create_minimal(real_home)?;
        let folder = sandbox.home().join(".gemini").join("config");
        std::fs::create_dir_all(&folder).map_err(failed)?;

        let matcher = if config.mcp_url.is_some() {
            all_names_but(MCP_CALL_TOOL)
        } else {
            "*".to_string()
        };
        let hooks = json!({ "locus-gate": { "PreToolUse": [{
            "matcher": matcher,
            "hooks": [{ "type": "command", "command": DENY_HOOK, "timeout": 10 }]
        }] } });
        write_private(&folder.join("hooks.json"), &hooks).map_err(failed)?;

        if let Some(url) = &config.mcp_url {
            let mut server = Map::new();
            server.insert("url".into(), json!(url));
            if let Some(token) = config
                .mcp_bearer_token
                .as_deref()
                .filter(|t| !t.trim().is_empty())
            {
                server.insert(
                    "headers".into(),
                    json!({ "Authorization": format!("Bearer {token}") }),
                );
            }
            let servers = json!({ "mcpServers": { "locus": server } });
            write_private(&folder.join("mcp_config.json"), &servers).map_err(failed)?;
        }

        Ok(sandbox)
    }
}

fn write_private(path: &Path, value: &Value) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(&mut options.open(path)?, value.to_string().as_bytes())
}

/// The CLI has no system prompt flag, so everything goes in the one user message.
fn full_prompt(prompt: &str, config: &AntigravityRunConfig) -> String {
    let mut parts = Vec::new();
    if let Some(system) = config
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(system.to_string());
    }
    parts.push(match (&config.mcp_url, &config.tool_definitions) {
        (Some(_), Some(tools)) => format!(
            "The Locus tools are on the MCP server `locus`. Call each one with {MCP_CALL_TOOL} \
             (ServerName \"locus\", ToolName, Arguments). Their full definitions follow, so do \
             not read any file.\n{tools}"
        ),
        (Some(_), None) => "The Locus tools are on the MCP server `locus`.".to_string(),
        (None, _) => "No tools are available. Answer directly.".to_string(),
    });
    parts.push(prompt.to_string());
    parts.join("\n\n")
}

/// Joins the reply's text steps and holds back trailing whitespace, so what is streamed
/// matches the final text.
#[derive(Default)]
struct Reply {
    text: String,
    held: String,
    step: Option<u64>,
}

impl Reply {
    fn push(&mut self, step: Option<u64>, delta: &str, events: Option<&EventSink>) {
        if step != self.step {
            self.step = step;
            self.held = if self.text.is_empty() {
                String::new()
            } else {
                "\n\n".into()
            };
        }
        self.held.push_str(delta);
        let ready = self.held.trim_end().len();
        if ready == 0 {
            return;
        }
        let out: String = self.held.drain(..ready).collect();
        self.text.push_str(&out);
        emit(events, StreamEvent::TextDelta { text: out });
    }
}

pub struct AntigravityClient {
    binary_override: Option<PathBuf>,
}

impl Default for AntigravityClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AntigravityClient {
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
        find_antigravity_binary().ok_or_else(|| AiError::MissingBinary("antigravity".into()))
    }

    /// Execute one isolated turn against `agy` with the prompt piped via stdin.
    pub async fn run_turn(
        &self,
        prompt: &str,
        config: &AntigravityRunConfig,
    ) -> Result<AntigravityTurnOutput, AiError> {
        self.run_turn_with(prompt, config, None).await
    }

    pub(crate) async fn run_turn_with(
        &self,
        prompt: &str,
        config: &AntigravityRunConfig,
        events: Option<EventSink>,
    ) -> Result<AntigravityTurnOutput, AiError> {
        if cfg!(windows) {
            return Err(AiError::Process(
                "Antigravity cannot be locked down on Windows yet; choose another provider".into(),
            ));
        }
        let bin = self.resolve_binary()?;
        let first = run_once(&bin, prompt, config, events.as_ref()).await;
        let (Err(AiError::Process(message)), Some(effort)) = (&first, &config.effort) else {
            return first;
        };
        if !message.contains("invalid model selection") {
            return first;
        }
        // Refused before the model ran, so trying again costs nothing.
        let retry = AntigravityRunConfig {
            model: config
                .model
                .as_deref()
                .map(|m| split_effort(m.trim()).0.to_string()),
            effort: closest_effort(message, effort),
            ..config.clone()
        };
        run_once(&bin, prompt, &retry, events.as_ref()).await
    }
}

async fn run_once(
    bin: &Path,
    prompt: &str,
    config: &AntigravityRunConfig,
    events: Option<&EventSink>,
) -> Result<AntigravityTurnOutput, AiError> {
    let real_home = std::env::var_os("HOME").map(PathBuf::from);
    let sandbox = Sandbox::create(config, real_home.as_deref())?;
    let input = json!({
        "event": "user",
        "message": { "role": "user", "content": full_prompt(prompt, config) }
    });

    let mut child = Command::new(bin)
        .args(build_safe_antigravity_args(config))
        .current_dir(sandbox.work())
        .env("HOME", sandbox.home())
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AiError::Process(format!("failed to spawn {}: {e}", bin.display())))?;

    if let Some(mut stdin) = child.stdin.take() {
        let bytes = format!("{input}\n").into_bytes();
        tokio::spawn(async move {
            let _ = stdin.write_all(&bytes).await;
            let _ = stdin.shutdown().await;
        });
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AiError::Protocol("failed to capture antigravity stdout".into()))?;
    let stderr_task = child.stderr.take().map(|pipe| {
        tokio::spawn(async move {
            let mut buf = String::new();
            let mut lines = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                debug!(target: "locus_ai::antigravity::stderr", "{line}");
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
    let mut reply = Reply::default();
    let mut tool_calls = Vec::new();
    let mut stop_reason = None;
    let mut error_msg: Option<String> = None;
    let mut model = None;
    let mut usage = UsageMetrics::default();

    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        match val["event"].as_str().unwrap_or("") {
            "init" => model = val["init"]["model"].as_str().map(String::from),
            "step_update" => {
                let step = &val["step_update"];
                if let Some(thought) = step["thinking_delta"]
                    .as_str()
                    .or_else(|| step["thought_delta"].as_str())
                {
                    emit(
                        events,
                        StreamEvent::ThinkingDelta {
                            text: thought.into(),
                        },
                    );
                }
                // Any step naming a tool is one, whatever its type: subagents are not `tool`.
                if let Some(name) = step["tool_name"].as_str() {
                    let state = step["state"].as_str().unwrap_or("");
                    let ours = name == MCP_CALL_TOOL && config.mcp_url.is_some();
                    if state == "DONE" && !ours {
                        let _ = child.kill().await;
                        return Err(AiError::Process(format!(
                            "Antigravity ran `{name}`, which Locus does not allow, so the turn \
                             was stopped"
                        )));
                    }
                    if ours
                        && state != "ACTIVE"
                        && let Some(tool) = step["tool_info"]["parameters"]["ToolName"].as_str()
                    {
                        tool_calls.push(format!("mcp__locus__{tool}"));
                    }
                } else if step["step_type"] == "agent_response"
                    && let Some(delta) = step["text_delta"].as_str()
                {
                    reply.push(step["step_index"].as_u64(), delta, events);
                }
            }
            "result" => {
                let result = &val["result"];
                usage = result_usage(result);
                if result["status"] == "SUCCESS" {
                    if reply.text.is_empty()
                        && let Some(text) = result["response"].as_str()
                    {
                        reply.push(None, text, events);
                    }
                    stop_reason = Some(
                        result["finished_reason"]
                            .as_str()
                            .unwrap_or("end_turn")
                            .to_string(),
                    );
                } else {
                    error_msg = Some(
                        result["error"]
                            .as_str()
                            .filter(|e| !e.trim().is_empty())
                            .unwrap_or("antigravity turn returned an error")
                            .to_string(),
                    );
                }
            }
            _ => {}
        }
    }

    let status = child
        .wait()
        .await
        .map_err(|e| AiError::Process(format!("failed waiting on antigravity: {e}")))?;
    let stderr_text = match stderr_task {
        Some(h) => h.await.unwrap_or_default(),
        None => String::new(),
    };
    drop(sandbox);

    let failure = error_msg.or_else(|| {
        (!status.success()).then(|| {
            if stderr_text.trim().is_empty() {
                format!("antigravity exited with status {status}")
            } else {
                stderr_text.clone()
            }
        })
    });
    if let Some(message) = failure {
        if message.contains("not signed in") || message.contains("Please sign in") {
            return Err(AiError::AuthRequired(
                "antigravity".into(),
                "Sign in to Antigravity from Locus settings".into(),
            ));
        }
        return Err(AiError::Process(message));
    }
    let Some(stop_reason) = stop_reason else {
        return Err(AiError::Protocol(
            "antigravity exited without a result".into(),
        ));
    };

    Ok(AntigravityTurnOutput {
        text: reply.text,
        tool_calls,
        stop_reason,
        model,
        usage,
    })
}

fn result_usage(result: &Value) -> UsageMetrics {
    let count = |key: &str| result["usage"][key].as_u64().unwrap_or(0);
    UsageMetrics {
        // Cache reads are reported beside `input_tokens`, not inside it.
        input_tokens: count("input_tokens") + count("cache_read_tokens"),
        output_tokens: count("output_tokens"),
        cost_usd: 0.0,
        duration_ms: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(model: Option<&str>, effort: Option<&str>) -> AntigravityRunConfig {
        AntigravityRunConfig {
            model: model.map(String::from),
            effort: effort.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn args_run_headless_with_tools_denied() {
        let args = build_safe_antigravity_args(&config(None, None));
        for flag in [
            "-p=",
            "--disable-slash-commands",
            "--no-server",
            "--dangerously-skip-permissions",
        ] {
            assert!(args.iter().any(|a| a == flag), "{flag}");
        }
        assert!(
            args.windows(2)
                .any(|w| w == ["--output-format", "stream-json"])
        );
        assert!(!args.iter().any(|a| a == "--model" || a == "--effort"));
        let settings = &args[args.iter().position(|a| a == "--settings").unwrap() + 1];
        for rule in ["command(*)", "read_file(*)", "write_file(*)", "mcp(*)"] {
            assert!(settings.contains(rule), "{rule}");
        }

        let with_mcp = AntigravityRunConfig {
            mcp_url: Some("http://127.0.0.1:1/mcp".into()),
            ..Default::default()
        };
        assert!(
            !build_safe_antigravity_args(&with_mcp)
                .iter()
                .any(|a| a.contains("mcp(*)"))
        );
    }

    #[test]
    fn model_and_effort_never_contradict_each_other() {
        let tail = |model, effort| {
            let args = build_safe_antigravity_args(&config(model, effort));
            let at = args.iter().position(|a| a == "--settings").unwrap() + 2;
            args[at..].join(" ")
        };
        assert_eq!(
            tail(Some("gemini-4-neon"), Some("MAX")),
            "--model gemini-4-neon --effort max"
        );
        assert_eq!(
            tail(Some("gemini-4-neon-low"), Some("high")),
            "--model gemini-4-neon --effort high"
        );
        assert_eq!(
            tail(Some("gemini-4-neon-low"), None),
            "--model gemini-4-neon-low"
        );
        assert_eq!(tail(None, Some("ultra")), "");
        assert_eq!(
            split_effort("gemini-4-carbon-xhigh"),
            ("gemini-4-carbon", Some("xhigh"))
        );
        assert_eq!(
            split_effort("gemini-pro-orchestrator-neon"),
            ("gemini-pro-orchestrator-neon", None)
        );
    }

    #[test]
    fn a_missing_effort_level_becomes_the_nearest_one() {
        let error = r#"invalid model selection: no "max" effort (available: low, medium, xhigh)"#;
        assert_eq!(closest_effort(error, "max").as_deref(), Some("xhigh"));
        assert_eq!(closest_effort(error, "high").as_deref(), Some("medium"));
        let only_high = "(available: high)";
        assert_eq!(closest_effort(only_high, "low").as_deref(), Some("high"));
        assert_eq!(closest_effort("no list", "max"), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_hook_matcher_spares_only_the_mcp_call() {
        let pattern = all_names_but(MCP_CALL_TOOL);
        let matched = |name: &str| {
            let mut grep = std::process::Command::new("grep")
                .args(["-qE", &pattern])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            std::io::Write::write_all(
                &mut grep.stdin.take().unwrap(),
                format!("{name}\n").as_bytes(),
            )
            .unwrap();
            grep.wait().unwrap().success()
        };
        assert!(!matched("call_mcp_tool"));
        for name in [
            "run_command",
            "write_to_file",
            "view_file",
            "read_url_content",
            "search_web",
            "call",
            "call_mcp_too",
            "call_mcp_tool_2",
            "call_mcp_resource",
            "c",
            "x",
        ] {
            assert!(matched(name), "{name}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn removing_the_sandbox_leaves_the_keychains_alone() {
        let real = tempfile::tempdir().unwrap();
        let keychain = real.path().join("Library/Keychains/login.keychain-db");
        std::fs::create_dir_all(keychain.parent().unwrap()).unwrap();
        std::fs::write(&keychain, "secret").unwrap();

        let sandbox = Sandbox::create(&AntigravityRunConfig::default(), Some(real.path())).unwrap();
        let home = sandbox.home();
        assert!(home.join("Library/Keychains/login.keychain-db").exists());
        drop(sandbox);

        assert!(!home.exists());
        assert_eq!(std::fs::read_to_string(keychain).unwrap(), "secret");
    }

    #[cfg(unix)]
    mod with_fake_binaries {
        use std::os::unix::fs::PermissionsExt;

        use tokio::sync::mpsc;

        use super::*;

        fn script(dir: &Path, body: &str) -> AntigravityClient {
            let path = dir.join("fake-agy");
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            AntigravityClient::with_binary_path(path)
        }

        const OK: &str =
            r#"echo '{"event":"result","result":{"status":"SUCCESS","response":"ok"}}'"#;

        #[tokio::test]
        async fn a_turn_is_isolated_and_streams_what_it_returns() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().display().to_string();
            let client = script(
                dir.path(),
                &format!(
                    r#"cat > '{log}/stdin'
printf '%s' "$HOME" > '{log}/home'
cp "$HOME/.gemini/config/mcp_config.json" "$HOME/.gemini/config/hooks.json" '{log}/'
ls -A | wc -l > '{log}/cwd'
cat <<'END'
{{"event":"init","init":{{"model":"gemini-4-neon"}}}}
{{"event":"step_update","step_update":{{"step_index":1,"step_type":"agent_response","state":"DONE","text_delta":"Looking.\n"}}}}
{{"event":"step_update","step_update":{{"step_index":2,"step_type":"tool","state":"ERROR","tool_name":"run_command"}}}}
{{"event":"step_update","step_update":{{"step_index":3,"step_type":"tool","state":"DONE","tool_name":"call_mcp_tool","tool_info":{{"parameters":{{"ToolName":"cite"}}}}}}}}
{{"event":"step_update","step_update":{{"step_index":4,"step_type":"agent_response","state":"ACTIVE","text_delta":"118"}}}}
{{"event":"step_update","step_update":{{"step_index":4,"step_type":"agent_response","state":"DONE","text_delta":"\n"}}}}
{{"event":"result","result":{{"status":"SUCCESS","usage":{{"input_tokens":10,"cache_read_tokens":5,"output_tokens":3}}}}}}
END"#
                ),
            );
            let config = AntigravityRunConfig {
                system_prompt: Some("Screen strictly.".into()),
                mcp_url: Some("http://127.0.0.1:1/mcp".into()),
                mcp_bearer_token: Some("tok".into()),
                tool_definitions: Some(json!([{ "name": "cite" }])),
                ..Default::default()
            };
            let (tx, mut rx) = mpsc::unbounded_channel();
            let out = client
                .run_turn_with("How many?", &config, Some(tx))
                .await
                .unwrap();

            assert_eq!(out.text, "Looking.\n\n118");
            let streamed: String = std::iter::from_fn(|| rx.try_recv().ok())
                .filter_map(|e| match e {
                    StreamEvent::TextDelta { text } => Some(text),
                    _ => None,
                })
                .collect();
            assert_eq!(streamed, out.text);
            assert_eq!(out.tool_calls, ["mcp__locus__cite"]);
            assert_eq!(out.model.as_deref(), Some("gemini-4-neon"));
            assert_eq!((out.usage.input_tokens, out.usage.output_tokens), (15, 3));

            let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
            let sent: Value = serde_json::from_str(&read("stdin")).unwrap();
            let content = sent["message"]["content"].as_str().unwrap();
            assert!(content.starts_with("Screen strictly."), "{content}");
            assert!(content.contains(r#"{"name":"cite"}"#) && content.ends_with("How many?"));
            assert!(read("mcp_config.json").contains("Bearer tok"));
            assert!(read("hooks.json").contains("PreToolUse"));
            assert_eq!(read("cwd").trim(), "0");
            let home = read("home");
            assert_ne!(Some(home.as_str().into()), std::env::var_os("HOME"));
            assert!(!Path::new(&home).exists(), "the run's files are removed");
        }

        #[tokio::test]
        async fn a_tool_locus_does_not_allow_stops_the_turn() {
            let dir = tempfile::tempdir().unwrap();
            for (kind, name) in [("tool", "run_command"), ("subagent", "invoke_subagent")] {
                let client = script(
                    dir.path(),
                    &format!(
                        r#"echo '{{"event":"step_update","step_update":{{"step_type":"{kind}","state":"DONE","tool_name":"{name}"}}}}'
exec sleep 60"#
                    ),
                );
                let error = client
                    .run_turn("hi", &AntigravityRunConfig::default())
                    .await
                    .unwrap_err();
                assert!(error.to_string().contains(name), "{error}");
            }
        }

        #[tokio::test]
        async fn an_unsupported_effort_is_retried_with_the_nearest_level() {
            let dir = tempfile::tempdir().unwrap();
            let client = script(
                dir.path(),
                &format!(
                    r#"case "$*" in *"--effort max"*)
  echo '{{"event":"result","result":{{"status":"ERROR","error":"invalid model selection: no max (available: low, high)"}}}}'
  exit 1;;
*"--effort high"*) {OK};;
*) exit 7;;
esac"#
                ),
            );
            let out = client
                .run_turn("hi", &config(Some("gemini-4-carbon"), Some("max")))
                .await
                .unwrap();
            assert_eq!(out.text, "ok");
        }

        #[tokio::test]
        async fn failures_are_reported() {
            let dir = tempfile::tempdir().unwrap();
            let run = |body: &str| {
                let client = script(dir.path(), body);
                async move {
                    client
                        .run_turn("hi", &AntigravityRunConfig::default())
                        .await
                        .unwrap_err()
                }
            };
            let signed_out =
                run("echo \"Error: not signed in; run 'agy login'\" >&2; exit 1").await;
            assert!(matches!(signed_out, AiError::AuthRequired(..)));
            let silent = run("exit 0").await;
            assert!(matches!(silent, AiError::Protocol(_)), "{silent}");
            let crashed = run("echo boom >&2; exit 2").await;
            assert!(crashed.to_string().contains("boom"), "{crashed}");
        }
    }
}
