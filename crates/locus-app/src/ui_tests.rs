//! The whole app in an offscreen window: real store, real PDFs, real text layout, real keys.
//!
//! `cargo test -p locus-app draws_every_view -- --ignored` also saves pictures of each view to
//! `$LOCUS_SHOTS`, which needs a GPU.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, AppContext, Context, Entity, HeadlessAppContext, Keystroke, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, TouchPhase, Window, point, px, size,
};
use gpui_component::Root;
use locus_ai::{AiError, ProviderKind, StreamEvent};
use locus_core::{
    ChatRole, Decision, DecisionChangeProposal, DualAgreementStatus, PaperStatus, ProposalStatus,
    ThemePreference,
};

use crate::ai_bridge::tests::{outcome, output};
use crate::app::{
    ChatContext, FlashKind, FlashPhase, HighlightSource, LocusApp, MAX_DENSITY, NoticeAction,
    SettleMotion,
};
use crate::cli::{CliConfig, RightTab, WorkspaceSource};
use crate::drag::{DragAim, DropZone};
use crate::export::project_csv;
use crate::modals::{ActiveModal, ModalKind, ResetScope, SettingsPage, ShareScope};
use crate::session::{Session, new_uuid};
use crate::sidebar::{DIVIDER_H, ListMenu, ListRow, row_height};
use crate::swipe::{SwipePhase, TITLE_GAP};
use crate::thinking::reading;
use crate::ui::AppAssets;
use crate::workspace::{
    HistoryStep, ListFilter, ListSort, PaperJob, PdfState, RowStatus, SettledFilter,
};

mod files;
mod footer;
mod presence;
mod providers;
mod review;
mod tutorial;

const LAPTOP: (f32, f32) = (1440.0, 900.0);
const NARROW: (f32, f32) = (960.0, 906.0);

struct TestApp {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    app: Entity<LocusApp>,
}

impl TestApp {
    fn open(source: WorkspaceSource) -> Self {
        Self::open_with(source, LAPTOP, ThemePreference::Light)
    }

    fn demo() -> Self {
        Self::open(WorkspaceSource::Demo)
    }

    fn open_with(source: WorkspaceSource, (w, h): (f32, f32), theme: ThemePreference) -> Self {
        let mut cx = HeadlessAppContext::with_platform(
            text_system(),
            Arc::new(AppAssets),
            gpui_platform::current_headless_renderer,
        );
        cx.allow_parking();
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::app::bind_keys(cx);
        });
        let session = Session::open(&source);
        let config = CliConfig {
            source,
            theme: Some(theme),
            tab: None,
            modal: None,
            expanded: false,
            bench: false,
            onboarding: Some(false),
        };
        let mut app = None;
        let window = cx
            .open_window(size(px(w), px(h)), |window, cx| {
                let view = cx.new(|cx| LocusApp::new(config, session, Instant::now(), window, cx));
                app = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .unwrap();
        let mut this = Self {
            cx,
            window: window.into(),
            app: app.unwrap(),
        };
        this.settle();
        this
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.advance_clock(Duration::from_millis(400));
        self.cx.run_until_parked();
    }

    /// Wait for work on the Tokio runtime, which runs on real time.
    fn wait_until(&mut self, what: &str, done: impl Fn(&LocusApp) -> bool) {
        let started = Instant::now();
        while !self.read(&done) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
            self.cx.run_until_parked();
        }
    }

    fn with<R>(
        &mut self,
        f: impl FnOnce(&mut LocusApp, &mut Window, &mut Context<LocusApp>) -> R,
    ) -> R {
        let app = self.app.clone();
        let result = self
            .cx
            .update_window(self.window, |_, window, cx| {
                app.update(cx, |app, cx| f(app, window, cx))
            })
            .unwrap();
        self.settle();
        result
    }

    fn read<R>(&mut self, f: impl FnOnce(&LocusApp) -> R) -> R {
        let app = self.app.clone();
        self.cx.update(|cx| f(app.read(cx)))
    }

    fn keys(&mut self, keystrokes: &'static str) {
        for key in keystrokes.split(' ') {
            let key = Keystroke::parse(key).unwrap();
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.dispatch_keystroke(key, cx);
                })
                .unwrap();
            self.settle();
        }
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let key = Keystroke {
                key: c.to_string(),
                key_char: Some(c.to_string()),
                ..Default::default()
            };
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.dispatch_keystroke(key, cx);
                })
                .unwrap();
        }
        self.settle();
    }

    fn mouse(&mut self, input: PlatformInput) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(input, cx);
            })
            .unwrap();
        self.settle();
    }

    fn press(&mut self, position: Point<Pixels>, click_count: usize) {
        self.mouse(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
        self.mouse(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count,
            ..Default::default()
        }));
    }

    fn release(&mut self, position: Point<Pixels>) {
        self.mouse(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }));
    }

    fn click(&mut self, position: Point<Pixels>, click_count: usize) {
        self.press(position, click_count);
        self.release(position);
    }

    /// Press a decision key and stay on the paper, as clicking its row in time would.
    fn keys_staying(&mut self, key: &'static str) {
        let at = self.read(|a| a.workspace.as_ref().unwrap().selected);
        self.keys(key);
        self.with(|a, _, cx| a.select_paper(at, cx));
    }

    fn selected(&mut self) -> usize {
        self.read(|a| a.workspace.as_ref().unwrap().selected)
    }

    /// The papers above the Settled header.
    fn active_papers(&mut self) -> Vec<usize> {
        self.read(|a| {
            a.list_rows()
                .into_iter()
                .map_while(|row| match row {
                    ListRow::Paper(idx) => Some(idx),
                    _ => None,
                })
                .collect()
        })
    }

    /// One step of a trackpad swipe over the sidebar. No time passes.
    fn scroll_sidebar(&mut self, dx: f32, phase: TouchPhase) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: point(px(120.), px(400.)),
                        delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
                        touch_phase: phase,
                        ..Default::default()
                    }),
                    cx,
                );
                window.draw(cx).clear(cx);
            })
            .unwrap();
    }

    fn open_project_id(&mut self) -> String {
        self.read(|a| a.workspace.as_ref().unwrap().project.id.clone())
    }

    /// Answer the open "remove this paper?" or "reset?" question with yes.
    fn confirm_dialog(&mut self) {
        self.with(|a, window, cx| {
            let (id, reset) = match &a.modal {
                ActiveModal::ConfirmRemove { paper_id, .. } => (paper_id.clone(), None),
                ActiveModal::ConfirmReset {
                    paper_id, scope, ..
                } => (paper_id.clone(), Some(*scope)),
                _ => panic!("nothing is waiting to be confirmed"),
            };
            a.confirm(&id, reset, window, cx);
        });
    }

    /// Where the middle of a phrase is on screen.
    fn on_page(&mut self, page: usize, phrase: &str, fraction: f32) -> Point<Pixels> {
        self.read(|app| {
            let text = app.current().unwrap().pdf.text().unwrap();
            let rect = text.pages[page].locate(phrase, 0)[0];
            let layout = app.page_layout();
            let bounds = app.pdf_scroll.bounds();
            let offset = app.pdf_scroll.offset();
            let left = (f32::from(bounds.size.width).max(layout.page_w) - layout.page_w) / 2.0;
            point(
                bounds.origin.x
                    + offset.x
                    + px(left + (rect.x + rect.w * fraction) * layout.page_w),
                bounds.origin.y + offset.y + px(layout.y_of(page, rect.y + rect.h / 2.0)),
            )
        })
    }

    fn saved_decision(&mut self) -> Option<Decision> {
        self.read(|app| {
            let id = &app.current().unwrap().paper.id;
            app.store.get_paper(id).unwrap().unwrap().user_decision
        })
    }

    fn notice(&mut self) -> String {
        self.read(|app| app.notice.as_ref().map(|n| n.text.clone()))
            .unwrap_or_default()
    }

    fn hover(&mut self, x: f32, y: f32) {
        // Entering a row reveals its remove button, which only then can be hovered.
        for x in [x - 1., x] {
            self.mouse(PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(y)),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }));
        }
        self.cx.advance_clock(Duration::from_millis(600));
        self.settle();
    }

    /// Springs follow real time, one step for each frame drawn.
    fn finish_springs(&mut self) {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(16));
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                })
                .unwrap();
            self.cx.run_until_parked();
        }
    }

    /// The swipe's spring follows the app's clock, one step for each frame drawn.
    fn finish_swipe(&mut self) {
        self.run_frames(60);
    }

    /// Draw frames with the app's clock moving between them.
    fn run_frames(&mut self, frames: usize) {
        for _ in 0..frames {
            self.cx.advance_clock(Duration::from_millis(16));
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .unwrap();
            self.cx.run_until_parked();
        }
    }

    fn save_picture(&mut self, name: &str) {
        self.settle();
        let picture = self.cx.capture_screenshot(self.window).unwrap();
        let dir = PathBuf::from(std::env::var("LOCUS_SHOTS").unwrap());
        picture.save(dir.join(format!("{name}.png"))).unwrap();
    }
}

/// macOS allows the whole platform only on the main thread, and tests run on others.
fn text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    #[cfg(target_os = "macos")]
    return Arc::new(gpui_platform_apple::AppleTextSystem::new());
    #[cfg(not(target_os = "macos"))]
    return gpui_platform::current_platform(true).text_system();
}

fn library(dir: &Path) -> WorkspaceSource {
    WorkspaceSource::Database(dir.join("locus.db"))
}

fn write_pdf(path: &Path, objects: &[&[u8]]) {
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n", i + 1).bytes());
        pdf.extend(*body);
        pdf.extend(b"\nendobj\n");
    }
    let (xref, count) = (pdf.len(), objects.len() + 1);
    pdf.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    let trailer = format!("trailer << /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
    pdf.extend(trailer.bytes());
    std::fs::write(path, pdf).unwrap();
}

/// A page with a drawing on it and no text at all.
fn write_blank_scan(path: &Path) {
    write_pdf(
        path,
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
            b"<< /Length 27 >>\nstream\n0.6 g 90 500 400 90 re f  \nendstream",
        ],
    );
}

/// The first page of `source` as a photograph of itself, as a scanner makes.
fn write_scan_of(source: &Path, path: &Path) {
    let page = locus_pdf::PdfDocument::open(source)
        .unwrap()
        .render_page(0, 2.0)
        .unwrap();
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray \
         /BitsPerComponent 8 /Length {} >>\nstream\n",
        page.width,
        page.height,
        page.width * page.height,
    )
    .into_bytes();
    image.extend(page.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[0]));
    image.extend(b"\nendstream");
    write_pdf(
        path,
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
              /Resources << /XObject << /Scan 5 0 R >> >> >>",
            b"<< /Length 31 >>\nstream\nq 612 0 0 792 0 0 cm /Scan Do Q\nendstream",
            &image,
        ],
    );
}

#[test]
fn decisions_from_the_keyboard_are_saved_and_can_be_undone() {
    let mut app = TestApp::demo();
    assert_eq!(app.saved_decision(), None);

    app.keys_staying("e");
    assert_eq!(app.saved_decision(), Some(Decision::Exclude));
    assert_eq!(
        app.read(|a| a.current().unwrap().paper.user_exclusion_criterion_id.clone()),
        None,
        "excluding never silently copies the AI's exclusion criterion"
    );

    app.keys_staying("i");
    assert_eq!(app.saved_decision(), Some(Decision::Include));
    app.keys("cmd-z");
    assert_eq!(app.saved_decision(), Some(Decision::Exclude));
    assert_eq!(app.notice(), "Decision undone");
    app.keys("cmd-z");
    assert_eq!(app.saved_decision(), None);
    app.keys("cmd-shift-z");
    assert_eq!(app.saved_decision(), Some(Decision::Exclude));
    app.keys("cmd-z cmd-z");
    assert_eq!(app.notice(), "Nothing to undo");
}

#[test]
fn typing_a_question_never_screens_the_paper() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| {
        a.show_tab(RightTab::Chat, cx);
        a.chat_input.update(cx, |input, cx| input.focus(window, cx));
    });
    app.type_text("include");
    assert_eq!(app.saved_decision(), None);
    let typed = app.with(|a, _, cx| a.chat_input.read(cx).value().to_string());
    assert_eq!(typed, "include");
    app.keys("escape i");
    assert_eq!(app.saved_decision(), Some(Decision::Include));
}

#[test]
fn a_restart_brings_back_the_project_paper_tab_and_decision() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = TestApp::open(library(dir.path()));
    assert!(first.read(|a| a.workspace.is_none()));
    first.with(|a, window, cx| a.open_tutorial_project(window, cx));
    first.keys("j u tab");
    let paper = first.read(|a| a.current().unwrap().paper.title.clone());
    drop(first);

    let mut second = TestApp::open(library(dir.path()));
    assert_eq!(
        second.read(|a| a.current().unwrap().paper.title.clone()),
        paper
    );
    assert_eq!(second.read(|a| a.right_tab), RightTab::Criteria);
    assert_eq!(second.saved_decision(), Some(Decision::Unsure));
}

#[test]
fn ai_results_are_saved_without_touching_the_reviewers_decision() {
    let mut app = TestApp::demo();
    app.keys_staying("i");
    let (paper, project, criterion) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    let results = outcome(
        &paper,
        &project,
        Ok(output(
            ProviderKind::Claude,
            &criterion,
            Some(Decision::Exclude),
        )),
        Some(output(
            ProviderKind::Codex,
            &criterion,
            Some(Decision::Include),
        )),
    );
    assert!(app.with(|a, _, cx| a.finish_screening(results, cx)));

    assert_eq!(app.saved_decision(), Some(Decision::Include));
    app.read(|a| {
        let entry = a.current().unwrap();
        assert_eq!(entry.paper.ai_suggestion, Some(Decision::Exclude));
        assert_eq!(entry.status(), RowStatus::Decided(Decision::Include));
        assert_eq!(
            entry.agreement(),
            DualAgreementStatus::Disagreed {
                primary: Decision::Exclude,
                secondary: Decision::Include
            }
        );
        assert_eq!(a.store.list_screening_runs(&paper).unwrap().len(), 2);
        let used = a.store.summarize_usage(None).unwrap();
        assert_eq!(used.totals.call_count, 2);
        assert_eq!(used.totals.total_tokens(), 240);
    });
}

#[test]
fn a_failed_analysis_explains_itself_and_keeps_earlier_results() {
    let mut app = TestApp::demo();
    let (paper, project, before) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        let entry = ws.current().unwrap();
        (
            entry.paper.id.clone(),
            ws.project.id.clone(),
            entry.assessments.clone(),
        )
    });
    let results = outcome(
        &paper,
        &project,
        Err(AiError::MissingBinary("claude".into())),
        None,
    );
    assert!(!app.with(|a, _, cx| a.finish_screening(results, cx)));
    app.read(|a| {
        let entry = a.current().unwrap();
        assert_eq!(entry.paper.status, PaperStatus::Error);
        assert_eq!(
            entry.paper.error_message.as_deref(),
            Some("Claude isn't installed.")
        );
        assert_eq!(entry.assessments, before);
    });
}

#[test]
fn chat_can_only_change_a_decision_when_it_is_accepted() {
    let mut app = TestApp::demo();
    let propose = |app: &mut TestApp| {
        app.with(|a, _, cx| {
            let id = new_uuid();
            let paper_id = a.current().unwrap().paper.id.clone();
            let mut message = a.current().unwrap().chat[1].clone();
            message.id = id.clone();
            message.decision_proposal = Some(DecisionChangeProposal {
                suggested_decision: Decision::Include,
                reason: "A subgroup qualifies".into(),
                primary_criterion_id: None,
                status: ProposalStatus::Pending,
            });
            a.store.save_chat_message(&message).unwrap();
            a.paper_mut(&paper_id).unwrap().chat.push(message);
            cx.notify();
            id
        })
    };
    let ignored = propose(&mut app);
    assert_eq!(app.saved_decision(), None);
    app.with(|a, _, cx| a.respond_to_proposal(&ignored, false, cx));
    assert_eq!(app.saved_decision(), None);

    let accepted = propose(&mut app);
    app.with(|a, _, cx| a.respond_to_proposal(&accepted, true, cx));
    assert_eq!(app.saved_decision(), Some(Decision::Include));
    let statuses: Vec<_> = app.read(|a| {
        let paper = &a.current().unwrap().paper.id;
        let chat = a.store.list_chat_messages(paper).unwrap();
        chat.iter()
            .filter_map(|m| m.decision_proposal.as_ref().map(|p| p.status))
            .collect()
    });
    assert_eq!(
        statuses,
        [ProposalStatus::Ignored, ProposalStatus::Accepted]
    );
    app.keys("cmd-z");
    assert_eq!(app.saved_decision(), None, "accepting can be undone");
}

#[test]
fn a_demo_question_streams_an_answer_and_saves_both() {
    let mut app = TestApp::demo();
    let before = app.read(|a| a.current().unwrap().chat.len());
    app.with(|a, window, cx| {
        a.chat_input.update(cx, |input, cx| {
            input.set_value("Were adolescents included?", window, cx);
        });
        a.submit_chat(window, cx);
        assert!(a.current_reply().is_some());
    });
    app.wait_until("the reply", |a| a.current_reply().is_none());
    app.read(|a| {
        let entry = a.current().unwrap();
        assert_eq!(entry.chat.len(), before + 2);
        let saved = a.store.list_chat_messages(&entry.paper.id).unwrap();
        assert_eq!(saved.len(), before + 2);
        assert_eq!(saved.last().unwrap().role, ChatRole::Assistant);
        assert!(!saved.last().unwrap().content.is_empty());
    });
}

#[test]
fn find_steps_through_matches_and_escape_closes_it() {
    let mut app = TestApp::demo();
    app.keys("cmd-f");
    app.type_text("clinic");
    let count = app.read(|a| a.find.as_ref().unwrap().hits.len());
    assert!(count > 2, "found {count}");
    let active = |app: &mut TestApp| app.read(|a| a.find.as_ref().unwrap().active);
    app.keys("enter");
    assert_eq!(active(&mut app), 1);
    app.keys("shift-enter shift-enter");
    assert_eq!(active(&mut app), count - 1, "wraps around");
    assert!(
        app.read(|a| a.pdf_scroll.offset().y) < px(0.),
        "scrolled to it"
    );
    app.keys("escape");
    assert!(app.read(|a| a.find.is_none()));
    assert_eq!(app.saved_decision(), None);
}

#[test]
fn dialogs_take_the_keyboard_until_escape() {
    let mut app = TestApp::demo();
    for kind in [
        ModalKind::NewProject,
        ModalKind::Protocol,
        ModalKind::Flags,
        ModalKind::Calibration,
        ModalKind::Shortcuts,
    ] {
        app.with(|a, window, cx| a.open_modal(kind, window, cx));
        app.keys("e cmd-f");
        assert_eq!(app.saved_decision(), None, "{kind:?}");
        assert!(app.read(|a| a.find.is_none()), "{kind:?}");
        app.keys("escape");
        assert!(
            app.read(|a| matches!(a.modal, ActiveModal::None)),
            "{kind:?}"
        );
    }
}

