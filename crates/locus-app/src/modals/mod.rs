//! Dialogs. One at a time, never nested. Edits in them are saved as they are made.

mod bibliography;
mod calibration;
mod covidence;
mod flags;
mod local_models;
mod new_project;
mod protocol;
mod settings;
mod share;
mod transfer;

pub use covidence::CovidenceImportState;
pub use local_models::ProvidersSubpage;
pub use settings::{SettingsPage, SettingsResetUndo};
pub use share::{ShareModalState, ShareScope};
#[cfg(test)]
pub use share::{
    CitationFormat, ProjectShareMode, project_citations_export, project_prisma_summary,
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, AppContext, Context, Corners, Div, Entity, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement,
    SharedString, SpringAnimation, SpringConfig, Stateful, StatefulInteractiveElement, Styled,
    Subscription, Window, deferred, div, px, relative,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_kit_assets::IconName;
use locus_core::CalibrationReport;

use crate::app::LocusApp;
use crate::theme::Palette;
use crate::ui::{
    ButtonKind, PROJECT_ICON_PREFIX, PROJECT_ICONS, ProjectIcon, button, confirm_in, icon,
    icon_button, popover, presence, render_project_symbol, text_field, tooltip,
};
use crate::workspace::Workspace;

use flags::FlagsForm;
use new_project::{DEFAULT_PROJECT_ICON, default_icon_for};
use protocol::ProtocolForm;
use settings::SettingsForm;

/// Names a dialog, for buttons, shortcuts and `--modal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKind {
    NewProject,
    Protocol,
    Flags,
    Settings,
    Calibration,
    Shortcuts,
    Share,
    Covidence,
}

impl ModalKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "new-project" => Some(Self::NewProject),
            "protocol" => Some(Self::Protocol),
            "flags" => Some(Self::Flags),
            "settings" => Some(Self::Settings),
            "calibration" => Some(Self::Calibration),
            "shortcuts" => Some(Self::Shortcuts),
            "share" => Some(Self::Share),
            "covidence" => Some(Self::Covidence),
            _ => None,
        }
    }
}

/// What a reset clears.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetScope {
    /// The AI's suggestion and evidence.
    Analysis,
    /// Also the reviewer's decision, note and chat.
    Screening,
}

/// Active tab inside the unified project settings dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectTab {
    Protocol,
    Flags,
    Calibration,
}

impl ProjectTab {
    const ALL: [Self; 3] = [Self::Protocol, Self::Flags, Self::Calibration];

    fn label(self) -> &'static str {
        match self {
            Self::Protocol => "Protocol",
            Self::Flags => "Flags",
            Self::Calibration => "Calibration",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Protocol => 72.0,
            Self::Flags => 56.0,
            Self::Calibration => 88.0,
        }
    }

    fn offset_x(self) -> f32 {
        match self {
            Self::Protocol => 2.0,
            Self::Flags => 2.0 + Self::Protocol.width(),
            Self::Calibration => 2.0 + Self::Protocol.width() + Self::Flags.width(),
        }
    }
}

/// Icons whose slug or keywords contain `query`, in catalog order.
fn filter_icons(query: &str) -> Vec<&'static ProjectIcon> {
    let term = query.trim().to_ascii_lowercase();
    let slug_term = term.replace(' ', "-");
    PROJECT_ICONS
        .iter()
        .filter(|entry| entry.slug.contains(&slug_term) || entry.keywords.contains(&term))
        .collect()
}

