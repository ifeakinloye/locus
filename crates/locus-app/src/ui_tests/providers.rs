//! UI tests for providers, local setup, and limits (Slice 2).

use gpui::AssetSource;
use locus_ai::builtin::privacy_line;
use locus_ai::{
    BuiltInBlurSpec, BuiltInCardView, ChoiceReason, DownloadError, LocalServerState, MemoryUse,
    ProviderKind, ProviderQuota, UsageWindow, WindowKind,
};
use locus_core::{AppSettings, LocalEndpointConfig, LocusStore};

use crate::ai_bridge::Accounts;
use crate::builtin_card::{
    BODY_PAD_TOP, MEDGEMMA_TERMS_COPY, OPTION_ROW_H, SLOT_ACTIONS_GAP, SLOT_ACTIONS_H,
    SLOT_FOOTER_H, SLOT_LINES_GAP, SLOT_LINES_H, SLOT_TITLE_H, cloud_screener_name,
    download_failed_copy, enter_external_local_view, format_download_meta,
    format_download_progress, format_gb, format_idle_minutes,
};
use crate::builtin_local::BuiltInLocal;
use crate::onboarding::builtin_download_started;
use crate::onboarding_blur::{ProviderSetupKind, ProviderSetupSpec};
use crate::provider_card::{
    CARD_PAD_Y, CARD_SOLID_H, DIVIDER_H, SETUP_BODY_H, SETUP_HEADER_H, builtin_status_summary,
    card_height, local_billing_label, local_billing_tooltip, row_summary_with_builtin,
    row_summary_with_endpoint,
};
use crate::provider_limits::{
    LimitTone, active_windows, expected_remaining_percent, format_reset_countdown,
    format_snapshot_age, limit_tone, load_claude_quota_snapshot, normalize_loopback_custom_url,
    parse_context_tokens, remaining_percent, save_claude_quota_snapshot,
};
use crate::ui::AppAssets;

#[test]
fn pace_tone_respects_empty_and_five_point_tolerance() {
    assert_eq!(limit_tone(0.0, Some(50.0)), LimitTone::Exhausted);
    assert_eq!(limit_tone(0.5, None), LimitTone::Exhausted);
    assert_eq!(limit_tone(0.51, Some(10.0)), LimitTone::PaceWarning);
    // Exactly 5 percentage points below expected stays neutral.
    assert_eq!(limit_tone(45.0, Some(50.0)), LimitTone::Normal);
    // Beyond 5 points below expected triggers amber pace warning.
    assert_eq!(limit_tone(44.9, Some(50.0)), LimitTone::PaceWarning);
    assert_eq!(limit_tone(72.0, Some(60.0)), LimitTone::Normal);
    assert_eq!(limit_tone(20.0, None), LimitTone::Normal);
}

#[test]
fn remaining_and_expected_percent_clamp_safely() {
    assert_eq!(remaining_percent(13.0), 87.0);
    assert_eq!(remaining_percent(140.0), 0.0);
    assert_eq!(remaining_percent(-5.0), 100.0);
    assert_eq!(remaining_percent(f32::NAN), 0.0);

    let now = 1_000_000;
    assert_eq!(
        expected_remaining_percent(Some(3600), Some(now + 1800), now),
        Some(50.0)
    );
    assert_eq!(
        expected_remaining_percent(Some(3600), Some(now - 60), now),
        Some(0.0)
    );
    assert_eq!(
        expected_remaining_percent(Some(3600), Some(now + 7200), now),
        Some(100.0)
    );
    assert_eq!(expected_remaining_percent(Some(0), Some(now + 100), now), None);
    assert_eq!(expected_remaining_percent(Some(3600), None, now), None);
}