#[test]
fn text_is_selected_by_word_line_and_drag() {
    let mut app = TestApp::demo();
    let quote = |app: &mut TestApp| {
        app.read(|a| a.text_sel.as_ref().map(|(_, s)| s.quote.clone()))
            .unwrap_or_default()
    };
    let word = app.on_page(0, "suicidal", 0.5);
    app.click(word, 2);
    assert_eq!(quote(&mut app), "suicidal");
    assert!(app.read(|a| a.over_text));
    app.click(word, 3);
    assert!(quote(&mut app).starts_with("Individuals with acute suicidal ideation"));

    let from = app.on_page(0, "Individuals", 0.02);
    let to = app.on_page(0, "ideation", 0.98);
    app.press(from, 1);
    app.mouse(PlatformInput::MouseMove(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    }));
    app.release(to);
    assert_eq!(quote(&mut app), "Individuals with acute suicidal ideation");

    app.keys("cmd-c");
    assert_eq!(app.notice(), "Copied");
    app.with(|a, window, cx| a.ask_about_selection(window, cx));
    let typed = app.with(|a, _, cx| a.chat_input.read(cx).value().to_string());
    assert_eq!(typed, "");
    assert_eq!(
        app.read(|a| a.chat_context.clone()),
        Some(ChatContext::Quote {
            page: 1,
            quote: "Individuals with acute suicidal ideation".into()
        })
    );
    assert_eq!(app.read(|a| a.right_tab), RightTab::Chat);
}

#[test]
fn clicking_evidence_or_a_flag_in_the_paper_focuses_it() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| a.show_tab(RightTab::Chat, cx));
    let evidence = app.on_page(0, "pragmatic two-arm", 0.5);
    app.click(evidence, 1);
    assert_eq!(app.read(|a| a.right_tab), RightTab::Criteria);
    let source = app.read(|a| a.active_highlight.as_ref().unwrap().source.clone());
    assert!(matches!(source, HighlightSource::Citation(_)));
    assert_eq!(app.read(|a| a.zoom_pct), 170);
    app.with(|a, _, cx| a.back_to_reading(cx));
    app.finish_springs();

    let flag = app.on_page(0, "outpatient clinics", 0.5);
    app.click(flag, 1);
    let source = app.read(|a| a.active_highlight.as_ref().unwrap().source.clone());
    assert!(matches!(source, HighlightSource::Flag(_)));
}

#[test]
fn zooming_keeps_the_reader_in_place() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        a.reveal(2, None);
        cx.notify();
    });
    let anchor = |app: &mut TestApp| {
        app.read(|a| {
            let (top, bottom) = a.viewport_y();
            a.page_layout().anchor_at((top + bottom) / 2.0)
        })
    };
    let before = anchor(&mut app);
    app.keys("= =");
    assert_eq!(app.read(|a| (a.zoom_pct, a.drawn_zoom_pct)), (130, 130));
    let after = anchor(&mut app);
    assert_eq!(before.0, after.0);
    assert!((before.1 - after.1).abs() < 0.01, "{before:?} {after:?}");
    app.keys("0");
    assert_eq!(app.read(|a| a.zoom_pct), 100);
}

#[test]
fn ui_text_size_hotkeys_scale_clamp_and_reset() {
    let mut app = TestApp::demo();
    let (k_eq, k_plus, k_minus, k_zero) = if cfg!(target_os = "macos") {
        ("cmd-=", "cmd-+", "cmd--", "cmd-0")
    } else {
        ("ctrl-=", "ctrl-+", "ctrl--", "ctrl-0")
    };

    assert_eq!(app.read(|a| a.settings.appearance.text_scale_pct), 100);
    assert_eq!(app.read(|a| a.zoom_pct), 100);

    // Cmd/Ctrl + = and Cmd/Ctrl + + increase UI text size without changing PDF zoom.
    app.keys(k_eq);
    app.keys(k_plus);
    assert_eq!(app.read(|a| a.settings.appearance.text_scale_pct), 120);
    assert_eq!(app.read(|a| a.zoom_pct), 100);
    app.with(|_, window, _| {
        assert!((f32::from(window.rem_size()) - 19.2).abs() < 0.01);
    });

    // Cmd/Ctrl + - decreases UI text size and clamps at 80%.
    for _ in 0..8 {
        app.keys(k_minus);
    }
    assert_eq!(app.read(|a| a.settings.appearance.text_scale_pct), 80);
    app.with(|_, window, _| {
        assert!((f32::from(window.rem_size()) - 12.8).abs() < 0.01);
    });

    // Clamps cleanly at 150%.
    for _ in 0..10 {
        app.keys(k_eq);
    }
    assert_eq!(app.read(|a| a.settings.appearance.text_scale_pct), 150);
    app.with(|_, window, _| {
        assert!((f32::from(window.rem_size()) - 24.0).abs() < 0.01);
    });

    // Cmd/Ctrl + 0 resets to 100%.
    app.keys(k_zero);
    assert_eq!(app.read(|a| a.settings.appearance.text_scale_pct), 100);
    app.with(|_, window, _| {
        assert!((f32::from(window.rem_size()) - 16.0).abs() < 0.01);
    });
}

#[test]
fn protocol_edits_are_saved_as_they_are_made() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| a.open_modal(ModalKind::Protocol, window, cx));
    let project = app.read(|a| a.workspace.as_ref().unwrap().project.id.clone());
    app.with(|a, _, cx| {
        a.add_criterion(
            &project,
            "Published in English",
            "",
            locus_core::CriterionKind::Inclusion,
            true,
            cx,
        );
        let last = a.criteria()[4].id.clone();
        a.move_criterion(&last, -1, cx);
        let first = a.criteria()[0].id.clone();
        a.move_criterion(&first, -1, cx);
        a.edit_project("Renamed", "New protocol", cx);
        a.edit_project("  ", "New protocol", cx);
    });
    app.read(|a| {
        let titles = |criteria: &[locus_core::Criterion]| {
            criteria.iter().map(|c| c.title.clone()).collect::<Vec<_>>()
        };
        let saved = a.store.list_criteria(&project).unwrap();
        assert_eq!(saved[3].title, "Published in English");
        assert_eq!(titles(&saved), titles(a.criteria()));
        let saved = a.store.get_project(&project).unwrap().unwrap();
        assert_eq!(saved.name, "Renamed", "a blank name is not saved");
    });
}

#[test]
fn importing_skips_repeats_and_names_unreadable_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::demo();
    let known = app.read(|a| PathBuf::from(&a.current().unwrap().paper.file_path));
    let new = dir.path().join("new_trial.pdf");
    std::fs::copy(&known, &new).unwrap();
    let broken = dir.path().join("broken.pdf");
    std::fs::write(&broken, "not a pdf").unwrap();

    app.with(|a, _, cx| a.import_pdfs(vec![known.clone(), new.clone(), broken], cx));
    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        assert_eq!(ws.papers.len(), 7);
        let paper = &ws.current().unwrap().paper;
        assert_eq!(paper.title, "new trial");
        assert_eq!(paper.file_path, new.display().to_string(), "used in place");
        assert_eq!(paper.page_count, 3);
    });
    assert!(new.is_file());
    app.with(|a, _, cx| a.import_pdfs(vec![known], cx));
    assert_eq!(app.notice(), "That PDF is already in this project");
}

#[test]
fn deleting_a_project_opens_the_next_one_and_then_the_first_screen() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, _, cx| {
        assert!(a.create_project("First", "", cx));
        assert!(a.create_project("Second", "", cx));
        a.delete_open_project(cx);
    });
    let open = app.read(|a| a.workspace.as_ref().map(|ws| ws.project.name.clone()));
    assert_eq!(open.as_deref(), Some("First"));
    app.with(|a, _, cx| a.delete_open_project(cx));
    assert!(app.read(|a| a.workspace.is_none() && a.projects.is_empty()));
    assert!(app.read(|a| a.store.list_projects().unwrap().is_empty()));
}

#[test]
fn a_missing_file_says_so_and_can_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    let path = app.read(|a| PathBuf::from(&a.current().unwrap().paper.file_path));
    let away = path.with_extension("moved");
    std::fs::rename(&path, &away).unwrap();
    app.with(|a, _, cx| a.retry_pdf(cx));
    app.read(|a| match &a.current().unwrap().pdf {
        PdfState::Error(problem) => assert_eq!(problem, "This PDF was moved or deleted."),
        _ => panic!("expected an error"),
    });
    std::fs::rename(&away, &path).unwrap();
    app.with(|a, _, cx| a.retry_pdf(cx));
    assert!(app.read(|a| a.current().unwrap().pdf.text().is_some()));
}

#[test]
fn the_ai_is_not_started_without_approved_criteria() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, _, cx| {
        assert!(a.create_project("Empty", "", cx));
        let project = a.workspace.as_ref().unwrap().project.id.clone();
        let paper = a
            .store
            .add_paper(&project, "Paper", "/none.pdf", 1)
            .unwrap();
        a.workspace
            .as_mut()
            .unwrap()
            .papers
            .push(crate::workspace::PaperEntry::new(paper));
        a.analyze_current_paper(cx);
        assert!(a.current().unwrap().job.is_none());
    });
    assert_eq!(app.notice(), "Approve at least one criterion first.");
}

#[test]
fn recognized_text_can_be_searched_and_an_empty_scan_says_so() {
    if locus_pdf::detect_ocr_backend() == locus_pdf::OcrBackend::Unavailable {
        eprintln!("skipped, no text recognition on this computer");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::demo();
    let original = app.read(|a| PathBuf::from(&a.current().unwrap().paper.file_path));
    let scan = dir.path().join("scan.pdf");
    write_scan_of(&original, &scan);
    app.with(|a, _, cx| a.import_pdfs(vec![scan], cx));
    app.wait_until("the scan to open", |a| a.current().unwrap().pdf.needs_ocr());
    app.with(|a, _, cx| a.run_ocr(cx));
    app.wait_until("recognition", |a| a.current().unwrap().ocr.is_none());
    assert_eq!(app.notice(), "Text recognized");
    app.keys("cmd-f");
    app.type_text("bipolar");
    app.read(|a| {
        assert!(!a.current().unwrap().pdf.needs_ocr());
        assert!(!a.current().unwrap().flag_hits.is_empty());
        assert_eq!(a.find.as_ref().unwrap().hits.len(), 1);
    });
    app.keys("escape");

    let id = app.with(|a, _, cx| {
        a.retry_pdf(cx);
        a.current().unwrap().paper.id.clone()
    });
    app.wait_until("the scan to open again", |a| {
        a.current().unwrap().pdf.text().is_some()
    });
    app.read(|a| {
        assert!(!a.store.load_paper_ocr_pages(&id).unwrap().is_empty());
        assert!(!a.current().unwrap().pdf.needs_ocr());
    });

    let blank = dir.path().join("blank.pdf");
    write_blank_scan(&blank);
    app.with(|a, _, cx| a.import_pdfs(vec![blank], cx));
    app.with(|a, _, cx| a.run_ocr(cx));
    app.wait_until("recognition", |a| a.current().unwrap().ocr.is_none());
    assert_eq!(app.notice(), "No readable text found in this scan");
}

#[test]
fn a_reviewlens_library_is_imported_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("projects.json");
    std::fs::write(&file, "{ not json").unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, _, cx| {
        a.reviewlens_file = Some(file.clone());
        a.import_reviewlens_library(cx);
    });
    assert!(app.notice().starts_with("Couldn't import from ReviewLens."));
    assert!(
        app.read(|a| a.reviewlens_file.is_some()),
        "can be tried again"
    );

    let legacy = r#"{
        "schemaVersion": 1,
        "projects": [{ "id": "P1", "name": "Hospital medicine", "templateProtocol": "",
            "flags": [], "pdfIDs": ["D1"], "isExpanded": true }],
        "pdfs": [{ "id": "D1", "projectID": "P1", "displayName": "Old paper",
            "originalFileName": "old.pdf", "originalFilePath": "/nowhere/old.pdf",
            "pageCount": 4, "chunkCount": 1 }]
    }"#;
    std::fs::write(&file, legacy).unwrap();
    app.with(|a, _, cx| {
        a.import_reviewlens_library(cx);
        a.import_reviewlens_library(cx);
    });
    assert_eq!(app.notice(), "Imported 1 project");
    app.read(|a| {
        assert_eq!(a.store.list_projects().unwrap().len(), 1);
        assert_eq!(
            a.workspace.as_ref().unwrap().project.name,
            "Hospital medicine"
        );
        assert_eq!(a.current().unwrap().paper.title, "Old paper");
    });
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        legacy,
        "left as it was"
    );
}

#[test]
fn a_batch_can_be_paused_and_cancelled() {
    let mut app = TestApp::demo();
    let waiting = app.read(|a| a.workspace.as_ref().unwrap().waiting_for_ai().len());
    app.with(|a, _, cx| {
        a.set_batch_paused(true, cx);
        a.analyze_all_unscreened(cx);
    });
    app.read(|a| {
        let batch = a.screening.batch_status().unwrap();
        assert!(waiting > 0 && batch.paused);
        assert_eq!((batch.total, batch.done), (waiting, 0));
        let papers = &a.workspace.as_ref().unwrap().papers;
        let queued = papers.iter().filter(|e| e.job == Some(PaperJob::Queued));
        assert_eq!(queued.count(), waiting);
    });
    app.with(|a, _, cx| a.cancel_batch(cx));
    app.wait_until("the queue to empty", |a| {
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .all(|e| e.job.is_none())
    });
    assert!(app.read(|a| a.screening.batch_status().is_none()));
}

#[test]
fn papers_that_fail_in_a_batch_can_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, _, cx| {
        assert!(a.create_project("Batch", "", cx));
        let project = a.workspace.as_ref().unwrap().project.id.clone();
        a.add_criterion(
            &project,
            "Trial",
            "",
            locus_core::CriterionKind::Inclusion,
            true,
            cx,
        );
        for name in ["one", "two"] {
            let path = dir.path().join(name).display().to_string();
            let paper = a.store.add_paper(&project, name, &path, 1).unwrap();
            a.workspace
                .as_mut()
                .unwrap()
                .papers
                .push(crate::workspace::PaperEntry::new(paper));
        }
        a.analyze_all_unscreened(cx);
    });
    let both_failed = |a: &LocusApp| {
        a.screening
            .batch_status()
            .is_some_and(|b| (b.total, b.done, b.failed) == (2, 2, 2))
    };
    app.wait_until("both to fail", both_failed);
    app.with(|a, _, cx| a.retry_failed(cx));
    app.wait_until("both to fail again", both_failed);
    app.read(|a| {
        let papers = &a.workspace.as_ref().unwrap().papers;
        assert!(papers.iter().all(|e| e.paper.status == PaperStatus::Error));
    });
}

fn reviewer_reason(app: &mut TestApp) -> Option<String> {
    app.read(|a| {
        let entry = a.current().unwrap();
        let saved = a.store.get_paper(&entry.paper.id).unwrap().unwrap();
        assert_eq!(
            saved.user_exclusion_criterion_id,
            entry.paper.user_exclusion_criterion_id
        );
        entry
            .exclusion_reason(a.criteria())
            .map(|c| c.title.clone())
    })
}

fn covidence_note_of_current(app: &mut TestApp) -> String {
    app.with(|a, _, cx| {
        a.copy_covidence_note(cx);
        cx.read_from_clipboard().unwrap().text().unwrap()
    })
}

#[test]
fn the_reviewer_can_change_the_exclusion_reason_and_exports_follow() {
    let mut app = TestApp::demo();
    app.keys("e");
    assert_eq!(
        reviewer_reason(&mut app),
        None,
        "excluding never silently copies the AI's exclusion criterion"
    );

    let trial = app.read(|a| a.criteria()[1].clone());
    app.with(|a, _, cx| a.set_exclusion_reason(Some(trial.id.clone()), cx));
    assert_eq!(reviewer_reason(&mut app), Some(trial.title.clone()));
    let note = covidence_note_of_current(&mut app);
    assert!(
        note.contains(&format!("Primary exclusion reason: {}", trial.title)),
        "{note}"
    );
    app.keys("e");
    assert_eq!(
        reviewer_reason(&mut app),
        Some(trial.title.clone()),
        "excluding again keeps the chosen reason"
    );

    app.with(|a, _, cx| a.set_exclusion_reason(None, cx));
    app.keys("e");
    assert_eq!(reviewer_reason(&mut app), None);
    let note = covidence_note_of_current(&mut app);
    assert!(note.starts_with("Decision: Exclude\nProtocol: "), "{note}");
    let csv_cols = |app: &mut TestApp| -> (String, String, String) {
        app.read(|a| {
            let csv_str = project_csv(a.workspace.as_ref().unwrap()).unwrap();
            let mut lines = csv_str.lines();
            let headers: Vec<&str> = lines.next().unwrap().split(',').collect();
            let h_idx = |name: &str| headers.iter().position(|h| *h == name).unwrap();
            let row = lines.find(|line| line.contains("Lindholm")).unwrap();
            let mut fields = Vec::new();
            let mut cur = String::new();
            let mut in_quotes = false;
            let mut chars = row.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '"' if in_quotes && chars.peek() == Some(&'"') => {
                        chars.next();
                        cur.push('"');
                    }
                    '"' => in_quotes = !in_quotes,
                    ',' if !in_quotes => {
                        fields.push(std::mem::take(&mut cur));
                    }
                    _ => cur.push(c),
                }
            }
            fields.push(cur);
            (
                fields[h_idx("Human Decision")].clone(),
                fields[h_idx("Primary Exclusion Reason")].clone(),
                fields[h_idx("AI 1 Suggestion")].clone(),
            )
        })
    };
    assert_eq!(
        csv_cols(&mut app),
        ("Exclude".into(), String::new(), "Exclude".into())
    );

    app.keys("cmd-z");
    assert_eq!(app.notice(), "Exclusion reason undone");
    assert_eq!(reviewer_reason(&mut app), Some(trial.title.clone()));
    assert_eq!(
        csv_cols(&mut app),
        ("Exclude".into(), trial.title.clone(), "Exclude".into())
    );
}

#[test]
fn a_note_is_saved_on_enter_and_on_leaving_and_keeps_the_decision() {
    let mut app = TestApp::demo();
    let saved = |app: &mut TestApp| {
        app.read(|a| {
            let id = &a.workspace.as_ref().unwrap().papers[1].paper.id;
            a.store.get_paper(id).unwrap().unwrap()
        })
    };
    app.keys("e");
    let decided = saved(&mut app);

    app.with(|a, window, cx| a.edit_note(window, cx));
    app.type_text("include supplement");
    app.keys("enter");
    let paper = saved(&mut app);
    assert_eq!(paper.user_note.as_deref(), Some("include supplement"));
    assert_eq!(paper.user_decision, Some(Decision::Exclude));
    assert_eq!(
        paper.user_exclusion_criterion_id,
        decided.user_exclusion_criterion_id
    );
    assert!(app.read(|a| a.note_editor.is_none()));
    assert!(covidence_note_of_current(&mut app).contains("Reviewer note: include supplement"));

    app.with(|a, window, cx| a.edit_note(window, cx));
    app.keys("cmd-a");
    app.type_text("ask authors");
    app.with(|a, window, cx| {
        a.focus_handle.focus(window, cx);
        a.select_paper(2, cx);
    });
    assert_eq!(saved(&mut app).user_note.as_deref(), Some("ask authors"));
    assert_eq!(
        app.read(|a| a.current().unwrap().paper.user_note.clone()),
        None
    );

    // The first paper with a note is excluded, so it is settled and out of j and k's way.
    app.with(|a, _, cx| a.select_paper(1, cx));
    app.keys("cmd-z");
    assert_eq!(app.notice(), "Note undone");
    assert_eq!(
        saved(&mut app).user_note.as_deref(),
        Some("include supplement")
    );
}

