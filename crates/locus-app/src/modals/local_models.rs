//! Settings -> Providers -> "Models on this Mac" subpage.

use std::collections::BTreeMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, px,
    relative,
};
use gpui_kit_assets::IconName;
use locus_ai::builtin::{
    BuiltInCardView, CatalogModel, ChoiceReason, DownloadError, EngineFailure, EngineState,
    HardwareProfile, InstallState, ModelId, ModelRole, catalog, chooser, fits, models_dir,
    recommended, total_storage_bytes,
};
use locus_core::AppSettings;

use super::ActiveModal;
use super::settings::{dropdown_trigger, group_tray, setting_row};
use crate::app::LocusApp;
use crate::builtin_card::MEDGEMMA_TERMS_COPY;
use crate::provider_card::ProviderCardHost;
use crate::theme::Palette;
use crate::ui::{ButtonKind, button, icon, menu_choice, popover, presence, tooltip_always};

pub(super) const IDLE_OPTIONS: [u16; 3] = [5, 15, 60];
const RUNNING_TOOLTIP: &str = "Finishes the current paper first";
const OTHER_DOWNLOAD_TOOLTIP: &str = "Finishes the current download first";
const ENGINE_MISSING_TOOLTIP: &str = "The built-in engine is missing. Reinstall Locus.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProvidersSubpage {
    #[default]
    Main,
    Models,
}

/// Transient inline UI state scoped to the "Models on this Mac" subpage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalModelsSubpageState {
    pub confirm_delete: Option<ModelId>,
    pub confirm_delete_all: bool,
    pub confirm_discard: Option<ModelId>,
    pub idle_menu_open: bool,
    pub terms_row: Option<ModelId>,
}

impl LocalModelsSubpageState {
    pub fn reset(&mut self) {
        self.confirm_delete = None;
        self.confirm_delete_all = false;
        self.confirm_discard = None;
        self.idle_menu_open = false;
        self.terms_row = None;
    }

    /// Dismisses the topmost inline control or confirmation. Returns `true` if handled.
    pub fn handle_escape(&mut self) -> bool {
        if self.idle_menu_open {
            self.idle_menu_open = false;
            return true;
        }
        if self.confirm_delete.take().is_some() {
            return true;
        }
        if self.confirm_delete_all {
            self.confirm_delete_all = false;
            return true;
        }
        if self.confirm_discard.take().is_some() {
            return true;
        }
        if self.terms_row.take().is_some() {
            return true;
        }
        false
    }
}

fn format_gb_value(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000_000.0)
}

fn format_gb(bytes: u64) -> String {
    format!("{} GB", format_gb_value(bytes))
}

fn format_transfer_status(done: u64, total: u64, bytes_per_sec: u64) -> String {
    let progress = format!("{} of {}", format_gb_value(done), format_gb(total));
    if bytes_per_sec == 0 {
        return progress;
    }
    let mb_per_sec = bytes_per_sec as f64 / 1_000_000.0;
    let speed = if mb_per_sec >= 1.0 {
        format!("{mb_per_sec:.0} MB/s")
    } else {
        format!("{mb_per_sec:.1} MB/s")
    };
    let remaining = total.saturating_sub(done);
    let secs = remaining / bytes_per_sec;
    let eta = if secs < 60 {
        "less than a minute left".to_string()
    } else {
        let mins = ((secs + 30) / 60).max(1);
        format!("about {mins} min left")
    };
    format!("{progress}, {speed}, {eta}")
}

pub(super) fn idle_option_label(minutes: u16) -> &'static str {
    match minutes {
        15 => "15 min",
        60 => "1 hour",
        _ => "5 min",
    }
}

fn download_error_copy(err: DownloadError) -> &'static str {
    match err {
        DownloadError::Damaged => "The download was damaged. Download it again.",
        DownloadError::Offline => "No connection. It resumes where it left off.",
        DownloadError::Blocked(_) => "This network blocks the download. Try another network.",
        DownloadError::DiskFull => "Not enough free space on this Mac.",
        DownloadError::Io => "Couldn't save the download. Try again.",
    }
}

