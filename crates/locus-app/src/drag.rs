//! Dragging a paper: the rows make room under the card, and the headings say what letting go
//! would do.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, Context, CursorStyle, Div, FontWeight, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    SpringAnimation, SpringConfig, Styled, anchored, deferred, div, point, px,
};
use gpui_kit_assets::IconName;

use crate::app::{LocusApp, MAX_DENSITY};
use crate::sidebar::{ListRow, row_height, row_lead, status_dot};
use crate::theme::Palette;
use crate::ui::icon;
use crate::workspace::{ListSort, RowStatus};

/// A press on a row that moves this far is a drag and no longer a click.
const DRAG_START: f32 = 6.0;
/// How far past the sidebar's right edge, or the window's left one, pulls a paper out of the
/// stack.
const PULL_OUT_RIGHT: f32 = 18.0;
const PULL_OUT_LEFT: f32 = 12.0;
/// How much farther back a pulled-out paper must come to rejoin, so that the edge never flickers.
const RETURN_SLACK: f32 = 6.0;
/// Fixed height of the lead floating drag card so hints never shift the card or stack.
const LEAD_CARD_H: f32 = 50.0;
/// Tight vertical offset of each tucked card edge behind the lead card.
const STACK_PEEK_Y: f32 = 5.0;
/// Symmetric horizontal inset per tucked card edge behind the lead card.
const STACK_INSET_X: f32 = 6.0;
/// Maximum velocity-coupled horizontal lag on tucked deck layers.
const MAX_SWAY_X: f32 = 6.0;
/// The height of a section heading shown while dragging.
pub const HEAD_H: f32 = 22.0;
/// Pulling up this far offers the pinned section to a list that has no pinned paper.
const OFFER_PIN: f32 = 12.0;
const SETTLED_HEADER_H: f32 = 34.0;
const MORE_H: f32 = 32.0;
const GLIDE: Duration = Duration::from_millis(700);

/// The sections a dragged paper can be dropped into, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Pinned,
    Active,
    Settled,
}

impl DropZone {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pinned => "Pinned",
            Self::Active => "Active",
            Self::Settled => "Settled",
        }
    }

    /// What dropping here does to a paper that came from `from`.
    pub fn hint(self, from: Self) -> Option<&'static str> {
        match (from, self) {
            (from, to) if from == to => None,
            (_, Self::Pinned) => Some("Pin to top"),
            (_, Self::Settled) => Some("Drop to settle"),
            (Self::Settled, Self::Active) => Some("Drop to reopen"),
            (_, Self::Active) => Some("Drop to unpin"),
        }
    }
}

/// What letting go of a pressed row would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragAim {
    /// Not moved far enough to be a drag, so it is still a click.
    Pressed,
    /// The paper lands in this section, below `at` of its papers.
    Insert { zone: DropZone, at: usize },
    /// Pulled out of the stack, to be removed from the project.
    Remove,
}

/// Snapshot of one paper shown inside the floating drag stack.
#[derive(Clone, Debug)]
pub struct DragPaperCard {
    pub lead: String,
    pub title: String,
    pub status: RowStatus,
}

/// A row (or multi-selected batch of rows) of the paper list being pressed or dragged.
pub struct PaperDrag {
    /// The grabbed (lead) paper ID.
    pub paper_id: String,
    /// All dragged paper IDs in visible list order, keeping the grabbed paper first.
    pub paper_ids: Vec<String>,
    /// Up to 3 card previews (lead card first, followed by the next selected papers).
    pub preview_cards: Vec<DragPaperCard>,
    pub title: String,
    pub authors_year: Option<String>,
    pub origin: Point<Pixels>,
    pub cursor: Point<Pixels>,
    /// Where in the row it was taken hold of.
    pub grab: Point<Pixels>,
    pub aim: DragAim,
    /// Where the rows are drawn to make room. `None` until it is a drag, and while it is out.
    pub flow: Option<Flow>,
    /// What the card last said a drop would do. Kept while it is out, so it holds its size.
    hint: Option<&'static str>,
    /// The paper has been pulled up, so the pinned section is on offer.
    offer_pin: bool,
    /// Smoothed horizontal pointer velocity (px/s) for trailing card sway.
    vel_x: f32,
    last_move_at: Option<Instant>,
}