#[test]
fn removing_a_paper_keeps_its_file_and_selects_a_neighbor() {
    let mut app = TestApp::demo();
    let titles = |app: &mut TestApp| {
        app.read(|a| {
            let ws = a.workspace.as_ref().unwrap();
            let saved = a.store.list_papers(&ws.project.id).unwrap();
            assert_eq!(saved.len(), ws.papers.len());
            let current = ws.current().map(|e| e.paper.title.clone());
            (ws.papers.len(), current)
        })
    };
    let file = app.read(|a| PathBuf::from(&a.current().unwrap().paper.file_path));

    app.with(|a, window, cx| a.edit_note(window, cx));
    app.type_text("draft");
    app.keys("cmd-backspace");
    assert_eq!(titles(&mut app).0, 6, "typing never removes a paper");
    app.keys("escape cmd-backspace");
    assert_eq!(titles(&mut app).0, 6, "removal asks first");
    app.confirm_dialog();
    assert_eq!(app.notice(), "Removed from project");
    assert_eq!(titles(&mut app), (5, Some("Mendez et al., 2025".into())));
    assert!(file.is_file());

    app.with(|a, _, cx| {
        let first = a.workspace.as_ref().unwrap().papers[0].paper.id.clone();
        a.confirm_remove_paper(&first, cx);
    });
    assert_eq!(titles(&mut app), (4, Some("Mendez et al., 2025".into())));

    app.keys("j j j cmd-backspace");
    app.confirm_dialog();
    assert_eq!(titles(&mut app), (3, Some("Bauer et al., 2023".into())));
    for _ in 0..3 {
        app.keys("cmd-backspace");
        app.confirm_dialog();
    }
    assert_eq!(titles(&mut app), (0, None));
}

#[test]
fn question_mark_opens_the_shortcuts_unless_typing() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| a.edit_note(window, cx));
    app.type_text("why?");
    assert!(app.read(|a| matches!(a.modal, ActiveModal::None)));
    app.keys("escape ?");
    assert!(app.read(|a| matches!(
        &a.modal,
        ActiveModal::Settings(form) if form.page == SettingsPage::Hotkeys
    )));
}

#[test]
fn recognized_text_comes_back_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let scan = dir.path().join("scan.pdf");
    write_blank_scan(&scan);
    let mut first = TestApp::open(library(dir.path()));
    first.with(|a, _, cx| {
        assert!(a.create_project("Scans", "", cx));
        a.import_pdfs(vec![scan], cx);
    });
    assert!(first.read(|a| a.current().unwrap().pdf.needs_ocr()));
    first.read(|a| {
        let words = ["Adolescents", "were", "enrolled"].iter().enumerate();
        let words = words.map(|(i, word)| locus_core::StoredOcrWord {
            text: word.to_string(),
            x: 0.1 + 0.2 * i as f32,
            y: 0.3,
            w: 0.15,
            h: 0.02,
        });
        let id = &a.current().unwrap().paper.id;
        a.store
            .save_paper_ocr_pages(id, &[(0, words.collect())])
            .unwrap();
    });
    drop(first);

    let mut second = TestApp::open(library(dir.path()));
    assert!(!second.read(|a| a.current().unwrap().pdf.needs_ocr()));
    second.keys("cmd-f");
    second.type_text("enrolled");
    second.read(|a| {
        let hits = &a.find.as_ref().unwrap().hits;
        assert_eq!(hits.len(), 1);
        assert!((hits[0].rects[0].x - 0.5).abs() < 0.01);
    });
}

#[test]
fn opening_a_paper_corrects_its_saved_page_count() {
    let mut app = TestApp::demo();
    let id = app.with(|a, _, cx| {
        let id = a.current().unwrap().paper.id.clone();
        a.store.update_paper_metadata(&id, None, Some(9)).unwrap();
        a.paper_mut(&id).unwrap().paper.page_count = 9;
        a.retry_pdf(cx);
        id
    });
    let saved = app.read(|a| a.store.get_paper(&id).unwrap().unwrap().page_count);
    assert_eq!(saved, 3);
}

#[test]
fn drafting_criteria_records_what_it_used() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        let project = a.workspace.as_ref().unwrap().project.id.clone();
        let drafter = locus_ai::ProviderTarget {
            kind: ProviderKind::Claude,
            model: None,
            api_key: None,
            local: None,
        };
        let draft = locus_ai::DraftCriterion {
            title: "Published in English".into(),
            description: String::new(),
            is_inclusion: true,
            kind: None,
            options: Vec::new(),
        };
        let usage = locus_ai::UsageMetrics {
            input_tokens: 700,
            output_tokens: 50,
            cost_usd: 0.02,
            duration_ms: 900,
        };
        a.finish_draft(&project, &drafter, Ok((vec![draft], usage)), cx);
    });
    app.read(|a| {
        let used = a.store.summarize_usage(None).unwrap().totals;
        assert_eq!((used.call_count, used.total_tokens()), (1, 750));
        let added = a.criteria().last().unwrap();
        assert_eq!(added.title, "Published in English");
        assert!(!added.approved);
    });
}

#[test]
fn a_second_opinion_is_added_to_the_first_result() {
    let mut app = TestApp::demo();
    let (paper, project, criterion) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    let read = |kind, decision| {
        let mut out = output(kind, &criterion, Some(decision));
        out.model = "default".into();
        out
    };
    let first = read(ProviderKind::Claude, Decision::Exclude);
    let both = |a: &mut LocusApp, results, cx: &mut Context<LocusApp>| {
        assert!(a.finish_screening(results, cx));
    };
    app.with(|a, _, cx| both(a, outcome(&paper, &project, Ok(first), None), cx));

    let mut second = outcome(
        &paper,
        &project,
        Ok(read(ProviderKind::Claude, Decision::Exclude)),
        Some(read(ProviderKind::Codex, Decision::Include)),
    );
    second.results.as_mut().unwrap().remove(0);
    app.with(|a, _, cx| both(a, second, cx));
    app.read(|a| {
        let entry = a.current().unwrap();
        assert_eq!(entry.paper.ai_suggestion, Some(Decision::Exclude));
        assert_eq!(
            entry.status_label(a.criteria(), &a.accounts.models),
            "Claude and Codex disagreed"
        );
    });
}

#[test]
fn a_result_for_a_removed_paper_is_dropped_quietly() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        let ws = a.workspace.as_ref().unwrap();
        let (paper, project) = (ws.papers[4].paper.id.clone(), ws.project.id.clone());
        let read = output(
            ProviderKind::Claude,
            &ws.criteria[0].id,
            Some(Decision::Include),
        );
        a.confirm_remove_paper(&paper, cx);
        a.finish_screening(outcome(&paper, &project, Ok(read), None), cx);
    });
    assert_eq!(app.notice(), "Removed from project");
}

#[test]
fn status_dots_and_the_paper_count_are_described_in_words() {
    let mut app = TestApp::demo();
    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        let labels: Vec<_> = ws
            .papers
            .iter()
            .map(|e| e.status_label(&ws.criteria, &a.accounts.models))
            .collect();
        assert_eq!(
            labels,
            [
                "Included by you",
                "Suggestion: Exclude (Adolescent population)",
                "Suggestion: Unsure",
                "Excluded by you — Randomized controlled trial",
                "Not screened yet",
                "Not screened yet",
            ]
        );
        assert_eq!(ws.progress_label(), "2 decided, 2 suggested, 2 unscreened");
    });
}

#[test]
fn secondary_chat_revision_updates_memory_and_drops_stale_revisions() {
    use crate::ai_bridge::Baseline;
    use locus_ai::RecordedAssessment;
    use locus_core::ScreenerSlot;

    let mut app = TestApp::demo();
    let (paper, project, criteria) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.papers[4].paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria.clone(),
        )
    });
    let criterion = criteria[0].clone();

    // Finish a Primary run and a Secondary run.
    let mut primary = output(ProviderKind::Claude, &criterion.id, Some(Decision::Exclude));
    primary.model = "claude-sonnet-5-6".into();
    let mut secondary = output(
        ProviderKind::Antigravity,
        &criterion.id,
        Some(Decision::Unsure),
    );
    secondary.model = "gemini-helium".into();
    app.with(|a, _, cx| {
        assert!(a.finish_screening(
            outcome(&paper, &project, Ok(primary), Some(secondary)),
            cx
        ));
    });

    let (paper_before, assessments_before, primary_before, secondary_id_before) = app.read(|a| {
        let entry = a.workspace.as_ref().unwrap().paper(&paper).unwrap();
        (
            entry.paper.clone(),
            entry.assessments.clone(),
            entry.primary_run.clone().unwrap(),
            entry.secondary_run.as_ref().unwrap().id.clone(),
        )
    });

    // Apply a Secondary revision with a verified quote.
    let quote = locus_core::VerifiedCitation {
        id: "cit-1".into(),
        chunk_id: "c1".into(),
        page: 1,
        quote: "aged 14".into(),
        rects: vec![],
        verified: true,
    };
    let revision = RecordedAssessment {
        criterion_id: criterion.id.clone(),
        verdict: locus_core::CriterionVerdict::Met,
        matched_option: None,
        note: "Adolescents confirmed".into(),
        citations: vec![quote],
        verified: true,
        unverified_reason: None,
        unverified: false,
        verification_note: None,
    };
    let rec = locus_ai::ScreeningRecommendation {
        decision: Decision::Include,
        reason: "Meets age criterion".into(),
        criterion_id: None,
    };
    app.with(|a, _, cx| {
        a.apply_revisions(
            &paper,
            ScreenerSlot::Secondary,
            Baseline::Secondary(secondary_id_before.clone()),
            &criteria,
            vec![revision.clone()],
            Some(rec),
            cx,
        );
    });

    // Primary state in memory AND DB is untouched; entry.secondary_run IS updated.
    app.read(|a| {
        let entry = a.workspace.as_ref().unwrap().paper(&paper).unwrap();
        assert_eq!(entry.paper, paper_before);
        assert_eq!(entry.assessments, assessments_before);
        assert_eq!(entry.primary_run.as_ref().unwrap(), &primary_before);
        let sec = entry.secondary_run.as_ref().unwrap();
        assert_eq!(sec.id, secondary_id_before);
        assert_eq!(sec.suggested_decision, Decision::Include);
        assert_eq!(sec.reason, "Meets age criterion");
        assert_eq!(sec.assessments[0].note, "Adolescents confirmed");
        assert!(a.screening.is_revised_in_chat(&paper, ScreenerSlot::Secondary, &criterion.id));
        assert!(!a.screening.is_revised_in_chat(&paper, ScreenerSlot::Primary, &criterion.id));
    });

    // Re-run Secondary (producing a new run ID), then deliver a late revision for the OLD run ID.
    let mut rerun = output(
        ProviderKind::Antigravity,
        &criterion.id,
        Some(Decision::Exclude),
    );
    rerun.model = "gemini-helium".into();
    let mut rerun_outcome = outcome(
        &paper,
        &project,
        Ok(output(ProviderKind::Claude, &criterion.id, Some(Decision::Exclude))),
        Some(rerun),
    );
    rerun_outcome.results.as_mut().unwrap().remove(0);
    app.with(|a, _, cx| {
        a.finish_screening(rerun_outcome, cx);
    });

    let new_secondary_id = app.read(|a| {
        let sec = a
            .workspace
            .as_ref()
            .unwrap()
            .paper(&paper)
            .unwrap()
            .secondary_run
            .as_ref()
            .unwrap();
        assert_ne!(sec.id, secondary_id_before);
        assert!(!a.screening.is_revised_in_chat(&paper, ScreenerSlot::Secondary, &criterion.id));
        sec.id.clone()
    });

    app.with(|a, _, cx| {
        a.apply_revisions(
            &paper,
            ScreenerSlot::Secondary,
            Baseline::Secondary(secondary_id_before),
            &criteria,
            vec![revision],
            Some(locus_ai::ScreeningRecommendation {
                decision: Decision::Include,
                reason: "Stale revision".into(),
                criterion_id: None,
            }),
            cx,
        );
    });

    app.read(|a| {
        let sec = a
            .workspace
            .as_ref()
            .unwrap()
            .paper(&paper)
            .unwrap()
            .secondary_run
            .as_ref()
            .unwrap();
        assert_eq!(sec.id, new_secondary_id);
        assert_eq!(sec.suggested_decision, Decision::Exclude);
        assert_ne!(sec.reason, "Stale revision");
    });
}

#[test]
fn antigravity_conflict_shows_analyze_paper_and_choose_screener_2() {
    use crate::ai_bridge::{DualConflict, dual_conflict, dual_ready, slot_identity};
    use locus_core::ScreenerSlot;

    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        a.accounts.models.antigravity = vec![locus_ai::ModelInfo {
            id: "gemini-helium".into(),
            label: "Gemini Helium".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            is_default: true,
            older: false,
            context_tokens: None,
            price: None,
            supports_vision: false,
        }];
        a.update_settings(
            |s| {
                s.primary_provider = "antigravity".into();
                s.primary_model = None;
                s.secondary_provider = Some("antigravity".into());
                s.secondary_model = None;
            },
            cx,
        );
    });

    app.read(|a| {
        assert_eq!(
            dual_conflict(&a.settings, &a.accounts.models),
            Some(DualConflict::SameModel)
        );
        assert!(!dual_ready(&a.settings, &a.accounts.models));
        assert_eq!(
            a.configured_screener_slots(),
            vec![ScreenerSlot::Primary],
            "only 1 screener may run when conflicted"
        );
        let p = slot_identity(&a.settings, &a.accounts.models, ScreenerSlot::Primary).unwrap();
        assert_eq!(p.name, "Gemini Helium");
        assert_ne!(p.name, "Antigravity");

        let (btn_label, primary_label, secondary_chip, conflict) = a.unscreened_summary();
        assert_eq!(btn_label, "Analyze paper");
        assert_eq!(primary_label, "Gemini Helium");
        assert_ne!(primary_label, "Antigravity");
        assert_eq!(conflict, Some(DualConflict::SameModel));
        let (sec_mark, sec_text, is_conflict) = secondary_chip.unwrap();
        assert_eq!(sec_mark, Some("antigravity"));
        assert_eq!(sec_text, "Choose AI 2");
        assert!(is_conflict);
    });
}

#[test]
fn a_new_flag_gets_the_chosen_polarity() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| a.open_modal(ModalKind::Flags, window, cx));
    app.with(|a, _, cx| a.choose_new_flag_polarity(locus_core::FlagPolarity::Negative, cx));
    app.type_text("retracted");
    app.keys("enter");
    app.read(|a| {
        let flag = a.workspace.as_ref().unwrap().flags.last().unwrap();
        assert_eq!(flag.name, "retracted");
        assert_eq!(flag.polarity, locus_core::FlagPolarity::Negative);
    });
}

#[test]
fn calibration_lists_what_the_ai_missed_and_opens_it() {
    let mut app = TestApp::demo();
    app.keys("i j j j");
    let missed = app.read(|a| a.workspace.as_ref().unwrap().papers[1].paper.id.clone());
    app.with(|a, window, cx| {
        a.list_filter = ListFilter::Unscreened;
        a.open_modal(ModalKind::Calibration, window, cx);
    });
    app.read(|a| match &a.modal {
        ActiveModal::Project(state) if state.tab == crate::modals::ProjectTab::Calibration => {
            let report = state.calibration.as_ref().expect("calibration report");
            assert_eq!((report.agreement_count, report.evaluated_count), (2, 3));
            assert_eq!(report.missed_includes[0].paper_id, missed);
        }
        _ => panic!("expected calibration"),
    });
    app.with(|a, window, cx| a.open_disagreement(&missed, window, cx));
    app.read(|a| {
        assert!(matches!(a.modal, ActiveModal::None));
        assert!(a.is_current(&missed));
        assert!(a.visible_papers().contains(&1));
    });
}

#[test]
#[ignore = "writes pictures to $LOCUS_SHOTS and needs a GPU"]
fn draws_every_view_in_light() {
    draw_project_views(ThemePreference::Light, "light");
}

#[test]
#[ignore = "writes pictures to $LOCUS_SHOTS and needs a GPU"]
fn draws_every_view_in_dark() {
    draw_project_views(ThemePreference::Dark, "dark");
}

fn draw_project_views(theme: ThemePreference, name: &str) {
    let mut app = TestApp::open_with(WorkspaceSource::Demo, LAPTOP, theme);
    app.save_picture(&format!("{name}-criteria"));

    app.with(|a, _, cx| {
        a.island_pinned = true;
        a.show_tab(RightTab::Chat, cx);
    });
    let word = app.on_page(0, "suicidal", 0.5);
    app.click(word, 3);
    app.with(|a, _, cx| {
        let id = a.current().unwrap().paper.id.clone();
        let entry = a.paper_mut(&id).unwrap();
        entry.chat[1].decision_proposal = Some(DecisionChangeProposal {
            suggested_decision: Decision::Include,
            reason: "The supplement reports a separate group aged 16 to 17.".into(),
            primary_criterion_id: None,
            status: ProposalStatus::Pending,
        });
        a.island_pinned = true;
        cx.notify();
    });
    app.save_picture(&format!("{name}-chat-selection"));

    app.with(|a, window, cx| {
        a.text_sel = None;
        a.island_pinned = false;
        a.show_tab(RightTab::Criteria, cx);
        let ws = a.workspace.as_ref().unwrap();
        let results = outcome(
            &ws.current().unwrap().paper.id,
            &ws.project.id,
            Ok(output(
                ProviderKind::Claude,
                &ws.criteria[0].id,
                Some(Decision::Exclude),
            )),
            Some(output(
                ProviderKind::Codex,
                &ws.criteria[1].id,
                Some(Decision::Include),
            )),
        );
        a.finish_screening(results, cx);
        a.workspace.as_mut().unwrap().papers[4].job = Some(PaperJob::Queued);
        a.workspace.as_mut().unwrap().papers[5].paper.status = PaperStatus::Error;
        a.open_find(window, cx);
    });
    app.type_text("clinic");
    app.with(|a, _, cx| a.notice("Decision undone", cx));
    // `settle` would let the notice expire.
    app.with(|a, _, cx| {
        a.notice_with(
            "You've reached today's spending limit.",
            crate::app::NoticeAction::OpenSettings,
            cx,
        )
    });
    app.save_picture(&format!("{name}-dual-find"));

    app.keys("escape");
    app.with(|a, _, cx| {
        a.dismiss_notice(cx);
        a.project_menu_open = true;
        let ws = a.workspace.as_mut().unwrap();
        ws.selected = 4;
        ws.papers[4].job = Some(PaperJob::Analyzing {
            steps: vec![reading("Checking quote", Some("Page 2".into()))],
        });
        a.reset_paper_view(cx);
    });
    app.save_picture(&format!("{name}-menu-running"));

    app.with(|a, window, cx| {
        a.project_menu_open = false;
        a.select_paper(3, cx);
        a.edit_note(window, cx);
    });
    app.type_text("Ask the authors whether the 16 to 17 group was reported separately");
    app.save_picture(&format!("{name}-excluded-note-editing"));
    app.keys("enter");
    app.with(|a, _, cx| {
        a.island_pinned = true;
        a.reason_menu_open = true;
        cx.notify();
    });
    app.finish_springs();
    app.save_picture(&format!("{name}-excluded-reason-menu"));
    app.with(|a, _, cx| {
        a.island_pinned = false;
        a.reason_menu_open = false;
        cx.notify();
    });
    for (tip, x, y) in [
        ("status", 218., 230.),
        ("citation", 1240., 290.),
        ("remove", 196., 332.),
        ("footer", 24., 878.),
    ] {
        app.hover(x, y);
        app.save_picture(&format!("{name}-tooltip-{tip}"));
    }
    app.hover(700., 700.);

    for (kind, view) in [
        (ModalKind::NewProject, "new-project"),
        (ModalKind::Protocol, "protocol"),
        (ModalKind::Flags, "flags"),
        (ModalKind::Settings, "settings"),
        (ModalKind::Calibration, "calibration"),
        (ModalKind::Shortcuts, "shortcuts"),
    ] {
        app.with(|a, window, cx| {
            if kind == ModalKind::Calibration {
                let ids: Vec<_> = a.workspace.as_ref().unwrap().papers[..2]
                    .iter()
                    .map(|e| e.paper.id.clone())
                    .collect();
                for (id, d) in ids.iter().zip([Decision::Exclude, Decision::Include]) {
                    let entry = a.paper_mut(id).unwrap();
                    entry.paper.user_decision = Some(d);
                }
            }
            a.open_modal(kind, window, cx);
        });
        app.save_picture(&format!("{name}-{view}"));
    }
}

