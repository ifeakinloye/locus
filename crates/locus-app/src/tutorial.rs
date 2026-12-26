//! 30-second interactive spatial tour of Locus: highlights each workspace area in turn
//! (projects & paper queue -> right-panel evidence/criteria/flags -> floating decision bar)
//! with live click-through or Next/Back controls. Leaving the tutorial for another project
//! (or creating a new project) removes the tutorial automatically unless the reviewer added
//! their own papers to it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::PoisonError;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Context, Edges, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, PathBuilder, Pixels, Point,
    SharedString, Size, SpringAnimation, SpringConfig, Stateful, StatefulInteractiveElement,
    Styled, Window, canvas, div, ease_out_quint, point, px, quad, size,
};
use gpui_kit_assets::IconName;
use locus_core::{Lesson, STARTER_QUESTION, TutorialRecord, seed_tutorial};

use crate::app::LocusApp;
use crate::cli::RightTab;
use crate::commands::{COMMANDS, Command};
use crate::modals::{ActiveModal, ModalKind};
use crate::session::apply_project_order;
use crate::theme::Palette;
use crate::ui::{ButtonKind, button, icon_button, inert, presence};
use crate::workspace::Workspace;

const CARD_W: f32 = 308.0;
const CARD_EST_H: f32 = 152.0;
const CARD_DONE_H: f32 = 172.0;
const CARD_MARGIN: f32 = 12.0;
const CARD_GAP: f32 = 14.0;
const ARROW_DEPTH: f32 = 8.0;
const ARROW_HALF_BASE: f32 = 8.0;

/// Live UI controls the 30-second tour highlights and anchors beside.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CoachTarget {
    ProjectSwitcher,
    CitationP2,
    DecisionIsland,
    ScreenerRow,
}

impl CoachTarget {
    fn radius(self) -> f32 {
        match self {
            Self::ProjectSwitcher => 8.0,
            Self::CitationP2 => 6.0,
            Self::DecisionIsland => 18.0,
            Self::ScreenerRow => 7.0,
        }
    }

