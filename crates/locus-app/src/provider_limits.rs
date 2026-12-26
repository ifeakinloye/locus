//! Provider usage-limit and local-server refresh controller and pure formatting helpers.

use std::net::Ipv4Addr;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::Context;
use locus_ai::{
    AiError, LocalServerState, OpenRouterKeyStore, ProviderBilling, ProviderKind, ProviderQuota,
    QuotaState, UsageWindow, WindowKind,
};
use locus_core::{LocalEndpointConfig, LocusStore};

use crate::ai_bridge::provider_name;
use crate::app::LocusApp;

pub const CLAUDE_QUOTA_PREF_KEY: &str = "claude_quota_snapshot";
pub const PACE_TOLERANCE_PERCENT: f32 = 5.0;
pub const EMPTY_PERCENT_THRESHOLD: f32 = 0.5;
pub const DEFAULT_CUSTOM_LOCAL_URL: &str = "http://127.0.0.1:8080/v1";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LimitTone {
    Normal,
    PaceWarning,
    Exhausted,
}

pub fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn window_kind_label(kind: WindowKind) -> &'static str {
    match kind {
        WindowKind::Session => "Session",
        WindowKind::Weekly => "Weekly",
        WindowKind::Monthly => "Monthly",
        WindowKind::Other => "Limit",
    }
}

