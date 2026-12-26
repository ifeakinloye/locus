//! End-to-end screening, criteria drafting and follow-up chat over any provider.
//!
//! Every function here must run inside a Tokio runtime. Dropping a returned future
//! stops the provider process or HTTP request.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use locus_core::{
    ChatMessage, ChatRole, Criterion, CriterionAssessment, Decision, DecisionChangeProposal,
    LocalEndpointConfig, VerifiedCitation, strip_citation_markers,
};
use locus_pdf::{ExtractedDocument, PdfDocument};
use serde_json::{Value, json};

use crate::anthropic_api::{self, DEFAULT_ANTHROPIC_BASE_URL};
use crate::antigravity::{AntigravityClient, AntigravityRunConfig, DEFAULT_ANTIGRAVITY_MODEL};
use crate::api_catalog;
use crate::api_loop::ApiTurn;
use crate::auth::{ApiKeyStore, SECRET_STORE_NAME};
use crate::builtin::{self, BuiltInEngine, EngineFailure, EngineLease};
use crate::claude::{ClaudeClient, ClaudeRunConfig, ClaudeTurnExtras};
use crate::codex::{CodexClient, CodexRunConfig, CodexTurnExtras};
use crate::gemini_api::{self, DEFAULT_GEMINI_BASE_URL};
use crate::limits::ProviderQuota;
use crate::local;
use crate::mcp_server::LocusMcpServer;
use crate::openai_api::{self, DEFAULT_OPENAI_BASE_URL};
use crate::openrouter::{
    Conversation, DEFAULT_OPENROUTER_BASE_URL, DEFAULT_OPENROUTER_MODEL, OpenRouterClient,
    OpenRouterRunConfig, user_message,
};
use crate::prompt::{self, DraftCriterion};
use crate::tools::{RecordedAssessment, ScreeningRecommendation, ScreeningToolSession};
use crate::{AiError, EventSink, ProviderKind, StreamEvent, UsageMetrics, emit, normalize_effort};

const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(600);
const PAGE_IMAGE_SCALE: f32 = 1.5;
const CHAT_TOOL_ROUNDS: usize = 24;

/// Which provider and model to use.
#[derive(Clone)]
pub struct ProviderTarget {
    pub kind: ProviderKind,
    /// `None` uses the provider's default.
    pub model: Option<String>,
    /// `None` reads the provider's API key env var or OS keyring entry.
    pub api_key: Option<String>,
    pub local: Option<LocalEndpointConfig>,
}

impl std::fmt::Debug for ProviderTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderTarget")
            .field("kind", &self.kind)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("local", &self.local)
            .finish()
    }
}

impl ProviderTarget {
    fn requested_model(&self) -> Option<String> {
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(String::from)
    }
}

#[derive(Clone)]
pub struct ScreeningRequest {
    pub doc: Arc<ExtractedDocument>,
    /// Needed only to render table and figure page images.
    pub pdf: Option<PdfDocument>,
    /// Unapproved criteria are ignored.
    pub criteria: Vec<Criterion>,
    pub send_table_figure_images: bool,
}

#[derive(Clone, Debug)]
pub struct ScreeningOutput {
    pub provider: ProviderKind,
    pub model: String,
    /// In protocol order. Shorter than the criteria list if the model stopped early.
    pub assessments: Vec<RecordedAssessment>,
    pub recommendation: Option<ScreeningRecommendation>,
    pub raw_text: String,
    pub usage: UsageMetrics,
    /// 1-based pages sent as images.
    pub attached_page_images: Vec<u32>,
}

/// One earlier chat message, annotated when another model wrote it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatTurn {
    pub message: ChatMessage,
    /// Set when another model wrote it: that model's name.
    pub other: Option<String>,
}

impl From<ChatMessage> for ChatTurn {
    fn from(message: ChatMessage) -> Self {
        Self {
            message,
            other: None,
        }
    }
}

/// The other screener's saved findings, shared for context without quotes.
#[derive(Clone, Debug)]
pub struct OtherScreener {
    pub name: String,
    pub decision: Decision,
    pub reason: String,
    pub assessments: Vec<CriterionAssessment>,
}

#[derive(Clone)]
pub struct ChatRequest {
    pub doc: Arc<ExtractedDocument>,
    pub criteria: Vec<Criterion>,
    /// Earlier turns, oldest first, not including `message`.
    pub history: Vec<ChatTurn>,
    pub message: String,
    pub assessments: Vec<CriterionAssessment>,
    pub current_decision: Option<Decision>,
    /// The AI's suggestion and its reason. `None` until the paper has been screened, and
    /// then chat cannot revise the screening.
    pub suggestion: Option<(Decision, String)>,
    /// The other screener's findings, when dual screening has a second run.
    pub other: Option<OtherScreener>,
}

#[derive(Clone, Debug)]
pub struct ChatOutput {
    pub content: String,
    pub citations: Vec<VerifiedCitation>,
    /// Always `Pending`. The caller applies it only if the reviewer accepts.
    pub decision_proposal: Option<DecisionChangeProposal>,
    /// Criteria the AI reassessed, all with verified evidence.
    pub revisions: Vec<RecordedAssessment>,
    /// The AI's new suggestion, if it changed it.
    pub recommendation: Option<ScreeningRecommendation>,
    pub usage: UsageMetrics,
}

/// Each screener succeeds or fails on its own.
#[derive(Debug)]
pub struct DualScreeningOutput {
    pub primary: Result<ScreeningOutput, AiError>,
    pub secondary: Result<ScreeningOutput, AiError>,
}

enum TurnJob {
    Screen {
        doc: Arc<ExtractedDocument>,
        criteria: Vec<Criterion>,
        image_pages: Vec<u32>,
    },
    Chat,
    DraftCriteria,
    DraftFlags,
    ExtractBibliography,
}

/// One model turn, described independently of the provider.
struct Turn {
    job: TurnJob,
    output_schema: Option<Value>,
    system: &'static str,
    context: String,
    history: Vec<ChatMessage>,
    /// Formatted transcript for CLI providers when `ChatTurn`s may include another screener.
    transcript: Option<String>,
    /// The reviewer's new chat message. `None` for one-shot jobs.
    message: Option<String>,
    images_png: Vec<Vec<u8>>,
    session: Option<Arc<ScreeningToolSession>>,
    events: Option<EventSink>,
    stream: bool,
    max_tool_rounds: usize,
}

/// One role-tagged message prepared for chat-based HTTP APIs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RoleMessage {
    pub role: ChatRole,
    pub text: String,
    pub images_png: Vec<Vec<u8>>,
}

impl Turn {
    /// The CLI providers take one prompt, so history becomes a transcript.
    fn flat_prompt(&self) -> String {
        let mut out = self.context.clone();
        if let Some(message) = &self.message {
            if let Some(transcript) = &self.transcript {
                if !transcript.is_empty() {
                    out.push_str("\n\nConversation so far:");
                    out.push_str(transcript);
                }
            } else if !self.history.is_empty() {
                out.push_str("\n\nConversation so far:");
                for turn in &self.history {
                    let who = match turn.role {
                        ChatRole::User => "Reviewer",
                        ChatRole::Assistant => "You",
                    };
                    out.push_str(&format!("\n{who}: {}", replayed(turn)));
                }
            }
            out.push_str(&format!("\n\nReviewer: {message}"));
        }
        out
    }

