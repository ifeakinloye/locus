//! Full-window onboarding: three fast steps that fade and glide into one another, then dissolve
//! into the app.
//!
//! 1. **Providers** — connect an AI provider (direct API keys, OpenRouter, CLI, or local model).
//! 2. **Folder** — choose where projects keep their PDFs.
//! 3. **Start** — create a project or try the tutorial project (skipped on replay over an existing
//!    library).

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnimationExt, AnyElement, App, AppContext, Context, Div, Entity, Focusable, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, PathPromptOptions,
    SpringAnimation, SpringConfig, StatefulInteractiveElement, Styled, Subscription, Task, Window,
    div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_kit_assets::IconName;
use locus_ai::{
    ApiKeyStore, BuiltInBlurSpec, BuiltInCardView, LocalServerState, OpenRouterCredit, ProviderKind,
};
use locus_core::LocalEndpointConfig;

use crate::ai_bridge::{
    CARD_PROVIDERS, CredentialSource, OnboardingProviderView, ProviderConnection, parse_provider,
    provider_display_name, provider_id,
};
use crate::app::LocusApp;
use crate::appearance_ui::FontPickerControl;
use crate::library_folder::{
    count_subfolders_with_pdfs, default_library_folder, display_folder_path,
};
use crate::modals::{ModalKind, SettingsPage};
use crate::onboarding_blur::{
    BlurCache, FolderStatusTone, GroupSpec, ProviderCardSpec, ProviderRowSpec, ProviderSetupKind,
    ProviderSetupSpec, Pyramid, blur_layer, cubic_bezier,
};
use crate::provider_card::{
    ProviderCardHost, row_summary_with_builtin, save_custom_local_endpoint, showing_builtin_local,
};
use crate::provider_limits::DEFAULT_CUSTOM_LOCAL_URL;
use crate::theme::{Palette, grain_layer};
use crate::ui::{
    ButtonKind, button, field, icon, text_field, tooltip, tooltip_always,
};

pub(crate) fn builtin_download_started(view: &BuiltInCardView) -> bool {
    matches!(
        view,
        BuiltInCardView::Downloading { .. }
            | BuiltInCardView::Verifying { .. }
            | BuiltInCardView::Paused { .. }
    )
}

pub const ONBOARDING_DONE_PREF: &str = "onboarding_done";

const API_KEY_PROVIDERS: [ProviderKind; 4] = [
    ProviderKind::AnthropicApi,
    ProviderKind::OpenAiApi,
    ProviderKind::GeminiApi,
    ProviderKind::OpenRouter,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingStep {
    Providers,
    Folder,
    Start,
}

impl OnboardingStep {
    pub fn index(self) -> usize {
        match self {
            Self::Providers => 0,
            Self::Folder => 1,
            Self::Start => 2,
        }
    }

    const ALL: [Self; 3] = [Self::Providers, Self::Folder, Self::Start];

    fn name(self) -> &'static str {
        match self {
            Self::Providers => "AI provider",
            Self::Folder => "Library folder",
            Self::Start => "Start screening",
        }
    }

    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub fn prev(self) -> Option<Self> {
        self.index().checked_sub(1).map(|i| Self::ALL[i])
    }
}

/// Kept for `app.rs` Escape handling compatibility; onboarding no longer opens popups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingPopup {}

pub struct OnboardingState {
    pub step: OnboardingStep,
    pub outgoing: Option<OnboardingStep>,
    /// Cancelled when another navigation supersedes the pending pictures.
    preparing: Option<Task<()>>,
    /// Preserve a partially focused step if navigation interrupts its entrance.
    exit_from: Stack,
    /// Reversing direction before the old step disappears resumes its current pose.
    returning: Option<Stack>,
    /// +1 when moving forward (enters from bottom), -1 when going back (enters from top).
    pub direction: f32,
    /// The step before this one, so the progress bars can fill or empty from it.
    previous: OnboardingStep,
    pub is_replay: bool,
    /// Always `None`; kept for `app.rs` compatibility.
    pub open_popup: Option<OnboardingPopup>,
    /// Kept for `modals/settings.rs` custom-font refresh compatibility.
    pub font_picker: FontPickerControl,
    pub selected_provider: ProviderKind,
    pub provider_view: OnboardingProviderView,
    pub confirm_remove_key: bool,
    pub confirm_sign_out: Option<ProviderKind>,
    pub openrouter_key: Entity<InputState>,
    pub local_url: Entity<InputState>,
    pub local_ctx: Entity<InputState>,
    pub local_error: Option<String>,
    /// The folder that will hold the project folders.
    pub folder_path: PathBuf,
    /// Where a new folder will be created in the `New folder` tab.
    pub folder_parent: PathBuf,
    /// Which view of the folder card is showing.
    pub folder_view: FolderView,
    /// What is in it, read when it changes rather than on every frame.
    folder_contents: FolderContents,
    /// Short confirmation shown in the Browse footer right after creating a folder.
    folder_created_notice: Option<String>,
    pub folder_name_input: Entity<InputState>,
    pub error_message: Option<String>,
    /// The blurred pictures of the steps in motion.
    blur: BlurCache,
    /// When the current step, or the way out, was first drawn.
    transition_started: Cell<Option<Instant>>,
    /// Set once onboarding is finished and only dissolving over the app.
    departure: Option<Departure>,
    _subs: Vec<Subscription>,
}

/// What the finished step showed, kept because the button that finished it can change the app.
struct Departure {
    steps: usize,
}

