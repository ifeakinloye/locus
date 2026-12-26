//! Shared dual-screening interface primitives: `SlotState`/`Reading`, the Row 2 lens bar,
//! `GlidePill`, `LensPager`, and the fixed-position composer screener pair.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, SharedString, SpringConfig, StatefulInteractiveElement, Styled,
    Window, div, px,
};
use gpui_kit_assets::IconName;
use locus_ai::ProviderBilling;
use locus_ai::openrouter::DEFAULT_OPENROUTER_MODEL;
use locus_core::{
    CriterionAssessment, Decision, DualViewLens, ScreenerSlot,
};

use crate::ai_bridge::{
    FailedScreen, ScreenerIdentity, dual_conflict, dual_ready, effective_stop_index,
    pair_identities, primary_target, provider_name, saved_identity, secondary_target,
    slot_identity, supported_efforts_for,
};
use crate::app::{LensMove, LocusApp, MenuHost};
use crate::cli::RightTab;
use crate::island::{text_width, thinking_glyph};
use crate::lens_swipe::lens_swipe_capture;
use crate::right_tray::{Glide, Rail, effort_display_label};
use crate::theme::Palette;
use crate::tutorial::{CoachTarget, probe_target};
use crate::ui::{billing_star_icon, dot, icon, inert, provider_mark, tooltip};
use crate::workspace::PaperEntry;

/// Row 2 geometry: 4px top padding, 26px segment, 6px bottom padding.
pub(crate) const ROW_H: f32 = 36.0;
const SEG_H: f32 = 26.0;
const ROW_PAD_X: f32 = 10.0;
pub(crate) const BOTH_W: f32 = 40.0;
const SEG_GAP: f32 = 2.0;

const PILL_SPRING: SpringConfig = SpringConfig::new(500.0, 36.0, 1.0);
const ROW_REVEAL_SPRING: SpringConfig = SpringConfig::new(520.0, 44.0, 1.0);

/// Computed Row 2 dimensions aligned with the tab bar (`10px` side padding).
pub(crate) fn row_geometry(tray_w: f32) -> (f32, f32) {
    let inner = (tray_w - ROW_PAD_X * 2.0).max(0.0);
    let model_w = ((inner - BOTH_W - SEG_GAP * 2.0) / 2.0).max(0.0);
    (inner, model_w)
}

/// Linear `(x, w)` along Row 2 for a continuous lens position in `[0.0, 2.0]`.
fn row_pill_rect(pos: f32, model_w: f32) -> (f32, f32) {
    let p = pos.clamp(0.0, 2.0);
    let x1 = BOTH_W + SEG_GAP;
    let x2 = x1 + model_w + SEG_GAP;
    if p <= 1.0 {
        (x1 * p, BOTH_W + (model_w - BOTH_W) * p)
    } else {
        let t = p - 1.0;
        (x1 + (x2 - x1) * t, model_w)
    }
}

/// A screener's saved reading of a paper, unified across `ScreeningRun` and legacy paper columns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reading<'a> {
    pub slot: ScreenerSlot,
    pub decision: Decision,
    pub reason: &'a str,
    pub primary_criterion_id: Option<&'a str>,
    pub assessments: &'a [CriterionAssessment],
}

/// The single state model driving Row 2, Chat summaries, and Criteria checklists.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SlotState<'a> {
    Running,
    Done(Reading<'a>),
    Failed(&'a str),
    NotRun,
}

/// Saved reading for `slot`, falling back to legacy paper/assessment columns for Primary.
pub(crate) fn saved_reading<'a>(entry: &'a PaperEntry, slot: ScreenerSlot) -> Option<Reading<'a>> {
    match slot {
        ScreenerSlot::Primary => match &entry.primary_run {
            Some(run) => Some(Reading {
                slot,
                decision: run.suggested_decision,
                reason: &run.reason,
                primary_criterion_id: run.primary_criterion_id.as_deref(),
                assessments: &run.assessments,
            }),
            None => entry
                .paper
                .ai_suggestion
                .map(|decision| Reading {
                    slot,
                    decision,
                    reason: entry.paper.ai_reason.as_deref().unwrap_or(""),
                    primary_criterion_id: entry.paper.ai_primary_criterion_id.as_deref(),
                    assessments: &entry.assessments,
                })
                .or_else(|| {
                    (!entry.assessments.is_empty()).then_some(Reading {
                        slot,
                        decision: Decision::Unsure,
                        reason: entry.paper.ai_reason.as_deref().unwrap_or(""),
                        primary_criterion_id: entry.paper.ai_primary_criterion_id.as_deref(),
                        assessments: &entry.assessments,
                    })
                }),
        },
        ScreenerSlot::Secondary => entry.secondary_run.as_ref().map(|run| Reading {
            slot,
            decision: run.suggested_decision,
            reason: &run.reason,
            primary_criterion_id: run.primary_criterion_id.as_deref(),
            assessments: &run.assessments,
        }),
    }
}

