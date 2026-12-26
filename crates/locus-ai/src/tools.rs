//! Single Rust definition and execution engine for Locus screening tools:
//! - `cite(chunk_id, quote)`
//! - `record_criterion(criterion_id, verdict, citations, note)`
//! - `recommend_decision(decision, reason, criterion_id)`
//! - `propose_decision_change(suggested_decision, reason, primary_criterion_id)` (follow-up chat)
//!
//! Exposed identically over the local MCP server (Claude / Codex) and as OpenAI-compatible
//! function-calling tool schemas (OpenRouter).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use locus_core::{
    Criterion, CriterionKind, CriterionVerdict, Decision, DecisionChangeProposal, ProposalStatus,
    VerifiedCitation,
};
use locus_pdf::{ExtractedDocument, VerifiedQuote, normalize_for_matching};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{EventSink, StreamEvent, emit};

/// Maximum failed verification retries before marking a criterion unverified rather than rejecting.
pub const MAX_VERIFICATION_RETRIES: u32 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedAssessment {
    pub criterion_id: String,
    pub verdict: CriterionVerdict,
    #[serde(default)]
    pub matched_option: Option<String>,
    pub note: String,
    pub citations: Vec<VerifiedCitation>,
    pub verified: bool,
    pub unverified_reason: Option<String>,
    /// Always `!verified`.
    #[serde(default)]
    pub unverified: bool,
    /// Always equal to `unverified_reason`.
    #[serde(default)]
    pub verification_note: Option<String>,
}

impl RecordedAssessment {
    fn new(
        criterion_id: String,
        verdict: CriterionVerdict,
        matched_option: Option<String>,
        note: &str,
        citations: Vec<VerifiedCitation>,
        problem: Option<String>,
    ) -> Self {
        Self {
            criterion_id,
            verdict,
            matched_option,
            note: note.trim().to_string(),
            citations,
            verified: problem.is_none(),
            unverified: problem.is_some(),
            unverified_reason: problem.clone(),
            verification_note: problem,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreeningRecommendation {
    pub decision: Decision,
    pub reason: String,
    pub criterion_id: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ToolCallOutcome {
    pub ok: bool,
    pub text: String,
    pub structured: Value,
}

impl ToolCallOutcome {
    fn ok(text: impl Into<String>, structured: Value) -> Self {
        Self {
            ok: true,
            text: text.into(),
            structured,
        }
    }

    fn err(text: impl Into<String>, structured: Value) -> Self {
        Self {
            ok: false,
            text: text.into(),
            structured,
        }
    }
}

/// Which job a session serves. Each mode exposes only its own tools.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum SessionMode {
    Screening,
    Chat,
    /// Chat about a paper that has been screened, so that screening can be revised.
    ScreenedChat,
}

struct ToolSpec {
    name: &'static str,
    description: &'static str,
    schema: fn() -> Value,
}

const CITE: ToolSpec = ToolSpec {
    name: "cite",
    description: "Verify and register a verbatim quote from a specific paper chunk. Returns a citation_id if verified, or rejects with a reason so you can retry.",
    schema: ScreeningToolSession::cite_schema,
};

const RECORD_CRITERION: ToolSpec = ToolSpec {
    name: "record_criterion",
    description: "Record the screening verdict for one protocol criterion with supporting citations and a concise note.",
    schema: ScreeningToolSession::record_criterion_schema,
};

const RECOMMEND_DECISION: ToolSpec = ToolSpec {
    name: "recommend_decision",
    description: "Record the overall screening recommendation (include, exclude, or unsure). Rejected until every protocol criterion has been recorded via record_criterion.",
    schema: ScreeningToolSession::recommend_decision_schema,
};

const PROPOSE_DECISION_CHANGE: ToolSpec = ToolSpec {
    name: "propose_decision_change",
    description: "Suggest that the human reviewer change their decision. This only creates a pending proposal; the reviewer accepts or ignores it.",
    schema: ScreeningToolSession::propose_decision_change_schema,
};

const REVISE_CRITERION: ToolSpec = ToolSpec {
    name: "record_criterion",
    description: "Replace your earlier assessment of one criterion after the discussion showed it was wrong or poorly evidenced. Every quote must verify, or nothing changes.",
    schema: ScreeningToolSession::record_criterion_schema,
};

const REVISE_DECISION: ToolSpec = ToolSpec {
    name: "recommend_decision",
    description: "After recording a criterion with verified evidence, replace your own screening suggestion. This never changes the reviewer's decision.",
    schema: ScreeningToolSession::recommend_decision_schema,
};

impl SessionMode {
    fn tools(self) -> &'static [ToolSpec] {
        match self {
            Self::Screening => &[CITE, RECORD_CRITERION, RECOMMEND_DECISION],
            Self::Chat => &[CITE, PROPOSE_DECISION_CHANGE],
            Self::ScreenedChat => &[
                CITE,
                REVISE_CRITERION,
                REVISE_DECISION,
                PROPOSE_DECISION_CHANGE,
            ],
        }
    }

    fn mcp_definitions(self) -> Value {
        self.tools()
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": (tool.schema)(),
                    "annotations": {
                        "readOnlyHint": true,
                        "destructiveHint": false,
                        "idempotentHint": true,
                        "openWorldHint": false
                    }
                })
            })
            .collect()
    }

    fn openai_definitions(self) -> Value {
        self.tools()
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": (tool.schema)()
                    }
                })
            })
            .collect()
    }
}

#[derive(Default)]
struct SessionState {
    citations: Vec<VerifiedCitation>,
    failed_cite_attempts: u32,
    /// Last `cite` rejection since a criterion was last recorded.
    open_cite_rejection: Option<String>,
    failed_criterion_attempts: HashMap<String, u32>,
    assessments: HashMap<String, RecordedAssessment>,
    recommendation: Option<ScreeningRecommendation>,
    proposal: Option<DecisionChangeProposal>,
}