#[test]
#[ignore = "writes pictures to $LOCUS_SHOTS and needs a GPU"]
fn draws_every_view_of_a_new_library_and_a_narrow_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open_with(library(dir.path()), LAPTOP, ThemePreference::Light);
    app.save_picture("light-welcome");
    app.with(|a, _, cx| {
        a.create_project("Telehealth review", "", cx);
    });
    app.save_picture("light-empty-project");
    let scan = dir.path().join("scanned_report.pdf");
    write_blank_scan(&scan);
    app.with(|a, _, cx| a.import_pdfs(vec![scan], cx));
    assert!(app.read(|a| a.current().unwrap().pdf.needs_ocr()));
    app.save_picture("light-scanned");

    let mut app = TestApp::open_with(WorkspaceSource::Demo, NARROW, ThemePreference::Light);
    app.with(|a, _, cx| {
        a.island_pinned = true;
        cx.notify();
    });
    app.finish_springs();
    app.save_picture("narrow-criteria");
    app.with(|a, _, cx| {
        a.toggle_sidebar(cx);
        a.set_zoom(160, cx);
        a.list_filter = ListFilter::Suggested;
        a.step_history(HistoryStep::Undo, cx);
    });
    app.save_picture("narrow-zoomed");

    let smallest = (960., 640.);
    let mut app = TestApp::open_with(WorkspaceSource::Demo, smallest, ThemePreference::Light);
    app.with(|a, window, cx| a.open_modal(ModalKind::Protocol, window, cx));
    app.save_picture("smallest-protocol");
}

/// Holds each motion part way and saves a picture of it.
#[test]
#[ignore = "writes pictures to $LOCUS_SHOTS and needs a GPU"]
fn draws_swiping_and_dragging() {
    let picture = |app: &mut TestApp, name: &str| {
        let shot = app.cx.capture_screenshot(app.window).unwrap();
        let dir = PathBuf::from(std::env::var("LOCUS_SHOTS").unwrap());
        shot.save(dir.join(format!("{name}.png"))).unwrap();
    };
    let mut app = TestApp::demo();
    app.wait_until("the next project", |a| {
        a.peeks.iter().any(|p| p.pdf_first_page.is_some())
    });
    let width = app.read(|a| a.drawn_sidebar_w);
    app.scroll_sidebar(0., TouchPhase::Started);
    app.scroll_sidebar(-width * 0.4, TouchPhase::Moved);
    picture(&mut app, "swipe-held");
    app.scroll_sidebar(-width * 0.2, TouchPhase::Moved);
    app.scroll_sidebar(0., TouchPhase::Ended);
    app.cx.run_until_parked();
    app.cx
        .update_window(app.window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    picture(&mut app, "swipe-committed");
    app.finish_swipe();
    app.finish_springs();
    picture(&mut app, "swipe-done");

    let mut app = TestApp::demo();
    let from = app.grip(2);
    app.drag_to(from, point(from.x, from.y - px(40.)));
    app.finish_springs();
    picture(&mut app, "drag-active");
    app.move_mouse(point(from.x, px(150.)), Some(MouseButton::Left));
    app.finish_springs();
    picture(&mut app, "drag-pin");
    let line = app.heading(DropZone::Settled);
    app.move_mouse(point(from.x, line.y + px(50.)), Some(MouseButton::Left));
    app.finish_springs();
    picture(&mut app, "drag-settle");
    app.release(point(from.x, line.y + px(50.)));
    app.finish_springs();
    picture(&mut app, "dropped-settled");

    let id = app.active_ids()[1].clone();
    app.cx
        .update_window(app.window, |_, _, cx| {
            app.app.update(cx, |a, cx| a.toggle_settle_paper(&id, cx));
        })
        .unwrap();
    // Short of the time the row holds before it drops.
    app.run_frames(14);
    assert!(app.read(|a| a.row_flash.is_some()));
    picture(&mut app, "settling");
}

// --- The paper list: settling, pinning, the right-click menu and density --------------------

impl TestApp {
    fn id_at(&mut self, idx: usize) -> String {
        self.read(|a| a.workspace.as_ref().unwrap().papers[idx].paper.id.clone())
    }

    fn stored(&mut self, id: &str) -> Option<locus_core::Paper> {
        self.read(|a| a.store.get_paper(id).unwrap())
    }

    /// Where a row of the paper list is on screen.
    fn row_bounds(&mut self, row: usize) -> gpui::Bounds<Pixels> {
        self.read(|a| a.list_state.bounds_for_item(row).unwrap())
    }

    fn settled_count(&mut self) -> usize {
        self.read(|a| {
            let papers = &a.workspace.as_ref().unwrap().papers;
            papers.iter().filter(|e| e.paper.settled).count()
        })
    }

    fn move_mouse(&mut self, position: Point<Pixels>, pressed_button: Option<MouseButton>) {
        self.mouse(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button,
            modifiers: Modifiers::default(),
        }));
    }
}

#[test]
fn a_demo_starts_in_chat_with_settled_papers_folded_away() {
    let mut app = TestApp::demo();
    app.read(|a| {
        assert_eq!(a.right_tab, RightTab::Chat);
        assert_eq!(a.projects.len(), 2);
        assert!(!a.settled_open);
        let rows = a.list_rows();
        let settled = a
            .workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .filter(|e| e.paper.settled)
            .count();
        assert!(settled > 0);
        assert_eq!(rows.last(), Some(&ListRow::SettledHeader(settled)));
    });
    app.with(|a, _, cx| a.toggle_settled_section(cx));
    let all = app.read(|a| a.visible_papers().len());
    assert_eq!(all, 6);
}

#[test]
fn settling_and_reopening_moves_a_paper_between_the_sections() {
    let mut app = TestApp::demo();
    let id = app.id_at(2);
    let before = app.settled_count();
    app.with(|a, _, cx| a.toggle_settle_paper(&id, cx));
    assert_eq!(app.settled_count(), before + 1);
    assert!(app.stored(&id).unwrap().settled);
    // The row drops out once it has said it is settled.
    app.settle();
    assert!(!app.read(|a| a.visible_papers().contains(&2)));
    app.with(|a, _, cx| a.toggle_settle_paper(&id, cx));
    assert!(!app.stored(&id).unwrap().settled);
    assert!(app.read(|a| a.visible_papers().contains(&2)));
}

#[test]
fn deciding_settles_a_paper_and_undo_puts_it_back() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| a.select_paper(2, cx));
    let id = app.id_at(2);
    assert!(!app.stored(&id).unwrap().settled);
    app.keys("u");
    assert!(!app.stored(&id).unwrap().settled, "unsure stays active");
    app.keys("i");
    assert!(app.stored(&id).unwrap().settled);
    app.keys("cmd-z");
    let paper = app.stored(&id).unwrap();
    assert_eq!(paper.user_decision, Some(Decision::Unsure));
    assert!(!paper.settled);
}

#[test]
fn a_pinned_paper_leads_the_list() {
    let mut app = TestApp::demo();
    let id = app.id_at(4);
    app.with(|a, _, cx| a.toggle_pin_paper(&id, cx));
    assert!(app.stored(&id).unwrap().pinned);
    assert_eq!(app.read(|a| a.visible_papers()[0]), 4);
    app.with(|a, _, cx| a.toggle_pin_paper(&id, cx));
    assert!(!app.stored(&id).unwrap().pinned);
}

#[test]
fn right_clicking_a_row_opens_its_menu_without_selecting_it() {
    let mut app = TestApp::demo();
    let selected = app.read(|a| a.current().unwrap().paper.id.clone());
    let row = app.row_bounds(1);
    let at = row.center();
    app.move_mouse(at, None);
    app.mouse(PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Right,
        position: at,
        click_count: 1,
        ..Default::default()
    }));
    let wanted = app.read(|a| match a.list_rows()[1] {
        ListRow::Paper(idx) => a.workspace.as_ref().unwrap().papers[idx].paper.id.clone(),
        _ => panic!("expected a paper"),
    });
    app.read(|a| {
        assert_eq!(a.paper_menu.as_ref().unwrap().paper_id, wanted);
        assert!(a.is_current(&selected));
    });
    app.keys("escape");
    assert!(app.read(|a| a.paper_menu.is_none()));
}

#[test]
fn a_paper_can_be_cited_and_moved_from_its_menu() {
    let mut app = TestApp::demo();
    let id = app.id_at(2);
    app.with(|a, _, cx| a.copy_paper_citation(&id, cx));
    let copied = app
        .cx
        .update(|cx| cx.read_from_clipboard().unwrap().text().unwrap());
    let paper = app.stored(&id).unwrap();
    assert!(copied.starts_with(paper.authors_year.as_deref().unwrap()));
    assert!(copied.contains(paper.full_title.as_deref().unwrap()));

    let target = app.read(|a| a.projects[1].id.clone());
    app.with(|a, window, cx| a.move_paper_to_project(&id, &target, window, cx));
    assert_eq!(app.stored(&id).unwrap().project_id, target);
    assert!(app.read(|a| a.workspace.as_ref().unwrap().paper(&id).is_none()));
}

#[test]
fn resetting_clears_results_and_a_late_one_is_not_saved() {
    let mut app = TestApp::demo();
    let id = app.id_at(1);
    let (project, criterion) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (ws.project.id.clone(), ws.criteria[0].id.clone())
    });
    app.with(|a, _, cx| {
        a.request_reset(&id, ResetScope::Analysis, cx);
    });
    app.confirm_dialog();
    assert!(app.stored(&id).unwrap().ai_suggestion.is_none());
    let late = outcome(
        &id,
        &project,
        Ok(output(
            ProviderKind::Claude,
            &criterion,
            Some(Decision::Include),
        )),
        None,
    );
    app.with(|a, _, cx| a.finish_screening(late, cx));
    assert!(app.stored(&id).unwrap().ai_suggestion.is_none());

    let decided = app.id_at(0);
    app.with(|a, _, cx| a.request_reset(&decided, ResetScope::Screening, cx));
    app.confirm_dialog();
    let paper = app.stored(&decided).unwrap();
    assert_eq!(paper.user_decision, None);
    assert!(!paper.settled);
}

#[test]
fn removing_asks_first_and_can_be_undone() {
    let mut app = TestApp::demo();
    let id = app.id_at(0);
    let before = app.stored(&id).unwrap();
    app.with(|a, _, cx| a.request_remove_paper(&id, cx));
    assert!(app.read(|a| matches!(a.modal, ActiveModal::ConfirmRemove { .. })));
    app.keys("escape");
    assert!(app.stored(&id).is_some(), "cancelling keeps it");

    app.with(|a, _, cx| a.request_remove_paper(&id, cx));
    app.confirm_dialog();
    assert!(app.stored(&id).is_none());
    app.with(|a, window, cx| a.run_notice_action(NoticeAction::UndoRemove, window, cx));
    let after = app.stored(&id).unwrap();
    assert_eq!(after.user_decision, before.user_decision);
    assert_eq!(after.settled, before.settled);
    assert_eq!(app.id_at(0), id, "back where it was");
}

#[test]
fn dragging_the_seam_under_a_row_changes_every_rows_density() {
    let mut app = TestApp::demo();
    assert_eq!(app.read(|a| a.row_density), 0);
    let title = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        ws.papers[a.active_rows()[0]].display_title().to_string()
    });
    // One step of the drag at a time, then on past the last of them.
    for (from, up, density) in [(0, 28., 1), (1, 28., 2), (2, 28., 3), (3, 84., 3)] {
        assert_eq!(app.read(|a| a.row_density), from);
        let row = app.row_bounds(0);
        // The entire edge works, including well outside the old center grip.
        let seam = point(row.left() + px(35.), row.bottom() - px(4.));
        app.press(seam, 1);
        let to = point(seam.x, seam.y - px(up));
        app.move_mouse(to, Some(MouseButton::Left));
        app.release(to);
        app.read(|a| {
            assert_eq!(a.row_density, density);
            assert_eq!(a.settings.row_density, density);
            assert!(a.resize_drag.is_none());
        });
        app.finish_springs();
        let drawn = app.row_bounds(0).size.height;
        assert_eq!(
            drawn,
            px(row_height(density, &title) + 1.),
            "density {density}"
        );
    }
}

#[test]
fn each_density_has_its_own_row_height() {
    let long = "A title that is certainly long enough to wrap onto a second line";
    let heights = |title| [0, 1, 2, 3].map(|density| row_height(density, title));
    assert_eq!(heights(long), [62., 44., 32., 27.]);
    assert_eq!(heights("Short"), [46., 44., 32., 27.]);
    assert_eq!(MAX_DENSITY, 3);
}

/// The slots of the list that keep room for a section line, and those that draw it.
fn dividers(app: &mut TestApp) -> (Vec<usize>, Vec<usize>) {
    app.read(|a| {
        let slots = 0..a.list_rows().len();
        (
            slots.clone().filter(|&s| a.starts_section(s)).collect(),
            slots.filter(|&s| a.shows_divider(s)).collect(),
        )
    })
}

#[test]
fn section_lines_show_at_rest_and_give_way_to_the_headings_of_a_drag() {
    let mut app = TestApp::demo();
    let order = app.active_ids();
    let header = order.len();
    // Nothing pinned, so only Settled is set apart.
    assert_eq!(dividers(&mut app), (vec![header], vec![header]));

    app.with(|a, _, cx| a.toggle_pin_paper(&order[0], cx));
    app.cx.advance_clock(Duration::from_secs(1));
    app.settle();
    app.finish_springs();
    assert_eq!(dividers(&mut app), (vec![1, header], vec![1, header]));
    let height = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        row_height(0, ws.papers[a.active_rows()[1]].display_title())
    });
    assert_eq!(app.row_bounds(1).size.height, px(height + 1. + DIVIDER_H));

    // A small drag of the row under the line leaves it where it was.
    let from = app.grip(1);
    let row_top = app.row_bounds(1).top();
    app.drag_to(from, point(from.x, from.y + px(8.)));
    assert_eq!(dividers(&mut app), (vec![1, header], vec![]));
    app.read(|a| {
        let drag = a.paper_drag.as_ref().unwrap();
        assert_eq!(drag.grab.y, from.y - row_top - px(DIVIDER_H));
        let flow = drag.flow.as_ref().unwrap();
        assert_eq!((flow.zone, flow.at), (flow.from, flow.from_at));
    });
    app.release(point(from.x, from.y + px(8.)));
    assert_eq!(app.active_ids(), order);
    assert_eq!(dividers(&mut app), (vec![1, header], vec![1, header]));

    // With every active paper pinned there is nothing to set the pinned ones apart from.
    for id in &order[1..] {
        app.with(|a, _, cx| a.toggle_pin_paper(id, cx));
    }
    assert_eq!(dividers(&mut app).0, [header]);

    // Settled papers draw no line among themselves, pinned or not.
    app.with(|a, _, cx| {
        a.toggle_settled_section(cx);
    });
    let settled = app.read(|a| match a.list_rows()[header + 1] {
        ListRow::Paper(idx) => a.workspace.as_ref().unwrap().papers[idx].paper.id.clone(),
        _ => panic!("expected a settled paper"),
    });
    app.with(|a, _, cx| a.toggle_pin_paper(&settled, cx));
    assert_eq!(dividers(&mut app).0, [header]);

    // With nothing above it, Settled needs no line.
    for id in &order {
        app.with(|a, _, cx| a.toggle_settle_paper(id, cx));
        app.settle();
    }
    assert!(app.active_ids().is_empty());
    assert_eq!(dividers(&mut app).0, Vec::<usize>::new());
}

#[test]
fn the_fade_under_the_header_lets_the_pointer_through() {
    let mut app = TestApp::demo();
    let before = app.read(|a| a.pdf_scroll.offset().y);
    // Just under the 50px header, where the fade is.
    app.mouse(PlatformInput::Scroll(ScrollEvent {
        position: point(px(660.), px(58.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
        ..Default::default()
    }));
    assert_eq!(app.read(|a| a.pdf_scroll.offset().y), before - px(120.));
}

#[test]
fn dragging_a_panel_edge_resizes_it_and_remembers() {
    let mut app = TestApp::demo();
    let drag = |app: &mut TestApp, from: f32, to: f32| {
        app.press(point(px(from), px(450.)), 1);
        app.move_mouse(point(px(to), px(450.)), Some(MouseButton::Left));
        app.release(point(px(to), px(450.)));
    };
    let (left, right) = app.read(|a| (a.left_sidebar_w, a.right_sidebar_w));
    drag(&mut app, left - 2., left + 58.);
    let edge = LAPTOP.0 - right + 2.;
    drag(&mut app, edge, edge - 40.);
    app.read(|a| {
        assert_eq!(a.left_sidebar_w, left + 60.);
        assert_eq!(a.right_sidebar_w, right + 40.);
        assert_eq!(a.settings.left_sidebar_width, left + 60.);
        assert_eq!(a.settings.right_sidebar_width, right + 40.);
    });
}

#[test]
fn a_screening_note_can_be_started_from_another_paper_with_the_rail_hidden() {
    let mut app = TestApp::demo();
    let id = app.id_at(2);
    app.with(|a, window, cx| {
        a.toggle_right_sidebar(cx);
        a.write_note_for(&id, window, cx);
    });
    app.type_text("ask authors");
    app.keys("enter");
    assert!(app.read(|a| !a.right_sidebar_hidden && a.is_current(&id)));
    assert_eq!(
        app.stored(&id).unwrap().user_note.as_deref(),
        Some("ask authors")
    );
}

#[test]
fn a_two_finger_swipe_switches_one_project_and_back() {
    let mut app = TestApp::demo();
    let first = app.read(|a| a.workspace.as_ref().unwrap().project.id.clone());
    // One gesture arrives as several events with no time between them.
    let swipe = |app: &mut TestApp, dx: f32| {
        for _ in 0..6 {
            app.cx
                .update_window(app.window, |_, window, cx| {
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: point(px(120.), px(400.)),
                            delta: ScrollDelta::Pixels(point(px(dx), px(0.))),
                            ..Default::default()
                        }),
                        cx,
                    );
                })
                .unwrap();
        }
        app.settle();
    };
    swipe(&mut app, -30.);
    app.read(|a| {
        assert_ne!(a.workspace.as_ref().unwrap().project.id, first);
        assert_eq!((a.project_switch_gen, a.project_switch_dir), (1, 1));
    });
    swipe(&mut app, 30.);
    app.read(|a| {
        assert_eq!(a.workspace.as_ref().unwrap().project.id, first);
        assert_eq!((a.project_switch_gen, a.project_switch_dir), (2, -1));
    });
}