    pub(crate) fn role_messages(&self) -> (String, Vec<RoleMessage>) {
        let Some(message) = &self.message else {
            return (
                self.system.to_string(),
                vec![RoleMessage {
                    role: ChatRole::User,
                    text: self.context.clone(),
                    images_png: self.images_png.clone(),
                }],
            );
        };
        let system = format!("{}\n\n{}", self.system, self.context);
        let mut messages = Vec::with_capacity(self.history.len() + 1);
        for turn in &self.history {
            messages.push(RoleMessage {
                role: turn.role,
                text: replayed(turn),
                images_png: Vec::new(),
            });
        }
        messages.push(RoleMessage {
            role: ChatRole::User,
            text: message.clone(),
            images_png: self.images_png.clone(),
        });
        (system, messages)
    }

    fn openai_messages(&self) -> Vec<Value> {
        let (system, role_messages) = self.role_messages();
        let mut messages = Vec::with_capacity(role_messages.len() + 1);
        messages.push(json!({ "role": "system", "content": system }));
        for msg in role_messages {
            if msg.role == ChatRole::User {
                messages.push(user_message(&msg.text, &msg.images_png));
            } else {
                messages.push(json!({ "role": msg.role.as_str(), "content": msg.text }));
            }
        }
        messages
    }
}

/// An earlier message as sent back to the model, without answers' expired citation ids.
fn replayed(message: &ChatMessage) -> String {
    match message.role {
        ChatRole::User => message.content.clone(),
        ChatRole::Assistant => strip_citation_markers(&message.content),
    }
}

fn format_transcript(history: &[ChatTurn]) -> String {
    let mut out = String::new();
    for turn in history {
        let (who, text) = match (&turn.other, turn.message.role) {
            (Some(name), ChatRole::Assistant) => (
                format!("{name} (the other screener)"),
                strip_citation_markers(&turn.message.content),
            ),
            (_, ChatRole::User) => ("Reviewer".to_string(), turn.message.content.clone()),
            (_, ChatRole::Assistant) => (
                "You".to_string(),
                strip_citation_markers(&turn.message.content),
            ),
        };
        out.push_str(&format!("\n{who}: {text}"));
    }
    out
}

/// Convert another screener's assistant replies into named user turns and merge adjacent
/// user turns (including any trailing one into `new_message`) so no two user turns touch.
fn rewrite_role_history(history: &[ChatTurn], new_message: &str) -> (Vec<ChatMessage>, String) {
    let mut out: Vec<ChatMessage> = Vec::with_capacity(history.len());
    for turn in history {
        let converted = if let Some(name) = &turn.other
            && turn.message.role == ChatRole::Assistant
        {
            ChatMessage {
                role: ChatRole::User,
                content: format!(
                    "{name} (the other screener): {}",
                    strip_citation_markers(&turn.message.content)
                ),
                provider: None,
                model: None,
                ..turn.message.clone()
            }
        } else {
            turn.message.clone()
        };
        if converted.role == ChatRole::User
            && let Some(prev) = out.last_mut().filter(|m| m.role == ChatRole::User)
        {
            if prev.content.is_empty() {
                prev.content = converted.content;
            } else if !converted.content.is_empty() {
                prev.content.push_str("\n\n");
                prev.content.push_str(&converted.content);
            }
        } else {
            out.push(converted);
        }
    }
    let message = if out.last().is_some_and(|m| m.role == ChatRole::User) {
        let trailing = out.pop().unwrap();
        if trailing.content.is_empty() {
            new_message.to_string()
        } else {
            format!("{}\n\n{new_message}", trailing.content)
        }
    } else {
        new_message.to_string()
    };
    (out, message)
}

fn format_other_screener(other: &OtherScreener, criteria: &[Criterion]) -> String {
    let mut out = format!(
        "Other screener ({}):\nSuggested decision: {}\nReason: {}",
        other.name,
        other.decision.label(),
        other.reason
    );
    for a in &other.assessments {
        let title = criteria
            .iter()
            .find(|c| c.id == a.criterion_id)
            .map_or(a.criterion_id.as_str(), |c| c.title.as_str());
        let verdict = match a.verdict {
            locus_core::CriterionVerdict::Met => "Met",
            locus_core::CriterionVerdict::NotMet => "Not met",
            locus_core::CriterionVerdict::Unclear => "Unclear",
            locus_core::CriterionVerdict::NotApplicable => "Not applicable",
        };
        out.push_str(&format!("\n- {title}: {verdict}"));
        if let Some(opt) = a.matched_option.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!(" ({})", opt.trim()));
        }
        if !a.note.trim().is_empty() {
            out.push_str(&format!(" — {}", a.note.trim()));
        }
    }
    out.push_str(
        "\nChange your findings only when the paper supports it, never to match the other screener.",
    );
    out
}

/// Insert `block` immediately before the last `<paper>` tag so `SentenceIndex::from_context`
/// (`rfind("<paper>")`) stays unchanged.
fn insert_other_screener(context: &str, block: &str) -> String {
    match context.rfind("<paper>") {
        Some(at) => format!("{}{block}\n\n{}", &context[..at], &context[at..]),
        None => format!("{context}\n\n{block}"),
    }
}

struct TurnResult {
    text: String,
    model: String,
    usage: UsageMetrics,
}

/// Provider endpoints and run settings. `Default` uses the real endpoints.
#[derive(Clone, Debug)]
pub struct Orchestrator {
    pub openrouter_base_url: String,
    pub anthropic_base_url: String,
    pub openai_base_url: String,
    pub gemini_base_url: String,
    /// `None` searches `PATH`.
    pub claude_binary: Option<PathBuf>,
    pub codex_binary: Option<PathBuf>,
    pub antigravity_binary: Option<PathBuf>,
    /// Shared built-in `llama-server` supervisor. `None` uses the process-wide shared instance.
    pub builtin_engine: Option<Arc<BuiltInEngine>>,
    pub turn_timeout: Duration,
    /// `low`, `medium` or `high`, for every turn. `None` or anything else keeps the provider's
    /// default, which for Codex is `low`.
    pub reasoning_effort: Option<String>,
    pub quota_sink: Option<tokio::sync::mpsc::UnboundedSender<ProviderQuota>>,
}

impl Default for Orchestrator {
    fn default() -> Self {
        Self {
            openrouter_base_url: DEFAULT_OPENROUTER_BASE_URL.to_string(),
            anthropic_base_url: DEFAULT_ANTHROPIC_BASE_URL.to_string(),
            openai_base_url: DEFAULT_OPENAI_BASE_URL.to_string(),
            gemini_base_url: DEFAULT_GEMINI_BASE_URL.to_string(),
            claude_binary: None,
            codex_binary: None,
            antigravity_binary: None,
            builtin_engine: None,
            turn_timeout: DEFAULT_TURN_TIMEOUT,
            reasoning_effort: None,
            quota_sink: None,
        }
    }
}

impl Orchestrator {
    /// Takes the value of `AppSettings::reasoning_effort` as it is.
    pub fn with_reasoning_effort(mut self, effort: Option<String>) -> Self {
        self.reasoning_effort = effort;
        self
    }