/// The next icon symbol for the project: the best keyword matches in its name and protocol,
/// cycled through, or a short general set if none match.
fn next_auto_pick_icon(current: &str, name: &str, protocol: &str) -> String {
    const FALLBACK: [&str; 4] = ["book-open", "file-text", "microscope", "library"];
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !(c.is_ascii_alphabetic() || c == '-'))
            .map(|word| word.trim_matches('-').to_ascii_lowercase())
            .filter(|word| !word.is_empty())
            .collect()
    };
    let (name, protocol) = (words(name), words(protocol));
    let mut scored: Vec<(&str, usize)> = PROJECT_ICONS
        .iter()
        .filter_map(|entry| {
            let hit = |word: &&String| {
                entry.keywords.split_whitespace().any(|keyword| {
                    word.as_str() == keyword
                        || (keyword.len() > 4 && word.starts_with(keyword))
                        || (word.len() > 4 && keyword.starts_with(word.as_str()))
                })
            };
            let score =
                name.iter().filter(hit).count() * 5 + protocol.iter().filter(hit).count().min(4);
            (score > 0).then_some((entry.slug, score))
        })
        .collect();
    // Stable, so ties keep catalog order.
    scored.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let mut slugs: Vec<&str> = scored.into_iter().take(5).map(|(slug, _)| slug).collect();
    if slugs.is_empty() {
        slugs.extend(FALLBACK);
    }
    let next = current
        .strip_prefix(PROJECT_ICON_PREFIX)
        .and_then(|current| slugs.iter().position(|&slug| slug == current))
        .map_or(0, |i| (i + 1) % slugs.len());
    format!("{PROJECT_ICON_PREFIX}{}", slugs[next])
}

/// Unified project creation and settings modal (Symbol + Name + Protocol/Criteria, Flags,
/// Calibration).
pub struct ProjectModalState {
    pub is_new: bool,
    pub tab: ProjectTab,
    pub name: Entity<InputState>,
    pub emoji: String,
    pub emoji_auto: bool,
    pub emoji_picker_open: bool,
    emoji_picker_was_open: bool,
    pub emoji_search: Entity<InputState>,
    pub protocol: ProtocolForm,
    pub flags: FlagsForm,
    pub calibration: Option<CalibrationReport>,
    shared_report: Option<locus_core::transfer::SharedCalibration>,
    transfer: transfer::TransferState,
    _subscriptions: [Subscription; 2],
}

impl ProjectModalState {
    fn new_project(window: &mut Window, cx: &mut Context<LocusApp>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Project name"));
        name.update(cx, |input, cx| input.focus(window, cx));
        let emoji_search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter icons…"));
        let protocol = ProtocolForm::new("", "Paste your protocol, or add it later", window, cx);
        let flags = FlagsForm::new(false, window, cx);
        let subscriptions = Self::subscribe_header(&name, &emoji_search, window, cx);
        Self {
            is_new: true,
            tab: ProjectTab::Protocol,
            name,
            emoji: DEFAULT_PROJECT_ICON.to_string(),
            emoji_auto: true,
            emoji_picker_open: false,
            emoji_picker_was_open: false,
            emoji_search,
            protocol,
            flags,
            calibration: None,
            shared_report: None,
            transfer: Default::default(),
            _subscriptions: subscriptions,
        }
    }

    fn for_project(
        ws: &Workspace,
        tab: ProjectTab,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> Self {
        let project = &ws.project;
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Project name")
                .default_value(project.name.clone())
        });
        let emoji = project
            .symbol
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| default_icon_for(&project.name, &project.protocol_text));
        let emoji_search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter icons…"));
        let protocol = ProtocolForm::new(&project.protocol_text, "Paste your protocol", window, cx);
        let flags = FlagsForm::new(tab == ProjectTab::Flags, window, cx);
        let calibration = Some(calibration::compare(ws));
        let subscriptions = Self::subscribe_header(&name, &emoji_search, window, cx);
        Self {
            is_new: false,
            tab,
            name,
            emoji,
            emoji_auto: false,
            emoji_picker_open: false,
            emoji_picker_was_open: false,
            emoji_search,
            protocol,
            flags,
            calibration,
            shared_report: None,
            transfer: Default::default(),
            _subscriptions: subscriptions,
        }
    }

    fn subscribe_header(
        name: &Entity<InputState>,
        emoji_search: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> [Subscription; 2] {
        [
            cx.subscribe_in(name, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.on_project_name_changed(cx),
                InputEvent::PressEnter { .. } => {
                    if matches!(&this.modal, ActiveModal::Project(state) if state.is_new) {
                        this.submit_new_project(window, cx);
                    }
                }
                _ => {}
            }),
            cx.subscribe_in(
                emoji_search,
                window,
                |this, input, event, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => {
                        let query = input.read(cx).value().to_string();
                        if !matches!(&this.modal, ActiveModal::Project(_)) {
                            return;
                        }
                        if let Some(symbol) = filter_icons(&query)
                            .first()
                            .map(|entry| format!("{PROJECT_ICON_PREFIX}{}", entry.slug))
                        {
                            this.select_project_emoji(&symbol, true, cx);
                        }
                    }
                    _ => {}
                },
            ),
        ]
    }
}