impl OnboardingState {
    pub fn new(
        is_replay: bool,
        primary_provider: ProviderKind,
        library_folder: Option<&str>,
        window: &mut Window,
        cx: &mut Context<LocusApp>,
    ) -> Self {
        let font_picker = FontPickerControl::new(window, cx);
        let openrouter_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("sk-or-v1-...")
                .masked(true)
        });
        let local_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(DEFAULT_CUSTOM_LOCAL_URL)
                .default_value(DEFAULT_CUSTOM_LOCAL_URL)
        });
        let local_ctx = cx.new(|cx| InputState::new(window, cx).placeholder("Context tokens"));
        let folder_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        let folder_path = library_folder.map_or_else(default_library_folder, PathBuf::from);
        let local_url_for_ctx = local_url.clone();
        let local_ctx_for_url = local_ctx.clone();
        let subs = vec![
            cx.subscribe_in(&openrouter_key, window, |this, input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let input = input.clone();
                    this.verify_and_save_openrouter_key(input, window, cx);
                } else if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&local_url, window, move |this, input, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let url = input.clone();
                    let ctx = local_ctx_for_url.clone();
                    save_custom_local_endpoint(
                        this,
                        ProviderCardHost::Onboarding,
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
                        ProviderCardHost::Onboarding,
                        &url,
                        &ctx,
                        window,
                        cx,
                    );
                } else if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&folder_name_input, window, |this, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.create_onboarding_folder(window, cx);
                } else if let InputEvent::Change = event {
                    if let Some(st) = &mut this.onboarding {
                        st.error_message = None;
                    }
                    cx.notify();
                }
            }),
        ];
        Self {
            step: OnboardingStep::Providers,
            outgoing: None,
            preparing: None,
            exit_from: [Pose::REST; LAYERS],
            returning: None,
            direction: 1.0,
            previous: OnboardingStep::Providers,
            is_replay,
            open_popup: None,
            font_picker,
            selected_provider: primary_provider,
            provider_view: OnboardingProviderView::List,
            confirm_remove_key: false,
            confirm_sign_out: None,
            openrouter_key,
            local_url,
            local_ctx,
            local_error: None,
            folder_contents: FolderContents::of(&folder_path),
            folder_parent: default_folder_parent(&folder_path),
            folder_view: FolderView::Browse,
            folder_path,
            folder_created_notice: None,
            folder_name_input,
            error_message: None,
            blur: BlurCache::default(),
            transition_started: Cell::new(None),
            departure: None,
            _subs: subs,
        }
    }

    pub fn is_typing(&self, window: &Window, cx: &Context<LocusApp>) -> bool {
        [
            &self.openrouter_key,
            &self.local_url,
            &self.local_ctx,
            &self.folder_name_input,
        ]
        .iter()
        .any(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    fn use_folder(&mut self, path: PathBuf) {
        self.folder_contents = FolderContents::of(&path);
        self.folder_parent = default_folder_parent(&path);
        self.folder_path = path;
        self.folder_created_notice = None;
        self.error_message = None;
    }

    pub fn set_folder_view(&mut self, view: FolderView) {
        self.folder_view = view;
        self.error_message = None;
        match view {
            FolderView::Browse => {
                self.folder_contents = FolderContents::of(&self.folder_path);
            }
            FolderView::New => {
                self.folder_created_notice = None;
            }
        }
    }

    /// All groups sample one clock. Don't spend any of the transition waiting
    /// for the background renderer, or start a separate dismissal timer.
    fn elapsed(&self, now: Instant) -> Duration {
        if self.preparing.is_some() {
            return Duration::ZERO;
        }
        let at = self.transition_started.get().unwrap_or(now);
        self.transition_started.set(Some(at));
        now.saturating_duration_since(at)
    }

    fn arriving(&self, ms: f32) -> Stack {
        if let Some(start) = self.returning {
            let progress = 1.0 - arrival_remaining(ms / IN_MS as f32);
            start.map(|pose| pose.towards_rest(progress))
        } else {
            entrances(ms, self.direction)
        }
    }

    fn departing(&self, ms: f32) -> Stack {
        let pose = Pose::leaving(ms / OUT_MS as f32, self.direction);
        self.exit_from.map(|start| pose.applied_to(start))
    }

    fn freeze(&mut self, now: Instant, target: Option<OnboardingStep>) {
        let ms = self.elapsed(now).as_secs_f32() * 1000.0;
        let returning = (self.outgoing.is_some() && self.outgoing == target && ms < OUT_MS as f32)
            .then(|| self.departing(ms));
        self.exit_from = self.arriving(ms);
        self.returning = returning;
        self.transition_started.set(None);
    }
}

// --- Step transitions -----------------------------------------------------------------------

const IN_TRAVEL: f32 = 100.0;
const OUT_TRAVEL: f32 = 128.0;
const OUT_MS: u64 = 400;
const IN_MS: u64 = 880;
const START_MS: [u64; 5] = [140, 305, 465, 565, 655];
const LAYERS: usize = START_MS.len();
type Stack = [Pose; LAYERS];

fn arrival_remaining(t: f32) -> f32 {
    let r = 1.0 - t.clamp(0., 1.);
    r * r * (0.75 + 0.25 * r)
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn span(phase: f32, from: f32, to: f32) -> f32 {
    ((phase - from) / (to - from)).clamp(0.0, 1.0)
}

const ENTRANCE_MS: u64 = START_MS[LAYERS - 1] + IN_MS;

/// How one rendering of a step moves.
#[derive(Clone, Copy)]
struct Motion {
    poses: Stack,
    /// The step that is leaving. It is only fading out, so it holds no live inputs.
    leaving: bool,
    still: bool,
}

fn entrances(ms: f32, dir: f32) -> Stack {
    // On Back the stack comes down from above. Lead with the bottom row
    // so the buttons never pass through the card.
    const BOTTOM: usize = 2;
    std::array::from_fn(|i| {
        let beat = if dir < 0. {
            BOTTOM.saturating_sub(i)
        } else {
            i
        };
        Pose::entering((ms - START_MS[beat] as f32) / IN_MS as f32, dir)
    })
}

type Pictures<const N: usize = 3> = [Option<Arc<Pyramid>>; N];

/// Where a group is at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    y: f32,
    /// How blurred, from 0 to 1.
    blur: f32,
    opacity: f32,
}

impl Pose {
    const REST: Self = Self {
        y: 0.0,
        blur: 0.0,
        opacity: 1.0,
    };

    fn entering(local: f32, dir: f32) -> Self {
        let t = local.clamp(0.0, 1.0);
        Self {
            y: dir * IN_TRAVEL * arrival_remaining(t),
            blur: 1.0 - span(t, 0.0, 0.59),
            opacity: smooth(span(t, 0.0, 0.74)),
        }
    }

    fn leaving(delta: f32, dir: f32) -> Self {
        let t = delta.clamp(0.0, 1.0);
        Self {
            y: -dir * OUT_TRAVEL * t * t * (0.65 + 0.35 * t),
            blur: t,
            opacity: 1.0 - smooth(t),
        }
    }

    fn towards_rest(self, progress: f32) -> Self {
        Self {
            y: self.y * (1.0 - progress),
            blur: self.blur * (1.0 - progress),
            opacity: self.opacity + (1.0 - self.opacity) * progress,
        }
    }

    fn applied_to(self, start: Self) -> Self {
        Self {
            y: start.y + self.y,
            blur: start.blur + (1.0 - start.blur) * self.blur,
            opacity: start.opacity * self.opacity,
        }
    }
}

/// Move one group of a step, in or out. `order` staggers the way in.
fn enter(
    id: &'static str,
    order: usize,
    m: Motion,
    picture: Option<Arc<Pyramid>>,
    content: impl IntoElement,
) -> AnyElement {
    let pose = m.poses[order];
    let layers = picture
        .as_ref()
        .map_or([pose.opacity, 0., 0., 0., 0.], |p| {
            p.opacities(pose.blur, pose.opacity)
        });
    let live = div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .opacity(layers[0])
        .child(content);
    div()
        .id(id)
        .relative()
        .top(px(pose.y))
        .w_full()
        .child(live)
        .when_some(picture, |el, picture| {
            el.children(layers[1..].iter().enumerate().filter(|&(_i, &alpha)| alpha > 0.0).map(|(i, &alpha)| div()
                        .absolute()
                        .inset_0()
                        .opacity(alpha)
                        .child(blur_layer(&picture, i))))
        })
        .into_any_element()
}

// --- The way into the app -------------------------------------------------------------------

const FINISH_MS: u64 = 440;
const FINISH_TRAVEL: f32 = 112.0;

/// The finished onboarding at one instant of its way out.
#[derive(Clone, Copy)]
struct Dissolve {
    chrome: f32,
    backdrop: f32,
    step: Pose,
}

impl Dissolve {
    fn at(delta: f32) -> Self {
        let ease = |t| cubic_bezier(0.4, 0.0, 0.6, 1.0, t);
        let gone = (delta / 0.9).clamp(0.0, 1.0);
        let exit = Pose::leaving(gone, 1.0);
        Self {
            chrome: 1.0 - ease(delta / 0.45),
            backdrop: 1.0 - ease((delta - 0.15) / 0.85),
            step: Pose {
                y: exit.y * (FINISH_TRAVEL / OUT_TRAVEL),
                ..exit
            },
        }
    }
}

// --- The library folder ---------------------------------------------------------------------

pub(crate) const FOLDER_HEADER_H: f32 = 48.0;
pub(crate) const FOLDER_BODY_H: f32 = 76.0;
pub(crate) const FOLDER_FOOTER_H: f32 = 44.0;
pub(crate) const FOLDER_SEG_W: f32 = 92.0;
pub(crate) const FOLDER_TRACK_PAD: f32 = 2.0;
pub(crate) const FOLDER_TRACK_H: f32 = 28.0;
#[cfg(target_os = "macos")]
pub(crate) const OPEN_FOLDER_LABEL: &str = "Show in Finder";
#[cfg(target_os = "windows")]
pub(crate) const OPEN_FOLDER_LABEL: &str = "Show in Explorer";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) const OPEN_FOLDER_LABEL: &str = "Show in folder";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderView {
    Browse,
    New,
}

/// What the chosen folder holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FolderContents {
    Missing,
    /// Project folders with PDFs in them.
    Projects(usize),
    Ready,
}

impl FolderContents {
    fn of(path: &Path) -> Self {
        if !path.exists() {
            return Self::Missing;
        }
        match count_subfolders_with_pdfs(path) {
            0 => Self::Ready,
            n => Self::Projects(n),
        }
    }

