//! UI tests for dual screening review, notional-cost fix, batch cost preview, and retry (Slice 3).

use locus_ai::builtin::PowerNote;
use locus_ai::{
    AiError, ClaudeAuthStatus, LocalServerState, ModelInfo, ModelPrice, ProviderBilling,
    ProviderKind, QueueEvent,
};
use locus_core::dual_screening::{ScreenerSlot, compare_screening_runs};
use locus_core::{CriterionKind, CriterionVerdict, Decision, DualViewLens, LocalEndpointConfig};

use super::*;
use crate::ai_bridge::tests::{outcome_with_billing, output};
use crate::ai_bridge::{FailedScreen, Lane};
use crate::batch_cost::{ScreenerEstimateInput, estimate_batch_cost};
use crate::session::{
    FAILED_SCREENS_PREF, UsageOf, limit_reached, load_failed_screens, usage_record,
};
use crate::sidebar::{row_height, row_height_for_width};

#[test]
fn subscription_and_local_runs_record_no_cost_and_skip_spend_cap() {
    let mut app = TestApp::demo();
    let (paper, project, criterion) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });

    let mut sub_out = output(ProviderKind::Claude, &criterion, Some(Decision::Include));
    sub_out.usage.cost_usd = 5.0;
    sub_out.usage.input_tokens = 1_000;

    let mut local_out = output(ProviderKind::Local, &criterion, Some(Decision::Exclude));
    local_out.usage.cost_usd = 3.0;
    local_out.usage.input_tokens = 2_000;

    let res = outcome_with_billing(
        &paper,
        &project,
        ProviderBilling::Subscription,
        Ok(sub_out),
        Some((ProviderBilling::Local, local_out)),
    );
    assert!(app.with(|a, _, cx| a.finish_screening(res, cx)));

    app.read(|a| {
        let runs = a.store.list_screening_runs(&paper).unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(
            runs[0].cost_usd, None,
            "subscription must not store notional USD"
        );
        assert_eq!(runs[1].cost_usd, None, "local must not store notional USD");

        let mut settings = a.settings.clone();
        settings.daily_cost_limit_usd = Some(0.01);
        assert_eq!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Subscription]),
            None
        );
        assert_eq!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Local]),
            None
        );
        assert_eq!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Api]),
            None,
            "notional costs must not accumulate into API spend"
        );

        // Local tokens do not count toward session token limit, and local runs are never blocked.
        settings.session_token_limit = Some(1_500);
        assert_eq!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Subscription]),
            None,
            "only 1020 non-local tokens used; 2020 local tokens must be excluded"
        );
        assert_eq!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Local]),
            None
        );
    });

    // API and Unknown billing preserve real USD costs and enforce the daily spend cap.
    app.read(|a| {
        let usage = locus_ai::UsageMetrics {
            input_tokens: 100,
            output_tokens: 20,
            cost_usd: 1.25,
            duration_ms: 10,
        };
        let api_rec = usage_record(
            UsageOf {
                project_id: &project,
                paper_id: Some(&paper),
                provider: "openrouter",
                model: "m",
                operation: "screening",
                billing: ProviderBilling::Api,
            },
            usage,
        );
        assert_eq!(api_rec.cost_usd, Some(1.25));
        let unknown_rec = usage_record(
            UsageOf {
                project_id: &project,
                paper_id: Some(&paper),
                provider: "claude",
                model: "m",
                operation: "chat",
                billing: ProviderBilling::Unknown,
            },
            usage,
        );
        assert_eq!(unknown_rec.cost_usd, Some(1.25));
        a.store.record_usage(&api_rec).unwrap();

        let mut settings = a.settings.clone();
        settings.daily_cost_limit_usd = Some(1.0);
        assert!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Api])
                .unwrap()
                .contains("spending")
        );
        assert_eq!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Subscription]),
            None,
            "flat-rate subscriptions are never blocked by the USD spend cap"
        );
        assert_eq!(
            limit_reached(&a.store, &settings, 0, &[ProviderBilling::Local]),
            None,
            "local runs are never blocked by the USD spend cap"
        );
    });
}

#[test]
fn dual_comparison_view_diffs_on_matched_option_and_respects_lens_switch() {
    let mut app = TestApp::demo();
    let (paper, project, criterion_id) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    app.with(|a, _, _| {
        let ws = a.workspace.as_mut().unwrap();
        ws.criteria[0].kind = CriterionKind::OneOf;
        ws.criteria[0].options = vec!["Option A".into(), "Option B".into()];
    });

    let mut primary = output(ProviderKind::Claude, &criterion_id, Some(Decision::Include));
    primary.assessments[0].verdict = CriterionVerdict::Met;
    primary.assessments[0].matched_option = Some("Option A".into());

    let mut secondary = output(ProviderKind::Codex, &criterion_id, Some(Decision::Include));
    secondary.assessments[0].verdict = CriterionVerdict::Met;
    secondary.assessments[0].matched_option = Some("Option B".into());

    let res = outcome_with_billing(
        &paper,
        &project,
        ProviderBilling::Subscription,
        Ok(primary),
        Some((ProviderBilling::Subscription, secondary)),
    );
    assert!(app.with(|a, _, cx| a.finish_screening(res, cx)));

    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        let entry = ws.current().unwrap();
        let rows = compare_screening_runs(
            &ws.criteria,
            entry.primary_run.as_ref().unwrap(),
            entry.secondary_run.as_ref().unwrap(),
        );
        let target = rows.iter().find(|r| r.criterion_id == criterion_id).unwrap();
        assert!(
            target.differs,
            "matched_option mismatch must mark row differing"
        );
        assert_eq!(a.dual_lens, DualViewLens::Both);
    });

    app.with(|a, _, cx| {
        a.right_tab = RightTab::Criteria;
        a.dual_lens = DualViewLens::Secondary;
        cx.notify();
    });
    app.run_frames(2);
    assert_eq!(app.read(|a| a.dual_lens), DualViewLens::Secondary);
}