    fn preferred_side(self) -> CoachSide {
        match self {
            Self::ProjectSwitcher => CoachSide::Right,
            Self::CitationP2 => CoachSide::Below,
            Self::DecisionIsland => CoachSide::Above,
            Self::ScreenerRow => CoachSide::Left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoachSide {
    Left,
    Right,
    Above,
    Below,
}

#[derive(Default)]
struct TargetSlots {
    measured: HashMap<CoachTarget, Bounds<Pixels>>,
    next: HashMap<CoachTarget, Bounds<Pixels>>,
}

/// Frame-to-frame registry of live screen bounds for tutorial target controls.
#[derive(Clone, Default)]
pub struct TutorialTargets {
    inner: Rc<RefCell<TargetSlots>>,
}

impl TutorialTargets {
    pub fn begin_frame(&self) {
        let mut slots = self.inner.borrow_mut();
        let prev = std::mem::take(&mut slots.next);
        slots.measured = prev;
    }

    pub fn clear(&self) {
        let mut slots = self.inner.borrow_mut();
        slots.measured.clear();
        slots.next.clear();
    }

    pub fn get(&self, target: CoachTarget) -> Option<Bounds<Pixels>> {
        self.inner.borrow().measured.get(&target).copied()
    }

    fn record(&self, target: CoachTarget, bounds: Bounds<Pixels>, window: &mut Window) {
        let mut slots = self.inner.borrow_mut();
        let changed = slots
            .measured
            .get(&target)
            .is_none_or(|prev| bounds_differ(*prev, bounds));
        slots.next.insert(target, bounds);
        if changed {
            window.request_animation_frame();
        }
    }
}

fn bounds_differ(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let diff = |x: Pixels, y: Pixels| (f32::from(x) - f32::from(y)).abs() > 0.5;
    diff(a.origin.x, b.origin.x)
        || diff(a.origin.y, b.origin.y)
        || diff(a.size.width, b.size.width)
        || diff(a.size.height, b.size.height)
}

/// Zero-layout probe placed inside a live control to record its screen bounds during prepaint.
pub fn probe_target(targets: &TutorialTargets, target: CoachTarget) -> AnyElement {
    let targets = targets.clone();
    canvas(
        move |bounds, window, _| {
            if f32::from(bounds.size.width) > 1.0 && f32::from(bounds.size.height) > 1.0 {
                targets.record(target, bounds, window);
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Four-step 30-second orientation across Locus's spaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TourStep {
    /// Top-left project switcher pill & left paper queue.
    Projects,
    /// Right panel: AI suggestions, criteria, flags & clickable citations.
    Evidence,
    /// Center PDF & floating bottom decision island.
    Decide,
    /// Wrap-up card: compare two screeners or start a real project.
    Done,
    /// Post-Done touchpoint on Mendez spotlighting Row 2 (dual screeners).
    Compare,
}

impl TourStep {
    pub fn index(self) -> usize {
        match self {
            Self::Projects => 0,
            Self::Evidence => 1,
            Self::Decide => 2,
            Self::Done => 3,
            Self::Compare => 4,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Projects => Self::Evidence,
            Self::Evidence => Self::Decide,
            Self::Decide | Self::Done => Self::Done,
            Self::Compare => Self::Compare,
        }
    }

    pub fn prev(self) -> Option<Self> {
        match self {
            Self::Projects | Self::Compare => None,
            Self::Evidence => Some(Self::Projects),
            Self::Decide => Some(Self::Evidence),
            Self::Done => Some(Self::Decide),
        }
    }

    pub fn target(self) -> Option<CoachTarget> {
        match self {
            Self::Projects => Some(CoachTarget::ProjectSwitcher),
            Self::Evidence => Some(CoachTarget::CitationP2),
            Self::Decide => Some(CoachTarget::DecisionIsland),
            Self::Done => None,
            Self::Compare => Some(CoachTarget::ScreenerRow),
        }
    }

    pub fn copy(self) -> (&'static str, &'static str) {
        match self {
            Self::Projects => (
                "Projects & paper queue",
                "Hover or click here to switch projects or edit your protocol. Drop PDFs anywhere to import.",
            ),
            Self::Evidence => (
                "AI evidence, criteria & flags",
                "Suggestions, criteria, and keyword flags live on the right. Click p. 2 to jump straight to the quote.",
            ),
            Self::Decide => (
                "Record your decision",
                "Press [I], [U], or [E] (or click this bar) to settle a paper and move on. {Undo} undoes anytime.",
            ),
            Self::Done => (
                "You're ready to screen",
                "One sample paper hides an AI mistake. Another splits two screeners. This tutorial removes itself when you leave.",
            ),
            Self::Compare => (
                "Compare the two screeners",
                "Swipe sideways here, or click a name. Both share the chat below.",
            ),
        }
    }
}

#[derive(Clone)]
pub struct Tutorial {
    pub record: TutorialRecord,
    pub step: TourStep,
}

impl Tutorial {
    pub fn new(record: TutorialRecord) -> Self {
        Self {
            record,
            step: TourStep::Projects,
        }
    }
}

/// Placement result for the anchored coach-mark card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardPlacement {
    pub x: f32,
    pub y: f32,
    pub arrow: Option<(CoachSide, f32)>,
}

pub fn place_coach_card(
    target: Bounds<Pixels>,
    preferred: CoachSide,
    card_w: f32,
    card_h: f32,
    viewport: Size<Pixels>,
) -> CardPlacement {
    let vw = f32::from(viewport.width).max(card_w + 2.0 * CARD_MARGIN);
    let vh = f32::from(viewport.height).max(card_h + 2.0 * CARD_MARGIN);
    let tx = f32::from(target.origin.x);
    let ty = f32::from(target.origin.y);
    let tw = f32::from(target.size.width);
    let th = f32::from(target.size.height);
    let tcx = tx + tw * 0.5;
    let tcy = ty + th * 0.5;

    let order = match preferred {
        CoachSide::Left => [
            CoachSide::Left,
            CoachSide::Below,
            CoachSide::Above,
            CoachSide::Right,
        ],
        CoachSide::Right => [
            CoachSide::Right,
            CoachSide::Below,
            CoachSide::Above,
            CoachSide::Left,
        ],
        CoachSide::Above => [
            CoachSide::Above,
            CoachSide::Below,
            CoachSide::Left,
            CoachSide::Right,
        ],
        CoachSide::Below => [
            CoachSide::Below,
            CoachSide::Above,
            CoachSide::Left,
            CoachSide::Right,
        ],
    };

    let fits = |side: CoachSide| match side {
        CoachSide::Left => tx - CARD_GAP - card_w >= CARD_MARGIN,
        CoachSide::Right => tx + tw + CARD_GAP + card_w <= vw - CARD_MARGIN,
        CoachSide::Above => ty - CARD_GAP - card_h >= CARD_MARGIN,
        CoachSide::Below => ty + th + CARD_GAP + card_h <= vh - CARD_MARGIN,
    };

    let chosen = order.into_iter().find(|&s| fits(s)).unwrap_or(preferred);

    let (raw_x, raw_y) = match chosen {
        CoachSide::Left => (tx - CARD_GAP - card_w, tcy - card_h * 0.5),
        CoachSide::Right => (tx + tw + CARD_GAP, tcy - card_h * 0.5),
        CoachSide::Above => (tcx - card_w * 0.5, ty - CARD_GAP - card_h),
        CoachSide::Below => (tcx - card_w * 0.5, ty + th + CARD_GAP),
    };

    let x = raw_x.clamp(CARD_MARGIN, (vw - CARD_MARGIN - card_w).max(CARD_MARGIN));
    let y = raw_y.clamp(CARD_MARGIN, (vh - CARD_MARGIN - card_h).max(CARD_MARGIN));

    let arrow = match chosen {
        CoachSide::Left => {
            let ay = (tcy - y).clamp(18.0, (card_h - 18.0).max(18.0));
            Some((CoachSide::Right, ay))
        }
        CoachSide::Right => {
            let ay = (tcy - y).clamp(18.0, (card_h - 18.0).max(18.0));
            Some((CoachSide::Left, ay))
        }
        CoachSide::Above => {
            let ax = (tcx - x).clamp(20.0, (card_w - 20.0).max(20.0));
            Some((CoachSide::Below, ax))
        }
        CoachSide::Below => {
            let ax = (tcx - x).clamp(20.0, (card_w - 20.0).max(20.0));
            Some((CoachSide::Above, ax))
        }
    };

    CardPlacement { x, y, arrow }
}

#[derive(Clone)]
struct CoachSnapshot {
    step: TourStep,
    target: Option<CoachTarget>,
    target_bounds: Option<Bounds<Pixels>>,
}

impl LocusApp {
    pub fn is_tutorial(&self, project_id: &str) -> bool {
        self.tutorial
            .as_ref()
            .is_some_and(|t| t.record.project_id == project_id)
    }

    pub fn tutorial_is_open(&self) -> bool {
        self.workspace
            .as_ref()
            .is_some_and(|ws| self.is_tutorial(&ws.project.id))
    }

    pub fn tutorial_step(&self) -> Option<TourStep> {
        let tut = self.tutorial.as_ref().filter(|_| self.tutorial_is_open())?;
        (!tut.record.notes_hidden).then_some(tut.step)
    }

    pub fn tutorial_coach_active(&self) -> bool {
        self.tutorial_step().is_some()
            && matches!(self.modal, ActiveModal::None)
            && self.onboarding.is_none()
    }

    /// The live control the tutorial is currently pointing at, if any.
    pub fn active_coach_target(&self) -> Option<CoachTarget> {
        if !self.tutorial_coach_active() {
            return None;
        }
        self.tutorial_step()?.target()
    }

    pub fn advance_tutorial_step(&mut self, cx: &mut Context<Self>) {
        let Some(tut) = &mut self.tutorial else {
            return;
        };
        tut.step = tut.step.next();
        if tut.step == TourStep::Evidence {
            self.right_sidebar_hidden = false;
            self.show_tab(RightTab::Chat, cx);
        }
        cx.notify();
    }

    pub fn retreat_tutorial_step(&mut self, cx: &mut Context<Self>) {
        let Some(tut) = &mut self.tutorial else {
            return;
        };
        if let Some(prev) = tut.step.prev() {
            tut.step = prev;
            if prev == TourStep::Evidence {
                self.right_sidebar_hidden = false;
                self.show_tab(RightTab::Chat, cx);
            }
            cx.notify();
        }
    }

    /// Clicking a citation during the Projects or Evidence step naturally moves the tour to Decide.
    pub fn tutorial_saw_quote(&mut self, _page: u32) {
        if let Some(t) = &mut self.tutorial
            && matches!(t.step, TourStep::Projects | TourStep::Evidence)
        {
            t.step = TourStep::Decide;
        }
    }

    pub fn tutorial_saw_flag(&mut self, _flag_id: &str) {}

    /// Recording a decision during the Decide step naturally finishes the 30-second tour.
    pub fn tutorial_saw_decision(&mut self) {
        if let Some(t) = &mut self.tutorial
            && t.step == TourStep::Decide
        {
            t.step = TourStep::Done;
        }
    }

    pub fn hide_tutorial_notes(&mut self, cx: &mut Context<Self>) {
        let Some(t) = &mut self.tutorial else { return };
        t.record.notes_hidden = true;
        let result = t.record.save(&self.store);
        self.saved(result, cx);
        cx.notify();
    }

    /// Open Mendez and spotlight Row 2 so the reviewer can try comparing two screeners.
    pub fn open_tutorial_compare(&mut self, cx: &mut Context<Self>) {
        let Some(mendez_id) = self.tutorial.as_ref().map(|t| t.record.paper_ids[2].clone()) else {
            return;
        };
        let Some(idx) = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.papers.iter().position(|e| e.paper.id == mendez_id))
        else {
            return;
        };
        if let Some(tut) = &mut self.tutorial {
            tut.step = TourStep::Compare;
        }
        self.select_paper(idx, cx);
        self.right_sidebar_hidden = false;
        self.dual_lens = locus_core::DualViewLens::Both;
        self.show_tab(RightTab::Chat, cx);
        cx.notify();
    }

    /// Automatically remove the tutorial project when the reviewer leaves it for another project
    /// (or creates a new project), unless they added their own PDFs to it.
    pub fn cleanup_tutorial_on_leave(&mut self, cx: &mut Context<Self>) {
        let Some(tutorial) = self.tutorial.take() else {
            return;
        };
        self.tutorial_targets.clear();
        let record = tutorial.record;
        let own_only = self
            .store
            .list_papers(&record.project_id)
            .ok()
            .is_some_and(|papers| papers.iter().all(|p| record.paper_ids.contains(&p.id)));
        let _ = self.store.set_pref(locus_core::tutorial::TUTORIAL_PREF, "");
        if own_only {
            for id in &record.paper_ids {
                self.screening.forget(id);
                self.drop_reply(id);
            }
            if self.store.delete_project(&record.project_id).is_ok() {
                self.projects.retain(|p| p.id != record.project_id);
                self.last_papers.remove(&record.project_id);
                self.peeks.retain(|p| p.project_id != record.project_id);
                if let Some(dir) = &self.tutorial_dir {
                    let _ = std::fs::remove_dir_all(dir);
                }
                self.notice("Removed tutorial project", cx);
            }
        }
    }

    /// Start a new tutorial and open it. An earlier one is replaced, or kept as an ordinary
    /// project if the reviewer has added papers to it.
    pub fn open_tutorial_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_modal(window, cx);
        if std::mem::replace(&mut self.tutorial_opening, true) {
            return;
        }
        let store = self.store.clone();
        let lock = self.folder_lock.clone();
        let dir = self
            .tutorial_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("locus-tutorial"));
        let old = self.tutorial.as_ref().map(|t| t.record.clone());
        cx.spawn_in(window, async move |this, cx| {
            let made = cx
                .background_executor()
                .spawn(async move { replace_tutorial(&store, &lock, dir, old) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.tutorial_opening = false;
                let Some(made) = this.saved(made, cx) else {
                    return;
                };
                for id in made.replaced.iter().flatten() {
                    this.screening.forget(id);
                    this.drop_reply(id);
                }
                this.projects = made.projects;
                this.tutorial = Some(Tutorial::new(made.record));
                this.tutorial_targets.clear();
                this.clear_search(window, cx);
                this.show_workspace(Some(made.workspace), cx);
                this.set_zoom(100, cx);
                this.flags_visible = true;
                // Set here and not through their toggles, which save the choice.
                this.right_sidebar_hidden = false;
                this.show_tab(RightTab::Chat, cx);
                this.focus_handle.focus(window, cx);
            });
        })
        .detach();
    }

    /// Full-window non-blocking spotlight ring + anchored floating coach-mark popover.
    pub fn render_tutorial_coach(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let confirming = self
            .current()
            .is_some_and(|e| self.is_flashing(&e.paper.id));
        let current = self
            .tutorial_step()
            .filter(|_| self.tutorial_coach_active() && !confirming && self.swipe.is_none())
            .map(|step| {
                let target = step.target();
                let target_bounds = target.and_then(|kind| {
                    let b = self.tutorial_targets.get(kind)?;
                    let vp = window.viewport_size();
                    let visible = f32::from(b.size.width) > 1.0
                        && f32::from(b.size.height) > 1.0
                        && f32::from(b.origin.y) >= 0.0
                        && f32::from(b.origin.y) <= f32::from(vp.height)
                        && f32::from(b.origin.x) >= 0.0
                        && f32::from(b.origin.x) <= f32::from(vp.width);
                    visible.then_some(b)
                });
                CoachSnapshot {
                    step,
                    target,
                    target_bounds,
                }
            });

        let p = presence("tutorial-coach", current, window, cx)?;
        let snap = &p.value;
        let still = self.settings.disable_animations || cx.reduce_motion();

        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let card_h = if snap.step == TourStep::Done {
            CARD_DONE_H
        } else {
            CARD_EST_H
        };

        let placement = match (snap.target, snap.target_bounds) {
            (Some(target), Some(bounds)) => {
                place_coach_card(bounds, target.preferred_side(), CARD_W, card_h, viewport)
            }
            _ => {
                let stage_left = if self.sidebar_hidden {
                    0.0
                } else {
                    self.drawn_sidebar_w
                };
                let stage_right = vw
                    - if self.right_sidebar_hidden {
                        0.0
                    } else {
                        self.tray_w
                    };
                let cx_stage = ((stage_left + stage_right) * 0.5 - CARD_W * 0.5)
                    .clamp(CARD_MARGIN, (vw - CARD_MARGIN - CARD_W).max(CARD_MARGIN));
                let y = (vh * 0.24).clamp(64.0, (vh - card_h - 90.0).max(64.0));
                CardPlacement {
                    x: cx_stage,
                    y,
                    arrow: None,
                }
            }
        };

        let ring_layer = snap
            .target
            .zip(snap.target_bounds)
            .map(|(target, bounds)| {
                let radius = target.radius();
                let accent = t.accent;
                let alpha = p.shown;
                inert(
                    div().absolute().inset_0().child(
                        canvas(
                            |_, _, _| (),
                            move |_, (), window, _| {
                                paint_spotlight_ring(bounds, radius, accent, alpha, window);
                            },
                        )
                        .absolute()
                        .inset_0(),
                    ),
                )
            });

        let card = build_coach_card(snap, still, t, cx);
        let arrow = placement.arrow;
        let popover_bg = t.popover_bg;
        let ring_color = t.island_ring;
        let card_with_arrow = div()
            .relative()
            .w(px(CARD_W))
            .child(card)
            .when_some(arrow, |el, (edge, offset)| {
                el.child(inert(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            paint_coach_arrow(bounds, edge, offset, popover_bg, ring_color, window);
                        },
                    )
                    .absolute()
                    .inset_0(),
                ))
            });

        let positioned = if still {
            div()
                .absolute()
                .left(px(placement.x))
                .top(px(placement.y))
                .child(p.fade(card_with_arrow))
                .into_any_element()
        } else {
            let spring = SpringConfig::new(420.0, 38.0, 1.0);
            let card_y = div()
                .relative()
                .child(p.fade(card_with_arrow))
                .with_spring(
                    "tutorial-coach-y",
                    SpringAnimation::new(spring).to(placement.y),
                    |el, y| el.top(px(y)),
                );
            div()
                .absolute()
                .top_0()
                .child(card_y)
                .with_spring(
                    "tutorial-coach-x",
                    SpringAnimation::new(spring).to(placement.x),
                    |el, x| el.left(px(x)),
                )
                .into_any_element()
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .children(ring_layer)
                .child(positioned)
                .into_any_element(),
        )
    }

