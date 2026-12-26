//! Two-pane Locus Settings dialog: General, Appearance, Providers, and Hotkeys.

use std::path::Path;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, AppContext, Context, Corners, Entity, Focusable, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, PathPromptOptions, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, anchored, deferred, div, px,
    relative,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::slider::{SliderEvent, SliderState};
use gpui_kit_assets::IconName;
use locus_ai::{ProviderBilling, ProviderKind, QuotaState, UsageWindow};
use locus_core::{
    AppSettings, AppearanceSettings, AutoFormatMode, LocalEndpointConfig, LocusStore, ScreenerSlot,
    ThemePreference, UsageTotals,
};

use super::section;
use crate::ai_bridge::{
    OnboardingProviderView, dual_conflict, dual_conflict_message, model_display_label,
    models_for_provider, parse_provider, provider_display_name, provider_id, provider_name,
    suggest_secondary, supported_efforts_for, use_model,
};
use crate::app::{LocusApp, MAX_DENSITY};
use crate::appearance_ui::{
    ColorPickerControl, ColorTarget, FontPickerControl, render_percent_slider,
};
use crate::cli::RightTab;
use crate::color::{ACCENT_PRESETS, SURFACE_PRESETS};
use crate::commands::{COMMANDS, CommandGroup, matches_query};
use crate::library_folder::display_folder_path;
use crate::provider_card::{
    ProviderCardHost, format_openrouter_credit, save_custom_local_endpoint,
};
use crate::provider_limits::{
    DEFAULT_CUSTOM_LOCAL_URL, LimitTone, active_windows, expected_remaining_percent,
    format_reset_countdown, format_snapshot_age, limit_tone, now_epoch_secs, remaining_percent,
    title_case_plan, window_kind_label,
};
use crate::session::start_of_today_ms;
use crate::theme::{Palette, install_custom_font};
use crate::ui::{
    ButtonKind, button, icon, icon_button, menu_choice, popover, presence, segment, segments,
    switch, text_field, tooltip, tooltip_always,
};
use crate::updater::{self, UpdateState};

const MAX_CONCURRENCY: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    General,
    Appearance,
    Providers,
    Hotkeys,
}

impl SettingsPage {
    pub const ALL: [Self; 4] = [
        Self::General,
        Self::Appearance,
        Self::Providers,
        Self::Hotkeys,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Providers => "Providers",
            Self::Hotkeys => "Hotkeys",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::General => IconName::Settings,
            Self::Appearance => IconName::Sun,
            Self::Providers => IconName::Users,
            Self::Hotkeys => IconName::Keyboard,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsMenu {
    RightTab,
    PaperRows,
    AutoFormat,
    SurfacePicker,
    AccentPicker,
    Font,
    PrimaryProvider,
    PrimaryModel,
    SecondaryProvider,
    SecondaryModel,
}

/// Page-scoped snapshot for Undo after `Restore defaults` so unrelated settings are never clobbered.
#[derive(Clone, Debug)]
pub enum SettingsResetUndo {
    General {
        show_tooltips: bool,
        disable_animations: bool,
        rename_managed_pdfs: bool,
        auto_format_pdfs: AutoFormatMode,
        remember_right_tab: bool,
        default_right_tab: String,
        row_density: u8,
        auto_ocr_scanned: bool,
        send_table_figure_images: bool,
    },
    Appearance {
        theme_mode: ThemePreference,
        appearance: AppearanceSettings,
    },
    Providers {
        primary_model: Option<String>,
        secondary_model: Option<String>,
        openrouter_model: Option<String>,
        reasoning_effort: Option<String>,
        secondary_reasoning_effort: Option<String>,
        max_concurrency: u32,
    },
}

pub struct SettingsForm {
    pub page: SettingsPage,
    pub providers_subpage: super::ProvidersSubpage,
    pub local_models_ui: super::local_models::LocalModelsSubpageState,
    pub search: Entity<InputState>,
    pub open_menu: Option<SettingsMenu>,
    pub surface_picker: ColorPickerControl,
    pub accent_picker: ColorPickerControl,
    pub font_picker: FontPickerControl,
    pub glass_slider: Entity<SliderState>,
    pub grain_slider: Entity<SliderState>,
    pub primary_model: Entity<InputState>,
    pub secondary_model: Entity<InputState>,
    pub openrouter_key: Entity<InputState>,
    pub local_url: Entity<InputState>,
    pub local_ctx: Entity<InputState>,
    pub local_error: Option<String>,
    pub cost_limit: Entity<InputState>,
    pub token_limit: Entity<InputState>,
    pub confirm_remove_key: bool,
    pub confirm_sign_out: Option<ProviderKind>,
    pub used_today: UsageTotals,
    pub used_session: UsageTotals,
    _subscriptions: Vec<Subscription>,
}

fn row_density_label(density: u8) -> &'static str {
    if density <= 1 {
        "Standard"
    } else {
        "Compact"
    }
}

fn right_tab_launch_label(settings: &AppSettings) -> &'static str {
    if settings.remember_right_tab {
        return "Last used";
    }
    match RightTab::parse(&settings.default_right_tab).unwrap_or(RightTab::Chat) {
        RightTab::Chat => "Chat",
        RightTab::Criteria => "Criteria",
        RightTab::Flags => "Flags",
    }
}

impl SettingsForm {
    pub fn retire(&mut self) {
        self._subscriptions.clear();
        self.surface_picker.retire();
        self.accent_picker.retire();
        self.open_menu = None;
        self.local_models_ui.idle_menu_open = false;
    }

    pub fn new(
        page: SettingsPage,
        settings: &AppSettings,
        store: &LocusStore,
        session_start_ms: i64,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> Self {
        let surface_picker = ColorPickerControl::new(
            ColorTarget::Surface,
            settings.appearance.surface.as_deref(),
            window,
            cx,
        );
        let accent_picker = ColorPickerControl::new(
            ColorTarget::Accent,
            settings.appearance.accent.as_deref(),
            window,
            cx,
        );
        let font_picker = FontPickerControl::new(window, cx);
        let glass_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(f32::from(settings.appearance.translucency.min(100)))
        });
        let grain_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(f32::from(settings.appearance.grain.min(100)))
        });

        let mut input = |value: String, hint: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(value)
            })
        };
        let search = input(String::new(), "Search settings");

        let primary_val = if settings.primary_provider == "openrouter" {
            settings.openrouter_model.clone().unwrap_or_default()
        } else {
            settings.primary_model.clone().unwrap_or_default()
        };
        let primary_model = input(primary_val, "Custom model slug");
        let secondary_model = input(
            settings.secondary_model.clone().unwrap_or_default(),
            "Custom model slug",
        );
        let cost_limit = input(
            settings
                .daily_cost_limit_usd
                .map(|v| format!("{v:.2}"))
                .unwrap_or_default(),
            "No limit",
        );
        let token_limit = input(
            settings
                .session_token_limit
                .map(|v| v.to_string())
                .unwrap_or_default(),
            "No limit",
        );
        let (initial_local_url, initial_local_ctx) = match &settings.local_endpoint {
            LocalEndpointConfig::Custom {
                base_url,
                context_tokens,
            } => (
                base_url.clone(),
                context_tokens.map(|n| n.to_string()).unwrap_or_default(),
            ),
            _ => (DEFAULT_CUSTOM_LOCAL_URL.to_string(), String::new()),
        };
        let local_url = input(initial_local_url, DEFAULT_CUSTOM_LOCAL_URL);
        let local_ctx = input(initial_local_ctx, "Context tokens");
        let openrouter_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("sk-or-v1-...")
                .masked(true)
        });
        let local_url_for_ctx = local_url.clone();
        let local_ctx_for_url = local_ctx.clone();
        let app = cx.weak_entity();
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key != "escape" {
                return;
            }
            let handled = app.update(cx, |this, cx| {
                this.handle_local_models_escape(window, cx)
            });
            if handled.unwrap_or(false) {
                cx.stop_propagation();
            }
        });

        let subscriptions = vec![
            escape,
            cx.subscribe_in(&search, window, |_, _, event, _, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&glass_slider, window, |this, _, event, window, cx| {
                let (val, persist) = match event {
                    SliderEvent::Change(v) => (v.end().round().clamp(0.0, 100.0) as u8, false),
                    SliderEvent::Release(v) => (v.end().round().clamp(0.0, 100.0) as u8, true),
                };
                this.settings.appearance.translucency = val;
                if persist {
                    this.persist_settings(cx);
                }
                this.apply_theme(window, cx);
            }),
            cx.subscribe_in(&grain_slider, window, |this, _, event, window, cx| {
                let (val, persist) = match event {
                    SliderEvent::Change(v) => (v.end().round().clamp(0.0, 100.0) as u8, false),
                    SliderEvent::Release(v) => (v.end().round().clamp(0.0, 100.0) as u8, true),
                };
                this.settings.appearance.grain = val;
                if persist {
                    this.persist_settings(cx);
                }
                this.apply_theme(window, cx);
            }),
            cx.subscribe_in(
                &openrouter_key,
                window,
                |this, input, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let input = input.clone();
                        if let OnboardingProviderView::Setup(kind) = this.settings_provider_view
                            && kind.uses_api_key()
                        {
                            this.verify_and_save_api_key(kind, input, window, cx);
                        } else {
                            this.verify_and_save_openrouter_key(input, window, cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe_in(&local_url, window, move |this, input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let url = input.clone();
                    let ctx = local_ctx_for_url.clone();
                    save_custom_local_endpoint(
                        this,
                        ProviderCardHost::Settings,
                        &url,
                        &ctx,
                        window,
                        cx,
                    );
                } else if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&local_ctx, window, move |this, input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let url = local_url_for_ctx.clone();
                    let ctx = input.clone();
                    save_custom_local_endpoint(
                        this,
                        ProviderCardHost::Settings,
                        &url,
                        &ctx,
                        window,
                        cx,
                    );
                } else if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&primary_model, window, |this, input, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let value = input.read(cx).value().to_string();
                    this.mark_provider_chosen();
                    this.update_settings(
                        |s| {
                            let kind =
                                parse_provider(&s.primary_provider).unwrap_or(ProviderKind::Claude);
                            use_model(s, ScreenerSlot::Primary, kind, model(&value).as_deref());
                        },
                        cx,
                    );
                }
            }),
            cx.subscribe_in(&secondary_model, window, |this, input, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let value = input.read(cx).value().to_string();
                    this.update_settings(|s| s.secondary_model = model(&value), cx);
                }
            }),
            // Commit spending/token limits on Enter or Blur only, never clearing an active limit
            // mid-edit while the user backspaces a number to type a replacement.
            cx.subscribe_in(&cost_limit, window, |this, input, event, window, cx| {
                match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        let raw = input.read(cx).value().to_string();
                        if let Ok(limit) = parse_cost(&raw) {
                            this.update_settings(|s| s.daily_cost_limit_usd = limit, cx);
                        } else if let Some(existing) = this.settings.daily_cost_limit_usd {
                            // Keep existing protection intact; leave draft so inline error is visible.
                            let _ = (existing, window);
                            cx.notify();
                        }
                    }
                    _ => {}
                }
            }),
            cx.subscribe_in(
                &token_limit,
                window,
                |this, input, event, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        let raw = input.read(cx).value().to_string();
                        if let Ok(limit) = parse_tokens(&raw) {
                            this.update_settings(|s| s.session_token_limit = limit, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    _ => {}
                },
            ),
        ];

        Self {
            page,
            providers_subpage: super::ProvidersSubpage::Main,
            local_models_ui: super::local_models::LocalModelsSubpageState::default(),
            search,
            open_menu: None,
            surface_picker,
            accent_picker,
            font_picker,
            glass_slider,
            grain_slider,
            primary_model,
            secondary_model,
            openrouter_key,
            local_url,
            local_ctx,
            local_error: None,
            cost_limit,
            token_limit,
            confirm_remove_key: false,
            confirm_sign_out: None,
            used_today: store
                .summarize_usage(Some(start_of_today_ms()))
                .unwrap_or_default()
                .totals,
            used_session: store
                .summarize_usage(Some(session_start_ms))
                .unwrap_or_default()
                .totals,
            _subscriptions: subscriptions,
        }
    }

    pub fn is_typing_in_modal(&self, window: &Window, cx: &Context<LocusApp>) -> bool {
        [
            &self.search,
            &self.surface_picker.hex_input,
            &self.accent_picker.hex_input,
            &self.font_picker.search,
            &self.primary_model,
            &self.secondary_model,
            &self.openrouter_key,
            &self.local_url,
            &self.local_ctx,
            &self.cost_limit,
            &self.token_limit,
        ]
        .iter()
        .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    pub fn sync_appearance_controls(
        &self,
        appearance: &AppearanceSettings,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) {
        self.surface_picker
            .sync_from_hex(appearance.surface.as_deref(), window, cx);
        self.accent_picker
            .sync_from_hex(appearance.accent.as_deref(), window, cx);
        self.glass_slider.update(cx, |st, cx| {
            st.set_value(f32::from(appearance.translucency.min(100)), window, cx)
        });
        self.grain_slider.update(cx, |st, cx| {
            st.set_value(f32::from(appearance.grain.min(100)), window, cx)
        });
    }
}

