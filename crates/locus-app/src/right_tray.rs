//! The right rail, one flat surface: the AI's reading of the paper with its evidence and the chat
//! about it, the protocol checklist, and the keyword flags.

use std::cell::Cell;
use std::collections::HashSet;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, App, Bounds, ClipboardItem, Context, Div,
    ElementId, Entity, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Radians,
    RenderOnce, ScrollHandle, SharedString, SpringAnimation, SpringConfig, SpringState,
    StatefulInteractiveElement, Styled, StyledText, Window, anchored, deferred, div,
    linear_color_stop, linear_gradient, px,
};
use gpui_component::input::Input;
use gpui_component::tooltip::Tooltip;
use gpui_kit_assets::IconName;
use locus_ai::builtin::EngineState;
use locus_ai::openrouter::DEFAULT_OPENROUTER_MODEL;
use locus_ai::{LocalServerState, ModelInfo, ProviderBilling, ProviderKind, ProviderModels};
use locus_core::dual_screening::{DualComparisonRow, compare_screening_runs};
use locus_core::{
    ChatMessage, ChatRole, Criterion, CriterionAssessment, CriterionKind, CriterionVerdict,
    Decision, DecisionChangeProposal, DualViewLens, Flag, FlagPolarity,
    Inline, LocalEndpointConfig, PaperStatus, ProposalStatus, ScreenerSlot, ScreeningRun,
    VerifiedCitation, parse_chat_markdown,
};

use crate::ai_bridge::{
    DualConflict, ScreenerIdentity, dual_conflict, dual_conflict_message, dual_ready,
    effective_model, effective_stop_index, model_display_label, models_for_provider,
    pair_identities, primary_target, provider_id, provider_name, saved_identity,
    secondary_target, slot_identity, suggest_secondary, supported_efforts_for, use_model,
};
use crate::app::{ChatContext, HighlightSource, LocusApp, MenuHost, REVEAL, Reveal, enter_from};
use crate::cli::RightTab;
use crate::commands::Command;
use crate::island::thinking_glyph;
use crate::lens_swipe::lens_swipe_capture;
use crate::modals::{ModalKind, SettingsPage};
use crate::screeners::{GlidePill, LensPager, Reading, SlotState, saved_reading, slot_state};
use crate::sidebar::decision_color;
use crate::speech::{DictationPhase, is_dictation_supported};
use crate::swipe::RailSnapshot;
use crate::theme::{MONO_FONT_FAMILY, Palette};
use crate::ui::{
    ButtonKind, add_button, billing_star_icon, button, chat_icon, command_icon_button_as,
    command_tooltip, command_tooltip_as, dot, empty_state, field, icon, icon_button,
    icon_button_custom, menu_item, mic_icon, popover, presence, provider_mark, quote_tooltip,
    switch, tooltip, tooltip_always,
};
use crate::workspace::{PaperEntry, PaperJob, ThinkingStep, brief_title};

/// The left and right inset everything in the rail lines up on.
pub(crate) const PAD: f32 = 14.;
const TAB_W_FULL: f32 = 74.;
const TAB_W_COMPACT: f32 = 34.;
/// Narrower than this, tabs collapse to icons so header controls keep breathing room.
const COMPACT_TABS_BELOW: f32 = 340.;
const REASON_ROW_H: f32 = 44.;
const FLAG_SECTIONS: [FlagPolarity; 3] = [
    FlagPolarity::Positive,
    FlagPolarity::Negative,
    FlagPolarity::Neutral,
];

/// How many models the OpenRouter tab offers. The rest can be typed into Settings.
const OPENROUTER_ROWS: usize = 12;
const OPENROUTER_ROWS_PER_MAKER: usize = 2;
/// Makers whose models lead the OpenRouter tab.
const OPENROUTER_MAKERS: [&str; 10] = [
    "google",
    "anthropic",
    "openai",
    "deepseek",
    "qwen",
    "meta-llama",
    "mistralai",
    "x-ai",
    "moonshotai",
    "z-ai",
];

pub(crate) fn effort_display_label(effort: &str) -> &'static str {
    match effort {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "max" => "Max",
        _ => "Medium",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModelLabTab {
    Local,
    Anthropic,
    AnthropicApi,
    OpenAI,
    OpenAiApi,
    Antigravity,
    GeminiApi,
    OpenRouter,
}

impl ModelLabTab {
    fn title(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Anthropic => "Claude",
            Self::AnthropicApi => "Anthropic API",
            Self::OpenAI => "Codex (ChatGPT)",
            Self::OpenAiApi => "OpenAI API",
            Self::Antigravity => "Antigravity (Gemini)",
            Self::GeminiApi => "Gemini API",
            Self::OpenRouter => "OpenRouter",
        }
    }

    fn icon_lab(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Anthropic => "claude",
            Self::AnthropicApi => "anthropic_api",
            Self::OpenAI => "codex",
            Self::OpenAiApi => "openai_api",
            Self::Antigravity => "antigravity",
            Self::GeminiApi => "gemini_api",
            Self::OpenRouter => "openrouter",
        }
    }

    fn provider(self) -> ProviderKind {
        match self {
            Self::Local => ProviderKind::Local,
            Self::Anthropic => ProviderKind::Claude,
            Self::AnthropicApi => ProviderKind::AnthropicApi,
            Self::OpenAI => ProviderKind::Codex,
            Self::OpenAiApi => ProviderKind::OpenAiApi,
            Self::Antigravity => ProviderKind::Antigravity,
            Self::GeminiApi => ProviderKind::GeminiApi,
            Self::OpenRouter => ProviderKind::OpenRouter,
        }
    }

    fn from_target(provider: ProviderKind) -> Self {
        match provider {
            ProviderKind::Local => Self::Local,
            ProviderKind::Claude => Self::Anthropic,
            ProviderKind::AnthropicApi => Self::AnthropicApi,
            ProviderKind::Codex => Self::OpenAI,
            ProviderKind::OpenAiApi => Self::OpenAiApi,
            ProviderKind::Antigravity => Self::Antigravity,
            ProviderKind::GeminiApi => Self::GeminiApi,
            ProviderKind::OpenRouter => Self::OpenRouter,
        }
    }
}

/// An OpenRouter name without its "Maker: " prefix, for where the maker's mark already shows.
fn without_maker(label: &str) -> &str {
    label.split_once(": ").map_or(label, |(_, name)| name)
}

/// A short name for a model, including one typed into Settings.
fn model_label(catalog: &ProviderModels, provider: ProviderKind, model: Option<&str>) -> String {
    let Some(model) = model else {
        return provider_name(provider).into();
    };
    let label = model_display_label(catalog, provider, Some(model));
    if label == model {
        model.rsplit('/').next().unwrap_or(model).into()
    } else if provider == ProviderKind::OpenRouter {
        without_maker(&label).into()
    } else {
        label
    }
}

/// The newest few models of each well-known maker. If none of them is listed, simply the newest
/// models. `models` is newest first.
fn openrouter_models(models: &[ModelInfo]) -> Vec<&ModelInfo> {
    let others = || models.iter().filter(|m| !m.id.contains(':'));
    let mut taken = [0; OPENROUTER_MAKERS.len()];
    let mut picked: Vec<&ModelInfo> = others()
        .filter(|m| {
            let maker = m.id.split('/').next().unwrap_or_default();
            let Some(at) = OPENROUTER_MAKERS.iter().position(|&known| known == maker) else {
                return false;
            };
            taken[at] += 1;
            taken[at] <= OPENROUTER_ROWS_PER_MAKER
        })
        .take(OPENROUTER_ROWS)
        .collect();
    if picked.is_empty() {
        picked = others().take(OPENROUTER_ROWS).collect();
    }
    picked
}

/// The rows one tab of the picker offers, as model and label. No model is the provider's own
/// default. `saved` is the model this provider is set to, which is listed even if it is unusual.
fn lab_models(
    catalog: &ProviderModels,
    lab: ModelLabTab,
    saved: Option<&str>,
) -> Vec<(Option<String>, String)> {
    let provider = lab.provider();
    let listed = models_for_provider(catalog, provider, false);
    let shown = match lab {
        ModelLabTab::Local
        | ModelLabTab::Anthropic
        | ModelLabTab::AnthropicApi
        | ModelLabTab::OpenAI
        | ModelLabTab::OpenAiApi
        | ModelLabTab::Antigravity
        | ModelLabTab::GeminiApi => listed.iter().collect(),
        ModelLabTab::OpenRouter => openrouter_models(&listed),
    };
    let mut rows = vec![(None, model_display_label(catalog, provider, None))];
    rows.extend(
        shown
            .into_iter()
            .map(|m| (Some(m.id.clone()), m.label.clone())),
    );
    if let Some(saved) = saved
        && !rows
            .iter()
            .any(|(model, _)| model.as_deref() == Some(saved))
    {
        let name = model_display_label(catalog, provider, Some(saved));
        rows.push((Some(saved.to_string()), name));
    }
    rows
}

fn flag_color(polarity: FlagPolarity, t: Palette) -> Hsla {
    match polarity {
        FlagPolarity::Positive => t.green,
        FlagPolarity::Negative => t.red,
        FlagPolarity::Neutral => t.blue,
    }
}

fn flag_section_label(polarity: FlagPolarity) -> &'static str {
    match polarity {
        FlagPolarity::Positive => "Include",
        FlagPolarity::Negative => "Exclude",
        FlagPolarity::Neutral => "Neutral",
    }
}

fn verdict_color(verdict: Option<CriterionVerdict>, t: Palette) -> Hsla {
    match verdict {
        Some(CriterionVerdict::Met) => t.green,
        Some(CriterionVerdict::NotMet) => t.red,
        Some(CriterionVerdict::Unclear) => t.amber,
        Some(CriterionVerdict::NotApplicable) | None => t.text_muted,
    }
}

fn verdict_label(verdict: Option<CriterionVerdict>, kind: CriterionKind) -> &'static str {
    verdict.map_or("Not judged", |v| v.display_for_kind(kind))
}

/// What the verdict slot shows for a criterion. For `OneOf` criteria with `Met` and a matched
/// option, shows the option directly; returns `true` when the text is a matched option that may
/// need a tooltip if truncated.
fn assessment_verdict_text(
    c: &Criterion,
    assessment: Option<&CriterionAssessment>,
) -> (SharedString, bool) {
    if c.kind == CriterionKind::OneOf
        && let Some(a) = assessment
        && a.verdict == CriterionVerdict::Met
        && let Some(opt) = a
            .matched_option
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return (SharedString::from(opt.to_string()), true);
    }
    (
        SharedString::from(verdict_label(assessment.map(|a| a.verdict), c.kind)),
        false,
    )
}

fn criterion_rule_tooltip(c: &Criterion) -> Option<String> {
    let has_desc = !c.description.is_empty();
    let has_opts = c.kind == CriterionKind::OneOf && !c.options.is_empty();
    match (has_desc, has_opts) {
        (true, true) => Some(format!(
            "{}\nOne of: {}",
            c.description,
            c.options.join(", ")
        )),
        (true, false) => Some(c.description.clone()),
        (false, true) => Some(format!("One of: {}", c.options.join(", "))),
        (false, false) => None,
    }
}

fn render_option_chips(options: &[String], t: Palette) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .gap(px(4.))
        .children(options.iter().map(|opt| {
            div()
                .h(px(20.))
                .px(px(7.))
                .rounded_full()
                .bg(t.hover_fill)
                .text_size(crate::ui::ui_px(11.))
                .text_color(t.text_secondary)
                .flex()
                .items_center()
                .child(opt.clone())
        }))
        .into_any_element()
}

/// The assessments a suggestion rests on, the one for the criterion it names first.
fn deciding<'a>(
    assessments: &'a [CriterionAssessment],
    decision: Decision,
    named: Option<&str>,
) -> Vec<&'a CriterionAssessment> {
    let rests_on = match decision {
        Decision::Include => CriterionVerdict::Met,
        Decision::Exclude => CriterionVerdict::NotMet,
        Decision::Unsure => CriterionVerdict::Unclear,
    };
    let mut found: Vec<_> = assessments
        .iter()
        .filter(|a| a.verdict == rests_on)
        .collect();
    found.sort_by_key(|a| named != Some(a.criterion_id.as_str()));
    found
}

/// Links to show after a paragraph. Two that read "p. 2" would look like a mistake.
fn one_per_page<'a>(assessments: &[&'a CriterionAssessment]) -> Vec<&'a VerifiedCitation> {
    let mut pages = HashSet::new();
    assessments
        .iter()
        .flat_map(|a| &a.citations)
        .filter(|c| c.verified && pages.insert(c.page))
        .take(3)
        .collect()
}

/// Bold, italic and code, in that order.
type TextStyle = (bool, bool, bool);

enum Piece<'a> {
    Text(String, TextStyle),
    Link(&'a VerifiedCitation),
}

/// What sits together with no space between, so a full stop stays beside its link.
type Word<'a> = Vec<Piece<'a>>;

/// The words of each line. A marker with no matching citation is dropped, and citations
/// no marker names follow the last line, one for each page not already linked.
fn prose_lines<'a>(text: &str, citations: &[&'a VerifiedCitation]) -> Vec<Vec<Word<'a>>> {
    let mut linked = HashSet::new();
    let mut named = HashSet::new();
    let mut lines: Vec<Vec<Word<'a>>> = Vec::new();
    for inlines in parse_chat_markdown(text) {
        let mut words: Vec<Word<'a>> = Vec::new();
        let mut space = true;
        // Pages of the links just placed, so two beside each other never read the same.
        let mut beside = HashSet::new();
        for inline in inlines {
            match inline {
                Inline::Cite(ids) => {
                    let found = ids.iter().any(|id| citations.iter().any(|c| c.id == *id));
                    if !found {
                        // What follows brings its own space, so a full stop closes up.
                        space = false;
                    }
                    for id in ids {
                        let Some(c) = citations.iter().copied().find(|c| c.id == id) else {
                            continue;
                        };
                        named.insert(id);
                        if beside.insert(c.page) {
                            linked.insert(c.page);
                            push_piece(&mut words, Piece::Link(c), space);
                            space = false;
                        }
                    }
                }
                Inline::Text {
                    text,
                    bold,
                    italic,
                    code,
                } => {
                    for (i, part) in text.split(char::is_whitespace).enumerate() {
                        space |= i > 0;
                        if !part.is_empty() {
                            beside.clear();
                            let piece = Piece::Text(part.into(), (bold, italic, code));
                            push_piece(&mut words, piece, space);
                            space = false;
                        }
                    }
                }
            }
        }
        lines.push(words);
    }
    let rest: Vec<&VerifiedCitation> = citations
        .iter()
        .copied()
        .filter(|c| !named.contains(&c.id) && linked.insert(c.page))
        .collect();
    if !rest.is_empty() {
        if lines.is_empty() {
            lines.push(Vec::new());
        }
        if let Some(last) = lines.last_mut() {
            last.extend(rest.into_iter().map(|c| vec![Piece::Link(c)]));
        }
    }
    lines
}

fn push_piece<'a>(words: &mut Vec<Word<'a>>, piece: Piece<'a>, space: bool) {
    match words.last_mut() {
        Some(word) if !space => word.push(piece),
        _ => words.push(vec![piece]),
    }
}

fn highlight((bold, italic, code): TextStyle, t: Palette) -> HighlightStyle {
    HighlightStyle {
        font_weight: bold.then_some(FontWeight::SEMIBOLD),
        font_style: italic.then_some(FontStyle::Italic),
        background_color: code.then_some(t.selected_fill),
        ..Default::default()
    }
}

fn styled(text: String, style: TextStyle, t: Palette) -> StyledText {
    let all = 0..text.len();
    StyledText::new(text).with_highlights([(all, highlight(style, t))])
}

/// A line without links, left to wrap as ordinary text.
fn plain_line(words: &[Word], t: Palette) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for (i, word) in words.iter().enumerate() {
        if i > 0 {
            text.push(' ');
        }
        for piece in word {
            if let Piece::Text(part, style) = piece {
                let start = text.len();
                text.push_str(part);
                if *style != (false, false, false) {
                    highlights.push((start..text.len(), highlight(*style, t)));
                }
            }
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

fn one_line(quote: &str) -> String {
    quote.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fade a newly shown block down into place.
fn appear(element: Div, id: impl Into<ElementId>) -> impl IntoElement {
    let config = SpringConfig::new(420.0, 32.0, 1.0);
    element.with_spring(
        id,
        SpringAnimation::new(config).to(1.0).from(0.0),
        |el, shown| {
            el.relative()
                .top(px((shown - 1.0) * 6.0))
                .opacity(shown.clamp(0.0, 1.0))
        },
    )
}

/// Live header with the thinking glyph and up to 5 recent discrete reasoning/tool steps.
/// Steps from `fresh` on fade in; the ones before it were there already.
fn render_thinking_stream(
    id: SharedString,
    fallback_title: &'static str,
    steps: &[ThinkingStep],
    stop_btn: Option<AnyElement>,
    fresh: usize,
    t: Palette,
) -> AnyElement {
    let header = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(thinking_glyph(
            SharedString::from(format!("{id}-glyph")),
            14.0,
            t,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(crate::ui::ui_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .child(fallback_title),
        )
        .children(stop_btn);
    let start = steps.len().saturating_sub(5);
    let timeline = (!steps.is_empty()).then(|| {
        let items = steps[start..].iter().enumerate().map(|(offset, step)| {
            let step_index = start + offset;
            let indicator = if step.done {
                icon(IconName::Check, 11., t.text_muted).into_any_element()
            } else {
                div()
                    .w(px(11.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(dot(5.5, t.accent_text))
                    .into_any_element()
            };
            let title_color = if step.done { t.text_secondary } else { t.text };
            let detail_color = if step.done {
                t.text_muted
            } else {
                t.text_secondary
            };
            let section = div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(indicator)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(crate::ui::ui_px(12.))
                                .line_height(crate::ui::ui_px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(title_color)
                                .child(step.title.clone()),
                        ),
                )
                .when_some(step.detail.as_ref(), |el, detail| {
                    el.child(
                        div()
                            .pl(px(18.))
                            .text_size(crate::ui::ui_px(11.5))
                            .line_height(crate::ui::ui_px(16.))
                            .text_color(detail_color)
                            .line_clamp(2)
                            .child(detail.clone()),
                    )
                });
            if step_index < fresh {
                section.into_any_element()
            } else {
                let id = SharedString::from(format!("{id}-step-{step_index}"));
                appear(section, id).into_any_element()
            }
        });
        div()
            .ml(px(6.))
            .pl(px(12.))
            .border_l_1()
            .border_color(t.hover_fill)
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(items)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(header)
        .children(timeline)
        .into_any_element()
}

// --- Motion ---------------------------------------------------------------------------------

/// A value on its way to a target, moved on as frames are drawn.
#[derive(Clone, Copy)]
pub(crate) struct Glide {
    pub(crate) at: f32,
    pub(crate) velocity: f32,
    pub(crate) stepped: Instant,
}

impl Glide {
    pub(crate) fn new(at: f32, now: Instant) -> Self {
        Self {
            at,
            velocity: 0.0,
            stepped: now,
        }
    }

    /// Move toward `to`, by two frames at most, and say whether it has arrived.
    pub(crate) fn step(&mut self, to: f32, epsilon: f32, now: Instant) -> bool {
        self.step_with(SpringConfig::new(520.0, 44.0, 1.0), to, epsilon, now)
    }

    pub(crate) fn step_with(
        &mut self,
        spring: SpringConfig,
        to: f32,
        epsilon: f32,
        now: Instant,
    ) -> bool {
        let elapsed = now.duration_since(self.stepped).as_secs_f32();
        self.stepped = now;
        let from = SpringState {
            position: self.at,
            velocity: self.velocity,
        };
        let next = spring.step(from, to, elapsed.min(1.0 / 30.0));
        let arrived = self.at == to && self.velocity == 0.0 || spring.is_settled(next, to, epsilon);
        (self.at, self.velocity) = if arrived {
            (to, 0.0)
        } else {
            (next.position, next.velocity)
        };
        arrived
    }
}

/// A row and the body it opens. The body stays drawn while it closes, and one that comes into
/// view open is just shown.
#[derive(IntoElement)]
struct Disclosure {
    key: SharedString,
    open: bool,
    /// Draws the row, given how far open it is.
    row: Box<dyn FnOnce(f32) -> AnyElement>,
    body: AnyElement,
}

struct DisclosureState {
    open: Glide,
    /// The body's height at its full size.
    height: Rc<Cell<f32>>,
}

impl RenderOnce for Disclosure {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = cx.background_executor().now();
        let target = if self.open { 1.0 } else { 0.0 };
        let state = window.use_keyed_state(self.key, cx, |_, _| DisclosureState {
            open: Glide::new(target, now),
            height: Rc::default(),
        });
        let still = cx.reduce_motion();
        let (at, arrived, height) = state.update(cx, |state, _| {
            if still {
                state.open = Glide::new(target, now);
            }
            let arrived = state.open.step(target, 0.002, now);
            (state.open.at.clamp(0.0, 1.0), arrived, state.height.clone())
        });
        if !arrived {
            window.request_animation_frame();
        }
        let body = (self.open || !arrived).then(|| {
            let full = height.get();
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .when(at < 1.0, |el| el.h(px(full * at)).overflow_hidden())
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(body) = bounds.first() {
                        height.set(f32::from(body.size.height));
                    }
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .relative()
                        .top(px((at - 1.0) * 3.0))
                        .opacity((at / 0.7).min(1.0))
                        .child(self.body),
                )
        });
        div().flex().flex_col().child((self.row)(at)).children(body)
    }
}

/// Content that springs from its old height to its new one when `serial` changes, and is
/// otherwise left to its own layout.
#[derive(IntoElement)]
struct Reflow {
    key: SharedString,
    serial: u64,
    content: AnyElement,
}

#[derive(Default)]
struct ReflowState {
    serial: u64,
    /// The content's own height, as last drawn.
    natural: Rc<Cell<Option<f32>>>,
    height: Option<Glide>,
}

impl RenderOnce for Reflow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = cx.background_executor().now();
        let still = cx.reduce_motion();
        let serial = self.serial;
        let state = window.use_keyed_state(self.key, cx, |_, _| ReflowState {
            serial,
            ..ReflowState::default()
        });
        let (height, natural) = state.update(cx, |state, _| {
            let natural = state.natural.clone();
            if state.serial != serial {
                state.serial = serial;
                // Holds the old height for the frame that measures the new content.
                state.height = natural.get().filter(|_| !still).map(|h| Glide::new(h, now));
            } else if let Some(height) = &mut state.height
                && let Some(to) = natural.get()
                && height.step(to, 0.5, now)
            {
                state.height = None;
            }
            (state.height.map(|h| h.at.max(0.0)), natural)
        });
        if height.is_some() {
            window.request_animation_frame();
        }
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .when_some(height, |el, h| el.h(px(h)).overflow_hidden())
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(content) = bounds.first() {
                    natural.set(Some(f32::from(content.size.height)));
                }
            })
            .child(div().flex_shrink_0().child(self.content))
    }
}

/// How far into a reveal a layer is that starts after `delay` and takes `length`, eased out.
fn eased(age: Duration, delay: u64, length: u64) -> f32 {
    let since = age.saturating_sub(Duration::from_millis(delay));
    let part = (since.as_secs_f32() / Duration::from_millis(length).as_secs_f32()).min(1.0);
    1.0 - (1.0 - part).powi(3)
}

/// An element rising into place as `shown` goes from 0 to 1.
fn rising(element: AnyElement, shown: f32) -> AnyElement {
    if shown >= 1.0 {
        return element;
    }
    div()
        .flex_shrink_0()
        .relative()
        .top(px((1.0 - shown) * 5.0))
        .opacity(shown)
        .child(element)
        .into_any_element()
}

/// The finished analysis's steps, fading up and away over what replaces them.
fn ghost(reveal: &Reveal, age: Duration, t: Palette) -> Option<Div> {
    let gone = eased(age, 0, 110);
    (gone < 1.0).then(|| {
        let id = SharedString::from("analysis-ghost");
        // Holds the place of the Stop button, so the line stays where it was.
        let stop = div().h(px(28.)).into_any_element();
        div()
            .absolute()
            .top(px(-3.0 * gone))
            .left_0()
            .right_0()
            .opacity(1.0 - gone)
            .child(render_thinking_stream(
                id,
                "Analyzing",
                &reveal.steps,
                Some(stop),
                usize::MAX,
                t,
            ))
    })
}

/// What the rail is drawn from: the open project, or the copy of a neighbor's.
#[derive(Clone, Copy)]
pub(crate) struct Rail<'a> {
    pub(crate) entry: Option<&'a PaperEntry>,
    pub(crate) criteria: &'a [Criterion],
    pub(crate) flags: &'a [Flag],
    pub(crate) lens: DualViewLens,
    /// `None` for the open project, the only one that takes clicks.
    pub(crate) still: Option<&'a RailSnapshot>,
}

impl<'a> Rail<'a> {
    fn still(copy: &'a RailSnapshot) -> Self {
        Self {
            entry: copy.entry.as_ref(),
            criteria: &copy.criteria,
            flags: &copy.flags,
            lens: copy.dual_lens,
            still: Some(copy),
        }
    }

    pub(crate) fn live(&self) -> bool {
        self.still.is_none()
    }

    pub(crate) fn with_lens(self, lens: DualViewLens) -> Self {
        Self { lens, ..self }
    }

    /// The approved criteria, and any the paper was judged against.
    pub(crate) fn shown_criteria(&self) -> Vec<&'a Criterion> {
        let entry = self.entry;
        self.criteria
            .iter()
            .filter(|c| {
                c.approved
                    || entry.is_some_and(|e| e.assessments.iter().any(|a| a.criterion_id == c.id))
            })
            .collect()
    }
}

