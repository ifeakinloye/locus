//! Provider quota and usage-window types and live readers for Codex, Claude and Antigravity.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;

use crate::binary_lookup::{find_antigravity_binary, find_codex_binary};
use crate::codex::CodexProbe;
use crate::{AiError, ProviderKind};

const QUOTA_TIMEOUT: Duration = Duration::from_secs(5);
const ANTIGRAVITY_QUOTA_TIMEOUT: Duration = Duration::from_secs(10);
const SIX_HOURS_SECS: u64 = 6 * 3600;
const TEN_DAYS_SECS: u64 = 10 * 86_400;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    Session,
    Weekly,
    Monthly,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub kind: WindowKind,
    pub scope: Option<String>,
    pub used_percent: f32,
    pub duration_secs: Option<u64>,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderQuota {
    pub provider: ProviderKind,
    pub plan: Option<String>,
    pub windows: Vec<UsageWindow>,
    pub fetched_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum QuotaState {
    #[default]
    Unchecked,
    Loading,
    Ready(ProviderQuota),
    NotReported,
    Failed(String),
}

/// Map a window duration in seconds to its display category.
pub(crate) fn window_kind_from_duration_secs(secs: u64) -> WindowKind {
    if secs <= SIX_HOURS_SECS {
        WindowKind::Session
    } else if secs <= TEN_DAYS_SECS {
        WindowKind::Weekly
    } else {
        WindowKind::Monthly
    }
}

/// Normalize a utilization ratio (`0.0..=1.0`) or percentage (`0.0..=100.0`) to `0.0..=100.0`.
fn normalize_used_percent(raw: f64) -> Option<f32> {
    if !raw.is_finite() || raw < 0.0 {
        return None;
    }
    let pct = if raw <= 1.0 { raw * 100.0 } else { raw };
    Some(pct.clamp(0.0, 100.0) as f32)
}

fn parse_percent_value(value: &Value) -> Option<f32> {
    let raw = match value {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().trim_end_matches('%').parse::<f64>().ok()?,
        _ => return None,
    };
    normalize_used_percent(raw)
}

fn parse_direct_percent_value(value: &Value) -> Option<f32> {
    let raw = match value {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().trim_end_matches('%').parse::<f64>().ok()?,
        _ => return None,
    };
    if !raw.is_finite() || raw < 0.0 {
        return None;
    }
    Some(raw.clamp(0.0, 100.0) as f32)
}

fn parse_timestamp(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => {
            let secs = n
                .as_i64()
                .or_else(|| n.as_f64().filter(|v| v.is_finite()).map(|v| v as i64))?;
            if secs > 10_000_000_000 {
                Some(secs / 1000)
            } else {
                Some(secs)
            }
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
                return Some(dt.timestamp());
            }
            let num = trimmed.parse::<i64>().ok()?;
            if num > 10_000_000_000 {
                Some(num / 1000)
            } else {
                Some(num)
            }
        }
        _ => None,
    }
}

fn non_empty_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn classify_window_label(label: &str) -> (WindowKind, Option<String>, Option<u64>) {
    let lower = label.to_ascii_lowercase();
    if lower.contains("five_hour") || lower.contains("5h") || lower.contains("5_hour") {
        (WindowKind::Session, None, Some(5 * 3600))
    } else if lower.contains("session") {
        (WindowKind::Session, None, None)
    } else if lower.contains("seven_day") || lower.contains("7d") || lower.contains("week") {
        let scope = if lower.contains("opus") {
            Some("Opus".into())
        } else if lower.contains("sonnet") {
            Some("Sonnet".into())
        } else if lower.contains("haiku") {
            Some("Haiku".into())
        } else {
            None
        };
        (WindowKind::Weekly, scope, Some(7 * 86_400))
    } else if lower.contains("month") || lower.contains("30d") {
        (WindowKind::Monthly, None, Some(30 * 86_400))
    } else if lower.contains("day") || lower.contains("daily") || lower.contains("24h") {
        (WindowKind::Weekly, Some("Daily".into()), Some(86_400))
    } else {
        (WindowKind::Other, Some(label.to_string()), None)
    }
}

/// Fetch Codex subscription rate limits via `codex app-server`'s `account/rateLimits/read`.
pub async fn fetch_codex_quota() -> QuotaState {
    let Some(bin) = find_codex_binary() else {
        return QuotaState::NotReported;
    };
    fetch_codex_quota_with_binary(&bin, QUOTA_TIMEOUT).await
}