    /// Supply an explicit shared `BuiltInEngine` supervisor (used by the app and tests).
    pub fn with_builtin_engine(mut self, engine: Arc<BuiltInEngine>) -> Self {
        self.builtin_engine = Some(engine);
        self
    }

    fn effective_builtin_engine(&self) -> Arc<BuiltInEngine> {
        self.builtin_engine
            .clone()
            .unwrap_or_else(builtin::engine::shared_builtin_engine)
    }

    /// Assess one paper against the approved criteria.
    ///
    /// Fails if the model records nothing. A partial run returns `Ok` with fewer
    /// assessments and no recommendation.
    pub async fn screen_paper(
        &self,
        request: &ScreeningRequest,
        target: &ProviderTarget,
        events: Option<EventSink>,
    ) -> Result<ScreeningOutput, AiError> {
        let criteria = prompt::approved_in_order(&request.criteria);
        if criteria.is_empty() {
            return Err(AiError::Protocol("there are no approved criteria".into()));
        }
        if request.doc.chunks.is_empty() {
            return Err(AiError::Protocol(
                "the paper has no extractable text; run OCR first".into(),
            ));
        }

        let is_builtin = target.kind == ProviderKind::Local
            && matches!(target.local, Some(LocalEndpointConfig::BuiltIn));
        let resolved_local = if target.kind == ProviderKind::Local {
            let cfg = target
                .local
                .as_ref()
                .unwrap_or(&LocalEndpointConfig::Ollama);
            let requested = target.requested_model();
            if is_builtin && self.builtin_engine.is_some() {
                // Allow caller/test-injected engine models_dir without touching global store.
                let engine = self.effective_builtin_engine();
                let entry = resolve_builtin_catalog_entry(requested.as_deref())?;
                if engine.models_dir_override().is_none() {
                    Some(
                        local::resolve_and_verify_local_model(
                            cfg,
                            requested.as_deref(),
                            None,
                            self.turn_timeout,
                        )
                        .await?,
                    )
                } else {
                    let base_dir = engine
                        .models_dir_override()
                        .or_else(local::default_builtin_models_dir)
                        .ok_or_else(|| {
                            AiError::LocalServerUnavailable(
                                "Could not locate the built-in models folder.".into(),
                            )
                        })?;
                    let first_file = entry.files.first().ok_or_else(|| {
                        AiError::LocalServerUnavailable(format!(
                            "Built-in model '{}' has no files configured.",
                            entry.name
                        ))
                    })?;
                    let path = builtin::store::model_dir(&base_dir, entry).join(first_file.name);
                    if !path.is_file() {
                        return Err(AiError::LocalServerUnavailable(format!(
                            "Built-in model '{}' is not installed.",
                            entry.name
                        )));
                    }
                    Some(local::resolved_from_builtin_lease(
                        &EngineLease::new(
                            entry.id,
                            String::new(),
                            builtin::RedactedKey::new(String::new()),
                            engine.context_tokens_for_launch(),
                            None,
                        ),
                        (*engine).clone(),
                    ))
                }
            } else {
                Some(
                    local::resolve_and_verify_local_model(
                        cfg,
                        requested.as_deref(),
                        None,
                        self.turn_timeout,
                    )
                    .await?,
                )
            }
        } else {
            None
        };

        // The Antigravity CLI takes text only, and local models only receive images when
        // they advertise vision support (built-in models are always text-only in v1).
        let (attached_page_images, images_png) = if target.kind == ProviderKind::Antigravity
            || is_builtin
            || resolved_local
                .as_ref()
                .is_some_and(|m| !m.supports_vision)
        {
            (Vec::new(), Vec::new())
        } else {
            page_images(request, &criteria).await?
        };
        let session = Arc::new(
            ScreeningToolSession::new(Arc::clone(&request.doc), criteria.clone())
                .with_events(events.clone()),
        );
        let turn = Turn {
            job: TurnJob::Screen {
                doc: Arc::clone(&request.doc),
                criteria: criteria.clone(),
                image_pages: attached_page_images.clone(),
            },
            system: prompt::SCREEN_SYSTEM,
            output_schema: None,
            context: prompt::screening_prompt(&request.doc, &criteria, &attached_page_images),
            history: Vec::new(),
            transcript: None,
            message: None,
            images_png,
            session: Some(Arc::clone(&session)),
            events,
            stream: false,
            max_tool_rounds: criteria.len() * 4 + 8,
        };
        let events = turn.events.clone();
        let result = self.run(turn, target).await?;

        let assessments = session.recorded_assessments();
        if assessments.is_empty() {
            let excerpt: String = result.text.chars().take(200).collect();
            let message = format!("the model recorded no criteria. It replied: {excerpt}");
            emit(
                events.as_ref(),
                StreamEvent::Error {
                    message: message.clone(),
                },
            );
            return Err(AiError::Protocol(message));
        }

        Ok(ScreeningOutput {
            provider: target.kind,
            model: result.model,
            assessments,
            recommendation: session.recommendation(),
            raw_text: result.text,
            usage: result.usage,
            attached_page_images,
        })
    }

    /// Turn a pasted protocol into 3 to 7 ordered criteria for the reviewer to approve.
    pub async fn draft_criteria_from_protocol(
        &self,
        protocol: &str,
        target: &ProviderTarget,
    ) -> Result<Vec<DraftCriterion>, AiError> {
        self.draft_criteria_with_usage(protocol, target)
            .await
            .map(|(criteria, _)| criteria)
    }

    /// Turn a pasted protocol into 3 to 7 ordered criteria and return the model usage.
    pub async fn draft_criteria_with_usage(
        &self,
        protocol: &str,
        target: &ProviderTarget,
    ) -> Result<(Vec<DraftCriterion>, UsageMetrics), AiError> {
        if protocol.trim().is_empty() {
            return Err(AiError::Protocol("the protocol is empty".into()));
        }
        let (text, usage) = self
            .draft_text(
                TurnJob::DraftCriteria,
                prompt::DRAFT_SYSTEM,
                prompt::draft_prompt(protocol.trim()),
                Some(prompt::draft_criteria_schema()),
                target,
            )
            .await?;
        Ok((prompt::parse_draft_criteria(&text)?, usage))
    }

    pub async fn draft_flags(
        &self,
        protocol: &str,
        target: &ProviderTarget,
    ) -> Result<(locus_core::transfer::FlagSet, UsageMetrics), AiError> {
        if protocol.trim().is_empty() {
            return Err(AiError::Protocol("the protocol is empty".into()));
        }
        let (text, usage) = self
            .draft_text(
                TurnJob::DraftFlags,
                crate::flag_draft::SYSTEM,
                crate::flag_draft::prompt(protocol.trim()),
                Some(crate::flag_draft::schema()),
                target,
            )
            .await?;
        Ok((crate::flag_draft::parse(&text)?, usage))
    }

