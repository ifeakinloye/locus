//! The open project: its papers, their PDF lifecycle, and what the reviewer and the AI said.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::SharedString;
use locus_ai::ProviderModels;
use locus_core::{
    ChatMessage, Criterion, CriterionAssessment, Decision, DualAgreementStatus, Flag, FlagHit,
    LocusStore, Paper, PaperStatus, Project, ReviewerDecision, ScreenerSlot, ScreeningRun,
    VerifiedCitation, ai_exclusion_criterion, compute_dual_agreement, is_criterion_stale,
};
use locus_pdf::{ExtractedDocument, PdfDocument, ScanCheck};

use crate::ai_bridge::{pair_identities, saved_identity};

/// A paper's PDF, from "only a path is known" to "ready for search, flags and AI".
#[derive(Clone, Default)]
pub enum PdfState {
    #[default]
    Unloaded,
    Opening,
    /// Pages can be drawn. Text is still being extracted.
    Extracting {
        pdf: PdfDocument,
    },
    Ready {
        pdf: PdfDocument,
        text: Arc<ExtractedDocument>,
        scan: ScanCheck,
        /// Scanned pages were recognized, even if no words were found on them.
        from_ocr: bool,
    },
    Error(String),
    /// A study imported without its PDF. There is nothing to open until one is linked.
    Unlinked,
    /// A linked PDF that is no longer present on disk.
    Missing,
}

impl PdfState {
    pub fn ready(pdf: PdfDocument, text: Arc<ExtractedDocument>, from_ocr: bool) -> Self {
        let scan = text.check_if_scanned();
        Self::Ready {
            pdf,
            text,
            scan,
            from_ocr,
        }
    }

    pub fn document(&self) -> Option<&PdfDocument> {
        match self {
            Self::Extracting { pdf } | Self::Ready { pdf, .. } => Some(pdf),
            Self::Unloaded | Self::Opening | Self::Error(_) | Self::Unlinked | Self::Missing => None,
        }
    }

    pub fn text(&self) -> Option<&Arc<ExtractedDocument>> {
        match self {
            Self::Ready { text, .. } => Some(text),
            _ => None,
        }
    }

    pub fn needs_ocr(&self) -> bool {
        matches!(self, Self::Ready { scan, from_ocr: false, .. } if scan.is_likely_scanned)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThinkingKind {
    Reading,
    Quote,
    Criterion,
    Decision,
    Note,
}

/// One thing the model did or is doing, short enough to scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThinkingStep {
    pub kind: ThinkingKind,
    pub source: Option<SharedString>,
    pub title: String,
    pub detail: Option<String>,
    pub done: bool,
}

impl ThinkingStep {
    /// The step on one line.
    #[cfg(test)]
    pub fn label(&self) -> String {
        match &self.detail {
            Some(detail) => format!("{}: {detail}", self.title),
            None => self.title.clone(),
        }
    }
}

/// AI work under way for a paper. Never saved, so quitting mid-run leaves no stuck papers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaperJob {
    Queued,
    Analyzing { steps: Vec<ThinkingStep> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OcrProgress {
    pub done: usize,
    pub total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryStep {
    Undo,
    Redo,
}

/// One paper's record before a change. Settling travels with the decision, so undoing a
/// decision also puts the paper back where it was in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub paper_id: String,
    pub decision: ReviewerDecision,
    pub settled: bool,
}

/// The project's decisions, notes and settling, in the order made, for undo and redo.
#[derive(Debug, Default)]
pub struct History {
    past: Vec<HistoryEntry>,
    future: Vec<HistoryEntry>,
}

impl History {
    pub fn record(&mut self, replaced: HistoryEntry) {
        self.past.push(replaced);
        self.future.clear();
    }

    pub fn peek(&self, step: HistoryStep) -> Option<&HistoryEntry> {
        match step {
            HistoryStep::Undo => self.past.last(),
            HistoryStep::Redo => self.future.last(),
        }
    }

    /// Take the step that `peek` showed. `replaced` is the record it takes the place of.
    pub fn commit(&mut self, step: HistoryStep, replaced: HistoryEntry) {
        match step {
            HistoryStep::Undo => {
                self.past.pop();
                self.future.push(replaced);
            }
            HistoryStep::Redo => {
                self.future.pop();
                self.past.push(replaced);
            }
        }
    }

    /// Drop what was done to a paper that was removed, moved or reset.
    pub fn forget(&mut self, paper_id: &str) {
        self.past.retain(|e| e.paper_id != paper_id);
        self.future.retain(|e| e.paper_id != paper_id);
    }
}

/// What a paper's dot in the list means, most important first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowStatus {
    Decided(Decision),
    Working,
    Blinded,
    Disagreed {
        primary: Decision,
        secondary: Decision,
    },
    Failed,
    Suggested(Decision),
    Unscreened,
}

/// A criterion title without its parenthetical detail.
pub fn brief_title(title: &str) -> &str {
    title.split('(').next().unwrap_or(title).trim()
}

/// The part of a reviewer's record that separates two of its versions.
pub fn changed_part(a: &ReviewerDecision, b: &ReviewerDecision) -> &'static str {
    if a.decision != b.decision {
        "Decision"
    } else if a.exclusion_criterion_id != b.exclusion_criterion_id {
        "Exclusion reason"
    } else {
        "Note"
    }
}

