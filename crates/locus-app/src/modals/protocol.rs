use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, AppContext, Context, ElementId, Entity, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, ScrollHandle, SharedString,
    SpringAnimation, SpringConfig, StatefulInteractiveElement, Styled, Subscription, Window, div,
    px,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit_assets::IconName;
use locus_core::{Criterion, CriterionKind, normalize_criterion_options};

use super::{ActiveModal, section};
use crate::app::LocusApp;
use crate::island::thinking_glyph;
use crate::theme::Palette;
use crate::ui::{
    ButtonKind, add_button, button, confirm_in, field, icon, icon_button, switch, text_field,
    tooltip,
};

pub struct ProtocolForm {
    pub(super) protocol: Entity<TextareaState>,
    new_criterion: Entity<InputState>,
    adding: bool,
    criteria_scroll: ScrollHandle,
    rows: Vec<CriterionRow>,
    /// What the reviewer has asked to delete and not confirmed yet.
    removing: Option<String>,
    /// How many human-excluded papers currently cite `removing`.
    removing_excluded_count: usize,
    /// Optional replacement criterion when deleting a cited criterion (`None` = unspecified).
    removing_replacement: Option<String>,
    /// The model picker beside "Draft from protocol", apart from the composer's.
    pub model_menu_open: bool,
    _subscriptions: [Subscription; 3],
}

struct CriterionRow {
    id: String,
    title: Entity<InputState>,
    description: Entity<TextareaState>,
    new_option: Entity<InputState>,
    _subscriptions: [Subscription; 3],
}

fn description_placeholder(kind: CriterionKind) -> &'static str {
    match kind {
        CriterionKind::OneOf => "Matching rules or synonyms (optional)",
        CriterionKind::Inclusion | CriterionKind::Exclusion => "Describe the rule",
    }
}

fn kind_segment_width(kind: CriterionKind) -> f32 {
    match kind {
        CriterionKind::Inclusion => 76.0,
        CriterionKind::Exclusion => 78.0,
        CriterionKind::OneOf => 70.0,
    }
}

fn kind_segment_x(kind: CriterionKind) -> f32 {
    match kind {
        CriterionKind::Inclusion => 2.0,
        CriterionKind::Exclusion => 2.0 + kind_segment_width(CriterionKind::Inclusion),
        CriterionKind::OneOf => {
            2.0 + kind_segment_width(CriterionKind::Inclusion)
                + kind_segment_width(CriterionKind::Exclusion)
        }
    }
}

impl ProtocolForm {
    pub fn new(
        initial_protocol: &str,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> Self {
        let initial = initial_protocol.to_string();
        let protocol = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .default_value(initial)
        });
        let new_criterion =
            cx.new(|cx| InputState::new(window, cx).placeholder("Name the criterion"));
        // Escape closes the model picker before it closes the dialog.
        let app = cx.weak_entity();
        let escape = cx.intercept_keystrokes(move |event, _, cx| {
            if event.keystroke.key != "escape" {
                return;
            }
            let closed = app.update(cx, |this, cx| {
                this.close_protocol_model_menu(cx) || this.dismiss_project_action(cx)
            });
            if closed.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        let subscriptions = [
            escape,
            cx.subscribe_in(&protocol, window, |this, _, event, _, cx| {
                if let InputEvent::Change = event {
                    this.on_project_protocol_changed(cx);
                }
            }),
            cx.subscribe_in(
                &new_criterion,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.add_typed_criterion(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        Self {
            protocol,
            new_criterion,
            adding: false,
            criteria_scroll: ScrollHandle::new(),
            rows: Vec::new(),
            removing: None,
            removing_excluded_count: 0,
            removing_replacement: None,
            model_menu_open: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn sync_rows(
        &mut self,
        criteria: &[Criterion],
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) {
        self.rows
            .retain(|row| criteria.iter().any(|c| c.id == row.id));
        for c in criteria {
            if !self.rows.iter().any(|row| row.id == c.id) {
                self.rows.push(CriterionRow::new(c, window, cx));
            }
        }
    }
}

impl CriterionRow {
    fn new(c: &Criterion, window: &mut Window, cx: &mut Context<LocusApp>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).default_value(c.title.clone()));
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .placeholder(description_placeholder(c.kind))
                .default_value(c.description.clone())
        });
        let new_option = cx.new(|cx| InputState::new(window, cx).placeholder("Add option\u{2026}"));
        let (for_title, for_description, for_option) = (c.id.clone(), c.id.clone(), c.id.clone());
        let subscriptions = [
            cx.subscribe_in(&title, window, move |this, _, event, _, cx| {
                if let InputEvent::Change = event {
                    this.save_criterion_fields(&for_title, cx);
                }
            }),
            cx.subscribe_in(&description, window, move |this, _, event, _, cx| {
                if let InputEvent::Change = event {
                    this.save_criterion_fields(&for_description, cx);
                }
            }),
            cx.subscribe_in(
                &new_option,
                window,
                move |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        this.commit_criterion_option(&for_option, window, cx);
                    }
                    InputEvent::Change => {
                        this.on_option_input_changed(&for_option, window, cx);
                    }
                    _ => {}
                },
            ),
        ];
        Self {
            id: c.id.clone(),
            title,
            description,
            new_option,
            _subscriptions: subscriptions,
        }
    }
}