#[test]
fn reset_countdown_and_snapshot_age_format_concisely() {
    let now = 1_700_000_000;
    assert_eq!(format_reset_countdown(now - 10, now), "Resets soon");
    assert_eq!(format_reset_countdown(now + 60, now), "Resets soon");
    assert_eq!(format_reset_countdown(now + 12 * 60, now), "12m");
    assert_eq!(
        format_reset_countdown(now + 3 * 3600 + 15 * 60, now),
        "3h 15m"
    );
    assert_eq!(format_reset_countdown(now + 4 * 3600, now), "4h");
    assert_eq!(
        format_reset_countdown(now + 2 * 86_400 + 17 * 3600, now),
        "2d 17h"
    );
    assert_eq!(format_reset_countdown(now + 3 * 86_400, now), "3d");

    assert_eq!(format_snapshot_age(now - 10, now), "Updated just now");
    assert_eq!(format_snapshot_age(now - 12 * 60, now), "Updated 12m ago");
    assert_eq!(format_snapshot_age(now - 3 * 3600, now), "Updated 3h ago");
    assert_eq!(format_snapshot_age(now - 2 * 86_400, now), "Updated 2d ago");
}

#[test]
fn claude_quota_snapshot_round_trips_and_filters_expired_windows() {
    let store = LocusStore::open_in_memory().unwrap();
    assert_eq!(load_claude_quota_snapshot(&store), None);

    let now = 1_700_000_000;
    let quota = ProviderQuota {
        provider: ProviderKind::Claude,
        plan: Some("Max".into()),
        windows: vec![
            UsageWindow {
                kind: WindowKind::Session,
                scope: None,
                used_percent: 30.0,
                duration_secs: Some(5 * 3600),
                resets_at: Some(now - 10),
            },
            UsageWindow {
                kind: WindowKind::Weekly,
                scope: None,
                used_percent: 18.0,
                duration_secs: Some(7 * 86_400),
                resets_at: Some(now + 2 * 86_400),
            },
        ],
        fetched_at: now - 120,
    };
    save_claude_quota_snapshot(&store, &quota);
    let loaded = load_claude_quota_snapshot(&store).expect("persisted snapshot");
    assert_eq!(loaded, quota);

    let active = active_windows(&loaded, now);
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].kind, WindowKind::Weekly);
}

#[test]
fn local_endpoint_billing_labels_status_and_star_rule() {
    let ollama = LocalEndpointConfig::Ollama;
    let lmstudio = LocalEndpointConfig::LmStudio;
    let custom = LocalEndpointConfig::Custom {
        base_url: "http://127.0.0.1:8080/v1".into(),
        context_tokens: Some(16_384),
    };
    assert_eq!(local_billing_label(&ollama), "On this Mac");
    assert_eq!(local_billing_label(&lmstudio), "Local server");
    assert_eq!(local_billing_label(&custom), "Local server");
    assert!(local_billing_tooltip(&ollama).is_none());
    assert!(local_billing_tooltip(&lmstudio).is_some());
    assert!(local_billing_tooltip(&custom).is_some());

    let mut accounts = Accounts::default();
    let cases = [
        (LocalServerState::Unchecked, "Checking…", false, false),
        (LocalServerState::Checking, "Checking…", false, false),
        (LocalServerState::NotRunning, "Set up", false, false),
        (LocalServerState::NoModels, "No models", false, false),
        (
            LocalServerState::Ready { models: vec![] },
            "Ready",
            true,
            false,
        ),
        (
            LocalServerState::Failed("boom".into()),
            "Needs attention",
            false,
            true,
        ),
    ];
    for (state, status, ready, warning) in cases {
        accounts.local = state;
        let s = row_summary_with_endpoint(&accounts, ProviderKind::Local, &lmstudio);
        assert_eq!(s.billing_label, "Local server");
        assert!(!s.is_api);
        assert_eq!(s.status_label, status);
        assert_eq!(s.ready, ready);
        assert_eq!(s.warning, warning);
    }
}