/// Which papers the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListFilter {
    #[default]
    All,
    Unscreened,
    Suggested,
    Unsure,
    Disagreements,
    Outdated,
    MissingPdf,
    HasNotes,
}

impl ListFilter {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Unscreened,
        Self::Suggested,
        Self::Unsure,
        Self::Disagreements,
        Self::Outdated,
        Self::MissingPdf,
        Self::HasNotes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All active",
            Self::Unscreened => "Unscreened",
            Self::Suggested => "AI suggested",
            Self::Unsure => "Unsure",
            Self::Disagreements => "Disagreements",
            Self::Outdated => "Outdated",
            Self::MissingPdf => "Missing PDFs",
            Self::HasNotes => "Has notes",
        }
    }

    pub fn matches(self, entry: &PaperEntry) -> bool {
        let decided = entry.paper.user_decision.is_some();
        let suggested = entry.paper.ai_suggestion.is_some();
        match self {
            Self::All => true,
            Self::Unscreened => !decided && !suggested,
            Self::Suggested => !decided && suggested,
            Self::Unsure => entry.paper.user_decision == Some(Decision::Unsure),
            Self::Disagreements => {
                matches!(entry.agreement(), DualAgreementStatus::Disagreed { .. })
            }
            Self::Outdated => false,
            Self::MissingPdf => {
                matches!(entry.pdf, PdfState::Unlinked | PdfState::Missing | PdfState::Error(_))
            }
            Self::HasNotes => entry.paper.user_note.is_some(),
        }
    }

    pub fn matches_with_blinding(self, entry: &PaperEntry, blinded: bool) -> bool {
        if blinded && matches!(self, Self::Disagreements | Self::Suggested) {
            return false;
        }
        self.matches(entry)
    }
}

/// The order of the list. Pinned papers come first in every order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListSort {
    /// Unresolved screener disagreements first, then the order papers were added.
    #[default]
    Default,
    Author, Title, Journal, Date,
    NeedsReview,
    Disagreements,
}

impl ListSort {
    pub const ALL: [Self; 7] = [
        Self::Default,
        Self::Author, Self::Title,Self::Journal,Self::Date,
        Self::NeedsReview,
        Self::Disagreements,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Author => "Author", Self::Title=>"Title", Self::Journal=>"Journal",Self::Date=>"Newest published",
            Self::NeedsReview => "Needs review first",
            Self::Disagreements => "Disagreements first",
        }
    }

    /// Whether the order shown is the reviewer's own, with nothing but groups on top of it.
    fn is_manual(self) -> bool {
        matches!(self, Self::Default | Self::Disagreements)
    }

    fn rank(self, entry: &PaperEntry) -> (u8, String) {
        self.rank_for(entry, false)
    }

    fn rank_for(self, entry: &PaperEntry, blinded: bool) -> (u8, String) {
        let status = entry.status_for(blinded);
        let disagreed = matches!(status, RowStatus::Disagreed { .. });
        match self {
            Self::Default | Self::Disagreements => (u8::from(!disagreed), String::new()),
            Self::Title => (0, entry.display_title().to_lowercase()),
            Self::Author | Self::Journal | Self::Date => {
                let key = match self {
                    Self::Author => entry.paper.authors_year.as_deref(),
                    Self::Journal => entry.paper.journal.as_deref(),
                    _ => entry.paper.published_date.as_deref(),
                };
                match key {
                    None => (1,entry.display_title().to_lowercase()),
                    Some(date) if self == Self::Date => {
                        let digits = date.replace('-', "");
                        let date = format!("{digits:0<8}").parse::<u32>().unwrap_or_default();
                        (0,format!("{:08}",99_999_999u32.saturating_sub(date)))
                    }
                    Some(value)=>(0,value.to_lowercase()),
                }
            }
            Self::NeedsReview => {
                let rank = match status {
                    RowStatus::Disagreed { .. } => 0,
                    RowStatus::Failed => 1,
                    RowStatus::Suggested(Decision::Unsure)
                    | RowStatus::Decided(Decision::Unsure) => 2,
                    RowStatus::Suggested(_) => 3,
                    RowStatus::Working | RowStatus::Blinded | RowStatus::Unscreened => 4,
                    RowStatus::Decided(_) => 5,
                };
                (rank, String::new())
            }
        }
    }
}

