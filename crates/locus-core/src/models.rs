use locus_pdf::{NormRect, OcrWord};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub protocol_text: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// A short mark for the project switcher, such as an emoji.
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub covidence_url: Option<String>,
    /// The folder whose PDFs belong to this project.
    #[serde(default)]
    pub folder_path: Option<String>,
    /// When enabled, AI screening results remain hidden until the human reviewer records a decision.
    #[serde(default)]
    pub hide_ai_until_decided: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionKind {
    Inclusion,
    Exclusion,
    OneOf,
}

impl CriterionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Inclusion => "inclusion",
            Self::Exclusion => "exclusion",
            Self::OneOf => "one_of",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Inclusion => "Inclusion",
            Self::Exclusion => "Exclusion",
            Self::OneOf => "One of",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "exclusion" => Self::Exclusion,
            "one_of" | "classify" | "must_be_one_of" => Self::OneOf,
            _ => Self::Inclusion,
        }
    }
}

/// Trim, drop blanks, and deduplicate criterion options case-insensitively while preserving order.
pub fn normalize_criterion_options(options: &[String]) -> Vec<String> {
    let mut cleaned: Vec<String> = Vec::new();
    for opt in options {
        let trimmed = opt.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !cleaned
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            cleaned.push(trimmed.to_string());
        }
    }
    cleaned
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Criterion {
    pub id: String,
    pub project_id: String,
    pub position: i32,
    pub title: String,
    pub description: String,
    pub kind: CriterionKind,
    #[serde(default)]
    pub options: Vec<String>,
    pub approved: bool,
}

impl Criterion {
    /// Match a candidate option string against `self.options` (trimmed, case-insensitive) and
    /// return the canonical option spelling from `self.options`.
    pub fn match_option(&self, candidate: &str) -> Option<&str> {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.options
            .iter()
            .find(|opt| opt.trim().eq_ignore_ascii_case(trimmed))
            .map(String::as_str)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Include,
    Exclude,
    Unsure,
}

impl Decision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::Exclude => "exclude",
            Self::Unsure => "unsure",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Include => "Include",
            Self::Exclude => "Exclude",
            Self::Unsure => "Unsure",
        }
    }

    pub fn from_db(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "include" | "included" => Some(Self::Include),
            "exclude" | "excluded" => Some(Self::Exclude),
            "unsure" | "unclear" | "maybe" => Some(Self::Unsure),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperStatus {
    Unscreened,
    Queued,
    Analyzing,
    Ready,
    Error,
}

impl PaperStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unscreened => "unscreened",
            Self::Queued => "queued",
            Self::Analyzing => "analyzing",
            Self::Ready => "ready",
            Self::Error => "error",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "analyzing" => Self::Analyzing,
            "ready" => Self::Ready,
            "error" => Self::Error,
            _ => Self::Unscreened,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paper {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub file_path: String,
    pub page_count: u32,
    pub status: PaperStatus,
    /// AI suggestion is always kept separate from the user's decision.
    pub ai_suggestion: Option<Decision>,
    pub ai_reason: Option<String>,
    pub ai_primary_criterion_id: Option<String>,
    /// The human reviewer's authoritative decision.
    pub user_decision: Option<Decision>,
    pub user_exclusion_criterion_id: Option<String>,
    pub user_note: Option<String>,
    pub error_message: Option<String>,
    pub last_analyzed_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    /// The reviewer is done with the paper, whatever the decision.
    #[serde(default)]
    pub settled: bool,
    #[serde(default)]
    pub pinned: bool,
    /// The short citation, such as "Okafor et al., 2025".
    #[serde(default)]
    pub authors_year: Option<String>,
    #[serde(default)]
    pub full_title: Option<String>,
    #[serde(default)]
    pub authors: Option<String>,
    #[serde(default)]
    pub journal: Option<String>,
    /// ISO publication date, with month and day optional.
    #[serde(default)]
    pub published_date: Option<String>,
    #[serde(default)]
    pub original_file_name: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub covidence_id: Option<String>,
    #[serde(default)]
    pub abstract_text: Option<String>,
    /// ISO-8601 UTC timestamp updated whenever `user_decision` or `user_exclusion_criterion_id` changes.
    #[serde(default)]
    pub decision_updated_at: Option<String>,
    /// The reviewer excluded the paper on no specific criterion, so exports must not fill in
    /// the AI's. Saving a decision sets it.
    #[serde(default)]
    pub exclusion_reason_cleared: bool,
    /// Where the reviewer put the paper in its project's list. See `reorder_papers`.
    #[serde(default)]
    pub position: i32,
}

/// True when the criterion's text, kind, or options changed after the paper was last analyzed,
/// so the evidence answers an older question. A paper that was never analyzed has no evidence.
pub fn is_criterion_stale(criterion_updated_at: i64, paper_last_analyzed_at: Option<i64>) -> bool {
    paper_last_analyzed_at.is_some_and(|analyzed| criterion_updated_at > analyzed)
}

/// Everything the reviewer decided about a paper, restored as one unit by undo and redo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewerDecision {
    pub decision: Option<Decision>,
    pub exclusion_criterion_id: Option<String>,
    pub note: Option<String>,
}

