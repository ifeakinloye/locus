//! Tests for `ui::presence`, exit hitboxes, dialog retirement, and `#project-switcher` layout.

use std::time::{Duration, Instant};

use gpui::{
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point, Pixels,
    TouchPhase,
};

use crate::modals::{ActiveModal, ModalKind, SettingsPage};
use crate::sidebar::{ListMenu, test_probes};
use crate::ui::Slot;

use super::TestApp;

fn click_now(app: &mut TestApp, position: Point<Pixels>) {
    app.cx
        .update_window(app.window, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
}

fn draw_now(app: &mut TestApp) {
    app.cx
        .update_window(app.window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
}

#[test]
fn slot_enters_reverses_exits_and_respects_still() {
    let t0 = Instant::now();
    let mut slot = Slot::new(t0);
    assert!(slot.step(None, t0, false).is_none());

    // Enter starts at 0 and reaches 1 after 160ms.
    let p = slot.step(Some("a"), t0, false).unwrap();
    assert!(!p.leaving);
    assert_eq!(p.shown, 0.0);
    let p = slot
        .step(Some("a"), t0 + Duration::from_millis(160), false)
        .unwrap();
    assert_eq!(p.shown, 1.0);
    assert!(!p.leaving);

    // Exit keeps the last value until 120ms have elapsed, then returns None.
    let t_close = t0 + Duration::from_millis(200);
    let p = slot.step(None, t_close, false).unwrap();
    assert!(p.leaving);
    assert_eq!(p.value, "a");
    assert_eq!(p.shown, 1.0);
    let p = slot
        .step(None, t_close + Duration::from_millis(60), false)
        .unwrap();
    assert!(p.leaving);
    assert!(p.shown > 0.0 && p.shown < 1.0, "got {}", p.shown);
    assert!(
        slot.step(None, t_close + Duration::from_millis(120), false)
            .is_none()
    );

    // Reversing midway starts from the current shown value, not from 0 or 1.
    let t_open = t_close + Duration::from_millis(200);
    slot.step(Some("b"), t_open, false);
    let t_mid = t_open + Duration::from_millis(80);
    let mid = slot.step(Some("b"), t_mid, false).unwrap().shown;
    assert!(mid > 0.0 && mid < 1.0, "got {mid}");
    let rev = slot.step(None, t_mid, false).unwrap();
    assert!(rev.leaving);
    assert!((rev.shown - mid).abs() < 1e-5, "mid={mid} rev={}", rev.shown);
    let rev_later = slot
        .step(None, t_mid + Duration::from_millis(20), false)
        .unwrap();
    assert!(rev_later.shown < mid);

    // Reduced motion jumps straight to open/closed.
    let t_still = t_mid + Duration::from_millis(500);
    let p = slot.step(Some("c"), t_still, true).unwrap();
    assert_eq!(p.shown, 1.0);
    assert!(slot.step(None, t_still, true).is_none());
}

#[test]
fn leaving_project_menu_lets_clicks_through_at_40ms_and_is_gone_at_200ms() {
    let mut app = TestApp::demo();
    let initial_paper = app.open_paper_id();
    let (target_row, target_paper) = app.read(|a| {
        let ws = a.workspace.as_ref().unwrap();
        a.list_rows()
            .into_iter()
            .enumerate()
            .find_map(|(slot, row)| match row {
                crate::sidebar::ListRow::Paper(idx) => {
                    let id = ws.papers[idx].paper.id.clone();
                    (id != initial_paper).then_some((slot, id))
                }
                _ => None,
            })
            .expect("demo should have another active paper")
    });
    assert_ne!(initial_paper, target_paper);

    // Ensure project menu covers the target row.
    test_probes::reset_project_menu();
    app.cx
        .update_window(app.window, |_, _, cx| {
            app.app.update(cx, |a, cx| {
                a.project_menu_open = true;
                cx.notify();
            });
        })
        .unwrap();
    app.cx.advance_clock(Duration::from_millis(200));
    draw_now(&mut app);
    let menu_bounds = test_probes::PROJECT_MENU_BOUNDS
        .get()
        .expect("project menu should be drawn while open");
    let row_bounds = app.row_bounds(target_row);
    let click_at = gpui::point(row_bounds.center().x, row_bounds.origin.y + gpui::px(12.));
    assert!(
        menu_bounds.contains(&click_at) && row_bounds.contains(&click_at),
        "expected point {click_at:?} inside both row {row_bounds:?} and project menu {menu_bounds:?}"
    );

    // Close the menu and advance 40ms: still drawn, but inert so clicks hit the row behind.
    app.cx
        .update_window(app.window, |_, _, cx| {
            app.app.update(cx, |a, cx| {
                a.project_menu_open = false;
                cx.notify();
            });
        })
        .unwrap();
    app.cx.advance_clock(Duration::from_millis(40));
    test_probes::reset_project_menu();
    draw_now(&mut app);
    assert!(
        test_probes::PROJECT_MENU_BOUNDS.get().is_some(),
        "project menu should still be fading out at 40ms"
    );

    click_now(&mut app, click_at);
    assert_eq!(
        app.open_paper_id(),
        target_paper,
        "click at 40ms should pass through leaving project menu to the paper row behind"
    );

    // By 200ms after closing, the menu should no longer be drawn.
    app.cx.advance_clock(Duration::from_millis(160));
    test_probes::reset_project_menu();
    draw_now(&mut app);
    assert!(
        test_probes::PROJECT_MENU_BOUNDS.get().is_none(),
        "project menu should be gone by 200ms"
    );
}

#[test]
fn switching_filter_to_add_immediately_lets_add_item_run() {
    let mut app = TestApp::demo();

    // Open Filter menu and draw it.
    app.cx
        .update_window(app.window, |_, _, cx| {
            app.app.update(cx, |a, cx| {
                a.list_menu = Some(ListMenu::Filter);
                cx.notify();
            });
        })
        .unwrap();
    app.cx.advance_clock(Duration::from_millis(200));
    draw_now(&mut app);

    // Close Filter and open Add immediately on the next frame.
    test_probes::COVI_ITEM_BOUNDS.set(None);
    app.cx
        .update_window(app.window, |_, _, cx| {
            app.app.update(cx, |a, cx| {
                a.list_menu = Some(ListMenu::Add);
                cx.notify();
            });
        })
        .unwrap();
    app.cx.advance_clock(Duration::from_millis(16));
    draw_now(&mut app);
    let covi_bounds = test_probes::COVI_ITEM_BOUNDS
        .get()
        .expect("Add menu should draw Import from Covidence");

    click_now(&mut app, covi_bounds.center());
    assert!(
        app.read(|a| matches!(a.modal, ActiveModal::CovidenceImport(_))),
        "clicking Import from Covidence should open its dialog"
    );
}

#[test]
fn closing_settings_with_focused_cost_limit_does_not_save_draft() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| {
        a.update_settings(|s| s.daily_cost_limit_usd = Some(1.50), cx);
        a.open_settings_page(SettingsPage::Providers, window, cx);
        if let ActiveModal::Settings(form) = &a.modal {
            let cost = form.cost_limit.clone();
            cost.update(cx, |input, cx| {
                input.focus(window, cx);
                input.set_value("99.00", window, cx);
            });
        } else {
            panic!("Settings modal should be open");
        }
    });

    app.with(|a, window, cx| a.close_modal(window, cx));
    app.cx.advance_clock(Duration::from_millis(200));
    draw_now(&mut app);
    app.settle();

    assert_eq!(
        app.read(|a| a.settings.daily_cost_limit_usd),
        Some(1.50),
        "retiring Settings must drop blur subscriptions before closing"
    );
    assert!(app.read(|a| matches!(a.closing_modal, ActiveModal::None)));
}

