//! Paper lifecycle, exclusion reasons, stale evidence and keyword flags, through the public API.

use std::thread::sleep;
use std::time::Duration;

use locus_core::{
    ChatRole, Criterion, CriterionAssessment, CriterionKind, CriterionVerdict, Decision,
    DecisionChangeProposal, FlagPolarity, LocusError, LocusStore, Paper, PaperStatus, Project,
    ProposalStatus, ReviewerDecision, ScreenerSlot, ScreeningRun, StoredOcrWord, VerifiedCitation,
    export_covidence_note, export_project_csv, is_criterion_stale, parse_flag_keywords,
};

struct Review {
    store: LocusStore,
    project: Project,
    criteria: Vec<Criterion>,
    paper_id: String,
}

impl Review {
    /// A paper the AI excluded on "Population", with evidence, a run, chat and OCR text.
    fn new() -> Self {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Anxiety", "Include RCTs.").unwrap();
        let criteria: Vec<Criterion> = ["Population", "Design"]
            .iter()
            .map(|title| {
                store
                    .add_criterion(&project.id, title, "", CriterionKind::Inclusion, true)
                    .unwrap()
            })
            .collect();
        let paper_id = store
            .add_paper(&project.id, "Smith 2021", "/tmp/smith.pdf", 4)
            .unwrap()
            .id;
        let review = Self {
            store,
            project,
            criteria,
            paper_id,
        };
        review.analyze();

        let id = &review.paper_id;
        let proposal = DecisionChangeProposal {
            suggested_decision: Decision::Include,
            reason: "Subgroup".into(),
            primary_criterion_id: Some(review.criteria[0].id.clone()),
            status: ProposalStatus::Pending,
        };
        let citation = VerifiedCitation {
            id: "cit".into(),
            chunk_id: "p1_c1".into(),
            page: 1,
            quote: "Adults".into(),
            rects: vec![],
            verified: true,
        };
        review
            .store
            .add_chat_message(
                id,
                ChatRole::Assistant,
                "See p. 1",
                &[citation],
                Some(&proposal),
                Some("claude"),
                None,
            )
            .unwrap();
        review
            .store
            .save_screening_run(&ScreeningRun {
                id: "run".into(),
                paper_id: id.clone(),
                screener_slot: ScreenerSlot::Primary,
                provider: "claude".into(),
                model: "m".into(),
                suggested_decision: Decision::Exclude,
                reason: "Adults".into(),
                primary_criterion_id: Some(review.criteria[0].id.clone()),
                assessments: vec![],
                input_tokens: 1,
                output_tokens: 1,
                cost_usd: None,
                duration_ms: 1,
                created_at: 1,
            })
            .unwrap();
        review
            .store
            .save_paper_ocr_page(
                id,
                0,
                &[StoredOcrWord {
                    text: "Adults".into(),
                    x: 0.1,
                    y: 0.1,
                    w: 0.2,
                    h: 0.02,
                }],
            )
            .unwrap();
        review
    }

    fn analyze(&self) {
        let assessment = CriterionAssessment::new(
            &self.paper_id,
            &self.criteria[0].id,
            CriterionVerdict::NotMet,
            "Adults",
            vec![],
            None,
        );
        self.store
            .update_paper_ai_result(
                &self.paper_id,
                Decision::Exclude,
                "Adults only",
                Some(&self.criteria[0].id),
                &[assessment],
            )
            .unwrap();
    }

    fn paper(&self) -> Paper {
        self.store.get_paper(&self.paper_id).unwrap().unwrap()
    }

    fn decide(&self, decision: Option<Decision>, criterion: Option<usize>) {
        let criterion = criterion.map(|i| self.criteria[i].id.as_str());
        self.store
            .set_user_decision(&self.paper_id, decision, criterion, Some("my note"))
            .unwrap();
    }

    /// The exclusion reason column of the CSV, and the Covidence note.
    fn exported_reason(&self) -> (String, String) {
        let paper = self.paper();
        let assessments = self.store.list_assessments(&paper.id).unwrap();
        let note = export_covidence_note(&self.project, &self.criteria, &paper, &assessments);
        let map = [(paper.id.clone(), assessments)].into();
        let csv = export_project_csv(&self.criteria, &[paper], &map, true).unwrap();
        let mut rdr = csv::Reader::from_reader(csv.as_bytes());
        let reason = rdr
            .records()
            .next()
            .unwrap()
            .unwrap()
            .get(8)
            .unwrap()
            .to_string();
        (reason, note)
    }
}

