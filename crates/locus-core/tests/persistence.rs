//! Drives `LocusStore` through its public API against database files on disk.

use std::path::PathBuf;

use locus_core::{
    AppSettings, AppearanceSettings, ChatMessage, ChatRole, Criterion, CriterionAssessment,
    CriterionKind, CriterionVerdict, Decision, DecisionChangeProposal, DualAgreementStatus, Flag,
    FlagPolarity, LocalEndpointConfig, LocusError, LocusStore, PaperStatus, ProposalStatus, ReviewerDecision,
    ScreenerSlot, ScreeningRun, StoredOcrWord, ThemePreference, UsageRecord, VerifiedCitation,
    compute_dual_agreement, import_reviewlens_projects_json,
    build_redacted_diagnostic_report, collect_diagnostic_summary, DEFAULT_MAX_BACKUPS,
};
use locus_pdf::{NormRect, OcrWord, PageText};
use rusqlite::Connection;
use tempfile::TempDir;

struct Db {
    _dir: TempDir,
    path: PathBuf,
}

impl Db {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("locus.db");
        Self { _dir: dir, path }
    }

    fn open(&self) -> LocusStore {
        LocusStore::open(&self.path).unwrap()
    }
}

fn inclusion(title: &str) -> (String, String, CriterionKind, bool) {
    (title.into(), String::new(), CriterionKind::Inclusion, true)
}

fn citation() -> VerifiedCitation {
    VerifiedCitation {
        id: "cit_1".into(),
        chunk_id: "p2_c1".into(),
        page: 2,
        quote: "Adults aged 18 to 65".into(),
        rects: vec![locus_pdf::NormRect {
            x: 0.1,
            y: 0.2,
            w: 0.3,
            h: 0.02,
        }],
        verified: true,
    }
}

fn screening_run(
    paper_id: &str,
    slot: ScreenerSlot,
    decision: Decision,
    assessments: Vec<CriterionAssessment>,
) -> ScreeningRun {
    ScreeningRun {
        id: format!("run-{}-{}", slot.as_str(), decision.as_str()),
        paper_id: paper_id.into(),
        screener_slot: slot,
        provider: "claude".into(),
        model: "claude-opus".into(),
        suggested_decision: decision,
        reason: "Adult cohort".into(),
        primary_criterion_id: assessments.first().map(|a| a.criterion_id.clone()),
        assessments,
        input_tokens: 41_000,
        output_tokens: 900,
        cost_usd: Some(0.25),
        duration_ms: 12_500,
        created_at: 1_766_000_000_000,
    }
}

fn usage(id: &str, provider: &str, cost_usd: Option<f64>, created_at: i64) -> UsageRecord {
    UsageRecord {
        id: id.into(),
        project_id: None,
        paper_id: None,
        provider: provider.into(),
        model: "m".into(),
        operation: "screening".into(),
        input_tokens: 100,
        output_tokens: 10,
        cost_usd,
        duration_ms: 5,
        created_at,
    }
}

fn ocr_word(text: &str, x: f32, y: f32, w: f32) -> OcrWord {
    OcrWord {
        text: text.into(),
        rect: NormRect { x, y, w, h: 0.025 },
    }
}

fn stored(words: &[OcrWord]) -> Vec<StoredOcrWord> {
    words.iter().map(StoredOcrWord::from).collect()
}

const FIRST_RELEASE_SCHEMA: &str = r#"
CREATE TABLE projects (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, protocol_text TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE TABLE criteria (
    id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'inclusion', approved INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE papers (
    id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    title TEXT NOT NULL, file_path TEXT NOT NULL, page_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'unscreened', ai_suggestion TEXT, ai_reason TEXT,
    ai_primary_criterion_id TEXT, user_decision TEXT, user_exclusion_criterion_id TEXT,
    user_note TEXT, error_message TEXT, last_analyzed_at INTEGER,
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE TABLE criterion_assessments (
    id TEXT PRIMARY KEY, paper_id TEXT NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    criterion_id TEXT NOT NULL REFERENCES criteria(id) ON DELETE CASCADE,
    verdict TEXT NOT NULL, note TEXT NOT NULL DEFAULT '',
    citations_json TEXT NOT NULL DEFAULT '[]', verified INTEGER NOT NULL DEFAULT 1,
    unverified_reason TEXT, updated_at INTEGER NOT NULL, UNIQUE(paper_id, criterion_id)
);
INSERT INTO projects VALUES ('p', 'Old review', 'Protocol', 1, 1);
INSERT INTO criteria VALUES ('c1', 'p', 0, 'Population', '', 'inclusion', 1);
INSERT INTO criteria VALUES ('c2', 'p', 1, 'Design', '', 'inclusion', 1);
INSERT INTO papers (id, project_id, title, file_path, created_at, updated_at)
    VALUES ('paper', 'p', 'Old paper', '/tmp/old.pdf', 1, 1);
INSERT INTO papers (id, project_id, title, file_path, user_decision, created_at, updated_at)
    VALUES ('excluded', 'p', 'Excluded', '/tmp/x.pdf', 'exclude', 2, 2);
INSERT INTO criterion_assessments VALUES
    ('a1', 'paper', 'c1', 'met', 'ok', '[]', 1, NULL, 1),
    ('a2', 'paper', 'c2', 'not_met', 'quote missing', '[]', 0, 'not in paper', 1);
"#;

#[test]
fn opening_a_first_release_database_keeps_its_data_and_can_repeat() {
    let db = Db::new();
    std::fs::create_dir_all(db.path.parent().unwrap()).unwrap();
    Connection::open(&db.path)
        .unwrap()
        .execute_batch(FIRST_RELEASE_SCHEMA)
        .unwrap();

    db.open()
        .set_verification_note("paper", "c2", Some("Found on p. 4"))
        .unwrap();

    let store = db.open();
    assert_eq!(store.list_projects().unwrap()[0].name, "Old review");
    let loaded_criteria = store.list_criteria("p").unwrap();
    assert!(loaded_criteria.iter().all(|c| c.options.is_empty()));
    let assessments = store.list_assessments("paper").unwrap();
    let state: Vec<_> = assessments
        .iter()
        .map(|a| {
            (
                a.criterion_id.as_str(),
                a.verified,
                a.unverified,
                a.verification_note.as_deref(),
                a.matched_option.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        state,
        [
            ("c1", true, false, None, None),
            ("c2", false, true, Some("Found on p. 4"), None),
        ]
    );
    let one_of = store
        .add_criterion_with_options(
            "p",
            "Country income",
            "World Bank category",
            CriterionKind::OneOf,
            &["LMIC".into(), "HIC".into()],
            true,
        )
        .unwrap();
    store
        .upsert_assessment_with_option(
            "paper",
            &one_of.id,
            CriterionVerdict::Met,
            Some("LMIC"),
            "Kenya",
            &[],
            true,
            None,
        )
        .unwrap();
    let reopened = db.open();
    let migrated_one_of = reopened
        .list_criteria("p")
        .unwrap()
        .into_iter()
        .find(|c| c.id == one_of.id)
        .unwrap();
    assert_eq!(migrated_one_of.kind, CriterionKind::OneOf);
    assert_eq!(migrated_one_of.options, ["LMIC", "HIC"]);
    let migrated_assessment = reopened
        .list_assessments("paper")
        .unwrap()
        .into_iter()
        .find(|a| a.criterion_id == one_of.id)
        .unwrap();
    assert_eq!(migrated_assessment.matched_option.as_deref(), Some("LMIC"));
    let run = screening_run("paper", ScreenerSlot::Primary, Decision::Include, vec![]);
    store.save_screening_run(&run).unwrap();
    store.save_settings(&AppSettings::default()).unwrap();
    store.record_usage(&usage("u", "claude", None, 1)).unwrap();
    store.save_paper_ocr_page("paper", 0, &[]).unwrap();

    let cleared = |store: &LocusStore| -> Vec<bool> {
        let papers = store.list_papers("p").unwrap();
        papers.iter().map(|p| p.exclusion_reason_cleared).collect()
    };
    assert_eq!(cleared(&store), [false, true]);
    assert_eq!(store.list_criterion_updated_times("p").unwrap()["c1"], 0);
    store
        .set_paper_exclusion_reason_cleared("excluded", false)
        .unwrap();
    assert_eq!(cleared(&db.open()), [false, false], "backfilled only once");
}

#[test]
fn projects_and_criteria_survive_reopening() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("Draft", "").unwrap();
    store
        .update_project(&project.id, " Sepsis review ", "Include RCTs.")
        .unwrap();
    let created = store
        .replace_criteria(
            &project.id,
            &[
                inclusion("Population"),
                inclusion("Design"),
                inclusion("Setting"),
            ],
        )
        .unwrap();
    let ids: Vec<String> = created.iter().map(|c| c.id.clone()).collect();

    let new_order = [ids[2].clone(), ids[0].clone(), ids[1].clone()];
    store.reorder_criteria(&project.id, &new_order).unwrap();
    for bad_order in [
        vec![ids[0].clone(), ids[1].clone()],
        vec![ids[0].clone(), ids[0].clone(), ids[1].clone()],
        vec![ids[0].clone(), ids[1].clone(), "other".to_string()],
    ] {
        assert!(matches!(
            store.reorder_criteria(&project.id, &bad_order),
            Err(LocusError::Invalid(_))
        ));
    }
    store
        .update_criterion(&Criterion {
            title: "Randomized design".into(),
            kind: CriterionKind::Exclusion,
            approved: false,
            ..created[1].clone()
        })
        .unwrap();
    assert!(store.delete_criterion(&ids[0]).unwrap());
    assert!(!store.delete_criterion(&ids[0]).unwrap());
    drop(store);

    let store = db.open();
    let reloaded = store.get_project(&project.id).unwrap().unwrap();
    assert_eq!(reloaded.name, "Sepsis review");
    assert_eq!(reloaded.protocol_text, "Include RCTs.");
    let criteria: Vec<_> = store
        .list_criteria(&project.id)
        .unwrap()
        .into_iter()
        .map(|c| (c.id, c.title, c.kind, c.approved))
        .collect();
    assert_eq!(
        criteria,
        [
            (
                ids[2].clone(),
                "Setting".into(),
                CriterionKind::Inclusion,
                true
            ),
            (
                ids[1].clone(),
                "Randomized design".into(),
                CriterionKind::Exclusion,
                false
            ),
        ]
    );
    assert!(matches!(
        store.update_project("missing", "x", ""),
        Err(LocusError::NotFound { .. })
    ));
}

#[test]
fn ai_result_replaces_the_previous_analysis_or_changes_nothing() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let criteria = store
        .replace_criteria(&project.id, &[inclusion("Population"), inclusion("Design")])
        .unwrap();
    let paper = store
        .add_paper(&project.id, "Smith", "/tmp/s.pdf", 8)
        .unwrap();
    let (c1, c2) = (criteria[0].id.as_str(), criteria[1].id.as_str());
    store
        .update_paper_status(&paper.id, PaperStatus::Error, Some("timed out"))
        .unwrap();

    let first = [
        CriterionAssessment::new(&paper.id, c1, CriterionVerdict::Met, "", vec![], None),
        CriterionAssessment::new(&paper.id, c2, CriterionVerdict::Met, "", vec![], None),
    ];
    store
        .update_paper_ai_result(&paper.id, Decision::Include, "Fits", None, &first)
        .unwrap();
    let second = [CriterionAssessment::new(
        &paper.id,
        c1,
        CriterionVerdict::NotMet,
        "Adults",
        vec![citation()],
        Some("quote not in paper".into()),
    )];
    store
        .update_paper_ai_result(&paper.id, Decision::Exclude, "Adults", Some(c1), &second)
        .unwrap();

    let orphan = [CriterionAssessment::new(
        &paper.id,
        "deleted-criterion",
        CriterionVerdict::Met,
        "",
        vec![],
        None,
    )];
    assert!(
        store
            .update_paper_ai_result(&paper.id, Decision::Include, "Bad", None, &orphan)
            .is_err()
    );
    drop(store);

    let store = db.open();
    let saved = store.get_paper(&paper.id).unwrap().unwrap();
    assert_eq!(saved.status, PaperStatus::Ready);
    assert_eq!(saved.error_message, None);
    assert_eq!(saved.ai_suggestion, Some(Decision::Exclude));
    assert_eq!(saved.ai_reason.as_deref(), Some("Adults"));
    assert_eq!(saved.ai_primary_criterion_id.as_deref(), Some(c1));
    assert_eq!(saved.user_decision, None);
    assert_eq!(store.list_assessments(&paper.id).unwrap(), second);
}

#[test]
fn reviewer_decision_can_be_undone_and_redone_whole() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let paper = store
        .add_paper(&project.id, "Smith", "/tmp/s.pdf", 8)
        .unwrap();
    let current = |store: &LocusStore| {
        let p = store.get_paper(&paper.id).unwrap().unwrap();
        ReviewerDecision {
            decision: p.user_decision,
            exclusion_criterion_id: p.user_exclusion_criterion_id,
            note: p.user_note,
        }
    };
    let exclude = ReviewerDecision {
        decision: Some(Decision::Exclude),
        exclusion_criterion_id: Some("c1".into()),
        note: Some("Adults only".into()),
    };

    let undo = store
        .update_paper_user_decision(&paper.id, &exclude)
        .unwrap();
    assert_eq!(current(&store), exclude);
    let redo = store.update_paper_user_decision(&paper.id, &undo).unwrap();
    assert_eq!(current(&store), ReviewerDecision::default());
    store.update_paper_user_decision(&paper.id, &redo).unwrap();
    assert_eq!(current(&store), exclude);

    assert!(matches!(
        store.update_paper_user_decision("missing", &exclude),
        Err(LocusError::NotFound { .. })
    ));
}

#[test]
fn screening_runs_keep_one_result_per_slot() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let paper = store
        .add_paper(&project.id, "Smith", "/tmp/s.pdf", 8)
        .unwrap();
    let assessments = vec![CriterionAssessment::new(
        &paper.id,
        "c1",
        CriterionVerdict::NotMet,
        "Adults",
        vec![citation()],
        Some("quote not in paper".into()),
    )];
    let secondary = ScreeningRun {
        cost_usd: None,
        ..screening_run(
            &paper.id,
            ScreenerSlot::Secondary,
            Decision::Exclude,
            assessments,
        )
    };
    let outdated = screening_run(&paper.id, ScreenerSlot::Primary, Decision::Unsure, vec![]);
    let primary = screening_run(&paper.id, ScreenerSlot::Primary, Decision::Include, vec![]);
    for run in [&secondary, &outdated, &primary] {
        store.save_screening_run(run).unwrap();
    }
    drop(store);

    let store = db.open();
    let runs = store.list_screening_runs(&paper.id).unwrap();
    assert_eq!(runs, [primary, secondary]);
    assert_eq!(
        compute_dual_agreement(runs.first(), runs.last()),
        DualAgreementStatus::Disagreed {
            primary: Decision::Include,
            secondary: Decision::Exclude,
        }
    );
    assert_eq!(store.delete_screening_runs(&paper.id).unwrap(), 2);
    assert!(store.list_screening_runs(&paper.id).unwrap().is_empty());
}

#[test]
fn flags_update_in_place_and_delete() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let first = store
        .add_flag(
            &project.id,
            "RCT",
            FlagPolarity::Positive,
            &["randomized".into()],
            true,
        )
        .unwrap();
    let second = Flag {
        id: "flag-2".into(),
        name: "Adults".into(),
        ..first.clone()
    };
    store.upsert_flag(&second).unwrap();
    let renamed = Flag {
        name: "Trial".into(),
        polarity: FlagPolarity::Neutral,
        terms: vec!["trial".into(), "RCT".into()],
        enabled: false,
        ..first
    };
    store.upsert_flag(&renamed).unwrap();
    assert_eq!(
        store.list_flags(&project.id).unwrap(),
        [renamed.clone(), second.clone()]
    );

    assert!(store.delete_flag(&renamed.id).unwrap());
    assert!(!store.delete_flag(&renamed.id).unwrap());
    assert_eq!(store.list_flags(&project.id).unwrap(), [second]);
}

