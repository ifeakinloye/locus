//! The library side: the project pill, search and filters, the paper list with its settled
//! section and right-click menu, and the queue.

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::path::Path;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, App, ClickEvent, Context, CursorStyle,
    DispatchPhase, Div, ElementId, Entity, FontWeight, HitboxBehavior, Hsla, InteractiveElement,
    IntoElement, LineCap, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement,
    PathBuilder, PathStyle, Pixels, Point, RenderOnce, ScrollEvent, SharedString, SpringAnimation,
    SpringConfig, Stateful, StatefulInteractiveElement, StrokeOptions, Styled, Window, anchored,
    canvas, deferred, div, linear_color_stop, linear_gradient, list, point, px,
};
use gpui_component::input::Input;
use gpui_component::progress::ProgressCircle;
use gpui_kit_assets::IconName;
use locus_ai::ProviderKind;
use locus_ai::builtin::PowerNote;
use locus_core::{Decision, Project};

use crate::ai_bridge::{dual_conflict, parse_provider};
use crate::app::{
    FlashKind, FlashPhase, LocusApp, MAX_DENSITY, ResizeTarget, RowFlash, SettleMotion,
};
use crate::commands::Command;
use crate::drag::DragAim;
use crate::island::thinking_glyph;
use crate::modals::{ModalKind, ResetScope, ShareScope};
use crate::pdf_stage::progress_bar;
use crate::project_drag::PROJECT_ROW_H;
use crate::provider_limits::{
    LimitTone, format_checked_age, limit_status_with_daily_cap, now_epoch_secs,
};
use crate::theme::Palette;
use crate::ui::{
    ButtonKind, Presence, button, button_enabled, command_icon_button, command_icon_button_as,
    command_tooltip, command_tooltip_as, dot, field, filter_icon, icon, icon_button,
    icon_button_custom, menu_item, popover, presence, render_project_symbol, tooltip,
};
use crate::updater::{self, AssetKind, Release, UpdateState};
use crate::workspace::{ListFilter, ListSort, PaperEntry, PdfState, RowStatus, SettledFilter, Workspace};

/// How many settled papers show before "Show more".
pub const SETTLED_PAGE: usize = 15;
/// How far below its place a reopened row starts.
const REOPEN_FROM: f32 = 22.0;
/// How far a hand-settled row drops as it leaves.
const SETTLE_DROP: f32 = 20.0;
/// The room a section keeps above itself at rest, for the hairline that sets it apart.
pub const DIVIDER_H: f32 = 8.0;
/// How far down from its top edge a scrolled list dissolves into the sidebar (solid mode).
pub(crate) const TOP_FADE_H: f32 = 28.0;
/// How far up from its bottom edge the list fades out (solid mode).
pub(crate) const FADE_H: f32 = 36.0;
/// Dissolve reach for per-line opacity fading in Liquid Glass mode.
const GLASS_TOP_FADE_H: f32 = 44.0;
const GLASS_BOTTOM_FADE_H: f32 = 68.0;
/// Room after the last row, so that it can scroll clear of the bottom fade.
const LIST_TRAIL: f32 = 20.0;
/// The size of a hovered row's buttons and of their icons.
const ROW_ACTION: f32 = 18.0;
const ROW_ACTION_ICON: f32 = 11.0;
/// Leave room for the status beside pin, share, and settle on narrow sidebars.
const SETTLE_LABEL_MIN_WIDTH: f32 = 250.0;
/// The bulk bar spells out its last action from this width, and "selected" from the one below.
const BULK_LABEL_MIN_W: f32 = 316.0;
const BULK_COUNT_MIN_W: f32 = 264.0;
/// The room between the footer's parts.
const FOOT_GAP: f32 = 8.0;
/// Breathing room above the first stacked footer card (batch, formatting, bulk selection).
const FOOT_LEAD: f32 = 6.0;
/// Breathing room between the paper list and the single-line bottom utility bar at rest.
const FOOT_REST_LEAD: f32 = 12.0;
const BATCH_PREVIEW_H: f32 = 68.0;
const POWER_NOTE_H: f32 = 18.0;
const POWER_NOTE_GAP: f32 = 4.0;
const PREVIEW_CARD_GAP: f32 = 7.0;
const RETRY_BAR_H: f32 = 42.0;
/// The bar that acts on the picked papers.
const BULK_BAR_H: f32 = 40.0;
/// How long a status dot takes to turn into another.
const STATUS_FADE: Duration = Duration::from_millis(150);

/// The status a row last drew, so that only a real change fades.
struct SeenStatus {
    now: RowStatus,
    before: Option<(RowStatus, Instant)>,
}

/// A popover of the paper list. One is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListMenu {
    Filter,
    Add,
    /// Opened from the Settled header.
    Settled,
}

/// A paper on its way to its new place after being pinned or unpinned.
#[derive(Clone, Debug)]
pub struct PinMotion {
    pub paper_id: String,
    pub pinned: bool,
    pub from_slot: usize,
    pub to_slot: usize,
    /// The list's height, the farthest a row is shown travelling.
    pub reach: f32,
    /// Tells this motion from an earlier one of the same paper.
    pub serial: u64,
}

/// One row of the paper list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListRow {
    /// An index into the project's papers.
    Paper(usize),
    SettledHeader(usize),
    /// Settled papers not yet shown.
    More(usize),
}

/// The right-click menu of one paper.
#[derive(Clone)]
pub struct PaperMenu {
    pub paper_id: String,
    pub at: Point<Pixels>,
    /// Choosing which project to move it to.
    pub moving: bool,
}

pub fn decision_soft_color(decision: Decision, t: Palette) -> gpui::Hsla {
    match decision {
        Decision::Include => t.green_soft,
        Decision::Exclude => t.red_soft,
        Decision::Unsure => t.amber_soft,
    }
}

pub fn decision_color(decision: Decision, t: Palette) -> gpui::Hsla {
    match decision {
        Decision::Include => t.green,
        Decision::Exclude => t.red,
        Decision::Unsure => t.amber,
    }
}

#[derive(Clone, Copy)]
struct BulkBarView {
    count: usize,
    pinned: bool,
    settled: bool,
}