impl PaperDrag {
    pub fn contains(&self, id: &str) -> bool {
        self.paper_ids.iter().any(|p| p == id)
    }
}

/// One resting row of the list, as far as dragging cares.
#[derive(Clone, Copy, Debug)]
pub struct FlowRow {
    pub height: f32,
    /// Room above `height` for a resting section line, which a drag's headings replace.
    pub lead: f32,
    pub zone: DropZone,
    /// Not the Settled header or "Show more".
    pub paper: bool,
    /// An unresolved disagreement, which the manual order keeps ahead of the rest.
    pub leads: bool,
}

/// Where the card is, in the list's unscrolled coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Pull {
    pub card_top: f32,
    pub pointer: f32,
    /// How far the pointer has gone down since the press.
    pub moved: f32,
    pub scroll: f32,
    pub view_h: f32,
    pub offer_pin: bool,
}

/// The list as drawn during a drag.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    /// The drawn top of each row. The dragged one's is the gap it left open.
    pub tops: Vec<f32>,
    /// How far each row is drawn from where it rests.
    pub shifts: Vec<f32>,
    pub heads: Vec<(DropZone, f32)>,
    pub zone: DropZone,
    pub from: DropZone,
    /// Papers of `zone` above the gap, and above the paper before the drag.
    pub at: usize,
    pub from_at: usize,
    /// The row the dropped paper goes next to, and whether it goes below it.
    pub beside: Option<(usize, bool)>,
}

#[derive(Clone, Copy)]
enum Item {
    Head(DropZone),
    Row(usize),
}

/// Lay out the list with a gap where the card would land.
#[allow(dead_code)]
pub fn plan(rows: &[FlowRow], dragged: usize, pull: Pull) -> Flow {
    plan_batch(rows, dragged, &[dragged], pull)
}

