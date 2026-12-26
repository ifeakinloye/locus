//! Provider usage-limit and local-server refresh controller, pure formatting helpers, and the
//! sidebar's Limits popover.

use std::net::Ipv4Addr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div,
    percentage, px,
};
use gpui_kit_assets::IconName;
use locus_ai::{
    AiError, LocalServerState, OpenRouterCredit, OpenRouterKeyInfo, OpenRouterKeyStore,
    ProviderBilling, ProviderKind, ProviderQuota, QuotaState, UsageWindow, WindowKind,
};
#[cfg(any(debug_assertions, test))]
use locus_core::AppSettings;
use locus_core::{LocalEndpointConfig, LocusStore, UsageTotals};

use crate::ai_bridge::{Accounts, provider_id, provider_name};
use crate::app::LocusApp;
use crate::modals::SettingsPage;
use crate::provider_card::format_openrouter_credit;
use crate::session::start_of_today_ms;
use crate::theme::Palette;
use crate::ui::{icon, limit_bar, popover, provider_icon, tooltip, tooltip_always};

pub const CLAUDE_QUOTA_PREF_KEY: &str = "claude_quota_snapshot";
pub const PACE_TOLERANCE_PERCENT: f32 = 5.0;
pub const EMPTY_PERCENT_THRESHOLD: f32 = 0.5;
/// At or under this much left, a window behind its pace colors the sidebar's gauge.
const LOW_WINDOW_PERCENT: f32 = 25.0;
/// At or under this much left, a spending limit turns amber.
const LOW_BUDGET_PERCENT: f32 = 15.0;
/// How long the last quota answers are good for when the Limits popover opens.
const QUOTA_FRESH_FOR: Duration = Duration::from_secs(60);
/// From this age, limits that are normally live say how old they are.
const STALE_AFTER_SECS: i64 = 300;
const RESETS_SOON: &str = "Resets soon";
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
    raw.split(['_', '-', ' ', '\t'])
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
            if countdown == RESETS_SOON {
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
        return RESETS_SOON.into();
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
    format!("Updated {}", format_ago(fetched_at, now_secs))
}

pub fn format_checked_age(checked_at: i64, now_secs: i64) -> String {
    format!("Checked {}", format_ago(checked_at, now_secs))
}