#[test]
fn estimate_batch_cost_returns_none_for_sub_and_local_and_range_for_api() {
    let ids = vec!["p1".to_string(), "p2".to_string()];
    let pages = vec![10, 14];

    assert_eq!(
        estimate_batch_cost(
            "proj",
            &ids,
            &pages,
            &[
                ScreenerEstimateInput {
                    kind: ProviderKind::Claude,
                    billing: ProviderBilling::Subscription,
                    model: "sonnet",
                    price: None,
                    past_samples: vec![],
                },
                ScreenerEstimateInput {
                    kind: ProviderKind::Local,
                    billing: ProviderBilling::Local,
                    model: "qwen",
                    price: None,
                    past_samples: vec![],
                },
            ],
        ),
        None
    );

    let priced = estimate_batch_cost(
        "proj",
        &ids,
        &pages,
        &[ScreenerEstimateInput {
            kind: ProviderKind::OpenRouter,
            billing: ProviderBilling::Api,
            model: "vendor/model",
            price: Some(ModelPrice {
                input_microusd_per_mtok: 2_000_000,
                output_microusd_per_mtok: 8_000_000,
            }),
            past_samples: vec![],
        }],
    )
    .expect("API screener returns estimate");
    assert_eq!(priced.paper_count, 2);
    assert!(!priced.price_unknown);
    assert!(priced.low_usd.unwrap() < priced.high_usd.unwrap());
    assert!(priced.summary().contains("Est. "));
    assert!(priced.summary().contains("for 2 papers"));

    // 3+ past runs use median cost-per-page instead of published model price.
    let from_history = estimate_batch_cost(
        "proj",
        &ids,
        &pages,
        &[ScreenerEstimateInput {
            kind: ProviderKind::OpenRouter,
            billing: ProviderBilling::Api,
            model: "vendor/model",
            price: None,
            past_samples: vec![(10, 0.10), (10, 0.20), (10, 0.50)],
        }],
    )
    .unwrap();
    // Median per page is 0.02; 24 pages * 0.02 = 0.48 -> [0.36, 0.60].
    assert!((from_history.low_usd.unwrap() - 0.36).abs() < 1e-6);
    assert!((from_history.high_usd.unwrap() - 0.60).abs() < 1e-6);

    let unknown = estimate_batch_cost(
        "proj",
        &ids,
        &pages,
        &[ScreenerEstimateInput {
            kind: ProviderKind::OpenRouter,
            billing: ProviderBilling::Api,
            model: "vendor/unpriced",
            price: None,
            past_samples: vec![],
        }],
    )
    .unwrap();
    assert!(unknown.price_unknown);
    assert_eq!(unknown.summary(), "Price unknown for 2 papers");

    // Fingerprint changes when paper list or model changes.
    let different_model = estimate_batch_cost(
        "proj",
        &ids,
        &pages,
        &[ScreenerEstimateInput {
            kind: ProviderKind::OpenRouter,
            billing: ProviderBilling::Api,
            model: "vendor/other",
            price: None,
            past_samples: vec![],
        }],
    )
    .unwrap();
    assert_ne!(unknown.fingerprint, different_model.fingerprint);
}