impl ReviewerDecision {
    /// An exclusion saved without a criterion is one on no specific criterion. This is the
    /// value `Paper::exclusion_reason_cleared` takes when the decision is saved.
    pub fn clears_exclusion_reason(&self) -> bool {
        self.decision == Some(Decision::Exclude) && self.exclusion_criterion_id.is_none()
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionVerdict {
    Met,
    NotMet,
    Unclear,
    NotApplicable,
}

impl CriterionVerdict {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Met => "met",
            Self::NotMet => "not_met",
            Self::Unclear => "unclear",
            Self::NotApplicable => "not_applicable",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Met => "Met",
            Self::NotMet => "Not met",
            Self::Unclear => "Unclear",
            Self::NotApplicable => "N/A",
        }
    }

    /// Context-aware display string. For `CriterionKind::Exclusion`, `NotMet` means the
    /// exclusion criterion triggers (`"Applies"`) and `Met` means it does not (`"Does not apply"`).
    pub fn display_for_kind(self, kind: CriterionKind) -> &'static str {
        match (kind, self) {
            (CriterionKind::Exclusion, Self::Met) => "Does not apply",
            (CriterionKind::Exclusion, Self::NotMet) => "Applies",
            (CriterionKind::Exclusion, Self::Unclear) => "Unclear",
            (CriterionKind::Exclusion, Self::NotApplicable) => "N/A",
            (_, Self::Met) => "Met",
            (_, Self::NotMet) => "Not met",
            (_, Self::Unclear) => "Unclear",
            (_, Self::NotApplicable) => "N/A",
        }
    }

    pub fn from_db(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "met" | "pass" | "passed" | "yes" | "include" => Some(Self::Met),
            "not_met" | "notmet" | "fail" | "failed" | "no" | "exclude" => Some(Self::NotMet),
            "unclear" | "unsure" | "unknown" => Some(Self::Unclear),
            "not_applicable" | "na" | "n/a" => Some(Self::NotApplicable),
            _ => None,
        }
    }
}

/// One recognized word and its box on the page, in the form kept in the database.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredOcrWord {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl From<&OcrWord> for StoredOcrWord {
    fn from(word: &OcrWord) -> Self {
        let NormRect { x, y, w, h } = word.rect;
        Self {
            text: word.text.clone(),
            x,
            y,
            w,
            h,
        }
    }
}

impl From<StoredOcrWord> for OcrWord {
    fn from(word: StoredOcrWord) -> Self {
        let StoredOcrWord { text, x, y, w, h } = word;
        Self {
            text,
            rect: NormRect { x, y, w, h },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedCitation {
    pub id: String,
    pub chunk_id: String,
    pub page: u32,
    pub quote: String,
    pub rects: Vec<NormRect>,
    pub verified: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriterionAssessment {
    pub id: String,
    pub paper_id: String,
    pub criterion_id: String,
    pub verdict: CriterionVerdict,
    /// For `CriterionKind::OneOf` criteria with `CriterionVerdict::Met`, the canonical option matched.
    #[serde(default)]
    pub matched_option: Option<String>,
    pub note: String,
    pub citations: Vec<VerifiedCitation>,
    pub verified: bool,
    /// Why the citation check failed.
    pub unverified_reason: Option<String>,
    /// Always the opposite of `verified`. SQLite derives it, and `new` sets both together.
    #[serde(default)]
    pub unverified: bool,
    /// The reviewer's own note about the evidence, such as "checked by hand on p. 4".
    #[serde(default)]
    pub verification_note: Option<String>,
    pub updated_at: i64,
}

impl CriterionAssessment {
    /// A new assessment with a fresh ID. It is verified unless `unverified_reason` is given.
    pub fn new(
        paper_id: &str,
        criterion_id: &str,
        verdict: CriterionVerdict,
        note: &str,
        citations: Vec<VerifiedCitation>,
        unverified_reason: Option<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            paper_id: paper_id.to_string(),
            criterion_id: criterion_id.to_string(),
            verdict,
            matched_option: None,
            note: note.to_string(),
            citations,
            verified: unverified_reason.is_none(),
            unverified: unverified_reason.is_some(),
            unverified_reason,
            verification_note: None,
            updated_at: crate::store::now_ts(),
        }
    }

    /// Attach a canonical matched option (for `CriterionKind::OneOf` assessments).
    pub fn with_matched_option(mut self, matched_option: Option<String>) -> Self {
        self.matched_option = matched_option;
        self
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlagPolarity {
    Positive,
    Neutral,
    Negative,
}

impl FlagPolarity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Positive => "positive",
            Self::Neutral => "neutral",
            Self::Negative => "negative",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "positive" => Self::Positive,
            "negative" => Self::Negative,
            _ => Self::Neutral,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Flag {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub polarity: FlagPolarity,
    pub terms: Vec<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlagHit {
    pub flag_id: String,
    pub flag_name: String,
    pub polarity: FlagPolarity,
    pub page: u32,
    pub matched_text: String,
    pub snippet: String,
    pub rects: Vec<NormRect>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    User,
    Assistant,
}

impl ChatRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "assistant" => Self::Assistant,
            _ => Self::User,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Pending,
    Accepted,
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionChangeProposal {
    pub suggested_decision: Decision,
    pub reason: String,
    pub primary_criterion_id: Option<String>,
    pub status: ProposalStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub paper_id: String,
    pub role: ChatRole,
    pub content: String,
    pub citations: Vec<VerifiedCitation>,
    pub decision_proposal: Option<DecisionChangeProposal>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub created_at: i64,
}