fn hairline(t: Palette) -> Div {
    div().h(px(1.)).flex_shrink_0().bg(t.hover_fill)
}

const TRAY_TOP_FADE_H: f32 = 28.0;
const TRAY_BOTTOM_FADE_H: f32 = 36.0;
/// Soft outer feather into the breathing margin above/below scroll views so Liquid Glass has no
/// hard edge where the dissolve ends.
const TRAY_GLASS_FEATHER_H: f32 = 8.0;

/// Soft top and bottom scroll-edge dissolves for right-rail panels (Chat, Criteria, Flags).
/// Top fade glides in once scrolled; bottom fade disappears once content clears the bottom.
fn tray_scroll_fades(
    body: impl IntoElement,
    handle: &ScrollHandle,
    t: Palette,
    window: &mut Window,
) -> Div {
    let vp_h = f32::from(handle.bounds().size.height);
    if vp_h <= 1.0 {
        window.request_animation_frame();
    }
    let scrolled_y = (-f32::from(handle.offset().y)).max(0.0);
    let max_y = f32::from(handle.max_offset().y).max(0.0);
    let remaining_below = (max_y - scrolled_y).max(0.0);
    let top_strength = (scrolled_y / 20.0).clamp(0.0, 1.0);
    let bottom_strength = (remaining_below / 20.0).clamp(0.0, 1.0);
    let edge = if t.glass_active {
        t.tray_solid.opacity((t.tray_bg.a * 1.15).clamp(0.55, 0.86))
    } else {
        t.tray_solid
    };

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .child(body)
        .when(top_strength > 0.01, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(TRAY_TOP_FADE_H))
                    .opacity(top_strength)
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(edge, 0.0),
                        linear_color_stop(edge.opacity(0.0), 1.0),
                    )),
            )
            .when(t.glass_active, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(-TRAY_GLASS_FEATHER_H))
                        .left_0()
                        .right_0()
                        .h(px(TRAY_GLASS_FEATHER_H))
                        .opacity(top_strength)
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(edge.opacity(0.0), 0.0),
                            linear_color_stop(edge, 1.0),
                        )),
                )
            })
        })
        .when(bottom_strength > 0.01, |el| {
            el.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(TRAY_BOTTOM_FADE_H))
                    .opacity(bottom_strength)
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(edge.opacity(0.0), 0.0),
                        linear_color_stop(edge, 1.0),
                    )),
            )
            .when(t.glass_active, |el| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(-TRAY_GLASS_FEATHER_H))
                        .left_0()
                        .right_0()
                        .h(px(TRAY_GLASS_FEATHER_H))
                        .opacity(bottom_strength)
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(edge, 0.0),
                            linear_color_stop(edge.opacity(0.0), 1.0),
                        )),
                )
            })
        })
}

