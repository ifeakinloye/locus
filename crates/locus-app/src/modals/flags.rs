use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, AppContext, Bounds, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, ScrollHandle, SharedString, SpringAnimation, SpringConfig,
    StatefulInteractiveElement, Styled, Subscription, Window, anchored, deferred, div, point, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_kit_assets::IconName;
use locus_core::{Flag, FlagPolarity, parse_flag_keywords};

use crate::app::LocusApp;
use crate::theme::Palette;
use crate::ui::{
    ButtonKind, button, confirm_in, dot, drop_in, icon, icon_button, text_field, tooltip,
};

use super::ActiveModal;

const BUCKET_ORDER: [FlagPolarity; 3] = [
    FlagPolarity::Positive,
    FlagPolarity::Negative,
    FlagPolarity::Neutral,
];

const DRAG_THRESHOLD_PX: f32 = 7.5;

#[derive(Clone, Debug)]
struct FlagUndo {
    label: String,
    action: FlagUndoAction,
}

#[derive(Clone, Debug)]
enum FlagUndoAction {
    RestoreDeleted(Vec<Flag>),
    RemoveAdded(Vec<String>),
    RestorePolarity(Vec<(String, FlagPolarity)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DraggedFlagItem {
    id: String,
    label: String,
    polarity: FlagPolarity,
}

#[derive(Clone, Debug)]
struct FlagDragState {
    /// Grabbed item first, followed by any other selected items in order.
    items: Vec<DraggedFlagItem>,
    source_polarity: FlagPolarity,
    primary_id: String,
    origin: Point<Pixels>,
    cursor: Point<Pixels>,
    prev_x: f32,
    velocity_x: f32,
    active: bool,
    shift_on_press: bool,
    hovered_bucket: Option<FlagPolarity>,
}

impl FlagDragState {
    fn ids(&self) -> Vec<String> {
        self.items.iter().map(|item| item.id.clone()).collect()
    }

    fn contains_id(&self, id: &str) -> bool {
        self.items.iter().any(|item| item.id == id)
    }

    fn has_movable_to(&self, polarity: FlagPolarity) -> bool {
        self.items.iter().any(|item| item.polarity != polarity)
    }
}

pub struct FlagsForm {
    new_flag: Entity<InputState>,
    new_polarity: FlagPolarity,
    selected_ids: HashSet<String>,
    last_selected: Option<(FlagPolarity, String)>,
    dragging: Option<FlagDragState>,
    pub(super) scroll: ScrollHandle,
    #[allow(clippy::type_complexity)]
    bucket_bounds: Rc<RefCell<Vec<(FlagPolarity, Bounds<Pixels>)>>>,
    undo_stack: Vec<FlagUndo>,
    status: Option<String>,
    pub(super) clearing: Option<FlagPolarity>,
    _new_flag_events: Subscription,
}

impl FlagsForm {
    pub fn new(focus_input: bool, window: &mut Window, cx: &mut Context<LocusApp>) -> Self {
        let new_flag = cx.new(|cx| InputState::new(window, cx).placeholder("Add keywords…"));
        if focus_input {
            new_flag.update(cx, |input, cx| input.focus(window, cx));
        }
        let events = cx.subscribe_in(
            &new_flag,
            window,
            |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add_typed_flag(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        Self {
            new_flag,
            new_polarity: FlagPolarity::Neutral,
            selected_ids: HashSet::new(),
            last_selected: None,
            dragging: None,
            scroll: ScrollHandle::new(),
            bucket_bounds: Rc::new(RefCell::new(Vec::new())),
            undo_stack: Vec::new(),
            status: None,
            clearing: None,
            _new_flag_events: events,
        }
    }

    pub(super) fn focus_input(&self, window: &mut Window, cx: &mut Context<LocusApp>) {
        self.new_flag
            .update(cx, |input, cx| input.focus(window, cx));
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    pub(super) fn cancel_drag(&mut self) {
        self.dragging = None;
    }

    fn bucket_at(&self, position: Point<Pixels>) -> Option<FlagPolarity> {
        let viewport = self.scroll.bounds();
        if viewport.size.width > px(0.)
            && viewport.size.height > px(0.)
            && !viewport.contains(&position)
        {
            return None;
        }
        self.bucket_bounds
            .borrow()
            .iter()
            .find_map(|&(polarity, bounds)| bounds.contains(&position).then_some(polarity))
    }

    pub fn sync_rows(&mut self, flags: &[Flag], _window: &mut Window, _cx: &mut Context<LocusApp>) {
        let valid: HashSet<&str> = flags.iter().map(|f| f.id.as_str()).collect();
        self.selected_ids.retain(|id| valid.contains(id.as_str()));
        if self
            .last_selected
            .as_ref()
            .is_some_and(|(_, id)| !valid.contains(id.as_str()))
        {
            self.last_selected = None;
        }
        if let Some(drag) = &mut self.dragging {
            drag.items.retain(|item| valid.contains(item.id.as_str()));
            if drag.items.is_empty() {
                self.dragging = None;
            }
        }
    }
}

pub fn polarity_label(polarity: FlagPolarity) -> &'static str {
    match polarity {
        FlagPolarity::Positive => "Include",
        FlagPolarity::Negative => "Exclude",
        FlagPolarity::Neutral => "Neutral",
    }
}

fn polarity_tone(polarity: FlagPolarity, t: Palette) -> (Hsla, Hsla) {
    match polarity {
        FlagPolarity::Positive => (t.green, t.green_soft),
        FlagPolarity::Negative => (t.red, t.red_soft),
        FlagPolarity::Neutral => (
            t.blue,
            Hsla {
                a: if t.is_dark { 0.17 } else { 0.10 },
                ..t.blue
            },
        ),
    }
}

fn flag_chip_label(flag: &Flag) -> String {
    if flag.terms.len() > 1 {
        flag.terms.join(", ")
    } else {
        flag.name.clone()
    }
}

fn build_drag_items(
    flags: &[Flag],
    selected_ids: &HashSet<String>,
    primary_id: &str,
    primary_label: String,
    primary_polarity: FlagPolarity,
) -> Vec<DraggedFlagItem> {
    let mut items = vec![DraggedFlagItem {
        id: primary_id.to_string(),
        label: primary_label,
        polarity: primary_polarity,
    }];
    if selected_ids.contains(primary_id) {
        for flag in flags {
            if flag.id != primary_id && selected_ids.contains(&flag.id) {
                items.push(DraggedFlagItem {
                    id: flag.id.clone(),
                    label: flag_chip_label(flag),
                    polarity: flag.polarity,
                });
            }
        }
    }
    items
}

fn keyword_count_label(count: usize, verb: &str) -> String {
    let noun = if count == 1 { "keyword" } else { "keywords" };
    format!("{verb} {count} {noun}")
}

fn contiguous_range_ids(bucket_ids: &[String], anchor_id: &str, target_id: &str) -> Vec<String> {
    let Some(a) = bucket_ids.iter().position(|id| id == anchor_id) else {
        return vec![target_id.to_string()];
    };
    let Some(b) = bucket_ids.iter().position(|id| id == target_id) else {
        return vec![target_id.to_string()];
    };
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    bucket_ids[start..=end].to_vec()
}

fn smooth_velocity_x(prev_velocity: f32, dx: f32) -> f32 {
    (prev_velocity * 0.55 + dx * 0.45).clamp(-32.0, 32.0)
}

/// Tight deck-edge offsets `(dx, dy)` behind the lead pill, swinging gently with drag velocity
/// so multiple selected keywords read as one cohesive hooked bundle.
fn drag_stack_offsets(velocity_x: f32) -> [(f32, f32); 2] {
    [
        ((-velocity_x * 0.14).clamp(-4.0, 4.0), 4.0),
        ((-velocity_x * 0.28).clamp(-7.0, 7.0), 8.0),
    ]
}

const POLARITY_SEGMENT_W: f32 = 62.0;

fn polarity_segments(
    owner: &str,
    chosen: FlagPolarity,
    t: Palette,
    cx: &mut Context<LocusApp>,
    choose: impl Fn(&mut LocusApp, FlagPolarity, &mut Context<LocusApp>) + Clone + 'static,
) -> gpui::Div {
    let chosen_idx = BUCKET_ORDER.iter().position(|&p| p == chosen).unwrap_or(0);
    let target_x = 2.0 + chosen_idx as f32 * POLARITY_SEGMENT_W;
    let spring = SpringConfig::new(520.0, 36.0, 1.0);
    let pill = div()
        .absolute()
        .top(px(2.))
        .h(px(24.))
        .w(px(POLARITY_SEGMENT_W))
        .rounded(px(6.))
        .bg(if t.is_dark {
            t.island_btn_hover
        } else {
            t.card_bg
        })
        .shadow(vec![t.card_shadow()])
        .with_spring(
            SharedString::from(format!("polarity-pill-x-{owner}")),
            SpringAnimation::new(spring).to(target_x),
            |el, x| el.left(px(x)),
        );
    div()
        .relative()
        .p(px(2.))
        .rounded(px(8.))
        .bg(t.hover_fill)
        .flex()
        .flex_shrink_0()
        .child(pill)
        .children(BUCKET_ORDER.map(|polarity| {
            let choose = choose.clone();
            let active = chosen == polarity;
            let (tone, _) = polarity_tone(polarity, t);
            let id = SharedString::from(format!("{}-{owner}", polarity.as_str()));
            div()
                .id(id)
                .relative()
                .w(px(POLARITY_SEGMENT_W))
                .h(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(crate::ui::ui_px(12.))
                .text_color(if active { tone } else { t.text_secondary })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.text_color(t.text)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| choose(this, polarity, cx)))
                .child(polarity_label(polarity))
        }))
}

/// One line of the keyword guide. Words are separate flex items so the line wraps at any width
/// and the example pill stays in the flow of the sentence.
fn guide_line(text: &'static str, example: Option<&'static str>, t: Palette) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(3.))
        .gap_y(px(2.))
        .children(text.split_whitespace().map(|word| div().child(word)))
        .when_some(example, |el, example| {
            el.child(
                div()
                    .px(px(5.))
                    .rounded(px(4.))
                    .bg(t.selected_fill)
                    .child(example),
            )
        })
}

/// How typed or pasted text becomes keywords, following `parse_flag_keywords`.
fn keyword_guide(t: Palette) -> gpui::Div {
    div()
        .mt_auto()
        .px(px(12.))
        .py(px(10.))
        .rounded(px(10.))
        .bg(t.hover_fill)
        .flex()
        .flex_col()
        .gap(px(3.))
        .text_size(crate::ui::ui_px(12.))
        .line_height(crate::ui::ui_px(17.))
        .text_color(t.text_secondary)
        .child(
            div()
                .text_size(crate::ui::ui_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child("How to add keywords"),
        )
        .child(guide_line(
            "Separate words with spaces, commas, semicolons or new lines.",
            Some("pediatric adolescent youth"),
            t,
        ))
        .child(guide_line(
            "Keep a phrase together with quotation marks.",
            Some("\"randomized controlled trial\""),
            t,
        ))
        .child(guide_line(
            "Paste a list from a protocol or spreadsheet. Locus skips duplicates.",
            None,
            t,
        ))
}

impl LocusApp {
    pub fn choose_new_flag_polarity(&mut self, polarity: FlagPolarity, cx: &mut Context<Self>) {
        if let ActiveModal::Project(state) = &mut self.modal {
            state.flags.new_polarity = polarity;
        }
        cx.notify();
    }

    fn add_typed_flag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (ActiveModal::Project(state), Some(ws)) = (&self.modal, &self.workspace) else {
            return;
        };
        let input = state.flags.new_flag.clone();
        let polarity = state.flags.new_polarity;
        let project_id = ws.project.id.clone();
        let raw = input.read(cx).value().to_string();
        let keywords = parse_flag_keywords(&raw);
        if keywords.is_empty() {
            return;
        }
        let result = self
            .store
            .add_keyword_flags(&project_id, polarity, &keywords);
        let Some((added, skipped)) = self.saved(result, cx) else {
            return;
        };
        let added_count = added.len();
        if let Some(ws) = &mut self.workspace {
            ws.flags.extend(added);
        }
        let status = match (added_count, skipped) {
            (0, s) if s > 0 => Some(format!(
                "Skipped {s} duplicate{}",
                if s == 1 { "" } else { "s" }
            )),
            (a, 0) => Some(format!(
                "{} in {}",
                keyword_count_label(a, "Added"),
                polarity_label(polarity)
            )),
            (a, s) => Some(format!(
                "Added {a}, skipped {s} duplicate{}",
                if s == 1 { "" } else { "s" }
            )),
        };
        if let ActiveModal::Project(state) = &mut self.modal {
            state.flags.status = status;
        }
        input.update(cx, |input, cx| input.set_value("", window, cx));
        if added_count > 0 {
            self.rescan_flags(cx);
        }
        cx.notify();
    }

    fn delete_single_flag(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(flag) = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.flags.iter().find(|f| f.id == id).cloned())
        else {
            return;
        };
        let label = flag_chip_label(&flag);
        self.delete_flag(id, cx);
        if self
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.flags.iter().any(|f| f.id == id))
        {
            return;
        }
        if let ActiveModal::Project(state) = &mut self.modal {
            state.flags.selected_ids.remove(id);
            if state
                .flags
                .last_selected
                .as_ref()
                .is_some_and(|(_, last)| last == id)
            {
                state.flags.last_selected = None;
            }
            state.flags.undo_stack.push(FlagUndo {
                label: format!("Removed \"{label}\""),
                action: FlagUndoAction::RestoreDeleted(vec![flag]),
            });
            state.flags.status = Some(format!("Removed \"{label}\""));
        }
        cx.notify();
    }

    pub(crate) fn merge_flags(
        &mut self,
        set: locus_core::transfer::FlagSet,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let result = self.store.import_flags(&ws.project.id, set);
        let Some(added) = self.saved(result, cx) else {
            return;
        };
        let label = if added.is_empty() {
            "No new keywords".into()
        } else {
            keyword_count_label(added.len(), "Added")
        };
        if let ActiveModal::Project(state) = &mut self.modal
            && state.tab == super::ProjectTab::Flags
        {
            state.flags.status = Some(label.clone());
            if !added.is_empty() {
                state.flags.undo_stack.push(FlagUndo {
                    label,
                    action: FlagUndoAction::RemoveAdded(
                        added.iter().map(|f| f.id.clone()).collect(),
                    ),
                });
            }
        } else {
            self.notice(label, cx);
        }
        if !added.is_empty()
            && let Some(ws) = &mut self.workspace
        {
            ws.flags.extend(added);
            self.rescan_flags(cx);
        }
        cx.notify();
    }

    fn delete_selected_flags(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = match &self.modal {
            ActiveModal::Project(state) => state.flags.selected_ids.iter().cloned().collect(),
            _ => return,
        };
        self.remove_flag_ids(ids, cx);
    }

    fn remove_flag_ids(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let removed: Vec<Flag> = self
            .workspace
            .as_ref()
            .map(|ws| {
                ws.flags
                    .iter()
                    .filter(|f| ids.contains(&f.id))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if removed.is_empty() {
            return;
        }
        let removed_ids: Vec<String> = removed.iter().map(|f| f.id.clone()).collect();
        let result = self.store.delete_flags(&removed_ids);
        if self.saved(result, cx).is_none() {
            return;
        }
        let id_set: HashSet<&str> = removed_ids.iter().map(String::as_str).collect();
        if let Some(ws) = &mut self.workspace {
            ws.flags.retain(|f| !id_set.contains(f.id.as_str()));
        }
        let count = removed.len();
        if let ActiveModal::Project(state) = &mut self.modal {
            state.flags.selected_ids.clear();
            state.flags.last_selected = None;
            state.flags.undo_stack.push(FlagUndo {
                label: keyword_count_label(count, "Removed"),
                action: FlagUndoAction::RestoreDeleted(removed),
            });
            state.flags.status = Some(keyword_count_label(count, "Removed"));
        }
        self.rescan_flags(cx);
        cx.notify();
    }

    fn move_flags_to_polarity(
        &mut self,
        flag_ids: &[String],
        target: FlagPolarity,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let id_set: HashSet<&str> = flag_ids.iter().map(String::as_str).collect();
        let previous: Vec<(String, FlagPolarity)> = ws
            .flags
            .iter()
            .filter(|f| id_set.contains(f.id.as_str()) && f.polarity != target)
            .map(|f| (f.id.clone(), f.polarity))
            .collect();
        if previous.is_empty() {
            return;
        }
        let to_move: Vec<String> = previous.iter().map(|(id, _)| id.clone()).collect();
        let result = self.store.move_flags_polarity(&to_move, target);
        if self.saved(result, cx).is_none() {
            return;
        }
        let moved_set: HashSet<&str> = to_move.iter().map(String::as_str).collect();
        if let Some(ws) = &mut self.workspace {
            for flag in &mut ws.flags {
                if moved_set.contains(flag.id.as_str()) {
                    flag.polarity = target;
                }
            }
        }
        let count = to_move.len();
        let summary = format!(
            "{} to {}",
            keyword_count_label(count, "Moved"),
            polarity_label(target)
        );
        if let ActiveModal::Project(state) = &mut self.modal {
            state.flags.selected_ids.clear();
            state.flags.last_selected = None;
            state.flags.undo_stack.push(FlagUndo {
                label: summary.clone(),
                action: FlagUndoAction::RestorePolarity(previous),
            });
            state.flags.status = Some(summary);
        }
        self.rescan_flags(cx);
        cx.notify();
    }

    fn undo_flag_change(&mut self, cx: &mut Context<Self>) {
        let undo = match &mut self.modal {
            ActiveModal::Project(state) => state.flags.undo_stack.pop(),
            _ => return,
        };
        let Some(undo) = undo else {
            return;
        };
        match undo.action {
            FlagUndoAction::RemoveAdded(ids) => {
                if self.saved(self.store.delete_flags(&ids), cx).is_none() {
                    return;
                }
                if let Some(ws) = &mut self.workspace {
                    ws.flags.retain(|f| !ids.contains(&f.id));
                }
                if let ActiveModal::Project(state) = &mut self.modal {
                    state.flags.status = Some(keyword_count_label(ids.len(), "Removed"));
                }
            }
            FlagUndoAction::RestoreDeleted(flags) => {
                if self.saved(self.store.restore_flags(&flags), cx).is_none() {
                    return;
                }
                if let ActiveModal::Project(state) = &mut self.modal {
                    state.flags.status = Some(keyword_count_label(flags.len(), "Restored"));
                }
                if let Some(ws) = &mut self.workspace {
                    ws.flags.extend(flags);
                }
            }
            FlagUndoAction::RestorePolarity(entries) => {
                for polarity in BUCKET_ORDER {
                    let ids: Vec<String> = entries
                        .iter()
                        .filter(|(_, p)| *p == polarity)
                        .map(|(id, _)| id.clone())
                        .collect();
                    if !ids.is_empty()
                        && self
                            .saved(self.store.move_flags_polarity(&ids, polarity), cx)
                            .is_none()
                    {
                        return;
                    }
                }
                let restored: std::collections::HashMap<&str, FlagPolarity> =
                    entries.iter().map(|(id, p)| (id.as_str(), *p)).collect();
                if let Some(ws) = &mut self.workspace {
                    for flag in &mut ws.flags {
                        if let Some(polarity) = restored.get(flag.id.as_str()) {
                            flag.polarity = *polarity;
                        }
                    }
                }
                if let ActiveModal::Project(state) = &mut self.modal {
                    state.flags.status = Some(format!("Undid: {}", undo.label));
                }
            }
        }
        self.rescan_flags(cx);
        cx.notify();
    }

    fn toggle_flag_selection(
        &mut self,
        flag_id: &str,
        polarity: FlagPolarity,
        shift_held: bool,
        cx: &mut Context<Self>,
    ) {
        let bucket_ids: Vec<String> = self
            .workspace
            .as_ref()
            .map(|ws| {
                ws.flags
                    .iter()
                    .filter(|f| f.polarity == polarity)
                    .map(|f| f.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let ActiveModal::Project(state) = &mut self.modal else {
            return;
        };
        let form = &mut state.flags;
        if shift_held
            && let Some((anchor_polarity, anchor_id)) = form.last_selected.clone()
            && anchor_polarity == polarity
        {
            for id in contiguous_range_ids(&bucket_ids, &anchor_id, flag_id) {
                form.selected_ids.insert(id);
            }
        } else if !form.selected_ids.remove(flag_id) {
            form.selected_ids.insert(flag_id.to_string());
        }
        form.last_selected = Some((polarity, flag_id.to_string()));
        cx.notify();
    }

    fn begin_flag_drag(
        &mut self,
        flag_id: &str,
        polarity: FlagPolarity,
        primary_label: String,
        position: Point<Pixels>,
        shift_on_press: bool,
        cx: &mut Context<Self>,
    ) {
        let selected_snapshot: HashSet<String> = match &self.modal {
            ActiveModal::Project(state) => state.flags.selected_ids.clone(),
            _ => return,
        };
        let flags = self.workspace.as_ref().map_or(&[][..], |ws| &ws.flags);
        let items = build_drag_items(flags, &selected_snapshot, flag_id, primary_label, polarity);
        if let ActiveModal::Project(state) = &mut self.modal {
            state.flags.dragging = Some(FlagDragState {
                items,
                source_polarity: polarity,
                primary_id: flag_id.to_string(),
                origin: position,
                cursor: position,
                prev_x: f32::from(position.x),
                velocity_x: 0.0,
                active: false,
                shift_on_press,
                hovered_bucket: Some(polarity),
            });
        }
        cx.notify();
    }

    pub(super) fn update_flag_drag(
        &mut self,
        position: Point<Pixels>,
        pressed_button: Option<MouseButton>,
        fallback_bucket: Option<FlagPolarity>,
        cx: &mut Context<Self>,
    ) {
        let ActiveModal::Project(state) = &mut self.modal else {
            return;
        };
        let form = &mut state.flags;
        if pressed_button != Some(MouseButton::Left) {
            if form.dragging.take().is_some() {
                cx.notify();
            }
            return;
        }
        let resolved_bucket = form.bucket_at(position).or(fallback_bucket);
        let Some(drag) = &mut form.dragging else {
            return;
        };
        let dx_origin = f32::from(position.x - drag.origin.x);
        let dy_origin = f32::from(position.y - drag.origin.y);
        if !drag.active
            && (dx_origin * dx_origin + dy_origin * dy_origin).sqrt() >= DRAG_THRESHOLD_PX
        {
            drag.active = true;
        }
        let x = f32::from(position.x);
        let dx = x - drag.prev_x;
        drag.prev_x = x;
        drag.velocity_x = smooth_velocity_x(drag.velocity_x, dx);
        drag.cursor = position;
        drag.hovered_bucket = resolved_bucket;
        if drag.active {
            cx.notify();
        }
    }

    pub(super) fn finish_flag_drag(
        &mut self,
        position: Point<Pixels>,
        fallback_bucket: Option<FlagPolarity>,
        shift_held: bool,
        cx: &mut Context<Self>,
    ) {
        let (drag, bucket_at_release) = match &mut self.modal {
            ActiveModal::Project(state) => {
                let target = state.flags.bucket_at(position).or(fallback_bucket);
                (state.flags.dragging.take(), target)
            }
            _ => return,
        };
        let Some(drag) = drag else {
            return;
        };
        if !drag.active {
            self.toggle_flag_selection(
                &drag.primary_id,
                drag.source_polarity,
                drag.shift_on_press || shift_held,
                cx,
            );
            return;
        }
        if let Some(target) = bucket_at_release {
            let ids = drag.ids();
            self.move_flags_to_polarity(&ids, target, cx);
        }
        cx.notify();
    }

    pub(super) fn render_flags_manager(
        &self,
        form: &FlagsForm,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let flags = self.workspace.as_ref().map_or(&[][..], |ws| &ws.flags);
        let typed = !form.new_flag.read(cx).value().trim().is_empty();
        let active_drag = form.dragging.as_ref().filter(|d| d.active);
        let selected_count = form.selected_ids.len();

        let top_bar = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(text_field(&form.new_flag, t).bg(t.card_bg).flex_1())
            .child(polarity_segments(
                "new",
                form.new_polarity,
                t,
                cx,
                Self::choose_new_flag_polarity,
            ))
            .child(
                button("add-flag", "Add", ButtonKind::Primary, t)
                    .when(!typed, |b| b.opacity(0.45))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_typed_flag(window, cx);
                    })),
            );

        let utility_bar = self.render_flags_utility_bar(form, selected_count, t, cx);

        let buckets: Vec<AnyElement> = BUCKET_ORDER
            .into_iter()
            .map(|polarity| {
                let bucket_flags: Vec<&Flag> =
                    flags.iter().filter(|f| f.polarity == polarity).collect();
                self.render_flag_bucket(polarity, &bucket_flags, form, active_drag, t, cx)
            })
            .collect();

        let bounds_store = form.bucket_bounds.clone();
        let buckets_container = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .on_children_prepainted(move |bounds, _, _| {
                let mut entries = bounds_store.borrow_mut();
                entries.clear();
                for (polarity, rect) in BUCKET_ORDER.into_iter().zip(bounds) {
                    entries.push((polarity, rect));
                }
            })
            .children(buckets);

        let mut root = div()
            .id("flags-manager")
            // Fill the tab so the guide can sit at the bottom.
            .min_h_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if matches!(&this.modal, ActiveModal::Project(s) if s.flags.is_dragging()) {
                    cx.stop_propagation();
                    this.update_flag_drag(ev.position, ev.pressed_button, None, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    if matches!(&this.modal, ActiveModal::Project(s) if s.flags.is_dragging()) {
                        cx.stop_propagation();
                        this.finish_flag_drag(ev.position, None, ev.modifiers.shift, cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    if let ActiveModal::Project(state) = &this.modal
                        && state.flags.dragging.as_ref().is_some_and(|d| d.active)
                    {
                        this.finish_flag_drag(ev.position, None, ev.modifiers.shift, cx);
                    }
                }),
            )
            .child(top_bar)
            .children(utility_bar)
            .child(buckets_container)
            .child(keyword_guide(t));

        if let Some(drag) = active_drag {
            root = root.child(self.render_drag_stack(drag, t));
        }

        root.into_any_element()
    }

    fn render_flags_utility_bar(
        &self,
        form: &FlagsForm,
        selected_count: usize,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let has_undo = !form.undo_stack.is_empty();
        if selected_count > 0 {
            let move_buttons = BUCKET_ORDER.into_iter().map(|polarity| {
                let (tone, _) = polarity_tone(polarity, t);
                let id = SharedString::from(format!("bulk-move-{}", polarity.as_str()));
                div()
                    .id(id)
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let ids: Vec<String> = match &this.modal {
                            ActiveModal::Project(state) => {
                                state.flags.selected_ids.iter().cloned().collect()
                            }
                            _ => return,
                        };
                        this.move_flags_to_polarity(&ids, polarity, cx);
                    }))
                    .child(dot(6., tone))
                    .child(polarity_label(polarity))
            });

            let bar = div()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(10.))
                .bg(t.selected_fill)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text)
                                .child(format!("{selected_count} selected")),
                        )
                        .child(
                            div()
                                .pl(px(4.))
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_muted)
                                .child("Move to"),
                        )
                        .children(move_buttons),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            button("flags-bulk-delete", "Delete", ButtonKind::Destructive, t)
                                .h(px(24.))
                                .px(px(8.))
                                .text_size(crate::ui::ui_px(12.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.delete_selected_flags(cx);
                                })),
                        )
                        .child(
                            button("flags-clear-selection", "Clear", ButtonKind::Quiet, t)
                                .h(px(24.))
                                .px(px(8.))
                                .text_size(crate::ui::ui_px(12.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let ActiveModal::Project(state) = &mut this.modal {
                                        state.flags.selected_ids.clear();
                                        state.flags.last_selected = None;
                                    }
                                    cx.notify();
                                })),
                        ),
                );
            return Some(drop_in(bar, "flags-bulk-bar-in").into_any_element());
        }

        let controls = match &self.modal {
            ActiveModal::Project(state)
                if !state.protocol.protocol.read(cx).value().trim().is_empty() =>
            {
                Some(
                    self.render_draft_controls(&state.protocol, true, t, cx)
                        .into_any_element(),
                )
            }
            _ => None,
        };
        if form.status.is_none() && !has_undo && controls.is_none() {
            return None;
        }

        Some(
            div()
                .min_h(px(28.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::ui::ui_px(12.))
                        .text_color(t.text_secondary)
                        .child(form.status.clone().unwrap_or_default()),
                )
                .when(has_undo, |el| {
                    el.child(
                        button("flags-undo", "Undo", ButtonKind::Quiet, t)
                            .h(px(24.))
                            .px(px(8.))
                            .text_size(crate::ui::ui_px(12.))
                            .on_click(cx.listener(|this, _, _, cx| this.undo_flag_change(cx))),
                    )
                })
                .child(div().flex_1())
                .children(controls)
                .into_any_element(),
        )
    }

    fn render_flag_bucket(
        &self,
        polarity: FlagPolarity,
        flags: &[&Flag],
        form: &FlagsForm,
        active_drag: Option<&FlagDragState>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (tone, soft) = polarity_tone(polarity, t);
        let is_drop_target = active_drag
            .is_some_and(|d| d.hovered_bucket == Some(polarity) && d.has_movable_to(polarity));
        let is_dragging_other = active_drag.is_some_and(|d| d.has_movable_to(polarity));
        let bucket_id =
            ElementId::Name(SharedString::from(format!("bucket-{}", polarity.as_str())));

        let chips: Vec<AnyElement> = flags
            .iter()
            .map(|flag| self.render_flag_chip(flag, form, active_drag, t, cx))
            .collect();

        div()
            .id(bucket_id)
            .p(px(10.))
            .rounded(px(12.))
            .bg(if is_drop_target { soft } else { t.card_bg })
            .border(px(1.))
            .border_color(if is_drop_target {
                tone
            } else {
                gpui::transparent_black()
            })
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                let dragging = matches!(
                    &this.modal,
                    ActiveModal::Project(state) if state.flags.is_dragging()
                );
                if dragging {
                    cx.stop_propagation();
                    this.update_flag_drag(ev.position, ev.pressed_button, Some(polarity), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseUpEvent, _, cx| {
                    let dragging = matches!(
                        &this.modal,
                        ActiveModal::Project(state) if state.flags.is_dragging()
                    );
                    if dragging {
                        cx.stop_propagation();
                        this.finish_flag_drag(ev.position, Some(polarity), ev.modifiers.shift, cx);
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(dot(7., tone))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_drop_target { tone } else { t.text })
                                    .child(polarity_label(polarity)),
                            ),
                    )
                    .h(px(24.))
                    .when(!flags.is_empty() && active_drag.is_none(), |el| {
                        let id = |name: &str| {
                            SharedString::from(format!("{name}-{}", polarity.as_str()))
                        };
                        if form.clearing == Some(polarity) {
                            return el.child(confirm_in(
                                id("confirm-clear"),
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        button(id("cancel-clear"), "Cancel", ButtonKind::Quiet, t)
                                            .h(px(24.))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let ActiveModal::Project(state) = &mut this.modal
                                                {
                                                    state.flags.clearing = None;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        button(
                                            id("clear"),
                                            "Clear keywords",
                                            ButtonKind::Secondary,
                                            t,
                                        )
                                        .text_color(t.red)
                                        .h(px(24.))
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if let ActiveModal::Project(state) = &mut this.modal
                                                {
                                                    state.flags.clearing = None;
                                                }
                                                let Some(ws) = &this.workspace else {
                                                    return;
                                                };
                                                let ids = ws
                                                    .flags
                                                    .iter()
                                                    .filter(|f| f.polarity == polarity)
                                                    .map(|f| f.id.clone())
                                                    .collect();
                                                this.remove_flag_ids(ids, cx);
                                            }),
                                        ),
                                    ),
                            ));
                        }
                        el.child(
                            icon_button(
                                id("ask-clear"),
                                IconName::Trash,
                                format!("Clear all {} keywords", polarity_label(polarity)),
                                t,
                            )
                            .size(px(24.))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let ActiveModal::Project(state) = &mut this.modal {
                                        state.flags.clearing = Some(polarity);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .when(is_drop_target, |el| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(tone)
                                .child("Drop here"),
                        )
                    }),
            )
            .child(if chips.is_empty() {
                div()
                    .py(px(4.))
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(if is_drop_target { tone } else { t.text_muted })
                    .child(if is_dragging_other {
                        "Drop keywords here"
                    } else {
                        "No keywords yet"
                    })
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .children(chips)
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_flag_chip(
        &self,
        flag: &Flag,
        form: &FlagsForm,
        active_drag: Option<&FlagDragState>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (tone, soft) = polarity_tone(flag.polarity, t);
        let selected = form.selected_ids.contains(&flag.id);
        let being_dragged = active_drag.is_some_and(|d| d.contains_id(&flag.id));
        let label = flag_chip_label(flag);
        let group_name = SharedString::from(format!("chip-{}", flag.id));
        let chip_id = ElementId::Name(SharedString::from(format!("flag-chip-{}", flag.id)));
        let remove_id = ElementId::Name(SharedString::from(format!("flag-remove-{}", flag.id)));

        let id_for_drag = flag.id.clone();
        let label_for_drag = label.clone();
        let polarity = flag.polarity;
        let id_for_delete = flag.id.clone();

        let bg = if selected { soft } else { t.hover_fill };
        let border = if selected {
            tone.opacity(0.42)
        } else {
            gpui::transparent_black()
        };

        div()
            .id(chip_id)
            .group(group_name.clone())
            .h(px(28.))
            .pl(px(if selected { 8. } else { 10. }))
            .pr(px(5.))
            .rounded_full()
            .bg(bg)
            .border(px(0.5))
            .border_color(border)
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(crate::ui::ui_px(12.5))
            .text_color(if selected { tone } else { t.text })
            .cursor_grab()
            .when(!flag.enabled, |el| el.opacity(0.55))
            .when(being_dragged, |el| el.opacity(0.3))
            .when(!selected, |el| el.hover(move |s| s.bg(t.selected_fill)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_flag_drag(
                        &id_for_drag,
                        polarity,
                        label_for_drag.clone(),
                        ev.position,
                        ev.modifiers.shift,
                        cx,
                    );
                }),
            )
            .when(selected, |el| el.child(icon(IconName::Check, 11., tone)))
            .child(div().max_w(px(240.)).truncate().child(label))
            .child(
                div()
                    .id(remove_id)
                    .size(px(16.))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.45)
                    .cursor_pointer()
                    .group_hover(group_name, |s| s.opacity(0.8))
                    .hover(move |s| s.opacity(1.0).bg(t.hover_fill))
                    .tooltip(tooltip("Remove keyword"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.delete_single_flag(&id_for_delete, cx);
                    }))
                    .child(icon(IconName::Close, 10., t.text_secondary)),
            )
            .into_any_element()
    }

    /// Floating multi-select drag deck (never `.occlude()` so pointer events pass through to
    /// drop buckets underneath). Trailing deck layers stay 100% opaque and tucked symmetrically
    /// behind the lead pill so selected keywords read as one cohesive hooked bundle.
    fn render_drag_stack(&self, drag: &FlagDragState, t: Palette) -> AnyElement {
        let count = drag.items.len();
        let Some(lead) = drag.items.first() else {
            return div().into_any_element();
        };
        let active_polarity = drag.hovered_bucket.unwrap_or(lead.polarity);
        let (lead_tone, lead_soft) = polarity_tone(active_polarity, t);
        let [(mid_x, mid_y), (far_x, far_y)] = drag_stack_offsets(drag.velocity_x);

        let deck_edge = |inset: f32, dx: f32, dy: f32, bg: Hsla| {
            div()
                .absolute()
                .left(px((inset + dx).max(0.0)))
                .right(px((inset - dx).max(0.0)))
                .top(px(dy))
                .h(px(30.))
                .rounded_full()
                .bg(bg)
                .border(px(0.5))
                .border_color(lead_tone.opacity(0.35))
                .shadow(vec![t.card_shadow()])
        };

        let top_card = div()
            .relative()
            .h(px(30.))
            .px(px(11.))
            .rounded_full()
            .bg(t.popover_bg)
            .border(px(1.))
            .border_color(lead_tone)
            .shadow(vec![t.popover_shadow()])
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(crate::ui::ui_px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text)
            .child(dot(7., lead_tone))
            .child(div().max_w(px(190.)).truncate().child(lead.label.clone()))
            .when(count > 1, |el| {
                el.child(
                    div()
                        .h(px(18.))
                        .min_w(px(18.))
                        .px(px(5.5))
                        .rounded_full()
                        .bg(lead_soft)
                        .text_size(crate::ui::ui_px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(lead_tone)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(format!("{count}")),
                )
            });

        let extra_h = match count {
            0 | 1 => 0.0,
            2 => mid_y + 2.0,
            _ => far_y + 2.0,
        };

        let stack = div()
            .relative()
            .pb(px(extra_h))
            .when(count >= 3, |el| {
                el.child(deck_edge(12.0, far_x, far_y, t.card_bg))
            })
            .when(count >= 2, |el| {
                el.child(deck_edge(6.0, mid_x, mid_y, t.popover_bg))
            })
            .child(top_card);

        deferred(
            anchored()
                .position(point(drag.cursor.x + px(14.), drag.cursor.y + px(12.)))
                .snap_to_window_with_margin(px(10.))
                .child(stack),
        )
        .with_priority(3)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contiguous_range_works_in_either_direction() {
        let ids: Vec<String> = ["a", "b", "c", "d"].into_iter().map(String::from).collect();
        assert_eq!(contiguous_range_ids(&ids, "b", "d"), ["b", "c", "d"]);
        assert_eq!(contiguous_range_ids(&ids, "d", "a"), ["a", "b", "c", "d"]);
        assert_eq!(contiguous_range_ids(&ids, "missing", "c"), ["c"]);
    }

    #[test]
    fn swing_velocity_and_stack_offsets_trail_cursor() {
        let v = smooth_velocity_x(0.0, 20.0);
        assert!(v > 0.0);
        let [(mid_x, mid_y), (far_x, far_y)] = drag_stack_offsets(v);
        let [(rest_mid_x, _), (rest_far_x, _)] = drag_stack_offsets(0.0);
        assert!(mid_x < rest_mid_x);
        assert!(far_x < rest_far_x);
        assert_eq!((mid_y, far_y), (4.0, 8.0));
        let [(mid_clamped, _), (far_clamped, _)] = drag_stack_offsets(200.0);
        assert_eq!((mid_clamped, far_clamped), (-4.0, -7.0));
    }

    #[test]
    fn drag_items_put_grabbed_chip_first_and_keep_trailing_labels() {
        let mk = |id: &str, name: &str, polarity: FlagPolarity| Flag {
            id: id.into(),
            project_id: "p".into(),
            name: name.into(),
            polarity,
            terms: vec![name.to_ascii_lowercase()],
            enabled: true,
        };
        let flags = vec![
            mk("1", "RCT", FlagPolarity::Positive),
            mk("2", "Animal", FlagPolarity::Negative),
            mk("3", "Waitlist", FlagPolarity::Neutral),
        ];
        let selected: HashSet<String> = ["1", "2", "3"].into_iter().map(String::from).collect();
        let items = build_drag_items(
            &flags,
            &selected,
            "2",
            "Animal".into(),
            FlagPolarity::Negative,
        );
        assert_eq!(
            items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["Animal", "RCT", "Waitlist"]
        );
        assert_eq!(items[0].polarity, FlagPolarity::Negative);
        assert_eq!(items[1].polarity, FlagPolarity::Positive);
        assert_eq!(items[2].polarity, FlagPolarity::Neutral);
    }

    #[test]
    fn chip_label_avoids_duplicating_single_term_and_name() {
        let single = Flag {
            id: "1".into(),
            project_id: "p".into(),
            name: "RCT".into(),
            polarity: FlagPolarity::Positive,
            terms: vec!["rct".into()],
            enabled: true,
        };
        assert_eq!(flag_chip_label(&single), "RCT");
        let multi = Flag {
            id: "2".into(),
            project_id: "p".into(),
            name: "Trial".into(),
            polarity: FlagPolarity::Positive,
            terms: vec!["RCT".into(), "randomized".into()],
            enabled: true,
        };
        assert_eq!(flag_chip_label(&multi), "RCT, randomized");
    }
}