#[test]
fn a_streamed_chat_reply_can_be_saved_repeatedly_and_resolved() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let paper = store
        .add_paper(&project.id, "Smith", "/tmp/s.pdf", 8)
        .unwrap();
    let partial = ChatMessage {
        id: "reply".into(),
        paper_id: paper.id.clone(),
        role: ChatRole::Assistant,
        content: "Table 2".into(),
        citations: vec![],
        decision_proposal: None,
        provider: Some("claude".into()),
        model: None,
        created_at: 5,
    };
    let mut finished = ChatMessage {
        content: "Table 2 separates children.".into(),
        citations: vec![citation()],
        decision_proposal: Some(DecisionChangeProposal {
            suggested_decision: Decision::Include,
            reason: "Pediatric subgroup".into(),
            primary_criterion_id: None,
            status: ProposalStatus::Pending,
        }),
        ..partial.clone()
    };
    store.save_chat_message(&partial).unwrap();
    store.save_chat_message(&finished).unwrap();
    store
        .update_chat_proposal_status("reply", ProposalStatus::Ignored)
        .unwrap();
    drop(store);

    finished.decision_proposal.as_mut().unwrap().status = ProposalStatus::Ignored;
    let store = db.open();
    assert_eq!(store.list_chat_messages(&paper.id).unwrap(), [finished]);
    assert_eq!(
        store.get_paper(&paper.id).unwrap().unwrap().ai_suggestion,
        None
    );
}

#[test]
fn settings_default_then_persist_and_reject_unsafe_limits() {
    let db = Db::new();
    let store = db.open();
    let defaults = store.load_settings().unwrap();
    assert_eq!(defaults.max_concurrency, 2);
    assert!(defaults.send_table_figure_images);
    assert!(defaults.auto_ocr_scanned);
    assert!(defaults.rename_managed_pdfs);
    assert_eq!(defaults.auto_format_pdfs, locus_core::settings::AutoFormatMode::Offline);
    assert_eq!(
        (
            defaults.left_sidebar_width,
            defaults.right_sidebar_width,
            defaults.flags_pane_height,
            defaults.row_density,
            defaults.right_sidebar_collapsed,
            defaults.default_right_tab.as_str(),
        ),
        (264.0, 372.0, 148.0, 0, false, "chat")
    );

    let settings = AppSettings {
        library_folder: Some("/tmp/Locus".into()),
        primary_provider: "codex".into(),
        primary_model: Some("gpt".into()),
        secondary_provider: Some("claude".into()),
        secondary_model: Some("claude-opus".into()),
        openrouter_model: Some("vendor/model".into()),
        local_endpoint: LocalEndpointConfig::Ollama,
        local_schema: 1,
        local_idle_minutes: 5,
        accepted_model_terms: Default::default(),
        local_model: None,
        reasoning_effort: Some("high".into()),
        secondary_reasoning_effort: None,
        max_concurrency: 4,
        session_token_limit: Some(2_000_000),
        daily_cost_limit_usd: Some(7.5),
        theme_mode: ThemePreference::Dark,
        appearance: AppearanceSettings {
            surface: Some("#6E9BD1".into()),
            accent: Some("#2563EB".into()),
            glass: true,
            translucency: 45,
            grain: 20,
            font_family: Some("Georgia".into()),
            custom_font_path: None,
            text_scale_pct: 120,
        },
        show_tooltips: false,
        disable_animations: true,
        rename_managed_pdfs: false,
        auto_format_pdfs: locus_core::settings::AutoFormatMode::Online,
        auto_check_updates: false,
        remember_right_tab: false,
        send_table_figure_images: false,
        auto_ocr_scanned: false,
        last_project_id: Some("p".into()),
        last_paper_id: Some("paper".into()),
        last_tab: "chat".into(),
        left_sidebar_width: 300.0,
        right_sidebar_width: 410.5,
        flags_pane_height: 0.0,
        row_density: 2,
        right_sidebar_collapsed: true,
        default_right_tab: "criteria".into(),
    };
    store.save_settings(&defaults).unwrap();
    store.save_settings(&settings).unwrap();
    for limit in [f64::NAN, f64::INFINITY, -1.0] {
        let bad = AppSettings {
            daily_cost_limit_usd: Some(limit),
            ..defaults.clone()
        };
        assert!(matches!(
            store.save_settings(&bad),
            Err(LocusError::Invalid(_))
        ));
    }
    for bad in [
        AppSettings {
            left_sidebar_width: f32::NAN,
            ..defaults.clone()
        },
        AppSettings {
            flags_pane_height: -1.0,
            ..defaults.clone()
        },
    ] {
        assert!(matches!(
            store.save_settings(&bad),
            Err(LocusError::Invalid(_))
        ));
    }
    let stalled = AppSettings {
        max_concurrency: 0,
        ..defaults.clone()
    };
    assert!(matches!(
        store.save_settings(&stalled),
        Err(LocusError::Invalid(_))
    ));
    drop(store);
    assert_eq!(db.open().load_settings().unwrap(), settings);
}

