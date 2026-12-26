//! Two-finger horizontal swipe between dual-screening lenses (`Both`, Screener 1, Screener 2)
//! inside the right rail. Instant commit keeps state continuous: the pill and pages never sit
//! between screeners, and `pos = (lens.index() - offset_x / tray_w).clamp(0, 2)` is continuous
//! across a commit.

use std::time::Instant;

use gpui::{
    AnyElement, Context, DispatchPhase, HitboxBehavior, IntoElement, ScrollEvent, Styled, Task,
    TouchPhase, Window, canvas, px,
};
use locus_core::DualViewLens;

use crate::app::{LensMove, LocusApp};
use crate::modals::ActiveModal;
use crate::swipe::{
    EDGE_GIVE, EDGE_MAX, LIFT_FALLBACK, RAIL_AXIS, SWIPE_REST, ScrollAxis, WHEEL_SETTLE, lock_axis,
    step_home,
};

/// Distance the fingers must drag sideways to commit a lens change at every tray width.
pub(crate) const COMMIT_PX: f32 = 132.0;
/// Shorter flick distance that also commits when `last_dx` is still moving in the same direction.
pub(crate) const FLICK_PX: f32 = 58.0;
const FLICK_SPEED: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LensSwipePhase {
    Dragging,
    Released,
}

pub struct LensSwipe {
    pub offset_x: f32,
    travel: f32,
    velocity: f32,
    pub phase: LensSwipePhase,
    axis: ScrollAxis,
    accum_x: f32,
    accum_y: f32,
    last_dx: f32,
    last_at: Instant,
    stepped_at: Instant,
    phased: bool,
    pub from: Option<DualViewLens>,
    settle: Option<Task<()>>,
}

/// Continuous pill position in `[0.0, 2.0]` matching `Both` (0), Screener 1 (1), Screener 2 (2).
pub(crate) fn lens_pos(lens: DualViewLens, offset_x: f32, tray_w: f32) -> f32 {
    (lens.index() as f32 - offset_x / tray_w.max(1.0)).clamp(0.0, 2.0)
}