fn model_reason_label(model: &CatalogModel, hw: Option<&HardwareProfile>) -> &'static str {
    if let Some(hw) = hw {
        if model.id == recommended(hw).id {
            return ChoiceReason::Recommended.label();
        }
        if let Some((_, reason)) = chooser(hw).into_iter().find(|(m, _)| m.id == model.id) {
            return reason.label();
        }
        if model.role == ModelRole::Medical {
            return ChoiceReason::Medical.label();
        }
        if model.role == ModelRole::Light {
            return ChoiceReason::Lightest.label();
        }
        if model.fit_bytes > recommended(hw).fit_bytes {
            return ChoiceReason::LargerAndSlower.label();
        }
        return "Uses less memory";
    }
    match model.role {
        ModelRole::Medical => ChoiceReason::Medical.label(),
        ModelRole::Light => ChoiceReason::Recommended.label(),
        ModelRole::General => ChoiceReason::LargerAndSlower.label(),
    }
}

fn terms_accepted(settings: &AppSettings, model: &CatalogModel) -> bool {
    let Some(terms) = model.terms else {
        return true;
    };
    settings
        .accepted_model_terms
        .get(terms.id)
        .map(String::as_str)
        == Some(terms.version)
}

fn active_download_id(install_states: &BTreeMap<ModelId, InstallState>) -> Option<ModelId> {
    install_states.iter().find_map(|(&id, state)| {
        matches!(
            state,
            InstallState::Downloading { .. } | InstallState::Verifying
        )
        .then_some(id)
    })
}

/// Orders fitting models as: selected installed, other installed, recommended, then the rest.
fn ordered_fitting_models(
    hw: Option<&HardwareProfile>,
    selected: Option<ModelId>,
    install_states: &BTreeMap<ModelId, InstallState>,
) -> Vec<&'static CatalogModel> {
    let fitting: Vec<&'static CatalogModel> = catalog()
        .iter()
        .filter(|m| hw.is_none_or(|h| fits(m, h)))
        .collect();

    let is_installed = |id: ModelId| matches!(install_states.get(id), Some(InstallState::Installed));
    let mut ordered: Vec<&'static CatalogModel> = Vec::with_capacity(fitting.len());
    let mut push_unique = |model: &'static CatalogModel| {
        if !ordered.iter().any(|existing| existing.id == model.id) {
            ordered.push(model);
        }
    };

    if let Some(sel_id) = selected
        && is_installed(sel_id)
        && let Some(&model) = fitting.iter().find(|m| m.id == sel_id)
    {
        push_unique(model);
    }

    for &model in &fitting {
        if is_installed(model.id) {
            push_unique(model);
        }
    }

    let rec_id = hw.map(|h| recommended(h).id).or_else(|| catalog().first().map(|m| m.id));
    if let Some(rec_id) = rec_id
        && let Some(&model) = fitting.iter().find(|m| m.id == rec_id)
    {
        push_unique(model);
    }

    for &model in &fitting {
        push_unique(model);
    }

    ordered
}

fn progress_bar(done: u64, total: u64, paused: bool, t: Palette) -> gpui::Div {
    let frac = if total == 0 {
        0.0
    } else {
        (done.min(total) as f64 / total as f64).clamp(0.0, 1.0) as f32
    };
    div()
        .w_full()
        .h(px(4.))
        .mt(px(6.))
        .rounded_full()
        .bg(t.selected_fill)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .rounded_full()
                .bg(if paused { t.text_muted } else { t.accent })
                .w(relative(frac)),
        )
}