fn format_ago(at: i64, now_secs: i64) -> String {
    let secs = (now_secs - at).max(0);
    if secs < 60 {
        "just now".into()
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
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

pub fn clear_claude_quota_snapshot(store: &LocusStore) {
    let _ = store.set_pref(CLAUDE_QUOTA_PREF_KEY, "");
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

impl LimitTone {
    /// The color of a limit's bar and of the sidebar's gauge.
    pub fn bar_color(self, t: Palette) -> Hsla {
        match self {
            Self::Exhausted => t.red,
            Self::PaceWarning => t.amber,
            Self::Normal => t.text_secondary,
        }
    }

    /// The color of the words that say how much is left.
    pub fn text_color(self, t: Palette) -> Hsla {
        match self {
            Self::Normal => t.text,
            _ => self.bar_color(t),
        }
    }
}

/// The providers whose plans have usage windows, in the order they are listed.
pub const SUBSCRIPTION_PROVIDERS: [ProviderKind; 3] = [
    ProviderKind::Codex,
    ProviderKind::Claude,
    ProviderKind::Antigravity,
];

/// A usage window's name in a list, e.g. "Weekly (Opus)".
pub fn window_label(win: &UsageWindow) -> String {
    match window_scope(win) {
        Some(scope) if win.kind == WindowKind::Other => scope.to_string(),
        Some(scope) => format!("{} ({scope})", window_kind_label(win.kind)),
        None => window_kind_label(win.kind).to_string(),
    }
}

/// A usage window's name within a sentence, e.g. "Opus weekly".
fn window_phrase(win: &UsageWindow) -> String {
    let kind = match win.kind {
        WindowKind::Session => "session",
        WindowKind::Weekly => "weekly",
        WindowKind::Monthly => "monthly",
        WindowKind::Other => return window_scope(win).unwrap_or("rate").to_string(),
    };
    match window_scope(win) {
        Some(scope) => format!("{scope} {kind}"),
        None => kind.to_string(),
    }
}

fn window_scope(win: &UsageWindow) -> Option<&str> {
    win.scope.as_deref().filter(|s| !s.trim().is_empty())
}

/// How much of a spending limit is left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    pub limit: f64,
    pub left: f64,
    pub left_pct: f32,
    pub tone: LimitTone,
}

impl Budget {
    fn new(limit: f64, left: f64) -> Option<Self> {
        if !limit.is_finite() || limit <= 0.0 || !left.is_finite() {
            return None;
        }
        let left = left.clamp(0.0, limit);
        let left_pct = (left / limit * 100.0) as f32;
        let tone = if left <= 0.0 {
            LimitTone::Exhausted
        } else if left_pct <= LOW_BUDGET_PERCENT {
            LimitTone::PaceWarning
        } else {
            LimitTone::Normal
        };
        Some(Self {
            limit,
            left,
            left_pct,
            tone,
        })
    }

    /// The spending limit set on an OpenRouter key, if it has one.
    pub fn of_openrouter_key(info: &OpenRouterKeyInfo) -> Option<Self> {
        let limit = info.limit?;
        let left = info
            .limit_remaining
            .unwrap_or_else(|| limit - info.usage.unwrap_or(0.0));
        Self::new(limit, left)
    }

    fn of_day(cap: Option<f64>, used: &UsageTotals) -> Option<Self> {
        let cap = cap?;
        Self::new(cap, cap - used.cost_usd)
    }
}

/// What the sidebar's gauge says: the state of the limit closest to stopping work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitStatus {
    pub tone: LimitTone,
    pub tip: String,
}

#[cfg(test)]
pub fn limit_status(accounts: &Accounts, now_secs: i64) -> LimitStatus {
    limit_status_with_daily_cap(accounts, None, &UsageTotals::default(), now_secs)
}

pub fn limit_status_with_daily_cap(
    accounts: &Accounts,
    daily_cap_usd: Option<f64>,
    used_today: &UsageTotals,
    now_secs: i64,
) -> LimitStatus {
    // (tone, percent left, tip) of each limit worth a color.
    let mut pressing: Vec<(LimitTone, f32, String)> = Vec::new();
    for kind in accounts.subscription_providers() {
        let Some(QuotaState::Ready(quota)) = accounts.quotas.get(&kind) else {
            continue;
        };
        for win in active_windows(quota, now_secs) {
            let left = remaining_percent(win.used_percent);
            let expected = expected_remaining_percent(win.duration_secs, win.resets_at, now_secs);
            let name = format!("{} {}", provider_name(kind), window_phrase(win));
            match limit_tone(left, expected) {
                LimitTone::Exhausted => {
                    pressing.push((LimitTone::Exhausted, left, format!("{name} limit reached")));
                }
                LimitTone::PaceWarning if left <= LOW_WINDOW_PERCENT => pressing.push((
                    LimitTone::PaceWarning,
                    left,
                    format!("{name} limit, {left:.0}% left"),
                )),
                LimitTone::PaceWarning | LimitTone::Normal => {}
            }
        }
    }
    if accounts.is_connected(ProviderKind::OpenRouter)
        && let Some(info) = &accounts.openrouter_info
    {
        let used_up = match info.credit {
            OpenRouterCredit::Exhausted => true,
            OpenRouterCredit::BalanceUsd(left) | OpenRouterCredit::KeyRemainingUsd(left) => {
                left <= 0.0
            }
            OpenRouterCredit::Unreported => false,
        };
        if used_up {
            pressing.push((
                LimitTone::Exhausted,
                0.0,
                "OpenRouter credits used up".into(),
            ));
        }
        if let Some(key) = Budget::of_openrouter_key(info).filter(|b| b.tone != LimitTone::Normal) {
            let tip = match key.tone {
                LimitTone::Exhausted => "OpenRouter key limit reached".into(),
                LimitTone::PaceWarning | LimitTone::Normal => {
                    format!("OpenRouter key limit, ${:.2} left", key.left)
                }
            };
            pressing.push((key.tone, key.left_pct, tip));
        }
    }
    if let Some(day) = Budget::of_day(daily_cap_usd, used_today) {
        match day.tone {
            LimitTone::Exhausted => pressing.push((
                LimitTone::Exhausted,
                day.left_pct,
                "Daily spending limit reached".into(),
            )),
            LimitTone::PaceWarning => pressing.push((
                LimitTone::PaceWarning,
                day.left_pct,
                format!("Daily spending limit, ${:.2} left", day.left),
            )),
            LimitTone::Normal => {}
        }
    }
    pressing
        .into_iter()
        .min_by(|a, b| {
            let exhausted_first = |tone| tone != LimitTone::Exhausted;
            exhausted_first(a.0)
                .cmp(&exhausted_first(b.0))
                .then(a.1.total_cmp(&b.1))
        })
        .map_or_else(
            || LimitStatus {
                tone: LimitTone::Normal,
                tip: "Limits".into(),
            },
            |(tone, _, tip)| LimitStatus { tone, tip },
        )
}

impl Accounts {
    /// Connected providers with a plan's usage windows, not billed per call.
    pub fn subscription_providers(&self) -> impl Iterator<Item = ProviderKind> + '_ {
        SUBSCRIPTION_PROVIDERS.into_iter().filter(|&kind| {
            self.is_connected(kind) && self.billing(kind) != ProviderBilling::Api
        })
    }

    /// Whether opening the Limits popover should ask again: the last answers are over a minute
    /// old, or a provider connected since then has none.
    pub fn quotas_due(&self) -> bool {
        if self.quotas_checking {
            return false;
        }
        let unanswered = self
            .subscription_providers()
            .filter(|&kind| kind != ProviderKind::Claude)
            .any(|kind| {
                matches!(
                    self.quotas.get(&kind),
                    None | Some(QuotaState::Unchecked | QuotaState::Loading)
                )
            });
        unanswered
            || self
                .quotas_checked_at
                .is_none_or(|at| at.elapsed() >= QUOTA_FRESH_FOR)
    }

    /// Keep a check's answer. One that failed never replaces limits that still apply, whose age
    /// shows that they are old.
    pub fn settle_quota(&mut self, kind: ProviderKind, next: QuotaState, now_secs: i64) {
        let keeps = matches!(next, QuotaState::Failed(_) | QuotaState::NotReported)
            && matches!(
                self.quotas.get(&kind),
                Some(QuotaState::Ready(q)) if !active_windows(q, now_secs).is_empty()
            );
        if !keeps {
            self.quotas.insert(kind, next);
        }
    }
}