impl SessionState {
    fn register_citation(&mut self, verified: VerifiedQuote) -> VerifiedCitation {
        let citation = VerifiedCitation {
            id: format!("cit_{}", self.citations.len() + 1),
            chunk_id: verified.chunk_id,
            page: verified.page,
            quote: verified.quote,
            rects: verified.rects,
            verified: true,
        };
        self.citations.push(citation.clone());
        citation
    }
}

struct QuoteRejected {
    message: String,
    detail: Value,
}

/// Thread-safe tool execution session bound to one paper (`ExtractedDocument`) and
/// one project's ordered list of criteria.
pub struct ScreeningToolSession {
    doc: Arc<ExtractedDocument>,
    criteria: Vec<Criterion>,
    mode: SessionMode,
    events: Option<EventSink>,
    state: Mutex<SessionState>,
}

impl ScreeningToolSession {
    pub fn new(doc: Arc<ExtractedDocument>, mut criteria: Vec<Criterion>) -> Self {
        criteria.sort_by_key(|c| c.position);
        Self {
            doc,
            criteria,
            mode: SessionMode::Screening,
            events: None,
            state: Mutex::new(SessionState::default()),
        }
    }

    /// Session for follow-up chat: `cite` and `propose_decision_change` only.
    pub fn new_chat(doc: Arc<ExtractedDocument>, criteria: Vec<Criterion>) -> Self {
        Self {
            mode: SessionMode::Chat,
            ..Self::new(doc, criteria)
        }
    }

    /// Let a chat session revise the paper's earlier screening.
    pub fn allow_revisions(mut self) -> Self {
        if self.mode == SessionMode::Chat {
            self.mode = SessionMode::ScreenedChat;
        }
        self
    }

    /// Emit `ToolStart` / `ToolEnd` for every dispatched call, whichever provider made it.
    pub fn with_events(mut self, events: Option<EventSink>) -> Self {
        self.events = events;
        self
    }

