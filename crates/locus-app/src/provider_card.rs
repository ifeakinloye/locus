//! Fixed-height provider account card shared by Onboarding and Settings -> Providers.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, App, ClipboardItem, Context, Div, Entity, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce, SpringAnimation,
    SpringConfig, StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_kit_assets::IconName;
use locus_ai::builtin::privacy_line;
use locus_ai::{
    BuiltInCardView, LocalServerState, OpenRouterCredit, ProviderBilling, ProviderKind,
    provider_install_command, provider_install_guide_url,
};
use locus_core::LocalEndpointConfig;

use crate::ai_bridge::{
    API_KEY_PROVIDERS, Accounts, ApiKeyFlow, CARD_PROVIDERS, CredentialSource,
    OnboardingProviderView, OpenRouterAuthFlow, ProviderConnection, provider_display_name,
    provider_id, provider_name,
};
use crate::app::LocusApp;
use crate::builtin_card::{
    SLOT_FOOTER_H, cloud_screener_name, render_builtin_local_setup, render_card_footer,
};
use crate::modals::ActiveModal;
use crate::provider_limits::{
    DEFAULT_CUSTOM_LOCAL_URL, normalize_loopback_custom_url, parse_context_tokens,
};
use crate::theme::Palette;
use crate::ui::{
    ButtonKind, billing_star_icon, button, icon, provider_icon, text_field, tooltip, tooltip_always,
};

pub const CARD_RADIUS: f32 = 12.0;
pub const CARD_PAD_X: f32 = 16.0;
pub const CARD_PAD_Y: f32 = 4.0;
pub const ROW_H: f32 = 48.0;
pub const DIVIDER_H: f32 = 1.0;
pub const SETUP_HEADER_H: f32 = 48.0;
pub const SETUP_BODY_H: f32 = 195.0;
pub const BACK_BTN_SIZE: f32 = 28.0;
pub const LEGEND_GAP: f32 = 8.0;
pub const LEGEND_H: f32 = 20.0;
pub const CARD_SOLID_H: f32 = 2.0 * CARD_PAD_Y + 5.0 * ROW_H + 4.0 * DIVIDER_H;

pub fn card_height(glass_active: bool) -> f32 {
    CARD_SOLID_H + if glass_active { 1.0 } else { 0.0 }
}

const OPENROUTER_CREDITS_URL: &str = "https://openrouter.ai/settings/credits";
const OPENROUTER_KEYS_URL: &str = "https://openrouter.ai/keys";

pub(crate) fn api_key_placeholder(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::AnthropicApi => "sk-ant-...",
        ProviderKind::OpenAiApi => "sk-...",
        ProviderKind::GeminiApi => "AIza...",
        ProviderKind::OpenRouter => "sk-or-v1-...",
        _ => "API key",
    }
}

fn api_key_url(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::AnthropicApi => "https://platform.claude.com/settings/keys",
        ProviderKind::OpenAiApi => "https://platform.openai.com/api-keys",
        ProviderKind::GeminiApi => "https://aistudio.google.com/api-keys",
        ProviderKind::OpenRouter => OPENROUTER_KEYS_URL,
        _ => OPENROUTER_KEYS_URL,
    }
}

pub fn api_keys_row_summary(accounts: &Accounts) -> ProviderRowSummary {
    let connected = API_KEY_PROVIDERS
        .into_iter()
        .filter(|&k| accounts.is_connected(k))
        .count();
    let warning = API_KEY_PROVIDERS.into_iter().any(|k| {
        matches!(accounts.connection(k), ProviderConnection::Failed(_))
            || accounts
                .connection(k)
                .connected()
                .is_some_and(|acct| acct.credit == OpenRouterCredit::Exhausted)
    });
    let (status_label, ready, warning) = if warning {
        ("Needs attention", connected > 0, true)
    } else {
        match connected {
            0 => ("Add key", false, false),
            1 => ("1 connected", true, false),
            2 => ("2 connected", true, false),
            3 => ("3 connected", true, false),
            _ => ("4 connected", true, false),
        }
    };
    ProviderRowSummary {
        billing_label: billing_label(ProviderBilling::Api),
        is_api: true,
        status_label,
        ready,
        warning,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderCardHost {
    Onboarding,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderRowSummary {
    pub billing_label: &'static str,
    pub is_api: bool,
    pub status_label: &'static str,
    pub ready: bool,
    pub warning: bool,
}

pub fn billing_label(billing: ProviderBilling) -> &'static str {
    match billing {
        ProviderBilling::Api => "API",
        ProviderBilling::Subscription => "Subscription",
        ProviderBilling::Local => "On this Mac",
        ProviderBilling::Unknown => "",
    }
}

pub fn local_billing_label(endpoint: &LocalEndpointConfig) -> &'static str {
    match endpoint {
        LocalEndpointConfig::BuiltIn | LocalEndpointConfig::Ollama => "On this Mac",
        LocalEndpointConfig::LmStudio | LocalEndpointConfig::Custom { .. } => "Local server",
    }
}

pub fn local_billing_tooltip(endpoint: &LocalEndpointConfig) -> Option<&'static str> {
    match endpoint {
        LocalEndpointConfig::BuiltIn | LocalEndpointConfig::Ollama => None,
        LocalEndpointConfig::LmStudio => {
            Some("LM Studio's LM Link can forward requests to another machine.")
        }
        LocalEndpointConfig::Custom { .. } => {
            Some("A custom local server may forward requests to another machine.")
        }
    }
}

/// Returns whether the Local provider card currently shows the built-in local model view.
pub(crate) fn showing_builtin_local(app: &LocusApp) -> bool {
    locus_core::builtin_local_supported()
        && app.settings.local_endpoint == LocalEndpointConfig::BuiltIn
        && !app.builtin.viewing_external
}

/// Maps a `BuiltInCardView` to a strictly static header/row status label.
pub fn builtin_status_summary(view: &BuiltInCardView) -> (&'static str, bool, bool) {
    match view {
        BuiltInCardView::Offer { .. }
        | BuiltInCardView::LowDisk { .. }
        | BuiltInCardView::Choose { .. }
        | BuiltInCardView::Terms { .. } => ("Set up", false, false),
        BuiltInCardView::Downloading { .. } | BuiltInCardView::Verifying { .. } => {
            ("Downloading", false, false)
        }
        BuiltInCardView::Paused { .. } => ("Paused", false, false),
        BuiltInCardView::Ready { .. } => ("Ready", true, false),
        BuiltInCardView::DownloadFailed { .. }
        | BuiltInCardView::OutOfMemory { .. }
        | BuiltInCardView::EngineMissing => ("Needs attention", false, true),
    }
}

