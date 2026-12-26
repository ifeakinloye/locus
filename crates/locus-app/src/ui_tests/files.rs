//! Tests for journaled PDF removal, Trash sweep safety, missing PDF detection, relinking,
//! and Share PRISMA / RIS / BibTeX helpers.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use locus_core::{CriterionKind, Decision, ExportPaperFilter, LocusStore, ReviewerDecision};

use crate::library_folder::{
    detect_missing_and_restored, detect_missing_and_restored_in_library,
    detect_vanished_project_folders, icloud_placeholder_path, normalize_path, pdf_exists_or_icloud,
};
use crate::modals::{
    ActiveModal, CitationFormat, ProjectShareMode, ShareScope, project_citations_export,
    project_prisma_summary,
};
use crate::pdf_trash::{
    TRASH_DIR_NAME, find_entry_for_paper, is_managed_project_folder, is_managed_removable_pdf,
    load_journal, park_pdf, prune_missing_ignored_paths, restore_parked_pdf, sweep_journal,
    trash_managed_project_folder,
};
use crate::workspace::{ListFilter, PdfState};

use super::{TestApp, library, write_blank_scan};

#[test]
fn journaled_park_delete_and_undo_restore_handles_name_collision() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Project");
    std::fs::create_dir_all(&folder).unwrap();
    let original = folder.join("study.pdf");
    std::fs::write(&original, b"original-pdf").unwrap();

    let store = LocusStore::open_in_memory().unwrap();
    let project = store.create_project("Project", "").unwrap();
    let paper = store
        .add_paper(&project.id, "Study", &original.display().to_string(), 1)
        .unwrap();

    assert!(is_managed_removable_pdf(&original, Some(&folder), 1));
    assert!(!is_managed_removable_pdf(&original, Some(&folder), 2));
    assert!(!is_managed_removable_pdf(&original, None, 1));

    let entry = park_pdf(&store, &paper.id, &original, &folder).unwrap();
    assert!(!original.exists());
    assert!(entry.parked_path.is_file());
    assert!(
        entry
            .parked_path
            .parent()
            .unwrap()
            .ends_with(TRASH_DIR_NAME)
    );
    assert_eq!(load_journal(&store).len(), 1);

    let backup = store.remove_paper_with_backup(&paper.id).unwrap();
    assert!(store.get_paper(&paper.id).unwrap().is_none());

    // Place a different file at the original path to force collision disambiguation.
    std::fs::write(&original, b"replacement-pdf").unwrap();

    store.restore_removed_paper(&backup).unwrap();
    let found = find_entry_for_paper(&store, &paper.id).unwrap();
    let restored = restore_parked_pdf(&store, &found).unwrap().unwrap();
    assert_eq!(restored, folder.join("study (2).pdf"));
    assert_eq!(std::fs::read(&original).unwrap(), b"replacement-pdf");
    assert_eq!(std::fs::read(&restored).unwrap(), b"original-pdf");
    assert!(load_journal(&store).is_empty());
}

#[test]
fn launch_sweep_restores_parked_file_when_db_row_still_exists_and_trashes_only_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Project");
    std::fs::create_dir_all(&folder).unwrap();
    let kept_pdf = folder.join("kept.pdf");
    let gone_pdf = folder.join("gone.pdf");
    std::fs::write(&kept_pdf, b"kept").unwrap();
    std::fs::write(&gone_pdf, b"gone").unwrap();

    let store = LocusStore::open_in_memory().unwrap();
    let project = store.create_project("Project", "").unwrap();
    let kept = store
        .add_paper(&project.id, "Kept", &kept_pdf.display().to_string(), 1)
        .unwrap();
    let gone = store
        .add_paper(&project.id, "Gone", &gone_pdf.display().to_string(), 1)
        .unwrap();

    // Simulate crash after parking `kept` before deleting its DB row.
    let kept_entry = park_pdf(&store, &kept.id, &kept_pdf, &folder).unwrap();
    let gone_entry = park_pdf(&store, &gone.id, &gone_pdf, &folder).unwrap();
    store.remove_paper_with_backup(&gone.id).unwrap();

    let trashed = Arc::new(Mutex::new(Vec::new()));
    let trashed_ref = trashed.clone();
    let report = sweep_journal(&store, None, move |path| {
        trashed_ref.lock().unwrap().push(path.to_path_buf());
        Ok(())
    });

    assert_eq!(report.restored, vec![(kept.id.clone(), kept_pdf.clone())]);
    assert!(kept_pdf.is_file(), "crash-safe restore puts PDF back");
    assert!(!kept_entry.parked_path.exists());
    assert_eq!(report.trashed, vec![gone_entry.parked_path.clone()]);
    assert_eq!(*trashed.lock().unwrap(), vec![gone_entry.parked_path]);
    assert!(load_journal(&store).is_empty());
}