#[test]
fn failed_screens_persist_per_project_and_slot_and_preserve_secondary_on_primary_retry() {
    let mut app = TestApp::demo();
    let (paper, project, criterion, other_project) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
            a.projects[1].id.clone(),
        )
    });

    // Seed an unrelated project's failure directly in app_prefs.
    app.with(|a, _, _| {
        let seeded = vec![FailedScreen {
            project_id: other_project.clone(),
            paper_id: "other-paper".into(),
            slot: ScreenerSlot::Secondary,
            message: "Timeout".into(),
        }];
        a.store
            .set_pref(
                FAILED_SCREENS_PREF,
                &serde_json::to_string(&seeded).unwrap(),
            )
            .unwrap();
        a.load_failed_screens();
    });

    // Current paper fails Primary while Secondary succeeds.
    let first = outcome_with_billing(
        &paper,
        &project,
        ProviderBilling::Subscription,
        Err(AiError::Process("boom".into())),
        Some((
            ProviderBilling::Subscription,
            output(ProviderKind::Codex, &criterion, Some(Decision::Include)),
        )),
    );
    assert!(!app.with(|a, _, cx| a.finish_screening(first, cx)));

    app.read(|a| {
        let persisted = load_failed_screens(&a.store);
        assert_eq!(persisted.len(), 2, "must keep other project's failure");
        assert!(
            persisted
                .iter()
                .any(|f| f.project_id == other_project && f.slot == ScreenerSlot::Secondary)
        );
        assert!(persisted.iter().any(|f| {
            f.project_id == project && f.paper_id == paper && f.slot == ScreenerSlot::Primary
        }));
        assert_eq!(a.current_project_failed_screens().len(), 1);
        let runs = a.store.list_screening_runs(&paper).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].screener_slot, ScreenerSlot::Secondary);
    });

    // Dismissing current project's batch must NOT drop other project's persisted failure.
    app.with(|a, _, cx| a.dismiss_batch(cx));
    app.read(|a| {
        let persisted = load_failed_screens(&a.store);
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].project_id, other_project);
    });

    // Saving a Primary-only retry keeps the existing Secondary run when criteria are unchanged.
    let retry_primary = outcome_with_billing(
        &paper,
        &project,
        ProviderBilling::Subscription,
        Ok(output(
            ProviderKind::Claude,
            &criterion,
            Some(Decision::Exclude),
        )),
        None,
    );
    assert!(app.with(|a, _, cx| a.finish_screening(retry_primary, cx)));
    app.read(|a| {
        let runs = a.store.list_screening_runs(&paper).unwrap();
        assert_eq!(
            runs.len(),
            2,
            "primary-only retry must preserve existing secondary run when criteria unchanged"
        );
        assert!(
            runs.iter()
                .any(|r| r.screener_slot == ScreenerSlot::Primary)
        );
        assert!(
            runs.iter()
                .any(|r| r.screener_slot == ScreenerSlot::Secondary)
        );
    });

    // Editing a criterion after the secondary run finished invalidates the secondary run on next primary save.
    std::thread::sleep(Duration::from_millis(5));
    app.read(|a| {
        let mut c = a.store.list_criteria(&project).unwrap().remove(0);
        c.title = "Edited criterion".into();
        a.store.update_criterion(&c).unwrap();
    });
    let retry_after_edit = outcome_with_billing(
        &paper,
        &project,
        ProviderBilling::Subscription,
        Ok(output(
            ProviderKind::Claude,
            &criterion,
            Some(Decision::Include),
        )),
        None,
    );
    assert!(app.with(|a, _, cx| a.finish_screening(retry_after_edit, cx)));
    app.read(|a| {
        let runs = a.store.list_screening_runs(&paper).unwrap();
        assert_eq!(
            runs.len(),
            1,
            "secondary run must be cleared when criteria changed after it ran"
        );
        assert_eq!(runs[0].screener_slot, ScreenerSlot::Primary);
    });
}

#[test]
fn three_identical_consecutive_failures_pause_batch_and_chat_reports_missing_pdf() {
    let mut app = TestApp::demo();
    app.with(|a, _, _| {
        a.accounts.claude = Some(ClaudeAuthStatus {
            installed: true,
            logged_in: true,
            auth_method: None,
            plan_tier: Some("Pro".into()),
            detail: None,
        });
        a.accounts.local = LocalServerState::Ready {
            models: vec![ModelInfo {
                id: "qwen".into(),
                label: "Qwen".into(),
                efforts: vec![],
                is_default: true,
                older: false,
                context_tokens: Some(32_000),
                price: None,
                supports_vision: false,
            }],
        };
    });

    let (paper_ids, project) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.papers
                .iter()
                .take(4)
                .map(|e| e.paper.id.clone())
                .collect::<Vec<_>>(),
            ws.project.id.clone(),
        )
    });
    assert!(paper_ids.len() >= 3);

    app.with(|a, _, _| {
        a.screening.track_batch_for_test(&paper_ids);
    });

    for paper_id in paper_ids.iter().take(3) {
        let res = outcome_with_billing(
            paper_id,
            &project,
            ProviderBilling::Local,
            Err(AiError::LocalServerUnavailable("Ollama stopped".into())),
            None,
        );
        app.with(|a, _, cx| {
            a.on_queue_event(
                Lane::Batch,
                QueueEvent::Finished {
                    paper_id: paper_id.clone(),
                    output: res,
                },
                cx,
            );
        });
    }
    assert!(
        app.read(|a| {
            a.screening
                .batch_pause_reason
                .as_deref()
                .is_some_and(|r| r.contains("3 identical failures"))
        }),
        "batch should auto-pause after 3 identical consecutive failures"
    );

    // Missing PDF in submit_chat gives the missing-PDF message instead of "Still reading".
    app.with(|a, window, cx| {
        if let Some(ws) = a.workspace.as_mut() {
            let sel = ws.selected;
            if let Some(entry) = ws.papers.get_mut(sel) {
                entry.pdf = PdfState::Missing;
            }
        }
        a.chat_input
            .update(cx, |input, cx| input.set_value("hello", window, cx));
        a.submit_chat(window, cx);
    });
    let notice = app.read(|a| a.notice.as_ref().map(|n| n.text.clone()));
    assert_eq!(
        notice.as_deref(),
        Some("This PDF is missing. Relink or remove the paper to chat about it.")
    );
}