fn model(typed: &str) -> Option<String> {
    let typed = typed.trim();
    (!typed.is_empty()).then(|| typed.to_string())
}

fn number(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| !matches!(c, ',' | '$' | ' ' | '_'))
        .collect()
}

/// `Ok(None)` means no limit.
fn parse_cost(typed: &str) -> Result<Option<f64>, ()> {
    match number(typed).as_str() {
        "" => Ok(None),
        n => match n.parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0.0 => Ok(Some(v)),
            _ => Err(()),
        },
    }
}

fn parse_tokens(typed: &str) -> Result<Option<u64>, ()> {
    match number(typed).as_str() {
        "" => Ok(None),
        n => match n.parse::<u64>() {
            Ok(v) if v > 0 => Ok(Some(v)),
            _ => Err(()),
        },
    }
}

fn with_commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn describe_usage(used: &UsageTotals) -> String {
    let tokens = with_commas(used.total_tokens());
    if used.cost_usd > 0.0 {
        format!("${:.2}, {tokens} tokens", used.cost_usd)
    } else {
        format!("{tokens} tokens")
    }
}

pub(super) fn group_tray(t: Palette, rows: Vec<AnyElement>) -> gpui::Div {
    let len = rows.len();
    div()
        .rounded(px(11.))
        .bg(t.card_bg)
        .flex()
        .flex_col()
        .children(rows.into_iter().enumerate().map(|(i, row)| {
            div()
                .px(px(14.))
                .child(row)
                .when(i + 1 < len, |el| el.child(div().h(px(1.)).bg(t.hover_fill)))
        }))
}