impl LocusApp {
    pub fn render_sidebar(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if !self.list_rows.is_empty()
            && f32::from(self.list_state.viewport_bounds().size.height) <= 1.0
        {
            // Ask for one follow-up frame once the list has laid out so edge fades see real bounds.
            window.request_animation_frame();
        }
        let (top_fade_strength, bottom_fade_strength) = self.sidebar_edge_fades();
        let list = div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .child(self.render_paper_list(top_fade_strength, bottom_fade_strength, t, cx))
            .children((top_fade_strength > 0.01).then(|| list_top_fade(t, top_fade_strength)))
            .children((bottom_fade_strength > 0.01).then(|| list_fade(t, bottom_fade_strength)))
            // Drawn over the fade, as a heading can wait at the bottom edge.
            .children(self.render_drop_heads(t));
        let pages = div()
            .relative()
            .left(px(self.swipe_progress() * self.drawn_sidebar_w))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.arrive(list, "slide-list", 18.0, 420.0))
            .children(self.render_peek_list(t));
        let view = cx.entity().downgrade();
        // Capture-phase scroll listener over the sidebar so horizontal project swipes lock the
        // axis and stop propagation before the inner paper list can scroll vertically.
        let swipe_capture = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_bounds, hitbox, window, _cx| {
                let view = view.clone();
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                        let consumed = view
                            .update(cx, |this, cx| this.on_swipe(ev, window, cx))
                            .unwrap_or(false);
                        if consumed {
                            cx.stop_propagation();
                        }
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        div()
            .id("sidebar")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.sidebar_bg)
            .px(px(10.))
            // Levels the utility strip with the right sidebar's last row.
            .pb(px(9.))
            .when(t.grain_opacity > 0.001, |el| {
                el.child(crate::theme::grain_layer(
                    self.grain_image.clone(),
                    t.grain_opacity,
                ))
            })
            .child(swipe_capture)
            .child(
                div()
                    .h(px(46.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        command_icon_button_as(
                            "hide-sidebar",
                            IconName::PanelLeft,
                            "Hide sidebar",
                            Command::ToggleSidebar,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    ),
            )
            .child(self.render_project_switcher(t, window, cx))
            .child(self.render_search_row(t, window, cx))
            .child(
                // Clips at the sidebar's edges, not at its padding.
                div()
                    .flex_1()
                    .min_h_0()
                    .mx(px(-10.))
                    .px(px(10.))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(pages),
            )
            .child(self.render_footer(t, window, cx))
    }

    /// The neighboring project's list, standing just off the sidebar's edge.
    fn render_peek_list(&self, t: Palette) -> Option<Div> {
        let (peek, _, dir) = self.swipe_peek()?;
        let density = self.row_density;
        let rows = peek.sidebar_rows.iter().enumerate().map(|(i, row)| {
            let after_pinned = i > 0 && !row.pinned && peek.sidebar_rows[i - 1].pinned;
            let trailing = if row.pinned {
                vec![
                    div()
                        .flex_shrink_0()
                        .child(icon(IconName::Pin, 11., t.text_muted))
                        .into_any_element(),
                ]
            } else {
                Vec::new()
            };
            let scale = self.ui_text_scale();
            let height = row_height_scaled(density, &row.title, self.drawn_sidebar_w, scale);
            let two_lines = density == 0 && height >= (58.0 * scale);
            div()
                .flex_shrink_0()
                .when(after_pinned, |el| el.child(section_rule(true, t)))
                .child(
                    div().pb(px(1.)).child(
                        div()
                            .h(px(height))
                            .px(px(6.))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .when(row.selected, |el| el.bg(selected_row_fill(t)))
                            .child(row_content(
                                density,
                                two_lines,
                                false,
                                false,
                                status_cell(
                                    ElementId::from(SharedString::from(format!(
                                        "peek-status-thinking-{i}"
                                    ))),
                                    row.status,
                                    t,
                                )
                                .into_any_element(),
                                row.authors_year.clone(),
                                row.title.clone(),
                                trailing,
                                RowEdgeFade::FULL,
                                t,
                            )),
                    ),
                )
        });
        let empty = peek.sidebar_rows.is_empty() && peek.settled_count == 0;
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w_full()
                .left(px(f32::from(dir) * self.drawn_sidebar_w))
                .overflow_hidden()
                .flex()
                .flex_col()
                .children(rows)
                .when(empty && peek.has_papers, |el| {
                    el.child(empty_list_note("No papers match", t))
                })
                .when(peek.settled_count > 0, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .child(section_rule(!peek.sidebar_rows.is_empty(), t))
                            .child(settled_header(peek.settled_count, false, t)),
                    )
                })
                .child(list_fade(t, 1.0)),
        )
    }

    // --- Project pill -----------------------------------------------------------------------

    fn render_project_switcher(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu = presence(
            "project-menu",
            self.project_menu_open.then_some(()),
            window,
            cx,
        );
        let project = self.workspace.as_ref().map(|ws| &ws.project);
        let name = project.map(|p| p.name.clone()).unwrap_or_default();
        let symbol = project.and_then(|p| p.symbol.clone());
        // The open name leaves and the neighbor's arrives as far as the swipe has gone.
        let progress = self.swipe_progress();
        let swipe = self.swipe.as_ref().filter(|_| progress != 0.0);
        let travel = swipe.map_or(0.0, |s| s.title_travel);
        let incoming = swipe.and_then(|swipe| {
            let peek = swipe.peek.as_ref()?;
            let next = self.projects.iter().find(|p| p.id == peek.project_id)?;
            let width = swipe.title_w + (peek.title_w - swipe.title_w) * progress.abs();
            let title = project_title(next.symbol.clone(), next.name.clone(), t)
                .absolute()
                .top_0()
                .left(px(f32::from(peek.dir) * travel))
                .w(px(peek.title_w + 1.0));
            Some((title, swipe.title_w, width))
        });
        let own = project_title(symbol, name, t);
        let (own, incoming, width) = match incoming {
            Some((title, own_w, width)) => (
                own.w(px(own_w + 1.0)).opacity(1.0 - progress.abs()),
                Some(title.opacity(progress.abs())),
                Some(width),
            ),
            None => (own, None, None),
        };
        let names = div()
            .relative()
            .left(px(progress * travel))
            .min_w_0()
            .child(own)
            .children(incoming);
        let title = self.arrive(div().min_w_0().child(names), "slide-title", 28.0, 480.0);
        let clip = div()
            .min_w_0()
            .overflow_hidden()
            .when_some(width, |el, width| el.w(px(width + 1.0)));
        let revealed = self.project_switcher_hovered || self.project_menu_open;
        let pill_spring = SpringConfig::new(500.0, 38.0, 1.0);
        let lead_spacer = div().flex_basis(px(0.)).min_w_0().with_spring(
            "project-pill-lead",
            SpringAnimation::new(pill_spring).to(if revealed { 0.0 } else { 1.0 }),
            |el, v| el.flex_grow(v.max(0.0)),
        );
        let actions = div()
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(7.))
            .child(
                icon_button(
                    "current-project-settings",
                    IconName::Settings,
                    "Project settings",
                    t,
                )
                .size(px(23.))
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_modal(ModalKind::Protocol, window, cx);
                })),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(icon(IconName::ChevronDown, 13., t.text_secondary)),
            )
            .with_spring(
                "project-pill-actions",
                SpringAnimation::new(pill_spring).to(if revealed { 1.0 } else { 0.0 }),
                |el, v| {
                    let v = v.clamp(0.0, 1.0);
                    el.w(px(44.0 * v)).ml(px(6.0 * v)).opacity(v)
                },
            );
        let right_spacer = div()
            .flex_grow(1.)
            .flex_shrink_0()
            .flex_basis(px(0.))
            .flex()
            .items_center()
            .justify_end()
            .child(actions)
            .with_spring(
                "project-pill-right-min",
                SpringAnimation::new(pill_spring).to(if revealed { 1.0 } else { 0.0 }),
                |el, v| el.min_w(px(50.0 * v.clamp(0.0, 1.0))),
            );
        let switcher_probe = self.tutorial_coach_active().then(|| {
            crate::tutorial::probe_target(
                &self.tutorial_targets,
                crate::tutorial::CoachTarget::ProjectSwitcher,
            )
        });
        let pill = div()
            .id("project-switcher")
            .relative()
            .h(px(32.))
            .w_full()
            .px(px(10.))
            .rounded(px(8.))
            .bg(t.hover_fill)
            .overflow_hidden()
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(move |s| s.bg(t.selected_fill))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.project_switcher_hovered != *hovered {
                    this.project_switcher_hovered = *hovered;
                    cx.notify();
                }
            }))
            .when(!self.project_menu_open, |el| {
                el.tooltip(command_tooltip(Command::SwitchProject, t))
            })
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.menu_was_open = this.project_menu_open;
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.dismiss_rail_menus();
                this.project_menu_open = !this.menu_was_open;
                cx.notify();
            }))
            .child(lead_spacer)
            .child(clip.child(title))
            .child(right_spacer)
            .children(switcher_probe);
        #[cfg(test)]
        let pill = pill.relative().child(
            canvas(
                |bounds, _, _| test_probes::SWITCHER_BOUNDS.set(Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

        let open = self
            .settings
            .last_project_id
            .as_deref()
            .or(project.map(|p| p.id.as_str()));
        let mut dots: Vec<AnyElement> = Vec::new();
        for (i, p) in self.projects.iter().enumerate() {
            let active = open == Some(p.id.as_str());
            let id = p.id.clone();
            let shown = div()
                .id(("project-dot", i))
                .h(px(12.))
                .px(px(3.5))
                .flex()
                .items_center()
                .cursor_pointer()
                .tooltip(tooltip(p.name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| this.open_project(&id, cx)))
                .child(if active {
                    dot(5.5, t.text_secondary)
                } else {
                    dot(4.5, t.text_muted).opacity(0.5)
                });
            dots.push(shown.into_any_element());
        }
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                // Centered over the dots, with the menu as wide as the sidebar's content.
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(pill)
                    .children(
                        menu.as_ref().map(|p| {
                            deferred(p.apply(self.render_project_menu(t, cx))).with_priority(1)
                        }),
                    )
                    .when(menu.is_none(), |el| el.child(ResetProjectMenuHover)),
            )
            .when(self.projects.len() > 1, |el| {
                el.child(div().flex().justify_center().children(dots))
            })
    }

    fn render_project_menu(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let open_id = self.workspace.as_ref().map(|ws| ws.project.id.as_str());
        let app = cx.entity();
        let row = |p: &Project| ProjectMenuRow {
            project_id: p.id.clone(),
            symbol: p.symbol.clone(),
            name: p.name.clone(),
            is_open: open_id == Some(p.id.as_str()),
            drag: RowDrag::None,
            t,
            app: app.clone(),
        };
        let held = self.held_project();
        let projects: Vec<AnyElement> = self
            .projects
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut row = row(p);
                if let Some(held) = held {
                    // The held row's place is left empty, and the gap follows the pointer.
                    if i == held.from {
                        return div()
                            .h(px(PROJECT_ROW_H))
                            .flex_shrink_0()
                            .into_any_element();
                    }
                    let shift = if held.from < i && i <= held.to {
                        -PROJECT_ROW_H
                    } else if held.to <= i && i < held.from {
                        PROJECT_ROW_H
                    } else {
                        0.0
                    };
                    row.drag = RowDrag::MakingRoom {
                        shift,
                        serial: self.project_drag_serial,
                    };
                }
                row.into_any_element()
            })
            .collect();
        let lifted = held.and_then(|held| {
            let mut row = row(self.projects.get(held.from)?);
            row.drag = RowDrag::Held;
            Some(
                div()
                    .id("project-held")
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(held.top))
                    .rounded(px(7.))
                    .bg(t.popover_bg)
                    .shadow(vec![t.popover_shadow()])
                    .child(row),
            )
        });
        popover(t)
            .absolute()
            .top(px(36.))
            .left_0()
            .right_0()
            .p(px(4.))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.project_menu_open = false;
                cx.notify();
            }))
            // The menu blocks the window behind it, so a press is followed from here too.
            .on_mouse_move(cx.listener(|this, ev, _, cx| this.drag_project(ev, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| this.drop_project(ev.position, cx)),
            )
            .child(
                div()
                    .id("project-list")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .track_scroll(&self.project_list_scroll)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .children(projects)
                            .children(lifted),
                    ),
            )
            .child(separator(t))
            .child(
                div()
                    .id("new-project")
                    .h(px(32.))
                    .flex_shrink_0()
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(crate::ui::ui_px(12.5))
                    .text_color(t.text)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(ModalKind::NewProject, window, cx);
                    }))
                    .child(icon(IconName::Plus, 14., t.text_secondary))
                    .child("New project"),
            )
            .child(
                div()
                    .id("open-locus-folder")
                    .h(px(32.))
                    .flex_shrink_0()
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(crate::ui::ui_px(12.5))
                    .text_color(t.text)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.project_menu_open = false;
                        this.open_library_folder(window, cx);
                    }))
                    .child(icon(IconName::FolderOpen, 14., t.text_secondary))
                    .child("Open Locus folder"),
            )
            .when(cfg!(test), |el| {
                #[cfg(test)]
                {
                    el.child(
                        canvas(
                            |bounds, _, _| test_probes::PROJECT_MENU_BOUNDS.set(Some(bounds)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                }
                #[cfg(not(test))]
                {
                    el
                }
            })
    }

    // --- Search, filter and add -------------------------------------------------------------

    fn render_search_row(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let narrowed = self.list_filter != ListFilter::All || self.list_sort != ListSort::Default;
        let menu = presence(
            "list-menu",
            self.list_menu.filter(|m| *m != ListMenu::Settled),
            window,
            cx,
        );
        let filter_tip = if narrowed {
            format!("{}, {}", self.list_filter.label(), self.list_sort.label())
        } else if let Some(progress) = self
            .workspace
            .as_ref()
            .filter(|ws| !ws.papers.is_empty())
            .map(|ws| ws.progress_label())
        {
            format!("Filter and sort ({progress})")
        } else {
            "Filter and sort".to_string()
        };
        let search_pill = field(t)
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .pl(px(0.))
            .pr(px(3.))
            .gap(px(2.))
            .child(
                div()
                    .id("search-field")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .tooltip(tooltip("Search by title, author, journal, year or filename"))
                    .child(icon(IconName::Search, 13., t.text_muted))
                    .child(
                        Input::new(&self.title_input)
                            .appearance(false)
                            .w_full()
                            .text_size(crate::ui::ui_px(12.5)),
                    ),
            )
            .when(!self.title_filter.is_empty(), |el| {
                el.child(
                    icon_button("clear-search", IconName::Close, "Clear search", t)
                        .size(px(22.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_search(window, cx);
                        })),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(
                        icon_button_custom(
                            "filter-papers",
                            filter_icon(15., t.text_secondary),
                            filter_tip,
                            t,
                        )
                        .size(px(24.))
                        .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                            this.menu_was_open = this.list_menu == Some(ListMenu::Filter);
                        }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dismiss_rail_menus();
                            this.list_menu = (!this.menu_was_open).then_some(ListMenu::Filter);
                            cx.notify();
                        })),
                    )
                    .when(narrowed, |el| {
                        el.child(dot(5., t.accent_text).absolute().top(px(3.)).right(px(3.)))
                    }),
            );
        let add_btn = div()
            .id("add-papers")
            .size(px(30.))
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(t.selected_fill)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(t.island_btn_hover))
            .tooltip(command_tooltip(Command::ImportPdfs, t))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.menu_was_open = this.list_menu == Some(ListMenu::Add);
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.dismiss_rail_menus();
                this.list_menu = (!this.menu_was_open).then_some(ListMenu::Add);
                cx.notify();
            }))
            .child(icon(IconName::Plus, 15., t.text));
        div()
            .relative()
            .flex_shrink_0()
            .pt(px(8.))
            .pb(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(search_pill)
            .child(add_btn)
            .children(menu.map(|p| {
                let body = match p.value {
                    ListMenu::Filter => self.render_filter_menu(t, cx),
                    ListMenu::Add => self.render_add_menu(t, cx),
                    ListMenu::Settled => unreachable!("Settled is filtered before presence"),
                };
                deferred(div().absolute().top(px(42.)).right_0().child(p.apply(body)))
                    .with_priority(1)
            }))
    }

    fn list_popover(&self, menu: ListMenu, t: Palette, cx: &mut Context<Self>) -> Div {
        popover(t)
            .p(px(4.))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                if this.list_menu == Some(menu) {
                    this.list_menu = None;
                    cx.notify();
                }
            }))
    }

    fn render_filter_menu(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let disagreements = self
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.has_disagreements_with_revealed(&self.revealed_ai_papers));
        let outdated = self.workspace.as_ref().is_some_and(|ws| {
            !ws.outdated_paper_ids(&self.criterion_updated_times)
                .is_empty()
        });
        let filters: Vec<AnyElement> = ListFilter::ALL
            .into_iter()
            .filter(|&f| {
                (f != ListFilter::Disagreements || disagreements || self.list_filter == f)
                    && (f != ListFilter::Outdated || outdated || self.list_filter == f)
            })
            .map(|filter| {
                choice(filter.label(), None, self.list_filter == filter, t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.list_filter = filter;
                        this.list_menu = None;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        let sorts: Vec<AnyElement> = ListSort::ALL
            .into_iter()
            .filter(|&s| s != ListSort::Disagreements || disagreements || self.list_sort == s)
            .map(|sort| {
                choice(sort.label(), None, self.list_sort == sort, t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.list_sort = sort;
                        this.list_menu = None;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        self.list_popover(ListMenu::Filter, t, cx)
            .w(px(196.))
            .children(filters)
            .child(separator(t))
            .children(sorts)
    }

    fn render_add_menu(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        self.list_popover(ListMenu::Add, t, cx)
            .w(px(216.))
            .child(
                menu_item("import-pdfs", IconName::FilePlus, "Import PDFs…", t)
                    .tooltip(command_tooltip_as(
                        "Add PDF files to this project",
                        Command::ImportPdfs,
                        t,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.list_menu = None;
                        this.choose_pdfs(cx);
                    })),
            )
            .child(
                menu_item("import-folder", IconName::FolderOpen, "Import folder…", t).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.list_menu = None;
                        this.choose_folder(cx);
                    }),
                ),
            )
            .child(
                menu_item(
                    "import-covidence",
                    IconName::FileText,
                    "Import from Covidence…",
                    t,
                )
                .when(cfg!(test), |el| {
                    #[cfg(test)]
                    {
                        el.relative().child(
                            canvas(
                                |bounds, _, _| test_probes::COVI_ITEM_BOUNDS.set(Some(bounds)),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                    }
                    #[cfg(not(test))]
                    {
                        el
                    }
                })
                .tooltip(tooltip("A Covidence CSV or RIS export"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.list_menu = None;
                    this.open_modal(ModalKind::Covidence, window, cx);
                })),
            )
            .child(
                menu_item("format-names", IconName::Quote, "Fill in paper details…", t).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.list_menu = None;
                        this.open_format_names(window, cx);
                    }),
                ),
            )
            .children(
                self.workspace
                    .as_ref()
                    .and_then(|ws| ws.project.folder_path.clone())
                    .map(|path| {
                        div().flex().flex_col().child(separator(t)).child(
                            menu_item(
                                "open-project-folder",
                                IconName::Folder,
                                "Open project folder",
                                t,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.list_menu = None;
                                    this.open_folder_in_file_manager(Path::new(&path), cx);
                                },
                            )),
                        )
                    }),
            )
    }

    // --- The list ---------------------------------------------------------------------------

    /// Active papers, then the settled ones under their header. A search opens that section so
    /// its matches are not missed.
    pub fn list_rows(&self) -> Vec<ListRow> {
        let Some(ws) = &self.workspace else {
            return Vec::new();
        };
        let listing = ws.listing_with_blinding(
            self.list_filter,
            self.list_sort,
            &self.title_filter,
            &self.criterion_updated_times,
            &self.revealed_ai_papers,
        );
        let searching = !self.title_filter.trim().is_empty();
        let (mut active, mut done) = (listing.active, listing.settled);
        // A just-decided row stays where it was until it has shown what was recorded.
        if let Some(RowFlash {
            paper_id,
            slot: Some(slot),
            ..
        }) = &self.row_flash
            && let Some(idx) = ws.papers.iter().position(|e| e.paper.id == *paper_id)
        {
            active.retain(|&i| i != idx);
            done.retain(|&i| i != idx);
            active.insert((*slot).min(active.len()), idx);
        }
        let mut rows: Vec<ListRow> = active.into_iter().map(ListRow::Paper).collect();
        // The header stays when the filter matches nothing, or there is no way back.
        let any_settled = !done.is_empty();
        done.retain(|&i| self.settled_filter.matches(&ws.papers[i]));
        let settled = done.len();
        if any_settled {
            rows.push(ListRow::SettledHeader(settled));
            if searching || self.settled_open {
                let limit = if searching {
                    settled
                } else {
                    self.settled_limit
                };
                rows.extend(done.into_iter().take(limit).map(ListRow::Paper));
                if settled > limit {
                    rows.push(ListRow::More(settled - limit));
                }
            }
        }
        rows
    }

    /// The papers above the Settled header, in the order drawn.
    pub fn active_rows(&self) -> Vec<usize> {
        self.list_rows()
            .into_iter()
            .map_while(|row| match row {
                ListRow::Paper(idx) => Some(idx),
                _ => None,
            })
            .collect()
    }

    /// Whether the row at `slot` starts a section that has papers above it: the unpinned
    /// ones under the pinned, or Settled.
    pub fn starts_section(&self, slot: usize) -> bool {
        let Some(above) = slot.checked_sub(1) else {
            return false;
        };
        let pinned = |row: &ListRow| match (row, &self.workspace) {
            (&ListRow::Paper(idx), Some(ws)) => ws.papers.get(idx).map(|e| e.paper.pinned),
            _ => None,
        };
        match self.list_rows.get(slot) {
            Some(ListRow::SettledHeader(_)) => true,
            // Settled papers have pinned ones too, which draw no line among themselves.
            Some(row @ ListRow::Paper(_)) => {
                pinned(row) == Some(false)
                    && pinned(&self.list_rows[above]) == Some(true)
                    && self.list_rows[..slot]
                        .iter()
                        .all(|row| matches!(row, ListRow::Paper(_)))
            }
            _ => false,
        }
    }

    /// Whether the line above `slot` is drawn. A drag's headings stand in for it.
    pub fn shows_divider(&self, slot: usize) -> bool {
        let dragging = self
            .paper_drag
            .as_ref()
            .is_some_and(|d| d.aim != DragAim::Pressed);
        !dragging && self.starts_section(slot)
    }

    /// The room a paper row holds above its own height. The Settled header's is part of its.
    pub fn row_lead_space(&self, slot: usize) -> f32 {
        let paper = matches!(self.list_rows.get(slot), Some(ListRow::Paper(_)));
        if paper && self.starts_section(slot) {
            DIVIDER_H
        } else {
            0.0
        }
    }

    fn sidebar_edge_fades(&self) -> (f32, f32) {
        if self.list_rows.is_empty() {
            return (0.0, 0.0);
        }
        let scroll_top = self.list_state.logical_scroll_top();
        let top = if scroll_top.item_ix > 0 {
            1.0
        } else {
            (f32::from(scroll_top.offset_in_item) / 20.0).clamp(0.0, 1.0)
        };
        let max_y = f32::from(self.list_state.max_offset_for_scrollbar().y).max(0.0);
        let scrolled_y = (-f32::from(self.list_state.scroll_px_offset_for_scrollbar().y)).max(0.0);
        let remaining_below = (max_y - scrolled_y).max(0.0);
        let bottom = if remaining_below > 0.5 {
            (remaining_below / 20.0).clamp(0.0, 1.0)
        } else if self
            .list_state
            .item_is_below_viewport(self.list_rows.len() - 1)
            == Some(true)
        {
            1.0
        } else {
            0.0
        };
        (top, bottom)
    }

    fn render_paper_list(
        &self,
        top_fade_strength: f32,
        bottom_fade_strength: f32,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.list_rows.is_empty() {
            let has_papers = self
                .workspace
                .as_ref()
                .is_some_and(|ws| !ws.papers.is_empty());
            if !has_papers {
                return div().into_any_element();
            }
            return empty_list_note("No papers match", t).into_any_element();
        }
        let glass_fades: std::sync::Arc<Vec<RowEdgeFade>> = if t.glass_active {
            std::sync::Arc::new(
                (0..self.list_rows.len())
                    .map(|ix| self.glass_row_edge_fade(ix, top_fade_strength, bottom_fade_strength))
                    .collect(),
            )
        } else {
            std::sync::Arc::new(Vec::new())
        };
        list(
            self.list_state.clone(),
            cx.processor(move |this, ix, window, cx| {
                let fade = glass_fades.get(ix).copied().unwrap_or(RowEdgeFade::FULL);
                this.render_list_row(ix, fade, t, window, cx)
            }),
        )
        .size_full()
        .into_any_element()
    }

    fn render_list_row(
        &self,
        ix: usize,
        edge_fade: RowEdgeFade,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(&row) = self.list_rows.get(ix) else {
            return div().into_any_element();
        };
        let drawn = match row {
            ListRow::Paper(idx) => self.render_paper_row(ix, idx, edge_fade, t, window, cx),
            ListRow::SettledHeader(count) => div()
                .when(edge_fade.surface < 0.999, |el| el.opacity(edge_fade.surface))
                .child(self.render_settled_header(ix, count, t, window, cx))
                .into_any_element(),
            ListRow::More(count) => div()
                .px(px(2.))
                .py(px(2.))
                .flex()
                .when(edge_fade.surface < 0.999, |el| el.opacity(edge_fade.surface))
                .child(
                    button(
                        "show-more",
                        format!("Show {} more", count.min(SETTLED_PAGE)),
                        ButtonKind::Quiet,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settled_limit += SETTLED_PAGE;
                        cx.notify();
                    })),
                )
                .into_any_element(),
        };
        // Out of the way of a dragged paper, and then gliding to where the drop put it.
        let key = self.row_key(row);
        let aside = self
            .paper_drag
            .as_ref()
            .and_then(|d| d.flow.as_ref())
            .and_then(|flow| flow.shifts.get(ix))
            .copied()
            .unwrap_or(0.0);
        let from = self.glide.from.get(&key).copied().unwrap_or(0.0);
        div()
            .relative()
            .when(ix + 1 == self.list_rows.len(), |el| el.pb(px(LIST_TRAIL)))
            .child(drawn)
            .with_spring(
                SharedString::from(format!("flow-{}-{key}", self.glide.generation)),
                SpringAnimation::new(SpringConfig::new(520.0, 40.0, 1.0))
                    .to(aside)
                    .from(from),
                |el, y: f32| el.top(px(y)),
            )
            .into_any_element()
    }

    /// In Liquid Glass mode, dissolve each band of a row (meta line, title block, and surface)
    /// smoothly to 0% opacity as it crosses the top or bottom viewport edge, instead of painting
    /// an opaque gradient band over the translucent sidebar.
    fn glass_row_edge_fade(
        &self,
        ix: usize,
        top_strength: f32,
        bottom_strength: f32,
    ) -> RowEdgeFade {
        if top_strength <= 0.01 && bottom_strength <= 0.01 {
            return RowEdgeFade::FULL;
        }
        let Some(bounds) = self.list_state.bounds_for_item(ix) else {
            return RowEdgeFade::FULL;
        };
        let vp = self.list_state.viewport_bounds();
        let vp_h = f32::from(vp.size.height);
        if vp_h <= 1.0 {
            return RowEdgeFade::FULL;
        }
        let item_top = f32::from(bounds.top());
        let item_bottom = f32::from(bounds.bottom());
        let vp_top = f32::from(vp.top());
        let vp_bottom = f32::from(vp.bottom());

        let y_meta = (item_top + 13.0).min(item_bottom);
        let y_title_top = (item_top + 38.0).min(item_bottom);
        let y_title_bot = (item_bottom - 18.0).max(item_top);
        let y_mid = 0.5 * (item_top + item_bottom);

        let meta = dissolve_at_y(y_meta, vp_top, vp_bottom, top_strength, bottom_strength);
        let title_top = dissolve_at_y(y_title_top, vp_top, vp_bottom, top_strength, 0.0);
        let title_bot = dissolve_at_y(y_title_bot, vp_top, vp_bottom, 0.0, bottom_strength);
        let title = title_top.min(title_bot);
        let surface = dissolve_at_y(y_mid, vp_top, vp_bottom, top_strength, bottom_strength);

        RowEdgeFade {
            surface,
            meta,
            title,
        }
    }

    pub fn toggle_settled_section(&mut self, cx: &mut Context<Self>) {
        self.settled_open = !self.settled_open;
        self.settled_limit = SETTLED_PAGE;
        cx.notify();
    }

    fn render_settled_header(
        &self,
        slot: usize,
        count: usize,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.settled_open || !self.title_filter.trim().is_empty();
        let filtered = self.settled_filter != SettledFilter::All;
        let menu_open = self.list_menu == Some(ListMenu::Settled);
        let menu = presence("settled-menu", menu_open.then_some(()), window, cx);
        let narrow = icon_button_custom(
            "filter-settled",
            filter_icon(15., t.text_secondary),
            "Filter settled papers",
            t,
        )
        .size(px(22.))
        .capture_any_mouse_down(cx.listener(|this, _, _, _| {
            this.menu_was_open = this.list_menu == Some(ListMenu::Settled);
        }))
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.dismiss_rail_menus();
            this.list_menu = (!this.menu_was_open).then_some(ListMenu::Settled);
            cx.notify();
        }));
        let filter = div()
            .relative()
            .flex_shrink_0()
            .when(!filtered && menu.is_none(), |el| {
                el.invisible()
                    .group_hover("settled-header", |s| s.visible())
            })
            .child(narrow)
            .when(filtered, |el| {
                el.child(dot(5., t.accent_text).absolute().top(px(2.)).right(px(2.)))
            })
            .children(menu.map(|p| {
                div().absolute().top_0().left(px(30.)).child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.))
                            .child(p.apply(self.render_settled_menu(t, cx))),
                    )
                    .with_priority(1),
                )
            }));
        div()
            .child(section_rule(self.shows_divider(slot), t))
            .child(
                settled_header(count, open, t)
                    .group("settled-header")
                    .pr(px(2.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settled_section(cx)))
                    .child(div().flex_1())
                    .when(filtered, |el| {
                        el.child(
                            div()
                                .px(px(7.))
                                .rounded_full()
                                .bg(t.selected_fill)
                                .text_size(crate::ui::ui_px(11.))
                                .child(self.settled_filter.label()),
                        )
                    })
                    .child(filter),
            )
            .into_any_element()
    }

    fn render_settled_menu(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let options = SettledFilter::ALL.into_iter().map(|filter| {
            let mark = match filter {
                SettledFilter::All => gpui::transparent_black(),
                SettledFilter::Include => t.green,
                SettledFilter::Exclude => t.red,
                SettledFilter::Unsure => t.amber,
                SettledFilter::Undecided => t.text_muted,
            };
            choice(filter.label(), Some(mark), self.settled_filter == filter, t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.set_settled_filter(filter, cx);
                }))
                .into_any_element()
        });
        let options: Vec<AnyElement> = options.collect();
        self.list_popover(ListMenu::Settled, t, cx).w(px(168.)).children(options)
    }

    /// Show only the settled papers with one decision, opening the section to show them.
    pub fn set_settled_filter(&mut self, filter: SettledFilter, cx: &mut Context<Self>) {
        self.settled_filter = filter;
        self.settled_open = true;
        self.settled_limit = SETTLED_PAGE;
        self.list_menu = None;
        cx.notify();
    }

    // --- Pinning ----------------------------------------------------------------------------

    /// How far from its new place the active row at `slot` starts while a pin moves the stack,
    /// and whether it is the row being lifted.
    fn pin_shift(&self, slot: usize) -> Option<(f32, bool)> {
        let motion = self.pin_motion.as_ref()?;
        let ws = self.workspace.as_ref()?;
        let (from, to) = (motion.from_slot, motion.to_slot);
        // The list changed under the motion, so there is nothing left to show.
        match self.list_rows.get(to) {
            Some(&ListRow::Paper(i)) if ws.papers[i].paper.id == motion.paper_id => {}
            _ => return None,
        }
        // The active rows as they are now: slot, height and whether pinned.
        let now: Vec<(usize, f32, bool)> = self
            .list_rows
            .iter()
            .enumerate()
            .map_while(|(at, &row)| match row {
                ListRow::Paper(i) => {
                    let paper = &ws.papers[i];
                    let height = row_height_scaled(
                        self.row_density,
                        paper.display_title(),
                        self.drawn_sidebar_w,
                        self.ui_text_scale(),
                    ) + 1.0;
                    Some((at, height, paper.paper.pinned))
                }
                _ => None,
            })
            .collect();
        if from >= now.len() || to >= now.len() {
            return None;
        }
        let mut before = now.clone();
        let mut moved = before.remove(to);
        moved.2 = !motion.pinned;
        before.insert(from, moved);
        // Where a row's content rests, below any line above it.
        let top = |rows: &[(usize, f32, bool)]| {
            let (mut y, mut pinned_above) = (0.0, false);
            for &(at, height, pinned) in rows {
                if pinned_above && !pinned {
                    y += DIVIDER_H;
                }
                if at == slot {
                    return Some(y);
                }
                y += height;
                pinned_above = pinned;
            }
            None
        };
        let by = top(&before)? - top(&now)?;
        if slot == to {
            Some((by.clamp(-motion.reach, motion.reach), true))
        } else {
            (by != 0.0).then_some((by, false))
        }
    }

    // --- Picking several papers -------------------------------------------------------------

    /// A plain click opens a paper. Shift picks a range, and Cmd or Ctrl picks one more.
    pub fn click_paper(&mut self, idx: usize, held: Modifiers, cx: &mut Context<Self>) {
        let Some(entry) = self.workspace.as_ref().and_then(|ws| ws.papers.get(idx)) else {
            return;
        };
        let id = entry.paper.id.clone();
        if held.shift {
            self.select_range_to(&id, cx);
        } else if held.platform || held.control {
            self.toggle_multi_select(&id, cx);
        } else {
            self.selected_papers.clear();
            self.select_paper(idx, cx);
            self.selection_anchor = Some(id);
        }
    }

    /// Where a paper is among the rows on screen.
    fn row_of(&self, paper_id: &str) -> Option<usize> {
        let ws = self.workspace.as_ref()?;
        self.list_rows.iter().position(|&row| {
            matches!(row, ListRow::Paper(i) if ws.papers.get(i).is_some_and(|e| e.paper.id == paper_id))
        })
    }

    /// The open paper, if the list is showing it.
    fn shown_open_paper(&self) -> Option<String> {
        let id = &self.current()?.paper.id;
        self.row_of(id).map(|_| id.clone())
    }

    pub fn toggle_multi_select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.selected_papers.is_empty() {
            // The open paper comes along. One out of sight would be acted on unawares.
            if let Some(open) = self.shown_open_paper() {
                self.selected_papers.insert(open);
            }
            self.selected_papers.insert(id.to_string());
        } else if !self.selected_papers.remove(id) {
            self.selected_papers.insert(id.to_string());
        }
        self.selection_anchor = Some(id.to_string());
        cx.notify();
    }

    /// Pick the papers on screen from the anchor to `id`. The anchor stays, so the next
    /// Shift-click stretches or shrinks the same range.
    fn select_range_to(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(to) = self.row_of(id) else {
            return;
        };
        let anchor = self
            .selection_anchor
            .clone()
            .filter(|anchor| self.row_of(anchor).is_some())
            .or_else(|| self.shown_open_paper())
            .unwrap_or_else(|| id.to_string());
        let from = self.row_of(&anchor).unwrap_or(to);
        self.selected_papers = self.list_rows[from.min(to)..=from.max(to)]
            .iter()
            .filter(|row| matches!(row, ListRow::Paper(_)))
            .map(|&row| self.row_key(row))
            .collect();
        self.selection_anchor = Some(anchor);
        cx.notify();
    }

    pub fn open_paper_menu(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.dismiss_rail_menus();
        self.paper_menu = Some(PaperMenu {
            paper_id: id.to_string(),
            at,
            moving: false,
        });
        cx.notify();
    }

    fn render_paper_row(
        &self,
        slot: usize,
        idx: usize,
        edge_fade: RowEdgeFade,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ws) = &self.workspace else {
            return div().into_any_element();
        };
        let Some(entry) = ws.papers.get(idx) else {
            return div().into_any_element();
        };
        let id = entry.paper.id.clone();
        let flash = self.row_flash.as_ref().filter(|f| f.paper_id == id);
        // A reopened row only rises into place. It has nothing to confirm.
        let reopened = FlashKind::Settle(SettleMotion::Reopening);
        let wash = flash.filter(|f| f.kind != reopened);
        let rise = flash.filter(|f| f.kind == reopened);
        // A row on its way to Settled keeps its active look until it has left.
        let settled = entry.paper.settled && !wash.is_some_and(|f| f.settles);
        let leaving = wash.is_some_and(|f| f.settles && f.phase == FlashPhase::Exiting);
        // Settled by hand it drops toward Settled. Decided it slides aside.
        let drops = wash.is_some_and(|f| matches!(f.kind, FlashKind::Settle(_)));
        // A row that stays fades back to normal instead of leaving.
        let filled = wash.is_some_and(|f| f.settles || f.phase == FlashPhase::Filling);
        let selected = ws.selected == idx;
        let picked = self.selected_papers.contains(&id);
        let hovered = wash.is_none() && self.hovered_paper.as_deref() == Some(id.as_str());
        // Settled papers are always as compact as a row gets.
        let density = if settled {
            MAX_DENSITY
        } else {
            self.row_density
        };
        let title = entry.display_title().to_string();
        let scale = self.ui_text_scale();
        let height = row_height_scaled(density, &title, self.drawn_sidebar_w, scale);
        let two_lines = density == 0 && height >= (58.0 * scale);
        // Settled rows are below every active one, so these mean nothing to them.
        let active = self
            .list_rows
            .iter()
            .take_while(|row| matches!(row, ListRow::Paper(_)))
            .count();
        let shift = (slot < active).then(|| self.pin_shift(slot)).flatten();
        let lifted = shift.is_some_and(|(_, lifted)| lifted);
        // A paper being pinned rises off the stack. One being unpinned only glides back.
        let rising = lifted && self.pin_motion.as_ref().is_some_and(|m| m.pinned);
        let drag = self
            .paper_drag
            .as_ref()
            .filter(|d| d.aim != DragAim::Pressed);
        let dragged = drag.filter(|d| d.contains(&id));
        let lead_dragged = drag.is_some_and(|d| d.paper_id == id);
        // Where the dragged stack would land is an empty slot (lead row); other held rows
        // tuck seamlessly into the stack. Pulled out, all held rows stay faintly in place.
        let gap = dragged.is_some_and(|d| d.aim != DragAim::Remove);
        let tucked = gap && !lead_dragged;

        let blinded = self.ai_hidden_for(&id);
        let status = status_fade(&id, entry.status_for(blinded), t, window, cx)
            .id(row_id("status", &id))
            .tooltip(tooltip(entry.status_label_for(
                &ws.criteria,
                &self.accounts.models,
                blinded,
            )));
        // The pin mark and Selection Style B checkmark occupy the trailing slot so the
        // left-side decision status dot stays 100% visible with zero horizontal shift.
        let mut trailing: Vec<AnyElement> = Vec::new();
        // Let the status truncate before the actions, even on translucent rows.
        if hovered && !picked && drag.is_none() {
            trailing.push(
                div()
                    .flex_shrink_0()
                    .child(self.row_actions(entry, density, t, cx))
                    .with_animation(
                        row_id("row-actions", &id),
                        Animation::new(Duration::from_millis(90)),
                        |el, shown| el.opacity(shown),
                    )
                    .into_any_element(),
            );
        } else if entry.paper.pinned {
            let (size, color) = if lifted {
                (13., t.accent_text)
            } else {
                (11., t.text_muted)
            };
            trailing.push(
                div()
                    .flex_shrink_0()
                    .when(hovered && !picked, |el| el.invisible())
                    .child(icon(IconName::Pin, size, color))
                    .into_any_element(),
            );
        }
        if picked {
            trailing.push(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(IconName::Check, 11., t.accent_text))
                    .into_any_element(),
            );
        }
        if matches!(entry.pdf, PdfState::Missing) && density >= 2 && !hovered && !picked {
            trailing.push(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::ui_px(11.))
                    .text_color(t.text_muted)
                    .child("File missing")
                    .into_any_element(),
            );
        }
        let is_formatting = self
            .format_progress
            .as_ref()
            .is_some_and(|p| p.active_paper_ids.contains(&id));
        let content = row_content(
            density,
            two_lines,
            settled,
            is_formatting,
            status.into_any_element(),
            row_lead_with_revealed(entry, ws, &self.accounts.models, &self.revealed_ai_papers),
            title,
            trailing,
            edge_fade,
            t,
        );
        let content = if let Some(start) = entry.renamed_at.filter(|_| !cx.reduce_motion()) {
            let progress = cx.background_executor().now().saturating_duration_since(start).as_secs_f32()/0.42;
            if progress < 1.0 {
                window.request_animation_frame();
                let rest = (1.0-progress).powi(3);
                content.relative().top(px(5.0 * rest)).opacity(1.0 - 0.85*rest)
            } else {content}
        } else {content};
        let content = div().h_full().child(content).with_spring(
            row_id("row-body", &id),
            SpringAnimation::new(SpringConfig::new(520.0, 40.0, 1.0)).to(if filled || gap {
                0.0
            } else if dragged.is_some() {
                0.32
            } else {
                1.0
            }),
            |el, shown| el.opacity(shown.clamp(0.0, 1.0)),
        );
        let verdict = wash.map(|flash| row_wash(flash, filled, t));

        // Keep the resize cursor and hit area along the edge, without a drawn grip.
        let divider = (!settled && wash.is_none() && drag.is_none()).then(|| {
            div()
                .id(row_id("density", &id))
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(5.))
                .cursor(CursorStyle::ResizeUpDown)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.begin_resize(ResizeTarget::RowDensity, ev.position, cx);
                    }),
                )
        });

        let menu_key = id.clone();
        let hover_key = id.clone();
        let press_key = id.clone();
        let shimmer = (is_formatting && wash.is_none()).then(|| {
            if cx.reduce_motion() {
                div()
                    .absolute()
                    .inset(px(1.))
                    .rounded(px(7.))
                    .bg(t.text.opacity(0.02))
                    .into_any_element()
            } else {
                // Match the text RGB on transparent stops so edges never interpolate through black.
                let clear = t.text.opacity(0.0);
                let shoulder = t.text.opacity(if t.is_dark { 0.018 } else { 0.016 });
                let peak = t.text.opacity(if t.is_dark { 0.042 } else { 0.036 });
                let sweep = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(gpui::relative(0.85))
                    .flex()
                    .flex_row()
                    .child(div().flex_1().h_full().bg(linear_gradient(
                        90.0,
                        linear_color_stop(clear, 0.0),
                        linear_color_stop(shoulder, 1.0),
                    )))
                    .child(div().flex_1().h_full().bg(linear_gradient(
                        90.0,
                        linear_color_stop(shoulder, 0.0),
                        linear_color_stop(peak, 1.0),
                    )))
                    .child(div().flex_1().h_full().bg(linear_gradient(
                        90.0,
                        linear_color_stop(peak, 0.0),
                        linear_color_stop(shoulder, 1.0),
                    )))
                    .child(div().flex_1().h_full().bg(linear_gradient(
                        90.0,
                        linear_color_stop(shoulder, 0.0),
                        linear_color_stop(clear, 1.0),
                    )))
                    .with_animation(
                        row_id("row-shimmer", &id),
                        Animation::new(Duration::from_millis(1900)).repeat(),
                        |el, delta| {
                            let fade = (delta * PI).sin().clamp(0.0, 1.0);
                            el.left(gpui::relative(-0.85 + 1.85 * delta))
                                .opacity(fade)
                        },
                    );
                div()
                    .absolute()
                    .inset(px(1.))
                    .rounded(px(7.))
                    .overflow_hidden()
                    .child(sweep)
                    .into_any_element()
            }
        });
        let row = div()
            .id(row_id("paper", &id))
            .relative()
            .w_full()
            .h_full()
            .px(px(6.))
            .rounded(px(8.))
            .overflow_hidden()
            .cursor_pointer()
            .map(|el| {
                if tucked {
                    el
                } else if gap {
                    el.bg(t.hover_fill)
                } else if lifted {
                    // Opaque, so it reads as one card over the rows it passes.
                    el.bg(t.popover_bg)
                        .when(rising, |el| el.shadow(vec![t.card_shadow()]))
                } else if picked {
                    // Tonal Selection Style B fill sits cleanly behind the row.
                    el
                } else if selected {
                    el.bg(selected_row_fill(t).opacity(edge_fade.surface))
                } else {
                    let hover = t.hover_fill.opacity(edge_fade.surface);
                    el.hover(move |s| s.bg(hover))
                }
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.hovered_paper = Some(hover_key.clone());
                } else if this.hovered_paper.as_ref() == Some(&hover_key) {
                    this.hovered_paper = None;
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                this.commit_note(cx);
                this.click_paper(idx, ev.modifiers(), cx);
            }))
            .when(wash.is_none(), |el| {
                el.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                        // A click that picks never becomes a drag.
                        let held = ev.modifiers;
                        if !(held.shift || held.platform || held.control) {
                            this.press_paper(&press_key, slot, ev.position);
                        }
                    }),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if cfg!(target_os = "macos") && this.control_held {
                        this.toggle_multi_select(&menu_key, cx);
                    } else {
                        this.open_paper_menu(&menu_key, ev.position, cx);
                    }
                }),
            )
            .children(shimmer)
            .child(content)
            .children(verdict)
            .children(divider);

        // A pinned row travels to its place, and a reopened one rises into it.
        let (entrance, from) = match (shift, &self.pin_motion, rise) {
            (Some((by, _)), Some(motion), _) => (format!("pin-{}-{id}", motion.serial), by),
            (_, _, Some(flash)) => (format!("rise-{}-{id}", flash.serial), REOPEN_FROM),
            _ => (format!("pin-0-{id}"), 0.0),
        };
        let rising_back = rise.is_some();
        let placed =
            div()
                .relative()
                .when(!leaving, |el| el.pb(px(1.)))
                .when(self.starts_section(slot), |el| {
                    el.child(section_rule(self.shows_divider(slot), t))
                })
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(selection_fill(&id, picked && !gap, selected, t))
                        .child(row)
                        .with_spring(
                            row_id("row-height", &id),
                            SpringAnimation::new(SpringConfig::new(520.0, 40.0, 1.0))
                                .to(if leaving { 0.0 } else { height }),
                            move |el, now: f32| {
                                let el = el.h(px(now.max(0.0)));
                                if !leaving {
                                    return el;
                                }
                                let left = (now / height).clamp(0.0, 1.0);
                                let gone = 1.0 - left;
                                if drops {
                                    el.relative().top(px(gone * SETTLE_DROP)).opacity(left)
                                } else {
                                    el.relative().left(px(-gone * 18.0)).opacity(left)
                                }
                            },
                        ),
                )
                .with_spring(
                    SharedString::from(entrance),
                    SpringAnimation::new(SpringConfig::new(360.0, 28.0, 1.0))
                        .to(0.0)
                        .from(from),
                    move |el, y: f32| {
                        let el = el.top(px(y));
                        if rising_back {
                            el.opacity(1.0 - (y / REOPEN_FROM).clamp(0.0, 1.0))
                        } else {
                            el
                        }
                    },
                );
        if lifted {
            // Drawn after the rows it passes over.
            deferred(placed).into_any_element()
        } else {
            placed.into_any_element()
        }
    }

    /// What a hovered row offers. The roomiest rows offer the most.
    fn row_actions(
        &self,
        entry: &PaperEntry,
        density: u8,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = entry.paper.id.clone();
        let settled = entry.paper.settled;
        let is_active_target = self.current().is_some_and(|e| e.paper.id == entry.paper.id)
            || self.selected_papers.contains(&entry.paper.id);
        // One height and one icon size, so the set reads as a single small toolbar.
        let action = |key: &'static str, tip: &'static str, cmd: Command| {
            let base = div()
                .id(row_id(key, &entry.paper.id))
                .h(px(ROW_ACTION))
                .min_w(px(ROW_ACTION))
                .flex_shrink_0()
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .text_size(crate::ui::ui_px(11.))
                .text_color(t.text_secondary)
                .cursor_pointer()
                .hover(move |s| s.bg(t.selected_fill).text_color(t.text))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            if is_active_target {
                base.tooltip(command_tooltip_as(tip, cmd, t))
            } else {
                base.tooltip(tooltip(tip))
            }
        };
        let glyph = |name: IconName| icon(name, ROW_ACTION_ICON, t.text_secondary);
        let settle_key = id.clone();
        let settle = action(
            "settle",
            if settled {
                "Move back to the active list"
            } else {
                "Settle"
            },
            Command::SettlePaper,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.hovered_paper = None;
            this.toggle_settle_paper(&settle_key, cx);
        }))
        .map(|el| {
            if settled {
                el.px(px(5.)).child("Reopen")
            } else {
                el.child(glyph(IconName::Check)).when(
                    density < MAX_DENSITY && self.drawn_sidebar_w >= SETTLE_LABEL_MIN_WIDTH,
                    |el| el.px(px(4.)).child("Settle"),
                )
            }
        });
        let mut actions = div().flex().flex_shrink_0().items_center().gap(px(2.));
        // Offered wherever the row has its author line to hold them.
        if density <= 1 {
            let pin_key = id.clone();
            let (pin_icon, pin_tip) = if entry.paper.pinned {
                (IconName::PinOff, "Unpin")
            } else {
                (IconName::Pin, "Pin to top")
            };
            actions = actions.child(
                action("pin", pin_tip, Command::PinPaper)
                    .child(glyph(pin_icon))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_pin_paper(&pin_key, cx);
                    })),
            );
            if !entry.paper.file_path.is_empty() {
                actions = actions.child(
                    action("share", "Export", Command::SharePaper)
                        .child(glyph(IconName::Share))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_share(ShareScope::Paper(id.clone()), window, cx);
                        })),
                );
            }
        }
        actions.child(settle).into_any_element()
    }

    // --- Right-click menu -------------------------------------------------------------------

    pub fn render_paper_menu(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = presence("paper-menu", self.paper_menu.clone(), window, cx)?;
        let menu = &p.value;
        let ws = self.workspace.as_ref()?;
        let entry = ws.paper(&menu.paper_id)?;
        let id = menu.paper_id.clone();
        let settled = entry.paper.settled;
        let pinned = entry.paper.pinned;
        let has_file = !entry.paper.file_path.is_empty();
        let analyzed = !entry.assessments.is_empty() || entry.paper.ai_suggestion.is_some();
        let screened = analyzed
            || entry.paper.user_decision.is_some()
            || entry.paper.user_note.is_some()
            || !entry.chat.is_empty();
        let others: Vec<(String, Option<String>, String)> = self
            .projects
            .iter()
            .filter(|p| p.id != entry.paper.project_id)
            .map(|p| (p.id.clone(), p.symbol.clone(), p.name.clone()))
            .collect();

        // Every item closes the menu, then acts on the paper it was opened for.
        let item = |key: &'static str,
                    name: IconName,
                    label: &'static str,
                    act: PaperAction,
                    cx: &mut Context<Self>| {
            let paper_id = id.clone();
            menu_item(key, name, label, t)
                .h(px(28.))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.paper_menu = None;
                    act(this, &paper_id, window, cx);
                    cx.notify();
                }))
                .into_any_element()
        };

        let (settle_icon, settle_label) = if settled {
            (IconName::Undo2, "Reopen")
        } else {
            (IconName::Check, "Settle")
        };
        let (pin_icon, pin_label) = if pinned {
            (IconName::PinOff, "Unpin")
        } else {
            (IconName::Pin, "Pin to top")
        };
        let mut items: Vec<AnyElement> = vec![
            item(
                "menu-settle",
                settle_icon,
                settle_label,
                |this, id, _, cx| this.toggle_settle_paper(id, cx),
                cx,
            ),
            item(
                "menu-details", IconName::Quote, "Edit paper details…",
                |this,id,window,cx|this.edit_paper_details(id,window,cx),cx,
            ),
            item(
                "menu-pin",
                pin_icon,
                pin_label,
                |this, id, _, cx| this.toggle_pin_paper(id, cx),
                cx,
            ),
        ];
        if has_file {
            items.push(item(
                "menu-analyze",
                IconName::RefreshCw,
                if analyzed { "Analyze again" } else { "Analyze" },
                |this, id, _, cx| this.analyze_paper(id, cx),
                cx,
            ));
        }
        items.push(item(
            "menu-note",
            IconName::StickyNote,
            "Screening note",
            |this, id, window, cx| this.write_note_for(id, window, cx),
            cx,
        ));
        if has_file {
            items.push(item(
                "menu-share",
                IconName::Share,
                "Export…",
                |this, id, window, cx| {
                    this.open_share(ShareScope::Paper(id.to_string()), window, cx);
                },
                cx,
            ));
        }
        items.push(item(
            "menu-citation",
            IconName::Quote,
            "Copy citation",
            |this, id, _, cx| this.copy_paper_citation(id, cx),
            cx,
        ));
        items.push(item(
            "menu-covidence",
            IconName::Copy,
            "Copy Covidence note",
            |this, id, _, cx| this.copy_covidence_note_of(id, cx),
            cx,
        ));
        if has_file {
            items.push(item(
                "menu-finder",
                IconName::FolderOpen,
                if cfg!(target_os = "macos") {
                    "Show in Finder"
                } else if cfg!(target_os = "windows") {
                    "Show in Explorer"
                } else {
                    "Show in folder"
                },
                |this, id, _, cx| this.show_paper_in_finder(id, cx),
                cx,
            ));
        }
        if !others.is_empty() {
            let chevron = if menu.moving {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            items.push(
                menu_item("menu-move", IconName::FolderInput, "Move to project…", t)
                    .h(px(28.))
                    .child(icon(chevron, 12., t.text_muted))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(menu) = &mut this.paper_menu {
                            menu.moving = !menu.moving;
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            );
        }
        if menu.moving {
            for (i, (target, symbol, name)) in others.into_iter().enumerate() {
                let paper_id = id.clone();
                items.push(
                    div()
                        .id(("move-to", i))
                        .h(px(28.))
                        .flex_shrink_0()
                        .pl(px(31.))
                        .pr(px(8.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(crate::ui::ui_px(12.5))
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.hover_fill))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.paper_menu = None;
                            this.move_paper_to_project(&paper_id, &target, window, cx);
                        }))
                        .children(render_project_symbol(
                            symbol.as_deref(),
                            13.,
                            t.text_secondary,
                        ))
                        .child(div().min_w_0().truncate().child(name))
                        .into_any_element(),
                );
            }
        }
        items.push(separator(t).into_any_element());
        if analyzed {
            items.push(item(
                "menu-reset-analysis",
                IconName::Eraser,
                "Reset analysis…",
                |this, id, _, cx| this.request_reset(id, ResetScope::Analysis, cx),
                cx,
            ));
        }
        if screened {
            items.push(item(
                "menu-reset-screening",
                IconName::RotateCcw,
                "Reset screening…",
                |this, id, _, cx| this.request_reset(id, ResetScope::Screening, cx),
                cx,
            ));
        }
        let remove_id = id.clone();
        items.push(
            menu_item("menu-remove", IconName::Trash, "Remove paper…", t)
                .h(px(28.))
                .text_color(t.red)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request_remove_paper(&remove_id, cx);
                }))
                .into_any_element(),
        );

        let surface = popover(t)
            .w(px(224.))
            .p(px(4.))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.paper_menu = None;
                cx.notify();
            }))
            .children(items);
        Some(
            deferred(
                anchored()
                    .position(menu.at)
                    .snap_to_window_with_margin(px(8.))
                    .child(p.apply(surface)),
            )
            .with_priority(2),
        )
    }

    // --- Footer -----------------------------------------------------------------------------

    /// Project cards (batch, formatting, bulk selection) sit above the single-line bottom strip.
    fn render_footer(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let batch = self.render_batch(t, cx);
        let format = self.render_format_progress(t, window, cx);
        let reanalyze = self.render_reanalyze_outdated(t, cx);
        let (slot, slot_h) = self.render_footer_slot(t, window, cx);
        let working =
            batch.is_some() || format.is_some() || reanalyze.is_some() || slot_h > 0.0;
        let part = |el: AnyElement| div().pb(px(FOOT_GAP)).child(el);
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(div().flex_shrink_0().with_spring(
                "footer-lead",
                SpringAnimation::new(footer_spring()).to(if working {
                    FOOT_LEAD
                } else {
                    FOOT_REST_LEAD
                }),
                |el, height: f32| el.h(px(height.max(0.0))),
            ))
            .children(batch.map(part))
            .children(format.map(part))
            .children(reanalyze.map(part))
            .child(slot)
            .child(
                div()
                    .relative()
                    .h(px(26.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        command_icon_button("settings", IconName::Settings, Command::OpenSettings, t)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(ModalKind::Settings, window, cx);
                            })),
                    )
                    .child(self.render_limits_button(t, cx))
                    .child(self.render_update_button(t, cx))
                    .child(div().flex_1())
                    .children(self.render_analyze_all_inline(t, cx))
                    .children(self.render_strip_popovers(t, window, cx)),
            )
    }

    fn render_format_progress(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = presence(
            "format-progress",
            self.format_progress.as_ref().map(|p| (p.done, p.total)),
            window,
            cx,
        )?;
        let (done, total) = p.value;
        let frac = if total > 0 {
            (done as f32 / total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pill = div()
            .id("format-progress-pill")
            .rounded(px(10.))
            .bg(t.hover_fill)
            .px(px(10.))
            .py(px(7.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_secondary)
                            .child(format!("Formatting {done} of {total}")),
                    )
                    .child(
                        button("format-stop", "Stop", ButtonKind::Quiet, t)
                            .flex_shrink_0()
                            .h(px(20.))
                            .px(px(6.))
                            .text_size(crate::ui::ui_px(11.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stop_formatting(cx);
                            })),
                    ),
            )
            .child(progress_bar(frac, t).h(px(3.)));
        Some(p.fade(pill).into_any_element())
    }

    fn render_strip_popovers(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let limits = presence(
            "limits-popover",
            self.limits_popover_open.then_some(()),
            window,
            cx,
        );
        let update = presence(
            "update-popover",
            self.update_popover_open.then_some(()),
            window,
            cx,
        );
        let mut overlays = Vec::new();
        if let Some(p) = limits {
            overlays.push(strip_popover_host(
                p.rise(self.render_limits_popover(t, window, cx)),
            ));
        }
        if let Some(p) = update {
            overlays.push(strip_popover_host(
                p.rise(self.render_update_popover(t, cx)),
            ));
        }
        overlays
    }

    fn render_limits_button(&self, t: Palette, cx: &mut Context<Self>) -> AnyElement {
        let open = self.limits_popover_open;
        let status = limit_status_with_daily_cap(
            &self.accounts,
            self.settings.daily_cost_limit_usd,
            &self.limits_used_today,
            now_epoch_secs(),
        );
        let soft = (status.tone == LimitTone::Exhausted).then_some(t.red_soft);
        let glyph_color = match status.tone {
            LimitTone::Normal if open => t.text,
            tone => tone.bar_color(t),
        };
        strip_button("app-limits", soft, open, t)
            .when(!open, |el| el.tooltip(tooltip(status.tip)))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.menu_was_open = this.limits_popover_open;
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.menu_was_open {
                    this.close_limits_popover(cx);
                } else {
                    this.toggle_limits_popover(cx);
                }
            }))
            .child(icon(IconName::Gauge, 15., glyph_color).mt(px(1.)))
            .into_any_element()
    }

    fn render_update_button(&self, t: Palette, cx: &mut Context<Self>) -> AnyElement {
        let open = self.update_popover_open;
        let version = updater::current_version();
        let glyph = |name, color| icon(name, 15., color).into_any_element();
        let quiet_color = if open { t.text } else { t.text_muted };
        let arrow_in = |ring: Div| {
            ring.flex()
                .items_center()
                .justify_center()
                .child(icon(IconName::ArrowDown, 8.5, t.accent_text))
                .into_any_element()
        };
        let (soft, glyph, tip): (Option<Hsla>, AnyElement, SharedString) = match &self.update_state
        {
            UpdateState::Idle if self.update_checked_ok_at.is_none() => (
                None,
                glyph(IconName::CircleDashed, quiet_color),
                format!("Locus v{version} \u{2014} Not checked for updates").into(),
            ),
            UpdateState::Idle | UpdateState::UpToDate => (
                None,
                glyph(IconName::CircleCheck, quiet_color),
                format!("Locus v{version} \u{2014} Up to date").into(),
            ),
            UpdateState::Checking => (
                None,
                spinning_ring(15., if open { t.text } else { t.text_secondary }, 1.5)
                    .into_any_element(),
                "Checking for updates\u{2026}".into(),
            ),
            UpdateState::Available(_) | UpdateState::Manual { .. } => (
                Some(t.accent_soft),
                glyph(IconName::CircleArrowUp, t.accent_text),
                "Update available".into(),
            ),
            UpdateState::Downloading { .. } => (
                None,
                arrow_in(match self.update_state.download_fraction() {
                    Some(frac) => div()
                        .relative()
                        .size(px(16.))
                        .child(update_progress_ring(Some(frac), 0.0, t.accent_text, 1.5)),
                    None => spinning_ring(16., t.accent_text, 1.5),
                }),
                "Downloading update".into(),
            ),
            UpdateState::Verifying { .. } => (
                None,
                arrow_in(spinning_ring(16., t.accent_text, 1.5)),
                "Verifying update".into(),
            ),
            UpdateState::ReadyToRelaunch { .. } => (
                Some(t.green_soft),
                glyph(IconName::RotateCw, t.green),
                "Update ready to install".into(),
            ),
            UpdateState::Installing(_) => (
                Some(t.green_soft),
                spinning_ring(15., t.green, 1.5).into_any_element(),
                "Restarting Locus\u{2026}".into(),
            ),
            UpdateState::Failed { release, .. } => (
                Some(t.amber_soft),
                glyph(IconName::CircleAlert, t.amber),
                if release.is_some() {
                    "Update failed".into()
                } else {
                    "Update check failed".into()
                },
            ),
        };
        strip_button("app-update", soft, open, t)
            .when(!open, |el| el.tooltip(tooltip(tip)))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.menu_was_open = this.update_popover_open;
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.menu_was_open {
                    this.close_update_popover(cx);
                } else {
                    this.toggle_update_popover(cx);
                }
            }))
            .child(glyph)
            .into_any_element()
    }

    fn render_update_popover(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let surface = popover(t)
            .w(px(264.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_update_popover(cx);
            }));

        let heading = |text: String| {
            div()
                .text_size(crate::ui::ui_px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(text)
        };
        let message = |text: String, color: Hsla| {
            div()
                .text_size(crate::ui::ui_px(12.))
                .line_height(crate::ui::ui_px(16.))
                .text_color(color)
                .child(text)
        };
        let actions = |primary: Stateful<Div>, release: &Release| {
            let url = release.release_url.clone();
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(primary.flex_1().rounded(px(6.)))
                .child(
                    button("update-release-notes", "Release notes", ButtonKind::Quiet, t)
                        .px(px(8.))
                        .rounded(px(6.))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
        };
        let update_bar = |fraction: f32| {
            div()
                .w_full()
                .h(px(6.))
                .rounded_full()
                .bg(t.selected_fill)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(t.accent_text)
                        .w(gpui::relative(fraction.clamp(0.0, 1.0))),
                )
        };
        let progress = |bar: Div, label: String| {
            div().flex().flex_col().gap(px(6.)).child(bar).child(
                div()
                    .text_size(crate::ui::ui_px(11.5))
                    .text_color(t.text_muted)
                    .child(label),
            )
        };
        let cancel = |cx: &mut Context<Self>| {
            button("update-cancel", "Cancel", ButtonKind::Secondary, t)
                .w_full()
                .rounded(px(6.))
                .on_click(cx.listener(|this, _, _, cx| this.cancel_update_download(cx)))
        };

        match &self.update_state {
            state @ (UpdateState::Idle | UpdateState::Checking | UpdateState::UpToDate) => {
                let checking = *state == UpdateState::Checking;
                let checked = (!checking).then_some(self.update_checked_ok_at).flatten();
                let status = match state {
                    UpdateState::Checking => "Checking for updates\u{2026}",
                    UpdateState::Idle if checked.is_none() => "Not checked yet",
                    _ => "Up to date",
                };
                surface
                    .child(heading(format!("Locus {}", updater::current_version())))
                    .child(
                        div()
                            .h(px(18.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_secondary)
                                    .child(status),
                            )
                            .when_some(checked, |el, at| {
                                el.child(
                                    div()
                                        .text_size(crate::ui::ui_px(11.5))
                                        .text_color(t.text_muted)
                                        .child(format_checked_age(at, now_epoch_secs())),
                                )
                            }),
                    )
                    .child(
                        button_enabled(
                            "update-check",
                            "Check for updates",
                            ButtonKind::Secondary,
                            !checking,
                            t,
                        )
                        .w_full()
                        .rounded(px(6.))
                        .when(!checking, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.check_for_updates(true, cx);
                            }))
                        }),
                    )
            }
            UpdateState::Available(release) => {
                let notes: Vec<Div> = release
                    .notes
                    .iter()
                    .take(2)
                    .map(|line| {
                        div()
                            .flex()
                            .items_start()
                            .gap(px(6.))
                            .child(div().pt(px(6.)).child(dot(4., t.text_muted)))
                            .child(message(line.clone(), t.text_secondary).flex_1().min_w_0())
                    })
                    .collect();
                let primary = if cfg!(target_os = "macos") {
                    button("update-download", "Download update", ButtonKind::Primary, t)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_update_download(cx);
                        }))
                } else {
                    let url = release.release_url.clone();
                    button(
                        "update-download",
                        "Open download page",
                        ButtonKind::Primary,
                        t,
                    )
                    .on_click(move |_, _, cx| cx.open_url(&url))
                };
                surface
                    .child(heading(format!("Locus {} available", release.version)))
                    .when(!notes.is_empty(), |el| {
                        el.child(div().flex().flex_col().gap(px(4.)).children(notes))
                    })
                    .child(actions(primary, release))
            }
            UpdateState::Downloading {
                release,
                received,
                total,
                ..
            } => {
                let size_label = match total {
                    Some(total) if *total > 0 => format!(
                        "{} of {}",
                        updater::format_bytes(*received),
                        updater::format_bytes(*total)
                    ),
                    _ => updater::format_bytes(*received),
                };
                let bar = match self.update_state.download_fraction() {
                    Some(frac) => update_bar(frac),
                    None => update_bar(0.35).opacity(0.45),
                };
                surface
                    .child(heading(format!("Downloading Locus {}", release.version)))
                    .child(progress(bar, size_label))
                    .child(cancel(cx))
            }
            UpdateState::Verifying { release, asset } => {
                let file = match asset {
                    AssetKind::Zip => &release.zip,
                    AssetKind::Dmg => &release.dmg,
                };
                let label = file
                    .as_ref()
                    .and_then(|file| file.bytes)
                    .map_or("Checking signature\u{2026}".into(), updater::format_bytes);
                surface
                    .child(heading(format!("Verifying Locus {}", release.version)))
                    .child(progress(update_bar(1.0), label))
                    .child(cancel(cx))
            }
            UpdateState::ReadyToRelaunch { release, .. } => {
                let idle = self.screening.is_idle();
                surface
                    .child(heading(format!("Locus {} is ready", release.version)))
                    .when(!idle, |el| {
                        el.child(message(
                            "Finish screening before restarting.".into(),
                            t.amber,
                        ))
                    })
                    .child(
                        button_enabled(
                            "update-install",
                            "Install and restart",
                            ButtonKind::Primary,
                            idle,
                            t,
                        )
                        .w_full()
                        .rounded(px(6.))
                        .when(idle, |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.install_staged_update(cx);
                            }))
                        }),
                    )
            }
            UpdateState::Manual { release, .. } => {
                let open_label = if cfg!(target_os = "macos") {
                    "Open installer"
                } else {
                    "Open download page"
                };
                surface
                    .child(heading(format!("Locus {} downloaded", release.version)))
                    .child(actions(
                        button("update-open-installer", open_label, ButtonKind::Primary, t)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_manual_update_installer(cx);
                            })),
                        release,
                    ))
            }
            UpdateState::Installing(release) => surface.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        ProgressCircle::new("update-installing-spin")
                            .loading(true)
                            .size(px(16.))
                            .color(t.green),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(format!("Restarting into Locus {}\u{2026}", release.version)),
                    ),
            ),
            UpdateState::Failed {
                release: Some(release),
                error,
            } => surface
                .child(heading("Update failed".into()))
                .child(message(error.to_string(), t.text_secondary))
                .child(actions(
                    button("update-retry", "Try again", ButtonKind::Primary, t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.start_update_download(cx);
                        }),
                    ),
                    release,
                )),
            UpdateState::Failed {
                release: None,
                error,
            } => surface
                .child(heading("Couldn\u{2019}t check for updates".into()))
                .child(message(error.to_string(), t.text_secondary))
                .child(
                    button("update-retry", "Try again", ButtonKind::Secondary, t)
                        .w_full()
                        .rounded(px(6.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_for_updates(true, cx);
                        })),
                ),
        }
    }

    /// True when the primary screener, or an active non-conflicting secondary screener, is
    /// `ProviderKind::Local` (including Ollama and other external servers).
    pub(crate) fn local_screener_active(&self) -> bool {
        let primary =
            parse_provider(&self.settings.primary_provider).unwrap_or(ProviderKind::Claude);
        if primary == ProviderKind::Local {
            return true;
        }
        let secondary = self
            .settings
            .secondary_provider
            .as_deref()
            .and_then(parse_provider);
        secondary == Some(ProviderKind::Local)
            && dual_conflict(&self.settings, &self.accounts.models).is_none()
    }

    /// The muted power status line for batch screening, if applicable. Low Power Mode replaces
    /// the battery line even when unplugged.
    pub(crate) fn power_line_text(&self) -> Option<&'static str> {
        if !self.local_screener_active() {
            return None;
        }
        match self.power_note()? {
            PowerNote::LowPowerMode => Some("Low Power Mode is on. Screening will be slower."),
            PowerNote::OnBattery => Some("On battery. Plug in for long batches."),
        }
    }

    /// Whether the idle footer above `Analyze all` should show the power status line. Never
    /// shows for a single waiting paper or while a preview/batch is visible.
    pub(crate) fn idle_power_line_text(&self) -> Option<&'static str> {
        if self.pending_batch.is_some() || self.screening.batch_status().is_some() {
            return None;
        }
        let ws = self.workspace.as_ref()?;
        if !ws.has_approved_criteria() || ws.waiting_for_ai().len() <= 1 {
            return None;
        }
        self.power_line_text()
    }

    fn power_line_height(&self, text: &str, inside_card: bool) -> f32 {
        let inset = if inside_card { 38.0 } else { 24.0 };
        let available_w = (self.drawn_sidebar_w - inset).max(80.0);
        // Scale the 12.5px glyph estimator to 11.5px copy.
        if title_wraps(text, available_w * (12.5 / 11.5)) {
            32.0
        } else {
            POWER_NOTE_H
        }
    }

    /// The API cost preview, the persistent retry bar, the bulk bar while papers are picked, or
    /// the quiet local power note above the single-line bottom strip. Its height springs between
    /// them so the list above moves smoothly. Returned with that height, which is 0 when empty.
    fn render_footer_slot(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (impl IntoElement, f32) {
        let current_bulk = (self.pending_batch.is_none() && !self.selected_papers.is_empty())
            .then(|| BulkBarView {
                count: self.selected_papers.len(),
                pinned: self.all_selected(|e| e.paper.pinned),
                settled: self.all_selected(|e| e.paper.settled),
            });
        let bulk = presence("bulk-bar", current_bulk, window, cx);
        let next = if let Some(power_text) = self.idle_power_line_text() {
            let note_h = self.power_line_height(power_text, false);
            (
                Some(power_line_element(power_text, true, t).into_any_element()),
                note_h + POWER_NOTE_GAP,
            )
        } else if self.analyze_all_waiting().is_none()
            && let Some(retry) = self.render_persistent_retry(t, cx)
        {
            (Some(retry), RETRY_BAR_H + FOOT_GAP)
        } else {
            (None, 0.0)
        };
        let (content, height) = if let Some((preview, h)) = self.render_pending_batch(t, cx) {
            (Some(preview), h + FOOT_GAP)
        } else if let Some(p) = bulk {
            let h = if p.leaving {
                next.1
            } else {
                BULK_BAR_H + FOOT_GAP
            };
            (Some(self.render_bulk_bar(&p, t, cx)), h)
        } else {
            next
        };
        let slot = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .children(content)
            .with_spring(
                "footer-slot",
                SpringAnimation::new(footer_spring()).to(height),
                |el, height: f32| el.h(px(height.max(0.0))),
            );
        (slot, height)
    }

    fn render_bulk_bar(
        &self,
        p: &Presence<BulkBarView>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (pin_icon, pin_tip) = if p.value.pinned {
            (IconName::PinOff, "Unpin all selected")
        } else {
            (IconName::Pin, "Pin all selected")
        };
        let (settle_icon, settle_label, settle_tip) = if p.value.settled {
            (IconName::Undo2, "Reopen all", "Reopen all selected papers")
        } else {
            (IconName::Check, "Settle all", "Settle all selected papers")
        };
        let settle_btn: AnyElement = if self.drawn_sidebar_w < BULK_LABEL_MIN_W {
            icon_button("bulk-settle", settle_icon, settle_tip, t)
                .size(px(24.))
                .on_click(cx.listener(|this, _, _, cx| this.bulk_settle_selected(cx)))
                .into_any_element()
        } else {
            button("bulk-settle", settle_label, ButtonKind::Secondary, t)
                .h(px(24.))
                .px(px(8.))
                .text_size(crate::ui::ui_px(11.5))
                .tooltip(tooltip(settle_tip))
                .on_click(cx.listener(|this, _, _, cx| this.bulk_settle_selected(cx)))
                .into_any_element()
        };
        let count = if self.drawn_sidebar_w < BULK_COUNT_MIN_W {
            p.value.count.to_string()
        } else {
            format!("{} selected", p.value.count)
        };
        let bar = div()
            .h(px(BULK_BAR_H))
            .flex_shrink_0()
            .px(px(6.))
            .rounded(px(10.))
            .bg(t.hover_fill)
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(3.))
                    .truncate()
                    .text_size(crate::ui::ui_px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(count),
            )
            .child(
                icon_button("bulk-analyze", IconName::RefreshCw, "Analyze selected", t)
                    .size(px(24.))
                    .on_click(cx.listener(|this, _, _, cx| this.bulk_analyze_selected(cx))),
            )
            .child(
                icon_button_custom(
                    "bulk-exclude",
                    icon(IconName::Minus, 15., t.red),
                    "Exclude selected",
                    t,
                )
                .size(px(24.))
                .on_click(cx.listener(|this, _, _, cx| this.bulk_exclude_selected(cx))),
            )
            .child(
                icon_button("bulk-pin", pin_icon, pin_tip, t)
                    .size(px(24.))
                    .on_click(cx.listener(|this, _, _, cx| this.bulk_pin_selected(cx))),
            )
            .child(
                icon_button("bulk-share", IconName::Share, "Export selected", t)
                    .size(px(24.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let ids = this.selected_in_order();
                        this.open_share(ShareScope::Selected(ids), window, cx);
                    })),
            )
            .child(settle_btn)
            .child(
                icon_button(
                    "clear-selection",
                    IconName::Close,
                    "Clear selection (Esc)",
                    t,
                )
                .size(px(22.))
                .on_click(cx.listener(|this, _, _, cx| this.clear_multi_select(cx))),
            );
        p.fade(bar).into_any_element()
    }

    fn render_pending_batch(
        &self,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, f32)> {
        let estimate = self.pending_batch.as_ref()?;
        let power_text = (estimate.paper_count > 1)
            .then(|| self.power_line_text())
            .flatten();
        let height = BATCH_PREVIEW_H
            + power_text.map_or(0.0, |text| {
                self.power_line_height(text, true) + PREVIEW_CARD_GAP
            });
        Some((
            div()
                .id("batch-cost-preview")
                .p(px(9.))
                .rounded(px(10.))
                .bg(t.hover_fill)
                .flex()
                .flex_col()
                .gap(px(PREVIEW_CARD_GAP))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(12.))
                        .text_color(t.text)
                        .truncate()
                        .child(estimate.summary()),
                )
                .when_some(power_text, |el, text| {
                    el.child(power_line_element(text, false, t))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            button("batch-preview-start", "Start", ButtonKind::Primary, t)
                                .h(px(24.))
                                .px(px(10.))
                                .text_size(crate::ui::ui_px(12.))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.confirm_pending_batch(cx)),
                                ),
                        )
                        .child(
                            button("batch-preview-cancel", "Cancel", ButtonKind::Quiet, t)
                                .h(px(24.))
                                .px(px(8.))
                                .text_size(crate::ui::ui_px(12.))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.cancel_pending_batch(cx)),
                                ),
                        ),
                )
                .into_any_element(),
            height,
        ))
    }

    fn render_persistent_retry(&self, t: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.screening.batch_status().is_some() {
            return None;
        }
        let failed = self.current_project_failed_screens();
        if failed.is_empty() {
            return None;
        }
        let count = failed.len();
        let cost = self.estimate_retry_cost().map(|e| e.compact_label());
        let narrow = self.drawn_sidebar_w < SETTLE_LABEL_MIN_WIDTH;
        let retry_btn = button(
            "retry-failed",
            format!("Retry failed ({count})"),
            ButtonKind::Secondary,
            t,
        )
        .h(px(24.))
        .px(px(8.))
        .text_size(crate::ui::ui_px(11.5))
        .when(narrow, |el| {
            el.when_some(cost.clone(), |el, label| el.tooltip(tooltip(label)))
        })
        .on_click(cx.listener(|this, _, _, cx| this.retry_failed(cx)));
        Some(
            div()
                .id("persistent-retry-bar")
                .h(px(RETRY_BAR_H))
                .px(px(8.))
                .rounded(px(10.))
                .bg(t.hover_fill)
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().min_w_0().flex().flex_col().child(retry_btn))
                .when(!narrow, |el| {
                    el.when_some(cost, |el, label| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::ui::ui_px(11.))
                                .text_color(t.text_secondary)
                                .child(label),
                        )
                    })
                })
                .child(
                    icon_button("dismiss-batch", IconName::Close, "Dismiss", t)
                        .size(px(22.))
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_batch(cx))),
                )
                .into_any_element(),
        )
    }

    fn render_reanalyze_outdated(&self, t: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.screening.batch_status().is_some()
            || self.pending_batch.is_some()
            || !self.selected_papers.is_empty()
        {
            return None;
        }
        let ws = self.workspace.as_ref()?;
        if !ws.has_approved_criteria() {
            return None;
        }
        let ids: Vec<String> = ws
            .outdated_paper_ids(&self.criterion_updated_times)
            .into_iter()
            .filter(|id| {
                ws.paper(id)
                    .is_some_and(|e| !e.paper.file_path.is_empty() && e.job.is_none())
            })
            .collect();
        if ids.is_empty() {
            return None;
        }
        let count = ids.len();
        Some(
            button(
                "reanalyze-outdated",
                format!("Re-analyze {count} outdated"),
                ButtonKind::Secondary,
                t,
            )
            .w_full()
            .tooltip(tooltip(
                "Re-screen outdated papers without clearing your decisions",
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.analyze_papers(ids.clone(), cx);
            }))
            .into_any_element(),
        )
    }

    fn analyze_all_waiting(&self) -> Option<usize> {
        if self.screening.batch_status().is_some()
            || self.pending_batch.is_some()
            || !self.selected_papers.is_empty()
        {
            return None;
        }
        let ws = self.workspace.as_ref()?;
        let waiting = ws.waiting_for_ai().len();
        (waiting > 0 && ws.has_approved_criteria()).then_some(waiting)
    }

    fn render_analyze_all_inline(
        &self,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let waiting = self.analyze_all_waiting()?;
        Some(
            button("analyze-all", "Analyze all", ButtonKind::Secondary, t)
                .h(px(26.))
                .px(px(10.))
                .rounded(px(7.))
                .text_size(crate::ui::ui_px(12.))
                .tooltip(tooltip(format!(
                    "Screen {waiting} unscreened in the background"
                )))
                .on_click(cx.listener(|this, _, _, cx| this.request_analyze_all(cx)))
                .into_any_element(),
        )
    }

    fn render_batch(&self, t: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let batch = self.screening.batch_status()?;
        let card = div()
            .p(px(9.))
            .rounded(px(10.))
            .bg(t.hover_fill)
            .flex()
            .flex_col()
            .gap(px(PREVIEW_CARD_GAP))
            .text_size(crate::ui::ui_px(12.5));
        if !batch.is_active() {
            let project_failed = self.current_project_failed_screens();
            let count = if !project_failed.is_empty() {
                project_failed.len()
            } else {
                batch.failed
            };
            let papers = if count == 1 { "failure" } else { "failures" };
            let cost = self.estimate_retry_cost().map(|e| e.compact_label());
            return Some(
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(format!("{count} {papers} to retry"))
                        .when_some(cost, |el, label| {
                            el.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::ui::ui_px(11.))
                                    .text_color(t.text_secondary)
                                    .child(label),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            button("retry-failed", "Retry", ButtonKind::Secondary, t)
                                .on_click(cx.listener(|this, _, _, cx| this.retry_failed(cx))),
                        )
                        .child(
                            button("dismiss-batch", "Dismiss", ButtonKind::Quiet, t)
                                .on_click(cx.listener(|this, _, _, cx| this.dismiss_batch(cx))),
                        ),
                )
                .into_any_element(),
            );
        }
        let paused = batch.paused;
        let (pause_icon, pause_tip) = if paused {
            (IconName::Play, "Resume")
        } else {
            (IconName::Pause, "Pause")
        };
        let state = if paused { "Paused" } else { "Analyzing" };
        let pause_reason = paused.then(|| self.screening.batch_pause_reason.clone()).flatten();
        let power_text = (batch.total > 1).then(|| self.power_line_text()).flatten();
        Some(
            card.child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(format!("{state}, {} of {} done", batch.done, batch.total)),
                    )
                    .child(
                        icon_button("pause-batch", pause_icon, pause_tip, t).on_click(
                            cx.listener(move |this, _, _, cx| this.set_batch_paused(!paused, cx)),
                        ),
                    )
                    .child(
                        icon_button("cancel-batch", IconName::Close, "Cancel", t)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_batch(cx))),
                    ),
            )
            .when_some(pause_reason, |el, reason| {
                el.child(
                    div()
                        .text_size(crate::ui::ui_px(11.5))
                        .line_height(crate::ui::ui_px(16.))
                        .text_color(t.amber)
                        .child(reason),
                )
            })
            .child(progress_bar(batch.done as f32 / batch.total as f32, t))
            .when_some(power_text, |el, text| {
                el.child(power_line_element(text, false, t))
            })
            .into_any_element(),
        )
    }
}