pub(crate) async fn fetch_codex_quota_with_binary(bin: &Path, timeout: Duration) -> QuotaState {
    let exchange = async {
        let mut probe = CodexProbe::start(bin).await?;
        let reply = probe
            .request("account/rateLimits/read", json!({}))
            .await;
        probe.shutdown().await;
        let reply = reply?;
        if let Some(err) = reply.get("error") {
            return Err(AiError::Protocol(format!(
                "codex account/rateLimits/read failed: {err}"
            )));
        }
        Ok(parse_codex_rate_limits(
            &reply["result"],
            chrono::Utc::now().timestamp(),
        ))
    };

    match tokio::time::timeout(timeout, exchange).await {
        Ok(Ok(state)) => state,
        Ok(Err(AiError::Protocol(_))) => QuotaState::NotReported,
        Ok(Err(err)) => QuotaState::Failed(err.to_string()),
        Err(_) => QuotaState::Failed("Timed out reading Codex usage limits.".into()),
    }
}

fn is_zero_cap_credit_bucket(bucket: &Value) -> bool {
    let limit_id = non_empty_str(bucket, "limitId")
        .or_else(|| non_empty_str(bucket, "limit_id"))
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_credit_id = limit_id.contains("credit");

    if let Some(credits) = bucket.get("credits") {
        let has_credits = credits.get("hasCredits").and_then(Value::as_bool);
        let unlimited = credits
            .get("unlimited")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let balance_zero = credits
            .get("balance")
            .and_then(|v| match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => s.trim().parse::<f64>().ok(),
                _ => None,
            })
            .is_some_and(|b| b <= 0.0);
        if is_credit_id && !unlimited && (has_credits == Some(false) || balance_zero) {
            return true;
        }
    }

    let cap = bucket
        .get("cap")
        .or_else(|| bucket.get("limit"))
        .and_then(Value::as_f64);
    if is_credit_id && cap == Some(0.0) {
        return true;
    }

    false
}

fn parse_codex_window(
    window: &Value,
    default_kind: WindowKind,
    scope: Option<String>,
) -> Option<UsageWindow> {
    if !window.is_object() {
        return None;
    }
    let used_val = window
        .get("usedPercent")
        .or_else(|| window.get("used_percent"))?;
    let used_percent = parse_direct_percent_value(used_val)?;
    let duration_secs = window
        .get("windowDurationMins")
        .or_else(|| window.get("window_duration_mins"))
        .and_then(Value::as_u64)
        .filter(|m| *m > 0)
        .map(|m| m.saturating_mul(60));
    let kind = duration_secs.map_or(default_kind, window_kind_from_duration_secs);
    let resets_at = window
        .get("resetsAt")
        .or_else(|| window.get("resets_at"))
        .and_then(parse_timestamp);
    Some(UsageWindow {
        kind,
        scope,
        used_percent,
        duration_secs,
        resets_at,
    })
}

/// Parse the `result` object from Codex `account/rateLimits/read`.
pub fn parse_codex_rate_limits(result: &Value, fetched_at: i64) -> QuotaState {
    let mut plan: Option<String> = None;
    let mut buckets: Vec<(Option<String>, &Value)> = Vec::new();

    if let Some(map) = result
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
    {
        for (limit_id, bucket) in map {
            if bucket.is_object() {
                buckets.push((Some(limit_id.clone()), bucket));
            }
        }
    }
    if buckets.is_empty()
        && let Some(single) = result.get("rateLimits")
    {
        if single.is_object() {
            buckets.push((None, single));
        } else if let Some(arr) = single.as_array() {
            for item in arr {
                if item.is_object() {
                    buckets.push((None, item));
                }
            }
        }
    }

    if buckets.is_empty() {
        return QuotaState::NotReported;
    }

    let multiple_buckets = buckets.len() > 1;
    let mut regular_windows = Vec::new();
    let mut credit_windows = Vec::new();

    for (key_id, bucket) in buckets {
        if plan.is_none() {
            plan = non_empty_str(bucket, "planType")
                .or_else(|| non_empty_str(bucket, "plan_type"))
                .map(String::from);
        }
        let scope = if multiple_buckets {
            non_empty_str(bucket, "limitName")
                .or_else(|| non_empty_str(bucket, "limit_name"))
                .or(key_id.as_deref())
                .filter(|s| !s.eq_ignore_ascii_case("codex"))
                .map(String::from)
        } else {
            None
        };

        let is_zero_cap = is_zero_cap_credit_bucket(bucket);
        let dest = if is_zero_cap {
            &mut credit_windows
        } else {
            &mut regular_windows
        };

        if let Some(primary) = bucket.get("primary")
            && let Some(w) = parse_codex_window(primary, WindowKind::Session, scope.clone())
        {
            dest.push(w);
        }
        if let Some(secondary) = bucket.get("secondary")
            && let Some(w) = parse_codex_window(secondary, WindowKind::Weekly, scope)
        {
            dest.push(w);
        }
    }

    let windows = if !regular_windows.is_empty() {
        regular_windows
    } else {
        credit_windows
    };

    if windows.is_empty() {
        return QuotaState::NotReported;
    }

    QuotaState::Ready(ProviderQuota {
        provider: ProviderKind::Codex,
        plan,
        windows,
        fetched_at,
    })
}