/// Priority order: `Running`, `Failed`, `Done`, `NotRun`.
pub(crate) fn slot_state<'a>(
    entry: &'a PaperEntry,
    slot: ScreenerSlot,
    running: &[ScreenerSlot],
    failed: &'a [FailedScreen],
) -> SlotState<'a> {
    if running.contains(&slot) {
        return SlotState::Running;
    }
    if let Some(f) = failed
        .iter()
        .find(|f| f.paper_id == entry.paper.id && f.slot == slot)
    {
        return SlotState::Failed(&f.message);
    }
    match saved_reading(entry, slot) {
        Some(r) => SlotState::Done(r),
        None => SlotState::NotRun,
    }
}

/// Pure truth-table helper for whether Row 2 should show.
pub(crate) fn lens_row_visible_for(
    tab: RightTab,
    has_criteria: bool,
    has_both_runs: bool,
    dual_ready: bool,
    any_slot_active: bool,
) -> bool {
    if !matches!(tab, RightTab::Chat | RightTab::Criteria) || !has_criteria {
        return false;
    }
    has_both_runs || (dual_ready && any_slot_active)
}

/// Computed widths for the fixed-position composer pair. Result does not depend on which chip is
/// active, so switching who answers never shifts either name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PairLayout {
    pub chip_w: [f32; 2],
    pub show_effort: bool,
}

pub(crate) fn pair_layout(avail: f32, names: [f32; 2], effort_w: f32) -> PairLayout {
    let mut chip_w = [names[0] + 31.0, names[1] + 31.0];
    let tail_with_effort = effort_w + 27.0;
    let tail_no_effort = 23.0;
    let fixed_gaps = 2.0 + 4.0;

    if chip_w[0] + chip_w[1] + fixed_gaps + tail_with_effort <= avail {
        return PairLayout {
            chip_w,
            show_effort: true,
        };
    }

    let used_no_effort = chip_w[0] + chip_w[1] + fixed_gaps + tail_no_effort;
    if used_no_effort <= avail {
        return PairLayout {
            chip_w,
            show_effort: false,
        };
    }

    let mut excess = used_no_effort - avail;
    // Shrink the wider chip until both are equal, then both together.
    if chip_w[0] > chip_w[1] {
        let take = (chip_w[0] - chip_w[1]).min(excess);
        chip_w[0] -= take;
        excess -= take;
    } else if chip_w[1] > chip_w[0] {
        let take = (chip_w[1] - chip_w[0]).min(excess);
        chip_w[1] -= take;
        excess -= take;
    }
    if excess > 0.0 {
        let half = excess * 0.5;
        chip_w[0] = (chip_w[0] - half).max(24.0);
        chip_w[1] = (chip_w[1] - half).max(24.0);
    }
    PairLayout {
        chip_w,
        show_effort: false,
    }
}

/// A soft fill gliding behind the active segment or chip. `follow` pins it directly to finger
/// position with zero velocity so releasing never replays the drag.
#[derive(IntoElement)]
pub(crate) struct GlidePill {
    pub key: SharedString,
    pub x: f32,
    pub w: f32,
    pub radius: f32,
    pub follow: bool,
    pub fill: Hsla,
}

struct GlidePillState {
    x: Glide,
    w: Glide,
}

impl RenderOnce for GlidePill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = cx.background_executor().now();
        let still = self.follow || cx.reduce_motion();
        let state = window.use_keyed_state(self.key, cx, |_, _| GlidePillState {
            x: Glide::new(self.x, now),
            w: Glide::new(self.w, now),
        });
        let (x, w, arrived) = state.update(cx, |s, _| {
            if still {
                s.x = Glide::new(self.x, now);
                s.w = Glide::new(self.w, now);
                (self.x, self.w, true)
            } else {
                let ax = s.x.step_with(PILL_SPRING, self.x, 0.25, now);
                let aw = s.w.step_with(PILL_SPRING, self.w, 0.25, now);
                (s.x.at, s.w.at, ax && aw)
            }
        });
        if !arrived {
            window.request_animation_frame();
        }
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(x))
            .w(px(w.max(0.0)))
            .rounded(px(self.radius))
            .bg(self.fill)
    }
}

