//! The decision control that floats over the paper.
//!
//! It rests as a small pill showing where the paper stands and grows into the decision buttons
//! when pointed at. One spring drives a number from 0 (resting) to 1 (open), which height,
//! corners and the two layers' opacity follow. A second takes the width to whatever the pill now
//! holds, so a change of words glides.

use std::cell::Cell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, Context, Div, ElementId, FontWeight, Hsla,
    InteractiveElement, IntoElement, LineCap, MouseButton, ParentElement, PathBuilder, PathStyle,
    Pixels, SharedString, SpringAnimation, SpringConfig, StatefulInteractiveElement, StrokeOptions,
    Styled, Task, TextRun, Window, canvas, div, fill, point, px, relative,
};
use gpui_kit_assets::IconName;
use locus_core::Decision;

use crate::app::{LocusApp, Notice, NoticeAction, STAGE_PAD};
use crate::cli::RightTab;
use crate::modals::ActiveModal;
use crate::sidebar::{decision_color, decision_soft_color};
use crate::theme::Palette;
use crate::thinking::live_title;
use crate::ui::{dot, icon, presence, tooltip};
use crate::workspace::{PaperEntry, PaperJob, brief_title};

const TEXT: f32 = 12.5;
const SMALL: f32 = 10.5;
const RESTING_H: f32 = 36.0;
const OPEN_H: f32 = 46.0;
const BORDER: f32 = 1.0;
/// The narrowest stage where there is room for more than the buttons.
const MIN_READOUT_STAGE_W: f32 = 460.0;
/// The side of the square that holds the resting pill's dot, ring or aperture.
const MARK: f32 = 16.0;
const NOTICE_ICON: f32 = 14.0;
const NOTICE_BTN_H: f32 = 26.0;
const NOTICE_BTN_PX: f32 = 10.0;
const NOTICE_GAP: f32 = 12.0;
const NOTICE_ICON_GAP: f32 = 7.0;
const NOTICE_CLOSE_W: f32 = 22.0;
const NOTICE_MIN_W: f32 = 100.0;
/// The widest a step title grows the resting pill.
const STEP_MAX_W: f32 = 190.0;
/// Held for the live step beside the buttons, so they stay put as the steps change.
const STATUS_W: f32 = 150.0;
/// How long a step title stays before the next one may replace it.
const DWELL: Duration = Duration::from_millis(250);
const STATE_SWAP: Duration = Duration::from_millis(160);
const PAPER_SWAP: Duration = Duration::from_millis(130);

/// Slightly underdamped, so it settles in about a third of a second with a hint of give.
fn spring(open: bool) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(420.0, 36.0, 1.0)).to(if open { 1.0 } else { 0.0 })
}

fn width_spring(width: f32) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(480.0, 42.0, 1.0)).to(width)
}

fn smoothstep(v: f32) -> f32 {
    let q = v.clamp(0.0, 1.0);
    q * q * (3.0 - 2.0 * q)
}

/// The Focusing Aperture, shown while a model reads: a fixed point with two lens arcs that close
/// in on it, turn into line and relax. The island and the right rail share its clock.
pub(crate) fn thinking_glyph(id: impl Into<ElementId>, size: f32, t: Palette) -> AnyElement {
    let id = id.into();
    let blue = t.accent_text;
    div()
        .id(id.clone())
        .size(px(size))
        .flex_shrink_0()
        .with_animation(
            id,
            Animation::new(Duration::from_millis(2200))
                .repeat_synced()
                .with_max_fps(30.0),
            move |el, phase| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            paint_aperture(bounds, size / 16.0, phase, blue, window)
                        },
                    )
                    .size_full(),
                )
            },
        )
        .into_any_element()
}

/// One frame of the aperture, drawn on a 16 by 16 grid. `phase` runs from 0 to 1.
fn paint_aperture(bounds: Bounds<Pixels>, s: f32, phase: f32, blue: Hsla, window: &mut Window) {
    // Only the center is snapped. Rounding the arcs too would make them step.
    let center = point(bounds.center().x.round(), bounds.center().y.round());
    let theta = TAU * phase;
    let focus = (1.0 - theta.cos()) * 0.5;
    let radius = (5.75 - 1.10 * focus) * s;
    let sweep = (112.0 + 20.0 * focus).to_radians();
    let turn = (-12.0 * theta.sin()).to_radians();
    let at = |angle: f32| {
        point(
            center.x + px(radius * angle.cos()),
            center.y + px(radius * angle.sin()),
        )
    };

    let mut arcs = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: 1.5 * s,
        line_cap: LineCap::Round,
        ..StrokeOptions::default()
    }));
    for bearing in [turn, PI + turn] {
        arcs.move_to(at(bearing - sweep / 2.0));
        arcs.arc_to(
            point(px(radius), px(radius)),
            px(0.),
            false,
            true,
            at(bearing + sweep / 2.0),
        );
    }
    if let Ok(arcs) = arcs.build() {
        window.paint_path(arcs, blue.opacity(0.72 + 0.23 * focus));
    }

    let disk = px(3.0 * s);
    window.paint_quad(
        fill(Bounds::centered_at(center, gpui::size(disk, disk)), blue).corner_radii(disk / 2.),
    );
}