pub fn row_summary_with_builtin(
    accounts: &Accounts,
    kind: ProviderKind,
    local_endpoint: &LocalEndpointConfig,
    builtin_view: Option<&BuiltInCardView>,
) -> ProviderRowSummary {
    if kind == ProviderKind::Local && *local_endpoint == LocalEndpointConfig::BuiltIn {
        let (status_label, ready, warning) = match builtin_view {
            Some(view) => builtin_status_summary(view),
            None => match &accounts.local {
                LocalServerState::Ready { .. } => ("Ready", true, false),
                LocalServerState::Failed(_) => ("Needs attention", false, true),
                LocalServerState::Unchecked
                | LocalServerState::Checking
                | LocalServerState::NotRunning
                | LocalServerState::NoModels => ("Set up", false, false),
            },
        };
        return ProviderRowSummary {
            billing_label: local_billing_label(local_endpoint),
            is_api: false,
            status_label,
            ready,
            warning,
        };
    }
    row_summary_with_endpoint(accounts, kind, local_endpoint)
}

#[cfg(test)]
pub fn row_summary(accounts: &Accounts, kind: ProviderKind) -> ProviderRowSummary {
    row_summary_with_endpoint(accounts, kind, &LocalEndpointConfig::Ollama)
}

pub fn row_summary_with_endpoint(
    accounts: &Accounts,
    kind: ProviderKind,
    local_endpoint: &LocalEndpointConfig,
) -> ProviderRowSummary {
    let billing = accounts.expected_billing(kind);
    let is_api = billing == ProviderBilling::Api;
    if kind == ProviderKind::Local {
        if *local_endpoint == LocalEndpointConfig::BuiltIn {
            let (status_label, ready, warning) = match &accounts.local {
                LocalServerState::Ready { .. } => ("Ready", true, false),
                LocalServerState::Failed(_) => ("Needs attention", false, true),
                LocalServerState::Unchecked
                | LocalServerState::Checking
                | LocalServerState::NotRunning
                | LocalServerState::NoModels => ("Set up", false, false),
            };
            return ProviderRowSummary {
                billing_label: local_billing_label(local_endpoint),
                is_api: false,
                status_label,
                ready,
                warning,
            };
        }
        let (status_label, ready, warning) = match &accounts.local {
            LocalServerState::Unchecked | LocalServerState::Checking => ("Checking…", false, false),
            LocalServerState::NotRunning => ("Set up", false, false),
            LocalServerState::NoModels => ("No models", false, false),
            LocalServerState::Ready { .. } => ("Ready", true, false),
            LocalServerState::Failed(_) => ("Needs attention", false, true),
        };
        return ProviderRowSummary {
            billing_label: local_billing_label(local_endpoint),
            is_api: false,
            status_label,
            ready,
            warning,
        };
    }
    let conn = accounts.connection(kind);
    let (status_label, ready, warning) = match conn {
        ProviderConnection::Checking => ("Checking…", false, false),
        ProviderConnection::NeedsInstall => ("Set up", false, false),
        ProviderConnection::Installing => ("Installing…", false, false),
        ProviderConnection::NeedsSignIn => (
            if kind.uses_api_key() {
                "Add key"
            } else {
                "Sign in"
            },
            false,
            false,
        ),
        ProviderConnection::SigningIn => ("Signing in…", false, false),
        ProviderConnection::Verifying => ("Verifying…", false, false),
        ProviderConnection::Connected(acct) => {
            if acct.source == CredentialSource::Environment {
                ("Managed externally", true, false)
            } else if acct.credit == OpenRouterCredit::Exhausted {
                ("$0 credits", true, true)
            } else if kind.uses_api_key() {
                ("Connected", true, false)
            } else {
                ("Signed in", true, false)
            }
        }
        ProviderConnection::Failed(_) => ("Needs attention", false, true),
    };
    ProviderRowSummary {
        billing_label: billing_label(billing),
        is_api,
        status_label,
        ready,
        warning,
    }
}

pub fn format_openrouter_credit(credit: OpenRouterCredit) -> Option<(String, bool)> {
    match credit {
        OpenRouterCredit::BalanceUsd(amount) => Some((format!("Balance: ${amount:.2}"), false)),
        OpenRouterCredit::KeyRemainingUsd(amount) => {
            Some((format!("Key remaining: ${amount:.2}"), false))
        }
        OpenRouterCredit::Exhausted => Some(("No credits left".into(), true)),
        OpenRouterCredit::Unreported => None,
    }
}

fn install_button_label(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Claude => "Install Claude",
        ProviderKind::Codex => "Install Codex",
        ProviderKind::Antigravity => "Install Antigravity",
        ProviderKind::OpenRouter
        | ProviderKind::AnthropicApi
        | ProviderKind::OpenAiApi
        | ProviderKind::GeminiApi => "Install",
        ProviderKind::Local => "Check again",
    }
}

struct LocalSetupInputs<'a> {
    url: &'a Entity<InputState>,
    ctx: &'a Entity<InputState>,
    error: Option<&'a str>,
}

fn set_local_error(
    app: &mut LocusApp,
    host: ProviderCardHost,
    error: Option<String>,
    cx: &mut Context<LocusApp>,
) {
    match host {
        ProviderCardHost::Onboarding => {
            if let Some(ob) = &mut app.onboarding {
                ob.local_error = error;
            }
        }
        ProviderCardHost::Settings => {
            if let ActiveModal::Settings(form) = &mut app.modal {
                form.local_error = error;
            }
        }
    }
    cx.notify();
}

pub(crate) fn save_custom_local_endpoint(
    app: &mut LocusApp,
    host: ProviderCardHost,
    url_input: &Entity<InputState>,
    ctx_input: &Entity<InputState>,
    window: &mut gpui::Window,
    cx: &mut Context<LocusApp>,
) {
    let raw_url = url_input.read(cx).value().to_string();
    let raw_ctx = ctx_input.read(cx).value().to_string();
    let base_url = match normalize_loopback_custom_url(&raw_url) {
        Ok(u) => u,
        Err(msg) => {
            set_local_error(app, host, Some(msg.to_string()), cx);
            return;
        }
    };
    let context_tokens = match parse_context_tokens(&raw_ctx) {
        Ok(v) => v,
        Err(msg) => {
            set_local_error(app, host, Some(msg.to_string()), cx);
            return;
        }
    };
    let normalized = base_url.clone();
    url_input.update(cx, |input, cx| input.set_value(normalized, window, cx));
    set_local_error(app, host, None, cx);
    app.set_local_endpoint(
        LocalEndpointConfig::Custom {
            base_url,
            context_tokens,
        },
        cx,
    );
}