fn citation_tooltip(
    quote: &str,
    page: u32,
    t: Palette,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let quote = SharedString::from(one_line(quote));
    move |window, cx| {
        let quote = quote.clone();
        Tooltip::element(move |_, _| {
            div()
                .py(px(3.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().pb(px(3.)).line_height(crate::ui::ui_px(17.)).child(quote.clone()))
                .child(
                    div()
                        .text_color(t.text_secondary)
                        .child(format!("Jump to page {page}")),
                )
                .child(
                    div()
                        .text_color(t.text_secondary)
                        .child("Right-click to copy"),
                )
        })
        .max_w(px(320.))
        .text_size(crate::ui::ui_px(12.))
        .build(window, cx)
    }
}

impl LocusApp {
    pub fn render_right_tray(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let live = Rail {
            entry: self.current(),
            criteria: self.criteria(),
            flags: self.workspace.as_ref().map_or(&[][..], |ws| &ws.flags),
            lens: self.dual_lens,
            still: None,
        };
        let enter = self.rail_enter;
        let lens_row = self.render_lens_row(live, t, window, cx);
        let body = enter_from(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.render_rail(live, t, window, cx)),
            ("rail-enter", enter.generation),
            enter.from,
            enter.stiffness,
            enter.fade,
        );
        // Behind the content, never over text.
        let grain = || {
            (t.grain_opacity > 0.001)
                .then(|| crate::theme::grain_layer(self.grain_image.clone(), t.grain_opacity))
        };
        // The open paper's rail leaves as the neighboring project's arrives. The tabs stay.
        let peek = self.swipe_peek().map(|(peek, _, dir)| {
            let peek_rail = Rail::still(&peek.rail);
            div()
                .id("rail-peek")
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(f32::from(dir) * self.tray_w))
                .w_full()
                .when(!t.glass_active, |el| el.bg(t.tray_bg).children(grain()))
                .flex()
                .flex_col()
                .overflow_hidden()
                .children(self.render_lens_row(peek_rail, t, window, cx))
                .child(self.render_rail(peek_rail, t, window, cx))
        });
        let rail = div()
            .relative()
            .left(px(self.swipe_progress() * self.tray_w))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(lens_row)
            .child(body)
            .children(peek);
        div()
            .relative()
            .size_full()
            .pt(px(8.))
            .bg(t.tray_bg)
            .flex()
            .flex_col()
            .overflow_hidden()
            .children(grain())
            .child(self.render_tabs(t, cx))
            .child(rail)
            .children(self.render_citation_menu(t, window, cx))
    }

    fn render_rail(
        &self,
        rail: Rail,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.right_tab {
            RightTab::Chat => self.render_chat(rail, t, window, cx),
            RightTab::Criteria => self.render_criteria(rail, t, window, cx),
            RightTab::Flags => self.render_flags_tab(rail, t, window, cx),
        }
    }

    fn render_tabs(&self, t: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.ui_text_scale().max(1.0);
        let full_w = (TAB_W_FULL * scale).ceil();
        let label_max = 46.0 * scale;
        let compact = self.tray_w < (COMPACT_TABS_BELOW + 3.0 * (full_w - TAB_W_FULL));
        let tab_w = if compact { TAB_W_COMPACT } else { full_w };
        let tab_spring = SpringConfig::new(500.0, 36.0, 1.0);
        let tab = |tab: RightTab,
                   glyph: gpui_component::Icon,
                   label: &'static str,
                   cx: &mut Context<Self>| {
            let selected = self.right_tab == tab;
            let idx = usize::from(tab.index());
            let lbl_target = if compact { 0.0 } else { 1.0 };
            let label_el = div()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(label)
                .with_spring(
                    ("rail-tab-lbl", idx),
                    SpringAnimation::new(tab_spring).to(lbl_target),
                    move |el, v| {
                        let v = v.clamp(0.0, 1.0);
                        el.max_w(px(label_max * v)).ml(px(5.0 * v)).opacity(v)
                    },
                );
            div()
                .id(label)
                .h(px(26.))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(crate::ui::ui_px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if selected { t.text } else { t.text_secondary })
                .when(!selected, |el| el.hover(move |s| s.text_color(t.text)))
                .tooltip(command_tooltip_as(
                    label,
                    match tab {
                        RightTab::Chat => Command::TabChat,
                        RightTab::Criteria => Command::TabCriteria,
                        RightTab::Flags => Command::TabFlags,
                    },
                    t,
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.choose_tab(tab, cx);
                }))
                .child(div().flex_shrink_0().flex().items_center().child(glyph))
                .child(label_el)
                .with_spring(
                    ("rail-tab-w", idx),
                    SpringAnimation::new(tab_spring).to(tab_w),
                    |el, w| el.w(px(w.max(0.0))),
                )
        };
        let color_for = |tab: RightTab| {
            if self.right_tab == tab {
                t.text
            } else {
                t.text_secondary
            }
        };
        let target_x = 2.0 + f32::from(self.right_tab.index()) * tab_w;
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
                        "rail-tab-pill-w",
                        SpringAnimation::new(tab_spring).to(tab_w),
                        |el, w| el.w(px(w.max(0.0))),
                    ),
            )
            .with_spring(
                "rail-tab-pill-x",
                SpringAnimation::new(tab_spring).to(target_x),
                |el, x| el.left(px(x)),
            );
        let screened = self.current().is_some_and(|e| {
            e.job.is_none() && (!e.assessments.is_empty() || e.paper.ai_suggestion.is_some())
        });
        let analyze_tip: SharedString = if self.lens_row_visible_live()
            && dual_ready(&self.settings, &self.accounts.models)
        {
            match self.dual_lens {
                DualViewLens::Both => "Re-analyze both AI models (A)".into(),
                DualViewLens::Primary => {
                    let name = slot_identity(
                        &self.settings,
                        &self.accounts.models,
                        ScreenerSlot::Primary,
                    )
                    .map_or_else(|| "AI 1".into(), |i| i.name);
                    format!("Re-analyze with {name} (A)").into()
                }
                DualViewLens::Secondary => {
                    let name = slot_identity(
                        &self.settings,
                        &self.accounts.models,
                        ScreenerSlot::Secondary,
                    )
                    .map_or_else(|| "AI 2".into(), |i| i.name);
                    format!("Re-analyze with {name} (A)").into()
                }
            }
        } else {
            "Re-analyze this paper (A)".into()
        };
        div()
            .h(px(36.))
            .mb(px(6.))
            .pl(px(PAD - 4.))
            .pr(px(PAD - 6.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                div()
                    .relative()
                    .p(px(2.))
                    .rounded(px(9.))
                    .bg(t.hover_fill)
                    .flex()
                    .flex_shrink_0()
                    .child(pill)
                    .child(tab(
                        RightTab::Chat,
                        chat_icon(13., color_for(RightTab::Chat)),
                        "Chat",
                        cx,
                    ))
                    .child(tab(
                        RightTab::Criteria,
                        icon(IconName::ListChecks, 13., color_for(RightTab::Criteria)),
                        "Criteria",
                        cx,
                    ))
                    .child(tab(
                        RightTab::Flags,
                        icon(IconName::Flag, 13., color_for(RightTab::Flags)),
                        "Flags",
                        cx,
                    )),
            )
            .child(div().flex_1())
            // These keep their room and fade, so changing paper moves nothing.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        icon_button("analyze-again", IconName::RotateCw, analyze_tip, t).when(
                            screened,
                            |el| el.on_click(cx.listener(|this, _, _, cx| this.analyze_lens(cx))),
                        ),
                    )
                    .with_spring(
                        "rail-tab-actions",
                        SpringAnimation::new(SpringConfig::new(1600.0, 80.0, 1.0))
                            .to(if screened { 1.0 } else { 0.0 }),
                        |el, shown| {
                            if shown < 0.02 {
                                el.invisible()
                            } else {
                                el.opacity(shown.min(1.0))
                            }
                        },
                    ),
            )
            .child(
                command_icon_button_as(
                    "hide-right-sidebar",
                    IconName::PanelRight,
                    "Hide right panel",
                    Command::ToggleRightSidebar,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_right_sidebar(cx))),
            )
    }

    // --- Criteria shared by both views ------------------------------------------------------

    fn render_no_criteria(&self, rail: Rail, t: Palette, cx: &mut Context<Self>) -> AnyElement {
        let (title, action) = if rail.criteria.is_empty() {
            ("No criteria yet", "Add criteria")
        } else {
            ("No approved criteria", "Review criteria")
        };
        div()
            .py(px(32.))
            .flex()
            .justify_center()
            .child(empty_state(
                title,
                None,
                [button("edit-criteria", action, ButtonKind::Secondary, t)
                    .when(rail.live(), |el| {
                        el.on_click(cx.listener(|this, _, window, cx| {
                            this.open_modal(ModalKind::Protocol, window, cx);
                        }))
                    })
                    .into_any_element()],
                t,
            ))
            .into_any_element()
    }

    /// Shown while the row it belongs to is hovered.
    fn render_ask(
        &self,
        group: SharedString,
        c: &Criterion,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let context = ChatContext::Criterion {
            id: c.id.clone(),
            title: c.title.clone(),
        };
        div()
            .id(SharedString::from(format!("ask-{group}")))
            .size(px(18.))
            .flex_shrink_0()
            .rounded_full()
            .bg(t.selected_fill)
            .flex()
            .items_center()
            .justify_center()
            .text_size(crate::ui::ui_px(11.))
            .line_height(crate::ui::ui_px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_secondary)
            .cursor_pointer()
            .invisible()
            .group_hover(group, |s| s.visible())
            .hover(move |s| s.bg(t.island_btn_hover).text_color(t.text))
            .tooltip(tooltip("Ask about this criterion"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.chat_context = Some(context.clone());
                this.choose_tab(RightTab::Chat, cx);
                this.chat_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }))
            .child("?")
    }

    /// Reasons to read a verdict with care.
    #[allow(clippy::too_many_arguments)]
    fn render_caveats(
        &self,
        rail: Rail,
        c: &Criterion,
        assessment: Option<&CriterionAssessment>,
        slot: ScreenerSlot,
        entry: &PaperEntry,
        scope: &str,
        t: Palette,
    ) -> Option<impl IntoElement + use<>> {
        // Judged against wording the criterion no longer has.
        let outdated = assessment.is_some()
            && match slot {
                ScreenerSlot::Primary => rail.still.map_or_else(
                    || self.criterion_is_outdated_for(&c.id, entry, slot),
                    |copy| copy.outdated.contains(&c.id),
                ),
                ScreenerSlot::Secondary => self.criterion_is_outdated_for(&c.id, entry, slot),
            };
        let unverified = assessment.filter(|a| a.unverified).map(|a| {
            if a.citations.iter().any(|c| !c.verified) {
                "Quote could not be verified in the PDF after 2 retries"
            } else {
                "No quote from the PDF supports this"
            }
        });
        if !outdated && unverified.is_none() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(5.))
                .when(outdated, |el| {
                    el.child(
                        pill(t.hover_fill, t.text_secondary)
                            .id(SharedString::from(format!("outdated-{scope}-{}", c.id)))
                            .tooltip(tooltip("The criterion changed after this analysis"))
                            .child("Outdated"),
                    )
                })
                .when_some(unverified, |el, why| {
                    el.child(
                        pill(t.amber_soft, t.amber)
                            .id(SharedString::from(format!("unverified-{scope}-{}", c.id)))
                            .tooltip(tooltip_always(why))
                            .child("Unverified"),
                    )
                }),
        )
    }

    /// The AI's note on a criterion and the passages it points to.
    fn render_evidence(
        &self,
        rail: Rail,
        scope: &str,
        assessment: &CriterionAssessment,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let links: Vec<AnyElement> = assessment
            .citations
            .iter()
            .enumerate()
            .map(|(i, c)| self.render_citation(rail, format!("{scope}-{i}"), c, true, t, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!assessment.note.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(crate::ui::ui_px(12.5))
                        .line_height(crate::ui::ui_px(18.))
                        .text_color(t.text_secondary)
                        .child(assessment.note.clone()),
                )
            })
            .when(!links.is_empty(), |el| {
                el.child(div().flex().flex_wrap().gap(px(5.)).children(links))
            })
    }

    // --- Citations --------------------------------------------------------------------------

    /// A link to a passage in the PDF. `excerpt` adds the start of the quote after the page.
    /// A quote that was not found in the PDF has no page, so it is neither a link nor citable.
    fn render_citation(
        &self,
        rail: Rail,
        id: String,
        citation: &VerifiedCitation,
        excerpt: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !citation.verified {
            return render_missing_quote(id, &citation.quote, excerpt, t);
        }
        let source = HighlightSource::citation(citation);
        let active = self.is_highlighted(rail, &source);
        let (bg, hover, fg) = if active {
            (t.accent_soft, t.accent_soft, t.accent_text)
        } else {
            (t.selected_fill, t.island_btn_hover, t.text_secondary)
        };
        let target = citation.clone();
        let (quote, page) = (citation.quote.clone(), citation.page);
        let coach_probe = (rail.live()
            && id.starts_with("summary-")
            && page == 2
            && self.tutorial_coach_active())
        .then(|| {
            crate::tutorial::probe_target(
                &self.tutorial_targets,
                crate::tutorial::CoachTarget::CitationP2,
            )
        });
        div()
            .id(SharedString::from(id))
            .relative()
            .h(px(19.))
            .px(px(5.))
            .max_w_full()
            .flex_shrink_0()
            .rounded(px(5.))
            .bg(bg)
            .text_color(fg)
            .text_size(crate::ui::ui_px(11.))
            .line_height(crate::ui::ui_px(14.))
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .when(rail.live(), |el| {
                el.when(self.citation_context_menu.is_none(), |el| {
                    el.tooltip(citation_tooltip(&citation.quote, page, t))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.open_citation(&target, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.focus_handle.focus(window, cx);
                        this.citation_context_menu = Some((ev.position, quote.clone(), page));
                        cx.notify();
                    }),
                )
            })
            .child(icon(IconName::FileText, 11., fg))
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("p. {page}")),
            )
            .when(excerpt, |el| {
                el.child(
                    div()
                        .min_w_0()
                        .max_w(px(170.))
                        .truncate()
                        .child(one_line(&citation.quote)),
                )
            })
            .children(coach_probe)
            .into_any_element()
    }

    /// An answer's Markdown, with a link wherever it marks a citation. Citations it never
    /// marks run on after the last word. GPUI cannot put an element inside a run of text, so
    /// a line with links is laid out word by word.
    fn render_prose(
        &self,
        rail: Rail,
        scope: &str,
        text: &str,
        citations: &[&VerifiedCitation],
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut links = 0;
        let mut link = |this: &Self, c: &VerifiedCitation, cx: &mut Context<Self>| {
            links += 1;
            this.render_citation(rail, format!("{scope}-{links}"), c, false, t, cx)
        };
        let lines = prose_lines(text, citations);
        div()
            .flex()
            .flex_col()
            .text_size(crate::ui::ui_px(12.5))
            .line_height(crate::ui::ui_px(20.))
            .children(lines.into_iter().map(|words| {
                if words.is_empty() {
                    return div().h(px(8.)).into_any_element();
                }
                let has_link = words.iter().flatten().any(|p| matches!(p, Piece::Link(_)));
                if !has_link {
                    return plain_line(&words, t).into_any_element();
                }
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(3.5))
                    .children(words.into_iter().map(|word| {
                        div()
                            .max_w_full()
                            .flex()
                            .items_center()
                            .children(word.into_iter().map(|piece| match piece {
                                Piece::Link(c) => link(self, c, cx),
                                Piece::Text(text, style) => {
                                    div().child(styled(text, style, t)).into_any_element()
                                }
                            }))
                    }))
                    .into_any_element()
            }))
    }

    /// The menu from right-clicking a citation, at the pointer.
    fn render_citation_menu(
        &self,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = presence(
            "citation-menu",
            self.citation_context_menu.clone(),
            window,
            cx,
        )?;
        let (at, quote, page) = p.value.clone();
        let source = self
            .current()
            .and_then(|e| e.paper.authors_year.clone().or(Some(e.paper.title.clone())))
            .unwrap_or_default();
        let copied = format!("“{}” — {source}, p. {page}", one_line(&quote));
        // The menu covers the link it came from, so the passage can still be read from here.
        let preview = quote_tooltip(&quote, page, t);
        let menu = popover(t)
            .id("citation-menu")
            .w(px(210.))
            .p(px(4.))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.citation_context_menu = None;
                cx.notify();
            }))
            .child(
                menu_item("citation-copy", IconName::Copy, "Copy quote with page", t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.citation_context_menu = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        this.notice("Quote copied", cx);
                    }),
                ),
            )
            .child(
                menu_item(
                    "citation-jump",
                    IconName::ArrowRight,
                    format!("Jump to page {page}"),
                    t,
                )
                .tooltip(preview)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.citation_context_menu = None;
                    let cited = this
                        .current()
                        .and_then(|e| e.citations().find(|c| c.page == page && c.quote == quote))
                        .cloned();
                    match cited {
                        Some(citation) => this.open_citation(&citation, cx),
                        None => this.reveal(page, None),
                    }
                    cx.notify();
                })),
            );
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(p.apply(menu)),
            )
            .with_priority(2),
        )
    }

    fn is_highlighted(&self, rail: Rail, source: &HighlightSource) -> bool {
        let shown = match rail.still {
            Some(copy) => copy.highlight.as_ref(),
            None => self.active_highlight.as_ref().map(|h| &h.source),
        };
        shown == Some(source)
    }

    /// The reveal under way for the open paper, and how long it has run.
    fn revealing(&self, rail: Rail, cx: &App) -> Option<(&Reveal, Duration)> {
        let reveal = self.analysis.reveal.as_ref().filter(|_| rail.live())?;
        let age = if cx.reduce_motion() {
            REVEAL
        } else {
            cx.background_executor()
                .now()
                .duration_since(reveal.started)
        };
        Some((reveal, age))
    }

    /// Dim a result the paper is being analyzed again to replace.
    fn muted_while_analyzing(&self, rail: Rail, key: &str, element: AnyElement) -> AnyElement {
        let Some(entry) = rail.entry else {
            return element;
        };
        let stale = entry.job.is_some();
        let dim = |el: Div, by: f32| el.opacity(1.0 - 0.5 * by.clamp(0.0, 1.0));
        let holder = div().flex_shrink_0().child(element);
        if !rail.live() {
            return dim(holder, if stale { 1.0 } else { 0.0 }).into_any_element();
        }
        let spring = SpringConfig::new(520.0, 44.0, 1.0);
        holder
            .with_spring(
                SharedString::from(format!("rail-stale-{key}-{}", entry.paper.id)),
                SpringAnimation::new(spring).to(if stale { 1.0 } else { 0.0 }),
                dim,
            )
            .into_any_element()
    }

    fn has_ai_evidence(entry: &PaperEntry) -> bool {
        entry.has_ai_evidence()
    }

    fn render_blinded_ai(
        &self,
        rail: Rail,
        paper_id: String,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .py(px(28.))
            .px(px(PAD))
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(crate::ui::ui_px(12.5))
                    .line_height(crate::ui::ui_px(18.))
                    .text_color(t.text_secondary)
                    .child("AI evidence hidden until you record a decision"),
            )
            .child(
                button("reveal-ai-evidence", "Reveal", ButtonKind::Quiet, t).when(
                    rail.live(),
                    |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.revealed_ai_papers.insert(paper_id.clone());
                            cx.notify();
                        }))
                    },
                ),
            )
            .into_any_element()
    }

    fn render_paper_meta(&self, entry: &PaperEntry, t: Palette) -> Option<AnyElement> {
        let mut items: Vec<(String, bool)> = Vec::new();
        if let Some(id) = entry
            .paper
            .covidence_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.push((format!("Covidence #{}", id.trim_start_matches('#')), true));
        }
        if let Some(doi) = entry
            .paper
            .doi
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.push((format!("DOI {doi}"), true));
        }
        if let Some(journal) = entry
            .paper
            .journal
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.push((journal.to_string(), false));
        }
        if let Some(date) = entry
            .paper
            .published_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.push((date.to_string(), false));
        }
        if items.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(10.))
                .gap_y(px(2.))
                .text_size(crate::ui::ui_px(11.5))
                .text_color(t.text_muted)
                .children(items.into_iter().map(|(text, mono)| {
                    div()
                        .min_w_0()
                        .when(mono, |el| el.font_family(MONO_FONT_FAMILY))
                        .child(text)
                }))
                .into_any_element(),
        )
    }

    // --- Chat -------------------------------------------------------------------------------

    fn render_chat(
        &self,
        rail: Rail,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = rail.entry;
        let mut stream: Vec<AnyElement> = Vec::new();
        if let Some(meta) = entry.and_then(|e| self.render_paper_meta(e, t)) {
            stream.push(meta);
        }
        if rail.shown_criteria().is_empty() {
            stream.push(self.render_no_criteria(rail, t, cx));
        } else if let Some(entry) = entry {
            stream.push(self.render_screening(rail, entry, t, cx));
        }
        let blinded = entry.is_some_and(|e| self.ai_hidden_for(&e.paper.id));
        if let Some(entry) = entry.filter(|e| !e.chat.is_empty()) {
            let has_ai_chat = entry
                .chat
                .iter()
                .any(|m| m.role == ChatRole::Assistant || m.decision_proposal.is_some());
            if blinded && has_ai_chat {
                if !Self::has_ai_evidence(entry) {
                    stream.push(hairline(t).my(px(2.)).into_any_element());
                    stream.push(self.render_blinded_ai(rail, entry.paper.id.clone(), t, cx));
                }
            } else {
                stream.push(hairline(t).my(px(2.)).into_any_element());
                stream.extend(entry.chat.iter().map(|m| match m.role {
                    ChatRole::User => render_question(m, t),
                    ChatRole::Assistant => self.render_answer(rail, m, t, cx),
                }));
            }
        }
        let content = div()
            .px(px(PAD))
            .pt(px(8.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(stream);
        let scroll = match rail.still {
            None => {
                let inner = div()
                    .relative()
                    .size_full()
                    .child(lens_swipe_capture(cx))
                    .child(
                        div()
                            .id("chat-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.chat_scroll)
                            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                            .child(content),
                    );
                tray_scroll_fades(inner, &self.chat_scroll, t, window).into_any_element()
            }
            Some(copy) => div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(content.relative().top(copy.chat_scroll))
                .into_any_element(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(scroll)
            .children(entry.map(|_| self.render_composer(rail, t, window, cx)))
            .into_any_element()
    }

    /// Where the paper stands with the AI: queued/running steps once above the lens pager, then
    /// the lens-aware summary and checklist.
    fn render_screening(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.ai_hidden_for(&entry.paper.id) && Self::has_ai_evidence(entry) {
            return self.render_blinded_ai(rail, entry.paper.id.clone(), t, cx);
        }
        let reveal = self.revealing(rail, cx);
        let age = reveal.map_or(REVEAL, |(_, age)| age);
        let dual_visible = self.lens_row_visible(rail);
        let mut header_blocks: Vec<AnyElement> = Vec::new();

        // Queued/running steps show once above the pager. When Row 2 is hidden, the centered
        // empty/error state also lives here.
        if let Some(state) = self.render_analysis_state(rail, entry, t, cx) {
            header_blocks.push(rising(state, eased(age, 0, 160)));
        }

        let lens_body = if dual_visible {
            let swiping = rail.live() && self.lens_in_motion();
            let offset = if swiping {
                self.lens_swipe.as_ref().map_or(0.0, |s| s.offset_x)
            } else {
                0.0
            };
            let active_lens = rail.lens;
            let here_page = div()
                .px(px(PAD))
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.render_chat_lens_page(rail.with_lens(active_lens), entry, t, cx))
                .into_any_element();
            let here_page = if rail.live() && !swiping {
                let enter = self.lens_enter;
                enter_from(
                    div().flex_shrink_0().child(here_page),
                    ("chat-lens-enter", enter.generation),
                    enter.from,
                    enter.stiffness,
                    enter.fade,
                )
                .into_any_element()
            } else {
                here_page
            };
            let beside = if rail.live() && swiping {
                self.lens_swipe_beside().map(|(neighbor, dir)| {
                    let page = div()
                        .px(px(PAD))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .child(self.render_chat_lens_page(rail.with_lens(neighbor), entry, t, cx))
                        .into_any_element();
                    (neighbor.index(), dir, page)
                })
            } else {
                None
            };
            Some(
                div()
                    .mx(px(-PAD))
                    .flex_shrink_0()
                    .child(LensPager {
                        key: SharedString::from(format!("chat-pager-{}", entry.paper.id)),
                        offset,
                        width: self.tray_w,
                        chat_height: true,
                        here: (active_lens.index(), here_page),
                        beside,
                    })
                    .into_any_element(),
            )
        } else {
            let mut single: Vec<AnyElement> = Vec::new();
            if let Some(reading) = saved_reading(entry, ScreenerSlot::Primary) {
                let summary = self.render_single_recommendation(
                    rail,
                    "summary",
                    reading,
                    t,
                    cx,
                );
                single.push(self.muted_while_analyzing(
                    rail,
                    "summary",
                    rising(summary, eased(age, 0, 160)),
                ));
                if !reading.assessments.is_empty() {
                    let checklist = self.render_accordion_for(
                        rail,
                        entry,
                        ScreenerSlot::Primary,
                        reading.assessments,
                        t,
                        cx,
                    );
                    single.push(self.muted_while_analyzing(
                        rail,
                        "checklist",
                        rising(checklist, eased(age, 35, 150)),
                    ));
                }
            }
            (!single.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .children(single)
                    .into_any_element()
            })
        };

        let content = div()
            .relative()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(header_blocks)
            .children(lens_body)
            .children(reveal.and_then(|(reveal, age)| ghost(reveal, age, t)))
            .into_any_element();
        if !rail.live() {
            return content;
        }
        Reflow {
            key: SharedString::from(format!("rail-analysis-{}", entry.paper.id)),
            serial: self.analysis.reveal.as_ref().map_or(0, |r| r.serial),
            content,
        }
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_slot_failure(
        &self,
        rail: Rail,
        slot: ScreenerSlot,
        label: Option<&SharedString>,
        message: &str,
        run_both: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let btn_id = if run_both {
            SharedString::from("retry-both-slots")
        } else {
            SharedString::from(format!("retry-slot-{}", slot.as_str()))
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .when_some(label, |el, name| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(crate::ui::ui_px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_secondary)
                        .child(dot(6., t.red))
                        .child(name.clone()),
                )
            })
            .child(
                div()
                    .text_size(crate::ui::ui_px(12.5))
                    .line_height(crate::ui::ui_px(18.))
                    .text_color(t.red)
                    .child(message.to_string()),
            )
            .child(
                button(btn_id, "Try again", ButtonKind::Secondary, t).when(rail.live(), |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        if run_both {
                            this.analyze_current_paper(cx);
                        } else {
                            this.analyze_slot(slot, cx);
                        }
                    }))
                }),
            )
            .into_any_element()
    }

    fn render_slot_pending(
        &self,
        rail: Rail,
        slot: ScreenerSlot,
        ident: &ScreenerIdentity,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = ident.name.clone();
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .text_size(crate::ui::ui_px(12.5))
                    .line_height(crate::ui::ui_px(18.))
                    .text_color(t.text_secondary)
                    .child(format!("{name} hasn't screened this paper")),
            )
            .child(
                button(
                    SharedString::from(format!("run-slot-{}", slot.as_str())),
                    format!("Run {name}"),
                    ButtonKind::Secondary,
                    t,
                )
                .when(rail.live(), |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.analyze_slot(slot, cx);
                    }))
                }),
            )
            .into_any_element()
    }

    /// Chat body above the shared thread for one lens.
    fn render_chat_lens_page(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lens = rail.lens;
        let [first, second] = self.lens_row_identities(entry);
        let running = self.screening.running_slots(&entry.paper.id);
        let p_state = slot_state(entry, ScreenerSlot::Primary, running, &self.failed_screens);
        let s_state = slot_state(entry, ScreenerSlot::Secondary, running, &self.failed_screens);
        let reveal = self.revealing(rail, cx);
        let age = reveal.map_or(REVEAL, |(_, age)| age);

        match lens {
            DualViewLens::Both => {
                let p_reading = match p_state {
                    SlotState::Done(r) => Some(r),
                    SlotState::Running | SlotState::Failed(_) => {
                        saved_reading(entry, ScreenerSlot::Primary)
                    }
                    SlotState::NotRun => None,
                };
                let s_reading = match s_state {
                    SlotState::Done(r) => Some(r),
                    SlotState::Running | SlotState::Failed(_) => {
                        saved_reading(entry, ScreenerSlot::Secondary)
                    }
                    SlotState::NotRun => None,
                };
                let mut blocks: Vec<AnyElement> = Vec::new();
                match (p_reading, s_reading) {
                    (Some(pr), Some(sr)) => {
                        let differs = pr.decision != sr.decision;
                        let heading = if differs {
                            div().text_color(t.amber).child("The AI models disagree")
                        } else {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(div().text_color(t.text).child("Both AI models:"))
                                .child(
                                    div()
                                        .text_color(decision_color(pr.decision, t))
                                        .child(pr.decision.label()),
                                )
                        }
                        .text_size(crate::ui::ui_px(13.5))
                        .line_height(crate::ui::ui_px(18.))
                        .font_weight(FontWeight::SEMIBOLD);

                        let summary_block = div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(heading)
                            .child(self.render_both_screener_side(
                                rail, "p", pr, &first, differs, t, cx,
                            ))
                            .child(self.render_both_screener_side(
                                rail, "s", sr, &second, differs, t, cx,
                            ));
                        blocks.push(self.muted_while_analyzing(
                            rail,
                            "both-summary",
                            rising(summary_block.into_any_element(), eased(age, 0, 160)),
                        ));

                        if let (Some(prun), Some(srun)) =
                            (entry.primary_run.as_ref(), entry.secondary_run.as_ref())
                        {
                            let diffs: Vec<DualComparisonRow> =
                                compare_screening_runs(rail.criteria, prun, srun)
                                    .into_iter()
                                    .filter(|r| r.differs)
                                    .collect();
                            if !diffs.is_empty() {
                                let open =
                                    rail.still.map_or(&self.expanded_criteria, |c| &c.expanded);
                                let diff_rows = diffs.into_iter().map(|row| {
                                    self.render_chat_diff_row(
                                        rail,
                                        entry,
                                        &row,
                                        &first.name,
                                        &second.name,
                                        open,
                                        t,
                                        cx,
                                    )
                                });
                                let list = div().flex().flex_col().children(diff_rows);
                                blocks.push(self.muted_while_analyzing(
                                    rail,
                                    "both-diffs",
                                    rising(list.into_any_element(), eased(age, 35, 150)),
                                ));
                            }
                        }
                    }
                    (Some(pr), None) => {
                        let summary =
                            self.render_both_screener_side(rail, "p", pr, &first, true, t, cx);
                        blocks.push(self.muted_while_analyzing(
                            rail,
                            "summary-p",
                            rising(summary.into_any_element(), eased(age, 0, 160)),
                        ));
                    }
                    (None, Some(sr)) => {
                        let summary =
                            self.render_both_screener_side(rail, "s", sr, &second, true, t, cx);
                        blocks.push(self.muted_while_analyzing(
                            rail,
                            "summary-s",
                            rising(summary.into_any_element(), eased(age, 0, 160)),
                        ));
                    }
                    (None, None) => {}
                }

                // Per-slot failure or pending messages below any finished reading.
                match (p_state, s_state) {
                    (SlotState::Failed(m1), SlotState::Failed(m2)) if m1 == m2 => {
                        blocks.push(self.render_slot_failure(
                            rail,
                            ScreenerSlot::Primary,
                            None,
                            m1,
                            true,
                            t,
                            cx,
                        ));
                    }
                    (p, s) => {
                        if let SlotState::Failed(m) = p {
                            blocks.push(self.render_slot_failure(
                                rail,
                                ScreenerSlot::Primary,
                                Some(&first.name),
                                m,
                                false,
                                t,
                                cx,
                            ));
                        }
                        if let SlotState::Failed(m) = s {
                            blocks.push(self.render_slot_failure(
                                rail,
                                ScreenerSlot::Secondary,
                                Some(&second.name),
                                m,
                                false,
                                t,
                                cx,
                            ));
                        }
                        if matches!(p, SlotState::NotRun) && p_reading.is_none() {
                            blocks.push(self.render_slot_pending(
                                rail,
                                ScreenerSlot::Primary,
                                &first,
                                t,
                                cx,
                            ));
                        }
                        if matches!(s, SlotState::NotRun) && s_reading.is_none() {
                            blocks.push(self.render_slot_pending(
                                rail,
                                ScreenerSlot::Secondary,
                                &second,
                                t,
                                cx,
                            ));
                        }
                    }
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(blocks)
                    .into_any_element()
            }
            DualViewLens::Primary | DualViewLens::Secondary => {
                let slot = lens.slot().unwrap_or(ScreenerSlot::Primary);
                let (state, ident) = match slot {
                    ScreenerSlot::Primary => (p_state, &first),
                    ScreenerSlot::Secondary => (s_state, &second),
                };
                let saved = saved_reading(entry, slot);
                match state {
                    SlotState::Done(r) => {
                        let mut blocks = vec![self.muted_while_analyzing(
                            rail,
                            "slot-summary",
                            rising(
                                self.render_single_recommendation(
                                    rail,
                                    &format!("summary-{}", slot.as_str()),
                                    r,
                                    t,
                                    cx,
                                ),
                                eased(age, 0, 160),
                            ),
                        )];
                        if !r.assessments.is_empty() {
                            blocks.push(self.muted_while_analyzing(
                                rail,
                                "slot-checklist",
                                rising(
                                    self.render_accordion_for(
                                        rail,
                                        entry,
                                        slot,
                                        r.assessments,
                                        t,
                                        cx,
                                    ),
                                    eased(age, 35, 150),
                                ),
                            ));
                        }
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .children(blocks)
                            .into_any_element()
                    }
                    SlotState::Running => {
                        if let Some(r) = saved {
                            let mut blocks = vec![self.muted_while_analyzing(
                                rail,
                                "slot-summary",
                                self.render_single_recommendation(
                                    rail,
                                    &format!("summary-{}", slot.as_str()),
                                    r,
                                    t,
                                    cx,
                                ),
                            )];
                            if !r.assessments.is_empty() {
                                blocks.push(self.muted_while_analyzing(
                                    rail,
                                    "slot-checklist",
                                    self.render_accordion_for(
                                        rail,
                                        entry,
                                        slot,
                                        r.assessments,
                                        t,
                                        cx,
                                    ),
                                ));
                            }
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(14.))
                                .children(blocks)
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        }
                    }
                    SlotState::Failed(msg) => {
                        let mut blocks =
                            vec![self.render_slot_failure(rail, slot, None, msg, false, t, cx)];
                        if let Some(r) = saved {
                            blocks.push(self.muted_while_analyzing(
                                rail,
                                "slot-summary",
                                self.render_single_recommendation(
                                    rail,
                                    &format!("summary-{}", slot.as_str()),
                                    r,
                                    t,
                                    cx,
                                ),
                            ));
                            if !r.assessments.is_empty() {
                                blocks.push(self.muted_while_analyzing(
                                    rail,
                                    "slot-checklist",
                                    self.render_accordion_for(
                                        rail,
                                        entry,
                                        slot,
                                        r.assessments,
                                        t,
                                        cx,
                                    ),
                                ));
                            }
                        }
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .children(blocks)
                            .into_any_element()
                    }
                    SlotState::NotRun => self.render_slot_pending(rail, slot, ident, t, cx),
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_both_screener_side(
        &self,
        rail: Rail,
        scope_tag: &str,
        reading: Reading<'_>,
        ident: &ScreenerIdentity,
        show_decision: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let rests_on = deciding(
            reading.assessments,
            reading.decision,
            reading.primary_criterion_id,
        );
        let reason = if !reading.reason.is_empty() {
            reading.reason.to_string()
        } else {
            rests_on
                .iter()
                .map(|a| a.note.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(crate::ui::ui_px(11.5))
            .when_some(ident.mark, |el, lab| {
                el.child(provider_mark(lab, 12., true, t.text))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .child(ident.name.clone()),
            )
            .when(show_decision, |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(decision_color(reading.decision, t))
                        .child(reading.decision.label()),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(header)
            .child(self.render_prose(
                rail,
                &format!("both-{scope_tag}"),
                &reason,
                &one_per_page(&rests_on),
                t,
                cx,
            ))
    }

    fn render_single_recommendation(
        &self,
        rail: Rail,
        scope: &str,
        reading: Reading<'_>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let heading = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(crate::ui::ui_px(13.5))
            .line_height(crate::ui::ui_px(18.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().text_color(t.text).child("Suggestion:"))
            .child(
                div()
                    .text_color(decision_color(reading.decision, t))
                    .child(reading.decision.label()),
            );
        let rests_on = deciding(
            reading.assessments,
            reading.decision,
            reading.primary_criterion_id,
        );
        let reason = if !reading.reason.is_empty() {
            reading.reason.to_string()
        } else {
            rests_on
                .iter()
                .map(|a| a.note.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let links = one_per_page(&rests_on);
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading)
            .child(self.render_prose(rail, scope, &reason, &links, t, cx))
            .into_any_element()
    }

    /// Differing criterion disclosure inside Chat's `Both` view (closed by default, key `chat-dual:{id}`).
    #[allow(clippy::too_many_arguments)]
    fn render_chat_diff_row(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        row: &DualComparisonRow,
        p_label: &str,
        s_label: &str,
        expanded: &HashSet<String>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toggle_key = format!("chat-dual:{}", row.criterion_id);
        let is_open = expanded.contains(&toggle_key);
        let (p_text, p_is_opt) = assessment_verdict_text(&row.criterion, row.primary.as_ref());
        let (s_text, s_is_opt) = assessment_verdict_text(&row.criterion, row.secondary.as_ref());
        let p_color = verdict_color(row.primary.as_ref().map(|a| a.verdict), t);
        let s_color = verdict_color(row.secondary.as_ref().map(|a| a.verdict), t);
        let toggle = toggle_key.clone();
        let row_el = div()
            .id(SharedString::from(format!("chat-diff-{}", row.criterion_id)))
            .mx(px(-6.))
            .px(px(6.))
            .py(px(6.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover_fill))
            .when(rail.live(), |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_dual_row(&toggle, cx);
                }))
            });
        let title = row.criterion_title.clone();
        let row_fn = move |open: f32| {
            row_el
                .child(
                    icon(IconName::ChevronRight, 13., t.text_muted)
                        .rotate(Radians(open * FRAC_PI_2)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .child(dot(6., p_color))
                        .child(dot(6., s_color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::ui::ui_px(12.5))
                        .line_height(crate::ui::ui_px(18.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::ui::ui_px(11.5))
                        .text_color(t.amber)
                        .child("Differs"),
                )
                .into_any_element()
        };
        let body = div()
            .pl(px(20.))
            .pt(px(2.))
            .pb(px(8.))
            .child(self.render_dual_criterion_body(
                rail,
                entry,
                &format!("chat-diff-{}", row.criterion_id),
                row,
                p_label,
                s_label,
                p_text,
                s_text,
                p_is_opt,
                s_is_opt,
                true,
                t,
                cx,
            ));
        Disclosure {
            key: SharedString::from(format!("chat-diff-body-{}", row.criterion_id)),
            open: is_open,
            row: Box::new(row_fn),
            body: body.into_any_element(),
        }
        .into_any_element()
    }

    fn toggle_criterion(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.expanded_criteria.remove(id) {
            self.expanded_criteria.insert(id.to_string());
        }
        cx.notify();
    }

    fn render_accordion_for(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        slot: ScreenerSlot,
        assessments: &[CriterionAssessment],
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = rail.still.map_or(&self.expanded_criteria, |c| &c.expanded);
        let rows: Vec<AnyElement> = rail
            .shown_criteria()
            .into_iter()
            .map(|c| {
                let expanded = open.contains(&c.id);
                let assessment = assessments.iter().find(|a| a.criterion_id == c.id);
                let verdict = assessment.map(|a| a.verdict);
                let group = SharedString::from(format!("accordion-{}", c.id));
                let id = c.id.clone();
                let row = div()
                    .id(group.clone())
                    .group(group.clone())
                    .mx(px(-6.))
                    .px(px(6.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .when(rail.live(), |el| {
                        el.on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_criterion(&id, cx)),
                        )
                    });
                let ask = if rail.live() {
                    self.render_ask(group, c, t, cx).into_any_element()
                } else {
                    // The room the hidden button takes.
                    div().size(px(18.)).flex_shrink_0().into_any_element()
                };
                let title = c.title.clone();
                let rule_tip = criterion_rule_tooltip(c);
                let live = rail.live();
                let title_id = SharedString::from(if live {
                    format!("accordion-title-{}", c.id)
                } else {
                    format!("peek-accordion-title-{}", c.id)
                });
                let (verdict_text, is_option_verdict) = assessment_verdict_text(c, assessment);
                let verdict_id = SharedString::from(if live {
                    format!("accordion-verdict-{}", c.id)
                } else {
                    format!("peek-accordion-verdict-{}", c.id)
                });
                let verdict_tip = (live && is_option_verdict && verdict_text.chars().count() > 16)
                    .then(|| verdict_text.clone());
                let row = move |open: f32| {
                    row.child(
                        icon(IconName::ChevronRight, 13., t.text_muted)
                            .rotate(Radians(open * FRAC_PI_2)),
                    )
                    .child(dot(7., verdict_color(verdict, t)))
                    .child(
                        div()
                            .id(title_id)
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::ui_px(12.5))
                            .line_height(crate::ui::ui_px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .when_some(rule_tip.filter(|_| live), |el, tip| {
                                el.tooltip(tooltip(tip))
                            })
                            .child(title),
                    )
                    .child(ask)
                    .child(
                        div()
                            .id(verdict_id)
                            .flex_shrink_0()
                            .max_w(px(130.))
                            .truncate()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(verdict_color(verdict, t))
                            .when_some(verdict_tip, |el, tip| el.tooltip(tooltip(tip)))
                            .child(verdict_text),
                    )
                    .into_any_element()
                };
                let mut body_items: Vec<AnyElement> = Vec::new();
                if let Some(a) = assessment {
                    if !a.note.is_empty() || !a.citations.is_empty() {
                        body_items.push(
                            self.render_evidence(rail, &format!("row-{}", c.id), a, t, cx)
                                .into_any_element(),
                        );
                    }
                } else {
                    if !c.description.is_empty() {
                        body_items.push(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .line_height(crate::ui::ui_px(17.))
                                .text_color(t.text_secondary)
                                .child(c.description.clone())
                                .into_any_element(),
                        );
                    }
                    if c.kind == CriterionKind::OneOf && !c.options.is_empty() {
                        body_items.push(render_option_chips(&c.options, t));
                    }
                }
                if let Some(caveats) = self.render_caveats(
                    rail,
                    c,
                    assessment,
                    slot,
                    entry,
                    &format!("row-{}", slot.as_str()),
                    t,
                ) {
                    body_items.push(caveats.into_any_element());
                }
                let body = div()
                    .pl(px(27.))
                    .pt(px(2.))
                    .pb(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(body_items);
                Disclosure {
                    key: SharedString::from(format!("body-{}-{}", entry.paper.id, c.id)),
                    open: expanded,
                    row: Box::new(row),
                    body: body.into_any_element(),
                }
                .into_any_element()
            })
            .collect();
        div().flex().flex_col().children(rows).into_any_element()
    }

    fn show_chat_bylines(&self, entry: &PaperEntry) -> bool {
        if entry.primary_run.is_some() && entry.secondary_run.is_some() {
            return true;
        }
        if dual_ready(&self.settings, &self.accounts.models) {
            return true;
        }
        let mut first_speaker: Option<(&str, Option<&str>)> = None;
        for msg in &entry.chat {
            if msg.role != ChatRole::Assistant {
                continue;
            }
            let Some(p) = msg.provider.as_deref() else {
                continue;
            };
            let speaker = (p, msg.model.as_deref());
            match first_speaker {
                None => first_speaker = Some(speaker),
                Some(first) if first != speaker => return true,
                Some(_) => {}
            }
        }
        false
    }

    fn render_answer(
        &self,
        rail: Rail,
        m: &ChatMessage,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reply = match rail.still {
            Some(copy) => copy
                .reply
                .as_ref()
                .map(|(id, steps)| (id, steps.as_slice())),
            None => self
                .current_reply()
                .map(|r| (&r.message_id, r.steps.as_slice())),
        };
        let fresh = if rail.live() {
            self.analysis.seen_reply_steps
        } else {
            usize::MAX
        };
        let thinking = reply
            .filter(|&(id, _)| *id == m.id)
            .filter(|(_, steps)| !steps.is_empty() || m.content.is_empty())
            .map(|(_, steps)| {
                render_thinking_stream(
                    SharedString::from(format!("reply-think-{}", m.id)),
                    "Thinking",
                    steps,
                    None,
                    fresh,
                    t,
                )
            });
        let byline = m
            .provider
            .as_deref()
            .filter(|_| rail.entry.is_some_and(|e| self.show_chat_bylines(e)))
            .map(|provider| {
                let ident = saved_identity(&self.accounts.models, provider, m.model.as_deref());
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(crate::ui::ui_px(11.5))
                    .line_height(crate::ui::ui_px(15.))
                    .text_color(t.text_muted)
                    .when_some(ident.mark, |el, lab| {
                        el.child(provider_mark(lab, 12., false, t.text_muted))
                    })
                    .child(ident.name)
            });
        let citations: Vec<&VerifiedCitation> = m.citations.iter().collect();
        let blinded = rail.entry.is_some_and(|e| self.ai_hidden_for(&e.paper.id));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(!m.content.is_empty() || !citations.is_empty(), |el| {
                let scope = format!("msg-{}", m.id);
                el.child(self.render_prose(rail, &scope, &m.content, &citations, t, cx))
            })
            .children(thinking)
            .when_some(
                m.decision_proposal.as_ref().filter(|_| !blinded),
                |el, proposal| el.child(self.render_proposal(rail, &m.id, proposal, t, cx)),
            );
        match byline {
            Some(byline) => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(byline)
                .child(body)
                .into_any_element(),
            None => body.into_any_element(),
        }
    }

    fn render_proposal(
        &self,
        rail: Rail,
        message_id: &str,
        proposal: &DecisionChangeProposal,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let respond = |name: &'static str, accept: bool, kind, cx: &mut Context<Self>| {
            let id = message_id.to_string();
            button(
                SharedString::from(format!("{name}-{message_id}")),
                name,
                kind,
                t,
            )
            .when(rail.live(), |el| {
                el.on_click(cx.listener(move |this, _, _, cx| {
                    this.respond_to_proposal(&id, accept, cx);
                }))
            })
        };
        let answer = match proposal.status {
            ProposalStatus::Pending => div()
                .flex()
                .gap(px(6.))
                .child(respond("Accept", true, ButtonKind::Primary, cx))
                .child(respond("Ignore", false, ButtonKind::Secondary, cx)),
            ProposalStatus::Accepted => answered("Accepted", t),
            ProposalStatus::Ignored => answered("Ignored", t),
        };
        div()
            .pt(px(4.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(crate::ui::ui_px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(dot(7., decision_color(proposal.suggested_decision, t)))
                    .child(format!(
                        "Change decision to {}",
                        proposal.suggested_decision.label()
                    )),
            )
            .child(
                div()
                    .text_size(crate::ui::ui_px(12.))
                    .line_height(crate::ui::ui_px(17.))
                    .text_color(t.text_secondary)
                    .child(proposal.reason.clone()),
            )
            .child(answer)
    }

    fn render_composer(
        &self,
        rail: Rail,
        t: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let replying = match rail.still {
            Some(copy) => copy.reply.is_some(),
            None => self.current_reply().is_some(),
        };
        let typed = self.chat_input.read(cx).value();
        let can_send = !typed.trim().is_empty();
        let context = rail
            .still
            .map_or(self.chat_context.as_ref(), |copy| copy.context.as_ref());
        let context = context.map(|context| {
            let label = context.label();
            let full_tip = match context {
                ChatContext::Quote { page, quote } => {
                    format!("Page {page}: \u{201c}{}\u{201d}", one_line(quote))
                }
                ChatContext::Criterion { title, .. } => title.clone(),
            };
            let pill = div().w_full().min_w_0().flex().child(
                pill(t.accent_soft, t.accent_text)
                    .id("asking-about-pill")
                    .h(px(24.))
                    .pr(px(3.))
                    .max_w_full()
                    .min_w_0()
                    .tooltip(tooltip(full_tip))
                    .child(div().min_w_0().truncate().child(label.clone()))
                    .child(
                        icon_button_custom(
                            "clear-context",
                            icon(IconName::Close, 13., t.accent_text.opacity(0.75)),
                            "Remove context",
                            t,
                        )
                        .size(px(18.))
                        .when(rail.live(), |el| {
                            el.on_click(cx.listener(|this, _, _, cx| {
                                this.chat_context = None;
                                cx.notify();
                            }))
                        }),
                    ),
            );
            if rail.live() {
                appear(pill, SharedString::from(format!("context-{label}"))).into_any_element()
            } else {
                pill.into_any_element()
            }
        });
        let (fill, mark) = if replying || can_send {
            (t.primary_bg, t.primary_fg)
        } else {
            (t.selected_fill, t.text_muted)
        };
        let round = |id: &'static str, name: IconName, tip: &'static str| {
            div()
                .id(id)
                .size(px(28.))
                .flex_shrink_0()
                .rounded_full()
                .bg(fill)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(tooltip(tip))
                .child(icon(name, 14., mark))
        };
        let send = if replying {
            round("stop-reply", IconName::Square, "Stop answering").when(rail.live(), |el| {
                el.on_click(cx.listener(|this, _, _, cx| this.stop_reply(cx)))
            })
        } else {
            round("send", IconName::ArrowUp, "Send (Enter)").when(rail.live(), |el| {
                el.on_click(cx.listener(|this, _, window, cx| this.submit_chat(window, cx)))
            })
        };
        let mic = self.render_mic(rail, t, cx);
        let menu = rail.live().then(|| {
            self.render_model_menu(
                "model-picker",
                self.model_menu == Some(MenuHost::Composer),
                set_composer_model_menu,
                MenuSide::Above,
                self.settings.secondary_provider.is_some(),
                self.menu_slot,
                t,
                cx,
            )
        });
        let input = if rail.live() {
            Input::new(&self.chat_input)
                .appearance(false)
                .w_full()
                .text_size(crate::ui::ui_px(12.5))
                .into_any_element()
        } else {
            // Looks like the input, which there is only ever one of.
            let (text, color) = if typed.is_empty() {
                ("Ask about this paper".into(), t.text_muted)
            } else {
                (typed, t.text)
            };
            div()
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .text_color(color)
                .child(div().min_w_0().truncate().child(text))
                .into_any_element()
        };
        div()
            .relative()
            .flex_shrink_0()
            .px(px(PAD - 4.))
            .pt(px(10.))
            .pb(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(context)
            .children(if rail.live() {
                self.render_starter_question(t, cx)
            } else {
                None
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        field(t)
                            .h(px(40.))
                            .pl(px(4.))
                            .pr(px(6.))
                            .rounded(px(12.))
                            .bg(t.glass_card_bg)
                            .when(t.glass_active, |el| {
                                el.border(px(0.5)).border_color(t.island_ring)
                            })
                            .child(div().flex_1().min_w_0().child(input))
                            .children(mic)
                            .child(send),
                    )
                    .child(self.render_composer_footer(rail, t, window, cx)),
            )
            .children(menu)
    }

    /// Dictate into the composer. `None` where the system can't.
    fn render_mic(&self, rail: Rail, t: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !is_dictation_supported() {
            return None;
        }
        if !rail.live() {
            return Some(
                div()
                    .size(px(26.))
                    .mr(px(4.))
                    .flex_shrink_0()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mic_icon(14., t.text_secondary))
                    .into_any_element(),
            );
        }
        let phase = self.dictation.phase;
        let tip = match phase {
            DictationPhase::Idle => "Dictate with macOS Speech",
            DictationPhase::Starting => "Starting microphone…",
            DictationPhase::Listening => "Stop dictation",
            DictationPhase::Stopping => "Finishing dictation…",
        };
        let mic_spring = SpringConfig::new(420.0, 36.0, 1.0);
        let reduce_motion = cx.reduce_motion();
        let idle_target = match phase {
            DictationPhase::Idle => 1.0,
            DictationPhase::Stopping => 0.72,
            DictationPhase::Starting | DictationPhase::Listening => 0.0,
        };
        let starting_target = if phase == DictationPhase::Starting {
            1.0
        } else {
            0.0
        };
        let listening_target = if phase == DictationPhase::Listening {
            1.0
        } else {
            0.0
        };

        // Soft red circular backdrop that springs in while listening and contracts back out.
        let listening_bg = div().absolute().inset_0().with_spring(
            "mic-listening-bg",
            SpringAnimation::new(mic_spring).to(listening_target),
            move |el, v| {
                let v = v.clamp(0.0, 1.0);
                if v <= 0.02 {
                    el.invisible()
                } else {
                    let inset = (1.0 - v) * 5.0;
                    el.child(
                        div()
                            .absolute()
                            .inset(px(inset))
                            .rounded_full()
                            .bg(t.red_soft)
                            .opacity(v),
                    )
                }
            },
        );

        // Neutral mic glyph for Idle and Stopping crossfade.
        let idle_layer = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .with_spring(
                "mic-idle-layer",
                SpringAnimation::new(mic_spring).to(idle_target),
                move |el, v| {
                    let v = v.clamp(0.0, 1.0);
                    if v <= 0.02 {
                        el.invisible()
                    } else {
                        el.top(px((1.0 - v) * 2.0))
                            .opacity(v)
                            .child(mic_icon(14., t.text_secondary))
                    }
                },
            );

        // Focusing aperture while Swift compiles / mic permission initializes.
        let starting_layer = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .with_spring(
                "mic-starting-layer",
                SpringAnimation::new(mic_spring).to(starting_target),
                move |el, v| {
                    let v = v.clamp(0.0, 1.0);
                    if v <= 0.02 {
                        el.invisible()
                    } else {
                        el.top(px((1.0 - v) * 2.0)).opacity(v).child(thinking_glyph(
                            "mic-starting",
                            14.0,
                            t,
                        ))
                    }
                },
            );

        // Crisp 3-bar audio/listening indicator driven only while visible.
        let listening_layer = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .with_spring(
                "mic-listening-layer",
                SpringAnimation::new(mic_spring).to(listening_target),
                move |el, v| {
                    let v = v.clamp(0.0, 1.0);
                    if v <= 0.02 {
                        el.invisible()
                    } else {
                        el.opacity(v)
                            .child(render_listening_bars(v, reduce_motion, t))
                    }
                },
            );

        Some(
            div()
                .id("dictate")
                .relative()
                .size(px(26.))
                .mr(px(4.))
                .flex_shrink_0()
                .rounded_full()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(tooltip(tip))
                .hover(move |s| {
                    s.bg(if phase == DictationPhase::Listening {
                        t.red_soft
                    } else {
                        t.hover_fill
                    })
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx)))
                .child(listening_bg)
                .child(idle_layer)
                .child(starting_layer)
                .child(listening_layer)
                .into_any_element(),
        )
    }

    fn render_composer_footer(
        &self,
        rail: Rail,
        t: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = div().h(px(24.)).flex().justify_end().items_center();
        let avail_w = (self.tray_w - (PAD - 4.0) * 2.0).max(0.0);
        if let Some(pair) = self.render_composer_pair(rail, avail_w, t, window, cx) {
            return row.child(pair);
        }
        if rail
            .entry
            .is_some_and(|e| self.is_tutorial(&e.paper.project_id))
        {
            return row.child(
                div()
                    .px(px(6.))
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text_secondary)
                    .child("Built-in answers, no AI"),
            );
        }
        row.child(self.render_model_trigger(
            "model-picker",
            rail.live().then_some((
                self.model_menu == Some(MenuHost::Composer),
                set_composer_model_menu as SetModelMenu,
            )),
            t,
            cx,
        ))
    }

    /// The model that will run: provider mark, name and chevron. `menu` is whether the picker is
    /// open and how to change that, or `None` for a picture of the trigger.
    fn render_model_trigger(
        &self,
        id: &'static str,
        menu: Option<(bool, SetModelMenu)>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = primary_target(&self.settings, &self.accounts.models);
        let model = target
            .model
            .as_deref()
            .or((target.kind == ProviderKind::OpenRouter).then_some(DEFAULT_OPENROUTER_MODEL));
        let connected = self.accounts.connected_providers();
        let primary_conn = self.accounts.connection(target.kind);
        let is_api = primary_conn.billing() == ProviderBilling::Api;
        let stops = supported_efforts_for(&self.accounts.models, target.kind, model);
        let effort = stops.get(effective_stop_index(
            &stops,
            self.settings.reasoning_effort.as_deref(),
        ));

        let mut trigger = div()
            .h(px(24.))
            .min_w_0()
            .px(px(6.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(5.))
            .text_size(crate::ui::ui_px(12.))
            .line_height(crate::ui::ui_px(16.));

        let tip_text = if self.accounts.checking && connected.is_empty() {
            trigger = trigger.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text_secondary)
                    .child("Checking accounts…"),
            );
            "Checking connected accounts"
        } else if connected.is_empty() {
            trigger = trigger.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text_secondary)
                    .child("Connect a provider"),
            );
            "Connect a provider"
        } else if !primary_conn.is_connected() {
            if !self.provider_chosen {
                trigger = trigger.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(t.text_secondary)
                        .child("Choose a provider"),
                );
                "Choose a provider"
            } else {
                let (msg, tip) = if target.kind.uses_api_key() {
                    (
                        format!("{} needs an API key", provider_name(target.kind)),
                        "Saved provider needs an API key",
                    )
                } else {
                    (
                        format!("{} is signed out", provider_name(target.kind)),
                        "Saved provider is signed out",
                    )
                };
                trigger = trigger
                    .child(provider_mark(
                        provider_id(target.kind),
                        13.,
                        false,
                        t.text_secondary,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(t.text_secondary)
                            .child(msg),
                    );
                tip
            }
        } else {
            trigger = trigger
                .child(provider_mark(provider_id(target.kind), 13., true, t.text))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(model_label(&self.accounts.models, target.kind, model)),
                )
                .when(is_api, |el| el.child(billing_star_icon(10., t).flex_shrink_0()))
                .when_some(effort, |el, level| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_color(t.text_secondary)
                            .child(effort_display_label(level)),
                    )
                });
            if is_api {
                "Choose model (Pay-as-you-go API)"
            } else {
                "Choose model"
            }
        };
        let trigger = trigger.child(icon(IconName::ChevronDown, 11., t.text_muted));

        let Some((open, set_open)) = menu else {
            return trigger.into_any_element();
        };
        trigger
            .id(id)
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover_fill))
            .when(open, |el| el.bg(t.hover_fill))
            .when(!open, |el| el.tooltip(tooltip(tip_text)))
            // Pressing the trigger also counts as a press outside the menu, which closes it.
            .capture_any_mouse_down(cx.listener(move |this, _, _, _| this.menu_was_open = open))
            .on_click(cx.listener(move |this, _, _, cx| {
                let open = !this.menu_was_open;
                set_open(this, open);
                if open {
                    if this.accounts.claude.is_none() {
                        this.refresh_provider_auth(cx);
                    }
                    if !this.accounts.models_loaded && !this.accounts.models_checking {
                        this.refresh_provider_models(cx);
                    }
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// The composer's model trigger and picker, for use elsewhere. The menu opens below, and the
    /// caller keeps its open state.
    pub(crate) fn render_model_picker(
        &self,
        id: &'static str,
        open: bool,
        set_open: SetModelMenu,
        dual: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .min_w_0()
            .flex()
            .items_center()
            // Menu text must not take on the weight of a heading it sits in.
            .font_weight(FontWeight::NORMAL)
            .child(self.render_model_trigger(id, Some((open, set_open)), t, cx))
            .child(self.render_model_menu(
                id,
                open,
                set_open,
                MenuSide::Below,
                dual,
                ScreenerSlot::Primary,
                t,
                cx,
            ))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_model_menu(
        &self,
        id: &'static str,
        open: bool,
        set_open: SetModelMenu,
        side: MenuSide,
        dual: bool,
        slot: ScreenerSlot,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> ComposerModelMenu {
        let catalog = &self.accounts.models;
        let active_slot = if dual { slot } else { ScreenerSlot::Primary };
        let other_slot = match active_slot {
            ScreenerSlot::Primary => ScreenerSlot::Secondary,
            ScreenerSlot::Secondary => ScreenerSlot::Primary,
        };
        let target = match active_slot {
            ScreenerSlot::Primary => primary_target(&self.settings, catalog),
            ScreenerSlot::Secondary => secondary_target(&self.settings, catalog)
                .unwrap_or_else(|| primary_target(&self.settings, catalog)),
        };
        let other_target = dual.then(|| match other_slot {
            ScreenerSlot::Primary => Some(primary_target(&self.settings, catalog)),
            ScreenerSlot::Secondary => secondary_target(&self.settings, catalog),
        }).flatten();
        let other_eff = other_target
            .as_ref()
            .map(|ot| (ot.kind, effective_model(catalog, ot)));
        let local_builtin = self.settings.local_endpoint == LocalEndpointConfig::BuiltIn;
        let other_is_builtin_local = local_builtin
            && other_target
                .as_ref()
                .is_some_and(|ot| ot.kind == ProviderKind::Local);
        let taken_label: &'static str = match other_slot {
            ScreenerSlot::Primary => "AI 1",
            ScreenerSlot::Secondary => "AI 2",
        };
        let connected = self.accounts.connected_providers();
        let checking = self.accounts.checking && connected.is_empty();
        let saved_signed_out = (self.provider_chosen
            && !checking
            && !connected.is_empty()
            && !self.accounts.is_connected(target.kind))
        .then_some(target.kind);
        let loaded_local_model = if local_builtin {
            match self.builtin.engine.state() {
                EngineState::Ready { model, .. } => Some(model),
                _ => None,
            }
        } else {
            None
        };
        let local_model_loaded = loaded_local_model.is_some();
        let screening_busy = !self.screening.is_idle();
        let connected_labs: Vec<ModelLabTab> = connected
            .iter()
            .copied()
            .filter(|&kind| {
                kind != ProviderKind::Local
                    || matches!(
                        &self.accounts.local,
                        LocalServerState::Ready { models } if !local_builtin || !models.is_empty()
                    )
            })
            .map(ModelLabTab::from_target)
            .collect();
        let active_lab = if connected_labs.contains(&ModelLabTab::from_target(target.kind)) {
            ModelLabTab::from_target(target.kind)
        } else {
            connected_labs
                .first()
                .copied()
                .unwrap_or(ModelLabTab::from_target(target.kind))
        };
        let can_suggest_dual = suggest_secondary(&self.settings, catalog, &connected).is_some();
        let show_dual_switch = dual || (id != "protocol-model-picker" && can_suggest_dual);
        let is_taken = |provider: ProviderKind, model: Option<&str>| -> bool {
            let Some((okind, ref omodel)) = other_eff else {
                return false;
            };
            if provider != okind {
                return false;
            }
            let cand = locus_ai::ProviderTarget {
                kind: provider,
                model: model.map(String::from),
                api_key: None,
                local: (provider == ProviderKind::Local)
                    .then(|| self.settings.local_endpoint.clone()),
            };
            effective_model(catalog, &cand) == *omodel
        };

        // A closed menu shows no rows, so don't copy the catalog for it on every frame.
        let tabs: Vec<ConnectedLabEntry> = connected_labs
            .iter()
            .copied()
            .map(|lab| {
                let provider = lab.provider();
                let current = target.kind == provider;
                let title = if provider == ProviderKind::Local && local_builtin {
                    "On this Mac"
                } else {
                    lab.title()
                };
                let saved = match active_slot {
                    ScreenerSlot::Primary => {
                        if provider == ProviderKind::OpenRouter {
                            self.settings.openrouter_model.as_deref()
                        } else if current {
                            self.settings.primary_model.as_deref()
                        } else {
                            None
                        }
                    }
                    ScreenerSlot::Secondary => {
                        if current {
                            self.settings.secondary_model.as_deref()
                        } else {
                            None
                        }
                    }
                };
                let rows = if open {
                    if provider == ProviderKind::Local
                        && let LocalServerState::Ready { models } = &self.accounts.local
                    {
                        let mut list: Vec<LabModelOption> = models
                            .iter()
                            .map(|m| LabModelOption {
                                provider,
                                selected: current && saved == Some(m.id.as_str()),
                                taken_by: is_taken(provider, Some(&m.id)).then_some(taken_label),
                                model: Some(m.id.clone()),
                                label: m.label.clone(),
                                in_memory: loaded_local_model == Some(m.id.as_str()),
                            })
                            .collect();
                        if list.is_empty() && !local_builtin {
                            list = lab_models(catalog, lab, saved)
                                .into_iter()
                                .map(|(model, label)| LabModelOption {
                                    provider,
                                    selected: current && saved == model.as_deref(),
                                    taken_by: is_taken(provider, model.as_deref())
                                        .then_some(taken_label),
                                    model,
                                    label,
                                    in_memory: false,
                                })
                                .collect();
                        }
                        list
                    } else {
                        lab_models(catalog, lab, saved)
                            .into_iter()
                            .map(|(model, label)| LabModelOption {
                                provider,
                                selected: current && saved == model.as_deref(),
                                taken_by: is_taken(provider, model.as_deref())
                                    .then_some(taken_label),
                                model,
                                label,
                                in_memory: false,
                            })
                            .collect()
                    }
                } else {
                    Vec::new()
                };
                let undiscovered = match provider {
                    ProviderKind::Claude => catalog.claude.is_empty(),
                    ProviderKind::Codex => catalog.codex.is_empty(),
                    ProviderKind::Antigravity => catalog.antigravity.is_empty(),
                    ProviderKind::OpenRouter => catalog.openrouter.is_empty(),
                    ProviderKind::AnthropicApi => catalog.anthropic_api.is_empty(),
                    ProviderKind::OpenAiApi => catalog.openai_api.is_empty(),
                    ProviderKind::GeminiApi => catalog.gemini_api.is_empty(),
                    ProviderKind::Local => !matches!(
                        &self.accounts.local,
                        LocalServerState::Ready { models } if !models.is_empty()
                    ) && catalog.local.is_empty(),
                };
                let note = if undiscovered && self.accounts.models_checking {
                    Some("Loading models\u{2026}")
                } else {
                    rows.is_empty().then_some("No models found")
                };
                let billing = if provider == ProviderKind::Local {
                    ProviderBilling::Local
                } else {
                    self.accounts.billing(provider)
                };
                ConnectedLabEntry {
                    lab,
                    title,
                    billing,
                    rows,
                    note,
                    disabled_tip: (provider == ProviderKind::Local && other_is_builtin_local)
                        .then_some(dual_conflict_message(DualConflict::TwoBuiltIn)),
                }
            })
            .collect();

        ComposerModelMenu {
            id,
            open,
            set_open,
            side,
            dual,
            slot: active_slot,
            show_dual_switch,
            checking,
            saved_signed_out,
            active_lab,
            local_builtin,
            local_model_loaded,
            screening_busy,
            connected_labs: tabs,
            t,
            app: cx.entity().clone(),
        }
    }

    // --- Criteria ---------------------------------------------------------------------------

    fn render_criteria(
        &self,
        rail: Rail,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = rail.entry;
        let shown = rail.shown_criteria();
        if shown.is_empty() {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_no_criteria(rail, t, cx)),
                )
                .children(entry.map(|e| self.note_row(rail, e, t, cx)))
                .into_any_element();
        }
        if let Some(entry) = entry
            && self.ai_hidden_for(&entry.paper.id)
            && Self::has_ai_evidence(entry)
        {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(self.render_blinded_ai(rail, entry.paper.id.clone(), t, cx)),
                )
                .child(self.note_row(rail, entry, t, cx))
                .into_any_element();
        }

        let reveal = self.revealing(rail, cx);
        let age = reveal.map_or(REVEAL, |(_, age)| age);
        let dual_visible = self.lens_row_visible(rail);
        let active_lens = if dual_visible {
            rail.lens
        } else {
            DualViewLens::Primary
        };

        // Queued/running steps (or empty/error when Row 2 is hidden) sit above the pager.
        let state = entry.and_then(|e| self.render_analysis_state(rail, e, t, cx));
        let inset = || div().px(px(PAD)).pt(px(10.));
        let state = div()
            .relative()
            .flex()
            .flex_col()
            .children(state.map(|state| inset().child(rising(state, eased(age, 0, 160)))))
            .children(reveal.and_then(|(reveal, age)| {
                ghost(reveal, age, t).map(|ghost| ghost.px(px(PAD)).pt(px(10.)))
            }))
            .into_any_element();
        let state = match entry.filter(|_| rail.live()) {
            Some(entry) => Reflow {
                key: SharedString::from(format!("criteria-analysis-{}", entry.paper.id)),
                serial: self.analysis.reveal.as_ref().map_or(0, |r| r.serial),
                content: state,
            }
            .into_any_element(),
            None => state,
        };

        let body: AnyElement = if dual_visible {
            let swiping = rail.live() && self.lens_in_motion();
            let offset = if swiping {
                self.lens_swipe.as_ref().map_or(0.0, |s| s.offset_x)
            } else {
                0.0
            };
            let here_page = self.render_criteria_lens_page(
                rail.with_lens(active_lens),
                entry,
                age,
                t,
                window,
                cx,
            );
            let here_page = if rail.live() && !swiping {
                let enter = self.lens_enter;
                enter_from(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(here_page),
                    ("criteria-lens-enter", enter.generation),
                    enter.from,
                    enter.stiffness,
                    enter.fade,
                )
                .into_any_element()
            } else {
                here_page
            };
            let beside = if rail.live() && swiping {
                self.lens_swipe_beside().map(|(neighbor, dir)| {
                    (
                        neighbor.index(),
                        dir,
                        self.render_criteria_lens_page(
                            rail.with_lens(neighbor),
                            entry,
                            age,
                            t,
                            window,
                            cx,
                        ),
                    )
                })
            } else {
                None
            };
            let pager = LensPager {
                key: SharedString::from(format!(
                    "criteria-pager-{}",
                    entry.map_or("", |e| e.paper.id.as_str())
                )),
                offset,
                width: self.tray_w,
                chat_height: false,
                here: (active_lens.index(), here_page),
                beside,
            };
            if rail.live() {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(lens_swipe_capture(cx))
                    .child(pager)
                    .into_any_element()
            } else {
                pager.into_any_element()
            }
        } else {
            self.render_criteria_lens_page(
                rail.with_lens(DualViewLens::Primary),
                entry,
                age,
                t,
                window,
                cx,
            )
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(entry.and_then(|e| self.render_exclusion_reason(rail, e, t, window, cx)))
            .child(state)
            .child(body)
            .children(entry.map(|e| self.note_row(rail, e, t, cx)))
            .into_any_element()
    }

    fn render_criteria_lens_page(
        &self,
        rail: Rail,
        entry: Option<&PaperEntry>,
        age: Duration,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lens = rail.lens;
        let shown = rail.shown_criteria();
        let rows: Vec<AnyElement> = match entry {
            Some(entry) if self.lens_row_visible(rail) => {
                let [first, second] = self.lens_row_identities(entry);
                let running = self.screening.running_slots(&entry.paper.id);
                let p_state =
                    slot_state(entry, ScreenerSlot::Primary, running, &self.failed_screens);
                let s_state =
                    slot_state(entry, ScreenerSlot::Secondary, running, &self.failed_screens);
                match lens {
                    DualViewLens::Both => {
                        let p_reading = match p_state {
                            SlotState::Done(r) => Some(r),
                            SlotState::Running | SlotState::Failed(_) => {
                                saved_reading(entry, ScreenerSlot::Primary)
                            }
                            SlotState::NotRun => None,
                        };
                        let s_reading = match s_state {
                            SlotState::Done(r) => Some(r),
                            SlotState::Running | SlotState::Failed(_) => {
                                saved_reading(entry, ScreenerSlot::Secondary)
                            }
                            SlotState::NotRun => None,
                        };
                        let mut footer = Vec::new();
                        match (p_state, s_state) {
                            (SlotState::Failed(m1), SlotState::Failed(m2)) if m1 == m2 => {
                                footer.push(self.render_slot_failure(
                                    rail,
                                    ScreenerSlot::Primary,
                                    None,
                                    m1,
                                    true,
                                    t,
                                    cx,
                                ));
                            }
                            (p, s) => {
                                if let SlotState::Failed(m) = p {
                                    footer.push(self.render_slot_failure(
                                        rail,
                                        ScreenerSlot::Primary,
                                        Some(&first.name),
                                        m,
                                        false,
                                        t,
                                        cx,
                                    ));
                                }
                                if let SlotState::Failed(m) = s {
                                    footer.push(self.render_slot_failure(
                                        rail,
                                        ScreenerSlot::Secondary,
                                        Some(&second.name),
                                        m,
                                        false,
                                        t,
                                        cx,
                                    ));
                                }
                                if matches!(p, SlotState::NotRun) && p_reading.is_none() {
                                    footer.push(self.render_slot_pending(
                                        rail,
                                        ScreenerSlot::Primary,
                                        &first,
                                        t,
                                        cx,
                                    ));
                                }
                                if matches!(s, SlotState::NotRun) && s_reading.is_none() {
                                    footer.push(self.render_slot_pending(
                                        rail,
                                        ScreenerSlot::Secondary,
                                        &second,
                                        t,
                                        cx,
                                    ));
                                }
                            }
                        }

                        let mut items = Vec::new();
                        if let (Some(primary), Some(secondary)) =
                            (entry.primary_run.as_ref(), entry.secondary_run.as_ref())
                        {
                            items.push(rising(
                                self.render_dual_comparison(
                                    rail, entry, primary, secondary, t, cx,
                                ),
                                eased(age, 35, 150),
                            ));
                        } else if let Some(reading) = p_reading.or(s_reading) {
                            let ident = match reading.slot {
                                ScreenerSlot::Primary => &first,
                                ScreenerSlot::Secondary => &second,
                            };
                            items.push(
                                div()
                                    .px(px(PAD))
                                    .pt(px(10.))
                                    .pb(px(2.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(crate::ui::ui_px(11.5))
                                    .when_some(ident.mark, |el, lab| {
                                        el.child(provider_mark(lab, 12., true, t.text))
                                    })
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.text)
                                            .child(ident.name.clone()),
                                    )
                                    .into_any_element(),
                            );
                            for (i, c) in shown.into_iter().enumerate() {
                                let assessment = reading
                                    .assessments
                                    .iter()
                                    .find(|a| a.criterion_id == c.id);
                                let revised = self.criterion_revised_in_chat(
                                    entry,
                                    reading.slot,
                                    &c.id,
                                    assessment,
                                );
                                items.push(rising(
                                    self.render_criterion_for(
                                        rail,
                                        i,
                                        c,
                                        Some(entry),
                                        assessment,
                                        revised,
                                        reading.slot,
                                        t,
                                        cx,
                                    ),
                                    eased(age, 35, 150),
                                ));
                            }
                        } else if matches!(p_state, SlotState::Running)
                            || matches!(s_state, SlotState::Running)
                        {
                            for (i, c) in shown.into_iter().enumerate() {
                                items.push(rising(
                                    self.render_criterion_for(
                                        rail,
                                        i,
                                        c,
                                        Some(entry),
                                        None,
                                        false,
                                        ScreenerSlot::Primary,
                                        t,
                                        cx,
                                    ),
                                    eased(age, 35, 150),
                                ));
                            }
                        }
                        if !footer.is_empty() {
                            items.push(
                                div()
                                    .px(px(PAD))
                                    .py(px(12.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(12.))
                                    .children(footer)
                                    .into_any_element(),
                            );
                        }
                        items
                    }
                    DualViewLens::Primary | DualViewLens::Secondary => {
                        let slot = lens.slot().unwrap_or(ScreenerSlot::Primary);
                        let (state, ident) = match slot {
                            ScreenerSlot::Primary => (p_state, &first),
                            ScreenerSlot::Secondary => (s_state, &second),
                        };
                        let reading = match state {
                            SlotState::Done(r) => Some(r),
                            SlotState::Running | SlotState::Failed(_) => saved_reading(entry, slot),
                            SlotState::NotRun => None,
                        };
                        let mut items = Vec::new();
                        if let SlotState::Failed(msg) = state {
                            items.push(
                                div()
                                    .px(px(PAD))
                                    .py(px(12.))
                                    .child(self.render_slot_failure(
                                        rail, slot, None, msg, false, t, cx,
                                    ))
                                    .into_any_element(),
                            );
                        }
                        if let Some(r) = reading {
                            items.extend(shown.into_iter().enumerate().map(|(i, c)| {
                                let assessment =
                                    r.assessments.iter().find(|a| a.criterion_id == c.id);
                                let revised = self.criterion_revised_in_chat(
                                    entry, slot, &c.id, assessment,
                                );
                                rising(
                                    self.render_criterion_for(
                                        rail,
                                        i,
                                        c,
                                        Some(entry),
                                        assessment,
                                        revised,
                                        slot,
                                        t,
                                        cx,
                                    ),
                                    eased(age, 35, 150),
                                )
                            }));
                        } else if matches!(state, SlotState::Running) {
                            items.extend(shown.into_iter().enumerate().map(|(i, c)| {
                                rising(
                                    self.render_criterion_for(
                                        rail,
                                        i,
                                        c,
                                        Some(entry),
                                        None,
                                        false,
                                        slot,
                                        t,
                                        cx,
                                    ),
                                    eased(age, 35, 150),
                                )
                            }));
                        } else if matches!(state, SlotState::NotRun) {
                            items.push(
                                div()
                                    .px(px(PAD))
                                    .py(px(12.))
                                    .child(self.render_slot_pending(rail, slot, ident, t, cx))
                                    .into_any_element(),
                            );
                        }
                        items
                    }
                }
            }
            _ => shown
                .into_iter()
                .enumerate()
                .map(|(i, c)| {
                    let row = self.render_criterion(rail, i, c, entry, t, cx);
                    rising(row, eased(age, 35, 150))
                })
                .collect(),
        };

        match rail.still {
            None => {
                let handle = &self.criteria_scrolls[lens.index()];
                let inner = div()
                    .id(("criteria-scroll", lens.index()))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(handle)
                    .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                    .child(
                        div()
                            .pb(px(24.))
                            .flex()
                            .flex_col()
                            .children(rows),
                    );
                tray_scroll_fades(inner, handle, t, window)
                    .mb(px(8.))
                    .into_any_element()
            }
            Some(copy) => div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_shrink_0()
                        .relative()
                        .top(copy.criteria_scroll)
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                .into_any_element(),
        }
    }

    fn criterion_revised_in_chat(
        &self,
        entry: &PaperEntry,
        slot: ScreenerSlot,
        criterion_id: &str,
        saved_run: Option<&CriterionAssessment>,
    ) -> bool {
        if self
            .screening
            .is_revised_in_chat(&entry.paper.id, slot, criterion_id)
        {
            return true;
        }
        if slot != ScreenerSlot::Primary {
            return false;
        }
        let current = entry
            .assessments
            .iter()
            .find(|a| a.criterion_id == criterion_id);
        match (current, saved_run) {
            (Some(cur), Some(saved)) => {
                cur.verdict != saved.verdict
                    || cur.note != saved.note
                    || cur.matched_option != saved.matched_option
            }
            _ => false,
        }
    }

    fn toggle_dual_row(&mut self, toggle_key: &str, cx: &mut Context<Self>) {
        if !self.expanded_criteria.remove(toggle_key) {
            self.expanded_criteria.insert(toggle_key.to_string());
        }
        cx.notify();
    }

    fn render_dual_comparison(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        primary: &ScreeningRun,
        secondary: &ScreeningRun,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let expanded = rail.still.map_or(&self.expanded_criteria, |c| &c.expanded);
        let [first, second] = pair_identities(
            saved_identity(&self.accounts.models, &primary.provider, Some(&primary.model)),
            saved_identity(
                &self.accounts.models,
                &secondary.provider,
                Some(&secondary.model),
            ),
        );
        let p_label = first.name.to_string();
        let s_label = second.name.to_string();
        let col_w = if self.tray_w < 340.0 { 70.0 } else { 78.0 };

        let col_ident = |id: &'static str, ident: &ScreenerIdentity| {
            div()
                .id(id)
                .w(px(col_w))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(4.))
                .when(rail.live(), |el| el.tooltip(tooltip(ident.full.clone())))
                .when_some(ident.mark, |el, lab| {
                    el.child(div().flex_shrink_0().child(provider_mark(
                        lab,
                        11.,
                        true,
                        t.text_muted,
                    )))
                })
                .child(div().min_w_0().truncate().child(ident.name.clone()))
        };

        let col_header = div()
            .px(px(PAD))
            .pt(px(8.))
            .pb(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(crate::ui::ui_px(11.))
            .text_color(t.text_muted)
            .child(div().flex_1().min_w_0().child("Criterion"))
            .child(col_ident("dual-col-p", &first))
            .child(col_ident("dual-col-s", &second));

        // Decision is always the very first row.
        let decision_differs = primary.suggested_decision != secondary.suggested_decision;
        let decision_key = "dual:__decision__";
        let decision_open = decision_differs ^ expanded.contains(decision_key);
        let decision_row = {
            let toggle = decision_key.to_string();
            let header = div()
                .id("dual-row-decision")
                .px(px(PAD))
                .py(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .when(decision_differs, |el| el.bg(t.amber_soft))
                .hover(move |s| {
                    s.bg(if decision_differs {
                        t.amber_soft
                    } else {
                        t.hover_fill
                    })
                })
                .when(rail.live(), |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_dual_row(&toggle, cx);
                    }))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(icon(
                            if decision_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            11.,
                            t.text_muted,
                        ))
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text)
                                .child("Decision"),
                        ),
                )
                .child(
                    div()
                        .w(px(col_w))
                        .flex_shrink_0()
                        .truncate()
                        .flex()
                        .justify_end()
                        .text_size(crate::ui::ui_px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(decision_color(primary.suggested_decision, t))
                        .child(primary.suggested_decision.label()),
                )
                .child(
                    div()
                        .w(px(col_w))
                        .flex_shrink_0()
                        .truncate()
                        .flex()
                        .justify_end()
                        .text_size(crate::ui::ui_px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(decision_color(secondary.suggested_decision, t))
                        .child(secondary.suggested_decision.label()),
                );
            let body = decision_open.then(|| {
                div()
                    .px(px(PAD))
                    .pb(px(10.))
                    .pt(px(2.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children([
                        ("p", p_label.clone(), primary),
                        ("s", s_label.clone(), secondary),
                    ]
                    .into_iter()
                    .map(|(tag, name, run)| {
                        let rests_on = deciding(
                            &run.assessments,
                            run.suggested_decision,
                            run.primary_criterion_id.as_deref(),
                        );
                        let links = one_per_page(&rests_on);
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text)
                                    .child(name),
                            )
                            .when(!run.reason.is_empty(), |el| {
                                el.child(self.render_prose(
                                    rail,
                                    &format!("dual-decision-{tag}"),
                                    &run.reason,
                                    &links,
                                    t,
                                    cx,
                                ))
                            })
                    }))
            });
            div()
                .flex()
                .flex_col()
                .child(header)
                .children(body)
        };

        let criterion_rows: Vec<AnyElement> =
            compare_screening_runs(rail.criteria, primary, secondary)
                .into_iter()
                .filter(|row| {
                    row.criterion.approved || row.primary.is_some() || row.secondary.is_some()
                })
                .map(|row| {
                    self.render_dual_criterion_row(
                        rail, entry, &row, &p_label, &s_label, expanded, t, cx,
                    )
                })
                .collect();

        div()
            .flex()
            .flex_col()
            .child(col_header)
            .child(hairline(t))
            .child(decision_row)
            .children(criterion_rows)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dual_criterion_row(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        row: &DualComparisonRow,
        p_label: &str,
        s_label: &str,
        expanded: &HashSet<String>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let toggle_key = format!("dual:{}", row.criterion_id);
        let open = row.differs ^ expanded.contains(&toggle_key);
        let revised = self.criterion_revised_in_chat(
            entry,
            ScreenerSlot::Primary,
            &row.criterion_id,
            row.primary.as_ref(),
        ) || self.criterion_revised_in_chat(
            entry,
            ScreenerSlot::Secondary,
            &row.criterion_id,
            row.secondary.as_ref(),
        );
        let (p_text, p_is_opt) = assessment_verdict_text(&row.criterion, row.primary.as_ref());
        let (s_text, s_is_opt) = assessment_verdict_text(&row.criterion, row.secondary.as_ref());
        let col_w = if self.tray_w < 340.0 { 70.0 } else { 78.0 };
        let verdict_cell = |id: String,
                            text: SharedString,
                            is_opt: bool,
                            verdict: Option<CriterionVerdict>| {
            let tip = (rail.live() && is_opt).then(|| text.clone());
            div()
                .id(SharedString::from(id))
                .w(px(col_w))
                .flex_shrink_0()
                .truncate()
                .flex()
                .justify_end()
                .text_size(crate::ui::ui_px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(verdict_color(verdict, t))
                .when_some(tip, |el, full| el.tooltip(tooltip(full)))
                .child(text)
        };
        let header = div()
            .id(SharedString::from(format!(
                "dual-row-{}",
                row.criterion_id
            )))
            .px(px(PAD))
            .py(px(9.))
            .flex()
            .items_start()
            .gap(px(6.))
            .cursor_pointer()
            .when(row.differs, |el| el.bg(t.amber_soft))
            .when(rail.live(), |el| {
                let toggle = toggle_key.clone();
                el.on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_dual_row(&toggle, cx);
                }))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_start()
                    .gap(px(5.))
                    .child(
                        div().h(px(17.)).flex().items_center().child(icon(
                            if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            },
                            11.,
                            t.text_muted,
                        )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(crate::ui::ui_px(12.5))
                                    .line_height(crate::ui::ui_px(17.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text)
                                    .child(row.criterion_title.clone()),
                            )
                            .when(revised, |el| {
                                el.child(
                                    div()
                                        .text_size(crate::ui::ui_px(11.))
                                        .text_color(t.text_muted)
                                        .child("Revised in chat"),
                                )
                            }),
                    ),
            )
            .child(verdict_cell(
                format!("dual-p-{}", row.criterion_id),
                p_text.clone(),
                p_is_opt,
                row.primary.as_ref().map(|a| a.verdict),
            ))
            .child(verdict_cell(
                format!("dual-s-{}", row.criterion_id),
                s_text.clone(),
                s_is_opt,
                row.secondary.as_ref().map(|a| a.verdict),
            ));

        // Expanded body stacks BOTH screeners' notes and clickable citations at full width.
        let body = open.then(|| {
            div()
                .px(px(PAD))
                .pb(px(11.))
                .pt(px(2.))
                .child(self.render_dual_criterion_body(
                    rail,
                    entry,
                    &format!("dual-{}", row.criterion_id),
                    row,
                    p_label,
                    s_label,
                    p_text,
                    s_text,
                    p_is_opt,
                    s_is_opt,
                    false,
                    t,
                    cx,
                ))
        });

        div()
            .flex()
            .flex_col()
            .child(hairline(t))
            .child(header)
            .children(body)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_dual_criterion_body(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        scope_prefix: &str,
        row: &DualComparisonRow,
        p_label: &str,
        s_label: &str,
        p_text: SharedString,
        s_text: SharedString,
        p_is_opt: bool,
        s_is_opt: bool,
        show_verdict: bool,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut block = |scope: &str,
                         slot: ScreenerSlot,
                         screener_name: &str,
                         assessment: Option<&CriterionAssessment>,
                         full_text: SharedString,
                         is_opt: bool| {
            let verdict = assessment.map(|a| a.verdict);
            let full_scope = format!("{scope_prefix}-{scope}");
            let show_text = show_verdict || is_opt;
            let indent = if show_verdict { px(12.) } else { px(0.) };
            let caveats =
                self.render_caveats(rail, &row.criterion, assessment, slot, entry, &full_scope, t);
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .text_size(crate::ui::ui_px(11.5))
                        .when(show_verdict, |el| {
                            el.child(
                                div()
                                    .h(px(16.))
                                    .flex()
                                    .items_center()
                                    .child(dot(6., verdict_color(verdict, t))),
                            )
                        })
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text)
                                .flex_shrink_0()
                                .child(screener_name.to_string()),
                        )
                        .when(show_text, |el| {
                            el.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(verdict_color(verdict, t))
                                    .child(full_text),
                            )
                        }),
                )
                .when_some(assessment, |el, a| {
                    el.child(
                        div()
                            .pl(indent)
                            .child(self.render_evidence(rail, &full_scope, a, t, cx)),
                    )
                })
                .when_some(caveats, |el, c| {
                    el.child(div().pl(indent).child(c))
                })
        };
        div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(block(
                "p",
                ScreenerSlot::Primary,
                p_label,
                row.primary.as_ref(),
                p_text,
                p_is_opt,
            ))
            .child(block(
                "s",
                ScreenerSlot::Secondary,
                s_label,
                row.secondary.as_ref(),
                s_text,
                s_is_opt,
            ))
    }

    /// The reviewer's note, as a picture of it beside a neighbor.
    fn note_row(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if rail.live() {
            return self.render_note(entry, t, cx);
        }
        let row = div().flex_shrink_0().px(px(6.)).pt(px(4.)).pb(px(4.));
        match &entry.paper.user_note {
            None => row
                .flex()
                .child(add_button("add-note", "Add note", t))
                .into_any_element(),
            Some(note) => row
                .child(
                    div().px(px(8.)).py(px(6.)).child(
                        div()
                            .text_size(crate::ui::ui_px(12.5))
                            .line_height(crate::ui::ui_px(18.))
                            .text_color(t.text_secondary)
                            .line_clamp(4)
                            .child(note.clone()),
                    ),
                )
                .into_any_element(),
        }
    }

    /// The criterion and what the paper says about it (with its protocol rule in the title
    /// tooltip once assessed, or inline before screening).
    fn render_criterion(
        &self,
        rail: Rail,
        position: usize,
        c: &Criterion,
        entry: Option<&PaperEntry>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let assessment = entry.and_then(|e| e.assessments.iter().find(|a| a.criterion_id == c.id));
        self.render_criterion_for(
            rail,
            position,
            c,
            entry,
            assessment,
            false,
            ScreenerSlot::Primary,
            t,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_criterion_for(
        &self,
        rail: Rail,
        position: usize,
        c: &Criterion,
        entry: Option<&PaperEntry>,
        assessment: Option<&CriterionAssessment>,
        revised_in_chat: bool,
        slot: ScreenerSlot,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let verdict = assessment.map(|a| a.verdict);
        let group = SharedString::from(format!("criterion-{}", c.id));
        let title_id = SharedString::from(if rail.live() {
            format!("criterion-title-{}", c.id)
        } else {
            format!("peek-criterion-title-{}", c.id)
        });
        let rule_tip = (rail.live() && assessment.is_some())
            .then(|| criterion_rule_tooltip(c))
            .flatten();
        let (verdict_text, is_option_verdict) = assessment_verdict_text(c, assessment);
        let verdict_id = SharedString::from(if rail.live() {
            format!("criterion-verdict-{}", c.id)
        } else {
            format!("peek-criterion-verdict-{}", c.id)
        });
        let verdict_tip = (rail.live() && is_option_verdict && verdict_text.chars().count() > 16)
            .then(|| verdict_text.clone());
        let header = div()
            .flex()
            .items_start()
            .gap(px(9.))
            .child(
                div()
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .child(dot(7., verdict_color(verdict, t))),
            )
            .child(
                div()
                    .id(title_id)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .when_some(rule_tip, |el, tip| el.tooltip(tooltip(tip)))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(13.))
                            .line_height(crate::ui::ui_px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(c.title.clone()),
                    )
                    .when(revised_in_chat, |el| {
                        el.child(
                            div()
                                .text_size(crate::ui::ui_px(11.))
                                .text_color(t.text_muted)
                                .child("Revised in chat"),
                        )
                    }),
            )
            .child(if rail.live() {
                self.render_ask(group.clone(), c, t, cx).into_any_element()
            } else {
                div().size(px(18.)).flex_shrink_0().into_any_element()
            })
            .child(
                div()
                    .id(verdict_id)
                    .flex_shrink_0()
                    .max_w(px(140.))
                    .truncate()
                    .text_size(crate::ui::ui_px(12.))
                    .line_height(crate::ui::ui_px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(verdict_color(verdict, t))
                    .when_some(verdict_tip, |el, tip| el.tooltip(tooltip(tip)))
                    .child(verdict_text),
            );

        let mut body_items: Vec<AnyElement> = Vec::new();
        if let Some(a) = assessment {
            if !a.note.is_empty() || !a.citations.is_empty() {
                body_items.push(
                    self.render_evidence(rail, &format!("criterion-{}", c.id), a, t, cx)
                        .into_any_element(),
                );
            }
        } else {
            if !c.description.is_empty() {
                body_items.push(
                    div()
                        .text_size(crate::ui::ui_px(12.))
                        .line_height(crate::ui::ui_px(17.))
                        .text_color(t.text_secondary)
                        .child(c.description.clone())
                        .into_any_element(),
                );
            }
            if c.kind == CriterionKind::OneOf && !c.options.is_empty() {
                body_items.push(render_option_chips(&c.options, t));
            }
        }
        if let Some(caveats) = entry.and_then(|e| {
            self.render_caveats(
                rail,
                c,
                assessment,
                slot,
                e,
                &format!("crit-{}", slot.as_str()),
                t,
            )
        }) {
            body_items.push(caveats.into_any_element());
        }

        div()
            .id(group.clone())
            .group(group)
            .flex_shrink_0()
            .px(px(PAD))
            .flex()
            .flex_col()
            .when(position > 0, |el| el.child(hairline(t)))
            .child(
                div()
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(header)
                    .when(!body_items.is_empty(), |el| {
                        el.child(
                            div()
                                .pl(px(16.))
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .children(body_items),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Why the reviewer excluded the paper, with a menu of the criteria to choose from.
    fn render_exclusion_reason(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = rail
            .live()
            .then(|| {
                presence(
                    "reason-menu",
                    (entry.paper.user_decision == Some(Decision::Exclude)
                        && self.reason_menu_open)
                        .then_some(()),
                    window,
                    cx,
                )
            })
            .flatten();
        if entry.paper.user_decision != Some(Decision::Exclude) {
            return None;
        }
        let reason = entry.exclusion_reason(rail.criteria);
        let menu_open = rail.live() && self.reason_menu_open;
        let row = div()
            .id("exclusion-reason")
            .h(px(REASON_ROW_H))
            .px(px(10.))
            .rounded(px(9.))
            .bg(t.hover_fill)
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(crate::ui::ui_px(12.5))
            .cursor_pointer()
            .hover(move |s| s.bg(t.selected_fill))
            .when(rail.live(), |el| {
                el.when(!menu_open, |el| {
                    el.tooltip(tooltip("Change exclusion reason"))
                })
                // Pressing it while the menu is open would otherwise close and reopen it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reason_menu_open = !this.reason_menu_open;
                    cx.notify();
                }))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(11.))
                            .line_height(crate::ui::ui_px(14.))
                            .text_color(t.text_secondary)
                            .child("Exclusion reason"),
                    )
                    .child(
                        div()
                            .truncate()
                            .line_height(crate::ui::ui_px(17.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                reason
                                    .map_or("No specific criterion", |c| brief_title(&c.title))
                                    .to_string(),
                            ),
                    ),
            )
            .child(icon(IconName::ChevronDown, 13., t.text_secondary));
        let ai_suggestion_row = (reason.is_none() && !self.ai_hidden_for(&entry.paper.id))
            .then(|| {
                locus_core::ai_exclusion_criterion(
                    rail.criteria,
                    &entry.assessments,
                    &entry.paper,
                )
            })
            .flatten()
            .map(|c| {
                let ai_id = c.id.clone();
                let label = format!("Use AI reason: {}", brief_title(&c.title));
                button(
                    "use-ai-exclusion-reason",
                    label,
                    ButtonKind::Quiet,
                    t,
                )
                .when(rail.live(), |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.set_exclusion_reason(Some(ai_id.clone()), cx);
                    }))
                })
            });
        Some(
            div()
                .relative()
                .mx(px(PAD - 4.))
                .mt(px(10.))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(row)
                .children(ai_suggestion_row)
                .children(menu.map(|p| {
                    let chosen = reason.map(|c| c.id.as_str());
                    deferred(p.apply(self.render_reason_menu(chosen, t, cx))).with_priority(1)
                }))
                .into_any_element(),
        )
    }

    fn render_reason_menu(
        &self,
        chosen: Option<&str>,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let criteria = self
            .criteria()
            .iter()
            .filter(|c| c.approved || chosen == Some(c.id.as_str()))
            .map(|c| (Some(c.id.clone()), c.title.clone()));
        let choices = criteria.chain([(None, "No specific criterion".to_string())]);
        popover(t)
            .id("reason-menu")
            .absolute()
            .top(px(REASON_ROW_H + 4.))
            .left_0()
            .right_0()
            .max_h(px(320.))
            .overflow_y_scroll()
            .p(px(4.))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.reason_menu_open = false;
                cx.notify();
            }))
            .children(choices.enumerate().map(|(i, (id, title))| {
                let selected = chosen == id.as_deref();
                div()
                    .id(("reason", i))
                    .min_h(px(30.))
                    .flex_shrink_0()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(crate::ui::ui_px(12.5))
                    .line_height(crate::ui::ui_px(17.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_exclusion_reason(id.clone(), cx);
                    }))
                    .child(div().flex_1().min_w_0().child(title))
                    .when(selected, |el| el.child(icon(IconName::Check, 14., t.text)))
            }))
    }

    /// The step the paper is at: ready to analyze, being analyzed, or failed.
    fn render_analysis_state(
        &self,
        rail: Rail,
        entry: &PaperEntry,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let analyze = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            button(id, label, ButtonKind::Primary, t).when(rail.live(), |el| {
                el.on_click(cx.listener(|this, _, _, cx| this.analyze_current_paper(cx)))
            })
        };
        if let Some(job) = &entry.job {
            let stop_btn = button("stop-analysis", "Stop", ButtonKind::Secondary, t)
                .when(rail.live(), |el| {
                    el.on_click(cx.listener(|this, _, _, cx| this.cancel_current_paper(cx)))
                })
                .into_any_element();
            return Some(match job {
                PaperJob::Queued => div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(thinking_glyph("queued-think", 14.0, t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::ui::ui_px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text_secondary)
                            .child("Waiting to be analyzed"),
                    )
                    .child(stop_btn)
                    .into_any_element(),
                PaperJob::Analyzing { steps } => render_thinking_stream(
                    SharedString::from("analysis-think"),
                    "Analyzing",
                    steps,
                    Some(stop_btn),
                    if rail.live() {
                        self.analysis.seen_steps
                    } else {
                        usize::MAX
                    },
                    t,
                ),
            });
        }
        let dual_visible = self.lens_row_visible(rail);
        if entry.paper.status == PaperStatus::Error {
            if dual_visible {
                return None;
            }
            let problem = entry
                .paper
                .error_message
                .clone()
                .unwrap_or_else(|| "This paper couldn't be analyzed.".into());
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.5))
                            .line_height(crate::ui::ui_px(18.))
                            .text_color(t.red)
                            .child(problem),
                    )
                    .child(analyze("analyze-retry", "Try again", cx))
                    .into_any_element(),
            );
        }
        // With a conflict-free second screener set up, one analysis runs both, and the button
        // says so. On a conflict only Screener 1 runs, so stay honest and show an amber chip.
        let (label, primary_display, secondary_chip, conflict) = self.unscreened_summary();
        let unscreened = entry.assessments.is_empty() && entry.paper.ai_suggestion.is_none();
        unscreened.then(|| {
            let target = primary_target(&self.settings, &self.accounts.models);
            let lab = provider_id(target.kind);
            let has_dual_chip = secondary_chip.is_some();
            let menu_open = self.model_menu == Some(MenuHost::Unscreened);
            let chip_button = |id: &'static str,
                               slot: ScreenerSlot,
                               mark: Option<&'static str>,
                               text: SharedString,
                               is_conflict: bool,
                               tip: String,
                               cx: &mut Context<Self>| {
                let text_color = if is_conflict { t.amber } else { t.text };
                let icon_color = if is_conflict {
                    t.amber
                } else {
                    t.text_secondary
                };
                let open_here = menu_open && self.menu_slot == slot;
                let pill = div()
                    .id(id)
                    .h(px(28.))
                    .max_w_full()
                    .px(px(9.))
                    .rounded(px(8.))
                    .when(open_here, |el| el.bg(t.hover_fill))
                    .hover(move |s| s.bg(t.hover_fill))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(crate::ui::ui_px(12.))
                    .when(!open_here, |el| el.tooltip(tooltip(tip)))
                    .when(rail.live(), |el| {
                        el.capture_any_mouse_down(cx.listener(move |this, _, _, _| {
                            this.menu_was_open = this.model_menu == Some(MenuHost::Unscreened)
                                && this.menu_slot == slot;
                        }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_model_menu(MenuHost::Unscreened, slot, cx);
                        }))
                    })
                    .when_some(mark, |el, sec_lab| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .child(provider_mark(sec_lab, 13., !is_conflict, icon_color)),
                        )
                    })
                    .child(div().min_w_0().truncate().text_color(text_color).child(text))
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(icon(IconName::ChevronDown, 12., t.text_muted)),
                    );
                div().max_w_full().child(pill)
            };

            let primary_tip = if has_dual_chip {
                "Change AI 1".to_string()
            } else {
                "Choose model".to_string()
            };
            let chips = div()
                .relative()
                .max_w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(chip_button(
                    "unscreened-provider",
                    ScreenerSlot::Primary,
                    Some(lab),
                    primary_display,
                    false,
                    primary_tip,
                    cx,
                ))
                .when_some(secondary_chip, |el, (sec_mark, sec_text, is_conflict)| {
                    let tip = conflict.map_or_else(
                        || "Change AI 2".to_string(),
                        |c| dual_conflict_message(c).to_string(),
                    );
                    el.child(chip_button(
                        "unscreened-provider-2",
                        ScreenerSlot::Secondary,
                        sec_mark,
                        sec_text,
                        is_conflict,
                        tip,
                        cx,
                    ))
                })
                .when(rail.live(), |el| {
                    el.child(self.render_model_menu(
                        "unscreened-model-picker",
                        menu_open,
                        set_unscreened_model_menu,
                        MenuSide::Below,
                        has_dual_chip,
                        self.menu_slot,
                        t,
                        cx,
                    ))
                });

            let connected = self.accounts.connected_providers();
            let dual_toggle_label = if has_dual_chip {
                Some("Use one AI model")
            } else if suggest_secondary(&self.settings, &self.accounts.models, &connected).is_some()
            {
                Some("Use two AI models")
            } else {
                None
            };

            div()
                .py(px(36.))
                .px(px(PAD))
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(crate::ui::ui_px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child("Not screened yet"),
                )
                .child(
                    analyze("analyze-paper", label, cx)
                        .tooltip(command_tooltip(Command::AnalyzePaper, t)),
                )
                .child(chips)
                .when_some(dual_toggle_label, |el, toggle_label| {
                    el.child(
                        div()
                            .id("unscreened-dual-toggle")
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(t.text_secondary).bg(t.hover_fill))
                            .when(rail.live(), |el| {
                                el.on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_dual_screening(false, cx);
                                }))
                            })
                            .child(toggle_label),
                    )
                })
                .into_any_element()
        })
    }

    pub(crate) fn toggle_dual_screening(&mut self, keep_menu_open: bool, cx: &mut Context<Self>) {
        if self.settings.secondary_provider.is_some() {
            if let Some(sec) = secondary_target(&self.settings, &self.accounts.models) {
                self.last_secondary = Some((sec.kind, self.settings.secondary_model.clone()));
            }
            self.menu_slot = ScreenerSlot::Primary;
            self.chat_slot = ScreenerSlot::Primary;
            if !keep_menu_open {
                self.model_menu = None;
            }
            self.update_settings(
                |s| {
                    s.secondary_provider = None;
                    s.secondary_model = None;
                },
                cx,
            );
        } else {
            let connected = self.accounts.connected_providers();
            let restored = self.last_secondary.clone().filter(|(kind, model)| {
                if !connected.contains(kind) {
                    return false;
                }
                let mut trial = self.settings.clone();
                use_model(&mut trial, ScreenerSlot::Secondary, *kind, model.as_deref());
                dual_conflict(&trial, &self.accounts.models).is_none()
            });
            let choice = restored.or_else(|| {
                suggest_secondary(&self.settings, &self.accounts.models, &connected)
            });
            if let Some((kind, model)) = choice {
                self.menu_slot = ScreenerSlot::Secondary;
                if !keep_menu_open {
                    self.model_menu = None;
                }
                self.update_settings(
                    |s| {
                        use_model(s, ScreenerSlot::Secondary, kind, model.as_deref());
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Honest button and screener chip labels for the unscreened empty state.
    #[allow(clippy::type_complexity)]
    pub(crate) fn unscreened_summary(
        &self,
    ) -> (
        &'static str,
        SharedString,
        Option<(Option<&'static str>, SharedString, bool)>,
        Option<crate::ai_bridge::DualConflict>,
    ) {
        let conflict = dual_conflict(&self.settings, &self.accounts.models);
        let ready_dual = dual_ready(&self.settings, &self.accounts.models);
        let label = if ready_dual {
            "Run both AI models"
        } else {
            "Analyze paper"
        };
        let target = primary_target(&self.settings, &self.accounts.models);
        let primary_display =
            slot_identity(&self.settings, &self.accounts.models, ScreenerSlot::Primary)
                .map_or_else(|| provider_name(target.kind).into(), |i| i.name);
        let secondary_chip = slot_identity(
            &self.settings,
            &self.accounts.models,
            ScreenerSlot::Secondary,
        )
        .map(|sec| {
            if conflict.is_some() {
                (sec.mark, SharedString::from("Choose AI 2"), true)
            } else {
                (sec.mark, sec.name, false)
            }
        });
        (label, primary_display, secondary_chip, conflict)
    }

    // --- Flags ------------------------------------------------------------------------------

    fn render_flags_tab(
        &self,
        rail: Rail,
        t: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let flags = rail.flags;
        // Before the text is read, nothing is known to be matched or unmatched.
        let read = rail.entry.filter(|e| {
            rail.still
                .map_or_else(|| e.pdf.text().is_some(), |copy| copy.text_read)
        });
        let (matched, unmatched): (Vec<_>, Vec<_>) = read
            .into_iter()
            .flat_map(|e| {
                flags.iter().filter(|f| f.enabled).map(|flag| {
                    let hits = e.flag_hits.iter().filter(|h| h.flag_id == flag.id).count();
                    (flag, hits)
                })
            })
            .partition(|&(_, hits)| hits > 0);

        let utility = div()
            .h(px(36.))
            .flex_shrink_0()
            .pl(px(PAD))
            .pr(px(PAD - 6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .when(rail.entry.is_some(), |el| {
                el.child(
                    div()
                        .text_size(crate::ui::ui_px(12.5))
                        .text_color(t.text_secondary)
                        .child("Highlights on PDF"),
                )
                .child(
                    switch("flags-visible", self.flags_visible, t).when(rail.live(), |el| {
                        el.tooltip(command_tooltip(Command::ToggleFlags, t))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.flags_visible = !this.flags_visible;
                                cx.notify();
                            }))
                    }),
                )
            })
            .child(div().flex_1())
            .child(
                button("manage-flags", "Manage", ButtonKind::Quiet, t)
                    .h(px(24.))
                    .px(px(7.))
                    .text_size(crate::ui::ui_px(12.))
                    .when(rail.live(), |el| {
                        el.tooltip(tooltip("Add or edit keyword flags"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(ModalKind::Flags, window, cx);
                            }))
                    }),
            );

        let chips = |found: &[(&Flag, usize)], cx: &mut Context<Self>| {
            let items: Vec<AnyElement> = found
                .iter()
                .map(|&(flag, hits)| self.render_flag(rail, flag, hits, t, cx))
                .collect();
            div().flex().flex_wrap().gap(px(6.)).children(items)
        };

        let body: AnyElement = if flags.is_empty() {
            div()
                .py(px(32.))
                .px(px(PAD))
                .flex()
                .justify_center()
                .child(empty_state(
                    "No keyword flags yet",
                    None,
                    [
                        button("empty-add-flags", "Add flags", ButtonKind::Secondary, t)
                            .when(rail.live(), |el| {
                                el.on_click(cx.listener(|this, _, window, cx| {
                                    this.open_modal(ModalKind::Flags, window, cx);
                                }))
                            })
                            .into_any_element(),
                    ],
                    t,
                ))
                .into_any_element()
        } else if rail.entry.is_none() {
            div().into_any_element()
        } else if read.is_none() {
            div()
                .px(px(PAD))
                .py(px(24.))
                .text_size(crate::ui::ui_px(12.5))
                .text_color(t.text_secondary)
                .child("Reading paper text")
                .into_any_element()
        } else {
            let mut sections: Vec<AnyElement> = Vec::new();
            for polarity in FLAG_SECTIONS {
                let in_section: Vec<(&Flag, usize)> = matched
                    .iter()
                    .copied()
                    .filter(|&(flag, _)| flag.polarity == polarity)
                    .collect();
                if in_section.is_empty() {
                    continue;
                }
                if !sections.is_empty() {
                    sections.push(hairline(t).into_any_element());
                }
                sections.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .text_size(crate::ui::ui_px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.text)
                                .child(dot(7., flag_color(polarity, t)))
                                .child(flag_section_label(polarity)),
                        )
                        .child(chips(&in_section, cx))
                        .into_any_element(),
                );
            }
            if sections.is_empty() {
                sections.push(
                    div()
                        .py(px(24.))
                        .flex()
                        .justify_center()
                        .child(empty_state(
                            "No flag matches in this paper",
                            None,
                            [button(
                                "empty-manage-flags",
                                "Manage flags",
                                ButtonKind::Secondary,
                                t,
                            )
                            .when(rail.live(), |el| {
                                el.on_click(cx.listener(|this, _, window, cx| {
                                    this.open_modal(ModalKind::Flags, window, cx);
                                }))
                            })
                            .into_any_element()],
                            t,
                        ))
                        .into_any_element(),
                );
            }
            if !unmatched.is_empty() {
                sections.push(hairline(t).into_any_element());
                let count = unmatched.len();
                let header = div()
                    .id("show-unmatched")
                    .mx(px(-6.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text_secondary)
                    .hover(move |s| s.bg(t.hover_fill).text_color(t.text))
                    .when(rail.live(), |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.show_unmatched_flags = !this.show_unmatched_flags;
                            cx.notify();
                        }))
                    });
                let row = move |open: f32| {
                    header
                        .child(
                            icon(IconName::ChevronRight, 13., t.text_muted)
                                .rotate(Radians(open * FRAC_PI_2)),
                        )
                        .child(format!("Not found in this paper ({count})"))
                        .into_any_element()
                };
                let paper = read.map_or("", |e| e.paper.id.as_str());
                sections.push(
                    Disclosure {
                        key: SharedString::from(format!("unmatched-{paper}")),
                        open: self.show_unmatched_flags,
                        row: Box::new(row),
                        body: div()
                            .pt(px(8.))
                            .child(chips(&unmatched, cx).opacity(0.6))
                            .into_any_element(),
                    }
                    .into_any_element(),
                );
            }
            let content = div()
                .px(px(PAD))
                .pt(px(12.))
                .pb(px(24.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(sections);
            match rail.still {
                None => {
                    let inner = div()
                        .id("flags-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.flags_scroll)
                        .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                        .child(content);
                    tray_scroll_fades(inner, &self.flags_scroll, t, window)
                        .mb(px(8.))
                        .into_any_element()
                }
                Some(copy) => div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(content.relative().top(copy.flags_scroll))
                    .into_any_element(),
            }
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(!flags.is_empty(), |el| {
                el.child(utility).child(hairline(t))
            })
            .child(body)
            .into_any_element()
    }

    fn render_flag(
        &self,
        rail: Rail,
        flag: &Flag,
        hits: usize,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.is_highlighted(rail, &HighlightSource::Flag(flag.id.clone()));
        let color = flag_color(flag.polarity, t);
        let tip = match hits {
            0 => "No matches in this paper".to_string(),
            1 => "Jump to next match (1 hit)".to_string(),
            n => format!("Jump to next match ({n} hits)"),
        };
        let id = flag.id.clone();
        pill(
            if active {
                t.selected_fill
            } else {
                t.hover_fill
            },
            t.text,
        )
        .id(SharedString::from(format!("flag-{}", flag.id)))
        .h(px(24.))
        .max_w_full()
        .cursor_pointer()
        .when(!self.flags_visible, |el| el.opacity(0.5))
        .hover(move |s| s.bg(t.selected_fill))
        .when(rail.live(), |el| {
            el.tooltip(tooltip(tip))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.next_flag_hit(&id, cx);
                }))
        })
        .child(dot(7., color))
        .child(div().min_w_0().truncate().child(flag.name.clone()))
        .when(hits > 0, |el| {
            el.child(div().text_color(t.text_muted).child(hits.to_string()))
        })
        .into_any_element()
    }
}