/// Lay out the list for a single paper or multi-paper batch, collapsing all dragged rows into
/// one landing gap at the pointer.
pub fn plan_batch(rows: &[FlowRow], dragged: usize, dragged_slots: &[usize], pull: Pull) -> Flow {
    let held = rows[dragged];
    let mut is_dragged = vec![false; rows.len()];
    for &i in dragged_slots {
        if i < rows.len() {
            is_dragged[i] = true;
        }
    }
    is_dragged[dragged] = true;

    let pinned = pull.offer_pin || rows.iter().any(|r| r.zone == DropZone::Pinned);
    let mut items = Vec::with_capacity(rows.len() + 3);
    let mut heads_above = 0;
    let mut heads = 0;
    for zone in [DropZone::Pinned, DropZone::Active, DropZone::Settled] {
        if pinned || zone == DropZone::Settled {
            items.push(Item::Head(zone));
            heads += 1;
        }
        for (i, _) in rows.iter().enumerate().filter(|(_, r)| r.zone == zone) {
            if i == dragged {
                heads_above = heads;
            } else if !is_dragged[i] {
                items.push(Item::Row(i));
            }
        }
    }
    let height = |item: &Item| match *item {
        Item::Head(_) => HEAD_H,
        Item::Row(i) => rows[i].height,
    };

    // Headings push the rows down, in place of any section lines. Scrolled rows above the view
    // take up what they can.
    let leads: f32 = rows[..=dragged].iter().map(|r| r.lead).sum();
    let pushed = heads_above as f32 * HEAD_H - leads;
    let anchor = pushed.min(pull.scroll);
    // Right after the press the card must still match the slot it came from.
    let lag = pushed - anchor;
    let eased = if lag > 0.0 {
        lag * (1.0 - pull.moved.abs() / (2.0 * lag)).max(0.0)
    } else {
        0.0
    };
    let center = pull.card_top + eased + held.height / 2.0;

    // Precompute vertical positions and slot zones in a single linear pass.
    let mut tops_at = Vec::with_capacity(items.len() + 1);
    let mut slot_zones = Vec::with_capacity(items.len() + 1);
    let mut current_zone = DropZone::Active;
    let mut settled_head = items.len();
    let mut y = -anchor;
    for (k, item) in items.iter().enumerate() {
        tops_at.push(y);
        slot_zones.push(current_zone);
        if let Item::Head(zone) = *item {
            current_zone = zone;
            if zone == DropZone::Settled {
                settled_head = k;
            }
        }
        y += height(item);
    }
    tops_at.push(y);
    slot_zones.push(current_zone);

    let zone_at = |k: usize| slot_zones[k];
    let paper_in = |k: usize, zone: DropZone| match items.get(k) {
        Some(&Item::Row(i)) if rows[i].paper && rows[i].zone == zone => Some(i),
        _ => None,
    };
    let allowed = |k: usize| {
        let zone = zone_at(k);
        if zone == DropZone::Settled {
            return k == settled_head + 1;
        }
        let above = k.checked_sub(1).and_then(|k| paper_in(k, zone));
        let below = paper_in(k, zone);
        if held.leads {
            above.is_none_or(|i| rows[i].leads)
        } else {
            below.is_none_or(|i| !rows[i].leads)
        }
    };
    let first = usize::from(matches!(items.first(), Some(Item::Head(_))));
    let off = |k: usize| (tops_at[k] + held.height / 2.0 - center).abs();
    let mut slot = (first..=items.len())
        .filter(|&k| allowed(k))
        .min_by(|&a, &b| off(a).total_cmp(&off(b)))
        .unwrap_or(first);

    // A heading scrolled out of view waits at the list's edge, and can still be dropped on.
    if pull.view_h > 0.0 {
        let top_band = pinned && -anchor < pull.scroll && pull.pointer < pull.scroll + HEAD_H;
        let bottom = pull.scroll + pull.view_h - HEAD_H;
        let bottom_band = tops_at[settled_head] > bottom && pull.pointer > bottom;
        if bottom_band {
            slot = settled_head + 1;
        } else if top_band
            && let Some(k) = (first..=items.len())
                .rev()
                .find(|&k| zone_at(k) == DropZone::Pinned && allowed(k))
        {
            slot = k;
        }
    }

    let mut tops = vec![0.0; rows.len()];
    let mut shown_heads = Vec::new();
    let mut y = -anchor;
    for (k, item) in items.iter().enumerate() {
        if k == slot {
            tops[dragged] = y;
            y += held.height;
        }
        match *item {
            Item::Head(zone) => shown_heads.push((zone, y)),
            Item::Row(i) => tops[i] = y,
        }
        y += height(item);
    }
    if slot == items.len() {
        tops[dragged] = y;
    }
    for (i, &held_row) in is_dragged.iter().enumerate() {
        if held_row && i != dragged {
            tops[i] = tops[dragged];
        }
    }

    let zone = zone_at(slot);
    let papers = |range: &[Item], zone: DropZone| {
        range
            .iter()
            .filter(|item| matches!(**item, Item::Row(i) if rows[i].paper && rows[i].zone == zone))
            .count()
    };
    // A section with no other paper takes the manual order from the list around it.
    let unsettled = |item: &Item| match *item {
        Item::Row(i) if rows[i].paper && rows[i].zone != DropZone::Settled => Some(i),
        _ => None,
    };
    let beside = slot
        .checked_sub(1)
        .and_then(|k| paper_in(k, zone))
        .map(|i| (i, true))
        .or_else(|| paper_in(slot, zone).map(|i| (i, false)))
        .or_else(|| items[slot..].iter().find_map(unsettled).map(|i| (i, false)))
        .or_else(|| {
            items[..slot]
                .iter()
                .rev()
                .find_map(unsettled)
                .map(|i| (i, true))
        });
    let mut rest = 0.0;
    let shifts = rows
        .iter()
        .zip(&tops)
        .map(|(row, &top)| {
            rest += row.lead;
            let shift = top - rest;
            rest += row.height;
            shift
        })
        .collect();
    Flow {
        tops,
        shifts,
        heads: shown_heads,
        zone,
        from: held.zone,
        at: papers(&items[..slot], zone),
        from_at: rows[..dragged]
            .iter()
            .enumerate()
            .filter(|&(i, r)| !is_dragged[i] && r.paper && r.zone == held.zone)
            .count(),
        beside,
    }
}