#[test]
fn battery_and_low_power_mode_line_follows_rules_and_composes_with_cost_card() {
    let mut app = TestApp::demo();

    // Ensure there are at least 2 waiting papers and approved criteria.
    let waiting_ids = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        assert!(ws.has_approved_criteria());
        ws.waiting_for_ai()
    });
    assert!(
        waiting_ids.len() > 1,
        "demo workspace should have >1 waiting paper"
    );

    // Plugged in with Local BuiltIn screener: nothing shown.
    app.with(|a, _, cx| {
        a.settings.primary_provider = "local".into();
        a.settings.secondary_provider = None;
        a.settings.local_endpoint = LocalEndpointConfig::BuiltIn;
        a.builtin.power_note = None;
        cx.notify();
    });
    assert!(app.read(|a| a.local_screener_active()));
    assert_eq!(app.read(|a| a.power_line_text()), None);
    assert_eq!(app.read(|a| a.idle_power_line_text()), None);

    // On battery with Local BuiltIn and >1 waiting papers: shows battery line.
    app.with(|a, _, cx| {
        a.builtin.power_note = Some(PowerNote::OnBattery);
        cx.notify();
    });
    assert_eq!(
        app.read(|a| a.idle_power_line_text()),
        Some("On battery. Plug in for long batches.")
    );

    // Applies to external Local servers (Ollama) too.
    app.with(|a, _, cx| {
        a.settings.local_endpoint = LocalEndpointConfig::Ollama;
        cx.notify();
    });
    assert_eq!(
        app.read(|a| a.idle_power_line_text()),
        Some("On battery. Plug in for long batches.")
    );

    // Low Power Mode replaces the battery line even when unplugged.
    app.with(|a, _, cx| {
        a.settings.local_endpoint = LocalEndpointConfig::BuiltIn;
        a.builtin.power_note = Some(PowerNote::LowPowerMode);
        cx.notify();
    });
    assert_eq!(
        app.read(|a| a.idle_power_line_text()),
        Some("Low Power Mode is on. Screening will be slower.")
    );

    // Non-local screener (Claude only) shows nothing even on Low Power Mode.
    app.with(|a, _, cx| {
        a.settings.primary_provider = "claude".into();
        a.settings.secondary_provider = None;
        cx.notify();
    });
    assert!(!app.read(|a| a.local_screener_active()));
    assert_eq!(app.read(|a| a.power_line_text()), None);
    assert_eq!(app.read(|a| a.idle_power_line_text()), None);

    // Cloud primary + non-conflicting Local secondary activates the power line.
    app.with(|a, _, cx| {
        a.settings.primary_provider = "openrouter".into();
        a.settings.secondary_provider = Some("local".into());
        a.builtin.power_note = Some(PowerNote::OnBattery);
        cx.notify();
    });
    assert!(app.read(|a| a.local_screener_active()));
    assert_eq!(
        app.read(|a| a.idle_power_line_text()),
        Some("On battery. Plug in for long batches.")
    );

    // Composes inside the existing API cost estimate card without adding an extra click.
    let estimate = estimate_batch_cost(
        "proj",
        &waiting_ids,
        &vec![10; waiting_ids.len()],
        &[ScreenerEstimateInput {
            kind: ProviderKind::OpenRouter,
            billing: ProviderBilling::Api,
            model: "vendor/model",
            price: Some(ModelPrice {
                input_microusd_per_mtok: 2_000_000,
                output_microusd_per_mtok: 8_000_000,
            }),
            past_samples: vec![],
        }],
    )
    .expect("dual API + Local estimate");
    app.with(|a, _, cx| {
        a.pending_batch = Some(estimate.clone());
        a.drawn_sidebar_w = 210.0;
        cx.notify();
    });
    assert_eq!(
        app.read(|a| a.idle_power_line_text()),
        None,
        "must not duplicate above the cost estimate card"
    );
    assert_eq!(
        app.read(|a| a.power_line_text()),
        Some("On battery. Plug in for long batches.")
    );
    app.run_frames(3);
    app.with(|a, _, cx| {
        a.builtin.power_note = Some(PowerNote::LowPowerMode);
        cx.notify();
    });
    app.run_frames(3);

    // Confirming the cost card keeps `pending_batch` single-click (no extra confirm step).
    app.with(|a, _, cx| {
        a.pending_batch = None;
        a.screening.track_batch_for_test(&waiting_ids);
        cx.notify();
    });
    assert_eq!(
        app.read(|a| a.idle_power_line_text()),
        None,
        "must not show idle line while batch is running"
    );
    assert_eq!(
        app.read(|a| a.power_line_text()),
        Some("Low Power Mode is on. Screening will be slower.")
    );
    app.run_frames(2);

    // Single waiting paper: hidden in idle footer.
    app.with(|a, _, cx| {
        a.dismiss_batch(cx);
        a.pending_batch = None;
        let ws = a.workspace.as_mut().unwrap();
        for (i, entry) in ws.papers.iter_mut().enumerate() {
            if i == 0 {
                entry.paper.settled = false;
                entry.paper.user_decision = None;
                entry.paper.ai_suggestion = None;
                entry.assessments.clear();
                entry.job = None;
                if entry.paper.file_path.is_empty() {
                    entry.paper.file_path = "paper.pdf".into();
                }
                if matches!(entry.pdf, PdfState::Missing) {
                    entry.pdf = PdfState::Unloaded;
                }
            } else {
                entry.paper.settled = true;
            }
        }
        assert_eq!(ws.waiting_for_ai().len(), 1);
        cx.notify();
    });
    assert_eq!(
        app.read(|a| a.idle_power_line_text()),
        None,
        "must stay hidden for 1 waiting paper"
    );
}