#[test]
fn missing_detection_respects_reachability_and_icloud_placeholders() {
    let dir = tempfile::tempdir().unwrap();
    let reachable = dir.path().join("Reachable");
    std::fs::create_dir_all(&reachable).unwrap();
    let present = reachable.join("present.pdf");
    let evicted = reachable.join("evicted.pdf");
    let deleted = reachable.join("deleted.pdf");
    std::fs::write(&present, b"ok").unwrap();
    std::fs::write(icloud_placeholder_path(&evicted).unwrap(), b"icloud").unwrap();

    assert!(pdf_exists_or_icloud(&present));
    assert!(pdf_exists_or_icloud(&evicted));
    assert!(!pdf_exists_or_icloud(&deleted));

    let unreachable = dir.path().join("UnmountedDrive");
    let offline_pdf = unreachable.join("offline.pdf");

    let projects = vec![
        ("p1".to_string(), Some(reachable.clone())),
        ("p2".to_string(), Some(unreachable)),
    ];
    let papers = vec![
        ("p1".to_string(), "present".to_string(), present.display().to_string()),
        ("p1".to_string(), "evicted".to_string(), evicted.display().to_string()),
        ("p1".to_string(), "deleted".to_string(), deleted.display().to_string()),
        ("p2".to_string(), "offline".to_string(), offline_pdf.display().to_string()),
    ];
    let previously_missing = HashSet::from(["present".to_string(), "evicted".to_string()]);
    let (missing, restored) = detect_missing_and_restored(&projects, &papers, &previously_missing);
    assert_eq!(missing, vec!["deleted".to_string()]);
    assert_eq!(restored, vec!["present".to_string(), "evicted".to_string()]);
}

#[test]
fn prune_missing_ignored_paths_drops_only_gone_files_in_reachable_folders() {
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join("still-here.pdf");
    let gone = dir.path().join("deleted.pdf");
    let offline = dir.path().join("missing-folder").join("paper.pdf");
    std::fs::write(&existing, b"ok").unwrap();

    let mut ignored = HashSet::from([
        normalize_path(&existing),
        normalize_path(&gone),
        offline.clone(),
    ]);
    assert!(prune_missing_ignored_paths(&mut ignored));
    assert!(ignored.contains(&normalize_path(&existing)));
    assert!(!ignored.contains(&normalize_path(&gone)));
    assert!(ignored.contains(&offline));
}