#[test]
fn reasoning_effort_round_trips_in_lowercase_and_rejects_unknown_levels() {
    let db = Db::new();
    let store = db.open();
    assert_eq!(store.load_settings().unwrap().reasoning_effort, None);
    let with = |effort: Option<&str>| AppSettings {
        reasoning_effort: effort.map(String::from),
        ..AppSettings::default()
    };

    for (given, saved) in [
        (Some("low"), Some("low")),
        (Some("Medium"), Some("medium")),
        (Some("HIGH"), Some("high")),
        (Some("MAX"), Some("max")),
        (None, None),
    ] {
        store.save_settings(&with(given)).unwrap();
        assert_eq!(db.open().load_settings().unwrap(), with(saved));
    }

    store.save_settings(&with(Some("low"))).unwrap();
    for bad in ["", "xhigh", "extreme", "high "] {
        assert!(matches!(
            store.save_settings(&with(Some(bad))),
            Err(LocusError::Invalid(_))
        ));
    }
    assert_eq!(store.load_settings().unwrap(), with(Some("low")));
}

#[test]
fn settings_saved_by_an_older_version_load_with_defaults_for_new_fields() {
    let db = Db::new();
    drop(db.open());
    Connection::open(&db.path)
        .unwrap()
        .execute(
            "INSERT INTO app_settings VALUES (1, '{\"maxConcurrency\": 6}', 1)",
            [],
        )
        .unwrap();
    assert_eq!(
        db.open().load_settings().unwrap(),
        AppSettings {
            max_concurrency: 6,
            ..AppSettings::default()
        }
    );
    Connection::open(&db.path)
        .unwrap()
        .execute(
            "UPDATE app_settings SET settings_json = '{\"renameManagedPdfs\": false, \"autoFormatPdfs\": \"off\"}' WHERE id = 1",
            [],
        )
        .unwrap();
    let explicit = db.open().load_settings().unwrap();
    assert!(!explicit.rename_managed_pdfs);
    assert_eq!(
        explicit.auto_format_pdfs,
        locus_core::settings::AutoFormatMode::Off
    );
}

#[test]
fn one_corrupt_setting_keeps_the_other_saved_fields() {
    let db = Db::new();
    drop(db.open());
    Connection::open(&db.path)
        .unwrap()
        .execute(
            "INSERT INTO app_settings VALUES (1, '{\"themeMode\": \"ultraviolet\", \"maxConcurrency\": 5, \"showTooltips\": false}', 1)",
            [],
        )
        .unwrap();
    let loaded = db.open().load_settings().unwrap();
    assert_eq!(loaded.theme_mode, ThemePreference::System);
    assert_eq!(loaded.max_concurrency, 5);
    assert!(!loaded.show_tooltips);
}

#[test]
fn usage_summary_respects_the_start_time_and_reports_unpriced_calls() {
    let db = Db::new();
    let store = db.open();
    assert_eq!(store.summarize_usage(None).unwrap().totals.call_count, 0);
    for record in [
        usage("old", "claude", Some(4.0), 999),
        usage("a", "openrouter", Some(0.25), 1_000),
        usage("b", "openrouter", Some(0.5), 2_000),
        usage("c", "codex", None, 3_000),
        usage("c", "codex", None, 3_000),
    ] {
        store.record_usage(&record).unwrap();
    }

    let all = store.summarize_usage(None).unwrap();
    assert_eq!(all.totals.call_count, 4);
    assert_eq!(all.totals.cost_usd, 4.75);

    let recent = store.summarize_usage(Some(1_000)).unwrap();
    assert_eq!(recent.totals.call_count, 3);
    assert_eq!(recent.totals.total_tokens(), 330);
    assert_eq!(recent.totals.cost_usd, 0.75);
    assert_eq!(recent.totals.unpriced_call_count, 1);
    assert_eq!(recent.totals.duration_ms, 15);
    let providers: Vec<_> = recent
        .by_provider
        .iter()
        .map(|p| (p.provider.as_str(), p.totals.call_count))
        .collect();
    assert_eq!(providers, [("codex", 1), ("openrouter", 2)]);
}

#[test]
fn deleting_removes_everything_below_except_usage() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let criteria = store
        .replace_criteria(&project.id, &[inclusion("Population")])
        .unwrap();
    store
        .add_flag(&project.id, "RCT", FlagPolarity::Positive, &[], true)
        .unwrap();
    let papers: Vec<_> = ["A", "B"]
        .iter()
        .map(|t| {
            let paper = store.add_paper(&project.id, t, "/tmp/x.pdf", 1).unwrap();
            store
                .upsert_assessment(
                    &paper.id,
                    &criteria[0].id,
                    CriterionVerdict::Met,
                    "",
                    &[],
                    true,
                    None,
                )
                .unwrap();
            store
                .add_chat_message(&paper.id, ChatRole::User, "Hi", &[], None, None, None)
                .unwrap();
            let run = ScreeningRun {
                id: format!("run-{t}"),
                ..screening_run(&paper.id, ScreenerSlot::Primary, Decision::Include, vec![])
            };
            store.save_screening_run(&run).unwrap();
            store
                .save_paper_ocr_page(&paper.id, 0, &stored(&[ocr_word("Scan", 0.1, 0.1, 0.1)]))
                .unwrap();
            let record = UsageRecord {
                project_id: Some(project.id.clone()),
                paper_id: Some(paper.id.clone()),
                ..usage(t, "claude", Some(1.0), 1)
            };
            store.record_usage(&record).unwrap();
            paper
        })
        .collect();

    let count = |table: &str| -> i64 {
        Connection::open(&db.path)
            .unwrap()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    let per_paper = [
        "criterion_assessments",
        "chat_messages",
        "screening_runs",
        "paper_ocr_pages",
    ];

    assert!(store.delete_paper(&papers[0].id).unwrap());
    assert!(!store.delete_paper(&papers[0].id).unwrap());
    for table in per_paper {
        assert_eq!(count(table), 1, "{table}");
    }

    assert!(store.delete_project(&project.id).unwrap());
    for table in per_paper.iter().chain(&["papers", "criteria", "flags"]) {
        assert_eq!(count(table), 0, "{table}");
    }
    assert_eq!(store.summarize_usage(None).unwrap().totals.cost_usd, 2.0);
}

#[test]
fn ocr_pages_survive_reopening_and_still_locate_quotes() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let paper = store
        .add_paper(&project.id, "Scan", "/tmp/s.pdf", 12)
        .unwrap();
    let words = vec![
        ocr_word("Pediatric", 0.1, 0.2, 0.123_456_79),
        ocr_word("\"naïve\"", 1.0 / 3.0, 0.2, 0.1),
        ocr_word("inpatients", 0.1, 0.6, 0.14),
    ];
    let pages = [
        (10, stored(&words)),
        (2, stored(&[ocr_word("Methods", 0.7, 0.05, 0.1)])),
        (3, vec![]),
    ];
    store.save_paper_ocr_pages(&paper.id, &pages).unwrap();
    drop(store);

    let mut loaded = db.open().load_paper_ocr_pages(&paper.id).unwrap();
    assert_eq!(
        loaded,
        [pages[1].clone(), pages[2].clone(), pages[0].clone()]
    );
    let restored: Vec<OcrWord> = loaded.remove(2).1.into_iter().map(Into::into).collect();
    assert_eq!(restored, words);

    let text = PageText::from_ocr_words(restored);
    let rects = text.locate("inpatients", 0);
    assert_eq!(rects.len(), 1);
    for (actual, expected) in [
        (rects[0].x, 0.1),
        (rects[0].y, 0.6),
        (rects[0].w, 0.14),
        (rects[0].h, 0.025),
    ] {
        assert!((actual - expected).abs() < 1e-4, "{:?}", rects[0]);
    }
    assert!(text.locate("outpatients", 0).is_empty());
}