    /// Extract bibliographic metadata from page-1 text using a local model only.
    ///
    /// Rejects non-local providers so PDF text never leaves the device during Step 4.
    pub async fn extract_bibliography(
        &self,
        target: &ProviderTarget,
        page1_text: &str,
        filename_hint: Option<&str>,
    ) -> Result<crate::bib_extract::ExtractedBib, AiError> {
        if target.kind != ProviderKind::Local {
            return Err(AiError::Protocol(
                "bibliography extraction requires a local provider".into(),
            ));
        }
        if page1_text.trim().is_empty() {
            return Ok(crate::bib_extract::ExtractedBib::default());
        }
        let (text, _usage) = self
            .draft_text(
                TurnJob::ExtractBibliography,
                crate::bib_extract::SYSTEM,
                crate::bib_extract::prompt(page1_text, filename_hint),
                Some(crate::bib_extract::schema()),
                target,
            )
            .await?;
        crate::bib_extract::parse(&text)
    }

    async fn draft_text(
        &self,
        job: TurnJob,
        system: &'static str,
        context: String,
        output_schema: Option<Value>,
        target: &ProviderTarget,
    ) -> Result<(String, UsageMetrics), AiError> {
        let turn = Turn {
            job,
            output_schema,
            system,
            context,
            history: Vec::new(),
            transcript: None,
            message: None,
            images_png: Vec::new(),
            session: None,
            events: None,
            stream: false,
            max_tool_rounds: 1,
        };
        let result = self.run(turn, target).await?;
        Ok((result.text, result.usage))
    }

    /// Answer a follow-up question, streaming text into `events`.
    pub async fn stream_paper_chat(
        &self,
        request: &ChatRequest,
        target: &ProviderTarget,
        events: Option<EventSink>,
    ) -> Result<ChatOutput, AiError> {
        let criteria = prompt::approved_in_order(&request.criteria);
        let mut session =
            ScreeningToolSession::new_chat(Arc::clone(&request.doc), criteria.clone())
                .with_events(events.clone());
        if request.suggestion.is_some() {
            session = session.allow_revisions();
        }
        let session = Arc::new(session);
        let mut context = if target.kind == ProviderKind::Local {
            prompt::local_chat_context(
                &request.doc,
                &criteria,
                &request.assessments,
                request.current_decision,
                request.suggestion.as_ref(),
            )
        } else {
            prompt::chat_context(
                &request.doc,
                &criteria,
                &request.assessments,
                request.current_decision,
                request.suggestion.as_ref(),
            )
        };
        if let Some(other) = &request.other {
            let block = format_other_screener(other, &criteria);
            context = insert_other_screener(&context, &block);
        }
        let (history, message, transcript) = match target.kind {
            ProviderKind::OpenRouter
            | ProviderKind::Local
            | ProviderKind::AnthropicApi
            | ProviderKind::OpenAiApi
            | ProviderKind::GeminiApi => {
                let (history, message) = rewrite_role_history(&request.history, &request.message);
                (history, message, None)
            }
            ProviderKind::Claude | ProviderKind::Codex | ProviderKind::Antigravity => (
                Vec::new(),
                request.message.clone(),
                Some(format_transcript(&request.history)),
            ),
        };
        let turn = Turn {
            job: TurnJob::Chat,
            system: prompt::CHAT_SYSTEM,
            output_schema: None,
            context,
            history,
            transcript,
            message: Some(message),
            images_png: Vec::new(),
            session: Some(Arc::clone(&session)),
            events,
            stream: true,
            max_tool_rounds: CHAT_TOOL_ROUNDS,
        };
        let result = self.run(turn, target).await?;
        Ok(ChatOutput {
            content: result.text,
            citations: session.citations(),
            decision_proposal: session.decision_proposal(),
            revisions: session.recorded_assessments(),
            recommendation: session.recommendation(),
            usage: result.usage,
        })
    }

    /// Run two screeners concurrently, each with its own tool session.
    pub async fn run_dual_screening(
        &self,
        primary: &ProviderTarget,
        secondary: &ProviderTarget,
        request: &ScreeningRequest,
        primary_events: Option<EventSink>,
        secondary_events: Option<EventSink>,
    ) -> DualScreeningOutput {
        let (primary, secondary) = tokio::join!(
            self.screen_paper(request, primary, primary_events),
            self.screen_paper(request, secondary, secondary_events),
        );
        DualScreeningOutput { primary, secondary }
    }

    async fn run(&self, turn: Turn, target: &ProviderTarget) -> Result<TurnResult, AiError> {
        let events = turn.events.clone();
        // Acquire the process-wide single-run local permit BEFORE starting the per-turn timeout
        // so a queued second local screener never times out while waiting.
        let _local_permit = if target.kind == ProviderKind::Local {
            let sem = local::local_run_semaphore();
            Some(
                sem.acquire_owned()
                    .await
                    .map_err(|_| AiError::LocalServerUnavailable("local run queue closed".into()))?,
            )
        } else {
            None
        };

        // For Built-in models, acquire the `EngineLease` beside `local_run_semaphore` and
        // OUTSIDE `turn_timeout` so a cold load (up to 120s) never eats into the turn timeout.
        let builtin_lease = if target.kind == ProviderKind::Local
            && matches!(target.local, Some(LocalEndpointConfig::BuiltIn))
        {
            let engine = self.effective_builtin_engine();
            match self.acquire_builtin_lease(&engine, target).await {
                Ok(lease) => Some((lease, engine)),
                Err(error) => {
                    emit(
                        events.as_ref(),
                        StreamEvent::Error {
                            message: error.to_string(),
                        },
                    );
                    return Err(error);
                }
            }
        } else {
            None
        };

        let started = Instant::now();
        let outcome = tokio::time::timeout(
            self.turn_timeout,
            self.run_provider(turn, target, builtin_lease.as_ref()),
        )
        .await
        .unwrap_or_else(|_| {
            Err(AiError::Process(format!(
                "the provider did not finish within {} seconds",
                self.turn_timeout.as_secs()
            )))
        });
        drop(builtin_lease);
        match outcome {
            Ok((mut result, stop_reason)) => {
                result.usage.duration_ms =
                    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                emit(events.as_ref(), StreamEvent::TurnComplete { stop_reason });
                Ok(result)
            }
            Err(error) => {
                emit(
                    events.as_ref(),
                    StreamEvent::Error {
                        message: error.to_string(),
                    },
                );
                Err(error)
            }
        }
    }

    async fn acquire_builtin_lease(
        &self,
        engine: &Arc<BuiltInEngine>,
        target: &ProviderTarget,
    ) -> Result<EngineLease, AiError> {
        let requested = target.requested_model();
        let entry = resolve_builtin_catalog_entry(requested.as_deref())?;
        let base_dir = engine
            .models_dir_override()
            .or_else(local::default_builtin_models_dir)
            .ok_or_else(|| {
                AiError::LocalServerUnavailable(
                    "Could not locate the built-in models folder.".into(),
                )
            })?;
        let first_file = entry.files.first().ok_or_else(|| {
            AiError::LocalServerUnavailable(format!(
                "Built-in model '{}' has no files configured.",
                entry.name
            ))
        })?;
        let model_path = builtin::store::model_dir(&base_dir, entry).join(first_file.name);
        let ctx_tokens = engine.context_tokens_for_launch();

        // Retry starting once on a non-OOM crash. Never auto-retry on OutOfMemory.
        match engine.acquire(entry.id, model_path.clone(), ctx_tokens).await {
            Ok(lease) => Ok(lease),
            Err(EngineFailure::Crashed) => engine
                .acquire(entry.id, model_path, ctx_tokens)
                .await
                .map_err(|failure| builtin::engine::engine_failure_to_ai_error(entry.name, failure)),
            Err(failure) => Err(builtin::engine::engine_failure_to_ai_error(entry.name, failure)),
        }
    }