#[test]
fn relink_missing_pdf_merges_untouched_duplicate_and_refuses_screened_duplicate() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    let renamed = dir.path().join("renamed.pdf");
    let screened = dir.path().join("screened.pdf");
    write_blank_scan(&renamed);
    write_blank_scan(&screened);

    let (missing_id, untouched_id, screened_id) = app.with(|a, _, cx| {
        assert!(a.create_project("Relink Test", "", cx));
        let pid = a.workspace.as_ref().unwrap().project.id.clone();
        let missing = a
            .store
            .add_paper(&pid, "Original", "/nonexistent/orig.pdf", 2)
            .unwrap();
        let untouched = a
            .store
            .add_paper(&pid, "Auto dup", &renamed.display().to_string(), 1)
            .unwrap();
        let screened_dup = a
            .store
            .add_paper(&pid, "Screened dup", &screened.display().to_string(), 1)
            .unwrap();
        a.store
            .update_paper_user_decision(
                &screened_dup.id,
                &ReviewerDecision {
                    decision: Some(Decision::Include),
                    ..Default::default()
                },
            )
            .unwrap();
        let ws = crate::workspace::Workspace::load(
            &a.store,
            a.workspace.as_ref().unwrap().project.clone(),
            Some(&missing.id),
        )
        .unwrap();
        a.show_workspace(Some(ws), cx);
        if let Some(entry) = a.paper_mut(&missing.id) {
            entry.pdf = PdfState::Missing;
        }
        (missing.id, untouched.id, screened_dup.id)
    });

    assert!(app.read(|a| {
        let entry = a.workspace.as_ref().unwrap().paper(&missing_id).unwrap();
        ListFilter::MissingPdf.matches(entry)
    }));

    // Refuse relinking to a PDF owned by a paper with screening work.
    app.with(|a, _, cx| a.link_pdf(&missing_id, screened.clone(), cx));
    assert!(app.notice().contains("screening work"));
    assert_eq!(
        app.stored(&missing_id).unwrap().file_path,
        "/nonexistent/orig.pdf"
    );
    assert!(app.stored(&screened_id).is_some());

    // Merge away an untouched auto-imported duplicate cleanly.
    app.with(|a, _, cx| a.link_pdf(&missing_id, renamed.clone(), cx));
    assert_eq!(
        app.stored(&missing_id).unwrap().file_path,
        renamed.display().to_string()
    );
    assert!(app.stored(&untouched_id).is_none());
}

#[test]
fn share_modal_switches_between_folder_citations_and_prisma() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| {
        let pid = a.workspace.as_ref().unwrap().project.id.clone();
        let c_pop = a
            .store
            .add_criterion(&pid, "Pediatric population", "", CriterionKind::Inclusion, true)
            .unwrap();
        let ws = a.workspace.as_mut().unwrap();
        ws.criteria.push(c_pop.clone());
        for p in &mut ws.papers {
            p.paper.user_decision = None;
            p.paper.user_exclusion_criterion_id = None;
        }
        if let Some(p0) = ws.papers.get_mut(0) {
            p0.paper.user_decision = Some(Decision::Include);
            p0.paper.authors = Some("Smith, J.; Doe, A.".into());
            p0.paper.published_date = Some("2024-05-10".into());
        }
        if let Some(p1) = ws.papers.get_mut(1) {
            p1.paper.user_decision = Some(Decision::Exclude);
            p1.paper.user_exclusion_criterion_id = Some(c_pop.id);
        }
        a.open_share(ShareScope::Project, window, cx);
    });

    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        let summary = project_prisma_summary(ws);
        assert_eq!(summary.total_papers, ws.papers.len());
        assert_eq!(summary.included, 1);
        assert_eq!(summary.excluded, 1);
        assert_eq!(summary.exclusion_reasons[0].reason, "Pediatric population");
        assert_eq!(summary.exclusion_reasons[0].count, 1);

        let text = summary.to_plain_text(&ws.project.name);
        assert!(text.contains("PRISMA 2020 Screening Summary"));
        assert!(text.contains("Pediatric population: 1"));

        let ris_included = project_citations_export(ws, ExportPaperFilter::IncludedOnly, CitationFormat::Ris);
        let bib_all = project_citations_export(ws, ExportPaperFilter::All, CitationFormat::Bibtex);
        assert_eq!(ris_included.matches("TY  - JOUR").count(), 1);
        assert_eq!(bib_all.matches("@article{").count(), ws.papers.len());

        let ActiveModal::Share(state) = &a.modal else {
            panic!("expected share modal");
        };
        assert_eq!(state.project_mode, ProjectShareMode::Folder);
    });
}