/// Rows gliding from where they were drawn to where they now rest.
#[derive(Default)]
pub struct RowGlide {
    /// Starts the rows' springs over, at the start of a drag and at a drop.
    pub generation: u64,
    pub from: HashMap<String, f32>,
}

impl LocusApp {
    pub fn row_key(&self, row: ListRow) -> String {
        match row {
            ListRow::Paper(idx) => self
                .workspace
                .as_ref()
                .and_then(|ws| ws.papers.get(idx))
                .map(|e| e.paper.id.clone())
                .unwrap_or_default(),
            ListRow::SettledHeader(_) => "settled-header".into(),
            ListRow::More(_) => "show-more".into(),
        }
    }

    fn flow_rows(&self) -> Vec<FlowRow> {
        let Some(ws) = &self.workspace else {
            return Vec::new();
        };
        let manual = matches!(self.list_sort, ListSort::Default | ListSort::Disagreements);
        let mut below_header = false;
        self.list_rows
            .iter()
            .enumerate()
            .map(|(slot, &row)| match row {
                ListRow::Paper(idx) => {
                    let entry = &ws.papers[idx];
                    let zone = if below_header {
                        DropZone::Settled
                    } else if entry.paper.pinned {
                        DropZone::Pinned
                    } else {
                        DropZone::Active
                    };
                    let density = if below_header {
                        MAX_DENSITY
                    } else {
                        self.row_density
                    };
                    FlowRow {
                        height: row_height(density, entry.display_title()) + 1.0,
                        lead: self.row_lead_space(slot),
                        zone,
                        paper: true,
                        leads: manual && entry.disagreed(),
                    }
                }
                ListRow::SettledHeader(_) | ListRow::More(_) => {
                    below_header = true;
                    let header = matches!(row, ListRow::SettledHeader(_));
                    FlowRow {
                        height: if header { SETTLED_HEADER_H } else { MORE_H },
                        lead: 0.0,
                        zone: DropZone::Settled,
                        paper: false,
                        leads: false,
                    }
                }
            })
            .collect()
    }

    /// How far the list is scrolled, by the same row heights the drag is planned with.
    pub fn list_scroll(&self, rows: &[FlowRow]) -> f32 {
        let top = self.list_state.logical_scroll_top();
        let above: f32 = rows
            .iter()
            .take(top.item_ix)
            .map(|r| r.lead + r.height)
            .sum();
        above + f32::from(top.offset_in_item)
    }

    pub fn list_scroll_now(&self) -> f32 {
        self.list_scroll(&self.flow_rows())
    }

    pub fn press_paper(&mut self, id: &str, slot: usize, at: Point<Pixels>) {
        let Some(ws) = self.workspace.as_ref() else {
            return;
        };
        let Some(entry) = ws.paper(id) else {
            return;
        };
        let mut paper_ids = vec![id.to_string()];
        if self.selected_papers.len() > 1 && self.selected_papers.contains(id) {
            for &row in &self.list_rows {
                if let ListRow::Paper(idx) = row
                    && let Some(candidate) = ws.papers.get(idx)
                {
                    let pid = &candidate.paper.id;
                    if pid != id && self.selected_papers.contains(pid) {
                        paper_ids.push(pid.clone());
                    }
                }
            }
        }
        let preview_cards = paper_ids
            .iter()
            .take(3)
            .filter_map(|pid| {
                let p = ws.paper(pid)?;
                Some(DragPaperCard {
                    lead: row_lead(p, ws, &self.accounts.models),
                    title: p.display_title().to_string(),
                    status: p.status(),
                })
            })
            .collect();
        // Measured from the row itself, not from any section line above it.
        let lead = point(px(0.), px(self.row_lead_space(slot)));
        let grab = self
            .list_state
            .bounds_for_item(slot)
            .map_or(point(px(40.), px(20.)), |b| at - b.origin - lead);
        self.paper_drag = Some(PaperDrag {
            paper_id: id.to_string(),
            paper_ids,
            preview_cards,
            title: entry.display_title().to_string(),
            authors_year: entry.paper.authors_year.clone(),
            origin: at,
            cursor: at,
            grab,
            aim: DragAim::Pressed,
            flow: None,
            hint: None,
            offer_pin: false,
            vel_x: 0.0,
            last_move_at: None,
        });
    }