fn row_icon_button(
    id: (&'static str, usize),
    icon_name: IconName,
    tip: &'static str,
    disabled: bool,
    t: Palette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex_shrink_0()
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(tooltip_always(tip))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .map(|el| {
            if disabled {
                el.opacity(0.42).cursor_default()
            } else {
                el.cursor_pointer().hover(move |s| s.bg(t.hover_fill))
            }
        })
        .child(icon(icon_name, 14., t.text_secondary))
}

#[allow(clippy::too_many_arguments)]
fn render_model_row(
    app: &LocusApp,
    ui: &LocalModelsSubpageState,
    idx: usize,
    model: &'static CatalogModel,
    install_state: Option<InstallState>,
    engine_state: &EngineState,
    other_dl_active: bool,
    engine_missing: bool,
    t: Palette,
    cx: &mut Context<LocusApp>,
) -> AnyElement {
    let hw = app.builtin.hardware.as_ref();
    let total_bytes = model.total_bytes();
    let size_text = format_gb(total_bytes);
    let is_selected = app.builtin.selected_model == Some(model.id);
    let is_loaded = matches!(engine_state, EngineState::Ready { model: m, .. } if *m == model.id);
    let is_loading = matches!(engine_state, EngineState::Starting { model: m } if *m == model.id);
    let is_busy = matches!(
        engine_state,
        EngineState::Ready { model: m, leases, .. } if *m == model.id && *leases > 0
    );
    let is_oom = matches!(
        engine_state,
        EngineState::Failed {
            model: m,
            why: EngineFailure::OutOfMemory,
        } if *m == model.id
    );

    if ui.confirm_delete == Some(model.id) {
        let model_id = model.id;
        return div()
            .id(("local-model-del-confirm", idx))
            .min_h(px(52.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().w(px(14.)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(8.))
                    .text_size(crate::ui::ui_px(13.))
                    .text_color(t.text)
                    .child(format!("Delete {}? Frees {size_text}.", model.name)),
            )
            .child(
                button(("local-del-cancel", idx), "Cancel", ButtonKind::Quiet, t)
                    .h(px(24.))
                    .px(px(8.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let ActiveModal::Settings(form) = &mut this.modal {
                            form.local_models_ui.confirm_delete = None;
                        }
                        cx.notify();
                    })),
            )
            .child(
                button(
                    ("local-del-confirm", idx),
                    "Delete",
                    ButtonKind::Destructive,
                    t,
                )
                .h(px(24.))
                .px(px(8.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let ActiveModal::Settings(form) = &mut this.modal {
                        form.local_models_ui.confirm_delete = None;
                    }
                    this.delete_model(model_id, cx);
                })),
            )
            .into_any_element();
    }

    if ui.terms_row == Some(model.id)
        && let Some(terms) = model.terms
    {
        let model_id = model.id;
        let terms_url = terms.url;
        return div()
            .flex()
            .flex_col()
            .child(
                div()
                    .min_h(px(52.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(14.)).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(13.))
                                    .text_color(t.text)
                                    .truncate()
                                    .child(model.name),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_muted)
                                    .child(model_reason_label(model, hw)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_right()
                            .text_size(crate::ui::ui_px(12.))
                            .text_color(t.text_muted)
                            .child(size_text),
                    ),
            )
            .child(
                div()
                    .pl(px(24.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.5))
                            .line_height(crate::ui::ui_px(18.))
                            .text_color(t.text_secondary)
                            .child(MEDGEMMA_TERMS_COPY),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                button(
                                    ("local-terms-agree", idx),
                                    "Agree and download",
                                    ButtonKind::Secondary,
                                    t,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let ActiveModal::Settings(form) = &mut this.modal {
                                        form.local_models_ui.terms_row = None;
                                    }
                                    this.accept_terms(model_id, cx);
                                    this.download_model(model_id, cx);
                                })),
                            )
                            .child(
                                button(
                                    ("local-terms-read", idx),
                                    "Read the terms",
                                    ButtonKind::Quiet,
                                    t,
                                )
                                .on_click(move |_, _, cx| {
                                    cx.open_url(terms_url);
                                }),
                            )
                            .child(
                                button(
                                    ("local-terms-cancel", idx),
                                    "Cancel",
                                    ButtonKind::Quiet,
                                    t,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let ActiveModal::Settings(form) = &mut this.modal {
                                        form.local_models_ui.terms_row = None;
                                    }
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .into_any_element();
    }

    if let Some(InstallState::Downloading { done, .. } | InstallState::Paused { done, .. }) =
        install_state
        && ui.confirm_discard == Some(model.id)
    {
        let model_id = model.id;
        return div()
            .id(("local-model-discard-confirm", idx))
            .min_h(px(52.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().w(px(14.)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(8.))
                    .text_size(crate::ui::ui_px(13.))
                    .text_color(t.text)
                    .child(format!(
                        "Discard the {} already downloaded?",
                        format_gb(done)
                    )),
            )
            .child(
                button(("local-discard-keep", idx), "Keep", ButtonKind::Quiet, t)
                    .h(px(24.))
                    .px(px(8.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let ActiveModal::Settings(form) = &mut this.modal {
                            form.local_models_ui.confirm_discard = None;
                        }
                        cx.notify();
                    })),
            )
            .child(
                button(
                    ("local-discard-confirm", idx),
                    "Discard",
                    ButtonKind::Destructive,
                    t,
                )
                .h(px(24.))
                .px(px(8.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let ActiveModal::Settings(form) = &mut this.modal {
                        form.local_models_ui.confirm_discard = None;
                    }
                    this.discard_download(model_id, cx);
                })),
            )
            .into_any_element();
    }

    let model_id = model.id;
    let mut sub_color = t.text_muted;
    let mut progress: Option<gpui::Div> = None;
    let mut clickable_select = false;
    let sub_text: String;
    let controls: AnyElement;

    match install_state {
        Some(InstallState::Installed) => {
            clickable_select = true;
            if is_loaded {
                sub_text = "In memory".to_string();
            } else if is_loading {
                sub_text = "Loading into memory\u{2026}".to_string();
            } else if is_oom {
                sub_text = "Ran out of memory last time".to_string();
                sub_color = t.amber;
            } else {
                sub_text = model_reason_label(model, hw).to_string();
            }
            let trash_tip = if is_busy { RUNNING_TOOLTIP } else { "Delete" };
            controls = row_icon_button(
                ("local-model-trash", idx),
                IconName::Trash,
                trash_tip,
                is_busy,
                t,
            )
            .when(!is_busy, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let ActiveModal::Settings(form) = &mut this.modal {
                        form.local_models_ui.confirm_delete = Some(model_id);
                        form.local_models_ui.confirm_discard = None;
                        form.local_models_ui.terms_row = None;
                        form.local_models_ui.idle_menu_open = false;
                    }
                    cx.notify();
                }))
            })
            .into_any_element();
        }
        Some(InstallState::Downloading {
            done,
            total,
            bytes_per_sec,
        }) => {
            sub_text = format_transfer_status(done, total, bytes_per_sec);
            progress = Some(progress_bar(done, total, false, t));
            controls = div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    row_icon_button(
                        ("local-model-pause", idx),
                        IconName::Pause,
                        "Pause",
                        false,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pause_download(cx);
                    })),
                )
                .child(
                    row_icon_button(
                        ("local-model-cancel", idx),
                        IconName::Close,
                        "Cancel download",
                        false,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pause_download(cx);
                        if let ActiveModal::Settings(form) = &mut this.modal {
                            form.local_models_ui.confirm_discard = Some(model_id);
                            form.local_models_ui.confirm_delete = None;
                            form.local_models_ui.terms_row = None;
                            form.local_models_ui.idle_menu_open = false;
                        }
                        cx.notify();
                    })),
                )
                .into_any_element();
        }
        Some(InstallState::Paused { done, total }) => {
            sub_text = format!("Paused, {} of {}", format_gb_value(done), format_gb(total));
            progress = Some(progress_bar(done, total, true, t));
            let resume_disabled = engine_missing || other_dl_active;
            let resume_tip = if engine_missing {
                ENGINE_MISSING_TOOLTIP
            } else if other_dl_active {
                OTHER_DOWNLOAD_TOOLTIP
            } else {
                "Resume"
            };
            controls = div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    row_icon_button(
                        ("local-model-resume", idx),
                        IconName::Play,
                        resume_tip,
                        resume_disabled,
                        t,
                    )
                    .when(!resume_disabled, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.resume_download(cx);
                        }))
                    }),
                )
                .child(
                    row_icon_button(
                        ("local-model-cancel-paused", idx),
                        IconName::Close,
                        "Cancel download",
                        false,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let ActiveModal::Settings(form) = &mut this.modal {
                            form.local_models_ui.confirm_discard = Some(model_id);
                            form.local_models_ui.confirm_delete = None;
                            form.local_models_ui.terms_row = None;
                            form.local_models_ui.idle_menu_open = false;
                        }
                        cx.notify();
                    })),
                )
                .into_any_element();
        }
        Some(InstallState::Verifying) => {
            sub_text = "Checking the file\u{2026}".to_string();
            progress = Some(progress_bar(total_bytes, total_bytes.max(1), false, t));
            controls = row_icon_button(
                ("local-model-cancel-verify", idx),
                IconName::Close,
                "Cancel verification",
                false,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.discard_download(model_id, cx);
            }))
            .into_any_element();
        }
        Some(InstallState::Failed(err)) => {
            sub_text = download_error_copy(err).to_string();
            sub_color = t.amber;
            let disabled = engine_missing || other_dl_active;
            let tip = if engine_missing {
                Some(ENGINE_MISSING_TOOLTIP)
            } else if other_dl_active {
                Some(OTHER_DOWNLOAD_TOOLTIP)
            } else {
                None
            };
            controls = button(
                ("local-model-retry", idx),
                "Try again",
                ButtonKind::Secondary,
                t,
            )
            .h(px(24.))
            .px(px(8.))
            .when_some(tip, |el, msg| el.tooltip(tooltip_always(msg)))
            .when(disabled, |el| el.opacity(0.42).cursor_default())
            .when(!disabled, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    if model.terms.is_some() && !terms_accepted(&this.settings, model) {
                        if let ActiveModal::Settings(form) = &mut this.modal {
                            form.local_models_ui.terms_row = Some(model_id);
                            form.local_models_ui.confirm_delete = None;
                            form.local_models_ui.confirm_discard = None;
                            form.local_models_ui.idle_menu_open = false;
                        }
                        cx.notify();
                    } else {
                        this.download_model(model_id, cx);
                    }
                }))
            })
            .into_any_element();
        }
        None => {
            sub_text = model_reason_label(model, hw).to_string();
            let disabled = engine_missing || other_dl_active;
            let tip = if engine_missing {
                Some(ENGINE_MISSING_TOOLTIP)
            } else if other_dl_active {
                Some(OTHER_DOWNLOAD_TOOLTIP)
            } else {
                None
            };
            controls = button(
                ("local-model-download", idx),
                "Download",
                ButtonKind::Secondary,
                t,
            )
            .h(px(24.))
            .px(px(8.))
            .when_some(tip, |el, msg| el.tooltip(tooltip_always(msg)))
            .when(disabled, |el| el.opacity(0.42).cursor_default())
            .when(!disabled, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    if model.terms.is_some() && !terms_accepted(&this.settings, model) {
                        if let ActiveModal::Settings(form) = &mut this.modal {
                            form.local_models_ui.terms_row = Some(model_id);
                            form.local_models_ui.confirm_delete = None;
                            form.local_models_ui.confirm_discard = None;
                            form.local_models_ui.idle_menu_open = false;
                        }
                        cx.notify();
                    } else {
                        this.download_model(model_id, cx);
                    }
                }))
            })
            .into_any_element();
        }
    }

    div()
        .id(("local-model-row", idx))
        .min_h(px(52.))
        .flex()
        .items_center()
        .gap(px(10.))
        .when(clickable_select, |el| {
            el.cursor_pointer()
                .mx(px(-14.))
                .px(px(14.))
                .hover(move |s| s.bg(t.hover_fill))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let ActiveModal::Settings(form) = &mut this.modal {
                        form.local_models_ui.idle_menu_open = false;
                    }
                    this.select_model(model_id, cx);
                }))
        })
        .child(
            div()
                .w(px(14.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(is_selected && clickable_select, |el| {
                    el.child(icon(IconName::Check, 14., t.text))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(13.))
                        .text_color(t.text)
                        .truncate()
                        .child(model.name),
                )
                .child(
                    div()
                        .text_size(crate::ui::ui_px(12.))
                        .text_color(sub_color)
                        .truncate()
                        .child(sub_text),
                )
                .children(progress),
        )
        .child(
            div()
                .w(px(64.))
                .flex_shrink_0()
                .text_right()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.text_muted)
                .child(size_text),
        )
        .child(
            div()
                .w(px(106.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_end()
                .child(controls),
        )
        .into_any_element()
}

pub(super) fn render_local_models_subpage(
    app: &LocusApp,
    t: Palette,
    window: &mut Window,
    cx: &mut Context<LocusApp>,
) -> AnyElement {
    let default_ui = LocalModelsSubpageState::default();
    let ui = match &app.modal {
        ActiveModal::Settings(form) => &form.local_models_ui,
        _ => &default_ui,
    };

    let hw = app.builtin.hardware.as_ref();
    let install_states = &app.builtin.install_states;
    let engine_state = app.builtin.engine.state();
    let engine_missing = matches!(
        app.builtin_view(ProviderCardHost::Settings),
        BuiltInCardView::EngineMissing
    );
    let active_dl = active_download_id(install_states);

    let ordered = ordered_fitting_models(hw, app.builtin.selected_model, install_states);
    let model_rows: Vec<AnyElement> = ordered
        .into_iter()
        .enumerate()
        .map(|(idx, model)| {
            let state = install_states.get(model.id).copied();
            let other_dl_active = active_dl.is_some_and(|id| id != model.id);
            render_model_row(
                app,
                ui,
                idx,
                model,
                state,
                &engine_state,
                other_dl_active,
                engine_missing,
                t,
                cx,
            )
        })
        .collect();

    let (memory_label, can_unload, unload_tip): (String, bool, Option<&'static str>) =
        match &engine_state {
            EngineState::Ready { leases, .. } => {
                let label = app
                    .builtin
                    .engine
                    .resident_bytes()
                    .map(format_gb)
                    .unwrap_or_else(|| "In memory".to_string());
                if *leases > 0 {
                    (label, false, Some(RUNNING_TOOLTIP))
                } else {
                    (label, true, Some("Frees memory now. Loads again when you next screen."))
                }
            }
            EngineState::Starting { .. } => ("Loading\u{2026}".to_string(), false, None),
            EngineState::Unloaded
            | EngineState::Stopping { .. }
            | EngineState::Failed { .. } => ("None".to_string(), false, None),
        };

    let show_unload = matches!(engine_state, EngineState::Ready { .. });
    let unload_btn = show_unload.then(|| {
        button("local-memory-unload", "Unload", ButtonKind::Secondary, t)
            .h(px(24.))
            .px(px(8.))
            .when_some(unload_tip, |el, tip| el.tooltip(tooltip_always(tip)))
            .when(!can_unload, |el| el.opacity(0.42).cursor_default())
            .when(can_unload, |el| {
                el.on_click(cx.listener(|this, _, _, cx| {
                    this.unload_model(cx);
                }))
            })
    });

    let idle_minutes = app.settings.local_idle_minutes;
    let idle_menu = presence("local-idle", ui.idle_menu_open.then_some(()), window, cx).map(|p| {
        let menu = popover(t)
            .w(px(124.))
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(IDLE_OPTIONS.into_iter().enumerate().map(|(idx, minutes)| {
                let selected = idle_minutes == minutes
                    || (minutes == 5 && !IDLE_OPTIONS.contains(&idle_minutes));
                menu_choice(
                    ("local-idle-opt", idx),
                    idle_option_label(minutes),
                    selected,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_settings(|s| s.local_idle_minutes = minutes, cx);
                    this.builtin.engine.set_idle_minutes(minutes);
                    if let ActiveModal::Settings(form) = &mut this.modal {
                        form.local_models_ui.idle_menu_open = false;
                    }
                    cx.notify();
                }))
            }));
        deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .snap_to_window_with_margin(px(8.))
                .child(div().pt(px(34.)).child(p.apply(menu))),
        )
        .with_priority(3)
    });

    let idle_dropdown = div()
        .relative()
        .child(
            dropdown_trigger("local-idle-dd", idle_option_label(idle_minutes), t).on_click(
                cx.listener(|this, _, _, cx| {
                    if let ActiveModal::Settings(form) = &mut this.modal {
                        form.open_menu = None;
                        form.local_models_ui.idle_menu_open =
                            !form.local_models_ui.idle_menu_open;
                    }
                    cx.notify();
                }),
            ),
        )
        .children(idle_menu);

    let models_base = app.models_base_dir();
    let storage_bytes = total_storage_bytes(&models_base);
    let show_label: SharedString = if cfg!(target_os = "macos") {
        "Show in Finder".into()
    } else if cfg!(target_os = "windows") {
        "Show in Explorer".into()
    } else {
        "Show in folder".into()
    };
    let can_remove_all = storage_bytes > 0 && active_dl.is_none() && app.screening.is_idle();
    let storage_footer = if ui.confirm_delete_all && storage_bytes > 0 {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .mt(px(-6.))
            .child(
                div()
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text)
                    .child(format!(
                        "Remove all local models? Frees {}.",
                        format_gb(storage_bytes)
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        button("local-del-all-cancel", "Cancel", ButtonKind::Quiet, t)
                            .h(px(24.))
                            .px(px(8.))
                            .text_size(crate::ui::ui_px(12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let ActiveModal::Settings(form) = &mut this.modal {
                                    form.local_models_ui.confirm_delete_all = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        button(
                            "local-del-all-confirm",
                            "Remove all",
                            ButtonKind::Destructive,
                            t,
                        )
                        .h(px(24.))
                        .px(px(8.))
                        .text_size(crate::ui::ui_px(12.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let ActiveModal::Settings(form) = &mut this.modal {
                                form.local_models_ui.confirm_delete_all = false;
                            }
                            this.delete_all_models(cx);
                        })),
                    ),
            )
    } else {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .mt(px(-6.))
            .child(
                div()
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text_muted)
                    .child(format!("Models use {} of storage.", format_gb(storage_bytes))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(can_remove_all, |el| {
                        el.child(
                            button("local-remove-all", "Remove all", ButtonKind::Quiet, t)
                                .h(px(24.))
                                .px(px(6.))
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_muted)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let ActiveModal::Settings(form) = &mut this.modal {
                                        form.local_models_ui.confirm_delete_all = true;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        button("local-show-in-finder", show_label, ButtonKind::Quiet, t)
                            .h(px(24.))
                            .px(px(6.))
                            .text_size(crate::ui::ui_px(12.))
                            .text_color(t.text_muted)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let target = models_dir(&this.models_base_dir());
                                let _ = std::fs::create_dir_all(&target);
                                this.open_folder_in_file_manager(&target, cx);
                            })),
                    ),
            )
    };

    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .pt(px(4.))
        .pb(px(16.))
        .child(group_tray(t, model_rows))
        .child(group_tray(
            t,
            vec![
                setting_row(
                    "Memory in use",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(12.5))
                                .text_color(t.text_secondary)
                                .child(memory_label),
                        )
                        .children(unload_btn),
                ),
                setting_row("Unload when idle", idle_dropdown),
            ],
        ))
        .child(storage_footer)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn mac(gib: u64, metal_gb: u64) -> HardwareProfile {
        HardwareProfile {
            memory_bytes: gib * GIB,
            metal_working_set_bytes: metal_gb * 1_000_000_000,
        }
    }

    #[test]
    fn ordered_models_puts_selected_then_installed_then_recommended_then_rest() {
        let hw = mac(16, 12);
        let mut states = BTreeMap::new();
        states.insert("qwen3.5-4b", InstallState::Installed);
        states.insert("medgemma-2-e4b", InstallState::Installed);

        let ordered: Vec<&str> = ordered_fitting_models(Some(&hw), Some("medgemma-2-e4b"), &states)
            .into_iter()
            .map(|m| m.id)
            .collect();

        assert_eq!(ordered[0], "medgemma-2-e4b");
        assert_eq!(ordered[1], "qwen3.5-4b");
        assert_eq!(ordered[2], "qwen3.5-9b");
        assert!(ordered.contains(&"gemma-4-12b"));
        assert!(!ordered.contains(&"gemma-4-26b-a4b"));
        assert!(!ordered.contains(&"qwen4-35b-a3b"));
    }

    #[test]
    fn subpage_escape_dismisses_inline_controls_in_order() {
        let mut ui = LocalModelsSubpageState {
            confirm_delete: Some("qwen3.5-4b"),
            confirm_delete_all: false,
            confirm_discard: Some("qwen3.5-9b"),
            idle_menu_open: true,
            terms_row: Some("medgemma-2-e4b"),
        };

        assert!(ui.handle_escape());
        assert!(!ui.idle_menu_open);

        assert!(ui.handle_escape());
        assert_eq!(ui.confirm_delete, None);

        assert!(ui.handle_escape());
        assert_eq!(ui.confirm_discard, None);

        assert!(ui.handle_escape());
        assert_eq!(ui.terms_row, None);

        assert!(!ui.handle_escape());
    }

    #[test]
    fn idle_options_exclude_never_and_format_labels() {
        assert_eq!(IDLE_OPTIONS, [5, 15, 60]);
        assert_eq!(idle_option_label(5), "5 min");
        assert_eq!(idle_option_label(15), "15 min");
        assert_eq!(idle_option_label(60), "1 hour");
        assert_eq!(idle_option_label(0), "5 min");
    }

    #[test]
    fn transfer_status_and_error_copy_are_plain_and_jargon_free() {
        assert_eq!(
            format_transfer_status(2_400_000_000, 5_680_522_464, 0),
            "2.4 of 5.7 GB"
        );
        assert_eq!(
            format_transfer_status(2_400_000_000, 5_680_522_464, 38_000_000),
            "2.4 of 5.7 GB, 38 MB/s, about 1 min left"
        );
        assert_eq!(
            format_transfer_status(5_400_000_000, 5_680_522_464, 38_000_000),
            "5.4 of 5.7 GB, 38 MB/s, less than a minute left"
        );

        let all_copy = [
            MEDGEMMA_TERMS_COPY,
            RUNNING_TOOLTIP,
            OTHER_DOWNLOAD_TOOLTIP,
            ENGINE_MISSING_TOOLTIP,
            download_error_copy(DownloadError::Damaged),
            download_error_copy(DownloadError::Offline),
            download_error_copy(DownloadError::Blocked(403)),
            download_error_copy(DownloadError::DiskFull),
            download_error_copy(DownloadError::Io),
        ];
        for text in all_copy {
            assert!(!text.contains('·'), "unexpected middot in {text:?}");
            assert!(!text.contains('|'), "unexpected pipe in {text:?}");
            let lower = text.to_ascii_lowercase();
            assert!(!lower.contains("gguf"), "unexpected jargon in {text:?}");
            assert!(!lower.contains("quantization"), "unexpected jargon in {text:?}");
            assert!(!lower.contains("metal"), "unexpected jargon in {text:?}");
            assert!(!lower.contains("llama-server"), "unexpected jargon in {text:?}");
        }
    }

    #[test]
    fn terms_acceptance_checks_both_id_and_version() {
        let model = locus_ai::builtin::find_model("medgemma-2-e4b").unwrap();
        let mut settings = AppSettings::default();
        assert!(!terms_accepted(&settings, model));

        settings
            .accepted_model_terms
            .insert("hai-def".into(), "old".into());
        assert!(!terms_accepted(&settings, model));

        settings
            .accepted_model_terms
            .insert("hai-def".into(), model.terms.unwrap().version.into());
        assert!(terms_accepted(&settings, model));
    }
}