pub(crate) fn text_width(text: &str, size: f32, window: &Window) -> f32 {
    let mut font = window.text_style().font();
    font.weight = FontWeight::MEDIUM;
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let scaled_size = size * (f32::from(window.rem_size()) / 16.0);
    let line = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        px(scaled_size),
        &[run],
        None,
    );
    // Rounded up, so a fraction of a pixel never wraps a label.
    f32::from(line.width).ceil()
}

fn decision_state(decision: Decision) -> &'static str {
    match decision {
        Decision::Include => "Included",
        Decision::Exclude => "Excluded",
        Decision::Unsure => "Unsure",
    }
}

/// What leads the resting pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Unscreened,
    Thinking,
    Blinded,
    Suggested(Decision),
    Disagreed { primary: Decision, secondary: Decision },
    Decided(Decision),
    Failed,
}

/// AI work on the paper, as the island words it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Job {
    Queued,
    Step(SharedString),
}

impl Job {
    fn title(&self) -> SharedString {
        match self {
            Self::Queued => "Waiting to analyze".into(),
            Self::Step(title) => title.clone(),
        }
    }
}

/// Where a paper stands, as the island shows it. The reviewer's decision comes before anything
/// the AI is doing or has said.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Face {
    paper_id: String,
    mark: Mark,
    job: Option<Job>,
}

impl Face {
    fn of(entry: &PaperEntry, blinded: bool) -> Self {
        let job = entry.job.as_ref().map(|job| match job {
            PaperJob::Queued => Job::Queued,
            PaperJob::Analyzing { steps } => Job::Step(live_title(steps).into()),
        });
        let mark = match entry.status_for(blinded) {
            crate::workspace::RowStatus::Decided(decision) => Mark::Decided(decision),
            crate::workspace::RowStatus::Working => Mark::Thinking,
            crate::workspace::RowStatus::Blinded => Mark::Blinded,
            crate::workspace::RowStatus::Disagreed { primary, secondary } => {
                Mark::Disagreed { primary, secondary }
            }
            crate::workspace::RowStatus::Failed => Mark::Failed,
            crate::workspace::RowStatus::Suggested(decision) => Mark::Suggested(decision),
            crate::workspace::RowStatus::Unscreened => Mark::Unscreened,
        };
        Self {
            paper_id: entry.paper.id.clone(),
            mark,
            job,
        }
    }

    fn label(&self) -> SharedString {
        match self.mark {
            Mark::Decided(decision) => decision_state(decision).into(),
            Mark::Thinking => self.job.as_ref().map(Job::title).unwrap_or_default(),
            Mark::Blinded => "Analyzed".into(),
            Mark::Suggested(Decision::Include) => "Include suggested".into(),
            Mark::Suggested(Decision::Exclude) => "Exclude suggested".into(),
            Mark::Suggested(Decision::Unsure) => "Unsure suggested".into(),
            Mark::Disagreed { .. } => "Screeners disagree".into(),
            Mark::Failed => "Analysis failed".into(),
            Mark::Unscreened => "Not screened".into(),
        }
    }

    fn action(&self) -> &'static str {
        match self.mark {
            Mark::Decided(_) => "Change",
            _ => "Decide",
        }
    }

    /// The reviewer has decided while a model is still reading.
    fn reading_after_decision(&self) -> bool {
        matches!(self.mark, Mark::Decided(_)) && self.job.is_some()
    }

    /// Only the step has moved on, which can wait until the last one has been read.
    fn is_next_step_of(&self, shown: &Face) -> bool {
        self.paper_id == shown.paper_id
            && self.mark == shown.mark
            && matches!(
                (&shown.job, &self.job),
                (Some(Job::Step(was)), Some(Job::Step(is))) if was != is
            )
    }
}

/// What the island showed last, for fading from it to what it shows now.
struct History {
    face: Face,
    /// The face being faded out.
    previous: Option<Face>,
    changed: Instant,
    duration: Duration,
    slide: f32,
    /// Tells one fade from the next.
    serial: usize,
    /// Redraws once a held step may be shown.
    wake: Option<Task<()>>,
}

impl History {
    fn new(face: Face, now: Instant) -> Self {
        Self {
            face,
            previous: None,
            changed: now,
            duration: STATE_SWAP,
            slide: 0.0,
            serial: 0,
            wake: None,
        }
    }

    fn show(&mut self, next: Face, now: Instant, still: bool, cx: &mut Context<Self>) {
        let held = now.saturating_duration_since(self.changed);
        if next == self.face {
            self.wake = None;
        } else if next.is_next_step_of(&self.face) && held < DWELL {
            if self.wake.is_none() {
                self.wake = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(DWELL - held).await;
                    this.update(cx, |this, cx| {
                        this.wake = None;
                        cx.notify();
                    })
                    .ok();
                }));
            }
        } else {
            let same_paper = next.paper_id == self.face.paper_id;
            (self.duration, self.slide) = if same_paper {
                (STATE_SWAP, 4.0)
            } else {
                (PAPER_SWAP, 2.0)
            };
            self.previous = Some(std::mem::replace(&mut self.face, next));
            self.changed = now;
            self.serial += 1;
            self.wake = None;
        }
        // Dropped once faded, so that a hidden aperture stops asking for frames.
        if still || now.saturating_duration_since(self.changed) >= self.duration {
            self.previous = None;
        }
    }
}

