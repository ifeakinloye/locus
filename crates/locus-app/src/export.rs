//! CSV (decisions and evidence) and Covidence note builders from the open project.

use std::collections::HashMap;

use locus_core::{
    ScreeningRun, export_covidence_note, export_decisions_csv, export_evidence_csv,
    export_project_csv,
};

use crate::workspace::{PaperEntry, Workspace};

pub fn covidence_note(ws: &Workspace, entry: &PaperEntry) -> String {
    export_covidence_note(&ws.project, &ws.criteria, &entry.paper, &entry.assessments)
}

pub fn project_csv(ws: &Workspace) -> locus_core::Result<String> {
    let papers: Vec<_> = ws.papers.iter().map(|e| e.paper.clone()).collect();
    let assessments: HashMap<_, _> = ws
        .papers
        .iter()
        .map(|e| (e.paper.id.clone(), e.assessments.clone()))
        .collect();
    export_project_csv(&ws.criteria, &papers, &assessments, true)
}

fn runs_by_paper(ws: &Workspace) -> HashMap<String, Vec<ScreeningRun>> {
    ws.papers
        .iter()
        .filter_map(|entry| {
            let mut runs = Vec::new();
            if let Some(run) = &entry.primary_run {
                runs.push(run.clone());
            }
            if let Some(run) = &entry.secondary_run {
                runs.push(run.clone());
            }
            (!runs.is_empty()).then(|| (entry.paper.id.clone(), runs))
        })
        .collect()
}

pub fn decisions_csv(ws: &Workspace, include_notes: bool) -> locus_core::Result<String> {
    let papers: Vec<_> = ws
        .papers
        .iter()
        .map(|e| {
            let mut paper = e.paper.clone();
            if !include_notes {
                paper.user_note = None;
            }
            paper
        })
        .collect();
    let assessments: HashMap<_, _> = ws
        .papers
        .iter()
        .map(|e| (e.paper.id.clone(), e.assessments.clone()))
        .collect();
    let runs = runs_by_paper(ws);
    export_decisions_csv(&ws.criteria, &papers, &assessments, &runs, include_notes)
}

pub fn evidence_csv(ws: &Workspace) -> locus_core::Result<String> {
    let papers: Vec<_> = ws.papers.iter().map(|e| e.paper.clone()).collect();
    let runs = runs_by_paper(ws);
    export_evidence_csv(&ws.criteria, &papers, &runs)
}