    pub(crate) fn line(self) -> String {
        match self {
            Self::Missing => "Folder will be created when you continue".into(),
            Self::Projects(1) => "1 project folder with PDFs ready to sync".into(),
            Self::Projects(n) => format!("{n} project folders with PDFs ready to sync"),
            Self::Ready => "New projects will be saved here.".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FolderPreview {
    Empty,
    Creates(PathBuf),
    Invalid(String),
}

fn default_folder_parent(path: &Path) -> PathBuf {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path)
        .to_path_buf()
}

fn folder_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || display_folder_path(path),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn validate_new_folder_name(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a folder name.".into());
    }
    if name == "." || name == ".." || name.contains(['/', '\\']) {
        return Err("Use a name without slashes.".into());
    }
    let folder = parent.join(name);
    if folder.exists() {
        return Err("A folder or file with that name already exists.".into());
    }
    Ok(folder)
}

fn preview_new_folder(parent: &Path, raw: &str) -> FolderPreview {
    if raw.trim().is_empty() {
        return FolderPreview::Empty;
    }
    match validate_new_folder_name(parent, raw) {
        Ok(folder) => FolderPreview::Creates(folder),
        Err(message) => FolderPreview::Invalid(message),
    }
}

fn create_folder_in(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let folder = validate_new_folder_name(parent, name)?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("Couldn't create the folder. {e}"))?;
    Ok(folder)
}

fn folder_footer_state(
    view: FolderView,
    contents: FolderContents,
    created_notice: Option<&str>,
    parent: &Path,
    raw_name: &str,
    error_message: Option<&str>,
) -> (String, FolderStatusTone) {
    match view {
        FolderView::Browse => {
            if let Some(notice) = created_notice {
                (notice.to_string(), FolderStatusTone::Good)
            } else if matches!(contents, FolderContents::Projects(_)) {
                (contents.line(), FolderStatusTone::Good)
            } else {
                (contents.line(), FolderStatusTone::Muted)
            }
        }
        FolderView::New => {
            if let Some(err) = error_message {
                return (err.to_string(), FolderStatusTone::Error);
            }
            match preview_new_folder(parent, raw_name) {
                FolderPreview::Empty => (
                    "Enter a name to create a folder.".into(),
                    FolderStatusTone::Muted,
                ),
                FolderPreview::Creates(path) => (
                    format!("Creates {}", display_folder_path(&path)),
                    FolderStatusTone::Muted,
                ),
                FolderPreview::Invalid(msg) => (msg, FolderStatusTone::Error),
            }
        }
    }
}

fn api_keys_summary(connected: usize, warning: bool) -> String {
    if connected > 0 {
        format!("{connected} connected")
    } else if warning {
        "Needs attention".into()
    } else {
        "Add key".into()
    }
}

const PROVIDERS_HEADING: Title = (
    "Connect an AI provider",
    Some(
        "Screen full-text PDFs against your criteria. Analysis sends paper content to the provider you choose.",
    ),
);
const FOLDER_HEADING: Title = (
    "Choose a folder for Locus",
    Some(
        "Each project becomes a folder here for its PDFs. Drop files into a project folder and Locus adds them automatically.",
    ),
);
const START_HEADING: Title = ("Start screening", None);

type Title = (&'static str, Option<&'static str>);

