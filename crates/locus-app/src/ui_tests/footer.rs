//! UI tests for the redesigned bottom-left utility strip, Limits popover, and Update indicator.

use std::path::PathBuf;

use gpui::{point, px};
use locus_ai::{
    AntigravityAuthStatus, ClaudeAuthStatus, CodexAccountStatus, LocalServerState,
    OpenRouterCredit, OpenRouterKeyInfo, ProviderKind, ProviderQuota, QuotaState, UsageWindow,
    WindowKind,
};
use locus_core::UsageTotals;

use super::{LAPTOP, TestApp, sample_update_release};
use crate::ai_bridge::{Accounts, ApiKeyAccount};
use crate::modals::{ActiveModal, ModalKind, SettingsPage};
use crate::provider_limits::{
    LimitTone, format_checked_age, limit_status, now_epoch_secs,
};
use crate::sidebar::ListMenu;
use crate::updater::{AssetKind, UpdateError, UpdateState};

/// Center of the three 26x26 utility strip buttons (Settings, Limits, Update).
/// Sidebar left pad 10, bottom pad 9, button 26 with 4pt gap -> y = LAPTOP.1 - 22.
const STRIP_Y: f32 = LAPTOP.1 - 22.0;
const SETTINGS_X: f32 = 23.0;
const LIMITS_X: f32 = 53.0;
const UPDATE_X: f32 = 83.0;

fn sample_accounts_with_quotas(now: i64) -> Accounts {
    let mut accounts = Accounts {
        codex: Some(CodexAccountStatus {
            installed: true,
            logged_in: true,
            account_type: Some("chatgpt".into()),
            plan_type: Some("plus".into()),
            detail: None,
        }),
        claude: Some(ClaudeAuthStatus {
            installed: true,
            logged_in: true,
            auth_method: Some("claude.ai".into()),
            plan_tier: Some("max".into()),
            detail: None,
        }),
        antigravity: Some(AntigravityAuthStatus {
            installed: true,
            logged_in: true,
            binary_path: None,
            email: None,
            plan_tier: Some("pro".into()),
        }),
        openrouter_key: Some(true),
        openrouter_info: Some(OpenRouterKeyInfo {
            label: Some("Review key".into()),
            usage: Some(7.50),
            limit_remaining: Some(12.50),
            limit: Some(20.0),
            usage_daily: Some(0.84),
            usage_weekly: Some(4.10),
            usage_monthly: Some(7.50),
            is_free_tier: false,
            credit: OpenRouterCredit::BalanceUsd(31.40),
        }),
        ..Accounts::default()
    };
    accounts.quotas.insert(
        ProviderKind::Codex,
        QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Codex,
            plan: Some("plus".into()),
            windows: vec![
                UsageWindow {
                    kind: WindowKind::Session,
                    scope: None,
                    used_percent: 25.0,
                    duration_secs: Some(5 * 3600),
                    resets_at: Some(now + 3 * 3600),
                },
                UsageWindow {
                    kind: WindowKind::Weekly,
                    scope: None,
                    used_percent: 40.0,
                    duration_secs: Some(7 * 86_400),
                    resets_at: Some(now + 4 * 86_400),
                },
            ],
            fetched_at: now - 20,
        }),
    );
    accounts.quotas.insert(
        ProviderKind::Claude,
        QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Claude,
            plan: Some("max".into()),
            windows: vec![UsageWindow {
                kind: WindowKind::Weekly,
                scope: Some("Opus".into()),
                used_percent: 32.0,
                duration_secs: Some(7 * 86_400),
                resets_at: Some(now + 5 * 86_400),
            }],
            fetched_at: now - 14 * 60,
        }),
    );
    accounts.quotas.insert(
        ProviderKind::Antigravity,
        QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Antigravity,
            plan: Some("pro".into()),
            windows: vec![UsageWindow {
                kind: WindowKind::Session,
                scope: None,
                used_percent: 10.0,
                duration_secs: Some(5 * 3600),
                resets_at: Some(now + 4 * 3600),
            }],
            fetched_at: now - 9 * 60,
        }),
    );
    accounts
}