    fn state(&self) -> MutexGuard<'_, SessionState> {
        self.state.lock().expect("tool session lock poisoned")
    }

    /// Snapshot all verified citations emitted so far, in the order they were verified.
    pub fn citations(&self) -> Vec<VerifiedCitation> {
        self.state().citations.clone()
    }

    /// Snapshot all recorded criterion assessments in criteria order.
    pub fn recorded_assessments(&self) -> Vec<RecordedAssessment> {
        let state = self.state();
        self.criteria
            .iter()
            .filter_map(|c| state.assessments.get(&c.id).cloned())
            .collect()
    }

    /// Return the final recommendation if `recommend_decision` succeeded.
    pub fn recommendation(&self) -> Option<ScreeningRecommendation> {
        self.state().recommendation.clone()
    }

    /// The pending decision change suggested in chat, if any.
    pub fn decision_proposal(&self) -> Option<DecisionChangeProposal> {
        self.state().proposal.clone()
    }

    /// Screening-mode JSON Schema tool definitions for MCP `tools/list`.
    pub fn mcp_tool_definitions() -> Value {
        SessionMode::Screening.mcp_definitions()
    }

    /// Screening-mode OpenAI / OpenRouter `tools` array derived from the exact same schemas.
    pub fn openai_tool_definitions() -> Value {
        SessionMode::Screening.openai_definitions()
    }

    /// MCP definitions for the tools this session accepts.
    pub fn mcp_tools(&self) -> Value {
        self.mode.mcp_definitions()
    }

    /// OpenAI definitions for the tools this session accepts.
    pub fn openai_tools(&self) -> Value {
        self.mode.openai_definitions()
    }

    /// `(name, description, json_schema)` tuples for the tools this session accepts.
    pub(crate) fn tool_specs(&self) -> Vec<(&'static str, &'static str, Value)> {
        self.mode
            .tools()
            .iter()
            .map(|tool| (tool.name, tool.description, (tool.schema)()))
            .collect()
    }

    fn cite_schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "chunk_id": {
                    "type": "string",
                    "description": "Exact chunk identifier from the paper text, e.g. 'p1_c1'."
                },
                "quote": {
                    "type": "string",
                    "description": "Verbatim contiguous quote copied from that chunk (no paraphrasing or ellipses)."
                }
            },
            "required": ["chunk_id", "quote"],
            "additionalProperties": false
        })
    }

    fn record_criterion_schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "criterion_id": {
                    "type": "string",
                    "description": "ID of the protocol criterion being assessed."
                },
                "verdict": {
                    "type": "string",
                    "enum": ["met", "not_met", "unclear", "not_applicable"],
                    "description": "Whether the paper meets this criterion."
                },
                "matched_option": {
                    "type": ["string", "null"],
                    "description": "Required when verdict is 'met' on a 'one_of' criterion: the exact option string from the criterion's allowed options. Omit or null otherwise."
                },
                "citations": {
                    "type": "array",
                    "description": "Supporting evidence: either citation_id strings returned by cite, or inline {chunk_id, quote} objects.",
                    "items": {
                        "oneOf": [
                            { "type": "string" },
                            {
                                "type": "object",
                                "properties": {
                                    "chunk_id": { "type": "string" },
                                    "quote": { "type": "string" }
                                },
                                "required": ["chunk_id", "quote"],
                                "additionalProperties": false
                            }
                        ]
                    }
                },
                "note": {
                    "type": "string",
                    "description": "Short factual justification tied to the cited evidence."
                }
            },
            "required": ["criterion_id", "verdict", "citations", "note"],
            "additionalProperties": false
        })
    }

    fn recommend_decision_schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "decision": {
                    "type": "string",
                    "enum": ["include", "exclude", "unsure"],
                    "description": "Suggested screening decision."
                },
                "reason": {
                    "type": "string",
                    "description": "Concise summary reason for the recommendation."
                },
                "criterion_id": {
                    "type": ["string", "null"],
                    "description": "Primary exclusion criterion_id when decision is 'exclude' (optional otherwise)."
                }
            },
            "required": ["decision", "reason"],
            "additionalProperties": false
        })
    }

    fn propose_decision_change_schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "suggested_decision": {
                    "type": "string",
                    "enum": ["include", "exclude", "unsure"],
                    "description": "Decision the reviewer should consider."
                },
                "reason": {
                    "type": "string",
                    "description": "Concise reason, tied to evidence in the paper."
                },
                "primary_criterion_id": {
                    "type": ["string", "null"],
                    "description": "Criterion driving an exclusion."
                }
            },
            "required": ["suggested_decision", "reason"],
            "additionalProperties": false
        })
    }

    /// Execute one tool call by name and JSON arguments.
    pub fn dispatch(&self, name: &str, arguments: Value) -> Result<ToolCallOutcome, String> {
        if !self.mode.tools().iter().any(|tool| tool.name == name) {
            return Err(format!("Unknown tool: {name}"));
        }
        emit(
            self.events.as_ref(),
            StreamEvent::ToolStart {
                name: name.to_string(),
                summary: self.summarize_call(name, &arguments),
            },
        );
        let outcome = match name {
            "cite" => self.handle_cite(arguments),
            "record_criterion" => self.handle_record_criterion(arguments),
            "recommend_decision" => self.handle_recommend_decision(arguments),
            "propose_decision_change" => self.handle_propose_decision_change(arguments),
            other => return Err(format!("Unknown tool: {other}")),
        };
        emit(
            self.events.as_ref(),
            StreamEvent::ToolEnd {
                name: name.to_string(),
                ok: outcome.ok,
            },
        );
        Ok(outcome)
    }

    fn summarize_call(&self, name: &str, arguments: &Value) -> String {
        let field = |key: &str| arguments.get(key).and_then(Value::as_str).unwrap_or("");
        match name {
            "cite" => format!(
                "Checking a quote: \"{}\"",
                field("quote").chars().take(80).collect::<String>()
            ),
            "record_criterion" => {
                let id = field("criterion_id");
                let title = self
                    .criteria
                    .iter()
                    .find(|c| c.id == id)
                    .map_or(id, |c| c.title.as_str());
                format!("Assessing {title}")
            }
            "recommend_decision" => "Recommending a decision".to_string(),
            _ => "Proposing a decision change".to_string(),
        }
    }

    /// Verbatim match inside `chunk_id` that also starts and ends on whole words.
    fn verify(&self, chunk_id: &str, quote: &str) -> Result<VerifiedQuote, QuoteRejected> {
        let verified = self
            .doc
            .verify_quote(chunk_id, quote)
            .map_err(|rejection| QuoteRejected {
                message: rejection.to_string(),
                detail: json!(rejection),
            })?;
        let chunk_text = self
            .doc
            .chunk(&verified.chunk_id)
            .map_or("", |chunk| chunk.text.as_str());
        if !on_word_boundaries(chunk_text, &verified.quote) {
            return Err(QuoteRejected {
                message: format!(
                    "quote starts or ends in the middle of a word or number in chunk '{}'; quote whole words",
                    verified.chunk_id
                ),
                detail: json!({ "reason": "partial_word", "chunk_id": verified.chunk_id }),
            });
        }
        Ok(verified)
    }

    fn handle_cite(&self, arguments: Value) -> ToolCallOutcome {
        #[derive(Deserialize)]
        struct CiteArgs {
            chunk_id: String,
            quote: String,
        }

        let args: CiteArgs = match serde_json::from_value(arguments) {
            Ok(a) => a,
            Err(err) => {
                return ToolCallOutcome::err(
                    format!("Invalid arguments for cite: {err}"),
                    json!({ "error": "invalid_arguments" }),
                );
            }
        };

        match self.verify(&args.chunk_id, &args.quote) {
            Ok(verified) => {
                let citation = self.state().register_citation(verified);
                ToolCallOutcome::ok(
                    format!(
                        "Verified citation {} in {} (page {}, {} highlight box(es)).",
                        citation.id,
                        citation.chunk_id,
                        citation.page,
                        citation.rects.len()
                    ),
                    json!({
                        "citation_id": citation.id,
                        "chunk_id": citation.chunk_id,
                        "page": citation.page,
                        "quote": citation.quote,
                        "verified": true,
                        "rect_count": citation.rects.len()
                    }),
                )
            }
            Err(rejected) => {
                let mut state = self.state();
                state.failed_cite_attempts += 1;
                state.open_cite_rejection = Some(rejected.message.clone());
                ToolCallOutcome::err(
                    format!("Citation rejected: {}", rejected.message),
                    json!({
                        "verified": false,
                        "rejection": rejected.detail,
                        "failed_attempts": state.failed_cite_attempts
                    }),
                )
            }
        }
    }

    fn handle_record_criterion(&self, arguments: Value) -> ToolCallOutcome {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum CitationInput {
            Id(String),
            Inline { chunk_id: String, quote: String },
        }

        #[derive(Deserialize)]
        struct RecordArgs {
            criterion_id: String,
            verdict: String,
            #[serde(default)]
            matched_option: Option<String>,
            #[serde(default)]
            citations: Vec<CitationInput>,
            #[serde(default)]
            note: String,
        }

        let args: RecordArgs = match serde_json::from_value(arguments) {
            Ok(a) => a,
            Err(err) => {
                return ToolCallOutcome::err(
                    format!("Invalid arguments for record_criterion: {err}"),
                    json!({ "error": "invalid_arguments" }),
                );
            }
        };

        let Some(criterion) = self.criteria.iter().find(|c| c.id == args.criterion_id) else {
            let valid_ids: Vec<&str> = self.criteria.iter().map(|c| c.id.as_str()).collect();
            return ToolCallOutcome::err(
                format!(
                    "Unknown criterion_id '{}'. Valid criterion IDs: {}",
                    args.criterion_id,
                    valid_ids.join(", ")
                ),
                json!({ "error": "unknown_criterion", "valid_ids": valid_ids }),
            );
        };

        let Some(verdict) = CriterionVerdict::from_db(&args.verdict) else {
            return ToolCallOutcome::err(
                format!(
                    "Invalid verdict '{}'. Must be one of: met, not_met, unclear, not_applicable.",
                    args.verdict
                ),
                json!({ "error": "invalid_verdict" }),
            );
        };

        let matched_option = match (criterion.kind, verdict) {
            (CriterionKind::OneOf, CriterionVerdict::Met) => {
                let candidate = args
                    .matched_option
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let Some(candidate) = candidate else {
                    return ToolCallOutcome::err(
                        format!(
                            "Criterion '{}' ({}) is a one_of criterion: verdict 'met' requires `matched_option` set to one of: {}.",
                            criterion.id,
                            criterion.title,
                            criterion.options.join(", ")
                        ),
                        json!({
                            "recorded": false,
                            "error": "missing_matched_option",
                            "valid_options": criterion.options
                        }),
                    );
                };
                let Some(canonical) = criterion.match_option(candidate) else {
                    return ToolCallOutcome::err(
                        format!(
                            "Invalid matched_option '{}' for criterion '{}' ({}). Must be one of: {}.",
                            candidate,
                            criterion.id,
                            criterion.title,
                            criterion.options.join(", ")
                        ),
                        json!({
                            "recorded": false,
                            "error": "invalid_matched_option",
                            "valid_options": criterion.options
                        }),
                    );
                };
                Some(canonical.to_string())
            }
            _ => None,
        };

        let mut state = self.state();
        let mut citations = Vec::new();
        let mut errors = Vec::new();

        for item in args.citations {
            match item {
                CitationInput::Id(id) => match state.citations.iter().find(|c| c.id == id.trim()) {
                    Some(citation) => citations.push(citation.clone()),
                    None => errors.push(format!("unknown citation_id '{id}'")),
                },
                CitationInput::Inline { chunk_id, quote } => match self.verify(&chunk_id, &quote) {
                    Ok(verified) => citations.push(state.register_citation(verified)),
                    Err(rejected) => {
                        errors.push(rejected.message);
                        citations.push(VerifiedCitation {
                            id: format!("unverified_{}", Uuid::new_v4()),
                            chunk_id,
                            page: 0,
                            quote,
                            rects: Vec::new(),
                            verified: false,
                        });
                    }
                },
            }
        }

        let problem = if !errors.is_empty() {
            let failures = state
                .failed_criterion_attempts
                .entry(criterion.id.clone())
                .or_insert(0);
            *failures += 1;
            let count = *failures;

            if count <= MAX_VERIFICATION_RETRIES {
                return ToolCallOutcome::err(
                    format!(
                        "Criterion '{}' rejected (retry {count}/{MAX_VERIFICATION_RETRIES}) due to unverified citation(s): {}",
                        criterion.id,
                        errors.join("; ")
                    ),
                    json!({
                        "recorded": false,
                        "verified": false,
                        "retry_count": count,
                        "max_retries": MAX_VERIFICATION_RETRIES,
                        "errors": errors
                    }),
                );
            }
            Some(format!(
                "Citation verification failed after retries: {}",
                errors.join("; ")
            ))
        } else if citations.is_empty() {
            let rejected_before = state.failed_criterion_attempts.contains_key(&criterion.id);
            if let Some(rejection) = &state.open_cite_rejection {
                Some(format!(
                    "No verified quote; the last citation attempt was rejected: {rejection}"
                ))
            } else if rejected_before {
                Some("No verified quote; earlier citations for this criterion were rejected".into())
            } else if needs_quote(criterion.kind, verdict) {
                Some("No supporting quote was provided".into())
            } else {
                None
            }
        } else {
            None
        };

        state.open_cite_rejection = None;
        // A revision replaces evidence the reviewer can already see, so it must verify.
        if self.mode == SessionMode::ScreenedChat && citations.is_empty() {
            return ToolCallOutcome::err(
                "Quote the paper to revise a finding.",
                json!({"recorded":false,"verified":false}),
            );
        }
        if self.mode == SessionMode::ScreenedChat
            && let Some(problem) = &problem
        {
            return ToolCallOutcome::err(
                format!("Not revised. {problem}"),
                json!({ "recorded": false, "verified": false }),
            );
        }
        let assessment = RecordedAssessment::new(
            criterion.id.clone(),
            verdict,
            matched_option,
            &args.note,
            citations,
            problem,
        );
        state
            .assessments
            .insert(criterion.id.clone(), assessment.clone());

        let status = if assessment.unverified {
            "marked UNVERIFIED".to_string()
        } else {
            format!("{} verified citation(s)", assessment.citations.len())
        };
        let option_suffix = assessment
            .matched_option
            .as_deref()
            .map(|opt| format!(" [matched_option: {opt}]"))
            .unwrap_or_default();
        ToolCallOutcome::ok(
            format!(
                "Recorded criterion '{}' ({}) as {}{} ({status}).",
                criterion.id,
                criterion.title,
                verdict.as_str(),
                option_suffix,
            ),
            json!({
                "recorded": true,
                "verified": assessment.verified,
                "unverified_reason": assessment.unverified_reason,
                "assessment": assessment
            }),
        )
    }

    fn handle_propose_decision_change(&self, arguments: Value) -> ToolCallOutcome {
        #[derive(Deserialize)]
        struct ProposeArgs {
            suggested_decision: String,
            reason: String,
            #[serde(default)]
            primary_criterion_id: Option<String>,
        }

        let args: ProposeArgs = match serde_json::from_value(arguments) {
            Ok(a) => a,
            Err(err) => {
                return ToolCallOutcome::err(
                    format!("Invalid arguments for propose_decision_change: {err}"),
                    json!({ "error": "invalid_arguments" }),
                );
            }
        };

        let Some(suggested_decision) = Decision::from_db(&args.suggested_decision) else {
            return ToolCallOutcome::err(
                "suggested_decision must be one of: include, exclude, unsure.",
                json!({ "accepted": false, "error": "invalid_decision" }),
            );
        };
        let reason = args.reason.trim().to_string();
        if reason.is_empty() {
            return ToolCallOutcome::err(
                "reason must not be empty.",
                json!({ "accepted": false, "error": "empty_reason" }),
            );
        }
        let primary_criterion_id = match self.known_criterion(args.primary_criterion_id) {
            Ok(id) => id,
            Err(outcome) => return outcome,
        };

        let proposal = DecisionChangeProposal {
            suggested_decision,
            reason,
            primary_criterion_id,
            status: ProposalStatus::Pending,
        };
        self.state().proposal = Some(proposal.clone());

        ToolCallOutcome::ok(
            "Proposal shown to the reviewer as pending. Their decision is unchanged.",
            json!({ "accepted": true, "proposal": proposal }),
        )
    }

    fn known_criterion(&self, id: Option<String>) -> Result<Option<String>, ToolCallOutcome> {
        let Some(id) = id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if self.criteria.iter().any(|c| c.id == id) {
            Ok(Some(id))
        } else {
            Err(ToolCallOutcome::err(
                format!("Unknown criterion_id '{id}'."),
                json!({ "accepted": false, "error": "unknown_criterion" }),
            ))
        }
    }

    fn handle_recommend_decision(&self, arguments: Value) -> ToolCallOutcome {
        #[derive(Deserialize)]
        struct RecommendArgs {
            decision: String,
            reason: String,
            #[serde(default)]
            criterion_id: Option<String>,
        }

        let args: RecommendArgs = match serde_json::from_value(arguments) {
            Ok(a) => a,
            Err(err) => {
                return ToolCallOutcome::err(
                    format!("Invalid arguments for recommend_decision: {err}"),
                    json!({ "error": "invalid_arguments" }),
                );
            }
        };

        let Some(decision) = Decision::from_db(&args.decision) else {
            return ToolCallOutcome::err(
                format!(
                    "Invalid decision '{}'. Must be one of: include, exclude, unsure.",
                    args.decision
                ),
                json!({ "error": "invalid_decision" }),
            );
        };

        let mut state = self.state();

        // Enforce: rejected until every criterion in the protocol is recorded.
        let missing: Vec<&str> = self
            .criteria
            .iter()
            .filter(|c| !state.assessments.contains_key(&c.id))
            .map(|c| c.id.as_str())
            .collect();

        // Revisions need evidence from this turn. A failed quote must not silently
        // change the overall recommendation while leaving the old assessment intact.
        if self.mode == SessionMode::ScreenedChat
            && (args.reason.trim().is_empty()
                || state.assessments.is_empty()
                || state
                    .failed_criterion_attempts
                    .keys()
                    .any(|id| !state.assessments.contains_key(id)))
        {
            return ToolCallOutcome::err(
                "Record the affected criterion with a verified quote first, then give a reason.",
                json!({"accepted":false,"error":"missing_revision"}),
            );
        }
        // In chat the criteria not revised keep their earlier assessments.
        if !missing.is_empty() && self.mode == SessionMode::Screening {
            return ToolCallOutcome::err(
                format!(
                    "Cannot recommend_decision yet: missing record_criterion calls for criterion IDs: {}",
                    missing.join(", ")
                ),
                json!({
                    "accepted": false,
                    "error": "missing_criteria",
                    "missing_criterion_ids": missing
                }),
            );
        }

        let criterion_id = match self.known_criterion(args.criterion_id) {
            Ok(id) => id,
            Err(outcome) => return outcome,
        };

        let rec = ScreeningRecommendation {
            decision,
            reason: args.reason.trim().to_string(),
            criterion_id,
        };
        state.recommendation = Some(rec.clone());

        ToolCallOutcome::ok(
            format!(
                "Recorded recommendation: {} ({}).",
                rec.decision.as_str(),
                rec.reason
            ),
            json!({
                "accepted": true,
                "recommendation": rec
            }),
        )
    }
}

