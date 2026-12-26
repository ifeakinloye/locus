//! Shared deterministic systematic-review demo dataset and multi-page PDF generator.
//!
//! Both `locus-app-gpui` and `locus-app-rune` load the exact same dataset and generated
//! PDFs (or optional real open-access PDFs via directory path for release benchmarks)
//! so the UI framework comparison is strictly apples-to-apples.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use locus_pdf::{ExtractedDocument, PdfDocument};

use crate::flags::scan_document_flags;
use crate::models::{
    ChatMessage, ChatRole, Criterion, CriterionAssessment, CriterionKind, CriterionVerdict,
    Decision, DecisionChangeProposal, Flag, FlagHit, FlagPolarity, Paper, PaperStatus, Project,
    ProposalStatus, VerifiedCitation,
};

/// Complete loaded state for one paper in the comparison apps.
#[derive(Clone)]
pub struct LoadedPaper {
    pub paper: Paper,
    pub pdf: PdfDocument,
    pub extracted: Arc<ExtractedDocument>,
    pub assessments: Vec<CriterionAssessment>,
    pub flag_hits: Vec<FlagHit>,
    pub chat: Vec<ChatMessage>,
}

/// Complete shared dataset for the GPUI vs. Rune comparison.
#[derive(Clone)]
pub struct DemoWorkspace {
    pub project: Project,
    pub criteria: Vec<Criterion>,
    pub flags: Vec<Flag>,
    pub papers: Vec<LoadedPaper>,
    pub selected_index: usize,
}

/// Scripted streamed response for follow-up chat comparison.
#[derive(Clone, Debug)]
pub struct ScriptedReply {
    pub chunks: Vec<String>,
    pub citations: Vec<VerifiedCitation>,
    pub decision_proposal: Option<DecisionChangeProposal>,
}

/// The demo projects in the order the project switcher shows them. The first is
/// `load_demo_workspace`.
pub fn load_demo_projects_for_swipe() -> Vec<DemoWorkspace> {
    vec![load_demo_workspace(), load_sleep_workspace()]
}