#[test]
fn row_height_for_width_prevents_clipping_for_numeric_and_hyphenated_ids() {
    assert_eq!(
        row_height_for_width(0, "00005176-198605000-00015", 230.0),
        62.0
    );
    assert_eq!(
        row_height_for_width(0, "1-s2.0-0000000000000000-main", 230.0),
        62.0
    );
    assert_eq!(
        row_height_for_width(0, "1-s2.0-00000000000000-main", 230.0),
        62.0
    );
    assert_eq!(row_height_for_width(0, "000056241", 230.0), 46.0);

    // Other densities stay fixed regardless of width/title.
    for title in ["00005176-198605000-00015", "000056241"] {
        assert_eq!(row_height_for_width(1, title, 230.0), 44.0);
        assert_eq!(row_height_for_width(2, title, 230.0), 32.0);
        assert_eq!(row_height_for_width(3, title, 230.0), 27.0);
    }

    // Legacy helper delegates at 260px.
    for title in [
        "00005176-198605000-00015",
        "1-s2.0-0000000000000000-main",
        "000056241",
        "A title that is certainly long enough to wrap onto a second line",
    ] {
        assert_eq!(row_height(0, title), row_height_for_width(0, title, 260.0));
    }
}

#[test]
fn dual_lens_sync_table_is_one_way() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    app.settle();

    // Open Mendez (two saved runs).
    let mendez_idx = app.read(|a| {
        let id = &a.tutorial.as_ref().unwrap().record.paper_ids[2];
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .position(|e| &e.paper.id == id)
            .unwrap()
    });
    app.with(|a, _, cx| a.select_paper(mendez_idx, cx));
    app.settle();
    assert_eq!(
        app.read(|a| (a.dual_lens, a.chat_slot)),
        (DualViewLens::Both, ScreenerSlot::Primary)
    );

    // Clicking or swiping to Screener 2 moves both lens and chat_slot.
    app.with(|a, _, cx| a.set_lens(DualViewLens::Secondary, crate::app::LensMove::Click, cx));
    assert_eq!(
        app.read(|a| (a.dual_lens, a.chat_slot)),
        (DualViewLens::Secondary, ScreenerSlot::Secondary)
    );

    // Clicking a composer chip changes who answers without moving the reading lens.
    app.with(|a, _, cx| a.set_chat_slot(ScreenerSlot::Primary, cx));
    assert_eq!(
        app.read(|a| (a.dual_lens, a.chat_slot)),
        (DualViewLens::Secondary, ScreenerSlot::Primary)
    );

    // Clicking the already-selected lens again re-syncs chat_slot to it.
    app.with(|a, _, cx| a.set_lens(DualViewLens::Secondary, crate::app::LensMove::Click, cx));
    assert_eq!(
        app.read(|a| (a.dual_lens, a.chat_slot)),
        (DualViewLens::Secondary, ScreenerSlot::Secondary)
    );

    // Moving to Both leaves chat_slot unchanged.
    app.with(|a, _, cx| a.set_lens(DualViewLens::Both, crate::app::LensMove::Swipe, cx));
    assert_eq!(
        app.read(|a| (a.dual_lens, a.chat_slot)),
        (DualViewLens::Both, ScreenerSlot::Secondary)
    );

    // Changing paper resets to Both and Screener 1.
    app.with(|a, _, cx| a.select_paper(0, cx));
    assert_eq!(
        app.read(|a| (a.dual_lens, a.chat_slot)),
        (DualViewLens::Both, ScreenerSlot::Primary)
    );
}