/// Parse a Claude Code `rate_limit_event` stream-json frame into a `ProviderQuota`.
///
/// Supports both `rate_limit_info.{rateLimitType, utilization, resetsAt}` and
/// `unifiedWindows` / `rate_limits.{five_hour, seven_day}` shapes. Returns `None` when no
/// window carries a concrete utilization value (never fabricates `0%`).
pub fn parse_claude_rate_limit_event(frame: &Value, fetched_at: i64) -> Option<ProviderQuota> {
    if frame.get("type").and_then(Value::as_str) != Some("rate_limit_event") {
        return None;
    }

    let mut windows = Vec::new();
    let info = frame.get("rate_limit_info");

    // Shape 1: rate_limit_info.{rateLimitType, utilization, resetsAt}
    if let Some(info) = info.filter(|v| v.is_object()) {
        if let Some(util_val) = info
            .get("utilization")
            .or_else(|| info.get("usedPercent"))
            .or_else(|| info.get("used_percent"))
            .or_else(|| info.get("used_percentage"))
            && let Some(used_percent) = parse_percent_value(util_val)
        {
            let label = non_empty_str(info, "rateLimitType")
                .or_else(|| non_empty_str(info, "rate_limit_type"))
                .unwrap_or("session");
            let (kind, scope, duration_secs) = classify_window_label(label);
            let resets_at = info
                .get("resetsAt")
                .or_else(|| info.get("resets_at"))
                .and_then(parse_timestamp);
            windows.push(UsageWindow {
                kind,
                scope,
                used_percent,
                duration_secs,
                resets_at,
            });
        }
    }

    // Shape 2: unifiedWindows (on frame or inside rate_limit_info).
    for container in [
        frame.get("unifiedWindows"),
        frame.get("unified_windows"),
        info.and_then(|i| i.get("unifiedWindows")),
        info.and_then(|i| i.get("unified_windows")),
    ]
    .into_iter()
    .flatten()
    {
        collect_named_windows(container, &mut windows);
    }

    // Shape 3: rate_limits.{five_hour, seven_day, ...} (on frame or inside rate_limit_info).
    for container in [
        frame.get("rate_limits"),
        frame.get("rateLimits"),
        info.and_then(|i| i.get("rate_limits")),
        info.and_then(|i| i.get("rateLimits")),
    ]
    .into_iter()
    .flatten()
    {
        collect_named_windows(container, &mut windows);
    }

    if windows.is_empty() {
        return None;
    }

    // Deduplicate windows with identical (kind, scope) keeping the latest entry.
    let deduped = dedupe_windows(windows);

    Some(ProviderQuota {
        provider: ProviderKind::Claude,
        plan: None,
        windows: deduped,
        fetched_at,
    })
}

/// Deduplicate windows with identical `(kind, scope)` keeping the latest entry.
fn dedupe_windows(windows: Vec<UsageWindow>) -> Vec<UsageWindow> {
    let mut deduped: Vec<UsageWindow> = Vec::new();
    for w in windows {
        if let Some(existing) = deduped
            .iter_mut()
            .find(|e| e.kind == w.kind && e.scope == w.scope)
        {
            *existing = w;
        } else {
            deduped.push(w);
        }
    }
    deduped
}