impl LocusApp {
    /// Clear cached and persisted quota state for a signed-out provider and invalidate any
    /// in-flight quota checks so the old account's limits can never write back.
    pub fn clear_provider_quota_on_sign_out(&mut self, kind: ProviderKind) {
        self.accounts.quotas.remove(&kind);
        if kind == ProviderKind::Claude {
            clear_claude_quota_snapshot(&self.store);
        }
        self.accounts.quotas_gen += 1;
        self.accounts.quotas_checking = false;
        self.accounts.quotas_checked_at = None;
    }

    /// Show the last limits a Claude run reported, without starting its program.
    pub fn hydrate_claude_quota(&mut self) {
        if !matches!(
            self.accounts.quotas.get(&ProviderKind::Claude),
            Some(QuotaState::Ready(_))
        ) && let Some(snapshot) = load_claude_quota_snapshot(&self.store)
        {
            self.accounts
                .quotas
                .insert(ProviderKind::Claude, QuotaState::Ready(snapshot));
        }
    }

    /// Read today's spending for the Limits popover, which must not query while it draws.
    pub fn refresh_limits_usage(&mut self) {
        if simulated_limits_active() {
            return;
        }
        self.limits_used_today = self
            .store
            .summarize_usage(Some(start_of_today_ms()))
            .unwrap_or_default()
            .totals;
    }