#[derive(Clone, Copy)]
struct Fade {
    serial: usize,
    duration: Duration,
    slide: f32,
}

impl Fade {
    /// `now`, fading and sliding in over `before` if there is one.
    fn between(
        self,
        key: &'static str,
        now: impl IntoElement,
        before: Option<AnyElement>,
        centered: bool,
    ) -> Div {
        let layer = || {
            div()
                .flex()
                .items_center()
                .when(centered, |el| el.justify_center())
        };
        let slot = layer().relative().size_full();
        let Some(before) = before else {
            return slot.child(now);
        };
        let Self {
            serial,
            duration,
            slide,
        } = self;
        let motion = move || Animation::new(duration).with_easing(smoothstep);
        slot.child(div().relative().child(now).with_animation(
            (key, serial * 2),
            motion(),
            move |el, f| el.top(px((1.0 - f) * slide)).opacity(f),
        ))
        .child(layer().absolute().inset_0().child(before).with_animation(
            (key, serial * 2 + 1),
            motion(),
            move |el, f| {
                el.top(px(-f * slide))
                    .bottom(px(f * slide))
                    .opacity(1.0 - f)
            },
        ))
    }
}

/// `text` cut with an ellipsis to fit in `max`, and the width it then takes.
fn clipped(text: SharedString, max: f32, window: &Window) -> (SharedString, f32) {
    let width = text_width(&text, TEXT, window);
    if width <= max {
        return (text, width);
    }
    let mut cut = text.to_string();
    while cut.pop().is_some() {
        let shorter = format!("{}…", cut.trim_end());
        let width = text_width(&shorter, TEXT, window);
        if width <= max {
            return (shorter.into(), width);
        }
    }
    (SharedString::default(), 0.0)
}

fn mark_element(mark: Mark, t: Palette) -> AnyElement {
    match mark {
        Mark::Unscreened => dot(8., t.text_muted).into_any_element(),
        Mark::Thinking => thinking_glyph("island-glyph", MARK, t),
        Mark::Blinded => dot(8., t.text_muted).opacity(0.85).into_any_element(),
        Mark::Suggested(decision) => div()
            .size(px(9.))
            .flex_shrink_0()
            .rounded_full()
            .border(px(1.5))
            .border_color(decision_color(decision, t))
            .into_any_element(),
        Mark::Disagreed { primary, secondary } => crate::sidebar::split_dot(primary, secondary, t),
        Mark::Decided(decision) => dot(8., decision_color(decision, t)).into_any_element(),
        Mark::Failed => icon(IconName::CircleAlert, 13., t.red).into_any_element(),
    }
}

/// Snapshot of a notice so the pill can crossfade out smoothly after dismissal.
#[derive(Clone, Debug, PartialEq)]
struct NoticeView {
    id: u64,
    text: String,
    action: Option<NoticeAction>,
    duration: Option<Duration>,
    remaining: Option<Duration>,
    started_at: Option<Instant>,
    paused: bool,
    drain_gen: u64,
}

impl NoticeView {
    fn from_notice(notice: &Notice) -> Self {
        Self {
            id: notice.id,
            text: notice.text.clone(),
            action: notice.action,
            duration: notice.duration,
            remaining: notice.remaining,
            started_at: notice.started_at,
            paused: notice.paused,
            drain_gen: notice.drain_gen,
        }
    }

    fn frozen(&self, now: Instant) -> Self {
        let remaining = self.remaining_at(now);
        Self {
            remaining,
            started_at: None,
            paused: true,
            ..self.clone()
        }
    }

    fn remaining_at(&self, now: Instant) -> Option<Duration> {
        self.duration?;
        let rem = self.remaining?;
        if self.paused {
            return Some(rem);
        }
        let Some(started) = self.started_at else {
            return Some(rem);
        };
        Some(rem.saturating_sub(now.saturating_duration_since(started)))
    }
}

fn is_error_notice(text: &str, persistent: bool) -> bool {
    if persistent {
        return true;
    }
    let lower = text.to_lowercase();
    lower.contains("couldn't")
        || lower.contains("failed")
        || lower.contains("error")
        || lower.contains("not found")
        || lower.contains("isn't")
        || lower.contains("no readable")
        || lower.contains("spending limit")
        || lower.contains("limit reached")
}

fn notice_icon(
    text: &str,
    action: Option<NoticeAction>,
    persistent: bool,
    t: Palette,
) -> AnyElement {
    if is_error_notice(text, persistent) {
        let tone = if action.is_some() && !persistent {
            t.amber
        } else {
            t.red
        };
        return icon(IconName::CircleAlert, NOTICE_ICON, tone).into_any_element();
    }
    if matches!(
        action,
        Some(NoticeAction::OpenSettings | NoticeAction::EditProtocol)
    ) {
        return icon(IconName::CircleAlert, NOTICE_ICON, t.amber).into_any_element();
    }
    if text.starts_with("Removed") {
        return icon(IconName::Trash, NOTICE_ICON, t.island_muted).into_any_element();
    }
    if text.starts_with("Nothing to ")
        || text.starts_with("Only ")
        || text.contains("already in this project")
    {
        return icon(IconName::CircleAlert, NOTICE_ICON, t.island_muted).into_any_element();
    }
    icon(IconName::Check, NOTICE_ICON, t.green).into_any_element()
}