    /// Suggested offline question on Okafor so reviewers exploring the sandbox can try chat in one click.
    pub fn render_starter_question(
        &self,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tutorial = self.tutorial.as_ref().filter(|_| self.tutorial_is_open())?;
        let entry = self.current()?;
        let is_okafor = tutorial.record.lesson(&entry.paper.id) == Some(Lesson::Catch);
        let wanted = is_okafor
            && entry.chat.is_empty()
            && self.chat_context.is_none()
            && self.current_reply().is_none()
            && self.chat_input.read(cx).value().is_empty();
        wanted.then(|| {
            div()
                .flex()
                .child(
                    button(
                        "tutorial-question",
                        STARTER_QUESTION,
                        ButtonKind::Secondary,
                        t,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.chat_input.update(cx, |input, cx| {
                            input.set_value(STARTER_QUESTION, window, cx)
                        });
                        this.submit_chat(window, cx);
                    })),
                )
                .into_any_element()
        })
    }
}

fn paint_spotlight_ring(
    bounds: Bounds<Pixels>,
    radius: f32,
    accent: Hsla,
    alpha: f32,
    window: &mut Window,
) {
    if alpha <= 0.01 {
        return;
    }
    let ring_expand = 2.0;
    let ring_bounds = Bounds::new(
        point(
            bounds.origin.x - px(ring_expand),
            bounds.origin.y - px(ring_expand),
        ),
        size(
            bounds.size.width + px(ring_expand * 2.0),
            bounds.size.height + px(ring_expand * 2.0),
        ),
    );
    window.paint_quad(quad(
        ring_bounds,
        px(radius + ring_expand),
        Hsla::transparent_black(),
        Edges::all(px(2.0)),
        accent.opacity(0.92 * alpha),
        gpui::BorderStyle::Solid,
    ));
}