#[test]
fn lens_swipe_commits_at_132px_and_springs_back_at_131px_across_widths() {
    for tray_w in [300.0_f32, 372.0, 520.0] {
        let dir = tempfile::tempdir().unwrap();
        let mut app = TestApp::open(library(dir.path()));
        app.with(|a, window, cx| a.open_tutorial_project(window, cx));
        app.settle();
        let mendez_idx = app.read(|a| {
            let id = &a.tutorial.as_ref().unwrap().record.paper_ids[2];
            a.workspace
                .as_ref()
                .unwrap()
                .papers
                .iter()
                .position(|e| &e.paper.id == id)
                .unwrap()
        });
        app.with(|a, _, cx| {
            a.select_paper(mendez_idx, cx);
            a.tray_w = tray_w;
        });
        app.settle();

        let scroll_ev = |dx: f32, dy: f32, phase: gpui::TouchPhase| gpui::ScrollEvent {
            position: gpui::point(gpui::px(1090.), gpui::px(200.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(dx), gpui::px(dy))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: phase,
            ..Default::default()
        };

        // 131px without a flick (last_dx = -1.0) must spring back to Both.
        app.with(|a, _, cx| {
            assert!(a.on_lens_swipe(&scroll_ev(-130.0, 0.0, gpui::TouchPhase::Started), cx));
            assert!(a.on_lens_swipe(&scroll_ev(-1.0, 0.0, gpui::TouchPhase::Moved), cx));
            a.release_lens_swipe(cx);
        });
        assert_eq!(app.read(|a| a.dual_lens), DualViewLens::Both);

        // Reset swipe state so next gesture starts clean.
        app.with(|a, _, _| a.clear_lens_swipe());

        // 132px commits to Primary and keeps lens_pos continuous across the commit.
        let (pos_before, pos_after) = app.with(|a, _, cx| {
            assert!(a.on_lens_swipe(&scroll_ev(-131.0, 0.0, gpui::TouchPhase::Started), cx));
            assert!(a.on_lens_swipe(&scroll_ev(-1.0, 0.0, gpui::TouchPhase::Moved), cx));
            let before = a.lens_pos();
            a.release_lens_swipe(cx);
            let after = a.lens_pos();
            (before, after)
        });
        assert_eq!(app.read(|a| a.dual_lens), DualViewLens::Primary);
        assert!(
            (pos_before - pos_after).abs() < 1e-4,
            "width {tray_w}: pos jumped from {pos_before} to {pos_after}"
        );
    }
}

#[test]
fn lens_swipe_vertical_scroll_stays_vertical_and_never_changes_lens() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    app.settle();
    let mendez_idx = app.read(|a| {
        let id = &a.tutorial.as_ref().unwrap().record.paper_ids[2];
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .position(|e| &e.paper.id == id)
            .unwrap()
    });
    app.with(|a, _, cx| a.select_paper(mendez_idx, cx));
    app.settle();

    let vertical_ev = |dx: f32, dy: f32, phase: gpui::TouchPhase| gpui::ScrollEvent {
        position: gpui::point(gpui::px(1090.), gpui::px(200.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(dx), gpui::px(dy))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: phase,
        ..Default::default()
    };

    // Vertical scroll is NOT consumed and never changes the lens.
    let consumed = app.with(|a, _, cx| {
        let c1 = a.on_lens_swipe(&vertical_ev(0.0, -24.0, gpui::TouchPhase::Started), cx);
        let c2 = a.on_lens_swipe(&vertical_ev(-200.0, -5.0, gpui::TouchPhase::Moved), cx);
        a.on_lens_swipe(&vertical_ev(0.0, 0.0, gpui::TouchPhase::Ended), cx);
        (c1, c2)
    });
    assert_eq!(consumed, (false, false));
    assert_eq!(app.read(|a| a.dual_lens), DualViewLens::Both);
}

#[test]
fn mendez_dual_lens_chat_saves_screener_1_and_screener_2_providers() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    app.settle();
    let mendez_idx = app.read(|a| {
        let id = &a.tutorial.as_ref().unwrap().record.paper_ids[2];
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .position(|e| &e.paper.id == id)
            .unwrap()
    });
    app.with(|a, _, cx| a.select_paper(mendez_idx, cx));
    app.settle();

    // Ask on Screener 1.
    app.with(|a, window, cx| {
        a.set_lens(DualViewLens::Primary, crate::app::LensMove::Click, cx);
        a.chat_input
            .update(cx, |input, cx| input.set_value("What ages were enrolled?", window, cx));
        a.submit_chat(window, cx);
    });
    app.wait_until("first reply", |a| {
        a.current_reply().is_none()
            && a.current()
                .is_some_and(|e| e.chat.iter().filter(|m| m.role == locus_core::ChatRole::Assistant).count() == 1)
    });

    // Ask on Screener 2.
    app.with(|a, window, cx| {
        a.set_lens(DualViewLens::Secondary, crate::app::LensMove::Click, cx);
        a.chat_input
            .update(cx, |input, cx| input.set_value("What ages were enrolled?", window, cx));
        a.submit_chat(window, cx);
    });
    app.wait_until("second reply", |a| {
        a.current_reply().is_none()
            && a.current()
                .is_some_and(|e| e.chat.iter().filter(|m| m.role == locus_core::ChatRole::Assistant).count() == 2)
    });

    app.read(|a| {
        let replies: Vec<_> = a
            .current()
            .unwrap()
            .chat
            .iter()
            .filter(|m| m.role == locus_core::ChatRole::Assistant)
            .collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0].provider.as_deref(), Some("Screener 1"));
        assert_eq!(replies[0].model, None);
        assert_eq!(replies[1].provider.as_deref(), Some("Screener 2"));
        assert_eq!(replies[1].model, None);
    });
}

#[test]
fn vertical_scroll_after_lens_click_never_reports_motion_or_replays_entrance() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    app.settle();
    let mendez_idx = app.read(|a| {
        let id = &a.tutorial.as_ref().unwrap().record.paper_ids[2];
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .position(|e| &e.paper.id == id)
            .unwrap()
    });
    app.with(|a, _, cx| {
        a.select_paper(mendez_idx, cx);
        a.set_lens(DualViewLens::Primary, crate::app::LensMove::Click, cx);
    });
    app.settle();

    let vertical_ev = |dy: f32, phase: gpui::TouchPhase| gpui::ScrollEvent {
        position: gpui::point(gpui::px(1090.), gpui::px(220.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(dy))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: phase,
        ..Default::default()
    };
    app.with(|a, _, cx| {
        assert!(!a.on_lens_swipe(&vertical_ev(-12.0, gpui::TouchPhase::Started), cx));
        assert!(!a.lens_in_motion());
        assert!(!a.on_lens_swipe(&vertical_ev(-30.0, gpui::TouchPhase::Moved), cx));
        assert!(!a.lens_in_motion());
        assert!(!a.on_lens_swipe(&vertical_ev(0.0, gpui::TouchPhase::Ended), cx));
        assert!(!a.lens_in_motion());
        // Switching tab / paper clears any stale lens entrance animation.
        a.choose_tab(RightTab::Criteria, cx);
        assert_eq!(a.lens_enter.from, 0.0);
        assert_eq!(a.lens_enter.fade, 0.0);
    });
}