/// Format a dispatched tool outcome (or unknown-tool error) into the JSON payload
/// returned to API models.
pub(crate) fn tool_result_payload(result: Result<ToolCallOutcome, String>) -> Value {
    match result {
        Ok(outcome) => json!({
            "ok": outcome.ok,
            "message": outcome.text,
            "data": outcome.structured
        }),
        Err(unknown) => json!({ "ok": false, "error": unknown }),
    }
}

/// Claims that something is in the paper need a quote. `met` means the paper passes the
/// criterion, so for an exclusion criterion the positive claim is `not_met`.
fn needs_quote(kind: CriterionKind, verdict: CriterionVerdict) -> bool {
    matches!(
        (kind, verdict),
        (CriterionKind::Inclusion, CriterionVerdict::Met)
            | (CriterionKind::Exclusion, CriterionVerdict::NotMet)
            | (CriterionKind::OneOf, CriterionVerdict::Met)
    )
}

/// The extraction matcher ignores spaces, so "8 patients" also matches inside "18 patients".
fn on_word_boundaries(chunk_text: &str, quote: &str) -> bool {
    let key = normalize_for_matching(quote);
    let joined = join_wrapped_words(chunk_text);
    [joined.as_str(), chunk_text]
        .iter()
        .any(|text| has_bounded_match(text, &key))
}