#[test]
fn saving_ocr_replaces_one_page_or_the_whole_paper_or_changes_nothing() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let paper = store.add_paper(&project.id, "A", "/tmp/a.pdf", 3).unwrap();
    let other = store.add_paper(&project.id, "B", "/tmp/b.pdf", 3).unwrap();
    let page = |text: &str| stored(&[ocr_word(text, 0.1, 0.1, 0.1)]);
    store
        .save_paper_ocr_pages(&paper.id, &[(0, page("zero")), (1, page("one"))])
        .unwrap();
    store
        .save_paper_ocr_page(&other.id, 0, &page("other"))
        .unwrap();

    store
        .save_paper_ocr_page(&paper.id, 1, &page("redone"))
        .unwrap();
    let kept = [(0, page("zero")), (1, page("redone"))];
    assert_eq!(store.load_paper_ocr_pages(&paper.id).unwrap(), kept);

    let unreadable = stored(&[ocr_word("bad", f32::NAN, 0.1, 0.1)]);
    assert!(matches!(
        store.save_paper_ocr_pages(&paper.id, &[(5, page("five")), (6, unreadable)]),
        Err(LocusError::Invalid(_))
    ));
    assert_eq!(store.load_paper_ocr_pages(&paper.id).unwrap(), kept);

    store
        .save_paper_ocr_pages(&paper.id, &[(2, page("two"))])
        .unwrap();
    assert_eq!(
        store.load_paper_ocr_pages(&paper.id).unwrap(),
        [(2, page("two"))]
    );

    store.delete_paper_ocr_pages(&paper.id).unwrap();
    assert!(store.load_paper_ocr_pages(&paper.id).unwrap().is_empty());
    assert_eq!(
        store.load_paper_ocr_pages(&other.id).unwrap(),
        [(0, page("other"))]
    );
    assert!(store.save_paper_ocr_page("missing", 0, &page("x")).is_err());
}

#[test]
fn paper_metadata_updates_only_the_given_fields() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("P", "").unwrap();
    let id = store
        .add_paper(&project.id, "scan_001.pdf", "/tmp/s.pdf", 0)
        .unwrap()
        .id;
    store
        .set_ai_suggestion(&id, Decision::Include, "Fits", Some("c1"))
        .unwrap();
    store
        .set_user_decision(&id, Decision::Exclude.into(), Some("c2"), Some("Adults"))
        .unwrap();
    let mut expected = store.get_paper(&id).unwrap().unwrap();

    for (title, page_count) in [
        (None, Some(14)),
        (Some(" Smith 2021 "), None),
        (Some("Smith 2022"), Some(15)),
        (None, None),
    ] {
        store.update_paper_metadata(&id, title, page_count).unwrap();
        if let Some(title) = title {
            expected.title = title.trim().into();
        }
        expected.page_count = page_count.unwrap_or(expected.page_count);
        let saved = db.open().get_paper(&id).unwrap().unwrap();
        assert!(saved.updated_at >= expected.updated_at);
        expected.updated_at = saved.updated_at;
        assert_eq!(saved, expected);
    }
    assert!(matches!(
        store.update_paper_metadata("missing", Some("x"), None),
        Err(LocusError::NotFound { .. })
    ));
}

#[test]
fn a_reviewlens_file_imports_into_a_database_that_reopens() {
    let db = Db::new();
    let json_path = db._dir.path().join("projects.json");
    std::fs::write(
        &json_path,
        r#"{
            "schemaVersion": 1,
            "selectedProjectID": "P1",
            "projects": [{
                "id": "P1",
                "name": "Pediatric Hospital Medicine",
                "templateProtocol": "Include general pediatric inpatient units.",
                "flags": [{
                    "id": "F1", "name": "NICU", "polarity": "negative", "term": "NICU",
                    "matchMode": "phrase", "seedTerms": ["neonatal ICU", "nicu"],
                    "expandedTerms": ["neonatal unit"], "isEnabled": false
                }],
                "pdfIDs": ["D1", "D2"]
            }],
            "pdfs": [
                {"id": "D1", "projectID": "P1", "displayName": "First.pdf",
                 "originalFilePath": "/papers/first.pdf", "pageCount": 12},
                {"id": "D2", "projectID": "P1", "displayName": "Second.pdf",
                 "originalFilePath": "/papers/second.pdf", "pageCount": 3},
                {"id": "D3", "projectID": "gone", "displayName": "Orphan.pdf",
                 "originalFilePath": "/papers/orphan.pdf"}
            ]
        }"#,
    )
    .unwrap();

    let summary = import_reviewlens_projects_json(&json_path, &db.open()).unwrap();
    assert_eq!(
        (
            summary.projects_imported,
            summary.flags_imported,
            summary.papers_imported
        ),
        (1, 1, 2)
    );

    let store = db.open();
    let projects = store.list_projects().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(
        projects[0].protocol_text,
        "Include general pediatric inpatient units."
    );
    let flags = store.list_flags(&projects[0].id).unwrap();
    assert_eq!(flags[0].polarity, FlagPolarity::Negative);
    assert_eq!(flags[0].terms, ["NICU", "neonatal ICU", "neonatal unit"]);
    assert!(!flags[0].enabled);
    let papers: Vec<_> = store
        .list_papers(&projects[0].id)
        .unwrap()
        .into_iter()
        .map(|p| (p.title, p.file_path, p.page_count))
        .collect();
    assert_eq!(
        papers,
        [
            ("First.pdf".into(), "/papers/first.pdf".into(), 12),
            ("Second.pdf".into(), "/papers/second.pdf".into(), 3),
        ]
    );
}

#[cfg(unix)]
#[test]
fn database_files_are_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let db = Db::new();
    let store = db.open();
    store.create_project("P", "").unwrap();
    let files: Vec<_> = std::fs::read_dir(db.path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap())
        .collect();
    assert!(files.iter().any(|f| f.file_name() == "locus.db-wal"));
    for file in files {
        let mode = file.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{:?}", file.file_name());
    }
}

#[test]
fn default_database_path_is_an_absolute_locus_file() {
    let path = LocusStore::default_db_path();
    assert!(path.is_absolute());
    assert!(path.ends_with("Locus/locus.db") || path.ends_with("locus/locus.db"));
}

#[test]
fn malformed_saved_appearance_and_limits_sanitize_safely_on_load() {
    let db = Db::new();
    let store = db.open();
    let conn = rusqlite::Connection::open(&db.path).unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO app_settings (id, settings_json, updated_at) VALUES (1, ?1, 0)",
        [r##"{"maxConcurrency":0,"dailyCostLimitUsd":-5.0,"appearance":{"surface":"aéabc","accent":"#GGGGGG","grain":250,"translucency":199,"glass":true}}"##],
    )
    .unwrap();
    let loaded = store.load_settings().unwrap();
    assert_eq!(loaded.max_concurrency, 2);
    assert_eq!(loaded.daily_cost_limit_usd, None);
    assert_eq!(loaded.appearance.surface, None);
    assert_eq!(loaded.appearance.accent, None);
    assert_eq!(loaded.appearance.grain, 100);
    assert_eq!(loaded.appearance.translucency, 100);
    // Saving back must succeed without error!
    store.save_settings(&loaded).unwrap();
}

#[test]
fn one_of_criteria_options_and_matched_options_persist_across_reopen() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("Global Child Health", "").unwrap();
    let created = store
        .replace_criteria_with_options(
            &project.id,
            &[
                (
                    "Country income".into(),
                    "World Bank income group".into(),
                    CriterionKind::OneOf,
                    vec![" LMIC ".into(), "lmic".into(), "HIC".into(), " ".into()],
                    true,
                ),
                (
                    "Disease".into(),
                    "Diarrhea includes inflamed bowels".into(),
                    CriterionKind::OneOf,
                    vec!["Diarrhea".into(), "Pneumonia".into()],
                    true,
                ),
            ],
        )
        .unwrap();
    assert_eq!(created[0].options, ["LMIC", "HIC"]);

    let paper = store
        .add_paper(&project.id, "Osei 2025", "/tmp/osei.pdf", 6)
        .unwrap();
    let assessments = vec![
        CriterionAssessment::new(
            &paper.id,
            &created[0].id,
            CriterionVerdict::Met,
            "Conducted in Ghana",
            vec![citation()],
            None,
        )
        .with_matched_option(Some("LMIC".into())),
        CriterionAssessment::new(
            &paper.id,
            &created[1].id,
            CriterionVerdict::Met,
            "Acute watery diarrhea",
            vec![],
            None,
        )
        .with_matched_option(Some("Diarrhea".into())),
    ];
    store
        .update_paper_ai_result(&paper.id, Decision::Include, "Matches both", None, &assessments)
        .unwrap();
    let run = screening_run(
        &paper.id,
        ScreenerSlot::Primary,
        Decision::Include,
        assessments.clone(),
    );
    store.save_screening_run(&run).unwrap();

    // Update options via both update_criterion and set_criterion_options.
    let mut updated_disease = created[1].clone();
    updated_disease.options.push("Malaria".into());
    store.update_criterion(&updated_disease).unwrap();
    store
        .set_criterion_options(
            &created[0].id,
            &["Low- or middle-income country".into(), "High-income country".into()],
        )
        .unwrap();
    drop(store);

    let store = db.open();
    let criteria = store.list_criteria(&project.id).unwrap();
    assert_eq!(criteria[0].kind, CriterionKind::OneOf);
    assert_eq!(
        criteria[0].options,
        ["Low- or middle-income country", "High-income country"]
    );
    assert_eq!(criteria[1].options, ["Diarrhea", "Pneumonia", "Malaria"]);

    let reloaded_assessments = store.list_assessments(&paper.id).unwrap();
    assert_eq!(reloaded_assessments, assessments);
    let reloaded_runs = store.list_screening_runs(&paper.id).unwrap();
    assert_eq!(reloaded_runs[0].assessments, assessments);
}