#[test]
fn settled_pinned_titles_and_project_marks_are_saved_and_clearable() {
    let review = Review::new();
    let (store, id) = (&review.store, review.paper_id.as_str());
    store.set_paper_settled(id, true).unwrap();
    store.set_paper_pinned(id, true).unwrap();
    store
        .set_paper_citation(id, Some(" Smith, 2021 "), Some("A trial"))
        .unwrap();
    let paper = review.paper();
    assert!(paper.settled && paper.pinned);
    assert_eq!(paper.authors_year.as_deref(), Some("Smith, 2021"));
    assert_eq!(paper.full_title.as_deref(), Some("A trial"));

    store.set_paper_settled(id, false).unwrap();
    store.set_paper_citation(id, Some("  "), None).unwrap();
    let paper = review.paper();
    assert!(!paper.settled && paper.pinned);
    assert_eq!((paper.authors_year, paper.full_title), (None, None));

    let project = &review.project.id;
    store.set_project_symbol(project, Some("🧬")).unwrap();
    store
        .set_project_covidence_url(project, Some("https://covidence.example/1"))
        .unwrap();
    store.update_project(project, "Renamed", "").unwrap();
    let saved = store.get_project(project).unwrap().unwrap();
    assert_eq!(saved.symbol.as_deref(), Some("🧬"));
    assert_eq!(
        saved.covidence_url.as_deref(),
        Some("https://covidence.example/1")
    );
    store.set_project_symbol(project, None).unwrap();
    assert_eq!(store.list_projects().unwrap()[0].symbol, None);

    for missing in [
        store.set_paper_settled("missing", true),
        store.set_paper_pinned("missing", true),
        store.set_project_symbol("missing", None),
        store.reset_paper_analysis("missing"),
        store.reset_paper_screening("missing"),
        store.move_paper_to_project("missing", project),
    ] {
        assert!(matches!(missing, Err(LocusError::NotFound { .. })));
    }
}

#[test]
fn moving_a_paper_leaves_the_old_protocol_behind_and_keeps_the_reviewers_work() {
    let review = Review::new();
    let (store, id) = (&review.store, review.paper_id.as_str());
    review.decide(Some(Decision::Exclude), Some(0));
    store.set_paper_settled(id, true).unwrap();
    store.set_paper_pinned(id, true).unwrap();
    let ocr = store.load_paper_ocr_pages(id).unwrap();

    let before = review.paper();
    assert!(matches!(
        store.move_paper_to_project(id, "missing"),
        Err(LocusError::NotFound { .. })
    ));
    store.move_paper_to_project(id, &review.project.id).unwrap();
    assert_eq!(review.paper(), before);
    assert_eq!(store.list_assessments(id).unwrap().len(), 1);

    let target = store.create_project("Sleep", "").unwrap();
    store.move_paper_to_project(id, &target.id).unwrap();

    assert!(store.list_papers(&review.project.id).unwrap().is_empty());
    let moved = store.list_papers(&target.id).unwrap().remove(0);
    assert_eq!(moved.id, id);
    assert_eq!(moved.status, PaperStatus::Unscreened);
    assert_eq!((moved.ai_suggestion, moved.ai_reason), (None, None));
    assert_eq!(moved.ai_primary_criterion_id, None);
    assert_eq!(moved.user_exclusion_criterion_id, None);
    assert!(moved.exclusion_reason_cleared);
    assert_eq!(moved.user_decision, Some(Decision::Exclude));
    assert_eq!(moved.user_note.as_deref(), Some("my note"));
    assert!(moved.settled && moved.pinned);
    assert!(store.list_assessments(id).unwrap().is_empty());
    assert!(store.list_screening_runs(id).unwrap().is_empty());
    assert_eq!(store.load_paper_ocr_pages(id).unwrap(), ocr);
    let proposal = store.list_chat_messages(id).unwrap()[0]
        .decision_proposal
        .clone()
        .unwrap();
    assert_eq!(proposal.primary_criterion_id, None);
    assert_eq!(proposal.status, ProposalStatus::Ignored);
}