fn render_missing_quote(id: String, quote: &str, excerpt: bool, t: Palette) -> AnyElement {
    let tip = format!("Not found in the PDF: “{}”", one_line(quote));
    // No fill, so it reads as neither a link nor the selected citation.
    div()
        .id(SharedString::from(id))
        .h(px(19.))
        .px(px(5.))
        .max_w_full()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(crate::ui::ui_px(11.))
        .text_color(t.text_muted)
        .tooltip(tooltip_always(tip))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.amber)
                .child("Not found"),
        )
        .when(excerpt, |el| {
            el.child(
                div()
                    .min_w_0()
                    .max_w(px(150.))
                    .truncate()
                    .child(one_line(quote)),
            )
        })
        .into_any_element()
}

fn pill(bg: Hsla, fg: Hsla) -> Div {
    div()
        .h(px(23.))
        .px(px(8.))
        .rounded(px(7.))
        .bg(bg)
        .text_color(fg)
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(crate::ui::ui_px(11.5))
}

fn render_question(m: &ChatMessage, t: Palette) -> AnyElement {
    div()
        .flex()
        .justify_end()
        .child(
            div()
                .max_w(gpui::relative(0.9))
                .px(px(11.))
                .py(px(8.))
                .rounded(px(12.))
                .bg(t.selected_fill)
                .text_size(crate::ui::ui_px(12.5))
                .line_height(crate::ui::ui_px(18.))
                .child(m.content.clone()),
        )
        .into_any_element()
}

