//! Shared slot geometry constants and GPUI body renderer for the built-in local model card.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, div, px,
};
use gpui_kit_assets::IconName;
use locus_ai::builtin::{catalog, chooser, find_model, privacy_line, recommended};
use locus_ai::{
    BuiltInCardView, CatalogModel, ChoiceReason, DownloadError, InstallState, MemoryUse, ModelId,
    PowerNote, ProviderKind,
};
use locus_core::AppSettings;

use crate::ai_bridge::{Accounts, parse_provider, provider_name};
use crate::app::LocusApp;
use crate::builtin_local::BuiltInLocal;
use crate::provider_card::ProviderCardHost;
use crate::theme::Palette;
use crate::ui::{ButtonKind, button, icon, tooltip, tooltip_always};

pub const BODY_PAD_TOP: f32 = 16.0;
pub const SLOT_TITLE_H: f32 = 20.0;
pub const SLOT_LINES_GAP: f32 = 4.0;
pub const SLOT_LINES_H: f32 = 50.0;
pub const SLOT_ACTIONS_GAP: f32 = 12.0;
pub const SLOT_ACTIONS_H: f32 = 30.0;
pub const SLOT_FOOTER_H: f32 = 24.0;
pub const OPTION_ROW_H: f32 = 36.0;
#[allow(dead_code)]
pub const POWER_NOTE_H: f32 = 18.0;

pub const MEDGEMMA_TERMS_COPY: &str = "MedGemma is provided under and subject to the Health AI Developer Foundations Terms of Use. The Prohibited Use Policy applies. MedGemma is for research use only and is not intended for clinical diagnosis, treatment, or medical advice.";
pub const RUNNING_UNLOAD_TOOLTIP: &str = "Finishes the current paper first";
pub const IDLE_UNLOAD_TOOLTIP: &str = "Frees memory now. Loads again when you next screen.";

/// Formats bytes as decimal GB (for example, `"5.7 GB"`).
pub fn format_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_000_000_000.0)
}

/// Formats bytes as a decimal GB number without the unit suffix (for example, `"2.4"`).
pub fn format_gb_num(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000_000.0)
}

/// Formats download progress as `"2.4 of 5.7 GB"`.
pub fn format_download_progress(done: u64, total: u64) -> String {
    format!("{} of {}", format_gb_num(done), format_gb(total))
}

/// Computes `(meta_left, percent_right)` for an active download.
pub fn format_download_meta(done: u64, total: u64, bytes_per_sec: u64) -> (String, String) {
    let pct = if total == 0 {
        0
    } else {
        ((u128::from(done.min(total)) * 100) / u128::from(total)) as u8
    };
    let left = if bytes_per_sec == 0 {
        "Starting download…".to_string()
    } else {
        let remaining = total.saturating_sub(done);
        let secs = remaining as f64 / bytes_per_sec as f64;
        let eta = if secs < 60.0 {
            "less than a minute left".to_string()
        } else {
            format!("about {} min left", (secs / 60.0).round().max(1.0) as u64)
        };
        if bytes_per_sec >= 1_000_000 {
            format!("{:.0} MB/s, {eta}", bytes_per_sec as f64 / 1_000_000.0)
        } else {
            format!(
                "{:.0} KB/s, {eta}",
                (bytes_per_sec as f64 / 1_000.0).max(1.0)
            )
        }
    };
    (left, format!("{pct}%"))
}

pub fn format_idle_minutes(minutes: u16) -> String {
    if minutes == 60 {
        "1 hour".to_string()
    } else {
        format!("{minutes} min")
    }
}

pub fn download_failed_copy(why: DownloadError) -> &'static str {
    match why {
        DownloadError::Damaged => "The download was damaged. Download it again.",
        DownloadError::Offline => "No connection. It resumes where it left off.",
        DownloadError::Blocked(_) => "This network blocks the download. Try another network.",
        DownloadError::DiskFull => "Not enough space on this Mac. Free up space, then try again.",
        DownloadError::Io => "Could not save the download. Try again.",
    }
}

/// Returns the name of a configured and connected cloud screener, checking BOTH
/// Local-first + cloud-second AND cloud-first + Local-second configurations.
pub fn cloud_screener_name(settings: &AppSettings, accounts: &Accounts) -> Option<&'static str> {
    let primary = parse_provider(&settings.primary_provider);
    let secondary = settings
        .secondary_provider
        .as_deref()
        .and_then(parse_provider);
    let primary_cloud = primary.filter(|&k| k != ProviderKind::Local && accounts.is_connected(k));
    let secondary_cloud =
        secondary.filter(|&k| k != ProviderKind::Local && accounts.is_connected(k));
    if primary == Some(ProviderKind::Local) {
        secondary_cloud.map(provider_name)
    } else {
        primary_cloud.or(secondary_cloud).map(provider_name)
    }
}