#[test]
fn resetting_analysis_keeps_the_reviewer_and_resetting_screening_keeps_only_the_document() {
    let review = Review::new();
    let (store, id) = (&review.store, review.paper_id.as_str());
    review.decide(Some(Decision::Include), None);
    store.set_paper_settled(id, true).unwrap();
    store.set_paper_pinned(id, true).unwrap();
    store
        .set_paper_status(id, PaperStatus::Error, Some("timed out"))
        .unwrap();
    let ocr = store.load_paper_ocr_pages(id).unwrap();

    store.reset_paper_analysis(id).unwrap();
    let paper = review.paper();
    assert_eq!(paper.status, PaperStatus::Unscreened);
    assert_eq!((paper.ai_suggestion, &paper.ai_reason), (None, &None));
    assert_eq!(paper.ai_primary_criterion_id, None);
    assert_eq!(
        (&paper.error_message, paper.last_analyzed_at),
        (&None, None)
    );
    assert!(store.list_assessments(id).unwrap().is_empty());
    assert!(store.list_screening_runs(id).unwrap().is_empty());
    assert_eq!(paper.user_decision, Some(Decision::Include));
    assert_eq!(paper.user_note.as_deref(), Some("my note"));
    assert!(paper.settled && paper.pinned);
    assert_eq!(store.list_chat_messages(id).unwrap().len(), 1);

    review.analyze();
    store.reset_paper_screening(id).unwrap();
    let paper = review.paper();
    assert_eq!((paper.ai_suggestion, paper.user_decision), (None, None));
    assert_eq!(paper.user_note, None);
    assert!(!paper.settled && !paper.pinned && !paper.exclusion_reason_cleared);
    assert!(store.list_chat_messages(id).unwrap().is_empty());
    assert!(store.list_assessments(id).unwrap().is_empty());
    assert_eq!(paper.file_path, "/tmp/smith.pdf");
    assert_eq!(store.load_paper_ocr_pages(id).unwrap(), ocr);
}

#[test]
fn a_removed_paper_comes_back_whole_and_only_once() {
    let review = Review::new();
    let (store, id) = (&review.store, review.paper_id.as_str());
    review.decide(Some(Decision::Exclude), None);
    store.set_paper_pinned(id, true).unwrap();
    store
        .set_verification_note(id, &review.criteria[0].id, Some("checked"))
        .unwrap();
    let snapshot = || {
        (
            review.paper(),
            store.list_assessments(id).unwrap(),
            store.list_chat_messages(id).unwrap(),
            store.list_screening_runs(id).unwrap(),
            store.load_paper_ocr_pages(id).unwrap(),
        )
    };
    let before = snapshot();

    let backup = store.remove_paper_with_backup(id).unwrap();
    assert_eq!(store.get_paper(id).unwrap(), None);
    assert!(store.list_chat_messages(id).unwrap().is_empty());
    assert!(matches!(
        store.remove_paper_with_backup(id),
        Err(LocusError::NotFound { .. })
    ));
    let stored: locus_core::RemovedPaperBackup =
        serde_json::from_str(&serde_json::to_string(&backup).unwrap()).unwrap();
    assert_eq!(stored, backup);

    store.restore_removed_paper(&backup).unwrap();
    assert_eq!(snapshot(), before);

    store.set_paper_settled(id, true).unwrap();
    store.restore_removed_paper(&backup).unwrap();
    assert!(review.paper().settled, "a second undo must not overwrite");
}

#[test]
fn undoing_a_removal_survives_a_deleted_criterion_but_not_a_deleted_project() {
    let review = Review::new();
    let (store, id) = (&review.store, review.paper_id.as_str());
    let backup = store.remove_paper_with_backup(id).unwrap();

    store.delete_criterion(&review.criteria[0].id).unwrap();
    store.restore_removed_paper(&backup).unwrap();
    assert!(store.list_assessments(id).unwrap().is_empty());
    assert_eq!(store.list_chat_messages(id).unwrap().len(), 1);

    store.delete_paper(id).unwrap();
    store.delete_project(&review.project.id).unwrap();
    assert!(store.restore_removed_paper(&backup).is_err());
    assert_eq!(store.get_paper(id).unwrap(), None);
}

#[test]
fn an_exclusion_on_no_criterion_never_exports_the_ai_reason() {
    let review = Review::new();
    let (store, id) = (&review.store, review.paper_id.as_str());
    // Undecided paper MUST have a blank Primary Exclusion Reason (never AI fallback).
    assert_eq!(review.exported_reason().0, "", "undecided");

    review.decide(Some(Decision::Exclude), Some(1));
    assert_eq!(review.exported_reason().0, "Design");

    let previous = store
        .update_paper_user_decision(
            id,
            &ReviewerDecision {
                decision: Some(Decision::Exclude),
                exclusion_criterion_id: None,
                note: None,
            },
        )
        .unwrap();
    let (csv, note) = review.exported_reason();
    assert_eq!(csv, "");
    assert!(!note.contains("Primary exclusion reason"), "{note}");

    let cleared = store.update_paper_user_decision(id, &previous).unwrap();
    assert_eq!(review.exported_reason().0, "Design", "undo");
    store.update_paper_user_decision(id, &cleared).unwrap();
    assert_eq!(review.exported_reason().0, "", "redo");

    review.decide(Some(Decision::Include), None);
    assert!(!review.paper().exclusion_reason_cleared);
}