#[test]
fn a_reason_cleared_by_the_reviewer_stays_out_of_the_export() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| a.select_paper(1, cx));
    app.keys("e");
    assert_eq!(
        app.read(|a| a.current().unwrap().paper.user_exclusion_criterion_id.clone()),
        None
    );
    let reason = app.read(|a| a.criteria()[0].clone());
    app.with(|a, _, cx| a.set_exclusion_reason(Some(reason.id.clone()), cx));
    app.with(|a, _, cx| a.set_exclusion_reason(None, cx));
    let (csv, title) = app.read(|a| {
        (
            project_csv(a.workspace.as_ref().unwrap()).unwrap(),
            a.current().unwrap().paper.title.clone(),
        )
    });
    let line = csv.lines().find(|line| line.contains(&title)).unwrap();
    assert!(!line.contains(&reason.title), "{line}");
}

#[test]
fn jumping_to_evidence_zooms_in_and_back_returns_to_the_same_place() {
    let mut app = TestApp::demo();
    let citation = app.read(|a| {
        let cited: Vec<_> = a.current().unwrap().citations().cloned().collect();
        cited.into_iter().max_by_key(|c| c.page).unwrap()
    });
    let place = app.read(|a| (a.zoom_pct, a.pdf_scroll.offset().y));
    app.with(|a, _, cx| a.open_citation(&citation, cx));
    app.finish_springs();
    app.read(|a| {
        assert_eq!(a.zoom_pct, 170);
        assert!(a.reading_return.is_some());
    });
    app.with(|a, _, cx| a.back_to_reading(cx));
    app.finish_springs();
    app.read(|a| {
        assert_eq!(a.zoom_pct, place.0);
        assert!(a.reading_return.is_none());
        assert!((a.pdf_scroll.offset().y - place.1).abs() < px(2.));
    });
}

#[test]
fn back_to_reading_restores_the_position_both_ways() {
    let mut app = TestApp::demo();
    let citation = app.read(|a| a.current().unwrap().citations().next().cloned().unwrap());
    // Wide enough to scroll sideways.
    app.with(|a, _, cx| a.set_zoom(200, cx));
    app.run_frames(5);
    let place = point(px(-90.), px(-140.));
    app.with(|a, _, cx| {
        a.pdf_scroll.set_offset(place);
        cx.notify();
    });
    app.run_frames(2);
    assert_eq!(app.read(|a| a.pdf_scroll.offset()), place);

    app.with(|a, _, cx| {
        a.open_citation(&citation, cx);
        a.pdf_scroll.set_offset(point(px(0.), px(-900.)));
    });
    app.run_frames(30);
    app.with(|a, _, cx| a.back_to_reading(cx));
    app.run_frames(30);
    app.read(|a| {
        let at = a.pdf_scroll.offset();
        assert!((at.x - place.x).abs() < px(2.), "{at:?}");
        assert!((at.y - place.y).abs() < px(2.), "{at:?}");
    });
}

/// Swipe all the way to the project after (-1.0) or before (1.0).
fn swipe_over(app: &mut TestApp, side: f32) {
    let width = app.read(|a| a.drawn_sidebar_w);
    app.scroll_sidebar(0., TouchPhase::Started);
    app.scroll_sidebar(side * width * 0.7, TouchPhase::Moved);
    app.scroll_sidebar(0., TouchPhase::Ended);
    app.settle();
    app.finish_swipe();
}

#[test]
fn a_swipe_after_switching_tabs_does_not_replay_the_rail_entrance() {
    let mut app = TestApp::demo();
    let first = app.open_project_id();
    for tab in [RightTab::Criteria, RightTab::Flags, RightTab::Chat] {
        app.with(|a, _, cx| a.choose_tab(tab, cx));
    }
    let entered = app.read(|a| a.rail_enter);
    assert_eq!(entered.generation, 3);

    swipe_over(&mut app, -1.);
    let second = app.open_project_id();
    assert_ne!(second, first);
    assert_eq!(app.read(|a| a.rail_enter), entered);
    swipe_over(&mut app, 1.);
    assert_eq!(app.open_project_id(), first);
    assert_eq!(app.read(|a| a.rail_enter), entered);

    // Without a swipe the rail comes in from the side the project lies on.
    app.with(|a, _, cx| a.open_project(&second, cx));
    let next = app.read(|a| a.rail_enter);
    assert_eq!(next.generation, entered.generation + 1);
    assert!(next.from > 0.);
}

#[test]
fn the_rail_preview_carries_every_tab() {
    let mut app = TestApp::demo();
    let width = app.read(|a| a.drawn_sidebar_w);
    app.wait_until("the next project", |a| {
        a.peeks.iter().any(|p| p.pdf_first_page.is_some())
    });
    app.wait_until("the paper's text", |a| {
        a.current().unwrap().pdf.text().is_some()
    });
    let open = app.with(|a, _, cx| {
        let id = a.current().unwrap().assessments[0].criterion_id.clone();
        a.expanded_criteria.insert(id.clone());
        cx.notify();
        id
    });

    // Each tab draws the neighbor's copy beside the open paper's.
    for tab in [RightTab::Criteria, RightTab::Flags, RightTab::Chat] {
        app.with(|a, _, cx| a.choose_tab(tab, cx));
        app.scroll_sidebar(0., TouchPhase::Started);
        // Short of a flick, so letting go springs back.
        app.scroll_sidebar(-width * 0.15, TouchPhase::Moved);
        app.read(|a| {
            let (peek, ..) = a.swipe_peek().unwrap();
            assert!(peek.rail.entry.is_some());
            assert!(!peek.rail.criteria.is_empty());
            assert!(peek.rail.expanded.is_empty());
        });
        app.scroll_sidebar(0., TouchPhase::Ended);
        app.finish_swipe();
    }

    swipe_over(&mut app, -1.);
    swipe_over(&mut app, 1.);
    app.wait_until("the paper's text", |a| {
        a.current().unwrap().pdf.text().is_some()
    });
    app.with(|a, _, cx| {
        a.expanded_criteria.insert(open.clone());
        // As after a jump to a citation from page 3.
        let paper = a.current().unwrap().paper.id.clone();
        a.reading_return = Some((paper, 2, a.pdf_scroll.offset(), a.zoom_pct));
        cx.notify();
    });

    // The project just left keeps what was open and read on both other tabs.
    let flag_hits = app.read(|a| a.current().unwrap().flag_hits.len());
    assert!(flag_hits > 0);
    app.scroll_sidebar(0., TouchPhase::Started);
    app.scroll_sidebar(-width * 0.7, TouchPhase::Moved);
    app.scroll_sidebar(0., TouchPhase::Ended);
    app.cx.run_until_parked();
    app.read(|a| {
        let (outgoing, ..) = a.swipe_peek().unwrap();
        assert_eq!(outgoing.pdf_return_page, Some(2));
        let rail = &outgoing.rail;
        assert!(rail.expanded.contains(&open));
        assert!(!rail.entry.as_ref().unwrap().assessments.is_empty());
        assert!(rail.text_read);
        assert!(!rail.flags.is_empty());
        assert_eq!(rail.entry.as_ref().unwrap().flag_hits.len(), flag_hits);
    });
}

#[test]
fn project_names_of_unequal_length_trade_places_a_gap_apart() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| a.edit_project("A much longer review name", "", cx));
    let width = app.read(|a| a.drawn_sidebar_w);
    let drag = |app: &mut TestApp, dx: f32| {
        app.scroll_sidebar(0., TouchPhase::Started);
        app.scroll_sidebar(dx, TouchPhase::Moved);
        app.read(|a| {
            let swipe = a.swipe.as_ref().unwrap();
            let peek = swipe.peek.as_ref().unwrap();
            assert_ne!(swipe.title_w, peek.title_w);
            (swipe.title_travel, swipe.title_w, peek.title_w)
        })
    };
    let (travel, own, _) = drag(&mut app, -width * 0.2);
    assert_eq!(travel, own + TITLE_GAP);
    app.scroll_sidebar(-width * 0.5, TouchPhase::Moved);
    app.scroll_sidebar(0., TouchPhase::Ended);
    app.settle();
    app.finish_swipe();

    // Toward the project on the left, that project's name sets the distance.
    let (back, _, other) = drag(&mut app, width * 0.2);
    assert_eq!(back, other + TITLE_GAP);
    assert_eq!(back, travel);
}

#[test]
fn an_analysis_that_ends_in_view_is_revealed_once() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| a.select_paper(2, cx));
    let (paper, project, criterion) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.current().unwrap().paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    assert!(app.read(|a| a.analysis.reveal.is_none()));
    app.with(|a, _, cx| {
        a.current_mut().unwrap().job = Some(PaperJob::Analyzing { steps: Vec::new() });
        cx.notify();
    });
    let results = outcome(
        &paper,
        &project,
        Ok(output(
            ProviderKind::Claude,
            &criterion,
            Some(Decision::Exclude),
        )),
        None,
    );
    app.with(|a, _, cx| a.finish_screening(results, cx));
    app.run_frames(20);
    assert_eq!(
        app.read(|a| a.analysis.reveal.as_ref().map(|r| r.serial)),
        Some(1)
    );

    // Coming back to the paper shows the result as it is.
    app.with(|a, _, cx| a.select_paper(0, cx));
    app.with(|a, _, cx| a.select_paper(2, cx));
    assert!(app.read(|a| a.analysis.reveal.is_none()));
}

#[test]
fn a_study_imported_without_its_pdf_can_be_linked_to_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, _, cx| a.create_project("Telehealth review", "", cx));
    let export = dir.path().join("export.csv");
    std::fs::write(
        &export,
        "Title,Authors,Published Year\nA trial with no file,\"Okoro, A.\",2024\n",
    )
    .unwrap();
    app.with(|a, window, cx| {
        a.open_modal(ModalKind::Covidence, window, cx);
        a.read_covidence_file(export, cx);
        a.import_covidence(window, cx);
    });
    let id = app.id_at(0);
    app.read(|a| {
        assert!(matches!(a.current().unwrap().pdf, PdfState::Unlinked));
    });
    app.keys("a");
    assert_eq!(app.notice(), "Link a PDF before analyzing");

    let pdf = dir.path().join("found.pdf");
    write_blank_scan(&pdf);
    app.with(|a, _, cx| a.link_pdf(&id, pdf.clone(), cx));
    assert_eq!(app.notice(), "PDF linked");
    assert_eq!(
        app.stored(&id).unwrap().file_path,
        pdf.display().to_string()
    );
    assert!(app.read(|a| a.current().unwrap().pdf.document().is_some()));
    assert_eq!(app.read(|a| a.workspace.as_ref().unwrap().papers.len()), 1);
}

#[test]
#[ignore = "writes pictures to $LOCUS_SHOTS and needs a GPU"]
fn draws_every_view_of_the_paper_list() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| a.toggle_settled_section(cx));
    app.finish_springs();
    let row = app.row_bounds(1);
    app.move_mouse(row.center(), None);
    app.save_picture("list-hover-settled-open");

    app.mouse(PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Right,
        position: row.center(),
        click_count: 1,
        ..Default::default()
    }));
    app.save_picture("list-context-menu");
    app.keys("escape");

    for (density, name) in [
        (1, "list-density-1"),
        (2, "list-density-2"),
        (3, "list-density-3"),
    ] {
        app.with(|a, _, cx| {
            a.row_density = density;
            cx.notify();
        });
        app.finish_springs();
        let row = app.row_bounds(1);
        app.move_mouse(row.center(), None);
        app.save_picture(name);
    }
    app.with(|a, _, cx| {
        a.row_density = 0;
        a.list_menu = Some(ListMenu::Filter);
        cx.notify();
    });
    app.finish_springs();
    app.save_picture("list-filter-menu");
    app.with(|a, _, cx| {
        a.list_menu = None;
        a.share_menu_open = true;
        cx.notify();
    });
    app.save_picture("share-menu");

    let id = app.id_at(1);
    app.with(|a, window, cx| a.open_share(ShareScope::Project, window, cx));
    app.save_picture("share-dialog");
    app.with(|a, window, cx| {
        a.close_modal(window, cx);
        a.request_remove_paper(&id, cx);
    });
    app.save_picture("remove-confirm");
    app.confirm_dialog();
    app.save_picture("remove-undo");

    let citation = app.read(|a| {
        let cited: Vec<_> = a.current().unwrap().citations().cloned().collect();
        cited.into_iter().max_by_key(|c| c.page)
    });
    if let Some(citation) = citation {
        app.with(|a, _, cx| a.open_citation(&citation, cx));
        app.finish_springs();
        app.save_picture("jumped-to-evidence");
    }
    app.with(|a, _, cx| {
        a.toggle_right_sidebar(cx);
        let other = a.projects[1].id.clone();
        a.open_project(&other, cx);
    });
    app.finish_springs();
    app.save_picture("second-project-no-tray");

    let dir = tempfile::tempdir().unwrap();
    let export = dir.path().join("export.csv");
    std::fs::write(
        &export,
        "Title,Authors,Published Year\nA trial with no file,\"Okoro, A.\",2024\n",
    )
    .unwrap();
    app.with(|a, window, cx| {
        a.open_modal(ModalKind::Covidence, window, cx);
        a.read_covidence_file(export, cx);
    });
    app.save_picture("covidence-dialog");
    app.with(|a, window, cx| {
        a.import_covidence(window, cx);
        let last = a.workspace.as_ref().unwrap().papers.len() - 1;
        a.select_paper(last, cx);
    });
    app.finish_springs();
    app.save_picture("unlinked");
}

#[test]
fn a_swipe_follows_the_fingers_and_springs_back_when_let_go_early() {
    let mut app = TestApp::demo();
    let first = app.open_project_id();

    app.scroll_sidebar(0., TouchPhase::Started);
    for _ in 0..8 {
        app.scroll_sidebar(-4., TouchPhase::Moved);
    }
    // Fingers resting on the trackpad are not fingers lifted.
    app.settle();
    let held = app.read(|a| a.swipe.as_ref().map(|s| (s.phase, s.offset_x)));
    assert_eq!(held, Some((SwipePhase::Dragging, -32.)));

    app.scroll_sidebar(0., TouchPhase::Ended);
    app.finish_swipe();
    let after = app.read(|a| a.swipe.as_ref().map(|s| (s.phase, s.offset_x)));
    assert_eq!(after, Some((SwipePhase::Released, 0.)));
    assert!(app.read(|a| a.swipe_peek().is_none()));
    assert_eq!(app.open_project_id(), first);
}

#[test]
fn a_swipe_past_half_commits_only_on_release_and_page_one_is_already_drawn() {
    let mut app = TestApp::demo();
    let first = app.open_project_id();
    let width = app.read(|a| a.drawn_sidebar_w);
    // The neighbor is read ahead of any swipe, with its first page drawn.
    app.wait_until("the next project", |a| {
        a.peeks.iter().any(|p| p.pdf_first_page.is_some())
    });

    app.scroll_sidebar(0., TouchPhase::Started);
    for _ in 0..10 {
        app.scroll_sidebar(-width * 0.07, TouchPhase::Moved);
    }
    // Far past half, and nothing changes while the fingers stay down.
    app.settle();
    assert_eq!(app.open_project_id(), first);
    app.read(|a| {
        let (peek, progress, dir) = a.swipe_peek().unwrap();
        assert!((progress + 0.7).abs() < 0.01, "{progress}");
        assert_eq!(dir, 1);
        assert!(peek.pdf_first_page.is_some());
    });

    app.scroll_sidebar(0., TouchPhase::Ended);
    app.cx.run_until_parked();
    let second = app.open_project_id();
    assert_ne!(second, first);
    app.read(|a| {
        // The panels stay where the fingers left them, now measured from the new project.
        let swipe = a.swipe.as_ref().unwrap();
        assert!(
            (swipe.offset_x - width * 0.3).abs() < 1.,
            "{}",
            swipe.offset_x
        );
        let (outgoing, _, dir) = a.swipe_peek().unwrap();
        assert_eq!((outgoing.project_id.as_str(), dir), (first.as_str(), -1));
        // It keeps its highlights and its selected row while it slides out.
        assert!(!outgoing.pdf_marks.is_empty());
        assert_eq!(
            outgoing.sidebar_rows.iter().filter(|r| r.selected).count(),
            1
        );
        // Page one is in the cache from the first frame, so it cannot blink.
        let key = crate::page_cache::PageKey {
            paper_id: a.current().unwrap().paper.id.clone(),
            page_idx: 0,
            zoom_pct: a.drawn_zoom_pct,
        };
        assert!(a.pages.get(&key).is_some());
        assert!(a.current().unwrap().pdf.document().is_some());
        assert!(a.swiped_in);
    });

    // The glide after lifting outlasts the switch, and is part of the same swipe.
    for _ in 0..12 {
        app.scroll_sidebar(-40., TouchPhase::Moved);
        app.cx.advance_clock(Duration::from_millis(50));
        app.cx.run_until_parked();
    }
    app.finish_swipe();
    assert_eq!(app.open_project_id(), second);
    assert_eq!(app.read(|a| a.swipe.as_ref().unwrap().offset_x), 0.);
}

#[test]
fn a_brisk_flick_changes_project_from_a_quarter_of_the_way() {
    let mut app = TestApp::demo();
    let first = app.open_project_id();
    let width = app.read(|a| a.drawn_sidebar_w);
    let swipe = |app: &mut TestApp, step: f32| {
        app.scroll_sidebar(0., TouchPhase::Started);
        app.scroll_sidebar(step, TouchPhase::Moved);
        app.scroll_sidebar(step, TouchPhase::Moved);
        app.scroll_sidebar(0., TouchPhase::Ended);
        app.settle();
        app.finish_swipe();
    };
    swipe(&mut app, -width * 0.09);
    assert_eq!(app.open_project_id(), first, "not far enough to flick");
    swipe(&mut app, -width * 0.14);
    assert_ne!(app.open_project_id(), first);
}

#[test]
fn there_is_nothing_to_swipe_to_before_the_first_project() {
    let mut app = TestApp::demo();
    let first = app.open_project_id();
    app.scroll_sidebar(0., TouchPhase::Started);
    for _ in 0..10 {
        app.scroll_sidebar(60., TouchPhase::Moved);
    }
    let pulled = app.read(|a| a.swipe.as_ref().unwrap().offset_x);
    assert!(pulled > 0. && pulled <= 48., "{pulled}");
    app.scroll_sidebar(0., TouchPhase::Ended);
    app.settle();
    assert_eq!(app.open_project_id(), first);
}

#[test]
fn a_decided_row_confirms_before_it_settles_and_the_next_paper_opens() {
    let mut app = TestApp::demo();
    let at = app.selected();
    let id = app.id_at(at);
    let before = app.active_papers();
    let next = before[before.iter().position(|&i| i == at).unwrap() + 1];

    app.keys("i");
    assert!(app.stored(&id).unwrap().settled, "saved at once");
    assert_eq!(app.active_papers(), before, "the row has not moved yet");
    assert_eq!(app.selected(), at);
    app.read(|a| {
        let flash = a.row_flash.as_ref().unwrap();
        assert_eq!(flash.kind, FlashKind::Decided(Decision::Include));
        assert_eq!(flash.phase, FlashPhase::Exiting);
        assert!(flash.settles);
    });

    app.settle();
    assert!(app.read(|a| a.row_flash.is_none()));
    assert!(!app.active_papers().contains(&at));
    assert_eq!(app.selected(), next);
}

#[test]
fn keys_typed_faster_than_the_animation_decide_one_paper_each() {
    let mut app = TestApp::demo();
    let first = app.selected();
    app.keys("e");
    app.keys("e");
    let second = app.selected();
    assert_ne!(second, first);
    for at in [first, second] {
        let id = app.id_at(at);
        assert_eq!(
            app.stored(&id).unwrap().user_decision,
            Some(Decision::Exclude)
        );
    }
}