    /// The pointer moved with a row pressed.
    pub fn drag_paper(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &self.paper_drag else {
            return;
        };
        let moved = f32::from(at.x - drag.origin.x).hypot(f32::from(at.y - drag.origin.y));
        let starting = drag.aim == DragAim::Pressed;
        if starting && moved < DRAG_START {
            return;
        }
        let Some(ws) = self.workspace.as_ref() else {
            self.paper_drag = None;
            cx.notify();
            return;
        };
        let mut dragged = None;
        let mut dragged_slots = Vec::with_capacity(drag.paper_ids.len());
        for (slot, &row) in self.list_rows.iter().enumerate() {
            if let ListRow::Paper(idx) = row
                && let Some(entry) = ws.papers.get(idx)
            {
                let pid = entry.paper.id.as_str();
                if pid == drag.paper_id {
                    dragged = Some(slot);
                    dragged_slots.push(slot);
                } else if drag.paper_ids.len() > 1 && drag.contains(pid) {
                    dragged_slots.push(slot);
                }
            }
        }
        let Some(dragged) = dragged else {
            // The paper left the list while it was held.
            self.paper_drag = None;
            cx.notify();
            return;
        };
        let x = f32::from(at.x);
        let slack = if drag.aim == DragAim::Remove {
            RETURN_SLACK
        } else {
            0.0
        };
        let outside =
            x > self.drawn_sidebar_w + PULL_OUT_RIGHT - slack || x < slack - PULL_OUT_LEFT;
        let dy = f32::from(at.y - drag.origin.y);
        let offer_pin = drag.offer_pin || (!outside && dy < -OFFER_PIN);
        let now = cx.background_executor().now();
        let next_vel_x = match drag.last_move_at {
            Some(prev_at) => {
                let dt = now.duration_since(prev_at).as_secs_f32();
                if dt > 0.12 {
                    0.0
                } else {
                    let instant = f32::from(at.x - drag.cursor.x) / dt.max(0.006);
                    (drag.vel_x * 0.65 + instant * 0.35).clamp(-1400.0, 1400.0)
                }
            }
            None => 0.0,
        };
        let flow = (!outside).then(|| {
            let rows = self.flow_rows();
            let view = self.list_state.viewport_bounds();
            let scroll = self.list_scroll(&rows);
            let pointer = f32::from(at.y - view.origin.y) + scroll;
            plan_batch(
                &rows,
                dragged,
                &dragged_slots,
                Pull {
                    card_top: pointer - f32::from(drag.grab.y),
                    pointer,
                    moved: dy,
                    scroll,
                    view_h: f32::from(view.size.height),
                    offer_pin,
                },
            )
        });
        if let Some(drag) = &mut self.paper_drag {
            drag.cursor = at;
            drag.vel_x = next_vel_x;
            drag.last_move_at = Some(now);
            drag.offer_pin = offer_pin;
            drag.aim = flow
                .as_ref()
                .map_or(DragAim::Remove, |flow| DragAim::Insert {
                    zone: flow.zone,
                    at: flow.at,
                });
            if let Some(flow) = &flow {
                drag.hint = flow.zone.hint(flow.from);
            }
            drag.flow = flow;
        }
        if starting {
            self.glide.generation += 1;
            self.glide.from.clear();
            self.pin_motion = None;
            self.hovered_paper = None;
            self.list_menu = None;
            self.paper_menu = None;
        }
        cx.notify();
    }