#[test]
fn custom_local_url_allows_only_loopback_and_rewrites_localhost() {
    assert_eq!(
        normalize_loopback_custom_url("http://localhost:8080/v1/"),
        Ok("http://127.0.0.1:8080/v1".into())
    );
    assert_eq!(
        normalize_loopback_custom_url("http://127.0.0.1:11434/v1"),
        Ok("http://127.0.0.1:11434/v1".into())
    );
    assert_eq!(
        normalize_loopback_custom_url("http://[::1]:8080/v1"),
        Ok("http://[::1]:8080/v1".into())
    );
    assert!(normalize_loopback_custom_url("http://192.168.1.20:8080/v1").is_err());
    assert!(normalize_loopback_custom_url("http://user:pass@127.0.0.1:8080/v1").is_err());
    assert!(normalize_loopback_custom_url("ftp://127.0.0.1:8080").is_err());
    assert!(normalize_loopback_custom_url("http://127.0.0.1:99999/v1").is_err());
    assert!(normalize_loopback_custom_url("   ").is_err());

    assert_eq!(parse_context_tokens(""), Ok(None));
    assert_eq!(parse_context_tokens("32,768"), Ok(Some(32_768)));
    assert!(parse_context_tokens("0").is_err());
    assert!(parse_context_tokens("abc").is_err());
}

#[test]
fn local_icon_is_bundled_and_distinct_from_openrouter() {
    let local = AppAssets
        .load("icons/locus-local.svg")
        .unwrap()
        .expect("local icon bundled");
    let openrouter = AppAssets
        .load("icons/locus-openrouter.svg")
        .unwrap()
        .expect("openrouter icon bundled");
    assert_ne!(local.as_ref(), openrouter.as_ref());
}

#[test]
fn five_row_card_list_and_setup_heights_match() {
    assert_eq!(CARD_SOLID_H, 252.0);
    assert_eq!(card_height(true), 253.0);
    let setup_total = 2.0 * CARD_PAD_Y + SETUP_HEADER_H + DIVIDER_H + SETUP_BODY_H;
    assert_eq!(setup_total, CARD_SOLID_H);

    // Every built-in card state uses the same 4-slot layout totaling 140px inside the 179px inner body.
    let four_slots =
        SLOT_TITLE_H + SLOT_LINES_GAP + SLOT_LINES_H + SLOT_ACTIONS_GAP + SLOT_ACTIONS_H + SLOT_FOOTER_H;
    assert_eq!(four_slots, 140.0);
    assert!(BODY_PAD_TOP + four_slots <= SETUP_BODY_H);

    // Choose swaps to at most 4 rows of 36px (144px) inside the same fixed body.
    assert!(BODY_PAD_TOP + 4.0 * OPTION_ROW_H <= SETUP_BODY_H);
}

#[test]
fn builtin_status_labels_are_static_and_never_contain_percentages() {
    let states = [
        (
            BuiltInCardView::Offer {
                model: "qwen3.5-9b",
                reason: ChoiceReason::Recommended,
                resident: None,
                has_alternatives: true,
            },
            ("Set up", false, false),
        ),
        (
            BuiltInCardView::LowDisk {
                model: "qwen3.5-9b",
                need: 7_700_000_000,
                free: 4_800_000_000,
                smaller: Some("qwen3.5-4b"),
            },
            ("Set up", false, false),
        ),
        (
            BuiltInCardView::Choose {
                rows: vec![("qwen3.5-9b", ChoiceReason::Recommended)],
            },
            ("Set up", false, false),
        ),
        (
            BuiltInCardView::Terms {
                model: "medgemma-2-e4b",
            },
            ("Set up", false, false),
        ),
        (
            BuiltInCardView::Downloading {
                model: "qwen3.5-9b",
                done: 2_400_000_000,
                total: 5_680_522_464,
                bytes_per_sec: 38_000_000,
            },
            ("Downloading", false, false),
        ),
        (
            BuiltInCardView::Verifying {
                model: "qwen3.5-9b",
            },
            ("Downloading", false, false),
        ),
        (
            BuiltInCardView::Paused {
                model: "qwen3.5-9b",
                done: 2_400_000_000,
                total: 5_680_522_464,
                confirming_discard: false,
            },
            ("Paused", false, false),
        ),
        (
            BuiltInCardView::Ready {
                model: "qwen3.5-9b",
                memory: MemoryUse::Idle,
                on_battery: false,
            },
            ("Ready", true, false),
        ),
        (
            BuiltInCardView::DownloadFailed {
                model: "qwen3.5-9b",
                why: DownloadError::Offline,
            },
            ("Needs attention", false, true),
        ),
        (
            BuiltInCardView::OutOfMemory {
                model: "qwen3.5-9b",
                smaller: Some(("qwen3.5-4b", false)),
            },
            ("Needs attention", false, true),
        ),
        (BuiltInCardView::EngineMissing, ("Needs attention", false, true)),
    ];

    let accounts = Accounts::default();
    for (view, expected) in states {
        assert_eq!(builtin_status_summary(&view), expected);
        let summary = row_summary_with_builtin(
            &accounts,
            ProviderKind::Local,
            &LocalEndpointConfig::BuiltIn,
            Some(&view),
        );
        assert_eq!(summary.billing_label, "On this Mac");
        assert!(!summary.is_api);
        assert_eq!(summary.status_label, expected.0);
        assert!(!summary.status_label.contains('%'));
    }
}