#[test]
fn bibliography_saves_and_managed_pdf_rename_avoids_collisions_and_unmanaged_files() {
    let db = Db::new();
    let store = db.open();
    let dir = TempDir::new().unwrap();
    let folder = dir.path().join("project");
    let external = dir.path().join("outside");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&external).unwrap();

    let project = store.create_project("Review", "").unwrap();
    let src = folder.join("12345.pdf");
    let taken = folder.join("Smith – Trial.pdf");
    let outside = external.join("external.pdf");
    std::fs::write(&src, b"pdf-one").unwrap();
    std::fs::write(&taken, b"existing").unwrap();
    std::fs::write(&outside, b"outside").unwrap();

    let mut managed = store
        .add_paper(&project.id, "12345", &src.display().to_string(), 2)
        .unwrap();
    let mut unmanaged = store
        .add_paper(&project.id, "external", &outside.display().to_string(), 1)
        .unwrap();

    managed.authors = Some("Anne Smith".into());
    managed.authors_year = Some("Smith, 2024".into());
    managed.full_title = Some("School air quality".into());
    managed.journal = Some("Lancet".into());
    managed.published_date = Some("2024-03-09".into());
    store.save_bibliography(&managed).unwrap();

    let renamed = store
        .rename_managed_pdf(&mut managed, &folder, "Smith – Trial")
        .unwrap();
    assert!(renamed);
    assert_eq!(managed.original_file_name.as_deref(), Some("12345.pdf"));
    let expected = folder.join("Smith – Trial (2).pdf");
    assert_eq!(managed.file_path, expected.display().to_string());
    assert!(expected.exists());
    assert!(!src.exists());
    assert_eq!(std::fs::read(&taken).unwrap(), b"existing");

    // Unmanaged PDFs outside the project folder are never touched.
    assert!(!store
        .rename_managed_pdf(&mut unmanaged, &folder, "Other")
        .unwrap());
    assert!(outside.exists());

    // Reload from disk and verify bibliography + original_file_name persisted.
    drop(store);
    let reloaded = db
        .open()
        .list_papers(&project.id)
        .unwrap()
        .into_iter()
        .find(|p| p.id == managed.id)
        .unwrap();
    assert_eq!(reloaded.authors.as_deref(), Some("Anne Smith"));
    assert_eq!(reloaded.journal.as_deref(), Some("Lancet"));
    assert_eq!(reloaded.published_date.as_deref(), Some("2024-03-09"));
    assert_eq!(reloaded.original_file_name.as_deref(), Some("12345.pdf"));
    assert_eq!(reloaded.file_path, expected.display().to_string());
}

#[test]
fn rolling_backup_snapshots_idempotently_prunes_old_files_and_skips_memory() {
    let mem = LocusStore::open_in_memory().unwrap();
    assert_eq!(mem.backup_dir(), None);
    assert_eq!(mem.list_backups().unwrap(), Vec::<PathBuf>::new());
    assert_eq!(mem.create_rolling_backup(DEFAULT_MAX_BACKUPS).unwrap(), None);

    let db = Db::new();
    let store = db.open();
    let project = store.create_project("Cardiology Trial", "Include RCTs").unwrap();
    let paper = store
        .add_paper(&project.id, "Lindholm 2024", "/tmp/lindholm.pdf", 12)
        .unwrap();
    store
        .set_user_decision(&paper.id, Some(Decision::Include), None, Some("Confirmed"))
        .unwrap();

    let backup_dir = store.backup_dir().unwrap();
    assert_eq!(backup_dir, db.path.parent().unwrap().join("backups"));
    std::fs::create_dir_all(&backup_dir).unwrap();

    // Seed older backups plus an unrelated file that must not be touched.
    for day in ["2020-01-01", "2020-01-02", "2020-01-03"] {
        std::fs::write(backup_dir.join(format!("locus-{day}.db")), b"old").unwrap();
    }
    let unrelated = backup_dir.join("notes.txt");
    std::fs::write(&unrelated, b"keep me").unwrap();

    let first = store.create_rolling_backup_detailed(2).unwrap().unwrap();
    assert!(first.path.exists());
    assert_eq!(first.pruned, 2);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&first.path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Snapshot is a readable SQLite database with the committed data.
    let restored = LocusStore::open(&first.path).unwrap();
    assert_eq!(restored.list_projects().unwrap().len(), 1);
    let restored_papers = restored.list_papers(&project.id).unwrap();
    assert_eq!(restored_papers.len(), 1);
    assert_eq!(restored_papers[0].user_decision, Some(Decision::Include));

    let backups = store.list_backups().unwrap();
    assert_eq!(backups.len(), 2);
    assert_eq!(backups[0], first.path);
    assert!(backups[1].ends_with("locus-2020-01-03.db"));
    assert!(unrelated.exists());

    // Calling again on the same day is idempotent.
    let modified_before = std::fs::metadata(&first.path).unwrap().modified().unwrap();
    assert_eq!(store.create_rolling_backup(2).unwrap(), None);
    let modified_after = std::fs::metadata(&first.path).unwrap().modified().unwrap();
    assert_eq!(modified_before, modified_after);
}

#[test]
fn redacted_diagnostic_report_includes_aggregates_and_excludes_all_sensitive_data() {
    let db = Db::new();
    let store = db.open();

    let secret_project = "SECRET_PROJECT_ALPHA_99";
    let secret_protocol = "SECRET_PROTOCOL_TEXT_88";
    let secret_paper_title = "SECRET_PAPER_TITLE_77";
    let secret_note = "SECRET_REVIEWER_NOTE_66";
    let secret_library_path = "/Users/researcher/PrivateLibraryXYZ";
    let secret_paper_path = "/Users/researcher/PrivateLibraryXYZ/confidential.pdf";
    let secret_font_path = "/Users/researcher/Fonts/secret.ttf";
    let secret_provider = "sk-ant-api03-LEAKEDKEY";

    let project = store.create_project(secret_project, secret_protocol).unwrap();
    let paper = store
        .add_paper(&project.id, secret_paper_title, secret_paper_path, 4)
        .unwrap();
    store
        .set_user_decision(&paper.id, Some(Decision::Exclude), None, Some(secret_note))
        .unwrap();
    store
        .save_paper_ocr_page(&paper.id, 0, &stored(&[ocr_word("SECRET_OCR_WORD", 0.1, 0.1, 0.1)]))
        .unwrap();
    store
        .save_paper_ocr_page(&paper.id, 1, &stored(&[ocr_word("SECRET_OCR_WORD_2", 0.1, 0.1, 0.1)]))
        .unwrap();

    store
        .save_settings(&AppSettings {
            library_folder: Some(secret_library_path.into()),
            primary_provider: secret_provider.into(),
            secondary_provider: Some("codex".into()),
            max_concurrency: 3,
            theme_mode: ThemePreference::Dark,
            auto_ocr_scanned: false,
            send_table_figure_images: true,
            auto_check_updates: false,
            rename_managed_pdfs: true,
            auto_format_pdfs: locus_core::settings::AutoFormatMode::Online,
            appearance: AppearanceSettings {
                glass: true,
                custom_font_path: Some(secret_font_path.into()),
                ..AppearanceSettings::default()
            },
            ..AppSettings::default()
        })
        .unwrap();
    store.create_rolling_backup(DEFAULT_MAX_BACKUPS).unwrap();

    let summary = collect_diagnostic_summary("1.4.2", &store).unwrap();
    assert_eq!(summary.app_version, "1.4.2");
    assert_eq!(summary.project_count, 1);
    assert_eq!(summary.paper_count, 1);
    assert_eq!(summary.ocr_cached_page_count, 2);
    assert_eq!(summary.backup_count, 1);
    assert_eq!(summary.settings.theme_mode, ThemePreference::Dark);
    assert!(summary.settings.glass);
    assert_eq!(summary.settings.max_concurrency, 3);
    assert!(!summary.settings.auto_ocr_scanned);
    assert!(summary.settings.send_table_figure_images);
    assert!(!summary.settings.auto_check_updates);
    assert!(summary.settings.rename_managed_pdfs);
    assert_eq!(
        summary.settings.auto_format_pdfs,
        locus_core::settings::AutoFormatMode::Online
    );
    assert_eq!(summary.settings.primary_provider, "custom");
    assert!(summary.settings.secondary_provider_configured);
    assert!(summary.settings.library_folder_configured);

    let report = build_redacted_diagnostic_report("1.4.2", &store).unwrap();
    assert!(report.contains("App version: 1.4.2"));
    assert!(report.contains("Projects: 1"));
    assert!(report.contains("Papers: 1"));
    assert!(report.contains("OCR cached pages: 2"));
    assert!(report.contains("Backups: 1"));
    assert!(report.contains("library_folder_configured: true"));
    assert!(report.contains("secondary_provider_configured: true"));
    assert!(report.contains("primary_provider: custom"));
    assert!(report.contains("auto_format_pdfs: online"));

    for forbidden in [
        secret_project,
        secret_protocol,
        secret_paper_title,
        secret_note,
        secret_library_path,
        secret_paper_path,
        secret_font_path,
        secret_provider,
        "SECRET_OCR_WORD",
        &db.path.display().to_string(),
    ] {
        assert!(
            !report.contains(forbidden),
            "diagnostic report leaked forbidden text: {forbidden}"
        );
    }
}