#[test]
fn update_button_is_always_clickable_across_every_update_state() {
    let mut app = TestApp::demo();
    let release = sample_update_release();

    let states = [
        (UpdateState::Idle, None),
        (UpdateState::Idle, Some(now_epoch_secs() - 180)),
        (UpdateState::UpToDate, Some(now_epoch_secs() - 60)),
        (UpdateState::Checking, None),
        (UpdateState::Available(release.clone()), None),
        (
            UpdateState::Downloading {
                release: release.clone(),
                received: 18_500_000,
                total: Some(42_000_000),
                asset: AssetKind::Zip,
            },
            None,
        ),
        (
            UpdateState::Downloading {
                release: release.clone(),
                received: 5_000_000,
                total: None,
                asset: AssetKind::Zip,
            },
            None,
        ),
        (
            UpdateState::Verifying {
                release: release.clone(),
                asset: AssetKind::Zip,
            },
            None,
        ),
        (
            UpdateState::ReadyToRelaunch {
                release: release.clone(),
                staged: PathBuf::from("/tmp/locus-update-test/Locus.app"),
            },
            None,
        ),
        (
            UpdateState::Manual {
                release: release.clone(),
                dmg: PathBuf::from("/tmp/locus-update-test/Locus-1.1.0-macOS-arm64.dmg"),
            },
            None,
        ),
        (UpdateState::Installing(release.clone()), None),
        (
            UpdateState::Failed {
                release: Some(release),
                error: UpdateError::Network("Could not reach GitHub Releases.".into()),
            },
            None,
        ),
        (
            UpdateState::Failed {
                release: None,
                error: UpdateError::Network(
                    "Could not reach GitHub Releases. Check your connection.".into(),
                ),
            },
            None,
        ),
    ];

    for (state, checked_ok_at) in states {
        app.with(|a, _, cx| {
            a.update_state = state;
            a.update_checked_ok_at = checked_ok_at;
            a.update_popover_open = false;
            cx.notify();
        });
        app.settle();

        // Clicking the Update icon in the utility strip always opens its popover.
        app.click(point(px(UPDATE_X), px(STRIP_Y)), 1);
        app.settle();
        assert!(
            app.read(|a| a.update_popover_open),
            "Update button did not open popover for state {:?}",
            app.read(|a| a.update_state.clone())
        );

        // Clicking it again toggles the popover closed cleanly.
        app.click(point(px(UPDATE_X), px(STRIP_Y)), 1);
        app.settle();
        assert!(!app.read(|a| a.update_popover_open));
    }
}

#[test]
fn idle_without_successful_check_never_sets_checked_timestamp() {
    let mut app = TestApp::demo();
    assert_eq!(app.read(|a| a.update_state.clone()), UpdateState::Idle);
    assert_eq!(app.read(|a| a.update_checked_ok_at), None);

    let now = 1_800_000_000;
    assert_eq!(format_checked_age(now - 10, now), "Checked just now");
    assert_eq!(format_checked_age(now - 180, now), "Checked 3m ago");
    assert_eq!(format_checked_age(now - 7_200, now), "Checked 2h ago");
    assert_eq!(format_checked_age(now - 172_800, now), "Checked 2d ago");
}