/// Title-case subscription plan labels (e.g. `"plus"` -> `"Plus"`, `"pro_plus"` -> `"Pro Plus"`).
pub fn title_case_plan(raw: &str) -> String {
    raw.split(|c: char| matches!(c, '_' | '-' | ' ' | '\t'))
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut word: String = first.to_uppercase().collect();
                    word.extend(chars.flat_map(char::to_lowercase));
                    word
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Detect provider rate-limit or quota-exhaustion errors from either the raw error or display message.
pub fn is_rate_limit_error(err: &AiError, message: &str) -> bool {
    const NEEDLES: &[&str] = &[
        "rate limit",
        "rate_limit",
        "usage limit",
        "quota exceeded",
        "quota reached",
        "too many requests",
        "429",
    ];
    let raw = err.to_string().to_ascii_lowercase();
    let msg = message.to_ascii_lowercase();
    NEEDLES
        .iter()
        .any(|needle| raw.contains(needle) || msg.contains(needle))
}

/// Format a batch pause message referencing the exhausted quota window and reset countdown when known.
pub fn format_rate_limit_pause(
    kind: ProviderKind,
    quota: Option<&QuotaState>,
    now_secs: i64,
) -> String {
    let provider = provider_name(kind);
    if let Some(QuotaState::Ready(q)) = quota {
        let active = active_windows(q, now_secs);
        let picked = active
            .iter()
            .copied()
            .filter(|w| w.used_percent >= 95.0 && w.resets_at.is_some())
            .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
            .or_else(|| {
                active
                    .iter()
                    .copied()
                    .filter(|w| w.resets_at.is_some())
                    .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
            });
        if let Some(win) = picked
            && let Some(resets_at) = win.resets_at
        {
            let window_name = match win.kind {
                WindowKind::Session => "session",
                WindowKind::Weekly => "weekly",
                WindowKind::Monthly => "monthly",
                WindowKind::Other => "rate",
            };
            let countdown = format_reset_countdown(resets_at, now_secs);
            if countdown == "Resets soon" {
                return format!("Paused. {provider} {window_name} limit reached. Resets soon.");
            }
            return format!(
                "Paused. {provider} {window_name} limit reached. Resets in {countdown}."
            );
        }
    }
    format!("Paused. {provider} rate limit reached.")
}

pub fn remaining_percent(used_percent: f32) -> f32 {
    if !used_percent.is_finite() {
        return 0.0;
    }
    (100.0 - used_percent).clamp(0.0, 100.0)
}

/// Linear expected remaining capacity percentage when both duration and reset time are known.
pub fn expected_remaining_percent(
    duration_secs: Option<u64>,
    resets_at: Option<i64>,
    now_secs: i64,
) -> Option<f32> {
    let dur = duration_secs.filter(|&d| d > 0)?;
    let reset = resets_at?;
    let time_left = (reset - now_secs).clamp(0, dur.min(i64::MAX as u64) as i64) as f32;
    Some((time_left / dur as f32 * 100.0).clamp(0.0, 100.0))
}

/// Red when empty (`<= 0.5%`), amber when behind linear pace by more than 5 percentage points.
pub fn limit_tone(left_pct: f32, expected_left_pct: Option<f32>) -> LimitTone {
    if left_pct <= EMPTY_PERCENT_THRESHOLD {
        LimitTone::Exhausted
    } else if expected_left_pct
        .is_some_and(|expected| left_pct + PACE_TOLERANCE_PERCENT < expected)
    {
        LimitTone::PaceWarning
    } else {
        LimitTone::Normal
    }
}

pub fn format_reset_countdown(resets_at: i64, now_secs: i64) -> String {
    let secs = resets_at - now_secs;
    if secs <= 60 {
        return "Resets soon".into();
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days > 0 {
        let rem_hours = hours % 24;
        if rem_hours > 0 {
            format!("{days}d {rem_hours}h")
        } else {
            format!("{days}d")
        }
    } else if hours > 0 {
        let rem_mins = mins % 60;
        if rem_mins > 0 {
            format!("{hours}h {rem_mins}m")
        } else {
            format!("{hours}h")
        }
    } else {
        format!("{mins}m")
    }
}

pub fn format_snapshot_age(fetched_at: i64, now_secs: i64) -> String {
    let secs = (now_secs - fetched_at).max(0);
    if secs < 60 {
        "Updated just now".into()
    } else if secs < 3600 {
        format!("Updated {}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("Updated {}h ago", secs / 3600)
    } else {
        format!("Updated {}d ago", secs / 86_400)
    }
}

/// Filter out windows whose reset timestamp has already passed.
pub fn active_windows(quota: &ProviderQuota, now_secs: i64) -> Vec<&UsageWindow> {
    quota
        .windows
        .iter()
        .filter(|w| w.resets_at.is_none_or(|reset| reset > now_secs))
        .collect()
}

pub fn load_claude_quota_snapshot(store: &LocusStore) -> Option<ProviderQuota> {
    let raw = store.get_pref(CLAUDE_QUOTA_PREF_KEY).ok()??;
    serde_json::from_str(&raw).ok()
}

pub fn save_claude_quota_snapshot(store: &LocusStore, quota: &ProviderQuota) {
    if let Ok(json) = serde_json::to_string(quota) {
        let _ = store.set_pref(CLAUDE_QUOTA_PREF_KEY, &json);
    }
}

/// Validate a custom local server URL and restrict it strictly to loopback hosts.
/// Rewrites `localhost` to `127.0.0.1` so HTTP clients never resolve LAN entries.
pub fn normalize_loopback_custom_url(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a loopback server URL.");
    }
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("http://") {
        ("http://", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("https://", r)
    } else {
        return Err("URL must start with http:// or https://.");
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    if authority.is_empty() {
        return Err("Enter a loopback server URL.");
    }
    if authority.contains('@') {
        return Err("Remove username or password from the URL.");
    }
    let (host, port_suffix) = if let Some(bracket_rest) = authority.strip_prefix('[') {
        let Some(close) = bracket_rest.find(']') else {
            return Err("Invalid IPv6 host in URL.");
        };
        (&bracket_rest[..close], &bracket_rest[close + 1..])
    } else if let Some(colon) = authority.rfind(':') {
        (&authority[..colon], &authority[colon..])
    } else {
        (authority, "")
    };
    let normalized_host = if host.eq_ignore_ascii_case("localhost") {
        "127.0.0.1"
    } else if host == "::1" {
        "[::1]"
    } else if host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()) {
        host
    } else {
        return Err("Use a loopback address (127.0.0.1, localhost, or ::1).");
    };
    if !port_suffix.is_empty() {
        let Some(port_str) = port_suffix.strip_prefix(':') else {
            return Err("Invalid port in URL.");
        };
        if port_str.is_empty() || port_str.parse::<u16>().is_err() {
            return Err("Invalid port in URL.");
        }
    }
    let clean_tail = tail.trim_end_matches('/');
    Ok(format!("{scheme}{normalized_host}{port_suffix}{clean_tail}"))
}

pub fn parse_context_tokens(raw: &str) -> Result<Option<u32>, &'static str> {
    let digits: String = raw
        .chars()
        .filter(|c| !matches!(c, ',' | ' ' | '_'))
        .collect();
    if digits.is_empty() {
        return Ok(None);
    }
    match digits.parse::<u32>() {
        Ok(n) if n > 0 => Ok(Some(n)),
        _ => Err("Enter a whole number above 0."),
    }
}

impl LocusApp {
    /// Refresh live subscription quotas (Codex, Antigravity), load the persisted Claude snapshot,
    /// and update OpenRouter key usage/credits. Never polls on a timer.
    pub fn refresh_quotas(&mut self, cx: &mut Context<Self>) {
        // Hydrate Claude from app_prefs when no in-memory snapshot exists yet.
        if !matches!(
            self.accounts.quotas.get(&ProviderKind::Claude),
            Some(QuotaState::Ready(_))
        ) && let Some(snapshot) = load_claude_quota_snapshot(&self.store)
        {
            self.accounts
                .quotas
                .insert(ProviderKind::Claude, QuotaState::Ready(snapshot));
        }

        let check_codex = self.accounts.is_connected(ProviderKind::Codex)
            && self.accounts.billing(ProviderKind::Codex) != ProviderBilling::Api;
        let check_antigravity = self.accounts.is_connected(ProviderKind::Antigravity)
            && self.accounts.billing(ProviderKind::Antigravity) != ProviderBilling::Api;
        let check_openrouter = self.accounts.is_connected(ProviderKind::OpenRouter);

        if check_codex
            && !matches!(
                self.accounts.quotas.get(&ProviderKind::Codex),
                Some(QuotaState::Ready(_))
            )
        {
            self.accounts
                .quotas
                .insert(ProviderKind::Codex, QuotaState::Loading);
        }
        if check_antigravity
            && !matches!(
                self.accounts.quotas.get(&ProviderKind::Antigravity),
                Some(QuotaState::Ready(_))
            )
        {
            self.accounts
                .quotas
                .insert(ProviderKind::Antigravity, QuotaState::Loading);
        }

        if !check_codex && !check_antigravity && !check_openrouter {
            cx.notify();
            return;
        }

        let work = async move {
            let codex = async {
                if check_codex {
                    Some(locus_ai::fetch_codex_quota().await)
                } else {
                    None
                }
            };
            let antigravity = async {
                if check_antigravity {
                    Some(locus_ai::fetch_antigravity_quota().await)
                } else {
                    None
                }
            };
            let openrouter = async {
                if !check_openrouter {
                    return None;
                }
                let key = tokio::task::spawn_blocking(OpenRouterKeyStore::load_api_key)
                    .await
                    .ok()?
                    .ok()??;
                locus_ai::verify_openrouter_key(&key).await.ok()
            };
            tokio::join!(codex, antigravity, openrouter)
        };

        cx.notify();
        self.run_async(work, cx, |this, (codex, antigravity, openrouter), cx| {
            if let Some(state) = codex {
                this.accounts.quotas.insert(ProviderKind::Codex, state);
            }
            if let Some(state) = antigravity {
                this.accounts
                    .quotas
                    .insert(ProviderKind::Antigravity, state);
            }
            if let Some(info) = openrouter {
                this.accounts.openrouter_info = Some(info);
            }
            cx.notify();
        });
    }

    /// Probe the configured local endpoint and mirror discovered models into `accounts.models.local`.
    pub fn refresh_local_server(&mut self, cx: &mut Context<Self>) {
        if self.settings.local_endpoint == LocalEndpointConfig::BuiltIn {
            self.refresh_builtin_models(cx);
            return;
        }
        let config = self.settings.local_endpoint.clone();
        self.accounts.local = LocalServerState::Checking;
        cx.notify();
        let expected = config.clone();
        self.run_async(
            async move { locus_ai::probe_local_server(&config).await },
            cx,
            move |this, state, cx| {
                // Ignore stale probe results if the user switched endpoints mid-flight.
                if this.settings.local_endpoint != expected {
                    return;
                }
                match &state {
                    LocalServerState::Ready { models } => {
                        this.accounts.models.local = models.clone();
                    }
                    LocalServerState::NotRunning
                    | LocalServerState::NoModels
                    | LocalServerState::Failed(_)
                    | LocalServerState::Unchecked
                    | LocalServerState::Checking => {
                        this.accounts.models.local.clear();
                    }
                }
                this.accounts.local = state;
                this.maybe_auto_adopt_provider(cx);
                cx.notify();
            },
        );
    }

    /// Receive a live quota frame from a running provider turn (used for Claude's `rate_limit_event`).
    pub fn on_quota(&mut self, quota: ProviderQuota, cx: &mut Context<Self>) {
        if quota.provider == ProviderKind::Claude {
            save_claude_quota_snapshot(&self.store, &quota);
        }
        self.accounts
            .quotas
            .insert(quota.provider, QuotaState::Ready(quota));
        cx.notify();
    }

    pub fn set_local_endpoint(
        &mut self,
        endpoint: LocalEndpointConfig,
        cx: &mut Context<Self>,
    ) {
        let kind_changed = std::mem::discriminant(&self.settings.local_endpoint)
            != std::mem::discriminant(&endpoint);
        let is_builtin = endpoint == LocalEndpointConfig::BuiltIn;
        self.update_settings(
            |s| {
                s.local_endpoint = endpoint;
                if kind_changed {
                    if s.primary_provider == "local" {
                        s.primary_model = None;
                    }
                    if s.secondary_provider.as_deref() == Some("local") {
                        s.secondary_model = None;
                    }
                }
            },
            cx,
        );
        self.builtin.viewing_external = !is_builtin;
        if kind_changed || !is_builtin {
            self.accounts.models.local.clear();
        }
        self.refresh_local_server(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_case_plan_formats_common_and_compound_names() {
        assert_eq!(title_case_plan("plus"), "Plus");
        assert_eq!(title_case_plan("pro"), "Pro");
        assert_eq!(title_case_plan("team"), "Team");
        assert_eq!(title_case_plan("enterprise"), "Enterprise");
        assert_eq!(title_case_plan("pro_plus"), "Pro Plus");
        assert_eq!(title_case_plan("ai-ultra-tier"), "Ai Ultra Tier");
        assert_eq!(title_case_plan("  TEAM  "), "Team");
        assert_eq!(title_case_plan(""), "");
    }

    #[test]
    fn is_rate_limit_error_matches_common_signals() {
        assert!(is_rate_limit_error(
            &AiError::Process("HTTP 429 Too Many Requests".into()),
            "Request failed"
        ));
        assert!(is_rate_limit_error(
            &AiError::Process("failed".into()),
            "Codex usage limit reached"
        ));
        assert!(is_rate_limit_error(
            &AiError::Process("rate_limit_error".into()),
            ""
        ));
        assert!(is_rate_limit_error(
            &AiError::Process("Quota exceeded for model".into()),
            ""
        ));
        assert!(is_rate_limit_error(
            &AiError::Process("Quota reached".into()),
            ""
        ));
        assert!(!is_rate_limit_error(
            &AiError::Process("network timeout".into()),
            "Connection timed out"
        ));
    }

    #[test]
    fn format_rate_limit_pause_uses_exhausted_window_and_fallback() {
        let now = 1_800_000_000;
        let codex_quota = QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Codex,
            plan: Some("plus".into()),
            windows: vec![
                UsageWindow {
                    kind: WindowKind::Session,
                    scope: None,
                    used_percent: 40.0,
                    duration_secs: Some(18_000),
                    resets_at: Some(now + 3_600),
                },
                UsageWindow {
                    kind: WindowKind::Weekly,
                    scope: None,
                    used_percent: 100.0,
                    duration_secs: Some(604_800),
                    resets_at: Some(now + (2 * 86_400) + (2 * 3_600) + 120),
                },
            ],
            fetched_at: now,
        });
        assert_eq!(
            format_rate_limit_pause(ProviderKind::Codex, Some(&codex_quota), now),
            "Paused. Codex weekly limit reached. Resets in 2d 2h."
        );

        let claude_soon = QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Claude,
            plan: None,
            windows: vec![UsageWindow {
                kind: WindowKind::Session,
                scope: None,
                used_percent: 98.0,
                duration_secs: Some(18_000),
                resets_at: Some(now + 30),
            }],
            fetched_at: now,
        });
        assert_eq!(
            format_rate_limit_pause(ProviderKind::Claude, Some(&claude_soon), now),
            "Paused. Claude session limit reached. Resets soon."
        );

        assert_eq!(
            format_rate_limit_pause(ProviderKind::Antigravity, None, now),
            "Paused. Antigravity rate limit reached."
        );

        // Expired window falls back cleanly.
        let expired = QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Codex,
            plan: None,
            windows: vec![UsageWindow {
                kind: WindowKind::Weekly,
                scope: None,
                used_percent: 100.0,
                duration_secs: Some(604_800),
                resets_at: Some(now - 60),
            }],
            fetched_at: now - 120,
        });
        assert_eq!(
            format_rate_limit_pause(ProviderKind::Codex, Some(&expired), now),
            "Paused. Codex rate limit reached."
        );
    }
}