/// Which settled papers the Settled section shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettledFilter {
    #[default]
    All,
    Include,
    Exclude,
    Unsure,
    Undecided,
}

impl SettledFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Include,
        Self::Exclude,
        Self::Unsure,
        Self::Undecided,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All settled",
            Self::Include => "Included",
            Self::Exclude => "Excluded",
            Self::Unsure => "Unsure",
            Self::Undecided => "Undecided",
        }
    }

    pub fn matches(self, entry: &PaperEntry) -> bool {
        let decision = entry.paper.user_decision;
        match self {
            Self::All => true,
            Self::Include => decision == Some(Decision::Include),
            Self::Exclude => decision == Some(Decision::Exclude),
            Self::Unsure => decision == Some(Decision::Unsure),
            Self::Undecided => decision.is_none(),
        }
    }
}

/// The list as drawn: active papers, then the settled ones below them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub active: Vec<usize>,
    pub settled: Vec<usize>,
}

#[derive(Clone)]
pub struct PaperEntry {
    pub paper: Paper,
    pub pdf: PdfState,
    pub ocr: Option<OcrProgress>,
    pub job: Option<PaperJob>,
    pub assessments: Vec<CriterionAssessment>,
    pub primary_run: Option<ScreeningRun>,
    pub secondary_run: Option<ScreeningRun>,
    pub flag_hits: Vec<FlagHit>,
    pub chat: Vec<ChatMessage>,
    pub renamed_at: Option<std::time::Instant>,
}

impl PaperEntry {
    pub fn new(paper: Paper) -> Self {
        let pdf = if paper.file_path.is_empty() {
            PdfState::Unlinked
        } else {
            PdfState::Unloaded
        };
        Self {
            paper,
            pdf,
            ocr: None,
            job: None,
            assessments: Vec::new(),
            primary_run: None,
            secondary_run: None,
            flag_hits: Vec::new(),
            chat: Vec::new(), renamed_at: None,
        }
    }

    pub fn load(store: &LocusStore, paper: Paper) -> locus_core::Result<Self> {
        let mut entry = Self::new(paper);
        entry.assessments = store.list_assessments(&entry.paper.id)?;
        entry.chat = store.list_chat_messages(&entry.paper.id)?;
        for run in store.list_screening_runs(&entry.paper.id)? {
            match run.screener_slot {
                ScreenerSlot::Primary => entry.primary_run = Some(run),
                ScreenerSlot::Secondary => entry.secondary_run = Some(run),
            }
        }
        Ok(entry)
    }

    pub fn reviewer_decision(&self) -> ReviewerDecision {
        ReviewerDecision {
            decision: self.paper.user_decision,
            exclusion_criterion_id: self.paper.user_exclusion_criterion_id.clone(),
            note: self.paper.user_note.clone(),
        }
    }

    /// The paper's full title, or the one it was imported under.
    pub fn display_title(&self) -> &str {
        self.paper
            .full_title
            .as_deref()
            .unwrap_or(&self.paper.title)
    }

    /// "Author et al., Year. Title", or only the title when the authors are not known.
    pub fn citation_text(&self) -> String {
        [self.paper.authors_year.as_deref(),Some(self.display_title()),self.paper.journal.as_deref()]
           .into_iter().flatten().collect::<Vec<_>>().join(". ")
    }

    fn mentions(&self, query: &str) -> bool {
        let paper = &self.paper;
        let filename = std::path::Path::new(&paper.file_path).file_name().and_then(|s| s.to_str());
        let fields = [("title",Some(self.display_title())),("author",paper.authors.as_deref()),
            ("author",paper.authors_year.as_deref()),("journal",paper.journal.as_deref()),
            ("date",paper.published_date.as_deref()),("file",Some(&paper.title)),
            ("file",filename),("file",paper.original_file_name.as_deref())];
        query.split_whitespace().all(|word| {
            let (field, term) = match word.split_once(':') {
                Some(("year",term))=>("date",term),
                Some((key @ ("author"|"title"|"journal"|"date"|"file"),term))=>(key,term),
                _=>("",word),
            };
            fields.iter().any(|(key,value)| (field.is_empty() || field==*key) && value.is_some_and(|v|v.to_lowercase().contains(term)))
        })
    }