fn answered(text: &'static str, t: Palette) -> Div {
    div()
        .text_size(crate::ui::ui_px(12.))
        .text_color(t.text_secondary)
        .child(text)
}

/// Three crisp audio/listening bars inside the 26×26px mic button while dictation is active.
fn render_listening_bars(scale: f32, reduce_motion: bool, t: Palette) -> AnyElement {
    let height_scale = 0.35 + 0.65 * scale;
    let bars = move |h0: f32, h1: f32, h2: f32| {
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.5))
            .child(
                div()
                    .w(px(2.5))
                    .h(px(h0 * height_scale))
                    .rounded_full()
                    .bg(t.red),
            )
            .child(
                div()
                    .w(px(2.5))
                    .h(px(h1 * height_scale))
                    .rounded_full()
                    .bg(t.red),
            )
            .child(
                div()
                    .w(px(2.5))
                    .h(px(h2 * height_scale))
                    .rounded_full()
                    .bg(t.red),
            )
    };
    if reduce_motion {
        return bars(6.5, 11.0, 7.5).into_any_element();
    }
    div()
        .id("mic-listening-bars")
        .flex()
        .items_center()
        .justify_center()
        .with_animation(
            "mic-listening-bars",
            Animation::new(Duration::from_millis(900))
                .repeat()
                .with_max_fps(30.0),
            move |el, phase| {
                let theta = phase * TAU;
                let h0 = 4.5 + 5.5 * (0.5 + 0.5 * theta.sin());
                let h1 = 6.0 + 7.0 * (0.5 + 0.5 * (theta + 2.1).sin());
                let h2 = 4.5 + 5.5 * (0.5 + 0.5 * (theta + 4.2).sin());
                el.child(bars(h0, h1, h2))
            },
        )
        .into_any_element()
}