pub(super) fn setting_row(label: impl Into<SharedString>, control: impl IntoElement) -> AnyElement {
    div()
        .min_h(px(44.))
        .py(px(6.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .text_size(px(13.))
        .child(div().flex_shrink_0().child(label.into()))
        .child(control)
        .into_any_element()
}

/// Full-row clickable switch row so clicking anywhere on the row toggles the setting.
fn switch_setting_row(
    id: &'static str,
    label: &'static str,
    on: bool,
    tip: &'static str,
    on_toggle: impl Fn(&mut LocusApp, &mut Window, &mut Context<LocusApp>) + 'static,
    t: Palette,
    cx: &mut Context<LocusApp>,
) -> AnyElement {
    div()
        .id(id)
        .min_h(px(44.))
        .py(px(6.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .text_size(px(13.))
        .cursor_pointer()
        .tooltip(tooltip_always(tip))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, window, cx| {
            on_toggle(this, window, cx);
        }))
        .child(div().flex_shrink_0().child(label))
        .child(switch((id, 1u32), on, t))
        .into_any_element()
}

pub(super) fn dropdown_trigger(
    id: &'static str,
    value: impl Into<SharedString>,
    t: Palette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(30.))
        .max_w(px(210.))
        .px(px(11.))
        .rounded(px(8.))
        .bg(t.hover_fill)
        .hover(move |s| s.bg(t.selected_fill))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(t.text)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(div().min_w_0().truncate().child(value.into()))
        .child(icon(IconName::ChevronDown, 13., t.text_muted))
}

impl LocusApp {
    pub fn open_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_settings_page = page;
        self.settings_provider_view = OnboardingProviderView::List;
        self.project_menu_open = false;
        self.focus_handle.focus(window, cx);
        if page == SettingsPage::Providers {
            self.refresh_provider_auth(cx);
            self.refresh_local_server(cx);
            self.refresh_quotas(cx);
            if !self.accounts.models_loaded && !self.accounts.models_checking {
                self.refresh_provider_models(cx);
            }
        }
        self.modal = super::ActiveModal::Settings(SettingsForm::new(
            page,
            &self.settings,
            &self.store,
            self.session_start_ms,
            window,
            cx,
        ));
        cx.notify();
    }

    /// Open Settings -> Providers directly on a provider's setup view (used by Reconnect).
    pub fn open_provider_setup(
        &mut self,
        kind: ProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_page(SettingsPage::Providers, window, cx);
        let view = OnboardingProviderView::Setup(kind);
        self.settings_provider_view = view;
        crate::provider_card::clear_key_input_for_view(
            self,
            ProviderCardHost::Settings,
            view,
            window,
            cx,
        );
        cx.notify();
    }

    fn set_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_settings_destination(page, super::ProvidersSubpage::Main, window, cx);
    }

    fn set_settings_destination(
        &mut self,
        page: SettingsPage,
        subpage: super::ProvidersSubpage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_settings_page = page;
        if page != SettingsPage::Providers {
            self.settings_provider_view = OnboardingProviderView::List;
            crate::provider_card::clear_key_input_for_view(
                self,
                ProviderCardHost::Settings,
                OnboardingProviderView::List,
                window,
                cx,
            );
        }
        let target_subpage = if page == SettingsPage::Providers {
            subpage
        } else {
            super::ProvidersSubpage::Main
        };
        let search = if let super::ActiveModal::Settings(form) = &mut self.modal {
            form.page = page;
            form.providers_subpage = target_subpage;
            form.local_models_ui.reset();
            form.open_menu = None;
            form.confirm_remove_key = false;
            form.confirm_sign_out = None;
            Some(form.search.clone())
        } else {
            None
        };
        if let Some(search) = search
            && !search.read(cx).value().is_empty()
        {
            search.update(cx, |i, cx| i.set_value("", window, cx));
        }
        if page == SettingsPage::Providers {
            self.refresh_provider_auth(cx);
            self.refresh_local_server(cx);
            self.refresh_quotas(cx);
            if !self.accounts.models_loaded && !self.accounts.models_checking {
                self.refresh_provider_models(cx);
            }
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn handle_local_models_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let super::ActiveModal::Settings(form) = &mut self.modal else {
            return false;
        };
        if form.open_menu.is_some() || !form.search.read(cx).value().is_empty() {
            return false;
        }
        if form.page != SettingsPage::Providers
            || form.providers_subpage != super::ProvidersSubpage::Models
        {
            return false;
        }
        if !form.local_models_ui.handle_escape() {
            form.providers_subpage = super::ProvidersSubpage::Main;
            form.local_models_ui.reset();
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
        true
    }

    fn close_local_models_subpage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let super::ActiveModal::Settings(form) = &mut self.modal {
            form.providers_subpage = super::ProvidersSubpage::Main;
            form.local_models_ui.reset();
            form.open_menu = None;
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn toggle_settings_menu(
        &mut self,
        menu: SettingsMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut focus_font_search = None;
        if let super::ActiveModal::Settings(form) = &mut self.modal {
            let opening = form.open_menu != Some(menu);
            form.open_menu = opening.then_some(menu);
            if opening && menu == SettingsMenu::Font {
                form.font_picker.refresh_fonts(cx);
                focus_font_search = Some(form.font_picker.search.clone());
            }
        }
        if let Some(search) = focus_font_search {
            search.update(cx, |i, cx| {
                i.set_value("", window, cx);
                i.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn close_settings_menus(&mut self, cx: &mut Context<Self>) {
        if let super::ActiveModal::Settings(form) = &mut self.modal
            && (form.open_menu.is_some() || form.local_models_ui.idle_menu_open)
        {
            form.open_menu = None;
            form.local_models_ui.idle_menu_open = false;
            cx.notify();
        }
    }

    pub fn focus_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let super::ActiveModal::Settings(form) = &self.modal {
            let search = form.search.clone();
            search.update(cx, |i, cx| i.focus(window, cx));
            cx.notify();
        }
    }

    pub(crate) fn restore_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let undo = match page {
            SettingsPage::General => SettingsResetUndo::General {
                show_tooltips: self.settings.show_tooltips,
                disable_animations: self.settings.disable_animations,
                rename_managed_pdfs: self.settings.rename_managed_pdfs,
                auto_format_pdfs: self.settings.auto_format_pdfs,
                remember_right_tab: self.settings.remember_right_tab,
                default_right_tab: self.settings.default_right_tab.clone(),
                row_density: self.settings.row_density,
                auto_ocr_scanned: self.settings.auto_ocr_scanned,
                send_table_figure_images: self.settings.send_table_figure_images,
            },
            SettingsPage::Appearance => SettingsResetUndo::Appearance {
                theme_mode: self.settings.theme_mode,
                appearance: self.settings.appearance.clone(),
            },
            SettingsPage::Providers => SettingsResetUndo::Providers {
                primary_model: self.settings.primary_model.clone(),
                secondary_model: self.settings.secondary_model.clone(),
                openrouter_model: self.settings.openrouter_model.clone(),
                reasoning_effort: self.settings.reasoning_effort.clone(),
                secondary_reasoning_effort: self.settings.secondary_reasoning_effort.clone(),
                max_concurrency: self.settings.max_concurrency,
            },
            SettingsPage::Hotkeys => return,
        };
        let defaults = AppSettings::default();
        let mut next = self.settings.clone();
        match page {
            SettingsPage::General => {
                next.show_tooltips = defaults.show_tooltips;
                next.disable_animations = defaults.disable_animations;
                next.rename_managed_pdfs = defaults.rename_managed_pdfs;
                next.auto_format_pdfs = defaults.auto_format_pdfs;
                next.remember_right_tab = defaults.remember_right_tab;
                next.default_right_tab = defaults.default_right_tab.clone();
                next.row_density = defaults.row_density;
                next.auto_ocr_scanned = defaults.auto_ocr_scanned;
                next.send_table_figure_images = defaults.send_table_figure_images;
            }
            SettingsPage::Appearance => {
                next.theme_mode = defaults.theme_mode;
                next.appearance = AppearanceSettings::default();
            }
            SettingsPage::Providers => {
                // Preserves accounts, chosen screeners, and spending/token limits.
                next.primary_model = defaults.primary_model.clone();
                next.secondary_model = defaults.secondary_model.clone();
                next.openrouter_model = defaults.openrouter_model.clone();
                next.reasoning_effort = defaults.reasoning_effort.clone();
                next.secondary_reasoning_effort = defaults.secondary_reasoning_effort.clone();
                next.max_concurrency = defaults.max_concurrency;
            }
            SettingsPage::Hotkeys => {}
        }
        if self.saved(self.store.save_settings(&next), cx).is_none() {
            return;
        }
        self.settings = next;
        self.settings_undo_backup = Some(undo);
        cx.set_global(crate::ui::UiPrefs {
            show_tooltips: self.settings.show_tooltips,
        });
        self.row_density = self.settings.row_density.min(MAX_DENSITY);
        if page == SettingsPage::Appearance {
            self.theme_override = None;
        }
        self.apply_theme(window, cx);
        self.sync_settings_form_from_state(page, window, cx);
        self.notice_with(
            format!("{} defaults restored", page.label()),
            crate::app::NoticeAction::UndoSettingsReset,
            cx,
        );
    }

    fn sync_settings_form_from_state(
        &self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let super::ActiveModal::Settings(form) = &self.modal else {
            return;
        };
        if page == SettingsPage::Appearance {
            form.sync_appearance_controls(&self.settings.appearance, window, cx);
        } else if page == SettingsPage::Providers {
            let pm_val = if self.settings.primary_provider == "openrouter" {
                self.settings.openrouter_model.clone().unwrap_or_default()
            } else {
                self.settings.primary_model.clone().unwrap_or_default()
            };
            let sm_val = self.settings.secondary_model.clone().unwrap_or_default();
            form.primary_model
                .update(cx, |i, cx| i.set_value(pm_val, window, cx));
            form.secondary_model
                .update(cx, |i, cx| i.set_value(sm_val, window, cx));
        }
    }

    pub fn undo_settings_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(undo) = self.settings_undo_backup.take() else {
            return;
        };
        let mut next = self.settings.clone();
        let page = match undo {
            SettingsResetUndo::General {
                show_tooltips,
                disable_animations,
                rename_managed_pdfs,
                auto_format_pdfs,
                remember_right_tab,
                default_right_tab,
                row_density,
                auto_ocr_scanned,
                send_table_figure_images,
            } => {
                next.show_tooltips = show_tooltips;
                next.disable_animations = disable_animations;
                next.rename_managed_pdfs = rename_managed_pdfs;
                next.auto_format_pdfs = auto_format_pdfs;
                next.remember_right_tab = remember_right_tab;
                next.default_right_tab = default_right_tab;
                next.row_density = row_density;
                next.auto_ocr_scanned = auto_ocr_scanned;
                next.send_table_figure_images = send_table_figure_images;
                SettingsPage::General
            }
            SettingsResetUndo::Appearance {
                theme_mode,
                appearance,
            } => {
                next.theme_mode = theme_mode;
                next.appearance = appearance;
                SettingsPage::Appearance
            }
            SettingsResetUndo::Providers {
                primary_model,
                secondary_model,
                openrouter_model,
                reasoning_effort,
                secondary_reasoning_effort,
                max_concurrency,
            } => {
                next.primary_model = primary_model;
                next.secondary_model = secondary_model;
                next.openrouter_model = openrouter_model;
                next.reasoning_effort = reasoning_effort;
                next.secondary_reasoning_effort = secondary_reasoning_effort;
                next.max_concurrency = max_concurrency;
                SettingsPage::Providers
            }
        };
        if self.saved(self.store.save_settings(&next), cx).is_none() {
            return;
        }
        self.settings = next;
        cx.set_global(crate::ui::UiPrefs {
            show_tooltips: self.settings.show_tooltips,
        });
        self.row_density = self.settings.row_density.min(MAX_DENSITY);
        self.apply_theme(window, cx);
        self.sync_settings_form_from_state(page, window, cx);
        self.dismiss_notice(cx);
    }

    pub fn choose_custom_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a font file (.ttf or .otf)".into()),
        });
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = prompt.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = cx.update_window(window_handle, |_, window, cx| {
                let installed = install_custom_font(&path, cx);
                let _ = this.update(cx, |this, cx| match installed {
                    Ok((dest, family)) => {
                        if let super::ActiveModal::Settings(form) = &mut this.modal {
                            form.font_picker.refresh_fonts(cx);
                        }
                        if let Some(ob) = &mut this.onboarding {
                            ob.font_picker.refresh_fonts(cx);
                            ob.error_message = None;
                        }
                        this.update_settings(
                            |s| {
                                s.appearance.font_family = Some(family.clone());
                                s.appearance.custom_font_path = Some(dest.display().to_string());
                            },
                            cx,
                        );
                        this.apply_theme(window, cx);
                        this.notice(format!("Font changed to {family}"), cx);
                    }
                    Err(e) => {
                        if let Some(ob) = &mut this.onboarding {
                            ob.error_message = Some(e.clone());
                        }
                        this.notice(e, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn choose_provider(
        &mut self,
        slot: ScreenerSlot,
        kind: Option<ProviderKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = kind.map(|k| provider_id(k).to_string());
        let current = match slot {
            ScreenerSlot::Primary => Some(self.settings.primary_provider.clone()),
            ScreenerSlot::Secondary => self.settings.secondary_provider.clone(),
        };
        if chosen == current {
            return;
        }
        if matches!(slot, ScreenerSlot::Primary) {
            self.mark_provider_chosen();
        }
        self.update_settings(
            |s| match slot {
                ScreenerSlot::Primary => {
                    s.primary_provider = chosen.unwrap_or_default();
                    s.primary_model = None;
                }
                ScreenerSlot::Secondary => {
                    s.secondary_provider = chosen;
                    s.secondary_model = None;
                }
            },
            cx,
        );
        if let super::ActiveModal::Settings(form) = &self.modal {
            let input = match slot {
                ScreenerSlot::Primary => form.primary_model.clone(),
                ScreenerSlot::Secondary => form.secondary_model.clone(),
            };
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    pub(super) fn render_settings_modal(
        &self,
        form: &SettingsForm,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = form.search.read(cx).value().trim().to_string();
        let searching = !query.is_empty();
        // On Appearance, keep the backdrop visually transparent so the live app behind the modal
        // shows Mode, Surface, Accent, Liquid Glass, Grain, and Font changes immediately.
        let scrim_bg = if form.page == SettingsPage::Appearance && !searching {
            gpui::transparent_black()
        } else {
            t.scrim
        };

        let grain = |radii| {
            (t.grain_opacity > 0.001).then(|| {
                crate::theme::grain_layer_rounded(self.grain_image.clone(), t.grain_opacity, radii)
            })
        };
        let rail = div()
            .relative()
            .w(px(196.))
            .flex_shrink_0()
            .h_full()
            .rounded_tl(px(16.))
            .rounded_bl(px(16.))

            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(grain(Corners {
                top_left: px(16.),
                bottom_left: px(16.),
                ..Corners::default()
            }))
            .child(
                div()
                    .px(px(4.))
                    .pt(px(2.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(
                crate::ui::field(t)
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(6.))
                    .child(icon(IconName::Search, 13., t.text_muted))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&form.search)
                                .appearance(false)
                                .w_full()
                                .text_size(px(12.5)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(SettingsPage::ALL.map(|page| {
                        let active = !searching && form.page == page;
                        div()
                            .id(("settings-nav", page as usize))
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .bg(if active {
                                t.selected_fill
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(move |s| {
                                if active {
                                    s
                                } else {
                                    s.bg(t.hover_fill)
                                }
                            })
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(13.))
                            .text_color(if active { t.text } else { t.text_secondary })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_settings_page(page, window, cx);
                            }))
                            .child(icon(
                                page.icon(),
                                14.,
                                if active { t.text } else { t.text_muted },
                            ))
                            .child(page.label())
                    })),
            )
            .child(
                div()
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .when(form.page != SettingsPage::Hotkeys && !searching, |el| {
                        let page = form.page;
                        let tip = if page == SettingsPage::Providers {
                            "Resets models, reasoning effort, and concurrency. Keeps accounts and limits."
                        } else {
                            "Restore default values for this page"
                        };
                        el.child(
                            button("restore-defaults", "Restore defaults", ButtonKind::Quiet, t)
                                .w_full()
                                .tooltip(tooltip_always(tip))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.restore_settings_page(page, window, cx);
                                })),
                        )
                    }),
            );

        let in_local_models = !searching
            && form.page == SettingsPage::Providers
            && form.providers_subpage == super::ProvidersSubpage::Models;

        let header_title: SharedString = if searching {
            format!("Results for “{query}”").into()
        } else if in_local_models {
            "Models on this Mac".into()
        } else {
            form.page.label().into()
        };

        let scroll_id: SharedString = if searching {
            "settings-scroll-search".into()
        } else if in_local_models {
            "settings-scroll-local-models".into()
        } else {
            format!("settings-scroll-{}", form.page as usize).into()
        };

        let detail_body = if searching {
            self.render_search_results(&query, t, cx)
        } else if in_local_models {
            super::local_models::render_local_models_subpage(self, t, window, cx)
        } else {
            match form.page {
                SettingsPage::General => self.render_general_page(form, t, window, cx),
                SettingsPage::Appearance => self.render_appearance_page(form, t, window, cx),
                SettingsPage::Providers => self.render_providers_page(form, t, window, cx),
                SettingsPage::Hotkeys => self.render_hotkeys_page("", t),
            }
        };

        let back_button = in_local_models.then(|| {
            div()
                .id("local-models-back")
                .size(px(28.))
                .flex_shrink_0()
                .rounded(px(7.))
                .bg(t.hover_fill)
                .hover(move |s| s.bg(t.selected_fill))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(tooltip_always("Back to Providers"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_local_models_subpage(window, cx);
                }))
                .child(icon(IconName::ArrowLeft, 15., t.text))
        });

        let right_pane = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded_tr(px(16.))
            .rounded_br(px(16.))
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_settings_menus(cx)),
            )
            .children(grain(Corners {
                top_right: px(16.),
                bottom_right: px(16.),
                ..Corners::default()
            }))
            .child(
                div()
                    .h(px(52.))
                    .px(px(24.))
                    .gap(px(10.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .children(back_button)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(header_title),
                    )
                    .child(
                        button("settings-done", "Done", ButtonKind::Primary, t).on_click(
                            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .id(scroll_id)
                    .flex_1()
                    .min_h_0()
                    .px(px(24.))
                    .pb(px(24.))
                    .overflow_y_scroll()
                    .child(detail_body),
            );

        let dialog = popover(t)
            .id("dialog")
            .w(px(860.))
            .h(px(600.))
            .max_w(relative(0.92))
            .max_h(relative(0.88))
            .rounded(px(16.))
            // The rail and the pane paint the dialog's surfaces.
            .bg(gpui::transparent_black())
            .overflow_hidden()
            .flex()
            .flex_row()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.backdrop.layer(t, true))
            .child(rail)
            .child(right_pane);

        div()
            .id("scrim")
            .absolute()
            .inset_0()
            .occlude()
            .bg(scrim_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
            )
            .child(dialog)
            .into_any_element()
    }

    // --- General page -----------------------------------------------------------------------

    fn render_general_page(
        &self,
        form: &SettingsForm,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &self.settings;

        let right_tab_menu = presence(
            "settings-menu-right-tab",
            (form.open_menu == Some(SettingsMenu::RightTab)).then_some(()),
            window,
            cx,
        )
        .map(|p| {
            let options: &[(&str, bool, &str)] = &[
                ("Last used", true, "chat"),
                ("Chat", false, "chat"),
                ("Criteria", false, "criteria"),
                ("Flags", false, "flags"),
            ];
            let current = right_tab_launch_label(s);
            let menu = popover(t)
                .w(px(160.))
                .p(px(4.))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(
                    options
                        .iter()
                        .enumerate()
                        .map(|(idx, &(label, remember, tab))| {
                            let selected = current == label;
                            menu_choice(("right-tab-opt", idx), label, selected, t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.update_settings(
                                        |s| {
                                            s.remember_right_tab = remember;
                                            if !remember {
                                                s.default_right_tab = tab.to_string();
                                            }
                                        },
                                        cx,
                                    );
                                    this.close_settings_menus(cx);
                                }),
                            )
                        }),
                );
            (p, menu)
        });

        let paper_rows_menu = presence(
            "settings-menu-paper-rows",
            (form.open_menu == Some(SettingsMenu::PaperRows)).then_some(()),
            window,
            cx,
        )
        .map(|p| {
            let current = s.row_density.min(MAX_DENSITY);
            let options = [(1u8, "Standard"), (2u8, "Compact")];
            let menu = popover(t)
                .w(px(160.))
                .p(px(4.))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(options.into_iter().map(|(d, label)| {
                    let selected = (d == 1 && current <= 1) || (d == 2 && current >= 2);
                    menu_choice(("row-density-opt", u32::from(d)), label, selected, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.row_density = d;
                            this.update_settings(|s| s.row_density = d, cx);
                            this.close_settings_menus(cx);
                        }),
                    )
                }));
            (p, menu)
        });

        let auto_format_menu = presence(
            "settings-menu-auto-format",
            (form.open_menu == Some(SettingsMenu::AutoFormat)).then_some(()),
            window,
            cx,
        )
        .map(|p| {
            let options = [
                (AutoFormatMode::Off, "Off"),
                (AutoFormatMode::Offline, "Offline only"),
                (AutoFormatMode::Online, "Offline + online lookup"),
            ];
            let menu = popover(t)
                .w(px(230.))
                .p(px(4.))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(options.into_iter().enumerate().map(|(idx, (mode, label))| {
                    let selected = s.auto_format_pdfs == mode;
                    menu_choice(("auto-format-opt", idx), label, selected, t).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.update_settings(|s| s.auto_format_pdfs = mode, cx);
                            this.close_settings_menus(cx);
                        }),
                    )
                }));
            (p, menu)
        });

        let right_tab_control = div()
            .relative()
            .child(
                dropdown_trigger("right-tab-dd", right_tab_launch_label(s), t).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.toggle_settings_menu(SettingsMenu::RightTab, window, cx);
                    }),
                ),
            )
            .children(right_tab_menu.map(|(p, m)| {
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(div().pt(px(34.)).child(p.apply(m))),
                )
                .with_priority(3)
            }));

        let paper_rows_control = div()
            .relative()
            .child(
                dropdown_trigger(
                    "paper-rows-dd",
                    row_density_label(s.row_density.min(MAX_DENSITY)),
                    t,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_settings_menu(SettingsMenu::PaperRows, window, cx);
                })),
            )
            .children(paper_rows_menu.map(|(p, m)| {
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(div().pt(px(34.)).child(p.apply(m))),
                )
                .with_priority(3)
            }));

        let auto_format_control = div()
            .relative()
            .child(
                dropdown_trigger(
                    "auto-format-dd",
                    auto_format_label(s.auto_format_pdfs),
                    t,
                )
                .when(form.open_menu.is_none(), |el| {
                    el.tooltip(tooltip_always(
                        "Offline only extracts metadata from the PDF on this Mac. Online sends detected IDs or title and year to Crossref, PubMed, and OpenAlex; PDFs never leave your device.",
                    ))
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_settings_menu(SettingsMenu::AutoFormat, window, cx);
                })),
            )
            .children(auto_format_menu.map(|(p, m)| {
                div().absolute().top(px(34.)).right_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .snap_to_window_with_margin(px(8.))
                            .child(p.apply(m)),
                    )
                    .with_priority(3),
                )
            }));

        let library_folder = s.library_folder.clone();
        let library_control = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(match &library_folder {
                Some(path) => {
                    let shown = display_folder_path(Path::new(path));
                    div()
                        .id("library-folder-path")
                        .min_w_0()
                        .truncate()
                        .text_color(t.text_muted)
                        .tooltip(tooltip(shown.clone()))
                        .child(shown)
                        .into_any_element()
                }
                None => div()
                    .text_color(t.text_muted)
                    .child("Not set")
                    .into_any_element(),
            })
            .children(library_folder.clone().map(|path| {
                let tip = if cfg!(target_os = "macos") {
                    "Show in Finder"
                } else if cfg!(target_os = "windows") {
                    "Show in Explorer"
                } else {
                    "Show in folder"
                };
                icon_button("open-library-folder", IconName::Folder, tip, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.open_folder_in_file_manager(Path::new(&path), cx);
                    },
                ))
            }))
            .child(
                button(
                    "choose-library-folder",
                    if library_folder.is_some() {
                        "Change\u{2026}"
                    } else {
                        "Choose\u{2026}"
                    },
                    ButtonKind::Secondary,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_library_folder(cx))),
            );

        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Layout"))
                    .child(group_tray(
                        t,
                        vec![
                            setting_row("Right panel opens to", right_tab_control),
                            setting_row("Paper rows", paper_rows_control),
                        ],
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("PDFs"))
                    .child(group_tray(
                        t,
                        vec![
                            switch_setting_row(
                                "auto-ocr",
                                "Recognize text in scanned PDFs",
                                s.auto_ocr_scanned,
                                "Runs local OCR on this computer before analysis",
                                |this, _, cx| {
                                    this.update_settings(
                                        |s| s.auto_ocr_scanned = !s.auto_ocr_scanned,
                                        cx,
                                    );
                                },
                                t,
                                cx,
                            ),
                            switch_setting_row(
                                "send-images",
                                "Send images of tables and figures",
                                s.send_table_figure_images,
                                send_images_tooltip(s),
                                |this, _, cx| {
                                    this.update_settings(
                                        |s| {
                                            s.send_table_figure_images = !s.send_table_figure_images
                                        },
                                        cx,
                                    );
                                },
                                t,
                                cx,
                            ),
                        ],
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Library"))
                    .child(group_tray(
                        t,
                        vec![
                            setting_row("Library folder", library_control),
                            switch_setting_row(
                                "rename-managed-pdfs",
                                "Rename PDFs in project folders",
                                s.rename_managed_pdfs,
                                "Change file paths when formatting runs on import, folder sync, or manual edits. External links may break.",
                                |this, _, cx| {
                                    this.update_settings(
                                        |s| s.rename_managed_pdfs = !s.rename_managed_pdfs,
                                        cx,
                                    )
                                },
                                t,
                                cx,
                            ),
                            setting_row("Auto-format new PDFs", auto_format_control),
                        ],
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Getting started"))
                    .child(group_tray(
                        t,
                        vec![
                            setting_row(
                                "Welcome guide",
                                button(
                                    "replay-onboarding",
                                    "Replay onboarding",
                                    ButtonKind::Secondary,
                                    t,
                                )
                                .w(px(148.))
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.close_modal(window, cx);
                                        this.open_onboarding(true, window, cx);
                                    },
                                )),
                            ),
                            setting_row(
                                "Tutorial",
                                button(
                                    "try-tutorial",
                                    "Try tutorial project",
                                    ButtonKind::Secondary,
                                    t,
                                )
                                .w(px(148.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_tutorial_project(window, cx);
                                })),
                            ),
                        ],
                    )),
            )
            .child(self.render_updates_section(t, cx))
            .into_any_element()
    }

    fn render_updates_section(&self, t: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let s = &self.settings;
        let idle = self.screening.is_idle();
        let (status_text, status_color, action_label, action_enabled, action_kind) =
            match &self.update_state {
                UpdateState::Idle => (None, t.text_muted, "Check for updates", true, 0u8),
                UpdateState::Checking => (
                    Some("Checking…".to_string()),
                    t.text_muted,
                    "Check for updates",
                    false,
                    0u8,
                ),
                UpdateState::UpToDate => (
                    Some("Up to date".to_string()),
                    t.text_muted,
                    "Check for updates",
                    true,
                    0u8,
                ),
                UpdateState::Available(r) => (
                    Some(format!("Locus {} available", r.version)),
                    t.accent_text,
                    "Download update",
                    true,
                    1u8,
                ),
                UpdateState::Downloading {
                    received, total, ..
                } => {
                    let msg = match total {
                        Some(tb) if *tb > 0 => format!(
                            "Downloading {} / {}",
                            updater::format_bytes(*received),
                            updater::format_bytes(*tb)
                        ),
                        _ => format!("Downloading {}", updater::format_bytes(*received)),
                    };
                    (Some(msg), t.text_muted, "Cancel", true, 2u8)
                }
                UpdateState::Verifying { release, .. } => (
                    Some(format!("Verifying Locus {}…", release.version)),
                    t.text_muted,
                    "Cancel",
                    true,
                    2u8,
                ),
                UpdateState::ReadyToRelaunch { release, .. } => {
                    if idle {
                        (
                            Some(format!("Locus {} ready", release.version)),
                            t.green,
                            "Install and restart",
                            true,
                            3u8,
                        )
                    } else {
                        (
                            Some("Finish screening before restarting.".to_string()),
                            t.amber,
                            "Install and restart",
                            false,
                            3u8,
                        )
                    }
                }
                UpdateState::Manual { release, .. } => (
                    Some(format!("Locus {} downloaded", release.version)),
                    t.accent_text,
                    "Open installer",
                    true,
                    4u8,
                ),
                UpdateState::Installing(r) => (
                    Some(format!("Restarting into Locus {}…", r.version)),
                    t.green,
                    "Restarting…",
                    false,
                    3u8,
                ),
                UpdateState::Failed { release, error } => (
                    Some(error.to_string()),
                    t.amber,
                    "Try again",
                    true,
                    if release.is_some() { 1u8 } else { 0u8 },
                ),
            };

        let status_el = status_text.map(|msg| {
            div()
                .id("settings-update-status")
                .min_w_0()
                .max_w(px(260.))
                .truncate()
                .text_size(px(12.))
                .text_color(status_color)
                .tooltip(tooltip(msg.clone()))
                .child(msg)
        });

        let action_btn = button("settings-update-action", action_label, ButtonKind::Secondary, t)
            .when(!action_enabled, |el| el.opacity(0.45).cursor_default())
            .when(action_enabled, |el| {
                el.on_click(cx.listener(move |this, _, _, cx| match action_kind {
                    0 => this.check_for_updates(true, cx),
                    1 => this.start_update_download(cx),
                    2 => this.cancel_update_download(cx),
                    3 => this.install_staged_update(cx),
                    4 => this.open_manual_update_installer(cx),
                    _ => {}
                }))
            });

        let row_control = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .children(status_el)
            .child(action_btn);

        div()
            .flex()
            .flex_col()
            .child(section("Updates"))
            .child(group_tray(
                t,
                vec![
                    setting_row(format!("Locus {}", updater::current_version()), row_control),
                    switch_setting_row(
                        "auto-check-updates",
                        "Check for updates automatically",
                        s.auto_check_updates,
                        "Check GitHub Releases when Locus opens",
                        |this, _, cx| {
                            this.update_settings(
                                |s| s.auto_check_updates = !s.auto_check_updates,
                                cx,
                            );
                        },
                        t,
                        cx,
                    ),
                ],
            ))
    }

    // --- Appearance page --------------------------------------------------------------------

    fn render_appearance_page(
        &self,
        form: &SettingsForm,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &self.settings;
        let app = &s.appearance;
        let themes = [
            (ThemePreference::System, "System"),
            (ThemePreference::Light, "Light"),
            (ThemePreference::Dark, "Dark"),
        ];

        let surface_swatches = form.surface_picker.render_swatches(
            "surf",
            SURFACE_PRESETS,
            app.surface.as_deref(),
            24.0,
            7.0,
            form.open_menu == Some(SettingsMenu::SurfacePicker),
            |this, window, cx| {
                this.toggle_settings_menu(SettingsMenu::SurfacePicker, window, cx);
            },
            |this, hex, window, cx| {
                this.update_settings(|s| s.appearance.surface = hex.clone(), cx);
                this.apply_theme(window, cx);
                if let super::ActiveModal::Settings(form) = &this.modal {
                    form.surface_picker
                        .sync_from_hex(hex.as_deref(), window, cx);
                }
            },
            t,
            window,
            cx,
        );

        let accent_swatches = form.accent_picker.render_swatches(
            "acc",
            ACCENT_PRESETS,
            app.accent.as_deref(),
            24.0,
            7.0,
            form.open_menu == Some(SettingsMenu::AccentPicker),
            |this, window, cx| {
                this.toggle_settings_menu(SettingsMenu::AccentPicker, window, cx);
            },
            |this, hex, window, cx| {
                this.update_settings(|s| s.appearance.accent = hex.clone(), cx);
                this.apply_theme(window, cx);
                if let super::ActiveModal::Settings(form) = &this.modal {
                    form.accent_picker.sync_from_hex(hex.as_deref(), window, cx);
                }
            },
            t,
            window,
            cx,
        );

        let mut material_rows = vec![switch_setting_row(
            "liquid-glass",
            "Liquid Glass background",
            app.glass,
            "Blur the background behind the workspace and dialogs",
            |this, window, cx| {
                this.update_settings(|s| s.appearance.glass = !s.appearance.glass, cx);
                this.apply_theme(window, cx);
            },
            t,
            cx,
        )];
        if app.glass {
            material_rows.push(setting_row(
                "Glass translucency",
                render_percent_slider(
                    "reset-glass",
                    &form.glass_slider,
                    app.translucency,
                    35,
                    160.0,
                    Some(
                        |this: &mut LocusApp, window: &mut Window, cx: &mut Context<LocusApp>| {
                            this.update_settings(|s| s.appearance.translucency = 35, cx);
                            this.apply_theme(window, cx);
                            if let super::ActiveModal::Settings(form) = &this.modal {
                                form.glass_slider
                                    .update(cx, |st, cx| st.set_value(35.0, window, cx));
                            }
                        },
                    ),
                    t,
                    cx,
                ),
            ));
        }
        material_rows.push(setting_row(
            "Grain",
            render_percent_slider(
                "reset-grain",
                &form.grain_slider,
                app.grain,
                0,
                160.0,
                Some(
                    |this: &mut LocusApp, window: &mut Window, cx: &mut Context<LocusApp>| {
                        this.update_settings(|s| s.appearance.grain = 0, cx);
                        this.apply_theme(window, cx);
                        if let super::ActiveModal::Settings(form) = &this.modal {
                            form.grain_slider
                                .update(cx, |st, cx| st.set_value(0.0, window, cx));
                        }
                    },
                ),
                t,
                cx,
            ),
        ));

        let font_dropdown = form.font_picker.render_dropdown(
            "font-dd",
            app.font_family.as_deref(),
            form.open_menu == Some(SettingsMenu::Font),
            |this, window, cx| {
                this.toggle_settings_menu(SettingsMenu::Font, window, cx);
            },
            |this, family, window, cx| {
                this.update_settings(
                    |s| {
                        s.appearance.font_family = family;
                    },
                    cx,
                );
                this.apply_theme(window, cx);
                this.close_settings_menus(cx);
            },
            t,
            window,
            cx,
        );

        let font_control =
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(52.)).flex().justify_end().when(
                    app.font_family.is_some(),
                    |el| {
                        el.child(
                            button("reset-font", "Reset", ButtonKind::Quiet, t)
                                .h(px(26.))
                                .px(px(8.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.update_settings(
                                        |s| {
                                            s.appearance.font_family = None;
                                        },
                                        cx,
                                    );
                                    this.apply_theme(window, cx);
                                })),
                        )
                    },
                ))
                .child(font_dropdown);

        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Theme"))
                    .child(group_tray(
                        t,
                        vec![
                            setting_row(
                                "Mode",
                                segments(t).children(themes.map(|(preference, name)| {
                                    segment(name, name, s.theme_mode == preference, t).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.set_theme(preference, window, cx)
                                        }),
                                    )
                                })),
                            ),
                            setting_row("Surface color", surface_swatches),
                            setting_row("Accent color", accent_swatches),
                        ],
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Surface texture"))
                    .child(group_tray(t, material_rows)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Typography"))
                    .child(group_tray(
                        t,
                        vec![
                            setting_row("App font", font_control),
                            setting_row(
                                "Custom font file",
                                button("upload-font", "Upload font…", ButtonKind::Secondary, t)
                                    .tooltip(tooltip_always(
                                        "Import a .ttf or .otf font file from your computer",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_custom_font(window, cx);
                                    })),
                            ),
                        ],
                    )),
            )
            .into_any_element()
    }

    // --- Providers page ---------------------------------------------------------------------

    fn render_providers_page(
        &self,
        form: &SettingsForm,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &self.settings;
        let catalog = &self.accounts.models;
        let accounts = &self.accounts;
        let connected = accounts.connected_providers();
        let primary = parse_provider(&s.primary_provider).unwrap_or(ProviderKind::Claude);
        let secondary = s.secondary_provider.as_deref().and_then(parse_provider);
        let primary_connected = accounts.is_connected(primary);
        let secondary_connected = secondary.is_some_and(|k| accounts.is_connected(k));
        let has_configured_targets = s.primary_model.is_some()
            || s.secondary_provider.is_some()
            || s.openrouter_model.is_some();
        let show_screening = !connected.is_empty() || has_configured_targets;

        let primary_slug = if primary == ProviderKind::OpenRouter {
            s.openrouter_model.as_deref()
        } else {
            s.primary_model.as_deref()
        };

        let primary_label = if primary_connected {
            provider_display_name(primary).to_string()
        } else if primary.uses_api_key() {
            format!("{} needs an API key", provider_name(primary))
        } else {
            format!("{} (signed out)", provider_name(primary))
        };

        let primary_provider_presence = presence(
            "settings-menu-primary-provider",
            (form.open_menu == Some(SettingsMenu::PrimaryProvider)).then_some(()),
            window,
            cx,
        );
        let primary_model_presence = presence(
            "settings-menu-primary-model",
            (form.open_menu == Some(SettingsMenu::PrimaryModel)).then_some(()),
            window,
            cx,
        );
        let secondary_provider_presence = presence(
            "settings-menu-secondary-provider",
            (form.open_menu == Some(SettingsMenu::SecondaryProvider)).then_some(()),
            window,
            cx,
        );
        let secondary_model_presence = presence(
            "settings-menu-secondary-model",
            (form.open_menu == Some(SettingsMenu::SecondaryModel)).then_some(()),
            window,
            cx,
        );

        let primary_models = models_for_provider(catalog, primary, true);
        let primary_model_menu = primary_model_presence.map(|p| {
            let default_label = model_display_label(catalog, primary, None);
            let mut items: Vec<(Option<String>, String)> = vec![(None, default_label)];
            for m in &primary_models {
                items.push((Some(m.id.clone()), m.label.clone()));
            }
            if let Some(cur) = primary_slug.filter(|v| !v.is_empty())
                && !items.iter().any(|(id, _)| id.as_deref() == Some(cur))
            {
                items.push((Some(cur.to_string()), cur.to_string()));
            }
            let menu = popover(t)
                .w(px(248.))
                .p(px(4.))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("pm-list")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(items.into_iter().enumerate().map(|(idx, (slug, label))| {
                            let selected = primary_slug == slug.as_deref();
                            menu_choice(("pm-opt", idx), label, selected, t).on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let chosen = slug.clone();
                                    this.mark_provider_chosen();
                                    this.update_settings(
                                        |s| {
                                            use_model(
                                                s,
                                                ScreenerSlot::Primary,
                                                primary,
                                                chosen.as_deref(),
                                            )
                                        },
                                        cx,
                                    );
                                    if let super::ActiveModal::Settings(form) = &this.modal {
                                        form.primary_model.update(cx, |i, cx| {
                                            i.set_value(chosen.unwrap_or_default(), window, cx)
                                        });
                                    }
                                    this.close_settings_menus(cx);
                                },
                            ))
                        })),
                );
            (p, menu)
        });

        let secondary_model_menu = secondary_model_presence.map(|p| {
            let sec_kind = secondary.unwrap_or(ProviderKind::Codex);
            let sec_models = models_for_provider(catalog, sec_kind, true);
            let default_label = model_display_label(catalog, sec_kind, None);
            let mut items: Vec<(Option<String>, String)> = vec![(None, default_label)];
            for m in &sec_models {
                items.push((Some(m.id.clone()), m.label.clone()));
            }
            if let Some(cur) = s.secondary_model.as_deref().filter(|v| !v.is_empty())
                && !items.iter().any(|(id, _)| id.as_deref() == Some(cur))
            {
                items.push((Some(cur.to_string()), cur.to_string()));
            }
            let menu = popover(t)
                .w(px(248.))
                .p(px(4.))
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("sm-list")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(items.into_iter().enumerate().map(|(idx, (slug, label))| {
                            let selected = s.secondary_model.as_deref() == slug.as_deref();
                            menu_choice(("sm-opt", idx), label, selected, t).on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let chosen = slug.clone();
                                    this.update_settings(
                                        |s| {
                                            use_model(
                                                s,
                                                ScreenerSlot::Secondary,
                                                sec_kind,
                                                chosen.as_deref(),
                                            )
                                        },
                                        cx,
                                    );
                                    if let super::ActiveModal::Settings(form) = &this.modal {
                                        let next_val = this
                                            .settings
                                            .secondary_model
                                            .clone()
                                            .unwrap_or_default();
                                        form.secondary_model
                                            .update(cx, |i, cx| i.set_value(next_val, window, cx));
                                    }
                                    this.close_settings_menus(cx);
                                },
                            ))
                        })),
                );
            (p, menu)
        });

        let primary_is_builtin =
            primary == ProviderKind::Local && s.local_endpoint == LocalEndpointConfig::BuiltIn;
        let secondary_choices = secondary_provider_choices(&connected, primary_is_builtin);
        let suggested_secondary = suggest_secondary(s, catalog, &connected);
        let show_dual_switch = suggested_secondary.is_some() || secondary.is_some();

        let provider_menu_items =
            |menu_id: &'static str,
             choices: &[ProviderKind],
             selected_kind: ProviderKind,
             slot: ScreenerSlot| {
                let mut items: Vec<AnyElement> = Vec::new();
                if choices.is_empty() {
                    items.push(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .text_color(t.text_muted)
                            .child("No connected providers")
                            .into_any_element(),
                    );
                } else {
                    for &kind in choices {
                        let selected = kind == selected_kind;
                        items.push(
                            menu_choice(
                                (menu_id, kind as usize),
                                provider_display_name(kind),
                                selected,
                                t,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_provider(slot, Some(kind), window, cx);
                                this.close_settings_menus(cx);
                            }))
                            .into_any_element(),
                        );
                    }
                }
                popover(t)
                    .w(px(220.))
                    .p(px(4.))
                    .flex()
                    .flex_col()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(items)
            };

        let primary_provider_menu = primary_provider_presence.map(|p| {
            (
                p,
                provider_menu_items("primary", &connected, primary, ScreenerSlot::Primary),
            )
        });

        let secondary_provider_menu = secondary_provider_presence.map(|p| {
            let sec_kind = secondary.unwrap_or(ProviderKind::Codex);
            (
                p,
                provider_menu_items(
                    "secondary",
                    &secondary_choices,
                    sec_kind,
                    ScreenerSlot::Secondary,
                ),
            )
        });

        let mut screening_rows = vec![
            setting_row(
                "Primary provider",
                div()
                    .relative()
                    .child(
                        dropdown_trigger("primary-provider-dd", primary_label, t).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.toggle_settings_menu(
                                    SettingsMenu::PrimaryProvider,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .children(primary_provider_menu.map(|(p, m)| {
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(div().pt(px(34.)).child(p.apply(m))),
                        )
                        .with_priority(3)
                    })),
            ),
            setting_row(
                "Model",
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .relative()
                            .child(
                                dropdown_trigger(
                                    "primary-model-dd",
                                    model_display_label(catalog, primary, primary_slug),
                                    t,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.toggle_settings_menu(
                                            SettingsMenu::PrimaryModel,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            )
                            .children(primary_model_menu.map(|(p, m)| {
                                deferred(
                                    anchored()
                                        .anchor(Anchor::TopRight)
                                        .snap_to_window_with_margin(px(8.))
                                        .child(div().pt(px(34.)).child(p.apply(m))),
                                )
                                .with_priority(3)
                            })),
                    )
                    .when(primary == ProviderKind::OpenRouter, |el| {
                        el.child(text_field(&form.primary_model, t).w(px(160.)))
                    }),
            ),
        ];

        if show_dual_switch {
            let suggested = suggested_secondary.clone();
            screening_rows.push(switch_setting_row(
                "dual-screening",
                "Second AI model",
                secondary.is_some(),
                "Send each paper to a second independent model for agreement checking",
                move |this, window, cx| {
                    if secondary.is_some() {
                        this.choose_provider(ScreenerSlot::Secondary, None, window, cx);
                    } else if let Some((kind, model)) = &suggested {
                        let kind = *kind;
                        let model = model.clone();
                        this.update_settings(
                            |s| {
                                use_model(s, ScreenerSlot::Secondary, kind, model.as_deref());
                            },
                            cx,
                        );
                        if let super::ActiveModal::Settings(form) = &this.modal {
                            let val = this.settings.secondary_model.clone().unwrap_or_default();
                            form.secondary_model
                                .update(cx, |i, cx| i.set_value(val, window, cx));
                        }
                    }
                },
                t,
                cx,
            ));
        }

        let supported = supported_efforts_for(catalog, primary, primary_slug);
        if !supported.is_empty() {
            let active =
                crate::ai_bridge::effective_stop_index(&supported, s.reasoning_effort.as_deref());
            let mut effort_opts = Vec::new();
            for level in supported {
                let label = match level {
                    "low" => "Low",
                    "medium" => "Medium",
                    "high" => "High",
                    "max" => "Max",
                    _ => continue,
                };
                effort_opts.push((level, label));
            }
            let label = if secondary.is_some() {
                "AI 1 effort"
            } else {
                "Reasoning effort"
            };
            screening_rows.push(setting_row(
                label,
                segments(t).children(effort_opts.into_iter().enumerate().map(
                    |(idx, (val, label))| {
                        segment(("effort", idx), label, idx == active, t).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.update_settings(
                                    |s| s.reasoning_effort = Some(val.to_string()),
                                    cx,
                                );
                            },
                        ))
                    },
                )),
            ));
        }

        if let Some(sec_kind) = secondary {
            let sec_label = if secondary_connected {
                provider_display_name(sec_kind).to_string()
            } else if sec_kind.uses_api_key() {
                format!("{} needs an API key", provider_name(sec_kind))
            } else {
                format!("{} (signed out)", provider_name(sec_kind))
            };
            screening_rows.push(setting_row(
                "Second AI provider",
                div()
                    .relative()
                    .child(
                        dropdown_trigger("secondary-provider-dd", sec_label, t).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.toggle_settings_menu(
                                    SettingsMenu::SecondaryProvider,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .children(secondary_provider_menu.map(|(p, m)| {
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(div().pt(px(34.)).child(p.apply(m))),
                        )
                        .with_priority(3)
                    })),
            ));
            screening_rows.push(setting_row(
                "Second AI model",
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .relative()
                            .child(
                                dropdown_trigger(
                                    "secondary-model-dd",
                                    model_display_label(
                                        catalog,
                                        sec_kind,
                                        s.secondary_model.as_deref(),
                                    ),
                                    t,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.toggle_settings_menu(
                                            SettingsMenu::SecondaryModel,
                                            window,
                                            cx,
                                        );
                                    },
                                )),
                            )
                            .children(secondary_model_menu.map(|(p, m)| {
                                deferred(
                                    anchored()
                                        .anchor(Anchor::TopRight)
                                        .snap_to_window_with_margin(px(8.))
                                        .child(div().pt(px(34.)).child(p.apply(m))),
                                )
                                .with_priority(3)
                            })),
                    )
                    .when(sec_kind == ProviderKind::OpenRouter, |el| {
                        el.child(text_field(&form.secondary_model, t).w(px(160.)))
                    }),
            ));
            if let Some(conflict) = dual_conflict(s, catalog) {
                screening_rows.push(
                    div()
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(t.amber)
                        .child(dual_conflict_message(conflict))
                        .into_any_element(),
                );
            }
            let sec_supported =
                supported_efforts_for(catalog, sec_kind, s.secondary_model.as_deref());
            if !sec_supported.is_empty() {
                let sec_active = crate::ai_bridge::effective_stop_index(
                    &sec_supported,
                    s.secondary_reasoning_effort
                        .as_deref()
                        .or(s.reasoning_effort.as_deref()),
                );
                let mut sec_effort_opts = Vec::new();
                for level in sec_supported {
                    let label = match level {
                        "low" => "Low",
                        "medium" => "Medium",
                        "high" => "High",
                        "max" => "Max",
                        _ => continue,
                    };
                    sec_effort_opts.push((level, label));
                }
                screening_rows.push(setting_row(
                    "AI 2 effort",
                    segments(t).children(sec_effort_opts.into_iter().enumerate().map(
                        |(idx, (val, label))| {
                            segment(("sec-effort", idx), label, idx == sec_active, t).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.update_settings(
                                        |s| s.secondary_reasoning_effort = Some(val.to_string()),
                                        cx,
                                    );
                                }),
                            )
                        },
                    )),
                ));
            }
        }

        screening_rows.push(setting_row(
            "Papers at once",
            div()
                .flex()
                .items_center()
                .child(
                    icon_button("fewer", IconName::Minus, "Fewer", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.update_settings(
                                |s| s.max_concurrency = s.max_concurrency.saturating_sub(1).max(1),
                                cx,
                            );
                        },
                    )),
                )
                .child(
                    div()
                        .w(px(28.))
                        .flex()
                        .justify_center()
                        .child(s.max_concurrency.max(1).to_string()),
                )
                .child(
                    icon_button("more", IconName::Plus, "More", t).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.update_settings(
                                |s| {
                                    s.max_concurrency =
                                        s.max_concurrency.saturating_add(1).min(MAX_CONCURRENCY);
                                },
                                cx,
                            );
                        },
                    )),
                ),
        ));

        let bad_cost = parse_cost(&form.cost_limit.read(cx).value()).is_err();
        let bad_tokens = parse_tokens(&form.token_limit.read(cx).value()).is_err();
        let limit_input =
            |input: &Entity<InputState>, bad: bool, error: &'static str, summary: String| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(if bad { t.red } else { t.text_muted })
                            .child(if bad { error.to_string() } else { summary }),
                    )
                    .child(text_field(input, t).w(px(110.)))
            };

        let now_secs = now_epoch_secs();
        let mut limit_rows: Vec<AnyElement> = Vec::new();
        let has_api_connected = connected
            .iter()
            .any(|&k| accounts.billing(k) == ProviderBilling::Api);
        let only_local_connected = connected.as_slice() == [ProviderKind::Local];
        let show_daily_cap = has_api_connected || s.daily_cost_limit_usd.is_some();
        let show_token_cap = has_api_connected || s.session_token_limit.is_some();

        let render_window_row = |row_id: (&'static str, usize),
                                 win: &UsageWindow,
                                 t: Palette|
         -> AnyElement {
            let left_pct = remaining_percent(win.used_percent);
            let expected_left = expected_remaining_percent(win.duration_secs, win.resets_at, now_secs);
            let tone = limit_tone(left_pct, expected_left);
            let bar_color = match tone {
                LimitTone::Exhausted => t.red,
                LimitTone::PaceWarning => t.amber,
                LimitTone::Normal => t.text_secondary,
            };
            let pct_color = match tone {
                LimitTone::Exhausted => t.red,
                LimitTone::PaceWarning => t.amber,
                LimitTone::Normal => t.text_muted,
            };
            let label = match win.scope.as_deref().filter(|v| !v.trim().is_empty()) {
                Some(scope) if win.kind == locus_ai::WindowKind::Other => scope.to_string(),
                Some(scope) => format!("{} ({scope})", window_kind_label(win.kind)),
                None => window_kind_label(win.kind).to_string(),
            };
            let countdown = win
                .resets_at
                .map(|r| format_reset_countdown(r, now_secs))
                .unwrap_or_default();
            let tip = match expected_left {
                Some(exp) => format!("{left_pct:.0}% left (expected {exp:.0}% at this point)"),
                None => format!("{left_pct:.0}% left"),
            };

            div()
                .id(row_id)
                .h(px(36.))
                .flex()
                .items_center()
                .gap(px(12.))
                .tooltip(tooltip_always(tip))
                .child(
                    div()
                        .w(px(148.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(t.text_secondary)
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(pct_color)
                                .child(format!("{left_pct:.0}% left")),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(14.))
                        .relative()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .w_full()
                                .h(px(6.))
                                .rounded_full()
                                .bg(t.hover_fill)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(bar_color)
                                        .w(relative((left_pct / 100.0).clamp(0.0, 1.0))),
                                ),
                        )
                        .when_some(expected_left, |el, exp| {
                            el.child(
                                div()
                                    .absolute()
                                    .top(px(1.))
                                    .h(px(12.))
                                    .w(px(1.5))
                                    .rounded_full()
                                    .bg(t.text.opacity(0.55))
                                    .left(relative((exp / 100.0).clamp(0.0, 1.0))),
                            )
                        }),
                )
                .child(
                    div()
                        .w(px(76.))
                        .flex_shrink_0()
                        .text_right()
                        .text_size(px(12.))
                        .text_color(t.text_muted)
                        .child(countdown),
                )
                .into_any_element()
        };

        let mut win_idx: usize = 0;
        let mut any_quota_loading = false;
        for kind in [
            ProviderKind::Codex,
            ProviderKind::Claude,
            ProviderKind::Antigravity,
        ] {
            if !accounts.is_connected(kind) || accounts.billing(kind) == ProviderBilling::Api {
                continue;
            }
            let state = accounts.quotas.get(&kind).unwrap_or(&QuotaState::Unchecked);
            if matches!(state, QuotaState::Loading) {
                any_quota_loading = true;
            }
            let plan = match state {
                QuotaState::Ready(q) => q.plan.clone(),
                _ => None,
            };
            let claude_age = (kind == ProviderKind::Claude)
                .then(|| match state {
                    QuotaState::Ready(q) if !active_windows(q, now_secs).is_empty() => {
                        Some(format_snapshot_age(q.fetched_at, now_secs))
                    }
                    _ => None,
                })
                .flatten();

            let mut sub_rows: Vec<AnyElement> = Vec::new();
            let header = div()
                .id(("quota-hdr", kind as usize))
                .h(px(30.))
                .pt(px(6.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            crate::ui::provider_icon(provider_id(kind), 14., t.text)
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text)
                                .child(provider_name(kind)),
                        )
                        .when_some(plan.filter(|p| !p.trim().is_empty()), |el, p| {
                            el.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(t.text_muted)
                                    .child(title_case_plan(&p)),
                            )
                        }),
                )
                .when_some(claude_age, |el, age| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.5))
                            .text_color(t.text_muted)
                            .child(age),
                    )
                })
                .into_any_element();
            sub_rows.push(header);

            let quiet_row = |msg: String, color: gpui::Hsla| -> AnyElement {
                div()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .text_color(color)
                    .truncate()
                    .child(msg)
                    .into_any_element()
            };

            match state {
                QuotaState::Ready(q) => {
                    let windows = active_windows(q, now_secs);
                    if windows.is_empty() {
                        let msg = if kind == ProviderKind::Claude {
                            "Updates after next Claude run."
                        } else {
                            "Limits not reported by CLI."
                        };
                        sub_rows.push(quiet_row(msg.to_string(), t.text_muted));
                    } else {
                        for win in windows {
                            sub_rows.push(render_window_row(("quota-win", win_idx), win, t));
                            win_idx += 1;
                        }
                    }
                }
                QuotaState::Unchecked | QuotaState::Loading => {
                    let msg = if kind == ProviderKind::Claude {
                        "Updates after next Claude run."
                    } else {
                        "Checking limits…"
                    };
                    sub_rows.push(quiet_row(msg.to_string(), t.text_muted));
                }
                QuotaState::NotReported => {
                    sub_rows.push(quiet_row(
                        "Limits not reported by CLI.".to_string(),
                        t.text_muted,
                    ));
                }
                QuotaState::Failed(msg) => {
                    sub_rows.push(quiet_row(msg.clone(), t.amber));
                }
            }

            limit_rows.push(
                div()
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .children(sub_rows)
                    .into_any_element(),
            );
        }

        if accounts.is_connected(ProviderKind::OpenRouter) {
            let mut or_rows: Vec<AnyElement> = Vec::new();
            let info = accounts.openrouter_info.as_ref();
            let credit_line = info.and_then(|i| format_openrouter_credit(i.credit));
            or_rows.push(
                div()
                    .h(px(30.))
                    .pt(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                crate::ui::provider_icon("openrouter", 14., t.text)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text)
                                    .child("OpenRouter"),
                            ),
                    )
                    .when_some(credit_line, |el, (line, exhausted)| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(if exhausted { t.red } else { t.text_muted })
                                .child(line),
                        )
                    })
                    .into_any_element(),
            );

            if let Some(info) = info {
                if let Some(limit) = info.limit.filter(|&l| l.is_finite() && l > 0.0) {
                    let rem = info
                        .limit_remaining
                        .unwrap_or_else(|| (limit - info.usage.unwrap_or(0.0)).max(0.0))
                        .clamp(0.0, limit);
                    let pct = ((rem / limit) * 100.0).clamp(0.0, 100.0);
                    let bar_color = if pct <= 0.5 {
                        t.red
                    } else if pct <= 15.0 {
                        t.amber
                    } else {
                        t.text_secondary
                    };
                    or_rows.push(
                        div()
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .w(px(148.))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(t.text_secondary)
                                            .child("Key limit"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(if pct <= 0.5 {
                                                t.red
                                            } else if pct <= 15.0 {
                                                t.amber
                                            } else {
                                                t.text_muted
                                            })
                                            .child(format!("${rem:.2} left")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(t.hover_fill)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(bar_color)
                                            .w(relative((pct / 100.0) as f32)),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(76.))
                                    .flex_shrink_0()
                                    .text_right()
                                    .text_size(px(12.))
                                    .text_color(t.text_muted)
                                    .child(format!("of ${limit:.2}")),
                            )
                            .into_any_element(),
                    );
                }

                let spend_items: Vec<(&'static str, f64)> = [
                    ("Today", info.usage_daily),
                    ("Week", info.usage_weekly),
                    ("Month", info.usage_monthly),
                ]
                .into_iter()
                .filter_map(|(lbl, val)| val.filter(|v| v.is_finite()).map(|v| (lbl, v)))
                .collect();

                if !spend_items.is_empty() {
                    or_rows.push(
                        div()
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .gap(px(20.))
                            .text_size(px(12.))
                            .children(spend_items.into_iter().map(|(lbl, val)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().text_color(t.text_muted).child(lbl))
                                    .child(
                                        div()
                                            .text_color(t.text_secondary)
                                            .child(format!("${val:.2}")),
                                    )
                            }))
                            .into_any_element(),
                    );
                }
            }

            limit_rows.push(
                div()
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .children(or_rows)
                    .into_any_element(),
            );
        }

        if show_daily_cap {
            limit_rows.push(setting_row(
                "Daily spending limit (USD)",
                limit_input(
                    &form.cost_limit,
                    bad_cost,
                    "Enter a number above 0",
                    format!("Today: {}", describe_usage(&form.used_today)),
                ),
            ));
        }
        if show_token_cap {
            limit_rows.push(setting_row(
                "Session token limit",
                limit_input(
                    &form.token_limit,
                    bad_tokens,
                    "Enter a whole number above 0",
                    format!("Session: {}", describe_usage(&form.used_session)),
                ),
            ));
        }
        if limit_rows.is_empty() {
            let empty_msg = if only_local_connected {
                "No quota or spending limits on this Mac."
            } else {
                "Connect a provider to view usage and limits."
            };
            limit_rows.push(
                div()
                    .min_h(px(44.))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .text_color(t.text_muted)
                    .child(empty_msg)
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        section("Accounts").child(
                            button("refresh-accounts", "Check again", ButtonKind::Quiet, t)
                                .when(accounts.checking || accounts.models_checking, |b| {
                                    b.opacity(0.45)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_provider_login(cx);
                                    this.refresh_provider_auth(cx);
                                    this.refresh_provider_models(cx);
                                    this.refresh_local_server(cx);
                                    this.refresh_quotas(cx);
                                })),
                        ),
                    )
                    .child(self.render_provider_card(ProviderCardHost::Settings, t, cx)),
            )
            .when(show_screening, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(section("Screening"))
                        .child(group_tray(t, screening_rows)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        section("Usage and limits").child(
                            button("refresh-quotas", "Refresh", ButtonKind::Quiet, t)
                                .when(any_quota_loading, |b| b.opacity(0.45))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_quotas(cx);
                                })),
                        ),
                    )
                    .child(group_tray(t, limit_rows)),
            )
            .into_any_element()
    }

    // --- Hotkeys page -----------------------------------------------------------------------

    fn render_hotkeys_page(&self, query: &str, t: Palette) -> AnyElement {
        let mut sections: Vec<AnyElement> = Vec::new();
        for group in CommandGroup::ALL {
            let rows: Vec<AnyElement> =
                COMMANDS
                    .iter()
                    .copied()
                    .filter(|c| c.group == group && matches_query(*c, query))
                    .map(|c| {
                        setting_row(
                            c.label,
                            div().flex().items_center().gap(px(4.)).children(
                                c.keycaps().iter().map(|key| {
                                    div()
                                        .h(px(22.))
                                        .min_w(px(22.))
                                        .px(px(6.))
                                        .rounded(px(5.))
                                        .bg(t.hover_fill)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.5))
                                        .text_color(t.text_secondary)
                                        .child(*key)
                                }),
                            ),
                        )
                    })
                    .collect();
            if !rows.is_empty() {
                sections.push(
                    div()
                        .flex()
                        .flex_col()
                        .child(section(group.title()))
                        .child(group_tray(t, rows))
                        .into_any_element(),
                );
            }
        }
        if sections.is_empty() {
            return div()
                .py(px(40.))
                .flex()
                .justify_center()
                .text_size(px(13.))
                .text_color(t.text_muted)
                .child("No matching shortcuts")
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(sections)
            .into_any_element()
    }

    // --- Unified search results -------------------------------------------------------------

    fn render_search_results(&self, query: &str, t: Palette, cx: &mut Context<Self>) -> AnyElement {
        let matched_rows: Vec<AnyElement> = matching_search_destinations(query)
            .into_iter()
            .enumerate()
            .map(|(idx, &(page, subpage, label, _))| {
                div()
                    .id(("search-dest", idx))
                    .min_h(px(40.))
                    .mx(px(-10.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_settings_destination(page, subpage, window, cx);
                    }))
                    .child(div().text_size(px(13.)).text_color(t.text).child(label))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .text_color(t.text_muted)
                            .child(page.label())
                            .child(icon(IconName::ChevronRight, 13., t.text_muted)),
                    )
                    .into_any_element()
            })
            .collect();

        let matching_hotkeys: Vec<AnyElement> = COMMANDS
            .iter()
            .copied()
            .filter(|c| matches_query(*c, query))
            .map(|c| {
                setting_row(
                    c.label,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .children(c.keycaps().iter().map(|key| {
                            div()
                                .h(px(22.))
                                .min_w(px(22.))
                                .px(px(6.))
                                .rounded(px(5.))
                                .bg(t.hover_fill)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.5))
                                .text_color(t.text_secondary)
                                .child(*key)
                        })),
                )
            })
            .collect();

        let no_matches = matched_rows.is_empty() && matching_hotkeys.is_empty();
        let mut content = div().flex().flex_col().gap(px(16.));
        if !matched_rows.is_empty() {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Settings"))
                    .child(group_tray(t, matched_rows)),
            );
        }
        if !matching_hotkeys.is_empty() {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .child(section("Hotkeys"))
                    .child(group_tray(t, matching_hotkeys)),
            );
        }
        if no_matches {
            return div()
                .py(px(40.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.text_muted)
                        .child("No matching settings"),
                )
                .child(
                    button(
                        "clear-settings-search",
                        "Clear search",
                        ButtonKind::Secondary,
                        t,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let super::ActiveModal::Settings(form) = &this.modal {
                            form.search.update(cx, |i, cx| i.set_value("", window, cx));
                        }
                        cx.notify();
                    })),
                )
                .into_any_element();
        }
        content.into_any_element()
    }
}