/// The open dialog with its inputs, which are dropped when it closes.
pub enum ActiveModal {
    None,
    Project(ProjectModalState),
    Settings(SettingsForm),
    Share(ShareModalState),
    Details(bibliography::DetailsForm),
    FormatNames { online: bool },
    CovidenceImport(CovidenceImportState),
    ConfirmRemove {
        paper_id: String,
        title: String,
    },
    ConfirmReset {
        paper_id: String,
        title: String,
        scope: ResetScope,
    },
}

impl ActiveModal {
    /// Drops blur-saving subscriptions and closes floating sub-menus before the dialog fades out.
    pub(crate) fn retire(&mut self) {
        match self {
            Self::Settings(form) => form.retire(),
            Self::Project(state) => {
                state.emoji_picker_open = false;
                state.protocol.model_menu_open = false;
                if matches!(state.transfer, transfer::TransferState::Menu) {
                    state.transfer = transfer::TransferState::Closed;
                }
                state.flags.cancel_drag();
            }
            _ => {}
        }
    }
}

impl LocusApp {
    /// Open the unified project settings dialog for `project_id` (switching to it if needed).
    #[allow(dead_code)]
    pub fn open_project_settings(
        &mut self,
        project_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = self
            .workspace
            .as_ref()
            .is_some_and(|ws| ws.project.id == project_id);
        if !already_open {
            if let Some(project) = self.projects.iter().find(|p| p.id == project_id).cloned()
                && let Some(workspace) = self.saved(Workspace::load(&self.store, project, None), cx)
            {
                self.show_workspace(Some(workspace), cx);
            } else {
                self.open_project(project_id, cx);
            }
        }
        self.open_modal(ModalKind::Protocol, window, cx);
    }

