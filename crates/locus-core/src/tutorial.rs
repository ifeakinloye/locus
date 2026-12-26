//! The tutorial project: three invented papers, their saved AI results and offline answers.
//!
//! Nothing here calls a provider. Every quote is found in the generated PDF by the same check
//! that real screening uses, and one that is missing is an error.

use std::path::Path;
use std::sync::Arc;

use locus_pdf::{ExtractedDocument, PdfDocument};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::demo::{ScriptedReply, generate_academic_pdf};
use crate::dual_screening::{ScreenerSlot, ScreeningRun};
use crate::error::{LocusError, Result};
use crate::models::{
    Criterion, CriterionAssessment, CriterionKind, CriterionVerdict, Decision,
    DecisionChangeProposal, FlagPolarity, ProposalStatus, VerifiedCitation,
};
use crate::store::LocusStore;

/// Saved in `app_prefs`.
pub const TUTORIAL_PREF: &str = "tutorial_v1";
pub const STARTER_QUESTION: &str = "Does this trial report results?";

/// The papers, in the order they are screened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lesson {
    /// The AI is right. Check its quote.
    Verify,
    /// The AI is wrong, though its quote is real. Catch it.
    Catch,
    /// Two screeners disagree. Judge between them. The list puts this first and a decision
    /// moves to the paper below, so it is reached last.
    Compare,
}

impl Lesson {
    pub const ALL: [Self; 3] = [Self::Verify, Self::Catch, Self::Compare];
}

/// Which saved rows are the tutorial. Everything else about it is read from those rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TutorialRecord {
    pub project_id: String,
    /// By `Lesson`.
    pub paper_ids: [String; 3],
    /// The "Protocol only" flag.
    pub flag_id: String,
    /// The reviewer closed the notes.
    #[serde(default)]
    pub notes_hidden: bool,
}

impl TutorialRecord {
    pub fn load(store: &LocusStore) -> Option<Self> {
        let json = store.get_pref(TUTORIAL_PREF).ok()??;
        let record: Self = serde_json::from_str(&json).ok()?;
        store.get_project(&record.project_id).ok()??;
        Some(record)
    }

    pub fn save(&self, store: &LocusStore) -> Result<()> {
        store.set_pref(TUTORIAL_PREF, &serde_json::to_string(self)?)
    }

    pub fn lesson(&self, paper_id: &str) -> Option<Lesson> {
        let at = self.paper_ids.iter().position(|id| id == paper_id)?;
        Some(Lesson::ALL[at])
    }
}

const PROTOCOL: &str = "Include randomized controlled trials of live video therapy for adolescents aged 12 to 17 with generalized anxiety, with results on a validated anxiety scale.";

/// Title and description, in `Topic` order.
const CRITERIA: [(&str, &str); 4] = [
    (
        "Ages 12 to 17",
        "Participants are aged 12 to 17, or a separate group in that range is reported.",
    ),
    (
        "Randomized controlled trial",
        "Participants are randomly assigned to groups.",
    ),
    (
        "Live video therapy",
        "A therapist delivers sessions by live video.",
    ),
    (
        "Reports anxiety scores",
        "Results are reported on a validated scale such as GAD-7 or SCARED.",
    ),
];
const AGE: usize = 0;
const OUTCOME: usize = 3;