#[test]
fn managed_project_folder_trash_only_touches_direct_unshared_children() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Locus");
    let child = root.join("Study A");
    let external = dir.path().join("External");
    std::fs::create_dir_all(&child).unwrap();
    std::fs::create_dir_all(&external).unwrap();

    assert!(is_managed_project_folder(&child, Some(&root), 1));
    assert!(!is_managed_project_folder(&child, Some(&root), 2));
    assert!(!is_managed_project_folder(&root, Some(&root), 1));
    assert!(!is_managed_project_folder(&external, Some(&root), 1));
    assert!(!is_managed_project_folder(&child, None, 1));

    let trashed = Arc::new(Mutex::new(Vec::new()));
    let trashed_ref = trashed.clone();
    let did_trash = trash_managed_project_folder(&child, Some(&root), 1, move |path| {
        trashed_ref.lock().unwrap().push(path.to_path_buf());
        Ok(())
    })
    .unwrap();
    assert!(did_trash);
    assert_eq!(*trashed.lock().unwrap(), vec![child]);

    let skipped = trash_managed_project_folder(&external, Some(&root), 1, |_| {
        panic!("external folder must never be trashed");
    })
    .unwrap();
    assert!(!skipped);
}

#[test]
fn vanished_project_folder_detection_respects_library_root_reachability() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Locus");
    std::fs::create_dir_all(&root).unwrap();
    let present = root.join("Present");
    std::fs::create_dir_all(&present).unwrap();
    let gone = root.join("DeletedInFinder");
    let external_gone = dir.path().join("ExternalGone");

    let projects = vec![
        ("p_present".to_string(), Some(present.clone())),
        ("p_gone".to_string(), Some(gone.clone())),
        ("p_ext".to_string(), Some(external_gone.clone())),
    ];

    // When library_root is reachable, only direct child `p_gone` is reported vanished.
    assert_eq!(
        detect_vanished_project_folders(Some(&root), &projects),
        vec!["p_gone".to_string()]
    );

    // When library_root is unmounted/unreachable, nothing is reported vanished or missing.
    let unmounted = dir.path().join("UnmountedLocus");
    let unmounted_projects = vec![("p_gone".to_string(), Some(unmounted.join("Study")))];
    assert!(detect_vanished_project_folders(Some(&unmounted), &unmounted_projects).is_empty());

    let papers = vec![
        (
            "p_gone".to_string(),
            "paper_in_gone".to_string(),
            gone.join("a.pdf").display().to_string(),
        ),
        (
            "p_ext".to_string(),
            "paper_in_ext".to_string(),
            external_gone.join("b.pdf").display().to_string(),
        ),
    ];
    let (missing, _) =
        detect_missing_and_restored_in_library(Some(&root), &projects, &papers, &HashSet::new());
    assert_eq!(missing, vec!["paper_in_gone".to_string()]);
}

#[test]
fn renaming_a_managed_project_renames_folder_and_updates_paper_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Locus");
    std::fs::create_dir_all(&root).unwrap();
    let mut app = TestApp::open(library(dir.path()));

    let pdf_src = dir.path().join("trial.pdf");
    write_blank_scan(&pdf_src);

    let (old_folder, paper_id) = app.with(|a, _, cx| {
        a.set_library_folder(root.clone(), cx).unwrap();
        assert!(a.create_project("Draft Name", "", cx));
        let ws = a.workspace.as_ref().unwrap();
        let folder = std::path::PathBuf::from(ws.project.folder_path.as_deref().unwrap());
        let dest = folder.join("trial.pdf");
        std::fs::copy(&pdf_src, &dest).unwrap();
        let pid = ws.project.id.clone();
        let paper = a
            .store
            .add_paper(&pid, "Trial", &dest.display().to_string(), 1)
            .unwrap();
        let loaded = crate::workspace::Workspace::load(&a.store, ws.project.clone(), None).unwrap();
        a.show_workspace(Some(loaded), cx);
        (folder, paper.id)
    });

    assert!(old_folder.is_dir());
    app.with(|a, _, cx| a.edit_project("Final Review", "", cx));

    let expected_folder = root.join("Final Review");
    assert!(!old_folder.exists());
    assert!(expected_folder.is_dir());
    assert!(expected_folder.join("trial.pdf").is_file());

    let stored_paper = app.stored(&paper_id).unwrap();
    assert_eq!(
        stored_paper.file_path,
        expected_folder.join("trial.pdf").display().to_string()
    );
    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        assert_eq!(
            ws.project.folder_path.as_deref(),
            Some(expected_folder.to_string_lossy().as_ref())
        );
    });
}