fn paint_coach_arrow(
    card: Bounds<Pixels>,
    edge: CoachSide,
    offset: f32,
    fill_color: Hsla,
    stroke_color: Hsla,
    window: &mut Window,
) {
    let left = card.origin.x;
    let top = card.origin.y;
    let right = card.origin.x + card.size.width;
    let bottom = card.origin.y + card.size.height;

    let (p0, tip, p1): (Point<Pixels>, Point<Pixels>, Point<Pixels>) = match edge {
        CoachSide::Right => {
            let cy = top + px(offset);
            (
                point(right - px(1.0), cy - px(ARROW_HALF_BASE)),
                point(right + px(ARROW_DEPTH), cy),
                point(right - px(1.0), cy + px(ARROW_HALF_BASE)),
            )
        }
        CoachSide::Left => {
            let cy = top + px(offset);
            (
                point(left + px(1.0), cy - px(ARROW_HALF_BASE)),
                point(left - px(ARROW_DEPTH), cy),
                point(left + px(1.0), cy + px(ARROW_HALF_BASE)),
            )
        }
        CoachSide::Below => {
            let cx = left + px(offset);
            (
                point(cx - px(ARROW_HALF_BASE), bottom - px(1.0)),
                point(cx, bottom + px(ARROW_DEPTH)),
                point(cx + px(ARROW_HALF_BASE), bottom - px(1.0)),
            )
        }
        CoachSide::Above => {
            let cx = left + px(offset);
            (
                point(cx - px(ARROW_HALF_BASE), top + px(1.0)),
                point(cx, top - px(ARROW_DEPTH)),
                point(cx + px(ARROW_HALF_BASE), top + px(1.0)),
            )
        }
    };

    let mut fill_builder = PathBuilder::fill();
    fill_builder.move_to(p0);
    fill_builder.line_to(tip);
    fill_builder.line_to(p1);
    fill_builder.close();
    if let Ok(path) = fill_builder.build() {
        window.paint_path(path, fill_color);
    }

    let mut edge_builder = PathBuilder::stroke(px(1.25));
    edge_builder.move_to(p0);
    edge_builder.line_to(tip);
    edge_builder.line_to(p1);
    if let Ok(path) = edge_builder.build() {
        window.paint_path(path, stroke_color);
    }
}