    /// Refresh live subscription quotas (Codex, Antigravity), load the persisted Claude snapshot,
    /// and update OpenRouter key usage/credits. Never polls on a timer. A newer check supersedes
    /// one still running.
    pub fn refresh_quotas(&mut self, cx: &mut Context<Self>) {
        if simulated_limits_active() {
            return;
        }
        self.hydrate_claude_quota();
        self.accounts.quotas_gen += 1;
        let generation = self.accounts.quotas_gen;

        let checks = |kind| self.accounts.subscription_providers().any(|k| k == kind);
        let check_codex = checks(ProviderKind::Codex);
        let check_antigravity = checks(ProviderKind::Antigravity);
        let check_openrouter = self.accounts.is_connected(ProviderKind::OpenRouter);

        // With nothing to ask, the time is not noted, so that connecting a provider asks at once.
        self.accounts.quotas_checking = check_codex || check_antigravity || check_openrouter;
        if !self.accounts.quotas_checking {
            cx.notify();
            return;
        }
        self.accounts.quotas_checked_at = Some(Instant::now());
        for (kind, checked) in [
            (ProviderKind::Codex, check_codex),
            (ProviderKind::Antigravity, check_antigravity),
        ] {
            if checked && !matches!(self.accounts.quotas.get(&kind), Some(QuotaState::Ready(_))) {
                self.accounts.quotas.insert(kind, QuotaState::Loading);
            }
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
        self.run_async(work, cx, move |this, (codex, antigravity, openrouter), cx| {
            if this.accounts.quotas_gen != generation {
                return;
            }
            let now_secs = now_epoch_secs();
            for (kind, state) in [
                (ProviderKind::Codex, codex),
                (ProviderKind::Antigravity, antigravity),
            ] {
                if let Some(state) = state {
                    this.accounts.settle_quota(kind, state, now_secs);
                }
            }
            if let Some(info) = openrouter {
                this.accounts.openrouter_info = Some(info);
            }
            this.accounts.quotas_checking = false;
            cx.notify();
        });
    }

    /// Probe the configured local endpoint and mirror discovered models into `accounts.models.local`.
    pub fn refresh_local_server(&mut self, cx: &mut Context<Self>) {
        if simulated_limits_active() {
            return;
        }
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

    // --- Limits popover ---------------------------------------------------------------------

    pub fn render_limits_popover(
        &self,
        t: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let accounts = &self.accounts;
        let now_secs = now_epoch_secs();
        let connected = accounts.connected_providers();
        let refreshing = accounts.quotas_checking;

        let mut groups: Vec<Div> = accounts
            .subscription_providers()
            .map(|kind| subscription_group(kind, accounts, now_secs, t))
            .collect();
        if accounts.is_connected(ProviderKind::OpenRouter) {
            groups.push(openrouter_group(
                accounts.openrouter_info.as_ref(),
                refreshing,
                t,
            ));
        }
        let has_remote_quotas = accounts.subscription_providers().next().is_some()
            || accounts.is_connected(ProviderKind::OpenRouter);
        let daily_budget =
            Budget::of_day(self.settings.daily_cost_limit_usd, &self.limits_used_today);
        if groups.is_empty() && daily_budget.is_none() {
            let why = if connected.is_empty() && accounts.checking {
                "Checking accounts\u{2026}"
            } else if connected.is_empty() {
                "Connect a provider to see its limits."
            } else if connected == [ProviderKind::Local] {
                "No quota or spending limits for local models."
            } else {
                "No daily spending limit set."
            };
            groups.push(quiet_line(why, t));
        }

        let refresh_icon = icon(IconName::RefreshCw, 13., t.text_secondary);
        let refresh = has_remote_quotas.then(|| {
            div()
                .id("limits-refresh")
                .size(px(24.))
                .mr(px(-5.))
                .flex_shrink_0()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .map(|el| {
                    if refreshing {
                        el.opacity(0.45).child(refresh_icon.with_animation(
                            "limits-refresh-spin",
                            Animation::new(Duration::from_millis(1000)).repeat(),
                            |icon, delta| icon.rotate(percentage(delta)),
                        ))
                    } else {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(t.hover_fill))
                            .tooltip(tooltip("Refresh limits"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_limits_usage();
                                this.refresh_quotas(cx);
                            }))
                            .child(refresh_icon)
                    }
                })
        });

        // Keep the whole popover inside the window. 93px covers header, padding, hairline and
        // footer row; reserve another 53px when the pinned daily spending cap sits below the body.
        let view_h = f32::from(window.viewport_size().height);
        let chrome_h = if daily_budget.is_some() { 146.0 } else { 93.0 };
        let body_h = ((view_h - 96.0).clamp(180.0, 600.0) - chrome_h).max(72.0);
        let footer_label = if connected.is_empty() && !accounts.checking {
            "Connect a provider"
        } else {
            "Manage providers"
        };
        let has_groups = !groups.is_empty();

        popover(t)
            .w(px(300.))
            .px(px(12.))
            .pt(px(10.))
            .pb(px(4.))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_limits_popover(cx);
            }))
            .child(
                div()
                    .h(px(24.))
                    .mb(px(10.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child("Limits"),
                    )
                    .children(refresh),
            )
            .when(has_groups, |el| {
                el.child(
                    div()
                        .id("limits-body")
                        .max_h(px(body_h))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .children(groups.into_iter().map(|group| group.flex_shrink_0())),
                )
            })
            .when_some(daily_budget, |el, day| {
                el.when(has_groups, |el| {
                    el.child(
                        div()
                            .h(px(1.))
                            .flex_shrink_0()
                            .mt(px(12.))
                            .mb(px(10.))
                            .bg(t.island_ring),
                    )
                })
                .child(budget_row("Daily spending limit", day, t))
            })
            .child(
                div()
                    .h(px(1.))
                    .flex_shrink_0()
                    .mt(px(10.))
                    .mb(px(4.))
                    .bg(t.island_ring),
            )
            .child(
                div()
                    .id("limits-providers")
                    .h(px(30.))
                    .mx(px(-8.))
                    .px(px(8.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .text_size(crate::ui::ui_px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_secondary)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings_page(SettingsPage::Providers, window, cx);
                    }))
                    .child(footer_label)
                    .child(icon(IconName::ChevronRight, 12., t.text_muted)),
            )
    }
}