fn footer_spring() -> SpringConfig {
    SpringConfig::new(480.0, 36.0, 1.0)
}

/// Fills its parent. `fraction` of a full ring, or an arc turned by `angle_offset`.
fn update_progress_ring(
    fraction: Option<f32>,
    angle_offset: f32,
    color: Hsla,
    line_width: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let side = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
            let radius = ((side - line_width) * 0.5).max(1.0);
            let center = point(
                bounds.origin.x + bounds.size.width * 0.5,
                bounds.origin.y + bounds.size.height * 0.5,
            );
            let at = |angle: f32| {
                point(
                    center.x + px(radius * angle.cos()),
                    center.y + px(radius * angle.sin()),
                )
            };
            let stroke = || {
                PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
                    line_width,
                    line_cap: LineCap::Round,
                    ..StrokeOptions::default()
                }))
            };

            let mut track = stroke();
            track.move_to(at(0.0));
            track.arc_to(point(px(radius), px(radius)), px(0.), false, true, at(PI));
            track.arc_to(point(px(radius), px(radius)), px(0.), false, true, at(TAU));
            if let Ok(path) = track.build() {
                window.paint_path(path, color.opacity(0.22));
            }

            let (start, sweep) = match fraction {
                Some(frac) => (-FRAC_PI_2, frac.clamp(0.0, 1.0) * TAU),
                None => (-FRAC_PI_2 + angle_offset, PI * 0.65),
            };
            if sweep <= 0.01 {
                return;
            }
            let mut arc = stroke();
            arc.move_to(at(start));
            if sweep >= TAU - 0.01 {
                arc.arc_to(
                    point(px(radius), px(radius)),
                    px(0.),
                    false,
                    true,
                    at(start + PI),
                );
                arc.arc_to(
                    point(px(radius), px(radius)),
                    px(0.),
                    false,
                    true,
                    at(start + TAU),
                );
            } else if sweep > PI {
                arc.arc_to(
                    point(px(radius), px(radius)),
                    px(0.),
                    false,
                    true,
                    at(start + PI),
                );
                arc.arc_to(
                    point(px(radius), px(radius)),
                    px(0.),
                    false,
                    true,
                    at(start + sweep),
                );
            } else {
                arc.arc_to(
                    point(px(radius), px(radius)),
                    px(0.),
                    false,
                    true,
                    at(start + sweep),
                );
            }
            if let Ok(path) = arc.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// An arc that keeps turning, `size` points across. It is still under reduced motion.