    pub fn apply_reviewer_decision(&mut self, new: ReviewerDecision) {
        self.paper.exclusion_reason_cleared = new.clears_exclusion_reason();
        self.paper.user_decision = new.decision;
        self.paper.user_exclusion_criterion_id = new.exclusion_criterion_id;
        self.paper.user_note = new.note;
    }

    /// The criterion the reviewer excluded the paper on. The AI's own reason never stands in.
    pub fn exclusion_reason<'a>(&self, criteria: &'a [Criterion]) -> Option<&'a Criterion> {
        let id = self.paper.user_exclusion_criterion_id.as_ref()?;
        criteria.iter().find(|c| c.id == *id)
    }

    pub fn agreement(&self) -> DualAgreementStatus {
        compute_dual_agreement(self.primary_run.as_ref(), self.secondary_run.as_ref())
    }

    /// The two screeners disagree and the reviewer has not settled it.
    pub fn disagreed(&self) -> bool {
        matches!(self.status(), RowStatus::Disagreed { .. })
    }

    /// Whether the paper has any AI screening evidence or suggestions recorded.
    pub fn has_ai_evidence(&self) -> bool {
        self.paper.ai_suggestion.is_some()
            || !self.assessments.is_empty()
            || self.primary_run.is_some()
            || self.secondary_run.is_some()
    }

    pub fn status(&self) -> RowStatus {
        if let Some(decision) = self.paper.user_decision {
            return RowStatus::Decided(decision);
        }
        if self.job.is_some() {
            return RowStatus::Working;
        }
        if let DualAgreementStatus::Disagreed { primary, secondary } = self.agreement() {
            return RowStatus::Disagreed { primary, secondary };
        }
        if self.paper.status == PaperStatus::Error {
            return RowStatus::Failed;
        }
        match self.paper.ai_suggestion {
            Some(suggestion) => RowStatus::Suggested(suggestion),
            None => RowStatus::Unscreened,
        }
    }

    /// Status with AI verdicts and disagreements masked when blinded.
    pub fn status_for(&self, blinded: bool) -> RowStatus {
        let status = self.status();
        if blinded
            && matches!(
                status,
                RowStatus::Suggested(_) | RowStatus::Disagreed { .. }
            )
            || (blinded && status == RowStatus::Unscreened && self.has_ai_evidence())
        {
            RowStatus::Blinded
        } else {
            status
        }
    }

    /// What the paper's dot in the list means, in words.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn status_label(&self, criteria: &[Criterion], catalog: &ProviderModels) -> String {
        self.status_label_for(criteria, catalog, false)
    }

    pub fn status_label_for(
        &self,
        criteria: &[Criterion],
        catalog: &ProviderModels,
        blinded: bool,
    ) -> String {
        match self.status_for(blinded) {
            RowStatus::Decided(Decision::Include) => "Included by you".into(),
            RowStatus::Decided(Decision::Unsure) => "Marked unsure by you".into(),
            RowStatus::Decided(Decision::Exclude) => match self.exclusion_reason(criteria) {
                Some(c) => format!("Excluded by you — {}", brief_title(&c.title)),
                None => "Excluded by you".into(),
            },
            RowStatus::Working => "Analyzing paper".into(),
            RowStatus::Blinded => "Analyzed — AI hidden until you decide".into(),
            RowStatus::Disagreed { .. } => match (&self.primary_run, &self.secondary_run) {
                (Some(p), Some(s)) => {
                    let [first, second] = pair_identities(
                        saved_identity(catalog, &p.provider, Some(&p.model)),
                        saved_identity(catalog, &s.provider, Some(&s.model)),
                    );
                    format!("{} and {} disagreed", first.name, second.name)
                }
                _ => "The two screeners disagreed".into(),
            },
            RowStatus::Failed => "Analysis failed".into(),
            RowStatus::Suggested(decision) => {
                format!("Suggestion: {}", self.suggestion_label(decision, criteria))
            }
            RowStatus::Unscreened => "Not screened yet".into(),
        }
    }

    /// The AI's decision, with the criterion an exclusion rests on.
    pub fn suggestion_label(&self, decision: Decision, criteria: &[Criterion]) -> String {
        let reason = (decision == Decision::Exclude)
            .then(|| ai_exclusion_criterion(criteria, &self.assessments, &self.paper))
            .flatten();
        match reason {
            Some(c) => format!("{} ({})", decision.label(), brief_title(&c.title)),
            None => decision.label().into(),
        }
    }

    /// Citations worth marking on the PDF: the criteria evidence, then the chat's.
    pub fn citations(&self) -> impl Iterator<Item = &VerifiedCitation> {
        self.assessments
            .iter()
            .flat_map(|a| &a.citations)
            .chain(self.chat.iter().flat_map(|m| &m.citations))
    }

    /// The passage to show first: the evidence against the paper, or else any evidence.
    pub fn opening_citation(&self) -> Option<&VerifiedCitation> {
        let failed = |a: &&CriterionAssessment| {
            a.verdict == locus_core::CriterionVerdict::NotMet && !a.citations.is_empty()
        };
        self.assessments
            .iter()
            .find(failed)
            .or_else(|| self.assessments.iter().find(|a| !a.citations.is_empty()))
            .and_then(|a| a.citations.first())
    }
}