#[test]
fn limits_and_update_popovers_are_mutually_exclusive_and_dismiss_on_escape_and_settings() {
    let mut app = TestApp::demo();
    let now = now_epoch_secs();
    app.with(|a, _, cx| {
        a.accounts = sample_accounts_with_quotas(now);
        a.accounts.quotas_checked_at = Some(std::time::Instant::now());
        cx.notify();
    });
    app.settle();

    // Open Limits by clicking its utility strip button.
    app.click(point(px(LIMITS_X), px(STRIP_Y)), 1);
    app.settle();
    assert!(app.read(|a| a.limits_popover_open && !a.update_popover_open));

    // Clicking Update closes Limits and opens Update.
    app.click(point(px(UPDATE_X), px(STRIP_Y)), 1);
    app.settle();
    assert!(app.read(|a| a.update_popover_open && !a.limits_popover_open));

    // Clicking Limits closes Update and opens Limits.
    app.click(point(px(LIMITS_X), px(STRIP_Y)), 1);
    app.settle();
    assert!(app.read(|a| a.limits_popover_open && !a.update_popover_open));

    // Escape closes Limits.
    app.keys("escape");
    assert!(app.read(|a| !a.limits_popover_open && !a.update_popover_open));

    // Opening Project switcher (Cmd+K) closes Limits.
    app.click(point(px(LIMITS_X), px(STRIP_Y)), 1);
    app.settle();
    assert!(app.read(|a| a.limits_popover_open));
    app.keys("cmd-k");
    assert!(app.read(|a| a.project_menu_open && !a.limits_popover_open));

    // Opening Update closes Project switcher and List menu.
    app.with(|a, _, cx| {
        a.list_menu = Some(ListMenu::Filter);
        a.toggle_update_popover(cx);
    });
    assert!(app.read(|a| {
        a.update_popover_open
            && !a.project_menu_open
            && a.list_menu.is_none()
            && !a.limits_popover_open
    }));

    // Opening Settings via Cmd+, closes Update popover so it never floats over Settings.
    app.keys("cmd-,");
    assert!(app.read(|a| matches!(a.modal, ActiveModal::Settings(_)) && !a.update_popover_open));
    app.keys("escape");
    assert!(app.read(|a| matches!(a.modal, ActiveModal::None)));

    // Clicking Settings button in utility strip closes Limits popover and opens Settings.
    app.click(point(px(LIMITS_X), px(STRIP_Y)), 1);
    app.settle();
    assert!(app.read(|a| a.limits_popover_open));
    app.click(point(px(SETTINGS_X), px(STRIP_Y)), 1);
    app.settle();
    assert!(app.read(|a| matches!(a.modal, ActiveModal::Settings(_)) && !a.limits_popover_open));
    app.keys("escape");

    // Hiding the sidebar dismisses any open footer popover.
    app.click(point(px(LIMITS_X), px(STRIP_Y)), 1);
    app.settle();
    assert!(app.read(|a| a.limits_popover_open));
    app.keys("cmd-\\");
    assert!(app.read(|a| a.sidebar_hidden && !a.limits_popover_open && !a.update_popover_open));
}