fn spinning_ring(size: f32, color: Hsla, line_width: f32) -> Div {
    div().relative().size(px(size)).flex_shrink_0().child(
        div().absolute().inset_0().with_animation(
            "update-ring-spin",
            Animation::new(Duration::from_millis(1000)).repeat(),
            move |el, delta| {
                el.child(update_progress_ring(
                    None,
                    delta * TAU,
                    color,
                    line_width,
                ))
            },
        ),
    )
}

/// A button of the bottom utility strip. `soft` is the fill of one that needs attention.
/// It stays filled with `selected_fill` while its popover is open so the trigger stays crisp in Dark Mode.
fn strip_button(id: &'static str, soft: Option<Hsla>, open: bool, t: Palette) -> Stateful<Div> {
    let hover = soft.map_or(t.hover_fill, |soft| soft.blend(t.hover_fill));
    let active = soft.map_or(t.selected_fill, |soft| soft.blend(t.selected_fill));
    div()
        .id(id)
        .size(px(26.))
        .flex_shrink_0()
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when_some(soft, |el, soft| el.bg(soft))
        .when(open, |el| el.bg(active))
        .hover(move |s| s.bg(if open { active } else { hover }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Anchors a footer popover flush with the sidebar's left content edge, cleanly above the strip.
fn strip_popover_host(popover: impl IntoElement) -> AnyElement {
    div()
        .absolute()
        .top(px(-8.))
        .left_0()
        .child(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(popover),
            )
            .with_priority(2),
        )
        .into_any_element()
}

type PaperAction = fn(&mut LocusApp, &str, &mut gpui::Window, &mut Context<LocusApp>);

/// Clears any remembered project-menu row hover once the dropdown closes.
#[derive(IntoElement)]
struct ResetProjectMenuHover;

impl RenderOnce for ResetProjectMenuHover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover_state = window.use_keyed_state("project-menu-hover", cx, |_, _| None::<String>);
        if hover_state.read(cx).is_some() {
            hover_state.update(cx, |hovered, _| *hovered = None);
        }
        div()
    }
}