/// Build the shared systematic-review workspace ("Adolescent Anxiety CBT") with 6 real,
/// multi-page generated PDFs parsed and quote-verified through `locus-pdf`. The two papers
/// the reviewer has decided are settled.
pub fn load_demo_workspace() -> DemoWorkspace {
    let project = Project {
        id: "proj-adolescent-cbt".into(),
        name: "Adolescent Anxiety CBT".into(),
        protocol_text: "Include randomized controlled trials evaluating synchronous telehealth cognitive behavioral therapy for adolescents aged 12 to 17 years with generalized anxiety disorder measured on a validated anxiety scale.".into(),
        created_at: 1_760_000_000_000,
        updated_at: 1_760_000_000_000,
        symbol: Some("\u{1F9EC}".into()),
        covidence_url: None,
        folder_path: None,
        hide_ai_until_decided: false,
    };

    let criteria = vec![
        Criterion {
            id: "crit-population".into(),
            project_id: project.id.clone(),
            position: 0,
            title: "Adolescent population (12–17)".into(),
            description: "Enrolled participants aged 12 to 17 years (or reports a separate adolescent subgroup).".into(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        },
        Criterion {
            id: "crit-design".into(),
            project_id: project.id.clone(),
            position: 1,
            title: "Randomized controlled trial".into(),
            description: "Randomized controlled or cluster-randomized trial design.".into(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        },
        Criterion {
            id: "crit-intervention".into(),
            project_id: project.id.clone(),
            position: 2,
            title: "Synchronous telehealth CBT".into(),
            description: "Therapist-delivered live video or telephone CBT sessions.".into(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        },
        Criterion {
            id: "crit-outcome".into(),
            project_id: project.id.clone(),
            position: 3,
            title: "Validated anxiety scale".into(),
            description: "Primary or secondary endpoint using GAD-7, SCARED, RCADS, or PARS.".into(),
            kind: CriterionKind::Inclusion,
            options: vec![],
            approved: true,
        },
    ];

    let flags = vec![
        Flag {
            id: "flag-rct".into(),
            project_id: project.id.clone(),
            name: "RCT".into(),
            polarity: FlagPolarity::Positive,
            terms: vec!["randomized controlled trial".into(), "randomized".into()],
            enabled: true,
        },
        Flag {
            id: "flag-adult".into(),
            project_id: project.id.clone(),
            name: "Adult cohort".into(),
            polarity: FlagPolarity::Negative,
            terms: vec![
                "aged 18 to 64".into(),
                "adult patients".into(),
                "under 18 were excluded".into(),
                "No participants under 18".into(),
            ],
            enabled: true,
        },
        Flag {
            id: "flag-outpatient".into(),
            project_id: project.id.clone(),
            name: "Outpatient".into(),
            polarity: FlagPolarity::Neutral,
            terms: vec!["outpatient clinics".into(), "school clinics".into()],
            enabled: true,
        },
    ];

    // Start on Lindholm et al., 2024, matching the mockup.
    build_workspace(project, criteria, flags, demo_paper_specs(), 1)
}

/// Parse each paper's generated PDF and verify its quotes against the extracted text.
fn build_workspace(
    project: Project,
    criteria: Vec<Criterion>,
    flags: Vec<Flag>,
    specs: Vec<PaperSpec>,
    selected_index: usize,
) -> DemoWorkspace {
    let cache_dir = std::env::temp_dir().join("locus-demo-pdfs-v1");
    let _ = std::fs::create_dir_all(&cache_dir);
    let mut papers = Vec::with_capacity(specs.len());

    for spec in specs {
        let pdf_path = cache_dir.join(format!("{}.pdf", spec.slug));
        let pdf_bytes =
            generate_academic_pdf(&spec.title, &spec.authors, &spec.journal, &spec.pages);
        let _ = std::fs::write(&pdf_path, &pdf_bytes);
        let pdf = PdfDocument::from_bytes(Arc::new(pdf_bytes)).expect("valid generated PDF");
        let extracted = Arc::new(pdf.extract_document());
        let flag_hits = scan_document_flags(&extracted, &flags);

        let mut assessments = Vec::new();
        for a in spec.assessments {
            let mut citations = Vec::new();
            for (idx, (chunk_id, quote)) in a.quotes.into_iter().enumerate() {
                if let Ok(verified) = extracted.verify_quote(chunk_id, quote) {
                    citations.push(VerifiedCitation {
                        id: format!("{}-{}-cit{}", spec.id, a.criterion_id, idx + 1),
                        chunk_id: verified.chunk_id,
                        page: verified.page,
                        quote: verified.quote,
                        rects: verified.rects,
                        verified: true,
                    });
                }
            }
            assessments.push(CriterionAssessment {
                id: format!("{}-{}", spec.id, a.criterion_id),
                paper_id: spec.id.clone(),
                criterion_id: a.criterion_id.to_string(),
                verdict: a.verdict,
                matched_option: None,
                note: a.note.to_string(),
                citations,
                verified: true,
                unverified_reason: None,
                unverified: false,
                verification_note: None,
                updated_at: 1_760_000_000_000,
            });
        }

        let mut chat = Vec::new();
        if spec.slug == "lindholm_2024" {
            let mut cits = Vec::new();
            if let Ok(v) = extracted.verify_quote(
                "p2_c1",
                "No participants under 18 years were enrolled at any participating clinic",
            ) {
                cits.push(VerifiedCitation {
                    id: "chat-cit-1".into(),
                    chunk_id: v.chunk_id,
                    page: v.page,
                    quote: v.quote,
                    rects: v.rects,
                    verified: true,
                });
            }
            chat.push(ChatMessage {
                id: "msg-1".into(),
                paper_id: spec.id.clone(),
                role: ChatRole::User,
                content: "Did any subgroup include 16 to 17 year olds?".into(),
                citations: vec![],
                decision_proposal: None,
                provider: None,
                model: None,
                created_at: 1_760_000_100_000,
            });
            chat.push(ChatMessage {
                id: "msg-2".into(),
                paper_id: spec.id.clone(),
                role: ChatRole::Assistant,
                content: "No. Both Methods (page 1) and Sample Characteristics (page 2) confirm enrollment was restricted to adults aged 18 to 64 years, and no participants under 18 years were enrolled at any clinic.".into(),
                citations: cits,
                decision_proposal: None,
                provider: Some("claude".into()),
                model: Some("claude-sonnet".into()),
                created_at: 1_760_000_102_000,
            });
        }

        let paper = Paper {
            id: spec.id,
            project_id: project.id.clone(),
            title: spec.authors_year.clone(),
            file_path: pdf_path.display().to_string(),
            page_count: pdf.page_count() as u32,
            status: spec.status,
            ai_suggestion: spec.ai_suggestion,
            ai_reason: spec.ai_reason,
            ai_primary_criterion_id: spec.ai_primary_criterion_id,
            user_decision: spec.user_decision,
            user_exclusion_criterion_id: None,
            user_note: None,
            error_message: None,
            last_analyzed_at: Some(1_760_000_000_000),
            created_at: 1_760_000_000_000,
            updated_at: 1_760_000_000_000,
            settled: spec.user_decision.is_some(),
            pinned: false,
            authors_year: Some(spec.authors_year),
            original_file_name: None,
            doi: None,
            covidence_id: None,
            abstract_text: None,
            decision_updated_at: None,
            authors: None,
            journal: None,
            published_date: None,
            full_title: Some(spec.title),
            exclusion_reason_cleared: false,
            position: papers.len() as i32,
        };

        papers.push(LoadedPaper {
            paper,
            pdf,
            extracted,
            assessments,
            flag_hits,
            chat,
        });
    }

    DemoWorkspace {
        project,
        criteria,
        flags,
        papers,
        selected_index,
    }
}

/// Optional loader to benchmark the exact same real open-access PDFs from a folder (e.g. `/tmp/locus-test-papers`).
pub fn load_real_papers_dir(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")))
        .map(|p| {
            let title = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Paper")
                .replace('_', " ");
            (title, p)
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Generate a realistic scripted streamed reply for the follow-up chat comparison.
/// If the question mentions "subgroup", "reconsider", "include", or "adolescent" on an unsure/excluded paper,
/// includes a clickable verified citation and an optional suggested decision change to test Accept/Ignore UI!
pub fn scripted_chat_reply(loaded: &LoadedPaper, question: &str) -> ScriptedReply {
    let q_lower = question.to_ascii_lowercase();
    let mut citations = Vec::new();

    // Pick a real verified quote from the paper's chunks.
    let candidate_quote = loaded
        .assessments
        .first()
        .and_then(|a| a.citations.first())
        .cloned();
    if let Some(c) = candidate_quote {
        citations.push(c);
    }

    let triggers_change = q_lower.contains("reconsider")
        || q_lower.contains("include")
        || q_lower.contains("protocol")
        || q_lower.contains("mixed");

    let (full_text, proposal) = if triggers_change
        && loaded.paper.ai_suggestion == Some(Decision::Unsure)
    {
        (
            "Re-checking the adolescent subgroup breakdown on page 2: the trial reports separate 12-week SCARED scores for the 14 to 17 year stratum (n = 94), which satisfies the protocol's separate-subgroup rule. I suggest updating the recommendation to Include.".to_string(),
            Some(DecisionChangeProposal {
                suggested_decision: Decision::Include,
                reason: "Separate adolescent subgroup (ages 14–17, n = 94) reported with validated SCARED endpoint.".into(),
                primary_criterion_id: None,
                status: ProposalStatus::Pending,
            }),
        )
    } else if triggers_change && loaded.paper.ai_suggestion == Some(Decision::Exclude) {
        (
            "Checking the eligibility criteria again: while the study used synchronous video CBT and GAD-7, enrollment strictly required age 18 or older with no adolescent arm. If your protocol is updated to allow young adults, you could reconsider it as Unsure.".to_string(),
            Some(DecisionChangeProposal {
                suggested_decision: Decision::Unsure,
                reason: "Flagged for protocol review on young-adult boundary.".into(),
                primary_criterion_id: Some("crit-population".into()),
                status: ProposalStatus::Pending,
            }),
        )
    } else {
        let primary_note = loaded
            .assessments
            .iter()
            .find(|a| a.verdict == CriterionVerdict::NotMet)
            .or_else(|| loaded.assessments.first())
            .map(|a| a.note.as_str())
            .unwrap_or("Extracted text has been reviewed against all protocol criteria.");
        (
            format!(
                "Based on the extracted text of {}, {}. Click the source chip below to jump straight to the supporting passage.",
                loaded.paper.title, primary_note
            ),
            None,
        )
    };

    // Split into small streaming chunks (~3–4 words each) for smooth token-by-token streaming.
    let words: Vec<&str> = full_text.split_inclusive(' ').collect();
    let chunks: Vec<String> = words.chunks(2).map(|slice| slice.concat()).collect();

    ScriptedReply {
        chunks,
        citations,
        decision_proposal: proposal,
    }
}

struct AssessmentSpec {
    criterion_id: &'static str,
    verdict: CriterionVerdict,
    note: &'static str,
    quotes: Vec<(&'static str, &'static str)>,
}

struct PaperSpec {
    id: String,
    slug: &'static str,
    authors_year: String,
    title: String,
    authors: String,
    journal: String,
    status: PaperStatus,
    ai_suggestion: Option<Decision>,
    ai_reason: Option<String>,
    ai_primary_criterion_id: Option<String>,
    user_decision: Option<Decision>,
    pages: Vec<Vec<(&'static str, Vec<&'static str>)>>,
    assessments: Vec<AssessmentSpec>,
}

fn demo_paper_specs() -> Vec<PaperSpec> {
    vec![
        PaperSpec {
            id: "paper-okafor-2025".into(),
            slug: "okafor_2025",
            authors_year: "Okafor et al., 2025".into(),
            title: "Synchronous Video CBT for Adolescent Generalized Anxiety: A School-Linked Randomized Controlled Trial".into(),
            authors: "C. Okafor, E. Takahashi, R. Morales, S. Lind".into(),
            journal: "Journal of Adolescent Clinical Psychology, 2025, 29(1), 44-58".into(),
            status: PaperStatus::Ready,
            ai_suggestion: Some(Decision::Include),
            ai_reason: Some("Meets all four inclusion criteria with adolescent RCT sample.".into()),
            ai_primary_criterion_id: None,
            user_decision: Some(Decision::Include),
            pages: vec![
                vec![
                    ("Abstract", vec![
                        "Adolescent generalized anxiety disorder remains undertreated across community school clinics. We conducted a parallel two-arm randomized controlled trial evaluating synchronous video cognitive behavioral therapy against enhanced usual care.",
                        "Adolescents aged 12 to 17 years (N = 216, mean age 14.8, SD 1.6) were recruited from twelve secondary school clinics between January 2023 and September 2024.",
                    ]),
                    ("Methods", vec![
                        "Eligible youth met DSM-5 criteria for generalized anxiety disorder with baseline SCARED scores of 25 or higher. Randomization was stratified by age band and clinic site using concealed block allocation.",
                    ]),
                ],
                vec![
                    ("Intervention", vec![
                        "Participants in the active arm completed ten weekly 45-minute synchronous video CBT sessions led by licensed pediatric psychologists using an interactive exposure workbook.",
                        "Control participants received standard school counseling referrals plus psychoeducational pamphlets over the same 10-week window.",
                    ]),
                    ("Outcomes", vec![
                        "The primary endpoint was change in total SCARED anxiety score from baseline to week 10, assessed by blinded raters. Secondary outcomes included GAD-7 remission and school attendance at 24 weeks.",
                    ]),
                ],
                vec![
                    ("Results", vec![
                        "Intention-to-treat mixed models showed a clinically significant reduction in SCARED scores favoring synchronous video CBT (mean difference -9.4 points, 95% CI -12.1 to -6.7, p < 0.001).",
                        "Retention at the 10-week primary assessment reached 93.5% with zero serious adverse events attributed to telehealth delivery.",
                    ]),
                ],
            ],
            assessments: vec![
                AssessmentSpec {
                    criterion_id: "crit-population",
                    verdict: CriterionVerdict::Met,
                    note: "Enrolled 216 adolescents aged 12 to 17 years.",
                    quotes: vec![("p1_c1", "Adolescents aged 12 to 17 years")],
                },
                AssessmentSpec {
                    criterion_id: "crit-design",
                    verdict: CriterionVerdict::Met,
                    note: "Parallel two-arm randomized controlled trial.",
                    quotes: vec![("p1_c1", "parallel two-arm randomized controlled trial")],
                },
                AssessmentSpec {
                    criterion_id: "crit-intervention",
                    verdict: CriterionVerdict::Met,
                    note: "Ten weekly 45-minute synchronous video CBT sessions.",
                    quotes: vec![("p2_c1", "ten weekly 45-minute synchronous video CBT sessions")],
                },
                AssessmentSpec {
                    criterion_id: "crit-outcome",
                    verdict: CriterionVerdict::Met,
                    note: "Primary endpoint measured with validated SCARED scale.",
                    quotes: vec![("p2_c1", "change in total SCARED anxiety score")],
                },
            ],
        },
        PaperSpec {
            id: "paper-lindholm-2024".into(),
            slug: "lindholm_2024",
            authors_year: "Lindholm et al., 2024".into(),
            title: "Digital Cognitive Behavioral Therapy for Generalized Anxiety Across Age Groups: A Pragmatic Multicenter Trial".into(),
            authors: "A. Lindholm, M. Bergstrom, H. Patel, K. Navarro".into(),
            journal: "Journal of Digital Psychiatry, 2024, 18(3), 112-124".into(),
            status: PaperStatus::Ready,
            ai_suggestion: Some(Decision::Exclude),
            ai_reason: Some("Population criterion failed: enrolled adults aged 18 to 64 only.".into()),
            ai_primary_criterion_id: Some("crit-population".into()),
            user_decision: None,
            pages: vec![
                vec![
                    ("Methods", vec![
                        "We conducted a pragmatic two-arm parallel randomized controlled trial evaluating therapist-guided synchronous video cognitive behavioral therapy against waitlist usual care. Study procedures were approved by the regional ethics board prior to enrollment.",
                        "Participants aged 18 to 64 years (mean 31.4, SD 9.8) were recruited across six outpatient clinics between March 2022 and November 2023. Eligible patients met DSM-5 criteria for generalized anxiety disorder with baseline GAD-7 scores of 10 or greater.",
                        "Individuals with acute suicidal ideation, unmanaged bipolar disorder, or concurrent structured psychotherapy were excluded during intake screening. Randomization used permuted blocks stratified by clinic site.",
                    ]),
                    ("Statistical Analysis", vec![
                        "Linear mixed-effects models evaluated between-group differences in GAD-7 trajectories from baseline through weeks 4, 8, and 12 with random intercepts per clinic and participant.",
                    ]),
                ],
                vec![
                    ("Intervention", vec![
                        "Participants allocated to active treatment received twelve weekly 50-minute synchronous telehealth CBT sessions delivered via encrypted video by licensed clinical psychologists following a manualized anxiety protocol.",
                    ]),
                    ("Outcomes", vec![
                        "The primary outcome was change in GAD-7 total score from baseline to week 12. Secondary endpoints included functional impairment (WSAS) and remission rate at 24-week follow-up. All analyses followed intention-to-treat principles.",
                    ]),
                    ("Sample Characteristics", vec![
                        "Of 412 individuals screened, 286 adults were randomized (144 telehealth CBT, 142 usual care). No participants under 18 years were enrolled at any participating clinic.",
                        "Retention at the 12-week primary endpoint was 91.2% in the telehealth CBT arm and 88.7% in the waitlist usual care arm.",
                    ]),
                ],
                vec![
                    ("Discussion", vec![
                        "Synchronous telehealth CBT produced durable anxiety reductions across community outpatient clinics with high session adherence. Future pragmatic trials should extend eligibility to adolescent cohorts aged 12 to 17 years.",
                    ]),
                ],
            ],
            assessments: vec![
                AssessmentSpec {
                    criterion_id: "crit-population",
                    verdict: CriterionVerdict::NotMet,
                    note: "Enrolled adults aged 18 to 64; no participants under 18 were included.",
                    quotes: vec![
                        ("p1_c1", "Participants aged 18 to 64 years"),
                        ("p2_c1", "No participants under 18 years were enrolled at any participating clinic"),
                    ],
                },
                AssessmentSpec {
                    criterion_id: "crit-design",
                    verdict: CriterionVerdict::Met,
                    note: "Two-arm parallel RCT stratified across six clinics.",
                    quotes: vec![("p1_c1", "pragmatic two-arm parallel randomized controlled trial")],
                },
                AssessmentSpec {
                    criterion_id: "crit-intervention",
                    verdict: CriterionVerdict::Met,
                    note: "Twelve weekly 50-minute synchronous telehealth CBT sessions.",
                    quotes: vec![("p2_c1", "twelve weekly 50-minute synchronous telehealth CBT sessions")],
                },
                AssessmentSpec {
                    criterion_id: "crit-outcome",
                    verdict: CriterionVerdict::Met,
                    note: "Primary endpoint measured with GAD-7 at week 12.",
                    quotes: vec![("p2_c1", "change in GAD-7 total score from baseline to week 12")],
                },
            ],
        },
        PaperSpec {
            id: "paper-mendez-2025".into(),
            slug: "mendez_2025",
            authors_year: "Mendez et al., 2025".into(),
            title: "Transitional-Age Video CBT for Youth and Young Adults With Anxiety Disorders".into(),
            authors: "L. Mendez, P. Osei, D. Kowalczyk".into(),
            journal: "European Child & Adolescent Psychiatry, 2025, 34(2), 201-214".into(),
            status: PaperStatus::Ready,
            ai_suggestion: Some(Decision::Unsure),
            ai_reason: Some("Mixed 14-24 age cohort; verify whether the adolescent subgroup analysis meets protocol.".into()),
            ai_primary_criterion_id: Some("crit-population".into()),
            user_decision: None,
            pages: vec![
                vec![
                    ("Abstract", vec![
                        "Transitional-age youth frequently fall between pediatric and adult mental health services. We performed a multicenter randomized controlled trial of guided video cognitive behavioral therapy across eight outpatient clinics.",
                        "Participants aged 14 to 24 years (N = 188) were randomized 1:1 to synchronous video CBT or active relaxation counseling.",
                    ]),
                ],
                vec![
                    ("Subgroup Analysis", vec![
                        "Pre-specified subgroup tables report separate 12-week SCARED scores for adolescents aged 14 to 17 years (n = 94) and young adults aged 18 to 24 years (n = 94).",
                        "Therapists delivered eight weekly 45-minute live video CBT sessions with optional parent check-ins for minors.",
                    ]),
                ],
            ],
            assessments: vec![
                AssessmentSpec {
                    criterion_id: "crit-population",
                    verdict: CriterionVerdict::Unclear,
                    note: "Mixed 14 to 24 age range, though a separate 14 to 17 subgroup (n = 94) is reported on page 2.",
                    quotes: vec![
                        ("p1_c1", "Participants aged 14 to 24 years"),
                        ("p2_c1", "separate 12-week SCARED scores for adolescents aged 14 to 17 years"),
                    ],
                },
                AssessmentSpec {
                    criterion_id: "crit-design",
                    verdict: CriterionVerdict::Met,
                    note: "Multicenter 1:1 randomized controlled trial.",
                    quotes: vec![("p1_c1", "multicenter randomized controlled trial")],
                },
                AssessmentSpec {
                    criterion_id: "crit-intervention",
                    verdict: CriterionVerdict::Met,
                    note: "Eight weekly 45-minute live video CBT sessions.",
                    quotes: vec![("p2_c1", "eight weekly 45-minute live video CBT sessions")],
                },
                AssessmentSpec {
                    criterion_id: "crit-outcome",
                    verdict: CriterionVerdict::Met,
                    note: "Measured 12-week SCARED anxiety scores.",
                    quotes: vec![("p2_c1", "12-week SCARED scores")],
                },
            ],
        },
        PaperSpec {
            id: "paper-sato-2024".into(),
            slug: "sato_2024",
            authors_year: "Sato et al., 2024".into(),
            title: "Self-Guided Mobile App Modules for Adolescent Worry: A Non-Randomized Feasibility Cohort".into(),
            authors: "K. Sato, N. Al-Mansoor, T. Greene".into(),
            journal: "JMIR Formative Research, 2024, 8, e51204".into(),
            status: PaperStatus::Ready,
            ai_suggestion: Some(Decision::Exclude),
            ai_reason: Some("Fails study design (single-arm non-randomized cohort) and intervention (asynchronous self-guided app).".into()),
            ai_primary_criterion_id: Some("crit-design".into()),
            user_decision: Some(Decision::Exclude),
            pages: vec![
                vec![
                    ("Methods", vec![
                        "We enrolled 62 adolescents aged 13 to 17 years into a single-arm open-label feasibility cohort without a randomized control group.",
                        "Participants completed asynchronous self-guided mobile app modules with zero live therapist sessions over six weeks.",
                    ]),
                    ("Outcomes", vec![
                        "Anxiety symptoms were tracked weekly using the RCADS-25 anxiety subscale alongside app engagement telemetry.",
                    ]),
                ],
            ],
            assessments: vec![
                AssessmentSpec {
                    criterion_id: "crit-population",
                    verdict: CriterionVerdict::Met,
                    note: "Adolescents aged 13 to 17 years.",
                    quotes: vec![("p1_c1", "enrolled 62 adolescents aged 13 to 17 years")],
                },
                AssessmentSpec {
                    criterion_id: "crit-design",
                    verdict: CriterionVerdict::NotMet,
                    note: "Single-arm open-label feasibility cohort without randomization.",
                    quotes: vec![("p1_c1", "single-arm open-label feasibility cohort without a randomized control group")],
                },
                AssessmentSpec {
                    criterion_id: "crit-intervention",
                    verdict: CriterionVerdict::NotMet,
                    note: "Asynchronous self-guided mobile app with zero live therapist sessions.",
                    quotes: vec![("p1_c1", "asynchronous self-guided mobile app modules with zero live therapist sessions")],
                },
                AssessmentSpec {
                    criterion_id: "crit-outcome",
                    verdict: CriterionVerdict::Met,
                    note: "Tracked anxiety using RCADS-25.",
                    quotes: vec![("p1_c1", "RCADS-25 anxiety subscale")],
                },
            ],
        },
        PaperSpec {
            id: "paper-bauer-2023".into(),
            slug: "bauer_2023",
            authors_year: "Bauer et al., 2023".into(),
            title: "Rural Pediatric Telehealth CBT Implementation Protocol and Preliminary Recruitment".into(),
            authors: "J. Bauer, M. Holloway, F. Diallo".into(),
            journal: "Trials, 2023, 24, 419".into(),
            status: PaperStatus::Analyzing,
            ai_suggestion: None,
            ai_reason: None,
            ai_primary_criterion_id: None,
            user_decision: None,
            pages: vec![
                vec![
                    ("Background", vec![
                        "Rural adolescents face long travel distances to pediatric anxiety specialists. This paper describes the randomized controlled trial protocol for synchronous telehealth CBT delivered through rural school clinics.",
                    ]),
                    ("Trial Status", vec![
                        "Enrollment of 160 adolescents aged 12 to 17 years began in May 2023 and primary SCARED outcome data collection is ongoing.",
                    ]),
                ],
            ],
            assessments: vec![],
        },
        PaperSpec {
            id: "paper-kowalski-2024".into(),
            slug: "kowalski_2024",
            authors_year: "Kowalski et al., 2024".into(),
            title: "Stepped-Care Digital Interventions for Pediatric Anxiety in Primary Care".into(),
            authors: "M. Kowalski, A. Chen, G. Brooks".into(),
            journal: "Pediatrics Digital Health, 2024, 6(4), 88-99".into(),
            status: PaperStatus::Unscreened,
            ai_suggestion: None,
            ai_reason: None,
            ai_primary_criterion_id: None,
            user_decision: None,
            pages: vec![
                vec![
                    ("Introduction", vec![
                        "Primary care pediatricians are frequently the first clinicians to identify generalized anxiety in youth. We evaluated a stepped-care randomized controlled trial beginning with brief psychoeducation followed by synchronous video CBT for non-responders aged 12 to 17 years.",
                    ]),
                    ("Measurements", vec![
                        "Clinician-administered PARS and self-reported SCARED scores were collected at baseline, week 8, and week 16 across nine outpatient clinics.",
                    ]),
                ],
            ],
            assessments: vec![],
        },
    ]
}

/// A second, smaller review, so there is a project to switch to.
fn load_sleep_workspace() -> DemoWorkspace {
    let project = Project {
        id: "proj-pediatric-sleep".into(),
        name: "Pediatric Sleep CBT".into(),
        protocol_text: "Include randomized controlled trials of cognitive behavioral therapy for insomnia in children aged 6 to 12 years, reporting a measured sleep outcome.".into(),
        created_at: 1_760_000_000_001,
        updated_at: 1_760_000_000_001,
        symbol: Some("\u{1F9E0}".into()),
        covidence_url: None,
        folder_path: None,
        hide_ai_until_decided: false,
    };
    let criterion = |id: &str, position: i32, title: &str, description: &str| Criterion {
        id: id.into(),
        project_id: project.id.clone(),
        position,
        title: title.into(),
        description: description.into(),
        kind: CriterionKind::Inclusion,
        options: vec![],
        approved: true,
    };
    let criteria = vec![
        criterion(
            "crit-sleep-population",
            0,
            "School-age children (6\u{2013}12)",
            "Enrolled participants aged 6 to 12 years.",
        ),
        criterion(
            "crit-sleep-design",
            1,
            "Randomized controlled trial",
            "Randomized controlled or cluster-randomized trial design.",
        ),
        criterion(
            "crit-sleep-intervention",
            2,
            "CBT for insomnia",
            "Cognitive behavioral therapy that targets insomnia.",
        ),
    ];
    let flags = vec![Flag {
        id: "flag-sleep-actigraphy".into(),
        project_id: project.id.clone(),
        name: "Actigraphy".into(),
        polarity: FlagPolarity::Positive,
        terms: vec!["actigraphy".into()],
        enabled: true,
    }];
    build_workspace(project, criteria, flags, sleep_paper_specs(), 0)
}

fn sleep_paper_specs() -> Vec<PaperSpec> {
    let met = |criterion_id, note, quote| AssessmentSpec {
        criterion_id,
        verdict: CriterionVerdict::Met,
        note,
        quotes: vec![("p1_c1", quote)],
    };
    vec![
        PaperSpec {
            id: "paper-rivera-2024".into(),
            slug: "rivera_2024",
            authors_year: "Rivera et al., 2024".into(),
            title: "Family-Based Cognitive Behavioral Therapy for Insomnia in School-Age Children: A Randomized Trial".into(),
            authors: "S. Rivera, D. Haddad, W. Kimura".into(),
            journal: "Journal of Pediatric Sleep Medicine, 2024, 12(2), 77-89".into(),
            status: PaperStatus::Ready,
            ai_suggestion: Some(Decision::Include),
            ai_reason: Some("Meets all three inclusion criteria.".into()),
            ai_primary_criterion_id: None,
            user_decision: None,
            pages: vec![vec![(
                "Methods",
                vec![
                    "Children aged 6 to 12 years with chronic insomnia entered a parallel randomized controlled trial of six sessions of cognitive behavioral therapy for insomnia, with sleep measured by actigraphy.",
                ],
            )]],
            assessments: vec![
                met("crit-sleep-population", "Children aged 6 to 12.", "Children aged 6 to 12 years"),
                met("crit-sleep-design", "Parallel randomized trial.", "parallel randomized controlled trial"),
                met("crit-sleep-intervention", "Six CBT-I sessions.", "six sessions of cognitive behavioral therapy for insomnia"),
            ],
        },
        PaperSpec {
            id: "paper-nguyen-2023".into(),
            slug: "nguyen_2023",
            authors_year: "Nguyen & Park, 2023".into(),
            title: "Sleep Hygiene Education for Preschool Night Waking: An Uncontrolled Pilot Study".into(),
            authors: "T. Nguyen, J. Park".into(),
            journal: "Behavioral Sleep Research, 2023, 9(1), 15-22".into(),
            status: PaperStatus::Ready,
            ai_suggestion: Some(Decision::Exclude),
            ai_reason: Some("Preschool sample, so the population criterion fails.".into()),
            ai_primary_criterion_id: Some("crit-sleep-population".into()),
            user_decision: None,
            pages: vec![vec![(
                "Methods",
                vec![
                    "We enrolled 31 preschool children aged 3 to 5 years in an uncontrolled pilot of parent sleep hygiene education.",
                ],
            )]],
            assessments: vec![AssessmentSpec {
                criterion_id: "crit-sleep-population",
                verdict: CriterionVerdict::NotMet,
                note: "Preschool children aged 3 to 5.",
                quotes: vec![("p1_c1", "preschool children aged 3 to 5 years")],
            }],
        },
        PaperSpec {
            id: "paper-abbott-2025".into(),
            slug: "abbott_2025",
            authors_year: "Abbott et al., 2025".into(),
            title: "Digital Insomnia Therapy for Children With Anxiety: A Multisite Randomized Evaluation".into(),
            authors: "R. Abbott, L. Ferreira, H. Yusuf".into(),
            journal: "Sleep and Child Health, 2025, 4(3), 140-151".into(),
            status: PaperStatus::Unscreened,
            ai_suggestion: None,
            ai_reason: None,
            ai_primary_criterion_id: None,
            user_decision: None,
            pages: vec![vec![(
                "Abstract",
                vec![
                    "This multisite randomized evaluation delivered app-based insomnia therapy to anxious children aged 8 to 12 years.",
                ],
            )]],
            assessments: vec![],
        },
    ]
}

/// Minimal pure-Rust PDF 1.4 writer generating crisp multi-page academic papers using
/// PDF Standard Type1 fonts (`/Times-Roman`, `/Times-Bold`, `/Helvetica`, `/Helvetica-Bold`).
/// Every byte offset in the xref table is exact so `hayro` and any PDF viewer parse it cleanly.
pub fn generate_academic_pdf(
    title: &str,
    authors: &str,
    journal: &str,
    pages: &[Vec<(&str, Vec<&str>)>],
) -> Vec<u8> {
    let mut objects: Vec<String> = Vec::new();
    // 1: Catalog, 2: Pages, 3: F1 Times-Roman, 4: F2 Times-Bold, 5: F3 Helvetica, 6: F4 Helvetica-Bold
    objects.push(String::new()); // placeholder for 1
    objects.push(String::new()); // placeholder for 2
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>".into());
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Bold >>".into());
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".into());

    let mut page_obj_ids: Vec<usize> = Vec::new();

    for (page_idx, sections) in pages.iter().enumerate() {
        let mut stream = String::new();
        let mut y: f32 = 736.0;
        let margin_x: f32 = 64.0;

        if page_idx == 0 {
            // Journal header
            stream.push_str(&pdf_text_line("F3", 9.0, 0.42, margin_x, y, journal));
            y -= 24.0;

            // Paper title wrapped
            for line in wrap_words(title, 62) {
                stream.push_str(&pdf_text_line("F2", 16.5, 0.08, margin_x, y, &line));
                y -= 21.0;
            }
            y -= 4.0;

            // Authors
            stream.push_str(&pdf_text_line("F3", 10.5, 0.30, margin_x, y, authors));
            y -= 16.0;

            // Subtle rule line
            stream.push_str(&format!(
                "0.86 0.87 0.89 RG 0.7 w {margin_x:.1} {y:.1} m 548.0 {y:.1} l S\n"
            ));
            y -= 24.0;
        } else {
            // Running header
            stream.push_str(&pdf_text_line("F3", 8.5, 0.48, margin_x, y, journal));
            y -= 28.0;
        }

        for (heading, paragraphs) in sections {
            if y < 90.0 {
                break;
            }
            stream.push_str(&pdf_text_line("F4", 11.5, 0.10, margin_x, y, heading));
            y -= 18.0;

            for para in paragraphs {
                for line in wrap_words(para, 82) {
                    if y < 72.0 {
                        break;
                    }
                    stream.push_str(&pdf_text_line("F1", 11.0, 0.14, margin_x, y, &line));
                    y -= 16.5;
                }
                y -= 9.0;
            }
            y -= 6.0;
        }

        // Page number footer
        let footer = format!("Page {} of {}", page_idx + 1, pages.len());
        stream.push_str(&pdf_text_line("F3", 9.0, 0.50, 276.0, 38.0, &footer));

        let content_id = objects.len() + 1;
        objects.push(format!(
            "<< /Length {} >>\nstream\n{}endstream",
            stream.len(),
            stream
        ));

        let page_id = objects.len() + 1;
        page_obj_ids.push(page_id);
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> >> /Contents {content_id} 0 R >>"
        ));
    }

    let kids = page_obj_ids
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    objects[0] = "<< /Type /Catalog /Pages 2 0 R >>".into();
    objects[1] = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids,
        page_obj_ids.len()
    );

    let mut out = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n");

    let mut offsets: Vec<usize> = vec![0];
    for (idx, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        let obj_num = idx + 1;
        out.extend_from_slice(format!("{obj_num} 0 obj\n{body}\nendobj\n").as_bytes());
    }

    let xref_offset = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }

    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn pdf_text_line(font: &str, size: f32, gray: f32, x: f32, y: f32, text: &str) -> String {
    let escaped = escape_pdf_string(text);
    format!("BT {gray:.2} g /{font} {size:.1} Tf {x:.1} {y:.1} Td ({escaped}) Tj ET\n")
}

fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\u{2013}' | '\u{2014}' => out.push('-'),
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201C}' | '\u{201D}' => out.push('"'),
            c if c.is_ascii() => out.push(c),
            _ => out.push(' '),
        }
    }
    out
}