#[test]
fn privacy_line_covers_both_local_first_and_cloud_first_pairs() {
    let connected_or = || {
        let mut accounts = Accounts::default();
        accounts.openrouter_key = Some(true);
        accounts
    };

    // Local only -> never leave this Mac.
    let mut settings = AppSettings::default();
    settings.primary_provider = "local".into();
    settings.secondary_provider = None;
    let empty_accounts = Accounts::default();
    assert_eq!(
        privacy_line(cloud_screener_name(&settings, &empty_accounts)),
        "Papers never leave this Mac."
    );

    // Local primary + connected OpenRouter secondary -> cloud warning.
    settings.secondary_provider = Some("openrouter".into());
    let accounts = connected_or();
    assert_eq!(
        privacy_line(cloud_screener_name(&settings, &accounts)),
        "OpenRouter also receives each paper's text."
    );

    // Cloud primary + Local secondary -> MUST also show cloud warning.
    settings.primary_provider = "openrouter".into();
    settings.secondary_provider = Some("local".into());
    assert_eq!(
        privacy_line(cloud_screener_name(&settings, &accounts)),
        "OpenRouter also receives each paper's text."
    );

    // Disconnected cloud primary + Local secondary -> no false connected cloud name.
    assert_eq!(
        privacy_line(cloud_screener_name(&settings, &empty_accounts)),
        "Papers never leave this Mac."
    );
}

#[test]
fn viewing_external_local_link_does_not_mutate_endpoint_setting() {
    let settings = AppSettings {
        local_endpoint: LocalEndpointConfig::BuiltIn,
        ..AppSettings::default()
    };
    let mut builtin = BuiltInLocal::new();
    builtin.viewing_external = false;

    enter_external_local_view(&mut builtin);
    assert!(builtin.viewing_external);
    assert_eq!(settings.local_endpoint, LocalEndpointConfig::BuiltIn);
}

#[test]
fn onboarding_continue_enables_during_active_builtin_download() {
    assert!(builtin_download_started(&BuiltInCardView::Downloading {
        model: "qwen3.5-9b",
        done: 1_000_000_000,
        total: 5_680_522_464,
        bytes_per_sec: 38_000_000,
    }));
    assert!(builtin_download_started(&BuiltInCardView::Verifying {
        model: "qwen3.5-9b",
    }));
    assert!(builtin_download_started(&BuiltInCardView::Paused {
        model: "qwen3.5-9b",
        done: 1_000_000_000,
        total: 5_680_522_464,
        confirming_discard: false,
    }));
    assert!(!builtin_download_started(&BuiltInCardView::Offer {
        model: "qwen3.5-9b",
        reason: ChoiceReason::Recommended,
        resident: None,
        has_alternatives: true,
    }));
    assert!(!builtin_download_started(&BuiltInCardView::DownloadFailed {
        model: "qwen3.5-9b",
        why: DownloadError::Offline,
    }));
    assert!(!builtin_download_started(&BuiltInCardView::EngineMissing));
}