/// One row of the project switcher dropdown with a spring-choreographed checkmark and gear.
#[derive(IntoElement)]
struct ProjectMenuRow {
    project_id: String,
    symbol: Option<String>,
    name: String,
    is_open: bool,
    drag: RowDrag,
    t: Palette,
    app: Entity<LocusApp>,
}

/// What a project row is doing while one of them is dragged.
#[derive(Clone, Copy, PartialEq)]
enum RowDrag {
    None,
    Held,
    MakingRoom { shift: f32, serial: u64 },
}

impl RenderOnce for ProjectMenuRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let hover_state = window.use_keyed_state("project-menu-hover", cx, |_, _| None::<String>);
        // Nothing is hovered during a drag, and rows move out from under the pointer.
        if self.drag != RowDrag::None && hover_state.read(cx).is_some() {
            hover_state.update(cx, |hovered, _| *hovered = None);
        }
        let is_hovered = hover_state.read(cx).as_deref() == Some(self.project_id.as_str());
        let spring = SpringConfig::new(520.0, 36.0, 1.0);

        let hover_for_ev = hover_state.clone();
        let hover_id = self.project_id.clone();
        let hover_for_row_click = hover_state.clone();
        let hover_for_settings_click = hover_state;
        let app_for_click = self.app.clone();
        let app_for_press = self.app.clone();
        let app_for_settings = self.app;
        let press_id = self.project_id.clone();
        let shift_key = match self.drag {
            RowDrag::MakingRoom { serial, .. } => Some(SharedString::from(format!(
                "project-shift-{serial}-{}",
                self.project_id
            ))),
            _ => None,
        };
        let open_id = self.project_id.clone();
        let settings_id = self.project_id.clone();

        let check_key = SharedString::from(format!("project-check-x-{}", self.project_id));
        let gear_key = SharedString::from(format!("project-gear-op-{}", self.project_id));
        let check_right = if is_hovered { 28.0 } else { 4.0 };
        let gear_opacity = if is_hovered { 1.0 } else { 0.0 };

        let trailing = div()
            .relative()
            .h_full()
            .w(if self.is_open { px(42.) } else { px(24.) })
            .flex_shrink_0()
            .when(self.is_open, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(icon(IconName::Check, 13., t.text))
                        .with_spring(
                            check_key,
                            SpringAnimation::new(spring).to(check_right),
                            |el, r| el.right(px(r)),
                        ),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!(
                        "project-settings-{}",
                        self.project_id
                    )))
                    .absolute()
                    .right(px(2.))
                    .top(px(5.))
                    .size(px(22.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(is_hovered, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(t.selected_fill))
                            .tooltip(tooltip("Project settings"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                hover_for_settings_click.update(cx, |hovered, _| *hovered = None);
                                app_for_settings.update(cx, |this, cx| {
                                    this.project_menu_open = false;
                                    this.open_project_settings(&settings_id, window, cx);
                                });
                            })
                    })
                    .child(icon(IconName::Settings, 13., t.text_secondary))
                    .with_spring(
                        gear_key,
                        SpringAnimation::new(spring).to(gear_opacity),
                        |el, o| el.opacity(o.clamp(0.0, 1.0)),
                    ),
            );

        let row = div()
            .id(SharedString::from(format!("project-{}", self.project_id)))
            .relative()
            .h(px(32.))
            .flex_shrink_0()
            .px(px(8.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(crate::ui::ui_px(12.5))
            .cursor_pointer()
            .when(self.drag == RowDrag::Held, |el| el.bg(t.hover_fill))
            .hover(move |s| s.bg(t.hover_fill))
            .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                app_for_press.update(cx, |this, _| this.press_project(&press_id, ev.position));
            })
            .on_hover(move |over, _, cx| {
                hover_for_ev.update(cx, |hovered, cx| {
                    if *over {
                        if hovered.as_deref() != Some(hover_id.as_str()) {
                            *hovered = Some(hover_id.clone());
                            cx.notify();
                        }
                    } else if hovered.as_deref() == Some(hover_id.as_str()) {
                        *hovered = None;
                        cx.notify();
                    }
                });
            })
            .on_click(move |_, _, cx| {
                hover_for_row_click.update(cx, |hovered, _| *hovered = None);
                app_for_click.update(cx, |this, cx| {
                    this.project_menu_open = false;
                    this.open_project(&open_id, cx);
                    cx.notify();
                });
            })
            // A fixed slot, so names line up beside icons and emojis alike.
            .children(
                render_project_symbol(self.symbol.as_deref(), 13., t.text_secondary).map(|glyph| {
                    div()
                        .w(px(17.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .child(glyph)
                }),
            )
            .child(div().flex_1().min_w_0().truncate().child(self.name))
            .child(trailing);
        match (self.drag, shift_key) {
            (RowDrag::MakingRoom { shift, .. }, Some(key)) => row
                .with_spring(key, SpringAnimation::new(spring).to(shift), |el, y| {
                    el.top(px(y))
                })
                .into_any_element(),
            _ => row.into_any_element(),
        }
    }
}

