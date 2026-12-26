//! Dragging a row of the project switcher to reorder projects. The other rows make room under
//! the held one.

use gpui::{
    Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Styled, Window, deferred, div, point, px,
};

use crate::app::LocusApp;

pub const PROJECT_ROW_H: f32 = 32.0;
/// A press that moves this far up or down is a drag and no longer a click.
const DRAG_START: f32 = 5.0;
/// Holding a row this close to the list's top or bottom scrolls it.
const SCROLL_EDGE: f32 = 20.0;
const SCROLL_STEP: f32 = 4.0;

/// A project row being pressed or dragged.
pub struct ProjectDrag {
    project_id: String,
    origin: Point<Pixels>,
    cursor: Point<Pixels>,
    /// How far down the row it was taken hold of.
    grab: f32,
    moved: bool,
}

/// Where the dragged row is drawn and where it would land.
#[derive(Clone, Copy, Debug)]
pub struct HeldProject {
    pub from: usize,
    pub to: usize,
    /// Its top in the list's unscrolled coordinates.
    pub top: f32,
}

impl LocusApp {
    /// The top of the first row on screen, wherever the list is scrolled to.
    fn project_rows_top(&self) -> f32 {
        let list = &self.project_list_scroll;
        f32::from(list.bounds().origin.y + list.offset().y)
    }

    pub fn press_project(&mut self, id: &str, at: Point<Pixels>) {
        if self.projects.len() < 2 {
            return;
        }
        let Some(from) = self.projects.iter().position(|p| p.id == id) else {
            return;
        };
        self.project_drag = Some(ProjectDrag {
            project_id: id.to_string(),
            origin: at,
            cursor: at,
            grab: f32::from(at.y) - self.project_rows_top() - from as f32 * PROJECT_ROW_H,
            moved: false,
        });
    }

    pub fn drag_project(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.project_drag else {
            return;
        };
        // A release that never arrived must not reorder anything.
        if ev.pressed_button != Some(MouseButton::Left) {
            self.project_drag = None;
            cx.notify();
            return;
        }
        let starting = !drag.moved && f32::from(ev.position.y - drag.origin.y).abs() >= DRAG_START;
        drag.cursor = ev.position;
        drag.moved |= starting;
        if starting {
            // Keys the rows' springs, so none starts where the last drag left it.
            self.project_drag_serial += 1;
        }
        if self.project_drag.as_ref().is_some_and(|d| d.moved) {
            cx.notify();
        }
    }

    /// The button came up. A press that never became a drag is left to the row's click.
    pub fn drop_project(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(drag) = &mut self.project_drag {
            drag.cursor = at;
        }
        let held = self.held_project();
        let Some(drag) = self.project_drag.take() else {
            return;
        };
        if let Some(held) = held {
            self.reorder_project(&drag.project_id, held.to, cx);
            cx.notify();
        }
    }

    pub fn held_project(&self) -> Option<HeldProject> {
        let drag = self.project_drag.as_ref().filter(|d| d.moved)?;
        let from = self.projects.iter().position(|p| p.id == drag.project_id)?;
        let last = (self.projects.len() - 1) as f32 * PROJECT_ROW_H;
        let top = (f32::from(drag.cursor.y) - self.project_rows_top() - drag.grab).clamp(0.0, last);
        let to = (top / PROJECT_ROW_H).round() as usize;
        Some(HeldProject { from, to, top })
    }

    /// Run before each frame: forget a drag whose menu has closed, and scroll a long list
    /// while a row is held at its edge.
    pub fn advance_project_drag(&mut self, window: &mut Window) {
        let list = &self.project_list_scroll;
        if !self.project_menu_open {
            self.project_drag = None;
            // The menu opens at the top again.
            list.set_offset(Point::default());
            return;
        }
        let Some(drag) = self.project_drag.as_ref().filter(|d| d.moved) else {
            return;
        };
        let (view, offset) = (list.bounds(), list.offset());
        let step = if drag.cursor.y < view.top() + px(SCROLL_EDGE) {
            SCROLL_STEP
        } else if drag.cursor.y > view.bottom() - px(SCROLL_EDGE) {
            -SCROLL_STEP
        } else {
            return;
        };
        let y = (offset.y + px(step)).clamp(-list.max_offset().y, px(0.));
        if y != offset.y {
            list.set_offset(point(offset.x, y));
            window.request_animation_frame();
        }
    }

    /// While a row is being dragged, this owns the pointer wherever it goes.
    pub fn render_project_drag(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.project_drag.as_ref().filter(|d| d.moved)?;
        let release = |this: &mut Self, ev: &MouseUpEvent, cx: &mut Context<Self>| {
            this.drop_project(ev.position, cx);
        };
        let layer = div()
            .id("project-drag")
            .absolute()
            .inset_0()
            .block_mouse_except_scroll()
            .cursor(CursorStyle::ClosedHand)
            .on_mouse_move(cx.listener(|this, ev, _, cx| this.drag_project(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, ev, _, cx| release(this, ev, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, ev, _, cx| release(this, ev, cx)),
            );
        // Above the menu, which is deferred too.
        Some(deferred(layer).with_priority(2))
    }
}