    pub fn open_modal(&mut self, kind: ModalKind, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_rail_menus();
        self.focus_handle.focus(window, cx);
        let modal =
            match (kind, &self.workspace) {
                (ModalKind::NewProject, _) => {
                    ActiveModal::Project(ProjectModalState::new_project(window, cx))
                }
                (ModalKind::Settings, _) => {
                    self.open_settings_page(self.last_settings_page, window, cx);
                    return;
                }
                (ModalKind::Shortcuts, _) => {
                    self.open_settings_page(SettingsPage::Hotkeys, window, cx);
                    return;
                }
                (ModalKind::Protocol, Some(ws)) => ActiveModal::Project(
                    ProjectModalState::for_project(ws, ProjectTab::Protocol, window, cx),
                ),
                (ModalKind::Flags, Some(ws)) => ActiveModal::Project(
                    ProjectModalState::for_project(ws, ProjectTab::Flags, window, cx),
                ),
                (ModalKind::Calibration, Some(ws)) => ActiveModal::Project(
                    ProjectModalState::for_project(ws, ProjectTab::Calibration, window, cx),
                ),
                (ModalKind::Share, Some(_)) => {
                    self.open_share(ShareScope::Project, window, cx);
                    return;
                }
                (ModalKind::Covidence, Some(_)) => {
                    ActiveModal::CovidenceImport(CovidenceImportState::default())
                }
                (
                    ModalKind::Protocol
                    | ModalKind::Flags
                    | ModalKind::Calibration
                    | ModalKind::Share
                    | ModalKind::Covidence,
                    None,
                ) => return,
            };
        self.modal = modal;
        if let ActiveModal::Project(state) = &mut self.modal
            && !state.is_new
            && let Some(ws) = &self.workspace
        {
            state.shared_report = self.store.shared_calibration(&ws.project.id).ok().flatten();
        }
        self.sync_modal_rows(window, cx);
        cx.notify();
    }

    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut closed = std::mem::replace(&mut self.modal, ActiveModal::None);
        let was_project = matches!(closed, ActiveModal::Project(_));
        if !matches!(closed, ActiveModal::None) {
            closed.retire();
            self.closing_modal = closed;
        }
        if was_project && let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) {
            self.sync_project_config(&project_id);
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    /// Give each criterion or flag its inputs. Rows can appear while a dialog is open, for
    /// example when drafted criteria arrive.
    pub fn sync_modal_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else {
            return;
        };
        let project_id = ws.project.id.clone();
        if let ActiveModal::Project(state) = &mut self.modal
            && !state.is_new
        {
            state.protocol.sync_rows(&ws.criteria, window, cx);
            state.flags.sync_rows(&ws.flags, window, cx);
        }
        self.sync_project_config(&project_id);
    }

    pub(super) fn on_project_name_changed(&mut self, cx: &mut Context<Self>) {
        let is_new = matches!(&self.modal, ActiveModal::Project(state) if state.is_new);
        if is_new {
            self.refresh_auto_emoji(cx);
            cx.notify();
        } else {
            self.save_project_fields(cx);
        }
    }

    pub(super) fn on_project_protocol_changed(&mut self, cx: &mut Context<Self>) {
        let is_new = matches!(&self.modal, ActiveModal::Project(state) if state.is_new);
        if is_new {
            self.refresh_auto_emoji(cx);
            cx.notify();
        } else {
            self.save_project_fields(cx);
        }
    }

    fn refresh_auto_emoji(&mut self, cx: &mut Context<Self>) {
        let ActiveModal::Project(state) = &self.modal else {
            return;
        };
        if !state.emoji_auto {
            return;
        }
        let name = state.name.read(cx).value().to_string();
        let protocol = state.protocol.protocol.read(cx).value().to_string();
        let suggested = default_icon_for(&name, &protocol);
        if let ActiveModal::Project(state) = &mut self.modal
            && state.emoji != suggested
        {
            state.emoji = suggested;
        }
    }

    pub(super) fn apply_project_symbol(&mut self, emoji: &str, cx: &mut Context<Self>) {
        let Some(project_id) = self.workspace.as_ref().map(|ws| ws.project.id.clone()) else {
            return;
        };
        let result = self.store.set_project_symbol(&project_id, Some(emoji));
        if self.saved(result, cx).is_none() {
            return;
        }
        let symbol = Some(emoji.to_string());
        if let Some(ws) = &mut self.workspace
            && ws.project.id == project_id
        {
            ws.project.symbol.clone_from(&symbol);
        }
        if let Some(project) = self.projects.iter_mut().find(|p| p.id == project_id) {
            project.symbol = symbol;
        }
        self.sync_project_config(&project_id);
        cx.notify();
    }

    fn select_project_emoji(&mut self, emoji: &str, close_picker: bool, cx: &mut Context<Self>) {
        let is_new = match &mut self.modal {
            ActiveModal::Project(state) => {
                state.emoji = emoji.to_string();
                state.emoji_auto = false;
                if close_picker {
                    state.emoji_picker_open = false;
                }
                state.is_new
            }
            _ => return,
        };
        if !is_new {
            self.apply_project_symbol(emoji, cx);
        } else {
            cx.notify();
        }
    }

    fn auto_pick_project_emoji(&mut self, cx: &mut Context<Self>) {
        let ActiveModal::Project(state) = &self.modal else {
            return;
        };
        let current = state.emoji.clone();
        let name = state.name.read(cx).value().to_string();
        let protocol = state.protocol.protocol.read(cx).value().to_string();
        let next = next_auto_pick_icon(&current, &name, &protocol);
        self.select_project_emoji(&next, false, cx);
    }

    fn switch_project_tab(&mut self, tab: ProjectTab, window: &mut Window, cx: &mut Context<Self>) {
        let report = (tab == ProjectTab::Calibration)
            .then(|| self.workspace.as_ref().map(calibration::compare))
            .flatten();
        let ActiveModal::Project(state) = &mut self.modal else {
            return;
        };
        if state.is_new || state.tab == tab {
            return;
        }
        state.tab = tab;
        state.transfer = Default::default();
        state.flags.clearing = None;
        state.protocol.model_menu_open = false;
        state.emoji_picker_open = false;
        state.flags.cancel_drag();
        if let Some(report) = report {
            state.calibration = Some(report);
        }
        if tab == ProjectTab::Flags {
            state.flags.focus_input(window, cx);
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub fn render_active_modal(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let ActiveModal::Project(state) = &self.modal {
            return Some(self.render_project_modal(state, t, window, cx));
        }
        if let ActiveModal::Settings(form) = &self.modal {
            return Some(self.render_settings_modal(form, t, window, cx));
        }
        let (title, width, body) = match &self.modal {
            ActiveModal::None | ActiveModal::Project(_) | ActiveModal::Settings(_) => return None,
            ActiveModal::Details(form) => ("Paper details", 480.,self.render_details(form,t,cx)),
            ActiveModal::FormatNames {online} => ("Format PDF names", 430.,self.render_format_names(*online,t,cx)),
            ActiveModal::Share(state) => ("Export", 460., self.render_share_modal(state, t, cx)),
            ActiveModal::CovidenceImport(state) => (
                "Import from Covidence",
                420.,
                self.render_covidence_modal(state, t, cx),
            ),
            ActiveModal::ConfirmRemove { paper_id, title } => {
                let file_note = if self.paper_pdf_moves_to_trash(paper_id) {
                    "Moves the PDF in this project folder to Trash (Undo restores it)."
                } else {
                    "Your PDF file outside this project folder stays on disk."
                };
                (
                    "Remove paper",
                    420.,
                    self.render_confirm(
                        format!(
                            "Remove \"{title}\" from this project? Decisions, notes, and AI results \
                             will be cleared. {file_note}"
                        ),
                        "Remove paper",
                        paper_id,
                        None,
                        t,
                        cx,
                    ),
                )
            }
            ActiveModal::ConfirmReset {
                paper_id,
                title,
                scope,
            } => {
                let (heading, detail, action) = match scope {
                    ResetScope::Analysis => (
                        "Reset analysis",
                        "The AI's suggestion and evidence will be cleared. Your decision, note, \
                         and chat stay.",
                        "Reset analysis",
                    ),
                    ResetScope::Screening => (
                        "Reset screening",
                        "Your decision, note, chat, and the AI's results will be cleared. This \
                         can't be undone.",
                        "Reset screening",
                    ),
                };
                (
                    heading,
                    420.,
                    self.render_confirm(
                        format!("\"{title}\". {detail}"),
                        action,
                        paper_id,
                        Some(*scope),
                        t,
                        cx,
                    ),
                )
            }
        };
        let content = div()
            .id("dialog-body")
            .flex_1()
            .min_h_0()
            .px(px(20.))
            .pb(px(20.))
            .overflow_y_scroll()
            .child(body);
        let dialog = self
            .dialog_shell(t)
            .w(px(width))
            .max_w(relative(0.92))
            .max_h(relative(0.84))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(50.))
                    .pl(px(20.))
                    .pr(px(12.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        icon_button("dialog-close", IconName::Close, "Close (Esc)", t).on_click(
                            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                        ),
                    ),
            )
            .child(content);
        Some(
            div()
                .id("scrim")
                .absolute()
                .inset_0()
                .occlude()
                .bg(t.scrim)
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                )
                .child(dialog)
                .into_any_element(),
        )
    }

    /// The surface under a dialog's content: the pane's glass, with grain behind what it holds.
    fn dialog_shell(&self, t: Palette) -> Stateful<Div> {
        popover(t)
            .id("dialog")
            .relative()
            .rounded(px(16.))
            .bg(gpui::transparent_black())
            .child(self.backdrop.layer(t, false))
            .children((t.grain_opacity > 0.001).then(|| {
                crate::theme::grain_layer_rounded(
                    self.grain_image.clone(),
                    t.grain_opacity,
                    Corners::all(px(16.)),
                )
            }))
    }

    fn render_project_modal(
        &self,
        state: &ProjectModalState,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dragging_flags =
            !state.is_new && state.tab == ProjectTab::Flags && state.flags.is_dragging();
        let body = if state.is_new {
            div()
                .flex_1()
                .min_h_0()
                .px(px(20.))
                .pb(px(20.))
                .flex()
                .flex_col()
                .child(self.render_new_project_body(state, t, cx))
                .into_any_element()
        } else {
            match state.tab {
                ProjectTab::Protocol => div()
                    .flex_1()
                    .min_h_0()
                    .px(px(20.))
                    .pb(px(20.))
                    .flex()
                    .flex_col()
                    .child(self.render_protocol_editor(&state.protocol, t, cx))
                    .into_any_element(),
                ProjectTab::Flags => div()
                    .id("dialog-body")
                    .flex_1()
                    .min_h_0()
                    .px(px(20.))
                    .pb(px(20.))
                    .overflow_y_scroll()
                    .track_scroll(&state.flags.scroll)
                    .child(self.render_flags_manager(&state.flags, t, cx))
                    .into_any_element(),
                ProjectTab::Calibration => {
                    let cal_body = match &state.calibration {
                        Some(report) => self.render_calibration(report, t, cx),
                        None => div().into_any_element(),
                    };
                    div()
                        .id("dialog-body")
                        .flex_1()
                        .min_h_0()
                        .px(px(20.))
                        .pb(px(20.))
                        .overflow_y_scroll()
                        .children(
                            state
                                .shared_report
                                .as_ref()
                                .map(|report| self.render_shared_report(report, t, cx)),
                        )
                        .child(cal_body)
                        .into_any_element()
                }
            }
        };

        let dialog = self
            .dialog_shell(t)
            .w(px(660.))
            .h(px(560.))
            .max_w(relative(0.92))
            .max_h(relative(0.84))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(dragging_flags, |el| {
                el.on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    cx.stop_propagation();
                    this.update_flag_drag(ev.position, ev.pressed_button, None, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                        cx.stop_propagation();
                        this.finish_flag_drag(ev.position, None, ev.modifiers.shift, cx);
                    }),
                )
            })
            .child(self.render_project_header(state, t, window, cx))
            .child(body);

        div()
            .id("scrim")
            .absolute()
            .inset_0()
            .occlude()
            .bg(t.scrim)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
            )
            .when(dragging_flags, |el| {
                el.on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    cx.stop_propagation();
                    this.update_flag_drag(ev.position, ev.pressed_button, None, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                        cx.stop_propagation();
                        this.finish_flag_drag(ev.position, None, ev.modifiers.shift, cx);
                    }),
                )
            })
            .child(dialog)
            .into_any_element()
    }

    fn render_project_header(
        &self,
        state: &ProjectModalState,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if state.transfer.confirming() {
            return self.render_project_confirmation(state, t, cx);
        }
        let emoji_btn = div()
            .id("project-emoji-button")
            .size(px(30.))
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(if state.emoji_picker_open {
                t.selected_fill
            } else {
                t.hover_fill
            })
            .flex()
            .items_center()
            .justify_center()
            .text_size(crate::ui::ui_px(16.))
            .cursor_pointer()
            .hover(move |s| s.bg(t.selected_fill))
            // The open popover sits where the tooltip would.
            .when(!state.emoji_picker_open, |el| {
                el.tooltip(tooltip("Choose project icon"))
            })
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                if let ActiveModal::Project(state) = &mut this.modal {
                    state.emoji_picker_was_open = state.emoji_picker_open;
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| {
                let search = if let ActiveModal::Project(state) = &mut this.modal {
                    let open = !state.emoji_picker_was_open;
                    state.emoji_picker_open = open;
                    open.then(|| state.emoji_search.clone())
                } else {
                    None
                };
                if let Some(search) = search {
                    search.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.focus(window, cx);
                    });
                }
                cx.notify();
            }))
            .children(render_project_symbol(Some(&state.emoji), 16., t.text));

        let emoji_popover = presence(
            "project-emoji",
            state.emoji_picker_open.then_some(()),
            window,
            cx,
        )
        .map(|p| {
            let menu = self.render_emoji_popover(state, t, cx);
            deferred(p.apply(menu)).with_priority(2)
        });

        let emoji_anchor = div()
            .relative()
            .flex_shrink_0()
            .child(emoji_btn)
            .children(emoji_popover);

        let name_field = div()
            .flex_1()
            .min_w(px(100.))
            .h(px(30.))
            .px(px(6.))
            .rounded(px(7.))
            .bg(if state.is_new {
                t.hover_fill
            } else {
                gpui::transparent_black()
            })
            .hover(move |s| s.bg(t.hover_fill))
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Input::new(&state.name)
                    .appearance(false)
                    .w_full()
                    .text_size(crate::ui::ui_px(15.))
                    .font_weight(FontWeight::SEMIBOLD),
            );

        div()
            .h(px(54.))
            .pl(px(16.))
            .pr(px(12.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(emoji_anchor)
                    .child(name_field),
            )
            .when(!state.is_new, |el| {
                el.child(self.render_transfer_menu(state, t, window, cx))
                    .child(self.render_project_tabs(state.tab, t, cx))
            })
            .child(
                icon_button("dialog-close", IconName::Close, "Close (Esc)", t)
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .into_any_element()
    }

    fn render_project_tabs(
        &self,
        active: ProjectTab,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let spring = SpringConfig::new(500.0, 36.0, 1.0);
        let pill = div()
            .absolute()
            .top(px(2.))
            .h(px(26.))
            .child(
                div()
                    .h_full()
                    .rounded(px(7.))
                    .bg(if t.is_dark {
                        t.island_btn_hover
                    } else {
                        t.card_bg
                    })
                    .shadow(vec![t.card_shadow()])
                    .with_spring(
                        "project-tab-pill-w",
                        SpringAnimation::new(spring).to(active.width()),
                        |el, w| el.w(px(w.max(0.0))),
                    ),
            )
            .with_spring(
                "project-tab-pill-x",
                SpringAnimation::new(spring).to(active.offset_x()),
                |el, x| el.left(px(x)),
            );

        let tabs = ProjectTab::ALL.map(|tab| {
            let selected = active == tab;
            let id = SharedString::from(format!("project-tab-{}", tab.label()));
            div()
                .id(id)
                .w(px(tab.width()))
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(crate::ui::ui_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if selected { t.text } else { t.text_secondary })
                .when(!selected, |el| el.hover(move |s| s.text_color(t.text)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.switch_project_tab(tab, window, cx);
                }))
                .child(tab.label())
        });

        div()
            .relative()
            .p(px(2.))
            .rounded(px(9.))
            .bg(t.hover_fill)
            .flex()
            .flex_shrink_0()
            .child(pill)
            .children(tabs)
    }

    fn render_emoji_popover(
        &self,
        state: &ProjectModalState,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let query = state.emoji_search.read(cx).value().to_string();
        let current = state.emoji.clone();

        let cells: Vec<AnyElement> = filter_icons(&query)
            .into_iter()
            .enumerate()
            .map(|(i, entry)| {
                let symbol = format!("{PROJECT_ICON_PREFIX}{}", entry.slug);
                let selected = current == symbol;
                let mut name = entry.slug.replace('-', " ");
                name[..1].make_ascii_uppercase();
                let color = if selected { t.text } else { t.text_secondary };
                div()
                    .id(("icon-cell", i))
                    .size(px(30.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(t.selected_fill))
                    .when(!selected, |el| el.hover(move |s| s.bg(t.hover_fill)))
                    .tooltip(tooltip(name))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_project_emoji(&symbol, true, cx);
                    }))
                    .child(icon(entry.icon, 16., color))
                    .into_any_element()
            })
            .collect();

        let grid: AnyElement = if cells.is_empty() {
            div()
                .py(px(16.))
                .text_center()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.text_secondary)
                .child("No matching icons")
                .into_any_element()
        } else {
            div()
                .id("symbol-grid-icons")
                .max_h(px(204.))
                .overflow_y_scroll()
                .child(div().flex().flex_wrap().gap(px(2.)).children(cells))
                .into_any_element()
        };

        popover(t)
            .id("project-emoji-popover")
            .absolute()
            .top(px(36.))
            .left_0()
            .w(px(272.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if let ActiveModal::Project(state) = &mut this.modal
                    && state.emoji_picker_open
                {
                    state.emoji_picker_open = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(text_field(&state.emoji_search, t).flex_1().min_w_0().h(px(28.)))
                    .child(
                        button("emoji-auto-pick", "Auto-pick", ButtonKind::Secondary, t)
                            .h(px(28.))
                            .px(px(9.))
                            .flex_shrink_0()
                            .text_size(crate::ui::ui_px(12.))
                            .tooltip(tooltip("Pick from the project name and protocol"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_pick_project_emoji(cx);
                            })),
                    ),
            )
            .child(grid)
    }
}

