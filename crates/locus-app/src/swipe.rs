//! Swiping between projects. One offset moves all three panels, with the neighboring project
//! beside them. It follows the fingers, then springs home once they lift.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Context, Hsla, Pixels, Point, RenderImage, ScrollEvent, SpringConfig, SpringState, Task,
    TouchPhase, Window, px,
};
use locus_core::{Criterion, DualViewLens, Flag, Project, ScreenerSlot, is_criterion_stale};
use locus_pdf::{NormRect, PdfDocument};

use crate::app::{ChatContext, HighlightSource, LocusApp};
use crate::island::text_width;
use crate::page_cache::PageKey;
use crate::pdf_loader::draw_page;
use crate::sidebar::row_lead;
use crate::workspace::{
    ListFilter, ListSort, PaperEntry, PdfState, RowStatus, ThinkingStep, Workspace,
};

/// The share of the sidebar a slow swipe must cross to change project.
const COMMIT: f32 = 0.50;
/// A flick changes project from this share, if the fingers were still moving this fast.
const FLICK_PROGRESS: f32 = 0.22;
const FLICK_SPEED: f32 = 10.0;
/// A pause this long ends the glide that follows a release.
pub(crate) const SWIPE_REST: Duration = Duration::from_millis(220);
/// Wheels don't say when they stop, so a pause does.
pub(crate) const WHEEL_SETTLE: Duration = Duration::from_millis(140);
/// Trackpads say when the fingers lift. This only covers a lost event, so resting fingers are
/// never taken for lifted ones.
pub(crate) const LIFT_FALLBACK: Duration = Duration::from_secs(10);
/// Past the first or last project the panels give only this much, up to `EDGE_MAX`.
pub(crate) const EDGE_GIVE: f32 = 0.22;
pub(crate) const EDGE_MAX: f32 = 48.0;
/// The gap between the two project names crossing in the pill.
pub const TITLE_GAP: f32 = 14.0;
/// Enough rows of the neighboring project to fill the sidebar.
const PEEK_ROWS: usize = 30;

pub(crate) struct AxisBias {
    pub ratio: f32,
    pub min: f32,
    pub give_up: f32,
}

pub(crate) const SIDEBAR_AXIS: AxisBias = AxisBias {
    ratio: 1.15,
    min: 1.5,
    give_up: f32::INFINITY,
};

pub(crate) const RAIL_AXIS: AxisBias = AxisBias {
    ratio: 1.35,
    min: 3.0,
    give_up: 6.0,
};

/// What the movement so far means. `Pending` holds it.
pub(crate) fn lock_axis(ax: f32, ay: f32, bias: &AxisBias) -> ScrollAxis {
    if ax > ay * bias.ratio && ax > bias.min {
        ScrollAxis::Horizontal
    } else if (ay > ax * 1.15 && ay > 2.5) || (ay > 4.0 && ay >= ax) || ax.max(ay) > bias.give_up {
        ScrollAxis::Vertical
    } else {
        ScrollAxis::Pending
    }
}