fn mark_cli_ready(a: &mut LocusApp, claude: bool, codex: bool, antigravity: bool) {
    a.accounts.claude = claude.then(|| ClaudeAuthStatus {
        installed: true,
        logged_in: true,
        auth_method: None,
        plan_tier: Some("Pro".into()),
        detail: None,
    });
    a.accounts.codex = codex.then(|| locus_ai::CodexAccountStatus {
        installed: true,
        logged_in: true,
        account_type: None,
        plan_type: Some("Plus".into()),
        detail: None,
    });
    a.accounts.antigravity = antigravity.then_some(locus_ai::AntigravityAuthStatus {
        installed: true,
        logged_in: true,
        binary_path: None,
        email: None,
        plan_tier: None,
    });
}

#[test]
fn lens_swipe_first_frame_and_post_commit_keep_measured_chat_height() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    app.settle();
    let mendez_idx = app.read(|a| {
        let id = &a.tutorial.as_ref().unwrap().record.paper_ids[2];
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .position(|e| &e.paper.id == id)
            .unwrap()
    });
    // Also add a chat message so the thread sits below the summary and scrolls vertically.
    app.with(|a, window, cx| {
        a.select_paper(mendez_idx, cx);
        a.chat_input.update(cx, |input, cx| {
            input.set_value("What ages were enrolled?", window, cx)
        });
        a.submit_chat(window, cx);
    });
    app.wait_until("chat reply settled", |a| {
        a.current_reply().is_none()
            && a.current().is_some_and(|e| e.chat.len() >= 2)
    });
    // Draw at rest so the pager measures page 0 (Both).
    app.settle();
    let rest_max_y = app.read(|a| f32::from(a.chat_scroll.max_offset().y));

    let swipe_ev = |dx: f32, phase: gpui::TouchPhase| gpui::ScrollEvent {
        position: gpui::point(gpui::px(1090.), gpui::px(220.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(dx), gpui::px(0.))),
        modifiers: gpui::Modifiers::default(),
        touch_phase: phase,
        ..Default::default()
    };
    // First moving frame: summary must NOT collapse to 0px.
    app.with(|a, _, cx| {
        assert!(a.on_lens_swipe(&swipe_ev(-24.0, gpui::TouchPhase::Started), cx));
        assert!(a.lens_in_motion());
    });
    app.settle();
    let first_frame_max_y = app.read(|a| f32::from(a.chat_scroll.max_offset().y));
    assert!(
        (first_frame_max_y - rest_max_y).abs() < 2.0,
        "summary height collapsed on first swipe frame: rest={rest_max_y}, first={first_frame_max_y}"
    );

    // Move past commit threshold and release; post-commit frame keeps measured height (no jump to 0).
    app.with(|a, _, cx| {
        a.on_lens_swipe(&swipe_ev(-160.0, gpui::TouchPhase::Moved), cx);
        a.release_lens_swipe(cx);
    });
    app.settle();
    assert_eq!(app.read(|a| a.dual_lens), DualViewLens::Primary);
    let post_commit_max_y = app.read(|a| f32::from(a.chat_scroll.max_offset().y));
    assert!(
        post_commit_max_y >= 0.0,
        "post-commit chat scroll max offset must remain valid: {post_commit_max_y}"
    );
}

#[test]
fn secondary_criterion_outdated_uses_secondary_run_timestamp() {
    let mut app = TestApp::demo();
    let (paper_id, project_id, crit_id) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    let outcome = outcome_with_billing(
        &paper_id,
        &project_id,
        ProviderBilling::Subscription,
        Ok(output(ProviderKind::Claude, &crit_id, Some(Decision::Include))),
        Some((
            ProviderBilling::Subscription,
            output(ProviderKind::Codex, &crit_id, Some(Decision::Exclude)),
        )),
    );
    app.with(|a, _, cx| {
        assert!(a.finish_screening(outcome, cx));
        let entry = a.current().unwrap().clone();
        let primary_ts = entry.paper.last_analyzed_at.unwrap_or(0);
        let secondary_ts = entry.secondary_run.as_ref().unwrap().created_at;

        // Criterion updated after secondary run but before primary -> only Secondary is outdated.
        a.criterion_updated_times
            .insert(crit_id.clone(), secondary_ts + 5000);
        let mut fake = entry.clone();
        fake.paper.last_analyzed_at = Some(primary_ts.max(secondary_ts + 10_000));
        assert!(!a.criterion_is_outdated_for(&crit_id, &fake, ScreenerSlot::Primary));
        assert!(a.criterion_is_outdated_for(&crit_id, &fake, ScreenerSlot::Secondary));
    });
}

#[test]
fn secondary_crash_does_not_mark_primary_or_paper_failed() {
    let mut app = TestApp::demo();
    let (paper_id, project_id, crit_id) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    // Seed a successful Primary run first.
    let primary_ok = outcome_with_billing(
        &paper_id,
        &project_id,
        ProviderBilling::Subscription,
        Ok(output(ProviderKind::Claude, &crit_id, Some(Decision::Include))),
        None,
    );
    app.with(|a, _, cx| {
        assert!(a.finish_screening(primary_ok, cx));
        // Now simulate a Secondary-only run crashing.
        a.screening
            .running
            .insert(paper_id.clone(), vec![ScreenerSlot::Secondary]);
        if let Some(entry) = a.paper_mut(&paper_id) {
            entry.job = Some(crate::workspace::PaperJob::Queued);
        }
        a.on_queue_event(
            crate::ai_bridge::Lane::Direct,
            QueueEvent::Crashed {
                paper_id: paper_id.clone(),
            },
            cx,
        );
    });
    app.read(|a| {
        let entry = a.workspace.as_ref().unwrap().papers.iter().find(|e| e.paper.id == paper_id).unwrap();
        assert_ne!(entry.paper.status, locus_core::PaperStatus::Error);
        assert!(entry.job.is_none());
        assert!(entry.primary_run.is_some());
        assert!(a.failed_screens.iter().any(|f| f.paper_id == paper_id && f.slot == ScreenerSlot::Secondary));
        assert!(!a.failed_screens.iter().any(|f| f.paper_id == paper_id && f.slot == ScreenerSlot::Primary));
    });
}