impl LocusApp {
    /// The question before something is taken away. `reset` is `None` for a removal.
    fn render_confirm(
        &self,
        question: String,
        action: &'static str,
        paper_id: &str,
        reset: Option<ResetScope>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = paper_id.to_string();
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .text_size(crate::ui::ui_px(13.))
                    .line_height(crate::ui::ui_px(19.))
                    .child(question),
            )
            .child(confirm_in(
                "confirm-actions",
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("confirm-cancel", "Cancel", ButtonKind::Quiet, t).on_click(
                            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                        ),
                    )
                    .child(
                        button("confirm-action", action, ButtonKind::Destructive, t).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.confirm(&id, reset, window, cx);
                            }),
                        ),
                    ),
            ))
            .into_any_element()
    }

    /// Do what the open confirmation asked about.
    pub fn confirm(
        &mut self,
        paper_id: &str,
        reset: Option<ResetScope>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_modal(window, cx);
        match reset {
            None => self.confirm_remove_paper(paper_id, cx),
            Some(ResetScope::Analysis) => self.reset_paper_analysis(paper_id, cx),
            Some(ResetScope::Screening) => self.reset_paper_screening(paper_id, cx),
        }
    }
}

/// A heading inside a dialog, with whatever acts on the section at its right.
fn section(title: &'static str) -> gpui::Div {
    div()
        .h(px(28.))
        .flex()
        .items_center()
        .justify_between()
        .text_size(crate::ui::ui_px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

#[cfg(test)]
mod symbol_tests {
    use super::*;

    #[test]
    fn filter_icons_matches_slugs_and_keywords() {
        assert_eq!(filter_icons("").len(), PROJECT_ICONS.len());
        assert_eq!(filter_icons("Heart pulse")[0].slug, "heart-pulse");
        assert!(filter_icons("genomic").iter().any(|i| i.slug == "dna"));
        assert!(filter_icons("zzznomatch").is_empty());
    }

    #[test]
    fn auto_pick_icon_cycles_matches_and_falls_back_to_a_book() {
        let first = next_auto_pick_icon("🔬", "Pediatric Sleep CBT", "insomnia therapy");
        assert_eq!(first, "icon:bed");
        let second = next_auto_pick_icon(&first, "Pediatric Sleep CBT", "insomnia therapy");
        assert_ne!(first, second);
        assert_eq!(next_auto_pick_icon("🔬", "Zzz", ""), "icon:book-open");
    }
}