/// Keep a small dead band around each midpoint while dragging.
fn drag_stop(position: f32, previous: usize, last: usize) -> usize {
    if (position - previous as f32).abs() < 0.58 {
        previous.min(last)
    } else {
        (position.round() as usize).min(last)
    }
}

#[derive(IntoElement)]
struct EffortControl {
    stops: Rc<[&'static str]>,
    active_idx: usize,
    slot: ScreenerSlot,
    t: Palette,
    app: Entity<LocusApp>,
}

struct EffortUiState {
    last_drag_idx: Option<usize>,
    knob: Glide,
    track_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl RenderOnce for EffortControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.t;
        let active_idx = self.active_idx;
        let active_label = effort_display_label(self.stops[active_idx]);
        let now = cx.background_executor().now();
        let still = cx.reduce_motion() || self.app.read(cx).settings.disable_animations;
        let state = window.use_keyed_state("picker-effort", cx, |_, _| EffortUiState {
            last_drag_idx: None,
            knob: Glide::new(active_idx as f32, now),
            track_bounds: Rc::default(),
        });
        let (knob, arrived, track_bounds) = state.update(cx, |s, _| {
            if still {
                s.knob = Glide::new(active_idx as f32, now);
            }
            let done = s.knob.step(active_idx as f32, 0.002, now);
            (s.knob.at, done, s.track_bounds.clone())
        });
        if !arrived {
            window.request_animation_frame();
        }
        let track_w: f32 = if self.stops.len() >= 4 { 96.0 } else { 82.0 };
        let track_h: f32 = 20.0;
        let knob_d: f32 = 16.0;
        let pad: f32 = 2.0;
        let last = (self.stops.len() - 1).max(1) as f32;
        let travel = track_w - knob_d - 2.0 * pad;
        let knob_progress = (knob / last).clamp(0.0, 1.0);
        let fill_w = knob_d + 2.0 * pad + knob_progress * travel;
        let knob_left = pad + knob_progress * travel;