#[test]
fn deleting_project_from_dialog_clears_closing_modal_next_frame() {
    let mut app = TestApp::demo();
    app.with(|a, window, cx| {
        a.open_modal(ModalKind::Protocol, window, cx);
    });
    assert!(app.read(|a| matches!(a.modal, ActiveModal::Project(_))));

    app.cx
        .update_window(app.window, |_, window, cx| {
            app.app.update(cx, |a, cx| {
                a.close_modal(window, cx);
                assert!(matches!(a.closing_modal, ActiveModal::Project(_)));
                a.delete_open_project(cx);
            });
        })
        .unwrap();

    // Next frame sees the workspace project id changed and clears the stale closing dialog.
    draw_now(&mut app);
    assert!(
        app.read(|a| matches!(a.closing_modal, ActiveModal::None)),
        "closing_modal must be cleared once the project it referred to is deleted"
    );
}

#[test]
fn project_switcher_keeps_constant_bounds_for_short_long_and_mid_swipe() {
    let mut app = TestApp::demo();
    let measure = |app: &mut TestApp| {
        test_probes::SWITCHER_BOUNDS.set(None);
        draw_now(app);
        test_probes::SWITCHER_BOUNDS
            .get()
            .expect("#project-switcher bounds should be recorded")
    };

    app.with(|a, _, cx| a.edit_project("Hi", "", cx));
    let short_bounds = measure(&mut app);

    app.with(|a, _, cx| {
        a.edit_project(
            "A very long systematic review project title that truncates inside the pill",
            "",
            cx,
        );
    });
    let long_bounds = measure(&mut app);
    assert_eq!(
        short_bounds, long_bounds,
        "pill bounds must not change between short and long project names"
    );

    let width = app.read(|a| a.drawn_sidebar_w);
    app.scroll_sidebar(0., TouchPhase::Started);
    app.scroll_sidebar(-width * 0.25, TouchPhase::Moved);
    let swipe_bounds = measure(&mut app);
    assert_eq!(
        short_bounds, swipe_bounds,
        "pill bounds must not change mid-swipe"
    );
}