fn join_wrapped_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let wraps = lines
            .peek()
            .is_some_and(|next| next.trim_start().starts_with(char::is_alphanumeric));
        match line.trim_end().strip_suffix('-') {
            Some(head) if wraps => out.push_str(head),
            _ => {
                out.push_str(line);
                out.push(' ');
            }
        }
    }
    out
}

fn has_bounded_match(text: &str, key: &str) -> bool {
    let mut letters = String::new();
    let mut breaks = Vec::new();
    for token in text.split_whitespace() {
        for piece in token.split_inclusive('\u{2014}') {
            breaks.push(letters.len());
            match piece.strip_suffix('\u{2014}') {
                Some(word) => {
                    letters.push_str(&normalize_for_matching(word));
                    breaks.push(letters.len());
                    letters.push('-');
                }
                None => letters.push_str(&normalize_for_matching(piece)),
            }
        }
    }
    breaks.push(letters.len());

    let is_boundary = |at: usize| {
        if breaks.binary_search(&at).is_ok() {
            return true;
        }
        let mut before = letters[..at].chars().rev();
        let mut after = letters[at..].chars();
        let (Some(left), Some(right)) = (before.next(), after.next()) else {
            return true;
        };
        match (left.is_alphanumeric(), right.is_alphanumeric()) {
            (true, true) => false,
            (false, false) => true,
            // A hyphen or decimal point joins the two sides into one word or number.
            (false, true) => !joins(left, before.next(), right),
            (true, false) => !joins(right, after.next(), left),
        }
    };

    !key.is_empty()
        && letters.char_indices().any(|(start, _)| {
            letters[start..].starts_with(key)
                && is_boundary(start)
                && is_boundary(start + key.len())
        })
}