pub struct Workspace {
    pub project: Project,
    /// In protocol order.
    pub criteria: Vec<Criterion>,
    pub flags: Vec<Flag>,
    pub papers: Vec<PaperEntry>,
    pub selected: usize,
    pub history: History,
}

impl Workspace {
    pub fn load(
        store: &LocusStore,
        project: Project,
        last_paper_id: Option<&str>,
    ) -> locus_core::Result<Self> {
        let papers = store
            .list_papers(&project.id)?
            .into_iter()
            .map(|paper| PaperEntry::load(store, paper))
            .collect::<locus_core::Result<Vec<_>>>()?;
        let selected = last_paper_id
            .and_then(|id| papers.iter().position(|e| e.paper.id == id))
            .unwrap_or(0);
        Ok(Self {
            criteria: store.list_criteria(&project.id)?,
            flags: store.list_flags(&project.id)?,
            project,
            papers,
            selected,
            history: History::default(),
        })
    }

    pub fn current(&self) -> Option<&PaperEntry> {
        self.papers.get(self.selected)
    }

    pub fn paper(&self, id: &str) -> Option<&PaperEntry> {
        self.papers.iter().find(|e| e.paper.id == id)
    }

    pub fn paper_mut(&mut self, id: &str) -> Option<&mut PaperEntry> {
        self.papers.iter_mut().find(|e| e.paper.id == id)
    }

    pub fn has_approved_criteria(&self) -> bool {
        self.criteria.iter().any(|c| c.approved)
    }