/// Measured horizontal geometry for a notice pill, reserving action space before truncating text.
struct NoticeLayout {
    label: SharedString,
    width: f32,
    clipped: bool,
    persistent: bool,
    right_pad: f32,
}

fn measure_notice(notice: &NoticeView, max_w: f32, window: &Window) -> NoticeLayout {
    let persistent = notice.duration.is_none();
    let has_close = persistent && notice.action.is_none();
    let action_block = notice.action.map_or(0.0, |action| {
        NOTICE_GAP + text_width(action.label(), TEXT, window) + 2.0 * NOTICE_BTN_PX
    });
    let close_block = if has_close { 8.0 + NOTICE_CLOSE_W } else { 0.0 };
    let left_pad = 12.0;
    let right_pad = if notice.action.is_some() {
        5.0
    } else if has_close {
        6.0
    } else {
        14.0
    };
    let fixed = left_pad
        + NOTICE_ICON
        + NOTICE_ICON_GAP
        + action_block
        + close_block
        + right_pad
        + 2.0 * BORDER;
    let max_text = (max_w - fixed).max(40.0);
    let full_w = text_width(&notice.text, TEXT, window);
    let (label, text_w) = clipped(notice.text.clone().into(), max_text, window);
    let width = (fixed + text_w).clamp(NOTICE_MIN_W, max_w.max(NOTICE_MIN_W));
    NoticeLayout {
        label,
        width,
        clipped: full_w > max_text,
        persistent,
        right_pad,
    }
}

/// Full-height tonal draining fill behind the notice content, clipped cleanly by the pill shell.
fn render_drain_fill(
    key: &'static str,
    notice: &NoticeView,
    now: Instant,
    still: bool,
    t: Palette,
) -> Option<AnyElement> {
    let total = notice.duration?;
    if total.is_zero() {
        return None;
    }
    let remaining = notice.remaining_at(now).unwrap_or(Duration::ZERO);
    let start_frac = (remaining.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0);
    if start_frac <= 0.0 {
        return None;
    }
    let fill_color = t.selected_fill;
    let vis_id = SharedString::from(format!("{key}-vis-{}", notice.id));
    let layer = div().absolute().inset_0().overflow_hidden();
    if still || remaining.is_zero() {
        if notice.paused || remaining.is_zero() {
            return None;
        }
        return Some(
            layer
                .child(div().h_full().w(relative(1.0)).bg(fill_color))
                .into_any_element(),
        );
    }
    let bar = if notice.paused {
        div().h_full().w(relative(start_frac)).bg(fill_color).into_any_element()
    } else {
        let anim_id = SharedString::from(format!("{key}-{}-{}", notice.id, notice.drain_gen));
        div()
            .h_full()
            .bg(fill_color)
            .with_animation(anim_id, Animation::new(remaining), move |el, progress| {
                let frac = (start_frac * (1.0 - progress)).clamp(0.0, 1.0);
                el.w(relative(frac))
            })
            .into_any_element()
    };
    Some(
        layer
            .child(bar)
            .with_spring(
                vis_id,
                SpringAnimation::new(SpringConfig::new(520.0, 42.0, 1.0))
                    .to(if notice.paused { 0.0 } else { 1.0 }),
                |el, v| el.opacity(v.clamp(0.0, 1.0)),
            )
            .into_any_element(),
    )
}

fn solid_over(fg: Hsla, bg: Hsla) -> Hsla {
    let f = gpui::Rgba::from(fg);
    let b = gpui::Rgba::from(bg);
    let a = f.a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    gpui::Rgba {
        r: f.r * a + b.r * inv,
        g: f.g * a + b.g * inv,
        b: f.b * a + b.b * inv,
        a: 1.0,
    }
    .into()
}

/// Inner foreground content for a notice pill (icon, message, and optional action or close cue).
fn render_notice_row(
    notice: &NoticeView,
    layout: &NoticeLayout,
    interactive: bool,
    action_id: &'static str,
    t: Palette,
    cx: &mut Context<LocusApp>,
) -> Div {
    let has_close = layout.persistent && notice.action.is_none();
    div()
        .relative()
        .h_full()
        .w_full()
        .pl(px(12.))
        .pr(px(layout.right_pad))
        .flex()
        .items_center()
        .justify_center()
        .text_size(crate::ui::ui_px(TEXT))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.island_text)
        .whitespace_nowrap()
        .child(
            div()
                .mr(px(NOTICE_ICON_GAP))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(notice_icon(
                    &notice.text,
                    notice.action,
                    layout.persistent,
                    t,
                )),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(layout.label.clone()),
        )
        .when_some(notice.action, |el, action| {
            let btn_bg = solid_over(t.island_btn, t.island_bg);
            let btn_hover = solid_over(t.island_btn_hover, t.island_bg);
            el.child(
                div()
                    .id(action_id)
                    .ml(px(NOTICE_GAP))
                    .h(px(NOTICE_BTN_H))
                    .px(px(NOTICE_BTN_PX))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .bg(btn_bg)
                    .text_size(crate::ui::ui_px(TEXT))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.island_text)
                    .child(action.label())
                    .when(interactive, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(btn_hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.clear_notice_for_action(cx);
                                this.run_notice_action(action, window, cx);
                            }))
                    }),
            )
        })
        .when(has_close, |el| {
            el.child(
                div()
                    .ml(px(8.))
                    .size(px(NOTICE_CLOSE_W))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(interactive, |el| el.hover(move |s| s.bg(t.island_btn)))
                    .child(icon(IconName::Close, 12., t.island_muted)),
            )
        })
}