    /// The button came up. A press that never became a drag is left to the row's click.
    pub fn drop_paper(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.paper_drag.take() else {
            return;
        };
        match drag.aim {
            DragAim::Pressed => return,
            DragAim::Insert { .. } => self.land_paper(drag, cx),
            DragAim::Remove => {
                self.commit_note(cx);
                if drag.paper_ids.len() <= 1 {
                    self.confirm_remove_paper(&drag.paper_id, cx);
                } else {
                    let mut removed = 0usize;
                    for id in &drag.paper_ids {
                        if self
                            .workspace
                            .as_ref()
                            .and_then(|ws| ws.paper(id))
                            .is_some()
                        {
                            self.confirm_remove_paper(id, cx);
                            removed += 1;
                        }
                    }
                    if removed > 1 {
                        self.removed_paper = None;
                        self.clear_multi_select(cx);
                        self.notice(format!("Removed {removed} papers from project"), cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Do what the drop meant, then let every row travel from where it was drawn.
    fn land_paper(&mut self, drag: PaperDrag, cx: &mut Context<Self>) {
        let Some(flow) = &drag.flow else {
            return;
        };
        let mut was: HashMap<String, f32> = self
            .list_rows
            .iter()
            .zip(&flow.tops)
            .map(|(&row, &top)| (self.row_key(row), top))
            .collect();
        let view_top = self.list_state.viewport_bounds().origin.y;
        let card = f32::from(drag.cursor.y - drag.grab.y - view_top) + self.list_scroll_now();
        for (i, id) in drag.paper_ids.iter().enumerate() {
            was.insert(id.clone(), card + (i.min(2) as f32) * STACK_PEEK_Y);
        }

        if drag.paper_ids.len() <= 1 {
            if flow.zone != flow.from || flow.at != flow.from_at {
                let beside = flow
                    .beside
                    .map(|(row, below)| (self.row_key(self.list_rows[row]), below));
                self.move_to_zone(&drag.paper_id, flow.zone, flow.from, beside, cx);
            }
        } else {
            let mut next_beside = flow
                .beside
                .map(|(row, below)| (self.row_key(self.list_rows[row]), below));
            if flow.zone == DropZone::Settled {
                let mut settled_count = 0usize;
                for id in &drag.paper_ids {
                    let already_settled = self
                        .workspace
                        .as_ref()
                        .and_then(|ws| ws.paper(id))
                        .is_none_or(|e| e.paper.settled);
                    if !already_settled && self.set_settled(id, true, cx) {
                        settled_count += 1;
                    }
                }
                self.row_flash = None;
                self.clear_multi_select(cx);
                if settled_count > 0 {
                    let label = if settled_count == 1 {
                        "Settled".to_string()
                    } else {
                        format!("Settled {settled_count} papers")
                    };
                    self.notice(label, cx);
                }
            } else {
                for id in &drag.paper_ids {
                    let paper_from = self
                        .workspace
                        .as_ref()
                        .and_then(|ws| ws.paper(id))
                        .map(|e| {
                            if e.paper.settled {
                                DropZone::Settled
                            } else if e.paper.pinned {
                                DropZone::Pinned
                            } else {
                                DropZone::Active
                            }
                        })
                        .unwrap_or(flow.from);
                    self.move_to_zone(id, flow.zone, paper_from, next_beside.clone(), cx);
                    next_beside = Some((id.clone(), true));
                }
            }
        }

        self.sync_list();
        let mut y = 0.0;
        let mut from = HashMap::new();
        for (row, &at) in self.flow_rows().iter().zip(&self.list_rows) {
            let key = self.row_key(at);
            y += row.lead;
            if let Some(was) = was.get(&key) {
                from.insert(key, was - y);
            }
            y += row.height;
        }
        self.glide.generation += 1;
        self.glide.from = from;
        let generation = self.glide.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GLIDE).await;
            let _ = this.update(cx, |this, cx| {
                if this.glide.generation == generation {
                    this.glide.from.clear();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn cancel_paper_drag(&mut self, cx: &mut Context<Self>) {
        if self.paper_drag.take().is_some() {
            cx.notify();
        }
    }

    /// The section headings of a drag, over the list. The one about to change the paper is blue.
    pub fn render_drop_heads(&self, t: Palette) -> Vec<AnyElement> {
        let Some(flow) = self.paper_drag.as_ref().and_then(|d| d.flow.as_ref()) else {
            return Vec::new();
        };
        let scroll = self.list_scroll_now();
        let view_h = f32::from(self.list_state.viewport_bounds().size.height);
        flow.heads
            .iter()
            .map(|&(zone, top)| {
                let moving = flow.zone != flow.from;
                let target = moving && zone == flow.zone;
                // The held card can cover the Pinned heading. The line under that section
                // stays in view.
                let edge = moving && flow.zone == DropZone::Pinned && zone == DropZone::Active;
                let color = if target { t.accent_text } else { t.text_muted };
                let line = if target || edge {
                    t.accent_text
                } else {
                    t.selected_fill
                };
                let at = (top - scroll).clamp(0.0, (view_h - HEAD_H).max(0.0));
                let waiting = at != top - scroll;
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(HEAD_H))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(crate::ui::ui_px(11.5))
                    .text_color(color)
                    .when(waiting, |el| el.bg(t.sidebar_solid))
                    .child(zone.label())
                    .child(div().flex_1().h(px(1.)).bg(line))
                    .with_spring(
                        (zone.label(), self.glide.generation),
                        SpringAnimation::new(SpringConfig::new(520.0, 40.0, 1.0)).to(at),
                        |el, y| el.top(px(y)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// While a paper (or multi-selected batch) is held, the full-window overlay owns pointer
    /// tracking and renders a non-occluding floating preview stack.
    pub fn render_paper_drag(&self, t: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let drag = self
            .paper_drag
            .as_ref()
            .filter(|drag| drag.aim != DragAim::Pressed)?;
        let card_w = (self.drawn_sidebar_w - 20.0).clamp(180.0, 320.0);
        let removing = drag.aim == DragAim::Remove;
        let count = drag.paper_ids.len().max(1);
        let trailing_count = drag.preview_cards.len().saturating_sub(1);
        let sway = if cx.reduce_motion() {
            0.0
        } else {
            (-drag.vel_x * 0.012).clamp(-MAX_SWAY_X, MAX_SWAY_X)
        };

        let lead_status = drag
            .preview_cards
            .first()
            .map(|c| c.status)
            .unwrap_or(RowStatus::Unscreened);
        let lead_line = if count > 1 {
            let extra = count - 1;
            if extra == 1 {
                "+ 1 other paper".to_string()
            } else {
                format!("+ {extra} other papers")
            }
        } else {
            drag.preview_cards
                .first()
                .map(|c| c.lead.clone())
                .or_else(|| drag.authors_year.clone())
                .unwrap_or_default()
        };
        let lead_title = drag
            .preview_cards
            .first()
            .map(|c| c.title.clone())
            .unwrap_or_else(|| drag.title.clone());
        // Lead card has fixed height and NO `.occlude()`, so mouse moves always reach the
        // full-window `#paper-drag` tracking layer underneath.
        let lead_card = drag_card_surface(t)
            .absolute()
            .top_0()
            .left_0()
            .w(px(card_w))
            .h(px(LEAD_CARD_H))
            .px(px(10.))
            .py(px(6.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.))
            .child(
                div()
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .w(px(12.))
                            .h(px(16.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(status_dot(lead_status, t)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_secondary)
                            .child(lead_line),
                    )
                    .children(drag.hint.map(|hint| {
                        div()
                            .flex_shrink_0()
                            .text_size(crate::ui::ui_px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.accent_text)
                            .child(hint)
                    })),
            )
            .child(
                div()
                    .pl(px(18.))
                    .truncate()
                    .text_size(crate::ui::ui_px(12.5))
                    .line_height(crate::ui::ui_px(16.))
                    .text_color(t.text)
                    .child(lead_title),
            )
            .child(removal_face(count, t).with_spring(
                "drag-removal",
                // Settles in about a ninth of a second.
                SpringAnimation::new(SpringConfig::new(1800.0, 85.0, 1.0)).to(if removing {
                    1.0
                } else {
                    0.0
                }),
                |el, shown| el.opacity(shown.clamp(0.0, 1.0)),
            ));

        // Up to 2 tightly tucked, fully opaque deck edges sit behind the lead card so the
        // selection reads as one hooked bundle with zero PDF text bleeding through.
        let mut stack = div()
            .relative()
            .w(px(card_w))
            .h(px(LEAD_CARD_H + trailing_count as f32 * STACK_PEEK_Y));
        for depth in (1..=trailing_count).rev() {
            let offset_y = depth as f32 * STACK_PEEK_Y;
            let inset_x = depth as f32 * STACK_INSET_X;
            let offset_x = inset_x + sway * (0.45 * depth as f32);
            let sub_w = (card_w - 2.0 * inset_x).max(140.0);
            let back = drag_card_surface(t)
                .absolute()
                .top(px(offset_y))
                .left(px(offset_x))
                .w(px(sub_w))
                .h(px(LEAD_CARD_H))
                .overflow_hidden()
                .when(removing, |el| {
                    el.border(px(0.5))
                        .border_color(t.red.opacity(0.45))
                        .child(div().size_full().bg(t.red_soft))
                });
            stack = stack.child(back);
        }
        stack = stack.child(lead_card);
        if count > 1 {
            let badge_bg = if removing { t.red } else { t.accent };
            let badge_fg = if removing { t.primary_fg } else { t.accent_fg };
            stack = stack.child(
                div()
                    .absolute()
                    .top(px(-8.))
                    .right(px(-8.))
                    .min_w(px(20.))
                    .h(px(20.))
                    .px(px(6.))
                    .rounded(px(10.))
                    .bg(badge_bg)
                    .text_color(badge_fg)
                    .text_size(crate::ui::ui_px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .shadow(vec![t.card_shadow()])
                    .child(count.to_string()),
            );
        }

        let position = drag.cursor - drag.grab;
        let release = |this: &mut Self, ev: &MouseUpEvent, cx: &mut Context<Self>| {
            this.drag_paper(ev.position, cx);
            this.drop_paper(cx);
        };
        Some(
            div()
                .id("paper-drag")
                .absolute()
                .inset_0()
                .block_mouse_except_scroll()
                .cursor(CursorStyle::ClosedHand)
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.drag_paper(ev.position, cx);
                    } else {
                        // A release that never arrived must not remove anything.
                        this.cancel_paper_drag(cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, ev, _, cx| release(this, ev, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(move |this, ev, _, cx| release(this, ev, cx)),
                )
                .child(
                    deferred(
                        anchored()
                            .position(position)
                            .snap_to_window_with_margin(px(8.))
                            .child(stack),
                    )
                    .with_priority(3),
                )
                .into_any_element(),
        )
    }
}

/// Visual styling of a floating drag card with NO `.occlude()`, so pointer events pass
/// straight through to the full-window `#paper-drag` tracker.
fn drag_card_surface(t: Palette) -> Div {
    div()
        .rounded(px(10.))
        .bg(t.popover_bg)
        .border(px(0.5))
        .border_color(t.island_ring)
        .shadow(vec![t.popover_shadow()])
}

/// Covers a dragged card once letting go would remove its paper(s). It takes the card's size.
fn removal_face(count: usize, t: Palette) -> Div {
    let heading = if count > 1 {
        format!("Remove {count} papers")
    } else {
        "Remove from project".to_string()
    };
    let detail = if count > 1 {
        "PDF files stay on disk"
    } else {
        "PDF file stays on disk"
    };
    div()
        .absolute()
        .inset_0()
        .rounded(px(10.))
        // Opaque under the tint, so the paper's own text does not show through.
        .bg(t.popover_bg)
        .child(
            div()
                .size_full()
                .rounded(px(10.))
                .border(px(1.))
                .border_color(t.red)
                .bg(t.red_soft)
                .px(px(11.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon(IconName::Trash, 16., t.red))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(crate::ui::ui_px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.red)
                                .child(heading),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(crate::ui::ui_px(11.5))
                                .text_color(t.text_secondary)
                                .child(detail),
                        ),
                ),
        )
}