    pub fn is_blinded(&self, entry: &PaperEntry, revealed: &HashSet<String>) -> bool {
        self.project.hide_ai_until_decided
            && entry.paper.user_decision.is_none()
            && !revealed.contains(&entry.paper.id)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn has_disagreements(&self) -> bool {
        self.has_disagreements_with_revealed(&HashSet::new())
    }

    pub fn has_disagreements_with_revealed(&self, revealed: &HashSet<String>) -> bool {
        self.papers
            .iter()
            .any(|e| ListFilter::Disagreements.matches_with_blinding(e, self.is_blinded(e, revealed)))
    }

    /// True when a screened paper's run predates any current approved criterion's `updated_at`
    /// or when approved criteria were added or removed since the paper's assessments were recorded.
    #[allow(dead_code)]
    pub fn is_paper_outdated(
        &self,
        paper_id: &str,
        criterion_updated_times: &HashMap<String, i64>,
    ) -> bool {
        let Some(entry) = self.paper(paper_id) else {
            return false;
        };
        let approved_ids: HashSet<&str> = self
            .criteria
            .iter()
            .filter(|c| c.approved)
            .map(|c| c.id.as_str())
            .collect();
        is_entry_outdated(entry, &approved_ids, criterion_updated_times)
    }

    /// All screened papers that are outdated relative to the current approved criteria.
    pub fn outdated_paper_ids(&self, criterion_updated_times: &HashMap<String, i64>) -> Vec<String> {
        let approved_ids: HashSet<&str> = self
            .criteria
            .iter()
            .filter(|c| c.approved)
            .map(|c| c.id.as_str())
            .collect();
        if approved_ids.is_empty() {
            return Vec::new();
        }
        self.papers
            .iter()
            .filter(|entry| is_entry_outdated(entry, &approved_ids, criterion_updated_times))
            .map(|entry| entry.paper.id.clone())
            .collect()
    }

    /// Every paper in list order, settled or not.
    pub fn ordered(&self, sort: ListSort) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.papers.len()).collect();
        order.sort_by_cached_key(|&i| {
            let entry = &self.papers[i];
            (!entry.paper.pinned, sort.rank(entry))
        });
        order
    }

    pub fn listing(&self, filter: ListFilter, sort: ListSort, query: &str) -> Listing {
        self.listing_with_times(filter, sort, query, &HashMap::new())
    }

    pub fn listing_with_times(
        &self,
        filter: ListFilter,
        sort: ListSort,
        query: &str,
        criterion_updated_times: &HashMap<String, i64>,
    ) -> Listing {
        self.listing_with_blinding(filter, sort, query, criterion_updated_times, &HashSet::new())
    }

    pub fn listing_with_blinding(
        &self,
        filter: ListFilter,
        sort: ListSort,
        query: &str,
        criterion_updated_times: &HashMap<String, i64>,
        revealed: &HashSet<String>,
    ) -> Listing {
        let query = query.trim().to_lowercase();
        let approved_ids: HashSet<&str> = if filter == ListFilter::Outdated {
            self.criteria
                .iter()
                .filter(|c| c.approved)
                .map(|c| c.id.as_str())
                .collect()
        } else {
            HashSet::new()
        };
        let mut order: Vec<usize> = (0..self.papers.len()).collect();
        order.sort_by_cached_key(|&i| {
            let entry = &self.papers[i];
            let blinded = self.is_blinded(entry, revealed);
            (!entry.paper.pinned, sort.rank_for(entry, blinded))
        });
        let (settled, active) = order
            .into_iter()
            .filter(|&i| {
                let entry = &self.papers[i];
                let blinded = self.is_blinded(entry, revealed);
                let matches_filter = if filter == ListFilter::Outdated {
                    is_entry_outdated(entry, &approved_ids, criterion_updated_times)
                } else {
                    filter.matches_with_blinding(entry, blinded)
                };
                matches_filter && (query.is_empty() || entry.mentions(&query))
            })
            .partition(|&i| self.papers[i].paper.settled);
        Listing { active, settled }
    }

    /// The manual order, as indices into `papers`, once `dragged` is dropped next to
    /// `neighbor`, below it if `below`.
    pub fn arranged(
        &self,
        sort: ListSort,
        dragged: usize,
        neighbor: usize,
        below: bool,
    ) -> Option<Vec<usize>> {
        let mut order: Vec<usize> = (0..self.papers.len()).collect();
        // Dragging in another sort keeps what was on screen.
        if !sort.is_manual() {
            order.sort_by_cached_key(|&i| sort.rank(&self.papers[i]));
        }
        order.retain(|&i| i != dragged);
        let at = order.iter().position(|&i| i == neighbor)?;
        order.insert(at + usize::from(below), dragged);
        Some(order)
    }

    /// Put the papers in the order `arranged` gave, keeping the same one selected.
    pub fn apply_order(&mut self, order: &[usize]) {
        let selected = self.current().map(|e| e.paper.id.clone());
        let mut papers: Vec<_> = std::mem::take(&mut self.papers)
            .into_iter()
            .map(Some)
            .collect();
        self.papers = order.iter().filter_map(|&i| papers[i].take()).collect();
        for (position, entry) in self.papers.iter_mut().enumerate() {
            entry.paper.position = position as i32;
        }
        self.selected = selected
            .and_then(|id| self.papers.iter().position(|e| e.paper.id == id))
            .unwrap_or(0);
    }

    pub fn progress_label(&self) -> String {
        let count = |filter: ListFilter| self.papers.iter().filter(|e| filter.matches(e)).count();
        let decided = self
            .papers
            .iter()
            .filter(|e| e.paper.user_decision.is_some())
            .count();
        format!(
            "{decided} decided, {} suggested, {} unscreened",
            count(ListFilter::Suggested),
            count(ListFilter::Unscreened)
        )
    }

    /// Active papers with a reachable PDF, no AI result, no reviewer decision and no work under way.
    pub fn waiting_for_ai(&self) -> Vec<String> {
        self.papers
            .iter()
            .filter(|e| ListFilter::Unscreened.matches(e) && e.job.is_none())
            .filter(|e| {
                !e.paper.settled
                    && !e.paper.file_path.is_empty()
                    && !matches!(e.pdf, PdfState::Missing)
            })
            .map(|e| e.paper.id.clone())
            .collect()
    }

    /// The paper to read next in the background: the closest unread one to the selection.
    pub fn next_to_warm(&self, radius: usize) -> Option<&str> {
        self.papers
            .iter()
            .enumerate()
            .filter(|(idx, e)| {
                matches!(e.pdf, PdfState::Unloaded) && idx.abs_diff(self.selected) <= radius
            })
            .min_by_key(|(idx, _)| idx.abs_diff(self.selected))
            .map(|(_, e)| e.paper.id.as_str())
    }

    /// Free PDFs far from the selection, so memory does not grow with the project.
    pub fn release_distant(&mut self, radius: usize) {
        for (idx, entry) in self.papers.iter_mut().enumerate() {
            let idle = matches!(entry.pdf, PdfState::Ready { .. }) && entry.ocr.is_none();
            if idle && idx.abs_diff(self.selected) > radius {
                entry.pdf = PdfState::Unloaded;
            }
        }
    }
}

