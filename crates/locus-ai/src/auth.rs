//! Authentication status checks, OS keyring API-key storage, and login helpers for
//! Claude, Codex, Antigravity, OpenRouter, Anthropic API, OpenAI API, and Gemini API.
//!
//! For CLI providers, architecture follows T3 Code (MIT, https://github.com/pingdotgg/t3code):
//! the official CLI (`claude` / `codex` / `agy`) handles sign-in and keeps credentials, and
//! Locus never reads, stores, or transmits CLI credentials. For API-key providers, Locus stores
//! only the user-supplied API key in the OS keyring (`SECRET_STORE_NAME`) when saved by the user.

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Html;
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::binary_lookup::{find_antigravity_binary, find_claude_binary, find_codex_binary};
use crate::codex::CodexProbe;
use crate::{AiError, ProviderKind};

/// Human-readable name for the platform credential store.
#[cfg(target_os = "macos")]
pub const SECRET_STORE_NAME: &str = "macOS Keychain";
#[cfg(target_os = "windows")]
pub const SECRET_STORE_NAME: &str = "Windows Credential Manager";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const SECRET_STORE_NAME: &str = "your system keyring";

const OPENROUTER_KEYRING_SERVICE: &str = "locus.openrouter";
const ANTHROPIC_KEYRING_SERVICE: &str = "locus.anthropic_api";
const OPENAI_KEYRING_SERVICE: &str = "locus.openai_api";
const GEMINI_KEYRING_SERVICE: &str = "locus.gemini_api";
const KEYRING_ACCOUNT: &str = "api_key";
const OPENROUTER_ENV_VARS: &[&str] = &["OPENROUTER_API_KEY"];
const ANTHROPIC_ENV_VARS: &[&str] = &["ANTHROPIC_API_KEY"];
const OPENAI_ENV_VARS: &[&str] = &["OPENAI_API_KEY"];
const GEMINI_ENV_VARS: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY"];
const OPENROUTER_AUTH_BASE_URL: &str = "https://openrouter.ai";
const OPENROUTER_API_BASE_URL: &str = "https://openrouter.ai";
const OPENROUTER_KEY_TIMEOUT: Duration = Duration::from_secs(15);
const OPENROUTER_CREDITS_TIMEOUT: Duration = Duration::from_secs(5);
const OPENROUTER_CREDIT_EPSILON: f64 = 0.0001;
const ANTIGRAVITY_STATUS_TIMEOUT: Duration = Duration::from_secs(5);
/// Long enough for a person to finish a browser sign-in.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);
/// How much of a failed sign-in's output is inspected when summarizing the error.
const LOGIN_DETAIL_CHARS: usize = 4096;
/// Maximum length of a summarized login error shown in the UI.
const LOGIN_SUMMARY_MAX_CHARS: usize = 160;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderBilling {
    Subscription,
    Api,
    Local,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeAuthStatus {
    pub installed: bool,
    pub logged_in: bool,
    pub auth_method: Option<String>,
    pub plan_tier: Option<String>,
    pub detail: Option<String>,
}

impl ClaudeAuthStatus {
    pub fn billing(&self) -> ProviderBilling {
        if !self.logged_in {
            return ProviderBilling::Unknown;
        }
        let Some(method) = self.auth_method.as_deref() else {
            return ProviderBilling::Unknown;
        };
        let lower = method.to_ascii_lowercase();
        if lower.contains("api") {
            ProviderBilling::Api
        } else if lower.contains("claude.ai")
            || lower.contains("claudeai")
            || lower.contains("oauth")
            || lower.contains("subscription")
        {
            ProviderBilling::Subscription
        } else {
            ProviderBilling::Unknown
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexAccountStatus {
    pub installed: bool,
    pub logged_in: bool,
    #[serde(default)]
    pub account_type: Option<String>,
    pub plan_type: Option<String>,
    pub detail: Option<String>,
}

impl CodexAccountStatus {
    pub fn billing(&self) -> ProviderBilling {
        if !self.logged_in {
            return ProviderBilling::Unknown;
        }
        match self
            .account_type
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("apikey" | "api_key" | "api-key" | "api") => ProviderBilling::Api,
            Some("chatgpt") => ProviderBilling::Subscription,
            _ => ProviderBilling::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AntigravityAuthStatus {
    pub installed: bool,
    pub logged_in: bool,
    pub binary_path: Option<String>,
    pub email: Option<String>,
    /// The CLI's status command reports none, so this stays `None` for now.
    pub plan_tier: Option<String>,
}

impl AntigravityAuthStatus {
    pub fn billing(&self) -> ProviderBilling {
        if self.logged_in {
            ProviderBilling::Subscription
        } else {
            ProviderBilling::Unknown
        }
    }
}

/// Check Antigravity sign-in via `agy login --status`, which exits 0 when signed in.
pub async fn check_antigravity_auth() -> AntigravityAuthStatus {
    match find_antigravity_binary() {
        Some(bin) => check_antigravity_auth_with_binary(&bin, ANTIGRAVITY_STATUS_TIMEOUT).await,
        None => AntigravityAuthStatus::default(),
    }
}

async fn check_antigravity_auth_with_binary(
    bin: &Path,
    timeout: Duration,
) -> AntigravityAuthStatus {
    let output = tokio::time::timeout(
        timeout,
        Command::new(bin)
            .args(["login", "--status"])
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await;
    let signed_in = output
        .ok()
        .and_then(Result::ok)
        .filter(|out| out.status.success());
    AntigravityAuthStatus {
        installed: true,
        logged_in: signed_in.is_some(),
        binary_path: Some(bin.display().to_string()),
        email: signed_in.and_then(|out| signed_in_email(&String::from_utf8_lossy(&out.stdout))),
        plan_tier: None,
    }
}

/// From `Signed in as someone@example.com (Google OAuth).`
fn signed_in_email(stdout: &str) -> Option<String> {
    let rest = stdout.split("Signed in as ").nth(1)?;
    let word = rest.split_whitespace().next()?.trim_end_matches('.');
    word.contains('@').then(|| word.to_string())
}

/// Sign out of the shared CLI session. Never surface raw CLI output.
pub async fn run_provider_logout(kind: ProviderKind) -> Result<(), AiError> {
    let (name, binary) = match kind {
        ProviderKind::Claude => ("claude", find_claude_binary()),
        ProviderKind::Codex => ("codex", find_codex_binary()),
        ProviderKind::Antigravity => ("antigravity", find_antigravity_binary()),
        ProviderKind::OpenRouter
        | ProviderKind::AnthropicApi
        | ProviderKind::OpenAiApi
        | ProviderKind::GeminiApi => {
            return Err(AiError::Process("Remove the saved API key instead.".into()));
        }
        ProviderKind::Local => {
            return Err(AiError::Process(
                "Local models do not require sign-out.".into(),
            ));
        }
    };
    let bin = binary.ok_or_else(|| AiError::MissingBinary(name.into()))?;
    logout_with_binary(kind, &bin).await
}

async fn logout_with_binary(kind: ProviderKind, bin: &Path) -> Result<(), AiError> {
    let args: &[&str] = if kind == ProviderKind::Claude {
        &["auth", "logout"]
    } else {
        &["logout"]
    };
    let status = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await;
    match status {
        Ok(Ok(code)) if code.success() => Ok(()),
        _ => Err(AiError::Process(
            "Sign-out failed. Check the provider CLI.".into(),
        )),
    }
}

/// Run the provider CLI's own browser sign-in and wait for it to finish.
///
/// Dropping the future stops the CLI. OpenRouter has no CLI and always returns
/// [`AiError::AuthRequired`].
pub async fn run_provider_login(kind: ProviderKind) -> Result<(), AiError> {
    run_provider_login_with_url(kind, None).await
}

/// Like [`run_provider_login`], and sends the sign-in URL as soon as the CLI prints it so the UI
/// can offer a "Copy link" fallback if the browser doesn't pop forward.
pub async fn run_provider_login_with_url(
    kind: ProviderKind,
    on_url: Option<tokio::sync::mpsc::UnboundedSender<String>>,
) -> Result<(), AiError> {
    let (name, binary, args): (_, _, &[&str]) = match kind {
        ProviderKind::Claude => ("claude", find_claude_binary(), &["auth", "login"]),
        ProviderKind::Codex => ("codex", find_codex_binary(), &["login"]),
        ProviderKind::Antigravity => ("antigravity", find_antigravity_binary(), &["login"]),
        ProviderKind::OpenRouter => {
            return Err(AiError::AuthRequired(
                "openrouter".into(),
                "Paste an API key from openrouter.ai/keys".into(),
            ));
        }
        ProviderKind::AnthropicApi => {
            return Err(AiError::AuthRequired(
                "anthropic_api".into(),
                "Paste an API key from platform.claude.com/settings/keys".into(),
            ));
        }
        ProviderKind::OpenAiApi => {
            return Err(AiError::AuthRequired(
                "openai_api".into(),
                "Paste an API key from platform.openai.com/api-keys".into(),
            ));
        }
        ProviderKind::GeminiApi => {
            return Err(AiError::AuthRequired(
                "gemini_api".into(),
                "Paste an API key from aistudio.google.com/api-keys".into(),
            ));
        }
        ProviderKind::Local => {
            return Err(AiError::Process(
                "Local models do not require sign-in.".into(),
            ));
        }
    };
    let binary = binary.ok_or_else(|| AiError::MissingBinary(name.into()))?;
    login_with_binary(kind, &binary, args, LOGIN_TIMEOUT, on_url).await
}

async fn login_with_binary(
    provider: ProviderKind,
    bin: &Path,
    args: &[&str],
    timeout: Duration,
    on_url: Option<tokio::sync::mpsc::UnboundedSender<String>>,
) -> Result<(), AiError> {
    let mut child = Command::new(bin)
        .args(args)
        // Strip inherited remote/wrapper env vars (e.g. from terminal/IDE hosts) so the CLI
        // launches the real local browser instead of falling back to SSH code entry or a dummy
        // browser hook.
        .env_remove("BROWSER")
        .env_remove("SSH_CONNECTION")
        .env_remove("SSH_CLIENT")
        .env_remove("SSH_TTY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| AiError::Process("Couldn't start the sign-in tool.".into()))?;
    // Held open so a "paste the code" prompt waits for the browser instead of seeing EOF.
    let _stdin = child.stdin.take();
    let stdout = child
        .stdout
        .take()
        .map(|pipe| tokio::spawn(tail_with_url(pipe, on_url.clone())));
    let stderr = child
        .stderr
        .take()
        .map(|pipe| tokio::spawn(tail_with_url(pipe, on_url)));

    let status = tokio::time::timeout(timeout, child.wait())
        .await
        .map_err(|_| {
            AiError::Process(format!(
                "Sign-in did not finish within {} seconds. Try again.",
                timeout.as_secs()
            ))
        })?
        .map_err(|_| AiError::Process("Sign-in didn't finish. Try again.".into()))?;
    if status.success() {
        return Ok(());
    }

    let mut detail = String::new();
    for task in [stderr, stdout].into_iter().flatten() {
        // A browser started by the CLI may keep the pipe open after the CLI is gone.
        if let Ok(Ok(text)) = tokio::time::timeout(Duration::from_secs(1), task).await {
            if !detail.is_empty() && !detail.ends_with('\n') && !text.is_empty() {
                detail.push('\n');
            }
            detail.push_str(&text);
        }
    }
    Err(AiError::Process(summarize_login_error(provider, &detail)))
}

/// Extract the first `https://` sign-in URL printed by a provider CLI, stripping ANSI escapes and
/// trailing punctuation.
pub fn extract_login_url(raw_output: &str) -> Option<String> {
    let stripped = strip_ansi(raw_output);
    let broken = split_inline_login_noise(&stripped);
    for token in broken.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | '.'
            )
        });
        if trimmed.starts_with("https://") && trimmed.len() > "https://".len() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Turn raw CLI stdout/stderr from a failed provider sign-in into concise, plain-English copy
/// without binary paths, exit codes, OAuth URLs, or interactive terminal prompts.
pub fn summarize_login_error(provider: ProviderKind, raw_output: &str) -> String {
    let stripped = strip_ansi(raw_output);
    let broken = split_inline_login_noise(&stripped);
    let lines: Vec<&str> = broken.lines().map(str::trim).collect();

    // Classify against non-prompt text with URLs removed so OAuth query params (e.g.
    // `scope=offline_access`) cannot falsely trigger network or cancellation heuristics.
    let mut classification = String::new();
    for &line in &lines {
        if line.is_empty() || is_login_prompt_line(line) {
            continue;
        }
        for token in line.split_whitespace() {
            let lower_tok = token.to_ascii_lowercase();
            if lower_tok.contains("http://") || lower_tok.contains("https://") {
                continue;
            }
            if !classification.is_empty() {
                classification.push(' ');
            }
            classification.push_str(&lower_tok);
        }
    }

    if provider == ProviderKind::Claude && classification.contains("no bundled claude code found") {
        return "The launcher couldn't find Claude Code. Check the Claude desktop installation or install the standalone CLI.".into();
    }
    if classification.contains("keychain") || classification.contains("errsec") {
        return format!(
            "Couldn't save your login to {SECRET_STORE_NAME}. Unlock your login keychain and try again."
        );
    }

    if is_network_login_error(&classification) {
        return "Couldn't reach the sign-in service. Check your internet connection and try again."
            .into();
    }

    if is_cancelled_login_error(&classification) {
        return "Sign-in was cancelled or timed out in the browser. Try again.".into();
    }

    for &line in &lines {
        if line.is_empty()
            || is_login_prompt_line(line)
            || contains_url(line)
            || contains_raw_path(line)
            || is_exit_status_noise(line)
        {
            continue;
        }
        let cleaned = strip_redundant_prefixes(line, provider);
        if !cleaned.is_empty() {
            return truncate_summary(cleaned, LOGIN_SUMMARY_MAX_CHARS);
        }
    }

    "Sign-in didn't finish. Try again.".into()
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    let mut prev_esc = false;
                    for next in chars.by_ref() {
                        if next == '\x07' || (prev_esc && next == '\\') {
                            break;
                        }
                        prev_esc = next == '\x1b';
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            },
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            _ => out.push(ch),
        }
    }
    out
}

fn starts_with_ascii_ci(haystack: &str, needle: &str) -> bool {
    haystack
        .get(..needle.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle))
}

fn split_inline_login_noise(input: &str) -> String {
    const MARKERS: [&str; 6] = [
        "opening browser",
        "if the browser didn't open",
        "if your browser didn't open",
        "browser did not open",
        "paste code",
        "paste the code",
    ];
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let rest = &input[i..];
        if !out.is_empty()
            && !out.ends_with('\n')
            && MARKERS.iter().any(|m| starts_with_ascii_ci(rest, m))
        {
            out.push('\n');
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_login_prompt_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("opening browser")
        || lower.contains("if the browser didn't open")
        || lower.contains("if your browser didn't open")
        || lower.contains("browser did not open")
        || lower.contains("paste code")
        || lower.contains("paste the code")
}

fn contains_url(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("http://") || lower.contains("https://")
}

fn contains_raw_path(line: &str) -> bool {
    line.split_whitespace().any(|raw| {
        let tok = raw.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '`' | '(' | ')' | '[' | ']' | ':' | ',' | ';'
            )
        });
        if tok.contains("/bin/") || tok.contains("\\bin\\") || tok.contains(":\\") {
            return true;
        }
        tok.starts_with('/') && tok.len() > 2 && tok[1..].contains('/')
    })
}

fn is_exit_status_noise(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("exit status") || lower.contains("exited with")
}

fn is_network_login_error(lower: &str) -> bool {
    const NEEDLES: [&str; 22] = [
        "offline",
        "network",
        "dns",
        "enotfound",
        "econnrefused",
        "econnreset",
        "etimedout",
        "ehostunreach",
        "enetunreach",
        "could not resolve",
        "couldn't resolve",
        "failed to resolve",
        "name or service not known",
        "nodename nor servname",
        "no such host",
        "connection refused",
        "connection reset",
        "connection failed",
        "connection timed out",
        "failed to connect",
        "unable to connect",
        "fetch failed",
    ];
    NEEDLES.iter().any(|needle| lower.contains(needle))
}

fn is_cancelled_login_error(lower: &str) -> bool {
    const NEEDLES: [&str; 12] = [
        "cancelled",
        "canceled",
        "access_denied",
        "access denied",
        "consent denied",
        "authorization denied",
        "login denied",
        "user denied",
        "expired",
        "timed out",
        "timeout",
        "aborted",
    ];
    NEEDLES.iter().any(|needle| lower.contains(needle))
}

fn strip_redundant_prefixes(line: &str, provider: ProviderKind) -> &str {
    const COMMON_PREFIXES: [&str; 14] = [
        "error:",
        "fatal:",
        "failed:",
        "couldn't log in:",
        "could not log in:",
        "couldn't sign in:",
        "could not sign in:",
        "failed to log in:",
        "failed to sign in:",
        "login failed:",
        "sign-in failed:",
        "sign in failed:",
        "auth failed:",
        "authentication failed:",
    ];
    let provider_prefixes: &[&str] = match provider {
        ProviderKind::Claude => &["claude:"],
        ProviderKind::Codex => &["codex:"],
        ProviderKind::Antigravity => &["agy:", "antigravity:"],
        ProviderKind::OpenRouter => &["openrouter:"],
        ProviderKind::AnthropicApi => &["anthropic:", "anthropic_api:"],
        ProviderKind::OpenAiApi => &["openai:", "openai_api:"],
        ProviderKind::GeminiApi => &["gemini:", "gemini_api:"],
        ProviderKind::Local => &["local:", "ollama:"],
    };

    let mut current = line;
    loop {
        let trimmed = current
            .trim()
            .trim_start_matches(['✗', '×', '✖', '✘', '•', '>'])
            .trim_start();
        let mut stripped = None;
        for prefix in COMMON_PREFIXES.iter().chain(provider_prefixes.iter()) {
            if starts_with_ascii_ci(trimmed, prefix) {
                stripped = Some(&trimmed[prefix.len()..]);
                break;
            }
        }
        match stripped {
            Some(rest) => current = rest,
            None => return trimmed,
        }
    }
}

fn truncate_summary(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    let limit = max_chars.saturating_sub(1);
    let cut_byte = normalized
        .char_indices()
        .nth(limit)
        .map_or(normalized.len(), |(idx, _)| idx);
    let prefix = &normalized[..cut_byte];
    let snapped = match prefix.rfind(' ') {
        Some(space) if space > cut_byte / 2 => &prefix[..space],
        _ => prefix,
    };
    let clean = snapped.trim_end_matches([' ', ',', ';', ':', '-']);
    format!("{clean}…")
}

/// The last [`LOGIN_DETAIL_CHARS`] characters of a stream, reading all of it and emitting the
/// first sign-in URL as soon as a complete line/whitespace terminates it.
async fn tail_with_url(
    mut pipe: impl AsyncRead + Unpin,
    on_url: Option<tokio::sync::mpsc::UnboundedSender<String>>,
) -> String {
    let mut kept = Vec::new();
    let mut buf = [0u8; 1024];
    let mut sent_url = false;
    while let Ok(read) = pipe.read(&mut buf).await {
        if read == 0 {
            break;
        }
        kept.extend_from_slice(&buf[..read]);
        let excess = kept.len().saturating_sub(LOGIN_DETAIL_CHARS);
        kept.drain(..excess);
        if !sent_url && let Some(tx) = &on_url {
            let text = String::from_utf8_lossy(&kept);
            // Wait until whitespace/newline follows the URL so a partial chunk isn't truncated.
            if let Some(pos) = text.find("https://") {
                let after = &text[pos..];
                if after.chars().any(char::is_whitespace)
                    && let Some(url) = extract_login_url(&text)
                {
                    let _ = tx.send(url);
                    sent_url = true;
                }
            }
        }
    }
    let final_text = String::from_utf8_lossy(&kept).into_owned();
    if !sent_url
        && let Some(tx) = &on_url
        && let Some(url) = extract_login_url(&final_text)
    {
        let _ = tx.send(url);
    }
    final_text
}

/// Check Claude Code authentication status via `claude auth status --json`.
pub async fn check_claude_auth() -> ClaudeAuthStatus {
    let Some(bin) = find_claude_binary() else {
        return ClaudeAuthStatus {
            installed: false,
            logged_in: false,
            auth_method: None,
            plan_tier: None,
            detail: Some("claude binary not found".into()),
        };
    };

    let output = tokio::time::timeout(
        Duration::from_secs(6),
        Command::new(bin)
            .args(["auth", "status", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output(),
    )
    .await;

    let Ok(Ok(out)) = output else {
        return ClaudeAuthStatus {
            installed: true,
            logged_in: false,
            auth_method: None,
            plan_tier: None,
            detail: Some("timed out or failed running claude auth status".into()),
        };
    };

    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: Option<Value> = serde_json::from_str(stdout.trim()).ok();
    let logged_in = parsed
        .as_ref()
        .and_then(|v| v.get("loggedIn"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let auth_method = parsed
        .as_ref()
        .and_then(|v| v.get("authMethod"))
        .and_then(Value::as_str)
        .map(String::from);
    let plan_tier = parsed
        .as_ref()
        .and_then(|v| v.get("planTier").or_else(|| v.get("subscriptionType")))
        .and_then(Value::as_str)
        .map(String::from);

    ClaudeAuthStatus {
        installed: true,
        logged_in,
        auth_method,
        plan_tier,
        detail: if logged_in {
            None
        } else {
            Some("Not signed in. Run `claude auth login`.".into())
        },
    }
}

/// Check Codex authentication status via `codex app-server` JSON-RPC `account/read`.
pub async fn check_codex_auth() -> CodexAccountStatus {
    let Some(bin) = find_codex_binary() else {
        return CodexAccountStatus {
            installed: false,
            logged_in: false,
            account_type: None,
            plan_type: None,
            detail: Some("codex binary not found".into()),
        };
    };

    check_codex_auth_with_binary(&bin).await
}

async fn check_codex_auth_with_binary(bin: &Path) -> CodexAccountStatus {
    let probe = tokio::time::timeout(Duration::from_secs(8), async {
        let mut server = CodexProbe::start(bin).await?;
        let account = server.request("account/read", json!({})).await?;
        server.shutdown().await;
        Ok::<Value, AiError>(account)
    })
    .await;

    let Ok(Ok(resp)) = probe else {
        return CodexAccountStatus {
            installed: true,
            logged_in: false,
            account_type: None,
            plan_type: None,
            detail: Some("Failed or timed out reading Codex account status".into()),
        };
    };

    if let Some(err) = resp.get("error") {
        return CodexAccountStatus {
            installed: true,
            logged_in: false,
            account_type: None,
            plan_type: None,
            detail: Some(err.to_string()),
        };
    }

    let result = resp.get("result").unwrap_or(&Value::Null);
    let account = result.get("account").unwrap_or(result);
    let logged_in = !account.is_null()
        && (account.get("type").is_some()
            || account.get("email").is_some()
            || account.get("planType").is_some()
            || account
                .get("authenticated")
                .and_then(Value::as_bool)
                .unwrap_or(false));
    let account_type = account
        .get("type")
        .or_else(|| account.get("accountType"))
        .or_else(|| account.get("account_type"))
        .and_then(Value::as_str)
        .map(String::from);
    let plan_type = account
        .get("planType")
        .or_else(|| account.get("plan_type"))
        .or_else(|| account.get("type"))
        .and_then(Value::as_str)
        .map(String::from);

    CodexAccountStatus {
        installed: true,
        logged_in,
        account_type,
        plan_type,
        detail: if logged_in {
            None
        } else {
            Some("Not signed in to Codex.".into())
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiKeySource {
    Missing,
    Keychain,
    EnvVar,
}

pub type OpenRouterKeySource = ApiKeySource;

/// Secure OS keyring + environment variable lookup for an API-key provider.
/// Environment variables always take precedence over the keyring.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ApiKeyStore {
    service: &'static str,
    env_vars: &'static [&'static str],
}

impl ApiKeyStore {
    pub fn for_kind(kind: ProviderKind) -> Option<Self> {
        let (service, env_vars) = match kind {
            ProviderKind::OpenRouter => (OPENROUTER_KEYRING_SERVICE, OPENROUTER_ENV_VARS),
            ProviderKind::AnthropicApi => (ANTHROPIC_KEYRING_SERVICE, ANTHROPIC_ENV_VARS),
            ProviderKind::OpenAiApi => (OPENAI_KEYRING_SERVICE, OPENAI_ENV_VARS),
            ProviderKind::GeminiApi => (GEMINI_KEYRING_SERVICE, GEMINI_ENV_VARS),
            ProviderKind::Claude
            | ProviderKind::Codex
            | ProviderKind::Antigravity
            | ProviderKind::Local => return None,
        };
        Some(Self { service, env_vars })
    }

    /// Keyring service name for this provider.
    pub fn service(&self) -> &'static str {
        self.service
    }

    /// Environment variable names checked in order for this provider.
    pub fn env_vars(&self) -> &'static [&'static str] {
        self.env_vars
    }

    /// The first configured environment variable with a non-empty value, if any.
    pub fn active_env_var(&self) -> Option<&'static str> {
        self.env_vars.iter().copied().find(|name| {
            std::env::var(name)
                .ok()
                .is_some_and(|val| !val.trim().is_empty())
        })
    }

    pub fn key_source(&self) -> Result<ApiKeySource, AiError> {
        if self.active_env_var().is_some() {
            return Ok(ApiKeySource::EnvVar);
        }
        let entry = keyring::Entry::new(self.service, KEYRING_ACCOUNT)
            .map_err(|e| AiError::Keyring(self.storage_error_message(&e.to_string())))?;
        match entry.get_password() {
            Ok(key) if !key.trim().is_empty() => Ok(ApiKeySource::Keychain),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(ApiKeySource::Missing),
            Err(e) => Err(AiError::Keyring(self.storage_error_message(&e.to_string()))),
        }
    }

    pub fn load(&self) -> Result<Option<String>, AiError> {
        if let Some(name) = self.active_env_var()
            && let Ok(env_key) = std::env::var(name)
        {
            return validate_api_key(&env_key).map(Some);
        }
        let entry = keyring::Entry::new(self.service, KEYRING_ACCOUNT)
            .map_err(|e| AiError::Keyring(self.storage_error_message(&e.to_string())))?;
        match entry.get_password() {
            Ok(key) if !key.trim().is_empty() => validate_api_key(&key).map(Some),
            Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AiError::Keyring(self.storage_error_message(&e.to_string()))),
        }
    }

    pub fn save(&self, key: &str) -> Result<(), AiError> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return self.delete();
        }
        let validated = validate_api_key(trimmed)?;
        let entry = keyring::Entry::new(self.service, KEYRING_ACCOUNT)
            .map_err(|_| AiError::Keyring(self.save_failure_message()))?;
        entry
            .set_password(&validated)
            .map_err(|_| AiError::Keyring(self.save_failure_message()))
    }

    pub fn delete(&self) -> Result<(), AiError> {
        let entry = keyring::Entry::new(self.service, KEYRING_ACCOUNT)
            .map_err(|e| AiError::Keyring(self.storage_error_message(&e.to_string())))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AiError::Keyring(self.storage_error_message(&e.to_string()))),
        }
    }

    fn save_failure_message(&self) -> String {
        let env_var = self
            .env_vars
            .first()
            .copied()
            .unwrap_or("the provider API key environment variable");
        format!("Couldn't save the key to {SECRET_STORE_NAME}. Check that it's unlocked, or set {env_var}.")
    }

    fn storage_error_message(&self, detail: &str) -> String {
        format!("Couldn't access {SECRET_STORE_NAME}: {detail}")
    }
}

