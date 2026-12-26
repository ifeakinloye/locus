//! Tests for the tutorial project: starting it, starting again, hiding its notes, and leaving
//! every other project alone.

use locus_core::Decision;

use crate::modals::{ActiveModal, SettingsPage};
use crate::tutorial::TourStep;

use super::{TestApp, library};

fn started(dir: &std::path::Path) -> TestApp {
    let mut app = TestApp::open(library(dir));
    start(&mut app);
    app
}

fn start(app: &mut TestApp) {
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    app.settle();
    assert!(app.read(|a| a.tutorial_is_open() && !a.tutorial_opening));
}

fn step(app: &mut TestApp) -> Option<TourStep> {
    app.read(|a| a.tutorial_step())
}

#[test]
fn thirty_second_spatial_tour_advances_via_next_or_live_actions_with_no_ai() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    assert_eq!(step(&mut app), Some(TourStep::Projects));
    app.with(|a, _, cx| a.advance_tutorial_step(cx));
    assert_eq!(step(&mut app), Some(TourStep::Evidence));
    // Clicking p. 2 advances straight from Evidence to Decide.
    app.with(|a, _, _| a.tutorial_saw_quote(2));
    assert_eq!(step(&mut app), Some(TourStep::Decide));
    // Recording a decision advances straight to Done.
    app.keys("e");
    app.settle();
    assert_eq!(step(&mut app), Some(TourStep::Done));

    // Offline chat on Okafor still works with zero recorded usage.
    app.with(|a, window, cx| {
        a.chat_input.update(cx, |input, cx| {
            input.set_value(locus_core::STARTER_QUESTION, window, cx)
        });
        a.submit_chat(window, cx);
    });
    app.wait_until("the reply", |a| {
        a.current_reply().is_none()
            && a.current()
                .is_some_and(|e| e.chat.iter().any(|m| m.decision_proposal.is_some()))
    });
    app.read(|a| {
        let usage = a.store.summarize_usage(None).unwrap();
        assert!(
            usage.by_provider.is_empty(),
            "a built-in answer costs nothing"
        );
        let reply = a.current().unwrap().chat.last().unwrap();
        assert_eq!((&reply.provider, &reply.model), (&None, &None));
    });
}

#[test]
fn hidden_notes_stay_hidden_after_a_restart_and_return_with_a_new_tutorial() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    app.with(|a, _, cx| a.hide_tutorial_notes(cx));
    drop(app);

    let mut again = TestApp::open(library(dir.path()));
    let hidden = |a: &crate::app::LocusApp| a.tutorial.as_ref().unwrap().record.notes_hidden;
    assert!(again.read(hidden));
    assert!(
        again.read(|a| a.tutorial_is_open()),
        "the project is still there"
    );
    start(&mut again);
    assert!(!again.read(hidden));
}

#[test]
fn starting_again_replaces_the_old_tutorial_in_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    app.keys("e");
    app.settle();
    let old = app.read(|a| a.tutorial.as_ref().unwrap().record.clone());
    let other = app.with(|a, _, cx| {
        let other = a.store.create_project("Real review", "").unwrap();
        a.projects.push(other.clone());
        cx.notify();
        other.id
    });

    // From Settings, the way most restarts start.
    app.with(|a, window, cx| a.open_settings_page(SettingsPage::General, window, cx));
    start(&mut app);
    app.read(|a| {
        assert!(matches!(a.modal, ActiveModal::None));
        let new = &a.tutorial.as_ref().unwrap().record;
        assert_ne!(new.project_id, old.project_id);
        let ids: Vec<&str> = a.projects.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, [new.project_id.as_str(), other.as_str()]);
        assert!(a.store.get_project(&old.project_id).unwrap().is_none());
        let papers = &a.workspace.as_ref().unwrap().papers;
        assert!(papers.iter().all(|e| e.paper.user_decision.is_none()));
    });
}

#[test]
fn starting_again_keeps_a_tutorial_with_other_papers_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    let pdf = dir.path().join("mine.pdf");
    std::fs::write(&pdf, b"mine").unwrap();
    let old = app.read(|a| {
        let id = a.tutorial.as_ref().unwrap().record.project_id.clone();
        let paper = a
            .store
            .add_paper(&id, "Mine", &pdf.display().to_string(), 1)
            .unwrap();
        a.store
            .set_user_decision(&paper.id, Some(Decision::Include), None, None)
            .unwrap();
        id
    });
    start(&mut app);
    app.read(|a| {
        let kept = a.projects.iter().find(|p| p.id == old).unwrap();
        assert_eq!(kept.name, "Earlier tutorial");
        assert_eq!(a.store.list_papers(&old).unwrap().len(), 4);
        assert!(!a.is_tutorial(&old), "it is an ordinary project now");
    });
    assert_eq!(std::fs::read(&pdf).unwrap(), b"mine");
}