#[test]
fn builtin_card_formatting_and_copy_stay_clean() {
    assert_eq!(format_gb(5_680_522_464), "5.7 GB");
    assert_eq!(
        format_download_progress(2_400_000_000, 5_680_522_464),
        "2.4 of 5.7 GB"
    );
    let (meta, pct) = format_download_meta(2_400_000_000, 5_680_522_464, 38_000_000);
    assert_eq!(pct, "42%");
    assert!(meta.contains("38 MB/s"));
    assert_eq!(format_idle_minutes(5), "5 min");
    assert_eq!(format_idle_minutes(15), "15 min");
    assert_eq!(format_idle_minutes(60), "1 hour");

    let all_copy = [
        download_failed_copy(DownloadError::Damaged),
        download_failed_copy(DownloadError::Offline),
        download_failed_copy(DownloadError::Blocked(403)),
        download_failed_copy(DownloadError::Io),
        MEDGEMMA_TERMS_COPY,
    ];
    for text in all_copy {
        assert!(!text.contains('·'), "middot in UI copy: {text}");
        assert!(!text.contains('|'), "pipe in UI copy: {text}");
        let lower = text.to_ascii_lowercase();
        for banned in ["gguf", "quantization", "metal", "llama-server"] {
            assert!(!lower.contains(banned), "jargon '{banned}' in UI copy: {text}");
        }
    }
}

#[test]
fn builtin_blur_spec_constructs_setup_spec_cleanly() {
    let view = BuiltInCardView::Downloading {
        model: "qwen3.5-9b",
        done: 2_400_000_000,
        total: 5_680_522_464,
        bytes_per_sec: 38_000_000,
    };
    let spec = ProviderSetupSpec {
        id: "local",
        name: "Local",
        is_api: false,
        status: "Downloading",
        ready: false,
        warning: false,
        body: ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::from_view(&view)),
    };
    assert_eq!(
        spec.body,
        ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::Downloading {
            model: "qwen3.5-9b",
            percent_step: 40,
        })
    );
}

#[test]
fn fresh_library_auto_adopts_connected_non_api_provider_but_never_overrides_explicit_choice() {
    use locus_ai::{AntigravityAuthStatus, ClaudeAuthStatus};
    let mut app = super::TestApp::demo();
    app.with(|a, _, cx| {
        a.provider_chosen = false;
        a.accounts.claude = Some(ClaudeAuthStatus {
            installed: true,
            logged_in: false,
            auth_method: None,
            plan_tier: None,
            detail: None,
        });
        a.accounts.antigravity = Some(AntigravityAuthStatus {
            installed: true,
            logged_in: true,
            binary_path: None,
            email: Some("researcher@example.edu".into()),
            plan_tier: Some("Pro".into()),
        });
        a.maybe_auto_adopt_provider(cx);
    });
    assert_eq!(
        app.read(|a| a.settings.primary_provider.clone()),
        "antigravity"
    );

    // Explicitly choosing Claude must not be overridden even when Claude is signed out.
    app.with(|a, _, cx| {
        a.mark_provider_chosen();
        a.update_settings(|s| s.primary_provider = "claude".into(), cx);
        a.maybe_auto_adopt_provider(cx);
    });
    assert_eq!(app.read(|a| a.settings.primary_provider.clone()), "claude");
}

#[test]
fn fresh_library_never_auto_adopts_api_billed_openrouter() {
    use locus_ai::ClaudeAuthStatus;
    let mut app = super::TestApp::demo();
    app.with(|a, _, cx| {
        a.provider_chosen = false;
        a.accounts.claude = Some(ClaudeAuthStatus {
            installed: false,
            logged_in: false,
            auth_method: None,
            plan_tier: None,
            detail: None,
        });
        a.accounts.openrouter_env_managed = true;
        a.accounts.openrouter_key = Some(true);
        a.maybe_auto_adopt_provider(cx);
    });
    assert_eq!(app.read(|a| a.settings.primary_provider.clone()), "claude");
}

#[test]
fn local_models_use_pretty_catalog_label_and_never_show_thinking_effort() {
    let empty_catalog = locus_ai::ProviderModels::default();
    assert_eq!(
        crate::ai_bridge::model_display_label(
            &empty_catalog,
            ProviderKind::Local,
            Some("gemma-4-26b-a4b"),
        ),
        "Gemma 4 26B"
    );
    assert!(
        crate::ai_bridge::supported_efforts_for(
            &empty_catalog,
            ProviderKind::Local,
            Some("gemma-4-26b-a4b"),
        )
        .is_empty()
    );
}