fn is_entry_outdated(
    entry: &PaperEntry,
    approved_ids: &HashSet<&str>,
    criterion_updated_times: &HashMap<String, i64>,
) -> bool {
    let screened = entry.paper.last_analyzed_at.is_some()
        || !entry.assessments.is_empty()
        || entry.primary_run.is_some()
        || entry.secondary_run.is_some();
    if !screened || approved_ids.is_empty() {
        return false;
    }
    if approved_ids.iter().any(|&cid| {
        criterion_updated_times
            .get(cid)
            .is_some_and(|&updated| is_criterion_stale(updated, entry.paper.last_analyzed_at))
    }) {
        return true;
    }
    let assessed_ids: HashSet<&str> = entry
        .assessments
        .iter()
        .map(|a| a.criterion_id.as_str())
        .collect();
    if assessed_ids.iter().any(|id| !approved_ids.contains(id)) {
        return true;
    }
    approved_ids.iter().any(|id| !assessed_ids.contains(id))
}

#[cfg(test)]
pub mod tests {
    use locus_core::CriterionKind;

    use super::*;

    pub fn screening_run(paper_id: &str, slot: ScreenerSlot, decision: Decision) -> ScreeningRun {
        ScreeningRun {
            id: uuid::Uuid::new_v4().to_string(),
            paper_id: paper_id.into(),
            screener_slot: slot,
            provider: if slot == ScreenerSlot::Primary {
                "claude"
            } else {
                "codex"
            }
            .into(),
            model: "test-model".into(),
            suggested_decision: decision,
            reason: "Because".into(),
            primary_criterion_id: None,
            assessments: Vec::new(),
            input_tokens: 10,
            output_tokens: 5,
            cost_usd: None,
            duration_ms: 1,
            created_at: 0,
        }
    }

    fn workspace(paper_count: usize) -> Workspace {
        let store = LocusStore::open_in_memory().unwrap();
        let project = store.create_project("Review", "").unwrap();
        store
            .add_criterion(&project.id, "Adults", "", CriterionKind::Inclusion, true)
            .unwrap();
        for i in 0..paper_count {
            store
                .add_paper(&project.id, &format!("Paper {i}"), "/none.pdf", 1)
                .unwrap();
        }
        Workspace::load(&store, project, None).unwrap()
    }

    fn decision(d: Decision) -> ReviewerDecision {
        ReviewerDecision {
            decision: Some(d),
            ..Default::default()
        }
    }

    fn record(d: Decision) -> HistoryEntry {
        HistoryEntry {
            paper_id: "p".into(),
            decision: decision(d),
            settled: d != Decision::Unsure,
        }
    }

    #[test]
    fn undo_and_redo_walk_the_same_path_and_a_new_decision_ends_redo() {
        let mut history = History::default();
        assert_eq!(history.peek(HistoryStep::Undo), None);

        history.record(HistoryEntry {
            paper_id: "p".into(),
            decision: ReviewerDecision::default(),
            settled: false,
        });
        history.record(record(Decision::Include));
        // Current is Exclude.
        assert_eq!(
            history.peek(HistoryStep::Undo),
            Some(&record(Decision::Include))
        );
        history.commit(HistoryStep::Undo, record(Decision::Exclude));
        assert_eq!(
            history.peek(HistoryStep::Redo),
            Some(&record(Decision::Exclude))
        );
        history.commit(HistoryStep::Redo, record(Decision::Include));
        assert_eq!(
            history.peek(HistoryStep::Undo),
            Some(&record(Decision::Include))
        );

        history.commit(HistoryStep::Undo, record(Decision::Exclude));
        history.record(record(Decision::Include));
        assert_eq!(history.peek(HistoryStep::Redo), None);
    }

    #[test]
    fn filters_follow_the_ai_and_the_reviewer_separately() {
        let mut ws = workspace(4);
        ws.papers[1].paper.ai_suggestion = Some(Decision::Exclude);
        ws.papers[2].paper.ai_suggestion = Some(Decision::Exclude);
        ws.papers[2].paper.user_decision = Some(Decision::Include);
        ws.papers[2].paper.settled = true;
        ws.papers[3].primary_run =
            Some(screening_run("x", ScreenerSlot::Primary, Decision::Include));
        ws.papers[3].secondary_run = Some(screening_run(
            "x",
            ScreenerSlot::Secondary,
            Decision::Exclude,
        ));
        ws.papers[3].paper.ai_suggestion = Some(Decision::Include);

        let shown = |ws: &Workspace, filter| {
            let listing = ws.listing(filter, ListSort::Default, "");
            (listing.active, listing.settled)
        };
        assert_eq!(shown(&ws, ListFilter::All), (vec![3, 0, 1], vec![2]));
        assert_eq!(shown(&ws, ListFilter::Unscreened), (vec![0], vec![]));
        assert_eq!(shown(&ws, ListFilter::Suggested), (vec![3, 1], vec![]));
        assert_eq!(shown(&ws, ListFilter::Disagreements), (vec![3], vec![]));
        let search = ws.listing(ListFilter::All, ListSort::Default, " PAPER 2 ");
        assert_eq!((search.active, search.settled), (vec![], vec![2]));
        assert!(ws.has_disagreements());
        assert_eq!(ws.papers[2].status(), RowStatus::Decided(Decision::Include));
        assert_eq!(
            ws.papers[3].status(),
            RowStatus::Disagreed {
                primary: Decision::Include,
                secondary: Decision::Exclude
            }
        );
    }