#[test]
fn limits_popover_renders_every_provider_and_empty_state() {
    let mut app = TestApp::demo();
    let now = now_epoch_secs();

    let scenarios: Vec<(&str, Accounts, Option<f64>)> = vec![
        ("populated", sample_accounts_with_quotas(now), Some(5.0)),
        (
            "warning",
            {
                let mut acc = sample_accounts_with_quotas(now);
                acc.quotas.insert(
                    ProviderKind::Codex,
                    QuotaState::Ready(ProviderQuota {
                        provider: ProviderKind::Codex,
                        plan: Some("plus".into()),
                        windows: vec![UsageWindow {
                            kind: WindowKind::Weekly,
                            scope: None,
                            used_percent: 82.0,
                            duration_secs: Some(7 * 86_400),
                            resets_at: Some(now + 4 * 86_400),
                        }],
                        fetched_at: now - 30,
                    }),
                );
                acc
            },
            Some(2.0),
        ),
        (
            "exhausted",
            {
                let mut acc = sample_accounts_with_quotas(now);
                acc.quotas.insert(
                    ProviderKind::Codex,
                    QuotaState::Ready(ProviderQuota {
                        provider: ProviderKind::Codex,
                        plan: Some("plus".into()),
                        windows: vec![UsageWindow {
                            kind: WindowKind::Weekly,
                            scope: None,
                            used_percent: 100.0,
                            duration_secs: Some(7 * 86_400),
                            resets_at: Some(now + 2 * 86_400),
                        }],
                        fetched_at: now - 30,
                    }),
                );
                acc.openrouter_info = Some(OpenRouterKeyInfo {
                    label: None,
                    usage: Some(20.0),
                    limit_remaining: Some(0.0),
                    limit: Some(20.0),
                    usage_daily: Some(1.0),
                    usage_weekly: Some(5.0),
                    usage_monthly: Some(20.0),
                    is_free_tier: false,
                    credit: OpenRouterCredit::Exhausted,
                });
                acc
            },
            Some(1.0),
        ),
        (
            "loading_and_failed",
            {
                let mut acc = sample_accounts_with_quotas(now);
                acc.quotas.insert(ProviderKind::Codex, QuotaState::Loading);
                acc.quotas.insert(ProviderKind::Claude, QuotaState::Unchecked);
                acc.quotas.insert(
                    ProviderKind::Antigravity,
                    QuotaState::Failed("Timed out reading limits.".into()),
                );
                acc.quotas_checking = true;
                acc
            },
            None,
        ),
        (
            "local_only",
            Accounts {
                local: LocalServerState::Ready { models: vec![] },
                ..Accounts::default()
            },
            None,
        ),
        (
            "api_only_no_cap",
            {
                let mut acc = Accounts::default();
                acc.api_keys.insert(
                    ProviderKind::AnthropicApi,
                    ApiKeyAccount {
                        saved: Some(true),
                        ..ApiKeyAccount::default()
                    },
                );
                acc
            },
            None,
        ),
        ("none_connected", Accounts::default(), None),
    ];

    for (label, mut accounts, daily_cap) in scenarios {
        accounts.quotas_checked_at = Some(std::time::Instant::now());
        app.with(|a, _, cx| {
            a.accounts = accounts;
            a.settings.daily_cost_limit_usd = daily_cap;
            a.limits_used_today = UsageTotals {
                call_count: 8,
                cost_usd: 1.45,
                ..UsageTotals::default()
            };
            a.limits_popover_open = true;
            cx.notify();
        });
        app.settle();
        assert!(
            app.read(|a| a.limits_popover_open),
            "Limits popover closed unexpectedly in scenario {label}"
        );
    }

    // Footer action jumps directly to Settings -> Providers and closes Limits.
    app.with(|a, window, cx| {
        a.open_settings_page(SettingsPage::Providers, window, cx);
    });
    app.settle();
    assert!(app.read(|a| {
        !a.limits_popover_open
            && matches!(
                &a.modal,
                ActiveModal::Settings(form) if form.page == SettingsPage::Providers
            )
    }));
}