fn joins(joiner: char, far_side: Option<char>, near_side: char) -> bool {
    let Some(far) = far_side else { return false };
    match joiner {
        '-' => far.is_alphanumeric(),
        '.' | ',' => far.is_ascii_digit() && near_side.is_ascii_digit(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use locus_core::CriterionKind;
    use locus_pdf::{NormRect, OcrWord, PageText};

    fn sample_session() -> ScreeningToolSession {
        let p1 = PageText::from_ocr_words(vec![
            OcrWord {
                text: "We".into(),
                rect: NormRect {
                    x: 0.1,
                    y: 0.1,
                    w: 0.04,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "enrolled".into(),
                rect: NormRect {
                    x: 0.15,
                    y: 0.1,
                    w: 0.10,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "pediatric".into(),
                rect: NormRect {
                    x: 0.26,
                    y: 0.1,
                    w: 0.10,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "patients".into(),
                rect: NormRect {
                    x: 0.37,
                    y: 0.1,
                    w: 0.10,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "in".into(),
                rect: NormRect {
                    x: 0.48,
                    y: 0.1,
                    w: 0.03,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "a".into(),
                rect: NormRect {
                    x: 0.52,
                    y: 0.1,
                    w: 0.02,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "randomized".into(),
                rect: NormRect {
                    x: 0.55,
                    y: 0.1,
                    w: 0.12,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "trial.".into(),
                rect: NormRect {
                    x: 0.68,
                    y: 0.1,
                    w: 0.06,
                    h: 0.02,
                },
            },
        ]);
        let doc = Arc::new(ExtractedDocument::from_pages(vec![p1]));
        let criteria = vec![
            Criterion {
                id: "c1".into(),
                project_id: "p1".into(),
                position: 0,
                title: "Pediatric population".into(),
                description: "Age < 18".into(),
                kind: CriterionKind::Inclusion,
                options: vec![],
                approved: true,
            },
            Criterion {
                id: "c2".into(),
                project_id: "p1".into(),
                position: 1,
                title: "Randomized design".into(),
                description: "RCT".into(),
                kind: CriterionKind::Inclusion,
                options: vec![],
                approved: true,
            },
        ];
        ScreeningToolSession::new(doc, criteria)
    }

    #[test]
    fn enforces_quote_verification_retries_and_all_criteria_before_decision() {
        let session = sample_session();

        // 1. Hallucinated quote is rejected.
        let bad = session
            .dispatch(
                "cite",
                json!({ "chunk_id": "p1_c1", "quote": "enrolled adult patients only" }),
            )
            .unwrap();
        assert!(!bad.ok);

        // 2. Real quote succeeds and returns citation_id.
        let good = session
            .dispatch(
                "cite",
                json!({ "chunk_id": "p1_c1", "quote": "enrolled pediatric patients" }),
            )
            .unwrap();
        assert!(good.ok);
        let cit_id = good.structured["citation_id"].as_str().unwrap().to_string();

        // 3. Record c1 with verified citation.
        let r1 = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c1",
                    "verdict": "met",
                    "citations": [cit_id],
                    "note": "Pediatric cohort"
                }),
            )
            .unwrap();
        assert!(r1.ok);

        // 4. recommend_decision rejected because c2 is not recorded yet.
        let premature = session
            .dispatch(
                "recommend_decision",
                json!({ "decision": "include", "reason": "Looks good" }),
            )
            .unwrap();
        assert!(!premature.ok);
        assert!(premature.text.contains("c2"));

        // 5. Failing inline citations on c2: rejected on attempt 1 & 2, accepted as unverified on attempt 3.
        for attempt in 1..=2 {
            let res = session
                .dispatch(
                    "record_criterion",
                    json!({
                        "criterion_id": "c2",
                        "verdict": "met",
                        "citations": [{ "chunk_id": "p1_c1", "quote": "double blind crossover study" }],
                        "note": format!("Attempt {attempt}")
                    }),
                )
                .unwrap();
            assert!(!res.ok, "attempt {attempt} should be rejected");
        }
        let third = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c2",
                    "verdict": "met",
                    "citations": [{ "chunk_id": "p1_c1", "quote": "double blind crossover study" }],
                    "note": "Attempt 3"
                }),
            )
            .unwrap();
        assert!(third.ok);
        assert_eq!(third.structured["verified"], false);

        // 6. Now recommend_decision succeeds!
        let rec = session
            .dispatch(
                "recommend_decision",
                json!({ "decision": "include", "reason": "All criteria met" }),
            )
            .unwrap();
        assert!(rec.ok);
        assert_eq!(
            session.recommendation().unwrap().decision,
            Decision::Include
        );
    }

    fn assessment(session: &ScreeningToolSession, id: &str) -> RecordedAssessment {
        session
            .recorded_assessments()
            .into_iter()
            .find(|a| a.criterion_id == id)
            .expect("assessment recorded")
    }

    fn record(session: &ScreeningToolSession, id: &str, verdict: &str) -> ToolCallOutcome {
        session
            .dispatch(
                "record_criterion",
                json!({ "criterion_id": id, "verdict": verdict, "citations": [], "note": "" }),
            )
            .unwrap()
    }

    #[test]
    fn rejected_cite_then_empty_citations_is_flagged_unverified() {
        let session = sample_session();
        let bad = session
            .dispatch(
                "cite",
                json!({ "chunk_id": "p9_c9", "quote": "pediatric patients" }),
            )
            .unwrap();
        assert!(!bad.ok);
        assert_eq!(bad.structured["rejection"]["reason"], "invalid_chunk");
        assert_eq!(bad.structured["failed_attempts"], 1);

        assert!(record(&session, "c1", "unclear").ok);
        let flagged = assessment(&session, "c1");
        assert!(flagged.unverified && !flagged.verified);
        assert!(flagged.verification_note.unwrap().contains("p9_c9"));

        assert!(record(&session, "c2", "unclear").ok);
        let untouched = assessment(&session, "c2");
        assert!(!untouched.unverified && untouched.verification_note.is_none());
    }

    #[test]
    fn a_positive_claim_without_a_quote_is_unverified() {
        let session = sample_session();
        assert!(record(&session, "c1", "met").ok);
        assert!(assessment(&session, "c1").unverified);
    }

    #[test]
    fn quotes_must_cover_whole_words_and_numbers() {
        let cases = [
            ("We enrolled 18 patients", "18 patients", true),
            ("We enrolled 18 patients", "8 patients", false),
            (
                "an insignificant improvement",
                "significant improvement",
                false,
            ),
            ("a non-significant change", "significant change", false),
            ("ages 12\u{2013}18 years old", "18 years", false),
            ("dose was 10.5 mg daily", "5 mg daily", false),
            (
                "results\u{2014}significant gains",
                "significant gains",
                true,
            ),
            ("a random-\nized trial", "randomized trial", true),
            ("used the full-\ntext review", "full-text review", true),
            ("the e\u{fb00}ect size (d = 0.4).", "effect size", true),
        ];
        for (text, quote, expected) in cases {
            assert_eq!(
                on_word_boundaries(text, quote),
                expected,
                "{text:?} / {quote:?}"
            );
        }
    }

    #[test]
    fn mid_word_quote_is_rejected_by_cite() {
        let session = sample_session();
        let res = session
            .dispatch(
                "cite",
                json!({ "chunk_id": "p1_c1", "quote": "rolled pediatric patients" }),
            )
            .unwrap();
        assert!(!res.ok);
        assert_eq!(res.structured["rejection"]["reason"], "partial_word");
        assert!(session.citations().is_empty());
    }

    #[test]
    fn chat_proposal_stays_pending_and_cannot_record_assessments() {
        let base = sample_session();
        let chat = ScreeningToolSession::new_chat(base.doc.clone(), base.criteria.clone());

        let res = chat
            .dispatch(
                "propose_decision_change",
                json!({
                    "suggested_decision": "exclude",
                    "reason": "Adults only",
                    "primary_criterion_id": "c1"
                }),
            )
            .unwrap();
        assert!(res.ok);
        let proposal = chat.decision_proposal().unwrap();
        assert_eq!(proposal.status, ProposalStatus::Pending);
        assert_eq!(proposal.suggested_decision, Decision::Exclude);
        assert_eq!(proposal.primary_criterion_id.as_deref(), Some("c1"));

        assert!(chat.dispatch("record_criterion", json!({})).is_err());
        assert!(chat.dispatch("recommend_decision", json!({})).is_err());
        assert!(base.dispatch("propose_decision_change", json!({})).is_err());

        let names = |defs: Value| -> Vec<String> {
            defs.as_array()
                .unwrap()
                .iter()
                .map(|d| d["function"]["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            names(chat.openai_tools()),
            ["cite", "propose_decision_change"]
        );
        assert_eq!(chat.mcp_tools()[1]["name"], "propose_decision_change");
    }

    #[test]
    fn screened_chat_revises_only_with_verified_evidence() {
        let base = sample_session();
        let chat = ScreeningToolSession::new_chat(base.doc.clone(), base.criteria.clone())
            .allow_revisions();
        let record = |quote: &str| {
            chat.dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c1",
                    "verdict": "met",
                    "citations": [{ "chunk_id": "p1_c1", "quote": quote }],
                    "note": "Revised"
                }),
            )
            .unwrap()
        };
        for _ in 0..=MAX_VERIFICATION_RETRIES {
            assert!(!record("not in the paper").ok);
        }
        assert!(chat.recorded_assessments().is_empty());
        assert!(
            !chat
                .dispatch(
                    "recommend_decision",
                    json!({"decision":"include","reason":"Unsupported"})
                )
                .unwrap()
                .ok
        );
        assert!(record("enrolled pediatric patients").ok);

        let recommended = chat
            .dispatch(
                "recommend_decision",
                json!({ "decision": "include", "reason": "Children enrolled" }),
            )
            .unwrap();
        assert!(recommended.ok);
    }

    #[test]
    fn one_of_criterion_validates_and_normalizes_matched_option() {
        let p1 = PageText::from_ocr_words(vec![
            OcrWord {
                text: "Children".into(),
                rect: NormRect {
                    x: 0.1,
                    y: 0.1,
                    w: 0.10,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "with".into(),
                rect: NormRect {
                    x: 0.21,
                    y: 0.1,
                    w: 0.05,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "acute".into(),
                rect: NormRect {
                    x: 0.27,
                    y: 0.1,
                    w: 0.07,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "diarrhea".into(),
                rect: NormRect {
                    x: 0.35,
                    y: 0.1,
                    w: 0.10,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "in".into(),
                rect: NormRect {
                    x: 0.46,
                    y: 0.1,
                    w: 0.03,
                    h: 0.02,
                },
            },
            OcrWord {
                text: "Kenya.".into(),
                rect: NormRect {
                    x: 0.50,
                    y: 0.1,
                    w: 0.08,
                    h: 0.02,
                },
            },
        ]);
        let doc = Arc::new(ExtractedDocument::from_pages(vec![p1]));
        let criteria = vec![
            Criterion {
                id: "c_disease".into(),
                project_id: "p1".into(),
                position: 0,
                title: "Disease".into(),
                description: "Diarrhea includes inflamed bowels or dehydration.".into(),
                kind: CriterionKind::OneOf,
                options: vec!["Diarrhea".into(), "Pneumonia".into(), "Malaria".into()],
                approved: true,
            },
            Criterion {
                id: "c_income".into(),
                project_id: "p1".into(),
                position: 1,
                title: "Country income".into(),
                description: "World Bank income group.".into(),
                kind: CriterionKind::OneOf,
                options: vec![
                    "Low- or middle-income country".into(),
                    "High-income country".into(),
                ],
                approved: true,
            },
            Criterion {
                id: "c_inc".into(),
                project_id: "p1".into(),
                position: 2,
                title: "Children".into(),
                description: "Pediatric cohort.".into(),
                kind: CriterionKind::Inclusion,
                options: vec![],
                approved: true,
            },
        ];
        let session = ScreeningToolSession::new(doc, criteria);

        // 1. Missing matched_option on `met` is rejected with valid options listed.
        let missing = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c_disease",
                    "verdict": "met",
                    "citations": [{ "chunk_id": "p1_c1", "quote": "acute diarrhea" }],
                    "note": "Diarrhea cohort"
                }),
            )
            .unwrap();
        assert!(!missing.ok);
        assert_eq!(missing.structured["error"], "missing_matched_option");
        assert!(missing.text.contains("Diarrhea, Pneumonia, Malaria"));
        assert!(session.recorded_assessments().is_empty());

        // 2. Unknown matched_option on `met` is rejected with valid options listed.
        let invalid = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c_disease",
                    "verdict": "met",
                    "matched_option": "Asthma",
                    "citations": [{ "chunk_id": "p1_c1", "quote": "acute diarrhea" }],
                    "note": "Wrong option"
                }),
            )
            .unwrap();
        assert!(!invalid.ok);
        assert_eq!(invalid.structured["error"], "invalid_matched_option");
        assert!(invalid.text.contains("Diarrhea, Pneumonia, Malaria"));

        // 3. Case-insensitive trimmed matched_option normalizes to canonical spelling with verified quote.
        let ok = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c_disease",
                    "verdict": "met",
                    "matched_option": "  diarrhea ",
                    "citations": [{ "chunk_id": "p1_c1", "quote": "acute diarrhea" }],
                    "note": "Acute diarrhea in children"
                }),
            )
            .unwrap();
        assert!(ok.ok);
        let recorded = assessment(&session, "c_disease");
        assert_eq!(recorded.verdict, CriterionVerdict::Met);
        assert_eq!(recorded.matched_option.as_deref(), Some("Diarrhea"));
        assert!(recorded.verified && !recorded.unverified);

        // 4. `met` on `OneOf` without a quote is marked unverified (`needs_quote`).
        let no_quote = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c_income",
                    "verdict": "met",
                    "matched_option": "low- or middle-income country",
                    "citations": [],
                    "note": "Kenya is LMIC"
                }),
            )
            .unwrap();
        assert!(no_quote.ok);
        let inc_recorded = assessment(&session, "c_income");
        assert_eq!(
            inc_recorded.matched_option.as_deref(),
            Some("Low- or middle-income country")
        );
        assert!(inc_recorded.unverified);

        // 5. Non-met verdict on `OneOf` clears `matched_option` to `None`.
        let not_met = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c_income",
                    "verdict": "not_met",
                    "matched_option": "High-income country",
                    "citations": [],
                    "note": "Not listed"
                }),
            )
            .unwrap();
        assert!(not_met.ok);
        let cleared = assessment(&session, "c_income");
        assert_eq!(cleared.verdict, CriterionVerdict::NotMet);
        assert_eq!(cleared.matched_option, None);
        assert!(cleared.verified);

        // 6. Inclusion/Exclusion ignores and clears `matched_option`.
        let inc_ok = session
            .dispatch(
                "record_criterion",
                json!({
                    "criterion_id": "c_inc",
                    "verdict": "met",
                    "matched_option": "Ignored",
                    "citations": [{ "chunk_id": "p1_c1", "quote": "Children with acute diarrhea" }],
                    "note": "Children"
                }),
            )
            .unwrap();
        assert!(inc_ok.ok);
        assert_eq!(assessment(&session, "c_inc").matched_option, None);
    }
}