#[test]
fn an_unsure_row_stays_and_a_clicked_one_keeps_the_selection() {
    let mut app = TestApp::demo();
    let at = app.selected();
    app.keys("u");
    app.settle();
    assert!(app.read(|a| a.row_flash.is_none()));
    assert_eq!(app.selected(), at);
    assert!(app.active_papers().contains(&at));

    app.keys_staying("i");
    app.settle();
    assert_eq!(app.selected(), at);
    assert!(!app.active_papers().contains(&at));
}

#[test]
fn a_question_carries_the_criterion_or_quote_it_is_about() {
    let mut app = TestApp::demo();
    let ask = |app: &mut TestApp, context: ChatContext| {
        app.with(|a, window, cx| {
            a.chat_context = Some(context);
            a.chat_input
                .update(cx, |input, cx| input.set_value("Why?", window, cx));
            a.submit_chat(window, cx);
        });
        app.wait_until("the reply", |a| a.current_reply().is_none());
        app.read(|a| {
            assert_eq!(a.chat_context, None);
            let chat = &a.current().unwrap().chat;
            chat[chat.len() - 2].content.clone()
        })
    };
    let criterion = ChatContext::Criterion {
        id: "c".into(),
        title: "Adults".into(),
    };
    assert_eq!(
        ask(&mut app, criterion),
        "About the criterion \"Adults\": Why?"
    );
    let quote = ChatContext::Quote {
        page: 3,
        quote: "aged 16 to 17".into(),
    };
    assert_eq!(
        ask(&mut app, quote),
        "About this excerpt from page 3, \"aged 16 to 17\": Why?"
    );
}

#[test]
fn criteria_start_closed_and_tab_switches_know_their_direction() {
    let mut app = TestApp::demo();
    assert!(app.read(|a| a.expanded_criteria.is_empty()));
    let evidence = app.on_page(0, "pragmatic two-arm", 0.5);
    app.click(evidence, 1);
    assert_eq!(app.read(|a| a.expanded_criteria.len()), 1);
    app.with(|a, _, cx| a.select_paper(2, cx));
    assert!(app.read(|a| a.expanded_criteria.is_empty()));

    let switch = |app: &mut TestApp, tab| {
        app.with(|a, _, cx| a.choose_tab(tab, cx));
        app.read(|a| (a.rail_enter.from.signum() as i8, a.rail_enter.generation))
    };
    let start = app.read(|a| a.rail_enter.generation);
    assert_eq!(switch(&mut app, RightTab::Flags), (1, start + 1));
    assert_eq!(switch(&mut app, RightTab::Flags), (1, start + 1));
    assert_eq!(switch(&mut app, RightTab::Chat), (-1, start + 2));
}

// --- Handling the paper stack: dragging, pinning and the settled filter ----------------------

impl TestApp {
    fn active_ids(&mut self) -> Vec<String> {
        self.read(|a| {
            let papers = &a.workspace.as_ref().unwrap().papers;
            a.active_rows()
                .into_iter()
                .map(|i| papers[i].paper.id.clone())
                .collect()
        })
    }

    /// A place on a row away from its hover buttons and the seam under it.
    fn grip(&mut self, row: usize) -> Point<Pixels> {
        let bounds = self.row_bounds(row);
        point(bounds.left() + px(40.), bounds.center().y)
    }

    fn drag_to(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.press(from, 1);
        self.move_mouse(to, Some(MouseButton::Left));
        self.move_mouse(to, Some(MouseButton::Left));
    }

    fn aim(&mut self) -> Option<DragAim> {
        self.read(|a| a.paper_drag.as_ref().map(|d| d.aim))
    }

    /// The middle of the row drawn as list item `item`.
    fn middle(&mut self, item: usize) -> Point<Pixels> {
        point(px(100.), self.row_bounds(item).center().y)
    }

    /// Where the Settled heading of a drag is, in window coordinates.
    fn heading(&mut self, zone: DropZone) -> Point<Pixels> {
        self.read(|a| {
            let flow = a.paper_drag.as_ref().unwrap().flow.as_ref().unwrap();
            let top = flow.heads.iter().find(|h| h.0 == zone).unwrap().1;
            let view = a.list_state.viewport_bounds();
            point(px(100.), view.origin.y + px(top - a.list_scroll_now()))
        })
    }
}

#[test]
fn a_dragged_row_takes_its_new_place_and_keeps_it_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    app.with(|a, window, cx| a.open_tutorial_project(window, cx));
    let before = app.active_ids();
    let selected = app.read(|a| a.current().unwrap().paper.id.clone());

    let from = app.grip(2);
    // Held over the second row. The first is a disagreement, which nothing can be dropped above.
    let top = point(
        from.x,
        app.row_bounds(1).top() + from.y - app.row_bounds(2).top(),
    );
    app.drag_to(from, top);
    assert_eq!(
        app.aim(),
        Some(DragAim::Insert {
            zone: DropZone::Active,
            at: 1
        })
    );
    app.release(top);

    let mut wanted = before.clone();
    let moved = wanted.remove(2);
    wanted.insert(1, moved);
    assert_eq!(app.active_ids(), wanted);
    app.read(|a| {
        assert!(a.paper_drag.is_none());
        assert!(a.is_current(&selected), "a drag is not a click");
    });

    drop(app);
    let mut again = TestApp::open(library(dir.path()));
    assert_eq!(again.active_ids(), wanted);
}

#[test]
fn dragging_from_another_sort_keeps_what_was_on_screen() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        a.list_sort = ListSort::Author;
        cx.notify();
    });
    let mut wanted = app.active_ids();
    let last = wanted.pop().unwrap();
    wanted.insert(0, last);

    let from = app.grip(wanted.len() - 1);
    let held = from.y - app.row_bounds(wanted.len() - 1).top();
    let top = point(
        from.x,
        app.row_bounds(0).top() + held + px(2. * crate::drag::HEAD_H),
    );
    app.drag_to(from, top);
    app.release(top);

    assert_eq!(app.read(|a| a.list_sort), ListSort::Default);
    assert_eq!(app.active_ids(), wanted);
}

#[test]
fn dragging_above_the_pinned_line_pins_and_below_it_unpins() {
    let mut app = TestApp::demo();
    let order = app.active_ids();
    let first = order[0].clone();
    app.with(|a, _, cx| a.toggle_pin_paper(&first, cx));
    app.cx.advance_clock(Duration::from_secs(1));
    app.settle();
    let id = app.active_ids()[2].clone();

    // To the top of the list, above the pinned paper.
    let from = app.grip(2);
    let top = point(from.x, app.row_bounds(0).top() + px(2.));
    app.drag_to(from, top);
    assert_eq!(
        app.aim(),
        Some(DragAim::Insert {
            zone: DropZone::Pinned,
            at: 0
        })
    );
    app.release(top);
    assert!(app.stored(&id).unwrap().pinned);
    assert_eq!(app.active_ids()[..2], [id.clone(), first.clone()]);

    // Back down among the unpinned ones.
    app.finish_springs();
    let from = app.grip(0);
    let low = app.middle(3);
    app.drag_to(from, low);
    assert!(matches!(
        app.aim(),
        Some(DragAim::Insert {
            zone: DropZone::Active,
            ..
        })
    ));
    app.release(low);
    assert!(!app.stored(&id).unwrap().pinned);
    assert_eq!(app.active_ids()[0], first);
}

#[test]
fn dragging_across_the_settled_line_settles_and_dragging_back_reopens() {
    let mut app = TestApp::demo();
    let id = app.active_ids()[1].clone();

    let from = app.grip(1);
    app.drag_to(from, point(from.x, from.y + px(8.)));
    let line = app.heading(DropZone::Settled);
    let below = point(line.x, line.y + px(60.));
    app.move_mouse(below, Some(MouseButton::Left));
    assert_eq!(
        app.aim(),
        Some(DragAim::Insert {
            zone: DropZone::Settled,
            at: 0
        })
    );
    app.release(below);
    assert!(app.stored(&id).unwrap().settled);
    assert_eq!(app.notice(), "Settled");
    app.settle();
    assert!(!app.active_ids().contains(&id));

    // And back up out of the opened section.
    app.with(|a, _, cx| a.toggle_settled_section(cx));
    app.finish_springs();
    let item = app.read(|a| {
        let papers = &a.workspace.as_ref().unwrap().papers;
        a.list_rows()
            .iter()
            .position(|row| matches!(row, ListRow::Paper(i) if papers[*i].paper.id == id))
            .unwrap()
    });
    let from = app.grip(item);
    let up = app.middle(1);
    app.drag_to(from, up);
    app.release(up);
    assert!(!app.stored(&id).unwrap().settled);
    assert!(app.active_ids().contains(&id));
}

#[test]
fn ctrl_z_and_cmd_z_undo_and_redo_settling_by_hand() {
    let mut app = TestApp::demo();
    let order = app.active_ids();
    let id = order[2].clone();
    app.with(|a, _, cx| a.toggle_settle_paper(&id, cx));
    assert!(app.stored(&id).unwrap().settled);
    app.settle();

    for (undo, redo) in [("ctrl-z", "ctrl-shift-z"), ("cmd-z", "cmd-shift-z")] {
        app.keys(undo);
        assert!(!app.stored(&id).unwrap().settled, "{undo}");
        assert_eq!(app.notice(), "Settle undone");
        assert_eq!(app.active_ids(), order);
        app.settle();
        app.keys(redo);
        assert!(app.stored(&id).unwrap().settled, "{redo}");
        assert_eq!(app.notice(), "Settle redone");
        app.settle();
    }
}

#[test]
fn a_settled_row_says_so_and_a_reopened_one_only_rises() {
    let mut app = TestApp::demo();
    let id = app.active_ids()[1].clone();
    let kind = |app: &mut TestApp| app.read(|a| a.row_flash.as_ref().map(|f| f.kind));
    app.cx
        .update_window(app.window, |_, _, cx| {
            app.app.update(cx, |a, cx| a.toggle_settle_paper(&id, cx));
        })
        .unwrap();
    assert_eq!(
        kind(&mut app),
        Some(FlashKind::Settle(SettleMotion::Settling))
    );
    app.settle();
    app.settle();
    assert_eq!(kind(&mut app), None);

    app.cx
        .update_window(app.window, |_, _, cx| {
            app.app.update(cx, |a, cx| a.toggle_settle_paper(&id, cx));
        })
        .unwrap();
    assert_eq!(
        kind(&mut app),
        Some(FlashKind::Settle(SettleMotion::Reopening))
    );
}

#[test]
fn a_reply_lists_what_the_model_is_checking_and_drops_it_when_done() {
    let mut app = TestApp::demo();
    let (steps, id) = app
        .cx
        .update_window(app.window, |_, window, cx| {
            app.app.update(cx, |a, cx| {
                a.chat_input
                    .update(cx, |input, cx| input.set_value("Why?", window, cx));
                a.submit_chat(window, cx);
                let id = a.current().unwrap().paper.id.clone();
                for (name, summary) in [
                    ("cite", "Checking a quote: \"aged 12 to 17\""),
                    ("record_criterion", "Assessing Adolescent population"),
                ] {
                    let start = StreamEvent::ToolStart {
                        name: name.into(),
                        summary: summary.into(),
                    };
                    a.on_chat_event(&id, start, cx);
                    if name == "cite" {
                        let end = StreamEvent::ToolEnd {
                            name: name.into(),
                            ok: true,
                        };
                        a.on_chat_event(&id, end, cx);
                    }
                }
                (a.current_reply().unwrap().steps.clone(), id)
            })
        })
        .unwrap();
    let shown: Vec<_> = steps.iter().map(|s| (s.label(), s.done)).collect();
    assert_eq!(
        shown,
        [
            ("Checking quote: \"aged 12 to 17\"".to_string(), true),
            (
                "Recording criterion: Adolescent population".to_string(),
                false
            ),
        ]
    );
    app.wait_until("the reply", |a| !a.replies.contains_key(&id));
}

#[test]
fn a_press_that_barely_moves_still_opens_the_paper() {
    let mut app = TestApp::demo();
    let id = app.active_ids()[2].clone();
    let at = app.grip(2);
    app.press(at, 1);
    let nudged = point(at.x + px(3.), at.y);
    app.move_mouse(nudged, Some(MouseButton::Left));
    assert_eq!(app.aim(), Some(DragAim::Pressed));
    app.release(nudged);
    app.read(|a| {
        assert!(a.paper_drag.is_none());
        assert!(a.is_current(&id));
    });
}

#[test]
fn a_row_pulled_out_of_the_sidebar_is_removed_and_can_be_brought_back() {
    let mut app = TestApp::demo();
    let order = app.active_ids();
    let id = order[1].clone();
    let file = app.stored(&id).unwrap().file_path;
    let from = app.grip(1);
    let outside = point(px(520.), from.y);

    app.drag_to(from, outside);
    assert_eq!(app.aim(), Some(DragAim::Remove));
    app.keys("escape");
    app.release(outside);
    assert!(app.stored(&id).is_some(), "escape lets go of it");

    // Changing one's mind by bringing it back in removes nothing.
    app.drag_to(from, outside);
    app.move_mouse(from, Some(MouseButton::Left));
    app.release(from);
    assert_eq!(app.active_ids(), order);

    app.drag_to(from, outside);
    app.release(outside);
    assert!(app.stored(&id).is_none());
    assert_eq!(app.notice(), "Removed from project");
    assert!(Path::new(&file).is_file(), "the PDF stays on disk");

    app.with(|a, window, cx| a.run_notice_action(NoticeAction::UndoRemove, window, cx));
    assert!(app.stored(&id).is_some());
    assert_eq!(app.active_ids(), order, "back in its old place");
}

#[test]
fn pinning_lifts_a_paper_to_the_top_and_unpinning_puts_it_back() {
    let mut app = TestApp::demo();
    let order = app.active_ids();
    let last = order.len() - 1;
    let id = order[last].clone();
    let motion = |app: &mut TestApp| {
        app.read(|a| {
            a.pin_motion
                .as_ref()
                .map(|m| (m.pinned, m.from_slot, m.to_slot))
        })
    };

    app.with(|a, _, cx| a.toggle_pin_paper(&id, cx));
    assert_eq!(motion(&mut app), Some((true, last, 0)));
    assert_eq!(app.active_ids()[0], id);
    app.cx.advance_clock(Duration::from_secs(1));
    app.settle();
    assert_eq!(motion(&mut app), None);

    app.with(|a, _, cx| a.toggle_pin_paper(&id, cx));
    assert_eq!(motion(&mut app), Some((false, 0, last)));
    assert_eq!(app.active_ids(), order);
}

#[test]
fn settled_papers_can_be_narrowed_to_one_decision() {
    let mut app = TestApp::demo();
    let active = app.active_ids();
    app.with(|a, _, cx| a.select_paper(2, cx));
    app.keys("u");
    let unsure = app.id_at(2);
    app.with(|a, _, cx| a.toggle_settle_paper(&unsure, cx));
    let undecided = active[3].clone();
    app.with(|a, _, cx| a.toggle_settle_paper(&undecided, cx));
    app.settle();

    let settled = |app: &mut TestApp| {
        app.read(|a| {
            let papers = &a.workspace.as_ref().unwrap().papers;
            a.visible_papers()
                .into_iter()
                .filter(|&i| papers[i].paper.settled)
                .map(|i| papers[i].paper.user_decision)
                .collect::<Vec<_>>()
        })
    };
    assert!(settled(&mut app).is_empty(), "folded away");

    // The funnel on the header, then the third option of its menu.
    let header = app.active_ids().len();
    let bounds = app.row_bounds(header);
    let funnel = point(bounds.right() - px(13.), bounds.top() + px(21.));
    app.move_mouse(funnel, None);
    app.click(funnel, 1);
    app.read(|a| {
        assert_eq!(a.list_menu, Some(ListMenu::Settled));
        assert!(!a.settled_open, "the funnel does not fold the section");
    });
    let excluded = point(
        funnel.x + px(70.),
        bounds.top() + px(8. + 2. + 4. + 27. * 2. + 13.),
    );
    app.move_mouse(excluded, None);
    app.click(excluded, 1);
    app.read(|a| {
        assert_eq!(a.settled_filter, SettledFilter::Exclude);
        assert_eq!(a.list_menu, None);
        assert!(a.settled_open);
    });
    assert_eq!(settled(&mut app), [Some(Decision::Exclude)]);

    for (filter, decision) in [
        (SettledFilter::Include, Some(Decision::Include)),
        (SettledFilter::Unsure, Some(Decision::Unsure)),
        (SettledFilter::Undecided, None),
    ] {
        app.with(|a, _, cx| a.set_settled_filter(filter, cx));
        assert_eq!(settled(&mut app), [decision], "{filter:?}");
    }

    // A filter that matches nothing keeps the header, so it can be changed back.
    app.with(|a, _, cx| a.toggle_settle_paper(&undecided, cx));
    assert!(app.read(|a| a.list_rows().contains(&ListRow::SettledHeader(0))));
    app.with(|a, _, cx| a.set_settled_filter(SettledFilter::All, cx));
    assert_eq!(settled(&mut app).len(), 3);
}

#[test]
fn tab_goes_round_all_three_tabs() {
    let mut app = TestApp::demo();
    let mut seen = Vec::new();
    for key in ["tab", "tab", "c"] {
        app.keys(key);
        seen.push(app.read(|a| a.right_tab));
    }
    assert_eq!(seen, [RightTab::Criteria, RightTab::Flags, RightTab::Chat]);
}

// --- Picking several papers -----------------------------------------------------------------

fn command() -> Modifiers {
    Modifiers {
        platform: true,
        ..Default::default()
    }
}

fn control() -> Modifiers {
    Modifiers {
        control: true,
        ..Default::default()
    }
}

fn shift() -> Modifiers {
    Modifiers {
        shift: true,
        ..Default::default()
    }
}

impl TestApp {
    fn paper_id(&mut self, idx: usize) -> String {
        self.read(|a| a.workspace.as_ref().unwrap().papers[idx].paper.id.clone())
    }

    fn open_paper_id(&mut self) -> String {
        self.read(|a| a.current().unwrap().paper.id.clone())
    }

    /// Somewhere on a paper's row that stays clear of its hover buttons.
    fn row_point(&mut self, id: &str) -> Point<Pixels> {
        let row = self.read(|a| {
            let papers = &a.workspace.as_ref().unwrap().papers;
            a.list_rows
                .iter()
                .position(|row| matches!(row, ListRow::Paper(i) if papers[*i].paper.id == id))
                .unwrap()
        });
        let bounds = self.row_bounds(row);
        point(bounds.origin.x + px(40.), bounds.center().y)
    }

    fn click_holding(&mut self, id: &str, modifiers: Modifiers) {
        let position = self.row_point(id);
        self.mouse(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }));
        self.mouse(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            ..Default::default()
        }));
        self.mouse(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }));
    }

    fn picked(&mut self) -> HashSet<String> {
        self.read(|a| a.selected_papers.clone())
    }

    /// A button of the bulk bar, placed from the sidebar's bottom right corner.
    fn click_bulk(&mut self, button: &str) {
        // The bar is still rising until its springs finish.
        self.finish_springs();
        let width = self.read(|a| a.drawn_sidebar_w);
        // 9pt bottom pad + 26pt single-line strip + 8pt foot gap + 20pt half bar.
        let y = LAPTOP.1 - 63.;
        let x = match button {
            "clear" => width - 27.,
            "settle" => width - 52.,
            "share" => width - 78.,
            "pin" => width - 104.,
            _ => panic!("no such button"),
        };
        self.click(point(px(x), px(y)), 1);
    }

    /// The (pinned, settled) the store holds for each paper.
    fn pin_and_settle(&mut self, ids: &[String]) -> Vec<(bool, bool)> {
        self.read(|a| {
            ids.iter()
                .map(|id| {
                    let paper = a.store.get_paper(id).unwrap().unwrap();
                    (paper.pinned, paper.settled)
                })
                .collect()
        })
    }
}