fn collect_named_windows(container: &Value, out: &mut Vec<UsageWindow>) {
    match container {
        Value::Object(map) => {
            for (name, entry) in map {
                if let Some(w) = parse_generic_window(entry, Some(name.as_str())) {
                    out.push(w);
                }
            }
        }
        Value::Array(items) => {
            for entry in items {
                if let Some(w) = parse_generic_window(entry, None) {
                    out.push(w);
                }
            }
        }
        _ => {}
    }
}

fn parse_generic_window(entry: &Value, key_hint: Option<&str>) -> Option<UsageWindow> {
    if !entry.is_object() {
        return None;
    }
    let used_percent = if let Some(val) = entry
        .get("utilization")
        .or_else(|| entry.get("used_fraction"))
        .or_else(|| entry.get("usedFraction"))
    {
        parse_percent_value(val)?
    } else if let Some(val) = entry
        .get("usedPercent")
        .or_else(|| entry.get("used_percent"))
        .or_else(|| entry.get("used_percentage"))
    {
        parse_direct_percent_value(val)?
    } else if let Some(val) = entry
        .get("remainingFraction")
        .or_else(|| entry.get("remaining_fraction"))
    {
        let remaining = val.as_f64().filter(|v| v.is_finite() && *v >= 0.0)?;
        let clamped = remaining.clamp(0.0, 1.0);
        ((1.0 - clamped) * 100.0) as f32
    } else if let Some(val) = entry
        .get("remainingPercent")
        .or_else(|| entry.get("remaining_percent"))
    {
        let remaining = val.as_f64().filter(|v| v.is_finite() && *v >= 0.0)?;
        let clamped = remaining.clamp(0.0, 100.0);
        (100.0 - clamped) as f32
    } else {
        return None;
    };

    let label = key_hint
        .or_else(|| non_empty_str(entry, "rateLimitType"))
        .or_else(|| non_empty_str(entry, "rate_limit_type"))
        .or_else(|| non_empty_str(entry, "type"))
        .or_else(|| non_empty_str(entry, "name"))
        .or_else(|| non_empty_str(entry, "id"))
        .or_else(|| non_empty_str(entry, "label"))
        .unwrap_or("quota");

    let explicit_duration = entry
        .get("windowDurationSecs")
        .or_else(|| entry.get("window_duration_secs"))
        .or_else(|| entry.get("window_seconds"))
        .and_then(Value::as_u64)
        .filter(|s| *s > 0)
        .or_else(|| {
            entry
                .get("windowDurationMins")
                .or_else(|| entry.get("window_duration_mins"))
                .and_then(Value::as_u64)
                .filter(|m| *m > 0)
                .map(|m| m.saturating_mul(60))
        });

    let (classified_kind, classified_scope, classified_duration) = classify_window_label(label);
    let duration_secs = explicit_duration.or(classified_duration);
    let kind = if classified_kind == WindowKind::Other {
        explicit_duration.map_or(WindowKind::Other, window_kind_from_duration_secs)
    } else {
        classified_kind
    };
    let scope = non_empty_str(entry, "scope")
        .map(String::from)
        .or(classified_scope);
    let resets_at = entry
        .get("resetsAt")
        .or_else(|| entry.get("resets_at"))
        .or_else(|| entry.get("resetTime"))
        .or_else(|| entry.get("reset_time"))
        .and_then(parse_timestamp);

    Some(UsageWindow {
        kind,
        scope,
        used_percent,
        duration_secs,
        resets_at,
    })
}

/// Fetch Antigravity usage limits by running `antigravity usage --json` directly with the
/// user's real `HOME` so the existing CLI login session is preserved.
pub async fn fetch_antigravity_quota() -> QuotaState {
    if cfg!(windows) {
        return QuotaState::NotReported;
    }
    let Some(bin) = find_antigravity_binary() else {
        return QuotaState::NotReported;
    };
    fetch_antigravity_quota_with_binary(&bin, ANTIGRAVITY_QUOTA_TIMEOUT).await
}