fn wrap_words(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
        } else if current.len() + 1 + word.len() <= max_chars {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(current);
            current = word.to_string();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Build an index of assessments by paper ID for CSV export testing.
pub fn assessments_map(ws: &DemoWorkspace) -> HashMap<String, Vec<CriterionAssessment>> {
    ws.papers
        .iter()
        .map(|p| (p.paper.id.clone(), p.assessments.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switcher_demo_has_two_distinct_reviews_with_verified_evidence() {
        let projects = load_demo_projects_for_swipe();
        let shape: Vec<_> = projects
            .iter()
            .map(|ws| {
                let settled = ws.papers.iter().filter(|p| p.paper.settled).count();
                let symbol = ws.project.symbol.as_deref();
                (symbol, ws.project.name.as_str(), ws.papers.len(), settled)
            })
            .collect();
        assert_eq!(
            shape,
            [
                (Some("\u{1F9EC}"), "Adolescent Anxiety CBT", 6, 2),
                (Some("\u{1F9E0}"), "Pediatric Sleep CBT", 3, 0),
            ]
        );
        for ws in &projects {
            for loaded in &ws.papers {
                assert!(loaded.paper.authors_year.is_some());
                assert!(loaded.paper.full_title.is_some());
                for a in &loaded.assessments {
                    assert!(
                        !a.citations.is_empty(),
                        "{} {}",
                        loaded.paper.id,
                        a.criterion_id
                    );
                    assert!(ws.criteria.iter().any(|c| c.id == a.criterion_id));
                }
            }
        }
    }

    #[test]
    fn demo_workspace_generates_valid_pdfs_and_verifies_all_citations() {
        let ws = load_demo_workspace();
        assert_eq!(ws.papers.len(), 6);
        assert_eq!(ws.criteria.len(), 4);

        // Lindholm et al., 2024 is selected by default and has 4 verified criterion assessments
        let lindholm = &ws.papers[ws.selected_index];
        assert_eq!(lindholm.paper.title, "Lindholm et al., 2024");
        assert_eq!(lindholm.pdf.page_count(), 3);
        assert_eq!(lindholm.assessments.len(), 4);
        for a in &lindholm.assessments {
            assert!(
                !a.citations.is_empty(),
                "missing verified citation for {}",
                a.criterion_id
            );
            for c in &a.citations {
                assert!(c.verified);
                assert!(
                    !c.rects.is_empty(),
                    "citation {} must have highlight rects",
                    c.quote
                );
            }
        }
        assert!(
            !lindholm.flag_hits.is_empty(),
            "expected local flag hits on Lindholm"
        );
        assert_eq!(lindholm.chat.len(), 2);

        // Verify page 1 renders cleanly via hayro
        let bmp = lindholm.pdf.render_page(0, 1.5).unwrap();
        assert!(bmp.width > 800 && bmp.height > 1000);
    }
}