fn project_title(symbol: Option<String>, name: String, t: Palette) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(7.))
        .text_size(crate::ui::ui_px(13.))
        .font_weight(FontWeight::MEDIUM)
        .children(render_project_symbol(
            symbol.as_deref(),
            13.,
            t.text_secondary,
        ))
        .child(div().min_w_0().truncate().child(name))
}

fn power_line_element(text: &'static str, padded: bool, t: Palette) -> Stateful<Div> {
    div()
        .id("sidebar-power-note")
        .min_h(px(POWER_NOTE_H))
        .when(padded, |el| el.px(px(2.)))
        .text_size(crate::ui::ui_px(11.5))
        .line_height(crate::ui::ui_px(15.))
        .text_color(t.text_muted)
        .child(text)
}

fn approx_glyph_width(ch: char) -> f32 {
    if ch.is_ascii_digit()
        || ch.is_ascii_uppercase()
        || matches!(ch, 'm' | 'w' | '@' | '%' | '&' | '#')
    {
        8.0
    } else if matches!(
        ch,
        ' ' | '-' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' | '"' | '(' | ')' | '[' | ']' | '/'
            | '\\' | 'i' | 'l' | 'j' | 't' | 'f' | 'r'
    ) {
        4.2
    } else {
        6.8
    }
}