/// Transparent capture-phase scroll listener layered behind Row 2 or the Chat/Criteria scroll area.
pub(crate) fn lens_swipe_capture(cx: &Context<LocusApp>) -> AnyElement {
    let view = cx.entity().downgrade();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_bounds, hitbox, window, _cx| {
            let view = view.clone();
            window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                    let consumed = view
                        .update(cx, |this, cx| this.on_lens_swipe(ev, cx))
                        .unwrap_or(false);
                    if consumed {
                        cx.stop_propagation();
                    }
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

impl LocusApp {
    /// Current continuous lens position for the Row 2 gliding pill and mark color swap.
    pub(crate) fn lens_pos(&self) -> f32 {
        let offset = self.lens_swipe.as_ref().map_or(0.0, |s| s.offset_x);
        lens_pos(self.dual_lens, offset, self.tray_w)
    }

    /// The lens beside the active one during a drag or settle, and which side (`-1` left, `+1` right).
    pub(crate) fn lens_swipe_beside(&self) -> Option<(DualViewLens, i8)> {
        let swipe = self.lens_swipe.as_ref()?;
        if swipe.offset_x == 0.0 {
            return None;
        }
        let dir: i8 = if swipe.offset_x < 0.0 { 1 } else { -1 };
        let neighbor = swipe
            .from
            .filter(|&f| {
                let cmp = f.index().cmp(&self.dual_lens.index());
                (dir > 0 && cmp.is_gt()) || (dir < 0 && cmp.is_lt())
            })
            .or_else(|| self.dual_lens.step(dir))?;
        Some((neighbor, dir))
    }

    /// The pages have left rest. A vertical or undecided scroll also holds a `LensSwipe`, at 0.
    pub(crate) fn lens_in_motion(&self) -> bool {
        self.lens_swipe.as_ref().is_some_and(|s| s.offset_x != 0.0)
    }

    /// The entrance has been seen. Its wrapper unmounts while the pages move and would replay it.
    pub(crate) fn drop_lens_entrance(&mut self) {
        self.lens_enter.from = 0.0;
        self.lens_enter.fade = 0.0;
    }

    pub(crate) fn clear_lens_swipe(&mut self) {
        self.lens_swipe = None;
    }

    pub fn on_lens_swipe(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        if !self.lens_row_visible_live()
            || self.swipe.is_some()
            || self.resize_drag.is_some()
            || self.paper_drag.is_some()
            || self.project_drag.is_some()
            || !matches!(self.modal, ActiveModal::None)
            || self.onboarding.is_some()
        {
            return false;
        }

        let delta = ev.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let now = cx.background_executor().now();
        let starting = ev.touch_phase == TouchPhase::Started;
        let ending = matches!(ev.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);

        // Post-release momentum absorption keeps the list from scrolling or re-triggering a swipe.
        if let Some(swipe) = &mut self.lens_swipe
            && swipe.phase == LensSwipePhase::Released
        {
            if starting && dy != 0.0 && dy.abs() >= dx.abs() {
                self.lens_swipe = None;
            } else {
                let returning = swipe.offset_x != 0.0;
                let vertical_drift = returning && dx.abs() <= dy.abs();
                let gliding = vertical_drift
                    || (!starting && now.duration_since(swipe.last_at) <= SWIPE_REST);
                if gliding {
                    swipe.last_at = now;
                    return true;
                }
                if !returning && ending {
                    return false;
                }
            }
        }

        // Once locked vertical, stay vertical until the gesture ends.
        if let Some(swipe) = &self.lens_swipe
            && swipe.phase == LensSwipePhase::Dragging
            && swipe.axis == ScrollAxis::Vertical
        {
            let wheel_expired = !swipe.phased && now.duration_since(swipe.last_at) > WHEEL_SETTLE;
            if ending {
                self.lens_swipe = None;
                return false;
            }
            if !starting && !wheel_expired {
                if let Some(swipe) = &mut self.lens_swipe {
                    swipe.last_at = now;
                }
                return false;
            }
            self.lens_swipe = None;
        }

        if ending {
            let was_horizontal = self.lens_swipe.as_ref().is_some_and(|s| {
                s.phase == LensSwipePhase::Dragging && s.axis == ScrollAxis::Horizontal
            });
            if was_horizontal {
                self.release_lens_swipe(cx);
                return true;
            }
            if self
                .lens_swipe
                .as_ref()
                .is_some_and(|s| s.phase == LensSwipePhase::Dragging && s.offset_x == 0.0)
            {
                self.lens_swipe = None;
            }
            return false;
        }

        let is_dragging = self
            .lens_swipe
            .as_ref()
            .is_some_and(|s| s.phase == LensSwipePhase::Dragging);
        if !is_dragging {
            let caught = self.lens_swipe.take().filter(|s| s.offset_x != 0.0);
            let carried = caught.as_ref().map_or(0.0, |s| s.offset_x);
            let initial_axis = if carried != 0.0 {
                ScrollAxis::Horizontal
            } else {
                ScrollAxis::Pending
            };
            self.lens_swipe = Some(LensSwipe {
                offset_x: carried,
                travel: carried,
                velocity: 0.0,
                phase: LensSwipePhase::Dragging,
                axis: initial_axis,
                accum_x: 0.0,
                accum_y: 0.0,
                last_dx: 0.0,
                last_at: now,
                stepped_at: now,
                phased: starting,
                from: caught.and_then(|s| s.from),
                settle: None,
            });
            if carried != 0.0 {
                cx.notify();
            }
        }

        let mut effective_dx = dx;
        {
            let Some(swipe) = &mut self.lens_swipe else {
                return false;
            };
            swipe.last_at = now;
            match swipe.axis {
                ScrollAxis::Horizontal => {}
                ScrollAxis::Vertical => return false,
                ScrollAxis::Pending => {
                    if dx == 0.0 && dy == 0.0 {
                        return false;
                    }
                    if dx == 0.0 && dy != 0.0 && swipe.accum_x == 0.0 {
                        swipe.axis = ScrollAxis::Vertical;
                        return false;
                    }
                    if swipe.phased
                        && starting
                        && dy != 0.0
                        && dy.abs() >= dx.abs()
                        && swipe.accum_x == 0.0
                    {
                        swipe.axis = ScrollAxis::Vertical;
                        return false;
                    }
                    swipe.accum_x += dx;
                    swipe.accum_y += dy;
                    let ax = swipe.accum_x.abs();
                    let ay = swipe.accum_y.abs();
                    match lock_axis(ax, ay, &RAIL_AXIS) {
                        ScrollAxis::Horizontal => {
                            swipe.axis = ScrollAxis::Horizontal;
                            effective_dx = swipe.accum_x;
                        }
                        ScrollAxis::Vertical => {
                            swipe.axis = ScrollAxis::Vertical;
                            return false;
                        }
                        ScrollAxis::Pending => return true,
                    }
                }
            }
        }
        if effective_dx == 0.0 {
            return true;
        }

        let width = self.tray_w.max(1.0);
        let travel = {
            let Some(swipe) = &self.lens_swipe else {
                return true;
            };
            (swipe.travel + effective_dx).clamp(-width, width)
        };
        let dir: i8 = if travel < 0.0 { 1 } else { -1 };
        let neighbor = self.dual_lens.step(dir);
        let Some(swipe) = &mut self.lens_swipe else {
            return true;
        };
        swipe.travel = travel;
        swipe.last_dx = effective_dx;
        swipe.last_at = now;
        swipe.offset_x = if neighbor.is_some() {
            travel
        } else {
            (travel * EDGE_GIVE).clamp(-EDGE_MAX, EDGE_MAX)
        };
        swipe.from = neighbor;
        self.lens_enter.from = 0.0;
        self.lens_enter.fade = 0.0;
        let wait = if swipe.phased {
            LIFT_FALLBACK
        } else {
            WHEEL_SETTLE
        };
        swipe.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.release_lens_swipe(cx));
        }));
        cx.notify();
        true
    }

    pub(crate) fn release_lens_swipe(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self
            .lens_swipe
            .as_ref()
            .is_some_and(|s| s.phase == LensSwipePhase::Dragging && s.axis != ScrollAxis::Horizontal)
        {
            self.lens_swipe = None;
            return;
        }
        let width = self.tray_w.max(1.0);
        let commit_target = {
            let Some(swipe) = self
                .lens_swipe
                .as_mut()
                .filter(|s| s.phase == LensSwipePhase::Dragging)
            else {
                return;
            };
            let dist = swipe.offset_x.abs();
            let flicked = dist >= FLICK_PX
                && swipe.last_dx.abs() >= FLICK_SPEED
                && swipe.last_dx.signum() == swipe.offset_x.signum();
            swipe.stepped_at = now;
            swipe.velocity = (swipe.last_dx * 60.0).clamp(-2400.0, 2400.0);
            swipe.phase = LensSwipePhase::Released;
            let dir: i8 = if swipe.offset_x < 0.0 { 1 } else { -1 };
            (dist >= COMMIT_PX || flicked)
                .then(|| self.dual_lens.step(dir).map(|next| (dir, next)))
                .flatten()
        };

        if let Some((dir, next)) = commit_target {
            let old = self.dual_lens;
            self.set_lens(next, LensMove::Swipe, cx);
            if let Some(swipe) = &mut self.lens_swipe {
                swipe.offset_x += f32::from(dir) * width;
                swipe.travel = swipe.offset_x;
                swipe.from = Some(old);
            }
        }
        cx.notify();
    }

    pub fn advance_lens_swipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let still = cx.reduce_motion();
        let Some(swipe) = self
            .lens_swipe
            .as_mut()
            .filter(|s| s.phase == LensSwipePhase::Released)
        else {
            return;
        };
        if swipe.offset_x != 0.0 {
            if still {
                swipe.offset_x = 0.0;
                swipe.velocity = 0.0;
            } else {
                let elapsed = now.duration_since(swipe.stepped_at).as_secs_f32();
                let (pos, vel) = step_home(swipe.offset_x, swipe.velocity, 0.0, elapsed);
                swipe.offset_x = pos;
                swipe.velocity = vel;
                if pos != 0.0 {
                    window.request_animation_frame();
                }
            }
        }
        swipe.stepped_at = now;
        if swipe.offset_x == 0.0 {
            swipe.from = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swipe::SIDEBAR_AXIS;

    #[test]
    fn lock_axis_preserves_sidebar_and_closes_rail_diagonal_hole() {
        // Sidebar unchanged: (5, 4.5) is pending, (3, 1.0) is horizontal, (1.0, 3.0) is vertical.
        assert_eq!(lock_axis(5.0, 4.5, &SIDEBAR_AXIS), ScrollAxis::Pending);
        assert_eq!(lock_axis(3.0, 1.0, &SIDEBAR_AXIS), ScrollAxis::Horizontal);
        assert_eq!(lock_axis(1.0, 3.0, &SIDEBAR_AXIS), ScrollAxis::Vertical);

        // Rail: stricter ratio/min, and give_up = 6.0 closes the steady diagonal hole.
        assert_eq!(lock_axis(5.0, 4.5, &RAIL_AXIS), ScrollAxis::Pending);
        assert_eq!(lock_axis(7.0, 6.0, &RAIL_AXIS), ScrollAxis::Vertical);
        assert_eq!(lock_axis(5.0, 2.0, &RAIL_AXIS), ScrollAxis::Horizontal);
        assert_eq!(lock_axis(2.5, 1.0, &RAIL_AXIS), ScrollAxis::Pending);
    }

    #[test]
    fn lens_pos_is_continuous_across_commit() {
        let tray_w = 372.0;
        let drag_offset = -150.0;
        let before = lens_pos(DualViewLens::Both, drag_offset, tray_w);
        let after = lens_pos(DualViewLens::Primary, drag_offset + tray_w, tray_w);
        assert!((before - after).abs() < 1e-5);

        let drag_right = 150.0;
        let before_back = lens_pos(DualViewLens::Secondary, drag_right, tray_w);
        let after_back = lens_pos(DualViewLens::Primary, drag_right - tray_w, tray_w);
        assert!((before_back - after_back).abs() < 1e-5);
    }
}