fn heading(
    id: &'static str,
    (title, lede): Title,
    m: Motion,
    picture: Option<Arc<Pyramid>>,
    t: Palette,
) -> AnyElement {
    let block = div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(crate::ui::ui_px(28.))
                .line_height(crate::ui::ui_px(34.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .when_some(lede, |el, lede| {
            el.child(
                div()
                    .max_w(px(480.))
                    .text_center()
                    .text_size(crate::ui::ui_px(14.))
                    .line_height(crate::ui::ui_px(20.))
                    .text_color(t.text_secondary)
                    .child(lede),
            )
        });
    enter(id, 0, m, picture, block)
}

fn column() -> Div {
    div().w_full().flex().flex_col().items_center().gap(px(18.))
}

fn well(t: Palette) -> Div {
    div()
        .w_full()
        .rounded(px(12.))
        .bg(t.glass_card_bg)
        .when(t.glass_active, |el| {
            el.border(px(0.5)).border_color(t.island_ring)
        })
        .px(px(16.))
        .py(px(4.))
        .flex()
        .flex_col()
}

fn hairline(t: Palette) -> Div {
    div().h(px(1.)).bg(t.hover_fill)
}

impl LocusApp {
    pub fn open_onboarding(
        &mut self,
        is_replay: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_rail_menus();
        self.finished_onboarding = None;
        let primary =
            parse_provider(&self.settings.primary_provider).unwrap_or(ProviderKind::Claude);
        let mut state = OnboardingState::new(
            is_replay,
            primary,
            self.settings.library_folder.as_deref(),
            window,
            cx,
        );
        if let LocalEndpointConfig::Custom {
            base_url,
            context_tokens,
        } = &self.settings.local_endpoint
        {
            let url = base_url.clone();
            let ctx_str = context_tokens.map(|n| n.to_string()).unwrap_or_default();
            state
                .local_url
                .update(cx, |i, cx| i.set_value(url, window, cx));
            state
                .local_ctx
                .update(cx, |i, cx| i.set_value(ctx_str, window, cx));
        }
        state.local_error = None;
        self.onboarding = Some(state);
        self.refresh_provider_auth(cx);
        self.refresh_builtin_models(cx);
        self.refresh_local_server(cx);
        if !self.accounts.models_loaded && !self.accounts.models_checking {
            self.refresh_provider_models(cx);
        }
        self.prepare_onboarding_blur(false, cx);
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    /// Replaying over an existing library leaves out "Start screening".
    fn onboarding_step_count(&self, is_replay: bool) -> usize {
        if is_replay && (self.workspace.is_some() || !self.projects.is_empty()) {
            2
        } else {
            3
        }
    }

    fn step_count(&self, state: &OnboardingState) -> usize {
        match &state.departure {
            Some(departure) => departure.steps,
            None => self.onboarding_step_count(state.is_replay),
        }
    }

    fn go_to_onboarding_step(&mut self, target: OnboardingStep, cx: &mut Context<Self>) {
        let animate = !self.settings.disable_animations && !cx.reduce_motion();
        let now = cx.background_executor().now();
        let Some(state) = &mut self.onboarding else {
            return;
        };
        if state.step == target {
            return;
        }
        state.freeze(now, Some(target));
        if target == OnboardingStep::Folder {
            state.set_folder_view(FolderView::Browse);
        }
        state.direction = if target.index() > state.step.index() {
            1.0
        } else {
            -1.0
        };
        state.previous = state.step;
        state.outgoing = animate.then_some(state.step);
        state.step = target;
        state.open_popup = None;
        state.error_message = None;
        if target == OnboardingStep::Providers {
            self.refresh_provider_auth(cx);
            self.refresh_builtin_models(cx);
            self.refresh_local_server(cx);
            if !self.accounts.models_loaded && !self.accounts.models_checking {
                self.refresh_provider_models(cx);
            }
        }
        self.prepare_onboarding_blur(false, cx);
        cx.notify();
    }

    fn onboarding_layer(&mut self, finishing: bool) -> Option<&mut OnboardingState> {
        if finishing {
            self.finished_onboarding.as_mut()
        } else {
            self.onboarding.as_mut()
        }
    }

    /// Take one snapshot per navigation. Provider replies and other notifications
    /// can update the live controls without rasterizing or replacing a moving layer.
    fn prepare_onboarding_blur(&mut self, finishing: bool, cx: &mut Context<Self>) {
        if self.settings.disable_animations || cx.reduce_motion() {
            return;
        }
        let state = if finishing {
            &self.finished_onboarding
        } else {
            &self.onboarding
        };
        let Some(state) = state else { return };
        let current = state.step;
        let steps = [Some(current), state.outgoing];
        let specs = steps
            .into_iter()
            .flatten()
            .map(|step| (step.index(), self.step_specs(step, state, cx)))
            .collect::<Vec<_>>();
        let work = state.blur.prepare(
            specs,
            self.palette,
            self.active_font_family(),
            cx.background_executor(),
        );
        let task = cx.spawn(async move |this, cx| {
            let cache = work.await;
            let _ = this.update(cx, |app, cx| {
                if let Some(state) = app.onboarding_layer(finishing) {
                    state.blur = cache;
                    state.preparing = None;
                    cx.notify();
                }
            });
        });
        if let Some(state) = self.onboarding_layer(finishing) {
            state.preparing = Some(task);
        }
    }

    fn any_provider_ready(&self, builtin_downloading: bool) -> bool {
        self.accounts.any_connected()
            || API_KEY_PROVIDERS
                .into_iter()
                .any(|k| self.accounts.is_connected(k))
            || builtin_downloading
    }

    /// One picture per independently moving layer, in layout order.
    fn step_specs(
        &self,
        step: OnboardingStep,
        state: &OnboardingState,
        cx: &mut Context<Self>,
    ) -> Vec<GroupSpec> {
        let heading = |(title, lede): Title| GroupSpec::Heading { title, lede };
        match step {
            OnboardingStep::Providers => {
                let builtin_view = self.builtin_view(ProviderCardHost::Onboarding);
                let builtin_downloading = builtin_download_started(&builtin_view);
                let api_connected_count = API_KEY_PROVIDERS
                    .into_iter()
                    .filter(|&k| self.accounts.is_connected(k))
                    .count();
                let api_warning = API_KEY_PROVIDERS.into_iter().any(|k| {
                    row_summary_with_builtin(&self.accounts, k, &self.settings.local_endpoint, None)
                        .warning
                });
                let card_spec = match state.provider_view {
                    OnboardingProviderView::List => {
                        let mut rows = vec![ProviderRowSpec {
                            id: "api_keys",
                            name: "API keys",
                            billing: "API",
                            is_api: true,
                            status: api_keys_summary(api_connected_count, api_warning),
                            ready: api_connected_count > 0,
                            warning: api_warning && api_connected_count == 0,
                        }];
                        for kind in CARD_PROVIDERS {
                            if kind.uses_api_key() {
                                continue;
                            }
                            let summary = row_summary_with_builtin(
                                &self.accounts,
                                kind,
                                &self.settings.local_endpoint,
                                (kind == ProviderKind::Local).then_some(&builtin_view),
                            );
                            rows.push(ProviderRowSpec {
                                id: provider_id(kind),
                                name: provider_display_name(kind),
                                billing: summary.billing_label,
                                is_api: summary.is_api,
                                status: summary.status_label.to_string(),
                                ready: summary.ready,
                                warning: summary.warning,
                            });
                        }
                        ProviderCardSpec::List(rows)
                    }
                    OnboardingProviderView::ApiKeys => {
                        let rows = API_KEY_PROVIDERS
                            .into_iter()
                            .map(|kind| {
                                let summary = row_summary_with_builtin(
                                    &self.accounts,
                                    kind,
                                    &self.settings.local_endpoint,
                                    None,
                                );
                                ProviderRowSpec {
                                    id: provider_id(kind),
                                    name: provider_display_name(kind),
                                    billing: "",
                                    is_api: false,
                                    status: summary.status_label.to_string(),
                                    ready: summary.ready,
                                    warning: summary.warning,
                                }
                            })
                            .collect();
                        ProviderCardSpec::ApiKeys {
                            status: api_keys_summary(api_connected_count, api_warning),
                            ready: api_connected_count > 0,
                            warning: api_warning && api_connected_count == 0,
                            rows,
                        }
                    }
                    OnboardingProviderView::Setup(kind) => {
                        let is_builtin = kind == ProviderKind::Local && showing_builtin_local(self);
                        let summary = row_summary_with_builtin(
                            &self.accounts,
                            kind,
                            &self.settings.local_endpoint,
                            (kind == ProviderKind::Local).then_some(&builtin_view),
                        );
                        let is_choose = is_builtin
                            && matches!(builtin_view, BuiltInCardView::Choose { .. });
                        let header_name = if is_choose {
                            "Choose a model"
                        } else {
                            provider_display_name(kind)
                        };
                        let conn = self.accounts.connection(kind);
                        let body = if is_builtin {
                            ProviderSetupKind::LocalBuiltIn(BuiltInBlurSpec::from_view(
                                &builtin_view,
                            ))
                        } else if kind == ProviderKind::Local {
                            let endpoint = match &self.settings.local_endpoint {
                                LocalEndpointConfig::BuiltIn | LocalEndpointConfig::Ollama => 0,
                                LocalEndpointConfig::LmStudio => 1,
                                LocalEndpointConfig::Custom { .. } => 2,
                            };
                            ProviderSetupKind::LocalExternal {
                                endpoint,
                                has_error: state.local_error.is_some()
                                    || matches!(self.accounts.local, LocalServerState::Failed(_)),
                            }
                        } else if kind.uses_api_key() {
                            let env_var = ApiKeyStore::for_kind(kind)
                                .and_then(|s| s.active_env_var())
                                .unwrap_or(match kind {
                                    ProviderKind::AnthropicApi => "ANTHROPIC_API_KEY",
                                    ProviderKind::OpenAiApi => "OPENAI_API_KEY",
                                    ProviderKind::GeminiApi => "GEMINI_API_KEY",
                                    _ => "OPENROUTER_API_KEY",
                                });
                            let is_openrouter = kind == ProviderKind::OpenRouter;
                            ProviderSetupKind::ApiKey {
                                name: provider_display_name(kind).to_string(),
                                env_var,
                                oauth: is_openrouter,
                                env_managed: matches!(
                                    &conn,
                                    ProviderConnection::Connected(acct)
                                        if acct.source == CredentialSource::Environment
                                ),
                                connected: conn.is_connected(),
                                exhausted: is_openrouter
                                    && conn.connected().is_some_and(|acct| {
                                        acct.credit == OpenRouterCredit::Exhausted
                                    }),
                                signing_in: is_openrouter
                                    && matches!(conn, ProviderConnection::SigningIn),
                                verifying: matches!(conn, ProviderConnection::Verifying),
                                typed: !state.openrouter_key.read(cx).value().trim().is_empty(),
                                has_error: matches!(conn, ProviderConnection::Failed(_)),
                            }
                        } else {
                            let button_label = match (&conn, kind) {
                                (ProviderConnection::NeedsInstall, ProviderKind::Claude) => {
                                    "Install Claude"
                                }
                                (ProviderConnection::NeedsInstall, ProviderKind::Codex) => {
                                    "Install Codex"
                                }
                                (ProviderConnection::NeedsInstall, ProviderKind::Antigravity) => {
                                    "Install Antigravity"
                                }
                                (ProviderConnection::Failed(_), _) => "Try again",
                                _ => "Sign in",
                            };
                            ProviderSetupKind::Cli {
                                needs_install: matches!(conn, ProviderConnection::NeedsInstall),
                                installing: matches!(conn, ProviderConnection::Installing),
                                signing_in: matches!(conn, ProviderConnection::SigningIn),
                                connected: conn.is_connected(),
                                has_error: matches!(conn, ProviderConnection::Failed(_)),
                                button_label,
                            }
                        };
                        ProviderCardSpec::Setup(ProviderSetupSpec {
                            id: provider_id(kind),
                            name: header_name,
                            is_api: summary.is_api,
                            status: if is_choose { "" } else { summary.status_label },
                            ready: summary.ready,
                            warning: summary.warning,
                            body,
                        })
                    }
                };
                let ready = self.any_provider_ready(builtin_downloading);
                let continue_primary = match state.provider_view {
                    OnboardingProviderView::List => true,
                    OnboardingProviderView::ApiKeys => api_connected_count > 0,
                    OnboardingProviderView::Setup(kind) => {
                        self.accounts.is_connected(kind)
                            || (kind == ProviderKind::Local && builtin_downloading)
                    }
                };
                vec![
                    heading(PROVIDERS_HEADING),
                    GroupSpec::Providers(card_spec),
                    GroupSpec::ProvidersFooter {
                        show_back: false,
                        later: !ready,
                        next: "Continue",
                        enabled: ready,
                        primary: continue_primary,
                    },
                ]
            }
            OnboardingStep::Folder => {
                let last = self.step_count(state) == 2;
                let raw_name = state.folder_name_input.read(cx).value().to_string();
                let (status, status_tone) = folder_footer_state(
                    state.folder_view,
                    state.folder_contents,
                    state.folder_created_notice.as_deref(),
                    &state.folder_parent,
                    &raw_name,
                    state.error_message.as_deref(),
                );
                let new_tab = state.folder_view == FolderView::New;
                vec![
                    heading(FOLDER_HEADING),
                    GroupSpec::Folder {
                        new_tab,
                        name: folder_name(&state.folder_path),
                        display_path: display_folder_path(&state.folder_path),
                        parent_display_path: display_folder_path(&state.folder_parent),
                        new_name: raw_name,
                        status,
                        status_tone,
                        show_reset: !new_tab && state.folder_path != default_library_folder(),
                        show_open: !new_tab && state.folder_contents != FolderContents::Missing,
                        show_missing_icon: !new_tab
                            && state.folder_created_notice.is_none()
                            && state.folder_contents == FolderContents::Missing,
                    },
                    GroupSpec::FolderFooter {
                        later: !last,
                        next: if last { "Done" } else { "Continue" },
                    },
                ]
            }
            OnboardingStep::Start => {
                let demo = self.scripted_chat;
                let mut groups = vec![heading(START_HEADING)];
                if demo {
                    groups.push(GroupSpec::StartAction("Enter demo", true));
                }
                groups.push(GroupSpec::StartAction("Create project", !demo));
                groups.push(GroupSpec::StartAction("Try tutorial project", false));
                groups.push(GroupSpec::QuietAction("Back"));
                groups
            }
        }
    }

    /// Adopt the explicitly connected provider during initial onboarding only.
    /// Replay preserves existing provider and model choices.
    fn commit_onboarding_provider(&mut self, cx: &mut Context<Self>) {
        let Some((selected, is_replay)) = self
            .onboarding
            .as_ref()
            .filter(|st| st.step == OnboardingStep::Providers)
            .map(|st| (st.selected_provider, st.is_replay))
        else {
            return;
        };
        if is_replay {
            return;
        }
        let chosen = if self.accounts.is_connected(selected) {
            Some(selected)
        } else {
            self.accounts
                .connected_providers()
                .into_iter()
                .next()
                .or_else(|| {
                    API_KEY_PROVIDERS
                        .into_iter()
                        .find(|&k| self.accounts.is_connected(k))
                })
        };
        let Some(kind) = chosen else {
            let view = self.builtin_view(ProviderCardHost::Onboarding);
            if matches!(
                view,
                BuiltInCardView::Downloading { .. } | BuiltInCardView::Verifying { .. }
            ) {
                self.builtin.adopt_local_when_ready = true;
            }
            return;
        };
        let id = provider_id(kind);
        self.mark_provider_chosen();
        if self.settings.primary_provider != id {
            self.update_settings(
                |s| {
                    s.primary_provider = id.to_string();
                    s.primary_model = None;
                },
                cx,
            );
        }
    }

    fn commit_onboarding_folder(&mut self, cx: &mut Context<Self>) -> bool {
        if self.scripted_chat {
            return true;
        }
        let Some(path) = self.onboarding.as_ref().map(|st| st.folder_path.clone()) else {
            return true;
        };
        match self.set_library_folder(path, cx) {
            Ok(()) => true,
            Err(message) => {
                if let Some(st) = &mut self.onboarding {
                    st.error_message = Some(message);
                }
                cx.notify();
                false
            }
        }
    }

    pub fn advance_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_onboarding_provider(cx);
        let choosing_folder = self
            .onboarding
            .as_ref()
            .is_some_and(|st| st.step == OnboardingStep::Folder);
        if choosing_folder && !self.commit_onboarding_folder(cx) {
            return;
        }
        self.leave_onboarding_step(window, cx);
    }

    fn choose_onboarding_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    if let Some(st) = &mut this.onboarding {
                        st.use_folder(path);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn choose_onboarding_parent(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose parent folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    if let Some(st) = &mut this.onboarding {
                        st.folder_parent = path;
                        st.error_message = None;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn reset_onboarding_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(st) = &mut self.onboarding {
            st.use_folder(default_library_folder());
            cx.notify();
        }
    }

    fn set_onboarding_folder_view(
        &mut self,
        view: FolderView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = &mut self.onboarding else {
            return;
        };
        if state.folder_view == view {
            if view == FolderView::New {
                let input = state.folder_name_input.clone();
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            return;
        }
        state.set_folder_view(view);
        if view == FolderView::New {
            let input = state.folder_name_input.clone();
            input.update(cx, |input, cx| {
                input.focus(window, cx);
            });
        } else {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn create_onboarding_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = &mut self.onboarding else {
            return;
        };
        if state.step != OnboardingStep::Folder || state.folder_view != FolderView::New {
            return;
        }
        let name = state.folder_name_input.read(cx).value().to_string();
        match create_folder_in(&state.folder_parent, &name) {
            Ok(folder) => {
                let created_name = folder_name(&folder);
                let input = state.folder_name_input.clone();
                state.use_folder(folder);
                state.folder_created_notice = Some(format!("Created {created_name}"));
                state.folder_view = FolderView::Browse;
                input.update(cx, |input, cx| input.set_value("", window, cx));
                self.focus_handle.focus(window, cx);
            }
            Err(message) => state.error_message = Some(message),
        }
        cx.notify();
    }

    /// No-op compatibility method kept for `app.rs` key handler until cleanup.
    pub fn step_tour_scene(&mut self, _delta: isize, _cx: &mut Context<Self>) {}

    fn leave_onboarding_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((step, is_replay)) = self.onboarding.as_ref().map(|st| (st.step, st.is_replay))
        else {
            return;
        };
        match step.next() {
            Some(next) if next.index() < self.onboarding_step_count(is_replay) => {
                self.go_to_onboarding_step(next, cx);
            }
            Some(_) => self.finish_onboarding(window, cx),
            None => {
                self.finish_onboarding(window, cx);
                if !self.scripted_chat {
                    self.open_modal(ModalKind::NewProject, window, cx);
                }
            }
        }
    }

    pub fn retreat_onboarding(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.onboarding.as_ref().and_then(|st| st.step.prev()) {
            self.go_to_onboarding_step(prev, cx);
        }
    }

    pub fn finish_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_onboarding(window, cx) {
            self.open_settings_page(SettingsPage::General, window, cx);
        }
    }

    pub fn leave_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let finished = self.onboarding.take();
        let was_replay = finished.as_ref().is_some_and(|st| st.is_replay);
        if !was_replay {
            self.maybe_auto_adopt_provider(cx);
        }
        let _ = self.store.set_pref(ONBOARDING_DONE_PREF, "1");
        self.finished_onboarding = None;
        if let Some(state) = finished
            && !self.settings.disable_animations
            && !cx.reduce_motion()
        {
            self.dissolve_onboarding(state, cx);
        }
        self.focus_handle.focus(window, cx);
        cx.notify();
        was_replay
    }

    fn dissolve_onboarding(&mut self, mut state: OnboardingState, cx: &mut Context<Self>) {
        state.freeze(cx.background_executor().now(), None);
        state.departure = Some(Departure {
            steps: self.onboarding_step_count(state.is_replay),
        });
        state.outgoing = None;
        state.open_popup = None;
        self.finished_onboarding = Some(state);
        self.prepare_onboarding_blur(true, cx);
    }

    pub fn finished_onboarding_progress(&mut self, cx: &App) -> Option<f32> {
        let state = self.finished_onboarding.as_ref()?;
        let elapsed = state.elapsed(cx.background_executor().now());
        if elapsed >= Duration::from_millis(FINISH_MS) {
            self.finished_onboarding = None;
            return None;
        }
        Some(elapsed.as_secs_f32() * 1000.0 / FINISH_MS as f32)
    }

    /// Full-window onboarding view. With Liquid Glass on, the blurred desktop shows through it.
    pub fn render_onboarding(
        &mut self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.onboarding.as_mut()?;
        let now = cx.background_executor().now();
        let elapsed = state.elapsed(now);
        let still = self.settings.disable_animations || cx.reduce_motion();
        if (still || elapsed >= Duration::from_millis(OUT_MS)) && state.outgoing.take().is_some() {
            state.blur.retain_steps(&[state.step.index()]);
        }
        if !still && state.preparing.is_none() && elapsed < Duration::from_millis(ENTRANCE_MS) {
            window.request_animation_frame();
        }
        if (state.step != OnboardingStep::Folder || state.folder_view != FolderView::New)
            && state
                .folder_name_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.focus_handle.focus(window, cx);
        }
        let ms = elapsed.as_secs_f32() * 1000.0;
        let state = self.onboarding.as_ref()?;
        let motion = Motion {
            poses: if still {
                [Pose::REST; LAYERS]
            } else {
                state.arriving(ms)
            },
            leaving: false,
            still,
        };
        Some(self.onboarding_view(state, motion, ms, None, t, window, cx))
    }

    pub fn render_finished_onboarding(
        &self,
        t: Palette,
        progress: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.finished_onboarding.as_ref()?;
        let dissolve = Dissolve::at(progress?);
        window.request_animation_frame();
        let motion = Motion {
            poses: state.exit_from.map(|start| dissolve.step.applied_to(start)),
            leaving: true,
            still: true,
        };
        let view = self.onboarding_view(
            state,
            motion,
            ENTRANCE_MS as f32,
            Some(dissolve),
            t,
            window,
            cx,
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .child(crate::ui::inert(view))
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn onboarding_view(
        &self,
        state: &OnboardingState,
        motion: Motion,
        ms: f32,
        dissolve: Option<Dissolve>,
        t: Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let still = motion.still;
        let layer = || {
            div()
                .absolute()
                .inset_0()
                .px(px(24.))
                .pt(px(8.))
                .pb(px(28.))
                .flex()
                .items_center()
                .justify_center()
        };
        let sheet = || div().relative().w(px(600.)).flex_shrink_0();

        let outgoing = state.outgoing.filter(|_| !still).map(|old| {
            let gone = Motion {
                poses: state.departing(ms),
                leaving: true,
                still: true,
            };
            let leaving = layer().child(sheet().child(self.render_step(old, state, gone, t, cx)));
            div().absolute().inset_0().overflow_hidden().child(leaving)
        });

        let count = self.step_count(state);
        let bars = OnboardingStep::ALL
            .into_iter()
            .take(count)
            .enumerate()
            .map(|(idx, step)| {
                let filled = idx <= state.step.index();
                let was_filled = idx <= state.previous.index();
                let paint = div().size_full().rounded_full().bg(t.accent);
                div()
                    .id(("ob-bar", idx))
                    .w(px(36.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .tooltip(tooltip(step.name()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.commit_onboarding_provider(cx);
                        this.go_to_onboarding_step(step, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(t.switch_off_bg)
                            .map(|track| match (filled, was_filled) {
                                (false, false) => track,
                                (true, true) => track.child(paint),
                                _ if still => track.when(filled, |el| el.child(paint)),
                                _ => {
                                    let d = (ms / 300.0).min(1.0);
                                    track.child(paint.opacity(if filled { d } else { 1.0 - d }))
                                }
                            }),
                    )
            })
            .collect::<Vec<_>>();

        let header = div()
            .relative()
            .w_full()
            .h(px(44.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .children(bars)
            .when_some(dissolve, |el, d| el.opacity(d.chrome))
            .child(div().absolute().right(px(12.)).child(self.onboarding_exit(
                if state.is_replay {
                    "Back to settings"
                } else {
                    "Skip"
                },
                t,
                cx,
            )));

        let backdrop = if t.glass_active {
            t.sidebar_bg
        } else {
            t.window_solid
        };
        let grain = (t.grain_opacity > 0.001)
            .then(|| grain_layer(self.grain_image.clone(), t.grain_opacity));

        div()
            .id("onboarding-root")
            .relative()
            .size_full()
            .text_color(t.text)
            .flex()
            .flex_col()
            .map(|el| match dissolve {
                None => el.bg(backdrop).children(grain),
                Some(d) => el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(backdrop)
                        .opacity(d.backdrop)
                        .children(grain),
                ),
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(st) = &mut this.onboarding
                        && st.open_popup.is_some()
                    {
                        st.open_popup = None;
                        cx.notify();
                    }
                }),
            )
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when_some(outgoing, |el, outgoing| {
                        el.child(outgoing)
                            .child(div().absolute().inset_0().occlude())
                    })
                    .child(
                        layer().child(
                            sheet().child(self.render_step(state.step, state, motion, t, cx)),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn onboarding_exit(
        &self,
        label: &'static str,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        button("onboard-skip", label, ButtonKind::Quiet, t).on_click(cx.listener(
            |this, _, window, cx| {
                this.finish_onboarding(window, cx);
            },
        ))
    }

    fn onboarding_back(&self, t: Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        button("onboard-back", "Back", ButtonKind::Quiet, t)
            .on_click(cx.listener(|this, _, _, cx| this.retreat_onboarding(cx)))
    }

    fn onboarding_later(&self, t: Palette, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        button("onboard-later", "Set up later", ButtonKind::Quiet, t)
            .on_click(cx.listener(|this, _, window, cx| this.leave_onboarding_step(window, cx)))
    }

    fn onboarding_next(
        &self,
        label: &'static str,
        enabled: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        self.onboarding_next_kind(label, enabled, ButtonKind::Primary, t, cx)
    }

    fn onboarding_next_kind(
        &self,
        label: &'static str,
        enabled: bool,
        kind: ButtonKind,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let next = button("onboard-next", label, kind, t)
            .h(px(32.))
            .min_w(px(112.));
        if enabled {
            next.on_click(cx.listener(|this, _, window, cx| this.advance_onboarding(window, cx)))
        } else {
            next.opacity(0.4).cursor_default()
        }
    }

    fn render_step(
        &self,
        step: OnboardingStep,
        state: &OnboardingState,
        m: Motion,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = step.index();
        match step {
            OnboardingStep::Providers => {
                self.render_step_providers(state, m, state.blur.groups(index), t, cx)
            }
            OnboardingStep::Folder => {
                self.render_step_folder(state, m, state.blur.groups(index), t, cx)
            }
            OnboardingStep::Start => {
                self.render_step_start(state, m, state.blur.groups(index), t, cx)
            }
        }
    }

    fn onboarding_error(&self, state: &OnboardingState, m: Motion, t: Palette) -> Option<Div> {
        let message = state.error_message.clone()?;
        let opacity = m.poses[1].opacity;
        Some(
            div()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.red)
                .opacity(opacity)
                .child(message),
        )
    }

    // --- Step 1: AI provider ----------------------------------------------------------------

    fn render_step_providers(
        &self,
        state: &OnboardingState,
        m: Motion,
        [head, body, foot]: Pictures,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = self.render_provider_card(ProviderCardHost::Onboarding, t, cx);
        let builtin_downloading =
            builtin_download_started(&self.builtin_view(ProviderCardHost::Onboarding));
        let any_api_key = API_KEY_PROVIDERS
            .into_iter()
            .any(|k| self.accounts.is_connected(k));
        let ready = self.any_provider_ready(builtin_downloading);
        let next_kind = match state.provider_view {
            OnboardingProviderView::List => ButtonKind::Primary,
            OnboardingProviderView::ApiKeys => {
                if any_api_key {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                }
            }
            OnboardingProviderView::Setup(kind)
                if self.accounts.is_connected(kind)
                    || (kind == ProviderKind::Local && builtin_downloading) =>
            {
                ButtonKind::Primary
            }
            OnboardingProviderView::Setup(_) => ButtonKind::Secondary,
        };
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1())
            .when(!ready, |el| el.child(self.onboarding_later(t, cx)))
            .child(self.onboarding_next_kind("Continue", ready, next_kind, t, cx));

        column()
            .child(heading("ob-prov-title", PROVIDERS_HEADING, m, head, t))
            .child(enter("ob-prov-card", 1, m, body, card))
            .children(self.onboarding_error(state, m, t))
            .child(enter("ob-prov-foot", 2, m, foot, footer))
            .into_any_element()
    }

    // --- Step 2: Library folder -------------------------------------------------------------

    fn render_step_folder(
        &self,
        state: &OnboardingState,
        m: Motion,
        [head, body, foot]: Pictures,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = state.folder_path.clone();
        let parent = state.folder_parent.clone();
        let contents = state.folder_contents;
        let is_default = path == default_library_folder();
        let typed_name = state.folder_name_input.read(cx).value().to_string();
        let (footer_text, footer_tone) = folder_footer_state(
            state.folder_view,
            contents,
            state.folder_created_notice.as_deref(),
            &parent,
            &typed_name,
            state.error_message.as_deref(),
        );

        let header = div()
            .h(px(FOLDER_HEADER_H))
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(FolderViewSwitcher {
                active: state.folder_view,
                still: m.still,
                t,
                app: cx.entity().clone(),
            });

        let body_content = match state.folder_view {
            FolderView::Browse => div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon(IconName::Folder, 18., t.accent).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(crate::ui::ui_px(13.5))
                                .line_height(crate::ui::ui_px(18.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(folder_name(&path)),
                        )
                        .child(
                            div()
                                .id("ob-folder-path")
                                .truncate()
                                .text_size(crate::ui::ui_px(12.))
                                .line_height(crate::ui::ui_px(16.))
                                .text_color(t.text_muted)
                                .tooltip(tooltip_always(path.display().to_string()))
                                .child(display_folder_path(&path)),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when(!is_default, |el| {
                            el.child(
                                button("ob-reset-folder", "Reset", ButtonKind::Quiet, t).on_click(
                                    cx.listener(|this, _, _, cx| this.reset_onboarding_folder(cx)),
                                ),
                            )
                        })
                        .child(
                            button("ob-choose-folder", "Browse…", ButtonKind::Secondary, t)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.choose_onboarding_folder(cx)),
                                ),
                        ),
                )
                .into_any_element(),
            FolderView::New => {
                let parent_display = display_folder_path(&parent);
                let parent_full = parent.display().to_string();
                let app_for_esc = cx.entity().clone();
                let input_elem = if m.leaving {
                    field(t)
                        .h(px(30.))
                        .flex_1()
                        .px(px(12.))
                        .text_color(if typed_name.is_empty() {
                            t.text_muted
                        } else {
                            t.text
                        })
                        .child(if typed_name.is_empty() {
                            "Folder name".into()
                        } else {
                            typed_name
                        })
                } else {
                    text_field(&state.folder_name_input, t).flex_1().min_w_0()
                };
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .h(px(24.))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_muted)
                                    .child("Inside"),
                            )
                            .child(
                                div()
                                    .id("ob-folder-parent")
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(crate::ui::ui_px(12.))
                                    .text_color(t.text_secondary)
                                    .tooltip(tooltip_always(parent_full))
                                    .child(parent_display),
                            )
                            .child(
                                button("ob-change-parent", "Change…", ButtonKind::Quiet, t)
                                    .h(px(24.))
                                    .px(px(8.))
                                    .text_size(crate::ui::ui_px(12.))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.choose_onboarding_parent(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .on_key_down(move |event, window, cx| {
                                        if event.keystroke.key == "escape" {
                                            cx.stop_propagation();
                                            app_for_esc.update(cx, |this, cx| {
                                                this.set_onboarding_folder_view(
                                                    FolderView::Browse,
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }
                                    })
                                    .child(input_elem),
                            )
                            .child(
                                button("ob-create-folder", "Create", ButtonKind::Secondary, t)
                                    .h(px(30.))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.create_onboarding_folder(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
        };

        let show_missing_icon = state.folder_view == FolderView::Browse
            && state.folder_created_notice.is_none()
            && contents == FolderContents::Missing;
        let show_open =
            state.folder_view == FolderView::Browse && contents != FolderContents::Missing;
        let status_color = match footer_tone {
            FolderStatusTone::Muted => t.text_secondary,
            FolderStatusTone::Good => t.green,
            FolderStatusTone::Error => t.red,
        };
        let status_row = div()
            .h(px(FOLDER_FOOTER_H))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(state.folder_view == FolderView::Browse, |el| {
                el.child(
                    div()
                        .w(px(18.))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .when(show_missing_icon, |el| {
                            el.child(icon(IconName::Plus, 15., t.text_muted))
                        }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::ui::ui_px(12.5))
                    .text_color(status_color)
                    .child(footer_text),
            )
            .when(show_open, |el| {
                el.child(
                    button("ob-open-folder", OPEN_FOLDER_LABEL, ButtonKind::Quiet, t)
                        .flex_shrink_0()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_folder_in_file_manager(&path, cx);
                        })),
                )
            });

        let card = well(t)
            .overflow_hidden()
            .child(header)
            .child(hairline(t))
            .child(
                div()
                    .h(px(FOLDER_BODY_H))
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .overflow_hidden()
                    .child(body_content),
            )
            .child(hairline(t))
            .child(status_row);

        // On a replay over a library this is the last step.
        let last = self.step_count(state) == 2;
        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.onboarding_back(t, cx))
            .child(div().flex_1())
            .when(!last, |el| el.child(self.onboarding_later(t, cx)))
            .child(self.onboarding_next(if last { "Done" } else { "Continue" }, true, t, cx));

        column()
            .child(heading("ob-folder", FOLDER_HEADING, m, head, t))
            .child(enter("ob-folder-card", 1, m, body, card))
            .when(state.folder_view == FolderView::Browse, |el| {
                el.children(self.onboarding_error(state, m, t))
            })
            .child(enter("ob-folder-foot", 2, m, foot, footer))
            .into_any_element()
    }

    // --- Step 3: Start screening ------------------------------------------------------------

    fn render_step_start(
        &self,
        _state: &OnboardingState,
        m: Motion,
        pictures: Pictures<5>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choice = |id: &'static str, label: &'static str, primary: bool| {
            let kind = if primary {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            };
            button(id, label, kind, t)
                .w(px(240.))
                .h(px(36.))
                .rounded(px(10.))
                .text_size(crate::ui::ui_px(13.5))
        };
        let demo = self.scripted_chat;
        let create = if demo { 2 } else { 1 };
        let action =
            |id, index: usize, content| enter(id, index, m, pictures[index].clone(), content);
        let actions = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(demo, |el| {
                el.child(action(
                    "ob-demo-layer",
                    1,
                    choice("ob-demo-enter", "Enter demo", true).on_click(
                        cx.listener(|this, _, window, cx| this.finish_onboarding(window, cx)),
                    ),
                ))
            })
            .child(action(
                "ob-create-layer",
                create,
                choice("ob-create", "Create project", !demo).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.finish_onboarding(window, cx);
                        this.open_modal(ModalKind::NewProject, window, cx);
                    },
                )),
            ))
            .child(action(
                "ob-tutorial-layer",
                create + 1,
                choice("ob-tutorial", "Try tutorial project", false).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.leave_onboarding(window, cx);
                        this.open_tutorial_project(window, cx);
                    },
                )),
            ));

        column()
            .child(heading(
                "ob-start",
                START_HEADING,
                m,
                pictures[0].clone(),
                t,
            ))
            .child(actions)
            .child(action(
                "ob-start-foot",
                create + 2,
                self.onboarding_back(t, cx),
            ))
            .into_any_element()
    }
}

#[derive(IntoElement)]
struct FolderViewSwitcher {
    active: FolderView,
    still: bool,
    t: Palette,
    app: Entity<LocusApp>,
}

impl gpui::RenderOnce for FolderViewSwitcher {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        const OPTIONS: [(&str, &str, FolderView, usize); 2] = [
            ("ob-folder-tab-browse", "Browse", FolderView::Browse, 0),
            ("ob-folder-tab-new", "New folder", FolderView::New, 1),
        ];
        let t = self.t;
        let active_idx = match self.active {
            FolderView::Browse => 0,
            FolderView::New => 1,
        };
        let target_x = FOLDER_TRACK_PAD + active_idx as f32 * FOLDER_SEG_W;
        let pill_bg = if t.is_dark {
            t.island_btn_hover
        } else {
            t.card_bg
        };
        let pill = if self.still {
            div()
                .absolute()
                .top(px(FOLDER_TRACK_PAD))
                .left(px(target_x))
                .w(px(FOLDER_SEG_W))
                .h(px(FOLDER_TRACK_H - 2.0 * FOLDER_TRACK_PAD))
                .rounded(px(6.))
                .bg(pill_bg)
                .shadow(vec![t.card_shadow()])
                .into_any_element()
        } else {
            div()
                .absolute()
                .top(px(FOLDER_TRACK_PAD))
                .w(px(FOLDER_SEG_W))
                .h(px(FOLDER_TRACK_H - 2.0 * FOLDER_TRACK_PAD))
                .rounded(px(6.))
                .bg(pill_bg)
                .shadow(vec![t.card_shadow()])
                .with_spring(
                    "ob-folder-pill-x",
                    SpringAnimation::new(SpringConfig::new(520.0, 36.0, 1.0)).to(target_x),
                    |el, x| el.left(px(x)),
                )
                .into_any_element()
        };

        let buttons = OPTIONS.into_iter().map(|(id, label, view, _)| {
            let active = self.active == view;
            let app = self.app.clone();
            div()
                .id(id)
                .w(px(FOLDER_SEG_W))
                .h(px(FOLDER_TRACK_H - 2.0 * FOLDER_TRACK_PAD))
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
                        this.set_onboarding_folder_view(view, window, cx);
                    });
                })
                .child(label)
        });

        div()
            .relative()
            .w(px(FOLDER_TRACK_PAD * 2.0 + FOLDER_SEG_W * 2.0))
            .h(px(FOLDER_TRACK_H))
            .p(px(FOLDER_TRACK_PAD))
            .rounded(px(8.))
            .bg(t.hover_fill)
            .flex()
            .items_center()
            .child(pill)
            .children(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_follows_the_heading_and_each_stacked_button_has_its_own_beat() {
        let at = |ms| entrances(ms, 1.);
        for i in 1..LAYERS {
            let poses = at(START_MS[i] as f32);
            assert!(poses[i - 1].opacity > 0.045);
            assert_eq!(poses[i].opacity, 0.);
            assert_eq!(poses[i].blur, 1.);
        }
        let [title, card, action, ..] = at(680.);
        assert_eq!(title.blur, 0.);
        assert!(card.blur > 0. && card.opacity > 0.55);
        assert!(action.opacity < 0.3);
        assert_eq!(at(ENTRANCE_MS as f32), [Pose::REST; LAYERS]);
        let [title, card, action, ..] = entrances(575., -1.);
        assert!(action.y > card.y && card.y > title.y);
    }

    #[test]
    fn reversing_a_transition_preserves_every_part_of_the_pose() {
        for dir in [-1.0, 1.0] {
            for ms in (0..=ENTRANCE_MS).step_by(8) {
                for start in entrances(ms as f32, dir) {
                    let leave = Pose::leaving(0.0, dir).applied_to(start);
                    let resume = leave.towards_rest(0.0);
                    assert_eq!(
                        (resume.y, resume.blur, resume.opacity),
                        (start.y, start.blur, start.opacity)
                    );
                    let landed = leave.towards_rest(1.0);
                    assert_eq!((landed.y, landed.blur, landed.opacity), (0.0, 0.0, 1.0));
                }
            }
        }
    }

    #[test]
    fn a_group_is_gone_at_the_end_of_its_way_out_and_clear_at_the_start_of_its_way_in() {
        let (first, last) = (Pose::entering(0.0, 1.0), Pose::entering(1.0, 1.0));
        assert_eq!((first.y, first.blur, first.opacity), (IN_TRAVEL, 1.0, 0.0));
        assert_eq!((last.y, last.blur, last.opacity), (0.0, 0.0, 1.0));
        let mid_in = Pose::entering(0.5, 1.0);
        assert!((0.2..0.25).contains(&(mid_in.y / IN_TRAVEL)));
        let focused = Pose::entering(0.60, 1.);
        assert_eq!(focused.blur, 0.);
        assert!(focused.opacity > 0.9);
        assert!(focused.y > 12.);
        let mut speed = f32::INFINITY;
        let mut exit_speed = 0.;
        for i in 0..60 {
            let a = i as f32 / 60.;
            let b = (i + 1) as f32 / 60.;
            let incoming = Pose::entering(a, 1.).y - Pose::entering(b, 1.).y;
            let outgoing = Pose::leaving(a, 1.).y - Pose::leaving(b, 1.).y;
            assert!(incoming > 0. && incoming < speed);
            assert!(outgoing > exit_speed);
            speed = incoming;
            exit_speed = outgoing;
        }

        let (first, last) = (Pose::leaving(0.0, 1.0), Pose::leaving(1.0, 1.0));
        assert_eq!((first.blur, first.opacity), (0.0, 1.0));
        assert_eq!((last.y, last.blur, last.opacity), (-OUT_TRAVEL, 1.0, 0.0));
        let mid_out = Pose::leaving(0.5, 1.0);
        assert!(
            mid_out.y.abs() < OUT_TRAVEL * 0.4,
            "leaving should accelerate: {}",
            mid_out.y
        );
    }

    #[test]
    fn the_steps_run_in_order() {
        use OnboardingStep::*;
        let order = [Providers, Folder, Start];
        assert_eq!(OnboardingStep::ALL, order);
        for (i, step) in order.into_iter().enumerate() {
            assert_eq!(step.index(), i);
            assert_eq!(step.next(), order.get(i + 1).copied());
            assert_eq!(step.prev(), i.checked_sub(1).map(|i| order[i]));
        }
    }

    #[test]
    fn a_new_folder_goes_inside_the_chosen_parent_and_rejects_bad_or_existing_names() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("Reviews");
        std::fs::create_dir(&parent).unwrap();

        let created = create_folder_in(&parent, " Systematic Reviews ").unwrap();
        assert_eq!(created, parent.join("Systematic Reviews"));
        assert!(created.is_dir());

        assert!(create_folder_in(&parent, "Systematic Reviews").is_err());

        for bad in ["", "  ", ".", "..", "a/b", "a\\b"] {
            assert!(create_folder_in(&parent, bad).is_err(), "{bad:?}");
        }
        assert_eq!(preview_new_folder(&parent, "  "), FolderPreview::Empty);
        assert_eq!(
            preview_new_folder(&parent, "Next"),
            FolderPreview::Creates(parent.join("Next"))
        );
        assert!(matches!(
            preview_new_folder(&parent, "Systematic Reviews"),
            FolderPreview::Invalid(_)
        ));
    }

    #[test]
    fn folder_view_switching_and_footer_state_stay_consistent() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("Documents");
        std::fs::create_dir(&parent).unwrap();
        let selected = parent.join("Locus");

        assert_eq!(default_folder_parent(&selected), parent);

        let (line, tone) = folder_footer_state(
            FolderView::Browse,
            FolderContents::Projects(3),
            None,
            &parent,
            "",
            None,
        );
        assert_eq!(line, "3 project folders with PDFs ready to sync");
        assert_eq!(tone, FolderStatusTone::Good);

        let (line, tone) = folder_footer_state(
            FolderView::Browse,
            FolderContents::Ready,
            Some("Created Systematic Reviews"),
            &parent,
            "",
            None,
        );
        assert_eq!(line, "Created Systematic Reviews");
        assert_eq!(tone, FolderStatusTone::Good);

        let (line, tone) = folder_footer_state(
            FolderView::New,
            FolderContents::Ready,
            None,
            &parent,
            "Systematic Reviews",
            None,
        );
        assert!(line.starts_with("Creates ") && line.ends_with("Systematic Reviews"));
        assert_eq!(tone, FolderStatusTone::Muted);

        let (line, tone) = folder_footer_state(
            FolderView::New,
            FolderContents::Ready,
            None,
            &parent,
            "a/b",
            None,
        );
        assert_eq!(line, "Use a name without slashes.");
        assert_eq!(tone, FolderStatusTone::Error);

        let (line, tone) = folder_footer_state(
            FolderView::New,
            FolderContents::Ready,
            None,
            &parent,
            "",
            Some("Enter a folder name."),
        );
        assert_eq!(line, "Enter a folder name.");
        assert_eq!(tone, FolderStatusTone::Error);
    }

    #[test]
    fn the_folder_says_what_it_holds() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("Locus");
        assert_eq!(FolderContents::of(&missing), FolderContents::Missing);
        assert_eq!(FolderContents::of(root.path()), FolderContents::Ready);
        std::fs::create_dir(&missing).unwrap();
        std::fs::write(missing.join("paper.pdf"), b"%PDF-1.4").unwrap();
        assert_eq!(FolderContents::of(root.path()), FolderContents::Projects(1));
    }

    #[test]
    fn api_keys_summary_formats_states_cleanly() {
        assert_eq!(api_keys_summary(0, false), "Add key");
        assert_eq!(api_keys_summary(0, true), "Needs attention");
        assert_eq!(api_keys_summary(1, false), "1 connected");
        assert_eq!(api_keys_summary(3, true), "3 connected");
    }
}