        let build_track = || {
            let stops = self.stops.clone();
            let stops_for_move = stops.clone();
            let app = self.app.clone();
            let slot = self.slot;
            let on_select = move |value: &'static str, cx: &mut App| {
                app.update(cx, |this, cx| match slot {
                    ScreenerSlot::Primary => {
                        if this.settings.reasoning_effort.as_deref() != Some(value) {
                            this.update_settings(|s| s.reasoning_effort = Some(value.into()), cx);
                        }
                    }
                    ScreenerSlot::Secondary => {
                        if this.settings.secondary_reasoning_effort.as_deref() != Some(value) {
                            this.update_settings(
                                |s| s.secondary_reasoning_effort = Some(value.into()),
                                cx,
                            );
                        }
                    }
                });
            };
            let bounds_for_paint = track_bounds.clone();
            let bounds_for_move = track_bounds.clone();
            let state_for_move = state.clone();
            let state_for_up = state.clone();
            let state_for_up_out = state.clone();

            let stop_dots = (0..stops.len()).map(|i| {
                let cx_pos = pad + knob_d / 2.0 + (i as f32 / last) * travel;
                div()
                    .absolute()
                    .top(px(track_h / 2.0 - 2.0))
                    .left(px(cx_pos - 2.0))
                    .size(px(4.))
                    .rounded_full()
                    .bg(t.text_muted.opacity(0.7))
            });