#[test]
fn a_new_library_folder_leaves_the_tutorial_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    let root = dir.path().join("Locus");
    std::fs::create_dir(&root).unwrap();
    app.with(|a, _, cx| a.set_library_folder(root.clone(), cx))
        .unwrap();
    app.settle();
    app.read(|a| {
        let id = &a.tutorial.as_ref().unwrap().record.project_id;
        assert_eq!(a.store.get_project(id).unwrap().unwrap().folder_path, None);
    });
    assert!(!root.join("Tutorial").exists());
}

#[test]
fn from_a_replayed_welcome_the_tutorial_opens_without_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    app.with(|a, window, cx| {
        a.open_onboarding(true, window, cx);
        assert!(a.leave_onboarding(window, cx), "a replay");
        assert!(matches!(a.modal, ActiveModal::None));
        a.open_tutorial_project(window, cx);
    });
    app.settle();
    assert!(app.read(|a| a.tutorial_is_open() && matches!(a.modal, ActiveModal::None)));
}

#[test]
fn leaving_tutorial_for_another_project_removes_it_and_notifies() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    let tut_id = app.read(|a| a.tutorial.as_ref().unwrap().record.project_id.clone());
    app.with(|a, _, cx| {
        let other = a.store.create_project("Real review", "").unwrap();
        a.projects.push(other.clone());
        a.open_project(&other.id, cx);
    });
    app.settle();
    assert_eq!(step(&mut app), None);
    app.read(|a| {
        assert!(!a.tutorial_is_open());
        assert!(a.tutorial.is_none());
        assert!(a.store.get_project(&tut_id).unwrap().is_none());
        assert!(!a.projects.iter().any(|p| p.id == tut_id));
        assert_eq!(
            a.notice.as_ref().map(|n| n.text.as_str()),
            Some("Removed tutorial project")
        );
    });
}

#[test]
fn leaving_tutorial_keeps_project_if_user_added_own_paper() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    let pdf = dir.path().join("custom.pdf");
    std::fs::write(&pdf, b"custom").unwrap();
    let tut_id = app.read(|a| {
        let id = a.tutorial.as_ref().unwrap().record.project_id.clone();
        a.store
            .add_paper(&id, "My PDF", &pdf.display().to_string(), 1)
            .unwrap();
        id
    });
    app.with(|a, _, cx| {
        let other = a.store.create_project("Real review", "").unwrap();
        a.projects.push(other.clone());
        a.open_project(&other.id, cx);
    });
    app.settle();
    app.read(|a| {
        assert!(a.tutorial.is_none());
        assert!(a.store.get_project(&tut_id).unwrap().is_some());
        assert!(a.projects.iter().any(|p| p.id == tut_id));
    });
}

#[test]
fn coming_back_to_a_project_opens_the_paper_that_was_left() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    let (first, second, second_paper) = app.with(|a, _, cx| {
        let p1 = a.store.create_project("Alpha", "").unwrap();
        let p2 = a.store.create_project("Beta", "").unwrap();
        let pdf1 = dir.path().join("a.pdf");
        let pdf2 = dir.path().join("b.pdf");
        std::fs::write(&pdf1, b"%PDF-1.4").unwrap();
        std::fs::write(&pdf2, b"%PDF-1.4").unwrap();
        a.store
            .add_paper(&p1.id, "First paper", &pdf1.display().to_string(), 1)
            .unwrap();
        let second_paper = a
            .store
            .add_paper(&p1.id, "Second paper", &pdf2.display().to_string(), 1)
            .unwrap();
        a.projects.push(p1.clone());
        a.projects.push(p2.clone());
        a.open_project(&p1.id, cx);
        (p1.id, p2.id, second_paper.id)
    });
    app.settle();
    app.with(|a, _, cx| a.select_paper(1, cx));
    app.settle();
    assert!(app.read(|a| a.is_current(&second_paper)));
    app.with(|a, _, cx| a.open_project(&second, cx));
    app.settle();
    app.with(|a, _, cx| a.open_project(&first, cx));
    app.settle();
    assert!(app.read(|a| a.is_current(&second_paper)));
}

#[test]
fn offline_chat_on_okafor_proposes_exclude_only_for_results_question() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = started(dir.path());
    app.with(|a, _, cx| {
        a.select_paper(2, cx);
    });
    app.settle();
    let ask = |app: &mut TestApp, question: &str| {
        let before = app.read(|a| a.current().unwrap().chat.len());
        app.with(|a, window, cx| {
            a.chat_input
                .update(cx, |input, cx| input.set_value(question, window, cx));
            a.submit_chat(window, cx);
        });
        app.wait_until("the reply", |a| {
            a.current_reply().is_none() && a.current().unwrap().chat.len() == before + 2
        });
    };
    ask(&mut app, "Hello");
    assert!(app.read(|a| !a
        .current()
        .unwrap()
        .chat
        .iter()
        .any(|m| m.decision_proposal.is_some())));
    ask(&mut app, locus_core::STARTER_QUESTION);
    assert!(app.read(|a| a
        .current()
        .unwrap()
        .chat
        .iter()
        .any(|m| m.decision_proposal.is_some())));
}