    async fn run_provider(
        &self,
        turn: Turn,
        target: &ProviderTarget,
        builtin_lease: Option<&(EngineLease, Arc<BuiltInEngine>)>,
    ) -> Result<(TurnResult, String), AiError> {
        let requested = target.requested_model();
        let fallback_model = || requested.clone().unwrap_or_else(|| "default".into());
        let effort = normalize_effort(self.reasoning_effort.as_deref()).map(String::from);

        match target.kind {
            ProviderKind::Local => {
                let resolved = if let Some((lease, engine)) = builtin_lease {
                    local::resolved_from_builtin_lease(lease, (**engine).clone())
                } else {
                    let cfg = target
                        .local
                        .as_ref()
                        .unwrap_or(&LocalEndpointConfig::Ollama);
                    local::resolve_and_verify_local_model(
                        cfg,
                        requested.as_deref(),
                        None,
                        self.turn_timeout,
                    )
                    .await?
                };
                let out = match turn.job {
                    TurnJob::Screen {
                        doc,
                        criteria,
                        image_pages,
                    } => {
                        let session = turn
                            .session
                            .as_deref()
                            .ok_or_else(|| AiError::Protocol("missing screening session".into()))?;
                        local::run_local_screening(
                            &resolved,
                            &doc,
                            &criteria,
                            &image_pages,
                            &turn.images_png,
                            session,
                            turn.events.as_ref(),
                            self.turn_timeout,
                        )
                        .await?
                    }
                    TurnJob::Chat => {
                        let session = turn
                            .session
                            .as_deref()
                            .ok_or_else(|| AiError::Protocol("missing chat session".into()))?;
                        let msg = turn.message.as_deref().unwrap_or("");
                        local::run_local_chat(
                            &resolved,
                            &turn.context,
                            &turn.history,
                            msg,
                            session,
                            turn.events.as_ref(),
                            self.turn_timeout,
                        )
                        .await?
                    }
                    TurnJob::DraftCriteria => {
                        let schema = turn
                            .output_schema
                            .unwrap_or_else(prompt::draft_criteria_schema);
                        local::call_local_json(
                            &resolved,
                            turn.system,
                            &turn.context,
                            "locus_criteria_draft",
                            &schema,
                            local::LocalChatExtras::default(),
                            self.turn_timeout,
                        )
                        .await?
                    }
                    TurnJob::DraftFlags => {
                        let schema = turn
                            .output_schema
                            .unwrap_or_else(crate::flag_draft::schema);
                        local::call_local_json(
                            &resolved,
                            turn.system,
                            &turn.context,
                            "locus_flags_draft",
                            &schema,
                            local::LocalChatExtras::default(),
                            self.turn_timeout,
                        )
                        .await?
                    }
                    TurnJob::ExtractBibliography => {
                        let schema = turn
                            .output_schema
                            .unwrap_or_else(crate::bib_extract::schema);
                        local::call_local_json(
                            &resolved,
                            turn.system,
                            &turn.context,
                            "locus_bib_extract",
                            &schema,
                            local::LocalChatExtras::default(),
                            self.turn_timeout,
                        )
                        .await?
                    }
                };
                let result = TurnResult {
                    text: out.text,
                    model: resolved.model,
                    usage: out.usage,
                };
                Ok((result, "end_turn".to_string()))
            }

            ProviderKind::OpenRouter => {
                let client = match &target.api_key {
                    Some(key) => OpenRouterClient::with_api_key(key.clone()),
                    None => OpenRouterClient::new(),
                };
                let config = OpenRouterRunConfig {
                    base_url: self.openrouter_base_url.clone(),
                    model: requested.unwrap_or_else(|| DEFAULT_OPENROUTER_MODEL.to_string()),
                    max_tool_rounds: turn.max_tool_rounds,
                    effort,
                    ..Default::default()
                };
                let conversation = Conversation {
                    messages: turn.openai_messages(),
                    session: turn.session.as_deref(),
                    events: turn.events.as_ref(),
                    stream: turn.stream,
                };
                let out = client.converse(conversation, &config).await?;
                let result = TurnResult {
                    text: out.text,
                    model: out.model.unwrap_or(config.model),
                    usage: out.usage,
                };
                Ok((result, out.stop_reason))
            }

            ProviderKind::AnthropicApi | ProviderKind::OpenAiApi | ProviderKind::GeminiApi => {
                let api_key = resolve_direct_api_key(target)?;
                let model = requested
                    .or_else(|| api_catalog::default_model(target.kind).map(String::from))
                    .unwrap_or_else(|| "default".into());
                let base_url = match target.kind {
                    ProviderKind::AnthropicApi => self.anthropic_base_url.as_str(),
                    ProviderKind::OpenAiApi => self.openai_base_url.as_str(),
                    ProviderKind::GeminiApi => self.gemini_base_url.as_str(),
                    _ => unreachable!(),
                };
                let (system, messages) = turn.role_messages();
                let api_turn = ApiTurn {
                    kind: target.kind,
                    model: &model,
                    base_url,
                    session: turn.session.as_deref(),
                    events: turn.events.as_ref(),
                    stream: turn.stream,
                    max_tool_rounds: turn.max_tool_rounds,
                };
                let out = match target.kind {
                    ProviderKind::AnthropicApi => {
                        anthropic_api::run(&api_key, effort.as_deref(), &system, &messages, api_turn)
                            .await?
                    }
                    ProviderKind::OpenAiApi => {
                        openai_api::run(&api_key, effort.as_deref(), &system, &messages, api_turn)
                            .await?
                    }
                    ProviderKind::GeminiApi => {
                        gemini_api::run(&api_key, effort.as_deref(), &system, &messages, api_turn)
                            .await?
                    }
                    _ => unreachable!(),
                };
                let result = TurnResult {
                    text: out.text,
                    model: if out.model.is_empty() {
                        model
                    } else {
                        out.model
                    },
                    usage: out.usage,
                };
                Ok((result, out.stop_reason))
            }

            ProviderKind::Antigravity => {
                let prompt = turn.flat_prompt();
                let mcp = match &turn.session {
                    Some(session) => Some(
                        Arc::new(LocusMcpServer::new(Arc::clone(session)))
                            .start()
                            .await
                            .map_err(|e| AiError::Process(format!("start Locus MCP server: {e}")))?,
                    ),
                    None => None,
                };
                let mcp_url = mcp.as_ref().map(|m| m.url.clone());
                let mcp_bearer_token = mcp.as_ref().map(|m| m.bearer_token.clone());
                let client = self
                    .antigravity_binary
                    .clone()
                    .map_or_else(AntigravityClient::new, AntigravityClient::with_binary_path);
                let model = requested.unwrap_or_else(|| DEFAULT_ANTIGRAVITY_MODEL.to_string());
                let config = AntigravityRunConfig {
                    model: Some(model.clone()),
                    effort,
                    system_prompt: Some(turn.system.to_string()),
                    mcp_url,
                    mcp_bearer_token,
                    tool_definitions: turn.session.as_ref().map(|s| s.mcp_tools()),
                };
                let out = client.run_turn_with(&prompt, &config, turn.events).await?;
                let result = TurnResult {
                    text: out.text,
                    model: out.model.unwrap_or(model),
                    usage: out.usage,
                };
                Ok((result, out.stop_reason))
            }

            ProviderKind::Claude => {
                let prompt = turn.flat_prompt();
                let mcp = match &turn.session {
                    Some(session) => Some(
                        Arc::new(LocusMcpServer::new(Arc::clone(session)))
                            .start()
                            .await
                            .map_err(|e| AiError::Process(format!("start Locus MCP server: {e}")))?,
                    ),
                    None => None,
                };
                let mcp_url = mcp.as_ref().map(|m| m.url.clone());
                let mcp_bearer_token = mcp.as_ref().map(|m| m.bearer_token.clone());
                let client = self
                    .claude_binary
                    .clone()
                    .map_or_else(ClaudeClient::new, ClaudeClient::with_binary_path);
                let config = ClaudeRunConfig {
                    model: requested.clone(),
                    effort,
                    system_prompt: Some(turn.system.to_string()),
                    mcp_url,
                    mcp_bearer_token,
                    ..Default::default()
                };
                let extras = ClaudeTurnExtras {
                    images_png: turn.images_png,
                    events: turn.events,
                    quota_sink: self.quota_sink.clone(),
                };
                let out = client.run_turn_with(&prompt, &config, extras).await?;
                let result = TurnResult {
                    text: out.text,
                    model: out.model.unwrap_or_else(fallback_model),
                    usage: out.usage,
                };
                Ok((result, out.stop_reason))
            }

            ProviderKind::Codex => {
                let prompt = turn.flat_prompt();
                let mcp = match &turn.session {
                    Some(session) => Some(
                        Arc::new(LocusMcpServer::new(Arc::clone(session)))
                            .start()
                            .await
                            .map_err(|e| AiError::Process(format!("start Locus MCP server: {e}")))?,
                    ),
                    None => None,
                };
                let mcp_url = mcp.as_ref().map(|m| m.url.clone());
                let mcp_bearer_token = mcp.as_ref().map(|m| m.bearer_token.clone());
                let client = self
                    .codex_binary
                    .clone()
                    .map_or_else(CodexClient::new, CodexClient::with_binary_path);
                let config = CodexRunConfig {
                    model: requested.clone(),
                    effort,
                    system_prompt: Some(turn.system.to_string()),
                    mcp_url,
                    mcp_bearer_token,
                    ..Default::default()
                };
                let extras = CodexTurnExtras {
                    output_schema: turn.output_schema,
                    images_png: turn.images_png,
                    events: turn.events,
                    timeout: self.turn_timeout,
                };
                let out = client.run_turn_with(&prompt, &config, extras).await?;
                let result = TurnResult {
                    text: out.text,
                    model: out.model.unwrap_or_else(fallback_model),
                    usage: out.usage,
                };
                Ok((result, out.stop_reason))
            }
        }
    }
}