    #[test]
    fn pinned_papers_lead_every_order() {
        let mut ws = workspace(3);
        ws.papers[0].paper.authors_year = Some("Zed, 2020".into());
        ws.papers[1].paper.authors_year = Some("Abe, 2021".into());
        ws.papers[2].paper.authors_year = Some("Moe, 2019".into());
        ws.papers[0].paper.pinned = true;
        assert_eq!(ws.ordered(ListSort::Default), [0, 1, 2]);
        assert_eq!(ws.ordered(ListSort::Author), [0, 1, 2]);
        ws.papers[0].paper.pinned = false;
        ws.papers[2].paper.pinned = true;
        assert_eq!(ws.ordered(ListSort::Default), [2, 0, 1]);
        assert_eq!(ws.ordered(ListSort::Author), [2, 1, 0]);
    }

    #[test]
    fn a_dropped_paper_goes_beside_its_neighbor() {
        let mut ws = workspace(4);
        ws.papers[2].paper.pinned = true;
        let order = ws.arranged(ListSort::Default, 3, 0, false).unwrap();
        assert_eq!(order, [3, 0, 1, 2], "the pinned paper keeps its own place");
        let order = ws.arranged(ListSort::Default, 0, 3, true).unwrap();
        assert_eq!(order, [1, 2, 3, 0]);
    }

    #[test]
    fn warms_nearest_papers_first_and_stays_inside_the_radius() {
        let mut ws = workspace(6);
        ws.selected = 3;
        ws.papers[3].pdf = PdfState::Opening;
        let id = |ws: &Workspace, i: usize| ws.papers[i].paper.id.clone();
        assert_eq!(ws.next_to_warm(1), Some(id(&ws, 2).as_str()));
        ws.papers[2].pdf = PdfState::Error("bad".into());
        assert_eq!(ws.next_to_warm(1), Some(id(&ws, 4).as_str()));
        ws.papers[4].pdf = PdfState::Opening;
        assert_eq!(ws.next_to_warm(1), None);
    }

    #[test]
    fn bibliography_sorts_and_fielded_search_match_metadata_and_original_filenames() {
        let mut ws = workspace(3);
        ws.papers[0].paper.title = "raw_001".into();
        ws.papers[0].paper.file_path = "/proj/Smith – Air quality – Lancet – 2024-03-09.pdf".into();
        ws.papers[0].paper.original_file_name = Some("12345.pdf".into());
        ws.papers[0].paper.full_title = Some("Air quality in schools".into());
        ws.papers[0].paper.authors = Some("Anne Smith; Brian Li".into());
        ws.papers[0].paper.authors_year = Some("Smith & Li, 2024".into());
        ws.papers[0].paper.journal = Some("Lancet".into());
        ws.papers[0].paper.published_date = Some("2024-03-09".into());

        ws.papers[1].paper.full_title = Some("Zebra trial".into());
        ws.papers[1].paper.authors = Some("Carlos Alvarez".into());
        ws.papers[1].paper.authors_year = Some("Alvarez, 2025".into());
        ws.papers[1].paper.journal = Some("BMJ".into());
        ws.papers[1].paper.published_date = Some("2025-01".into());

        ws.papers[2].paper.title = "Untitled scan".into();

        assert_eq!(ws.ordered(ListSort::Author), [1, 0, 2]);
        assert_eq!(ws.ordered(ListSort::Title), [0, 2, 1]);
        assert_eq!(ws.ordered(ListSort::Journal), [1, 0, 2]);
        assert_eq!(ws.ordered(ListSort::Date), [1, 0, 2]);

        let by_field = ws.listing(ListFilter::All, ListSort::Default, "journal:lancet author:li year:2024");
        assert_eq!(by_field.active, [0]);
        let by_orig = ws.listing(ListFilter::All, ListSort::Default, "file:12345");
        assert_eq!(by_orig.active, [0]);
        let miss = ws.listing(ListFilter::All, ListSort::Default, "journal:bmj author:li");
        assert!(miss.active.is_empty());
    }
}