impl LocusApp {
    pub(super) fn save_project_fields(&mut self, cx: &mut Context<Self>) {
        let ActiveModal::Project(state) = &self.modal else {
            return;
        };
        if state.is_new {
            return;
        }
        let name = state.name.read(cx).value();
        let protocol = state.protocol.protocol.read(cx).value();
        self.edit_project(&name, &protocol, cx);
    }

    /// A criterion with a blank title keeps its last one.
    fn save_criterion_fields(&mut self, id: &str, cx: &mut Context<Self>) {
        let ActiveModal::Project(state) = &self.modal else {
            return;
        };
        let Some(row) = state.protocol.rows.iter().find(|row| row.id == id) else {
            return;
        };
        let title = row.title.read(cx).value().trim().to_string();
        let description = row.description.read(cx).value().trim().to_string();
        self.change_criterion(id, cx, |c| {
            if !title.is_empty() {
                c.title = title;
            }
            c.description = description;
        });
    }

    fn change_criterion(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Criterion),
    ) {
        let Some(saved) = self.criteria().iter().find(|c| c.id == id) else {
            return;
        };
        let mut new = saved.clone();
        change(&mut new);
        if new != *saved {
            self.save_criterion(new, cx);
        }
    }

    pub(crate) fn set_criterion_kind(
        &mut self,
        id: &str,
        kind: CriterionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_criterion(id, cx, |c| c.kind = kind);
        let description = match &self.modal {
            ActiveModal::Project(state) => state
                .protocol
                .rows
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.description.clone()),
            _ => None,
        };
        if let Some(description) = description {
            description.update(cx, |state, cx| {
                state.set_placeholder(description_placeholder(kind), window, cx);
            });
        }
    }

    pub(crate) fn add_criterion_options(
        &mut self,
        id: &str,
        options: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let cleaned = normalize_criterion_options(&options);
        if cleaned.is_empty() {
            return;
        }
        self.change_criterion(id, cx, |c| {
            c.options.extend(cleaned);
            c.options = normalize_criterion_options(&c.options);
        });
    }

    pub(crate) fn remove_criterion_option(
        &mut self,
        id: &str,
        option: &str,
        cx: &mut Context<Self>,
    ) {
        self.change_criterion(id, cx, |c| {
            c.options.retain(|opt| opt != option);
        });
    }

    fn on_option_input_changed(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = match &self.modal {
            ActiveModal::Project(state) => state
                .protocol
                .rows
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.new_option.clone()),
            _ => None,
        };
        let Some(input) = input else {
            return;
        };
        let raw = input.read(cx).value().to_string();
        if !raw.contains(',') {
            cx.notify();
            return;
        }
        let mut parts: Vec<&str> = raw.split(',').collect();
        let remainder = parts.pop().unwrap_or_default().trim_start().to_string();
        let completed: Vec<String> = parts.into_iter().map(String::from).collect();
        self.add_criterion_options(id, completed, cx);
        input.update(cx, |state, cx| state.set_value(remainder, window, cx));
    }

    pub(crate) fn commit_criterion_option(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = match &self.modal {
            ActiveModal::Project(state) => state
                .protocol
                .rows
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.new_option.clone()),
            _ => None,
        };
        let Some(input) = input else {
            return;
        };
        let raw = input.read(cx).value().to_string();
        let parts: Vec<String> = raw.split(',').map(String::from).collect();
        self.add_criterion_options(id, parts, cx);
        if !raw.is_empty() {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }

    fn commit_all_pending_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending: Vec<String> = match &self.modal {
            ActiveModal::Project(state) => state
                .protocol
                .rows
                .iter()
                .filter(|row| !row.new_option.read(cx).value().trim().is_empty())
                .map(|row| row.id.clone())
                .collect(),
            _ => Vec::new(),
        };
        for id in pending {
            self.commit_criterion_option(&id, window, cx);
        }
    }

    fn add_typed_criterion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (ActiveModal::Project(state), Some(ws)) = (&self.modal, &self.workspace) else {
            return;
        };
        let input = state.protocol.new_criterion.clone();
        let title = input.read(cx).value().trim().to_string();
        if title.is_empty() {
            return;
        }
        let project_id = ws.project.id.clone();
        self.add_criterion(&project_id, &title, "", CriterionKind::Inclusion, true, cx);
        input.update(cx, |input, cx| input.set_value("", window, cx));
        if let ActiveModal::Project(state) = &self.modal {
            state.protocol.criteria_scroll.scroll_to_bottom();
        }
    }

    fn start_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let ActiveModal::Project(state) = &mut self.modal {
            state.protocol.adding = true;
            state
                .protocol
                .new_criterion
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn set_removing(&mut self, removing: Option<String>, cx: &mut Context<Self>) {
        let excluded_count = removing
            .as_deref()
            .and_then(|id| self.store.count_papers_excluded_by_criterion(id).ok())
            .unwrap_or(0);
        if let ActiveModal::Project(state) = &mut self.modal {
            state.protocol.removing = removing;
            state.protocol.removing_excluded_count = excluded_count;
            state.protocol.removing_replacement = None;
        }
        cx.notify();
    }

    fn set_removing_replacement(&mut self, replacement: Option<String>, cx: &mut Context<Self>) {
        if let ActiveModal::Project(state) = &mut self.modal {
            state.protocol.removing_replacement = replacement;
        }
        cx.notify();
    }

    fn set_protocol_model_menu(&mut self, open: bool) {
        if let ActiveModal::Project(state) = &mut self.modal {
            state.protocol.model_menu_open = open;
        }
    }

    /// Whether there was an open picker to close.
    fn close_protocol_model_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = matches!(&self.modal, ActiveModal::Project(s) if s.protocol.model_menu_open);
        if open {
            self.set_protocol_model_menu(false);
            cx.notify();
        }
        open
    }

    /// The model that drafts, then the button, which shows the thinking glyph while it works.
    pub(super) fn render_draft_controls(
        &self,
        form: &ProtocolForm,
        flags: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy = if flags {
            self.drafting_flags.is_some()
        } else {
            self.drafting
        };
        let draft = if busy {
            div()
                .id("draft-criteria")
                .h(px(28.))
                .px(px(11.))
                .flex_shrink_0()
                .rounded(px(8.))
                .bg(t.selected_fill)
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(crate::ui::ui_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_secondary)
                .child(thinking_glyph("protocol-draft-thinking", 14.0, t))
                .child(if flags {
                    "Drafting flags…"
                } else {
                    "Drafting criteria…"
                })
        } else {
            button(
                "draft-criteria",
                "Draft from protocol",
                ButtonKind::Secondary,
                t,
            )
            .tooltip(tooltip(if flags {
                "Add keywords from the protocol and skip duplicates"
            } else {
                "Suggest criteria from the protocol text for you to approve"
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_protocol_model_menu(false);
                if flags {
                    this.draft_flags(cx);
                } else {
                    this.draft_criteria(cx);
                }
            }))
        };
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.render_model_picker(
                "protocol-model-picker",
                form.model_menu_open,
                Self::set_protocol_model_menu,
                false,
                t,
                cx,
            ))
            .child(draft)
    }

    pub(super) fn render_protocol_editor(
        &self,
        form: &ProtocolForm,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_protocol = !form.protocol.read(cx).value().trim().is_empty();
        let unapproved = self.criteria().iter().filter(|c| !c.approved).count();
        let last = self.criteria().len().saturating_sub(1);
        let hide_ai = self
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.project.hide_ai_until_decided);
        let rows: Vec<AnyElement> = self
            .criteria()
            .iter()
            .enumerate()
            .filter_map(|(idx, c)| {
                let row = form.rows.iter().find(|row| row.id == c.id)?;
                let removing = form.removing.as_ref() == Some(&c.id);
                let excluded_count = if removing {
                    form.removing_excluded_count
                } else {
                    0
                };
                let replacement = if removing {
                    form.removing_replacement.as_deref()
                } else {
                    None
                };
                Some(self.render_criterion_editor(
                    c,
                    row,
                    idx == 0,
                    idx == last,
                    removing,
                    excluded_count,
                    replacement,
                    t,
                    cx,
                ))
            })
            .collect();
        let typed = !form.new_criterion.read(cx).value().trim().is_empty();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div().flex_shrink_0().pb(px(10.)).child(
                    field(t).bg(t.card_bg).py(px(5.)).child(
                        Textarea::new(&form.protocol)
                            .appearance(false)
                            .h(px(100.))
                            .w_full()
                            .text_size(crate::ui::ui_px(12.5)),
                    ),
                ),
            )
            .child(
                div()
                    .id("protocol-hide-ai-row")
                    .flex_shrink_0()
                    .mb(px(12.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .bg(t.card_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .cursor_pointer()
                    .tooltip(tooltip(
                        "Blinds AI verdicts and evidence until you record Include, Exclude, or Unsure.",
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_hide_ai_until_decided(!hide_ai, cx);
                    }))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.5))
                            .text_color(t.text)
                            .child("Hide AI until I decide"),
                    )
                    .child(switch("hide-ai-until-decided", hide_ai, t)),
            )
            .child(
                section("Criteria").flex_shrink_0().child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .when(has_protocol, |el| {
                            el.child(self.render_draft_controls(form, false, t, cx))
                        })
                        .when(unapproved > 1, |el| {
                            el.child(
                                button("approve-all", "Approve all", ButtonKind::Secondary, t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let ids: Vec<String> =
                                            this.criteria().iter().map(|c| c.id.clone()).collect();
                                        for id in ids {
                                            this.change_criterion(&id, cx, |c| c.approved = true);
                                        }
                                    })),
                            )
                        }),
                ),
            )
            .child(
                div()
                    .id("protocol-criteria")
                    .mt(px(8.))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&form.criteria_scroll)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(rows),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .pt(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .map(|el| {
                        if !form.adding {
                            return el.child(
                                add_button("add-criterion", "Add criterion", t).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.start_adding(window, cx);
                                    }),
                                ),
                            );
                        }
                        el.child(text_field(&form.new_criterion, t).flex_1()).child(
                            button("add-typed-criterion", "Add", ButtonKind::Secondary, t)
                                .when(!typed, |b| b.opacity(0.45))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_typed_criterion(window, cx);
                                })),
                        )
                    })
                    .when(!form.adding, |el| el.child(div().flex_1()))
                    .child(
                        button("save-protocol", "Done", ButtonKind::Primary, t).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.commit_all_pending_options(window, cx);
                                this.add_typed_criterion(window, cx);
                                this.close_modal(window, cx);
                            }),
                        ),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_criterion_editor(
        &self,
        c: &Criterion,
        row: &CriterionRow,
        first: bool,
        last: bool,
        removing: bool,
        removing_excluded_count: usize,
        removing_replacement: Option<&str>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = |name: &str| ElementId::Name(SharedString::from(format!("{name}-{}", c.id)));
        let kind_spring = SpringConfig::new(520.0, 36.0, 1.0);
        let kind_target_x = kind_segment_x(c.kind);
        let kind_target_w = kind_segment_width(c.kind);
        let kind_pill = div()
            .absolute()
            .top(px(2.))
            .h(px(24.))
            .child(
                div()
                    .h_full()
                    .rounded(px(6.))
                    .bg(if t.is_dark {
                        t.island_btn_hover
                    } else {
                        t.card_bg
                    })
                    .shadow(vec![t.card_shadow()])
                    .with_spring(
                        SharedString::from(format!("criterion-kind-pill-w-{}", c.id)),
                        SpringAnimation::new(kind_spring).to(kind_target_w),
                        |el, w| el.w(px(w.max(0.0))),
                    ),
            )
            .with_spring(
                SharedString::from(format!("criterion-kind-pill-{}", c.id)),
                SpringAnimation::new(kind_spring).to(kind_target_x),
                |el, x| el.left(px(x)),
            );
        let kind_segment = |kind: CriterionKind, text: &'static str, cx: &mut Context<Self>| {
            let criterion_id = c.id.clone();
            let active = c.kind == kind;
            div()
                .id(id(text))
                .relative()
                .w(px(kind_segment_width(kind)))
                .h(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .text_size(crate::ui::ui_px(12.))
                .text_color(if active { t.text } else { t.text_secondary })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.text_color(t.text)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_criterion_kind(&criterion_id, kind, window, cx)
                }))
                .child(text)
        };
        let move_button = |delta: isize, enabled: bool, cx: &mut Context<Self>| {
            let (name, tip) = if delta < 0 {
                (IconName::ArrowUp, "Move criterion up")
            } else {
                (IconName::ArrowDown, "Move criterion down")
            };
            let criterion_id = c.id.clone();
            icon_button(id(tip), name, tip, t)
                .when(!enabled, |b| b.opacity(0.3))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.move_criterion(&criterion_id, delta, cx);
                }))
        };
        let actions = if removing {
            let criterion_id = c.id.clone();
            let chosen_replacement = removing_replacement.map(String::from);
            let confirmation = div()
                .flex()
                .gap(px(6.))
                .child(
                    button(id("remove"), "Delete criterion", ButtonKind::Destructive, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.delete_criterion_with_reassignment(
                                &criterion_id,
                                chosen_replacement.as_deref(),
                                cx,
                            );
                            this.set_removing(None, cx);
                        })),
                )
                .child(
                    button(id("keep"), "Keep", ButtonKind::Quiet, t)
                        .on_click(cx.listener(|this, _, _, cx| this.set_removing(None, cx))),
                );
            confirm_in(id("confirm-remove"), confirmation).into_any_element()
        } else {
            let (to_approve, to_remove) = (c.id.clone(), c.id.clone());
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .when(!c.approved, |el| {
                    el.child(
                        button(id("approve"), "Approve", ButtonKind::Secondary, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.change_criterion(&to_approve, cx, |c| c.approved = true);
                            }),
                        ),
                    )
                })
                .child(move_button(-1, !first, cx))
                .child(move_button(1, !last, cx))
                .child(
                    icon_button(id("ask-remove"), IconName::Trash, "Delete criterion", t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.set_removing(Some(to_remove.clone()), cx);
                        }),
                    ),
                )
                .into_any_element()
        };
        let options_row = (c.kind == CriterionKind::OneOf).then(|| {
            let option_typed = !row.new_option.read(cx).value().trim().is_empty();
            let chips = c.options.iter().enumerate().map(|(opt_idx, opt)| {
                let criterion_id = c.id.clone();
                let to_remove = opt.clone();
                let chip_tip = (opt.chars().count() > 28).then(|| opt.clone());
                div()
                    .h(px(24.))
                    .pl(px(9.))
                    .pr(px(4.))
                    .rounded_full()
                    .bg(t.selected_fill)
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text)
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "option-chip-{}-{opt_idx}",
                                c.id
                            ))))
                            .max_w(px(260.))
                            .truncate()
                            .when_some(chip_tip, |el, tip| el.tooltip(tooltip(tip)))
                            .child(opt.clone()),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "remove-option-{}-{opt_idx}",
                                c.id
                            ))))
                            .size(px(16.))
                            .flex_shrink_0()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(t.island_btn_hover))
                            .tooltip(tooltip("Remove option"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_criterion_option(&criterion_id, &to_remove, cx);
                            }))
                            .child(icon(IconName::Close, 11., t.text_secondary)),
                    )
            });
            let add_btn = option_typed.then(|| {
                let criterion_id = c.id.clone();
                button(id("add-option"), "Add", ButtonKind::Quiet, t)
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(6.))
                    .text_size(crate::ui::ui_px(11.5))
                    .text_color(t.text)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.commit_criterion_option(&criterion_id, window, cx);
                    }))
            });
            let input_box = div()
                .h(px(24.))
                .min_w(px(130.))
                .flex_1()
                .flex()
                .items_center()
                .gap(px(4.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div().flex_1().min_w(px(96.)).child(
                        Input::new(&row.new_option)
                            .appearance(false)
                            .w_full()
                            .text_size(crate::ui::ui_px(12.)),
                    ),
                )
                .children(add_btn);
            div()
                .px(px(6.))
                .py(px(3.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(5.))
                .children(chips)
                .child(input_box)
        });
        let removal_warning = (removing && removing_excluded_count > 0).then(|| {
            let paper_word = if removing_excluded_count == 1 {
                "paper was"
            } else {
                "papers were"
            };
            let other_criteria: Vec<(String, String)> = self
                .criteria()
                .iter()
                .filter(|other| other.id != c.id)
                .map(|other| (other.id.clone(), other.title.clone()))
                .collect();
            let choice_pill = |el_id: ElementId,
                               label: String,
                               selected: bool,
                               target: Option<String>,
                               cx: &mut Context<Self>| {
                div()
                    .id(el_id)
                    .px(px(9.))
                    .py(px(4.))
                    .rounded(px(7.))
                    .bg(if selected {
                        t.primary_bg
                    } else {
                        t.card_bg
                    })
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(if selected { t.primary_fg } else { t.text })
                    .cursor_pointer()
                    .when(!selected, |el| el.hover(move |s| s.bg(t.selected_fill)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_removing_replacement(target.clone(), cx);
                    }))
                    .child(label)
            };
            let unspecified_selected = removing_replacement.is_none();
            let mut choices = div()
                .flex()
                .flex_wrap()
                .gap(px(5.))
                .child(choice_pill(
                    id("reassign-unspecified"),
                    "Unspecified reason".into(),
                    unspecified_selected,
                    None,
                    cx,
                ));
            for (other_id, other_title) in other_criteria {
                let selected = removing_replacement == Some(other_id.as_str());
                let el_id = ElementId::Name(SharedString::from(format!(
                    "reassign-{}-{other_id}",
                    c.id
                )));
                choices = choices.child(choice_pill(
                    el_id,
                    other_title,
                    selected,
                    Some(other_id),
                    cx,
                ));
            }
            div()
                .mt(px(4.))
                .mx(px(6.))
                .p(px(9.))
                .rounded(px(8.))
                .bg(t.hover_fill)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.amber)
                        .child(format!(
                            "{removing_excluded_count} {paper_word} excluded using this criterion."
                        )),
                )
                .child(
                    div()
                        .text_size(crate::ui::ui_px(11.5))
                        .text_color(t.text_secondary)
                        .child("Reassign them to another criterion or mark as unspecified:"),
                )
                .child(choices)
        });
        div()
            .p(px(8.))
            .rounded(px(12.))
            .bg(t.card_bg)
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(text_field(&row.title, t).bg(gpui::transparent_black()))
            .child(
                field(t).bg(gpui::transparent_black()).child(
                    Textarea::new(&row.description)
                        .appearance(false)
                        .w_full()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(t.text_secondary),
                ),
            )
            .children(options_row)
            .children(removal_warning)
            .child(
                div()
                    .pt(px(4.))
                    .pl(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .relative()
                            .p(px(2.))
                            .rounded(px(8.))
                            .bg(t.hover_fill)
                            .flex()
                            .flex_shrink_0()
                            .child(kind_pill)
                            .child(kind_segment(CriterionKind::Inclusion, "Inclusion", cx))
                            .child(kind_segment(CriterionKind::Exclusion, "Exclusion", cx))
                            .child(kind_segment(CriterionKind::OneOf, "One of", cx)),
                    )
                    .child(actions),
            )
            .into_any_element()
    }
}