/// Switches the Local card view to the external server switcher without mutating
/// `settings.local_endpoint`.
pub(crate) fn enter_external_local_view(builtin: &mut BuiltInLocal) {
    builtin.viewing_external = true;
}

/// Whether the model currently shown on the card is different from the active selection
/// or should show the checkmark in the chooser.
pub(crate) fn card_model_info(builtin: &BuiltInLocal, id: ModelId) -> &'static CatalogModel {
    find_model(id)
        .or_else(|| builtin.selected_model.and_then(find_model))
        .or_else(|| builtin.hardware.as_ref().map(recommended))
        .unwrap_or(&catalog()[0])
}

fn current_fallback_model(builtin: &BuiltInLocal) -> &'static CatalogModel {
    builtin
        .selected_model
        .and_then(find_model)
        .or_else(|| builtin.hardware.as_ref().map(recommended))
        .unwrap_or(&catalog()[0])
}

fn download_or_terms(app: &mut LocusApp, model_id: ModelId, cx: &mut Context<LocusApp>) {
    if let Some(terms) = find_model(model_id).and_then(|m| m.terms) {
        let accepted = app
            .settings
            .accepted_model_terms
            .get(terms.id)
            .map(String::as_str)
            == Some(terms.version);
        if !accepted {
            app.builtin.terms_model = Some(model_id);
            cx.notify();
            return;
        }
    }
    app.download_model(model_id, cx);
}

fn open_storage_settings() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.settings.Storage")
            .spawn();
    }
}

fn progress_bar(ratio: f32, muted: bool, t: Palette) -> Div {
    let pct = ratio.clamp(0.0, 1.0);
    div()
        .w_full()
        .h(px(6.))
        .my(px(5.))
        .rounded(px(3.))
        .bg(t.hover_fill)
        .overflow_hidden()
        .flex_shrink_0()
        .child(
            div()
                .h_full()
                .w(gpui::relative(pct))
                .rounded(px(3.))
                .bg(if muted { t.text_muted } else { t.accent }),
        )
}

fn footer_link(
    id: &'static str,
    label: &'static str,
    t: Palette,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(22.))
        .px(px(6.))
        .mr(px(-6.))
        .flex_shrink_0()
        .rounded(px(6.))
        .flex()
        .items_center()
        .text_size(crate::ui::ui_px(12.))
        .text_color(t.text_muted)
        .cursor_pointer()
        .hover(move |s| s.bg(t.hover_fill).text_color(t.text))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(label)
}

pub(crate) fn render_card_footer(
    left: String,
    right: Option<AnyElement>,
    t: Palette,
) -> Div {
    div()
        .mt_auto()
        .h(px(SLOT_FOOTER_H))
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.text_muted)
                .child(left),
        )
        .when_some(right, |el, r| el.child(r))
}

fn render_slots(
    title: &str,
    size_label: String,
    lines: AnyElement,
    actions: AnyElement,
    footer_left: String,
    footer_right: Option<AnyElement>,
    t: Palette,
) -> AnyElement {
    let title_row = div()
        .h(px(SLOT_TITLE_H))
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(crate::ui::ui_px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child(title.to_string()),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(crate::ui::ui_px(12.5))
                .text_color(t.text_secondary)
                .child(size_label),
        );

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(title_row)
        .child(
            div()
                .mt(px(SLOT_LINES_GAP))
                .max_h(px(SLOT_LINES_H))
                .w_full()
                .flex_shrink_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .justify_start()
                .child(lines),
        )
        .child(
            div()
                .mt(px(SLOT_ACTIONS_GAP))
                .h(px(SLOT_ACTIONS_H))
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(actions),
        )
        .child(render_card_footer(footer_left, footer_right, t))
        .into_any_element()
}

fn two_lines(
    line1: impl Into<String>,
    line1_color: gpui::Hsla,
    line2: impl Into<String>,
    line2_color: gpui::Hsla,
) -> AnyElement {
    let l1 = line1.into();
    let l2 = line2.into();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .h(px(17.))
                .line_height(crate::ui::ui_px(17.))
                .truncate()
                .text_size(crate::ui::ui_px(12.5))
                .text_color(line1_color)
                .child(l1),
        )
        .when(!l2.is_empty(), |el| {
            el.child(
                div()
                    .h(px(17.))
                    .line_height(crate::ui::ui_px(17.))
                    .truncate()
                    .text_size(crate::ui::ui_px(12.5))
                    .text_color(line2_color)
                    .child(l2),
            )
        })
        .into_any_element()
}