fn group_header(provider: &str, name: &'static str, t: Palette) -> Div {
    div()
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(provider_icon(provider, 14., t.text).flex_shrink_0())
        .child(
            div()
                .flex_shrink_0()
                .text_size(crate::ui::ui_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child(name),
        )
}

/// The right end of a group's header.
fn group_note(note: String, color: Hsla) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_right()
        .text_size(crate::ui::ui_px(11.5))
        .text_color(color)
        .child(note)
}

fn quiet_line(text: &'static str, t: Palette) -> Div {
    div()
        .text_size(crate::ui::ui_px(12.))
        .line_height(crate::ui::ui_px(16.))
        .text_color(t.text_muted)
        .child(text)
}

/// A limit: its name, a muted detail and what is left, over a bar.
fn limit_row(label: String, detail: Option<String>, left: (String, Hsla), bar: Div, t: Palette) -> Div {
    div()
        .h(px(32.))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(4.))
        .child(
            div()
                .h(px(16.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(crate::ui::ui_px(12.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text_secondary)
                        .child(label),
                )
                .when_some(detail, |el, detail| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_muted)
                            .child(detail),
                    )
                })
                .child(div().flex_1())
                .child(div().flex_shrink_0().text_color(left.1).child(left.0)),
        )
        .child(div().h(px(12.)).flex().items_center().child(bar))
}

fn budget_row(label: &str, budget: Budget, t: Palette) -> Div {
    limit_row(
        label.into(),
        Some(format!("of ${:.2}", budget.limit)),
        (
            format!("${:.2} left", budget.left),
            budget.tone.text_color(t),
        ),
        limit_bar(budget.left_pct, None, budget.tone.bar_color(t), t),
        t,
    )
}