/// Trim an API key and reject empty values, non-ASCII characters, or ASCII control characters
/// before it is placed in an HTTP header.
pub(crate) fn validate_api_key(raw: &str) -> Result<String, AiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AiError::Protocol("API key cannot be empty.".into()));
    }
    if !trimmed.is_ascii() || trimmed.bytes().any(|b| b.is_ascii_control()) {
        return Err(AiError::Protocol(
            "API key contains invalid characters.".into(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Secure OS keyring storage for the user's OpenRouter API key.
pub struct OpenRouterKeyStore;

impl OpenRouterKeyStore {
    fn store() -> ApiKeyStore {
        ApiKeyStore::for_kind(ProviderKind::OpenRouter).expect("OpenRouter uses an API key")
    }

    pub fn key_source() -> Result<OpenRouterKeySource, AiError> {
        Self::store().key_source()
    }

    pub fn save_api_key(api_key: &str) -> Result<(), AiError> {
        Self::store().save(api_key)
    }

    pub fn load_api_key() -> Result<Option<String>, AiError> {
        Self::store().load()
    }

    pub fn delete_api_key() -> Result<(), AiError> {
        Self::store().delete()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApiKeyError {
    #[error("The API key was rejected.")]
    InvalidKey,
    #[error("This API key doesn't have permission for this request.")]
    NoPermission,
    #[error("Couldn't reach the provider: {0}")]
    Network(String),
    #[error("The request timed out.")]
    Timeout,
    #[error("Couldn't access {SECRET_STORE_NAME}: {0}")]
    Storage(String),
}

/// Validate an API key against its provider.
pub async fn verify_api_key(kind: ProviderKind, key: &str) -> Result<(), ApiKeyError> {
    if !kind.uses_api_key() {
        return Err(ApiKeyError::Network(
            "This provider does not use an API key.".into(),
        ));
    }
    let validated = validate_api_key(key).map_err(|_| ApiKeyError::InvalidKey)?;
    match kind {
        ProviderKind::AnthropicApi => {
            let base = crate::anthropic_api::DEFAULT_ANTHROPIC_BASE_URL;
            let http = crate::api_loop::build_http_client(base)
                .map_err(|err| ApiKeyError::Network(err.to_string()))?;
            crate::anthropic_api::verify_key(&http, base, &validated).await
        }
        ProviderKind::OpenAiApi => {
            let base = crate::openai_api::DEFAULT_OPENAI_BASE_URL;
            let http = crate::api_loop::build_http_client(base)
                .map_err(|err| ApiKeyError::Network(err.to_string()))?;
            crate::openai_api::verify_key(&http, base, &validated).await
        }
        ProviderKind::GeminiApi => {
            let base = crate::gemini_api::DEFAULT_GEMINI_BASE_URL;
            let http = crate::api_loop::build_http_client(base)
                .map_err(|err| ApiKeyError::Network(err.to_string()))?;
            crate::gemini_api::verify_key(&http, base, &validated).await
        }
        ProviderKind::OpenRouter => verify_openrouter_key(&validated)
            .await
            .map(|_| ())
            .map_err(|err| match err {
                OpenRouterKeyError::InvalidKey => ApiKeyError::InvalidKey,
                OpenRouterKeyError::Timeout => ApiKeyError::Timeout,
                OpenRouterKeyError::Network(msg) => ApiKeyError::Network(msg),
                OpenRouterKeyError::Keychain(msg) => ApiKeyError::Storage(msg),
            }),
        ProviderKind::Claude
        | ProviderKind::Codex
        | ProviderKind::Antigravity
        | ProviderKind::Local => Err(ApiKeyError::Network(
            "This provider does not use an API key.".into(),
        )),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OpenRouterKeyError {
    #[error("OpenRouter rejected this API key.")]
    InvalidKey,
    #[error("Couldn't reach OpenRouter: {0}")]
    Network(String),
    #[error("OpenRouter request timed out.")]
    Timeout,
    #[error("Couldn't access {SECRET_STORE_NAME}: {0}")]
    Keychain(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OpenRouterCredit {
    Unreported,
    BalanceUsd(f64),
    KeyRemainingUsd(f64),
    Exhausted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenRouterKeyInfo {
    pub label: Option<String>,
    pub usage: Option<f64>,
    pub limit_remaining: Option<f64>,
    pub limit: Option<f64>,
    pub usage_daily: Option<f64>,
    pub usage_weekly: Option<f64>,
    pub usage_monthly: Option<f64>,
    pub is_free_tier: bool,
    pub credit: OpenRouterCredit,
}

pub fn openrouter_key_source() -> OpenRouterKeySource {
    OpenRouterKeyStore::key_source().unwrap_or(OpenRouterKeySource::Missing)
}

pub async fn verify_openrouter_key(api_key: &str) -> Result<OpenRouterKeyInfo, OpenRouterKeyError> {
    verify_openrouter_key_at(OPENROUTER_API_BASE_URL, api_key).await
}

pub async fn verify_saved_openrouter_key() -> Option<Result<OpenRouterKeyInfo, OpenRouterKeyError>>
{
    match OpenRouterKeyStore::load_api_key() {
        Ok(Some(key)) => Some(verify_openrouter_key(&key).await),
        Ok(None) => None,
        Err(err) => Some(Err(OpenRouterKeyError::Keychain(err.to_string()))),
    }
}

pub async fn save_and_verify_openrouter_key(
    api_key: &str,
) -> Result<OpenRouterKeyInfo, OpenRouterKeyError> {
    let trimmed = api_key.trim();
    let info = verify_openrouter_key(trimmed).await?;
    OpenRouterKeyStore::save_api_key(trimmed)
        .map_err(|err| OpenRouterKeyError::Keychain(err.to_string()))?;
    Ok(info)
}

async fn verify_openrouter_key_at(
    base_url: &str,
    api_key: &str,
) -> Result<OpenRouterKeyInfo, OpenRouterKeyError> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return Err(OpenRouterKeyError::InvalidKey);
    }

    let base = base_url.trim_end_matches('/');
    let client = reqwest::Client::new();
    let resp = client
        .get(format!("{base}/api/v1/key"))
        .bearer_auth(trimmed)
        .timeout(OPENROUTER_KEY_TIMEOUT)
        .send()
        .await
        .map_err(map_reqwest_error)?;

    let status = resp.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(OpenRouterKeyError::InvalidKey);
    }
    if !status.is_success() {
        return Err(OpenRouterKeyError::Network(format!(
            "HTTP {}",
            status.as_u16()
        )));
    }

    let body: Value = resp.json().await.map_err(map_reqwest_error)?;
    let data = body.get("data").ok_or_else(|| {
        OpenRouterKeyError::Network("Unexpected OpenRouter key response.".into())
    })?;

    let label = data.get("label").and_then(Value::as_str).map(String::from);
    let usage = data.get("usage").and_then(Value::as_f64);
    let usage_daily = data.get("usage_daily").and_then(Value::as_f64);
    let usage_weekly = data.get("usage_weekly").and_then(Value::as_f64);
    let usage_monthly = data.get("usage_monthly").and_then(Value::as_f64);
    let limit = data.get("limit").and_then(Value::as_f64);
    let limit_remaining = data.get("limit_remaining").and_then(Value::as_f64);
    let is_free_tier = data
        .get("is_free_tier")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Account credits are optional and may return 403 for non-management keys.
    let credit = match fetch_openrouter_credits(&client, base, trimmed).await {
        Some(credit) => credit,
        None => match (limit, limit_remaining) {
            (Some(_), Some(rem)) if rem <= OPENROUTER_CREDIT_EPSILON => OpenRouterCredit::Exhausted,
            (_, Some(rem)) => OpenRouterCredit::KeyRemainingUsd(rem.max(0.0)),
            _ => OpenRouterCredit::Unreported,
        },
    };

    Ok(OpenRouterKeyInfo {
        label,
        usage,
        limit_remaining,
        limit,
        usage_daily,
        usage_weekly,
        usage_monthly,
        is_free_tier,
        credit,
    })
}

async fn fetch_openrouter_credits(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Option<OpenRouterCredit> {
    let resp = client
        .get(format!("{base_url}/api/v1/credits"))
        .bearer_auth(api_key)
        .timeout(OPENROUTER_CREDITS_TIMEOUT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let data = body.get("data")?;
    let total_credits = data.get("total_credits").and_then(Value::as_f64)?;
    let total_usage = data.get("total_usage").and_then(Value::as_f64)?;
    let remaining = (total_credits - total_usage).max(0.0);
    if remaining <= OPENROUTER_CREDIT_EPSILON {
        Some(OpenRouterCredit::Exhausted)
    } else {
        Some(OpenRouterCredit::BalanceUsd(remaining))
    }
}

fn map_reqwest_error(err: reqwest::Error) -> OpenRouterKeyError {
    if err.is_timeout() {
        OpenRouterKeyError::Timeout
    } else {
        OpenRouterKeyError::Network(err.without_url().to_string())
    }
}

fn generate_pkce_pair() -> (String, String) {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let challenge = pkce_s256_challenge(&verifier);
    (verifier, challenge)
}

fn pkce_s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

fn percent_encode_rfc3986(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[derive(Deserialize)]
struct OpenRouterCallbackQuery {
    code: Option<String>,
    error: Option<String>,
}

type CallbackSlot = Arc<Mutex<Option<oneshot::Sender<Result<String, OpenRouterKeyError>>>>>;

async fn openrouter_callback_handler(
    State(slot): State<CallbackSlot>,
    Query(query): Query<OpenRouterCallbackQuery>,
) -> (StatusCode, Html<&'static str>) {
    let code = query.code.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    let result = match (code, query.error) {
        (Some(code), None) => Ok(code),
        _ => Err(OpenRouterKeyError::Network(
            "OpenRouter sign-in did not return an authorization code.".into(),
        )),
    };
    let ok = result.is_ok();
    if let Ok(mut guard) = slot.lock()
        && let Some(tx) = guard.take()
    {
        let _ = tx.send(result);
    }
    if ok {
        (
            StatusCode::OK,
            Html(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>Locus</title></head>\
                 <body style=\"font-family:-apple-system,system-ui,sans-serif;padding:48px;text-align:center\">\
                 <p>Signed in to OpenRouter. You can return to Locus.</p></body></html>",
            ),
        )
    } else {
        (
            StatusCode::BAD_REQUEST,
            Html(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>Locus</title></head>\
                 <body style=\"font-family:-apple-system,system-ui,sans-serif;padding:48px;text-align:center\">\
                 <p>OpenRouter sign-in did not finish. You can return to Locus and try again.</p></body></html>",
            ),
        )
    }
}

struct ShutdownOnDrop(Option<oneshot::Sender<()>>);

impl Drop for ShutdownOnDrop {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
    }
}

/// Run OpenRouter's OAuth PKCE browser sign-in flow and verify the issued API key.
///
/// The caller is responsible for persisting the returned key via [`OpenRouterKeyStore::save_api_key`].
pub async fn run_openrouter_oauth(
    on_url: impl FnOnce(String) + Send + 'static,
) -> Result<(String, OpenRouterKeyInfo), OpenRouterKeyError> {
    run_openrouter_oauth_at(
        OPENROUTER_AUTH_BASE_URL,
        OPENROUTER_API_BASE_URL,
        LOGIN_TIMEOUT,
        on_url,
    )
    .await
}

async fn run_openrouter_oauth_at(
    auth_base_url: &str,
    api_base_url: &str,
    timeout: Duration,
    on_url: impl FnOnce(String) + Send + 'static,
) -> Result<(String, OpenRouterKeyInfo), OpenRouterKeyError> {
    let (verifier, challenge) = generate_pkce_pair();
    let token = Uuid::new_v4().simple().to_string();
    let path = format!("/cb/{token}");

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|err| OpenRouterKeyError::Network(err.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|err| OpenRouterKeyError::Network(err.to_string()))?
        .port();

    let (code_tx, code_rx) = oneshot::channel();
    let slot: CallbackSlot = Arc::new(Mutex::new(Some(code_tx)));
    let app = Router::new()
        .route(&path, get(openrouter_callback_handler))
        .with_state(slot);

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let _shutdown_guard = ShutdownOnDrop(Some(shutdown_tx));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    let callback_url = format!("http://127.0.0.1:{port}{path}");
    let auth_url = format!(
        "{}/auth?callback_url={}&code_challenge={}&code_challenge_method=S256",
        auth_base_url.trim_end_matches('/'),
        percent_encode_rfc3986(&callback_url),
        percent_encode_rfc3986(&challenge),
    );
    on_url(auth_url);

    let code = match tokio::time::timeout(timeout, code_rx).await {
        Ok(Ok(Ok(code))) => code,
        Ok(Ok(Err(err))) => return Err(err),
        Ok(Err(_)) => {
            return Err(OpenRouterKeyError::Network(
                "Sign-in listener closed before completing.".into(),
            ));
        }
        Err(_) => return Err(OpenRouterKeyError::Timeout),
    };

    drop(_shutdown_guard);

    let api_base = api_base_url.trim_end_matches('/');
    let client = reqwest::Client::new();
    let exchange_resp = client
        .post(format!("{api_base}/api/v1/auth/keys"))
        .timeout(OPENROUTER_KEY_TIMEOUT)
        .json(&json!({
            "code": code,
            "code_verifier": verifier,
            "code_challenge_method": "S256",
        }))
        .send()
        .await
        .map_err(map_reqwest_error)?;

    let status = exchange_resp.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(OpenRouterKeyError::InvalidKey);
    }
    if !status.is_success() {
        return Err(OpenRouterKeyError::Network(format!(
            "HTTP {}",
            status.as_u16()
        )));
    }

    let body: Value = exchange_resp.json().await.map_err(map_reqwest_error)?;
    let key = body
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or_else(|| {
            OpenRouterKeyError::Network("OpenRouter did not return an API key.".into())
        })?
        .to_string();

    let info = verify_openrouter_key_at(api_base, &key).await?;
    Ok((key, info))
}

pub fn provider_install_command(kind: ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::Claude => Some("curl -fsSL https://claude.ai/install.sh | bash"),
        ProviderKind::Codex => Some("curl -fsSL https://chatgpt.com/codex/install.sh | sh"),
        ProviderKind::Antigravity => {
            Some("curl -fsSL https://antigravity.google/cli/install.sh | bash")
        }
        ProviderKind::OpenRouter
        | ProviderKind::AnthropicApi
        | ProviderKind::OpenAiApi
        | ProviderKind::GeminiApi
        | ProviderKind::Local => None,
    }
}

pub fn provider_install_guide_url(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Claude => "https://code.claude.com/docs/en/quickstart",
        ProviderKind::Codex => "https://github.com/openai/codex#installing-and-running-codex-cli",
        ProviderKind::Antigravity => {
            "https://antigravity.google/docs/getting-started/?app=antigravity&tab=cli"
        }
        ProviderKind::OpenRouter => "https://openrouter.ai/keys",
        ProviderKind::AnthropicApi => "https://platform.claude.com/settings/keys",
        ProviderKind::OpenAiApi => "https://platform.openai.com/api-keys",
        ProviderKind::GeminiApi => "https://aistudio.google.com/api-keys",
        ProviderKind::Local => "https://ollama.com/download",
    }
}

fn provider_install_script_url(kind: ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::Claude => Some("https://claude.ai/install.sh"),
        ProviderKind::Codex => Some("https://chatgpt.com/codex/install.sh"),
        ProviderKind::Antigravity => Some("https://antigravity.google/cli/install.sh"),
        ProviderKind::OpenRouter
        | ProviderKind::AnthropicApi
        | ProviderKind::OpenAiApi
        | ProviderKind::GeminiApi
        | ProviderKind::Local => None,
    }
}

pub async fn run_provider_install(kind: ProviderKind) -> Result<(), String> {
    let Some(url) = provider_install_script_url(kind) else {
        return Err("This provider uses an API key and does not require a CLI install.".into());
    };
    #[cfg(unix)]
    {
        let shell = if kind == ProviderKind::Codex {
            "/bin/sh"
        } else {
            "/bin/bash"
        };
        download_and_run_installer(url, shell, LOGIN_TIMEOUT).await
    }
    #[cfg(not(unix))]
    {
        let _ = url;
        Err(format!(
            "Automatic installation is only supported on macOS and Unix. See {}.",
            provider_install_guide_url(kind)
        ))
    }
}

#[cfg(unix)]
async fn download_and_run_installer(url: &str, shell: &str, timeout: Duration) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let started = std::time::Instant::now();
    let dir = tempfile::Builder::new()
        .prefix("locus-install-")
        .tempdir()
        .map_err(|_| "Couldn't create a temporary folder for the installer.".to_string())?;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
        .map_err(|_| "Couldn't secure the temporary installer folder.".to_string())?;
    let script_path = dir.path().join("install.sh");
    let script_arg = script_path.to_string_lossy().into_owned();

    // Download completely to a private temp file before executing so a truncated transfer
    // can never partially execute.
    run_install_command(
        "curl",
        &["-fsSL", "-o", &script_arg, url],
        timeout,
    )
    .await?;

    let meta = std::fs::metadata(&script_path)
        .map_err(|_| "Couldn't verify the downloaded installer.".to_string())?;
    if meta.len() == 0 {
        return Err("Downloaded installer was empty. Try the install guide instead.".to_string());
    }
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o700))
        .map_err(|_| "Couldn't prepare the downloaded installer.".to_string())?;

    let remaining = timeout.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Err(format!(
            "Installation did not finish within {} seconds. Try the install guide instead.",
            timeout.as_secs()
        ));
    }

    let result = run_install_command(shell, &[&script_arg], remaining).await;
    drop(dir);
    result
}

#[cfg(unix)]
async fn run_install_command(shell: &str, args: &[&str], timeout: Duration) -> Result<(), String> {
    let child = Command::new(shell)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Couldn't start the installer. Try the install guide instead.".to_string())?;

    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| {
            format!(
                "Installation did not finish within {} seconds. Try the install guide instead.",
                timeout.as_secs()
            )
        })?
        .map_err(|_| "Installation didn't finish. Try the install guide instead.".to_string())?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let combined = if stderr.trim().is_empty() {
        stdout.as_ref()
    } else {
        stderr.as_ref()
    };
    Err(summarize_install_error(combined))
}

fn summarize_install_error(raw_output: &str) -> String {
    let stripped = strip_ansi(raw_output);
    let lower = stripped.to_ascii_lowercase();
    if is_network_login_error(&lower) {
        return "Couldn't download the installer. Check your internet connection and try again."
            .into();
    }
    for line in stripped.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || contains_url(trimmed)
            || contains_raw_path(trimmed)
            || is_exit_status_noise(trimmed)
        {
            continue;
        }
        return truncate_summary(trimmed, LOGIN_SUMMARY_MAX_CHARS);
    }
    "Installation failed. Try the install guide instead.".into()
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn write_fake_codex(
        dir: &Path,
        mcp_list_behavior: &str,
        log_path: &Path,
    ) -> std::path::PathBuf {
        let script = dir.join("fake-codex");
        let body = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"app-server\" ]; then\n\
               printf 'PWD=%s\\n' \"$PWD\" > \"{}\"\n\
               for arg in \"$@\"; do\n\
                 printf 'ARG=%s\\n' \"$arg\" >> \"{}\"\n\
               done\n\
               while IFS= read -r line; do\n\
                 case \"$line\" in\n\
                   *'\"id\":1'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{}}}}\\n' ;;\n\
                   *'\"id\":2'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"account\":{{\"type\":\"chatgpt\",\"planType\":\"plus\"}}}}}}\\n' ;;\n\
                 esac\n\
               done\n\
               exit 0\n\
             fi\n\
             {}\n",
            log_path.display(),
            log_path.display(),
            mcp_list_behavior
        );
        std::fs::write(&script, body).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        script
    }

    #[tokio::test]
    async fn check_codex_auth_disables_listed_mcp_servers_and_uses_isolated_cwd() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("app-server.log");
        let bin = write_fake_codex(
            dir.path(),
            "printf '[{\"name\":\"personal_mail\",\"enabled\":true},{\"name\":\"node_repl\",\"enabled\":true}]\\n'",
            &log_path,
        );

        let status = check_codex_auth_with_binary(&bin).await;
        assert!(status.installed);
        assert!(status.logged_in);
        assert_eq!(status.account_type.as_deref(), Some("chatgpt"));
        assert_eq!(status.plan_type.as_deref(), Some("plus"));
        assert_eq!(status.billing(), ProviderBilling::Subscription);

        let log = std::fs::read_to_string(&log_path).unwrap();
        assert!(log.contains("ARG=--disable\nARG=shell_tool\n"), "{log}");
        assert!(log.contains("ARG=--disable\nARG=plugins\n"), "{log}");
        assert!(
            log.contains("ARG=-c\nARG=mcp_servers.personal_mail.enabled=false\n"),
            "{log}"
        );
        assert!(
            log.contains("ARG=-c\nARG=mcp_servers.node_repl.enabled=false\n"),
            "{log}"
        );
        assert!(
            log.contains("ARG=-c\nARG=web_search=\"disabled\"\n"),
            "{log}"
        );

        let caller_cwd = std::env::current_dir().unwrap();
        let recorded_pwd = log.lines().find_map(|l| l.strip_prefix("PWD=")).unwrap();
        assert_ne!(Path::new(recorded_pwd), caller_cwd.as_path());
    }

    #[tokio::test]
    async fn check_codex_auth_still_isolates_when_mcp_list_fails() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("app-server.log");
        let bin = write_fake_codex(dir.path(), "exit 1", &log_path);

        let status = check_codex_auth_with_binary(&bin).await;
        assert!(status.installed);
        assert!(status.logged_in);
        assert_eq!(status.account_type.as_deref(), Some("chatgpt"));
        assert_eq!(status.plan_type.as_deref(), Some("plus"));
        assert_eq!(status.billing(), ProviderBilling::Subscription);

        let log = std::fs::read_to_string(&log_path).unwrap();
        assert!(log.contains("ARG=--disable\nARG=shell_tool\n"), "{log}");
        assert!(
            log.contains("ARG=-c\nARG=web_search=\"disabled\"\n"),
            "{log}"
        );
    }

    fn script(dir: &Path, body: &str) -> std::path::PathBuf {
        let path = dir.join("fake-cli");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn antigravity_status_follows_the_exit_code() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            dir.path(),
            r#"[ "$*" = "login --status" ] || exit 9
echo 'Signed in as reviewer@example.com (Google OAuth).'"#,
        );
        let status = check_antigravity_auth_with_binary(&bin, ANTIGRAVITY_STATUS_TIMEOUT).await;
        assert!(status.installed && status.logged_in);
        assert_eq!(status.email.as_deref(), Some("reviewer@example.com"));
        assert_eq!(status.binary_path, Some(bin.display().to_string()));

        let bin = script(dir.path(), "echo 'not signed in'; exit 1");
        let status = check_antigravity_auth_with_binary(&bin, ANTIGRAVITY_STATUS_TIMEOUT).await;
        assert!(status.installed && !status.logged_in);
        assert_eq!(status.email, None);

        let bin = script(dir.path(), "exec sleep 60");
        let status = check_antigravity_auth_with_binary(&bin, Duration::from_millis(200)).await;
        assert!(status.installed && !status.logged_in);
    }

    #[tokio::test]
    async fn logout_uses_the_provider_command_and_redacts_errors() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(dir.path(), r#"[ "$*" = "auth logout" ]"#);
        logout_with_binary(ProviderKind::Claude, &bin)
            .await
            .unwrap();
        let bin = script(dir.path(), r#"[ "$*" = "logout" ]"#);
        for kind in [ProviderKind::Codex, ProviderKind::Antigravity] {
            logout_with_binary(kind, &bin).await.unwrap();
        }
        let bin = script(dir.path(), "echo private-detail >&2; exit 1");
        let err = logout_with_binary(ProviderKind::Claude, &bin)
            .await
            .unwrap_err();
        assert!(!err.to_string().contains("private-detail"));
    }

    #[tokio::test]
    async fn login_reports_success_failure_and_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(dir.path(), r#"[ "$*" = "auth login" ]"#);
        login_with_binary(
            ProviderKind::Claude,
            &bin,
            &["auth", "login"],
            LOGIN_TIMEOUT,
            None,
        )
        .await
        .unwrap();

        let bin = script(dir.path(), "echo 'browser closed' >&2; exit 3");
        let error = login_with_binary(ProviderKind::Codex, &bin, &["login"], LOGIN_TIMEOUT, None)
            .await
            .unwrap_err();
        assert!(matches!(&error, AiError::Process(m) if m.contains("browser closed")));
        assert!(matches!(
            &error,
            AiError::Process(m) if !m.contains(&bin.display().to_string()) && !m.contains("exit status")
        ));

        // stdin stays open, so a prompt for a pasted code waits instead of failing.
        let bin = script(dir.path(), "read -r code; exit 0");
        let error = login_with_binary(
            ProviderKind::Codex,
            &bin,
            &["login"],
            Duration::from_millis(300),
            None,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("did not finish"), "{error}");
    }

    #[tokio::test]
    async fn claude_keychain_login_error_strips_urls_prompts_and_binary_paths() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            dir.path(),
            r#"printf "Couldn't log in: Couldn't save your login. If your Mac's keychain is locked, unlock it and log again.\n" >&2
printf "Opening browser to sign in...\n"
printf "If the browser didn't open, visit: https://claude.ai/oauth/authorize?code=true&scope=offline_access&client_id=abc\n"
printf "Paste code here if prompted > "
exit 1"#,
        );
        let error = login_with_binary(
            ProviderKind::Claude,
            &bin,
            &["auth", "login"],
            LOGIN_TIMEOUT,
            None,
        )
        .await
        .unwrap_err();
        let AiError::Process(msg) = error else {
            panic!("expected process error, got {error:?}");
        };
        assert_eq!(
            msg,
            format!(
                "Couldn't save your login to {SECRET_STORE_NAME}. Unlock your login keychain and try again."
            )
        );
        assert!(!msg.contains("http://") && !msg.contains("https://"));
        assert!(!msg.contains(&bin.display().to_string()));
        assert!(!msg.contains("Paste code"));
    }

    #[test]
    fn summarize_login_error_handles_claude_codex_and_antigravity_outputs() {
        let missing = summarize_login_error(
            ProviderKind::Claude,
            "claude: no bundled Claude Code found in /private/tmp/home",
        );
        assert!(missing.contains("launcher"));
        assert!(!missing.contains("/private"));
        // Inline Claude keychain dump (single line with URL and prompt).
        let raw_claude = "Couldn't log in: Couldn't save your login. If your Mac's keychain is locked, unlock it and log again. Opening browser to sign in... If the browser didn't open, visit: https://claude.ai/oauth/authorize?code=true&client_id=123 Paste code here if prompted >";
        assert_eq!(
            summarize_login_error(ProviderKind::Claude, raw_claude),
            format!(
                "Couldn't save your login to {SECRET_STORE_NAME}. Unlock your login keychain and try again."
            )
        );

        // Codex OAuth URL with `offline_access` must not falsely report a network error.
        let raw_codex = "\x1b[36mOpening browser to sign in...\x1b[0m\n\
            If the browser didn't open, visit: https://auth.openai.com/oauth/authorize?scope=openid+offline_access\n\
            \x1b[31mError: Your ChatGPT workspace does not allow CLI sign-in.\x1b[0m";
        assert_eq!(
            summarize_login_error(ProviderKind::Codex, raw_codex),
            "Your ChatGPT workspace does not allow CLI sign-in."
        );

        // Antigravity cancellation and network errors map to plain-English copy.
        let raw_agy_cancel = "Opening browser to sign in...\n\
            If the browser didn't open, visit: https://accounts.google.com/o/oauth2/v2/auth?x=1\n\
            agy: OAuth error: access_denied";
        assert_eq!(
            summarize_login_error(ProviderKind::Antigravity, raw_agy_cancel),
            "Sign-in was cancelled or timed out in the browser. Try again."
        );

        let raw_agy_net = "agy: Post \"https://oauth2.googleapis.com/token\": dial tcp: lookup oauth2.googleapis.com: no such host";
        assert_eq!(
            summarize_login_error(ProviderKind::Antigravity, raw_agy_net),
            "Couldn't reach the sign-in service. Check your internet connection and try again."
        );

        // Raw executable path lines and prompt-only dumps fall back cleanly.
        let raw_paths_only = "/tmp/locus-clean-session-123/bin/agy login failed with exit status: 1\n\
            Opening browser to sign in...\n\
            Paste code here if prompted >";
        assert_eq!(
            summarize_login_error(ProviderKind::Antigravity, raw_paths_only),
            "Sign-in didn't finish. Try again."
        );

        // Long error lines are capped cleanly.
        let long = format!("Error: {}", "word ".repeat(60));
        let summary = summarize_login_error(ProviderKind::Codex, &long);
        assert!(
            summary.chars().count() <= LOGIN_SUMMARY_MAX_CHARS,
            "{summary}"
        );
        assert!(summary.ends_with('…'), "{summary}");
    }

    #[tokio::test]
    async fn openrouter_has_no_cli_sign_in() {
        let error = run_provider_login(ProviderKind::OpenRouter)
            .await
            .unwrap_err();
        assert!(matches!(error, AiError::AuthRequired(provider, _) if provider == "openrouter"));
    }

    #[test]
    fn extract_login_url_finds_urls_across_provider_outputs() {
        assert_eq!(
            extract_login_url(
                "Opening browser to sign in…\nIf the browser didn't open, visit:\nhttps://claude.ai/oauth/authorize?code=true&state=abc\nPaste code here > "
            )
            .as_deref(),
            Some("https://claude.ai/oauth/authorize?code=true&state=abc")
        );
        assert_eq!(
            extract_login_url(
                "Opening your browser to sign in with Google...\n\n  https://accounts.google.com/o/oauth2/auth?client_id=123&redirect_uri=http%3A%2F%2Flocalhost%3A49336\n\nWaiting..."
            )
            .as_deref(),
            Some("https://accounts.google.com/o/oauth2/auth?client_id=123&redirect_uri=http%3A%2F%2Flocalhost%3A49336")
        );
    }

    #[tokio::test]
    async fn login_strips_browser_and_ssh_env_and_streams_url() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake-login");
        std::fs::write(
            &script,
            "#!/bin/sh\n\
             if [ -n \"$BROWSER\" ] || [ -n \"$SSH_CONNECTION\" ] || [ -n \"$SSH_CLIENT\" ] || [ -n \"$SSH_TTY\" ]; then\n\
               echo 'leaked env' >&2\n\
               exit 1\n\
             fi\n\
             echo 'Opening browser...'\n\
             echo '  https://accounts.google.com/o/oauth2/auth?state=ok'\n\
             exit 0\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        login_with_binary(
            ProviderKind::Antigravity,
            &script,
            &["login"],
            Duration::from_secs(5),
            Some(tx),
        )
        .await
        .unwrap();
        assert_eq!(
            rx.recv().await.as_deref(),
            Some("https://accounts.google.com/o/oauth2/auth?state=ok")
        );
    }

    async fn spawn_mock_server(router: Router) -> (String, ShutdownOnDrop) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await;
        });
        (format!("http://{addr}"), ShutdownOnDrop(Some(tx)))
    }

    #[test]
    fn provider_billing_uses_auth_metadata_and_never_assumes_subscription_when_logged_out() {
        let logged_out_claude = ClaudeAuthStatus {
            installed: true,
            logged_in: false,
            auth_method: Some("claudeai".into()),
            plan_tier: Some("max".into()),
            detail: None,
        };
        assert_eq!(logged_out_claude.billing(), ProviderBilling::Unknown);

        let api_claude = ClaudeAuthStatus {
            installed: true,
            logged_in: true,
            auth_method: Some("api_key".into()),
            plan_tier: None,
            detail: None,
        };
        assert_eq!(api_claude.billing(), ProviderBilling::Api);

        for method in ["claude.ai", "claudeai", "oauth"] {
            let sub_claude = ClaudeAuthStatus {
                installed: true,
                logged_in: true,
                auth_method: Some(method.into()),
                plan_tier: Some("pro".into()),
                detail: None,
            };
            assert_eq!(sub_claude.billing(), ProviderBilling::Subscription);
        }

        let logged_out_codex = CodexAccountStatus {
            installed: true,
            logged_in: false,
            account_type: Some("chatgpt".into()),
            plan_type: Some("plus".into()),
            detail: None,
        };
        assert_eq!(logged_out_codex.billing(), ProviderBilling::Unknown);

        for api_type in ["apiKey", "api_key"] {
            let codex_api = CodexAccountStatus {
                installed: true,
                logged_in: true,
                account_type: Some(api_type.into()),
                plan_type: Some(api_type.into()),
                detail: None,
            };
            assert_eq!(codex_api.billing(), ProviderBilling::Api);
        }

        let codex_sub = CodexAccountStatus {
            installed: true,
            logged_in: true,
            account_type: Some("chatgpt".into()),
            plan_type: Some("team".into()),
            detail: None,
        };
        assert_eq!(codex_sub.billing(), ProviderBilling::Subscription);

        // Deserializing legacy JSON without `accountType` keeps backwards compatibility.
        let legacy: CodexAccountStatus = serde_json::from_str(
            r#"{"installed":true,"loggedIn":true,"planType":"plus","detail":null}"#,
        )
        .unwrap();
        assert_eq!(legacy.account_type, None);
        assert_eq!(legacy.billing(), ProviderBilling::Unknown);

        let logged_out_agy = AntigravityAuthStatus {
            installed: true,
            logged_in: false,
            binary_path: None,
            email: None,
            plan_tier: None,
        };
        assert_eq!(logged_out_agy.billing(), ProviderBilling::Unknown);

        let agy = AntigravityAuthStatus {
            installed: true,
            logged_in: true,
            binary_path: None,
            email: Some("r@example.com".into()),
            plan_tier: None,
        };
        assert_eq!(agy.billing(), ProviderBilling::Subscription);
    }

    #[test]
    fn pkce_s256_vector_and_percent_encoding() {
        // RFC 7636 Appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_s256_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let (generated_verifier, generated_challenge) = generate_pkce_pair();
        assert!(generated_verifier.len() >= 43);
        assert_eq!(generated_challenge, pkce_s256_challenge(&generated_verifier));
        assert_eq!(
            percent_encode_rfc3986("http://127.0.0.1:4321/cb/abc-1_2.3~4"),
            "http%3A%2F%2F127.0.0.1%3A4321%2Fcb%2Fabc-1_2.3~4"
        );
    }

    #[tokio::test]
    async fn openrouter_verify_key_handles_credits_fallbacks_and_errors() {
        let app = Router::new()
            .route(
                "/api/v1/key",
                get(|headers: axum::http::HeaderMap| async move {
                    let auth = headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    match auth {
                        "Bearer sk-balance" => (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": {
                                    "label": "research",
                                    "usage": 1.25,
                                    "usage_daily": 0.4,
                                    "usage_weekly": 0.9,
                                    "usage_monthly": 1.25,
                                    "limit": 10.0,
                                    "limit_remaining": 8.75,
                                    "is_free_tier": false
                                }
                            })),
                        ),
                        "Bearer sk-zero-balance" => (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": {
                                    "label": "empty",
                                    "usage": 5.0,
                                    "limit": null,
                                    "limit_remaining": null,
                                    "is_free_tier": false
                                }
                            })),
                        ),
                        "Bearer sk-limit-only" => (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": {
                                    "label": "scoped",
                                    "usage": 2.0,
                                    "limit": 5.0,
                                    "limit_remaining": 3.0,
                                    "is_free_tier": false
                                }
                            })),
                        ),
                        "Bearer sk-limit-exhausted" => (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": {
                                    "label": "capped",
                                    "usage": 5.0,
                                    "limit": 5.0,
                                    "limit_remaining": 0.0,
                                    "is_free_tier": false
                                }
                            })),
                        ),
                        "Bearer sk-unreported" => (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": {
                                    "label": null,
                                    "usage": 0.0,
                                    "limit": null,
                                    "limit_remaining": null,
                                    "is_free_tier": true
                                }
                            })),
                        ),
                        _ => (
                            StatusCode::UNAUTHORIZED,
                            axum::Json(json!({ "error": { "message": "No auth credentials" } })),
                        ),
                    }
                }),
            )
            .route(
                "/api/v1/credits",
                get(|headers: axum::http::HeaderMap| async move {
                    let auth = headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    match auth {
                        "Bearer sk-balance" => (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": { "total_credits": 25.0, "total_usage": 7.5 }
                            })),
                        ),
                        "Bearer sk-zero-balance" => (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": { "total_credits": 5.0, "total_usage": 5.0 }
                            })),
                        ),
                        _ => (
                            StatusCode::FORBIDDEN,
                            axum::Json(json!({ "error": { "message": "Management key required" } })),
                        ),
                    }
                }),
            );
        let (base, _guard) = spawn_mock_server(app).await;

        let info = verify_openrouter_key_at(&base, "sk-balance").await.unwrap();
        assert_eq!(info.label.as_deref(), Some("research"));
        assert_eq!(info.usage, Some(1.25));
        assert_eq!(info.limit, Some(10.0));
        assert_eq!(info.usage_daily, Some(0.4));
        assert_eq!(info.usage_weekly, Some(0.9));
        assert_eq!(info.usage_monthly, Some(1.25));
        assert_eq!(info.limit_remaining, Some(8.75));
        assert!(!info.is_free_tier);
        assert_eq!(info.credit, OpenRouterCredit::BalanceUsd(17.5));

        let empty = verify_openrouter_key_at(&base, "sk-zero-balance")
            .await
            .unwrap();
        assert_eq!(empty.credit, OpenRouterCredit::Exhausted);

        let scoped = verify_openrouter_key_at(&base, "sk-limit-only")
            .await
            .unwrap();
        assert_eq!(scoped.credit, OpenRouterCredit::KeyRemainingUsd(3.0));

        let capped = verify_openrouter_key_at(&base, "sk-limit-exhausted")
            .await
            .unwrap();
        assert_eq!(capped.credit, OpenRouterCredit::Exhausted);

        let unreported = verify_openrouter_key_at(&base, "sk-unreported")
            .await
            .unwrap();
        assert!(unreported.is_free_tier);
        assert_eq!(unreported.credit, OpenRouterCredit::Unreported);

        assert_eq!(
            verify_openrouter_key_at(&base, "sk-bad").await,
            Err(OpenRouterKeyError::InvalidKey)
        );
        assert_eq!(
            verify_openrouter_key_at(&base, "   ").await,
            Err(OpenRouterKeyError::InvalidKey)
        );
    }

    #[tokio::test]
    async fn openrouter_oauth_pkce_flow_exchanges_and_verifies_key() {
        let seen_exchange = Arc::new(Mutex::new(None::<Value>));
        let seen_exchange_clone = Arc::clone(&seen_exchange);
        let app = Router::new()
            .route(
                "/api/v1/auth/keys",
                axum::routing::post(move |axum::Json(payload): axum::Json<Value>| {
                    let slot = Arc::clone(&seen_exchange_clone);
                    async move {
                        *slot.lock().unwrap() = Some(payload);
                        (StatusCode::OK, axum::Json(json!({ "key": "sk-oauth-good" })))
                    }
                }),
            )
            .route(
                "/api/v1/key",
                get(|headers: axum::http::HeaderMap| async move {
                    let auth = headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth == "Bearer sk-oauth-good" {
                        (
                            StatusCode::OK,
                            axum::Json(json!({
                                "data": {
                                    "label": "oauth",
                                    "usage": 0.0,
                                    "limit": 20.0,
                                    "limit_remaining": 20.0,
                                    "is_free_tier": false
                                }
                            })),
                        )
                    } else {
                        (StatusCode::UNAUTHORIZED, axum::Json(json!({})))
                    }
                }),
            )
            .route(
                "/api/v1/credits",
                get(|| async { StatusCode::FORBIDDEN }),
            );
        let (api_base, _guard) = spawn_mock_server(app).await;

        let (url_tx, url_rx) = oneshot::channel();
        let oauth_task = tokio::spawn({
            let api_base = api_base.clone();
            async move {
                run_openrouter_oauth_at(
                    "https://auth.example.test",
                    &api_base,
                    Duration::from_secs(5),
                    move |url| {
                        let _ = url_tx.send(url);
                    },
                )
                .await
            }
        });

        let auth_url = url_rx.await.unwrap();
        assert!(auth_url.starts_with("https://auth.example.test/auth?callback_url="));
        assert!(auth_url.contains("&code_challenge_method=S256"));

        let query = auth_url.split_once('?').unwrap().1;
        let mut callback_encoded = None;
        let mut challenge = None;
        for part in query.split('&') {
            if let Some(v) = part.strip_prefix("callback_url=") {
                callback_encoded = Some(v);
            } else if let Some(v) = part.strip_prefix("code_challenge=") {
                challenge = Some(v.to_string());
            }
        }
        let callback_url = percent_decode(callback_encoded.unwrap());
        assert!(callback_url.starts_with("http://127.0.0.1:"));
        assert!(callback_url.contains("/cb/"));

        let cb_resp = reqwest::get(format!("{callback_url}?code=test-auth-code"))
            .await
            .unwrap();
        assert_eq!(cb_resp.status(), StatusCode::OK);
        let html = cb_resp.text().await.unwrap();
        assert!(html.contains("Signed in to OpenRouter. You can return to Locus."));

        let (key, info) = oauth_task.await.unwrap().unwrap();
        assert_eq!(key, "sk-oauth-good");
        assert_eq!(info.label.as_deref(), Some("oauth"));
        assert_eq!(info.credit, OpenRouterCredit::KeyRemainingUsd(20.0));

        let payload = seen_exchange.lock().unwrap().clone().unwrap();
        assert_eq!(payload["code"], "test-auth-code");
        assert_eq!(payload["code_challenge_method"], "S256");
        let verifier = payload["code_verifier"].as_str().unwrap();
        assert_eq!(pkce_s256_challenge(verifier), challenge.unwrap());
    }

    #[tokio::test]
    async fn openrouter_oauth_times_out_when_callback_never_arrives() {
        let result = run_openrouter_oauth_at(
            "https://auth.example.test",
            "https://api.example.test",
            Duration::from_millis(120),
            |_url| {},
        )
        .await;
        assert_eq!(result, Err(OpenRouterKeyError::Timeout));
    }

    #[test]
    fn api_key_store_maps_services_env_vars_and_validates_keys() {
        assert_eq!(
            ApiKeyStore::for_kind(ProviderKind::OpenRouter).unwrap().service(),
            "locus.openrouter"
        );
        assert_eq!(
            ApiKeyStore::for_kind(ProviderKind::AnthropicApi).unwrap().service(),
            "locus.anthropic_api"
        );
        assert_eq!(
            ApiKeyStore::for_kind(ProviderKind::OpenAiApi).unwrap().service(),
            "locus.openai_api"
        );
        assert_eq!(
            ApiKeyStore::for_kind(ProviderKind::GeminiApi).unwrap().service(),
            "locus.gemini_api"
        );
        assert_eq!(
            ApiKeyStore::for_kind(ProviderKind::GeminiApi).unwrap().env_vars(),
            &["GEMINI_API_KEY", "GOOGLE_API_KEY"]
        );
        for non_key in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::Antigravity, ProviderKind::Local] {
            assert!(ApiKeyStore::for_kind(non_key).is_none());
        }
        assert_eq!(validate_api_key("  sk-test-123  ").unwrap(), "sk-test-123");
        assert!(validate_api_key("   ").is_err());
        assert!(validate_api_key("sk-bad\nkey").is_err());
        assert!(validate_api_key("sk-bad\u{0000}").is_err());
        assert!(validate_api_key("sk-café").is_err());
        assert!(!SECRET_STORE_NAME.is_empty());
        let msg = ApiKeyStore::for_kind(ProviderKind::AnthropicApi)
            .unwrap()
            .save_failure_message();
        assert!(msg.contains(SECRET_STORE_NAME));
        assert!(msg.contains("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn provider_install_metadata_matches_supported_providers() {
        assert_eq!(
            provider_install_command(ProviderKind::Claude),
            Some("curl -fsSL https://claude.ai/install.sh | bash")
        );
        assert_eq!(
            provider_install_command(ProviderKind::Codex),
            Some("curl -fsSL https://chatgpt.com/codex/install.sh | sh")
        );
        assert_eq!(
            provider_install_command(ProviderKind::Antigravity),
            Some("curl -fsSL https://antigravity.google/cli/install.sh | bash")
        );
        assert_eq!(provider_install_command(ProviderKind::OpenRouter), None);

        assert_eq!(
            provider_install_guide_url(ProviderKind::Claude),
            "https://code.claude.com/docs/en/quickstart"
        );
        assert_eq!(
            provider_install_guide_url(ProviderKind::Codex),
            "https://github.com/openai/codex#installing-and-running-codex-cli"
        );
        assert_eq!(
            provider_install_guide_url(ProviderKind::Antigravity),
            "https://antigravity.google/docs/getting-started/?app=antigravity&tab=cli"
        );
        assert_eq!(
            provider_install_guide_url(ProviderKind::OpenRouter),
            "https://openrouter.ai/keys"
        );
    }

    #[tokio::test]
    async fn run_provider_install_rejects_openrouter_and_summarizes_errors() {
        let err = run_provider_install(ProviderKind::OpenRouter)
            .await
            .unwrap_err();
        assert!(err.contains("API key"));

        let err = run_install_command("/bin/sh", &["-c", "echo 'permission denied' >&2; exit 1"], Duration::from_secs(5))
            .await
            .unwrap_err();
        assert_eq!(err, "permission denied");

        let err = run_install_command("/bin/sh", &["-c", "sleep 10"], Duration::from_millis(120))
            .await
            .unwrap_err();
        assert!(err.contains("did not finish"));
    }

    fn percent_decode(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
                out.push(u8::from_str_radix(hex, 16).unwrap());
                i += 3;
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    }
}