pub fn render_builtin_local_setup(
    app: &LocusApp,
    view: &BuiltInCardView,
    host: ProviderCardHost,
    t: Palette,
    cx: &mut Context<LocusApp>,
) -> AnyElement {
    let ob = host == ProviderCardHost::Onboarding;
    let cta_kind = if ob {
        ButtonKind::Primary
    } else {
        ButtonKind::Secondary
    };
    let privacy = privacy_line(cloud_screener_name(&app.settings, &app.accounts));
    let external_link = Some(
        footer_link(
            "builtin-use-external",
            "Use Ollama or another server",
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            enter_external_local_view(&mut this.builtin);
            cx.notify();
        }))
        .into_any_element(),
    );
    let has_alternatives = app
        .builtin
        .hardware
        .as_ref()
        .is_some_and(|hw| chooser(hw).len() > 1);
    let other_button = |show_in_onboarding: bool, kind: ButtonKind| -> Option<AnyElement> {
        if ob {
            show_in_onboarding.then(|| {
                button("builtin-choose-other", "Choose another model", kind, t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.builtin.chooser_open = true;
                        cx.notify();
                    }))
                    .into_any_element()
            })
        } else {
            Some(
                button("builtin-manage-models", "Manage models", kind, t)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_local_models(window, cx);
                    }))
                    .into_any_element(),
            )
        }
    };

    match view {
        BuiltInCardView::Choose { rows } => {
            let current_id = current_fallback_model(&app.builtin).id;
            let mut list = div().w_full().flex().flex_col();
            for (idx, (id, reason)) in rows.iter().take(4).enumerate() {
                let model = card_model_info(&app.builtin, id);
                let selected = *id == current_id;
                let installed = matches!(
                    app.builtin.install_states.get(id),
                    Some(InstallState::Installed)
                );
                let right_label = if installed {
                    "Downloaded".to_string()
                } else {
                    format_gb(model.total_bytes())
                };
                let pick_id = *id;
                list = list.child(
                    div()
                        .id(("builtin-opt", idx))
                        .h(px(OPTION_ROW_H))
                        .mx(px(-8.))
                        .px(px(8.))
                        .rounded(px(8.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.hover_fill))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_model(pick_id, cx);
                            this.builtin.chooser_open = false;
                            this.builtin.terms_model = None;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(px(14.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |el| {
                                    el.child(icon(IconName::Check, 13., t.text))
                                }),
                        )
                        .child(
                            div()
                                .w(px(146.))
                                .flex_shrink_0()
                                .truncate()
                                .text_size(crate::ui::ui_px(13.))
                                .text_color(t.text)
                                .child(model.name),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_muted)
                                .child(reason.label()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_muted)
                                .child(right_label),
                        ),
                );
            }
            list.into_any_element()
        }

        BuiltInCardView::Terms { model } => {
            let info = card_model_info(&app.builtin, model);
            let agree_id = *model;
            let read_url = info.terms.map(|tm| tm.url);
            let lines = div()
                .w_full()
                .text_size(crate::ui::ui_px(12.5))
                .line_height(crate::ui::ui_px(16.))
                .text_color(t.text_secondary)
                .child(MEDGEMMA_TERMS_COPY)
                .into_any_element();
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("builtin-terms-agree", "Agree and download", cta_kind, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.accept_terms(agree_id, cx);
                            this.builtin.terms_model = None;
                            this.download_model(agree_id, cx);
                            cx.notify();
                        }),
                    ),
                )
                .when_some(read_url, |el, url| {
                    el.child(
                        button(
                            "builtin-terms-read",
                            "Read the terms",
                            ButtonKind::Secondary,
                            t,
                        )
                        .on_click(move |_, _, cx| cx.open_url(url)),
                    )
                })
                .child(
                    button("builtin-terms-cancel", "Cancel", ButtonKind::Quiet, t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.builtin.terms_model = None;
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element();
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                lines,
                actions,
                String::new(),
                None,
                t,
            )
        }

        BuiltInCardView::Offer {
            model,
            reason,
            resident,
            has_alternatives,
        } => {
            let info = card_model_info(&app.builtin, model);
            let dl_id = *model;
            let mem_line = resident
                .map(|bytes| {
                    format!(
                        "Uses about {} of memory while screening, then frees it.",
                        format_gb(bytes)
                    )
                })
                .unwrap_or_default();
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("builtin-download", "Download", cta_kind, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            download_or_terms(this, dl_id, cx);
                        },
                    )),
                )
                .when_some(other_button(*has_alternatives, ButtonKind::Quiet), |el, b| {
                    el.child(b)
                })
                .into_any_element();
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                two_lines(reason.label(), t.text_secondary, mem_line, t.text_secondary),
                actions,
                privacy,
                external_link,
                t,
            )
        }

        BuiltInCardView::LowDisk {
            model,
            need,
            free,
            smaller,
        } => {
            let info = card_model_info(&app.builtin, model);
            let line1 = format!("Needs {} free. This Mac has {}.", format_gb(*need), format_gb(*free));
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button(
                        "builtin-open-storage",
                        "Open Storage settings",
                        ButtonKind::Secondary,
                        t,
                    )
                    .on_click(|_, _, _| open_storage_settings()),
                )
                .when_some(*smaller, |el, small_id| {
                    el.child(
                        button(
                            "builtin-choose-smaller",
                            "Choose a smaller model",
                            ButtonKind::Quiet,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_model(small_id, cx);
                            cx.notify();
                        })),
                    )
                })
                .into_any_element();
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                two_lines(
                    line1,
                    t.amber,
                    "Free up space, then download.",
                    t.text_secondary,
                ),
                actions,
                privacy,
                external_link,
                t,
            )
        }

        BuiltInCardView::Downloading {
            model,
            done,
            total,
            bytes_per_sec,
        } => {
            let info = card_model_info(&app.builtin, model);
            let ratio = if *total == 0 {
                0.0
            } else {
                *done as f32 / *total as f32
            };
            let (meta_left, pct_right) = format_download_meta(*done, *total, *bytes_per_sec);
            let lines = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(progress_bar(ratio, false, t))
                .child(
                    div()
                        .h(px(17.))
                        .line_height(crate::ui::ui_px(17.))
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(t.text_secondary)
                        .child(div().flex_1().min_w_0().truncate().child(meta_left))
                        .child(div().flex_shrink_0().child(pct_right)),
                )
                .into_any_element();
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("builtin-pause", "Pause", ButtonKind::Secondary, t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.pause_download(cx);
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    button("builtin-cancel-dl", "Cancel", ButtonKind::Quiet, t).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.pause_download(cx);
                            this.builtin.confirming_discard = true;
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element();
            let foot_left = if ob {
                "Keeps downloading if you continue.".to_string()
            } else {
                privacy
            };
            render_slots(
                info.name,
                format_download_progress(*done, *total),
                lines,
                actions,
                foot_left,
                external_link,
                t,
            )
        }

        BuiltInCardView::Paused {
            model,
            done,
            total,
            confirming_discard,
        } => {
            let info = card_model_info(&app.builtin, model);
            let discard_id = *model;
            let ratio = if *total == 0 {
                0.0
            } else {
                *done as f32 / *total as f32
            };
            let line_text = if *confirming_discard {
                format!("Discard the {} already downloaded?", format_gb(*done))
            } else {
                "Paused. It resumes where it left off.".to_string()
            };
            let lines = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(progress_bar(ratio, true, t))
                .child(
                    div()
                        .h(px(17.))
                        .line_height(crate::ui::ui_px(17.))
                        .truncate()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(t.text_secondary)
                        .child(line_text),
                )
                .into_any_element();
            let actions = if *confirming_discard {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button("builtin-keep-dl", "Keep", ButtonKind::Secondary, t).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.builtin.confirming_discard = false;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        button("builtin-discard-dl", "Discard", ButtonKind::Destructive, t)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.builtin.confirming_discard = false;
                                this.discard_download(discard_id, cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button("builtin-resume", "Resume", cta_kind, t).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.builtin.confirming_discard = false;
                                this.resume_download(cx);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("builtin-cancel-paused", "Cancel", ButtonKind::Quiet, t).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.builtin.confirming_discard = true;
                                cx.notify();
                            }),
                        ),
                    )
                    .into_any_element()
            };
            let foot_left = if ob {
                "Keeps downloading if you continue.".to_string()
            } else {
                privacy
            };
            render_slots(
                info.name,
                format_download_progress(*done, *total),
                lines,
                actions,
                foot_left,
                external_link,
                t,
            )
        }

        BuiltInCardView::Verifying { model } => {
            let info = card_model_info(&app.builtin, model);
            let cancel_id = *model;
            let lines = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(progress_bar(1.0, false, t))
                .child(
                    div()
                        .h(px(17.))
                        .line_height(crate::ui::ui_px(17.))
                        .truncate()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(t.text_secondary)
                        .child("Checking the file…"),
                )
                .into_any_element();
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("builtin-cancel-verify", "Cancel", ButtonKind::Secondary, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.builtin.confirming_discard = false;
                            this.discard_download(cancel_id, cx);
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element();
            let foot_left = if ob {
                "Keeps downloading if you continue.".to_string()
            } else {
                privacy
            };
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                lines,
                actions,
                foot_left,
                external_link,
                t,
            )
        }

        BuiltInCardView::DownloadFailed { model, why } => {
            let info = card_model_info(&app.builtin, model);
            let retry_id = *model;
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("builtin-retry-dl", "Try again", cta_kind, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            download_or_terms(this, retry_id, cx);
                        },
                    )),
                )
                .when_some(other_button(has_alternatives, ButtonKind::Quiet), |el, b| {
                    el.child(b)
                })
                .into_any_element();
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                two_lines(download_failed_copy(*why), t.amber, "", t.text_secondary),
                actions,
                privacy,
                external_link,
                t,
            )
        }

        BuiltInCardView::Ready {
            model,
            memory,
            on_battery,
        } => {
            let info = card_model_info(&app.builtin, model);
            let line1 = match memory {
                MemoryUse::Idle => "Not using memory. Loads when you screen.".to_string(),
                MemoryUse::Loading => "Loading into memory…".to_string(),
                MemoryUse::InUse { bytes, .. } => {
                    format!("Using {} of memory.", format_gb(*bytes))
                }
            };
            let line2 = if app.power_note() == Some(PowerNote::LowPowerMode) {
                "Low Power Mode is on. Screening will be slower.".to_string()
            } else if *on_battery {
                "Plug in for long batches.".to_string()
            } else if matches!(memory, MemoryUse::InUse { .. }) {
                format!(
                    "Unloads after {} idle.",
                    format_idle_minutes(app.settings.local_idle_minutes)
                )
            } else {
                String::new()
            };
            let unload_btn = match memory {
                MemoryUse::InUse { busy, .. } => {
                    let is_busy = *busy;
                    Some(
                        button("builtin-unload", "Unload", ButtonKind::Secondary, t)
                            .when(is_busy, |b| {
                                b.opacity(0.4)
                                    .cursor_default()
                                    .tooltip(tooltip_always(RUNNING_UNLOAD_TOOLTIP))
                            })
                            .when(!is_busy, |b| {
                                b.tooltip(tooltip(IDLE_UNLOAD_TOOLTIP))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.unload_model(cx);
                                    }))
                            })
                            .into_any_element(),
                    )
                }
                MemoryUse::Idle | MemoryUse::Loading => None,
            };
            let other_kind = if unload_btn.is_some() {
                ButtonKind::Quiet
            } else {
                ButtonKind::Secondary
            };
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .when_some(unload_btn, |el, b| el.child(b))
                .when_some(other_button(has_alternatives, other_kind), |el, b| {
                    el.child(b)
                })
                .into_any_element();
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                two_lines(line1, t.text_secondary, line2, t.text_secondary),
                actions,
                privacy,
                external_link,
                t,
            )
        }

        BuiltInCardView::OutOfMemory { model, smaller } => {
            let info = card_model_info(&app.builtin, model);
            let retry_id = *model;
            let actions = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    button("builtin-oom-retry", "Try again", cta_kind, t).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.select_model(retry_id, cx);
                            cx.notify();
                        },
                    )),
                )
                .when_some(*smaller, |el, (small_id, installed)| {
                    let small_info = card_model_info(&app.builtin, small_id);
                    let verb = if installed { "Use" } else { "Download" };
                    let label = format!("{verb} {}", small_info.name);
                    el.child(
                        button("builtin-oom-smaller", label, ButtonKind::Secondary, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.select_model(small_id, cx);
                                if !installed {
                                    download_or_terms(this, small_id, cx);
                                } else {
                                    cx.notify();
                                }
                            }),
                        ),
                    )
                })
                .into_any_element();
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                two_lines(
                    "Ran out of memory while screening.",
                    t.amber,
                    "Close other apps, then try again.",
                    t.text_secondary,
                ),
                actions,
                privacy,
                external_link,
                t,
            )
        }

        BuiltInCardView::EngineMissing => {
            let info = current_fallback_model(&app.builtin);
            render_slots(
                info.name,
                format_gb(info.total_bytes()),
                two_lines(
                    "The built-in engine is missing. Reinstall Locus.",
                    t.amber,
                    "",
                    t.text_secondary,
                ),
                div().into_any_element(),
                privacy,
                external_link,
                t,
            )
        }
    }
}

/// Reason label for a model in the chooser, kept separate so callers never leak jargon.
#[allow(dead_code)]
pub fn choice_reason_label(reason: ChoiceReason) -> &'static str {
    reason.label()
}