pub(crate) fn clear_key_input_for_view(
    app: &LocusApp,
    host: ProviderCardHost,
    view: OnboardingProviderView,
    window: &mut Window,
    cx: &mut Context<LocusApp>,
) {
    let key_input = match host {
        ProviderCardHost::Onboarding => app.onboarding.as_ref().map(|ob| ob.openrouter_key.clone()),
        ProviderCardHost::Settings => match &app.modal {
            ActiveModal::Settings(form) => Some(form.openrouter_key.clone()),
            _ => None,
        },
    };
    let Some(key_input) = key_input else {
        return;
    };
    key_input.update(cx, |input, cx| {
        input.set_value("", window, cx);
        if let OnboardingProviderView::Setup(kind) = view
            && kind.uses_api_key()
        {
            input.set_placeholder(api_key_placeholder(kind), window, cx);
        }
    });
}

fn set_provider_view(
    app: &mut LocusApp,
    host: ProviderCardHost,
    view: OnboardingProviderView,
    window: &mut Window,
    cx: &mut Context<LocusApp>,
) {
    clear_key_input_for_view(app, host, view, window, cx);
    match host {
        ProviderCardHost::Onboarding => {
            if let Some(ob) = &mut app.onboarding {
                ob.provider_view = view;
                ob.confirm_remove_key = false;
                ob.confirm_sign_out = None;
                ob.local_error = None;
                ob.error_message = None;
                if let OnboardingProviderView::Setup(kind) = view {
                    ob.selected_provider = kind;
                }
            }
        }
        ProviderCardHost::Settings => {
            app.settings_provider_view = view;
            if let ActiveModal::Settings(form) = &mut app.modal {
                form.confirm_remove_key = false;
                form.confirm_sign_out = None;
                form.local_error = None;
            }
        }
    }
    if view == OnboardingProviderView::List {
        app.builtin.viewing_external = false;
        app.builtin.chooser_open = false;
        app.builtin.terms_model = None;
        app.builtin.confirming_discard = false;
    }
    if view == OnboardingProviderView::Setup(ProviderKind::Local) {
        if app.settings.local_endpoint == LocalEndpointConfig::BuiltIn {
            app.refresh_builtin_models(cx);
        } else if matches!(app.accounts.local, LocalServerState::Unchecked) {
            app.refresh_local_server(cx);
            return;
        }
    }
    cx.notify();
}

fn set_confirm_remove_key(
    app: &mut LocusApp,
    host: ProviderCardHost,
    confirm: bool,
    cx: &mut Context<LocusApp>,
) {
    match host {
        ProviderCardHost::Onboarding => {
            if let Some(ob) = &mut app.onboarding {
                ob.confirm_remove_key = confirm;
            }
        }
        ProviderCardHost::Settings => {
            if let ActiveModal::Settings(form) = &mut app.modal {
                form.confirm_remove_key = confirm;
            }
        }
    }
    cx.notify();
}

fn set_confirm_sign_out(
    app: &mut LocusApp,
    host: ProviderCardHost,
    kind: Option<ProviderKind>,
    cx: &mut Context<LocusApp>,
) {
    match host {
        ProviderCardHost::Onboarding => {
            if let Some(ob) = &mut app.onboarding {
                ob.confirm_sign_out = kind;
            }
        }
        ProviderCardHost::Settings => {
            if let ActiveModal::Settings(form) = &mut app.modal {
                form.confirm_sign_out = kind;
            }
        }
    }
    cx.notify();
}

fn status_color(summary: ProviderRowSummary, t: Palette) -> gpui::Hsla {
    if summary.warning {
        t.amber
    } else if summary.ready {
        t.green
    } else {
        t.text_muted
    }
}

fn card_shell(t: Palette) -> Div {
    div()
        .w_full()
        .h(px(card_height(t.glass_active)))
        .rounded(px(CARD_RADIUS))
        .bg(t.glass_card_bg)
        .when(t.glass_active, |el| {
            el.border(px(0.5)).border_color(t.island_ring)
        })
        .px(px(CARD_PAD_X))
        .py(px(CARD_PAD_Y))
        .flex()
        .flex_col()
        .overflow_hidden()
}

fn divider(t: Palette) -> Div {
    div().h(px(DIVIDER_H)).flex_shrink_0().bg(t.hover_fill)
}

fn legend(t: Palette) -> Div {
    div()
        .h(px(LEGEND_H))
        .w_full()
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(crate::ui::ui_px(12.))
        .text_color(t.text_muted)
        .child(billing_star_icon(10., t))
        .child("API usage is billed separately.")
}

fn star_with_tooltip(id: impl Into<gpui::ElementId>, size: f32, t: Palette) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .flex()
        .items_center()
        .tooltip(tooltip("Pay-as-you-go API"))
        .child(billing_star_icon(size, t))
}

impl LocusApp {
    pub(crate) fn render_provider_card(
        &self,
        host: ProviderCardHost,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (
            view,
            key_input,
            local_inputs,
            confirm_remove_key,
            confirm_sign_out,
            prefix,
        ) = match host {
            ProviderCardHost::Onboarding => {
                let Some(ob) = &self.onboarding else {
                    return div().into_any_element();
                };
                (
                    ob.provider_view,
                    &ob.openrouter_key,
                    LocalSetupInputs {
                        url: &ob.local_url,
                        ctx: &ob.local_ctx,
                        error: ob.local_error.as_deref(),
                    },
                    ob.confirm_remove_key,
                    ob.confirm_sign_out,
                    "ob-prov",
                )
            }
            ProviderCardHost::Settings => {
                let ActiveModal::Settings(form) = &self.modal else {
                    return div().into_any_element();
                };
                (
                    self.settings_provider_view,
                    &form.openrouter_key,
                    LocalSetupInputs {
                        url: &form.local_url,
                        ctx: &form.local_ctx,
                        error: form.local_error.as_deref(),
                    },
                    form.confirm_remove_key,
                    form.confirm_sign_out,
                    "set-prov",
                )
            }
        };

        let inner = match view {
            OnboardingProviderView::List => self.render_provider_list(host, prefix, t, cx),
            OnboardingProviderView::ApiKeys => self.render_api_keys_list(host, prefix, t, cx),
            OnboardingProviderView::Setup(kind) => self.render_provider_setup(
                host,
                kind,
                key_input,
                local_inputs,
                confirm_remove_key,
                confirm_sign_out,
                prefix,
                t,
                cx,
            ),
        };

        let show_legend = match view {
            OnboardingProviderView::List | OnboardingProviderView::ApiKeys => true,
            OnboardingProviderView::Setup(kind) => {
                let builtin_view = (kind == ProviderKind::Local
                    && self.settings.local_endpoint == LocalEndpointConfig::BuiltIn)
                    .then(|| self.builtin_view(host));
                row_summary_with_builtin(
                    &self.accounts,
                    kind,
                    &self.settings.local_endpoint,
                    builtin_view.as_ref(),
                )
                .is_api
            }
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(LEGEND_GAP))
            .child(card_shell(t).child(inner))
            .child(if show_legend {
                legend(t)
            } else {
                div().h(px(LEGEND_H)).w_full()
            })
            .into_any_element()
    }