/// Estimates whether `title` wraps past one line inside `available_w` at 12.5px, breaking on
/// spaces and `-` / `_` / `/`.
fn title_wraps(title: &str, available_w: f32) -> bool {
    let mut line_w = 0.0_f32;
    let mut seg_w = 0.0_f32;
    let mut pending_space_w = 0.0_f32;
    for ch in title.trim_end().chars() {
        let w = approx_glyph_width(ch);
        if ch == ' ' {
            if seg_w > 0.0 {
                line_w += pending_space_w + seg_w;
                seg_w = 0.0;
                pending_space_w = 0.0;
            }
            pending_space_w += w;
        } else if matches!(ch, '-' | '_' | '/') {
            seg_w += w;
            if line_w + pending_space_w + seg_w > available_w {
                return true;
            }
            line_w += pending_space_w + seg_w;
            seg_w = 0.0;
            pending_space_w = 0.0;
        } else {
            seg_w += w;
            if line_w + pending_space_w + seg_w > available_w {
                return true;
            }
        }
    }
    line_w + pending_space_w + seg_w > available_w
}

pub fn row_height_for_width(density: u8, title: &str, sidebar_width: f32) -> f32 {
    row_height_scaled(density, title, sidebar_width, 1.0)
}

pub fn row_height_scaled(density: u8, title: &str, sidebar_width: f32, text_scale: f32) -> f32 {
    let scale = text_scale.clamp(0.8, 1.5);
    let base = match density {
        // Room for a second line of title only when it is likely to wrap at this width.
        0 => {
            let available_w = ((sidebar_width - 58.0) / scale).max(60.0);
            if title_wraps(title, available_w) {
                62.0
            } else {
                46.0
            }
        }
        // The author line over one line of title.
        1 => 44.0,
        // The title alone, with room around it and then without.
        2 => 32.0,
        _ => 27.0,
    };
    if (scale - 1.0).abs() < 0.001 {
        base
    } else {
        (base * scale).round()
    }
}

pub fn row_height(density: u8, title: &str) -> f32 {
    row_height_for_width(density, title, 260.0)
}

/// The small line above a title in the roomiest rows.
pub fn row_lead(
    entry: &PaperEntry,
    ws: &Workspace,
    catalog: &locus_ai::ProviderModels,
) -> String {
    row_lead_with_revealed(entry, ws, catalog, &std::collections::HashSet::new())
}

pub fn row_lead_with_revealed(
    entry: &PaperEntry,
    ws: &Workspace,
    catalog: &locus_ai::ProviderModels,
    revealed: &std::collections::HashSet<String>,
) -> String {
    if matches!(entry.pdf, PdfState::Missing) {
        return "File missing".to_string();
    }
    let p = &entry.paper;
    let has_author = p.authors.as_deref().is_some_and(|s| !s.trim().is_empty())
        || p.authors_year
            .as_deref()
            .is_some_and(|s| s.chars().any(char::is_alphabetic));
    if p.full_title.is_some() && !has_author {
        let year = p
            .published_date
            .as_deref()
            .and_then(|d| {
                let d = d.trim();
                d.get(..4)
                    .filter(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()))
                    .or((!d.is_empty()).then_some(d))
            })
            .or_else(|| {
                p.authors_year
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });
        return [Some("Author not found"), year, p.journal.as_deref().map(str::trim)]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
    }
    let lead = [p.authors_year.as_deref().or(p.published_date.as_deref()), p.journal.as_deref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if lead.is_empty() {
        entry.status_label_for(&ws.criteria, catalog, ws.is_blinded(entry, revealed))
    } else {
        lead
    }
}