fn send_images_tooltip(settings: &AppSettings) -> &'static str {
    if settings.primary_provider == "local"
        && settings.local_endpoint == LocalEndpointConfig::BuiltIn
    {
        "Models on this Mac read text only."
    } else {
        "More accurate on tables and charts, and uses more tokens"
    }
}

fn secondary_provider_choices(
    connected: &[ProviderKind],
    primary_is_builtin: bool,
) -> Vec<ProviderKind> {
    connected
        .iter()
        .copied()
        .filter(|&k| !primary_is_builtin || k != ProviderKind::Local)
        .collect()
}

const SEARCH_DESTINATIONS: &[(SettingsPage, super::ProvidersSubpage, &str, &str)] = &[
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Right panel opens to",
        "chat criteria flags tab",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Paper rows",
        "density compact standard spacing",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Recognize text in scanned PDFs",
        "ocr scan pdf",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Send images of tables and figures",
        "vision tokens pdf",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Rename PDFs in project folders",
        "file names metadata author journal",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Auto-format new PDFs",
        "metadata rename doi pmid pubmed crossref openalex auto format",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Library folder",
        "folder projects pdfs storage sync directory",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Replay onboarding",
        "welcome guide intro",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Try tutorial project",
        "tutorial sample example practice guide learn",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Updates",
        "update version release check download install",
    ),
    (
        SettingsPage::General,
        super::ProvidersSubpage::Main,
        "Check for updates automatically",
        "update version auto github releases",
    ),
    (
        SettingsPage::Appearance,
        super::ProvidersSubpage::Main,
        "Mode",
        "system light dark theme",
    ),
    (
        SettingsPage::Appearance,
        super::ProvidersSubpage::Main,
        "Surface color",
        "tint ocean sage clay rose rainbow picker",
    ),
    (
        SettingsPage::Appearance,
        super::ProvidersSubpage::Main,
        "Accent color",
        "blue purple orange highlight rainbow picker",
    ),
    (
        SettingsPage::Appearance,
        super::ProvidersSubpage::Main,
        "Liquid Glass background",
        "blur translucent glass",
    ),
    (
        SettingsPage::Appearance,
        super::ProvidersSubpage::Main,
        "Grain",
        "noise texture arc zen",
    ),
    (
        SettingsPage::Appearance,
        super::ProvidersSubpage::Main,
        "App font and custom font",
        "typography typeface upload ttf otf macos",
    ),
    (
        SettingsPage::Providers,
        super::ProvidersSubpage::Main,
        "Primary provider and model",
        "local ollama lm studio claude anthropic api codex openai chatgpt antigravity gemini openrouter ai",
    ),
    (
        SettingsPage::Providers,
        super::ProvidersSubpage::Models,
        "Models on this Mac",
        "local offline download delete memory storage unload gemma qwen medgemma",
    ),
    (
        SettingsPage::Providers,
        super::ProvidersSubpage::Main,
        "Second AI model",
        "dual screening second screener agreement provider",
    ),
    (
        SettingsPage::Providers,
        super::ProvidersSubpage::Main,
        "Reasoning effort",
        "thinking depth low medium high max",
    ),
    (
        SettingsPage::Providers,
        super::ProvidersSubpage::Main,
        "Papers at once",
        "concurrency parallel batch",
    ),
    (
        SettingsPage::Providers,
        super::ProvidersSubpage::Main,
        "Accounts",
        "sign in api keys api key anthropic api openai api gemini api openrouter claude codex chatgpt antigravity",
    ),
    (
        SettingsPage::Providers,
        super::ProvidersSubpage::Main,
        "Daily spending and session token limits",
        "budget cost usage quota limits local",
    ),
];