/// A criterion title short enough for the island.
fn short_title(title: &str) -> String {
    const MAX: usize = 30;
    let title = brief_title(title);
    if title.chars().count() <= MAX {
        return title.to_string();
    }
    let cut: String = title.chars().take(MAX).collect();
    format!("{}…", cut.trim_end())
}

/// What stands to the left of the decision buttons.
struct Readout {
    heading: &'static str,
    text: String,
    tone: Hsla,
    tip: SharedString,
    changes_reason: bool,
}

impl LocusApp {
    /// The reason for an exclusion the reviewer made, or else what the AI suggests.
    fn island_readout(&self, entry: &PaperEntry, t: Palette) -> Option<Readout> {
        let blinded = self.ai_hidden_for(&entry.paper.id);
        if entry.paper.user_decision == Some(Decision::Exclude) {
            let reason = entry.exclusion_reason(self.criteria());
            let tip = if reason.is_none() && !blinded {
                if let Some(ai_crit) = locus_core::ai_exclusion_criterion(
                    self.criteria(),
                    &entry.assessments,
                    &entry.paper,
                ) {
                    format!(
                        "Change exclusion reason — Use AI reason: {}",
                        brief_title(&ai_crit.title)
                    )
                    .into()
                } else {
                    "Change exclusion reason".into()
                }
            } else {
                "Change exclusion reason".into()
            };
            return Some(Readout {
                heading: "Exclusion reason",
                text: reason.map_or("No specific criterion".into(), |c| short_title(&c.title)),
                tone: t.island_text,
                tip,
                changes_reason: true,
            });
        }
        if blinded {
            return None;
        }
        let suggestion = entry.paper.ai_suggestion?;
        let label = entry.suggestion_label(suggestion, self.criteria());
        let why = entry.paper.ai_reason.clone().filter(|r| !r.is_empty());
        Some(Readout {
            heading: "Suggestion",
            text: label.clone(),
            tone: decision_color(suggestion, t),
            tip: why.unwrap_or(label).into(),
            changes_reason: false,
        })
    }