pub(crate) async fn fetch_antigravity_quota_with_binary(
    bin: &Path,
    timeout: Duration,
) -> QuotaState {
    let output = tokio::time::timeout(
        timeout,
        Command::new(bin)
            .args(["usage", "--json"])
            .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output(),
    )
    .await;

    let Ok(Ok(out)) = output else {
        return QuotaState::NotReported;
    };
    if !out.status.success() {
        return QuotaState::NotReported;
    }
    parse_antigravity_quota(
        &String::from_utf8_lossy(&out.stdout),
        chrono::Utc::now().timestamp(),
    )
}

/// Parse stdout from `antigravity usage --json`. Returns `NotReported` on any unexpected
/// schema, missing utilization, or non-JSON output.
pub fn parse_antigravity_quota(stdout: &str, fetched_at: i64) -> QuotaState {
    let Ok(value) = serde_json::from_str::<Value>(stdout.trim()) else {
        return QuotaState::NotReported;
    };
    if !value.is_object() {
        return QuotaState::NotReported;
    }
    let account = value.get("account");
    let plan = non_empty_str(&value, "plan")
        .or_else(|| non_empty_str(&value, "planTier"))
        .or_else(|| non_empty_str(&value, "plan_tier"))
        .or_else(|| non_empty_str(&value, "planName"))
        .or_else(|| non_empty_str(&value, "plan_name"))
        .or_else(|| non_empty_str(&value, "subscriptionTier"))
        .or_else(|| non_empty_str(&value, "tier"))
        .or_else(|| account.and_then(|a| non_empty_str(a, "plan")))
        .or_else(|| account.and_then(|a| non_empty_str(a, "planTier")))
        .or_else(|| account.and_then(|a| non_empty_str(a, "tier")))
        .map(String::from);

    let mut windows = Vec::new();
    for key in [
        "windows",
        "quotas",
        "buckets",
        "quotaBuckets",
        "quota_buckets",
        "modelPools",
        "model_pools",
        "pools",
        "models",
        "limits",
        "rate_limits",
        "rateLimits",
        "usage",
    ] {
        if let Some(container) = value.get(key) {
            collect_named_windows(container, &mut windows);
        }
    }
    if windows.is_empty()
        && let Some(arr) = value.get("groups").and_then(Value::as_array)
    {
        for group in arr {
            let group_name = non_empty_str(group, "name").or_else(|| non_empty_str(group, "id"));
            if let Some(quota) = group.get("quota") {
                if let Some(w) = parse_generic_window(quota, group_name) {
                    windows.push(w);
                }
            } else if let Some(w) = parse_generic_window(group, group_name) {
                windows.push(w);
            }
        }
    }
    let windows = dedupe_windows(windows);
    if windows.is_empty() {
        return QuotaState::NotReported;
    }
    QuotaState::Ready(ProviderQuota {
        provider: ProviderKind::Antigravity,
        plan,
        windows,
        fetched_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_rate_limits_parses_dynamic_windows_and_skips_zero_cap_credits() {
        let payload = json!({
            "rateLimitsByLimitId": {
                "codex": {
                    "planType": "plus",
                    "primary": { "usedPercent": 24, "windowDurationMins": 300, "resetsAt": 1_800_000_000 },
                    "secondary": { "usedPercent": 61.5, "windowDurationMins": 10_080, "resetsAt": 1_800_500_000 }
                },
                "credits": {
                    "limitId": "credits",
                    "credits": { "hasCredits": false, "unlimited": false, "balance": "0" },
                    "primary": { "usedPercent": 100, "windowDurationMins": 43_200, "resetsAt": 1_801_000_000 }
                }
            }
        });
        let QuotaState::Ready(quota) = parse_codex_rate_limits(&payload, 1_799_999_000) else {
            panic!("expected ready quota");
        };
        assert_eq!(quota.provider, ProviderKind::Codex);
        assert_eq!(quota.plan.as_deref(), Some("plus"));
        assert_eq!(quota.windows.len(), 2);
        assert_eq!(quota.windows[0].kind, WindowKind::Session);
        assert_eq!(quota.windows[0].used_percent, 24.0);
        assert_eq!(quota.windows[0].duration_secs, Some(18_000));
        assert_eq!(quota.windows[0].resets_at, Some(1_800_000_000));
        assert_eq!(quota.windows[1].kind, WindowKind::Weekly);
        assert_eq!(quota.windows[1].used_percent, 61.5);
        assert_eq!(quota.windows[1].duration_secs, Some(604_800));
    }

    #[test]
    fn codex_rate_limits_supports_legacy_fallback_and_monthly_window() {
        let legacy = json!({
            "rateLimits": {
                "planType": "team",
                "primary": { "usedPercent": 10, "windowDurationMins": 45_000, "resetsAt": 1_800_000_000 }
            }
        });
        let QuotaState::Ready(quota) = parse_codex_rate_limits(&legacy, 100) else {
            panic!("expected ready quota");
        };
        assert_eq!(quota.plan.as_deref(), Some("team"));
        assert_eq!(quota.windows.len(), 1);
        assert_eq!(quota.windows[0].kind, WindowKind::Monthly);
        assert_eq!(
            parse_codex_rate_limits(&json!({}), 100),
            QuotaState::NotReported
        );
    }

    #[test]
    fn claude_rate_limit_event_normalizes_fractions_and_skips_missing_utilization() {
        // Missing utilization in "allowed" frame must never become 0%.
        let allowed_no_util = json!({
            "type": "rate_limit_event",
            "rate_limit_info": {
                "status": "allowed",
                "rateLimitType": "five_hour",
                "resetsAt": 1_800_000_000
            }
        });
        assert!(parse_claude_rate_limit_event(&allowed_no_util, 100).is_none());

        // Fraction 0.37 -> 37.0%.
        let frac = json!({
            "type": "rate_limit_event",
            "rate_limit_info": {
                "status": "allowed_warning",
                "rateLimitType": "five_hour",
                "utilization": 0.37,
                "resetsAt": 1_800_000_000
            }
        });
        let q = parse_claude_rate_limit_event(&frac, 100).unwrap();
        assert_eq!(q.provider, ProviderKind::Claude);
        assert_eq!(q.windows.len(), 1);
        assert_eq!(q.windows[0].kind, WindowKind::Session);
        assert!((q.windows[0].used_percent - 37.0).abs() < 0.01);

        // Percentage 72.5 stays 72.5%, unifiedWindows + rate_limits shapes work too.
        let unified = json!({
            "type": "rate_limit_event",
            "unifiedWindows": {
                "five_hour": { "utilization": 72.5, "resetsAt": 1_800_000_000 },
                "seven_day_sonnet": { "utilization": 0.25, "resetsAt": 1_800_500_000 }
            }
        });
        let q2 = parse_claude_rate_limit_event(&unified, 100).unwrap();
        assert_eq!(q2.windows.len(), 2);
        let session = q2
            .windows
            .iter()
            .find(|w| w.kind == WindowKind::Session)
            .unwrap();
        let weekly = q2
            .windows
            .iter()
            .find(|w| w.kind == WindowKind::Weekly)
            .unwrap();
        assert!((session.used_percent - 72.5).abs() < 0.01);
        assert!((weekly.used_percent - 25.0).abs() < 0.01);
        assert_eq!(weekly.scope.as_deref(), Some("Sonnet"));

        let rate_limits = json!({
            "type": "rate_limit_event",
            "rate_limits": {
                "five_hour": { "used_percentage": 42, "resets_at": "2026-12-25T12:00:00Z" },
                "seven_day": { "utilization": 0.5, "resets_at": 1_800_500_000 }
            }
        });
        let q3 = parse_claude_rate_limit_event(&rate_limits, 100).unwrap();
        assert_eq!(q3.windows.len(), 2);
    }

    #[test]
    fn antigravity_quota_parses_windows_and_returns_not_reported_on_unknown_shape() {
        let valid = json!({
            "plan": "Pro",
            "windows": [
                { "name": "five_hour", "remainingFraction": 0.65, "resetTime": "2026-12-25T12:00:00Z" },
                { "name": "weekly", "usedPercent": 40.0, "windowDurationSecs": 604800 }
            ]
        });
        let QuotaState::Ready(q) = parse_antigravity_quota(&valid.to_string(), 100) else {
            panic!("expected ready quota");
        };
        assert_eq!(q.provider, ProviderKind::Antigravity);
        assert_eq!(q.plan.as_deref(), Some("Pro"));
        assert_eq!(q.windows.len(), 2);
        assert!((q.windows[0].used_percent - 35.0).abs() < 0.01);
        assert_eq!(q.windows[0].kind, WindowKind::Session);
        assert_eq!(q.windows[1].used_percent, 40.0);
        assert_eq!(q.windows[1].kind, WindowKind::Weekly);

        assert_eq!(
            parse_antigravity_quota("not json", 100),
            QuotaState::NotReported
        );
        assert_eq!(
            parse_antigravity_quota(r#"{"windows":[{"name":"five_hour"}]}"#, 100),
            QuotaState::NotReported
        );
        assert_eq!(
            parse_antigravity_quota(r#"{"status":"signed_out"}"#, 100),
            QuotaState::NotReported
        );
    }

    #[test]
    fn antigravity_quota_parses_extended_shapes_and_deduplicates_windows() {
        let model_pools = json!({
            "account": { "plan": "ultra_pro" },
            "modelPools": {
                "gemini-pro": { "remainingPercent": 70.0, "windowDurationSecs": 18_000, "scope": "Gemini Pro" },
                "weekly": { "usedPercent": 20.0 }
            },
            "quotaBuckets": [
                { "name": "weekly", "usedPercent": 45.0 }
            ]
        });
        let QuotaState::Ready(q) = parse_antigravity_quota(&model_pools.to_string(), 200) else {
            panic!("expected ready quota for modelPools/quotaBuckets");
        };
        assert_eq!(q.plan.as_deref(), Some("ultra_pro"));
        assert_eq!(q.windows.len(), 2);
        let gemini = q
            .windows
            .iter()
            .find(|w| w.scope.as_deref() == Some("Gemini Pro"))
            .expect("gemini pool window");
        assert_eq!(gemini.kind, WindowKind::Session);
        assert!((gemini.used_percent - 30.0).abs() < 0.01);
        let weekly = q
            .windows
            .iter()
            .find(|w| w.kind == WindowKind::Weekly && w.scope.is_none())
            .expect("deduplicated weekly window");
        // Latest entry (modelPools, iterated after quotaBuckets) wins.
        assert!((weekly.used_percent - 20.0).abs() < 0.01);

        let nested_plan_tier = json!({
            "account": { "planTier": "Pro" },
            "limits": { "five_hour": { "utilization": 0.2 } }
        });
        let QuotaState::Ready(q2) = parse_antigravity_quota(&nested_plan_tier.to_string(), 200)
        else {
            panic!("expected ready quota for account.planTier");
        };
        assert_eq!(q2.plan.as_deref(), Some("Pro"));
        assert_eq!(q2.windows.len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_and_antigravity_binary_helpers_work_with_fake_clis() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();

        let codex_bin = dir.path().join("fake-codex");
        std::fs::write(
            &codex_bin,
            r#"#!/bin/sh
if [ "$1" != app-server ]; then
  echo '[]'
  exit 0
fi
while IFS= read -r line; do
  case "$line" in
    *'"id":1'*) printf '{"id":1,"result":{}}\n' ;;
    *'"account/rateLimits/read"'*)
      printf '{"id":2,"result":{"rateLimitsByLimitId":{"codex":{"planType":"pro","primary":{"usedPercent":12,"windowDurationMins":300,"resetsAt":1800000000}}}}}\n'
      ;;
  esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&codex_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let QuotaState::Ready(codex_q) =
            fetch_codex_quota_with_binary(&codex_bin, Duration::from_secs(5)).await
        else {
            panic!("expected codex quota");
        };
        assert_eq!(codex_q.plan.as_deref(), Some("pro"));
        assert_eq!(codex_q.windows[0].used_percent, 12.0);

        let expected_home = std::env::var("HOME").unwrap_or_default();
        let agy_bin = dir.path().join("fake-agy");
        std::fs::write(
            &agy_bin,
            r#"#!/bin/sh
if [ "$1" = "usage" ] && [ "$2" = "--json" ]; then
  printf '{"plan":"%s","buckets":[{"name":"5h","usedPercent":55,"resetsAt":1800000000}]}\n' "$HOME"
  exit 0
fi
exit 1
"#,
        )
        .unwrap();
        std::fs::set_permissions(&agy_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let QuotaState::Ready(agy_q) =
            fetch_antigravity_quota_with_binary(&agy_bin, Duration::from_secs(5)).await
        else {
            panic!("expected antigravity quota");
        };
        assert_eq!(agy_q.windows[0].used_percent, 55.0);
        assert_eq!(agy_q.plan.as_deref(), Some(expected_home.as_str()));
    }
}