fn set_of(ids: &[&String]) -> HashSet<String> {
    ids.iter().map(|id| (*id).clone()).collect()
}

/// The open paper and two other active ones.
fn three_active(app: &mut TestApp) -> [String; 3] {
    let open = app.open_paper_id();
    let mut others = app.active_ids();
    others.retain(|id| *id != open);
    [open, others[0].clone(), others[1].clone()]
}

#[test]
fn command_and_control_clicks_pick_papers_and_a_plain_click_lets_go() {
    let mut app = TestApp::demo();
    let [open, second, third] = three_active(&mut app);

    app.click_holding(&second, command());
    assert_eq!(app.picked(), set_of(&[&open, &second]));
    assert_eq!(app.open_paper_id(), open);
    assert!(app.read(|a| a.paper_drag.is_none()));

    app.click_holding(&third, control());
    assert_eq!(app.picked(), set_of(&[&open, &second, &third]));
    app.click_holding(&second, command());
    assert_eq!(app.picked(), set_of(&[&open, &third]));
    app.click_holding(&open, control());
    app.click_holding(&third, command());
    assert!(app.picked().is_empty());

    // The open paper alone, when it is the one clicked.
    app.click_holding(&open, command());
    assert_eq!(app.picked(), set_of(&[&open]));

    app.click_holding(&second, Modifiers::default());
    assert!(app.picked().is_empty());
    assert_eq!(app.open_paper_id(), second);
    assert_eq!(app.read(|a| a.selection_anchor.clone()), Some(second));
}

#[test]
fn shift_clicks_pick_a_range_from_the_same_anchor() {
    let mut app = TestApp::demo();
    let ids = app.active_ids();
    app.click_holding(&ids[0], Modifiers::default());

    app.click_holding(&ids[3], shift());
    assert_eq!(app.picked(), ids[0..=3].iter().cloned().collect());
    app.click_holding(&ids[1], shift());
    assert_eq!(app.picked(), ids[0..=1].iter().cloned().collect());
    assert_eq!(app.open_paper_id(), ids[0]);

    // Upwards, from an anchor moved by a Cmd-click.
    app.click_holding(&ids[3], command());
    app.click_holding(&ids[2], shift());
    assert_eq!(app.picked(), ids[2..=3].iter().cloned().collect());

    // Across the Settled header, which is not a paper.
    app.with(|a, _, cx| a.toggle_settled_section(cx));
    let shown: Vec<usize> = app.read(|a| a.visible_papers());
    let below = app.paper_id(shown[ids.len()]);
    app.click_holding(&below, shift());
    assert_eq!(app.read(|a| a.selected_papers.len()), ids.len() - 3 + 1);
    assert!(app.picked().contains(&below));
}

#[test]
fn escape_lets_go_of_the_picked_papers_before_the_search() {
    let mut app = TestApp::demo();
    let [open, second, _] = three_active(&mut app);
    app.click_holding(&second, command());
    app.with(|a, _, _| a.title_filter = "a".into());

    app.keys("escape");
    assert!(app.picked().is_empty());
    assert_eq!(app.read(|a| a.selection_anchor.clone()), None);
    assert_eq!(app.read(|a| a.title_filter.clone()), "a");
    assert_eq!(app.open_paper_id(), open);
}

#[test]
fn removed_papers_and_other_projects_leave_the_pick() {
    let mut app = TestApp::demo();
    let [open, second, third] = three_active(&mut app);
    app.click_holding(&second, command());
    app.click_holding(&third, command());

    app.with(|a, _, cx| a.request_remove_paper(&second, cx));
    app.confirm_dialog();
    assert_eq!(app.picked(), set_of(&[&open, &third]));

    let other = app.read(|a| {
        let here = &a.workspace.as_ref().unwrap().project.id;
        a.projects
            .iter()
            .find(|p| p.id != *here)
            .unwrap()
            .id
            .clone()
    });
    app.with(|a, _, cx| a.open_project(&other, cx));
    assert!(app.picked().is_empty());
}

#[test]
fn the_bulk_bar_pins_every_picked_paper_and_then_unpins_them() {
    let mut app = TestApp::demo();
    let ids = three_active(&mut app);
    let pick = |app: &mut TestApp| {
        app.click_holding(&ids[1], command());
        app.click_holding(&ids[2], command());
        if !app.picked().contains(&ids[0]) {
            app.click_holding(&ids[0], command());
        }
        assert_eq!(app.picked(), ids.iter().cloned().collect());
    };

    pick(&mut app);
    app.click_bulk("pin");
    assert!(app.pin_and_settle(&ids).iter().all(|(pinned, _)| *pinned));
    assert!(app.notice().starts_with("Pinned "));
    assert!(app.picked().is_empty());

    pick(&mut app);
    app.click_bulk("pin");
    assert!(app.pin_and_settle(&ids).iter().all(|(pinned, _)| !*pinned));
    assert_eq!(app.notice(), "Unpinned 3 papers");
}

#[test]
fn one_undo_takes_back_a_whole_bulk_settle() {
    let mut app = TestApp::demo();
    let ids = three_active(&mut app);
    let settled = |app: &mut TestApp| {
        app.pin_and_settle(&ids)
            .into_iter()
            .map(|(_, settled)| settled)
            .collect::<Vec<_>>()
    };
    app.click_holding(&ids[1], command());
    app.click_holding(&ids[2], command());

    app.click_bulk("settle");
    assert_eq!(settled(&mut app), [true; 3]);
    assert_eq!(app.notice(), "Settled 3 papers");
    assert!(app.picked().is_empty());

    app.keys("cmd-z");
    assert_eq!(settled(&mut app), [false; 3]);
    assert_eq!(app.notice(), "Settle of 3 papers undone");
    app.keys("cmd-shift-z");
    assert_eq!(settled(&mut app), [true; 3]);
    app.keys("ctrl-z");
    assert_eq!(settled(&mut app), [false; 3]);
}

#[test]
fn picked_papers_that_are_all_settled_are_reopened() {
    let mut app = TestApp::demo();
    app.with(|a, _, cx| a.toggle_settled_section(cx));
    let shown: Vec<usize> = app.read(|a| a.visible_papers());
    let active = app.active_ids().len();
    let ids = [app.paper_id(shown[active]), app.paper_id(shown[active + 1])];
    // The open paper is not settled, so pick it and take it out again.
    app.click_holding(&ids[0], command());
    app.click_holding(&ids[1], command());
    let open = app.open_paper_id();
    app.click_holding(&open, command());
    assert_eq!(app.picked(), ids.iter().cloned().collect());

    app.click_bulk("settle");
    assert!(
        app.pin_and_settle(&ids)
            .iter()
            .all(|(_, settled)| !*settled)
    );
    assert_eq!(app.notice(), "Reopened 2 papers");
    app.keys("cmd-z");
    assert!(app.pin_and_settle(&ids).iter().all(|(_, settled)| *settled));
}

#[test]
fn the_bulk_bar_shares_exactly_the_picked_papers_and_can_be_cleared() {
    let mut app = TestApp::demo();
    let ids = app.active_ids();
    app.click_holding(&ids[0], Modifiers::default());
    app.click_holding(&ids[2], shift());

    app.click_bulk("share");
    app.read(|a| match &a.modal {
        ActiveModal::Share(share) => {
            assert_eq!(share.scope, ShareScope::Selected(ids[0..=2].to_vec()));
        }
        _ => panic!("the share dialog did not open"),
    });
    // The first Escape closes the dialog, and only the next lets go.
    app.keys("escape");
    assert_eq!(app.picked().len(), 3);

    app.click_bulk("clear");
    assert!(app.picked().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn a_control_click_on_macos_picks_instead_of_opening_the_menu() {
    let mut app = TestApp::demo();
    let [open, second, _] = three_active(&mut app);
    let position = app.row_point(&second);
    // What macOS sends: the key going down, then a right click with Ctrl taken off.
    let right_click = |app: &mut TestApp, control: bool| {
        app.mouse(PlatformInput::ModifiersChanged(ModifiersChangedEvent {
            modifiers: Modifiers {
                control,
                ..Default::default()
            },
            capslock: Default::default(),
        }));
        app.mouse(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Right,
            position,
            click_count: 1,
            ..Default::default()
        }));
    };

    right_click(&mut app, true);
    assert_eq!(app.picked(), set_of(&[&open, &second]));
    assert!(app.read(|a| a.paper_menu.is_none()));

    right_click(&mut app, false);
    assert!(app.read(|a| a.paper_menu.is_some()));
}

#[test]
fn demo_cli_opens_full_window_onboarding_and_walks_every_step() {
    let (config, problems) = CliConfig::parse(["--demo".into()]);
    assert!(problems.is_empty());
    assert_eq!(config.onboarding, Some(true));

    let mut cx = HeadlessAppContext::with_platform(
        text_system(),
        Arc::new(AppAssets),
        gpui_platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::app::bind_keys(cx);
    });
    let session = Session::open(&config.source);
    let mut app_entity = None;
    let _window = cx
        .open_window(size(px(LAPTOP.0), px(LAPTOP.1)), |window, cx| {
            let view = cx.new(|cx| LocusApp::new(config, session, Instant::now(), window, cx));
            app_entity = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .unwrap();
    let app = app_entity.unwrap();
    cx.run_until_parked();

    assert!(cx.update(|cx| app.read(cx).onboarding.is_some()));
    // Advance through all 3 fast onboarding steps (Providers -> Folder -> Start).
    assert_eq!(
        cx.update(|cx| app.read(cx).onboarding.as_ref().unwrap().step),
        crate::onboarding::OnboardingStep::Providers
    );
    let expected = [
        crate::onboarding::OnboardingStep::Folder,
        crate::onboarding::OnboardingStep::Start,
    ];
    for step in expected {
        let _ = _window.update(&mut cx, |_, window, cx| {
            app.update(cx, |a, cx| a.advance_onboarding(window, cx));
        });
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| app.read(cx).onboarding.as_ref().unwrap().step),
            step
        );
    }
    let _ = _window.update(&mut cx, |_, window, cx| {
        app.update(cx, |a, cx| a.advance_onboarding(window, cx));
    });
    cx.run_until_parked();
    assert!(cx.update(|cx| app.read(cx).onboarding.is_none()));
}

#[test]
fn onboarding_escape_returns_from_provider_setup_before_dismissing() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| {
        a.open_onboarding(false, window, cx);
        let ob = a.onboarding.as_mut().unwrap();
        ob.step = crate::onboarding::OnboardingStep::Providers;
        ob.provider_view = crate::ai_bridge::OnboardingProviderView::Setup(ProviderKind::OpenRouter);
    });
    app.keys("escape");
    assert!(app.read(|a| {
        let ob = a.onboarding.as_ref().unwrap();
        ob.step == crate::onboarding::OnboardingStep::Providers
            && ob.provider_view == crate::ai_bridge::OnboardingProviderView::ApiKeys
    }));
    app.keys("escape");
    assert!(app.read(|a| {
        let ob = a.onboarding.as_ref().unwrap();
        ob.step == crate::onboarding::OnboardingStep::Providers
            && ob.provider_view == crate::ai_bridge::OnboardingProviderView::List
    }));
    app.keys("escape");
    assert!(app.read(|a| a.onboarding.is_none()));
}

#[test]
fn accounts_connection_and_billing_star_follow_actual_auth_state() {
    use locus_ai::{
        AntigravityAuthStatus, ClaudeAuthStatus, CodexAccountStatus, OpenRouterCredit,
        OpenRouterKeyInfo, ProviderBilling,
    };
    let mut accounts = crate::ai_bridge::Accounts::default();
    assert!(accounts.connected_providers().is_empty());
    assert_eq!(
        accounts.expected_billing(ProviderKind::OpenRouter),
        ProviderBilling::Api
    );
    assert_eq!(
        accounts.expected_billing(ProviderKind::Claude),
        ProviderBilling::Subscription
    );
    assert_eq!(
        accounts.billing(ProviderKind::OpenRouter),
        ProviderBilling::Unknown
    );

    accounts.claude = Some(ClaudeAuthStatus {
        installed: true,
        logged_in: true,
        auth_method: Some("api_key".into()),
        plan_tier: None,
        detail: None,
    });
    accounts.codex = Some(CodexAccountStatus {
        installed: true,
        logged_in: false,
        account_type: None,
        plan_type: None,
        detail: None,
    });
    accounts.antigravity = Some(AntigravityAuthStatus {
        installed: false,
        logged_in: false,
        binary_path: None,
        email: None,
        plan_tier: None,
    });
    accounts.openrouter_key = Some(true);
    accounts.openrouter_info = Some(OpenRouterKeyInfo {
        label: Some("lab".into()),
        usage: Some(1.0),
        limit_remaining: Some(0.0),
        limit: None,
        usage_daily: None,
        usage_weekly: None,
        usage_monthly: None,
        is_free_tier: false,
        credit: OpenRouterCredit::Exhausted,
    });

    assert_eq!(
        accounts.connected_providers(),
        vec![ProviderKind::Claude, ProviderKind::OpenRouter]
    );
    assert_eq!(accounts.billing(ProviderKind::Claude), ProviderBilling::Api);
    assert_eq!(
        accounts.expected_billing(ProviderKind::Claude),
        ProviderBilling::Api
    );
    assert_eq!(
        accounts.billing(ProviderKind::OpenRouter),
        ProviderBilling::Api
    );
    assert_eq!(
        accounts.connection(ProviderKind::Codex),
        crate::ai_bridge::ProviderConnection::NeedsSignIn
    );
    assert_eq!(
        accounts.connection(ProviderKind::Antigravity),
        crate::ai_bridge::ProviderConnection::NeedsInstall
    );
    assert_eq!(
        crate::provider_card::row_summary(&accounts, ProviderKind::OpenRouter).status_label,
        "$0 credits"
    );
    assert_eq!(
        crate::provider_card::row_summary(&accounts, ProviderKind::Antigravity).status_label,
        "Set up"
    );
}

#[test]
fn signed_out_primary_provider_is_preserved_in_settings_without_silent_switch() {
    use locus_ai::{ClaudeAuthStatus, CodexAccountStatus};
    let mut app = TestApp::demo();
    app.with(|a, _, cx| {
        a.update_settings(
            |s| {
                s.primary_provider = "claude".into();
                s.primary_model = Some("claude-sonnet-4-6".into());
                s.secondary_provider = Some("codex".into());
                s.secondary_model = Some("gpt-5".into());
            },
            cx,
        );
        a.accounts.claude = Some(ClaudeAuthStatus {
            installed: true,
            logged_in: false,
            auth_method: None,
            plan_tier: None,
            detail: None,
        });
        a.accounts.codex = Some(CodexAccountStatus {
            installed: true,
            logged_in: true,
            account_type: Some("chatgpt".into()),
            plan_type: Some("plus".into()),
            detail: None,
        });
        a.model_menu = Some(crate::app::MenuHost::Composer);
    });
    app.settle();
    assert_eq!(app.read(|a| a.settings.primary_provider.clone()), "claude");
    assert_eq!(
        app.read(|a| a.settings.primary_model.clone()),
        Some("claude-sonnet-4-6".to_string())
    );
    assert_eq!(
        app.read(|a| a.settings.secondary_provider.clone()),
        Some("codex".to_string())
    );
    assert_eq!(
        app.read(|a| a.accounts.connected_providers()),
        vec![ProviderKind::Codex]
    );
}

#[test]
fn new_hotkeys_settle_pin_switch_tabs_and_cycle_projects() {
    let mut app = TestApp::demo();
    let first_project = app.read(|a| a.workspace.as_ref().unwrap().project.id.clone());

    // Tab switching via Cmd+1/2/3
    app.keys("cmd-1");
    assert_eq!(app.read(|a| a.right_tab), RightTab::Chat);
    app.keys("cmd-2");
    assert_eq!(app.read(|a| a.right_tab), RightTab::Criteria);
    app.keys("cmd-3");
    assert_eq!(app.read(|a| a.right_tab), RightTab::Flags);

    // Pin (P) and Settle (S)
    let id = app.read(|a| a.current().unwrap().paper.id.clone());
    let pinned_before = app.read(|a| a.current().unwrap().paper.pinned);
    app.keys("p");
    assert_ne!(
        app.read(|a| a
            .workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .find(|p| p.paper.id == id)
            .unwrap()
            .paper
            .pinned),
        pinned_before
    );
    app.keys("s");
    app.settle();
    assert!(app.read(|a| {
        a.workspace
            .as_ref()
            .unwrap()
            .papers
            .iter()
            .find(|p| p.paper.id == id)
            .unwrap()
            .paper
            .settled
    }));

    // Decide island (D)
    app.keys("d");
    assert!(app.read(|a| a.island_pinned));
    app.keys("escape");
    assert!(!app.read(|a| a.island_pinned));

    // Switch project menu (Cmd+K)
    app.keys("cmd-k");
    assert!(app.read(|a| a.project_menu_open));
    app.keys("escape");
    assert!(!app.read(|a| a.project_menu_open));

    // Cycle projects (Shift+Cmd+])
    app.keys("cmd-shift-]");
    app.settle();
    let second_project = app.read(|a| a.workspace.as_ref().unwrap().project.id.clone());
    assert_ne!(second_project, first_project);
}

#[test]
fn settings_appearance_grain_and_restore_defaults_with_undo() {
    let mut app = TestApp::demo();
    app.keys("cmd-,");
    assert!(app.read(|a| matches!(a.modal, ActiveModal::Settings(_))));

    app.with(|a, window, cx| {
        a.open_settings_page(crate::modals::SettingsPage::Appearance, window, cx);
        a.update_settings(
            |s| {
                s.appearance.surface = Some("#5B8FC9".into());
                s.appearance.grain = 40;
                s.appearance.glass = true;
                s.appearance.font_family = Some("Georgia".into());
            },
            cx,
        );
        a.apply_theme(window, cx);
    });
    app.settle();
    assert!(app.read(|a| a.palette.glass_active));
    assert!(app.read(|a| a.palette.grain_opacity > 0.0));
    assert_eq!(app.read(|a| a.active_font_family()), "Georgia");

    // Verify page-scoped Restore defaults + Undo preserves unrelated General changes.
    app.with(|a, window, cx| {
        a.restore_settings_page(crate::modals::SettingsPage::Appearance, window, cx);
    });
    app.settle();
    assert_eq!(app.read(|a| a.settings.appearance.surface.clone()), None);
    assert_eq!(app.read(|a| a.settings.appearance.grain), 0);

    app.with(|a, _, cx| {
        a.update_settings(|s| s.show_tooltips = false, cx);
    });
    app.with(|a, window, cx| a.undo_settings_reset(window, cx));
    app.settle();
    assert_eq!(
        app.read(|a| a.settings.appearance.surface.clone()),
        Some("#5B8FC9".to_string())
    );
    assert_eq!(app.read(|a| a.settings.appearance.grain), 40);
    // Unrelated General setting change made after reset is preserved!
    assert!(!app.read(|a| a.settings.show_tooltips));
}