    fn render_provider_list(
        &self,
        host: ProviderCardHost,
        prefix: &'static str,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let builtin_view = (self.settings.local_endpoint == LocalEndpointConfig::BuiltIn)
            .then(|| self.builtin_view(host));
        let mut list = div().w_full().flex().flex_col();
        for (idx, kind) in CARD_PROVIDERS.into_iter().enumerate() {
            let is_api_keys_row = kind == ProviderKind::OpenRouter;
            let summary = if is_api_keys_row {
                api_keys_row_summary(&self.accounts)
            } else {
                row_summary_with_builtin(
                    &self.accounts,
                    kind,
                    &self.settings.local_endpoint,
                    (kind == ProviderKind::Local)
                        .then_some(builtin_view.as_ref())
                        .flatten(),
                )
            };
            let billing_tip = (kind == ProviderKind::Local)
                .then(|| local_billing_tooltip(&self.settings.local_endpoint))
                .flatten();
            let row_icon = if is_api_keys_row {
                icon(IconName::Shield, 16., t.text)
                    .flex_shrink_0()
                    .into_any_element()
            } else {
                provider_icon(provider_id(kind), 16., t.text)
                    .flex_shrink_0()
                    .into_any_element()
            };
            let row_label = if is_api_keys_row {
                "API keys"
            } else {
                provider_display_name(kind)
            };
            let next_view = if is_api_keys_row {
                OnboardingProviderView::ApiKeys
            } else {
                OnboardingProviderView::Setup(kind)
            };
            let row = div()
                .id((prefix, idx))
                .h(px(ROW_H))
                .mx(px(-8.))
                .px(px(8.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .hover(move |s| s.bg(t.hover_fill))
                .on_click(cx.listener(move |this, _, window, cx| {
                    set_provider_view(this, host, next_view, window, cx);
                }))
                .child(row_icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .truncate()
                                .text_size(crate::ui::ui_px(13.5))
                                .text_color(t.text)
                                .child(row_label),
                        )
                        .when(summary.is_api, |el| {
                            el.child(star_with_tooltip((prefix, 100 + idx), 11., t))
                        }),
                )
                .when(!summary.billing_label.is_empty(), |el| {
                    el.child(
                        div()
                            .id((prefix, 300 + idx))
                            .w(px(80.))
                            .flex_shrink_0()
                            .text_right()
                            .text_size(crate::ui::ui_px(12.))
                            .text_color(t.text_muted)
                            .when_some(billing_tip, |el, tip| el.tooltip(tooltip_always(tip)))
                            .child(summary.billing_label),
                    )
                })
                .child(
                    div()
                        .w(px(116.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(status_color(summary, t))
                        .child(summary.status_label),
                )
                .child(icon(IconName::ChevronRight, 13., t.text_muted).flex_shrink_0());
            list = list.when(idx > 0, |el| el.child(divider(t))).child(row);
        }
        list.into_any_element()
    }

    fn render_api_keys_list(
        &self,
        host: ProviderCardHost,
        prefix: &'static str,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let summary = api_keys_row_summary(&self.accounts);
        let back_btn = div()
            .id("prov-card-back")
            .size(px(BACK_BTN_SIZE))
            .flex_shrink_0()
            .rounded(px(7.))
            .bg(t.hover_fill)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(t.selected_fill))
            .tooltip(tooltip("Back to providers"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                set_provider_view(this, host, OnboardingProviderView::List, window, cx);
            }))
            .child(icon(IconName::ArrowLeft, 15., t.text));

        let header = div()
            .h(px(SETUP_HEADER_H))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(back_btn)
            .child(icon(IconName::Shield, 16., t.text).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .truncate()
                            .text_size(crate::ui::ui_px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child("API keys"),
                    )
                    .child(star_with_tooltip((prefix, 200_usize), 11., t)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::ui::ui_px(12.5))
                    .text_color(status_color(summary, t))
                    .child(summary.status_label),
            );

        // No top padding here so header (48) + divider (1) + 4*row (192) + 3*divider (3) + pad (8) = 252.
        let mut rows = div().h(px(SETUP_BODY_H)).w_full().flex().flex_col();
        for (idx, kind) in API_KEY_PROVIDERS.into_iter().enumerate() {
            let row_sum =
                row_summary_with_endpoint(&self.accounts, kind, &self.settings.local_endpoint);
            let row = div()
                .id((prefix, 400 + idx))
                .h(px(ROW_H))
                .mx(px(-8.))
                .px(px(8.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .cursor_pointer()
                .hover(move |s| s.bg(t.hover_fill))
                .on_click(cx.listener(move |this, _, window, cx| {
                    set_provider_view(
                        this,
                        host,
                        OnboardingProviderView::Setup(kind),
                        window,
                        cx,
                    );
                }))
                .child(provider_icon(provider_id(kind), 16., t.text).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::ui::ui_px(13.5))
                        .text_color(t.text)
                        .child(provider_display_name(kind)),
                )
                .child(
                    div()
                        .w(px(116.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(status_color(row_sum, t))
                        .child(row_sum.status_label),
                )
                .child(icon(IconName::ChevronRight, 13., t.text_muted).flex_shrink_0());
            rows = rows.when(idx > 0, |el| el.child(divider(t))).child(row);
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .child(header)
            .child(divider(t))
            .child(rows)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_provider_setup(
        &self,
        host: ProviderCardHost,
        kind: ProviderKind,
        key_input: &Entity<InputState>,
        local_inputs: LocalSetupInputs<'_>,
        confirm_remove_key: bool,
        confirm_sign_out: Option<ProviderKind>,
        prefix: &'static str,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let show_builtin = kind == ProviderKind::Local && showing_builtin_local(self);
        let builtin_view = (kind == ProviderKind::Local
            && self.settings.local_endpoint == LocalEndpointConfig::BuiltIn)
            .then(|| self.builtin_view(host));
        let summary = row_summary_with_builtin(
            &self.accounts,
            kind,
            &self.settings.local_endpoint,
            builtin_view.as_ref(),
        );
        let is_choose = show_builtin && matches!(builtin_view, Some(BuiltInCardView::Choose { .. }));
        let header_title = if is_choose {
            "Choose a model"
        } else {
            provider_display_name(kind)
        };
        let back_tooltip = if show_builtin
            && (matches!(
                builtin_view,
                Some(BuiltInCardView::Choose { .. } | BuiltInCardView::Terms { .. })
            ) || self.builtin.viewing_external)
        {
            "Back"
        } else if kind.uses_api_key() {
            "Back to API keys"
        } else {
            "Back to providers"
        };
        let back_btn = div()
            .id("prov-card-back")
            .size(px(BACK_BTN_SIZE))
            .flex_shrink_0()
            .rounded(px(7.))
            .bg(t.hover_fill)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(t.selected_fill))
            .tooltip(tooltip(back_tooltip))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                if kind == ProviderKind::Local && showing_builtin_local(this) {
                    if this.builtin.terms_model.is_some() {
                        this.builtin.terms_model = None;
                        cx.notify();
                        return;
                    }
                    if this.builtin.chooser_open {
                        this.builtin.chooser_open = false;
                        cx.notify();
                        return;
                    }
                }
                if kind == ProviderKind::Local && this.builtin.viewing_external {
                    this.builtin.viewing_external = false;
                    cx.notify();
                    return;
                }
                let back_view = if kind.uses_api_key() {
                    OnboardingProviderView::ApiKeys
                } else {
                    OnboardingProviderView::List
                };
                set_provider_view(this, host, back_view, window, cx);
            }))
            .child(icon(IconName::ArrowLeft, 15., t.text));

        let header = div()
            .h(px(SETUP_HEADER_H))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(back_btn)
            .child(provider_icon(provider_id(kind), 16., t.text).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .truncate()
                            .text_size(crate::ui::ui_px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(header_title),
                    )
                    .when(summary.is_api, |el| {
                        el.child(star_with_tooltip((prefix, 200_usize), 11., t))
                    }),
            )
            .when(!is_choose, |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(status_color(summary, t))
                        .child(summary.status_label),
                )
            });

        let body = if show_builtin {
            let bview = builtin_view.expect("builtin_view populated for BuiltIn endpoint");
            render_builtin_local_setup(self, &bview, host, t, cx)
        } else if kind == ProviderKind::Local {
            self.render_local_setup(host, local_inputs, t, cx)
        } else if kind.uses_api_key() {
            self.render_api_key_setup(host, kind, key_input, confirm_remove_key, t, cx)
        } else {
            self.render_cli_setup(host, kind, confirm_sign_out == Some(kind), t, cx)
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .child(header)
            .child(divider(t))
            .child(
                div()
                    .h(px(SETUP_BODY_H))
                    .w_full()
                    .pt(px(16.))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_api_key_setup(
        &self,
        host: ProviderCardHost,
        kind: ProviderKind,
        key_input: &Entity<InputState>,
        confirm_remove: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = provider_name(kind);
        let is_openrouter = kind == ProviderKind::OpenRouter;
        let conn = self.accounts.connection(kind);
        let store_name = locus_ai::SECRET_STORE_NAME;
        let credit_line = is_openrouter
            .then(|| {
                conn.connected()
                    .and_then(|acct| format_openrouter_credit(acct.credit))
            })
            .flatten();
        let key_label = is_openrouter
            .then(|| conn.connected().and_then(|acct| acct.detail.clone()))
            .flatten();
        let env_var = if is_openrouter {
            Some("OPENROUTER_API_KEY")
        } else {
            self.accounts
                .api_keys
                .get(&kind)
                .and_then(|acct| acct.env_var)
        };

        match conn {
            ProviderConnection::Connected(acct)
                if acct.source == CredentialSource::Environment =>
            {
                let env_label = env_var
                    .map(|v| format!("Using {v}"))
                    .unwrap_or_else(|| "Using environment variable".into());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(13.))
                            .text_color(t.text)
                            .child(env_label),
                    )
                    .when_some(credit_line, |el, (line, exhausted)| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(crate::ui::ui_px(12.5))
                                .text_color(if exhausted { t.amber } else { t.text_secondary })
                                .child(line)
                                .when(exhausted, |el| {
                                    el.child(
                                        button("or-add-credits", "Add credits", ButtonKind::Quiet, t)
                                            .h(px(26.))
                                            .on_click(|_, _, cx| {
                                                cx.open_url(OPENROUTER_CREDITS_URL);
                                            }),
                                    )
                                }),
                        )
                    })
                    .into_any_element()
            }
            ProviderConnection::Connected(_) => {
                if confirm_remove {
                    return div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(13.))
                                .text_color(t.text)
                                .child(format!("Remove the saved {name} key from {store_name}?")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    button("key-remove-cancel", "Cancel", ButtonKind::Quiet, t)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            set_confirm_remove_key(this, host, false, cx);
                                        })),
                                )
                                .child(
                                    button(
                                        "key-remove-confirm",
                                        "Remove key",
                                        ButtonKind::Destructive,
                                        t,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        set_confirm_remove_key(this, host, false, cx);
                                        this.remove_api_key(kind, cx);
                                    })),
                                ),
                        )
                        .into_any_element();
                }

                let exhausted = credit_line.as_ref().is_some_and(|(_, ex)| *ex);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(13.))
                                    .text_color(t.text)
                                    .child(match key_label {
                                        Some(label) => format!("Connected using key “{label}”."),
                                        None => format!("Key saved in {store_name}."),
                                    }),
                            )
                            .when_some(credit_line, |el, (line, is_ex)| {
                                el.child(
                                    div()
                                        .text_size(crate::ui::ui_px(12.5))
                                        .text_color(if is_ex { t.amber } else { t.text_secondary })
                                        .child(line),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(exhausted, |el| {
                                el.child(
                                    button(
                                        "or-add-credits",
                                        "Add credits",
                                        ButtonKind::Secondary,
                                        t,
                                    )
                                    .on_click(|_, _, cx| cx.open_url(OPENROUTER_CREDITS_URL)),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                button("key-remove", "Remove key", ButtonKind::Quiet, t)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        set_confirm_remove_key(this, host, true, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            ProviderConnection::SigningIn if is_openrouter => {
                let has_url = matches!(
                    &self.accounts.openrouter_flow,
                    OpenRouterAuthFlow::Browser { url, .. } if !url.is_empty()
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(13.))
                            .text_color(t.text)
                            .child("Finish signing in in your browser…"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(has_url, |el| {
                                el.child(
                                    button("or-copy-link", "Copy link", ButtonKind::Secondary, t)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.copy_openrouter_oauth_url(cx);
                                        })),
                                )
                            })
                            .child(
                                button("or-cancel", "Cancel", ButtonKind::Quiet, t).on_click(
                                    cx.listener(|this, _, _, cx| this.cancel_openrouter_flow(cx)),
                                ),
                            ),
                    )
                    .into_any_element()
            }
            ProviderConnection::Verifying => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(13.))
                        .text_color(t.text)
                        .child("Verifying key…"),
                )
                .child(
                    div().flex().child(
                        button("key-cancel-verify", "Cancel", ButtonKind::Quiet, t).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.cancel_api_key_flow(kind, cx);
                            }),
                        ),
                    ),
                )
                .into_any_element(),
            ProviderConnection::NeedsSignIn
            | ProviderConnection::Failed(_)
            | ProviderConnection::Checking
            | ProviderConnection::NeedsInstall
            | ProviderConnection::Installing
            | ProviderConnection::SigningIn => {
                let err_msg = match &conn {
                    ProviderConnection::Failed(msg) => Some(msg.clone()),
                    _ => self.accounts.api_keys.get(&kind).and_then(|acct| match &acct.flow {
                        ApiKeyFlow::Failed(err) => Some(err.to_string()),
                        _ => None,
                    }),
                };
                let typed = !key_input.read(cx).value().trim().is_empty();
                let key_input_for_save = key_input.clone();
                let keys_url = api_key_url(kind);
                let save_btn = button(
                    "key-save",
                    "Save key",
                    if is_openrouter {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    },
                    t,
                )
                .h(px(30.))
                .when(!typed, |b| b.opacity(0.45))
                .when(typed, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        this.verify_and_save_api_key(kind, key_input_for_save.clone(), window, cx);
                    }))
                });

                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(is_openrouter, |el| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(12.5))
                                .line_height(crate::ui::ui_px(17.))
                                .text_color(t.text_secondary)
                                .child("Pay-as-you-go access to Claude, GPT, and Gemini."),
                        )
                        .child(
                            button(
                                "or-sign-in",
                                "Sign in with OpenRouter",
                                ButtonKind::Primary,
                                t,
                            )
                            .w_full()
                            .h(px(32.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_openrouter_oauth(cx);
                            })),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(text_field(key_input, t).flex_1().min_w_0())
                            .child(if typed || !is_openrouter {
                                save_btn.into_any_element()
                            } else {
                                button("key-get", "Get a key", ButtonKind::Secondary, t)
                                    .h(px(30.))
                                    .on_click(move |_, _, cx| cx.open_url(keys_url))
                                    .into_any_element()
                            }),
                    )
                    .when_some(err_msg, |el, msg| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .line_height(crate::ui::ui_px(16.))
                                .text_color(t.red)
                                .truncate()
                                .child(msg),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_muted)
                                    .truncate()
                                    .child(format!("Stored in {store_name}.")),
                            )
                            .child(
                                div()
                                    .id("key-get-link")
                                    .flex_shrink_0()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_secondary)
                                    .cursor_pointer()
                                    .hover(move |s| s.text_color(t.text))
                                    .on_click(move |_, _, cx| cx.open_url(keys_url))
                                    .child("Get a key"),
                            ),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_cli_setup(
        &self,
        host: ProviderCardHost,
        kind: ProviderKind,
        confirm_sign_out: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = provider_name(kind);
        let conn = self.accounts.connection(kind);
        let command = provider_install_command(kind).unwrap_or("");
        let guide_url = provider_install_guide_url(kind);

        let command_box = || {
            let cmd = command;
            div()
                .h(px(30.))
                .w_full()
                .pl(px(10.))
                .pr(px(4.))
                .rounded(px(8.))
                .bg(t.hover_fill)
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(crate::ui::ui_px(11.5))
                        .text_color(t.text)
                        .child(cmd),
                )
                .child(
                    div()
                        .id("prov-copy-cmd")
                        .size(px(22.))
                        .flex_shrink_0()
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(t.selected_fill))
                        .tooltip(tooltip("Copy command"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd.to_string()));
                            this.notice("Command copied", cx);
                        }))
                        .child(icon(IconName::Copy, 13., t.text_secondary)),
                )
        };

        let check_again = |cx: &mut Context<Self>| {
            button("prov-check-again", "Check again", ButtonKind::Quiet, t).on_click(cx.listener(
                |this, _, _, cx| {
                    this.cancel_provider_login(cx);
                    this.refresh_provider_auth(cx);
                    this.refresh_provider_models(cx);
                    this.refresh_local_server(cx);
                    this.refresh_quotas(cx);
                },
            ))
        };

        match conn {
            ProviderConnection::Checking => div()
                .text_size(crate::ui::ui_px(13.))
                .text_color(t.text_secondary)
                .child(format!("Checking {name}…"))
                .into_any_element(),
            ProviderConnection::NeedsInstall => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(12.5))
                        .line_height(crate::ui::ui_px(18.))
                        .text_color(t.text_secondary)
                        .child(format!(
                            "The {name} helper connects Locus to your existing subscription with no separate API bill."
                        )),
                )
                .child(command_box())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            button(
                                "prov-install",
                                install_button_label(kind),
                                ButtonKind::Primary,
                                t,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_provider_install(kind, cx);
                            })),
                        )
                        .child(
                            button("prov-install-guide", "Install guide", ButtonKind::Quiet, t)
                                .child(icon(IconName::ExternalLink, 12., t.text_secondary))
                                .on_click(move |_, _, cx| cx.open_url(guide_url)),
                        )
                        .child(div().flex_1())
                        .child(check_again(cx)),
                )
                .into_any_element(),
            ProviderConnection::Installing => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(13.))
                        .text_color(t.text)
                        .child(format!("Installing {name}…")),
                )
                .child(
                    div().flex().child(
                        button("prov-cancel-install", "Cancel", ButtonKind::Quiet, t)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_provider_install(cx))),
                    ),
                )
                .into_any_element(),
            ProviderConnection::NeedsSignIn => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(12.5))
                        .line_height(crate::ui::ui_px(18.))
                        .text_color(t.text_secondary)
                        .child(format!(
                            "Sign in with your existing {name} account to use it in Locus."
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            button("prov-sign-in", "Sign in", ButtonKind::Primary, t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.start_provider_login(kind, cx);
                                }),
                            ),
                        )
                        .child(check_again(cx)),
                )
                .into_any_element(),
            ProviderConnection::SigningIn => div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(13.))
                        .text_color(t.text)
                        .child("Finish signing in in your browser…"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(self.accounts.login_url.is_some(), |el| {
                            el.child(
                                button("prov-copy-link", "Copy link", ButtonKind::Secondary, t)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_provider_login_url(cx);
                                    })),
                            )
                        })
                        .child(
                            button("prov-cancel-login", "Cancel", ButtonKind::Quiet, t).on_click(
                                cx.listener(|this, _, _, cx| this.cancel_provider_login(cx)),
                            ),
                        ),
                )
                .into_any_element(),
            ProviderConnection::Connected(acct) => {
                if confirm_sign_out {
                    return div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(13.))
                                .text_color(t.text)
                                .child(format!("Signs out of {name} for all apps on this Mac.")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    button("prov-signout-cancel", "Cancel", ButtonKind::Quiet, t)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            set_confirm_sign_out(this, host, None, cx);
                                        })),
                                )
                                .child(
                                    button(
                                        "prov-signout-confirm",
                                        "Confirm",
                                        ButtonKind::Secondary,
                                        t,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        set_confirm_sign_out(this, host, None, cx);
                                        this.sign_out_provider(kind, cx);
                                    })),
                                ),
                        )
                        .into_any_element();
                }

                let format_plan = |raw: &str| {
                    let mut chars = raw.trim().chars();
                    match chars.next() {
                        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                        None => String::new(),
                    }
                };
                let detail = match (&acct.detail, acct.billing) {
                    (Some(d), ProviderBilling::Subscription) if !d.is_empty() => {
                        format!("Plan: {}", format_plan(d))
                    }
                    (Some(d), _) if d.contains('@') => format!("Account: {d}"),
                    (Some(d), _) if !d.is_empty() => d.clone(),
                    _ => format!("Connected via {name} CLI."),
                };
                let signing_out = self.accounts.signing_out == Some(kind);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(div().text_size(crate::ui::ui_px(13.)).text_color(t.text).child(detail))
                            .child(
                                button(
                                    "prov-sign-out",
                                    if signing_out {
                                        "Signing out…"
                                    } else {
                                        "Sign out"
                                    },
                                    ButtonKind::Secondary,
                                    t,
                                )
                                .when(!signing_out, |b| {
                                    b.on_click(cx.listener(move |this, _, _, cx| {
                                        set_confirm_sign_out(this, host, Some(kind), cx);
                                    }))
                                }),
                            ),
                    )
                    .when(acct.billing == ProviderBilling::Api, |el| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_secondary)
                                .child("Authenticated with an API key. Usage is billed separately."),
                        )
                    })
                    .into_any_element()
            }
            ProviderConnection::Failed(msg) => {
                let installed = match kind {
                    ProviderKind::Claude => self.accounts.claude.as_ref().is_some_and(|c| c.installed),
                    ProviderKind::Codex => self.accounts.codex.as_ref().is_some_and(|c| c.installed),
                    ProviderKind::Antigravity => self
                        .accounts
                        .antigravity
                        .as_ref()
                        .is_some_and(|c| c.installed),
                    ProviderKind::OpenRouter
                    | ProviderKind::AnthropicApi
                    | ProviderKind::OpenAiApi
                    | ProviderKind::GeminiApi
                    | ProviderKind::Local => true,
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.))
                            .line_height(crate::ui::ui_px(16.))
                            .text_color(t.red)
                            .child(msg),
                    )
                    .when(!installed, |el| el.child(command_box()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                button("prov-try-again", "Try again", ButtonKind::Primary, t)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if installed {
                                            this.start_provider_login(kind, cx);
                                        } else {
                                            this.start_provider_install(kind, cx);
                                        }
                                    })),
                            )
                            .child(check_again(cx)),
                    )
                    .into_any_element()
            }
            ProviderConnection::Verifying => div()
                .text_size(crate::ui::ui_px(13.))
                .text_color(t.text_secondary)
                .child("Checking…")
                .into_any_element(),
        }
    }

    fn render_local_setup(
        &self,
        host: ProviderCardHost,
        inputs: LocalSetupInputs<'_>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active_idx = match &self.settings.local_endpoint {
            LocalEndpointConfig::BuiltIn => None,
            LocalEndpointConfig::Ollama => Some(0),
            LocalEndpointConfig::LmStudio => Some(1),
            LocalEndpointConfig::Custom { .. } => Some(2),
        };
        let switcher = LocalEndpointSwitcher {
            host,
            active_idx,
            still: self.settings.disable_animations,
            t,
            app: cx.entity().clone(),
        };

        let cloud_name = cloud_screener_name(&self.settings, &self.accounts);
        let footer_left = match &self.settings.local_endpoint {
            LocalEndpointConfig::BuiltIn | LocalEndpointConfig::Ollama => {
                privacy_line(cloud_name)
            }
            LocalEndpointConfig::LmStudio | LocalEndpointConfig::Custom { .. } => cloud_name
                .map(|name| privacy_line(Some(name)))
                .unwrap_or_default(),
        };
        let footer_right = locus_core::builtin_local_supported().then(|| {
            div()
                .id("local-use-builtin")
                .h(px(SLOT_FOOTER_H - 2.0))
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.builtin.viewing_external = false;
                    if this.settings.local_endpoint != LocalEndpointConfig::BuiltIn {
                        this.set_local_endpoint(LocalEndpointConfig::BuiltIn, cx);
                    } else {
                        cx.notify();
                    }
                }))
                .child("Use built-in model")
                .into_any_element()
        });

        let model_status =
            |server: &str, empty_hint: &'static str, not_running_hint: &'static str| {
                match &self.accounts.local {
                    LocalServerState::Unchecked | LocalServerState::Checking => {
                        (format!("Checking {server}…"), t.text_muted)
                    }
                    LocalServerState::NotRunning => (not_running_hint.to_string(), t.text_secondary),
                    LocalServerState::NoModels => (empty_hint.to_string(), t.amber),
                    LocalServerState::Ready { models } => {
                        let count = models.len();
                        let word = if count == 1 { "model" } else { "models" };
                        (format!("{count} {word} ready"), t.green)
                    }
                    LocalServerState::Failed(msg) => (msg.clone(), t.red),
                }
            };

        let detail = match &self.settings.local_endpoint {
            LocalEndpointConfig::BuiltIn => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(12.5))
                                .line_height(crate::ui::ui_px(17.))
                                .text_color(t.text_secondary)
                                .child("Use Ollama, LM Studio, or another local server."),
                        )
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(12.5))
                                .line_height(crate::ui::ui_px(17.))
                                .text_color(t.text_muted)
                                .truncate()
                                .child("Select a server above to switch from the built-in model."),
                        ),
                )
                .into_any_element(),
            LocalEndpointConfig::Ollama => {
                let (status_text, status_color) = model_status(
                    "Ollama",
                    "Pull a model in Ollama to start screening.",
                    "Start Ollama and pull a model.",
                );
                let subtitle = if cloud_name.is_some() {
                    "Runs on this Mac."
                } else {
                    "Runs on this Mac. Papers never leave your computer."
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.5))
                                    .line_height(crate::ui::ui_px(17.))
                                    .text_color(t.text_secondary)
                                    .child(subtitle),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.5))
                                    .line_height(crate::ui::ui_px(17.))
                                    .text_color(status_color)
                                    .truncate()
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div().flex().items_center().child(
                            button("local-check-again", "Check again", ButtonKind::Secondary, t)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_local_server(cx);
                                })),
                        ),
                    )
                    .into_any_element()
            }
            LocalEndpointConfig::LmStudio => {
                let (status_text, status_color) = model_status(
                    "LM Studio",
                    "Load a model in LM Studio to start screening.",
                    "Start LM Studio's local server and load a model.",
                );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("local-lmstudio-subtitle")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(crate::ui::ui_px(12.5))
                                    .line_height(crate::ui::ui_px(17.))
                                    .text_color(t.text_secondary)
                                    .tooltip(tooltip_always(
                                        "LM Studio's LM Link can forward requests to another machine.",
                                    ))
                                    .child("Local server (http://127.0.0.1:1234).")
                                    .child(icon(IconName::Info, 12., t.text_muted)),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.5))
                                    .line_height(crate::ui::ui_px(17.))
                                    .text_color(status_color)
                                    .truncate()
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div().flex().items_center().child(
                            button("local-check-again", "Check again", ButtonKind::Secondary, t)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_local_server(cx);
                                })),
                        ),
                    )
                    .into_any_element()
            }
            LocalEndpointConfig::Custom { .. } => {
                let url_for_save = inputs.url.clone();
                let ctx_for_save = inputs.ctx.clone();
                let (status_text, status_color) = if let Some(err) = inputs.error {
                    (err.to_string(), t.red)
                } else {
                    model_status(
                        "server",
                        "No models returned by this server.",
                        "Enter a loopback URL and test the connection.",
                    )
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(text_field(inputs.url, t).flex_1().min_w_0())
                            .child(text_field(inputs.ctx, t).w(px(136.))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(status_color)
                                    .child(status_text),
                            )
                            .child(
                                button("local-test-save", "Test & save", ButtonKind::Primary, t)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        save_custom_local_endpoint(
                                            this,
                                            host,
                                            &url_for_save,
                                            &ctx_for_save,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().child(switcher))
            .child(detail)
            .child(render_card_footer(footer_left, footer_right, t))
            .into_any_element()
    }
}

#[derive(IntoElement)]
struct LocalEndpointSwitcher {
    host: ProviderCardHost,
    active_idx: Option<usize>,
    still: bool,
    t: Palette,
    app: Entity<LocusApp>,
}

impl RenderOnce for LocalEndpointSwitcher {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        const SEG_W: f32 = 76.0;
        const TRACK_PAD: f32 = 2.0;
        const OPTIONS: [(&str, &str, usize); 3] = [
            ("local-ep-ollama", "Ollama", 0),
            ("local-ep-lmstudio", "LM Studio", 1),
            ("local-ep-custom", "Custom", 2),
        ];
        let t = self.t;
        let pill = self.active_idx.map(|idx| {
            let target_x = TRACK_PAD + idx.min(2) as f32 * SEG_W;
            let spring = SpringConfig::new(520.0, 36.0, 1.0);
            let pill_bg = if t.is_dark {
                t.island_btn_hover
            } else {
                t.card_bg
            };
            if self.still {
                div()
                    .absolute()
                    .top(px(TRACK_PAD))
                    .left(px(target_x))
                    .w(px(SEG_W))
                    .h(px(24.))
                    .rounded(px(6.))
                    .bg(pill_bg)
                    .shadow(vec![t.card_shadow()])
                    .into_any_element()
            } else {
                div()
                    .absolute()
                    .top(px(TRACK_PAD))
                    .w(px(SEG_W))
                    .h(px(24.))
                    .rounded(px(6.))
                    .bg(pill_bg)
                    .shadow(vec![t.card_shadow()])
                    .with_spring(
                        "local-endpoint-pill-x",
                        SpringAnimation::new(spring).to(target_x),
                        |el, x| el.left(px(x)),
                    )
                    .into_any_element()
            }
        });

        let host = self.host;
        let buttons = OPTIONS.into_iter().map(|(id, label, idx)| {
            let active = self.active_idx == Some(idx);
            let app = self.app.clone();
            div()
                .id(id)
                .w(px(SEG_W))
                .h(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(crate::ui::ui_px(12.))
                .text_color(if active { t.text } else { t.text_secondary })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.text_color(t.text)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    app.update(cx, |this, cx| {
                        set_local_error(this, host, None, cx);
                        match idx {
                            0 => this.set_local_endpoint(LocalEndpointConfig::Ollama, cx),
                            1 => this.set_local_endpoint(LocalEndpointConfig::LmStudio, cx),
                            _ => {
                                let (url, existing_ctx) = match &this.settings.local_endpoint {
                                    LocalEndpointConfig::Custom {
                                        base_url,
                                        context_tokens,
                                    } => (base_url.clone(), *context_tokens),
                                    _ => (DEFAULT_CUSTOM_LOCAL_URL.to_string(), None),
                                };
                                let ctx_val = existing_ctx
                                    .map(|n| n.to_string())
                                    .unwrap_or_default();
                                let (url_entity, ctx_entity) = match host {
                                    ProviderCardHost::Onboarding => {
                                        let Some(ob) = &this.onboarding else {
                                            return;
                                        };
                                        (ob.local_url.clone(), ob.local_ctx.clone())
                                    }
                                    ProviderCardHost::Settings => {
                                        let ActiveModal::Settings(form) = &this.modal else {
                                            return;
                                        };
                                        (form.local_url.clone(), form.local_ctx.clone())
                                    }
                                };
                                if url_entity.read(cx).value().trim().is_empty() {
                                    url_entity
                                        .update(cx, |i, cx| i.set_value(url.clone(), window, cx));
                                }
                                if ctx_entity.read(cx).value().trim().is_empty()
                                    && !ctx_val.is_empty()
                                {
                                    ctx_entity.update(cx, |i, cx| i.set_value(ctx_val, window, cx));
                                }
                                if matches!(
                                    this.settings.local_endpoint,
                                    LocalEndpointConfig::Custom { .. }
                                ) {
                                    return;
                                }
                                this.set_local_endpoint(
                                    LocalEndpointConfig::Custom {
                                        base_url: url,
                                        context_tokens: existing_ctx,
                                    },
                                    cx,
                                );
                            }
                        }
                    });
                })
                .child(label)
        });

        div()
            .relative()
            .w(px(TRACK_PAD * 2.0 + SEG_W * 3.0))
            .h(px(28.))
            .p(px(TRACK_PAD))
            .rounded(px(8.))
            .bg(t.hover_fill)
            .flex()
            .items_center()
            .children(pill)
            .children(buttons)
    }
}