/// Height+opacity spring wrapper for Row 2 appearing or leaving on the open paper.
/// Keyed by paper ID so changing paper snaps immediately.
#[derive(IntoElement)]
struct LensRowReveal {
    key: SharedString,
    visible: bool,
    content: Option<AnyElement>,
}

struct LensRowRevealState {
    open: Glide,
}

impl RenderOnce for LensRowReveal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = cx.background_executor().now();
        let target = if self.visible { 1.0 } else { 0.0 };
        let still = cx.reduce_motion();
        let state = window.use_keyed_state(self.key, cx, |_, _| LensRowRevealState {
            open: Glide::new(target, now),
        });
        let (at, arrived) = state.update(cx, |s, _| {
            if still {
                s.open = Glide::new(target, now);
                (target, true)
            } else {
                let done = s.open.step_with(ROW_REVEAL_SPRING, target, 0.002, now);
                (s.open.at.clamp(0.0, 1.0), done)
            }
        });
        if !arrived {
            window.request_animation_frame();
        }
        let Some(content) = self.content else {
            return div().h(px(0.)).overflow_hidden().into_any_element();
        };
        if at >= 0.999 {
            return div().flex_shrink_0().child(content).into_any_element();
        }
        div()
            .flex_shrink_0()
            .h(px(ROW_H * at))
            .opacity(at)
            .overflow_hidden()
            .child(content)
            .into_any_element()
    }
}

/// Cross-sliding lens pager for Chat summaries and Criteria checklists.
#[derive(IntoElement)]
pub(crate) struct LensPager {
    pub key: SharedString,
    pub offset: f32,
    pub width: f32,
    /// Chat lerps height between `here` and `beside`; Criteria fills remaining space.
    pub chat_height: bool,
    pub here: (usize, AnyElement),
    pub beside: Option<(usize, i8, AnyElement)>,
}

#[derive(Default)]
struct LensPagerHeights([Rc<Cell<Option<f32>>>; 3]);

/// `page`, keeping its height in `cell` for the frame after.
fn measured(cell: Rc<Cell<Option<f32>>>, page: AnyElement) -> AnyElement {
    div()
        .flex_shrink_0()
        .on_children_prepainted(move |bounds, _, _| {
            if let Some(first) = bounds.first() {
                cell.set(Some(f32::from(first.size.height)));
            }
        })
        .child(page)
        .into_any_element()
}

impl RenderOnce for LensPager {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (here_idx, here_el) = self.here;
        let in_motion = self.offset != 0.0 && self.beside.is_some();
        let cells = self.chat_height.then(|| {
            let state = window.use_keyed_state(self.key, cx, |_, _| LensPagerHeights::default());
            state.read_with(cx, |s, _| s.0.clone())
        });
        if !in_motion {
            return if let Some(cells) = cells {
                div()
                    .id(("lens-page", here_idx))
                    .flex_shrink_0()
                    .child(measured(cells[here_idx].clone(), here_el))
                    .into_any_element()
            } else {
                div()
                    .id(("lens-page", here_idx))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(here_el)
                    .into_any_element()
            };
        }

        let Some((beside_idx, dir, beside_el)) = self.beside else {
            unreachable!()
        };
        let width = self.width.max(1.0);
        let progress = (self.offset.abs() / width).clamp(0.0, 1.0);

        let heights = cells.map(|cells| {
            let (h_cell, b_cell) = (cells[here_idx].clone(), cells[beside_idx].clone());
            let here_h = h_cell.get();
            let beside_h = b_cell.get();
            let display_h = match (here_h, beside_h) {
                (Some(hh), Some(bh)) => Some(hh + (bh - hh) * progress),
                (Some(hh), None) => {
                    window.request_animation_frame();
                    Some(hh)
                }
                _ => {
                    window.request_animation_frame();
                    None
                }
            };
            (h_cell, b_cell, display_h)
        });