#[test]
fn the_cleared_flag_can_be_set_and_lifted_directly() {
    let review = Review::new();
    let (store, id) = (&review.store, review.paper_id.as_str());
    assert!(matches!(
        store.set_paper_exclusion_reason_cleared(id, true),
        Err(LocusError::Invalid(_))
    ));

    review.decide(Some(Decision::Exclude), Some(1));
    store.set_paper_exclusion_reason_cleared(id, false).unwrap();
    assert_eq!(review.exported_reason().0, "Design");

    store.set_paper_exclusion_reason_cleared(id, true).unwrap();
    assert_eq!(review.paper().user_exclusion_criterion_id, None);
    assert_eq!(review.exported_reason().0, "");

    store.set_paper_exclusion_reason_cleared(id, false).unwrap();
    assert_eq!(
        review.exported_reason().0,
        "",
        "must never fall back to AI's reason for a human decision"
    );
}

#[test]
fn evidence_goes_stale_only_when_a_criterions_meaning_changes_after_analysis() {
    let review = Review::new();
    let store = &review.store;
    let stale = || {
        let times = store
            .list_criterion_updated_times(&review.project.id)
            .unwrap();
        let analyzed = review.paper().last_analyzed_at;
        review
            .criteria
            .iter()
            .map(|c| is_criterion_stale(times[&c.id], analyzed))
            .collect::<Vec<_>>()
    };
    let mut population = review.criteria[0].clone();
    assert_eq!(stale(), [false, false]);

    sleep(Duration::from_millis(5));
    population.approved = false;
    population.title = format!("  {}  ", population.title);
    store.update_criterion(&population).unwrap();
    assert_eq!(
        stale(),
        [false, false],
        "approval and padding change nothing"
    );

    for edit in [
        |c: &mut Criterion| c.title = "Children".into(),
        |c: &mut Criterion| c.description = "Under 18".into(),
        |c: &mut Criterion| c.kind = CriterionKind::Exclusion,
        |c: &mut Criterion| {
            c.kind = CriterionKind::OneOf;
            c.options = vec!["LMIC".into(), "HIC".into()];
        },
        |c: &mut Criterion| c.options.push("Mixed".into()),
    ] {
        review.analyze();
        assert_eq!(stale(), [false, false]);
        sleep(Duration::from_millis(5));
        edit(&mut population);
        store.update_criterion(&population).unwrap();
        assert_eq!(stale(), [true, false]);
    }

    // Re-saving options with only padding or duplicate casing does not mark evidence stale.
    review.analyze();
    assert_eq!(stale(), [false, false]);
    sleep(Duration::from_millis(5));
    store
        .set_criterion_options(
            &population.id,
            &[
                " LMIC ".into(),
                "lmic".into(),
                "HIC".into(),
                "Mixed".into(),
                "  ".into(),
            ],
        )
        .unwrap();
    assert_eq!(stale(), [false, false]);

    // Changing the options list via set_criterion_options marks evidence stale.
    sleep(Duration::from_millis(5));
    store
        .set_criterion_options(&population.id, &["LMIC".into(), "HIC".into()])
        .unwrap();
    assert_eq!(stale(), [true, false]);

    store.reset_paper_analysis(&review.paper_id).unwrap();
    assert_eq!(stale(), [false, false], "no evidence, nothing stale");
}

#[test]
fn typed_keywords_split_on_separators_but_keep_quoted_phrases() {
    let cases: [(&str, &[&str]); 7] = [
        (
            r#"adult adults "case report" "systematic review""#,
            &["adult", "adults", "case report", "systematic review"],
        ),
        ("a, b;c\nd\r\n\te,,  ;", &["a", "b", "c", "d", "e"]),
        ("RCT rct Rct trial", &["RCT", "trial"]),
        (
            "“case  report” \"Case Report\" \"a, b; c\"",
            &["case report", "a, b; c"],
        ),
        ("pre\"post op\"x", &["pre", "post op", "x"]),
        ("adult \"case report", &["adult", "case report"]),
        (" \"\" \"  \" , ", &[]),
    ];
    for (input, expected) in cases {
        assert_eq!(parse_flag_keywords(input), expected, "{input:?}");
    }
}