#[test]
fn pre_migration_backup_schema_version_corruption_detection_and_restore() {
    assert_eq!(DEFAULT_MAX_BACKUPS, 30);

    let db = Db::new();
    let db_dir = db.path.parent().unwrap();
    std::fs::create_dir_all(db_dir).unwrap();
    // Create a legacy DB at PRAGMA user_version = 0.
    Connection::open(&db.path)
        .unwrap()
        .execute_batch(FIRST_RELEASE_SCHEMA)
        .unwrap();

    let store = db.open();
    // Pre-migration backup was created automatically before migrating v0 -> CURRENT_SCHEMA_VERSION.
    let backups = locus_core::list_backups(db_dir).unwrap();
    assert!(
        backups.iter().any(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("locus-pre-migration-v0-") && n.ends_with(".db"))
        }),
        "expected pre-migration backup in {backups:?}"
    );
    let schema_ver: i64 = store
        .list_projects()
        .map(|_| collect_diagnostic_summary("0.1.0", &store).unwrap().schema_version)
        .unwrap();
    assert_eq!(schema_ver, locus_core::CURRENT_SCHEMA_VERSION);

    // Hide-AI-until-decided and decision_updated_at persist cleanly.
    let p = store.create_project("Blinded", "").unwrap();
    assert!(!p.hide_ai_until_decided);
    store.set_project_hide_ai_until_decided(&p.id, true).unwrap();
    assert!(store.get_project(&p.id).unwrap().unwrap().hide_ai_until_decided);

    let paper = store.add_paper(&p.id, "Study", "/tmp/s.pdf", 3).unwrap();
    assert_eq!(paper.decision_updated_at, None);
    store
        .set_user_decision(&paper.id, Some(Decision::Include), None, Some("first note"))
        .unwrap();
    let after_decide = store.get_paper(&paper.id).unwrap().unwrap();
    let ts1 = after_decide.decision_updated_at.clone().unwrap();
    // Note-only change must NOT alter decision_updated_at.
    store
        .set_user_decision(&paper.id, Some(Decision::Include), None, Some("second note"))
        .unwrap();
    assert_eq!(
        store.get_paper(&paper.id).unwrap().unwrap().decision_updated_at.as_deref(),
        Some(ts1.as_str())
    );

    // Create a valid snapshot of the post-migration state, then corrupt the live DB file.
    let backup_path = store
        .create_rolling_backup(DEFAULT_MAX_BACKUPS)
        .unwrap()
        .unwrap();
    drop(store);

    std::fs::write(&db.path, b"this is definitely not a valid sqlite database").unwrap();
    let err = LocusStore::open(&db.path).err().expect("corrupt DB must fail to open");
    assert!(
        locus_core::is_corrupt_db_error(&err),
        "expected corrupt DB error, got: {err}"
    );

    // Restore from the valid backup and verify all data is back.
    locus_core::restore_backup(&backup_path, &db.path).unwrap();
    let recovered = db.open();
    assert!(recovered.get_project(&p.id).unwrap().unwrap().hide_ai_until_decided);
    assert_eq!(
        recovered.get_paper(&paper.id).unwrap().unwrap().user_decision,
        Some(Decision::Include)
    );
}

#[test]
fn criterion_deletion_with_reassignment_and_clearing_never_falls_back_to_ai() {
    let store = LocusStore::open_in_memory().unwrap();
    let project = store.create_project("Review", "").unwrap();
    let c_ai = store
        .add_criterion(&project.id, "AI Failed", "", CriterionKind::Inclusion, true)
        .unwrap();
    let c_old = store
        .add_criterion(&project.id, "Old Reason", "", CriterionKind::Inclusion, true)
        .unwrap();
    let c_new = store
        .add_criterion(&project.id, "New Reason", "", CriterionKind::Inclusion, true)
        .unwrap();
    let c_clear = store
        .add_criterion(&project.id, "Cleared Reason", "", CriterionKind::Inclusion, true)
        .unwrap();

    let p1 = store.add_paper(&project.id, "P1", "/tmp/p1.pdf", 2).unwrap();
    let p2 = store.add_paper(&project.id, "P2", "/tmp/p2.pdf", 2).unwrap();
    for p in [&p1, &p2] {
        let a = CriterionAssessment::new(&p.id, &c_ai.id, CriterionVerdict::NotMet, "", vec![], None);
        store
            .update_paper_ai_result(&p.id, Decision::Exclude, "AI reason", Some(&c_ai.id), &[a])
            .unwrap();
    }
    store
        .set_user_decision(&p1.id, Some(Decision::Exclude), Some(&c_old.id), None)
        .unwrap();
    store
        .set_user_decision(&p2.id, Some(Decision::Exclude), Some(&c_clear.id), None)
        .unwrap();

    assert_eq!(store.count_papers_excluded_by_criterion(&c_old.id).unwrap(), 1);
    let reassigned = store
        .delete_criterion_with_reassignment(&c_old.id, Some(&c_new.id))
        .unwrap();
    assert_eq!(reassigned, 1);
    let p1_after = store.get_paper(&p1.id).unwrap().unwrap();
    assert_eq!(
        p1_after.user_exclusion_criterion_id.as_deref(),
        Some(c_new.id.as_str())
    );
    assert!(!p1_after.exclusion_reason_cleared);

    // Clearing to None must mark exclusion_reason_cleared = true and NEVER fall back to c_ai.
    let cleared = store
        .delete_criterion_with_reassignment(&c_clear.id, None)
        .unwrap();
    assert_eq!(cleared, 1);
    let p2_after = store.get_paper(&p2.id).unwrap().unwrap();
    assert_eq!(p2_after.user_exclusion_criterion_id, None);
    assert!(p2_after.exclusion_reason_cleared);

    let criteria = store.list_criteria(&project.id).unwrap();
    let p2_assessments = store.list_assessments(&p2.id).unwrap();
    assert_eq!(
        locus_core::primary_exclusion_reason(&criteria, &p2_assessments, &p2_after),
        None
    );

    let prisma = locus_core::compute_prisma_summary(
        &criteria,
        &[p1_after, p2_after],
        &std::collections::HashMap::from([(p2.id.clone(), p2_assessments)]),
    );
    assert_eq!(prisma.excluded, 2);
    assert!(
        prisma
            .exclusion_reasons
            .iter()
            .any(|r| r.reason == "New Reason" && r.count == 1)
    );
    assert!(
        prisma
            .exclusion_reasons
            .iter()
            .any(|r| r.reason == "Unspecified reason" && r.count == 1)
    );
    assert!(!prisma.exclusion_reasons.iter().any(|r| r.reason == "AI Failed"));
}