            let on_select_move = on_select.clone();
            let stop_hit_zones = stops.iter().enumerate().map(|(i, &value)| {
                let state_down = state.clone();
                let on_select_down = on_select.clone();
                div()
                    .id(("effort-stop", i))
                    .flex_1()
                    .h_full()
                    .cursor_pointer()
                    .tooltip(tooltip(effort_display_label(value)))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        state_down.update(cx, |s, cx| {
                            s.last_drag_idx = Some(i);
                            cx.notify();
                        });
                        on_select_down(value, cx);
                    })
            });

            let track = div()
                .id("effort-slider-track")
                .relative()
                .w(px(track_w))
                .h(px(track_h))
                .flex_shrink_0()
                .rounded(px(10.))
                .bg(t.hover_fill)
                .cursor_pointer()
                .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                    let Some(bounds) = bounds_for_move.get() else {
                        return;
                    };
                    let Some(previous) = state_for_move.read(cx).last_drag_idx else {
                        return;
                    };
                    let rel_x = f32::from(ev.position.x - bounds.origin.x);
                    let position = ((rel_x - pad - knob_d / 2.0) / travel).clamp(0., 1.) * last;
                    let idx = drag_stop(position, previous, stops_for_move.len() - 1);
                    if previous != idx {
                        state_for_move.update(cx, |s, _| s.last_drag_idx = Some(idx));
                        on_select_move(stops_for_move[idx], cx);
                    }
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    state_for_up.update(cx, |s, _| s.last_drag_idx = None);
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                    state_for_up_out.update(cx, |s, _| s.last_drag_idx = None);
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(fill_w))
                        .rounded(px(10.))
                        .bg(t.selected_fill),
                )
                .children(stop_dots)
                .child(
                    div()
                        .absolute()
                        .top(px(pad))
                        .left(px(knob_left))
                        .size(px(knob_d))
                        .rounded_full()
                        .bg(if t.is_dark { t.text } else { t.card_bg })
                        .shadow(vec![t.card_shadow()]),
                )
                .child(div().absolute().inset_0().flex().children(stop_hit_zones));

            div()
                .flex_shrink_0()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(first) = bounds.first() {
                        bounds_for_paint.set(Some(*first));
                    }
                })
                .child(track)
        };

        div()
            .h(px(32.))
            .px(px(6.))
            .flex()
            .items_center()
            .justify_between()
            .text_size(crate::ui::ui_px(12.))
            .text_color(t.text_secondary)
            .child(build_track())
            .child(div().text_color(t.text).child(active_label))
    }
}

struct LabModelOption {
    provider: ProviderKind,
    model: Option<String>,
    label: String,
    selected: bool,
    taken_by: Option<&'static str>,
    in_memory: bool,
}

/// Opens or closes one model picker. Each place that shows one keeps its own flag.
pub(crate) type SetModelMenu = fn(&mut LocusApp, bool);

fn set_composer_model_menu(app: &mut LocusApp, open: bool) {
    app.model_menu = open.then_some(MenuHost::Composer);
}

fn set_unscreened_model_menu(app: &mut LocusApp, open: bool) {
    app.model_menu = open.then_some(MenuHost::Unscreened);
}

/// Which way a model picker opens from where it sits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuSide {
    Above,
    Below,
}

struct ConnectedLabEntry {
    lab: ModelLabTab,
    title: &'static str,
    billing: ProviderBilling,
    rows: Vec<LabModelOption>,
    note: Option<&'static str>,
    disabled_tip: Option<&'static str>,
}

/// Connected-only model dropdown, anchored by its right edge. Keeps the previewed provider in
/// window keyed state (by `ProviderKind`, never by index) and resets whenever the menu closes.
#[derive(IntoElement)]
struct ComposerModelMenu {
    /// Keeps each picker's previewed lab apart.
    id: &'static str,
    open: bool,
    set_open: SetModelMenu,
    side: MenuSide,
    dual: bool,
    slot: ScreenerSlot,
    show_dual_switch: bool,
    checking: bool,
    saved_signed_out: Option<ProviderKind>,
    active_lab: ModelLabTab,
    local_builtin: bool,
    local_model_loaded: bool,
    screening_busy: bool,
    connected_labs: Vec<ConnectedLabEntry>,
    t: Palette,
    app: Entity<LocusApp>,
}

impl RenderOnce for ComposerModelMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let previewed = window.use_keyed_state(
            SharedString::from(format!(
                "{}-preview-provider-{}",
                self.id,
                self.slot.as_str()
            )),
            cx,
            |_, _| Option::<ProviderKind>::None,
        );
        let Some(p) = presence(
            SharedString::from(format!("{}-menu", self.id)),
            self.open.then_some(()),
            window,
            cx,
        ) else {
            if previewed.read(cx).is_some() {
                previewed.update(cx, |slot, _| *slot = None);
            }
            // Keep out of flex flow even when closed so the composer's flex gap never shifts.
            return div().absolute().into_any_element();
        };

        let t = self.t;
        let set_open = self.set_open;
        let app_for_out = self.app.clone();

        let wrap_menu = |content: AnyElement| {
            let menu = popover(t)
                .id("model-menu")
                .w(px(264.))
                .p(px(5.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(move |_, _, cx| {
                    app_for_out.update(cx, |this, cx| {
                        set_open(this, false);
                        cx.notify();
                    });
                })
                .child(content);
            let (host, anchor, menu) = match self.side {
                MenuSide::Above => (
                    div().top(px(-6.)).right(px(PAD - 4.)),
                    Anchor::BottomRight,
                    p.rise(menu),
                ),
                MenuSide::Below => (div().top(px(30.)).right_0(), Anchor::TopRight, p.apply(menu)),
            };
            host.absolute()
                .child(
                    deferred(
                        anchored()
                            .anchor(anchor)
                            .snap_to_window_with_margin(px(8.))
                            .child(menu),
                    )
                    .with_priority(2),
                )
                .into_any_element()
        };

        if self.checking {
            return wrap_menu(
                div()
                    .px(px(10.))
                    .py(px(14.))
                    .text_size(crate::ui::ui_px(12.5))
                    .text_color(t.text_secondary)
                    .child("Checking accounts…")
                    .into_any_element(),
            );
        }

        if self.connected_labs.is_empty() {
            let app_for_settings = self.app.clone();
            return wrap_menu(
                div()
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(crate::ui::ui_px(12.5))
                            .line_height(crate::ui::ui_px(18.))
                            .text_color(t.text_secondary)
                            .child("Connect a provider to choose a model."),
                    )
                    .child(
                        button(
                            "model-open-settings",
                            "Open provider settings",
                            ButtonKind::Primary,
                            t,
                        )
                        .w_full()
                        .on_click(move |_, window, cx| {
                            app_for_settings.update(cx, |this, cx| {
                                set_open(this, false);
                                this.open_settings_page(SettingsPage::Providers, window, cx);
                            });
                        }),
                    )
                    .into_any_element(),
            );
        }

        let preview_provider = *previewed.read(cx);
        let selected_idx = preview_provider
            .and_then(|p| {
                self.connected_labs
                    .iter()
                    .position(|entry| entry.lab.provider() == p)
            })
            .or_else(|| {
                self.connected_labs
                    .iter()
                    .position(|entry| entry.lab == self.active_lab)
            })
            .unwrap_or(0);
        let selected_entry = &self.connected_labs[selected_idx];
        let selected_lab = selected_entry.lab;
        let selected_provider = selected_lab.provider();
        let selected_is_api = selected_entry.billing == ProviderBilling::Api;
        let show_rail = self.connected_labs.len() >= 2;

        let rail = show_rail.then(|| {
            div()
                .w(px(38.))
                .p(px(4.))
                .flex_shrink_0()
                .rounded(px(8.))
                .bg(t.hover_fill)
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(self.connected_labs.iter().map(|entry| {
                    let lab = entry.lab;
                    let provider = lab.provider();
                    let active = provider == selected_provider;
                    let is_api = entry.billing == ProviderBilling::Api;
                    let disabled_tip = entry.disabled_tip;
                    let mono = if active { t.text } else { t.text_secondary };
                    let tip = if let Some(why) = disabled_tip {
                        why.to_string()
                    } else if is_api {
                        format!("{} (pay-as-you-go API)", entry.title)
                    } else {
                        entry.title.to_string()
                    };
                    let previewed_click = previewed.clone();
                    div()
                        .id(SharedString::from(format!(
                            "model-lab-tab-{}",
                            provider_id(provider)
                        )))
                        .relative()
                        .size(px(30.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(disabled_tip.is_some(), |el| el.opacity(0.45))
                        .when(disabled_tip.is_none(), |el| el.cursor_pointer())
                        .tooltip(tooltip(tip))
                        .map(|el| {
                            if active {
                                el.bg(if t.is_dark {
                                    t.island_btn_hover
                                } else {
                                    t.card_bg
                                })
                                .shadow(vec![t.card_shadow()])
                            } else if disabled_tip.is_none() {
                                el.hover(move |s| s.bg(t.hover_fill))
                            } else {
                                el
                            }
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .when(disabled_tip.is_none(), |el| {
                            el.on_click(move |_, _, cx| {
                                previewed_click.update(cx, |slot, cx| {
                                    *slot = Some(provider);
                                    cx.notify();
                                });
                            })
                        })
                        .child(provider_mark(lab.icon_lab(), 15., active, mono))
                        .when(is_api, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .top(px(2.))
                                    .right(px(2.))
                                    .child(billing_star_icon(8., t)),
                            )
                        })
                }))
        });

        let app_for_settings = self.app.clone();
        let heading = div()
            .h(px(26.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .when(!show_rail, |el| {
                el.child(provider_mark(selected_lab.icon_lab(), 14., true, t.text))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::ui::ui_px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_secondary)
                    .child(selected_entry.title),
            )
            .when(selected_is_api, |el| {
                el.child(
                    div()
                        .id("model-heading-api-star")
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .tooltip(tooltip("Pay-as-you-go API"))
                        .child(billing_star_icon(10., t)),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .id("model-settings")
                    .size(px(22.))
                    .flex_shrink_0()
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover_fill))
                    .tooltip(tooltip("Provider settings"))
                    .on_click(move |_, window, cx| {
                        app_for_settings.update(cx, |this, cx| {
                            set_open(this, false);
                            this.open_settings_page(SettingsPage::Providers, window, cx);
                        });
                    })
                    .child(icon(IconName::Settings, 13., t.text_secondary)),
            );

        let lost_banner = self.saved_signed_out.map(|lost| {
            let app_for_reconnect = self.app.clone();
            div()
                .mx(px(4.))
                .mb(px(4.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(7.))
                .bg(t.hover_fill)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::ui::ui_px(11.5))
                        .text_color(t.text_secondary)
                        .child(if lost.uses_api_key() {
                            format!("{} needs an API key.", provider_name(lost))
                        } else {
                            format!("{} is signed out.", provider_name(lost))
                        }),
                )
                .child(
                    button("model-reconnect", "Reconnect", ButtonKind::Secondary, t)
                        .h(px(22.))
                        .px(px(8.))
                        .text_size(crate::ui::ui_px(11.5))
                        .on_click(move |_, window, cx| {
                            app_for_reconnect.update(cx, |this, cx| {
                                set_open(this, false);
                                this.open_provider_setup(lost, window, cx);
                            });
                        }),
                )
        });

        let active_slot = self.slot;
        let stay_open = self.dual;
        let rows = selected_entry.rows.iter().enumerate().map(|(row_idx, opt)| {
            let provider = opt.provider;
            let chosen = opt.model.clone();
            let label = opt.label.clone();
            let selected = opt.selected;
            let taken_by = opt.taken_by;
            let in_memory = opt.in_memory;
            let app = self.app.clone();
            div()
                .id(SharedString::from(format!(
                    "model-row-{}-{row_idx}",
                    provider_id(provider)
                )))
                .h(px(28.))
                .flex_shrink_0()
                .px(px(8.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(crate::ui::ui_px(12.5))
                .text_color(t.text)
                .when(taken_by.is_some(), |el| el.opacity(0.45))
                .when(taken_by.is_none(), |el| {
                    el.cursor_pointer().hover(move |s| s.bg(t.hover_fill))
                })
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when_some(taken_by, |el, who| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_muted)
                            .child(who),
                    )
                })
                .when(in_memory && taken_by.is_none(), |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::ui::ui_px(11.5))
                            .text_color(t.text_muted)
                            .child("In memory"),
                    )
                })
                .when(selected && taken_by.is_none(), |el| {
                    el.child(icon(IconName::Check, 13., t.text_secondary))
                })
                .when(taken_by.is_none(), |el| {
                    el.on_click(move |_, _, cx| {
                        app.update(cx, |this, cx| {
                            if !stay_open {
                                set_open(this, false);
                            }
                            let model = chosen
                                .as_deref()
                                .or((provider == ProviderKind::OpenRouter)
                                    .then_some(DEFAULT_OPENROUTER_MODEL));
                            let stops =
                                supported_efforts_for(&this.accounts.models, provider, model);
                            this.mark_provider_chosen();
                            this.update_settings(
                                |s| {
                                    use_model(s, active_slot, provider, chosen.as_deref());
                                    let effort_field = match active_slot {
                                        ScreenerSlot::Primary => &mut s.reasoning_effort,
                                        ScreenerSlot::Secondary => {
                                            &mut s.secondary_reasoning_effort
                                        }
                                    };
                                    if effort_field
                                        .as_deref()
                                        .is_some_and(|e| e.eq_ignore_ascii_case("max"))
                                        && !stops.contains(&"max")
                                        && let Some(highest) = stops.last()
                                    {
                                        *effort_field = Some((*highest).into());
                                    }
                                },
                                cx,
                            );
                            cx.notify();
                        });
                    })
                })
        });

        let note = (!p.leaving).then_some(selected_entry.note).flatten().map(|note| {
            div()
                .h(px(28.))
                .flex_shrink_0()
                .px(px(8.))
                .flex()
                .items_center()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.text_muted)
                .child(note)
        });

        let app = self.app.read(cx);
        let model = selected_entry
            .rows
            .iter()
            .find(|row| row.selected)
            .and_then(|row| row.model.as_deref())
            .or_else(|| {
                (selected_provider == ProviderKind::OpenRouter).then_some(
                    match active_slot {
                        ScreenerSlot::Primary => app
                            .settings
                            .openrouter_model
                            .as_deref()
                            .unwrap_or(DEFAULT_OPENROUTER_MODEL),
                        ScreenerSlot::Secondary => app
                            .settings
                            .secondary_model
                            .as_deref()
                            .unwrap_or(DEFAULT_OPENROUTER_MODEL),
                    },
                )
            });
        let stops = supported_efforts_for(&app.accounts.models, selected_provider, model);
        let requested_effort = match active_slot {
            ScreenerSlot::Primary => app.settings.reasoning_effort.as_deref(),
            ScreenerSlot::Secondary => app
                .settings
                .secondary_reasoning_effort
                .as_deref()
                .or(app.settings.reasoning_effort.as_deref()),
        };
        let active_idx = effective_stop_index(&stops, requested_effort);
        let effort_footer = if selected_provider == ProviderKind::Local && self.local_builtin {
            let app_for_manage = self.app.clone();
            let manage_btn = div()
                .id("model-manage-local")
                .h(px(26.))
                .px(px(6.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .text_size(crate::ui::ui_px(12.))
                .text_color(t.text_secondary)
                .cursor_pointer()
                .hover(move |s| s.bg(t.hover_fill).text_color(t.text))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    app_for_manage.update(cx, |this, cx| {
                        set_open(this, false);
                        this.open_local_models(window, cx);
                    });
                })
                .child("Manage models");
            let unload_btn = self.local_model_loaded.then(|| {
                let busy = self.screening_busy;
                let app_for_unload = self.app.clone();
                div()
                    .id("model-unload-local")
                    .h(px(26.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .text_size(crate::ui::ui_px(12.))
                    .text_color(t.text_secondary)
                    .when(busy, |el| {
                        el.opacity(0.42)
                            .cursor_default()
                            .tooltip(tooltip("Finishes the current paper first"))
                    })
                    .when(!busy, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(t.hover_fill).text_color(t.text))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| {
                                app_for_unload.update(cx, |this, cx| {
                                    this.unload_model(cx);
                                    cx.notify();
                                });
                            })
                    })
                    .child("Unload")
            });
            Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(hairline(t).mx(px(4.)).my(px(4.)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(manage_btn)
                            .children(unload_btn),
                    ),
            )
        } else {
            (stops.len() > 1).then(|| {
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .child(hairline(t).mx(px(6.)).my(px(4.)))
                    .child(EffortControl {
                        stops: stops.into(),
                        active_idx,
                        slot: active_slot,
                        t,
                        app: self.app.clone(),
                    })
            })
        };

        let slot_tabs = self.dual.then(|| {
            let tab_w = (264.0 - 10.0 - 4.0) / 2.0;
            let pill_x = match active_slot {
                ScreenerSlot::Primary => 0.0,
                ScreenerSlot::Secondary => tab_w,
            };
            let tab = |slot: ScreenerSlot, label: &'static str| {
                let is_active = active_slot == slot;
                let app_click = self.app.clone();
                div()
                    .id(SharedString::from(format!(
                        "picker-slot-tab-{}",
                        slot.as_str()
                    )))
                    .relative()
                    .w(px(tab_w))
                    .h(px(24.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(crate::ui::ui_px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_active { t.text } else { t.text_secondary })
                    .cursor_pointer()
                    .when(!is_active, |el| el.hover(move |s| s.text_color(t.text)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        app_click.update(cx, |this, cx| {
                            // Tabs never change who answers (`chat_slot`).
                            this.menu_slot = slot;
                            cx.notify();
                        });
                    })
                    .child(label)
            };
            div()
                .mb(px(6.))
                .p(px(2.))
                .h(px(28.))
                .rounded(px(8.))
                .bg(t.hover_fill)
                .flex()
                .items_center()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h_full()
                        .flex()
                        .items_center()
                        .child(GlidePill {
                            key: SharedString::from(format!("{}-slot-pill", self.id)),
                            x: pill_x,
                            w: tab_w,
                            radius: 6.0,
                            follow: false,
                            fill: if t.is_dark {
                                t.island_btn_hover
                            } else {
                                t.card_bg
                            },
                        })
                        .child(tab(ScreenerSlot::Primary, "AI 1"))
                        .child(tab(ScreenerSlot::Secondary, "AI 2")),
                )
        });

        let dual_switch = self.show_dual_switch.then(|| {
            let app_toggle = self.app.clone();
            let is_on = self.dual;
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(hairline(t).mx(px(4.)).my(px(4.)))
                .child(
                    div()
                        .h(px(28.))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(crate::ui::ui_px(12.))
                                .text_color(t.text_secondary)
                                .child("Two AI models"),
                        )
                        .child(
                            switch("picker-dual-switch", is_on, t).on_click(move |_, _, cx| {
                                app_toggle.update(cx, |this, cx| {
                                    this.toggle_dual_screening(true, cx);
                                });
                            }),
                        ),
                )
        });

        wrap_menu(
            div()
                .flex()
                .flex_col()
                .children(slot_tabs)
                .child(
                    div()
                        .flex()
                        .items_stretch()
                        .gap(px(6.))
                        .children(rail)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(heading)
                                .children(lost_banner)
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "model-menu-list-{}",
                                            provider_id(selected_provider)
                                        )))
                                        .flex_1()
                                        .max_h(px(260.))
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.))
                                        .children(rows)
                                        .children(note),
                                )
                                .children(effort_footer),
                        ),
                )
                .children(dual_switch)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, label: &str, older: bool) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            label: label.into(),
            efforts: Vec::new(),
            is_default: false,
            older,
            context_tokens: None,
            price: None,
            supports_vision: false,
        }
    }

    fn ids(rows: &[(Option<String>, String)]) -> Vec<Option<&str>> {
        rows.iter().map(|(model, _)| model.as_deref()).collect()
    }

    #[test]
    fn the_picker_lists_current_models_and_keeps_the_saved_one() {
        let catalog = ProviderModels {
            codex: vec![model("new", "New", false), model("old", "Old", true)],
            ..ProviderModels::default()
        };
        let rows = |saved| lab_models(&catalog, ModelLabTab::OpenAI, saved);
        assert_eq!(ids(&rows(None)), [None, Some("new")]);
        assert_eq!(ids(&rows(Some("old"))), [None, Some("new"), Some("old")]);
        assert_eq!(rows(Some("old"))[2].1, "Old");
    }

    #[test]
    fn effort_holds_its_stop_at_the_midpoint() {
        assert_eq!(drag_stop(1.51, 1, 3), 1);
        assert_eq!(drag_stop(1.49, 2, 3), 2);
        assert_eq!(drag_stop(1.62, 1, 3), 2);
        assert_eq!(drag_stop(1.38, 2, 3), 1);
    }

    #[test]
    fn google_models_share_the_openrouter_tab() {
        let catalog = ProviderModels {
            openrouter: vec![
                model("google/gemma-9", "Google: Gemma 9", false),
                model("google/gemini-9-preview", "Google: Gemini 9 Preview", false),
                model("google/gemini-8", "Google: Gemini 8", false),
                model("openai/c", "OpenAI: C", false),
                model("openai/b", "OpenAI: B", false),
                model("openai/a", "OpenAI: A", false),
                model("tiny/model", "Tiny: Model", false),
            ],
            ..ProviderModels::default()
        };
        let rest = lab_models(&catalog, ModelLabTab::OpenRouter, Some("tiny/model"));
        assert_eq!(
            ids(&rest),
            [
                None,
                Some("google/gemma-9"),
                Some("google/gemini-9-preview"),
                Some("openai/c"),
                Some("openai/b"),
                Some("tiny/model")
            ]
        );
    }

    #[test]
    fn markers_become_links_without_a_repeated_page_at_the_end() {
        let citation = |id: &str, page| VerifiedCitation {
            id: id.into(),
            chunk_id: "p2_c1".into(),
            page,
            quote: "q".into(),
            rects: Vec::new(),
            verified: true,
        };
        let (first, same_page, other) = (
            citation("cit_1", 2),
            citation("cit_2", 2),
            citation("cit_3", 4),
        );
        let lines = prose_lines(
            "In **India** [cit_1]. Gone [cit_9].",
            &[&first, &same_page, &other],
        );
        let shown: Vec<String> = lines[0]
            .iter()
            .map(|word| {
                word.iter()
                    .map(|piece| match piece {
                        Piece::Text(text, _) => text.clone(),
                        Piece::Link(c) => format!("<{}>", c.page),
                    })
                    .collect()
            })
            .collect();
        assert_eq!(shown, ["In", "India", "<2>.", "Gone.", "<4>"]);
    }
}