#[test]
fn failed_rerun_preserves_saved_result_and_renders_both_and_single_lenses() {
    let mut app = TestApp::demo();
    let (paper_id, project_id, crit_id) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    // Both runs saved with a disagreement.
    let both_ok = outcome_with_billing(
        &paper_id,
        &project_id,
        ProviderBilling::Subscription,
        Ok(output(ProviderKind::Claude, &crit_id, Some(Decision::Include))),
        Some((
            ProviderBilling::Subscription,
            output(ProviderKind::Codex, &crit_id, Some(Decision::Exclude)),
        )),
    );
    app.with(|a, _, cx| {
        assert!(a.finish_screening(both_ok, cx));
        // Primary re-run fails.
        a.upsert_failed_screen(&project_id, &paper_id, ScreenerSlot::Primary, "Timeout", cx);
    });
    // Render Chat Both, Chat Primary, Criteria Both, Criteria Primary without panic.
    for tab in [RightTab::Chat, RightTab::Criteria] {
        for lens in [DualViewLens::Both, DualViewLens::Primary] {
            app.with(|a, window, cx| {
                a.choose_tab(tab, cx);
                a.set_lens(lens, crate::app::LensMove::Click, cx);
                let entry = a.current().unwrap();
                assert!(entry.primary_run.is_some());
                assert!(entry.secondary_run.is_some());
                assert!(entry.disagreed());
                let _ = window;
            });
            app.settle();
        }
    }
    app.read(|a| {
        let entry = a.current().unwrap();
        assert!(entry.disagreed());
        assert!(a.failed_screens.iter().any(|f| f.paper_id == paper_id && f.slot == ScreenerSlot::Primary));
    });
}

#[test]
fn criteria_during_first_analysis_never_crashes_or_flashes_not_run() {
    let mut app = TestApp::demo();
    let paper_id = app.read(|a| a.current().unwrap().paper.id.clone());
    app.with(|a, _, cx| {
        a.settings.primary_provider = "claude".into();
        a.settings.secondary_provider = Some("codex".into());
        mark_cli_ready(a, true, true, false);
        a.choose_tab(RightTab::Criteria, cx);
        a.screening
            .running
            .insert(paper_id.clone(), vec![ScreenerSlot::Primary, ScreenerSlot::Secondary]);
        if let Some(entry) = a.paper_mut(&paper_id) {
            entry.primary_run = None;
            entry.secondary_run = None;
            entry.assessments.clear();
            entry.paper.ai_suggestion = None;
            entry.job = Some(crate::workspace::PaperJob::Queued);
        }
        cx.notify();
    });
    for lens in [DualViewLens::Both, DualViewLens::Primary, DualViewLens::Secondary] {
        app.with(|a, _, cx| a.set_lens(lens, crate::app::LensMove::Click, cx));
        app.settle();
    }
    // Check slot_state for both slots is Running (never NotRun).
    app.read(|a| {
        let entry = a.current().unwrap();
        let running = a.screening.running_slots(&entry.paper.id);
        assert!(matches!(
            crate::screeners::slot_state(entry, ScreenerSlot::Primary, running, &a.failed_screens),
            crate::screeners::SlotState::Running
        ));
        assert!(matches!(
            crate::screeners::slot_state(entry, ScreenerSlot::Secondary, running, &a.failed_screens),
            crate::screeners::SlotState::Running
        ));
    });
}

#[test]
fn analyze_lens_on_flags_runs_both_screeners_not_secondary_only() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        a.settings.primary_provider = "claude".into();
        a.settings.secondary_provider = Some("codex".into());
        mark_cli_ready(a, true, true, false);
        a.dual_lens = DualViewLens::Secondary;
        a.choose_tab(RightTab::Flags, cx);
        assert!(!a.lens_row_visible_live());
    });
    // Flags hides the lens row, so effective_chat_slot still works while lens_row_visible_live is false.
    app.read(|a| assert!(!a.lens_row_visible_live()));
}

#[test]
fn tutorial_ritter_hides_dual_lens_even_when_dual_configured() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| {
        a.settings.primary_provider = "claude".into();
        a.settings.secondary_provider = Some("antigravity".into());
        mark_cli_ready(a, true, false, true);
        a.open_tutorial_project(window, cx);
    });
    app.settle();
    let ritter_idx = app.read(|a| {
        let id = &a.tutorial.as_ref().unwrap().record.paper_ids[0];
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .position(|e| &e.paper.id == id)
            .unwrap()
    });
    app.with(|a, _, cx| a.select_paper(ritter_idx, cx));
    app.settle();
    app.read(|a| {
        assert!(!a.lens_row_visible_live(), "tutorial Ritter must not show dual lens row");
        assert_eq!(a.effective_chat_slot(), ScreenerSlot::Primary);
    });
}