#[test]
fn covidence_200_paper_round_trip_integrity() {
    use std::collections::HashMap;
    use locus_core::{
        compute_prisma_summary, export_decisions_csv, export_evidence_csv, export_project_bibtex,
        export_project_ris, match_records_to_pdf_folder, parse_covidence_csv, ExportPaperFilter,
    };

    let db = Db::new();
    let store = db.open();
    let project = store
        .create_project("Opus 200-Paper Review", "Include human RCTs.")
        .unwrap();

    // Protocol criteria including an Exclusion criterion.
    let c_rct = store
        .add_criterion(&project.id, "Human RCT", "Randomized human trial", CriterionKind::Inclusion, true)
        .unwrap();
    let c_animal = store
        .add_criterion(&project.id, "Animal study", "Exclude animal-only studies", CriterionKind::Exclusion, true)
        .unwrap();
    let c_old = store
        .add_criterion(&project.id, "Wrong dose", "Old criterion to reassign", CriterionKind::Inclusion, true)
        .unwrap();
    let c_new = store
        .add_criterion(&project.id, "Wrong intervention", "Replacement criterion", CriterionKind::Inclusion, true)
        .unwrap();
    let c_drop = store
        .add_criterion(&project.id, "Drop to unspecified", "Will be cleared", CriterionKind::Inclusion, true)
        .unwrap();

    // Build a 200-row Covidence CSV with DOIs, Covidence IDs, full authors, journals, abstracts, notes.
    let mut csv_input = String::from(
        "Title,Authors,Published Year,Journal,DOI,Covidence #,Abstract,Notes\n",
    );
    for i in 1..=200 {
        csv_input.push_str(&format!(
            "\"Trial study number {i}\",\"Alpha{i}, Alice; Beta{i}, Bob; Gamma{i}, Carol\",2023,\"Journal {i}\",\"10.1000/study.{i}\",\"#{i}\",\"Abstract text for study {i}.\",\"Private note {i}\"\n"
        ));
    }

    let mut records = parse_covidence_csv(&csv_input).unwrap();
    assert_eq!(records.len(), 200);

    // Create 180 PDFs matching via Covidence ID prefix (leaving 20 unretrieved).
    let pdf_dir = tempfile::tempdir().unwrap();
    for i in 1..=180 {
        std::fs::write(pdf_dir.path().join(format!("{i}_study.pdf")), b"%PDF-1.4").unwrap();
    }
    let matched = match_records_to_pdf_folder(&mut records, pdf_dir.path()).unwrap();
    assert_eq!(matched, 180);

    // Import and assert 200 total papers (NOT 380!), 180 linked, 20 unlinked.
    let import_summary = store.import_covidence_records(&project.id, &records).unwrap();
    assert_eq!(import_summary.added_paper_ids.len(), 200);
    assert_eq!(import_summary.added_without_pdf, 20);
    let papers = store.list_papers(&project.id).unwrap();
    assert_eq!(papers.len(), 200);
    assert_eq!(papers.iter().filter(|p| !p.file_path.is_empty()).count(), 180);
    assert_eq!(papers.iter().filter(|p| p.file_path.is_empty()).count(), 20);

    // Re-importing the exact same CSV adds zero duplicates.
    let reimport = store.import_covidence_records(&project.id, &records).unwrap();
    assert!(reimport.added_paper_ids.is_empty());
    assert_eq!(store.list_papers(&project.id).unwrap().len(), 200);

    // Verify lossless bibliographic metadata on a sample paper.
    let sample = papers.iter().find(|p| p.covidence_id.as_deref() == Some("1")).unwrap();
    assert_eq!(sample.doi.as_deref(), Some("10.1000/study.1"));
    assert_eq!(sample.authors.as_deref(), Some("Alpha1, Alice; Beta1, Bob; Gamma1, Carol"));
    assert_eq!(sample.journal.as_deref(), Some("Journal 1"));
    assert_eq!(sample.abstract_text.as_deref(), Some("Abstract text for study 1."));
    assert_eq!(sample.user_note.as_deref(), Some("Private note 1"));

    // Screen first 60 retrieved papers with dual AI runs and record human decisions.
    // 1..=20: Include (exclusion criterion Met => "Does not apply")
    // 21..=35: Exclude on c_animal (NotMet => "Applies")
    // 36..=45: Exclude on c_old (will be reassigned to c_new)
    // 46..=55: Exclude on c_drop (will be cleared to Unspecified reason; AI also failed c_rct!)
    // 56..=60: Unsure
    // 61..=180: Retrieved, undecided (pending)
    // 181..=200: No PDF, undecided (reports_not_retrieved)
    for (idx, p) in papers.iter().enumerate().take(60) {
        let num = idx + 1;
        let is_animal = (21..=35).contains(&num);
        let a_rct = CriterionAssessment::new(
            &p.id,
            &c_rct.id,
            if (46..=55).contains(&num) { CriterionVerdict::NotMet } else { CriterionVerdict::Met },
            "RCT check",
            vec![citation()],
            None,
        );
        let a_animal = CriterionAssessment::new(
            &p.id,
            &c_animal.id,
            if is_animal { CriterionVerdict::NotMet } else { CriterionVerdict::Met },
            if is_animal { "Mouse cohort" } else { "Human cohort" },
            vec![citation()],
            None,
        );
        let ai_decision = if is_animal || (46..=55).contains(&num) {
            Decision::Exclude
        } else {
            Decision::Include
        };
        store
            .update_paper_ai_result(
                &p.id,
                ai_decision,
                "Primary rationale",
                if (46..=55).contains(&num) { Some(&c_rct.id) } else { None },
                &[a_rct.clone(), a_animal.clone()],
            )
            .unwrap();
        let primary_run = ScreeningRun {
            id: format!("p-run-{num}"),
            paper_id: p.id.clone(),
            screener_slot: ScreenerSlot::Primary,
            provider: "claude".into(),
            model: "sonnet".into(),
            suggested_decision: ai_decision,
            reason: "Primary rationale".into(),
            primary_criterion_id: None,
            assessments: vec![a_rct.clone(), a_animal.clone()],
            input_tokens: 1000,
            output_tokens: 100,
            cost_usd: Some(0.01),
            duration_ms: 200,
            created_at: 1_766_000_000_000,
        };
        let secondary_run = ScreeningRun {
            id: format!("s-run-{num}"),
            paper_id: p.id.clone(),
            screener_slot: ScreenerSlot::Secondary,
            provider: "codex".into(),
            model: "gpt".into(),
            suggested_decision: Decision::Include,
            reason: "Secondary rationale".into(),
            primary_criterion_id: None,
            assessments: vec![a_rct, a_animal],
            input_tokens: 900,
            output_tokens: 90,
            cost_usd: None,
            duration_ms: 180,
            created_at: 1_766_000_010_000,
        };
        store.save_screening_run(&primary_run).unwrap();
        store.save_screening_run(&secondary_run).unwrap();

        let (dec, crit_id) = match num {
            1..=20 => (Decision::Include, None),
            21..=35 => (Decision::Exclude, Some(c_animal.id.as_str())),
            36..=45 => (Decision::Exclude, Some(c_old.id.as_str())),
            46..=55 => (Decision::Exclude, Some(c_drop.id.as_str())),
            _ => (Decision::Unsure, None),
        };
        store
            .set_user_decision(&p.id, Some(dec), crit_id, Some(&format!("Private note {num}")))
            .unwrap();
    }

    // Edit 1 criterion.
    let mut edited = c_rct.clone();
    edited.description = "Randomized controlled human trial (edited)".into();
    store.update_criterion(&edited).unwrap();

    // Delete 1 criterion with reassignment, and 1 cleared to unspecified.
    assert_eq!(
        store.delete_criterion_with_reassignment(&c_old.id, Some(&c_new.id)).unwrap(),
        10
    );
    assert_eq!(
        store.delete_criterion_with_reassignment(&c_drop.id, None).unwrap(),
        10
    );

    // Reload everything from DB and export all formats.
    let final_criteria = store.list_criteria(&project.id).unwrap();
    let final_papers = store.list_papers(&project.id).unwrap();
    let mut assessments_map = HashMap::new();
    let mut runs_map = HashMap::new();
    for p in &final_papers {
        assessments_map.insert(p.id.clone(), store.list_assessments(&p.id).unwrap());
        runs_map.insert(p.id.clone(), store.list_screening_runs(&p.id).unwrap());
    }

    // PRISMA assertions.
    let prisma = compute_prisma_summary(&final_criteria, &final_papers, &assessments_map);
    assert_eq!(prisma.reports_sought, 200);
    assert_eq!(prisma.reports_not_retrieved, 20);
    assert_eq!(prisma.reports_assessed, 60);
    assert_eq!(prisma.included, 20);
    assert_eq!(prisma.excluded, 35);
    assert_eq!(prisma.unsure, 5);
    assert_eq!(prisma.pending, 120);
    assert!(prisma.exclusion_reasons.iter().any(|r| r.reason == "Animal study" && r.count == 15));
    assert!(prisma.exclusion_reasons.iter().any(|r| r.reason == "Wrong intervention" && r.count == 10));
    assert!(prisma.exclusion_reasons.iter().any(|r| r.reason == "Unspecified reason" && r.count == 10));
    assert!(
        !prisma.exclusion_reasons.iter().any(|r| r.reason == "Human RCT"),
        "cleared human exclusions must never silently fall back to AI criterion"
    );

    // decisions.csv assertions (include_notes = false strips notes).
    let decisions_csv = export_decisions_csv(
        &final_criteria,
        &final_papers,
        &assessments_map,
        &runs_map,
        false,
    )
    .unwrap();
    assert!(!decisions_csv.contains("Private note"));
    let mut rdr = csv::Reader::from_reader(decisions_csv.as_bytes());
    let headers = rdr.headers().unwrap().clone();
    let idx_of = |name: &str| headers.iter().position(|h| h == name).unwrap();
    let col_cov = idx_of("Covidence ID");
    let col_doi = idx_of("DOI");
    let col_dec = idx_of("Human Decision");
    let col_reason = idx_of("Primary Exclusion Reason");
    let col_excl = idx_of("Animal study (Exclusion)");
    let rows: Vec<_> = rdr.records().map(|r| r.unwrap()).collect();
    assert_eq!(rows.len(), 200);
    for i in 1..=200 {
        let row = &rows[i - 1];
        assert_eq!(row.get(col_cov), Some(i.to_string().as_str()));
        assert_eq!(row.get(col_doi), Some(format!("10.1000/study.{i}").as_str()));
        if (1..=20).contains(&i) {
            assert_eq!(row.get(col_excl), Some("Does not apply"));
            assert_eq!(row.get(col_reason), Some(""));
        } else if (21..=35).contains(&i) {
            assert_eq!(row.get(col_excl), Some("Applies"));
            assert_eq!(row.get(col_reason), Some("Animal study"));
        } else if (36..=45).contains(&i) {
            assert_eq!(row.get(col_reason), Some("Wrong intervention"));
        } else if (46..=55).contains(&i) {
            assert_eq!(row.get(col_reason), Some(""));
        } else if i > 60 {
            assert_eq!(row.get(col_dec), Some("Undecided"));
            assert_eq!(row.get(col_reason), Some(""));
        }
    }

    // evidence.csv assertions (60 screened papers * 2 runs * 2 assessments = 240 rows).
    let evidence_csv = export_evidence_csv(&final_criteria, &final_papers, &runs_map).unwrap();
    let ev_rows: Vec<_> = csv::Reader::from_reader(evidence_csv.as_bytes())
        .records()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(ev_rows.len(), 240);
    assert!(evidence_csv.contains("Animal study,Exclusion,Applies"));
    assert!(evidence_csv.contains("Animal study,Exclusion,Does not apply"));

    // RIS & BibTeX preserve every DOI & strip notes when include_notes = false.
    let ris = export_project_ris(&final_papers, ExportPaperFilter::All, false);
    assert!(!ris.contains("Private note"));
    assert!(!ris.contains("N1  -"));
    assert!(ris.contains("AB  - Abstract text for study 1."));
    let bib = export_project_bibtex(&final_papers, ExportPaperFilter::All, false);
    assert!(!bib.contains("Private note"));
    assert!(!bib.contains("note ="));
    for i in 1..=200 {
        let doi = format!("10.1000/study.{i}");
        assert!(ris.contains(&doi), "missing DOI in RIS: {doi}");
        assert!(bib.contains(&doi), "missing DOI in BibTeX: {doi}");
    }
}