type Section = (&'static str, &'static [&'static str]);
type Quote = (&'static str, &'static str);
type Finding = (CriterionVerdict, &'static str, Quote);

struct PaperText {
    slug: &'static str,
    label: &'static str,
    title: &'static str,
    authors: &'static str,
    journal: &'static str,
    pages: &'static [&'static [Section]],
}

const PAPERS: [PaperText; 3] = [
    PaperText {
        slug: "ritter_2024",
        label: "Ritter et al., 2024",
        title: "Video-Delivered Cognitive Behavioral Therapy for Generalized Anxiety in Community Clinics: A Randomized Controlled Trial",
        authors: "J. Ritter, A. Osman, C. Dufour",
        journal: "Journal of Digital Psychiatry, 2024, 18(3), 112-124",
        pages: &[
            &[
                (
                    "Abstract",
                    &[
                        "Anxiety disorders are common, and waiting lists for therapy are long. We tested whether live video sessions with a therapist reduce anxiety when offered through community clinics.",
                        "In a two-arm randomized controlled trial, 286 participants received twelve weeks of video therapy or usual care. Anxiety was measured with the GAD-7.",
                    ],
                ),
                (
                    "Background",
                    &[
                        "Video sessions remove travel and can shorten waits. Earlier trials were small, and few measured outcomes beyond the end of treatment.",
                    ],
                ),
            ],
            &[
                (
                    "Participants",
                    &[
                        "Participants were adults aged 18 to 64 years with generalized anxiety disorder. No one under 18 was enrolled at any clinic.",
                    ],
                ),
                (
                    "Treatment",
                    &[
                        "Licensed psychologists delivered twelve weekly 50-minute sessions by live video, following a published manual.",
                    ],
                ),
                (
                    "Results",
                    &[
                        "At week 12, GAD-7 scores fell by 5.2 points with video therapy and by 1.9 points with usual care. The difference remained at week 24.",
                    ],
                ),
            ],
        ],
    },
    PaperText {
        slug: "okafor_2025",
        label: "Okafor et al., 2025",
        title: "Live Video Therapy for Adolescents With Generalized Anxiety: The BRIDGE Trial",
        authors: "C. Okafor, E. Takahashi, R. Morales",
        journal: "Trials in Child Health, 2025, 9(1), 44-52",
        pages: &[
            &[(
                "Abstract",
                &[
                    "Many adolescents with generalized anxiety disorder never reach a therapist. BRIDGE is a randomized controlled trial of live video cognitive behavioral therapy offered through secondary schools.",
                    "Adolescents aged 12 to 17 years are allocated to ten weekly video sessions or to usual school counseling. The primary outcome is SCARED score at week 10.",
                ],
            )],
            &[
                (
                    "Status",
                    &[
                        "This study protocol was approved in January 2025. Recruitment has not started, and no results are available.",
                    ],
                ),
                (
                    "Planned analysis",
                    &[
                        "We plan to enroll 216 adolescents from twelve schools. Groups will be compared at week 10 with a mixed model.",
                    ],
                ),
            ],
        ],
    },
    PaperText {
        slug: "mendez_2025",
        label: "Mendez et al., 2025",
        title: "Video Therapy for Anxiety in Adolescents and Young Adults: A Multicenter Randomized Trial",
        authors: "L. Mendez, P. Osei, D. Kowalczyk",
        journal: "European Journal of Youth Mental Health, 2025, 34(2), 201-214",
        pages: &[
            &[(
                "Abstract",
                &[
                    "Young people often move between child and adult services while still in treatment. We compared live video therapy with relaxation counseling across eight outpatient clinics.",
                    "Participants were aged 14 to 24 years (N = 188) and were randomized one to one. Anxiety was measured with the SCARED at 12 weeks.",
                ],
            )],
            &[
                (
                    "Methods",
                    &[
                        "This was a multicenter randomized controlled trial. Therapists delivered eight weekly 45-minute sessions by live video.",
                    ],
                ),
                (
                    "Results by age",
                    &[
                        "Results are reported separately for adolescents aged 14 to 17 years (n = 94) and for young adults aged 18 to 24 years (n = 94).",
                        "Among adolescents, SCARED scores fell by 8.1 points more with video therapy than with counseling.",
                    ],
                ),
            ],
        ],
    },
];

/// One screener's result: decision, reason, the criterion it names, and a finding for each.
struct Screened {
    decision: Decision,
    reason: &'static str,
    primary: Option<usize>,
    findings: [Finding; 4],
}

use CriterionVerdict::{Met, NotMet};

const VERIFY: Screened = Screened {
    decision: Decision::Exclude,
    reason: "Enrolled adults aged 18 to 64 only.",
    primary: Some(AGE),
    findings: [
        (
            NotMet,
            "Everyone enrolled was 18 or older.",
            ("p2_c1", "Participants were adults aged 18 to 64 years"),
        ),
        (
            Met,
            "Two groups, randomly assigned.",
            ("p1_c1", "two-arm randomized controlled trial"),
        ),
        (
            Met,
            "Twelve weekly live video sessions.",
            ("p2_c1", "twelve weekly 50-minute sessions by live video"),
        ),
        (
            Met,
            "Reports GAD-7 scores at week 12.",
            (
                "p2_c1",
                "GAD-7 scores fell by 5.2 points with video therapy",
            ),
        ),
    ],
};

const COMPARE_DESIGN: Finding = (
    Met,
    "Randomized across eight clinics.",
    ("p2_c1", "multicenter randomized controlled trial"),
);
const COMPARE_TREATMENT: Finding = (
    Met,
    "Eight weekly live video sessions.",
    ("p2_c1", "eight weekly 45-minute sessions by live video"),
);
const COMPARE_OUTCOME: Finding = (
    Met,
    "Reports SCARED scores for adolescents.",
    (
        "p2_c1",
        "SCARED scores fell by 8.1 points more with video therapy",
    ),
);

const COMPARE: [Screened; 2] = [
    Screened {
        decision: Decision::Exclude,
        reason: "Enrolled ages up to 24.",
        primary: Some(AGE),
        findings: [
            (
                NotMet,
                "Ages run from 14 to 24, past the limit of 17.",
                ("p1_c1", "Participants were aged 14 to 24 years"),
            ),
            COMPARE_DESIGN,
            COMPARE_TREATMENT,
            COMPARE_OUTCOME,
        ],
    },
    Screened {
        decision: Decision::Include,
        reason: "Reports ages 14 to 17 separately.",
        primary: Some(AGE),
        findings: [
            (
                Met,
                "Ages 14 to 17 are a separate group.",
                (
                    "p2_c1",
                    "reported separately for adolescents aged 14 to 17 years",
                ),
            ),
            COMPARE_DESIGN,
            COMPARE_TREATMENT,
            COMPARE_OUTCOME,
        ],
    },
];

/// The last finding is the mistake: a real quote about a planned outcome, read as a result.
const CATCH: Screened = Screened {
    decision: Decision::Include,
    reason: "Meets all four criteria.",
    primary: None,
    findings: [
        (
            Met,
            "Adolescents aged 12 to 17.",
            ("p1_c1", "Adolescents aged 12 to 17 years"),
        ),
        (
            Met,
            "Described as a randomized controlled trial.",
            ("p1_c1", "randomized controlled trial of live video"),
        ),
        (
            Met,
            "Ten weekly video sessions.",
            ("p1_c1", "ten weekly video sessions"),
        ),
        (
            Met,
            "Anxiety is scored with the SCARED.",
            ("p1_c1", "The primary outcome is SCARED score at week 10"),
        ),
    ],
};

/// The words in a question that ask about each criterion.
const TOPICS: [&[&str]; 4] = [
    &[
        "age",
        "aged",
        "old",
        "adolescent",
        "adult",
        "teen",
        "young",
        "population",
        "participants",
    ],
    &["random", "design", "control", "rct"],
    &[
        "video",
        "therapy",
        "treatment",
        "session",
        "intervention",
        "telehealth",
    ],
    &[
        "result", "outcome", "finding", "score", "scale", "effect", "report", "anxiety",
    ],
];
const NO_MATCH: &str =
    "The tutorial answers without an AI, so it only covers age, design, treatment and results.";
const NO_RESULTS: &str = "No. This paper describes a planned trial, and recruitment had not started. The SCARED quote names an outcome the team intends to measure, so there are no scores to report.";
const NO_RESULTS_QUOTE: Quote = (
    "p2_c1",
    "Recruitment has not started, and no results are available",
);

fn cite(doc: &ExtractedDocument, (chunk, quote): Quote) -> Result<VerifiedCitation> {
    let found = doc
        .verify_quote(chunk, quote)
        .map_err(|e| LocusError::Invalid(format!("tutorial quote \"{quote}\": {e}")))?;
    Ok(VerifiedCitation {
        id: Uuid::new_v4().to_string(),
        chunk_id: found.chunk_id,
        page: found.page,
        quote: found.quote,
        rects: found.rects,
        verified: true,
    })
}

fn assessments(
    s: &Screened,
    paper_id: &str,
    criteria: &[Criterion],
    doc: &ExtractedDocument,
) -> Result<Vec<CriterionAssessment>> {
    s.findings
        .iter()
        .zip(criteria)
        .map(|(&(verdict, note, quote), c)| {
            Ok(CriterionAssessment::new(
                paper_id,
                &c.id,
                verdict,
                note,
                vec![cite(doc, quote)?],
                None,
            ))
        })
        .collect()
}

/// Save a new tutorial project and remember it as the tutorial. On an error nothing is left
/// behind, and an earlier tutorial is untouched.
pub fn seed_tutorial(store: &LocusStore, pdf_dir: &Path) -> Result<TutorialRecord> {
    std::fs::create_dir_all(pdf_dir)?;
    let project = store.create_project("Tutorial", PROTOCOL)?;
    let record = fill(store, &project.id, pdf_dir).and_then(|record| {
        record.save(store)?;
        Ok(record)
    });
    if record.is_err() {
        store.delete_project(&project.id)?;
    }
    record
}

fn fill(store: &LocusStore, project_id: &str, pdf_dir: &Path) -> Result<TutorialRecord> {
    store.set_project_symbol(project_id, Some("icon:graduation-cap"))?;
    let criteria = CRITERIA
        .iter()
        .map(|(title, about)| {
            store.add_criterion(project_id, title, about, CriterionKind::Inclusion, true)
        })
        .collect::<Result<Vec<_>>>()?;
    let flag = |name, polarity, term: &str| {
        store.add_flag(project_id, name, polarity, &[term.to_string()], true)
    };
    flag("RCT", FlagPolarity::Positive, "randomized controlled trial")?;
    flag("Schools", FlagPolarity::Neutral, "schools")?;
    let protocol_only = flag("Protocol only", FlagPolarity::Negative, "study protocol")?;

    let mut paper_ids: [String; 3] = Default::default();
    // Saved in the order the list shows them, so a row dragged under the disagreement lands there.
    for lesson in [Lesson::Compare, Lesson::Verify, Lesson::Catch] {
        let text = &PAPERS[lesson as usize];
        let pages: Vec<Vec<(&str, Vec<&str>)>> = text
            .pages
            .iter()
            .map(|page| {
                page.iter()
                    .map(|(head, body)| (*head, body.to_vec()))
                    .collect()
            })
            .collect();
        let bytes = generate_academic_pdf(text.title, text.authors, text.journal, &pages);
        let path = pdf_dir.join(format!("{}.pdf", text.slug));
        std::fs::write(&path, &bytes)?;
        let pdf = PdfDocument::from_bytes(Arc::new(bytes))
            .map_err(|e| LocusError::Invalid(format!("tutorial PDF: {e}")))?;
        let doc = pdf.extract_document();

        let paper = store.add_paper(
            project_id,
            text.label,
            &path.display().to_string(),
            pdf.page_count() as u32,
        )?;
        store.set_paper_citation(&paper.id, Some(text.label), Some(text.title))?;
        let runs: &[Screened] = match lesson {
            Lesson::Verify => std::slice::from_ref(&VERIFY),
            Lesson::Compare => &COMPARE,
            Lesson::Catch => std::slice::from_ref(&CATCH),
        };
        let primary_of = |s: &Screened| s.primary.map(|at| criteria[at].id.clone());
        let first = &runs[0];
        store.update_paper_ai_result(
            &paper.id,
            first.decision,
            first.reason,
            primary_of(first).as_deref(),
            &assessments(first, &paper.id, &criteria, &doc)?,
        )?;
        // A paper with one screener shows its saved result. Only a pair needs its runs.
        if let [_, _] = runs {
            let slots = [ScreenerSlot::Primary, ScreenerSlot::Secondary];
            for ((run, screener_slot), name) in
                runs.iter().zip(slots).zip(["Screener 1", "Screener 2"])
            {
                store.save_screening_run(&ScreeningRun {
                    id: Uuid::new_v4().to_string(),
                    paper_id: paper.id.clone(),
                    screener_slot,
                    provider: name.into(),
                    model: "tutorial".into(),
                    suggested_decision: run.decision,
                    reason: run.reason.into(),
                    primary_criterion_id: primary_of(run),
                    assessments: assessments(run, &paper.id, &criteria, &doc)?,
                    input_tokens: 0,
                    output_tokens: 0,
                    cost_usd: None,
                    duration_ms: 0,
                    created_at: paper.created_at,
                })?;
            }
        }
        if lesson == Lesson::Catch {
            cite(&doc, NO_RESULTS_QUOTE)?;
        }
        paper_ids[lesson as usize] = paper.id;
    }
    Ok(TutorialRecord {
        project_id: project_id.to_string(),
        paper_ids,
        flag_id: protocol_only.id,
        notes_hidden: false,
    })
}

/// Answer a question about a tutorial paper from its own saved evidence.
pub fn tutorial_answer(
    lesson: Lesson,
    question: &str,
    doc: &ExtractedDocument,
    criteria: &[Criterion],
    assessments: &[CriterionAssessment],
    decision: Option<Decision>,
) -> ScriptedReply {
    let question = question.to_lowercase();
    let words: Vec<&str> = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let score = |topic: &[&str]| {
        words
            .iter()
            .filter(|w| topic.iter().any(|t| w.starts_with(t)))
            .count()
    };
    let topic = (0..TOPICS.len())
        .map(|at| (score(TOPICS[at]), at))
        // The first topic wins a tie, except that results are what the last paper is about.
        .max_by_key(|&(hits, at)| {
            (
                hits,
                if lesson == Lesson::Catch && at == OUTCOME {
                    9
                } else {
                    4 - at
                },
            )
        })
        .filter(|&(hits, _)| hits > 0)
        .map(|(_, at)| at);

    let outcome_id = criteria
        .iter()
        .find(|c| c.title == CRITERIA[OUTCOME].0)
        .map(|c| c.id.clone());
    let (text, citations, decision_proposal) = match topic {
        Some(OUTCOME) if lesson == Lesson::Catch => (
            NO_RESULTS.to_string(),
            cite(doc, NO_RESULTS_QUOTE).into_iter().collect(),
            (decision != Some(Decision::Exclude)).then(|| DecisionChangeProposal {
                suggested_decision: Decision::Exclude,
                reason: "No anxiety scores are reported yet.".into(),
                primary_criterion_id: outcome_id,
                status: ProposalStatus::Pending,
            }),
        ),
        Some(at) => criteria
            .iter()
            .find(|c| c.title == CRITERIA[at].0)
            .and_then(|c| assessments.iter().find(|a| a.criterion_id == c.id))
            .map_or_else(
                || (NO_MATCH.to_string(), Vec::new(), None),
                |a| (a.note.clone(), a.citations.clone(), None),
            ),
        None => (NO_MATCH.to_string(), Vec::new(), None),
    };
    let words: Vec<&str> = text.split_inclusive(' ').collect();
    ScriptedReply {
        chunks: words.chunks(2).map(|pair| pair.concat()).collect(),
        citations,
        decision_proposal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flags::scan_document_flags;
    use crate::{DualAgreementStatus, compute_dual_agreement};

    fn seeded() -> (tempfile::TempDir, LocusStore, TutorialRecord) {
        let dir = tempfile::tempdir().unwrap();
        let store = LocusStore::open_in_memory().unwrap();
        let record = seed_tutorial(&store, dir.path()).unwrap();
        (dir, store, record)
    }

    fn doc(store: &LocusStore, id: &str) -> ExtractedDocument {
        let paper = store.get_paper(id).unwrap().unwrap();
        PdfDocument::open(Path::new(&paper.file_path))
            .unwrap()
            .extract_document()
    }

    #[test]
    fn each_paper_teaches_what_its_note_says() {
        let (_dir, store, r) = seeded();
        assert_eq!(TutorialRecord::load(&store).as_ref(), Some(&r));
        let project = store.get_project(&r.project_id).unwrap().unwrap();
        assert_eq!(project.folder_path, None);
        assert_eq!(store.list_papers(&r.project_id).unwrap().len(), 3);

        let pages = |list: &[CriterionAssessment], verdict| -> Vec<u32> {
            let mut p: Vec<u32> = list
                .iter()
                .filter(|a| a.verdict == verdict)
                .flat_map(|a| a.citations.iter().map(|c| c.page))
                .collect();
            p.sort_unstable();
            p.dedup();
            p
        };
        // Chat shows one link per page of the deciding evidence.
        let ritter = store.list_assessments(&r.paper_ids[0]).unwrap();
        assert_eq!(pages(&ritter, NotMet), [2]);
        let runs = store.list_screening_runs(&r.paper_ids[2]).unwrap();
        assert_eq!(pages(&runs[0].assessments, NotMet), [1]);
        assert_eq!(pages(&runs[1].assessments, Met), [2]);
        assert!(matches!(
            compute_dual_agreement(Some(&runs[0]), Some(&runs[1])),
            DualAgreementStatus::Disagreed {
                primary: Decision::Exclude,
                secondary: Decision::Include
            }
        ));
        let okafor = store.list_assessments(&r.paper_ids[1]).unwrap();
        assert_eq!(pages(&okafor, Met), [1]);

        // The flag points at the one paper, on the page nothing cites.
        let flags = store.list_flags(&r.project_id).unwrap();
        let hits: Vec<Vec<u32>> = r
            .paper_ids
            .iter()
            .map(|id| {
                scan_document_flags(&doc(&store, id), &flags)
                    .iter()
                    .filter(|h| h.flag_id == r.flag_id)
                    .map(|h| h.page)
                    .collect()
            })
            .collect();
        assert_eq!(hits, [vec![], vec![2], vec![]]);
    }

    #[test]
    fn the_starter_question_catches_the_mistake() {
        let (_dir, store, r) = seeded();
        let id = &r.paper_ids[1];
        let (doc, criteria) = (doc(&store, id), store.list_criteria(&r.project_id).unwrap());
        let saved = store.list_assessments(id).unwrap();
        let ask = |q: &str, d| tutorial_answer(Lesson::Catch, q, &doc, &criteria, &saved, d);
        let reply = ask(STARTER_QUESTION, None);
        assert!(reply.chunks.concat().starts_with("No."));
        assert_eq!(reply.citations[0].page, 2);
        let proposal = reply.decision_proposal.unwrap();
        assert_eq!(proposal.suggested_decision, Decision::Exclude);
        assert_eq!(
            proposal.primary_criterion_id.as_ref(),
            Some(&criteria[OUTCOME].id)
        );
        assert!(
            ask(STARTER_QUESTION, Some(Decision::Exclude))
                .decision_proposal
                .is_none()
        );
        assert!(
            ask("Is it randomized?", None)
                .chunks
                .concat()
                .contains("randomized")
        );
        assert_eq!(ask("What is the weather?", None).chunks.concat(), NO_MATCH);
    }

    #[test]
    fn a_failed_seed_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let store = LocusStore::open_in_memory().unwrap();
        // A folder where the first PDF should go.
        std::fs::create_dir(dir.path().join("ritter_2024.pdf")).unwrap();
        assert!(seed_tutorial(&store, dir.path()).is_err());
        assert!(store.list_projects().unwrap().is_empty());
        assert!(TutorialRecord::load(&store).is_none());
    }
}