#[test]
fn keyword_flags_are_added_once_and_moved_or_deleted_together() {
    let store = LocusStore::open_in_memory().unwrap();
    let project = store.create_project("P", "").unwrap();
    let other = store.create_project("Q", "").unwrap();
    store
        .add_flag(
            &project.id,
            "Adult cohort",
            FlagPolarity::Negative,
            &["adult patients".into()],
            true,
        )
        .unwrap();

    let typed = [
        "Adults",
        "adults",
        "ADULT PATIENTS",
        "adult cohort",
        " case report ",
        "  ",
    ]
    .map(String::from);
    let (added, skipped) = store
        .add_keyword_flags(&project.id, FlagPolarity::Negative, &typed)
        .unwrap();
    let names: Vec<_> = added.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Adults", "case report"]);
    assert_eq!(skipped, 3);
    assert!(
        added
            .iter()
            .all(|f| f.enabled && f.terms == [f.name.clone()])
    );
    let (again, skipped) = store
        .add_keyword_flags(&project.id, FlagPolarity::Positive, &typed)
        .unwrap();
    assert_eq!((again.len(), skipped), (0, 5));
    let (elsewhere, _) = store
        .add_keyword_flags(&other.id, FlagPolarity::Neutral, &typed[..1])
        .unwrap();
    assert_eq!(elsewhere.len(), 1, "duplicates are per project");

    let ids: Vec<String> = added.iter().map(|f| f.id.clone()).collect();
    let polarities = || {
        store
            .list_flags(&project.id)
            .unwrap()
            .into_iter()
            .map(|f| f.polarity)
            .collect::<Vec<_>>()
    };
    use FlagPolarity::{Negative, Positive};
    let mut with_unknown = ids.clone();
    with_unknown.push("missing".into());
    assert!(matches!(
        store.move_flags_polarity(&with_unknown, Positive),
        Err(LocusError::NotFound { .. })
    ));
    assert_eq!(polarities(), [Negative, Negative, Negative]);
    store.move_flags_polarity(&ids, Positive).unwrap();
    assert_eq!(polarities(), [Negative, Positive, Positive]);

    store.delete_flags(&ids).unwrap();
    store.delete_flags(&ids).unwrap();
    assert_eq!(store.list_flags(&project.id).unwrap().len(), 1);
}

fn titles(store: &LocusStore, project_id: &str) -> Vec<String> {
    let papers = store.list_papers(project_id).unwrap();
    papers.into_iter().map(|p| p.title).collect()
}

#[test]
fn a_manual_paper_order_survives_reopening_and_removal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locus.db");
    let store = LocusStore::open(&path).unwrap();
    let project = store.create_project("Anxiety", "").unwrap();
    let ids: Vec<String> = ["A", "B", "C"]
        .iter()
        .map(|title| {
            store
                .add_paper(&project.id, title, &format!("/tmp/{title}.pdf"), 1)
                .unwrap()
                .id
        })
        .collect();

    let order = [ids[2].clone(), ids[0].clone(), ids[1].clone()];
    store.reorder_papers(&project.id, &order).unwrap();
    assert!(matches!(
        store.reorder_papers(&project.id, &order[..2]),
        Err(LocusError::Invalid(_))
    ));
    drop(store);

    let store = LocusStore::open(&path).unwrap();
    assert_eq!(titles(&store, &project.id), ["C", "A", "B"]);
    store.add_paper(&project.id, "D", "/tmp/D.pdf", 1).unwrap();
    assert_eq!(titles(&store, &project.id), ["C", "A", "B", "D"]);

    let backup = store.remove_paper_with_backup(&ids[0]).unwrap();
    store.restore_removed_paper(&backup).unwrap();
    assert_eq!(titles(&store, &project.id), ["C", "A", "B", "D"]);
}

#[test]
fn papers_saved_before_manual_order_keep_the_order_they_were_added() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locus.db");
    let store = LocusStore::open(&path).unwrap();
    let project = store.create_project("Anxiety", "").unwrap();
    for title in ["A", "B", "C"] {
        store
            .add_paper(&project.id, title, &format!("/tmp/{title}.pdf"), 1)
            .unwrap();
    }
    drop(store);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("ALTER TABLE papers DROP COLUMN position")
        .unwrap();

    let store = LocusStore::open(&path).unwrap();
    let saved = store.list_papers(&project.id).unwrap();
    let positions: Vec<_> = saved
        .iter()
        .map(|p| (p.title.as_str(), p.position))
        .collect();
    assert_eq!(positions, [("A", 0), ("B", 1), ("C", 2)]);
}