fn window_row(id: (&'static str, usize), win: &UsageWindow, now_secs: i64, t: Palette) -> AnyElement {
    let left = remaining_percent(win.used_percent);
    let expected = expected_remaining_percent(win.duration_secs, win.resets_at, now_secs);
    let tone = limit_tone(left, expected);
    let resets = win.resets_at.map(|at| {
        let countdown = format_reset_countdown(at, now_secs);
        if countdown == RESETS_SOON {
            countdown
        } else {
            format!("Resets in {countdown}")
        }
    });
    limit_row(
        window_label(win),
        resets,
        (format!("{left:.0}% left"), tone.text_color(t)),
        limit_bar(left, expected, tone.bar_color(t), t),
        t,
    )
    .id(id)
    .tooltip(tooltip_always(window_tip(left, expected)))
    .into_any_element()
}

/// The exact figures behind a window's bar and pace tick.
pub fn window_tip(left_pct: f32, expected_left_pct: Option<f32>) -> String {
    match expected_left_pct {
        Some(exp) => format!("{left_pct:.0}% left (expected {exp:.0}% at this point)"),
        None => format!("{left_pct:.0}% left"),
    }
}

fn subscription_group(kind: ProviderKind, accounts: &Accounts, now_secs: i64, t: Palette) -> Div {
    let is_claude = kind == ProviderKind::Claude;
    let state = accounts.quotas.get(&kind).unwrap_or(&QuotaState::Unchecked);
    let (plan, windows, fetched_at) = match state {
        QuotaState::Ready(q) => (q.plan.as_deref(), active_windows(q, now_secs), q.fetched_at),
        _ => (None, Vec::new(), now_secs),
    };
    // Claude is only heard from when it runs, so its age always matters.
    let age = (!windows.is_empty() && (is_claude || now_secs - fetched_at >= STALE_AFTER_SECS))
        .then(|| format_snapshot_age(fetched_at, now_secs));
    let header = group_header(provider_id(kind), provider_name(kind), t)
        .when_some(plan.filter(|p| !p.trim().is_empty()), |el, plan| {
            el.child(
                div()
                    .min_w_0()
                    .ml(px(-3.))
                    .truncate()
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text_muted)
                    .child(title_case_plan(plan)),
            )
        })
        .when_some(age, |el, age| {
            el.child(group_note(age, t.text_muted).flex_shrink_0())
        });

    let rows: Vec<AnyElement> = if !windows.is_empty() {
        windows
            .into_iter()
            .enumerate()
            .map(|(i, win)| window_row((provider_id(kind), i), win, now_secs, t))
            .collect()
    } else {
        let row = match state {
            QuotaState::Failed(msg) => div()
                .id(("limits-failed", kind as usize))
                .text_size(crate::ui::ui_px(12.))
                .line_height(crate::ui::ui_px(16.))
                .text_color(t.amber)
                .line_clamp(2)
                .text_ellipsis()
                .tooltip(tooltip_always(msg.clone()))
                .child(msg.clone())
                .into_any_element(),
            QuotaState::Unchecked | QuotaState::Loading if !is_claude => div()
                .h(px(32.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(4.))
                .child(quiet_line("Checking limits\u{2026}", t))
                .child(limit_bar(0.0, None, t.text_secondary, t).opacity(0.45))
                .into_any_element(),
            _ if is_claude => quiet_line("Updates after next Claude run.", t).into_any_element(),
            _ => quiet_line("No limits reported.", t).into_any_element(),
        };
        vec![row]
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(header)
        .children(rows)
}

fn openrouter_group(info: Option<&OpenRouterKeyInfo>, checking: bool, t: Palette) -> Div {
    let key = info.and_then(Budget::of_openrouter_key);
    let credit = info
        .map(|info| info.credit)
        // The key's own bar already says what is left of it.
        .filter(|credit| key.is_none() || !matches!(credit, OpenRouterCredit::KeyRemainingUsd(_)))
        .and_then(format_openrouter_credit);
    let spend: Vec<Div> = info
        .map(|info| {
            [
                ("Today", info.usage_daily),
                ("Week", info.usage_weekly),
                ("Month", info.usage_monthly),
            ]
        })
        .into_iter()
        .flatten()
        .filter_map(|(label, usd)| Some((label, usd.filter(|v| v.is_finite())?)))
        .map(|(label, usd)| {
            div()
                .flex()
                .gap(px(6.))
                .child(div().text_color(t.text_muted).child(label))
                .child(
                    div()
                        .text_color(t.text_secondary)
                        .child(format!("${usd:.2}")),
                )
        })
        .collect();
    let empty_note = (credit.is_none() && key.is_none() && spend.is_empty()).then(|| {
        if checking {
            quiet_line("Checking limits\u{2026}", t)
        } else {
            quiet_line("No limits reported.", t)
        }
    });
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            group_header("openrouter", "OpenRouter", t).when_some(credit, |el, (line, used_up)| {
                el.child(group_note(line, if used_up { t.red } else { t.text_muted }))
            }),
        )
        .when_some(key, |el, key| el.child(budget_row("Key limit", key, t)))
        .when(!spend.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(14.))
                    .gap_y(px(4.))
                    .text_size(crate::ui::ui_px(12.))
                    .children(spend),
            )
        })
        .children(empty_note)
}