fn matching_search_destinations(
    query: &str,
) -> Vec<&'static (SettingsPage, super::ProvidersSubpage, &'static str, &'static str)> {
    let q = query.to_ascii_lowercase();
    SEARCH_DESTINATIONS
        .iter()
        .filter(|&&(page, _, label, aliases)| {
            let hay = format!(
                "{} {} {}",
                page.label().to_ascii_lowercase(),
                label.to_ascii_lowercase(),
                aliases
            );
            q.split_whitespace().all(|tok| hay.contains(tok))
        })
        .collect()
}

fn auto_format_label(mode: AutoFormatMode) -> &'static str {
    match mode {
        AutoFormatMode::Off => "Off",
        AutoFormatMode::Offline => "Offline only",
        AutoFormatMode::Online => "Offline + online lookup",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_accept_what_people_type() {
        assert_eq!(parse_cost(""), Ok(None));
        assert_eq!(parse_cost("$2.50"), Ok(Some(2.5)));
        assert_eq!(parse_cost("0"), Err(()));
        assert_eq!(parse_cost("inf"), Err(()));
        assert_eq!(parse_tokens("1,000,000"), Ok(Some(1_000_000)));
        assert_eq!(parse_tokens("lots"), Err(()));
    }

    #[test]
    fn usage_names_a_price_only_when_there_is_one() {
        let mut used = UsageTotals {
            input_tokens: 1_234_000,
            output_tokens: 567,
            ..Default::default()
        };
        assert_eq!(describe_usage(&used), "1,234,567 tokens");
        used.cost_usd = 1.5;
        assert_eq!(describe_usage(&used), "$1.50, 1,234,567 tokens");
    }

    #[test]
    fn search_finds_models_on_this_mac_subpage_for_all_aliases() {
        for alias in [
            "local", "offline", "download", "delete", "memory", "storage", "unload", "gemma",
            "qwen", "medgemma",
        ] {
            let hits = matching_search_destinations(alias);
            assert!(
                hits.iter().any(|&&(page, subpage, label, _)| {
                    page == SettingsPage::Providers
                        && subpage == super::super::ProvidersSubpage::Models
                        && label == "Models on this Mac"
                }),
                "expected 'Models on this Mac' for search term {alias:?}"
            );
        }
    }

    #[test]
    fn dual_screening_guard_omits_local_and_reports_two_builtin_conflict() {
        let connected = [ProviderKind::Local, ProviderKind::OpenRouter];
        assert_eq!(
            secondary_provider_choices(&connected, true),
            vec![ProviderKind::OpenRouter]
        );
        assert_eq!(
            secondary_provider_choices(&connected, false),
            vec![ProviderKind::Local, ProviderKind::OpenRouter]
        );
        assert!(secondary_provider_choices(&[ProviderKind::Local], true).is_empty());

        let mut s = AppSettings::default();
        s.primary_provider = "local".into();
        s.primary_model = Some("qwen3.5-9b".into());
        s.secondary_provider = Some("local".into());
        s.secondary_model = Some("qwen3.5-4b".into());
        s.local_endpoint = LocalEndpointConfig::BuiltIn;
        let catalog = locus_ai::ProviderModels::default();
        assert_eq!(
            dual_conflict(&s, &catalog),
            Some(crate::ai_bridge::DualConflict::TwoBuiltIn)
        );
        assert_eq!(
            dual_conflict_message(crate::ai_bridge::DualConflict::TwoBuiltIn),
            "Only one model on this Mac can screen at a time. Choose another provider for the second screener."
        );
        assert_eq!(
            send_images_tooltip(&s),
            "Models on this Mac read text only."
        );

        s.local_endpoint = LocalEndpointConfig::Ollama;
        assert_eq!(dual_conflict(&s, &catalog), None);
        assert_ne!(
            send_images_tooltip(&s),
            "Models on this Mac read text only."
        );
    }
}
