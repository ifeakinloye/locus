//! Real provider calls on synthetic data. They use your sign-in and quota:
//! `cargo test -p locus-ai --test live -- --ignored --nocapture`

mod common;

use std::sync::Arc;

use locus_ai::{ChatRequest, ProviderKind, ProviderTarget, StreamEvent};
use locus_pdf::PdfDocument;
use tokio::sync::mpsc;

fn target(kind: ProviderKind, model: Option<&str>) -> ProviderTarget {
    ProviderTarget {
        kind,
        model: model.map(String::from),
        api_key: None,
        local: None,
    }
}

/// Screens with a reference code that exists only in the rendered image, never in the text.
async fn screens_and_reads_the_page_image(target: ProviderTarget) {
    let mut request = common::request();
    let mut lines = common::LINES.to_vec();
    lines.push("Reference code ZEBRA 4417");
    request.pdf = Some(PdfDocument::from_bytes(Arc::new(common::pdf_bytes(&lines))).unwrap());
    request.criteria[1].description =
        "Ages 12 to 17, as shown in a table. In the note, also state the reference code printed on the attached page image.".into();

    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = locus_ai::screen_paper(&request, &target, Some(tx))
        .await
        .unwrap();
    let events: Vec<StreamEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    println!("{out:#?}");

    assert_eq!(out.attached_page_images, [1]);
    assert_eq!(out.assessments.len(), 2);
    assert!(out.assessments.iter().all(|a| a.verified));
    assert!(out.recommendation.is_some());
    assert!(out.assessments.iter().any(|a| a.note.contains("4417")));
    assert!(out.usage.input_tokens > 0 && out.usage.output_tokens > 0);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolEnd { ok: true, .. }))
    );
}

async fn answers_with_a_citation(target: ProviderTarget) {
    let paper = common::request();
    let request = ChatRequest {
        doc: paper.doc,
        criteria: paper.criteria,
        history: vec![],
        message: "How many adolescents were enrolled? Cite the sentence.".into(),
        assessments: vec![],
        current_decision: None,
        suggestion: None,
        other: None,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let out = locus_ai::stream_paper_chat(&request, &target, Some(tx))
        .await
        .unwrap();
    let streamed: String = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|e| match e {
            StreamEvent::TextDelta { text } => Some(text),
            _ => None,
        })
        .collect();
    println!("{out:#?}");

    assert!(out.content.contains("118"));
    assert_eq!(streamed, out.content);
    assert!(!out.citations.is_empty());
}

#[tokio::test]
#[ignore = "calls the real Claude CLI"]
async fn claude_live() {
    let claude = target(ProviderKind::Claude, Some("haiku"));
    screens_and_reads_the_page_image(claude.clone()).await;
    answers_with_a_citation(claude.clone()).await;
    let drafts = locus_ai::draft_criteria_from_protocol(
        "Include randomized trials of video-delivered CBT in adolescents aged 12-17 with anxiety. Exclude adult samples and case reports.",
        &claude,
    )
    .await
    .unwrap();
    println!("{drafts:#?}");
}

#[tokio::test]
#[ignore = "calls the real Codex CLI"]
async fn codex_live() {
    let codex = target(ProviderKind::Codex, None);
    screens_and_reads_the_page_image(codex.clone()).await;
    answers_with_a_citation(codex).await;
}

/// Antigravity takes text only, so there is no page image to read back.
#[tokio::test]
#[ignore = "calls the real Antigravity CLI"]
async fn antigravity_live() {
    let target = target(ProviderKind::Antigravity, Some("gemini-4-carbon"));
    let request = common::request();
    let out = locus_ai::screen_paper(&request, &target, None)
        .await
        .unwrap();
    println!("{out:#?}");
    assert_eq!(out.assessments.len(), 2);
    assert!(out.assessments.iter().all(|a| a.verified));
    assert!(out.recommendation.is_some());
    assert!(out.usage.input_tokens > 0 && out.usage.output_tokens > 0);

    answers_with_a_citation(target.clone()).await;
    let drafts = locus_ai::draft_criteria_from_protocol(
        "Include randomized trials of video-delivered CBT in adolescents aged 12-17 with anxiety. Exclude adult samples and case reports.",
        &target,
    )
    .await
    .unwrap();
    println!("{drafts:#?}");
}