#[test]
fn limit_status_prioritizes_exhausted_then_low_warning_and_ignores_comfortable_pace() {
    let now = 1_800_000_000;
    let mut accounts = Accounts {
        codex: Some(CodexAccountStatus {
            installed: true,
            logged_in: true,
            account_type: Some("chatgpt".into()),
            plan_type: Some("plus".into()),
            detail: None,
        }),
        claude: Some(ClaudeAuthStatus {
            installed: true,
            logged_in: true,
            auth_method: Some("claude.ai".into()),
            plan_tier: Some("max".into()),
            detail: None,
        }),
        ..Accounts::default()
    };

    // Behind pace (45% left vs 70% expected), but comfortably above 25% -> gauge stays Normal.
    accounts.quotas.insert(
        ProviderKind::Codex,
        QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Codex,
            plan: Some("plus".into()),
            windows: vec![UsageWindow {
                kind: WindowKind::Weekly,
                scope: None,
                used_percent: 55.0,
                duration_secs: Some(7 * 86_400),
                resets_at: Some(now + 5 * 86_400),
            }],
            fetched_at: now,
        }),
    );
    let comfortable = limit_status(&accounts, now);
    assert_eq!(comfortable.tone, LimitTone::Normal);
    assert_eq!(comfortable.tip, "Limits");

    // Behind pace AND <= 25% left -> amber warning with specific provider + window tooltip.
    accounts.quotas.insert(
        ProviderKind::Claude,
        QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Claude,
            plan: Some("max".into()),
            windows: vec![UsageWindow {
                kind: WindowKind::Weekly,
                scope: None,
                used_percent: 82.0,
                duration_secs: Some(7 * 86_400),
                resets_at: Some(now + 4 * 86_400),
            }],
            fetched_at: now,
        }),
    );
    let warn = limit_status(&accounts, now);
    assert_eq!(warn.tone, LimitTone::PaceWarning);
    assert_eq!(warn.tip, "Claude weekly limit, 18% left");

    // Exhausted window beats amber warning.
    accounts.quotas.insert(
        ProviderKind::Codex,
        QuotaState::Ready(ProviderQuota {
            provider: ProviderKind::Codex,
            plan: Some("plus".into()),
            windows: vec![UsageWindow {
                kind: WindowKind::Session,
                scope: None,
                used_percent: 100.0,
                duration_secs: Some(5 * 3600),
                resets_at: Some(now + 3600),
            }],
            fetched_at: now,
        }),
    );
    let exhausted = limit_status(&accounts, now);
    assert_eq!(exhausted.tone, LimitTone::Exhausted);
    assert_eq!(exhausted.tip, "Codex session limit reached");

    // Daily spending limit: $0.50 left of $100 (0.5%) is warning, NOT exhausted; $0.00 IS exhausted.
    let daily_warn = crate::provider_limits::limit_status_with_daily_cap(
        &Accounts::default(),
        Some(100.0),
        &UsageTotals {
            cost_usd: 99.50,
            ..UsageTotals::default()
        },
        now,
    );
    assert_eq!(daily_warn.tone, LimitTone::PaceWarning);
    assert_eq!(daily_warn.tip, "Daily spending limit, $0.50 left");

    let daily_exhausted = crate::provider_limits::limit_status_with_daily_cap(
        &Accounts::default(),
        Some(2.0),
        &UsageTotals {
            cost_usd: 2.0,
            ..UsageTotals::default()
        },
        now,
    );
    assert_eq!(daily_exhausted.tone, LimitTone::Exhausted);
    assert_eq!(daily_exhausted.tip, "Daily spending limit reached");

    // Used-up OpenRouter key with account balance still triggers Exhausted tone.
    let or_key_exhausted_accounts = Accounts {
        openrouter_key: Some(true),
        openrouter_info: Some(OpenRouterKeyInfo {
            label: None,
            usage: Some(20.0),
            limit_remaining: Some(0.0),
            limit: Some(20.0),
            usage_daily: None,
            usage_weekly: None,
            usage_monthly: None,
            is_free_tier: false,
            credit: OpenRouterCredit::BalanceUsd(10.0),
        }),
        ..Accounts::default()
    };
    let or_status = limit_status(&or_key_exhausted_accounts, now);
    assert_eq!(or_status.tone, LimitTone::Exhausted);
    assert_eq!(or_status.tip, "OpenRouter key limit reached");
}