    pub fn render_dynamic_island(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let entry = self.current()?;
        let chosen = entry.paper.user_decision;

        let now = cx.background_executor().now();
        let still = cx.reduce_motion();
        let active_notice = self
            .notice
            .as_ref()
            .filter(|_| matches!(self.modal, ActiveModal::None))
            .map(NoticeView::from_notice);
        let notice_shown = active_notice.is_some();
        let cached_notice =
            window.use_keyed_state("island-notice-view", cx, |_, _| None::<NoticeView>);
        let display_notice = cached_notice.update(cx, |slot, _| {
            if let Some(view) = &active_notice {
                *slot = Some(view.clone());
                Some(view.clone())
            } else {
                slot.as_ref().map(|prev| prev.frozen(now))
            }
        });
        let tutorial_target = self.active_coach_target();
        let tutorial_needs_island =
            tutorial_target == Some(crate::tutorial::CoachTarget::DecisionIsland);
        let open = !notice_shown
            && (self.island_hovered || self.island_pinned || tutorial_needs_island);

        let latest = Face::of(entry, self.ai_hidden_for(&entry.paper.id));
        let history = window.use_keyed_state("island-history", cx, |_, _| {
            History::new(latest.clone(), now)
        });
        let (face, before, fade) = history.update(cx, |history, cx| {
            history.show(latest, now, still, cx);
            let fade = Fade {
                serial: history.serial,
                duration: history.duration,
                slide: history.slide,
            };
            (history.face.clone(), history.previous.clone(), fade)
        });
        let before = before.as_ref();

        // The resting pill. Each part fades only if it differs, so the aperture stays mounted
        // from the queue through the last step.
        let (label, label_w) = clipped(face.label(), STEP_MAX_W, window);
        let action_w = text_width(face.action(), TEXT, window);
        let trailing = face.reading_after_decision();
        let resting_w = 12.0
            + MARK
            + 6.0
            + label_w
            + if trailing { 7.0 + MARK } else { 0.0 }
            + 9.0
            + action_w
            + 16.0
            + 2.0 * BORDER;

        const BUTTONS: [(Decision, &str); 3] = [
            (Decision::Include, "I"),
            (Decision::Unsure, "U"),
            (Decision::Exclude, "E"),
        ];
        let buttons_w: f32 = BUTTONS
            .iter()
            .map(|(decision, key)| {
                22.0 + text_width(decision.label(), TEXT, window)
                    + 6.0
                    + text_width(key, SMALL, window)
            })
            .sum();
        const READOUT_GAP: f32 = 14.0;
        let working = face.job.is_some();
        let stop_w = if working {
            22.0 + text_width("Stop", TEXT, window) + 5.0
        } else {
            0.0
        };
        let bare_w = 5.0 + stop_w + buttons_w + 2.0 * 5.0 + 5.0 + 2.0 * BORDER;

        // Beside the buttons: the live step, unless an exclusion's reason is there to change.
        let status = face
            .job
            .as_ref()
            .filter(|_| chosen != Some(Decision::Exclude))
            .map(Job::title);
        let readout = self
            .island_readout(entry, t)
            .filter(|_| status.is_none() && face.mark != Mark::Failed);

        // In a narrow window the words go first. The right rail already shows them.
        let stage_w = self.stage_w + 2.0 * STAGE_PAD;
        let room = stage_w - STAGE_PAD;
        let glyph_w = if working && bare_w + MARK + 8.0 + 1.0 <= room {
            MARK + 8.0
        } else {
            0.0
        };
        let wordy = stage_w >= MIN_READOUT_STAGE_W;
        let fits = |w: f32| wordy && bare_w + glyph_w + 9.0 + w + READOUT_GAP <= room;
        let status = status.filter(|_| fits(STATUS_W));
        let readout = readout
            .map(|readout| {
                let w = text_width(&readout.text, TEXT, window).max(text_width(
                    readout.heading,
                    SMALL,
                    window,
                ));
                (readout, w)
            })
            .filter(|(_, w)| fits(*w));
        let words_w = readout
            .as_ref()
            .map(|(_, w)| *w)
            .or(status.as_ref().map(|_| STATUS_W));
        let inset = if words_w.is_some() || glyph_w > 0.0 {
            14.0
        } else {
            5.0
        };
        let open_w = bare_w + inset - 5.0 + glyph_w + words_w.map_or(0.0, |w| w + READOUT_GAP);
        let notice_layout = display_notice
            .as_ref()
            .map(|view| measure_notice(view, (stage_w - STAGE_PAD).max(220.0), window));
        let notice_w = notice_layout
            .as_ref()
            .filter(|_| notice_shown)
            .map(|l| l.width);
        let notice_tip = active_notice
            .as_ref()
            .zip(notice_layout.as_ref())
            .filter(|(_, l)| l.clipped || l.persistent)
            .map(|(n, _)| n.text.clone());

        // A layer takes clicks only once it is the one mostly in view, so a pointer that has
        // just arrived cannot press a button that has not appeared yet.
        let shown = Rc::new(Cell::new(false));

        let mark_before = before
            .filter(|b| b.mark != face.mark)
            .map(|b| mark_element(b.mark, t));
        let label_before = before.filter(|b| b.label() != face.label()).map(|b| {
            div()
                .flex_shrink_0()
                .child(clipped(b.label(), STEP_MAX_W, window).0)
                .into_any_element()
        });
        let action_before = before
            .filter(|b| b.action() != face.action())
            .map(|b| div().child(b.action()).into_any_element());
        let resting = div()
            .absolute()
            .inset_0()
            .pl(px(12.))
            .pr(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(crate::ui::ui_px(TEXT))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .child(
                div()
                    .w(px(MARK))
                    .h_full()
                    .mr(px(6.))
                    .flex_shrink_0()
                    .child(fade.between(
                        "island-mark",
                        mark_element(face.mark, t),
                        mark_before,
                        true,
                    )),
            )
            .child(
                // As wide as its words, by the same spring as the pill, so the two keep step.
                div()
                    .h_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(fade.between(
                        "island-label",
                        div().flex_shrink_0().child(label),
                        label_before,
                        false,
                    ))
                    .with_spring("island-label-width", width_spring(label_w), |el, w| {
                        el.w(px(w.max(0.0)))
                    }),
            )
            .when(trailing, |el| {
                el.child(
                    div()
                        .ml(px(7.))
                        .child(thinking_glyph("island-glyph-trailing", MARK, t)),
                )
            })
            .child(
                div()
                    .w(px(action_w))
                    .h_full()
                    .ml(px(9.))
                    .flex_shrink_0()
                    .text_color(t.island_muted)
                    .child(fade.between("island-action", face.action(), action_before, false)),
            )
            .with_spring("island-resting", spring(open || notice_shown), |el, v| {
                el.opacity(1.0 - smoothstep((v * 1.8).min(1.0)))
            });

        let buttons = BUTTONS.map(|(decision, key)| {
            let selected = chosen == Some(decision);
            let suggested = face.mark == Mark::Suggested(decision);
            let tone = decision_color(decision, t);
            let soft = decision_soft_color(decision, t);
            let shown = shown.clone();
            let button = div()
                .id(decision.as_str())
                .h(px(34.))
                .px(px(11.))
                .flex_shrink_0()
                .rounded(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(crate::ui::ui_px(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .map(|el| {
                    if selected {
                        el.bg(soft).text_color(tone)
                    } else if suggested {
                        el.bg(t.island_btn).text_color(tone)
                    } else {
                        el.bg(t.island_btn)
                    }
                })
                .child(decision.label())
                .child(div().text_size(crate::ui::ui_px(SMALL)).opacity(0.6).child(key));
            // While resting, these sit invisibly under the pill and must not take its clicks.
            button.when(open, |el| {
                el.cursor_pointer()
                    .when(!selected, |el| el.hover(move |s| s.bg(t.island_btn_hover)))
                    .tooltip(tooltip(if selected {
                        "Clear this decision".to_string()
                    } else {
                        format!("Mark as {} ({key})", decision_state(decision))
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if !shown.get() {
                            return;
                        }
                        this.focus_handle.focus(window, cx);
                        this.island_pinned = false;
                        // The buttons speak for the paper on screen, even mid-animation.
                        this.row_flash = None;
                        if selected {
                            this.clear_decision(cx);
                        } else {
                            this.decide(decision, cx);
                        }
                    }))
            })
        });
        let stop = working.then(|| {
            let shown = shown.clone();
            div()
                .id("island-stop")
                .h(px(34.))
                .px(px(11.))
                .flex_shrink_0()
                .rounded(px(12.))
                .flex()
                .items_center()
                .bg(t.island_btn)
                .text_size(crate::ui::ui_px(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .child("Stop")
                .when(open, |el| {
                    el.cursor_pointer()
                        .hover(move |s| s.bg(t.island_btn_hover))
                        .tooltip(tooltip("Stop analyzing this paper"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if !shown.get() {
                                return;
                            }
                            this.focus_handle.focus(window, cx);
                            this.cancel_current_paper(cx);
                        }))
                })
        });

        let status = status.map(|status| {
            let words = |title: SharedString, window: &Window| {
                div()
                    .flex_shrink_0()
                    .child(clipped(title, STATUS_W, window).0)
            };
            let status_before = before
                .filter(|b| b.job.as_ref().map(Job::title) != Some(status.clone()))
                .map(|b| {
                    let title = b.job.as_ref().map(Job::title).unwrap_or_default();
                    words(title, window).into_any_element()
                });
            div()
                .w(px(STATUS_W))
                .h_full()
                .mr(px(READOUT_GAP))
                .flex_shrink_0()
                .overflow_hidden()
                .text_size(crate::ui::ui_px(TEXT))
                .font_weight(FontWeight::MEDIUM)
                .child(fade.between("island-status", words(status, window), status_before, false))
        });
        // The result fades in as the work that led to it ends.
        let arrived = before
            .is_some_and(|b| b.job.is_some() && !working)
            .then(|| div().into_any_element());
        let readout = readout.map(|(readout, readout_w)| {
            let shown = shown.clone();
            let words = div()
                .id("island-readout")
                .w(px(readout_w))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .when(open, |el| el.tooltip(tooltip(readout.tip)))
                .when(open && readout.changes_reason, |el| {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if !shown.get() {
                                return;
                            }
                            this.island_pinned = false;
                            this.reason_menu_open = true;
                            this.show_tab(RightTab::Criteria, cx);
                        }))
                })
                .child(
                    div()
                        .text_size(crate::ui::ui_px(SMALL))
                        .line_height(crate::ui::ui_px(13.))
                        .text_color(t.island_muted)
                        .child(readout.heading),
                )
                .child(
                    div()
                        .text_size(crate::ui::ui_px(TEXT))
                        .line_height(crate::ui::ui_px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(readout.tone)
                        .child(readout.text),
                );
            div()
                .h_full()
                .mr(px(READOUT_GAP))
                .flex_shrink_0()
                .child(fade.between("island-readout-fade", words, arrived, false))
        });
        // Beside the status it leads; beside a reason it sits by the button that stops it.
        let glyph = (glyph_w > 0.0).then(|| {
            div()
                .mr(px(8.))
                .flex_shrink_0()
                .child(thinking_glyph("island-glyph-open", MARK, t))
        });
        let (first_glyph, second_glyph) = if readout.is_some() {
            (None, glyph)
        } else {
            (glyph, None)
        };
        let opened = div()
            .absolute()
            .inset_0()
            .pl(px(inset))
            .pr(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .children(first_glyph)
            .children(status)
            .children(readout)
            .children(second_glyph)
            .child(div().flex().gap(px(5.)).children(stop).children(buttons))
            .with_spring("island-open", spring(open), move |el, v| {
                let f = smoothstep(v);
                shown.set(f >= 0.5);
                el.opacity(f)
            });

        let notice_layer = display_notice.zip(notice_layout).map(|(view, layout)| {
            let drain = render_drain_fill("island-drain", &view, now, still, t);
            let content =
                render_notice_row(&view, &layout, notice_shown, "island-notice-action", t, cx);
            div()
                .absolute()
                .inset_0()
                .children(drain)
                .child(content)
                .with_spring("island-notice", spring(notice_shown).from(0.0), |el, v| {
                    el.opacity(smoothstep(((v - 0.35) / 0.65).clamp(0.0, 1.0)))
                })
        });

        let target_w = if let Some(w) = notice_w {
            w
        } else if open {
            open_w
        } else {
            resting_w
        };

        let island = div()
            .id("island")
            .relative()
            .overflow_hidden()
            .occlude()
            .bg(t.island_bg)
            .border(px(BORDER))
            .border_color(t.island_ring)
            .shadow(vec![t.island_shadow()])
            .text_color(t.island_text)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.island_hovered = *hovered;
                this.set_notice_paused(*hovered, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(notice_shown, |el| {
                el.cursor_pointer()
                    .when_some(notice_tip, |el, tip| el.tooltip(tooltip(tip)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.dismiss_notice(cx);
                    }))
            })
            .when(!open && !notice_shown, |el| {
                el.cursor_pointer()
                    .tooltip(crate::ui::command_tooltip(
                        crate::commands::Command::Decide,
                        t,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.island_pinned = true;
                        cx.notify();
                    }))
            })
            .child(resting)
            .child(opened)
            .children(notice_layer)
            .when(
                tutorial_target == Some(crate::tutorial::CoachTarget::DecisionIsland),
                |el| {
                    el.child(crate::tutorial::probe_target(
                        &self.tutorial_targets,
                        crate::tutorial::CoachTarget::DecisionIsland,
                    ))
                },
            )
            // Never re-keyed, so the pill glides from whatever width it has to the next.
            .with_spring("island-width", width_spring(target_w), |el, w| el.w(px(w)))
            .with_spring("island-size", spring(open), |el, v| {
                el.map_element(|el| {
                    el.h(px(RESTING_H + (OPEN_H - RESTING_H) * v))
                        .rounded(px(18.0 - v.clamp(0.0, 1.0)))
                })
            });

        Some(
            div()
                .absolute()
                .bottom(px(20.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(island),
        )
    }

    /// Standalone notice pill shown when a modal or onboarding is open, or no paper is on screen.
    pub fn render_notice_fallback(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let in_overlay = !matches!(self.modal, ActiveModal::None) || self.onboarding.is_some();
        let current = self
            .notice
            .as_ref()
            .filter(|_| in_overlay || self.current().is_none())
            .map(|notice| (NoticeView::from_notice(notice), in_overlay));
        let p = presence("notice-fallback", current, window, cx)?;
        let now = cx.background_executor().now();
        let (ref raw_view, in_overlay) = p.value;
        let view = if p.leaving {
            raw_view.frozen(now)
        } else {
            raw_view.clone()
        };
        let still = cx.reduce_motion();
        let has_close = view.duration.is_none() && view.action.is_none();
        let persistent = view.duration.is_none();
        let drain = render_drain_fill("fallback-drain", &view, now, still, t);
        let tip = persistent.then(|| view.text.clone());

        let pill = div()
            .id("notice-fallback")
            .relative()
            .h(px(RESTING_H))
            .max_w(px(560.))
            .rounded_full()
            .overflow_hidden()
            .occlude()
            .bg(t.island_bg)
            .border(px(BORDER))
            .border_color(t.island_ring)
            .shadow(vec![t.island_shadow()])
            .text_color(t.island_text)
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_notice_paused(*hovered, cx);
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(tip, |el, tip| el.tooltip(tooltip(tip)))
            .on_click(cx.listener(|this, _, _, cx| this.dismiss_notice(cx)))
            .children(drain)
            .child(
                div()
                    .relative()
                    .h_full()
                    .pl(px(12.))
                    .pr(px(if view.action.is_some() {
                        5.
                    } else if has_close {
                        6.
                    } else {
                        14.
                    }))
                    .flex()
                    .items_center()
                    .text_size(crate::ui::ui_px(TEXT))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .mr(px(NOTICE_ICON_GAP))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .child(notice_icon(&view.text, view.action, persistent, t)),
                    )
                    .child(div().min_w_0().truncate().child(view.text.clone()))
                    .when_some(view.action, |el, action| {
                        let btn_bg = solid_over(t.island_btn, t.island_bg);
                        let btn_hover = solid_over(t.island_btn_hover, t.island_bg);
                        el.child(
                            div()
                                .id("notice-action")
                                .ml(px(NOTICE_GAP))
                                .h(px(NOTICE_BTN_H))
                                .px(px(NOTICE_BTN_PX))
                                .flex_shrink_0()
                                .rounded_full()
                                .flex()
                                .items_center()
                                .bg(btn_bg)
                                .text_size(crate::ui::ui_px(TEXT))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.island_text)
                                .cursor_pointer()
                                .hover(move |s| s.bg(btn_hover))
                                .child(action.label())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.clear_notice_for_action(cx);
                                    this.run_notice_action(action, window, cx);
                                })),
                        )
                    })
                    .when(has_close, |el| {
                        el.child(
                            div()
                                .ml(px(8.))
                                .size(px(NOTICE_CLOSE_W))
                                .flex_shrink_0()
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |s| s.bg(t.island_btn))
                                .child(icon(IconName::Close, 12., t.island_muted)),
                        )
                    }),
            );

        Some(
            div()
                .absolute()
                .bottom(px(if in_overlay { 16. } else { 20. }))
                .left_0()
                .right_0()
                .px(px(STAGE_PAD))
                .flex()
                .justify_center()
                .child(p.apply(pill)),
        )
    }
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) fn island_test_state(
        &self,
        t: Palette,
    ) -> Option<(String, &'static str, Option<(String, String)>)> {
        let entry = self.current()?;
        let face = Face::of(entry, self.ai_hidden_for(&entry.paper.id));
        let readout = self
            .island_readout(entry, t)
            .map(|r| (r.heading.to_string(), r.text));
        Some((face.label().to_string(), face.action(), readout))
    }
}

#[cfg(test)]
mod tests {
    use super::short_title;

    #[test]
    fn island_titles_drop_detail_and_stay_short() {
        assert_eq!(
            short_title("Adolescent population (12–17)"),
            "Adolescent population"
        );
        assert_eq!(
            short_title("Randomized or quasi-randomized design"),
            "Randomized or quasi-randomized…"
        );
    }
}