fn build_coach_card(
    snap: &CoachSnapshot,
    still: bool,
    t: Palette,
    cx: &mut Context<LocusApp>,
) -> Stateful<gpui::Div> {
    let (title, body) = snap.step.copy();
    let done = snap.step == TourStep::Done;
    let compare = snap.step == TourStep::Compare;
    let idx = snap.step.index();
    let step_label = if done {
        "Ready".to_string()
    } else {
        format!("{} of 3", idx + 1)
    };

    let dots = (0..3).map(|i| {
        let color = if done {
            t.green
        } else if i <= idx {
            t.accent
        } else {
            t.switch_off_bg
        };
        div().w(px(18.)).h(px(4.)).rounded_full().bg(color)
    });

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(if compare {
            line(title, t)
                .text_size(crate::ui::ui_px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex().items_center().gap(px(4.)).children(dots))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if done { t.green } else { t.text_muted })
                        .child(step_label),
                )
                .into_any_element()
        })
        .child(
            icon_button("tutorial-hide", IconName::Close, "Hide tutorial", t)
                .size(px(22.))
                .on_click(cx.listener(|this, _, _, cx| this.hide_tutorial_notes(cx))),
        );

    let copy = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .when(!compare, |el| {
            el.child(
                line(title, t)
                    .text_size(crate::ui::ui_px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text),
            )
        })
        .child(
            line(body, t)
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.text_secondary),
        );

    let copy = if still {
        copy.into_any_element()
    } else {
        copy.with_animation(
            SharedString::from(format!("coach-{title}")),
            Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
            |el, at| el.relative().top(px(3.0 * (1.0 - at))).opacity(at),
        )
        .into_any_element()
    };

    let footer = if compare {
        None
    } else if done {
        Some(
            div()
                .pt(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("tutorial-create", "Create project", ButtonKind::Primary, t).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.open_modal(ModalKind::NewProject, window, cx);
                        }),
                    ),
                )
                .child(
                    button(
                        "tutorial-compare",
                        "Compare two screeners",
                        ButtonKind::Quiet,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_tutorial_compare(cx);
                    })),
                ),
        )
    } else {
        let has_back = snap.step.prev().is_some();
        Some(
            div()
                .pt(px(4.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(if has_back {
                    button("tutorial-back", "Back", ButtonKind::Quiet, t)
                        .h(px(26.))
                        .px(px(8.))
                        .on_click(cx.listener(|this, _, _, cx| this.retreat_tutorial_step(cx)))
                        .into_any_element()
                } else {
                    button("tutorial-skip", "Skip", ButtonKind::Quiet, t)
                        .h(px(26.))
                        .px(px(8.))
                        .on_click(cx.listener(|this, _, _, cx| this.hide_tutorial_notes(cx)))
                        .into_any_element()
                })
                .child(
                    button(
                        "tutorial-next",
                        if snap.step == TourStep::Decide {
                            "Finish"
                        } else {
                            "Next"
                        },
                        ButtonKind::Primary,
                        t,
                    )
                    .h(px(26.))
                    .px(px(10.))
                    .on_click(cx.listener(|this, _, _, cx| this.advance_tutorial_step(cx))),
                ),
        )
    };

    div()
        .id("tutorial-coach-card")
        .occlude()
        .w_full()
        .px(px(14.))
        .py(px(12.))
        .rounded(px(12.))
        .bg(t.popover_bg)
        .border(px(1.))
        .border_color(t.island_ring)
        .shadow(vec![t.popover_shadow()])
        .flex()
        .flex_col()
        .gap(px(8.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(copy)
        .children(footer)
}

/// Copy with its keys drawn as keycaps.
fn line(copy: &'static str, t: Palette) -> gpui::Div {
    let key = |label: &str| {
        div()
            .h(px(17.))
            .min_w(px(17.))
            .px(px(4.))
            .rounded(px(4.))
            .bg(t.selected_fill)
            .flex()
            .items_center()
            .justify_center()
            .text_size(crate::ui::ui_px(11.))
            .line_height(crate::ui::ui_px(14.))
            .child(label.to_string())
    };
    let mut row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(3.4))
        .gap_y(px(2.))
        .line_height(crate::ui::ui_px(18.));
    for word in copy.split_inclusive([' ', ']', '}']) {
        let word = word.trim_end();
        let keys: Vec<&str> = match word.strip_prefix('[').and_then(|w| w.strip_suffix(']')) {
            Some(k) => vec![k],
            None => match word {
                "{Chat}" => keycaps(Command::TabChat),
                "{Flags}" => keycaps(Command::TabFlags),
                "{Undo}" => keycaps(Command::Undo),
                "" => continue,
                _ => {
                    row = row.child(word);
                    continue;
                }
            },
        };
        row = row.child(div().flex().gap(px(2.)).children(keys.into_iter().map(key)));
    }
    row
}

fn keycaps(command: Command) -> Vec<&'static str> {
    COMMANDS
        .iter()
        .find(|c| c.command == command)
        .map_or_else(Vec::new, |c| c.keycaps().to_vec())
}

struct Made {
    record: TutorialRecord,
    projects: Vec<locus_core::Project>,
    workspace: Workspace,
    /// Papers of the tutorial that was replaced.
    replaced: Option<[String; 3]>,
}

fn replace_tutorial(
    store: &locus_core::LocusStore,
    lock: &std::sync::Mutex<()>,
    dir: PathBuf,
    old: Option<TutorialRecord>,
) -> locus_core::Result<Made> {
    let _guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
    let record = seed_tutorial(store, &dir)?;
    let mut replaced = None;
    let mut projects = store.list_projects()?;
    apply_project_order(store, &mut projects);
    if let Some(old) = old {
        let own = store
            .list_papers(&old.project_id)?
            .iter()
            .all(|p| old.paper_ids.contains(&p.id));
        let at = projects.iter().position(|p| p.id == old.project_id);
        if own {
            store.delete_project(&old.project_id)?;
            projects.retain(|p| p.id != old.project_id);
            replaced = Some(old.paper_ids);
        } else if let Some(at) = at.filter(|&at| projects[at].name == "Tutorial") {
            let kept = &mut projects[at];
            kept.name = "Earlier tutorial".into();
            store.update_project(&kept.id, &kept.name, &kept.protocol_text)?;
        }
        if let (Some(at), Some(new)) = (at, projects.iter().position(|p| p.id == record.project_id))
        {
            let project = projects.remove(new);
            projects.insert(at.min(projects.len()), project);
            let ids: Vec<&str> = projects.iter().map(|p| p.id.as_str()).collect();
            store.set_pref(
                crate::session::PROJECT_ORDER,
                &serde_json::json!(ids).to_string(),
            )?;
        }
    }
    let project = projects
        .iter()
        .find(|p| p.id == record.project_id)
        .cloned()
        .expect("just saved");
    let workspace = Workspace::load(store, project, Some(&record.paper_ids[0]))?;
    Ok(Made {
        record,
        projects,
        workspace,
        replaced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tour_steps_advance_retreat_and_map_to_spaces() {
        assert_eq!(TourStep::Projects.target(), Some(CoachTarget::ProjectSwitcher));
        assert_eq!(TourStep::Projects.next(), TourStep::Evidence);
        assert_eq!(TourStep::Evidence.target(), Some(CoachTarget::CitationP2));
        assert_eq!(TourStep::Evidence.next(), TourStep::Decide);
        assert_eq!(TourStep::Decide.target(), Some(CoachTarget::DecisionIsland));
        assert_eq!(TourStep::Decide.next(), TourStep::Done);
        assert_eq!(TourStep::Done.target(), None);
        assert_eq!(TourStep::Done.prev(), Some(TourStep::Decide));
        assert_eq!(TourStep::Projects.prev(), None);
    }

    #[test]
    fn coach_card_placement_stays_within_narrow_and_wide_viewports() {
        for (vw, vh) in [(960.0, 640.0), (1280.0, 820.0), (1440.0, 900.0)] {
            let vp = size(px(vw), px(vh));
            let targets = [
                (
                    Bounds::new(point(px(12.0), px(42.0)), size(px(210.0), px(32.0))),
                    CoachSide::Right,
                ),
                (
                    Bounds::new(point(px(vw - 140.0), px(84.0)), size(px(54.0), px(19.0))),
                    CoachSide::Below,
                ),
                (
                    Bounds::new(
                        point(px(vw * 0.5 - 120.0), px(vh - 64.0)),
                        size(px(240.0), px(44.0)),
                    ),
                    CoachSide::Above,
                ),
            ];
            for (bounds, side) in targets {
                let placed = place_coach_card(bounds, side, CARD_W, CARD_EST_H, vp);
                assert!(placed.x >= CARD_MARGIN - 0.1);
                assert!(placed.x + CARD_W <= vw - CARD_MARGIN + 0.1);
                assert!(placed.y >= CARD_MARGIN - 0.1);
                assert!(placed.y + CARD_EST_H <= vh - CARD_MARGIN + 0.1);
                assert!(placed.arrow.is_some());
            }
        }
    }
}