#[test]
fn backup_sorting_uses_mtime_and_pruning_separates_families() {
    use std::time::{Duration, SystemTime};

    let db = Db::new();
    let store = db.open();
    store.create_project("Sort Test", "").unwrap();
    let backup_dir = store.backup_dir().unwrap();
    std::fs::create_dir_all(&backup_dir).unwrap();

    let older_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let newer_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);

    // Pre-migration backup is lexicographically greater than "locus-2026-12-25.db"
    // ("pre" > "2026"), but has an OLDER mtime.
    let pre_mig = backup_dir.join("locus-pre-migration-v0-20261224T000000000Z.db");
    let daily = backup_dir.join("locus-2026-12-25.db");
    std::fs::write(&pre_mig, b"pre-mig").unwrap();
    std::fs::write(&daily, b"daily").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&pre_mig)
        .unwrap()
        .set_modified(older_time)
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&daily)
        .unwrap()
        .set_modified(newer_time)
        .unwrap();

    let listed_free = locus_core::list_backups(db.path.parent().unwrap()).unwrap();
    assert_eq!(listed_free, vec![daily.clone(), pre_mig.clone()]);
    let listed_store = store.list_backups().unwrap();
    assert_eq!(listed_store, vec![daily.clone(), pre_mig.clone()]);

    // Seed 12 pre-migration backups and verify pruning daily backups (max_keep = 2)
    // keeps 2 daily + 10 pre-migration independently so neither family evicts the other.
    for i in 1..=12 {
        let p = backup_dir.join(format!("locus-pre-migration-v{i}-20261224T000000000Z.db"));
        std::fs::write(&p, b"pm").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(older_time + Duration::from_secs(i))
            .unwrap();
    }
    let d1 = backup_dir.join("locus-2020-01-01.db");
    let d2 = backup_dir.join("locus-2020-01-02.db");
    std::fs::write(&d1, b"d1").unwrap();
    std::fs::write(&d2, b"d2").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&d1)
        .unwrap()
        .set_modified(older_time)
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&d2)
        .unwrap()
        .set_modified(older_time + Duration::from_secs(10))
        .unwrap();

    // Daily backup creation triggers prune_old_backups(&dir, 2)
    let _ = store.create_rolling_backup_detailed(2).unwrap();
    let remaining = store.list_backups().unwrap();
    let remaining_daily: Vec<_> = remaining
        .iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with("locus-pre-migration-"))
        })
        .collect();
    let remaining_pre_mig: Vec<_> = remaining
        .iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("locus-pre-migration-"))
        })
        .collect();
    assert_eq!(remaining_daily.len(), 2, "daily backups: {remaining_daily:?}");
    assert_eq!(
        remaining_pre_mig.len(),
        10,
        "pre-migration backups: {remaining_pre_mig:?}"
    );
}

#[test]
fn restore_backup_preserves_replaced_db_and_sidecars_as_safety_copy() {
    let db = Db::new();
    let store = db.open();
    let project = store.create_project("Original", "").unwrap();
    let backup = store
        .create_rolling_backup(DEFAULT_MAX_BACKUPS)
        .unwrap()
        .unwrap();
    drop(store);

    // Overwrite live DB and plant sidecar files to simulate state before restore.
    let replaced_bytes = b"previous-live-db-bytes";
    let wal_bytes = b"previous-wal-bytes";
    let shm_bytes = b"previous-shm-bytes";
    let db_dir = db.path.parent().unwrap();
    let wal_path = db_dir.join("locus.db-wal");
    let shm_path = db_dir.join("locus.db-shm");
    std::fs::write(&db.path, replaced_bytes).unwrap();
    std::fs::write(&wal_path, wal_bytes).unwrap();
    std::fs::write(&shm_path, shm_bytes).unwrap();

    locus_core::restore_backup(&backup, &db.path).unwrap();

    // Live DB is restored and readable.
    let restored = db.open();
    assert_eq!(restored.list_projects().unwrap()[0].id, project.id);

    // Timestamped safety copy of db, -wal, and -shm exists alongside locus.db.
    let safety_db = std::fs::read_dir(db_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| {
                    n.starts_with("locus.db.replaced-")
                        && !n.ends_with("-wal")
                        && !n.ends_with("-shm")
                })
        })
        .expect("expected locus.db.replaced-* safety copy");
    let safety_wal = PathBuf::from(format!("{}-wal", safety_db.display()));
    let safety_shm = PathBuf::from(format!("{}-shm", safety_db.display()));

    assert_eq!(std::fs::read(&safety_db).unwrap(), replaced_bytes);
    assert_eq!(std::fs::read(&safety_wal).unwrap(), wal_bytes);
    assert_eq!(std::fs::read(&safety_shm).unwrap(), shm_bytes);
}

#[test]
fn opening_newer_schema_database_refuses_without_downgrading() {
    let db = Db::new();
    drop(db.open());
    let future_version = locus_core::CURRENT_SCHEMA_VERSION + 1;
    Connection::open(&db.path)
        .unwrap()
        .execute_batch(&format!("PRAGMA user_version = {future_version};"))
        .unwrap();

    let err = LocusStore::open(&db.path)
        .err()
        .expect("future schema DB must refuse to open");
    assert!(
        !locus_core::is_corrupt_db_error(&err),
        "future schema error must not be CorruptDatabase: {err}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains(&format!("v{future_version}"))
            && msg.contains(&format!("v{}", locus_core::CURRENT_SCHEMA_VERSION)),
        "unexpected error message: {msg}"
    );

    // Verify PRAGMA user_version was not stamped or downgraded.
    let actual_version: i64 = Connection::open(&db.path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(actual_version, future_version);
}

#[test]
fn bare_year_pdf_filename_does_not_hijack_covidence_id_match() {
    use locus_core::{match_records_to_pdf_folder, parse_covidence_csv};

    // Case 1: exact title match beats bare year-shaped Covidence ID #2021.
    let csv_title = "Title,Authors,Published Year,Journal,DOI,Covidence #,Abstract,Notes\n\
                     \"Cardiac trial\",\"Jones, A\",2020,\"J\",,\"#2021\",,\n\
                     \"2021 Smith\",\"Smith, B\",2021,\"J\",,\"#45\",,\n";
    let mut records = parse_covidence_csv(csv_title).unwrap();
    let pdf_dir = tempfile::tempdir().unwrap();
    let pdf_path = pdf_dir.path().join("2021_Smith.pdf");
    std::fs::write(&pdf_path, b"%PDF-1.4").unwrap();
    assert_eq!(match_records_to_pdf_folder(&mut records, pdf_dir.path()).unwrap(), 1);
    assert_eq!(records[0].matched_pdf, None, "#2021 must not hijack title match");
    assert_eq!(records[1].matched_pdf.as_deref(), Some(pdf_path.as_path()));

    // Case 2: author+year match beats bare year-shaped Covidence ID #2021.
    let csv_ay = "Title,Authors,Published Year,Journal,DOI,Covidence #,Abstract,Notes\n\
                  \"Unrelated cardiac trial\",\"Jones, A\",2020,\"J\",,\"#2021\",,\n\
                  \"Pediatric asthma outcomes\",\"Smith, B\",2021,\"J\",,\"#45\",,\n";
    let mut ay_records = parse_covidence_csv(csv_ay).unwrap();
    assert_eq!(
        match_records_to_pdf_folder(&mut ay_records, pdf_dir.path()).unwrap(),
        1
    );
    assert_eq!(
        ay_records[0].matched_pdf, None,
        "#2021 must not hijack author+year match"
    );
    assert_eq!(
        ay_records[1].matched_pdf.as_deref(),
        Some(pdf_path.as_path())
    );

    // Case 3: explicit prefixed marker (#2021 / study_2021) still wins at Tier 0.
    let explicit_dir = tempfile::tempdir().unwrap();
    let explicit_pdf = explicit_dir.path().join("covidence_2021_Smith.pdf");
    std::fs::write(&explicit_pdf, b"%PDF-1.4").unwrap();
    let mut explicit_records = parse_covidence_csv(csv_ay).unwrap();
    assert_eq!(
        match_records_to_pdf_folder(&mut explicit_records, explicit_dir.path()).unwrap(),
        1
    );
    assert_eq!(
        explicit_records[0].matched_pdf.as_deref(),
        Some(explicit_pdf.as_path())
    );
}

#[test]
fn evidence_csv_emits_na_for_zero_citations_and_preserves_yes_no() {
    use std::collections::HashMap;
    use locus_core::export_evidence_csv;

    let store = LocusStore::open_in_memory().unwrap();
    let project = store.create_project("Evidence Test", "").unwrap();
    let c_none = store
        .add_criterion(&project.id, "No Cite", "", CriterionKind::Inclusion, true)
        .unwrap();
    let c_ok = store
        .add_criterion(&project.id, "Verified Cite", "", CriterionKind::Inclusion, true)
        .unwrap();
    let c_bad = store
        .add_criterion(&project.id, "Unverified Cite", "", CriterionKind::Inclusion, true)
        .unwrap();
    let c_flag = store
        .add_criterion(&project.id, "Unverified Flag", "", CriterionKind::Inclusion, true)
        .unwrap();
    let paper = store.add_paper(&project.id, "Trial", "/tmp/t.pdf", 4).unwrap();

    let mut bad_cit = citation();
    bad_cit.verified = false;
    let assessments = vec![
        CriterionAssessment::new(&paper.id, &c_none.id, CriterionVerdict::Met, "Inferred", vec![], None),
        CriterionAssessment::new(&paper.id, &c_ok.id, CriterionVerdict::Met, "Found", vec![citation()], None),
        CriterionAssessment::new(&paper.id, &c_bad.id, CriterionVerdict::NotMet, "Mismatch", vec![bad_cit], None),
        CriterionAssessment::new(
            &paper.id,
            &c_flag.id,
            CriterionVerdict::Unclear,
            "Missing",
            vec![],
            Some("quote not in paper".into()),
        ),
    ];
    let run = screening_run(&paper.id, ScreenerSlot::Primary, Decision::Unsure, assessments);
    let criteria = store.list_criteria(&project.id).unwrap();
    let csv_out = export_evidence_csv(
        &criteria,
        std::slice::from_ref(&paper),
        &HashMap::from([(paper.id.clone(), vec![run])]),
    )
    .unwrap();

    let mut rdr = csv::Reader::from_reader(csv_out.as_bytes());
    let headers = rdr.headers().unwrap().clone();
    let col_crit = headers.iter().position(|h| h == "Criterion").unwrap();
    let col_ver = headers.iter().position(|h| h == "Quote Verified").unwrap();
    let by_crit: HashMap<String, String> = rdr
        .records()
        .map(|r| {
            let rec = r.unwrap();
            (rec[col_crit].to_string(), rec[col_ver].to_string())
        })
        .collect();

    assert_eq!(by_crit["No Cite"], "N/A");
    assert_eq!(by_crit["Verified Cite"], "Yes");
    assert_eq!(by_crit["Unverified Cite"], "No");
    assert_eq!(by_crit["Unverified Flag"], "No");
}