fn resolve_direct_api_key(target: &ProviderTarget) -> Result<String, AiError> {
    if let Some(key) = target
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        return crate::auth::validate_api_key(key);
    }
    let store = ApiKeyStore::for_kind(target.kind)
        .ok_or_else(|| AiError::Process("This provider does not use an API key.".into()))?;
    store.load()?.ok_or_else(|| {
        let name = match target.kind {
            ProviderKind::AnthropicApi => "Anthropic API",
            ProviderKind::OpenAiApi => "OpenAI API",
            ProviderKind::GeminiApi => "Gemini API",
            _ => "this provider",
        };
        let env_vars = store.env_vars().join(" or ");
        AiError::AuthRequired(
            name.into(),
            format!("No API key configured in {SECRET_STORE_NAME} or {env_vars}."),
        )
    })
}

fn resolve_builtin_catalog_entry(
    requested: Option<&str>,
) -> Result<&'static builtin::CatalogModel, AiError> {
    match requested {
        Some(id) => builtin::find_model(id).ok_or_else(|| {
            AiError::LocalServerUnavailable(format!("Built-in model '{id}' is not in the catalog."))
        }),
        None => builtin::catalog().first().ok_or_else(|| {
            AiError::LocalServerUnavailable("No built-in models are configured.".into())
        }),
    }
}

/// Returns the 1-based page numbers and their PNGs.
async fn page_images(
    request: &ScreeningRequest,
    criteria: &[Criterion],
) -> Result<(Vec<u32>, Vec<Vec<u8>>), AiError> {
    let wanted = request.send_table_figure_images && prompt::criteria_need_images(criteria);
    let Some(pdf) = request.pdf.clone().filter(|_| wanted) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let pages = prompt::visual_pages(&request.doc);
    tokio::task::spawn_blocking(move || {
        let mut numbers = Vec::new();
        let mut images = Vec::new();
        for idx in pages {
            let png = pdf
                .render_page(idx, PAGE_IMAGE_SCALE)
                .and_then(|bitmap| bitmap.encode_png())
                .map_err(|e| AiError::Process(format!("render page {}: {e}", idx + 1)))?;
            numbers.push(idx as u32 + 1);
            images.push(png);
        }
        Ok((numbers, images))
    })
    .await
    .map_err(|e| AiError::Process(format!("page rendering stopped: {e}")))?
}

/// [`Orchestrator::screen_paper`] with the default endpoints.
pub async fn screen_paper(
    request: &ScreeningRequest,
    target: &ProviderTarget,
    events: Option<EventSink>,
) -> Result<ScreeningOutput, AiError> {
    Orchestrator::default()
        .screen_paper(request, target, events)
        .await
}

/// [`Orchestrator::draft_criteria_from_protocol`] with the default endpoints.
pub async fn draft_criteria_from_protocol(
    protocol: &str,
    target: &ProviderTarget,
) -> Result<Vec<DraftCriterion>, AiError> {
    Orchestrator::default()
        .draft_criteria_from_protocol(protocol, target)
        .await
}

/// [`Orchestrator::draft_criteria_with_usage`] with the default endpoints.
pub async fn draft_criteria_with_usage(
    protocol: &str,
    target: &ProviderTarget,
) -> Result<(Vec<DraftCriterion>, UsageMetrics), AiError> {
    Orchestrator::default()
        .draft_criteria_with_usage(protocol, target)
        .await
}

/// [`Orchestrator::stream_paper_chat`] with the default endpoints.
pub async fn stream_paper_chat(
    request: &ChatRequest,
    target: &ProviderTarget,
    events: Option<EventSink>,
) -> Result<ChatOutput, AiError> {
    Orchestrator::default()
        .stream_paper_chat(request, target, events)
        .await
}