/// One frame of the (420, 41, 1) spring, at most 1/30s, never past the target.
pub(crate) fn step_home(offset: f32, velocity: f32, target: f32, elapsed: f32) -> (f32, f32) {
    let spring = SpringConfig::new(420.0, 41.0, 1.0);
    let from = SpringState {
        position: offset,
        velocity,
    };
    let next = spring.step(from, target, elapsed.min(1.0 / 30.0));
    // Overshooting would open a gap beside the panels.
    let crossed = (next.position - target) * (from.position - target) < 0.0;
    if crossed || spring.is_settled(next, target, 0.5) {
        (target, 0.0)
    } else {
        (next.position, next.velocity)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipePhase {
    /// The fingers are down and the panels follow them.
    Dragging,
    /// Let go far enough. Gliding on while the next project loads.
    Committing,
    /// Let go. The panels spring home, and the trackpad's glide is ignored.
    Released,
}

/// Which gesture axis currently owns trackpad scrolling over the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollAxis {
    /// Gesture just began; waiting for clear horizontal or vertical intent.
    Pending,
    /// Locked to horizontal project swiping; vertical list scrolling is blocked.
    Horizontal,
    /// Locked to vertical list scrolling; horizontal swipe stays inactive until gesture ends.
    Vertical,
}

/// A two-finger swipe over the sidebar, from project to project.
pub struct SwipeGesture {
    /// Where the open project is drawn, in sidebar pixels, left of rest when negative.
    pub offset_x: f32,
    velocity: f32,
    pub phase: SwipePhase,
    axis: ScrollAxis,
    accum_x: f32,
    accum_y: f32,
    last_dx: f32,
    last_at: Instant,
    stepped_at: Instant,
    /// How far the fingers have gone, before the give at either end.
    travel: f32,
    /// The device marks where the gesture starts and ends.
    phased: bool,
    /// The width of the open project's name, and how far the names travel to trade places.
    pub title_w: f32,
    pub title_travel: f32,
    pub peek: Option<SwipePeek>,
    /// Releases the swipe if the events just stop.
    settle: Option<Task<()>>,
}

/// The project beside the open one.
pub struct SwipePeek {
    /// 1 for the project after, -1 for the one before.
    pub dir: i8,
    pub project_id: String,
    pub title_w: f32,
    /// `None` until it has been read.
    pub data: Option<Arc<AdjacentProjectPeek>>,
}

/// What another project looks like, kept small enough to hold both neighbors ready.
pub struct AdjacentProjectPeek {
    pub project_id: String,
    /// The symbol and name are for the right rail's next pass.
    #[allow(dead_code)]
    pub symbol: Option<String>,
    #[allow(dead_code)]
    pub name: String,
    /// The top active papers, in list order.
    pub sidebar_rows: Vec<PeekRow>,
    pub settled_count: usize,
    pub has_papers: bool,
    /// The paper the project opens on.
    pub pdf_paper_id: Option<String>,
    pub pdf_title: String,
    pub pdf_page_count: usize,
    pub pdf_page_dims: Vec<(f32, f32)>,
    pub pdf_first_page: Option<Arc<RenderImage>>,
    /// The other pages in view, and the scroll, of a project just swiped away from.
    pub pdf_more_pages: Vec<(usize, Arc<RenderImage>)>,
    pub pdf_scroll: Point<Pixels>,
    /// Highlights by page index, so they stay on the page while it moves.
    pub pdf_marks: Vec<(usize, NormRect, Hsla)>,
    /// Saved reading-return page (0-indexed) for passive "Back to p. N" during outgoing swipe.
    pub pdf_return_page: Option<usize>,
    pub rail: RailSnapshot,
    /// Kept open so the project switch has its pages at once.
    pdf: Option<PdfDocument>,
}

pub struct PeekRow {
    /// The small line above the title.
    pub authors_year: String,
    pub title: String,
    pub status: RowStatus,
    /// The paper the project has open.
    pub selected: bool,
    pub pinned: bool,
}

/// Everything the right rail shows of a project's open paper, on all three tabs, copied out
/// so it can be drawn beside the open one.
pub struct RailSnapshot {
    /// The open paper, without its document.
    pub entry: Option<PaperEntry>,
    pub criteria: Vec<Criterion>,
    pub flags: Vec<Flag>,
    /// The paper's text has been read, so its flag matches are known.
    pub text_read: bool,
    /// Criteria that changed after the paper was analyzed.
    pub outdated: HashSet<String>,
    pub expanded: HashSet<String>,
    pub dual_lens: DualViewLens,
    pub chat_slot: ScreenerSlot,
    pub highlight: Option<HighlightSource>,
    pub context: Option<ChatContext>,
    /// The answer being written: its message and the steps so far.
    pub reply: Option<(String, Vec<ThinkingStep>)>,
    pub chat_scroll: Pixels,
    pub criteria_scroll: Pixels,
    pub flags_scroll: Pixels,
}

impl RailSnapshot {
    /// The paper as a project opens it: at the top, with everything closed.
    fn of(ws: &Workspace) -> Self {
        let entry = ws.current().map(|entry| {
            let mut copy = entry.clone();
            copy.pdf = PdfState::Unloaded;
            copy
        });
        Self {
            text_read: ws.current().is_some_and(|e| e.pdf.text().is_some()),
            highlight: entry
                .as_ref()
                .filter(|e| !ws.is_blinded(e, &HashSet::new()))
                .and_then(|e| e.opening_citation())
                .map(|c| HighlightSource::citation(c)),
            entry,
            criteria: ws.criteria.clone(),
            flags: ws.flags.clone(),
            outdated: HashSet::new(),
            expanded: HashSet::new(),
            dual_lens: DualViewLens::Both,
            chat_slot: ScreenerSlot::Primary,
            context: None,
            reply: None,
            chat_scroll: px(0.),
            criteria_scroll: px(0.),
            flags_scroll: px(0.),
        }
    }
}

impl AdjacentProjectPeek {
    fn of(
        ws: &Workspace,
        catalog: &locus_ai::ProviderModels,
        filter: ListFilter,
        sort: ListSort,
        query: &str,
        skip: usize,
    ) -> Self {
        let listing = ws.listing(filter, sort, query);
        let sidebar_rows = listing
            .active
            .iter()
            .skip(skip)
            .take(PEEK_ROWS)
            .map(|&i| {
                let entry = &ws.papers[i];
                PeekRow {
                    authors_year: row_lead(entry, ws, catalog),
                    title: entry.display_title().to_string(),
                    status: entry.status_for(ws.is_blinded(entry, &HashSet::new())),
                    selected: i == ws.selected,
                    pinned: entry.paper.pinned,
                }
            })
            .collect();
        let entry = ws.current();
        let pdf = entry.and_then(|e| e.pdf.document().cloned());
        Self {
            project_id: ws.project.id.clone(),
            symbol: ws.project.symbol.clone(),
            name: ws.project.name.clone(),
            sidebar_rows,
            settled_count: listing.settled.len(),
            has_papers: !ws.papers.is_empty(),
            pdf_paper_id: entry.map(|e| e.paper.id.clone()),
            pdf_title: entry.map_or_else(String::new, |e| e.display_title().to_string()),
            pdf_page_count: entry.map_or(0, |e| e.paper.page_count as usize),
            pdf_page_dims: pdf
                .as_ref()
                .map_or_else(Vec::new, |pdf| pdf.all_page_dimensions().to_vec()),
            pdf_first_page: None,
            pdf_more_pages: Vec::new(),
            pdf_scroll: Point::default(),
            pdf_marks: Vec::new(),
            pdf_return_page: None,
            rail: RailSnapshot::of(ws),
            pdf,
        }
    }
}

impl LocusApp {
    /// How far the swipe has gone, from -1 (the next project in place) to 1 (the previous one).
    pub fn swipe_progress(&self) -> f32 {
        self.swipe.as_ref().map_or(0.0, |s| {
            (s.offset_x / self.drawn_sidebar_w).clamp(-1.0, 1.0)
        })
    }

    /// The project coming into view, the swipe's progress, and the side it lies on. A panel
    /// `w` wide draws itself `progress * w` over and this project `(progress + dir) * w` over.
    pub fn swipe_peek(&self) -> Option<(&AdjacentProjectPeek, f32, i8)> {
        let progress = self.swipe_progress();
        let peek = self.swipe.as_ref()?.peek.as_ref()?;
        let data = peek.data.as_deref()?;
        (progress != 0.0).then_some((data, progress, peek.dir))
    }

    /// Two fingers sideways over the sidebar pull the neighboring project into view.
    ///
    /// Runs in the capture phase so that once a gesture commits horizontally (or while a
    /// swipe is still committing/settling), returning `true` tells the caller to stop
    /// propagation before the inner paper list can scroll vertically.
    pub fn on_swipe(
        &mut self,
        ev: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            return false;
        };
        // Scrolling while a paper is held only moves the list under it.
        if self.projects.len() < 2 || self.paper_drag.is_some() || self.project_drag.is_some() {
            return false;
        }
        let delta = ev.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let now = cx.background_executor().now();
        let starting = ev.touch_phase == TouchPhase::Started;
        let ending = matches!(ev.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);

        // A swipe that is committing or still springing/gliding keeps ownership of scroll
        // events so post-release momentum or vertical drift cannot scroll the paper list.
        if let Some(swipe) = &mut self.swipe
            && swipe.phase != SwipePhase::Dragging
        {
            let returning = swipe.offset_x != 0.0;
            let vertical_drift = returning && dx.abs() <= dy.abs();
            let gliding = swipe.phase == SwipePhase::Committing
                || vertical_drift
                || (!starting && now.duration_since(swipe.last_at) <= SWIPE_REST);
            if gliding {
                swipe.last_at = now;
                return true;
            }
            if !returning && ending {
                return false;
            }
        }

        // Once a gesture locks vertically, leave it to the paper list until the gesture ends.
        if let Some(swipe) = &self.swipe
            && swipe.phase == SwipePhase::Dragging
            && swipe.axis == ScrollAxis::Vertical
        {
            let wheel_expired = !swipe.phased && now.duration_since(swipe.last_at) > WHEEL_SETTLE;
            if ending {
                self.swipe = None;
                return false;
            }
            if !starting && !wheel_expired {
                if let Some(swipe) = &mut self.swipe {
                    swipe.last_at = now;
                }
                return false;
            }
            self.swipe = None;
        }

        if ending {
            let was_horizontal = self.swipe.as_ref().is_some_and(|s| {
                s.phase == SwipePhase::Dragging && s.axis == ScrollAxis::Horizontal
            });
            if was_horizontal {
                self.release_swipe(cx);
                return true;
            }
            if self
                .swipe
                .as_ref()
                .is_some_and(|s| s.phase == SwipePhase::Dragging && s.offset_x == 0.0)
            {
                self.swipe = None;
            }
            return false;
        }

        let is_dragging = self
            .swipe
            .as_ref()
            .is_some_and(|s| s.phase == SwipePhase::Dragging);
        if !is_dragging {
            // Fingers that come back catch the panels where they are.
            let caught = self.swipe.take().filter(|s| s.offset_x != 0.0);
            let carried = caught.as_ref().map_or(0.0, |s| s.offset_x);
            let initial_axis = if carried != 0.0 {
                ScrollAxis::Horizontal
            } else {
                ScrollAxis::Pending
            };
            let title_w = self.title_width(&open, window);
            self.swipe = Some(SwipeGesture {
                offset_x: carried,
                velocity: 0.0,
                phase: SwipePhase::Dragging,
                axis: initial_axis,
                accum_x: 0.0,
                accum_y: 0.0,
                last_dx: 0.0,
                last_at: now,
                stepped_at: now,
                travel: carried,
                phased: starting,
                title_w,
                title_travel: caught
                    .as_ref()
                    .map_or(title_w + TITLE_GAP, |s| s.title_travel),
                peek: caught.and_then(|s| s.peek),
                settle: None,
            });
            if carried != 0.0 {
                cx.notify();
            }
        }

        let mut effective_dx = dx;
        {
            let Some(swipe) = &mut self.swipe else {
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
                    swipe.accum_x += dx;
                    swipe.accum_y += dy;
                    let ax = swipe.accum_x.abs();
                    let ay = swipe.accum_y.abs();
                    match lock_axis(ax, ay, &SIDEBAR_AXIS) {
                        ScrollAxis::Horizontal => {
                            swipe.axis = ScrollAxis::Horizontal;
                            effective_dx = swipe.accum_x;
                        }
                        ScrollAxis::Vertical => {
                            swipe.axis = ScrollAxis::Vertical;
                            return false;
                        }
                        ScrollAxis::Pending => {
                            // Hold tiny ambiguous initial movement briefly so the list does not
                            // jitter vertically before horizontal intent settles.
                            return true;
                        }
                    }
                }
            }
        }
        if effective_dx == 0.0 {
            return true;
        }

        let width = self.drawn_sidebar_w;
        let Some(travel) = self
            .swipe
            .as_ref()
            .map(|s| (s.travel + effective_dx).clamp(-width, width))
        else {
            return true;
        };
        let dir: i8 = if travel < 0.0 { 1 } else { -1 };
        let neighbor = self.neighbor(&open, dir).cloned();
        let neighbor_w = neighbor
            .as_ref()
            .map_or(0.0, |p| self.title_width(&p.id, window));
        let Some(swipe) = &mut self.swipe else {
            return true;
        };
        swipe.travel = travel;
        // The two names trade places a gap apart, so the one on the left sets the distance.
        let left_w = if dir < 0 && neighbor.is_some() {
            neighbor_w
        } else {
            swipe.title_w
        };
        swipe.title_travel = left_w + TITLE_GAP;
        swipe.last_dx = effective_dx;
        swipe.last_at = now;
        swipe.offset_x = if neighbor.is_some() {
            travel
        } else {
            (travel * EDGE_GIVE).clamp(-EDGE_MAX, EDGE_MAX)
        };
        let wait = if swipe.phased {
            LIFT_FALLBACK
        } else {
            WHEEL_SETTLE
        };
        swipe.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.release_swipe(cx));
        }));
        let peeked = swipe.peek.as_ref().map(|peek| peek.project_id.as_str());
        match neighbor {
            None => swipe.peek = None,
            Some(project) if peeked != Some(project.id.as_str()) => {
                swipe.peek = Some(SwipePeek {
                    dir,
                    project_id: project.id.clone(),
                    title_w: neighbor_w,
                    data: self
                        .peeks
                        .iter()
                        .find(|p| p.project_id == project.id)
                        .cloned(),
                });
                // What is held ready may be out of date.
                self.load_peek(project, cx);
            }
            Some(_) => {}
        }
        cx.notify();
        true
    }

    fn neighbor(&self, of: &str, dir: i8) -> Option<&Project> {
        let at = self.projects.iter().position(|p| p.id == of)?;
        self.projects.get(at.checked_add_signed(isize::from(dir))?)
    }

    /// The fingers lifted. Change project if they got far enough, or else spring back.
    fn release_swipe(&mut self, cx: &mut Context<Self>) {
        let width = self.drawn_sidebar_w;
        let now = cx.background_executor().now();
        if self
            .swipe
            .as_ref()
            .is_some_and(|s| s.phase == SwipePhase::Dragging && s.axis != ScrollAxis::Horizontal)
        {
            self.swipe = None;
            return;
        }
        let Some(swipe) = self
            .swipe
            .as_mut()
            .filter(|s| s.phase == SwipePhase::Dragging)
        else {
            return;
        };
        let progress = swipe.offset_x.abs() / width;
        let flicked = progress >= FLICK_PROGRESS
            && swipe.last_dx.abs() >= FLICK_SPEED
            && swipe.last_dx.signum() == swipe.offset_x.signum();
        swipe.stepped_at = now;
        // The fingers' speed, for one event per frame.
        swipe.velocity = (swipe.last_dx * 60.0).clamp(-2400.0, 2400.0);
        let target = swipe
            .peek
            .as_ref()
            .filter(|_| progress >= COMMIT || flicked)
            .map(|peek| peek.project_id.clone());
        match target {
            Some(id) => {
                swipe.phase = SwipePhase::Committing;
                self.open_project(&id, cx);
            }
            None => swipe.phase = SwipePhase::Released,
        }
        cx.notify();
    }

    /// The project a swipe was opening could not be.
    pub fn release_swipe_without_switching(&mut self) {
        if let Some(swipe) = &mut self.swipe {
            swipe.phase = SwipePhase::Released;
        }
    }

    /// Move the spring on by the time since the last frame.
    pub fn advance_swipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = self.drawn_sidebar_w;
        let now = cx.background_executor().now();
        let still = cx.reduce_motion();
        let Some(swipe) = self
            .swipe
            .as_mut()
            .filter(|s| s.phase != SwipePhase::Dragging)
        else {
            return;
        };
        let target = match (&swipe.peek, swipe.phase) {
            (Some(peek), SwipePhase::Committing) => -f32::from(peek.dir) * width,
            _ => 0.0,
        };
        if swipe.offset_x != target {
            if still {
                swipe.offset_x = target;
                swipe.velocity = 0.0;
            } else {
                // A slow frame, such as the one that opens a project, must not skip the motion.
                let elapsed = now.duration_since(swipe.stepped_at).as_secs_f32();
                let (pos, vel) = step_home(swipe.offset_x, swipe.velocity, target, elapsed);
                swipe.offset_x = pos;
                swipe.velocity = vel;
                if pos != target {
                    window.request_animation_frame();
                }
            }
        }
        swipe.stepped_at = now;
        if swipe.offset_x == 0.0 && swipe.phase == SwipePhase::Released {
            swipe.peek = None;
        }
    }

    /// Call before the open project is replaced by `next`. A swipe that asked for it carries
    /// on: the coordinates move to the new project and the old one becomes the neighbor.
    pub fn hand_over_swipe(&mut self, next: Option<&str>) {
        let committed = self.swipe.as_ref().is_some_and(|s| {
            s.phase == SwipePhase::Committing
                && s.peek.as_ref().map(|p| p.project_id.as_str()) == next
        });
        self.swiped_in = committed;
        if !committed {
            self.swipe = None;
            return;
        }
        let outgoing = self.outgoing_peek();
        let width = self.drawn_sidebar_w;
        let Some(swipe) = &mut self.swipe else {
            return;
        };
        let Some(peek) = &mut swipe.peek else {
            return;
        };
        swipe.offset_x += f32::from(peek.dir) * width;
        swipe.travel = swipe.offset_x;
        swipe.phase = SwipePhase::Released;
        peek.dir = -peek.dir;
        std::mem::swap(&mut swipe.title_w, &mut peek.title_w);
        peek.project_id = outgoing
            .as_ref()
            .map_or_else(String::new, |o| o.project_id.clone());
        peek.data = outgoing.map(Arc::new);
    }

    /// The open project as it is on screen now.
    pub(crate) fn outgoing_peek(&self) -> Option<AdjacentProjectPeek> {
        let ws = self.workspace.as_ref()?;
        let skip = self.list_state.logical_scroll_top().item_ix;
        let mut peek = AdjacentProjectPeek::of(
            ws,
            &self.accounts.models,
            self.list_filter,
            self.list_sort,
            &self.title_filter,
            skip,
        );
        if let Some(entry) = ws.current() {
            let layout = self.page_layout();
            let (top, bottom) = self.viewport_y();
            for page_idx in layout.near(top, bottom) {
                let marks = self.page_marks(page_idx, self.palette);
                peek.pdf_marks.extend(
                    marks
                        .into_iter()
                        .map(|(rect, color)| (page_idx, rect, color)),
                );
                let key = PageKey {
                    paper_id: entry.paper.id.clone(),
                    page_idx,
                    zoom_pct: self.drawn_zoom_pct,
                };
                match self.pages.get(&key) {
                    Some(image) if page_idx == 0 => peek.pdf_first_page = Some(image),
                    Some(image) => peek.pdf_more_pages.push((page_idx, image)),
                    None => {}
                }
            }
            peek.pdf_scroll = self.pdf_scroll.offset();
            peek.pdf_return_page = self
                .reading_return
                .as_ref()
                .filter(|(paper_id, ..)| *paper_id == entry.paper.id)
                .map(|&(_, page, ..)| page);
            let reply = self.replies.get(&entry.paper.id);
            peek.rail.reply = reply.map(|r| (r.message_id.clone(), r.steps.clone()));
        }
        // What was open, chosen and scrolled to leaves as it was.
        let rail = &mut peek.rail;
        rail.outdated = rail
            .criteria
            .iter()
            .filter(|c| self.criterion_is_outdated(&c.id))
            .map(|c| c.id.clone())
            .collect();
        rail.expanded = self.expanded_criteria.clone();
        rail.dual_lens = self.dual_lens;
        rail.chat_slot = self.chat_slot;
        rail.highlight = self.active_highlight.as_ref().map(|h| h.source.clone());
        rail.context = self.chat_context.clone();
        rail.chat_scroll = self.chat_scroll.offset().y;
        rail.criteria_scroll = self.criteria_scrolls[self.dual_lens.index()].offset().y;
        rail.flags_scroll = self.flags_scroll.offset().y;
        Some(peek)
    }

    /// Give a project just opened the document that was held ready, so its page shows at once.
    pub fn use_warm_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self
            .current()
            .filter(|e| matches!(e.pdf, PdfState::Unloaded))
        else {
            return;
        };
        let id = entry.paper.id.clone();
        let warm = self
            .peeks
            .iter()
            .find(|p| p.pdf_paper_id.as_ref() == Some(&id))
            .and_then(|p| p.pdf.clone());
        if let Some(pdf) = warm {
            self.read_opened_pdf(id, pdf, cx);
        }
    }

    /// Read both neighbors of the open project ahead of any swipe.
    pub fn warm_neighbors(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            self.peeks.clear();
            return;
        };
        let neighbors: Vec<Project> = [-1, 1]
            .into_iter()
            .filter_map(|dir| self.neighbor(&open, dir).cloned())
            .collect();
        self.peeks
            .retain(|p| neighbors.iter().any(|n| n.id == p.project_id));
        for project in neighbors {
            self.load_peek(project, cx);
        }
    }

    /// Read a neighboring project and draw its first page, off the UI thread.
    fn load_peek(&self, project: Project, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let catalog = self.accounts.models.clone();
        let (sort, query) = (self.list_sort, self.title_filter.clone());
        let zoom_pct = self.drawn_zoom_pct;
        let target_w = self.page_width_at(zoom_pct) * self.scale_factor;
        let last = self.last_papers.get(&project.id).cloned();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    // An unreadable project shows no preview. Opening it reports why.
                    let mut ws = Workspace::load(&store, project, last.as_deref()).ok()?;
                    let selected = ws.selected;
                    if let Some(entry) = ws.papers.get_mut(selected)
                        && !entry.paper.file_path.is_empty()
                        && let Ok(pdf) = PdfDocument::open(entry.paper.file_path.as_ref())
                    {
                        entry.paper.page_count = pdf.page_count() as u32;
                        entry.pdf = PdfState::Extracting { pdf };
                    }
                    let mut peek =
                        AdjacentProjectPeek::of(&ws, &catalog, ListFilter::All, sort, &query, 0);
                    let updated = store
                        .list_criterion_updated_times(&ws.project.id)
                        .unwrap_or_default();
                    let analyzed = ws.current().and_then(|e| e.paper.last_analyzed_at);
                    peek.rail.outdated = updated
                        .into_iter()
                        .filter(|&(_, at)| is_criterion_stale(at, analyzed))
                        .map(|(id, _)| id)
                        .collect();
                    // The quotes it opens with. Flag matches wait for the text to be read.
                    let entry = ws.current();
                    let blinded = entry.is_some_and(|e| ws.is_blinded(e, &HashSet::new()));
                    let opening = (!blinded)
                        .then(|| entry.and_then(|e| e.opening_citation()).map(|c| c.id.clone()))
                        .flatten();
                    let quotes: Vec<(usize, NormRect, bool)> = if blinded {
                        Vec::new()
                    } else {
                        entry
                            .into_iter()
                            .flat_map(|e| e.citations())
                            .flat_map(|c| {
                                let first = opening.as_ref() == Some(&c.id);
                                let page = c.page.saturating_sub(1) as usize;
                                c.rects.iter().map(move |&rect| (page, rect, first))
                            })
                            .collect()
                    };
                    Some((peek, quotes))
                })
                .await;
            let Some((mut peek, quotes)) = read else {
                return;
            };
            let key = peek.pdf_paper_id.clone().map(|paper_id| PageKey {
                paper_id,
                page_idx: 0,
                zoom_pct,
            });
            let Ok(cached) = this.update(cx, |this, _| {
                key.as_ref().and_then(|key| this.pages.get(key))
            }) else {
                return;
            };
            let mut drawn = None;
            if cached.is_none()
                && let Some(pdf) = peek.pdf.clone()
                && let Some((page_w, _)) = pdf.page_dimensions(0)
            {
                let scale = (target_w / page_w.max(1.0)).clamp(0.5, 4.0);
                drawn = cx
                    .background_executor()
                    .spawn(async move { draw_page(&pdf, 0, scale) })
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                peek.pdf_first_page = cached.or_else(|| drawn.as_ref().map(|d| d.0.clone()));
                if let (Some(key), Some(drawn)) = (key, drawn) {
                    this.pages.seed(key, drawn);
                }
                let t = this.palette;
                peek.pdf_marks = quotes
                    .into_iter()
                    .map(|(page, rect, first)| {
                        let color = if first { t.amber_hl } else { t.citation_hl };
                        (page, rect, color)
                    })
                    .collect();
                if let Some(entry) = &mut peek.rail.entry {
                    entry.job = this.screening.jobs().get(&entry.paper.id).cloned();
                    let reply = this.replies.get(&entry.paper.id);
                    peek.rail.reply = reply.map(|r| (r.message_id.clone(), r.steps.clone()));
                }
                let peek = Arc::new(peek);
                this.peeks.retain(|p| p.project_id != peek.project_id);
                this.peeks.push(peek.clone());
                // What is already on screen stays as it is for the rest of the swipe.
                if let Some(shown) = this.swipe.as_mut().and_then(|s| s.peek.as_mut())
                    && shown.project_id == peek.project_id
                    && shown.data.is_none()
                {
                    shown.data = Some(peek);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The width of a project's name in the pill.
    fn title_width(&self, project_id: &str, window: &Window) -> f32 {
        let Some(project) = self.projects.iter().find(|p| p.id == project_id) else {
            return 0.0;
        };
        let symbol = project.symbol.as_ref().map_or(0.0, |s| {
            let glyph = if s.starts_with(crate::ui::PROJECT_ICON_PREFIX) {
                13.0
            } else {
                text_width(s, 13., window)
            };
            glyph + 7.0
        });
        // The pill's padding, gap and chevron take the rest of the row.
        (symbol + text_width(&project.name, 13., window)).min(self.drawn_sidebar_w - 90.0)
    }
}