        let here_measure = if let Some((ref h_cell, _, _)) = heights {
            let h_cell = h_cell.clone();
            div()
                .flex_shrink_0()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(first) = bounds.first() {
                        h_cell.set(Some(f32::from(first.size.height)));
                    }
                })
                .child(here_el)
                .into_any_element()
        } else {
            here_el
        };
        let here_wrap = div()
            .id(("lens-page", here_idx))
            .absolute()
            .top_0()
            .left(px(self.offset))
            .w(px(width))
            .when(!self.chat_height, |el| el.bottom_0().flex().flex_col())
            .child(here_measure);

        let beside_left = self.offset + f32::from(dir) * width;
        let beside_measure = if let Some((_, ref b_cell, _)) = heights {
            let b_cell = b_cell.clone();
            div()
                .flex_shrink_0()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(first) = bounds.first() {
                        b_cell.set(Some(f32::from(first.size.height)));
                    }
                })
                .child(beside_el)
                .into_any_element()
        } else {
            beside_el
        };
        let beside_inner = div()
            .id(("lens-page", beside_idx))
            .w(px(width))
            .when(!self.chat_height, |el| el.h_full().flex().flex_col())
            .child(beside_measure);
        let beside_wrap = div()
            .absolute()
            .top_0()
            .left(px(beside_left))
            .w(px(width))
            .when(!self.chat_height, |el| el.bottom_0())
            .child(inert(beside_inner));

        let mut container = div()
            .relative()
            .w(px(width))
            .overflow_hidden()
            .child(here_wrap)
            .child(beside_wrap);
        if let Some((_, _, display_h)) = heights {
            if let Some(h) = display_h {
                container = container.h(px(h.max(0.0)));
            }
            container = container.flex_shrink_0();
        } else {
            container = container.flex_1().min_h_0();
        }
        container.into_any_element()
    }
}

impl LocusApp {
    pub(crate) fn lens_row_visible(&self, rail: Rail) -> bool {
        let Some(entry) = rail.entry else {
            return false;
        };
        let has_criteria = !rail.shown_criteria().is_empty();
        let has_both_runs = entry.primary_run.is_some() && entry.secondary_run.is_some();
        let ready = dual_ready(&self.settings, &self.accounts.models)
            && !self.is_tutorial(&entry.paper.project_id);
        let running = self.screening.running_slots(&entry.paper.id);
        let any_active = !running.is_empty()
            || entry.primary_run.is_some()
            || entry.secondary_run.is_some()
            || entry.paper.ai_suggestion.is_some()
            || !entry.assessments.is_empty()
            || self
                .failed_screens
                .iter()
                .any(|f| f.paper_id == entry.paper.id);
        lens_row_visible_for(self.right_tab, has_criteria, has_both_runs, ready, any_active)
    }

    pub(crate) fn lens_row_visible_live(&self) -> bool {
        let rail = Rail {
            entry: self.current(),
            criteria: self.criteria(),
            flags: self.workspace.as_ref().map_or(&[][..], |ws| &ws.flags),
            lens: self.dual_lens,
            still: None,
        };
        self.lens_row_visible(rail)
    }

    /// Identities for Screener 1 and Screener 2 on a paper: saved runs when present, else current settings.
    pub(crate) fn lens_row_identities(&self, entry: &PaperEntry) -> [ScreenerIdentity; 2] {
        let catalog = &self.accounts.models;
        let first = match &entry.primary_run {
            Some(run) => saved_identity(catalog, &run.provider, Some(&run.model)),
            None => slot_identity(&self.settings, catalog, ScreenerSlot::Primary).unwrap_or_else(
                || ScreenerIdentity {
                    mark: None,
                    name: "AI 1".into(),
                    full: "AI 1".into(),
                },
            ),
        };
        let second = match &entry.secondary_run {
            Some(run) => saved_identity(catalog, &run.provider, Some(&run.model)),
            None => slot_identity(&self.settings, catalog, ScreenerSlot::Secondary)
                .unwrap_or_else(|| ScreenerIdentity {
                    mark: None,
                    name: "AI 2".into(),
                    full: "AI 2".into(),
                }),
        };
        pair_identities(first, second)
    }

    /// Row 2: frameless soft-fill lens switcher (`Both`, Screener 1, Screener 2).
    pub(crate) fn render_lens_row(
        &self,
        rail: Rail,
        t: Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = rail.entry?;
        // Flags' own 36px utility bar takes the same spot, so snap immediately with no spring.
        if self.right_tab == RightTab::Flags {
            return None;
        }
        let visible = self.lens_row_visible(rail);
        let row = visible.then(|| self.build_lens_row(rail, entry, t, cx));
        if !rail.live() {
            return row;
        }
        Some(
            LensRowReveal {
                key: SharedString::from(format!("lens-row-{}", entry.paper.id)),
                visible,
                content: row,
            }
            .into_any_element(),
        )
    }