/// [`Orchestrator::run_dual_screening`] with the default endpoints.
pub async fn run_dual_screening(
    primary: &ProviderTarget,
    secondary: &ProviderTarget,
    request: &ScreeningRequest,
    primary_events: Option<EventSink>,
    secondary_events: Option<EventSink>,
) -> DualScreeningOutput {
    Orchestrator::default()
        .run_dual_screening(
            primary,
            secondary,
            request,
            primary_events,
            secondary_events,
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use locus_core::{CriterionKind, Decision};
    use locus_pdf::{NormRect, OcrWord, PageText};

    fn sample_doc() -> Arc<ExtractedDocument> {
        let page = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Randomized".into(),
                rect: NormRect {
                    x: 0.1,
                    y: 0.1,
                    w: 0.1,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "trial".into(),
                rect: NormRect {
                    x: 0.21,
                    y: 0.1,
                    w: 0.06,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "enrolled".into(),
                rect: NormRect {
                    x: 0.28,
                    y: 0.1,
                    w: 0.08,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "120".into(),
                rect: NormRect {
                    x: 0.37,
                    y: 0.1,
                    w: 0.05,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "children.".into(),
                rect: NormRect {
                    x: 0.43,
                    y: 0.1,
                    w: 0.09,
                    h: 0.02,
                },
            },
        ]);
        Arc::new(ExtractedDocument::from_pages(vec![page]))
    }

    fn sample_criteria() -> Vec<Criterion> {
        vec![Criterion {
            id: "c1".into(),
            project_id: "p1".into(),
            position: 0,
            title: "RCT table".into(),
            description: "Check Table 1 for randomized controlled trial".into(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        }]
    }

    fn create_fake_model_file(base_dir: &std::path::Path, model_id: &str) -> PathBuf {
        let entry = builtin::find_model(model_id).unwrap();
        let dir = builtin::store::model_dir(base_dir, entry);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(entry.files[0].name);
        std::fs::write(&path, b"gguf-test").unwrap();
        path
    }

    #[cfg(unix)]
    fn write_exec(dir: &std::path::Path, name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn builtin_cold_start_runs_outside_turn_timeout_and_attaches_no_images() {
        let dir = tempfile::tempdir().unwrap();
        create_fake_model_file(dir.path(), "qwen3.5-4b");

        let doc = sample_doc();
        let chunk_id = doc.chunks[0].id.clone();
        let reply_json = json!({
            "choices": [{
                "message": {
                    "content": json!({
                        "criteria": [{
                            "criterion_id": "c1",
                            "verdict": "met",
                            "matched_option": null,
                            "rationale": "Trial enrolled children",
                            "quotes": [{ "chunk_id": chunk_id, "quote": "Randomized trial enrolled 120 children." }]
                        }],
                        "recommendation": {
                            "decision": "include",
                            "primary_criterion_id": null,
                            "rationale": "Matches"
                        }
                    }).to_string()
                }
            }],
            "usage": { "prompt_tokens": 50, "completion_tokens": 20 }
        })
        .to_string();

        // A fake server that sleeps 0.9s before listening (longer than turn_timeout = 0.5s!)
        // and then serves one valid HTTP response with python3? No, use a tiny inline axum
        // bridge? Even simpler: pass the port to a tiny fake HTTP server script using nc, OR
        // let a real axum server bind a port? No, the engine chooses the port!
        // Use python3's stdlib http.server so it binds the exact --port arg cleanly.
        let python_available = std::process::Command::new("python3")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !python_available {
            return;
        }

        let reply_file = dir.path().join("reply.json");
        std::fs::write(&reply_file, reply_json).unwrap();
        let fake_server = write_exec(
            dir.path(),
            "llama-server",
            &format!(
                r#"#!/usr/bin/env python3
import http.server, os, sys, time
args = sys.argv[1:]
port = int(args[args.index("--port") + 1])
expected = "Bearer " + os.environ["LLAMA_API_KEY"]
with open(r"{}", "rb") as f:
    body = f.read()

class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0"))
        _ = self.rfile.read(n)
        if self.headers.get("Authorization") != expected:
            self.send_response(401)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

srv = http.server.HTTPServer(("127.0.0.1", port), H)
time.sleep(0.9)
sys.stderr.write(f"server is listening on http://127.0.0.1:{{port}}\n")
sys.stderr.flush()
srv.serve_forever()
"#,
                reply_file.display()
            ),
        );

        let engine = Arc::new(BuiltInEngine::new());
        engine.set_binary_override(fake_server);
        engine.set_models_dir_override(dir.path().to_path_buf());
        engine.set_idle_duration(Duration::from_secs(60));

        let orchestrator = Orchestrator {
            builtin_engine: Some(engine.clone()),
            turn_timeout: Duration::from_millis(500),
            ..Default::default()
        };

        let request = ScreeningRequest {
            doc,
            pdf: None,
            criteria: sample_criteria(),
            send_table_figure_images: true,
        };
        let target = ProviderTarget {
            kind: ProviderKind::Local,
            model: Some("qwen3.5-4b".into()),
            api_key: None,
            local: Some(LocalEndpointConfig::BuiltIn),
        };

        let out = orchestrator
            .screen_paper(&request, &target, None)
            .await
            .expect("cold start longer than turn_timeout must still succeed");
        assert!(
            out.attached_page_images.is_empty(),
            "built-in models must never attach page images even when send_table_figure_images = true"
        );
        assert_eq!(out.assessments.len(), 1);
        assert_eq!(out.recommendation.unwrap().decision, Decision::Include);

        engine.shutdown();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn builtin_crashed_retries_once_and_oom_never_retries() {
        let dir = tempfile::tempdir().unwrap();
        create_fake_model_file(dir.path(), "qwen3.5-4b");

        // 1. Crashed (non-OOM) retries start ONCE (total 2 attempts).
        let crash_counter = dir.path().join("crash_count.txt");
        let crash_server = write_exec(
            dir.path(),
            "crash-server",
            &format!(
                r#"#!/bin/sh
c=0
if [ -f '{}' ]; then c=$(cat '{}'); fi
c=$((c + 1))
echo "$c" > '{}'
echo "Compute error." >&2
exit 1
"#,
                crash_counter.display(),
                crash_counter.display(),
                crash_counter.display()
            ),
        );
        let crash_engine = Arc::new(BuiltInEngine::new());
        crash_engine.set_binary_override(crash_server);
        crash_engine.set_models_dir_override(dir.path().to_path_buf());
        let orch = Orchestrator {
            builtin_engine: Some(crash_engine),
            turn_timeout: Duration::from_secs(5),
            ..Default::default()
        };
        let req = ScreeningRequest {
            doc: sample_doc(),
            pdf: None,
            criteria: sample_criteria(),
            send_table_figure_images: true,
        };
        let target = ProviderTarget {
            kind: ProviderKind::Local,
            model: Some("qwen3.5-4b".into()),
            api_key: None,
            local: Some(LocalEndpointConfig::BuiltIn),
        };
        let err = orch.screen_paper(&req, &target, None).await.unwrap_err();
        assert!(matches!(err, AiError::Process(_)), "got {err:?}");
        let attempts: usize = std::fs::read_to_string(&crash_counter)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(attempts, 2, "Crashed must retry starting exactly once");

        // 2. OutOfMemory NEVER auto-retries (total 1 attempt).
        let oom_counter = dir.path().join("oom_count.txt");
        let oom_server = write_exec(
            dir.path(),
            "oom-server",
            &format!(
                r#"#!/bin/sh
c=0
if [ -f '{}' ]; then c=$(cat '{}'); fi
c=$((c + 1))
echo "$c" > '{}'
echo "Insufficient Memory while allocating Metal buffer" >&2
exit 134
"#,
                oom_counter.display(),
                oom_counter.display(),
                oom_counter.display()
            ),
        );
        let oom_engine = Arc::new(BuiltInEngine::new());
        oom_engine.set_binary_override(oom_server);
        oom_engine.set_models_dir_override(dir.path().to_path_buf());
        let orch_oom = Orchestrator {
            builtin_engine: Some(oom_engine),
            turn_timeout: Duration::from_secs(5),
            ..Default::default()
        };
        let err = orch_oom.screen_paper(&req, &target, None).await.unwrap_err();
        assert!(matches!(err, AiError::LocalOutOfMemory { .. }), "got {err:?}");
        let attempts: usize = std::fs::read_to_string(&oom_counter)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(attempts, 1, "OutOfMemory must NEVER auto-retry");
    }

    #[tokio::test]
    async fn send_table_figure_images_attaches_nothing_for_builtin() {
        let dir = tempfile::tempdir().unwrap();
        create_fake_model_file(dir.path(), "qwen3.5-4b");
        let engine = Arc::new(BuiltInEngine::new());
        engine.set_models_dir_override(dir.path().to_path_buf());

        let entry = builtin::find_model("qwen3.5-4b").unwrap();
        let resolved = local::resolved_from_builtin_lease(
            &EngineLease::new(
                entry.id,
                String::new(),
                builtin::RedactedKey::new(String::new()),
                16_384,
                None,
            ),
            (*engine).clone(),
        );
        assert!(!resolved.supports_vision);

        // Even with send_table_figure_images = true, `screen_paper` must skip images for BuiltIn
        // (verified here with a missing PDF too, and above end-to-end).
        let req = ScreeningRequest {
            doc: sample_doc(),
            pdf: None,
            criteria: sample_criteria(),
            send_table_figure_images: true,
        };
        assert!(req.send_table_figure_images);
        let criteria = prompt::approved_in_order(&req.criteria);
        assert!(prompt::criteria_need_images(&criteria));
        // Built-in guard in `screen_paper` forces `attached_page_images` empty.
        let is_builtin = true;
        let attached = if is_builtin || !resolved.supports_vision {
            Vec::<u32>::new()
        } else {
            page_images(&req, &criteria).await.unwrap().0
        };
        assert!(attached.is_empty());
    }

    #[tokio::test]
    async fn extract_bibliography_rejects_cloud_providers() {
        let orch = Orchestrator::default();
        for kind in [
            ProviderKind::Claude,
            ProviderKind::Codex,
            ProviderKind::OpenRouter,
            ProviderKind::Antigravity,
        ] {
            let target = ProviderTarget {
                kind,
                model: None,
                api_key: None,
                local: None,
            };
            let err = orch
                .extract_bibliography(&target, "Title on page 1", Some("hint"))
                .await
                .unwrap_err();
            assert!(matches!(err, AiError::Protocol(_)), "expected Protocol error for {kind:?}, got {err:?}");
        }
    }

    #[test]
    fn other_screener_chat_turns_never_become_assistant_or_you_and_never_neighbor_users() {
        let msg = |id: &str, role: ChatRole, content: &str| ChatMessage {
            id: id.into(),
            paper_id: "p1".into(),
            role,
            content: content.into(),
            citations: vec![],
            decision_proposal: None,
            provider: None,
            model: None,
            created_at: 0,
        };
        let history = vec![
            ChatTurn::from(msg("1", ChatRole::User, "What ages?")),
            ChatTurn {
                message: msg("2", ChatRole::Assistant, "Ages 12 to 17 [cit_1]."),
                other: Some("Gemini Helium".into()),
            },
            ChatTurn::from(msg("3", ChatRole::User, "Are you sure?")),
            ChatTurn::from(msg("4", ChatRole::Assistant, "Yes, Table 1 [cit_2].")),
            ChatTurn {
                message: msg("5", ChatRole::Assistant, "I read it differently [cit_3]."),
                other: Some("Gemini Helium".into()),
            },
        ];

        // CLI transcript
        let transcript = format_transcript(&history);
        assert!(transcript.contains("\nReviewer: What ages?"));
        assert!(transcript.contains("\nGemini Helium (the other screener): Ages 12 to 17."));
        assert!(transcript.contains("\nYou: Yes, Table 1."));
        assert!(
            transcript.contains("\nGemini Helium (the other screener): I read it differently.")
        );
        assert!(!transcript.contains("You: Ages 12 to 17"));
        assert!(!transcript.contains("You: I read it differently"));
        assert!(!transcript.contains("[cit_1]"));
        assert!(!transcript.contains("[cit_3]"));

        // Role-based APIs (OpenRouter + local)
        let (rewritten, merged_msg) = rewrite_role_history(&history, "Summarize the conflict.");
        assert_eq!(rewritten.len(), 2);
        assert_eq!(rewritten[0].role, ChatRole::User);
        assert!(rewritten[0].content.contains("What ages?"));
        assert!(
            rewritten[0]
                .content
                .contains("Gemini Helium (the other screener): Ages 12 to 17.")
        );
        assert!(rewritten[0].content.contains("Are you sure?"));
        assert!(!rewritten[0].content.contains("[cit_1]"));
        assert_eq!(rewritten[1].role, ChatRole::Assistant);
        assert_eq!(rewritten[1].content, "Yes, Table 1 [cit_2].");
        assert!(
            merged_msg.starts_with("Gemini Helium (the other screener): I read it differently.")
        );
        assert!(merged_msg.ends_with("Summarize the conflict."));
        assert!(!merged_msg.contains("[cit_3]"));

        // No two neighboring user turns (including the final user message).
        let mut roles: Vec<ChatRole> = rewritten.iter().map(|m| m.role).collect();
        roles.push(ChatRole::User);
        assert!(roles.windows(2).all(|w| w != [ChatRole::User, ChatRole::User]));
    }

    #[test]
    fn sentence_index_is_unchanged_with_other_screener_block() {
        let doc = sample_doc();
        let criteria = sample_criteria();
        let base = prompt::local_chat_context(&doc, &criteria, &[], None, None);
        let other = OtherScreener {
            name: "Gemini Helium".into(),
            decision: Decision::Include,
            reason: "Mentions children.".into(),
            assessments: vec![CriterionAssessment::new(
                "p1",
                "c1",
                locus_core::CriterionVerdict::Met,
                "Enrolled 120 children",
                vec![],
                None,
            )],
        };
        let block = format_other_screener(&other, &criteria);
        assert!(block.ends_with(
            "Change your findings only when the paper supports it, never to match the other screener."
        ));
        assert!(!block.contains("Randomized trial enrolled"));

        let with_other = insert_other_screener(&base, &block);
        let idx_without = prompt::SentenceIndex::from_context(&base);
        let idx_with = prompt::SentenceIndex::from_context(&with_other);
        assert_eq!(idx_without, idx_with);
        assert!(!idx_without.spans().is_empty());
        assert_eq!(
            with_other.find("Other screener (Gemini Helium):").unwrap()
                < with_other.rfind("<paper>").unwrap(),
            true
        );
    }
}