/// Whether `LOCUS_SIMULATE_LIMITS` stands in for the real accounts, which must not be asked then.
#[cfg(debug_assertions)]
pub fn simulated_limits_active() -> bool {
    std::env::var_os("LOCUS_SIMULATE_LIMITS").is_some()
}

#[cfg(not(debug_assertions))]
pub fn simulated_limits_active() -> bool {
    false
}

/// Fill in made-up accounts for the state named by `LOCUS_SIMULATE_LIMITS`.
#[cfg(debug_assertions)]
pub fn apply_simulated_limits(
    accounts: &mut Accounts,
    settings: &mut AppSettings,
    used_today: &mut UsageTotals,
) -> bool {
    std::env::var("LOCUS_SIMULATE_LIMITS")
        .is_ok_and(|name| simulate_limits(&name, accounts, settings, used_today))
}

/// `false`, with nothing changed, for a name it doesn't know.
#[cfg(any(debug_assertions, test))]
fn simulate_limits(
    name: &str,
    accounts: &mut Accounts,
    settings: &mut AppSettings,
    used_today: &mut UsageTotals,
) -> bool {
    use crate::ai_bridge::ApiKeyAccount;
    use locus_ai::{AntigravityAuthStatus, ClaudeAuthStatus, CodexAccountStatus, LocalServerState};

    const HOUR: i64 = 3_600;
    const DAY: i64 = 24 * HOUR;
    let now = now_epoch_secs();
    let window = |kind, used_percent, resets_in: i64| {
        let duration = match kind {
            WindowKind::Session => 5 * HOUR,
            WindowKind::Weekly => 7 * DAY,
            WindowKind::Monthly | WindowKind::Other => 30 * DAY,
        };
        UsageWindow {
            kind,
            scope: None,
            used_percent,
            duration_secs: Some(duration as u64),
            resets_at: Some(now + resets_in),
        }
    };
    let ready = |provider, plan: &str, age: i64, windows| {
        (
            provider,
            QuotaState::Ready(ProviderQuota {
                provider,
                plan: Some(plan.into()),
                windows,
                fetched_at: now - age,
            }),
        )
    };
    let session = |used, resets_in| window(WindowKind::Session, used, resets_in);
    let weekly = |used, resets_in| window(WindowKind::Weekly, used, resets_in);
    let codex = |windows| ready(ProviderKind::Codex, "plus", 20, windows);
    let claude = |windows| ready(ProviderKind::Claude, "max", 14 * 60, windows);
    let antigravity = |windows| ready(ProviderKind::Antigravity, "pro", 9 * 60, windows);
    let key_info = |remaining: f64| OpenRouterKeyInfo {
        label: Some("Example key".into()),
        usage: Some(20.0 - remaining),
        limit_remaining: Some(remaining),
        limit: Some(20.0),
        usage_daily: Some(0.84),
        usage_weekly: Some(4.10),
        usage_monthly: Some(20.0 - remaining),
        is_free_tier: false,
        credit: OpenRouterCredit::KeyRemainingUsd(remaining),
    };

    let mut quotas: Vec<(ProviderKind, QuotaState)> = Vec::new();
    let mut openrouter = None;
    let mut api = false;
    let mut local = false;
    let mut cap = None;
    match name.trim().to_ascii_lowercase().as_str() {
        "populated" => {
            quotas = vec![
                codex(vec![
                    session(28.0, 3 * HOUR + 600),
                    weekly(41.0, 4 * DAY + 2 * HOUR),
                ]),
                claude(vec![
                    session(12.0, 4 * HOUR + 300),
                    weekly(35.0, 5 * DAY),
                    UsageWindow {
                        scope: Some("Opus".into()),
                        ..weekly(55.0, 5 * DAY)
                    },
                ]),
                antigravity(vec![session(6.0, 4 * HOUR + 1_800)]),
            ];
            openrouter = Some(OpenRouterKeyInfo {
                credit: OpenRouterCredit::BalanceUsd(31.40),
                ..key_info(12.50)
            });
            cap = Some(5.0);
        }
        "warning" => {
            quotas = vec![
                codex(vec![
                    session(35.0, 3 * HOUR + 600),
                    weekly(82.0, 3 * DAY + 4 * HOUR),
                ]),
                claude(vec![session(58.0, 3 * HOUR), weekly(30.0, 4 * DAY)]),
            ];
            openrouter = Some(key_info(2.40));
            cap = Some(2.0);
        }
        "exhausted" => {
            quotas = vec![
                codex(vec![
                    session(20.0, 3 * HOUR + 600),
                    weekly(100.0, 2 * DAY + 5 * HOUR),
                ]),
                claude(vec![session(100.0, 45), weekly(64.0, 3 * DAY)]),
            ];
            openrouter = Some(OpenRouterKeyInfo {
                credit: OpenRouterCredit::Exhausted,
                ..key_info(0.0)
            });
            cap = Some(1.0);
        }
        "loading" => {
            quotas = vec![
                (ProviderKind::Codex, QuotaState::Loading),
                (ProviderKind::Claude, QuotaState::Unchecked),
                (ProviderKind::Antigravity, QuotaState::Loading),
            ];
        }
        "failed" => {
            quotas = vec![
                (
                    ProviderKind::Codex,
                    QuotaState::Failed("Codex took too long to answer. Try again.".into()),
                ),
                (
                    ProviderKind::Antigravity,
                    QuotaState::Failed(
                        "Antigravity could not read this account's limits because its saved \
                         sign-in has expired. Sign in again to see them, then refresh."
                            .into(),
                    ),
                ),
            ];
        }
        "unreported" => {
            quotas = vec![
                (ProviderKind::Codex, QuotaState::NotReported),
                (ProviderKind::Claude, QuotaState::NotReported),
                (ProviderKind::Antigravity, QuotaState::NotReported),
            ];
        }
        "openrouter" => openrouter = Some(key_info(12.50)),
        "api" => api = true,
        "local" => local = true,
        "none" => {}
        _ => return false,
    }

    let signed_in = |kind| quotas.iter().any(|(k, _)| *k == kind);
    *accounts = Accounts {
        claude: Some(ClaudeAuthStatus {
            installed: true,
            logged_in: signed_in(ProviderKind::Claude),
            auth_method: Some("claude.ai".into()),
            plan_tier: Some("max".into()),
            detail: None,
        }),
        codex: Some(CodexAccountStatus {
            installed: true,
            logged_in: signed_in(ProviderKind::Codex),
            account_type: Some("chatgpt".into()),
            plan_type: Some("plus".into()),
            detail: None,
        }),
        antigravity: Some(AntigravityAuthStatus {
            installed: true,
            logged_in: signed_in(ProviderKind::Antigravity),
            binary_path: None,
            email: None,
            plan_tier: Some("pro".into()),
        }),
        local: if local {
            LocalServerState::Ready { models: Vec::new() }
        } else {
            LocalServerState::NotRunning
        },
        openrouter_key: Some(openrouter.is_some()),
        openrouter_info: openrouter,
        quotas_checking: quotas
            .iter()
            .any(|(_, state)| *state == QuotaState::Loading),
        quotas_checked_at: Some(Instant::now()),
        quotas: quotas.into_iter().collect(),
        ..Accounts::default()
    };
    if api {
        let account = ApiKeyAccount {
            saved: Some(true),
            ..ApiKeyAccount::default()
        };
        accounts.api_keys.insert(ProviderKind::AnthropicApi, account);
    }
    settings.daily_cost_limit_usd = cap;
    *used_today = UsageTotals {
        call_count: 12,
        cost_usd: 1.85,
        ..UsageTotals::default()
    };
    true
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