    fn build_lens_row(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (_inner, model_w) = row_geometry(self.tray_w);
        let [first, second] = self.lens_row_identities(entry);
        let running = self.screening.running_slots(&entry.paper.id);
        let p_state = slot_state(entry, ScreenerSlot::Primary, running, &self.failed_screens);
        let s_state = slot_state(entry, ScreenerSlot::Secondary, running, &self.failed_screens);

        let swiping = rail.live() && self.lens_in_motion();
        let active_lens = rail.lens;
        let pos = if swiping {
            self.lens_pos()
        } else {
            active_lens.index() as f32
        };
        let pos_idx = pos.round() as usize;
        let (pill_x, pill_w) = row_pill_rect(pos, model_w);

        let pill = GlidePill {
            key: SharedString::from(if rail.live() {
                "lens-row-pill"
            } else {
                "lens-row-pill-peek"
            }),
            x: pill_x,
            w: pill_w,
            radius: 7.0,
            follow: swiping,
            fill: t.selected_fill,
        };

        let both_selected = pos_idx == 0;
        let both_seg = div()
            .id(if rail.live() {
                "lens-seg-both"
            } else {
                "peek-lens-seg-both"
            })
            .relative()
            .w(px(BOTH_W))
            .h(px(SEG_H))
            .flex_shrink_0()
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(crate::ui::ui_px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if both_selected {
                t.text
            } else {
                t.text_secondary
            })
            .cursor_pointer()
            .when(!both_selected, |el| el.hover(move |s| s.text_color(t.text)))
            .when(rail.live(), |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.set_lens(DualViewLens::Both, LensMove::Click, cx);
                }))
            })
            .child("Both");

        let model_seg = |lens: DualViewLens,
                         slot_num: u8,
                         ident: &ScreenerIdentity,
                         state: SlotState<'_>,
                         cx: &mut Context<Self>| {
            let selected = pos_idx == lens.index();
            let colored = pos_idx == 0 || pos_idx == lens.index();
            let is_running = matches!(state, SlotState::Running);
            let is_failed = matches!(state, SlotState::Failed(_));
            let is_not_run = matches!(state, SlotState::NotRun);
            let id = if rail.live() {
                SharedString::from(format!("lens-seg-{slot_num}"))
            } else {
                SharedString::from(format!("peek-lens-seg-{slot_num}"))
            };
            let tip = format!("Screener {slot_num}, {}", ident.full);
            let glyph = if is_running {
                Some(
                    thinking_glyph(
                        SharedString::from(format!("lens-think-{slot_num}")),
                        12.0,
                        t,
                    )
                    .into_any_element(),
                )
            } else {
                ident.mark.map(|lab| {
                    provider_mark(
                        lab,
                        12.,
                        colored,
                        if colored { t.text } else { t.text_muted },
                    )
                    .into_any_element()
                })
            };
            div()
                .id(id)
                .relative()
                .w(px(model_w))
                .h(px(SEG_H))
                .flex_shrink_0()
                .px(px(6.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .text_size(crate::ui::ui_px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if selected { t.text } else { t.text_secondary })
                .when(is_not_run, |el| el.opacity(0.55))
                .cursor_pointer()
                .when(!selected, |el| el.hover(move |s| s.text_color(t.text)))
                .when(rail.live(), |el| {
                    el.tooltip(tooltip(tip)).on_click(cx.listener(move |this, _, _, cx| {
                        this.set_lens(lens, LensMove::Click, cx);
                    }))
                })
                .when_some(glyph, |el, g| el.child(div().flex_shrink_0().child(g)))
                .child(div().min_w_0().truncate().child(ident.name.clone()))
                .when(is_failed, |el| {
                    el.child(div().flex_shrink_0().child(dot(5., t.red)))
                })
        };

        let coach_probe = (rail.live() && self.tutorial_coach_active())
            .then(|| probe_target(&self.tutorial_targets, CoachTarget::ScreenerRow));

        div()
            .id(if rail.live() {
                "lens-row"
            } else {
                "peek-lens-row"
            })
            .relative()
            .h(px(ROW_H))
            .px(px(ROW_PAD_X))
            .pt(px(4.))
            .pb(px(6.))
            .flex_shrink_0()
            .when(rail.live(), |el| el.child(lens_swipe_capture(cx)))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(SEG_H))
                    .flex()
                    .items_center()
                    .gap(px(SEG_GAP))
                    .child(pill)
                    .child(both_seg)
                    .child(model_seg(DualViewLens::Primary, 1, &first, p_state, cx))
                    .child(model_seg(DualViewLens::Secondary, 2, &second, s_state, cx))
                    .children(coach_probe),
            )
            .into_any_element()
    }

    /// Fixed-position composer pair for dual screening (or the offline Mendez tutorial pair).
    pub(crate) fn render_composer_pair(
        &self,
        rail: Rail,
        avail_w: f32,
        t: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = rail.entry?;
        let active_slot = rail.still.map_or_else(
            || self.effective_chat_slot(),
            |copy| copy.chat_slot,
        );

        // On Mendez tutorial paper, show both screeners offline without marks, effort, or chevron.
        let is_tutorial_pair = self.is_tutorial(&entry.paper.project_id)
            && entry.primary_run.is_some()
            && entry.secondary_run.is_some();
        if is_tutorial_pair {
            let [first, second] = self.lens_row_identities(entry);
            let names = [
                text_width(&first.name, 11.5, window),
                text_width(&second.name, 11.5, window),
            ];
            let chip_w = [names[0] + 14.0, names[1] + 14.0];
            let pill_x = if active_slot == ScreenerSlot::Primary {
                0.0
            } else {
                chip_w[0] + 2.0
            };
            let pill_w = if active_slot == ScreenerSlot::Primary {
                chip_w[0]
            } else {
                chip_w[1]
            };
            let chip = |slot: ScreenerSlot, name: SharedString, w: f32, cx: &mut Context<Self>| {
                let active = active_slot == slot;
                let id = SharedString::from(if rail.live() {
                    format!("composer-tut-slot-{}", slot.as_str())
                } else {
                    format!("peek-composer-tut-slot-{}", slot.as_str())
                });
                div()
                    .id(id)
                    .relative()
                    .w(px(w))
                    .h(px(24.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(crate::ui::ui_px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if active { t.text } else { t.text_secondary })
                    .when(!active, |el| {
                        el.cursor_pointer().hover(move |s| s.text_color(t.text))
                    })
                    .when(rail.live() && !active, |el| {
                        el.tooltip(tooltip(format!("Answer with {name}")))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_chat_slot(slot, cx);
                            }))
                    })
                    .child(div().min_w_0().truncate().child(name))
            };
            return Some(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("tutorial-answers-caption")
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_muted)
                            .tooltip(tooltip("These come from the sample, without AI"))
                            .child("Built-in answers"),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(GlidePill {
                                key: "composer-pair-pill".into(),
                                x: pill_x,
                                w: pill_w,
                                radius: 6.0,
                                follow: !rail.live(),
                                fill: t.selected_fill,
                            })
                            .child(chip(ScreenerSlot::Primary, first.name, chip_w[0], cx))
                            .child(chip(ScreenerSlot::Secondary, second.name, chip_w[1], cx)),
                    )
                    .into_any_element(),
            );
        }

        if self.is_tutorial(&entry.paper.project_id) {
            return None;
        }
        if !dual_ready(&self.settings, &self.accounts.models)
            || dual_conflict(&self.settings, &self.accounts.models).is_some()
        {
            return None;
        }

        let catalog = &self.accounts.models;
        let p_target = primary_target(&self.settings, catalog);
        let s_target = secondary_target(&self.settings, catalog)?;
        let p_ident = slot_identity(&self.settings, catalog, ScreenerSlot::Primary)?;
        let s_ident = slot_identity(&self.settings, catalog, ScreenerSlot::Secondary)?;
        let [first, second] = pair_identities(p_ident, s_ident);

        let p_conn = self.accounts.connection(p_target.kind);
        let s_conn = self.accounts.connection(s_target.kind);
        let p_connected = p_conn.is_connected();
        let s_connected = s_conn.is_connected();
        let p_api = p_conn.billing() == ProviderBilling::Api;
        let s_api = s_conn.billing() == ProviderBilling::Api;

        let p_model = p_target
            .model
            .as_deref()
            .or((p_target.kind == locus_ai::ProviderKind::OpenRouter)
                .then_some(DEFAULT_OPENROUTER_MODEL));
        let s_model = s_target
            .model
            .as_deref()
            .or((s_target.kind == locus_ai::ProviderKind::OpenRouter)
                .then_some(DEFAULT_OPENROUTER_MODEL));
        let p_stops = supported_efforts_for(catalog, p_target.kind, p_model);
        let s_stops = supported_efforts_for(catalog, s_target.kind, s_model);
        let p_effort = p_stops.get(effective_stop_index(
            &p_stops,
            self.settings.reasoning_effort.as_deref(),
        ));
        let s_effort_pref = self
            .settings
            .secondary_reasoning_effort
            .as_deref()
            .or(self.settings.reasoning_effort.as_deref());
        let s_effort = s_stops.get(effective_stop_index(&s_stops, s_effort_pref));

        let p_effort_lbl = p_effort.map(|e| effort_display_label(e));
        let s_effort_lbl = s_effort.map(|e| effort_display_label(e));
        let effort_w = p_effort_lbl
            .map_or(0.0, |l| text_width(l, 11.5, window))
            .max(s_effort_lbl.map_or(0.0, |l| text_width(l, 11.5, window)));

        let names = [
            text_width(&first.name, 11.5, window) + if p_api { 13.0 } else { 0.0 },
            text_width(&second.name, 11.5, window) + if s_api { 13.0 } else { 0.0 },
        ];
        let layout = pair_layout(avail_w, names, effort_w);

        let pill_x = if active_slot == ScreenerSlot::Primary {
            0.0
        } else {
            layout.chip_w[0] + 2.0
        };
        let pill_w = if active_slot == ScreenerSlot::Primary {
            layout.chip_w[0]
        } else {
            layout.chip_w[1]
        };
        let active_effort_lbl = match active_slot {
            ScreenerSlot::Primary => p_effort_lbl,
            ScreenerSlot::Secondary => s_effort_lbl,
        };
        let menu_open = self.model_menu == Some(MenuHost::Composer);

        let build_chip = |slot: ScreenerSlot,
                          ident: &ScreenerIdentity,
                          kind: locus_ai::ProviderKind,
                          connected: bool,
                          is_api: bool,
                          w: f32,
                          cx: &mut Context<Self>| {
            let active = active_slot == slot;
            let colored = active && connected;
            let text_color = if !connected {
                t.text_muted
            } else if active {
                t.text
            } else {
                t.text_secondary
            };
            let tip = if !connected {
                if kind.uses_api_key() {
                    format!("{} needs an API key", provider_name(kind))
                } else {
                    format!("{} is signed out", provider_name(kind))
                }
            } else if active {
                "Choose model".to_string()
            } else {
                format!("Answer with {}", ident.name)
            };
            let id = SharedString::from(if rail.live() {
                format!("composer-slot-{}", slot.as_str())
            } else {
                format!("peek-composer-slot-{}", slot.as_str())
            });
            div()
                .id(id)
                .relative()
                .w(px(w))
                .h(px(24.))
                .px(px(7.))
                .flex_shrink_0()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .text_size(crate::ui::ui_px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_color)
                .cursor_pointer()
                .when(!active && connected, |el| {
                    el.hover(move |s| s.text_color(t.text))
                })
                .when(rail.live(), |el| {
                    el.when(!(active && menu_open), |el| el.tooltip(tooltip(tip)))
                        .when(active, |el| {
                            el.capture_any_mouse_down(cx.listener(move |this, _, _, _| {
                                this.menu_was_open = this.model_menu == Some(MenuHost::Composer)
                                    && this.menu_slot == slot;
                            }))
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !active {
                                this.set_chat_slot(slot, cx);
                            } else {
                                this.toggle_model_menu(MenuHost::Composer, slot, cx);
                            }
                        }))
                })
                .when_some(ident.mark, |el, lab| {
                    el.child(div().flex_shrink_0().child(provider_mark(
                        lab,
                        12.,
                        colored,
                        if colored { t.text } else { t.text_muted },
                    )))
                })
                .child(div().min_w_0().truncate().child(ident.name.clone()))
                .when(is_api, |el| {
                    el.child(billing_star_icon(9., t).flex_shrink_0())
                })
        };

        let tail_w = if layout.show_effort && effort_w > 0.0 {
            effort_w + 27.0
        } else {
            23.0
        };
        let tail = div()
            .id(if rail.live() {
                "composer-effort-btn"
            } else {
                "peek-composer-effort-btn"
            })
            .h(px(24.))
            .w(px(tail_w))
            .px(px(4.))
            .flex_shrink_0()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.))
            .text_size(crate::ui::ui_px(11.5))
            .text_color(t.text_secondary)
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover_fill).text_color(t.text))
            .when(rail.live(), |el| {
                el.when(!menu_open, |el| el.tooltip(tooltip("Choose model")))
                    .capture_any_mouse_down(cx.listener(move |this, _, _, _| {
                        this.menu_was_open = this.model_menu == Some(MenuHost::Composer)
                            && this.menu_slot == active_slot;
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_model_menu(MenuHost::Composer, active_slot, cx);
                    }))
            })
            .when(layout.show_effort && effort_w > 0.0, |el| {
                el.child(
                    div()
                        .w(px(effort_w))
                        .flex()
                        .justify_end()
                        .truncate()
                        .child(active_effort_lbl.unwrap_or("")),
                )
            })
            .child(div().flex_shrink_0().child(icon(IconName::ChevronDown, 11., t.text_muted)));

        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(4.))
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(GlidePill {
                            key: SharedString::from(if rail.live() {
                                "composer-pair-pill"
                            } else {
                                "peek-composer-pair-pill"
                            }),
                            x: pill_x,
                            w: pill_w,
                            radius: 6.0,
                            follow: !rail.live(),
                            fill: t.selected_fill,
                        })
                        .child(build_chip(
                            ScreenerSlot::Primary,
                            &first,
                            p_target.kind,
                            p_connected,
                            p_api,
                            layout.chip_w[0],
                            cx,
                        ))
                        .child(build_chip(
                            ScreenerSlot::Secondary,
                            &second,
                            s_target.kind,
                            s_connected,
                            s_api,
                            layout.chip_w[1],
                            cx,
                        )),
                )
                .child(tail)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_layout_matches_blueprint_examples_and_is_order_independent() {
        // 1. Haiku 5.5 (52), Gemini Helium (81), Medium (44) at 280: all shown.
        let l1 = pair_layout(280.0, [52.0, 81.0], 44.0);
        assert!(l1.show_effort);
        assert_eq!(l1.chip_w, [83.0, 112.0]);
        assert_eq!(pair_layout(280.0, [81.0, 52.0], 44.0).chip_w, [112.0, 83.0]);

        // 2. Gemini Helium (81), Gemini 4 Neon (82), Medium (44) at 280: effort hidden.
        let l2 = pair_layout(280.0, [81.0, 82.0], 44.0);
        assert!(!l2.show_effort);
        assert_eq!(l2.chip_w, [112.0, 113.0]);

        // 3. Orchestrator (Carbon) (125), Gemini Helium (81), Medium (44) at 280: Carbon truncates by 17px.
        let l3 = pair_layout(280.0, [125.0, 81.0], 44.0);
        assert!(!l3.show_effort);
        assert_eq!(l3.chip_w, [139.0, 112.0]);

        // Swapping names produces exact mirrored widths (independent of active chip).
        let l3_swapped = pair_layout(280.0, [81.0, 125.0], 44.0);
        assert!(!l3_swapped.show_effort);
        assert_eq!(l3_swapped.chip_w, [112.0, 139.0]);
    }

    #[test]
    fn lens_row_visible_truth_table() {
        // Hidden on Flags regardless of state.
        assert!(!lens_row_visible_for(RightTab::Flags, true, true, true, true));
        // Hidden without criteria.
        assert!(!lens_row_visible_for(RightTab::Chat, false, true, true, true));
        assert!(!lens_row_visible_for(RightTab::Criteria, false, true, true, true));
        // Both runs saved shows row even when dual is off.
        assert!(lens_row_visible_for(RightTab::Chat, true, true, false, false));
        assert!(lens_row_visible_for(RightTab::Criteria, true, true, false, false));
        // Single screener with one run stays hidden.
        assert!(!lens_row_visible_for(RightTab::Chat, true, false, false, true));
        // Unscreened with dual ready and no active slot stays hidden.
        assert!(!lens_row_visible_for(RightTab::Chat, true, false, true, false));
        // Dual ready with any slot active (running, done, or failed) shows row.
        assert!(lens_row_visible_for(RightTab::Chat, true, false, true, true));
        assert!(lens_row_visible_for(RightTab::Criteria, true, false, true, true));
    }

    #[test]
    fn row_geometry_aligns_at_300_and_372() {
        let (inner_300, model_300) = row_geometry(300.0);
        assert_eq!(inner_300, 280.0);
        assert_eq!(model_300, 118.0);
        let (inner_372, model_372) = row_geometry(372.0);
        assert_eq!(inner_372, 352.0);
        assert_eq!(model_372, 154.0);
    }

    #[test]
    fn row_pill_rect_hits_exact_segment_bounds() {
        let (_, m) = row_geometry(372.0);
        assert_eq!(row_pill_rect(0.0, m), (0.0, BOTH_W));
        assert_eq!(row_pill_rect(1.0, m), (BOTH_W + 2.0, m));
        assert_eq!(row_pill_rect(2.0, m), (BOTH_W + 4.0 + m, m));
    }
}