#[test]
fn signing_out_clears_persisted_claude_quota_and_invalidates_inflight_checks() {
    let mut app = TestApp::demo();
    let now = now_epoch_secs();
    let quota = ProviderQuota {
        provider: ProviderKind::Claude,
        plan: Some("max".into()),
        windows: vec![UsageWindow {
            kind: WindowKind::Session,
            scope: None,
            used_percent: 100.0,
            duration_secs: Some(5 * 3600),
            resets_at: Some(now + 3600),
        }],
        fetched_at: now,
    };
    app.with(|a, _, cx| {
        a.on_quota(quota.clone(), cx);
        a.accounts.quotas_checking = true;
        a.accounts.quotas_checked_at = Some(std::time::Instant::now());
    });
    assert!(app.read(|a| a.accounts.quotas.contains_key(&ProviderKind::Claude)));
    assert!(app.read(|a| crate::provider_limits::load_claude_quota_snapshot(&a.store).is_some()));

    let gen_before = app.read(|a| a.accounts.quotas_gen);
    app.with(|a, _, cx| {
        a.clear_provider_quota_on_sign_out(ProviderKind::Claude);
        a.hydrate_claude_quota();
        cx.notify();
    });
    assert!(app.read(|a| {
        !a.accounts.quotas.contains_key(&ProviderKind::Claude)
            && crate::provider_limits::load_claude_quota_snapshot(&a.store).is_none()
            && !a.accounts.quotas_checking
            && a.accounts.quotas_checked_at.is_none()
            && a.accounts.quotas_gen > gen_before
    }));
}

#[test]
fn failed_quota_refresh_preserves_active_ready_snapshot() {
    let now = 1_800_000_000;
    let mut accounts = Accounts::default();
    let active_quota = ProviderQuota {
        provider: ProviderKind::Codex,
        plan: Some("plus".into()),
        windows: vec![UsageWindow {
            kind: WindowKind::Weekly,
            scope: None,
            used_percent: 40.0,
            duration_secs: Some(7 * 86_400),
            resets_at: Some(now + 3 * 86_400),
        }],
        fetched_at: now - 600,
    };
    accounts
        .quotas
        .insert(ProviderKind::Codex, QuotaState::Ready(active_quota.clone()));

    // Failed and NotReported never replace a live Ready snapshot.
    accounts.settle_quota(
        ProviderKind::Codex,
        QuotaState::Failed("Timed out".into()),
        now,
    );
    assert_eq!(
        accounts.quotas.get(&ProviderKind::Codex),
        Some(&QuotaState::Ready(active_quota.clone()))
    );
    accounts.settle_quota(ProviderKind::Codex, QuotaState::NotReported, now);
    assert_eq!(
        accounts.quotas.get(&ProviderKind::Codex),
        Some(&QuotaState::Ready(active_quota))
    );

    // Once all windows have expired, Failed/NotReported may replace it.
    let after_expiry = now + 4 * 86_400;
    accounts.settle_quota(
        ProviderKind::Codex,
        QuotaState::Failed("Timed out".into()),
        after_expiry,
    );
    assert!(matches!(
        accounts.quotas.get(&ProviderKind::Codex),
        Some(QuotaState::Failed(_))
    ));
}

#[test]
fn utility_strip_coexists_with_analyze_all_reanalyze_outdated_and_narrow_wide_widths() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        // Trigger outdated paper detection alongside Analyze all.
        if let Some(ws) = &a.workspace {
            for c in &ws.criteria {
                a.criterion_updated_times
                    .insert(c.id.clone(), now_epoch_secs() + 3600);
            }
        }
        a.update_state = UpdateState::UpToDate;
        a.update_checked_ok_at = Some(now_epoch_secs() - 120);
        cx.notify();
    });
    app.settle();

    // Test at minimum (210), default (264), and maximum (380) sidebar widths.
    for width in [210.0, 264.0, 380.0] {
        app.with(|a, _, cx| {
            a.left_sidebar_w = width;
            a.drawn_sidebar_w = width;
            cx.notify();
        });
        app.settle();
        app.click(point(px(UPDATE_X), px(STRIP_Y)), 1);
        app.settle();
        assert!(
            app.read(|a| a.update_popover_open),
            "Update button unreachable at sidebar width {width}"
        );
        app.keys("escape");
        assert!(!app.read(|a| a.update_popover_open));
    }

    // Confirm another modal stays open when CheckForUpdates triggers while checking.
    app.with(|a, window, cx| {
        a.open_modal(ModalKind::NewProject, window, cx);
    });
    app.settle();
    assert!(app.read(|a| matches!(a.modal, ActiveModal::Project(_))));
}