#[test]
fn protocol_one_of_options_persist_and_screening_keeps_matched_option() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = TestApp::open(library(dir.path()));
    let (project_id, paper_id) = app.with(|a, window, cx| {
        assert!(a.create_project("Global health", "Classify disease and income", cx));
        let project = a.workspace.as_ref().unwrap().project.id.clone();
        a.add_criterion(
            &project,
            "Target disease",
            "",
            locus_core::CriterionKind::Inclusion,
            true,
            cx,
        );
        let paper = a
            .store
            .add_paper(&project, "Childhood diarrhea trial", "", 1)
            .unwrap();
        let paper_id = paper.id.clone();
        a.workspace
            .as_mut()
            .unwrap()
            .papers
            .push(crate::workspace::PaperEntry::new(paper));
        a.open_modal(ModalKind::Protocol, window, cx);
        (project, paper_id)
    });

    // 1. Switch criterion to OneOf, add options (with dedupe) and remove one, then reload.
    let criterion_id = app.read(|a| a.criteria()[0].id.clone());
    app.with(|a, window, cx| {
        a.set_criterion_kind(&criterion_id, locus_core::CriterionKind::OneOf, window, cx);
        a.add_criterion_options(
            &criterion_id,
            vec![
                "Diarrhea".into(),
                "Malaria".into(),
                "diarrhea".into(),
                "Pneumonia".into(),
            ],
            cx,
        );
        a.remove_criterion_option(&criterion_id, "Malaria", cx);
        a.close_modal(window, cx);
    });

    let reloaded = app.read(|a| a.store.list_criteria(&project_id).unwrap());
    assert_eq!(reloaded.len(), 1);
    assert_eq!(reloaded[0].kind, locus_core::CriterionKind::OneOf);
    assert_eq!(reloaded[0].options, vec!["Diarrhea", "Pneumonia"]);

    // Also verify drafting a OneOf criterion persists its kind and options.
    app.with(|a, _, cx| {
        let drafter = locus_ai::ProviderTarget {
            kind: ProviderKind::Claude,
            model: None,
            api_key: None,
            local: None,
        };
        let draft = locus_ai::DraftCriterion {
            title: "Country income".into(),
            description: "World Bank grouping".into(),
            is_inclusion: true,
            kind: Some("one_of".into()),
            options: vec![
                "Low- or middle-income country".into(),
                "High-income country".into(),
            ],
        };
        let usage = locus_ai::UsageMetrics {
            input_tokens: 100,
            output_tokens: 30,
            cost_usd: 0.0,
            duration_ms: 100,
        };
        a.finish_draft(&project_id, &drafter, Ok((vec![draft], usage)), cx);
    });
    app.read(|a| {
        let saved = a.store.list_criteria(&project_id).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[1].kind, locus_core::CriterionKind::OneOf);
        assert_eq!(
            saved[1].options,
            vec!["Low- or middle-income country", "High-income country"]
        );
    });

    // 2. Screening a paper with a OneOf criterion persists matched_option and keeps criteria intact.
    app.with(|a, _, cx| {
        let mut out = output(ProviderKind::Claude, &criterion_id, Some(Decision::Include));
        out.assessments[0].verdict = locus_core::CriterionVerdict::Met;
        out.assessments[0].matched_option = Some("Diarrhea".into());
        out.assessments[0].note = "Study focuses on acute pediatric diarrhea.".into();
        out.assessments[0].verified = true;
        out.assessments[0].unverified = false;
        out.assessments[0].unverified_reason = None;
        assert!(a.finish_screening(outcome(&paper_id, &project_id, Ok(out), None), cx));
    });

    // Render both Chat and Criteria tabs with the screened OneOf result.
    app.keys("cmd-1");
    app.keys("cmd-2");
    app.read(|a| {
        assert_eq!(a.criteria().len(), 2);
        let entry = a.current().unwrap();
        let saved_assessments = a.store.list_assessments(&paper_id).unwrap();
        assert_eq!(saved_assessments.len(), 1);
        assert_eq!(
            saved_assessments[0].matched_option.as_deref(),
            Some("Diarrhea")
        );
        assert_eq!(
            entry.assessments[0].matched_option.as_deref(),
            Some("Diarrhea")
        );
        assert_eq!(
            entry.primary_run.as_ref().unwrap().assessments[0]
                .matched_option
                .as_deref(),
            Some("Diarrhea")
        );
    });
}

fn project_names(app: &mut TestApp) -> Vec<String> {
    app.read(|a| a.projects.iter().map(|p| p.name.clone()).collect())
}

fn open_project_name(app: &mut TestApp) -> String {
    app.read(|a| a.workspace.as_ref().unwrap().project.name.clone())
}

/// A library of projects A, B and C on disk, with C open.
fn three_projects(path: &Path) -> TestApp {
    let mut app = TestApp::open(WorkspaceSource::Database(path.to_path_buf()));
    for name in ["A", "B", "C"] {
        app.with(|a, _, cx| assert!(a.create_project(name, "", cx)));
    }
    app
}

fn id_of(app: &mut TestApp, name: &str) -> String {
    app.read(|a| {
        let found = a.projects.iter().find(|p| p.name == name).unwrap();
        found.id.clone()
    })
}

/// The middle of a row of the open project switcher.
fn switcher_row(app: &mut TestApp, row: usize) -> Point<Pixels> {
    let list = app.read(|a| a.project_list_scroll.bounds());
    point(
        list.origin.x + px(60.),
        list.origin.y + px(row as f32 * 32.0 + 16.0),
    )
}

fn drag_to(app: &mut TestApp, position: Point<Pixels>) {
    app.mouse(PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    }));
}

#[test]
fn a_reordered_project_list_is_cycled_in_order_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locus.db");
    let mut app = three_projects(&path);
    let c = id_of(&mut app, "C");

    app.with(|a, _, cx| a.reorder_project(&c, 0, cx));
    assert_eq!(project_names(&mut app), ["C", "A", "B"]);
    app.keys("cmd-shift-]");
    assert_eq!(open_project_name(&mut app), "A");
    app.keys("cmd-shift-[");
    assert_eq!(open_project_name(&mut app), "C");

    // Past the end means last, and an unknown project is ignored.
    app.with(|a, _, cx| a.reorder_project(&c, 99, cx));
    app.with(|a, _, cx| a.reorder_project("gone", 0, cx));
    assert_eq!(project_names(&mut app), ["A", "B", "C"]);
    app.with(|a, _, cx| a.reorder_project(&c, 1, cx));

    // A new project goes to the end, and a deleted one leaves the rest in order.
    app.with(|a, _, cx| assert!(a.create_project("D", "", cx)));
    let a_id = id_of(&mut app, "A");
    app.with(|a, _, cx| a.open_project(&a_id, cx));
    app.with(|a, _, cx| a.delete_open_project(cx));
    assert_eq!(project_names(&mut app), ["C", "B", "D"]);
    drop(app);

    let session = Session::open(&WorkspaceSource::Database(path));
    let names: Vec<_> = session.projects.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["C", "B", "D"]);
}

#[test]
fn dragging_a_row_in_the_project_switcher_reorders_and_a_click_still_switches() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = three_projects(&dir.path().join("locus.db"));
    app.keys("cmd-k");

    // Drag the last row to the top. The menu stays and the open project does not change.
    let (from, to) = (switcher_row(&mut app, 2), switcher_row(&mut app, 0));
    app.press(from, 1);
    drag_to(&mut app, to);
    assert_eq!(app.read(|a| a.held_project().map(|h| h.to)), Some(0));
    assert_eq!(project_names(&mut app), ["A", "B", "C"]);
    app.release(to);
    assert_eq!(project_names(&mut app), ["C", "A", "B"]);
    assert!(app.read(|a| a.project_menu_open && a.project_drag.is_none()));
    assert_eq!(open_project_name(&mut app), "C");

    // Released far below the menu, it lands last.
    let from = switcher_row(&mut app, 0);
    let below = point(from.x, from.y + px(500.));
    app.press(from, 1);
    drag_to(&mut app, below);
    app.release(below);
    assert_eq!(project_names(&mut app), ["A", "B", "C"]);
    assert!(app.read(|a| a.project_menu_open));

    // Escape drops nothing and closes the menu.
    let (from, to) = (switcher_row(&mut app, 0), switcher_row(&mut app, 2));
    app.press(from, 1);
    drag_to(&mut app, to);
    app.keys("escape");
    assert!(app.read(|a| !a.project_menu_open && a.project_drag.is_none()));
    app.release(to);
    assert_eq!(project_names(&mut app), ["A", "B", "C"]);

    // A press that barely moves is a click, which switches and closes.
    app.keys("cmd-k");
    let at = switcher_row(&mut app, 1);
    app.press(at, 1);
    drag_to(&mut app, point(at.x, at.y + px(3.)));
    app.release(at);
    assert_eq!(open_project_name(&mut app), "B");
    assert!(app.read(|a| !a.project_menu_open));
    assert_eq!(project_names(&mut app), ["A", "B", "C"]);
}

#[test]
fn a_long_project_list_scrolls_while_a_row_is_held_at_its_edge() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = three_projects(&dir.path().join("locus.db"));
    for name in ["D", "E", "F", "G", "H", "I", "J"] {
        app.with(|a, _, cx| assert!(a.create_project(name, "", cx)));
    }
    app.keys("cmd-k");
    let from = switcher_row(&mut app, 0);
    let edge = app.read(|a| a.project_list_scroll.bounds().bottom()) - px(4.);
    let edge = point(from.x, edge);
    app.press(from, 1);
    drag_to(&mut app, edge);
    app.run_frames(60);
    app.release(edge);
    assert_eq!(project_names(&mut app).last().unwrap(), "A");
}

#[test]
fn flag_batch_is_deduplicated_and_saved_with_multiword_terms() {
    let mut app = TestApp::demo();
    app.with(|a,window,cx|{
        a.open_modal(ModalKind::Flags,window,cx);
        a.merge_flags(serde_json::from_str(r#"{"include":["virtual visit","RCT"],"exclude":["Virtual visit"],"neutral":["registration"]}"#).unwrap(),cx);
    });
    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        let flags = a.store.list_flags(&ws.project.id).unwrap();
        assert_eq!(flags.len(), ws.flags.len());
        assert_eq!(
            flags
                .iter()
                .filter(|f| f.name.eq_ignore_ascii_case("virtual visit"))
                .count(),
            1
        );
        assert!(
            flags.iter().any(|f| f.terms == ["virtual visit"]
                && f.polarity == locus_core::FlagPolarity::Positive)
        );
    });
}

#[test]
#[ignore = "captures chat and loading visuals with Metal"]
fn draws_inline_citation_and_flag_draft() {
    let mut app = TestApp::demo();
    app.with(|a,_,cx|{
        let entry=a.workspace.as_mut().unwrap().papers.iter_mut().find(|p|!p.chat.is_empty()).unwrap();
        let m=entry.chat.iter_mut().find(|m|m.role==ChatRole::Assistant && !m.citations.is_empty()).unwrap();
        m.citations[0].id="cit_1".into();
        m.content="Enrollment was restricted to **adults**, ages 18 to 64 [cit_1]. No adolescents were enrolled.".into();
        cx.notify();
    });
    app.save_picture("inline");
    app.with(|a, window, cx| {
        a.open_modal(ModalKind::Flags, window, cx);
        a.drafting_flags = Some(a.workspace.as_ref().unwrap().project.id.clone());
        cx.notify();
    });
    app.save_picture("drafting");
}

fn sample_update_release() -> crate::updater::Release {
    crate::updater::Release {
        version: semver::Version::new(0, 2, 0),
        tag: "v0.2.0".into(),
        notes: vec![
            "Faster screening queues.".into(),
            "Atomic macOS updates.".into(),
        ],
        release_url: "https://github.com/ifeakinloye/locus/releases/tag/v0.2.0".into(),
        zip: Some(crate::updater::ReleaseAsset {
            name: "Locus-0.2.0-macOS-arm64.zip".into(),
            url: "https://github.com/ifeakinloye/locus/releases/download/v0.2.0/Locus-0.2.0-macOS-arm64.zip".into(),
            bytes: Some(42_000_000),
            sha256_url: None,
        }),
        dmg: None,
    }
}

#[test]
fn update_button_and_popover_follow_update_state_and_escape() {
    use crate::updater::{UpdateError, UpdateState};
    let mut app = TestApp::demo();
    assert!(app.read(|a| a.update_state.can_check() && !a.update_popover_open));

    for quiet in [
        UpdateState::Checking,
        UpdateState::UpToDate,
        UpdateState::Failed {
            release: None,
            error: UpdateError::Network("offline".into()),
        },
    ] {
        app.with(|a, _, cx| {
            a.update_state = quiet;
            cx.notify();
        });
        app.settle();
        assert!(app.read(|a| a.update_state.release().is_none()));
    }

    let release = sample_update_release();
    app.with(|a, _, cx| {
        a.update_state = UpdateState::Available(release);
        a.toggle_update_popover(cx);
    });
    app.settle();
    assert!(app.read(|a| !a.update_state.can_check() && a.update_popover_open));

    app.keys("escape");
    assert!(app.read(|a| !a.update_popover_open));
}

#[test]
fn staged_update_refuses_restart_while_screening_is_active() {
    use crate::updater::UpdateState;
    let mut app = TestApp::demo();
    let release = sample_update_release();
    app.with(|a, _, cx| {
        a.update_state = UpdateState::ReadyToRelaunch {
            release: release.clone(),
            staged: PathBuf::from("/tmp/locus-update-test/Locus.app"),
        };
        a.set_batch_paused(true, cx);
        a.analyze_all_unscreened(cx);
    });
    app.settle();
    assert!(app.read(|a| !a.screening.is_idle()));

    app.with(|a, _, cx| a.install_staged_update(cx));
    assert!(app.read(|a| matches!(a.update_state, UpdateState::ReadyToRelaunch { .. })));

    app.with(|a, _, cx| a.cancel_batch(cx));
    app.wait_until("screening queue empties", |a| a.screening.is_idle());
    assert!(app.read(|a| a.screening.is_idle()));
}

#[test]
fn auto_check_updates_toggle_persists_in_settings_and_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("locus.db");
    let mut app = TestApp::open(WorkspaceSource::Database(path.clone()));
    assert!(app.read(|a| a.settings.auto_check_updates));

    app.with(|a, window, cx| {
        a.open_settings_page(crate::modals::SettingsPage::General, window, cx);
        a.update_settings(|s| s.auto_check_updates = false, cx);
    });
    app.settle();
    assert!(app.read(|a| !a.settings.auto_check_updates));
    assert!(app.read(|a| !a.store.load_settings().unwrap().auto_check_updates));
}

#[test]
fn human_blinding_hides_ai_across_all_surfaces_until_decided() {
    let mut app = TestApp::demo();
    // Paper 1 in demo is undecided with an AI Exclude suggestion and citation evidence.
    let (paper_id, project_id, criterion_id) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        (
            ws.papers[1].paper.id.clone(),
            ws.project.id.clone(),
            ws.criteria[0].id.clone(),
        )
    });
    app.with(|a, _, cx| {
        a.select_paper(1, cx);
        // Add a dual-screener disagreement on this paper so Disagreements filter is exercised.
        let mut primary = output(ProviderKind::Claude, &criterion_id, Some(Decision::Exclude));
        primary.model = "default".into();
        let mut secondary = output(ProviderKind::Codex, &criterion_id, Some(Decision::Include));
        secondary.model = "default".into();
        let dual = outcome(&paper_id, &project_id, Ok(primary), Some(secondary));
        assert!(a.finish_screening(dual, cx));

        // Add an assistant chat message with a pending decision proposal.
        let msg_id = new_uuid();
        let entry = a.workspace.as_mut().unwrap().paper_mut(&paper_id).unwrap();
        entry.chat.push(locus_core::ChatMessage {
            id: new_uuid(),
            paper_id: paper_id.clone(),
            role: ChatRole::User,
            content: "Should we exclude?".into(),
            citations: Vec::new(),
            decision_proposal: None,
            provider: None,
            model: None,
            created_at: 0,
        });
        entry.chat.push(locus_core::ChatMessage {
            id: msg_id,
            paper_id: paper_id.clone(),
            role: ChatRole::Assistant,
            content: "Yes, exclude for adolescent population.".into(),
            citations: Vec::new(),
            decision_proposal: Some(DecisionChangeProposal {
                suggested_decision: Decision::Exclude,
                reason: "Wrong age range".into(),
                primary_criterion_id: None,
                status: ProposalStatus::Pending,
            }),
            provider: None,
            model: None,
            created_at: 1,
        });

        // Turn on Human Blinding.
        a.set_hide_ai_until_decided(true, cx);
        a.show_opening_citation();
    });
    app.settle();

    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        let entry = ws.paper(&paper_id).unwrap();
        let blinded = a.ai_hidden_for(&paper_id);
        assert!(blinded);

        // 1. Sidebar dot & tooltip leak no AI verdict or screener disagreement.
        assert_eq!(entry.status_for(blinded), RowStatus::Blinded);
        let label = entry.status_label_for(&ws.criteria, &a.accounts.models, blinded);
        assert_eq!(label, "Analyzed — AI hidden until you decide");
        assert!(!label.contains("Exclude"));
        assert!(!label.contains("Include"));
        assert!(!label.contains("Suggestion"));
        assert!(!label.contains("disagreed"));

        // 2. Dynamic Island shows neutral Analyzed / Decide with no suggestion readout.
        assert_eq!(
            a.island_test_state(a.palette),
            Some(("Analyzed".into(), "Decide", None))
        );

        // 3. PDF highlights & auto-jump suppress AI citations while blinded.
        assert!(a.active_highlight.is_none());
        let citation_color = a.palette.citation_hl;
        for page_idx in 0..entry.paper.page_count.max(1) as usize {
            assert!(
                a.page_marks(page_idx, a.palette)
                    .iter()
                    .all(|(_, color)| *color != citation_color),
                "page {page_idx} leaked an AI citation highlight while blinded"
            );
        }

        // 4. List filters hide blinded papers from Disagreements and Suggested.
        assert!(!ws.has_disagreements_with_revealed(&a.revealed_ai_papers));
        let disagreed = ws.listing_with_blinding(
            ListFilter::Disagreements,
            ListSort::Default,
            "",
            &a.criterion_updated_times,
            &a.revealed_ai_papers,
        );
        assert!(disagreed.active.is_empty() && disagreed.settled.is_empty());
        let suggested = ws.listing_with_blinding(
            ListFilter::Suggested,
            ListSort::Default,
            "",
            &a.criterion_updated_times,
            &a.revealed_ai_papers,
        );
        assert!(!suggested.active.contains(&1));
    });

    // Human decides Exclude: blinding lifts immediately, and AI reason is NOT silently copied.
    app.keys_staying("e");
    app.settle();
    app.with(|a, _, _| a.show_opening_citation());
    app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        let entry = ws.paper(&paper_id).unwrap();
        assert!(!a.ai_hidden_for(&paper_id));
        assert_eq!(entry.paper.user_decision, Some(Decision::Exclude));
        assert_eq!(entry.paper.user_exclusion_criterion_id, None);
        assert_eq!(entry.status_for(false), RowStatus::Decided(Decision::Exclude));
        let (label, action, readout) = a.island_test_state(a.palette).unwrap();
        assert_eq!(label, "Excluded");
        assert_eq!(action, "Change");
        assert_eq!(
            readout,
            Some(("Exclusion reason".into(), "No specific criterion".into()))
        );
        if entry.opening_citation().is_some() {
            assert!(a.active_highlight.is_some());
        }
    });
}
