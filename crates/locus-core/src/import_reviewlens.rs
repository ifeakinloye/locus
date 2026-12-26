//! Import legacy ReviewLens Swift projects, protocols, flags, and PDF paths from
//! `~/Library/Application Support/ReviewLens/projects.json`.

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use crate::error::Result;
use crate::models::FlagPolarity;
use crate::store::LocusStore;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportSummary {
    pub projects_imported: usize,
    pub flags_imported: usize,
    pub papers_imported: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyStore {
    #[serde(default)]
    projects: Vec<LegacyProject>,
    #[serde(default)]
    pdfs: Vec<LegacyPdf>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyProject {
    id: String,
    name: String,
    #[serde(default)]
    template_protocol: String,
    #[serde(default)]
    flags: Vec<LegacyFlag>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyFlag {
    #[serde(default)]
    name: String,
    #[serde(default)]
    polarity: String,
    #[serde(default)]
    term: Option<String>,
    #[serde(default)]
    seed_terms: Vec<String>,
    #[serde(default)]
    expanded_terms: Vec<String>,
    #[serde(default = "default_true")]
    is_enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyPdf {
    #[serde(rename = "projectID")]
    project_id: String,
    display_name: String,
    original_file_path: String,
    #[serde(default)]
    page_count: u32,
}

/// Import a ReviewLens `projects.json` file into `store`.
pub fn import_reviewlens_projects_json(path: &Path, store: &LocusStore) -> Result<ImportSummary> {
    let raw = std::fs::read_to_string(path)?;
    import_reviewlens_json_str(&raw, store)
}

pub fn import_reviewlens_json_str(raw: &str, store: &LocusStore) -> Result<ImportSummary> {
    let legacy: LegacyStore = serde_json::from_str(raw)?;
    let mut summary = ImportSummary::default();
    let mut project_id_map: HashMap<String, String> = HashMap::new();

    for lp in legacy.projects {
        let project = store.create_project(&lp.name, &lp.template_protocol)?;
        project_id_map.insert(lp.id, project.id.clone());
        summary.projects_imported += 1;

        for lf in lp.flags {
            let mut terms = Vec::new();
            if let Some(t) = lf.term.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                terms.push(t.to_string());
            }
            for s in lf.seed_terms.into_iter().chain(lf.expanded_terms.into_iter()) {
                let trimmed = s.trim();
                if !trimmed.is_empty() && !terms.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
                    terms.push(trimmed.to_string());
                }
            }
            let name = if lf.name.trim().is_empty() {
                terms.first().cloned().unwrap_or_else(|| "Flag".into())
            } else {
                lf.name
            };
            store.add_flag(
                &project.id,
                &name,
                FlagPolarity::from_db(&lf.polarity),
                &terms,
                lf.is_enabled,
            )?;
            summary.flags_imported += 1;
        }
    }

    for pdf in legacy.pdfs {
        let Some(new_project_id) = project_id_map.get(&pdf.project_id) else {
            continue;
        };
        store.add_paper(
            new_project_id,
            &pdf.display_name,
            &pdf.original_file_path,
            pdf.page_count,
        )?;
        summary.papers_imported += 1;
    }

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_legacy_reviewlens_json() {
        let json = r#"{
            "schemaVersion": 1,
            "projects": [{
                "id": "P1",
                "name": "Pediatric Hospital Medicine",
                "templateProtocol": "Include general pediatric inpatient units.",
                "flags": [{
                    "id": "F1",
                    "name": "NICU",
                    "polarity": "negative",
                    "term": "NICU",
                    "seedTerms": ["neonatal ICU"],
                    "expandedTerms": [],
                    "isEnabled": true
                }],
                "pdfIDs": ["D1"],
                "isExpanded": true
            }],
            "pdfs": [{
                "id": "D1",
                "projectID": "P1",
                "displayName": "Sample Paper.pdf",
                "originalFileName": "Sample Paper.pdf",
                "originalFilePath": "/tmp/sample.pdf",
                "pageCount": 12,
                "chunkCount": 14
            }]
        }"#;
        let store = LocusStore::open_in_memory().unwrap();
        let summary = import_reviewlens_json_str(json, &store).unwrap();
        assert_eq!(summary.projects_imported, 1);
        assert_eq!(summary.flags_imported, 1);
        assert_eq!(summary.papers_imported, 1);
        let projects = store.list_projects().unwrap();
        assert_eq!(projects[0].name, "Pediatric Hospital Medicine");
        assert_eq!(store.list_flags(&projects[0].id).unwrap().len(), 1);
        assert_eq!(store.list_papers(&projects[0].id).unwrap().len(), 1);
    }
}