fn status_cell(thinking_id: ElementId, status: RowStatus, t: Palette) -> Div {
    div()
        .w(px(12.))
        .h(px(18.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(status_dot_with_id(thinking_id, status, t))
}

/// `status_cell` for a row that is on screen, fading over when its paper's status changes. A row
/// that has just appeared has nothing to fade from.
fn status_fade(
    paper_id: &str,
    status: RowStatus,
    t: Palette,
    window: &mut Window,
    cx: &mut Context<LocusApp>,
) -> Div {
    let seen = window.use_keyed_state(row_id("status-seen", paper_id), cx, |_, _| SeenStatus {
        now: status,
        before: None,
    });
    let clock = cx.background_executor().now();
    // Timed from here rather than by an element, which would start over when a drag begins.
    let before = seen.update(cx, |seen, _| {
        if seen.now != status {
            seen.before = Some((seen.now, clock));
            seen.now = status;
        }
        seen.before
    });
    let fading = before
        .filter(|_| !cx.reduce_motion())
        .map(|(old, since)| {
            let done = clock.duration_since(since).as_secs_f32() / STATUS_FADE.as_secs_f32();
            (old, done)
        })
        .filter(|&(_, done)| done < 1.0);
    let Some((old, done)) = fading else {
        return status_cell(row_id("status-thinking", paper_id), status, t);
    };
    window.request_animation_frame();
    let layer = |status, id_kind, opacity| {
        status_cell(row_id(id_kind, paper_id), status, t)
            .absolute()
            .top_0()
            .left_0()
            .opacity(opacity)
    };
    div()
        .relative()
        .w(px(12.))
        .h(px(18.))
        .flex_shrink_0()
        .child(layer(old, "status-thinking-old", 1.0 - done))
        .child(layer(status, "status-thinking", done))
}

/// Per-band opacity multipliers for dissolving a row softly at the top/bottom edges of
/// the sidebar list in Liquid Glass mode.
#[derive(Clone, Copy, Debug)]
struct RowEdgeFade {
    surface: f32,
    meta: f32,
    title: f32,
}

impl RowEdgeFade {
    const FULL: Self = Self {
        surface: 1.0,
        meta: 1.0,
        title: 1.0,
    };
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dissolve_at_y(
    y: f32,
    vp_top: f32,
    vp_bottom: f32,
    top_strength: f32,
    bottom_strength: f32,
) -> f32 {
    let top = if top_strength > 0.01 {
        let s = smoothstep(0.0, GLASS_TOP_FADE_H, y - vp_top);
        1.0 - top_strength * (1.0 - s)
    } else {
        1.0
    };
    let bottom = if bottom_strength > 0.01 {
        let s = smoothstep(0.0, GLASS_BOTTOM_FADE_H, vp_bottom - y);
        1.0 - bottom_strength * (1.0 - s)
    } else {
        1.0
    };
    top.min(bottom)
}

/// The trailing slot holds actions, a pin, or a selection check.
#[allow(clippy::too_many_arguments)]
fn row_content(
    density: u8,
    two_lines: bool,
    settled: bool,
    is_formatting: bool,
    status: AnyElement,
    lead: String,
    title: String,
    trailing: Vec<AnyElement>,
    edge_fade: RowEdgeFade,
    t: Palette,
) -> Div {
    if density <= 1 {
        div()
            .py(px(3.))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(crate::ui::ui_px(21.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(edge_fade.meta < 0.999, |el| el.opacity(edge_fade.meta))
                    .child(status)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_secondary)
                            .when(is_formatting, |el| el.opacity(0.72))
                            .child(lead),
                    )
                    .children(trailing),
            )
            .child(
                div()
                    .pl(px(18.))
                    .text_size(crate::ui::ui_px(12.5))
                    .line_height(crate::ui::ui_px(16.))
                    .w_full()
                    .when(edge_fade.title < 0.999, |el| el.opacity(edge_fade.title))
                    .map(|el| {
                        if two_lines {
                            el.overflow_hidden().line_clamp(2).text_ellipsis()
                        } else {
                            el.truncate()
                        }
                    })
                    .child(title),
            )
    } else {
        div()
            .h_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(edge_fade.surface < 0.999, |el| el.opacity(edge_fade.surface))
            .child(status)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::ui::ui_px(12.5))
                    .when(settled, |el| el.text_color(t.text_secondary))
                    .child(title),
            )
            .children(trailing)
    }
}

/// The wash over a row that names what just happened to it.
fn row_wash(flash: &RowFlash, filled: bool, t: Palette) -> AnyElement {
    let (fill, edge, tone, text) = match flash.kind {
        FlashKind::Decided(decision) => {
            let tone = decision_color(decision, t);
            let text = match decision {
                Decision::Include => "✓ Included",
                Decision::Exclude => "✕ Excluded",
                Decision::Unsure => "? Unsure",
            };
            let fill = decision_soft_color(decision, t);
            (fill, tone.opacity(0.3), tone, text)
        }
        FlashKind::Settle(_) => (
            t.selected_fill,
            gpui::transparent_black(),
            t.text,
            "✓ Settled",
        ),
    };
    let spring = || SpringAnimation::new(SpringConfig::new(520.0, 30.0, 1.0));
    let serial = flash.serial;
    let label = div().child(text).with_spring(
        SharedString::from(format!("flash-label-{serial}")),
        spring().to(0.0).from(7.0),
        |el, below| el.relative().top(px(below)),
    );
    div()
        .absolute()
        .inset_0()
        .rounded(px(8.))
        .bg(fill)
        .border(px(1.))
        .border_color(edge)
        .flex()
        .items_center()
        .justify_center()
        .text_size(crate::ui::ui_px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tone)
        .child(label)
        .with_spring(
            SharedString::from(format!("flash-{serial}")),
            spring().to(if filled { 1.0 } else { 0.0 }).from(0.0),
            |el, shown| el.opacity(shown.clamp(0.0, 1.0)),
        )
        .into_any_element()
}

fn empty_list_note(why: &'static str, t: Palette) -> Div {
    div()
        .px(px(8.))
        .pt(px(6.))
        .text_size(crate::ui::ui_px(12.5))
        .text_color(t.text_secondary)
        .child(why)
}

fn settled_header(count: usize, open: bool, t: Palette) -> Stateful<Div> {
    let chevron = if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    div()
        .id("settled-header")
        .h(px(26.))
        .px(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(crate::ui::ui_px(12.))
        .text_color(t.text_secondary)
        .child("Settled")
        .child(div().text_color(t.text_muted).child(count.to_string()))
        .child(icon(chevron, 12., t.text_muted))
}

/// A quiet hairline, inset from both edges, in the room above a section.
fn section_rule(shown: bool, t: Palette) -> Div {
    div()
        .h(px(DIVIDER_H))
        .flex_shrink_0()
        .pt(px(3.))
        .when(shown, |el| {
            el.child(div().mx(px(8.)).h(px(1.)).bg(rail_rule_color(t)))
        })
}

/// The one hairline color of the sidebar. A fill alone is lost on glass.
fn rail_rule_color(t: Palette) -> Hsla {
    if t.glass_active {
        t.island_ring
    } else {
        t.selected_fill
    }
}

/// Scrolled-past rows dissolve softly beneath the search bar in solid mode.
/// Liquid Glass fades rows by opacity instead (see `glass_row_opacity`) so no solid band appears.
fn list_top_fade(t: Palette, strength: f32) -> Div {
    if t.glass_active {
        return div();
    }
    let edge = t.sidebar_solid;
    div()
        .absolute()
        .top_0()
        .left(px(-10.))
        .right(px(-10.))
        .h(px(TOP_FADE_H))
        .opacity(strength.clamp(0.0, 1.0))
        .bg(linear_gradient(
            180.,
            linear_color_stop(edge, 0.0),
            linear_color_stop(edge.opacity(0.0), 1.0),
        ))
}

/// Rows dissolve into the sidebar at the foot of the list in solid mode. Takes no pointer events.
fn list_fade(t: Palette, strength: f32) -> Div {
    if t.glass_active {
        return div();
    }
    let edge = t.sidebar_solid;
    div()
        .absolute()
        .bottom_0()
        .left(px(-10.))
        .right(px(-10.))
        .h(px(FADE_H))
        .opacity(strength.clamp(0.0, 1.0))
        .bg(linear_gradient(
            180.,
            linear_color_stop(edge.opacity(0.0), 0.0),
            linear_color_stop(edge, 1.0),
        ))
}

/// Higher-contrast borderless active-paper highlight in the sidebar so the open paper reads
/// clearly at a glance on both Solid and Liquid Glass surfaces without adding a card outline.
fn selected_row_fill(t: Palette) -> Hsla {
    match (t.is_dark, t.glass_active) {
        (true, true) => gpui::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.16 }.into(),
        (true, false) => gpui::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.14 }.into(),
        (false, true) => gpui::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.11 }.into(),
        (false, false) => gpui::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.095 }.into(),
    }
}

/// Calm tonal Selection Style B surface fill behind a multi-selected row (no outline or glow).
/// When a row is also the open paper, blends `accent_soft` over `selected_fill` cleanly.
fn selection_fill(paper_id: &str, picked: bool, open: bool, t: Palette) -> impl IntoElement {
    let fill = if open {
        t.selected_fill.blend(t.accent_soft)
    } else {
        t.accent_soft
    };
    div()
        .absolute()
        .inset_0()
        .rounded(px(8.))
        .bg(fill)
        .with_spring(
            row_id("picked", paper_id),
            SpringAnimation::new(SpringConfig::new(540.0, 36.0, 1.0)).to(if picked {
                1.0
            } else {
                0.0
            }),
            |el, shown: f32| el.opacity(shown.clamp(0.0, 1.0)),
        )
}

fn row_id(kind: &'static str, paper_id: &str) -> ElementId {
    ElementId::from(SharedString::from(format!("{kind}-{paper_id}")))
}

fn separator(t: Palette) -> Div {
    div()
        .h(px(1.))
        .flex_shrink_0()
        .mx(px(8.))
        .my(px(4.))
        .bg(t.hover_fill)
}

/// One option of a menu where the chosen one is ticked. `mark` is a dot before the label.
fn choice(
    label: &'static str,
    mark: Option<gpui::Hsla>,
    chosen: bool,
    t: Palette,
) -> Stateful<Div> {
    div()
        .id(label)
        .h(px(27.))
        .flex_shrink_0()
        .px(px(8.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .text_size(crate::ui::ui_px(12.5))
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill))
        .gap(px(8.))
        .children(mark.map(|color| dot(7., color)))
        .child(div().flex_1().child(label))
        .when(chosen, |el| el.child(icon(IconName::Check, 13., t.text)))
}

/// Solid is the reviewer's decision, a ring is the AI's suggestion, two halves are screeners
/// that disagree, a blue focusing aperture is work under way and grey is not screened.
fn status_dot_with_id(thinking_id: ElementId, status: RowStatus, t: Palette) -> AnyElement {
    let ring = |color| {
        dot(8., gpui::transparent_black())
            .border(px(1.5))
            .border_color(color)
    };
    match status {
        RowStatus::Decided(decision) => dot(8., decision_color(decision, t)).into_any_element(),
        RowStatus::Suggested(decision) => ring(decision_color(decision, t)).into_any_element(),
        RowStatus::Disagreed { primary, secondary } => split_dot(primary, secondary, t),
        RowStatus::Working => thinking_glyph(thinking_id, 12.0, t),
        RowStatus::Blinded => dot(7., t.text_muted).opacity(0.85).into_any_element(),
        RowStatus::Failed => icon(IconName::CircleAlert, 13., t.red).into_any_element(),
        RowStatus::Unscreened => dot(7., t.text_muted).opacity(0.5).into_any_element(),
    }
}

pub(crate) fn split_dot(primary: Decision, secondary: Decision, t: Palette) -> AnyElement {
    let half = |decision| div().w(px(4.)).h(px(9.)).bg(decision_color(decision, t));
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(1.5))
        .child(half(primary).rounded_l_full())
        .child(half(secondary).rounded_r_full())
        .into_any_element()
}

pub(crate) fn status_dot(status: RowStatus, t: Palette) -> AnyElement {
    status_dot_with_id(ElementId::from("status-thinking"), status, t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use locus_core::LocusStore;

    fn test_workspace() -> Workspace {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        store.add_paper(&project.id, "Paper 0", "/none.pdf", 1).unwrap();
        Workspace::load(&store, project, None).unwrap()
    }

    #[test]
    fn row_lead_reports_missing_author_only_for_formatted_papers() {
        let mut ws = test_workspace();

        // Formatted paper with year but missing author.
        ws.papers[0].paper.full_title = Some("Empiric Therapy in Pediatric Pneumonia".into());
        ws.papers[0].paper.authors = None;
        ws.papers[0].paper.authors_year = None;
        ws.papers[0].paper.journal = None;
        ws.papers[0].paper.published_date = Some("1993-02-14".into());
        assert_eq!(
            row_lead(&ws.papers[0], &ws, &locus_ai::ProviderModels::default()),
            "Author not found, 1993"
        );

        // Formatted paper with journal and year, still missing author.
        ws.papers[0].paper.journal = Some("Pediatr Infect Dis J".into());
        assert_eq!(
            row_lead(&ws.papers[0], &ws, &locus_ai::ProviderModels::default()),
            "Author not found, 1993, Pediatr Infect Dis J"
        );

        // Formatted paper with no year and no journal, missing author.
        ws.papers[0].paper.published_date = None;
        ws.papers[0].paper.journal = None;
        assert_eq!(
            row_lead(&ws.papers[0], &ws, &locus_ai::ProviderModels::default()),
            "Author not found"
        );

        // Unformatted paper (full_title is None) keeps the normal status fallback.
        ws.papers[0].paper.full_title = None;
        ws.papers[0].paper.published_date = None;
        ws.papers[0].paper.authors = None;
        ws.papers[0].paper.authors_year = None;
        assert_eq!(
            row_lead(&ws.papers[0], &ws, &locus_ai::ProviderModels::default()),
            ws.papers[0].status_label(&ws.criteria, &locus_ai::ProviderModels::default())
        );

        // Unformatted paper with date only does not say "Author not found".
        ws.papers[0].paper.published_date = Some("1993".into());
        assert_eq!(
            row_lead(&ws.papers[0], &ws, &locus_ai::ProviderModels::default()),
            "1993"
        );

        // Formatted paper with Covidence-style authors_year (no raw authors field) keeps the citation.
        ws.papers[0].paper.full_title = Some("Empiric Therapy in Pediatric Pneumonia".into());
        ws.papers[0].paper.authors = None;
        ws.papers[0].paper.authors_year = Some("Smith, 1993".into());
        assert_eq!(
            row_lead(&ws.papers[0], &ws, &locus_ai::ProviderModels::default()),
            "Smith, 1993"
        );
    }
}

#[cfg(test)]
pub(crate) mod test_probes {
    use std::cell::Cell;

    use gpui::{Bounds, Pixels};

    thread_local! {
        pub static SWITCHER_BOUNDS: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
        pub static PROJECT_MENU_BOUNDS: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
        pub static COVI_ITEM_BOUNDS: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
    }

    pub fn reset_project_menu() {
        PROJECT_MENU_BOUNDS.set(None);
    }
}
